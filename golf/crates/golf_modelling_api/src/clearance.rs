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

use crate::BoundingBox;
use crate::DiffMethod;
use crate::DiffRegion;
use crate::EntityId;
use crate::ErrorKind;
use crate::Mesh;
use crate::ModelError;
use crate::ModellingFace;
use crate::Part;
use crate::Result;
use crate::SurfaceKind;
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
                if selected.id() != face.id() {
                    return Err(ModelError::invalid(
                        "meshed_faces",
                        "a mesh face changed since meshing",
                    ));
                }
                part.face(&selected.id()).map(|f| f.selected_key())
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

impl From<golf_clearance::Overlap> for Overlap {
    fn from(o: golf_clearance::Overlap) -> Self {
        match o {
            golf_clearance::Overlap::None => Self::None,
            golf_clearance::Overlap::Volume { volume, bounds, .. } => Self::Volume {
                volume,
                bounding_box: bounds.map(bounding_box),
            },
            golf_clearance::Overlap::Inside { inner } => Self::Inside { inner },
            golf_clearance::Overlap::Failed { error, estimate } => Self::Failed {
                error: model_error(error),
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
            overlap: c.overlap.into(),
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
        .map_err(model_error)
        .and_then(|c| Contacts::from_parts(c, a, b))
}

/// [`contacts`] where `a` and `b` touch, overlap or are within `within` of each other, and
/// `None` where they are further apart.
pub fn contacts_within(a: &MeshedFaces, b: &MeshedFaces, within: f64) -> Result<Option<Contacts>> {
    golf_clearance::contacts_within(&a.meshed, &b.meshed, within)
        .map_err(model_error)?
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
    /// Each solid the parts enclose together, largest first. A mesh solid's `sources` gives the
    /// face of either part each of its faces lies on.
    pub regions: Vec<DiffRegion>,
    /// The total volume of [`regions`](Self::regions), in cubic millimetres.
    pub volume: f64,
    /// How far `volume` may be from what the faces enclose together: none for the exact method,
    /// else as [`Estimate::uncertainty`] gives it.
    pub uncertainty: f64,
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
            return Ok(Clash {
                method: DiffMethod::Exact,
                fallback: None,
                regions: Vec::new(),
                volume: 0.,
                uncertainty: 0.,
            });
        };
        this.overlap_of_products(that, chord, [self, other])
    }

    fn overlap_of_products(
        &self,
        other: &Part,
        chord: Option<f64>,
        original: [&Part; 2],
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
        // The exact intersection, checked, and each of its solids meshed closed; else the meshes'.
        let exact = golf_ops::boolean_in_frames(
            self.part(),
            golf_spaces::Isometry3::IDENTITY,
            other.part(),
            golf_spaces::Isometry3::IDENTITY,
            golf_ops::BooleanOp::Common,
        )
        .map_err(|error| ModelError::kernel("overlap", error, &[]))
        .and_then(|(part, _, _)| Part::from_part(part))
        .and_then(|common| {
            if let Some(issue) = common.validate().first() {
                return Err(failed(
                    "overlap",
                    format!(
                        "the intersection fails the kernel's checks: {}",
                        issue.message
                    ),
                ));
            }
            match common.num_faces() {
                0 => Ok(Vec::new()),
                _ => common
                    .solids()?
                    .into_iter()
                    .map(|solid| crate::diff::exact_region("overlap", solid, chord, MESH_ANGLE))
                    .collect::<Result<Vec<_>>>(),
            }
        });
        match exact {
            Ok(mut regions) => {
                regions.sort_by(|p, q| q.volume.total_cmp(&p.volume));
                Ok(Clash {
                    method: DiffMethod::Exact,
                    fallback: None,
                    // `+ 0.` makes an empty sum, which is -0, read 0.
                    volume: regions.iter().map(|r| r.volume).sum::<f64>() + 0.,
                    regions,
                    uncertainty: 0.,
                })
            }
            Err(error) => mesh_overlap(self, other, chord, error.message, original),
        }
    }
}

fn mesh_overlap(
    a: &Part,
    b: &Part,
    chord: f64,
    fallback: String,
    original: [&Part; 2],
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
            return Ok(Clash {
                method: DiffMethod::Mesh,
                fallback: Some(fallback),
                regions: Vec::new(),
                volume: 0.,
                uncertainty: 0.,
            });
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
    let mut uncertainty = 0.;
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
        uncertainty += deviations.of(&result, triangles.iter().copied());
        let mapped = groups.is_some().then(|| faces.clone());
        regions.push(crate::diff::mesh_region(&part, None, groups, mapped)?);
    }
    regions.sort_by(|p, q| q.volume.total_cmp(&p.volume));
    Ok(Clash {
        method: DiffMethod::Mesh,
        fallback: Some(fallback),
        volume: regions.iter().map(|r| r.volume).sum::<f64>() + 0.,
        regions,
        uncertainty,
    })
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
