/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_core::geometry::DomainError;
use golf_core::part::Colour;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::MassProperties;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Owner;
use golf_core::part::Product;
use golf_core::part::ShellKey;
use golf_ops::BooleanOp;
use golf_ops::OpError;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::Align;
use crate::Axis;
use crate::EntityId;
use crate::EntityKind;
use crate::ErrorKind;
use crate::Location;
use crate::ModelError;
use crate::Plane;
use crate::Result;
use crate::issues::Issue;
use crate::issues::MeshIssue;
use crate::issues::joined;
use crate::issues::mesh_issues;
use crate::issues::meshing_issues;
use crate::issues::one_in_f32;
use crate::issues::single_precision_issues;
use crate::placement::align_offset;
use crate::sheets::ModellingSheet;
use crate::sheets::ModellingWireframe;
use crate::topology::ModellingBody;
use crate::topology::ModellingEdge;
use crate::topology::ModellingFace;
use crate::topology::ModellingVertex;
use crate::topology::ShapeList;

/// A box, as its lowest and highest corners.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BoundingBox {
    /// The lowest corner: the least x, y and z, in millimetres.
    pub min: Point3,
    /// The highest corner: the greatest x, y and z, in millimetres.
    pub max: Point3,
}

impl BoundingBox {
    /// The box's length along x, y and z, in millimetres.
    pub fn size(&self) -> Vector3 {
        self.max - self.min
    }

    /// The point halfway between the corners.
    pub fn centre(&self) -> Point3 {
        (self.min + self.max) / 2.
    }

    /// The smallest box that holds both boxes.
    pub fn union(&self, other: &Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }
}

/// The box round a wire or point shell; `None` for a shell of faces.
pub(crate) fn wire_or_point_bounds(
    part: &golf_core::part::Part,
    shell: &golf_core::part::Shell,
) -> Option<Result<BoundingBox>> {
    match shell.contents() {
        golf_core::part::ShellContents::Faces(_) => None,
        golf_core::part::ShellContents::Point(v) => Some(
            part.vertex_query(v.key)
                .and_then(|view| view.point())
                .map(|point| BoundingBox {
                    min: point.raw(),
                    max: point.raw(),
                })
                .map_err(|e| crate::topology::failed("bounding_box", e)),
        ),
        golf_core::part::ShellContents::Wire(edges) => Some(
            edges
                .iter()
                .map(|edge| {
                    let b = part
                        .edge(edge.key)
                        .map_err(|e| crate::topology::failed("bounding_box", e))?
                        .report_bounds()
                        .map_err(|e| crate::topology::failed("bounding_box", e))?
                        .map(golf_core::geometry::typed::Bounds::raw)
                        .ok_or_else(|| {
                            ModelError::new(
                                ErrorKind::Failed,
                                "bounding_box",
                                "a wire edge has no bounds",
                            )
                        })?;
                    Ok(BoundingBox {
                        min: b.min,
                        max: b.max,
                    })
                })
                .reduce(|a, b| Ok(a?.union(&b?)))
                .unwrap_or_else(|| {
                    Err(ModelError::new(
                        ErrorKind::Failed,
                        "bounding_box",
                        "empty wire",
                    ))
                }),
        ),
    }
}

/// Two parts as the solids and sheets of one part, from [`Part::pieces`].
#[derive(Debug)]
pub struct Pieces {
    /// The new part that holds every piece.
    pub part: Part,
    /// The first part less the second, then what they share, then the second less the first.
    /// With a sheet as the second, the first's pieces either side of it.
    pub pieces: Vec<Piece>,
    /// The pairs of faces of two pieces that lie on each other.
    pub shared: Vec<SharedFaces>,
    /// With a sheet as the second part, the parts of its sheets outside the first.
    /// For an entity sweep, only the sheets made by the sweep.
    pub sheets: Vec<ModellingSheet>,
}

impl Clone for Pieces {
    /// A copy whose part is a snapshot of the same version, so the bodies and faces name it.
    fn clone(&self) -> Self {
        Self {
            part: self.part.snapshot(),
            pieces: self.pieces.clone(),
            shared: self.shared.clone(),
            sheets: self.sheets.clone(),
        }
    }
}

/// Which Boolean [`Part::cookie_cut`] keeps the part's faces of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Combine {
    /// The faces a fuse keeps: the part's faces outside the tool.
    Fuse,
    /// The faces a cut keeps: the part's faces outside the tool, as for [`Fuse`](Self::Fuse).
    Cut,
    /// The faces an intersection keeps: the part's faces inside the tool.
    Intersect,
}

/// One solid of [`Pieces`] and the parts it lies inside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The solid, in [`Pieces::part`].
    pub body: ModellingBody,
    /// Whether the solid lies inside the part that [`Part::pieces`] was called on.
    pub in_target: bool,
    /// Whether the solid lies inside the other part given to [`Part::pieces`].
    pub in_tool: bool,
}

/// What [`Part::imprint`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imprinted {
    /// The changes to the part.
    pub changes: crate::Changes,
    /// The edges along the other part's faces and edges, in key order.
    pub edges: ShapeList<ModellingEdge>,
    /// The pieces of each face cut, in key order.
    pub faces: ShapeList<ModellingFace>,
    /// The marks made where a cut ends inside a face, by face in key order.
    pub marks: Vec<crate::ModellingMark>,
}

/// Two faces of two pieces on one surface, facing opposite ways, over the same area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedFaces {
    /// The face of the piece listed first.
    pub a: ModellingFace,
    /// The face of the other piece.
    pub b: ModellingFace,
}

/// What the operation that made a part did, by entity id: a diagnostic view of one edit.
///
/// The record keys identify records of [`input`](Self::input) and [`output`](Self::output) only.
/// A later edit can reuse a key for another entity, and a removed key can have a tracked
/// successor under another key. Use [`Changes`](crate::Changes) or an operation's named result to
/// follow entities; use these keys only to inspect these two revisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Revision before this edit.
    pub input: golf_core::part::PartKey,
    /// Revision in which made and changed records can be read.
    pub output: golf_core::part::PartKey,
    /// Public handles in made-key order. Internal records have no handle.
    pub made_handles: Vec<Option<crate::EntityHandle>>,
    /// Public handles in changed-key order.
    pub changed_handles: Vec<Option<crate::EntityHandle>>,
    /// The record keys of the entities the operation made, in the output revision.
    pub made_keys: Vec<EntityId>,
    /// The record keys of the entities the operation kept with a changed record, in the output
    /// revision.
    pub changed_keys: Vec<EntityId>,
    /// The record keys of the input revision that the output does not have. An entity removed
    /// here can have a tracked successor under another key.
    pub removed_keys: Vec<EntityId>,
    /// For each made or changed entity, each entity of an operand it came from.
    pub sources: Vec<RecordSource>,
    /// For a Boolean, each result body with the bodies it came from: of the part operated on first,
    /// then of the tools.
    pub body_operands: [Vec<RecordSource>; 2],
    /// The faces of the parts operated on whose marks the operation left out, each with how many:
    /// those of a face removed or rebuilt on another surface, and those now part of a boundary.
    pub dropped_marks: Vec<(RecordSource, usize)>,
    /// The threads of the parts operated on that the operation left out, as none of their faces
    /// are left on their cylinders, each as its own source.
    pub dropped_threads: Vec<RecordSource>,
    /// The threads the operation made to mate with a thread of a part operated on, as a cut does
    /// where its tool records a thread, each with that thread.
    pub made_threads: Vec<RecordSource>,
}

/// An entity of the result and an entity of an operand it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordSource {
    /// The entity of the result. In [`Record::dropped_marks`], the face of the operand, and in
    /// [`Record::dropped_threads`], the thread of the operand.
    pub entity: EntityId,
    /// The version of the operand part that [`from`](Self::from) belongs to.
    pub part: golf_core::part::PartKey,
    /// The entity of the operand.
    pub from: EntityId,
}

/// Triangles that follow a part's faces.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    /// The triangles' corners, in millimetres.
    pub points: Vec<Point3>,
    /// Each triangle as three indices into [`points`](Self::points).
    pub triangles: Vec<[u32; 3]>,
    /// Each meshed face once, in first triangle order.
    pub unique_faces: Vec<ModellingFace>,
    /// One index into unique_faces per triangle.
    pub triangle_face_indices: Vec<u32>,
    /// How far the triangles may be from the faces, or `None` where the chord is 0, some face was
    /// left with sides longer than the chord tolerance allows, or no bound was found.
    pub deviation: Option<f64>,
    /// The sides of triangles used more times one way than the other: none where the mesh is
    /// closed.
    pub open_edges: Vec<[u32; 2]>,
    /// What keeps the mesh from being a closed surface: none where it is one.
    pub issues: Vec<MeshIssue>,
}

impl Mesh {
    /// The tracked face owning the triangle, if present.
    pub fn face(&self, triangle: usize) -> Option<ModellingFace> {
        self.unique_faces
            .get(*self.triangle_face_indices.get(triangle)? as usize)
            .copied()
    }

    /// Exact record IDs per triangle for file and display consumers.
    pub fn triangle_record_keys(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.triangle_face_indices
            .iter()
            .map(|&i| self.unique_faces[i as usize].debug_record_key())
    }

    /// The counts of `issues` by kind in the order the kinds first appear, such as
    /// `1 FaceNotMeshed, 4 Side`, or `None` where there are none.
    pub fn counted_issues(&self) -> Option<String> {
        let counts = self.issues.iter().fold(Vec::new(), |mut counts, issue| {
            match counts.iter_mut().find(|(kind, _)| *kind == issue.kind) {
                Some((_, n)) => *n += 1,
                None => counts.push((issue.kind, 1)),
            }
            counts
        });
        (!counts.is_empty()).then(|| {
            counts
                .iter()
                .map(|(kind, n)| format!("{n} {kind:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
    }

    /// The mesh as single precision (`f32`) holds it, as STL and GLB files do: each triangle's
    /// corners that are one point there joined into the first of them, and the triangles that
    /// become lines left out. The points are kept, so the other indices are unchanged.
    pub fn single_precision(&self) -> Mesh {
        let one = one_in_f32(&self.points);
        let (triangles, triangle_face_indices) = joined(
            &one,
            self.triangles
                .iter()
                .copied()
                .zip(self.triangle_face_indices.iter().copied()),
        )
        .unzip();
        Mesh {
            triangles,
            triangle_face_indices,
            ..self.clone()
        }
    }
}

/// Which side of a plane or line a split keeps: [`Part::split`], [`Part::split_by`] and
/// [`Sketch::split`](crate::Sketch::split).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Keep {
    /// The side the plane's normal points to.
    Above,
    /// The side the plane's normal points away from.
    Below,
    /// Both sides, as separate solids.
    Both,
}

/// A part being modelled: its solids, sheets and wireframes, and the record of the edit that made
/// this version.
///
/// A part owns a kernel [`Part`](golf_core::part::Part). Edits such as [`fuse`](Self::fuse) and
/// [`fillet`](Self::fillet) replace its geometry in place and return tracked results. A failed edit
/// leaves the last accepted geometry, and the handles that name it, usable. [`fork`](Self::fork)
/// gives an independent part to edit, and [`snapshot`](Self::snapshot) a read-only copy of this
/// version. [`debug_record`](Self::debug_record) says what the last edit made, changed and removed.
///
/// Its faces, edges and vertices are [`ModellingFace`], [`ModellingEdge`] and [`ModellingVertex`]
/// handles. Each reads geometry from the supplied part. The issuing history and tracking number
/// identify a selection across edits. A record key is for diagnosing one revision.
///
/// Lengths are in millimetres and angles in degrees.
///
/// # Examples
///
/// ```
/// use golf_modelling_api::Axis;
/// use golf_modelling_api::Filter;
/// use golf_modelling_api::Location;
/// use golf_modelling_api::Part;
///
/// let mut block = Part::cuboid(20., 10., 5., None)?;
/// let upright = block.edges().filter_by(&block, &Filter::Parallel(Axis::Z))?;
/// block.fillet(&upright, 1.)?;
/// let hole = Part::cylinder(2., 10., Some(&Location::translation(5., 0., 0.)?))?;
/// block.cut(&hole)?;
/// assert_eq!(block.num_solids(), 1);
/// assert!(block.is_valid());
/// # Ok::<(), golf_modelling_api::ModelError>(())
/// ```
#[derive(Debug)]
pub struct Part {
    part: golf_core::part::CommittedPart,
    record: Option<Arc<OperationRecord>>,
    pub(crate) reads: Arc<PartReads>,
}

#[derive(Debug, Default)]
pub(crate) struct PartReads {
    mass: OnceLock<Result<MassProperties, MassFailure>>,
    closedness: OnceLock<Closedness>,
    bounds: OnceLock<BoundingBox>,
    /// A read-only copy with only the part's product, or `None` where every owner is in it.
    product: OnceLock<Option<Box<Part>>>,
    /// A read-only copy with only the bodies of the part's product, or `None` where every owner
    /// is one of them.
    solids: OnceLock<Option<Box<Part>>>,
    /// The part, by its version's key, with its threads modelled.
    pub(crate) threads_modelled: OnceLock<(golf_core::part::PartKey, Box<Part>)>,
}

/// The message returned by a completed mass query. Access errors are transient and never cached.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, thiserror::Error)]
#[error("{0}")]
struct MassFailure(String);

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Closedness {
    other_than_twice: usize,
    pub(crate) odd: usize,
}

const PART_PICKLE_HEADER: &[u8] = b"GOLFPART\x05";

#[derive(serde::Serialize, serde::Deserialize)]
struct PickledPart {
    geometry: golf_transfer::PartSnapshot,
    reads: PickledPartReads,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct PickledPartReads {
    mass: Option<Result<MassProperties, MassFailure>>,
    closedness: Option<Closedness>,
    bounds: Option<BoundingBox>,
}

impl Part {
    /// The part as bytes that [`from_pickle_bytes`](Self::from_pickle_bytes) reads back: its
    /// geometry, and the mass, closedness and bounding box values already measured.
    ///
    /// Read the bytes with the same build of golf that wrote them.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the geometry cannot be written.
    pub fn pickle_bytes(&self) -> Result<Vec<u8>> {
        let snapshot = PickledPart {
            geometry: golf_transfer::PartSnapshot::capture(self.part())
                .map_err(crate::pickle::encode_error)?,
            reads: self.pickle_reads(),
        };
        crate::pickle::encode(PART_PICKLE_HEADER, &snapshot)
    }

    /// A new editable part from bytes that [`pickle_bytes`](Self::pickle_bytes) wrote, with the
    /// same entity ids and a new operation history.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where the bytes are not a part written by this version of the format,
    /// or cannot be read.
    pub fn from_pickle_bytes(bytes: &[u8]) -> Result<Self> {
        let snapshot: PickledPart = crate::pickle::decode(PART_PICKLE_HEADER, bytes)?;
        let (part, _) = snapshot
            .geometry
            .restore()
            .map_err(crate::pickle::decode_error)?
            .fork_loaded()
            .map_err(crate::pickle::decode_error)?;
        Self::with_pickle_reads(part, snapshot.reads)
    }

    pub(crate) fn pickle_identity(&self) -> (golf_core::part::PartKey, *const ()) {
        (self.part.key(), Arc::as_ptr(&self.reads).cast())
    }

    pub(crate) fn pickle_reads(&self) -> PickledPartReads {
        PickledPartReads {
            mass: self.reads.mass.get().cloned(),
            closedness: self.reads.closedness.get().cloned(),
            bounds: self.reads.bounds.get().copied(),
        }
    }

    pub(crate) fn with_pickle_reads(
        part: golf_core::part::Part,
        reads: PickledPartReads,
    ) -> Result<Self> {
        Ok(Self {
            part: golf_core::part::CommittedPart::new(part).map_err(crate::pickle::decode_error)?,
            record: None,
            reads: Arc::new(PartReads {
                mass: reads.mass.map(OnceLock::from).unwrap_or_default(),
                closedness: reads.closedness.map(OnceLock::from).unwrap_or_default(),
                bounds: reads.bounds.map(OnceLock::from).unwrap_or_default(),
                product: OnceLock::new(),
                solids: OnceLock::new(),
                threads_modelled: OnceLock::new(),
            }),
        })
    }
}

impl Closedness {
    fn of(edges: impl Iterator<Item = EdgeKey>) -> Self {
        let mut uses = HashMap::<EdgeKey, usize>::new();
        for edge in edges {
            *uses.entry(edge).or_default() += 1;
        }
        const CLOSED_EDGE_USES: usize = 2;
        uses.into_values().fold(Self::default(), |mut counts, n| {
            counts.other_than_twice += usize::from(n != CLOSED_EDGE_USES);
            counts.odd += n % 2;
            counts
        })
    }
}

impl Part {
    /// Takes ownership of an accepted kernel part, with its cache, and gives it no operation
    /// record.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where `part` is not a committed version that this part may
    /// own, such as a read-only snapshot.
    pub fn from_part(part: golf_core::part::Part) -> Result<Self> {
        Self::of(part, None)
    }

    /// A part with nothing in it, to add sketches and bodies to.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where no more parts can be made.
    pub fn empty() -> Result<Self> {
        let part =
            golf_core::part::Part::new().map_err(|e| ModelError::kernel("empty", e.into(), &[]))?;
        Self::of(part, None)
    }

    pub(crate) fn of(part: golf_core::part::Part, record: Option<OperationRecord>) -> Result<Self> {
        Ok(Self {
            part: golf_core::part::CommittedPart::new(part)
                .map_err(|e| ModelError::kernel("from_part", e.into(), &[]))?,
            record: record.map(Arc::new),
            reads: Arc::default(),
        })
    }

    pub(crate) fn made(
        operation: &'static str,
        built: Result<(golf_core::part::Part, OperationRecord), OpError>,
    ) -> Result<Self> {
        let (part, record) = built.map_err(|e| ModelError::kernel(operation, e, &[]))?;
        Self::of(part, Some(record))
    }

    /// The constructed part at `location`, with revisions composed through its placement.
    fn made_at(
        operation: &'static str,
        built: Result<(golf_core::part::Part, OperationRecord), OpError>,
        location: Location,
    ) -> Result<Self> {
        if location == Location::IDENTITY {
            return Self::made(operation, built);
        }
        let (mut part, mut record) = built.map_err(|e| ModelError::kernel(operation, e, &[]))?;
        let (_, changes) = part
            .edit(|op| op.move_by(location.pose().raw()).map(|_| ()))
            .map_err(|error| ModelError::kernel(operation, error.into(), &[]))?;
        record
            .revisions
            .then(&changes)
            .map_err(|error| ModelError::kernel(operation, error.into(), &[]))?;
        record.output = part.key();
        record.made = part.entities().collect();
        Self::of(part, Some(record))
    }

    /// The parts fused into one, recorded as made from nothing: every entity of it is made.
    pub(crate) fn fused_made(operation: &'static str, parts: Vec<Part>) -> Result<Self> {
        Self::joined_made(operation, parts, |edit, tools| {
            golf_ops::apply_booleans(edit, tools, BooleanOp::Fuse)
        })
    }

    /// The parts gathered into one, each body and sheet kept as it is, recorded as made from
    /// nothing: every entity of it is made.
    pub(crate) fn gathered_made(operation: &'static str, parts: Vec<Part>) -> Result<Self> {
        Self::joined_made(operation, parts, golf_ops::apply_gather)
    }

    /// The first of `parts` with the rest added to it by `join`, recorded as made from nothing.
    fn joined_made(
        operation: &'static str,
        parts: Vec<Part>,
        join: impl FnOnce(
            &mut Operation,
            &[&golf_core::part::Part],
        ) -> core::result::Result<(), OpError>,
    ) -> Result<Self> {
        let mut parts = parts.into_iter();
        let mut first = parts
            .next()
            .ok_or_else(|| ModelError::invalid(operation, "the sketch bounds no area"))?;
        let rest = parts.as_slice();
        if rest.is_empty() {
            return Ok(first);
        }
        let mut record = first
            .record
            .take()
            .map(Arc::unwrap_or_clone)
            .ok_or_else(|| {
                ModelError::invalid(operation, "a constructed part has no construction record")
            })?;
        let tools = rest.iter().map(Part::part).collect::<Vec<_>>();
        first.edit_session(operation, &[], |edit| join(edit, &tools))?;
        let later = first
            .record
            .take()
            .map(Arc::unwrap_or_clone)
            .ok_or_else(|| ModelError::invalid(operation, "the fuse has no operation record"))?;
        record
            .revisions
            .then(&later.revisions)
            .map_err(|error| ModelError::kernel(operation, error.into(), &[]))?;
        record.output = first.part.key();
        record.made = first.part.entities().collect();
        record.changed.clear();
        record.removed.clear();
        record.sources.clear();
        record.body_sources.clear();
        record.tolerances.extend(later.tolerances);
        Ok(Self {
            record: Some(Arc::new(record)),
            ..first
        })
    }

    /// The kernel's lower-level [`Part`](golf_core::part::Part) at this version.
    pub fn part(&self) -> &golf_core::part::Part {
        &self.part
    }

    /// A box about the origin.
    pub fn cuboid(length: f64, width: f64, height: f64, at: Option<&Location>) -> Result<Self> {
        Self::made_at(
            "cuboid",
            golf_ops::cuboid(length, width, height),
            (at.copied().unwrap_or(Location::IDENTITY)
                * Location::translation(-length / 2., -width / 2., -height / 2.)?)?,
        )
    }

    /// A cylinder about the z axis, its middle at the origin.
    pub fn cylinder(radius: f64, height: f64, at: Option<&Location>) -> Result<Self> {
        Self::made_at(
            "cylinder",
            golf_ops::cylinder(radius, height),
            (at.copied().unwrap_or(Location::IDENTITY)
                * Location::translation(0., 0., -height / 2.)?)?,
        )
    }

    /// A cone about the z axis from `bottom_radius` to `top_radius`, either but not both of which
    /// may be zero, its middle at the origin.
    pub fn cone(
        bottom_radius: f64,
        top_radius: f64,
        height: f64,
        at: Option<&Location>,
    ) -> Result<Self> {
        Self::made_at(
            "cone",
            golf_ops::cone(bottom_radius, top_radius, height),
            (at.copied().unwrap_or(Location::IDENTITY)
                * Location::translation(0., 0., -height / 2.)?)?,
        )
    }

    /// A sphere about the origin.
    pub fn sphere(radius: f64, at: Option<&Location>) -> Result<Self> {
        Self::made_at(
            "sphere",
            golf_ops::sphere(radius),
            at.copied().unwrap_or(Location::IDENTITY),
        )
    }

    /// A torus about the z axis, its middle at the origin. The tube's radius must be less than
    /// the major radius.
    pub fn torus(major_radius: f64, minor_radius: f64, at: Option<&Location>) -> Result<Self> {
        Self::made_at(
            "torus",
            golf_ops::torus(major_radius, minor_radius),
            at.copied().unwrap_or(Location::IDENTITY),
        )
    }

    /// The part's display name, or `None` where it has none.
    pub fn name(&self) -> Option<&str> {
        self.part.name()
    }

    /// Changes the part's display name. Every entity keeps its id, and the record lists no
    /// entities.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where this part is a read-only snapshot.
    pub fn set_name(&mut self, name: impl Into<String>) -> Result<()> {
        self.edit_metadata("set_name", &[], |batch| batch.set_name(name.into()))
    }

    /// Shortens the record of what each entity identity became, so that resolving a handle reads
    /// one step however many edits it went through. Every handle resolves as before, and the part's
    /// version, ids and records do not change.
    pub fn flatten_tracking(&mut self) {
        self.part.flatten_tracking();
    }

    /// A read-only copy of this version of the part that shares its geometry and measured values.
    ///
    /// An edit of the copy fails; [`fork`](Self::fork) it to edit. Edits of this part do not change
    /// the copy.
    pub fn snapshot(&self) -> Self {
        Self {
            part: self.part.snapshot(),
            record: self.record.clone(),
            reads: self.reads.clone(),
        }
    }

    fn check_measurement_context(&self, operation: &'static str) -> Result<()> {
        self.part()
            .validate_read()
            .map_err(|error| crate::topology::failed(operation, error))
    }

    /// A fork of the part with only `owners` left in it.
    pub(crate) fn retaining(&self, owners: &[Owner], operation: &'static str) -> Result<Part> {
        let shells = owners
            .iter()
            .map(|&owner| self.part.owner_shells(owner))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| crate::topology::failed(operation, error))?
            .concat();
        let mut kept = self.fork()?;
        kept.edit_session(operation, &[], |op| golf_ops::retain_shells(op, &shells))?;
        Ok(kept)
    }

    /// The part with only the owners of its product, as a read-only copy made once, keeping their
    /// ids: what a placement of the whole part places. The part itself where every owner is in
    /// its product.
    ///
    /// # Errors
    ///
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what a chosen owner became,
    /// and [`Failed`](ErrorKind::Failed) where the other owners cannot be removed from a copy.
    pub fn product_part(&self) -> Result<&Part> {
        self.product_part_for("product_part")
    }

    pub(crate) fn product_part_for(&self, operation: &'static str) -> Result<&Part> {
        self.held_copy(&self.reads.product, operation, |_| true)
    }

    /// The bodies of the part's product, as a read-only copy: what volumes, centres, overlaps and
    /// diffs read. An empty product gives an empty copy.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the product has owners but no bodies.
    pub(crate) fn solid_part(&self, operation: &'static str) -> Result<&Part> {
        let owners = self.product_owners(operation)?;
        if !owners.is_empty() && !owners.iter().any(|owner| matches!(owner, Owner::Body(_))) {
            return Err(ModelError::invalid(
                operation,
                "the part's product has no solids, only sheets or wireframes",
            ));
        }
        self.held_copy(&self.reads.solids, operation, |owner| {
            matches!(owner, Owner::Body(_))
        })
    }

    /// The copy `held` keeps of the product owners `keep` accepts, made once; the part itself
    /// where they are all its owners.
    fn held_copy<'a>(
        &'a self,
        held: &'a OnceLock<Option<Box<Part>>>,
        operation: &'static str,
        keep: impl Fn(&Owner) -> bool,
    ) -> Result<&'a Part> {
        if let Some(held) = held.get() {
            return Ok(held.as_deref().unwrap_or(self));
        }
        let owners: Vec<_> = self
            .product_owners(operation)?
            .into_iter()
            .filter(&keep)
            .collect();
        let chosen = owners.iter().copied().collect::<BTreeSet<_>>();
        let made = if chosen == self.part.owners().collect::<BTreeSet<_>>() {
            None
        } else {
            Some(Box::new(self.retaining(&owners, operation)?.snapshot()))
        };
        Ok(held.get_or_init(|| made).as_deref().unwrap_or(self))
    }

    fn measured(&self, operation: &'static str) -> Result<&MassProperties> {
        let mass = match self.reads.mass.get() {
            Some(mass) => mass,
            None => {
                let result = self.part.mass_properties();
                self.check_measurement_context(operation)?;
                let made = match result {
                    Err(DomainError::Access(error)) => {
                        return Err(crate::topology::failed(operation, error));
                    }
                    value => value.map_err(|error| MassFailure(error.to_string())),
                };
                self.reads.mass.get_or_init(|| made)
            }
        };
        self.check_measurement_context(operation)?;
        mass.as_ref()
            .map_err(|e| crate::topology::failed(operation, e))
    }

    pub(crate) fn closedness(&self, operation: &'static str) -> Result<&Closedness> {
        self.check_measurement_context(operation)?;
        if let Some(held) = self.reads.closedness.get() {
            return Ok(held);
        }
        let counts = self.reads.closedness.get_or_init(|| {
            Closedness::of(self.part.faces().flat_map(|(_, face)| {
                face.loops()
                    .iter()
                    .flatten()
                    .map(|coedge| coedge.edge_key())
            }))
        });
        self.check_measurement_context(operation)?;
        Ok(counts)
    }

    fn closed_measured(&self, operation: &'static str) -> Result<&MassProperties> {
        if self.closedness(operation)?.other_than_twice != 0
            && self
                .part()
                .solid_shells()
                .map_err(|e| ModelError::kernel(operation, e.into(), &[]))?
                .is_empty()
        {
            return Err(ModelError::invalid(
                operation,
                "the part is not closed, so it has no volume",
            ));
        }
        self.measured(operation)
    }

    /// The volume of the bodies of the part's product, in cubic millimetres: 0 for an empty
    /// product.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the product has sheets or
    ///   wireframes but no bodies, or the bodies have an edge their faces do not use exactly
    ///   twice and no closed solid.
    /// - [`Failed`](ErrorKind::Failed) where the volume cannot be found.
    pub fn volume(&self) -> Result<f64> {
        let solids = self.solid_part("volume")?;
        Ok(solids.closed_measured("volume")?.volume)
    }

    /// Estimated integration, trim and placement uncertainty in the closed volume.
    pub(crate) fn volume_error(&self) -> Result<f64> {
        let solids = self.solid_part("volume")?;
        Ok(solids.closed_measured("volume")?.volume_error)
    }

    /// The total area of the part's faces, in square millimetres. An open part has an area too.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the area of a face cannot be found.
    pub fn area(&self) -> Result<f64> {
        Ok(self.product_part_for("area")?.measured("area")?.area)
    }

    /// The centre of mass of the bodies of the part's product, of uniform density.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the bodies have no volume, or as
    ///   for [`volume`](Self::volume).
    /// - [`Failed`](ErrorKind::Failed) where the centre cannot be found.
    pub fn centre(&self) -> Result<Point3> {
        self.solid_part("centre")?
            .closed_measured("centre")?
            .centre
            .ok_or_else(|| ModelError::invalid("centre", "the part has no volume"))
    }

    /// Whether every face's area and volume integrals agreed before halving ran out or stopped
    /// lowering their errors.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the integrals cannot be found.
    pub fn converged(&self) -> Result<bool> {
        Ok(self
            .product_part_for("converged")?
            .measured("converged")?
            .converged)
    }

    /// The box round the part's faces, wires and lone points. Each side of each face's box is moved
    /// in to the furthest point found on the face.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the part is empty.
    /// - [`Failed`](ErrorKind::Failed) where a face's or wire's box cannot be found.
    pub fn bounding_box(&self) -> Result<BoundingBox> {
        self.product_part_for("bounding_box")?.whole_bounds()
    }

    /// The box round all the part's owners, whether or not they are in its product.
    pub(crate) fn whole_bounds(&self) -> Result<BoundingBox> {
        self.check_measurement_context("bounding_box")?;
        let bounds = match self.reads.bounds.get() {
            Some(bounds) => bounds,
            None => {
                let made = self.compute_bounds()?;
                self.reads.bounds.get_or_init(|| made)
            }
        };
        self.check_measurement_context("bounding_box")?;
        Ok(*bounds)
    }

    fn compute_bounds(&self) -> Result<BoundingBox> {
        let other = self
            .part
            .shells()
            .filter_map(|(_, shell)| wire_or_point_bounds(&self.part, shell));
        self.part
            .faces()
            .map(|(key, _)| {
                let query = self
                    .part
                    .face(key)
                    .map_err(|e| crate::topology::failed("bounding_box", e))?;
                query
                    .tight_bounds()
                    .map(golf_core::geometry::typed::Bounds::raw)
                    .map(|b| BoundingBox {
                        min: b.min,
                        max: b.max,
                    })
                    .map_err(|e| crate::topology::failed("bounding_box", e))
            })
            .chain(other)
            .try_fold(None::<BoundingBox>, |all, b| {
                let b = b?;
                Ok(Some(all.map_or(b, |a| a.union(&b))))
            })?
            .ok_or_else(|| ModelError::invalid("bounding_box", "an empty part has no box"))
    }

    /// Every disagreement between the part's records, its marks' with its faces among them.
    pub fn validate(&self) -> Vec<Issue> {
        let issues = self.part.validate();
        let marks = self.part.validate_marks();
        issues
            .iter()
            .chain(&marks)
            .map(|i| {
                let mut issue = Issue::of(i);
                issue.entities = issue
                    .debug_record_keys
                    .iter()
                    .map(|&key| self.debug_entity_by_record_key(key))
                    .collect();
                issue
            })
            .collect()
    }

    /// Every issue [`validate`](Self::validate) gives, with a warning for each check that could not
    /// be made: a shell whose orientation, or a pair of boundaries whose separation, could not be
    /// checked.
    pub fn validate_with_warnings(&self) -> (Vec<Issue>, Vec<String>) {
        let (mut issues, shells) = self.part.validate_with_warnings();
        issues.extend(self.part.validate_marks());
        (
            issues
                .iter()
                .map(|i| {
                    let mut issue = Issue::of(i);
                    issue.entities = issue
                        .debug_record_keys
                        .iter()
                        .map(|&key| self.debug_entity_by_record_key(key))
                        .collect();
                    issue
                })
                .collect(),
            shells
                .into_iter()
                .map(|warning| match warning {
                    golf_core::part::ValidationWarning::Orientation(shell) => format!(
                        "The orientation of {} could not be checked.",
                        EntityId::from(shell)
                    ),
                    golf_core::part::ValidationWarning::Boundary(first, second) => format!(
                        "Boundary separation between {} and {} could not be checked.",
                        EntityId::from(first),
                        EntityId::from(second)
                    ),
                })
                .collect(),
        )
    }

    /// Whether [`validate`](Self::validate) finds no issue.
    pub fn is_valid(&self) -> bool {
        self.part.validate().is_empty() && self.part.validate_marks().is_empty()
    }

    /// How many solids the part is: its shells that face out, each with any voids inside it.
    pub fn num_solids(&self) -> usize {
        self.part
            .bodies()
            .filter(|(_, body)| {
                self.part
                    .shell_record(body.bounding)
                    .is_ok_and(|shell| shell.closed_by_face_uses())
            })
            .count()
    }

    /// How many sheets the part holds: connected face shells, open or closed, with no inside.
    pub fn num_sheets(&self) -> usize {
        self.part.sheets().count()
    }

    /// How many wireframes the part holds: wires and lone points.
    pub fn num_wireframes(&self) -> usize {
        self.part.wireframes().count()
    }

    /// Each solid as a new part of its own, with the voids inside it, keeping this part's ids,
    /// name and the marks of its faces. Each has the automatic product and no sketches or chains.
    /// This part does not change.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the part's solids cannot be read.
    pub fn solids(&self) -> Result<Vec<Self>> {
        let solids =
            golf_ops::solids(&self.part).map_err(|e| ModelError::kernel("solids", e, &[]))?;
        solids
            .iter()
            .map(|shells| self.extracted(shells, "solids"))
            .collect()
    }

    /// A fork of the part with only `shells`, the marks of their faces, the automatic product and
    /// no sketches or chains.
    pub(crate) fn extracted(&self, shells: &[ShellKey], operation: &'static str) -> Result<Part> {
        let mut kept = self.fork()?;
        kept.edit_session(operation, &[], |op| {
            golf_ops::retain_shells(op, shells)?;
            let part = op.part()?;
            let profiles = part.profiles().map(|(key, _)| key).collect::<Vec<_>>();
            let automatic = matches!(part.product(), Product::Automatic);
            if profiles.is_empty() && automatic {
                return Ok(());
            }
            let mut batch = op.batch()?;
            profiles
                .into_iter()
                .try_for_each(|key| batch.remove_profile(key))?;
            if !automatic {
                batch.set_product(Product::Automatic)?;
            }
            batch.materialize()?;
            Ok(())
        })?;
        Ok(kept)
    }

    /// How many faces the part has.
    pub fn num_faces(&self) -> usize {
        self.part.faces().count()
    }

    /// How many edges the part has.
    pub fn num_edges(&self) -> usize {
        self.part.edges().count()
    }

    /// How many vertices the part has.
    pub fn num_vertices(&self) -> usize {
        self.part.vertices().count()
    }

    /// Starts a kernel edit of this part, as a [`Operation`](golf_core::part::Operation).
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the part cannot be edited, such as a read-only snapshot.
    pub fn into_edit(self) -> Result<Operation> {
        self.part
            .into_edit()
            .map_err(|e| ModelError::kernel("edit", e.into(), &[]))
    }

    /// A read-only kernel part at this version.
    pub fn into_part(self) -> golf_core::part::Part {
        self.part.read_part()
    }

    /// A shared, read-only kernel part at this version.
    pub fn retained_part(&self) -> Arc<golf_core::part::Part> {
        Arc::new(self.part.read_part())
    }

    /// The part's bodies, in key order.
    pub fn bodies(&self) -> Vec<ModellingBody> {
        self.part
            .tracked()
            .map(|(key, id)| ModellingBody::restored(self.part.key(), key, id))
            .collect()
    }

    /// The body with this diagnostic record key in this exact revision.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) where the part has no body with that id.
    pub fn debug_body_by_record_key(&self, id: &EntityId) -> Result<ModellingBody> {
        let key = id
            .key(EntityKind::Body)
            .ok_or_else(|| Self::not_found(id))?;
        self.part.body(key).map_err(|_| Self::not_found(id))?;
        ModellingBody::new(&self.part, key)
    }

    /// The part's sheets, in key order.
    pub fn sheets(&self) -> Vec<ModellingSheet> {
        self.part
            .tracked()
            .map(|(key, id)| ModellingSheet::restored(self.part.key(), key, id))
            .collect()
    }

    /// The sheet with this diagnostic record key in this exact revision.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) where the part has no sheet with that id.
    pub fn debug_sheet_by_record_key(&self, id: &EntityId) -> Result<ModellingSheet> {
        let key = id
            .key(EntityKind::Sheet)
            .ok_or_else(|| Self::not_found(id))?;
        self.part.sheet(key).map_err(|_| Self::not_found(id))?;
        ModellingSheet::new(&self.part, key)
    }

    /// The part's wireframes, in key order.
    pub fn wireframes(&self) -> Vec<ModellingWireframe> {
        self.part
            .tracked()
            .map(|(key, id)| ModellingWireframe::restored(self.part.key(), key, id))
            .collect()
    }

    /// The wireframe with this diagnostic record key in this exact revision.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) where the part has no wireframe with that id.
    pub fn debug_wireframe_by_record_key(&self, id: &EntityId) -> Result<ModellingWireframe> {
        let key = id
            .key(EntityKind::Wireframe)
            .ok_or_else(|| Self::not_found(id))?;
        self.part.wireframe(key).map_err(|_| Self::not_found(id))?;
        ModellingWireframe::new(&self.part, key)
    }

    /// The part's faces, in key order.
    pub fn faces(&self) -> ShapeList<ModellingFace> {
        self.part
            .tracked()
            .map(|(key, id)| ModellingFace::restored(self.part.key(), key, id))
            .collect()
    }

    /// The part's edges, in key order.
    pub fn edges(&self) -> ShapeList<ModellingEdge> {
        self.part
            .tracked()
            .map(|(key, id)| ModellingEdge::restored(self.part.key(), key, id))
            .collect()
    }

    /// The part's vertices, in key order.
    pub fn vertices(&self) -> ShapeList<ModellingVertex> {
        self.part
            .tracked()
            .map(|(key, id)| ModellingVertex::restored(self.part.key(), key, id))
            .collect()
    }

    fn not_found(id: &EntityId) -> ModelError {
        ModelError::new(
            ErrorKind::NotFound,
            "lookup",
            format!("the part has no {id}"),
        )
        .with_entities([*id])
    }

    /// The face with this diagnostic record key in this exact revision.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) where the part has no face with that id.
    pub fn debug_face_by_record_key(&self, id: &EntityId) -> Result<ModellingFace> {
        let key = id
            .key(EntityKind::Face)
            .ok_or_else(|| Self::not_found(id))?;
        self.part
            .face_record(key)
            .map_err(|_| Self::not_found(id))?;
        ModellingFace::new(&self.part, key)
    }

    /// The edge with this diagnostic record key in this exact revision.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) where the part has no edge with that id.
    pub fn debug_edge_by_record_key(&self, id: &EntityId) -> Result<ModellingEdge> {
        let key = id
            .key(EntityKind::Edge)
            .ok_or_else(|| Self::not_found(id))?;
        self.part
            .edge_record(key)
            .map_err(|_| Self::not_found(id))?;
        ModellingEdge::new(&self.part, key)
    }

    /// The vertex with this diagnostic record key in this exact revision.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) where the part has no vertex with that id.
    pub fn debug_vertex_by_record_key(&self, id: &EntityId) -> Result<ModellingVertex> {
        let key = id
            .key(EntityKind::Vertex)
            .ok_or_else(|| Self::not_found(id))?;
        self.part.vertex(key).map_err(|_| Self::not_found(id))?;
        ModellingVertex::new(&self.part, key)
    }

    pub(crate) fn operation_record(&self) -> Option<&OperationRecord> {
        self.record.as_deref()
    }

    /// What the edit that made this version did, or `None` where the part has no operation record:
    /// a part made by [`from_part`](Self::from_part), [`fork`](Self::fork) or
    /// [`mirror_by`](Self::mirror_by). A colour edit records the face it changes under its own id.
    pub fn debug_record(&self) -> Option<Record> {
        let r = self.operation_record()?;
        let record_id = |revision, entity| match entity {
            golf_core::part::Entity::Profile(key)
                if if revision == r.output {
                    self.part()
                        .profile(key)
                        .is_ok_and(|profile| profile.kind == golf_core::part::ProfileKind::Chain)
                } else {
                    r.chain_inputs.contains(&golf_core::part::EntityIdentity {
                        part: revision,
                        key: entity,
                    })
                } =>
            {
                EntityId::of(EntityKind::Chain, key)
            }
            _ => entity.into(),
        };
        let ids = |revision, records: &[golf_core::part::Entity]| {
            records
                .iter()
                .map(|&entity| record_id(revision, entity))
                .collect()
        };
        let handles = |records: &[golf_core::part::Entity]| {
            records
                .iter()
                .map(|&record| crate::edits::edit_handle(self, record))
                .collect()
        };
        Some(Record {
            input: r.input,
            output: r.output,
            made_handles: handles(&r.made),
            changed_handles: handles(&r.changed),
            body_operands: r.body_operands(|result, part, from| RecordSource {
                entity: golf_core::part::Entity::Body(result).into(),
                part,
                from: golf_core::part::Entity::Body(from).into(),
            }),
            made_keys: ids(r.output, &r.made),
            changed_keys: ids(r.output, &r.changed),
            removed_keys: ids(r.input, &r.removed),
            sources: r
                .sources
                .iter()
                .map(|(entity, s)| RecordSource {
                    entity: record_id(r.output, *entity),
                    part: s.part,
                    from: record_id(s.part, s.key),
                })
                .collect(),
            dropped_marks: r
                .dropped_marks
                .iter()
                .map(|d| {
                    let source = RecordSource {
                        entity: d.face.key.into(),
                        part: d.face.part,
                        from: d.face.key.into(),
                    };
                    (source, d.count)
                })
                .collect(),
            dropped_threads: r
                .dropped_threads
                .iter()
                .map(|thread| RecordSource {
                    entity: thread.key.into(),
                    part: thread.part,
                    from: thread.key.into(),
                })
                .collect(),
            made_threads: r
                .made_threads
                .iter()
                .map(|(made, from)| RecordSource {
                    entity: record_id(r.output, golf_core::part::Entity::Thread(*made)),
                    part: from.part,
                    from: record_id(from.part, from.key),
                })
                .collect(),
        })
    }

    /// The colour each face without its own shows.
    pub fn colour(&self) -> Option<Colour> {
        self.part.colour()
    }

    /// Changes the colour that each face without its own colour shows; `None` removes it. Every
    /// entity keeps its id, and the record lists no entities.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where this part is a read-only snapshot.
    pub fn set_colour(&mut self, colour: Option<Colour>) -> Result<()> {
        self.edit_metadata("set_colour", &[], |batch| batch.set_colour(colour))
    }

    /// Changes the colour of one face; `None` makes it show the part's colour. The face keeps its
    /// id, and the record lists it as changed.
    ///
    /// # Errors
    ///
    /// - [`WrongPart`](ErrorKind::WrongPart) where `face` is of another part.
    /// - [`NotFound`](ErrorKind::NotFound) where this part no longer has `face`.
    pub fn set_face_colour(&mut self, face: &ModellingFace, colour: Option<Colour>) -> Result<()> {
        let key = face.key_at(self, "set_face_colour")?;
        self.edit_metadata("set_face_colour", &[face.debug_record_key()], |batch| {
            let reference = batch.face(key)?;
            batch.set_face_colour(reference, colour)
        })
    }

    pub(crate) fn edit_metadata(
        &mut self,
        name: &'static str,
        inputs: &[EntityId],
        command: impl FnOnce(
            &mut golf_core::part::Batch<'_>,
        ) -> std::result::Result<(), golf_core::part::OperationError>,
    ) -> Result<()> {
        self.edit_session(name, inputs, |operation| {
            let mut batch = operation.batch()?;
            command(&mut batch)?;
            batch.materialize()?;
            Ok(())
        })
    }

    /// A new, independent part to edit, with this part's ids and measured values and no operation
    /// record. Edits of either part do not change the other.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the kernel cannot fork the part.
    pub fn fork(&self) -> Result<Self> {
        let part = self
            .part
            .fork()
            .and_then(|(part, _)| golf_core::part::CommittedPart::new(part))
            .map_err(|error| ModelError::kernel("fork", error.into(), &[]))?;
        Ok(Self {
            part,
            record: None,
            reads: self.reads.clone(),
        })
    }

    /// [`fork`](Self::fork) as one load of a saved model gives this part: handles saved with the
    /// part name the same entities in the copy, without `resolve`.
    ///
    /// # Errors
    ///
    /// The errors of [`fork`](Self::fork).
    pub fn fork_loaded(&self) -> Result<Self> {
        let part = self
            .part
            .fork_loaded()
            .and_then(|(part, _)| golf_core::part::CommittedPart::new(part))
            .map_err(|error| ModelError::kernel("fork", error.into(), &[]))?;
        Ok(Self {
            part,
            record: None,
            reads: self.reads.clone(),
        })
    }

    /// Edits an independent branch and attributes its input entities to this part.
    pub(crate) fn edit_fork<T>(&self, edit: impl FnOnce(&mut Self) -> Result<T>) -> Result<Self> {
        let (part, mut revisions) = self
            .part
            .fork()
            .map_err(|error| ModelError::kernel("fork", error.into(), &[]))?;
        let fork_key = part.key();
        let mut result = Self::of(part, None)?;
        edit(&mut result).map_err(|error| error.on_operand(0, self.part()))?;
        if let Some(report) = result.record.as_mut().map(Arc::make_mut) {
            revisions
                .then(&report.revisions)
                .map_err(|error| ModelError::kernel("fork", error.into(), &[]))?;
            report.revisions = revisions;
            report.input = self.part.key();
            let input = report.input;
            report
                .sources
                .iter_mut()
                .filter(|(_, source)| source.part == fork_key)
                .for_each(|(_, source)| source.part = input);
            for row in &mut report.dropped_marks {
                if row.face.part == fork_key {
                    row.face.part = input;
                }
            }
            for thread in &mut report.dropped_threads {
                if thread.part == fork_key {
                    thread.part = input;
                }
            }
            for (_, from) in &mut report.made_threads {
                if from.part == fork_key {
                    from.part = input;
                }
            }
            for tolerance in &mut report.tolerances {
                if tolerance.target.part == fork_key {
                    tolerance.target.part = input;
                }
            }
            report.chain_inputs = std::mem::take(&mut report.chain_inputs)
                .into_iter()
                .map(|mut source| {
                    if source.part == fork_key {
                        source.part = input;
                    }
                    source
                })
                .collect();
            report.sources.sort();
            report.sources.dedup();
            for row in report.body_sources.values_mut() {
                for (part, _) in row.targets.iter_mut().chain(&mut row.tools) {
                    if *part == fork_key {
                        *part = input;
                    }
                }
            }
        }
        Ok(result)
    }

    /// Moves the part by `location`, which keeps every entity id. A move by the identity changes
    /// nothing: the part keeps its version and record.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where this part is a read-only snapshot.
    pub fn move_by(&mut self, location: &Location) -> Result<()> {
        if location.pose() == golf_spaces::Rigid::IDENTITY {
            return Ok(());
        }
        self.edit_session("move_by", &[], |op| {
            op.move_by(location.pose().raw())?;
            Ok(())
        })
    }

    /// Moves the whole part so that the box round all its owners, in its product or not, is placed
    /// against the origin as `align` says along x, y and z; `None` leaves that axis as it is.
    ///
    /// # Errors
    ///
    /// The errors of [`bounding_box`](Self::bounding_box) and [`move_by`](Self::move_by).
    pub fn align(&mut self, align: [Option<Align>; 3]) -> Result<()> {
        let b = self.whole_bounds()?;
        let [x, y, z] = align_offset(b.min.to_array(), b.max.to_array(), align);
        self.move_by(&Location::translation(x, y, z)?)
    }

    /// A new, independent copy of the part moved by each of `locations`, in order.
    ///
    /// # Errors
    ///
    /// The errors of [`fork`](Self::fork) and [`move_by`](Self::move_by).
    pub fn placed_at(&self, locations: &[Location]) -> Result<Vec<Self>> {
        locations
            .iter()
            .map(|location| {
                let mut placed = self.fork()?;
                placed.move_by(location)?;
                Ok(placed)
            })
            .collect()
    }

    fn boolean(
        &mut self,
        operation: &'static str,
        tools: &[&golf_core::part::Part],
        op: BooleanOp,
    ) -> Result<crate::BooleanEdit> {
        if tools.is_empty() {
            return Ok(crate::BooleanEdit::default());
        }
        let changes = self
            .edit_tracked(operation, &[], |edit| {
                golf_ops::apply_booleans(edit, tools, op)
            })
            .map_err(|e| {
                tools
                    .iter()
                    .enumerate()
                    .fold(e, |e, (i, tool)| e.on_operand(i + 1, tool))
            })?;
        let sources = tools.iter().map(|part| part.key()).collect();
        Ok(crate::BooleanEdit::new(self, changes, &sources))
    }

    pub(crate) fn edit_session(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        stage: impl FnOnce(&mut Operation) -> Result<(), OpError>,
    ) -> Result<()> {
        let before = self.part.annotated().then(|| self.part.read_part());
        let record = self
            .part
            .edit_with_report(|op| {
                stage(op)?;
                match &before {
                    Some(before) => golf_ops::settle(op, &[before]),
                    None => golf_ops::settle(op, &[]),
                }
            })
            .map_err(|error| {
                ModelError::kernel(operation, error, inputs).on_operand(0, self.part())
            })?;
        if record.input != record.output {
            self.reads = Arc::default();
        }
        self.record = Some(Arc::new(record));
        Ok(())
    }

    /// Replaces this part with the space inside either part. `other` does not change.
    ///
    /// A result whose only issue is shells that touch, cross or have the wrong containment is kept;
    /// [`validate`](Self::validate) lists those issues.
    ///
    /// # Errors
    ///
    /// - [`Unsupported`](ErrorKind::Unsupported) where the kernel does not handle the input, such
    ///   as mesh faces.
    /// - [`Failed`](ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn fuse(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        self.boolean("fuse", &[other.part()], BooleanOp::Fuse)
    }

    /// Replaces this part with the space inside it and outside `other`. `other` does not change.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse`](Self::fuse).
    pub fn cut(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        self.boolean("cut", &[other.part()], BooleanOp::Cut)
    }

    /// Replaces this part with the space inside both parts. `other` does not change.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse`](Self::fuse).
    pub fn intersect(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        self.boolean("intersect", &[other.part()], BooleanOp::Common)
    }

    /// Replaces this part with the space inside exactly one of the parts: this part less `other`,
    /// and `other` less this part, as solids of their own.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse`](Self::fuse).
    pub fn exclusive_or(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        let (reverse, cut) = golf_ops::reverse_cut(self.part(), other.part())
            .map_err(|error| ModelError::kernel("exclusive_or", error, &[]))?;
        let changes = self.edit_tracked("exclusive_or", &[], |edit| {
            golf_ops::apply_exclusive_or(edit, other.part(), &reverse, &cut)
        })?;
        Ok(crate::BooleanEdit::new(
            self,
            changes,
            &[other.part().key()].into(),
        ))
    }

    /// Replaces this part's solids with sheets of its faces that the Boolean `op` with `tool`
    /// keeps, cut where `tool`'s faces cross them, without `tool`'s faces.
    ///
    /// Returns the sheets, each a set of faces joined through edges or vertices. There are none
    /// where `op` keeps no face of the part, which leaves the part empty.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](ErrorKind::Unsupported) where either part holds sheets, wires or mesh faces,
    /// and the errors of [`fuse`](Self::fuse).
    pub fn cookie_cut(&mut self, tool: &Part, op: Combine) -> Result<crate::CookieCut> {
        let op = match op {
            Combine::Fuse => BooleanOp::Fuse,
            Combine::Cut => BooleanOp::Cut,
            Combine::Intersect => BooleanOp::Common,
        };
        let mut sheets = Vec::new();
        let changes = self.edit_tracked("cookie_cut", &[], |edit| {
            sheets = golf_ops::apply_cookie_cut(edit, tool.part(), op)?;
            Ok(())
        })?;
        let sheets = sheets
            .into_iter()
            .map(|key| ModellingSheet::new(&self.part, key))
            .collect::<Result<_>>()?;
        Ok(crate::CookieCut { changes, sheets })
    }

    /// A new part of this part less `other`, what they share, and `other` less this part, each a
    /// solid of its own, with the pairs of their faces that lie on each other. Neither part
    /// changes.
    ///
    /// Where `other` holds only sheets, the pieces are this part's solids cut by them, and
    /// [`Pieces::sheets`] the parts of the sheets outside it.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse`](Self::fuse).
    pub fn pieces(&self, other: &Part) -> Result<Pieces> {
        let built = golf_ops::pieces(self.part(), other.part())
            .map_err(|error| ModelError::kernel("pieces", error, &[]))?;
        Self::pieces_of(built)
    }

    /// A new part of this part with copies of `faces`, `edges` and `vertices` moved `distance`
    /// millimetres along `direction`, each sweeping a new owner beside the part.
    ///
    /// - Each face sweeps a solid; a face moved along its own plane sweeps a sheet in it.
    /// - Each edge sweeps a sheet; an edge moved along its own line sweeps a wireframe line. A
    ///   helix sweeps exactly: an extrusion of its projection across `direction`, or a piece of its
    ///   cylinder moved along its axis. An edge that is not a line, an arc of a circle or an
    ///   ellipse, a spline or a helix sweeps a spline fitted within its tolerance.
    /// - Each vertex sweeps a wireframe line.
    ///
    /// Each face's solid is a piece of its own, split where it overlaps another's or this part's
    /// solids, as [`pieces`](Self::pieces) splits two parts. A face of a sheet is replaced by what
    /// it sweeps. This part does not change; [`sweep_entities`](golf_ops::sweep_entities) makes the
    /// result.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `direction` is zero.
    /// - [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where an entity
    ///   is not of this part.
    /// - [`Unsupported`](ErrorKind::Unsupported) where a face is not flat with edges that are
    ///   lines, arcs of circles or ellipses, or splines, or faces are swept of a part whose owners
    ///   are not all solids or all sheets.
    pub fn extrude_entities(
        &self,
        faces: &[ModellingFace],
        edges: &[ModellingEdge],
        vertices: &[ModellingVertex],
        direction: Vector3,
        distance: f64,
    ) -> Result<Pieces> {
        const OPERATION: &str = "extrude_entities";
        let direction = Axis::new(Point3::ZERO, direction)
            .map_err(|e| ModelError::geometry(e).during(OPERATION))?
            .direction();
        self.sweep_entities(
            OPERATION,
            (faces, edges, vertices),
            golf_ops::Motion::Translate(direction * distance),
        )
    }

    /// A new part of this part with copies of `faces`, `edges` and `vertices` turned `angle`
    /// degrees about `axis`, each sweeping a new owner beside the part.
    ///
    /// A positive angle turns anticlockwise looking against the axis's direction; 360 or more turns
    /// all the way round.
    ///
    /// - Each face sweeps a solid; a face turned about its own normal sweeps a sheet in its plane.
    /// - Each edge sweeps a sheet; an edge skew to the axis sweeps part of a hyperboloid, and a
    ///   helix turned about its own axis a piece of its cylinder. A helix turned about another axis,
    ///   and an edge that is not a line, an arc of a circle or an ellipse or a spline, sweeps a
    ///   spline fitted within its tolerance.
    /// - Each vertex sweeps a wireframe arc, or a point where it is on the axis.
    ///
    /// The pieces are split and listed as [`extrude_entities`](Self::extrude_entities) gives them.
    /// This part does not change.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `angle` is zero or not finite.
    /// - [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where an entity
    ///   is not of this part.
    /// - [`Unsupported`](ErrorKind::Unsupported) where [`extrude_entities`](Self::extrude_entities)
    ///   refuses the entities, or an arc across an axis through its centre turns more than 180
    ///   degrees.
    pub fn revolve_entities(
        &self,
        faces: &[ModellingFace],
        edges: &[ModellingEdge],
        vertices: &[ModellingVertex],
        axis: &Axis,
        angle: f64,
    ) -> Result<Pieces> {
        self.sweep_entities(
            "revolve_entities",
            (faces, edges, vertices),
            golf_ops::Motion::Turn {
                origin: axis.origin(),
                direction: axis.direction(),
                angle: angle.to_radians(),
            },
        )
    }

    fn sweep_entities(
        &self,
        operation: &'static str,
        (faces, edges, vertices): (&[ModellingFace], &[ModellingEdge], &[ModellingVertex]),
        motion: golf_ops::Motion,
    ) -> Result<Pieces> {
        let (faces, face_ids) = self.face_keys(operation, faces)?;
        let (edges, edge_ids) = expanded(
            operation,
            edges
                .iter()
                .map(|edge| ((*edge).into(), edge.keys_at(self, operation))),
        )?;
        let (vertices, vertex_ids) = expanded(
            operation,
            vertices
                .iter()
                .map(|vertex| ((*vertex).into(), vertex.keys_at(self, operation))),
        )?;
        let ids = [face_ids, edge_ids, vertex_ids].concat();
        let entities = golf_ops::Entities {
            faces,
            edges,
            vertices,
        };
        let built = golf_ops::sweep_entities(self.part(), &entities, motion)
            .map_err(|error| ModelError::kernel(operation, error, &ids))?;
        Self::pieces_of(built)
    }

    fn pieces_of(built: golf_ops::Pieces) -> Result<Pieces> {
        let part = Self::of(built.part, Some(built.record))?;
        let at = &part.part;
        Ok(Pieces {
            pieces: built
                .pieces
                .iter()
                .map(|piece| {
                    Ok(Piece {
                        body: ModellingBody::new(at, piece.body)?,
                        in_target: piece.in_target,
                        in_tool: piece.in_tool,
                    })
                })
                .collect::<Result<_>>()?,
            shared: built
                .shared
                .iter()
                .map(|pair| {
                    Ok(SharedFaces {
                        a: ModellingFace::new(at, pair.a)?,
                        b: ModellingFace::new(at, pair.b)?,
                    })
                })
                .collect::<Result<_>>()?,
            sheets: built
                .sheets
                .iter()
                .map(|&key| ModellingSheet::new(at, key))
                .collect::<Result<_>>()?,
            part,
        })
    }

    /// Replaces this part's sheets with the area inside either part's sheets: one sheet of one face
    /// for each separate area, in the plane of the first sheet face, facing as it does. Solids stay
    /// as they are.
    ///
    /// # Errors
    ///
    /// - [`Unsupported`](ErrorKind::Unsupported) where the faces of both parts' sheets do not all
    ///   lie in one plane.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where either part has no sheet.
    pub fn fuse_sheets(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        self.combine_sheets("fuse_sheets", other, golf_sketch::Combine::Fuse)
    }

    /// Replaces this part's sheets with the area inside them and outside `other`'s sheets, as
    /// [`fuse_sheets`](Self::fuse_sheets) makes it.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse_sheets`](Self::fuse_sheets).
    pub fn cut_sheets(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        self.combine_sheets("cut_sheets", other, golf_sketch::Combine::Cut)
    }

    /// Replaces this part's sheets with the area inside both parts' sheets, as
    /// [`fuse_sheets`](Self::fuse_sheets) makes it.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse_sheets`](Self::fuse_sheets).
    pub fn intersect_sheets(&mut self, other: &Part) -> Result<crate::BooleanEdit> {
        self.combine_sheets("intersect_sheets", other, golf_sketch::Combine::Intersect)
    }

    fn combine_sheets(
        &mut self,
        operation: &'static str,
        other: &Part,
        op: golf_sketch::Combine,
    ) -> Result<crate::BooleanEdit> {
        let changes = self.edit_tracked(operation, &[], |edit| {
            golf_ops::apply_combine_sheets(edit, other.part(), op, crate::sketch::JOIN)
        })?;
        Ok(crate::BooleanEdit::new(
            self,
            changes,
            &[other.part().key()].into(),
        ))
    }

    /// A new part of the space inside this part placed at `location` and outside `other` placed at
    /// `other_location`. Neither part changes.
    ///
    /// # Errors
    ///
    /// The errors of [`cut`](Self::cut).
    pub fn difference_at(
        &self,
        location: &Location,
        other: &Part,
        other_location: &Location,
    ) -> Result<Self> {
        self.boolean_in_frames(
            "difference_at",
            location,
            other,
            other_location,
            BooleanOp::Cut,
        )
    }

    /// A new part of the space inside both this part placed at `location` and `other` placed at
    /// `other_location`. Neither part changes.
    ///
    /// # Errors
    ///
    /// The errors of [`intersect`](Self::intersect).
    pub fn intersection_at(
        &self,
        location: &Location,
        other: &Part,
        other_location: &Location,
    ) -> Result<Self> {
        self.boolean_in_frames(
            "intersection_at",
            location,
            other,
            other_location,
            BooleanOp::Common,
        )
    }

    fn boolean_in_frames(
        &self,
        operation: &'static str,
        location: &Location,
        other: &Part,
        other_location: &Location,
        op: BooleanOp,
    ) -> Result<Self> {
        golf_ops::named_boolean_in_frames(
            &self.part,
            *location.pose().raw(),
            &other.part,
            *other_location.pose().raw(),
            op,
            self.name(),
        )
        .map_err(|error| ModelError::kernel(operation, error, &[]))
        .and_then(|(part, report, _)| Self::of(part, Some(report)))
    }

    fn booleans<'a>(
        &mut self,
        operation: &'static str,
        others: impl IntoIterator<Item = &'a Part>,
        op: BooleanOp,
    ) -> Result<crate::BooleanEdit> {
        let tools = others.into_iter().map(Part::part).collect::<Vec<_>>();
        self.boolean(operation, &tools, op)
    }

    /// Replaces this part with the space inside it or any of `others`.
    ///
    /// # Errors
    ///
    /// The errors of [`fuse`](Self::fuse).
    pub fn fuse_all<'a>(
        &mut self,
        others: impl IntoIterator<Item = &'a Part>,
    ) -> Result<crate::BooleanEdit> {
        self.booleans("fuse_all", others, BooleanOp::Fuse)
    }

    /// Replaces this part with the space inside it and outside every one of `others`.
    ///
    /// # Errors
    ///
    /// The errors of [`cut`](Self::cut).
    pub fn cut_all<'a>(
        &mut self,
        others: impl IntoIterator<Item = &'a Part>,
    ) -> Result<crate::BooleanEdit> {
        self.booleans("cut_all", others, BooleanOp::Cut)
    }

    /// A new part of the space inside any of `parts`, the first fused with each of the rest. No
    /// part changes.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where `parts` is empty, and the errors of
    /// [`fuse`](Self::fuse).
    pub fn union(parts: &[&Self]) -> Result<Self> {
        let (first, rest) = parts
            .split_first()
            .ok_or_else(|| ModelError::invalid("union", "no parts given"))?;
        first.edit_fork(|branch| branch.fuse_all(rest.iter().copied()))
    }

    /// A new part of the sheets that every face of `parts` sews into, with edges and vertices
    /// within `tolerance` of each other made one, as [`sew`](golf_ops::sew) makes it. No part
    /// changes.
    ///
    /// An edge on one face is first split at each vertex within `tolerance` of a point inside it,
    /// so a face's side that meets the middle of another face's edge joins it. `tolerance` is a
    /// [`Tolerance`](golf_spaces::Tolerance) or a number of millimetres;
    /// [`Tolerance::Default`](golf_spaces::Tolerance::Default) lets golf pick it from its base
    /// tolerance and the parts' size.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where there are no faces, the tolerance is
    /// not positive and finite, or an edge would have more than two faces.
    pub fn sew(parts: &[&Self], tolerance: impl golf_spaces::IntoTolerance) -> Result<Self> {
        Self::made("sew", golf_ops::sew(&Self::faces_of(parts), tolerance))
    }

    /// A new part of the sheets that the faces of `parts` sew into, as [`sew`](Self::sew) makes it,
    /// with only listed vertices and edges joined, as [`sew_limited`](golf_ops::sew_limited) does.
    ///
    /// Two vertices join only if one of them is in `vertices`, and two edges only if one of them is
    /// in `edges`. A vertex or edge that joins a listed one is listed from then on. Only an edge in
    /// `edges` is split at a vertex on it. Listing every vertex and edge of `parts` gives what
    /// [`sew`](Self::sew) gives.
    ///
    /// # Errors
    ///
    /// [`WrongPart`](ErrorKind::WrongPart) where a vertex or edge is of none of `parts`, and the
    /// errors of [`sew`](Self::sew).
    pub fn sew_limited(
        parts: &[&Self],
        tolerance: impl golf_spaces::IntoTolerance,
        vertices: &[ModellingVertex],
        edges: &[ModellingEdge],
    ) -> Result<Self> {
        const OPERATION: &str = "sew_limited";
        fn keyed<T: crate::Shape + Into<crate::EntityHandle>, K>(
            parts: &[&Part],
            shapes: &[T],
            key: impl Fn(&T, &Part) -> Result<K>,
        ) -> Result<Vec<(golf_core::part::PartKey, K)>> {
            shapes
                .iter()
                .map(|shape| {
                    let part = parts
                        .iter()
                        .find(|part| shape.check(part, OPERATION).is_ok())
                        .ok_or_else(|| {
                            let handle = shape.clone().into();
                            let mut error = ModelError::new(
                                ErrorKind::WrongPart,
                                OPERATION,
                                format!(
                                    "{} is of none of the parts sewn",
                                    handle.stable_entity_id()
                                ),
                            )
                            .selection(handle);
                            error.operand_indices.fill(None);
                            error
                        })?;
                    Ok((part.part().key(), key(shape, part)?))
                })
                .collect()
        }
        let limits = golf_ops::SewLimits {
            vertices: Some(keyed(parts, vertices, |vertex, part| {
                vertex.key_at(part, OPERATION)
            })?),
            edges: Some(keyed(parts, edges, |edge, part| {
                edge.key_at(part, OPERATION)
            })?),
        };
        Self::made(
            OPERATION,
            golf_ops::sew_limited(&Self::faces_of(parts), tolerance, &limits),
        )
    }

    /// A new part of the solids that every face of `parts` sews into: [`sew`](Self::sew)'s sheets,
    /// each made a solid.
    ///
    /// # Errors
    ///
    /// [`Opened`](ErrorKind::Opened) where a sheet is open; the error's
    /// [`opened`](crate::ModelError::opened) holds the result with its open sheets as sheets.
    /// Otherwise the errors of [`sew`](Self::sew).
    pub fn sew_solid(parts: &[&Self], tolerance: impl golf_spaces::IntoTolerance) -> Result<Self> {
        Self::made(
            "sew_solid",
            golf_ops::sew_solid(&Self::faces_of(parts), tolerance),
        )
    }

    /// Every face of `parts`, with its part.
    fn faces_of<'p>(parts: &[&'p Self]) -> Vec<(&'p golf_core::part::Part, FaceKey)> {
        parts
            .iter()
            .flat_map(|part| {
                let part = part.part();
                part.faces().map(move |(face, _)| (part, face))
            })
            .collect()
    }

    /// A new part of the space inside `first` and outside every part of `tools`. No part changes.
    ///
    /// # Errors
    ///
    /// The errors of [`cut`](Self::cut).
    pub fn difference(first: &Self, tools: &[&Self]) -> Result<Self> {
        first.edit_fork(|branch| branch.cut_all(tools.iter().copied()))
    }

    /// A new part of the space inside both parts. No part changes.
    ///
    /// # Errors
    ///
    /// The errors of [`intersect`](Self::intersect).
    pub fn intersection(first: &Self, second: &Self) -> Result<Self> {
        first.edit_fork(|branch| branch.intersect(second))
    }

    pub(crate) fn edge_keys(
        &self,
        operation: &'static str,
        edges: &[ModellingEdge],
    ) -> Result<(Vec<EdgeKey>, Vec<EntityId>)> {
        if edges.is_empty() {
            return Err(ModelError::invalid(operation, "no edges given"));
        }
        expanded(
            operation,
            edges
                .iter()
                .map(|edge| ((*edge).into(), edge.keys_at(self, operation))),
        )
    }

    pub(crate) fn face_keys(
        &self,
        operation: &'static str,
        faces: &[ModellingFace],
    ) -> Result<(Vec<FaceKey>, Vec<EntityId>)> {
        expanded(
            operation,
            faces
                .iter()
                .map(|face| ((*face).into(), face.keys_at(self, operation))),
        )
    }

    /// Replaces this part with one whose `edges` are rounded to `radius` millimetres.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `edges` is empty or `radius` is not
    ///   positive.
    /// - [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where an edge is
    ///   not of this part.
    /// - [`Unsupported`](ErrorKind::Unsupported) where the kernel cannot round the faces at an
    ///   edge.
    /// - [`Failed`](ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn fillet(&mut self, edges: &[ModellingEdge], radius: f64) -> Result<crate::EdgeTreatment> {
        let (keys, ids) = self.edge_keys("fillet", edges)?;
        self.edge_treatment("fillet", &ids, |b| golf_ops::apply_fillet(b, &keys, radius))
    }

    /// Replaces this part with one whose `edges` are rounded by a radius that changes linearly from
    /// `start_radius` at each edge's start to `end_radius` at its end, in millimetres.
    ///
    /// An edge's start is the first of [`ModellingEdge::ends`]. Equal radii round the edges as
    /// [`fillet`](Self::fillet) does. With different radii, each edge must be at vertices that no
    /// other edge shares, and be a line between two planes ending at vertices of three planes, or an
    /// arc in a plane beside a cylinder or cone about its axis, ending on planes square to it.
    ///
    /// # Errors
    ///
    /// The errors of [`fillet`](Self::fillet).
    pub fn fillet_varying(
        &mut self,
        edges: &[ModellingEdge],
        start_radius: f64,
        end_radius: f64,
    ) -> Result<crate::EdgeTreatment> {
        let (keys, ids) = self.edge_keys("fillet_varying", edges)?;
        let pairs = keys
            .into_iter()
            .map(|k| (k, [start_radius, end_radius]))
            .collect::<Vec<_>>();
        self.edge_treatment("fillet_varying", &ids, |b| {
            golf_ops::apply_fillet_linear(b, &pairs)
        })
    }

    /// Replaces this part with one whose `edges` are rounded by a radius that follows a B-spline
    /// law along each edge.
    ///
    /// - `radii` are the law's control values, in millimetres.
    /// - `knots` are its clamped knots, of degree 1 to 3. The first knot is at the edge's start,
    ///   the first of [`ModellingEdge::ends`], the last at its end, in proportion to length
    ///   between.
    ///
    /// Equal radii round the edges as [`fillet`](Self::fillet) does. Otherwise each edge must be a
    /// line between two planes, ending at vertices of three planes that no other edge shares, or
    /// be in a chain of lines and arcs on a plane that meet tangentially, each beside a plane or a
    /// cylinder or cone about the arc's axis, whose open ends are on planes square to it. Along a
    /// chain each section square to an edge is the arc of the law's radius there. Where two edges'
    /// radii differ at the vertex they share, a plane face between their two sections joins them.
    ///
    /// # Errors
    ///
    /// The errors of [`fillet`](Self::fillet), and [`InvalidArgument`](ErrorKind::InvalidArgument)
    /// where `knots` and `radii` do not make a law.
    pub fn fillet_law(
        &mut self,
        edges: &[ModellingEdge],
        knots: &[f64],
        radii: &[f64],
    ) -> Result<crate::EdgeTreatment> {
        let (keys, ids) = self.edge_keys("fillet_law", edges)?;
        let law = golf_ops::RadiusLaw {
            knots: knots.to_vec(),
            radii: radii.to_vec(),
        };
        self.edge_treatment("fillet_law", &ids, |b| {
            golf_ops::apply_fillet_law(b, &keys, &law)
        })
    }

    /// Replaces this part with one whose `edges` are bevelled back along each face by a distance,
    /// in millimetres, that follows a B-spline law along each edge.
    ///
    /// `knots` and the control `distances` are taken as [`fillet_law`](Self::fillet_law) takes its
    /// knots and radii. Equal distances bevel the edges as [`chamfer`](Self::chamfer) does.
    /// Otherwise each edge must be a line between two planes whose end faces are square to it,
    /// ending at vertices of three planes that no other edge shares, or be in a chain that
    /// [`fillet_law`](Self::fillet_law) takes, each section square to an edge the line between the
    /// points its distances back.
    ///
    /// # Errors
    ///
    /// The errors of [`fillet_law`](Self::fillet_law).
    pub fn chamfer_law(
        &mut self,
        edges: &[ModellingEdge],
        knots: &[f64],
        distances: &[f64],
    ) -> Result<crate::EdgeTreatment> {
        let (keys, ids) = self.edge_keys("chamfer_law", edges)?;
        let law = golf_ops::RadiusLaw {
            knots: knots.to_vec(),
            radii: distances.to_vec(),
        };
        self.edge_treatment("chamfer_law", &ids, |b| {
            golf_ops::apply_chamfer_law(b, &keys, &law)
        })
    }

    /// Replaces this part with one whose `edges` are rounded to `radius` millimetres by Boolean
    /// cuts, for edges that [`fillet`](Self::fillet) cannot round.
    ///
    /// # Errors
    ///
    /// The errors of [`fillet`](Self::fillet).
    pub fn fillet_cut(
        &mut self,
        edges: &[ModellingEdge],
        radius: f64,
    ) -> Result<crate::EdgeTreatment> {
        let (keys, ids) = self.edge_keys("fillet_cut", edges)?;
        self.edge_treatment("fillet_cut", &ids, |part| {
            golf_ops::apply_fillet_cut(part, &keys, radius)
        })
    }

    /// Replaces this part with one whose `edges` are bevelled back `distance` millimetres along
    /// each face.
    ///
    /// # Errors
    ///
    /// The errors of [`fillet`](Self::fillet).
    pub fn chamfer(
        &mut self,
        edges: &[ModellingEdge],
        distance: f64,
    ) -> Result<crate::EdgeTreatment> {
        let (keys, ids) = self.edge_keys("chamfer", edges)?;
        self.edge_treatment("chamfer", &ids, |b| {
            golf_ops::apply_chamfer(b, &keys, distance)
        })
    }

    /// Replaces this part with one whose `edges` are bevelled back `first` millimetres along
    /// `reference` and `second` along each edge's other face.
    ///
    /// Besides the edges [`fillet`](Self::fillet) rounds, it bevels a spline on a plane beside a
    /// face swept from it along the plane's normal, as an extruded sketch's top edges are. Each
    /// open end of such an edge must be on a plane.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the distances differ and `reference`
    /// is `None`, or an edge does not bound `reference`. Otherwise the errors of
    /// [`fillet`](Self::fillet).
    pub fn chamfer_two_distances(
        &mut self,
        edges: &[ModellingEdge],
        first: f64,
        second: f64,
        reference: Option<&ModellingFace>,
    ) -> Result<crate::EdgeTreatment> {
        let operation = "chamfer_two_distances";
        let (keys, mut ids) = self.edge_keys(operation, edges)?;
        let reference = match reference {
            Some(face) => {
                let (keys, face_ids) = self.face_keys(operation, std::slice::from_ref(face))?;
                ids.extend(face_ids);
                keys.first().copied()
            }
            None => None,
        };
        self.edge_treatment(operation, &ids, |b| {
            golf_ops::apply_chamfer_two_distances(b, &keys, [first, second], reference)
        })
    }

    /// Replaces this part with one whose `edges` are bevelled by a face `first` millimetres from
    /// `reference` and `second` from each edge's other face, measured along the faces' normals.
    ///
    /// It bevels edges between faces of any kind that [`fillet`](Self::fillet) rounds, with chains
    /// and corners where two or three edges meet.
    ///
    /// # Errors
    ///
    /// The errors of [`chamfer_two_distances`](Self::chamfer_two_distances).
    pub fn chamfer_offsets(
        &mut self,
        edges: &[ModellingEdge],
        first: f64,
        second: f64,
        reference: Option<&ModellingFace>,
    ) -> Result<crate::EdgeTreatment> {
        let operation = "chamfer_offsets";
        let (keys, mut ids) = self.edge_keys(operation, edges)?;
        let reference = match reference {
            Some(face) => {
                let (keys, face_ids) = self.face_keys(operation, std::slice::from_ref(face))?;
                ids.extend(face_ids);
                keys.first().copied()
            }
            None => None,
        };
        self.edge_treatment(operation, &ids, |b| {
            golf_ops::apply_chamfer_offsets(b, &keys, [first, second], reference)
        })
    }

    /// Replaces this part with the same shape with faces on one surface, and edges along one curve,
    /// joined into one, and seams taken out of faces that go all the way round.
    ///
    /// The result has the fewer faces and edges that golf's own operations make, as files often
    /// need. [`heal`](golf_ops::heal) makes it.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the result fails the kernel's checks.
    pub fn heal(&mut self) -> Result<crate::Changes> {
        self.edit_tracked("heal", &[], golf_ops::apply_heal)
    }

    /// Replaces this part with one without the feature that `faces` make: the faces beside each
    /// opening are extended so they meet and close over where `faces` were.
    ///
    /// Handles holes, bosses, pockets, slots breaking out across edges or corners, fillets,
    /// chamfers, fillet rings, and split or seamed neighbouring faces. Neighbouring faces keep
    /// their area, except they may lose a cut-off region bounded only by their edges against the
    /// removed faces and their own new or lengthened edges. This happens, for example, at the end
    /// caps of a concave fillet. That cut-off region may also include the shortened end of a kept
    /// edge between two neighbours where a third neighbour crosses strictly inside it. One of those two neighbours
    /// must grow across the cut-off span, and the shortened edge cannot be removed whole or joined
    /// or extended at its other end. No kept vertex, inner loop or mark may lie inside the lost
    /// region, and the face must stay one non-empty piece. A torus or sphere corner patch may also
    /// be removed together with another fillet while an adjacent cylindrical fillet keeps running.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `faces` is empty.
    /// - [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where a face is
    ///   not of this part.
    /// - [`Unsupported`](ErrorKind::Unsupported) where an opening cannot be closed cleanly
    ///   (naming the offending faces in [`entities`](ModelError::entities)): a surface that cannot
    ///   be extended, an opening that does not close, a face that would shrink, tangent
    ///   neighbours, an ambiguous closure, a grown face crossing another face, opposite-sense
    ///   coincident neighbours, a seam that cannot be removed, or an intersection trace that
    ///   failed.
    pub fn remove_faces(&mut self, faces: &[ModellingFace]) -> Result<crate::Changes> {
        let operation = "remove_faces";
        if faces.is_empty() {
            return Err(ModelError::invalid(operation, "no faces given"));
        }
        let (keys, ids) = self.face_keys(operation, faces)?;
        self.edit_tracked(operation, &ids, |b| golf_ops::apply_remove_faces(b, &keys))
    }

    /// Splits `face` along the curves of the placed `sketch` where they are inside it, keeping
    /// every piece. Returns the marks made.
    ///
    /// The curves must lie on the face's surface; their parts outside the face or along its edges
    /// are left out. A part of a curve that bounds no piece, such as one that ends inside the face,
    /// becomes a mark of the piece it lies in. The face's own marks are cut with the curves, and a
    /// part of one that bounds a piece becomes an edge.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where a curve does not lie on the face's
    ///   surface within the base tolerance.
    /// - [`Unsupported`](ErrorKind::Unsupported) where a cut ends near the face's boundary or near
    ///   another cut without meeting it.
    /// - [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where `face` is
    ///   not of this part.
    pub fn split_face(
        &mut self,
        face: &ModellingFace,
        sketch: &crate::Sketch,
    ) -> Result<Imprinted> {
        let operation = "split_face";
        let (keys, ids) = self.face_keys(operation, std::slice::from_ref(face))?;
        let curves = sketch.space_curves()?;
        let before = self.part.read_part();
        let mut splits = golf_ops::Splits::default();
        let changes = self.edit_tracked(operation, &ids, |op| {
            let part = op.part()?;
            let cuts = curves
                .iter()
                .map(|(curve, range)| {
                    golf_ops::face_cut(
                        part,
                        keys[0],
                        curve,
                        *range,
                        golf_core::part::BASE_TOLERANCE,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            splits = golf_ops::apply_split_faces(op, &cuts, golf_core::part::BASE_TOLERANCE)?;
            Ok(())
        })?;
        self.imprinted(splits, changes, &before)
    }

    /// The marks of the part made since `before`, as [`new_marks`](golf_ops::new_marks) finds them.
    pub(crate) fn marks_since(
        &self,
        before: &golf_core::part::Part,
    ) -> Result<Vec<crate::ModellingMark>> {
        golf_ops::new_marks(before, &self.part)
            .into_iter()
            .map(|(_, mark)| crate::ModellingMark::new(&self.part, mark))
            .collect()
    }

    /// Cuts this part's faces where `other`'s faces cross them, and along `other`'s edges that lie
    /// on them, keeping every piece. Returns the new edges, the pieces of the faces cut, and the
    /// marks made.
    ///
    /// The part's volume and area do not change, nor does `other`. Either part may hold sheets. A
    /// cut that ends inside a face, such as where a sheet's edge stops part way across it, becomes
    /// a mark of that face. [`heal`](Self::heal) joins the pieces again.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](ErrorKind::Unsupported) where either part holds a wire.
    pub fn imprint(&mut self, other: &Part) -> Result<Imprinted> {
        let mut splits = golf_ops::Splits::default();
        let before = self.part.read_part();
        let changes = self.edit_tracked("imprint", &[], |op| {
            splits = golf_ops::apply_imprint(op, other.part())?;
            Ok(())
        })?;
        self.imprinted(splits, changes, &before)
    }

    fn imprinted(
        &self,
        splits: golf_ops::Splits,
        changes: crate::Changes,
        before: &golf_core::part::Part,
    ) -> Result<Imprinted> {
        let at = &self.part;
        Ok(Imprinted {
            changes,
            edges: splits
                .edges
                .iter()
                .map(|&e| ModellingEdge::new(at, e))
                .collect::<Result<_>>()?,
            faces: splits
                .faces
                .iter()
                .flat_map(|(_, pieces)| pieces)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|&f| ModellingFace::new(at, f))
                .collect::<Result<_>>()?,
            marks: self.marks_since(before)?,
        })
    }

    /// Splits this part's faces where the placed `sketch`'s curves land on them first, projected
    /// along the normal of the sketch's plane either way, and keeps every piece.
    ///
    /// A sheet stays one sheet and a solid stays closed. A part of a projected curve that ends
    /// inside a face becomes a mark of it, as in [`split_face`](Self::split_face).
    /// [`project_onto_faces`](golf_ops::project_onto_faces) finds the curves.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the part has no faces, or the
    /// projection lands on no face.
    pub fn project(&mut self, sketch: &crate::Sketch) -> Result<Imprinted> {
        let operation = "project";
        let all = self.faces().iter().copied().collect::<Vec<_>>();
        let (faces, ids) = self.face_keys(operation, &all)?;
        let projection = self.projection_of(operation, sketch)?;
        let curves = sketch.free_curves()?;
        let before = self.part.read_part();
        let mut splits = golf_ops::Splits::default();
        let changes = self.edit_tracked(operation, &ids, |op| {
            let cuts = projected_cuts(op.part()?, &faces, &curves, projection)?;
            splits = golf_ops::apply_split_faces(op, &cuts, golf_core::part::BASE_TOLERANCE)?;
            Ok(())
        })?;
        self.imprinted(splits, changes, &before)
    }

    /// The projection along the normal of `sketch`'s plane, reaching from any point of the plane
    /// across the part either way.
    pub(crate) fn projection_of(
        &self,
        operation: &'static str,
        sketch: &crate::Sketch,
    ) -> Result<golf_ops::Projection> {
        let bounds = self
            .whole_bounds()
            .map_err(|_| ModelError::invalid(operation, "the part has no faces to project onto"))?;
        let plane = sketch.plane();
        let normal = plane.z_dir();
        // Any line along the normal from the plane meets the box within this distance of it.
        let reach = normal.dot(bounds.centre() - plane.origin()).abs() + bounds.size().length();
        Ok(golf_ops::Projection::Along {
            direction: normal,
            reach,
        })
    }

    /// Grows each solid of this part by `distance` millimetres on every face, or shrinks it where
    /// `distance` is negative, rounding the edges the move opens.
    ///
    /// Each sheet moves `distance` along its normals, rounded and trimmed at its creases as
    /// [`thicken`](Self::thicken) does, and stays a sheet. A face moved off its surface drops its
    /// marks.
    ///
    /// # Errors
    ///
    /// Where any solid or sheet cannot be moved, the part does not change and the error is
    /// [`Unsupported`](ErrorKind::Unsupported) or [`Failed`](ErrorKind::Failed).
    pub fn offset(&mut self, distance: f64) -> Result<crate::Changes> {
        self.edit_tracked("offset", &[], |op| golf_ops::apply_offset(op, distance))
    }

    /// Grows each solid of this part by `distance` millimetres on every face, or shrinks it where
    /// `distance` is negative, extending the moved faces until they meet, so that a box stays a
    /// box.
    ///
    /// Sheets move as [`offset`](Self::offset) moves them.
    ///
    /// # Errors
    ///
    /// Where any solid or sheet cannot be moved, the part does not change. Such cases are a face
    /// moved to nothing or past a neighbour, a corner whose moved faces do not meet in one point,
    /// and a sheet's crease whose faces move apart.
    pub fn offset_sharp(&mut self, distance: f64) -> Result<crate::Changes> {
        self.edit_tracked("offset_sharp", &[], |op| {
            golf_ops::apply_offset_sharp(op, distance)
        })
    }

    /// Replaces each sheet of this part with a solid between it and its faces moved `distance`
    /// millimetres along their normals, or against them where negative. Solids stay as they are.
    ///
    /// At a crease the moved faces are rounded where they move apart and trimmed where they move
    /// into each other. [`thicken`](golf_ops::thicken) makes the solids.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the part has no sheets.
    pub fn thicken(&mut self, distance: f64) -> Result<crate::Changes> {
        let sheets = self.part.sheets().map(|(key, _)| key).collect::<Vec<_>>();
        if sheets.is_empty() {
            return Err(ModelError::invalid(
                "thicken",
                "thicken acts on sheets, and the part has none",
            ));
        }
        self.edit_tracked("thicken", &[], |op| {
            golf_ops::apply_thicken(op, &sheets, distance).map(|_| ())
        })
    }

    /// Hollows the bodies that own `openings`, leaving walls `thickness` millimetres thick inside
    /// their faces and the openings' faces removed. With no openings, hollows every solid to make
    /// closed cavities. Sheets stay as they are.
    ///
    /// # Errors
    ///
    /// [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where an opening is
    /// not of this part, and the errors of [`offset`](Self::offset).
    pub fn shell(&mut self, thickness: f64, openings: &[ModellingFace]) -> Result<crate::Changes> {
        self.shell_on("shell", openings, |op, copy, keys| {
            golf_ops::build_shell(op, copy, golf_ops::ShellSide::Inside, thickness, keys)
        })
    }

    /// Builds walls `thickness` millimetres thick outside the faces of the bodies that own
    /// `openings`, so each body becomes the cavity. With no openings, walls every solid all round.
    ///
    /// # Errors
    ///
    /// The errors of [`shell`](Self::shell).
    pub fn shell_outward(
        &mut self,
        thickness: f64,
        openings: &[ModellingFace],
    ) -> Result<crate::Changes> {
        self.shell_on("shell_outward", openings, |op, copy, keys| {
            golf_ops::build_shell(op, copy, golf_ops::ShellSide::Outside, thickness, keys)
        })
    }

    /// Builds walls `thickness` millimetres thick outside the faces of the bodies that own
    /// `openings`, as [`shell_outward`](Self::shell_outward) does, with the wall's outside made as
    /// [`offset_sharp`](Self::offset_sharp) makes it.
    ///
    /// # Errors
    ///
    /// The errors of [`shell`](Self::shell) and [`offset_sharp`](Self::offset_sharp).
    pub fn shell_outward_sharp(
        &mut self,
        thickness: f64,
        openings: &[ModellingFace],
    ) -> Result<crate::Changes> {
        self.shell_on("shell_outward_sharp", openings, |op, copy, keys| {
            golf_ops::build_shell_outward_sharp(op, copy, thickness, keys)
        })
    }

    /// Runs `build` on the part with the openings' keys and a fork of the part to cut away.
    fn shell_on(
        &mut self,
        operation: &'static str,
        openings: &[ModellingFace],
        build: impl FnOnce(&mut Operation, golf_core::part::Part, &[FaceKey]) -> Result<(), OpError>,
    ) -> Result<crate::Changes> {
        let (keys, ids) = self.face_keys(operation, openings)?;
        let (copy, _) = self
            .part
            .fork()
            .map_err(|error| ModelError::kernel(operation, error.into(), &ids))?;
        self.edit_tracked(operation, &ids, |op| build(op, copy, &keys))
    }

    /// Turns `faces` by `angle` degrees about the lines where they meet `neutral`. A positive angle
    /// leans them in along the plane's normal.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `faces` is empty.
    /// - [`WrongPart`](ErrorKind::WrongPart) or [`NotFound`](ErrorKind::NotFound) where a face is
    ///   not of this part.
    /// - [`Unsupported`](ErrorKind::Unsupported) where the kernel cannot turn a face.
    pub fn draft(
        &mut self,
        faces: &[ModellingFace],
        neutral: &Plane,
        angle: f64,
    ) -> Result<crate::Changes> {
        if faces.is_empty() {
            return Err(ModelError::invalid("draft", "no faces given"));
        }
        let (keys, ids) = self.face_keys("draft", faces)?;
        let through = golf_surfacing::Through {
            point: neutral.origin,
            direction: neutral.z_dir,
        };
        self.edit_tracked("draft", &ids, |op| {
            golf_ops::apply_draft(op, &keys, &through, angle.to_radians())
        })
    }

    /// Reflects this part in `plane`, keeping its faces facing out.
    ///
    /// Each record gets a new key, so its [`EntityId`] changes, but each entity continues: a handle
    /// from before names the mirrored entity, and [`resolve`](ModellingFace::resolve) gives its
    /// new handle. The part has no operation record afterwards.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the plane cannot make a reflection.
    /// - [`Unsupported`](ErrorKind::Unsupported) where the part has mesh faces.
    pub fn mirror_by(&mut self, plane: &Plane) -> Result<()> {
        let operation = "mirror_by";
        let mirror = golf_core::geometry::Mirror::new(plane.origin, plane.z_dir)
            .map_err(|e| ModelError::invalid(operation, e.to_string()))?;
        self.part
            .edit(|op| op.mirror_by(&mirror).map(|_| ()))
            .map_err(|error| ModelError::kernel(operation, error.into(), &[]))?;
        self.record = None;
        self.reads = Arc::default();
        Ok(())
    }

    /// A new part: this part scaled by `factor` about the origin, its entities recorded as coming
    /// from this part's.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](ErrorKind::Unsupported) where a surface or curve cannot be scaled with its
    /// parameters.
    pub fn scaled(&self, factor: f64) -> Result<Self> {
        let (part, record) = golf_ops::scaled(self.part(), factor)
            .map_err(|e| ModelError::kernel("scaled", e, &[]))?;
        Self::of(part, Some(record))
    }

    /// Triangles within `chord` millimetres of the faces, whose normals turn by no more than
    /// `angle` degrees across one.
    ///
    /// It meshes what it can. A face that cannot be meshed has no triangles, and a point a face
    /// cannot take from the faces beside it is left out of it. [`Mesh::issues`] lists each, then
    /// anything else that keeps each body's mesh from being a closed surface, or each sheet's from
    /// being a surface whose only open sides run along its free edges.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) only where no mesh can be made at all.
    pub fn mesh(&self, chord: f64, angle: f64) -> Result<Mesh> {
        self.owners_mesh(self.product_owners("mesh")?, chord, angle)
    }

    /// The mesh of `owners` joined in their order, in the part's frame, as [`mesh`](Self::mesh)
    /// gives it. Its issues, single precision included, are those of this mesh alone, as in a file
    /// written from it. Its errors are `mesh`'s.
    pub(crate) fn owners_mesh(
        &self,
        owners: impl IntoIterator<Item = Owner>,
        chord: f64,
        angle: f64,
    ) -> Result<Mesh> {
        let tolerance = golf_core::mesh::Tolerance::new(chord, angle.to_radians());
        let owners = owners.into_iter().map(|owner| {
            golf_core::mesh::mesh(
                self.part(),
                owner,
                &tolerance,
                golf_core::mesh::UvSource::Pcurve,
            )
        });
        let meshed = golf_core::mesh::join_owners(owners, &tolerance)
            .map_err(|e| ModelError::new(ErrorKind::Failed, "mesh", e.to_string()))?;
        self.mesh_result(meshed)
    }

    fn mesh_result(&self, meshed: golf_core::mesh::PartMesh) -> Result<Mesh> {
        let mut issues = meshing_issues(&self.part, &meshed);
        let golf_core::mesh::PartMesh {
            mesh,
            issues: found,
            rule,
            deviation,
            ..
        } = meshed;
        issues.extend(mesh_issues(&mesh, found));
        // A mesh closed by its indices may not be once its points are written in single precision.
        if issues.is_empty() {
            issues.extend(single_precision_issues(&mesh, &rule));
        }
        for issue in &mut issues {
            issue.faces = issue
                .debug_face_keys
                .iter()
                .map(|&key| self.debug_entity_by_record_key(key))
                .collect();
            issue.edges = issue
                .debug_edge_keys
                .iter()
                .map(|&key| self.debug_entity_by_record_key(key))
                .collect();
        }
        let mut indices = std::collections::HashMap::new();
        let mut unique_faces = Vec::new();
        let mut triangle_face_indices = Vec::with_capacity(mesh.triangles.len());
        let mut triangles = Vec::with_capacity(mesh.triangles.len());
        for t in &mesh.triangles {
            let index = match indices.entry(t.face) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let index = u32::try_from(unique_faces.len())
                        .map_err(|_| ModelError::invalid("mesh", "too many faces"))?;
                    unique_faces.push(ModellingFace::new(self.part(), t.face)?);
                    *entry.insert(index)
                }
            };
            triangle_face_indices.push(index);
            triangles.push(t.vertices);
        }
        Ok(Mesh {
            open_edges: mesh.open_edges(),
            triangles,
            unique_faces,
            triangle_face_indices,
            deviation: deviation.map(|d| d.bound()),
            points: mesh.positions,
            issues,
        })
    }

    /// The mesh of [`mesh`](Self::mesh) where it is a closed surface, as
    /// [`Mesh::single_precision`] gives it, so that it is closed in an STL or GLB file too.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the mesh is not a closed surface. Its message counts the
    /// issues by kind, as [`Mesh::counted_issues`] does, and it names their faces and edges. Where
    /// only sheets' free edges leave it open, it names the open sheets of the product.
    pub fn closed_mesh(&self, chord: f64, angle: f64) -> Result<Mesh> {
        self.closed(self.mesh(chord, angle)?, || self.product_sheets())
    }

    /// `mesh` as [`Mesh::single_precision`] gives it, where it is a closed surface. Otherwise the
    /// error of [`closed_mesh`](Self::closed_mesh), which names the open sheets of `sheets` where
    /// only free edges leave `mesh` open.
    pub(crate) fn closed(
        &self,
        mesh: Mesh,
        sheets: impl FnOnce() -> Result<Vec<ModellingSheet>>,
    ) -> Result<Mesh> {
        let Some(counted) = mesh.counted_issues() else {
            if mesh.open_edges.is_empty() {
                return Ok(mesh.single_precision());
            }
            let open = sheets()
                .map_err(|error| error.during("closed_mesh"))?
                .into_iter()
                .filter_map(|sheet| match sheet.is_closed(self) {
                    Ok(true) => None,
                    Ok(false) => Some(Ok(sheet.debug_record_key())),
                    Err(error) => Some(Err(error.during("closed_mesh"))),
                })
                .collect::<Result<Vec<_>>>()?;
            return Err(ModelError::new(
                ErrorKind::Failed,
                "closed_mesh",
                "the mesh is not a closed surface: sheets have free edges",
            )
            .input_records(self, open));
        };
        let entities = mesh
            .issues
            .iter()
            .flat_map(|i| i.debug_face_keys.iter().chain(&i.debug_edge_keys).copied())
            .collect::<BTreeSet<_>>();
        Err(ModelError::new(
            ErrorKind::Failed,
            "closed_mesh",
            format!("the mesh is not a closed surface: {counted}"),
        )
        .input_records(self, entities))
    }
}

/// The cuts `projection` makes of each of `curves`, over its span, on `faces` of `part`. No cut at
/// all is [`Invalid`](OpError::Invalid).
pub(crate) fn projected_cuts(
    part: &golf_core::part::Part,
    faces: &[FaceKey],
    curves: &[golf_core::geometry::Placed<golf_core::geometry::Curve<Vector3>>],
    projection: golf_ops::Projection,
) -> Result<Vec<golf_ops::FaceCut>, OpError> {
    let cuts = curves
        .iter()
        .map(|curve| {
            let curve = curve.as_ref();
            golf_ops::project_onto_faces(
                part,
                faces,
                curve,
                (0., curve.span()),
                projection,
                golf_core::part::BASE_TOLERANCE,
            )
        })
        .collect::<Result<Vec<_>, _>>()?
        .concat();
    if cuts.is_empty() {
        return Err(OpError::Invalid("the sketch's projection lands on no face"));
    }
    Ok(cuts)
}

/// The current keys that handles with the ids given resolve to, each once in the order first
/// found, with the ids. Refuses the whole selection where any handle fails to resolve or resolves to
/// no entity, naming every such handle.
pub(crate) fn expanded<K: Copy + Ord>(
    operation: &'static str,
    handles: impl Iterator<Item = (crate::EntityHandle, Result<Vec<K>>)>,
) -> Result<(Vec<K>, Vec<EntityId>)> {
    let mut keys = Vec::new();
    let mut seen = BTreeSet::new();
    let mut ids = Vec::new();
    let mut failure: Option<ModelError> = None;
    for (handle, resolved) in handles {
        let id = handle.debug_record_key();
        ids.push(id);
        let resolved = resolved.and_then(|found| {
            if found.is_empty() {
                crate::topology::single(&found, id, operation).map_err(|e| e.selection(handle))?;
            }
            Ok(found)
        });
        match resolved {
            Ok(found) => keys.extend(found.into_iter().filter(|key| seen.insert(*key))),
            Err(error) => error.collect_selection(&mut failure),
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok((keys, ids)),
    }
}

#[cfg(test)]
mod measurement_tests {
    use super::*;

    #[test]
    fn moving_a_part_transfers_its_domain_and_keeps_the_source_geometry_readable() {
        let part = Part::cuboid(2., 4., 6., None).expect("box");
        let source = part.faces()[0];
        let key = source.selected_key();
        let domain = part.part.face(key).expect("face").domain().expect("domain");
        let bounds = part.bounding_box().expect("source bounds");
        let mut moved = part;
        let part = moved.snapshot();
        moved
            .move_by(&Location::translation(8., 0., 0.).expect("finite location"))
            .expect("move");
        let current = moved
            .part
            .faces()
            .map(|(key, _)| key)
            .find(|other| other.index() == key.index())
            .expect("replacement face");
        assert_eq!(key, current);
        assert!(Arc::ptr_eq(
            &domain,
            &moved
                .part
                .face(current)
                .expect("moved face")
                .domain()
                .expect("transferred domain")
        ));
        assert_eq!(part.bounding_box().expect("retained bounds"), bounds);
        assert_eq!(
            moved.bounding_box().expect("moved bounds").min.x,
            bounds.min.x + 8.
        );
        assert!(source.view(&part, "test").is_ok());
        assert!(source.view(&moved, "test").is_ok());
    }

    #[test]
    fn handles_follow_surviving_records_without_owning_a_part() {
        let part = Part::cuboid(2., 2., 2., None).expect("cube");
        let face = part.faces()[0];
        let mut set = std::collections::HashSet::from([face]);
        let mut next = part;
        let part = next.snapshot();
        next.set_colour(None).expect("metadata edit");
        let same = next
            .debug_face_by_record_key(&face.debug_record_key())
            .expect("surviving face");
        assert!(set.contains(&same));
        assert!(!set.insert(same));
        let area = face.area(&part).expect("source area");
        assert_eq!(face.area(&next), Ok(area));
        let mut painted = next;
        painted.set_face_colour(&same, None).expect("recolour");
        assert_eq!(face.area(&painted), Ok(area));
        for foreign in [
            part.fork().expect("fork"),
            Part::cuboid(2., 2., 2., None).expect("second cube"),
        ] {
            assert_eq!(
                foreign
                    .debug_face_by_record_key(&face.debug_record_key())
                    .expect("same printed id")
                    .debug_record_key(),
                face.debug_record_key()
            );
            assert_eq!(
                face.area(&foreign).expect_err("foreign stream").kind,
                ErrorKind::WrongPart
            );
        }
        assert_eq!(face.area(&part), Ok(area));
    }

    #[test]
    fn a_selected_face_populates_the_supplied_parts_cache() {
        let cube = Part::cuboid(2., 2., 2., None).expect("cube");
        let (editable, _) = cube.part().fork().expect("independent stream");
        let mut part = Part::from_part(editable.with_empty_cache_for_test()).expect("cold cube");
        let face = part.edges()[0].faces(&part).expect("incident faces")[0];
        let measured = |part: &Part| {
            part.part()
                .face(face.selected_key())
                .expect("face")
                .held_measure_local()
                .expect("valid context")
                .is_some()
        };
        assert!(!measured(&part));
        let area = face.area(&part).expect("face area");
        assert!(measured(&part));
        part.set_colour(None).expect("part colour");
        assert!(measured(&part));
        assert_eq!(face.area(&part), Ok(area));
        assert!(measured(&part));
    }

    #[test]
    fn a_disjoint_cut_retains_cached_part_reads_and_records_the_original_input() -> Result<()> {
        let cylinder = Part::cylinder(1., 3., None)?;
        let apart = Part::cylinder(1., 3., Some(&Location::translation(20., 0., 0.)?))?;
        let mut pair = Part::union(&[&cylinder, &apart])?;
        let tool = Part::cylinder(1., 3., Some(&Location::translation(1.6, 1.6, 0.)?))?;
        let original = pair.snapshot();
        pair.bounding_box()?;
        pair.cut(&tool)?;
        assert!(Arc::ptr_eq(&pair.reads, &original.reads));
        let record = pair.operation_record().expect("cut history");
        assert_eq!(record.input, original.part().key());
        assert_eq!(record.input, record.output);
        Ok(())
    }

    #[test]
    fn a_selection_survives_an_identity_move() {
        let mut part = Part::cuboid(1., 1., 1., None).expect("cube");
        let face = part.faces()[0];
        let key = part.part().key();
        let area = face.area(&part);
        part.move_by(&Location::IDENTITY).expect("identity move");
        assert_eq!(part.part().key(), key);
        assert_eq!(face.area(&part), area);
    }

    #[test]
    fn failed_edits_leave_handles_usable_and_a_snapshot_keeps_the_version_it_read() {
        let mut part = Part::cuboid(1., 1., 1., None).expect("cube");
        let face = part.faces()[0];
        let reading = part.snapshot();
        let area = face.area(&reading).expect("source face");
        let failure = part
            .part
            .edit(|_| Err::<(), _>(golf_core::part::OperationError::Frozen));
        assert!(matches!(
            failure,
            Err(golf_core::part::OperationError::Frozen)
        ));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            part.part.edit(
                |_| -> std::result::Result<(), golf_core::part::OperationError> {
                    panic!("cancel edit")
                },
            )
        }));
        assert!(unwound.is_err());
        assert_eq!(face.area(&part), Ok(area));
        part.move_by(&Location::translation(3., 0., 0.).expect("finite location"))
            .expect("move");
        assert_eq!(face.area(&reading), Ok(area));
        assert_eq!(face.area(&part), Ok(area));
    }

    #[test]
    fn coedge_counts_distinguish_open_twice_used_and_four_times_used_edges() {
        let edge = EdgeKey::from_parts(1, 1).expect("edge generation");
        for (count, other_than_twice, odd) in [(1, 1, 1), (2, 0, 0), (4, 1, 0)] {
            let summary = Closedness::of(std::iter::repeat_n(edge, count));
            assert_eq!(
                (summary.other_than_twice, summary.odd),
                (other_than_twice, odd)
            );
        }
    }

    #[test]
    fn area_leaves_closedness_cold_and_aborted_snapshots_cannot_make_parts() {
        let part = Part::cuboid(1., 1., 1., None).expect("box");
        assert_eq!(part.area(), Ok(6.));
        assert!(part.reads.closedness.get().is_none());
        assert!((part.volume().expect("closed box") - 1.).abs() <= golf_spaces::rounding::of(1.));
        assert!(part.reads.closedness.get().is_some());
        let mut operation = part.into_edit().expect("start the edit");
        let mut batch = operation.batch().expect("edit");
        batch.set_colour(None).expect("metadata command");
        batch.materialize().expect("candidate version");
        let candidate = operation.snapshot().expect("snapshot");
        let retained = candidate.snapshot().expect("complete candidate");
        drop(operation);
        assert!(candidate.snapshot().is_err());
        assert!(Part::from_part(retained).is_err());
    }

    #[test]
    fn concurrent_volume_on_large_part_completes_and_caches_mass() {
        use rayon::prelude::*;

        const SIDES: usize = 64;
        const RADIUS: f64 = 10.;
        const HEIGHT: f64 = 5.;
        const VOLUME_ROUNDING: f64 = 1e-9;
        let points = (0..SIDES)
            .map(|i| {
                let angle = core::f64::consts::TAU * i as f64 / SIDES as f64;
                golf_spaces::Point2::new(
                    RADIUS * golf_spaces::real::cos(angle),
                    RADIUS * golf_spaces::real::sin(angle),
                )
            })
            .collect::<Vec<_>>();
        let part = crate::Sketch::polygon(&points)
            .expect("64-gon sketch")
            .extrude(HEIGHT)
            .expect("66-face prism");
        assert_eq!(part.num_faces(), SIDES + 2);
        let expected = 0.5
            * SIDES as f64
            * RADIUS
            * RADIUS
            * golf_spaces::real::sin(core::f64::consts::TAU / SIDES as f64)
            * HEIGHT;
        let shared = part.snapshot();
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(2)
                .build()
                .expect("two-thread rayon pool");
            let volumes = pool.install(|| {
                (0..8)
                    .into_par_iter()
                    .map(|i| {
                        if i % 2 == 0 {
                            part.volume()
                        } else {
                            shared.volume()
                        }
                    })
                    .collect::<Vec<_>>()
            });
            let _ = done.send((volumes, part.reads.mass.get().is_some()));
        });
        let (volumes, cached) = finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("concurrent rayon mass reads must not deadlock");
        assert!(cached);
        for result in volumes {
            let volume = result.expect("prism volume");
            assert!(
                (volume - expected).abs() <= VOLUME_ROUNDING * expected,
                "{volume}"
            );
        }
    }

    #[test]
    fn pickle_preserves_populated_and_empty_modelling_caches() -> Result<()> {
        let part = Part::cuboid(2., 3., 4., None)?;
        let cold = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
        assert!(cold.reads.mass.get().is_none());
        assert!(cold.reads.closedness.get().is_none());
        assert!(cold.reads.bounds.get().is_none());
        let _ = part.volume()?;
        let bounds = part.bounding_box()?;
        let warm = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
        assert_eq!(warm.reads.mass.get(), part.reads.mass.get());
        assert_eq!(warm.reads.bounds.get(), Some(&bounds));
        let counts = warm.reads.closedness.get().expect("saved closedness");
        assert_eq!((counts.odd, counts.other_than_twice), (0, 0));
        Ok(())
    }

    #[test]
    fn a_part_pickle_of_version_four_is_refused() -> Result<()> {
        const VERSION_FOUR: &[u8] = b"GOLFPART\x04";
        let bytes = Part::cuboid(2., 3., 4., None)?.pickle_bytes()?;
        let body = bytes
            .strip_prefix(PART_PICKLE_HEADER)
            .expect("a pickle starts with its header");
        let old = [VERSION_FOUR, body].concat();
        let error = Part::from_pickle_bytes(&old).expect_err("a version 4 part pickle");
        assert_eq!(error.kind, crate::ErrorKind::Io);
        assert_eq!(error.message, "unsupported pickle format");
        Ok(())
    }

    #[test]
    fn group_pickle_keeps_separate_reads_on_one_kernel_definition()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::Group;
        use crate::Member;

        let part = Part::cuboid(2., 3., 4., None)?;
        let mut cold = part.snapshot().into_part();
        cold.release_bounds();
        let cold = Part::from_part(cold)?;
        assert!(part.part().same_model(cold.part()));
        let _ = part.part().bounds()?;
        let _ = part.volume()?;
        let bounds = part.bounding_box()?;
        assert!(part.part().holds_bounds());
        assert!(!cold.part().holds_bounds());
        let group = Group {
            name: String::new(),
            members: vec![
                Member::Part(Arc::new(part.snapshot())),
                Member::Part(Arc::new(cold)),
                Member::Part(Arc::new(part.snapshot())),
            ],
        };
        let restored = Group::from_pickle_bytes(&group.pickle_bytes()?)?;
        let [
            Member::Part(warm),
            Member::Part(cold),
            Member::Part(repeated),
        ] = restored.members.as_slice()
        else {
            panic!("expected warm, cold and repeated parts");
        };
        assert!(warm.part().same_model(cold.part()));
        assert!(Arc::ptr_eq(warm, repeated));
        assert!(warm.part().holds_bounds());
        assert!(!cold.part().holds_bounds());
        assert_eq!(warm.reads.mass.get(), part.reads.mass.get());
        assert_eq!(warm.reads.bounds.get(), Some(&bounds));
        assert!(warm.reads.closedness.get().is_some());
        assert!(cold.reads.mass.get().is_none());
        assert!(cold.reads.bounds.get().is_none());
        assert!(cold.reads.closedness.get().is_none());
        let bytes = crate::export_transfer_snapshot(&restored, 0.1, 15.)?;
        let golf_transfer::File::Model { model } = golf_transfer::File::from_bytes(&bytes)? else {
            panic!("group export must write a model");
        };
        assert_eq!(model.parts.len(), 1);
        Ok(())
    }

    #[test]
    fn restored_group_part_forks_share_warm_reads_until_one_moves()
    -> core::result::Result<(), Box<dyn std::error::Error>> {
        use golf_core::mesh::UvSource;

        use crate::Group;
        use crate::Member;

        let part = Part::cuboid(2., 3., 4., None)?;
        let _ = part.volume()?;
        let bounds = part.bounding_box()?;
        let body = part
            .part()
            .owners()
            .next()
            .expect("the cuboid has one body");
        let tolerance = golf_core::mesh::base_tolerance(part.part(), body)?;
        let expected = golf_core::mesh::mesh(part.part(), body, &tolerance, UvSource::Pcurve)?;
        expected.whole()?;
        let group = Group {
            name: String::new(),
            members: vec![Member::Part(Arc::new(part.snapshot()))],
        };
        let restored = Group::from_pickle_bytes(&group.pickle_bytes()?)?;
        let mut moved = restored.fork_part(0)?;
        let stationary = restored.fork_part(0)?;
        assert_ne!(moved.part().key(), stationary.part().key());
        let face_ids = |part: &Part| {
            part.faces()
                .iter()
                .map(|face| face.debug_record_key())
                .collect::<Vec<_>>()
        };
        assert_eq!(face_ids(&moved), face_ids(&part));
        assert_eq!(face_ids(&stationary), face_ids(&part));
        assert_eq!(moved.reads.mass.get(), part.reads.mass.get());

        moved.move_by(&Location::translation(8., 0., 0.)?)?;
        assert_eq!(moved.bounding_box()?.min.x, bounds.min.x + 8.);
        assert_eq!(stationary.reads.mass.get(), part.reads.mass.get());
        assert_eq!(stationary.reads.bounds.get(), Some(&bounds));
        assert_eq!(stationary.bounding_box()?, bounds);
        assert_eq!(face_ids(&stationary), face_ids(&part));
        let body = stationary
            .part()
            .owners()
            .next()
            .expect("the cuboid has one body");
        let reused = golf_core::mesh::mesh(stationary.part(), body, &tolerance, UvSource::Pcurve)?;
        reused.whole()?;
        assert_eq!(reused.made, 0);
        assert_eq!(reused.mesh, expected.mesh);
        Ok(())
    }

    #[test]
    fn cached_non_access_mass_error_labels_each_calling_operation() {
        let part = Part::cuboid(1., 1., 1., None).expect("cube");
        part.reads
            .mass
            .set(Err(MassFailure(DomainError::NoOuterLoop.to_string())))
            .expect("empty mass cell");
        let bytes = part.pickle_bytes().expect("cached error can be pickled");
        let part = Part::from_pickle_bytes(&bytes).expect("cached error restored");
        let area_err = part.area().expect_err("cached domain error");
        assert_eq!(area_err.message, DomainError::NoOuterLoop.to_string());
        let centre_err = part.centre().expect_err("cached domain error");
        assert_eq!(area_err.operation, "area");
        assert_eq!(centre_err.operation, "centre");
    }
}
