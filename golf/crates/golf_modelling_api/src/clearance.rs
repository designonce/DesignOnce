/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Distances and contacts between parts, or some of their faces, as `golf_clearance` finds them,
//! with faces named by their ids.

use std::collections::BTreeSet;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_clearance::ClearanceError;
pub use golf_clearance::How;
pub use golf_clearance::State;
use golf_clearance::Warning;
use golf_core::geometry::FaceKey;
use golf_facets::FacetOp;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::BoundingBox;
use crate::DiffMethod;
use crate::DiffRegion;
use crate::EntityId;
use crate::ErrorKind;
use crate::Location;
use crate::Mesh;
use crate::ModelError;
use crate::ModellingFace;
use crate::ModellingThread;
use crate::Part;
use crate::Result;
use crate::SurfaceKind;
use crate::ThreadSide;
use crate::topology::failed;

/// The nearest points of two parts or sets of faces, and the faces they are on.
#[derive(Clone, Debug, PartialEq)]
pub struct Distance {
    /// The distance between [`points`](Self::points), in millimetres.
    pub distance: f64,
    /// The nearest point on each side, in the order the sides were given.
    pub points: [Point3; 2],
    /// The face each of [`points`](Self::points) is on.
    pub faces: [ModellingFace; 2],
}

impl Distance {
    fn from_meshes(d: golf_clearance::Distance, a: &MeshedFaces, b: &MeshedFaces) -> Result<Self> {
        let mut value = Self::from_parts(d, a.part(), b.part())?;
        value.faces = [a.original(value.faces[0]), b.original(value.faces[1])];
        Ok(value)
    }

    fn from_parts(d: golf_clearance::Distance, a: &Part, b: &Part) -> Result<Self> {
        Ok(Self {
            distance: d.distance,
            points: d.points,
            faces: [
                ModellingFace::new(a.part(), d.faces[0])?,
                ModellingFace::new(b.part(), d.faces[1])?,
            ],
        })
    }
}

/// A part, or some of its faces, with its mesh, to measure from.
#[derive(Clone, Debug)]
pub struct MeshedFaces {
    part: Arc<Part>,
    // Only populated when product filtering created a different history.
    source_faces: std::collections::HashMap<FaceKey, ModellingFace>,
    meshed: golf_clearance::MeshedFaces<'static>,
}

impl golf_clearance::PartSource for Part {
    fn part(&self) -> &golf_core::part::Part {
        self.part()
    }
}

/// A read-only copy of `part` with only its product, which clearance measures.
fn product(part: &Part) -> Result<Part> {
    Ok(part.product_part()?.snapshot())
}

impl MeshedFaces {
    fn capture(
        source: &Part,
        part: Arc<Part>,
        meshed: golf_clearance::MeshedFaces<'static>,
    ) -> Result<Self> {
        let mut source_faces = std::collections::HashMap::new();
        if source.part().key() != part.part().key() {
            for (key, _) in part.part().faces() {
                source_faces.insert(key, ModellingFace::new(source.part(), key)?);
            }
        }
        Ok(Self {
            part,
            source_faces,
            meshed,
        })
    }
    fn original(&self, f: ModellingFace) -> ModellingFace {
        self.source_faces
            .get(&f.selected_key())
            .copied()
            .unwrap_or(f)
    }

    /// The faces of `part`'s product, or those of `only`, as `mesh`, which must be the part's, has
    /// them. A face without triangles is left out.
    pub fn new(part: &Part, mesh: &Mesh, only: Option<&[ModellingFace]>) -> Result<Self> {
        Self::from_world_mesh(part, part, mesh, only)
    }

    /// As [`Self::new`] for a displayed occurrence. The session has transformed the mesh points
    /// and the world part by the same rigid placement. Face handles still name the definition.
    ///
    /// # Errors
    /// Refuses a stale definition mesh or a face that no longer resolves to a single world face.
    pub fn from_world_mesh(
        definition: &Part,
        part: &Part,
        mesh: &Mesh,
        only: Option<&[ModellingFace]>,
    ) -> Result<Self> {
        if mesh
            .unique_faces
            .iter()
            .any(|f| f.read_at() != definition.part().key())
        {
            return Err(ModelError::invalid(
                "meshed_faces",
                "mesh and definition revisions differ",
            ));
        }
        let source = part;
        let only = only.map(|ids| keys(part, ids)).transpose()?;
        let part = Arc::new(product(part)?);
        let faces = mesh
            .unique_faces
            .iter()
            .map(|face| {
                let resolved = face.resolve(source)?;
                let [selected] = resolved.as_slice() else {
                    return Err(ModelError::invalid(
                        "meshed_faces",
                        "a mesh face no longer identifies one face",
                    ));
                };
                if selected.debug_record_key() != face.debug_record_key() {
                    return Err(ModelError::invalid(
                        "meshed_faces",
                        "a mesh face changed since meshing",
                    ));
                }
                part.debug_face_by_record_key(&selected.debug_record_key())
                    .map(|f| f.selected_key())
            })
            .collect::<Result<Vec<_>>>()?;
        let triangles = mesh
            .triangles
            .iter()
            .zip(&mesh.triangle_face_indices)
            .map(|(triangle, &index)| (*triangle, faces[index as usize]))
            .collect::<Vec<_>>();
        let meshed = golf_clearance::MeshedFaces::new(
            part.clone(),
            mesh.points.clone(),
            &triangles,
            mesh.deviation,
            only.as_ref(),
        )
        .map_err(model_error)?;
        Self::capture(source, part, meshed)
    }

    /// The faces of `part`'s product, or those of `only`, meshed at a chord from the size of its
    /// box.
    pub fn of_part(part: &Part, only: Option<&[ModellingFace]>) -> Result<Self> {
        let source = part;
        let only = only.map(|ids| keys(part, ids)).transpose()?;
        let part = product(part)?;
        let part = Arc::new(part);
        let meshed = golf_clearance::MeshedFaces::of_part(part.clone(), only.as_ref())
            .map_err(model_error)?;
        Self::capture(source, part, meshed)
    }

    /// The read-only copy of the part that was meshed.
    pub fn part(&self) -> &Part {
        &self.part
    }

    /// What the meshes enclose together. Errs where the meshes are not closed.
    pub fn estimate_overlap(&self, other: &Self) -> Result<Estimate> {
        self.meshed
            .estimate_overlap(&other.meshed)
            .map(Estimate::from)
            .map_err(model_error)
    }

    /// Whether the faces could be within `within` of the other's: whether the boxes of their
    /// meshes are, grown by how far the meshes may be from the faces.
    pub fn may_be_within(&self, other: &Self, within: f64) -> bool {
        self.meshed.may_be_within(&other.meshed, within)
    }
}

/// The keys of the faces `ids` names, each of which must be `part`'s.
fn keys(part: &Part, ids: &[ModellingFace]) -> Result<BTreeSet<FaceKey>> {
    ids.iter()
        .map(|face| face.key_at(part, "meshed_faces"))
        .collect()
}

/// The error as this API gives it, naming the operation that failed.
fn model_error(error: ClearanceError) -> ModelError {
    match error {
        ClearanceError::Face { operation, error } => ModelError::face(operation, error),
        ClearanceError::Facet { operation, error } => {
            ModelError::new(ErrorKind::Failed, operation, error.to_string())
        }
        ClearanceError::Mesh { operation, error } => {
            ModelError::new(ErrorKind::Failed, operation, error.to_string())
        }
        ClearanceError::Part { operation, error } => {
            ModelError::new(ErrorKind::Failed, operation, error.to_string())
        }
        ClearanceError::Domain { operation, error } => {
            ModelError::new(ErrorKind::Failed, operation, error.to_string())
        }
        ClearanceError::Failed { operation, message } => {
            ModelError::new(ErrorKind::Failed, operation, message)
        }
        ClearanceError::Invalid { operation, message } => ModelError::invalid(operation, message),
        ClearanceError::OverlapEstimate { fine, coarse } => ModelError::new(
            ErrorKind::Failed,
            "overlap",
            format!(
                "{}; at the contacts' chord, {}",
                model_error(*fine).message,
                model_error(*coarse)
            ),
        ),
        ClearanceError::Kernel { operation, error } => ModelError::kernel(operation, error, &[]),
    }
}

fn bounding_box(b: Aabb<Vector3>) -> BoundingBox {
    BoundingBox {
        min: b.min,
        max: b.max,
    }
}

/// The warning as text, naming faces by their ids.
fn warning(warning: Warning) -> String {
    let ids = |faces: [FaceKey; 2]| faces.map(EntityId::from);
    match warning {
        Warning::MeshOverlap(e) => format!(
            "the meshes' intersection, in place of the faces': {}",
            model_error(e)
        ),
        Warning::Bounding { faces, error } => {
            let [a, b] = ids(faces);
            format!(
                "{a} and {b}, which bound the overlap: {}",
                model_error(error)
            )
        }
        Warning::Nearest { faces, error } => {
            let [a, b] = ids(faces);
            format!(
                "{a} and {b}: {}; their nearest points are the meshes'",
                model_error(error)
            )
        }
        Warning::Measure { faces, error } => {
            let [a, b] = ids(faces);
            format!("{a} and {b}: {}", model_error(error))
        }
        Warning::Unsettled { faces, distance } => {
            let [a, b] = ids(faces);
            format!(
                "{a} and {b}: their nearest points did not settle, so they may be nearer than \
                 {distance}"
            )
        }
    }
}

/// The nearest points of `a` and `b`, found on their meshes and then moved onto their faces. Of
/// pairs of faces as near as each other, the faces whose normals lie most along the line between
/// the points.
pub fn distance(a: &MeshedFaces, b: &MeshedFaces) -> Result<Distance> {
    golf_clearance::distance(&a.meshed, &b.meshed)
        .map_err(model_error)
        .and_then(|d| Distance::from_meshes(d, a, b))
}

/// Two faces, one of each part, that touch, overlap or are near each other.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceContact {
    /// The faces, the first part's first.
    pub faces: [ModellingFace; 2],
    /// The kinds of the faces' surfaces, in the order of [`faces`](Self::faces).
    pub kinds: [SurfaceKind; 2],
    /// The nearest points of the faces.
    pub points: [Point3; 2],
    /// The distance between [`points`](Self::points), in millimetres.
    pub distance: f64,
    /// How the faces' shapes relate, such as cylinders on one axis or flat faces facing each other.
    pub how: How,
    /// The distance up to which the faces touch: the larger of their tolerances and a millionth
    /// of a millimetre.
    pub tolerance: f64,
    /// Whether `points` are shown to be nearest, to within `tolerance`: moving either across its
    /// face, where it is not on the face's boundary, brings them no nearer than that.
    pub settled: bool,
}

impl FaceContact {
    fn from_parts(
        c: golf_clearance::FaceContact,
        a: &MeshedFaces,
        b: &MeshedFaces,
    ) -> Result<Self> {
        Ok(Self {
            faces: [
                a.original(ModellingFace::new(a.part().part(), c.faces[0])?),
                b.original(ModellingFace::new(b.part().part(), c.faces[1])?),
            ],
            kinds: c.kinds,
            points: c.points,
            distance: c.distance,
            how: c.how,
            tolerance: c.tolerance,
            settled: c.settled,
        })
    }
}

/// What the parts enclose together.
#[derive(Clone, Debug, PartialEq)]
pub enum Overlap {
    /// Nothing: their meshes do not cross and neither is inside the other.
    None,
    /// What their intersection encloses and its box; a volume of zero where they only touch.
    Volume {
        /// The volume of the intersection, in cubic millimetres.
        volume: f64,
        /// The box round the intersection, or `None` where it encloses nothing.
        bounding_box: Option<BoundingBox>,
    },
    /// Some of one part is inside the other, with no faces crossing.
    Inside {
        /// The part inside: 0 for the first, 1 for the second.
        inner: usize,
    },
    /// Their meshes cross, and the intersection failed: why, and what the meshes enclose together
    /// where a Boolean of the meshes finds it.
    Failed {
        /// Why the intersection failed.
        error: ModelError,
        /// What the meshes enclose together, or `None` where a Boolean of the meshes did not find
        /// it.
        estimate: Option<Estimate>,
    },
    /// Not found, as only some faces of a part were given.
    Unchecked,
}

/// Bind slots whose operand the kernel identified and undo product filtering.
fn contact_error(error: ClearanceError, a: &MeshedFaces, b: &MeshedFaces) -> ModelError {
    let mut error = model_error(error);
    for (index, side) in [a, b].into_iter().enumerate() {
        error = error.on_operand(index, side.part().part());
        for (slot, operand) in error.entities.iter_mut().zip(&error.operand_indices) {
            if *operand == Some(index)
                && let Some(crate::EntityHandle::Face(face)) = slot
            {
                *face = side.original(*face);
            }
        }
    }
    error
}

impl Overlap {
    fn from_parts(o: golf_clearance::Overlap, a: &MeshedFaces, b: &MeshedFaces) -> Self {
        match o {
            golf_clearance::Overlap::None => Self::None,
            golf_clearance::Overlap::Volume { volume, bounds, .. } => Self::Volume {
                volume,
                bounding_box: bounds.map(bounding_box),
            },
            golf_clearance::Overlap::Inside { inner } => Self::Inside { inner },
            golf_clearance::Overlap::Failed { error, estimate } => Self::Failed {
                error: contact_error(error, a, b),
                estimate: estimate.map(Estimate::from),
            },
            golf_clearance::Overlap::Unchecked => Self::Unchecked,
        }
    }
}

/// What the meshes of two parts enclose together, in place of what their faces do.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    /// The volume the meshes enclose together, in cubic millimetres.
    pub volume: f64,
    /// The box round what the meshes enclose together, or `None` where they enclose nothing.
    pub bounding_box: Option<BoundingBox>,
    /// Each intersection triangle's area times its source face's mesh deviation, which is zero
    /// for flat faces.
    pub uncertainty: f64,
}

impl From<golf_clearance::Estimate> for Estimate {
    fn from(e: golf_clearance::Estimate) -> Self {
        Self {
            volume: e.volume,
            bounding_box: e.bounds.map(bounding_box),
            uncertainty: e.uncertainty,
        }
    }
}

/// Where and how two parts, or sets of faces, meet.
#[derive(Clone, Debug, PartialEq)]
pub struct Contacts {
    /// Whether the parts are apart, touch, overlap, or are unclear.
    pub state: State,
    /// The nearest points of the parts and the faces they are on.
    pub nearest: Distance,
    /// What the parts enclose together.
    pub overlap: Overlap,
    /// The pairs of faces within the distance asked for, or whose shapes overlap, nearest first.
    pub faces: Vec<FaceContact>,
    /// What could not be measured on the faces themselves, and was measured on the meshes or left
    /// out instead.
    pub warnings: Vec<String>,
}

impl Contacts {
    fn from_parts(c: golf_clearance::Contacts, a: &MeshedFaces, b: &MeshedFaces) -> Result<Self> {
        Ok(Self {
            state: c.state,
            nearest: Distance::from_meshes(c.nearest, a, b)?,
            overlap: Overlap::from_parts(c.overlap, a, b),
            faces: c
                .faces
                .into_iter()
                .map(|c| FaceContact::from_parts(c, a, b))
                .collect::<Result<_>>()?,
            warnings: c.warnings.into_iter().map(warning).collect(),
        })
    }
}

/// Where and how `a` and `b` meet: their nearest points, what they enclose together, and each
/// pair of their faces within `within` millimetres of each other.
pub fn contacts(a: &MeshedFaces, b: &MeshedFaces, within: f64) -> Result<Contacts> {
    golf_clearance::contacts(&a.meshed, &b.meshed, within)
        .map_err(|error| contact_error(error, a, b))
        .and_then(|c| Contacts::from_parts(c, a, b))
}

/// [`contacts`] where `a` and `b` touch, overlap or are within `within` of each other, and
/// `None` where they are further apart.
pub fn contacts_within(a: &MeshedFaces, b: &MeshedFaces, within: f64) -> Result<Option<Contacts>> {
    golf_clearance::contacts_within(&a.meshed, &b.meshed, within)
        .map_err(|error| contact_error(error, a, b))?
        .map(|c| Contacts::from_parts(c, a, b))
        .transpose()
}

/// What two parts enclose together, as [`Part::overlap`] finds it.
#[derive(Clone, Debug)]
pub struct Clash {
    /// [`DiffMethod::Exact`] or [`DiffMethod::Mesh`].
    pub method: DiffMethod,
    /// Why the exact intersection was not used, where the meshes' was.
    pub fallback: Option<String>,
    /// Each solid the parts enclose together, largest first, less the
    /// [`thread_fits`](Self::thread_fits). A mesh solid's `sources` gives the face of either part
    /// each of its faces lies on.
    pub regions: Vec<DiffRegion>,
    /// The total volume of [`regions`](Self::regions), in cubic millimetres.
    pub volume: f64,
    /// How far `volume` may be from what the faces enclose together: none for the exact method,
    /// else as [`Estimate::uncertainty`] gives it.
    pub uncertainty: f64,
    /// Each thread of the first part in a thread of the second that it fits, in the order of the
    /// first part's threads, then the second's.
    pub thread_fits: Vec<ThreadFit>,
}

impl Clash {
    fn new(
        method: DiffMethod,
        fallback: Option<String>,
        regions: Vec<DiffRegion>,
        uncertainty: f64,
        fits: Vec<(&Mating, Vec<DiffRegion>)>,
    ) -> Self {
        Self {
            method,
            fallback,
            volume: volume(&regions),
            regions,
            uncertainty,
            thread_fits: fits
                .into_iter()
                .filter(|(_, regions)| !regions.is_empty())
                .map(|(mating, regions)| ThreadFit {
                    threads: mating.threads,
                    parts: [None, None],
                    volume: volume(&regions),
                    regions,
                })
                .collect(),
        }
    }
}

fn volume(regions: &[DiffRegion]) -> f64 {
    // `+ 0.` makes an empty sum, which is -0, read 0.
    regions.iter().map(|r| r.volume).sum::<f64>() + 0.
}

/// A thread of one part in a thread of the other that it fits, as [`Part::overlap`] finds it.
/// The threads' cylinders are plain, a shaft's at the major diameter and a hole's at the minor, so
/// the parts enclose up to the thread's depth together where the threads fit.
#[derive(Clone, Debug)]
pub struct ThreadFit {
    /// The first part's thread, then the second part's.
    pub threads: [ModellingThread; 2],
    /// The first part's name, then the second part's, where they have one.
    pub parts: [Option<String>; 2],
    /// Each solid the parts enclose together between the two cylinders, over the length both
    /// threads run, largest first.
    pub regions: Vec<DiffRegion>,
    /// The total volume of [`regions`](Self::regions), in cubic millimetres.
    pub volume: f64,
}

/// An external thread of one part that fits threads of two or more other parts, as
/// [`threads_fitting_several_parts`] finds it: a bolt screwed into every part it passes through,
/// which cannot clamp them together.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadInSeveralParts {
    /// The index of the part with the external thread.
    pub part: usize,
    /// The external thread.
    pub thread: ModellingThread,
    /// The thread's designation, such as `M8`.
    pub designation: String,
    /// The indices of the parts with a thread it fits, ascending.
    pub fits: Vec<usize>,
}

impl ThreadInSeveralParts {
    /// The warning to give, with the parts named by `names`, indexed as the parts were: such as
    /// `M8 thread of bolt fits threads in top and base: a bolt clamps only where the parts it
    /// passes through have clearance holes.`
    pub fn message(&self, names: &[&str]) -> String {
        let name = |i: usize| names.get(i).copied().unwrap_or("?");
        let fits = self.fits.iter().map(|&i| name(i)).collect::<Vec<_>>();
        let listed = match fits.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => fits.concat(),
        };
        format!(
            "{} thread of {} fits threads in {listed}: a bolt clamps only where the parts it \
             passes through have clearance holes.",
            self.designation,
            name(self.part)
        )
    }
}

/// Each external thread of the parts that fits threads in two or more of the other parts, in the
/// order of the parts and their threads. The parts are in one frame, as an assembly places them.
/// Threads fit as [`Part::overlap`] says.
///
/// # Errors
///
/// [`Failed`](ErrorKind::Failed) where a thread's record cannot be read.
pub fn threads_fitting_several_parts(parts: &[&Part]) -> Result<Vec<ThreadInSeveralParts>> {
    let threads = parts
        .iter()
        .map(|part| {
            part.threads()
                .into_iter()
                .map(|thread| Ok((thread, thread.side(part)?)))
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    let mut found = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        for &(thread, side) in &threads[i] {
            if side != ThreadSide::External {
                continue;
            }
            let mut fits = Vec::new();
            for (j, other) in parts.iter().enumerate() {
                if j == i {
                    continue;
                }
                for &(hole, side) in &threads[j] {
                    if side == ThreadSide::Internal
                        && Mating::of([thread, hole], [part, other])?.is_some()
                    {
                        fits.push(j);
                        break;
                    }
                }
            }
            if fits.len() >= 2 {
                found.push(ThreadInSeveralParts {
                    part: i,
                    thread,
                    designation: thread.spec(part)?.name(),
                    fits,
                });
            }
        }
    }
    Ok(found)
}

/// How far a [`Mating`]'s space reaches past the two threads' cylinders, inward and outward, as a
/// share of the distance between them. A design value, not rounding: the space holds what the
/// cylinders enclose together with room to spare, so only its ends cut that.
const THREAD_FIT_MARGIN: f64 = 0.5;

/// Two threads, one of each part, that fit, and the space about their axis that holds what their
/// cylinders enclose together.
struct Mating {
    threads: [ModellingThread; 2],
    /// On the axis, its z along the axis: the shaft thread's frame.
    frame: Location,
    /// From where to where along the frame's z both threads run.
    span: [f64; 2],
    /// The inner and outer radius of the space.
    radii: [f64; 2],
}

impl Mating {
    /// Each pair of a thread of `parts[0]` and a thread of `parts[1]` that fit, of the threads
    /// that `products`, the parts' products, keep.
    fn all(parts: [&Part; 2], products: [&Part; 2]) -> Result<Vec<Self>> {
        let [first, second] = [0, 1].map(|side| {
            let kept = products[side]
                .threads()
                .iter()
                .map(ModellingThread::debug_record_key)
                .collect::<BTreeSet<_>>();
            parts[side]
                .threads()
                .into_iter()
                .filter(|thread| kept.contains(&thread.debug_record_key()))
                .collect::<Vec<_>>()
        });
        first
            .iter()
            .flat_map(|&a| second.iter().map(move |&b| [a, b]))
            .filter_map(|threads| Self::of(threads, parts).transpose())
            .collect()
    }

    /// `None` where the threads do not fit: where either is a taper thread, they are on one side,
    /// are of a different form, size, pitch, number of starts or hand, share no length, or are
    /// further than [`BASE_TOLERANCE`](golf_core::part::BASE_TOLERANCE) from one axis over the
    /// length they share.
    fn of(threads: [ModellingThread; 2], parts: [&Part; 2]) -> Result<Option<Self>> {
        let operation = "overlap";
        let notes = [
            threads[0].note(parts[0], operation)?,
            threads[1].note(parts[1], operation)?,
        ];
        // Two taper threads' cones enclose no tube between them.
        if notes[0].side == notes[1].side
            || !mates(&notes[0].spec, &notes[1].spec)
            || notes.iter().any(|note| note.spec.taper().is_some())
        {
            return Ok(None);
        }
        let shaft = usize::from(notes[1].side == ThreadSide::External);
        let hole = 1 - shaft;
        let gap = notes[shaft].radius - notes[hole].radius;
        if gap <= 0. {
            return Ok(None);
        }
        let axes = [
            threads[shaft].axis(parts[shaft])?,
            threads[hole].axis(parts[hole])?,
        ];
        let bands = [
            threads[shaft].band(parts[shaft])?,
            threads[hole].band(parts[hole])?,
        ];
        let ends =
            bands[1].map(|t| axes[0].position_of(axes[1].origin() + axes[1].direction() * t));
        let span = [
            bands[0][0].max(ends[0].min(ends[1])),
            bands[0][1].min(ends[0].max(ends[1])),
        ];
        if span[0] >= span[1]
            || axes[0].furthest_from(&axes[1], (span[0], span[1])) > golf_core::part::BASE_TOLERANCE
        {
            return Ok(None);
        }
        let margin = THREAD_FIT_MARGIN * gap;
        Ok(Some(Self {
            threads,
            frame: Location::from_pose(*notes[shaft].frame.raw())?,
            span,
            radii: [notes[hole].radius - margin, notes[shaft].radius + margin],
        }))
    }

    /// The space as a solid: a tube about the axis between the radii, over the span.
    fn space(&self) -> Result<Part> {
        let length = self.span[1] - self.span[0];
        let middle = Location::translation(0., 0., (self.span[0] + self.span[1]) / 2.)?;
        let at = (self.frame * middle)?;
        let mut tube = Part::cylinder(self.radii[1], length, Some(&at))?;
        tube.cut(&Part::cylinder(self.radii[0], 2. * length, Some(&at))?)?;
        Ok(tube)
    }

    /// Whether every one of `points` is in the space, or within `tolerance` millimetres of it.
    fn holds(&self, points: &[Point3], tolerance: f64) -> bool {
        let origin = self.frame.position();
        let z = self.frame.vector(Vector3::Z);
        let [near, far] = self.span;
        let [inner, outer] = self.radii;
        points.iter().all(|&p| {
            let along = (p - origin).dot(z);
            let across = (p - origin - z * along).length();
            (near - tolerance..=far + tolerance).contains(&along)
                && (inner - tolerance..=outer + tolerance).contains(&across)
        })
    }
}

/// Whether threads of the two specs fit: of one form, size, pitch, number of starts and hand.
/// Their classes and allowances may differ.
fn mates(a: &golf_threads::Spec, b: &golf_threads::Spec) -> bool {
    let same = |x: f64, y: f64| (x - y).abs() <= rounding::of(x.abs().max(y.abs()));
    let size = |spec: &golf_threads::Spec| spec.basic_diameters(ThreadSide::External).major;
    a.form() == b.form()
        && a.starts() == b.starts()
        && a.hand() == b.hand()
        && same(a.pitch(), b.pitch())
        && same(size(a), size(b))
}

/// The chord [`Part::overlap`] meshes at, as a share of the larger part's box diagonal, and its
/// least and most, in millimetres.
const OVERLAP_CHORD_SHARE: f64 = 3e-5;
/// The most a face normal may turn across a triangle, in degrees.
const MESH_ANGLE: f64 = 15.;
const OVERLAP_CHORD_RANGE: [f64; 2] = [1e-3, 0.05];
/// The greatest average thickness, volume over area in millimetres, of an intersection sheet
/// excluded from overlap regions.
const SHEET: f64 = 1e-9;

impl Part {
    /// The space inside the bodies of both parts' products, and its volume. A part whose product
    /// has no bodies, such as an empty one or one of sheets, encloses nothing. It is the exact intersection where that passes
    /// [`validate`](Self::validate) and meshes closed, otherwise the intersection of the parts'
    /// meshes.
    ///
    /// Where a thread of one part fits a thread of the other, what the parts enclose together
    /// between the two cylinders over the length both threads run is a
    /// [`ThreadFit`](Clash::thread_fits), not a region of the clash. Threads fit where one is
    /// outside a shaft and the other inside a hole, they are of one form, size, pitch, number of
    /// starts and hand, and their axes are within [`BASE_TOLERANCE`](golf_core::part::BASE_TOLERANCE) of
    /// each other there. The exact intersection is cut where the threads' length ends; of the
    /// meshes' intersection, a solid is a thread fit only where all of it is between the
    /// cylinders over that length.
    ///
    /// `chord` is the meshes' chord tolerance in millimetres; by default 3e-5 of the larger box
    /// diagonal, kept between 0.001 and 0.05 mm.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where `chord` is not finite and
    ///   positive.
    /// - [`Failed`](ErrorKind::Failed) where a part's box cannot be found, or neither the exact
    ///   intersection nor the meshes' intersection can be made.
    pub fn overlap(&self, other: &Part, chord: Option<f64>) -> Result<Clash> {
        let mut clash = self.unnamed_overlap(other, chord)?;
        let names = [self.name(), other.name()].map(|name| name.map(str::to_owned));
        for fit in &mut clash.thread_fits {
            fit.parts.clone_from(&names);
        }
        Ok(clash)
    }

    /// [`overlap`](Self::overlap), with no part names in its thread fits.
    fn unnamed_overlap(&self, other: &Part, chord: Option<f64>) -> Result<Clash> {
        fn solids(part: &Part) -> Result<Option<&Part>> {
            let owners = part.product_owners("overlap")?;
            if !owners
                .iter()
                .any(|owner| matches!(owner, golf_core::part::Owner::Body(_)))
            {
                return Ok(None);
            }
            part.solid_part("overlap").map(Some)
        }
        let (Some(this), Some(that)) = (solids(self)?, solids(other)?) else {
            return Ok(Clash::new(
                DiffMethod::Exact,
                None,
                Vec::new(),
                0.,
                Vec::new(),
            ));
        };
        let matings = Mating::all([self, other], [this, that])?;
        this.overlap_of_products(that, chord, [self, other], &matings)
    }

    fn overlap_of_products(
        &self,
        other: &Part,
        chord: Option<f64>,
        original: [&Part; 2],
        matings: &[Mating],
    ) -> Result<Clash> {
        let chord = match chord {
            Some(c) if !(c.is_finite() && c > 0.) => {
                return Err(ModelError::invalid(
                    "overlap",
                    format!("the chord is {c}; give more than 0 millimetres"),
                ));
            }
            Some(c) => c,
            None => {
                let size = self
                    .bounding_box()?
                    .size()
                    .length()
                    .max(other.bounding_box()?.size().length());
                (size * OVERLAP_CHORD_SHARE).clamp(OVERLAP_CHORD_RANGE[0], OVERLAP_CHORD_RANGE[1])
            }
        };
        // The exact intersection, checked, less each mating's space, and what is in that space,
        // each solid meshed closed; else the meshes'.
        let exact = (|| {
            let mut rest = checked_boolean(self, other, golf_ops::BooleanOp::Common)?;
            let mut fits = Vec::new();
            for mating in matings {
                if rest.num_faces() == 0 {
                    fits.push((mating, Vec::new()));
                    continue;
                }
                let space = mating.space()?;
                let inside = checked_boolean(&rest, &space, golf_ops::BooleanOp::Common)?;
                rest = checked_boolean(&rest, &space, golf_ops::BooleanOp::Cut)?;
                fits.push((mating, exact_regions(&inside, chord)?));
            }
            Ok::<_, ModelError>((exact_regions(&rest, chord)?, fits))
        })();
        match exact {
            Ok((regions, fits)) => Ok(Clash::new(DiffMethod::Exact, None, regions, 0., fits)),
            Err(error) => mesh_overlap(self, other, chord, error.message, original, matings),
        }
    }
}

/// `a` and `b` combined by `op` with the kernel's Booleans, where the result passes its checks.
fn checked_boolean(a: &Part, b: &Part, op: golf_ops::BooleanOp) -> Result<Part> {
    let part = golf_ops::boolean_in_frames(
        a.part(),
        golf_spaces::Isometry3::IDENTITY,
        b.part(),
        golf_spaces::Isometry3::IDENTITY,
        op,
    )
    .map_err(|error| ModelError::kernel("overlap", error, &[]))
    .and_then(|(part, _, _)| Part::from_part(part))?;
    if let Some(issue) = part.validate().first() {
        return Err(failed(
            "overlap",
            format!(
                "the intersection fails the kernel's checks: {}",
                issue.message
            ),
        ));
    }
    Ok(part)
}

/// Each solid of `part`, meshed closed, largest first.
fn exact_regions(part: &Part, chord: f64) -> Result<Vec<DiffRegion>> {
    let mut regions = match part.num_faces() {
        0 => Vec::new(),
        _ => part
            .solids()?
            .into_iter()
            .map(|solid| crate::diff::exact_region("overlap", solid, chord, MESH_ANGLE))
            .collect::<Result<Vec<_>>>()?,
    };
    regions.sort_by(|p, q| q.volume.total_cmp(&p.volume));
    Ok(regions)
}

fn mesh_overlap(
    a: &Part,
    b: &Part,
    chord: f64,
    fallback: String,
    original: [&Part; 2],
    matings: &[Mating],
) -> Result<Clash> {
    let sides = [
        golf_clearance::MeshedFaces::borrowed_with_chord(a.part(), chord).map_err(model_error)?,
        golf_clearance::MeshedFaces::borrowed_with_chord(b.part(), chord).map_err(model_error)?,
    ];
    let both = sides[0].mesh().bounds().union(&sides[1].mesh().bounds());
    let size = (both.max - both.min).length();
    let result = match golf_facets::boolean(sides[0].mesh(), sides[1].mesh(), FacetOp::Common) {
        Ok(result) => result,
        // Only sheets where faces lie on each other: the parts touch and enclose nothing together.
        Err(golf_facets::FacetError::NotPositive(volume))
            if volume.abs() <= SHEET * size * size =>
        {
            return Ok(Clash::new(
                DiffMethod::Mesh,
                Some(fallback),
                Vec::new(),
                0.,
                Vec::new(),
            ));
        }
        Err(e) => return Err(failed("overlap", e)),
    };
    // Each face of either part is one group of the regions: the first part's, then the second's.
    let mut groups = Vec::new();
    for side in 0..2 {
        for &key in sides[side].faces() {
            let mut row = [Vec::new(), Vec::new()];
            row[side].push(ModellingFace::new(original[side].part(), key)?);
            groups.push(row);
        }
    }
    let faces: Arc<[_]> = Arc::from(groups);
    let mut deviations = golf_clearance::Deviations::new([&sides[0], &sides[1]]);
    let mut regions = Vec::new();
    for triangles in result.body.solids().map_err(|e| failed("overlap", e))? {
        let part = result
            .body
            .keep_triangles(&triangles)
            .map_err(|e| failed("overlap", e))?;
        // Where faces of the two meshes lie on each other, the Boolean can leave a closed sheet
        // that encloses nothing.
        let volume = part.volume().map_err(|e| failed("overlap", e))?;
        if part.centre().is_err() || volume.abs() <= SHEET * part.area() {
            continue;
        }
        let groups = triangles
            .iter()
            .map(|&t| {
                let source = result.sources[t]?;
                let group = sides[source.operand]
                    .mesh()
                    .groups()?
                    .get(source.triangle)?;
                let offset = if source.operand == 0 {
                    0
                } else {
                    sides[0].faces().len() as u32
                };
                Some(group + offset)
            })
            .collect::<Option<Vec<_>>>();
        let uncertainty = deviations.of(&result, triangles.iter().copied());
        let mapped = groups.is_some().then(|| faces.clone());
        regions.push((
            crate::diff::mesh_region(&part, None, groups, mapped)?,
            uncertainty,
        ));
    }
    let mut fits = matings
        .iter()
        .map(|mating| (mating, Vec::new()))
        .collect::<Vec<_>>();
    let mut rest = Vec::new();
    let mut uncertainty = 0.;
    for (region, error) in regions {
        match fits
            .iter_mut()
            .find(|(mating, _)| mating.holds(&region.points, chord))
        {
            Some((_, held)) => held.push(region),
            None => {
                uncertainty += error;
                rest.push(region);
            }
        }
    }
    for list in std::iter::once(&mut rest).chain(fits.iter_mut().map(|(_, held)| held)) {
        list.sort_by(|p, q| q.volume.total_cmp(&p.volume));
    }
    Ok(Clash::new(
        DiffMethod::Mesh,
        Some(fallback),
        rest,
        uncertainty,
        fits,
    ))
}

impl Part {
    /// The nearest points of the faces of the two parts' products, and the faces they are on.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where either product is empty.
    pub fn distance_to(&self, other: &Part) -> Result<Distance> {
        fn meshed(part: &Part) -> Result<golf_clearance::MeshedFaces<'_>> {
            let product = part.product_part_for("distance_to")?;
            if product.part().owners().next().is_none() {
                return Err(ModelError::invalid(
                    "distance_to",
                    "the part's product is empty, so it has no distance",
                ));
            }
            golf_clearance::MeshedFaces::borrowed(product.part(), None).map_err(model_error)
        }
        golf_clearance::distance(&meshed(self)?, &meshed(other)?)
            .map_err(model_error)
            .and_then(|d| Distance::from_parts(d, self, other))
    }
}

impl ModellingFace {
    /// The nearest points of the two faces, of this part or another.
    pub fn distance_to(
        &self,
        part: &Part,
        other: &ModellingFace,
        other_part: Option<&Part>,
    ) -> Result<Distance> {
        fn meshed<'a>(
            f: &ModellingFace,
            part: &'a Part,
        ) -> Result<golf_clearance::MeshedFaces<'a>> {
            let key = f.key_at(part, "distance_to")?;
            golf_clearance::MeshedFaces::borrowed(part.part(), Some(&BTreeSet::from([key])))
                .map_err(model_error)
        }
        golf_clearance::distance(
            &meshed(self, part)?,
            &meshed(other, other_part.unwrap_or(part))?,
        )
        .map_err(model_error)
        .and_then(|d| Distance::from_parts(d, part, other_part.unwrap_or(part)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlap_failure_names_the_face_of_the_second_operand() {
        let first = Part::cuboid(3., 4., 5., None).expect("first box");
        let second = Part::cuboid(6., 7., 8., None).expect("second box");
        let face = second.faces()[0];
        assert_eq!(face.debug_record_key(), first.faces()[0].debug_record_key());
        let a = MeshedFaces::of_part(&first, None).expect("first mesh");
        let b = MeshedFaces::of_part(&second, None).expect("second mesh");
        let kernel = || ClearanceError::Kernel {
            operation: "intersect",
            error: golf_ops::OpError::OpenRegion(1, face.selected_key()),
        };
        let overlap = golf_clearance::Overlap::Failed {
            error: kernel(),
            estimate: None,
        };
        let Overlap::Failed { error, .. } = Overlap::from_parts(overlap, &a, &b) else {
            panic!("failed overlap")
        };
        for detail in [error, contact_error(kernel(), &a, &b)] {
            assert_eq!(detail.operand_indices.as_ref(), &[Some(1)]);
            assert_eq!(
                detail.entities[0].expect("tool face").stable_entity_id(),
                face.stable_entity_id()
            );
        }
    }
}
