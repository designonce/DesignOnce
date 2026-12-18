/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;
use std::fmt::Write as _;
use std::panic::AssertUnwindSafe;
use std::str::FromStr;
use std::sync::Arc;

use golf_facets::FacetBody;
use golf_facets::FacetOp;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::BoundingBox;
use crate::ErrorKind;
use crate::MeshIssueKind;
use crate::ModelError;
use crate::ModellingFace;
use crate::Part;
use crate::Result;

const OPERATION: &str = "diff";

/// How a [`Diff`] is computed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DiffMethod {
    /// The exact Booleans where their results pass the checks, else the mesh Booleans.
    #[default]
    Auto,
    /// The kernel's Booleans of the parts' faces.
    Exact,
    /// Booleans of the parts' meshes.
    Mesh,
}

impl DiffMethod {
    /// The method's name: `"auto"`, `"exact"` or `"mesh"`, which [`FromStr`] reads back.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Exact => "exact",
            Self::Mesh => "mesh",
        }
    }
}

impl fmt::Display for DiffMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for DiffMethod {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self> {
        [Self::Auto, Self::Exact, Self::Mesh]
            .into_iter()
            .find(|m| m.name() == s)
            .ok_or_else(|| {
                ModelError::invalid(
                    OPERATION,
                    format!("the method is {s:?}; give \"auto\", \"exact\" or \"mesh\""),
                )
            })
    }
}

/// The options of [`Part::diff`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffOptions {
    /// Maximum meshing chord, in millimetres; mesh comparisons may use a finer chord.
    /// `None` takes a thousandth of the larger part's box diagonal, from 0.001 to 0.25.
    pub chord: Option<f64>,
    /// How far, in degrees, the normals may turn across one triangle.
    pub angle: f64,
    /// Which Booleans to use.
    pub method: DiffMethod,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            chord: None,
            angle: 15.,
            method: DiffMethod::Auto,
        }
    }
}

/// Where two parts differ and what they share, each as its solids, largest first.
#[derive(Clone, Debug)]
pub struct Diff {
    /// Inside the first part and outside the second.
    pub removed: Vec<DiffRegion>,
    /// Inside the second part and outside the first.
    pub added: Vec<DiffRegion>,
    /// Inside both. With `removed` it makes up the first part, so the removed and added regions
    /// can be drawn on it.
    pub common: Vec<DiffRegion>,
    /// [`DiffMethod::Exact`] or [`DiffMethod::Mesh`].
    pub method: DiffMethod,
    /// Why the exact Booleans were not used, where [`DiffMethod::Auto`] fell back to the meshes.
    pub fallback: Option<String>,
    /// Why each source face was kept separate instead of grouping matched surfaces.
    pub face_matching_fallback: Option<String>,
    /// The chord actually used for the regions, in millimetres; at most the requested chord.
    pub chord: f64,
    /// For the mesh Booleans, how far either part's mesh may be from its faces.
    pub deviation: Option<f64>,
    /// How many removed or added regions of the mesh Booleans were left out: those no deeper than
    /// `deviation`, those of no volume, and pairs of a removed and an added region that fill the
    /// same space, with each mesh vertex within twice `deviation` of the other's triangles.
    pub ignored: usize,
}

type SourceFaces = Arc<[[Vec<ModellingFace>; 2]]>;

/// The volumes of the added, removed and common regions in mm³, and added minus removed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffTotals {
    /// The added regions' volume, in cubic millimetres.
    pub added: f64,
    /// The removed regions' volume, in cubic millimetres.
    pub removed: f64,
    /// The common regions' volume, in cubic millimetres.
    pub common: f64,
    /// The added volume less the removed volume, in cubic millimetres.
    pub net: f64,
}

/// One solid of a [`Diff`]: a closed mesh in the parts' coordinates, with its measurements.
/// An exact region owns the generated solid returned through [`Self::part`]. It keeps
/// neither input part.
#[derive(Clone, Debug)]
pub struct DiffRegion {
    /// Anticlockwise about the outside.
    pub points: Vec<Point3>,
    /// Each triangle as three indices into [`points`](Self::points).
    pub triangles: Vec<[u32; 3]>,
    /// The region's volume, in cubic millimetres.
    pub volume: f64,
    /// The centre of the region's volume.
    pub centre: Point3,
    /// The box round the region.
    pub bounding_box: BoundingBox,
    /// For a removed or added region of the mesh Booleans, the furthest the corners, side
    /// midpoints and centres of its triangles are from the other part's mesh.
    pub depth: Option<f64>,
    /// The solid of the exact Booleans the region is a mesh of.
    solid: Option<Arc<Part>>,
    /// For a region of the mesh Booleans, each triangle's group, an index into `faces`.
    groups: Option<Vec<u32>>,
    /// For the mesh Booleans, each group's faces of the first part and of the second. A diff
    /// makes faces of the two parts on one surface one group; a clash makes a group of each face.
    faces: Option<SourceFaces>,
}

/// A face of [`DiffRegion::part`] and the faces of the two parts it lies on.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionFace {
    /// The face of the region's part.
    pub face: ModellingFace,
    /// The faces of the first part, then of the second, each in key order.
    pub sources: [Vec<ModellingFace>; 2],
}

/// Independent relative accuracy required of each part's volume balance.
const ADD_UP: f64 = 1e-6;

/// The angle, in degrees, at which [`DiffRegion::part`] splits a mesh region into faces.
const REGION_FACE_ANGLE: f64 = 30.;

/// The default chord's share of the larger part's box diagonal.
const CHORD_SHARE: f64 = 1e-3;

/// The least and most default chord, in millimetres.
const CHORD_RANGE: [f64; 2] = [1e-3, 0.25];

/// How many regions of each kind [`Diff::summary`] lists one by one.
const LISTED: usize = 20;

impl Part {
    /// Where the bodies of `other`'s product differ from those of this part's product and what they
    /// share, each as solids. An empty product has no solids. Neither part changes.
    ///
    /// # Errors
    ///
    /// - [`Unsupported`](ErrorKind::Unsupported) where a product has sheets or wireframes but no
    ///   bodies.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) where the angle or chord of `options` is
    ///   not positive and finite, or either part has an edge used an odd number of times.
    /// - [`Failed`](ErrorKind::Failed) where the Booleans that `options` asks for fail.
    pub fn diff(&self, other: &Part, options: &DiffOptions) -> Result<Diff> {
        fn solids<'a>(part: &'a Part, whose: &str) -> Result<&'a Part> {
            let owners = part.product_owners(OPERATION)?;
            if !owners.is_empty()
                && !owners
                    .iter()
                    .any(|owner| matches!(owner, golf_core::part::Owner::Body(_)))
            {
                return Err(ModelError::new(
                    ErrorKind::Unsupported,
                    OPERATION,
                    format!("the {whose} part's product has no solids; a diff compares solids"),
                ));
            }
            part.solid_part(OPERATION)
        }
        solids(self, "first")?.diff_of_products(solids(other, "second")?, options, [self, other])
    }

    fn diff_of_products(
        &self,
        other: &Part,
        options: &DiffOptions,
        original: [&Part; 2],
    ) -> Result<Diff> {
        if !(options.angle.is_finite() && options.angle > 0.) {
            return Err(ModelError::invalid(
                OPERATION,
                format!("the angle is {}; give more than 0 degrees", options.angle),
            ));
        }
        let chord = match options.chord {
            Some(c) if !(c.is_finite() && c > 0.) => {
                return Err(ModelError::invalid(
                    OPERATION,
                    format!("the chord is {c}; give more than 0 millimetres"),
                ));
            }
            Some(c) => c,
            None => {
                let size =
                    golf_core::mesh::size(self.part()).max(golf_core::mesh::size(other.part()));
                (size * CHORD_SHARE).clamp(CHORD_RANGE[0], CHORD_RANGE[1])
            }
        };
        let angle = options.angle;
        for (whose, part) in [("first", self), ("second", other)] {
            let open = part.closedness(OPERATION)?.odd;
            if open > 0 {
                return Err(ModelError::invalid(
                    OPERATION,
                    format!(
                        "the {whose} part is not closed: {open} edges are used an odd number of \
                         times"
                    ),
                ));
            }
        }
        match options.method {
            DiffMethod::Exact => exact(self, other, chord, angle),
            DiffMethod::Mesh => caught("the mesh Booleans", || {
                meshed(self, other, original, chord, angle, None)
            }),
            DiffMethod::Auto => auto(exact(self, other, chord, angle), |why| {
                caught("the mesh Booleans", || {
                    meshed(self, other, original, chord, angle, Some(why))
                })
            }),
        }
    }
}

fn auto(exact: Result<Diff>, mesh: impl FnOnce(String) -> Result<Diff>) -> Result<Diff> {
    match exact {
        Ok(diff) => Ok(diff),
        Err(error) => mesh(error.message.clone()).map_err(|mut mesh| {
            mesh.message = format!(
                "the exact Booleans failed ({}) and so did the mesh Booleans ({})",
                error.message, mesh.message
            );
            mesh
        }),
    }
}

fn failed(error: impl fmt::Display) -> ModelError {
    ModelError::new(ErrorKind::Failed, OPERATION, error.to_string())
}

/// `f`'s result, or a [`Failed`](ErrorKind::Failed) error where it panics.
fn caught<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(failed(format!("{what} panicked"))))
}

fn exact(a: &Part, b: &Part, chord: f64, angle: f64) -> Result<Diff> {
    let query = |what, left: &Part, right: &Part, op| {
        caught(what, || {
            golf_ops::boolean_in_frames(
                left.part(),
                golf_spaces::Isometry3::IDENTITY,
                right.part(),
                golf_spaces::Isometry3::IDENTITY,
                op,
            )
            .map_err(|error| ModelError::kernel(what, error, &[]))
            .and_then(|(part, _, _)| Part::from_part(part))
        })
    };
    // A single failure sends the entire partition to the fallback. Avoid tracing the
    // other intersections when their results would have to be discarded.
    let checked = |what: &'static str, left: &Part, right: &Part, op| {
        let result = query(what, left, right, op);
        let part = result.map_err(|e| failed(format!("{what}: {}", e.message)))?;
        match part.validate().first() {
            Some(issue) => Err(failed(format!(
                "{what} fails the kernel's checks: {}",
                issue.message
            ))),
            None => Ok((what, part)),
        }
    };
    let removed = checked("a.cut(b)", a, b, golf_ops::BooleanOp::Cut)?;
    let added = checked("b.cut(a)", b, a, golf_ops::BooleanOp::Cut)?;
    let common = checked("a.intersect(b)", a, b, golf_ops::BooleanOp::Common)?;
    volumes_add_up(a, b, [&removed.1, &added.1, &common.1], chord, angle)?;
    let regions = |(what, part): &(&str, Part)| -> Result<Vec<DiffRegion>> {
        let mut regions = caught(what, || part.solids())?
            .into_iter()
            .map(|solid| exact_region(what, solid, chord, angle))
            .collect::<Result<Vec<_>>>()?;
        regions.sort_by(|p, q| q.volume.total_cmp(&p.volume));
        Ok(regions)
    };
    Ok(Diff {
        removed: regions(&removed)?,
        added: regions(&added)?,
        common: regions(&common)?,
        method: DiffMethod::Exact,
        fallback: None,
        face_matching_fallback: None,
        chord,
        deviation: None,
        ignored: 0,
    })
}

/// Check a finite discrepancy against the independent relative accuracy and the measured
/// uncertainty. The smaller rounding allowance covers exact inputs with zero reported error.
fn conserved(off: f64, whole: f64, errors: f64) -> Option<bool> {
    (errors.is_finite() && whole.is_finite() && off.is_finite())
        .then(|| off <= ADD_UP * whole.abs() && off <= errors + rounding::of(whole.abs()))
}

/// An error unless `removed` and `common` make up `a`'s volume and `added` and `common` `b`'s,
/// each within both the relative limit and the estimated uncertainty, and unless,
/// where `common` has no volume, no point of either part's mesh is inside the other's.
fn volumes_add_up(
    a: &Part,
    b: &Part,
    [removed, added, common]: [&Part; 3],
    chord: f64,
    angle: f64,
) -> Result<()> {
    let measured = |part: &Part| caught("volume", || Ok((part.volume()?, part.volume_error()?)));
    let [a_m, b_m, r_m, add_m, c_m] = [a, b, removed, added, common].map(measured);
    let [(va, ea), (vb, eb), (vr, er), (vadd, eadd), (vc, ec)] = [a_m?, b_m?, r_m?, add_m?, c_m?];
    for (what, sum, whole, errors) in [
        ("a.cut(b) and a.intersect(b)", vr + vc, va, er + ec + ea),
        ("b.cut(a) and a.intersect(b)", vadd + vc, vb, eadd + ec + eb),
    ] {
        let off = (sum - whole).abs();
        let agrees = conserved(off, whole, errors).ok_or_else(|| {
            failed(format!(
                "the volume check for {what} has a non-finite measurement or uncertainty"
            ))
        })?;
        if !agrees {
            return Err(failed(format!(
                "the volumes of {what} do not add up to the part's: off by {:.1e} relative",
                off / whole.abs()
            )));
        }
    }
    // An empty part holds no point of the other.
    let empty = |part: &Part| part.part().owners().next().is_none();
    if vc.abs() > ADD_UP * va.abs().min(vb.abs()) || empty(a) || empty(b) {
        return Ok(());
    }
    let [box_a, box_b] = [a, b].map(|p| caught("bounding_box", || p.bounding_box()));
    let [box_a, box_b] = [box_a?, box_b?];
    let (low, high) = (box_a.min.max(box_b.min), box_a.max.min(box_b.max));
    if high.x < low.x || high.y < low.y || high.z < low.z {
        return Ok(());
    }
    let mesh = |part: &Part| -> Result<(FacetBody, f64)> {
        let mesh = caught("mesh", || part.mesh(chord, angle))?;
        let deviation = mesh.deviation.unwrap_or(chord);
        Ok((
            FacetBody::new(mesh.points, mesh.triangles).map_err(failed)?,
            deviation,
        ))
    };
    let [(mesh_a, da), (mesh_b, db)] = [mesh(a)?, mesh(b)?];
    let within = |points: &FacetBody, body: &FacetBody, deviation: f64| {
        points
            .points()
            .iter()
            .any(|p| body.contains(p) && body.closest(p).is_some_and(|c| c.distance > deviation))
    };
    match within(&mesh_b, &mesh_a, da) || within(&mesh_a, &mesh_b, db) {
        true => Err(failed(
            "a.intersect(b) has no volume, but a point of one part is inside the other",
        )),
        false => Ok(()),
    }
}

/// The region of a solid of an exact result, refused where its mesh is not closed.
pub(crate) fn exact_region(what: &str, solid: Part, chord: f64, angle: f64) -> Result<DiffRegion> {
    let mesh = caught(what, || solid.mesh(chord, angle))?;
    if let Some(issue) = mesh
        .issues
        .iter()
        .find(|i| i.kind != MeshIssueKind::Collapsed)
    {
        return Err(failed(format!(
            "the mesh of {what} is not closed: {}",
            issue.message
        )));
    }
    Ok(DiffRegion {
        volume: caught(what, || solid.volume())?,
        centre: caught(what, || solid.centre())?,
        bounding_box: caught(what, || solid.bounding_box())?,
        depth: None,
        points: mesh.points,
        triangles: mesh.triangles,
        solid: Some(Arc::new(solid)),
        groups: None,
        faces: None,
    })
}

/// The smallest deviation the mesh Booleans take for a mesh, relative to its size.
const MIN_DEVIATION: f64 = 1e-6;

/// How many times the deviation the mesh Booleans move each mesh outward by.
const OFFSET_DEVIATIONS: f64 = 2.;

/// The greatest separation in millimetres for source faces grouped into one mesh-region face.
const SAME_SURFACE: f64 = 1e-2;

/// Maximum number of finer mesh attempts after the requested chord; a retry policy, not rounding.
const MESH_RETRY_LIMIT: usize = 2;

/// Chord multiplier for each retry; a retry policy, not a geometric tolerance.
const MESH_RETRY_FACTOR: f64 = 0.5;

#[derive(Debug, thiserror::Error)]
enum MeshAttemptError {
    #[error("{0}")]
    Refine(Box<ModelError>),
    #[error(transparent)]
    Terminal(#[from] Box<ModelError>),
}

impl From<ModelError> for MeshAttemptError {
    fn from(error: ModelError) -> Self {
        Self::Terminal(Box::new(error))
    }
}

fn retry_mesh<T>(
    mut chord: f64,
    mut attempt: impl FnMut(f64) -> std::result::Result<T, MeshAttemptError>,
) -> Result<T> {
    let mut tried = Vec::new();
    loop {
        tried.push(chord);
        match attempt(chord) {
            Ok(result) => return Ok(result),
            Err(MeshAttemptError::Terminal(error)) => return Err(*error),
            Err(MeshAttemptError::Refine(mut error)) => {
                let next = chord * MESH_RETRY_FACTOR;
                if tried.len() > MESH_RETRY_LIMIT
                    || !(next.is_finite() && next > 0. && next < chord)
                {
                    error.message = format!(
                        "mesh refinement exhausted at chords {tried:?}: {}",
                        error.message
                    );
                    return Err(*error);
                }
                chord = next;
            }
        }
    }
}

fn meshed(
    a: &Part,
    b: &Part,
    original: [&Part; 2],
    chord: f64,
    angle: f64,
    fallback: Option<String>,
) -> Result<Diff> {
    retry_mesh(chord, |used| {
        mesh_attempt(a, b, original, used, angle, fallback.clone())
    })
}

fn mesh_attempt(
    a: &Part,
    b: &Part,
    original: [&Part; 2],
    chord: f64,
    angle: f64,
    fallback: Option<String>,
) -> std::result::Result<Diff, MeshAttemptError> {
    let (faces, face_matching_fallback) =
        DiffRegion::face_groups([a, b], a.match_faces(b, SAME_SURFACE));
    // By part, as the two parts' faces can have the same ids.
    let [of_a, of_b] = [0, 1].map(|side| {
        faces
            .iter()
            .enumerate()
            .flat_map(|(g, sides)| sides[side].iter().map(move |&id| (id, g as u32)))
            .collect::<HashMap<_, _>>()
    });
    let faces: SourceFaces = faces
        .iter()
        .map(|group| {
            let mut row = [Vec::new(), Vec::new()];
            for side in 0..2 {
                for f in &group[side] {
                    row[side].push(original[side].debug_face_by_record_key(&f.debug_record_key())?);
                }
            }
            Ok(row)
        })
        .collect::<Result<_>>()?;
    let (a, da) = closed_facets("the first part", 0, a, chord, angle, &of_a)?;
    let (b, db) = closed_facets("the second part", 1, b, chord, angle, &of_b)?;
    let deviation = da.max(db);
    let distance = OFFSET_DEVIATIONS * deviation;
    let (a_out, b_out) = (Offset::new(&a, distance)?, Offset::new(&b, distance)?);
    // A mesh whose triangles cross, other than walls inside it, can make the Booleans fail.
    let crossing = |e: ModelError| {
        let named = [("first", &a), ("second", &b)]
            .into_iter()
            .find_map(|(whose, body)| {
                body.issues().iter().find_map(|issue| match issue {
                    golf_facets::FacetIssue::Crossing { .. } => Some((whose, *issue)),
                    golf_facets::FacetIssue::Turned { .. } => None,
                })
            });
        match named {
            Some((whose, issue)) => failed(format!(
                "{}; the mesh of the {whose} part has triangles that cross that are not walls \
                 inside it ({issue})",
                e.message
            )),
            None => e,
        }
    };
    let removed = regions(&a, &b_out, FacetOp::Cut, Some(deviation), &faces).map_err(crossing)?;
    let added = regions(&b, &a_out, FacetOp::Cut, Some(deviation), &faces).map_err(crossing)?;
    let common = regions(&a, &b_out, FacetOp::Common, None, &faces).map_err(crossing)?;
    let (kept_removed, kept_added, both) = not_in_both(removed.regions, added.regions, deviation);
    Ok(Diff {
        face_matching_fallback,
        ignored: removed.ignored + added.ignored + both,
        removed: kept_removed,
        added: kept_added,
        common: common.regions,
        method: DiffMethod::Mesh,
        fallback,
        chord,
        deviation: Some(deviation),
    })
}

/// `removed` and `added` without each pair of a removed and an added region that fill the same
/// space to within twice `deviation` at their mesh vertices, and how many regions that leaves out.
/// A removed region is outside the second part and an added region is inside it, so the two cannot
/// fill the same space. Such a
/// pair comes from the meshes and not from the parts: where a part has a thin wedge, as where a
/// slot cuts the wall of a hole at a shallow angle, the mesh moved outward can cross itself there,
/// and where both parts have the wedge, the two Booleans find the same solid.
fn not_in_both(
    removed: Vec<DiffRegion>,
    mut added: Vec<DiffRegion>,
    deviation: f64,
) -> (Vec<DiffRegion>, Vec<DiffRegion>, usize) {
    let mut kept = Vec::with_capacity(removed.len());
    let mut left_out = 0;
    for region in removed {
        match added
            .iter()
            .position(|other| same_space(&region, other, deviation))
        {
            Some(i) => {
                added.remove(i);
                left_out += 2;
            }
            None => kept.push(region),
        }
    }
    (kept, added, left_out)
}

/// Whether the regions' measurements agree and every vertex of either mesh lies within twice
/// `deviation` of the other's triangles.
fn same_space(p: &DiffRegion, q: &DiffRegion, deviation: f64) -> bool {
    let (a, b) = (&p.bounding_box, &q.bounding_box);
    let size = a.max - a.min;
    let box_area = 2. * (size.x * size.y + size.y * size.z + size.z * size.x);
    let corners = [
        a.min.x - b.min.x,
        a.min.y - b.min.y,
        a.min.z - b.min.z,
        a.max.x - b.max.x,
        a.max.y - b.max.y,
        a.max.z - b.max.z,
    ];
    if !corners.iter().all(|d| d.abs() <= deviation)
        || (p.centre - q.centre).length() > deviation
        || (p.volume - q.volume).abs() > deviation * box_area
    {
        return false;
    }
    let within = |source: &DiffRegion, target: &DiffRegion| {
        FacetBody::new(target.points.clone(), target.triangles.clone()).is_ok_and(|body| {
            source.points.iter().all(|point| {
                body.closest(point)
                    .is_some_and(|closest| closest.distance <= 2. * deviation)
            })
        })
    };
    within(p, q) && within(q, p)
}

struct MeshSource {
    face: ModellingFace,
    operand: usize,
    body: golf_core::geometry::BodyKey,
    shell: golf_core::geometry::ShellKey,
    group: u32,
}

/// The part's closed mesh, each triangle's group that of its face in `group_of`.
fn closed_facets(
    whose: &str,
    operand: usize,
    part: &Part,
    chord: f64,
    angle: f64,
    group_of: &HashMap<ModellingFace, u32>,
) -> std::result::Result<(FacetBody, f64), MeshAttemptError> {
    let mesh = caught(whose, || part.mesh(chord, angle))?;
    // The hole a face without triangles leaves would be filled flat, which is not the part.
    if let Some(issue) = mesh
        .issues
        .iter()
        .find(|i| i.kind == MeshIssueKind::FaceNotMeshed)
    {
        return Err(failed(format!(
            "the mesh of {whose} leaves out a face: {}",
            issue.message
        ))
        .into());
    }
    let deviation = mesh.deviation.unwrap_or(chord);
    let mut owner_of = HashMap::new();
    for (shell, record) in part.part().shells() {
        if let Some(body) = part.part().shell_body(shell).map_err(failed)? {
            owner_of.extend(record.face_keys().map(|face| (face, (body, shell))));
        }
    }
    let sources = mesh
        .unique_faces
        .iter()
        .map(|&face| {
            let key = face.key_at(part, OPERATION)?;
            let &(body, shell) = owner_of
                .get(&key)
                .ok_or_else(|| failed(format!("{whose} has a face without a source body")))?;
            let &group = group_of
                .get(&face)
                .ok_or_else(|| failed(format!("{whose} has a face match_faces did not list")))?;
            Ok(MeshSource {
                face,
                operand,
                body,
                shell,
                group,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let body_labels = mesh
        .triangle_face_indices
        .iter()
        .map(|&face| sources[face as usize].body)
        .collect::<Vec<_>>();
    let body = FacetBody::new(mesh.points, mesh.triangles)
        .and_then(|b| b.with_groups(mesh.triangle_face_indices))
        .map_err(failed)?;
    let mut meetings = HashMap::new();
    check_mesh_crossings(whose, part, &body, &[], &sources, &mut meetings, false)?;
    let (body, deviation, fills) = fuse_mesh_solids(whose, body, &body_labels, deviation)?;
    check_mesh_crossings(whose, part, &body, &fills, &sources, &mut meetings, true)?;
    let groups = body
        .groups()
        .ok_or_else(|| failed("the mesh lost its source faces"))?
        .iter()
        .map(|&index| sources[index as usize].group)
        .collect();
    Ok((body.with_groups(groups).map_err(failed)?, deviation))
}

fn check_mesh_crossings(
    whose: &str,
    part: &Part,
    body: &FacetBody,
    fills: &[bool],
    sources: &[MeshSource],
    meetings: &mut HashMap<[usize; 2], golf_core::intersect::Meeting>,
    clipped: bool,
) -> std::result::Result<(), MeshAttemptError> {
    let groups = body
        .groups()
        .ok_or_else(|| failed("mesh validation needs source faces"))?;
    for issue in body.issues() {
        let golf_facets::FacetIssue::Crossing { triangles: [a, b] } = *issue else {
            continue;
        };
        let [a, b] = if groups[a] <= groups[b] {
            [a, b]
        } else {
            [b, a]
        };
        let pair = [groups[a] as usize, groups[b] as usize];
        let [i, j] = pair;
        let source = [&sources[i], &sources[j]];
        let error = |reason: &str| {
            let mut error = failed(format!(
                "the mesh of {whose} has a proper crossing ({reason}) between source faces {:?} in shells {:?}",
                source.map(|s| s.face.stable_id()), source.map(|s| s.shell)))
                .selections(source.map(|s| crate::EntityHandle::Face(s.face)));
            error.operand_indices = source.map(|s| Some(s.operand)).into();
            error
        };
        if source[0].body != source[1].body {
            if clipped {
                return Err(error("unresolved crossing between material bodies").into());
            }
            continue;
        }
        if fills.get(a).copied().unwrap_or(false) || fills.get(b).copied().unwrap_or(false) {
            continue;
        }
        let first = part
            .part()
            .face(source[0].face.key_at(part, OPERATION)?)
            .map_err(failed)?;
        let second = part
            .part()
            .face(source[1].face.key_at(part, OPERATION)?)
            .map_err(failed)?;
        let (Some(ga), Some(gb)) = (
            first.parametric_geometry().map_err(failed)?,
            second.parametric_geometry().map_err(failed)?,
        ) else {
            return Err(error("fixed mesh face").into());
        };
        if i == j {
            return Err(MeshAttemptError::Refine(Box::new(error(
                "same analytic face",
            ))));
        }
        let tolerance = [first.record(), second.record()]
            .into_iter()
            .flat_map(|face| face.edges_uncached())
            .try_fold(golf_core::geometry::BASE_TOLERANCE, |t, edge| {
                part.part()
                    .edge(edge)
                    .map(|edge| t.max(edge.tolerance()))
                    .map_err(failed)
            })?;
        let triangles = [a, b].map(|t| body.triangles()[t].map(|p| body.points()[p as usize]));
        let classification = source_crossing(
            [&ga, &gb],
            triangles,
            tolerance,
            [first.record().tolerance(), second.record().tolerance()],
            meetings,
            pair,
        )?;
        match classification {
            SourceCrossing::Contact => {}
            SourceCrossing::Refine => {
                return Err(MeshAttemptError::Refine(Box::new(error(
                    "no complete source contact",
                ))));
            }
            SourceCrossing::InteriorSection => {
                let sides = [
                    triangle_sides(&gb.surface, triangles[0], triangles[1][0]),
                    triangle_sides(&ga.surface, triangles[1], triangles[0][0]),
                ];
                return Err(error(&format!(
                    "{classification:?}, tolerance {tolerance}, sides {sides:?}"
                ))
                .into());
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceCrossing {
    InteriorSection,
    Contact,
    Refine,
}

fn triangle_sides(
    surface: &golf_core::geometry::PlacedOwnerRef<'_, golf_core::geometry::Surface>,
    points: [Point3; 3],
    hint_point: Point3,
) -> Option<[f64; 3]> {
    let hint = surface.project(&hint_point, None).ok()?;
    let side = |point: Point3| {
        let uv = surface.project(&point, Some(hint)).ok()?;
        let normal = surface.outward_normal(uv, true)?;
        let value = (point - surface.point(uv)).dot(normal);
        value.is_finite().then_some(value)
    };
    Some([side(points[0])?, side(points[1])?, side(points[2])?])
}

/// Fractions of a complete source section checked for strict membership in both trimmed faces.
const SECTION_PROBES: [f64; 3] = [0.5, 0.25, 0.75];

fn source_crossing(
    geometry: [&golf_core::geometry::FaceGeometry<'_>; 2],
    triangles: [[Point3; 3]; 2],
    tolerance: f64,
    face_tolerances: [f64; 2],
    meetings: &mut HashMap<[usize; 2], golf_core::intersect::Meeting>,
    pair: [usize; 2],
) -> Result<SourceCrossing> {
    let [a, b] = geometry;
    let (Some(left), Some(right)) = (
        triangle_sides(&b.surface, triangles[0], triangles[1][0]),
        triangle_sides(&a.surface, triangles[1], triangles[0][0]),
    ) else {
        return Ok(SourceCrossing::Refine);
    };
    let straddles = [left, right].iter().any(|values| {
        values.iter().any(|&v| v > tolerance) && values.iter().any(|&v| v < -tolerance)
    });
    let meeting = match meetings.entry(pair) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
            golf_core::intersect::face_face(a.clone(), b.clone(), golf_spaces::Tolerance::Default)
                .map_err(failed)?,
        ),
    };
    Ok(match meeting {
        golf_core::intersect::Meeting::Coincident => SourceCrossing::Contact,
        golf_core::intersect::Meeting::Segments(segments) => {
            for segment in segments.iter().filter(|s| s.complete && !s.touching) {
                for fraction in SECTION_PROBES {
                    let point = segment.point(fraction * segment.curve.span());
                    let (Some(ua), Some(ub)) = (a.uv(&point), b.uv(&point)) else {
                        return Ok(SourceCrossing::Refine);
                    };
                    if a.domain
                        .locate(golf_core::geometry::UVmm(ua), face_tolerances[0])
                        == golf_core::geometry::Location::Inside
                        && b.domain
                            .locate(golf_core::geometry::UVmm(ub), face_tolerances[1])
                            == golf_core::geometry::Location::Inside
                    {
                        return Ok(SourceCrossing::InteriorSection);
                    }
                }
            }
            if !straddles && segments.iter().any(|s| s.complete) {
                SourceCrossing::Contact
            } else {
                SourceCrossing::Refine
            }
        }
    })
}

fn fuse_mesh_solids<K: Copy + Ord>(
    whose: &str,
    body: FacetBody,
    owners: &[K],
    deviation: f64,
) -> Result<(FacetBody, f64, Vec<bool>)> {
    if owners.len() != body.triangles().len() || body.groups().is_none() {
        return Err(failed(
            "mesh fusion needs a source body and face for every triangle",
        ));
    }
    let labels = owners.iter().copied().collect::<BTreeSet<_>>();
    if labels.len() <= 1 {
        return closed(whose, body, deviation, Vec::new());
    }
    let materials = labels
        .into_iter()
        .map(|label| {
            let triangles = owners
                .iter()
                .enumerate()
                .filter_map(|(t, &owner)| (owner == label).then_some(t))
                .collect::<Vec<_>>();
            body.keep_triangles(&triangles).map_err(failed)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut fused = FacetBody::new(Vec::new(), Vec::new())
        .and_then(|b| b.with_groups(Vec::new()))
        .map_err(failed)?;
    let mut deviation = deviation.max(MIN_DEVIATION * body.size());
    let mut fused_fills = Vec::new();
    for material in materials {
        let (material, used, material_fills) = closed(whose, material, deviation, Vec::new())?;
        deviation = deviation.max(used);
        if fused.triangles().is_empty() {
            fused = material;
            fused_fills = material_fills;
            continue;
        }
        let joined = joined_meshes(&fused, &material)?;
        let mut joined_fills = fused_fills.clone();
        joined_fills.extend_from_slice(&material_fills);
        let boundary = fused.triangles().len();
        let crosses = joined.issues().iter().any(|issue| match *issue {
            golf_facets::FacetIssue::Crossing { triangles: [a, b] } => {
                (a < boundary) != (b < boundary)
            }
            golf_facets::FacetIssue::Turned { .. } => false,
        });
        let contains_boundary = |outer: &FacetBody, inner: &FacetBody| {
            let rounding = golf_spaces::rounding::of(golf_spaces::rounding::size_of(
                outer.points().iter().chain(inner.points()).copied(),
            ));
            inner.triangles().iter().any(|tri| {
                let [a, b, c] = tri.map(|i| inner.points()[i as usize]);
                let p = a + ((b - a) + (c - a)) / 3.;
                outer.contains(&p) && outer.closest(&p).is_some_and(|hit| hit.distance > rounding)
            })
        };
        if !crosses
            && !contains_boundary(&fused, &material)
            && !contains_boundary(&material, &fused)
        {
            (fused, deviation, fused_fills) = closed(whose, joined, deviation, joined_fills)?;
            continue;
        }
        let result = golf_facets::boolean(&fused, &material, FacetOp::Fuse).map_err(failed)?;
        let triangles = (0..result.body.triangles().len()).collect::<Vec<_>>();
        let groups = source_groups(&triangles, &result, [&fused, &material])
            .ok_or_else(|| failed("mesh fusion lost a triangle's source face"))?;
        let fills = result
            .sources
            .iter()
            .map(|source| {
                let source =
                    source.ok_or_else(|| failed("mesh fusion lost a triangle's source"))?;
                [fused_fills.as_slice(), material_fills.as_slice()]
                    .get(source.operand)
                    .and_then(|flags| flags.get(source.triangle))
                    .copied()
                    .ok_or_else(|| failed("mesh fusion lost a triangle's repair origin"))
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(issue) = result
            .body
            .issues()
            .iter()
            .find(|issue| matches!(issue, golf_facets::FacetIssue::Turned { .. }))
        {
            return Err(failed(format!("mesh fusion of {whose} produced {issue}")));
        }
        fused = result.body.with_groups(groups).map_err(failed)?;
        fused_fills = fills;
    }
    Ok((fused, deviation, fused_fills))
}

fn joined_meshes(a: &FacetBody, b: &FacetBody) -> Result<FacetBody> {
    let mut points = Vec::new();
    let mut indices = HashMap::new();
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    for body in [a, b] {
        let remap = body
            .points()
            .iter()
            .map(|&p| {
                *indices
                    .entry(p.to_array().map(f64::to_bits))
                    .or_insert_with(|| {
                        let index = points.len() as u32;
                        points.push(p);
                        index
                    })
            })
            .collect::<Vec<_>>();
        triangles.extend(
            body.triangles()
                .iter()
                .map(|t| t.map(|i| remap[i as usize])),
        );
        groups.extend_from_slice(
            body.groups()
                .ok_or_else(|| failed("mesh fusion lost its source faces"))?,
        );
    }
    FacetBody::new(points, triangles)
        .and_then(|b| b.with_groups(groups))
        .map_err(failed)
}

/// `body` repaired to a closed body, and how far it may be from the faces: `deviation`, at least
/// [`MIN_DEVIATION`] of the body's size.
fn closed(
    whose: &str,
    body: FacetBody,
    deviation: f64,
    fills: Vec<bool>,
) -> Result<(FacetBody, f64, Vec<bool>)> {
    let fills = if fills.is_empty() {
        vec![false; body.triangles().len()]
    } else if fills.len() == body.triangles().len() {
        fills
    } else {
        return Err(failed("mesh repair origins do not match its triangles"));
    };
    let size = body.size();
    let deviation = deviation.max(MIN_DEVIATION * size);
    // Crossings within one closed shell do not identify walls of overlapping solids. Removing
    // whole triangles there opens the shell instead of clipping the crossing curves.
    let already_closed = body.is_closed();
    let inner = if already_closed && body.shells().1 == 1 {
        HashSet::new()
    } else {
        inner_walls(&body, deviation)
    };
    let (body, fills) = match already_closed && inner.is_empty() {
        true => (body, fills),
        false => repaired_tracked(&body, &inner, deviation, &fills)?,
    };
    let body = match body.is_closed() || !balanced(body.triangles()) {
        true => body,
        false => apart(&body, MIN_DEVIATION * size)?,
    };
    match body.open_edges().len() {
        0 => Ok((body.outward().map_err(failed)?, deviation, fills)),
        open => Err(failed(format!(
            "the mesh of {whose} has {open} open edges after repair"
        ))),
    }
}

/// `body` with a point of its own for each fan of triangles round each of its points, so that
/// solids that touch along a line or at a point share no point there. Where more than two triangles
/// use a side, each is joined to the one beside it round the side across the solid's inside. Each
/// point with more than one fan moves `inward` into the solid of each fan.
fn apart(body: &FacetBody, inward: f64) -> Result<FacetBody> {
    fn root(parent: &mut HashMap<usize, usize>, mut t: usize) -> usize {
        while let Some(&up) = parent.get(&t).filter(|&&up| up != t) {
            t = up;
        }
        t
    }
    let tris = body.triangles();
    let uses = tris.iter().enumerate().fold(
        HashMap::<(u32, u32), Vec<usize>>::new(),
        |mut uses, (t, &[p, q, r])| {
            for (p, q) in [(p, q), (q, r), (r, p)] {
                uses.entry((p.min(q), p.max(q))).or_default().push(t);
            }
            uses
        },
    );
    // The pairs of triangles joined across each side.
    let joined = uses
        .iter()
        .flat_map(|(&(p, q), triangles)| match triangles[..] {
            [t, u] => vec![(t, u)],
            _ => across(body, [p, q], triangles),
        })
        .collect::<Vec<_>>();
    // Each point's fans: its triangles joined across the sides through it.
    let mut fans = HashMap::<u32, HashMap<usize, usize>>::new();
    for (t, tri) in tris.iter().enumerate() {
        for &i in tri {
            fans.entry(i).or_default().insert(t, t);
        }
    }
    for &(t, u) in &joined {
        for &i in tris[t].iter().filter(|i| tris[u].contains(i)) {
            if let Some(parent) = fans.get_mut(&i) {
                let (a, b) = (root(parent, t), root(parent, u));
                parent.insert(a, b);
            }
        }
    }
    let mut points = body.points().to_vec();
    let mut copies = HashMap::<(u32, usize), u32>::new();
    let mut first = HashMap::<u32, usize>::new();
    let triangles = (0..tris.len())
        .map(|t| {
            tris[t].map(|i| {
                let fan = fans.get_mut(&i).map_or(t, |parent| root(parent, t));
                match *first.entry(i).or_insert(fan) == fan {
                    true => i,
                    false => *copies.entry((i, fan)).or_insert_with(|| {
                        points.push(body.points()[i as usize]);
                        (points.len() - 1) as u32
                    }),
                }
            })
        })
        .collect::<Vec<[u32; 3]>>();
    // The Booleans take points at one place as one point, so each copy moves into its fan's solid.
    let split = first
        .keys()
        .copied()
        .filter(|i| copies.keys().any(|(j, _)| j == i))
        .chain(copies.values().copied())
        .collect::<HashSet<_>>();
    let apart = FacetBody::new(points, triangles).map_err(failed)?;
    let around = apart.triangles().iter().enumerate().fold(
        HashMap::<u32, Vec<usize>>::new(),
        |mut around, (t, tri)| {
            for i in tri.iter().filter(|i| split.contains(i)) {
                around.entry(*i).or_default().push(t);
            }
            around
        },
    );
    let points = apart
        .points()
        .iter()
        .enumerate()
        .map(|(i, &p)| match around.get(&(i as u32)) {
            Some(fan) => p + displacement(&apart, i, fan, -inward),
            None => p,
        })
        .collect();
    let apart = FacetBody::new(points, apart.triangles().to_vec()).map_err(failed)?;
    match body.groups() {
        Some(groups) => apart.with_groups(groups.to_vec()).map_err(failed),
        None => Ok(apart),
    }
}

/// The pairs of the `triangles` round the side `[p, q]` of `body` that are each beside the other
/// across the solid's inside, going round the side.
fn across(body: &FacetBody, [p, q]: [u32; 2], triangles: &[usize]) -> Vec<(usize, usize)> {
    let [a, b] = [p, q].map(|i| body.points()[i as usize]);
    let Some(axis) = (b - a).try_normalize_over(f64::MIN_POSITIVE) else {
        return Vec::new();
    };
    let Some(start) = triangles.first().and_then(|&t| {
        let r = third(body, t, [p, q]);
        let v = r - a;
        (v - axis * v.dot(axis)).try_normalize_over(f64::MIN_POSITIVE)
    }) else {
        return Vec::new();
    };
    // Each triangle's angle round the side, and whether turning on from it goes into the solid.
    let mut round = triangles
        .iter()
        .filter_map(|&t| {
            let v = third(body, t, [p, q]) - a;
            let v = (v - axis * v.dot(axis)).try_normalize_over(f64::MIN_POSITIVE)?;
            let angle = golf_spaces::real::atan2(axis.dot(start.cross(v)), start.dot(v));
            let [x, y, z] = body.triangle(t);
            let outward = (y - x).cross(z - x);
            Some((angle, t, axis.cross(v).dot(outward) < 0.))
        })
        .collect::<Vec<_>>();
    round.sort_by(|x, y| x.0.total_cmp(&y.0));
    (0..round.len())
        .filter(|&k| round[k].2)
        .map(|k| (round[k].1, round[(k + 1) % round.len()].1))
        .collect()
}

/// The corner of triangle `t` that is not on the side `[p, q]`.
fn third(body: &FacetBody, t: usize, [p, q]: [u32; 2]) -> Point3 {
    let corners = body.triangles()[t];
    let r = corners
        .into_iter()
        .find(|&i| i != p && i != q)
        .unwrap_or(corners[0]);
    body.points()[r as usize]
}

fn triangle_normal([p, q, r]: [Point3; 3]) -> (Vector3, f64) {
    let (u, v) = (q - p, r - p);
    (u.cross(v), rounding::of_triangle([p, q, r]))
}

/// The distances, relative to the deviation, `inner_walls` looks either side of a triangle at.
const PROBES: [f64; 4] = [1e-3, 0.1, 1., 2.];

/// Where each side of a body is used as many times each way, its triangles with its inside on both
/// sides at one of `PROBES` times `deviation` away that cross another or join one that does through
/// such triangles: walls inside the solid, such as two faces lying on each other facing opposite
/// ways.
fn inner_walls(body: &FacetBody, deviation: f64) -> HashSet<usize> {
    if !balanced(body.triangles()) {
        return HashSet::new();
    }
    let inside_both_sides = |t: usize| {
        let [p, q, r] = body.triangle(t);
        let (cross, bound) = triangle_normal([p, q, r]);
        let Some(normal) = cross.try_normalize_over(bound) else {
            return false;
        };
        let centre = (p + q + r) / 3.;
        PROBES.iter().any(|&k| {
            let probe = normal * k * deviation;
            body.contains(&(centre + probe)) && body.contains(&(centre - probe))
        })
    };
    let mut walls = body
        .issues()
        .iter()
        .filter_map(|i| match i {
            golf_facets::FacetIssue::Crossing { triangles } => Some(*triangles),
            golf_facets::FacetIssue::Turned { .. } => None,
        })
        .flatten()
        .filter(|&t| inside_both_sides(t))
        .collect::<HashSet<_>>();
    // Coplanar, opposite walls are contacts, not proper crossings. They still bound
    // material on both sides when independently meshed bodies share a face.
    for near in body.near(body, 0.) {
        let [a, b] = near.triangles;
        if a >= b {
            continue;
        }
        let left = body.triangle(a);
        let right = body.triangle(b);
        let (normal, bound) = triangle_normal(left);
        let (other, _) = triangle_normal(right);
        if normal.length() <= bound || normal.dot(other) >= 0. {
            continue;
        }
        let distance_bound = rounding::of(rounding::size_of(left.into_iter().chain(right)));
        if right
            .iter()
            .all(|p| ((*p - left[0]).dot(normal)).abs() <= distance_bound * normal.length())
        {
            walls.extend([a, b].into_iter().filter(|&t| inside_both_sides(t)));
        }
    }
    if walls.is_empty() {
        return walls;
    }
    let by_side = body.triangles().iter().enumerate().fold(
        HashMap::<(u32, u32), Vec<usize>>::new(),
        |mut by_side, (t, &[p, q, r])| {
            for (p, q) in [(p, q), (q, r), (r, p)] {
                by_side.entry((p.min(q), p.max(q))).or_default().push(t);
            }
            by_side
        },
    );
    // A wall's triangles that cross nothing join it through their sides.
    let mut next = walls.iter().copied().collect::<Vec<_>>();
    while let Some(t) = next.pop() {
        let [p, q, r] = body.triangles()[t];
        for (p, q) in [(p, q), (q, r), (r, p)] {
            for &u in &by_side[&(p.min(q), p.max(q))] {
                if !walls.contains(&u) && inside_both_sides(u) {
                    walls.insert(u);
                    next.push(u);
                }
            }
        }
    }
    walls
}

/// Whether each side of `triangles` is used as many times one way as the other.
fn balanced(triangles: &[[u32; 3]]) -> bool {
    side_uses(triangles).values().all(|&n| n == 0)
}

/// For each side of `triangles`, lower point first, how many more times it is used from its lower
/// point than from its higher.
fn side_uses(triangles: &[[u32; 3]]) -> HashMap<(u32, u32), i64> {
    triangles
        .iter()
        .flat_map(|&[p, q, r]| [(p, q), (q, r), (r, p)])
        .fold(HashMap::new(), |mut uses, (p, q)| {
            *uses.entry((p.min(q), p.max(q))).or_default() += if p < q { 1 } else { -1 };
            uses
        })
}

/// `body` without the triangles `dropped`, with the points of its open edges that are each
/// other's nearest within `weld` joined, and its cracks [`filled`]. Each triangle keeps its group;
/// a fill takes the group of the triangle along its first side.
fn repaired_tracked(
    body: &FacetBody,
    dropped: &HashSet<usize>,
    weld: f64,
    fills: &[bool],
) -> Result<(FacetBody, Vec<bool>)> {
    let points = body.points();
    let group = |t: usize| body.groups().map_or(0, |g| g[t]);
    let (kept, kept_groups, kept_fills) = body
        .triangles()
        .iter()
        .enumerate()
        .filter(|(t, _)| !dropped.contains(t))
        .map(|(t, &tri)| (tri, group(t), fills.get(t).copied().unwrap_or(false)))
        .collect::<(Vec<_>, Vec<_>, Vec<_>)>();
    let sides = kept
        .iter()
        .flat_map(|&[p, q, r]| [(p, q), (q, r), (r, p)])
        .map(|(p, q)| (p.min(q), p.max(q)))
        .collect::<HashSet<_>>();
    let open = FacetBody::new(points.to_vec(), kept.clone())
        .map_err(failed)?
        .open_edges()
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>();
    let cell = |p: Point3| [p.x, p.y, p.z].map(|x| (x / weld).floor() as i64);
    let grid = open
        .iter()
        .fold(HashMap::<[i64; 3], Vec<u32>>::new(), |mut grid, &i| {
            grid.entry(cell(points[i as usize])).or_default().push(i);
            grid
        });
    let nearest = |i: u32| {
        let p = points[i as usize];
        let [x, y, z] = cell(p);
        (-1..=1)
            .flat_map(|dx| {
                (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| [x + dx, y + dy, z + dz]))
            })
            .flat_map(|c| grid.get(&c).into_iter().flatten().copied())
            .filter(|&j| j != i && !sides.contains(&(i.min(j), i.max(j))))
            .map(|j| ((points[j as usize] - p).length(), j))
            .filter(|&(d, _)| d <= weld)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, j)| j)
    };
    let joined = open
        .iter()
        .filter_map(|&i| {
            let j = nearest(i)?;
            (j < i && nearest(j) == Some(i)).then_some((i, j))
        })
        .collect::<HashMap<_, _>>();
    let welded = kept
        .iter()
        .zip(kept_groups.into_iter().zip(kept_fills))
        .map(|(t, (g, fill))| (t.map(|i| joined.get(&i).copied().unwrap_or(i)), g, fill))
        .filter(|([p, q, r], _, _)| p != q && q != r && r != p)
        .collect::<Vec<_>>();
    // Pairs over the same corners facing both ways enclose nothing; equal triangles count once.
    let key = |t: &[u32; 3]| {
        let mut k = *t;
        k.sort_unstable();
        k
    };
    let way = |t: &[u32; 3]| usize::from(rotated_to_least(t) != key(t));
    let ways = welded.iter().fold(
        HashMap::<[u32; 3], [usize; 2]>::new(),
        |mut ways, (t, _, _)| {
            ways.entry(key(t)).or_default()[way(t)] += 1;
            ways
        },
    );
    let mut seen = HashSet::new();
    let (mut triangles, mut groups, mut fill_flags) = welded
        .into_iter()
        .filter(|(t, _, _)| {
            let k = key(t);
            let [forward, backward] = ways[&k];
            let more = usize::from(backward > forward);
            forward != backward && way(t) == more && seen.insert(k)
        })
        .collect::<(Vec<_>, Vec<_>, Vec<_>)>();
    // Each loop's fill takes the group of the triangle along its first side.
    let side_groups = triangles
        .iter()
        .zip(&groups)
        .flat_map(|(&[p, q, r], &g)| [((p, q), g), ((q, r), g), ((r, p), g)])
        .collect::<HashMap<_, _>>();
    for (side, fill) in filled(points, &triangles, weld) {
        let group = side_groups.get(&side).copied().unwrap_or_default();
        groups.extend(std::iter::repeat_n(group, fill.len()));
        fill_flags.extend(std::iter::repeat_n(true, fill.len()));
        triangles.extend(fill);
    }
    let used = FacetBody::new(points.to_vec(), triangles).map_err(failed)?;
    let used = match body.groups() {
        Some(_) => used.with_groups(groups).map_err(failed)?,
        None => used,
    };
    let all = (0..used.triangles().len()).collect::<Vec<_>>();
    Ok((used.keep_triangles(&all).map_err(failed)?, fill_flags))
}

/// The triangle's corners turned round to start at the least.
fn rotated_to_least(t: &[u32; 3]) -> [u32; 3] {
    let first = (0..3).min_by_key(|&i| t[i]).unwrap_or(0);
    [t[first], t[(first + 1) % 3], t[(first + 2) % 3]]
}

/// A loop's fill: the side of the triangles beside it along its first side, and its triangles.
type Fill = ((u32, u32), Vec<[u32; 3]>);

/// The triangles that close each loop of the sides of `triangles` not used once each way, where the
/// loop is a crack: its fill's area is at most its perimeter times `width`. Each loop's triangles
/// come with the side of `triangles` along the loop's first side.
fn filled(points: &[Point3], triangles: &[[u32; 3]], width: f64) -> Vec<Fill> {
    let uses = side_uses(triangles);
    // Each side used once more one way than the other, as the side the fill must use the other
    // way: from each point, the points the fill goes on to.
    let mut next = uses
        .iter()
        .flat_map(|(&(p, q), &n)| {
            let side = if n > 0 { (q, p) } else { (p, q) };
            std::iter::repeat_n(side, n.unsigned_abs() as usize)
        })
        .fold(HashMap::<u32, Vec<u32>>::new(), |mut next, (p, q)| {
            next.entry(p).or_default().push(q);
            next
        });
    let mut loops = Vec::new();
    let mut starts = next.keys().copied().collect::<Vec<_>>();
    starts.sort_unstable();
    for start in starts {
        while next.get(&start).is_some_and(|n| !n.is_empty()) {
            // A loop through a point twice is split there into loops through each point once.
            let mut polygon = vec![start];
            let mut at = start;
            while let Some(to) = next.get_mut(&at).and_then(Vec::pop) {
                match polygon.iter().position(|&p| p == to) {
                    Some(k) => {
                        let mut sub = vec![to];
                        sub.extend(polygon.split_off(k + 1));
                        loops.push(sub);
                    }
                    None => polygon.push(to),
                }
                at = to;
                if to == start && polygon.len() == 1 {
                    break;
                }
            }
            if polygon.len() > 1 {
                loops.push(polygon);
            }
        }
    }
    loops
        .into_iter()
        .filter(|polygon| polygon.len() >= 3)
        .filter_map(|polygon| {
            let corners = polygon
                .iter()
                .map(|&i| points[i as usize])
                .collect::<Vec<_>>();
            let triangles = golf_facets::ear_clip(&corners)
                .unwrap_or_else(|| (1..polygon.len() - 1).map(|i| [0, i, i + 1]).collect());
            let area = triangles
                .iter()
                .map(|&[p, q, r]| {
                    (corners[q] - corners[p])
                        .cross(corners[r] - corners[p])
                        .length()
                        / 2.
                })
                .sum::<f64>();
            let perimeter = corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|(p, q)| (*q - *p).length())
                .sum::<f64>();
            let fill = triangles.into_iter().map(|t| t.map(|i| polygon[i]));
            // The fill uses the loop's sides the other way from the triangles beside it.
            (area <= perimeter * width).then(|| ((polygon[1], polygon[0]), fill.collect()))
        })
        .collect()
}

/// A body moved outward, and how to put points on it back.
struct Offset<'a> {
    original: &'a FacetBody,
    moved: FacetBody,
    distance: f64,
    /// The triangles of `original` round each of its points.
    around: Vec<Vec<usize>>,
}

impl<'a> Offset<'a> {
    /// `original` with each point moved by its [`displacement`] over all the triangles round it.
    fn new(original: &'a FacetBody, distance: f64) -> Result<Self> {
        let around = original.triangles().iter().enumerate().fold(
            vec![Vec::new(); original.points().len()],
            |mut around, (t, tri)| {
                tri.iter().for_each(|&i| around[i as usize].push(t));
                around
            },
        );
        let points = original
            .points()
            .iter()
            .zip(&around)
            .enumerate()
            .map(|(i, (p, around))| *p + displacement(original, i, around, distance))
            .collect();
        let moved = FacetBody::new(points, original.triangles().to_vec()).map_err(failed)?;
        Ok(Self {
            original,
            moved,
            distance,
            around,
        })
    }

    /// Where `x`, on or near the moved triangle `t`, goes back to, with the least of its weights in
    /// `t`: the sum of `t`'s corners' [`Offset::corner`]s by those weights, or `by_faces` false,
    /// of the corners of `t` before it was moved. `None` for a triangle of no area.
    fn back(&self, t: usize, x: Point3, by_faces: bool) -> Option<(f64, Point3)> {
        let [p, q, r] = self.moved.triangle(t);
        let (normal, bound) = triangle_normal([p, q, r]);
        let area = normal.length_squared();
        if area <= rounding::squared(bound) {
            return None;
        }
        let weights =
            [(q, r), (r, p), (p, q)].map(|(u, v)| (u - x).cross(v - x).dot(normal) / area);
        let at =
            self.original.triangles()[t]
                .iter()
                .zip(weights)
                .fold(Vector3::ZERO, |sum, (&i, w)| {
                    let corner = match by_faces {
                        true => self.corner(t, i as usize),
                        false => self.original.points()[i as usize],
                    };
                    sum + corner * w
                });
        let least = weights.into_iter().fold(f64::INFINITY, f64::min);
        Some((least, at))
    }

    /// Where corner `i` of triangle `t` goes back to for points of `t`: the point before it was
    /// moved, slid along `t`'s face by the part of its displacement that is not its
    /// [`displacement`] over the triangles of that face alone, nor along that.
    fn corner(&self, t: usize, i: usize) -> Point3 {
        let groups = self.original.groups();
        let around = self.around[i]
            .iter()
            .copied()
            .filter(|&u| groups.is_none_or(|g| g[u] == g[t]))
            .collect::<Vec<_>>();
        let own = displacement(self.original, i, &around, self.distance);
        let original = self.original.points()[i];
        let extra = self.moved.points()[i] - original - own;
        let slide = match own.try_normalize_over(f64::MIN_POSITIVE) {
            Some(n) => extra - n * extra.dot(n),
            None => extra,
        };
        original + slide
    }
}

/// The most a point of an [`Offset`] moves, in times the distance.
const MITRE_LIMIT: f64 = 4.;

/// The least share of the distance each plane round a point of an [`Offset`] moves out by. Without
/// a mitre, only the sides of an edge sharper than about 30 degrees move out less. Moving the sides
/// of blunter edges further cuts more off a region along the edge, which putting its points back
/// does not bring back.
const FACE_SHARE: f64 = 0.25;

/// How far point `i` of `body` moves along the angle-weighted normal of the triangles `around` it:
/// `distance`, or further for each of their planes to move out at least [`FACE_SHARE`] of it, but
/// at most [`MITRE_LIMIT`] times `distance`.
fn displacement(body: &FacetBody, i: usize, around: &[usize], distance: f64) -> Vector3 {
    let p = body.points()[i];
    let normals = around
        .iter()
        .filter_map(|&t| {
            let corners = body.triangles()[t];
            let k = corners.iter().position(|&c| c as usize == i)?;
            let [q, r] = [1, 2].map(|j| body.points()[corners[(k + j) % 3] as usize]);
            let (cross, bound) = triangle_normal([p, q, r]);
            let normal = cross.try_normalize_over(bound)?;
            Some((
                normal,
                golf_spaces::real::atan2(cross.length(), (q - p).dot(r - p)),
            ))
        })
        .collect::<Vec<_>>();
    let Some(direction) = normals
        .iter()
        .fold(Vector3::ZERO, |sum, &(n, angle)| sum + n * angle)
        .try_normalize_over(rounding::over(normals.len(), core::f64::consts::PI))
    else {
        return Vector3::ZERO;
    };
    let nearest = normals
        .iter()
        .map(|&(n, _)| n.dot(direction))
        .fold(1., f64::min);
    let mitre = match nearest > FACE_SHARE / MITRE_LIMIT {
        true => (FACE_SHARE / nearest).max(1.),
        false => MITRE_LIMIT,
    };
    direction * (distance * mitre)
}

/// The regions of a mesh Boolean, and how many were left out.
struct Found {
    regions: Vec<DiffRegion>,
    ignored: usize,
}

/// The furthest the corners, side midpoints and centres of `body`'s triangles are from `other`:
/// infinite where `other` has no triangles.
fn depth(body: &FacetBody, other: &FacetBody) -> f64 {
    if other.triangles().is_empty() {
        return f64::INFINITY;
    }
    (0..body.triangles().len())
        .flat_map(|t| {
            let [p, q, r] = body.triangle(t);
            [
                p,
                q,
                r,
                (p + q) / 2.,
                (q + r) / 2.,
                (r + p) / 2.,
                (p + q + r) / 3.,
            ]
        })
        .filter_map(|p| other.closest(&p))
        .map(|c| c.distance)
        .fold(0., f64::max)
}

/// The solids of `a` less ([`Cut`](FacetOp::Cut)) or within ([`Common`](FacetOp::Common)) the
/// moved body of `offset`, largest first, each with its points on that body put back. With
/// `shallowest`, a solid no deeper than that from the body `offset` moved, or with no volume, is
/// left out and counted.
fn regions(
    a: &FacetBody,
    offset: &Offset,
    op: FacetOp,
    shallowest: Option<f64>,
    faces: &SourceFaces,
) -> Result<Found> {
    let result = golf_facets::boolean(a, &offset.moved, op).map_err(failed)?;
    found(&result, a, offset, shallowest, faces)
}

/// [`regions`] of the Boolean `result` of `a` and the moved body of `offset`.
fn found(
    result: &golf_facets::FacetBoolean,
    a: &FacetBody,
    offset: &Offset,
    shallowest: Option<f64>,
    faces: &SourceFaces,
) -> Result<Found> {
    let original = offset.original;
    let mut ignored = 0;
    let mut regions = Vec::new();
    for triangles in result.body.solids().map_err(failed)? {
        let body = result.body.keep_triangles(&triangles).map_err(failed)?;
        // Where faces of the two meshes lie on each other, the Boolean can leave a closed sheet of
        // two sides, which encloses nothing and has no centre.
        if body.centre().is_err() {
            ignored += usize::from(shallowest.is_some());
            continue;
        }
        let body = moved_back(&body, &triangles, result, offset)?;
        let depth = match shallowest {
            Some(shallowest) => match depth(&body, original) {
                d if d <= shallowest => {
                    ignored += 1;
                    continue;
                }
                d => Some(d),
            },
            None => None,
        };
        let groups = source_groups(&triangles, result, [a, original]);
        let faces = groups.is_some().then(|| faces.clone());
        let region = mesh_region(&body, depth, groups, faces)?;
        // A solid of the Booleans whose triangles face inward comes from a mesh that crosses
        // itself, not from the parts.
        if shallowest.is_some() && region.volume <= 0. {
            ignored += 1;
            continue;
        }
        regions.push(region);
    }
    regions.sort_by(|p, q| q.volume.total_cmp(&p.volume));
    Ok(Found { regions, ignored })
}

/// The group of each of the Boolean's triangles `triangles`: that of the triangle of `operands` it
/// came from, the second operand's triangles being those of its second body. `None` where a
/// triangle has no source or its operand no groups.
fn source_groups(
    triangles: &[usize],
    result: &golf_facets::FacetBoolean,
    operands: [&FacetBody; 2],
) -> Option<Vec<u32>> {
    triangles
        .iter()
        .map(|&t| {
            let source = result.sources[t]?;
            operands
                .get(source.operand)?
                .groups()?
                .get(source.triangle)
                .copied()
        })
        .collect()
}

pub(crate) fn mesh_region(
    body: &FacetBody,
    depth: Option<f64>,
    groups: Option<Vec<u32>>,
    faces: Option<SourceFaces>,
) -> Result<DiffRegion> {
    let bounds = body.bounds();
    Ok(DiffRegion {
        volume: body.volume().map_err(failed)?,
        centre: body.centre().map_err(failed)?,
        bounding_box: BoundingBox {
            min: bounds.min,
            max: bounds.max,
        },
        depth,
        points: body.points().to_vec(),
        triangles: body.triangles().to_vec(),
        solid: None,
        groups,
        faces,
    })
}

/// The area, relative to the square of a region's box diagonal, a triangle can turn over by when
/// its points are put back, as a triangle of about no area does through rounding.
const FLAT_AREA: f64 = 1e-9;

/// How many times [`moved_back`] puts a point on the planes of two or more faces in turn.
const CREASE_PROJECTIONS: usize = 4;

/// `body`, made of the Boolean's triangles `triangles`, with its points on the moved body of
/// `offset` put back on the body it was moved from, so that no triangle turns over and the volume
/// stays above zero; `body` itself where no way tried does that.
fn moved_back(
    body: &FacetBody,
    triangles: &[usize],
    result: &golf_facets::FacetBoolean,
    offset: &Offset,
) -> Result<FacetBody> {
    // For each point, the source triangle of each face it is on that it is furthest inside.
    let mut sources = vec![Vec::<(u32, f64, usize)>::new(); body.points().len()];
    let groups = offset.original.groups();
    for (t, &from) in triangles.iter().enumerate() {
        let Some(source) = result.sources[from].filter(|s| s.operand == 1) else {
            continue;
        };
        let face = groups.map_or(0, |g| g[source.triangle]);
        for &i in &body.triangles()[t] {
            let x = body.points()[i as usize];
            let Some((least, _)) = offset.back(source.triangle, x, false) else {
                continue;
            };
            let known = &mut sources[i as usize];
            match known.iter_mut().find(|(f, _, _)| *f == face) {
                Some(best) if least > best.1 => *best = (face, least, source.triangle),
                Some(_) => {}
                None => known.push((face, least, source.triangle)),
            }
        }
    }
    let normal = |b: &FacetBody, t: usize| {
        let [p, q, r] = b.triangle(t);
        (q - p).cross(r - p)
    };
    let flat = FLAT_AREA * body.size().powi(2);
    // First a point on one face's triangles goes back by faces and a point on several faces'
    // triangles onto their planes; then each point goes back by its triangle as moved.
    for by_faces in [true, false] {
        let points = body
            .points()
            .iter()
            .zip(&sources)
            .map(|(&x, sources)| match sources.as_slice() {
                [] => x,
                [(_, _, t)] => offset.back(*t, x, by_faces).map_or(x, |(_, at)| at),
                several => match by_faces {
                    true => {
                        let planes = several
                            .iter()
                            .filter_map(|&(_, _, t)| {
                                let [p, q, r] = offset.original.triangle(t);
                                let (cross, bound) = triangle_normal([p, q, r]);
                                let n = cross.try_normalize_over(bound)?;
                                Some((n, p))
                            })
                            .collect::<Vec<_>>();
                        (0..CREASE_PROJECTIONS).fold(x, |x, _| {
                            planes.iter().fold(x, |x, &(n, o)| x - n * (x - o).dot(n))
                        })
                    }
                    false => several
                        .iter()
                        .max_by(|a, b| a.1.total_cmp(&b.1))
                        .and_then(|&(_, _, t)| offset.back(t, x, false))
                        .map_or(x, |(_, at)| at),
                },
            })
            .collect();
        let back = FacetBody::new(points, body.triangles().to_vec()).map_err(failed)?;
        // Twice a triangle's area after, along its normal before, is below zero where it turned.
        let turned = (0..body.triangles().len()).any(|t| {
            let before = normal(body, t).try_normalize_over(f64::MIN_POSITIVE);
            before.is_some_and(|n| n.dot(normal(&back, t)) < -2. * flat)
        });
        if !turned
            && rounding::sign(back.volume().map_err(failed)?, back.volume_rounding())
                == rounding::Sign::Positive
        {
            return Ok(back);
        }
    }
    Ok(body.clone())
}

impl DiffRegion {
    fn face_groups(
        parts: [&Part; 2],
        matches: Result<Vec<crate::FaceMatch>>,
    ) -> (SourceFaces, Option<String>) {
        match matches {
            Ok(matches) => (matches.into_iter().map(|m| m.faces).collect(), None),
            Err(error) => (
                parts[0]
                    .faces()
                    .into_iter()
                    .map(|f| [vec![f], Vec::new()])
                    .chain(parts[1].faces().into_iter().map(|f| [Vec::new(), vec![f]]))
                    .collect(),
                Some(error.to_string()),
            ),
        }
    }

    /// Whether the region is a solid of the exact Booleans, rather than a mesh.
    pub(crate) fn is_exact(&self) -> bool {
        self.solid.is_some()
    }

    /// The exact solid, or a mesh part with one face per source surface.
    /// Without source groups, triangles meeting at angles below 30 degrees form one face.
    pub fn part(&self) -> Result<Part> {
        if let Some(solid) = &self.solid {
            return solid.fork();
        }
        let failed =
            |e: golf_facets::FacetError| ModelError::new(ErrorKind::Failed, "part", e.to_string());
        let facets = FacetBody::new(self.points.clone(), self.triangles.clone()).map_err(failed)?;
        let facets = match &self.groups {
            Some(groups) => facets.with_groups(groups.clone()).map_err(failed)?,
            None => facets,
        };
        let made = golf_core::part::from_facets(&facets, REGION_FACE_ANGLE.to_radians())
            .map_err(|e| ModelError::new(ErrorKind::Failed, "part", e.to_string()))?;
        Part::from_part(made)
    }

    /// For a region of the mesh Booleans, each face of [`DiffRegion::part`] with the faces of the
    /// two parts it lies on. Empty for a region of the exact Booleans, or where the faces its
    /// triangles came from are not known.
    pub fn part_with_sources(&self) -> Result<(Part, Vec<RegionFace>)> {
        let part = self.part()?;
        let (Some(groups), Some(faces)) = (&self.groups, &self.faces) else {
            return Ok((part, Vec::new()));
        };
        // `part` makes one face for each group, in the order of the groups.
        let order = groups.iter().copied().collect::<BTreeSet<_>>();
        if part.part().faces().count() != order.len() {
            return Err(failed(
                "the region's part does not have one face for each surface",
            ));
        }
        let rows = part
            .faces()
            .into_iter()
            .zip(order)
            .map(|(face, g)| RegionFace {
                face,
                sources: faces[g as usize].clone(),
            })
            .collect();
        Ok((part, rows))
    }

    /// The region's volume, depth, centre and box, in one line.
    pub fn summary(&self) -> String {
        let mut text = format!("volume {}", number(self.volume));
        if let Some(depth) = self.depth {
            let _ = write!(text, ", depth {}", number(depth));
        }
        let _ = write!(
            text,
            ", centre {}, box {} to {}",
            point(self.centre),
            point(self.bounding_box.min),
            point(self.bounding_box.max)
        );
        text
    }
}

impl Diff {
    /// The total volume of each kind of region, in cubic millimetres, from the volumes already
    /// measured.
    pub fn totals(&self) -> DiffTotals {
        let added = self.added.iter().map(|r| r.volume).sum::<f64>();
        let removed = self.removed.iter().map(|r| r.volume).sum::<f64>();
        DiffTotals {
            added,
            removed,
            common: self.common.iter().map(|r| r.volume).sum(),
            net: added - removed,
        }
    }

    /// Whether no region is in one part only, and none was left out as too shallow.
    pub fn is_same(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty() && self.ignored == 0
    }

    /// How the diff was computed, then each kind of region's count and total volume and the
    /// summary of each region, at most twenty of each kind.
    pub fn summary(&self) -> String {
        let mut text = match (self.method, self.deviation) {
            (DiffMethod::Mesh, Some(deviation)) => format!(
                "mesh Booleans at chord {}, the meshes within {} of the faces; {} removed or \
                 added regions left out as no deeper than that, of no volume, or both removed \
                 and added",
                number(self.chord),
                number(deviation),
                self.ignored
            ),
            _ => format!("exact Booleans, meshed at chord {}", number(self.chord)),
        };
        if let Some(why) = &self.fallback {
            let _ = write!(text, "\nthe exact Booleans were not used: {why}");
        }
        if let Some(why) = &self.face_matching_fallback {
            let _ = write!(text, "\nsource faces were kept separate: {why}");
        }
        text.push('\n');
        let totals = self.totals();
        for (kind, regions, total) in [
            ("removed", &self.removed, totals.removed),
            ("added", &self.added, totals.added),
            ("common", &self.common, totals.common),
        ] {
            let count = match regions.len() {
                1 => "1 region".to_owned(),
                n => format!("{n} regions"),
            };
            let _ = writeln!(text, "{kind}: {count}, volume {}", number(total));
            for (i, r) in regions.iter().take(LISTED).enumerate() {
                let _ = writeln!(text, "  {kind}[{i}]: {}", r.summary());
            }
            if regions.len() > LISTED {
                let _ = writeln!(text, "  and {} more", regions.len() - LISTED);
            }
        }
        text.trim_end().to_owned()
    }
}

/// To six decimal places, with no minus sign on zero.
fn number(x: f64) -> String {
    let rounded = (x * 1e6).round() / 1e6;
    format!("{}", rounded + 0.)
}

fn point(p: Point3) -> String {
    format!("({}, {}, {})", number(p.x), number(p.y), number(p.z))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Location;

    /// How near a sum of a few products of small numbers must be to its closed form.
    const ROUNDING: f64 = 1e-12;

    #[test]
    fn volume_conservation_needs_finite_errors_and_independent_agreement() {
        assert_eq!(conserved(0., 1., f64::INFINITY), None);
        assert_eq!(conserved(0., 1., f64::NAN), None);
        assert_eq!(conserved(2. * ADD_UP, 1., 1.), Some(false));
        assert_eq!(conserved(ADD_UP / 2., 1., ADD_UP), Some(true));
    }

    fn cuboid(x: f64, y: f64, z: f64) -> Part {
        Part::cuboid(x, y, z, None).expect("a box")
    }

    fn empty() -> Part {
        let other = Part::cuboid(
            1.,
            1.,
            1.,
            Some(&Location::translation(5., 0., 0.).expect("finite location")),
        )
        .expect("box");
        Part::intersection(&cuboid(1., 1., 1.), &other).expect("nothing in common")
    }

    #[test]
    fn interleaved_regions_with_equal_measures_are_not_ignored() {
        const INTEGRATION_ROUNDING: f64 = 1e-12;
        let with_cavities = |axis: Vector3| {
            let mut body = cuboid(10., 10., 10.);
            for sign in [-1., 1.] {
                let at = axis * (sign * 2.);
                let cavity = Part::cuboid(
                    1.,
                    1.,
                    1.,
                    Some(&Location::translation(at.x, at.y, at.z).expect("finite location")),
                )
                .expect("a cavity tool");
                body.cut(&cavity).expect("the cavity cuts the box");
            }
            exact_region("cavities", body, 0.01, 15.).expect("one region with two cavities")
        };
        let x = with_cavities(Vector3::X);
        let y = with_cavities(Vector3::Y);
        assert_eq!(x.bounding_box, y.bounding_box);
        assert!((x.centre - y.centre).length() <= INTEGRATION_ROUNDING);
        assert!((x.volume - y.volume).abs() <= INTEGRATION_ROUNDING);
        let (removed, added, ignored) = not_in_both(vec![x], vec![y], 0.01);
        assert_eq!((removed.len(), added.len(), ignored), (1, 1, 0));
    }

    #[test]
    fn nearly_opposite_faces_only_displace_a_corner_with_a_resolvable_direction() {
        for (tilt, resolved) in [(1e-13, false), (1e-10, true)] {
            let body = FacetBody::new(
                vec![
                    Point3::ZERO,
                    Point3::X,
                    Point3::Y,
                    Point3::Y + tilt * Point3::Z,
                ],
                vec![[0, 1, 2], [0, 3, 1]],
            )
            .expect("two triangles sharing a side");
            let offset = Offset::new(&body, 1.).expect("offset");
            assert_eq!(offset.moved.points()[0] != Point3::ZERO, resolved);
        }
    }

    #[test]
    fn a_thin_offset_triangle_needs_resolvable_area_at_its_coordinates() {
        let p = Point3::new(1e9, 0., 0.);
        for (width, resolved) in [(0.0005, false), (0.005, true)] {
            let body = FacetBody::new(
                vec![p, p + Vector3::X, p + Vector3::Y * width],
                vec![[0, 1, 2]],
            )
            .expect("triangle");
            let offset = Offset::new(&body, 1.).expect("offset triangle");
            assert_eq!(offset.back(0, p, false).is_some(), resolved);
            assert_eq!(offset.moved.points()[0].z, if resolved { 1. } else { 0. });
        }
    }

    #[test]
    fn a_face_without_an_interior_point_keeps_its_own_source_group() {
        let mesh = cuboid(1., 1., 1.).mesh(0.1, 15.).expect("a cube mesh");
        let facets = FacetBody::new(mesh.points, mesh.triangles).expect("closed triangles");
        let made = golf_core::part::from_facets(&facets, REGION_FACE_ANGLE.to_radians())
            .expect("mesh faces");
        let mut mapping = golf_ops::Mapping::new();
        made.faces().for_each(|(face, _)| {
            (0..2).for_each(|side| {
                mapping.set_face(
                    side,
                    face,
                    vec![golf_ops::SharedFace {
                        face,
                        same_direction: true,
                    }],
                )
            });
        });
        made.edges().for_each(|(edge, _)| {
            (0..2).for_each(|side| {
                mapping.set_edge(
                    side,
                    edge,
                    golf_ops::EdgeMatch {
                        along: vec![golf_ops::EdgeAlong::Whole {
                            edge,
                            same_direction: true,
                        }],
                        on_faces: Vec::new(),
                    },
                )
            });
        });
        let error = mapping
            .match_faces([made.view(), made.view()])
            .expect_err("mesh faces have no parametric interior point");
        assert_eq!(
            error.to_string(),
            "a face with no interior point is not supported yet"
        );
        let part = Part::from_part(made).expect("committed part");
        let (groups, reason) = DiffRegion::face_groups(
            [&part, &part],
            Err(crate::topology::failed("match_faces", error)),
        );
        let ids = part.faces().into_iter().collect::<Vec<_>>();
        let expected = ids
            .iter()
            .map(|&f| [vec![f], Vec::new()])
            .chain(ids.iter().map(|&f| [Vec::new(), vec![f]]))
            .collect::<Vec<_>>();
        assert_eq!(&*groups, &expected);
        assert_eq!(
            reason.as_deref(),
            Some("match_faces: a face with no interior point is not supported yet")
        );
    }

    #[test]
    fn a_small_part_beside_a_large_one_is_checked_against_its_own_volume() {
        let at = Location::translation(60., 0., 0.).expect("finite location");
        let (large, small) = (
            cuboid(100., 100., 100.),
            Part::cuboid(1., 1., 1., Some(&at)).expect("the fixture operation accepts"),
        );
        // A tenth of the small part's volume is missing from what it adds.
        let added = Part::cuboid(1., 1., 0.9, Some(&at)).expect("the fixture operation accepts");
        let error = volumes_add_up(&large, &small, [&large, &added, &empty()], 0.1, 15.)
            .expect_err("the volumes do not add up");
        assert!(
            error.message.starts_with(
                "the volumes of b.cut(a) and a.intersect(b) do not add up to the part's"
            ),
            "{}",
            error.message
        );
        let added = Part::difference(&small, &[&large]).expect("the small part");
        let common = Part::intersection(&large, &small).expect("nothing in common");
        assert_eq!(
            volumes_add_up(&large, &small, [&large, &added, &common], 0.1, 15.),
            Ok(())
        );
    }

    #[test]
    fn a_thin_common_has_its_own_positive_volume() {
        let a = cuboid(1., 1., 1.);
        let b = Part::cuboid(
            1.,
            1.,
            1.,
            Some(&Location::translation(0.5, 0.5, 1. - 4.01 * ADD_UP).expect("finite location")),
        )
        .expect("overlapping boxes");
        let common = Part::intersection(&a, &b).expect("a thin common slab");
        let removed = Part::difference(&a, &[&b]).expect("first cut");
        let added = Part::difference(&b, &[&a]).expect("second cut");
        assert!(common.volume().expect("thin slab") > ADD_UP);
        assert_eq!(
            volumes_add_up(&a, &b, [&removed, &added, &common], ADD_UP, 15.),
            Ok(())
        );
    }

    #[test]
    fn nothing_in_common_is_refused_where_one_part_is_inside_the_other() {
        let (outer, inner) = (cuboid(10., 10., 10.), cuboid(2., 2., 2.));
        let error = volumes_add_up(&outer, &inner, [&outer, &inner, &empty()], 0.1, 15.)
            .expect_err("the inner part is in common");
        assert_eq!(
            error.message,
            "a.intersect(b) has no volume, but a point of one part is inside the other"
        );
    }

    /// The triangles of the box over the points `x * 4 + y * 2 + z` of `x` from 0 to 2, `y` and
    /// `z` from 0 to 1, each anticlockwise about the outside, from `x0` to `x0 + 1`; the -x side
    /// a fan about the point `middle` where it is given.
    fn unit_box(x0: u32, middle: Option<u32>) -> Vec<[u32; 3]> {
        let c = |x: u32, y: u32, z: u32| (x0 + x) * 4 + y * 2 + z;
        let sides = [
            [c(0, 0, 0), c(0, 0, 1), c(0, 1, 1), c(0, 1, 0)],
            [c(1, 0, 0), c(1, 1, 0), c(1, 1, 1), c(1, 0, 1)],
            [c(0, 0, 0), c(1, 0, 0), c(1, 0, 1), c(0, 0, 1)],
            [c(0, 1, 0), c(0, 1, 1), c(1, 1, 1), c(1, 1, 0)],
            [c(0, 0, 0), c(0, 1, 0), c(1, 1, 0), c(1, 0, 0)],
            [c(0, 0, 1), c(1, 0, 1), c(1, 1, 1), c(0, 1, 1)],
        ];
        sides
            .iter()
            .enumerate()
            .flat_map(|(s, &[a, b, c, d])| match middle.filter(|_| s == 0) {
                Some(m) => vec![[a, b, m], [b, c, m], [c, d, m], [d, a, m]],
                None => vec![[a, b, c], [a, c, d]],
            })
            .collect()
    }

    #[test]
    fn one_exact_fused_curved_solid_keeps_its_closed_mesh() {
        let left = Part::cylinder(5., 10., None).expect("first cylinder");
        let at = (Location::translation(2., 0., 0.).expect("offset")
            * Location::rotation(0., 20., 0.).expect("turn"))
        .expect("composed location");
        let right = Part::cylinder(5., 10., Some(&at)).expect("second cylinder");
        let fused = Part::union(&[&left, &right]).expect("the cylinders fuse");
        assert_eq!(fused.solids().expect("one solid").len(), 1);
        for chord in [0.1, 0.25] {
            let mesh = fused.mesh(chord, 45.).expect("fused solid meshes");
            let body = FacetBody::new(mesh.points, mesh.triangles).expect("facets");
            assert!(body.is_closed());
            assert_eq!(body.shells().1, 1);
            let (kept, _, fills) = closed("the fused cylinders", body.clone(), chord, Vec::new())
                .expect("the already closed shell stays closed");
            assert_eq!(fills, vec![false; kept.triangles().len()]);
            assert_eq!(kept.points(), body.points());
            assert_eq!(kept.triangles(), body.triangles());
        }
    }

    #[test]
    fn a_closed_folded_mesh_is_refused_without_deleting_triangles() {
        let mut points = (0..8)
            .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64))
            .collect::<Vec<_>>();
        points[7] = Point3::new(-0.5, 0.5, 0.5);
        let body = FacetBody::new(points, unit_box(0, None)).expect("closed folded cube");
        assert!(body.is_closed());
        assert_eq!(body.shells().1, 1);
        let part = Part::from_part(
            golf_core::part::from_facets(&body, 30f64.to_radians())
                .expect("mesh records retain the folded input"),
        )
        .expect("mesh part");
        let before = part.mesh(0.1, 45.).expect("fixed input mesh");
        let error = part
            .diff(
                &empty(),
                &DiffOptions {
                    chord: Some(0.1),
                    angle: 45.,
                    method: DiffMethod::Mesh,
                },
            )
            .expect_err("a closed mesh face fold is terminal");
        assert!(!error.message.contains("refinement exhausted"));
        assert_eq!(error.entities.len(), 2);
        assert!(error.entities.iter().all(Option::is_some));
        assert_eq!(error.operand_indices.as_ref(), [Some(0), Some(0)]);
        let after = part.mesh(0.1, 45.).expect("unchanged fixed mesh");
        assert_eq!(before.points, after.points);
        assert_eq!(before.triangles, after.triangles);
        let groups = part.faces().into_iter().map(|face| (face, 0)).collect();
        let MeshAttemptError::Terminal(grouped_error) =
            closed_facets("folded mesh", 0, &part, 0.1, 45., &groups)
                .expect_err("matching groups do not replace source identities during preparation")
        else {
            panic!("fixed geometry must not request refinement");
        };
        assert_eq!(grouped_error.entities, error.entities);
        let auto_error = auto(Err(failed("injected exact failure")), |why| {
            assert_eq!(why, "injected exact failure");
            meshed(&part, &empty(), [&part, &empty()], 0.1, 45., Some(why))
        })
        .expect_err("Auto preserves the source refusal");
        assert_eq!(auto_error.entities, error.entities);
        assert_eq!(auto_error.debug_record_keys, error.debug_record_keys);
        assert_eq!(auto_error.operand_indices, error.operand_indices);
        assert!(auto_error.message.contains("injected exact failure"));
    }

    #[test]
    fn a_tangent_cavity_contact_survives_remote_body_fusion() {
        let outer = Part::sphere(5., None).expect("outer sphere");
        // Half the source tolerance gives the point contact a finite touching section.
        let inner = Part::sphere(
            4.,
            Some(
                &Location::translation(1. + 0.5 * golf_core::geometry::BASE_TOLERANCE, 0., 0.)
                    .expect("tangent cavity"),
            ),
        )
        .expect("inner sphere");
        let part = Part::difference(&outer, &[&inner]).expect("internally tangent cavity");
        let mesh = part.mesh(0.05, 45.).expect("raw tangent mesh");
        let facets = FacetBody::new(mesh.points, mesh.triangles).expect("raw triangles");
        let mut meetings = HashMap::new();
        let mut contacts = 0;
        for issue in facets.issues() {
            let golf_facets::FacetIssue::Crossing { triangles: [a, b] } = *issue else {
                continue;
            };
            let pair = [a, b].map(|t| mesh.triangle_face_indices[t] as usize);
            if pair[0] == pair[1] {
                continue;
            }
            let geometry = pair.map(|i| {
                part.part()
                    .face(
                        mesh.unique_faces[i]
                            .key_at(&part, OPERATION)
                            .expect("source key"),
                    )
                    .expect("source face")
                    .parametric_geometry()
                    .expect("source geometry")
                    .expect("analytic sphere")
            });
            if !geometry.iter().all(|g| {
                matches!(
                    &**g.surface.geometry,
                    golf_core::geometry::Surface::Sphere(_)
                )
            }) {
                continue;
            }
            let triangles = [a, b].map(|t| facets.triangle(t));
            assert_eq!(
                source_crossing(
                    [&geometry[0], &geometry[1]],
                    triangles,
                    golf_core::geometry::BASE_TOLERANCE,
                    [golf_core::geometry::BASE_TOLERANCE; 2],
                    &mut meetings,
                    pair
                )
                .expect("source classification"),
                SourceCrossing::Contact
            );
            contacts += 1;
        }
        assert!(
            contacts > 0,
            "the intended touching spheres must have raw proper crossings"
        );
        let groups = part
            .faces()
            .into_iter()
            .enumerate()
            .map(|(i, f)| (f, i as u32))
            .collect();
        closed_facets("tangent cavity", 0, &part, 0.05, 45., &groups)
            .expect("contact accepted without refinement");
        let remote = Part::cuboid(
            2.,
            2.,
            2.,
            Some(&Location::translation(-4.5, 0., 0.).expect("remote overlap")),
        )
        .expect("overlapping material");
        let combined =
            Part::gathered_made(OPERATION, vec![part, remote]).expect("two material bodies");
        let groups = combined
            .faces()
            .into_iter()
            .enumerate()
            .map(|(i, f)| (f, i as u32))
            .collect();
        let (fused, _) = closed_facets("contact and overlap", 0, &combined, 0.05, 45., &groups)
            .expect("fusion retains the accepted same-body contact");
        assert!(fused.is_closed());
        assert!(fused.contains(&Point3::new(-5.25, 0., 0.)));
        assert!(!fused.contains(&Point3::new(1., 0., 0.)));
    }

    #[test]
    fn supporting_plane_straddling_without_a_trimmed_section_requests_refinement() {
        let plane = Part::cuboid(
            0.2,
            0.2,
            0.2,
            Some(&Location::translation(0.8, 0., 0.1).expect("plane location")),
        )
        .expect("plane patch");
        let sphere = Part::sphere(1., None).expect("sphere");
        let a = plane.part().faces().nth(4).expect("bottom face").0;
        let b = sphere.part().faces().next().expect("sphere face").0;
        let a = plane
            .part()
            .face(a)
            .expect("plane query")
            .parametric_geometry()
            .expect("plane geometry")
            .expect("analytic");
        let b = sphere
            .part()
            .face(b)
            .expect("sphere query")
            .parametric_geometry()
            .expect("sphere geometry")
            .expect("analytic");
        let triangles = [
            [
                Point3::new(0.7, -0.1, 0.),
                Point3::new(0.9, -0.1, 0.),
                Point3::new(0.8, 0.1, 0.),
            ],
            [
                Point3::new(0.8, -0.6, 0.),
                Point3::new(0.8, 0.36, 0.48),
                Point3::new(0.8, 0.36, -0.48),
            ],
        ];
        let facets = FacetBody::new(
            triangles.into_iter().flatten().collect(),
            vec![[0, 1, 2], [3, 4, 5]],
        )
        .expect("crossing triangles");
        assert_eq!(
            facets.issues(),
            [golf_facets::FacetIssue::Crossing { triangles: [0, 1] }]
        );
        assert_eq!(
            source_crossing(
                [&a, &b],
                triangles,
                golf_core::geometry::BASE_TOLERANCE,
                [golf_core::geometry::BASE_TOLERANCE; 2],
                &mut HashMap::new(),
                [0, 1]
            )
            .expect("classification"),
            SourceCrossing::Refine
        );
    }

    #[test]
    fn a_spherical_body_with_a_planar_cavity_can_refine() {
        let outer = Part::sphere(5., None).expect("outer sphere");
        let cavity = Part::cuboid(
            0.02,
            0.8,
            0.8,
            Some(&Location::translation(4.94, 0., 0.).expect("cavity location")),
        )
        .expect("planar cavity");
        let part = Part::difference(&outer, &[&cavity]).expect("closed cavity");
        let groups = part
            .faces()
            .into_iter()
            .enumerate()
            .map(|(i, f)| (f, i as u32))
            .collect();
        let mut chords = Vec::new();
        let (mesh, _) = retry_mesh(0.05, |chord| {
            chords.push(chord);
            closed_facets("planar cavity", 0, &part, chord, 45., &groups)
        })
        .expect("trimmed faces do not intersect");
        assert_eq!(chords, [0.05, 0.025]);
        assert!(mesh.is_closed());
        assert_eq!(mesh.shells().1, 2);
        assert!(!mesh.contains(&Point3::new(4.94, 0., 0.)));
    }

    #[test]
    fn a_thin_eccentric_spherical_shell_requests_refinement() {
        let outer = Part::sphere(5., None).expect("outer sphere");
        let at = Location::translation(0.09, 0., 0.).expect("eccentric cavity");
        let inner = Part::sphere(4.9, Some(&at)).expect("inner sphere");
        let shell = Part::difference(&outer, &[&inner]).expect("closed thin shell");
        let groups = shell
            .faces()
            .into_iter()
            .enumerate()
            .map(|(i, face)| (face, i as u32))
            .collect();
        let mut chords = Vec::new();
        let (mesh, used) = retry_mesh(0.05, |chord| {
            chords.push(chord);
            closed_facets("thin shell", 0, &shell, chord, 45., &groups)
                .map(|(body, _)| (body, chord))
        })
        .expect("disjoint source surfaces permit finer approximation");
        assert_eq!(chords, [0.05, 0.025, 0.0125]);
        assert_eq!(used, 0.0125);
        assert!(mesh.is_closed());
        assert_eq!(mesh.shells().1, 2);
        assert!(mesh.issues().is_empty());
    }

    #[test]
    fn surface_side_values_distinguish_both_sides_and_the_tolerance_band() {
        use golf_core::geometry::Placed;
        use golf_core::geometry::Plane;
        use golf_core::geometry::Sphere;
        use golf_core::geometry::Surface;

        for scale in [0.125, 1., 8.] {
            for shift in [Vector3::ZERO, Vector3::splat(2_f64.powi(20) * scale)] {
                let tolerance = golf_core::geometry::BASE_TOLERANCE * scale;
                let pose =
                    golf_spaces::Rigid::try_from(golf_spaces::Isometry3::from_translation(shift))
                        .expect("rigid translation");
                let plane = Placed::new(Surface::Plane(Plane), pose);
                let sphere = Placed::new(
                    Surface::Sphere(Sphere::new(2. * scale).expect("sphere")),
                    pose,
                );
                let rounding = golf_spaces::rounding::of(shift.abs().max_element().max(2. * scale));
                for offsets in [
                    [-2. * tolerance, 0., 2. * tolerance],
                    [-0.5 * tolerance, 0., 0.5 * tolerance],
                ] {
                    let planar = triangle_sides(
                        &plane.borrowed(),
                        offsets.map(|z| Point3::new(0., 0., z) + shift),
                        shift,
                    )
                    .expect("plane projections");
                    let spherical = triangle_sides(
                        &sphere.borrowed(),
                        offsets.map(|x| Point3::new(2. * scale + x, 0., 0.) + shift),
                        Point3::new(2. * scale, 0., 0.) + shift,
                    )
                    .expect("sphere projections away from poles");
                    for values in [planar, spherical] {
                        for (value, expected) in values.into_iter().zip(offsets) {
                            assert!(
                                (value - expected).abs() <= rounding,
                                "{value} != {expected}"
                            );
                            assert_eq!(value > tolerance, expected > tolerance);
                            assert_eq!(value < -tolerance, expected < -tolerance);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mesh_retry_is_bounded_and_only_handles_refinable_crossings() {
        for reason in ["no source section", "same analytic face"] {
            let mut chords = Vec::new();
            let result = retry_mesh(0.05, |chord| {
                chords.push(chord);
                if chord == 0.0125 {
                    Ok(chord)
                } else {
                    Err(MeshAttemptError::Refine(Box::new(failed(reason))))
                }
            })
            .expect("two refinements succeed");
            assert_eq!(chords, [0.05, 0.025, 0.0125]);
            assert_eq!(result, 0.0125);
        }
        for reason in ["missing face", "fixed mesh fold", "Boolean backend failure"] {
            let mut chords = Vec::new();
            let result = retry_mesh::<()>(0.05, |chord| {
                chords.push(chord);
                Err(failed(reason).into())
            })
            .expect_err("terminal failures are not retried");
            assert_eq!(chords, [0.05]);
            assert_eq!(result.message, reason);
        }
    }

    #[test]
    fn mesh_retry_exhaustion_reports_attempts_and_source_faces() {
        let part = cuboid(1., 1., 1.);
        let face = part.faces().into_iter().next().expect("cube face");
        let mut chords = Vec::new();
        let error = retry_mesh::<()>(0.05, |chord| {
            chords.push(chord);
            Err(MeshAttemptError::Refine(Box::new(
                failed("proper crossing").selection(face),
            )))
        })
        .expect_err("the attempt limit is enforced");
        assert_eq!(chords, [0.05, 0.025, 0.0125]);
        assert_eq!(error.entities, [Some(crate::EntityHandle::Face(face))]);
        assert_eq!(
            error.message,
            "mesh refinement exhausted at chords [0.05, 0.025, 0.0125]: proper crossing"
        );
        let mut count = 0;
        let error = retry_mesh::<()>(f64::from_bits(1), |_| {
            count += 1;
            Err(MeshAttemptError::Refine(Box::new(failed(
                "proper crossing",
            ))))
        })
        .expect_err("a chord that underflows cannot be retried");
        assert_eq!(count, 1);
        assert!(error.message.contains("proper crossing"));
    }

    #[test]
    fn auto_mesh_refinement_keeps_the_exact_fallback_reason() {
        let outer = Part::sphere(5., None).expect("outer sphere");
        let at = Location::translation(0.09, 0., 0.).expect("eccentric cavity");
        let inner = Part::sphere(4.9, Some(&at)).expect("inner sphere");
        let shell = Part::difference(&outer, &[&inner]).expect("closed thin shell");
        let empty = empty();
        let exact_error = failed("injected exact failure");
        let diff = meshed(
            &shell,
            &empty,
            [&shell, &empty],
            0.05,
            45.,
            Some(exact_error.message.clone()),
        )
        .expect("mesh refinement succeeds");
        assert_eq!(diff.chord, 0.0125);
        assert_eq!(diff.fallback, Some(exact_error.message));
        assert_eq!(diff.method, DiffMethod::Mesh);
        assert_eq!(
            (diff.removed.len(), diff.added.len(), diff.common.len()),
            (1, 0, 0)
        );
    }

    #[test]
    fn three_overlapping_cubes_have_a_closed_outer_mesh() {
        let shifts = [(0., 0., 0.), (0.4, 0.3, 0.2), (0.8, 0.6, 0.4)];
        let points: Vec<_> = shifts
            .into_iter()
            .flat_map(|(x, y, z)| {
                (0..8).map(move |i| {
                    Point3::new(
                        (i / 4) as f64 + x,
                        (i / 2 % 2) as f64 + y,
                        (i % 2) as f64 + z,
                    )
                })
            })
            .collect();
        let triangles = (0..3)
            .flat_map(|i| {
                unit_box(0, None)
                    .into_iter()
                    .map(move |t| t.map(|v| v + i * 8))
            })
            .collect();
        let body = FacetBody::new(points, triangles)
            .expect("three individually closed cubes")
            .with_groups((0..36).map(|t| t / 2).collect())
            .expect("source faces");
        let owners = (0..36).map(|t| t / 12).collect::<Vec<_>>();
        let (repaired, _, fills) =
            fuse_mesh_solids("the cubes", body, &owners, 0.1).expect("closed union of cubes");
        assert_eq!(fills, vec![false; repaired.triangles().len()]);
        assert_eq!(repaired.open_edges().len(), 0);
        assert!(repaired.issues().is_empty(), "{:?}", repaired.issues());
        assert_eq!(
            repaired
                .groups()
                .expect("source faces survive both clips")
                .iter()
                .copied()
                .collect::<BTreeSet<_>>(),
            (0..18).collect()
        );
        // Three unit cubes minus two 0.6 * 0.7 * 0.8 pairwise overlaps; the first/third
        // overlap (0.2 * 0.4 * 0.6) equals the triple overlap and cancels.
        const UNION_VOLUME: f64 = 3. - 2. * (0.6 * 0.7 * 0.8);
        assert!((repaired.volume().expect("closed union") - UNION_VOLUME).abs() <= ROUNDING);
    }

    #[test]
    fn mesh_fusion_preserves_disjoint_solids_and_inward_cavities() {
        let cubes = [
            (6., 0., false, 0),
            (4., 1., true, 0),
            (1., 2., false, 1),
            (1., 10., false, 2),
        ];
        let points = cubes
            .iter()
            .flat_map(|&(size, at, _, _)| {
                (0..8).map(move |i| {
                    Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64) * size
                        + Vector3::splat(at)
                })
            })
            .collect();
        let triangles = cubes
            .iter()
            .enumerate()
            .flat_map(|(i, &(_, _, inward, _))| {
                unit_box(0, None).into_iter().map(move |t| {
                    let [a, b, c] = t.map(|v| v + i as u32 * 8);
                    if inward { [a, c, b] } else { [a, b, c] }
                })
            })
            .collect();
        let owners = cubes
            .iter()
            .flat_map(|&(_, _, _, owner)| std::iter::repeat_n(owner, 12))
            .collect::<Vec<_>>();
        let body = FacetBody::new(points, triangles)
            .expect("cavity, island and distant cube")
            .with_groups((0..48).map(|t| t / 2).collect())
            .expect("source faces");
        let (fused, _, _) = fuse_mesh_solids("cavity and islands", body, &owners, 0.01)
            .expect("independent materials fuse without filling the cavity");
        assert!(fused.issues().is_empty(), "{:?}", fused.issues());
        assert_eq!(fused.shells().1, 4);
        assert_eq!(fused.solids().expect("solids").len(), 3);
        const VOLUME: f64 = 216. - 64. + 1. + 1.;
        assert!((fused.volume().expect("closed material") - VOLUME).abs() <= ROUNDING);
        assert!(!fused.contains(&Point3::splat(4.)));
        assert!(fused.contains(&Point3::splat(2.5)));
        assert_eq!(
            fused
                .groups()
                .expect("all source faces retained")
                .iter()
                .copied()
                .collect::<BTreeSet<_>>(),
            (0..24).collect()
        );
    }

    #[test]
    fn contained_material_does_not_become_a_cavity_during_fusion() {
        for cavity in [false, true] {
            let mut boxes = vec![
                (Point3::ZERO, Vector3::splat(6.), false, 0),
                (Point3::splat(1.), Vector3::ONE, false, 1),
                (Point3::new(5., 2., 2.), Vector3::new(2., 2., 2.), false, 2),
            ];
            if cavity {
                boxes.insert(1, (Point3::splat(3.), Vector3::ONE, true, 0));
            }
            let points = boxes
                .iter()
                .flat_map(|&(at, size, _, _)| {
                    (0..8).map(move |i| {
                        at + Vector3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64) * size
                    })
                })
                .collect();
            let triangles = boxes
                .iter()
                .enumerate()
                .flat_map(|(i, &(_, _, inward, _))| {
                    unit_box(0, None).into_iter().map(move |t| {
                        let [a, b, c] = t.map(|v| v + i as u32 * 8);
                        if inward { [a, c, b] } else { [a, b, c] }
                    })
                })
                .collect::<Vec<_>>();
            let groups = (0..triangles.len()).map(|i| i as u32 / 2).collect();
            let body = FacetBody::new(points, triangles)
                .expect("closed boxes")
                .with_groups(groups)
                .expect("source faces");
            let owners = boxes
                .iter()
                .flat_map(|b| std::iter::repeat_n(b.3, 12))
                .collect::<Vec<_>>();
            let (fused, _, fills) =
                fuse_mesh_solids("contained materials", body, &owners, 0.01).expect("union");
            assert!(
                (fused.volume().expect("closed union") - if cavity { 219. } else { 220. }).abs()
                    <= ROUNDING
            );
            assert_eq!(fills, vec![false; fused.triangles().len()]);
            assert!(fused.contains(&Point3::splat(1.5)));
            assert_eq!(fused.contains(&Point3::splat(3.5)), !cavity);
            assert!(fused.contains(&Point3::new(6.5, 3., 3.)));
        }
    }

    #[test]
    fn mesh_fusion_requires_source_labels() {
        let mesh = cuboid(1., 1., 1.).mesh(0.1, 45.).expect("cube mesh");
        let body = FacetBody::new(mesh.points, mesh.triangles).expect("facets");
        let labels = vec![0; body.triangles().len()];
        let error = fuse_mesh_solids("unlabelled", body, &labels, 0.1)
            .expect_err("a missing face label cannot be guessed");
        assert_eq!(
            error.message,
            "mesh fusion needs a source body and face for every triangle"
        );
    }

    #[test]
    fn planar_cubes_sharing_a_side_whose_triangles_cross_are_repaired_into_one_box() {
        let points = (0..12)
            .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64))
            .chain([Point3::new(1., 0.6, 0.3)])
            .collect::<Vec<_>>();
        let triangles = [unit_box(0, None), unit_box(1, Some(12))].concat();
        let body = FacetBody::new(points, triangles).expect("a body");
        let groups = (0..body.triangles().len() as u32).map(|t| t / 2).collect();
        let body = body.with_groups(groups).expect("a group for each triangle");
        let owners = (0..body.triangles().len())
            .map(|t| usize::from(t >= 12))
            .collect::<Vec<_>>();
        let (repaired, deviation, _) =
            fuse_mesh_solids("the body", body, &owners, 0.).expect("a closed body");
        let groups = repaired
            .groups()
            .expect("the groups are kept")
            .iter()
            .collect::<BTreeSet<_>>();
        // Each side of each cube but the two they share.
        assert_eq!(groups.len(), 10);
        assert_eq!(deviation, MIN_DEVIATION * 6f64.sqrt());
        assert_eq!(repaired.triangles().len(), 20);
        assert!(repaired.issues().is_empty(), "{:?}", repaired.issues());
        let volume = repaired.volume().expect("a closed body has a volume");
        assert!((volume - 2.).abs() <= ROUNDING, "{volume}");
    }

    #[test]
    fn a_cut_region_with_no_volume_is_left_out_and_counted() {
        let points = (0..8)
            .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64))
            .chain([(5., 0.), (6., 0.), (5., 1.)].map(|(x, y)| Point3::new(x, y, 0.)))
            .collect::<Vec<_>>();
        // A cube, and a closed sheet of two triangles over the same corners facing both ways.
        let triangles = [unit_box(0, None), vec![[8, 9, 10], [8, 10, 9]]].concat();
        let result = golf_facets::FacetBoolean {
            sources: vec![None; triangles.len()],
            body: FacetBody::new(points, triangles).expect("a body"),
        };
        let far = FacetBody::new(
            (0..8)
                .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2 + 20) as f64))
                .collect(),
            unit_box(0, None),
        )
        .expect("a body");
        let offset = Offset::new(&far, 0.).expect("an offset");
        let found = found(
            &result,
            &result.body,
            &offset,
            Some(0.01),
            &Arc::from(Vec::new()),
        )
        .expect("the regions");
        assert_eq!((found.regions.len(), found.ignored), (1, 1));
    }

    #[test]
    fn the_walls_of_a_slot_narrower_than_the_probes_are_not_inner_walls() {
        let slot = Part::cuboid(
            0.01,
            10.,
            10.,
            Some(&Location::translation(0., 0., 2.).expect("finite location")),
        )
        .expect("the fixture operation accepts");
        let mesh = Part::difference(&cuboid(10., 10., 10.), &[&slot])
            .and_then(|p| p.mesh(0.1, 15.))
            .expect("a block with a slot 0.01 wide");
        let slotted = mesh.triangles.len();
        // Two cubes away from the block that overlap, so their triangles cross.
        let start = mesh.points.len() as u32;
        let cube = |at: f64| {
            (0..8).map(move |i| {
                Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64) + Vector3::splat(at)
            })
        };
        let points = mesh
            .points
            .iter()
            .copied()
            .chain(cube(20.))
            .chain(cube(20.2));
        let triangles = mesh
            .triangles
            .iter()
            .copied()
            .chain([start, start + 8].into_iter().flat_map(|first| {
                unit_box(0, None)
                    .into_iter()
                    .map(move |t| t.map(|i| i + first))
            }))
            .collect();
        let body = FacetBody::new(points.collect(), triangles).expect("a body");
        let inner = inner_walls(&body, 0.01);
        assert!(!inner.is_empty());
        assert_eq!(inner.iter().filter(|&&t| t < slotted).count(), 0);
    }

    #[test]
    fn each_side_of_a_wedge_moves_out_at_least_its_share_of_the_offset() {
        // A prism over a triangle with a corner of 30 degrees.
        let (x, y) = (
            10. * golf_spaces::real::cos(30f64.to_radians()),
            10. * golf_spaces::real::sin(30f64.to_radians()),
        );
        let points = [(0., 0.), (10., 0.), (x, y)]
            .into_iter()
            .flat_map(|(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, 1.)])
            .collect::<Vec<_>>();
        let triangles = vec![
            [0, 4, 2],
            [1, 3, 5],
            [0, 2, 3],
            [0, 3, 1],
            [2, 4, 5],
            [2, 5, 3],
            [4, 0, 1],
            [4, 1, 5],
        ];
        let body = FacetBody::new(points, triangles).expect("a body");
        assert!(body.volume().expect("a closed body") > 0.);
        let distance = 0.02;
        let moved = Offset::new(&body, distance).expect("a moved body").moved;
        for t in 0..body.triangles().len() {
            let [p, q, r] = body.triangle(t);
            let normal = (q - p).cross(r - p).normalize();
            for (from, to) in body.triangle(t).iter().zip(moved.triangle(t)) {
                let out = (to - *from).dot(normal);
                assert!(out >= FACE_SHARE * distance - ROUNDING, "{out}");
            }
        }
    }

    #[test]
    fn open_edges_a_little_apart_are_welded() {
        // A unit cube whose top is on copies of its top corners, 1e-4 higher.
        let points = (0..8)
            .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64))
            .chain([1, 3, 5, 7].map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, 1. + 1e-4)))
            .collect::<Vec<_>>();
        let copy = |i: u32| if i % 2 == 1 { 8 + i / 2 } else { i };
        let triangles = unit_box(0, None)
            .into_iter()
            .enumerate()
            .map(|(t, tri)| if t >= 10 { tri.map(copy) } else { tri })
            .collect::<Vec<_>>();
        let body = FacetBody::new(points, triangles).expect("a body");
        assert!(!body.is_closed());
        let (repaired, _, _) = closed("the body", body, 0.01, Vec::new()).expect("a closed body");
        assert_eq!(repaired.triangles().len(), 12);
        let volume = repaired.volume().expect("a closed body has a volume");
        assert!((volume - 1.).abs() <= ROUNDING, "{volume}");
    }

    #[test]
    fn a_corner_crack_keeps_its_first_side_group_without_a_source_check() {
        let points = vec![
            Point3::new(0., 0., 0.),
            Point3::new(0.001, 0., 0.),
            Point3::new(0., 0.001, 0.),
            Point3::new(0., 0., 0.001),
        ];
        // Three faces meet at the missing fourth face's corners.
        let triangles = [[0, 1, 2], [0, 3, 1], [1, 3, 2], [0, 2, 3]];
        let part = Part::cuboid(1., 1., 1., None).expect("source faces");
        let open = FacetBody::new(points, triangles[..3].to_vec())
            .and_then(|body| body.with_groups(vec![0, 1, 2]))
            .expect("three source groups");
        let (repaired, _, fills) = fuse_mesh_solids("corner crack", open.clone(), &[0; 3], 0.01)
            .expect("corner crack is filled through preparation");
        assert!(repaired.is_closed());
        assert_eq!(fills, [false, false, false, true]);
        let first_side = filled(open.points(), open.triangles(), 0.01)[0].0;
        let first_group = open
            .triangles()
            .iter()
            .zip(open.groups().expect("source groups"))
            .find_map(|(&[p, q, r], &g)| {
                ([(p, q), (q, r), (r, p)].contains(&first_side)).then_some(g)
            })
            .expect("first side borders a source face");
        assert_eq!(repaired.groups().expect("retained groups")[3], first_group);
        let faces = part.faces();
        let sources = (0..3)
            .map(|group| MeshSource {
                face: faces[group],
                operand: 0,
                body: part.part().bodies().next().expect("one source body").0,
                shell: part.part().shells().next().expect("one source shell").0,
                group: group as u32,
            })
            .collect::<Vec<_>>();
        check_mesh_crossings(
            "corner crack",
            &part,
            &repaired,
            &fills,
            &sources,
            &mut HashMap::new(),
            true,
        )
        .expect("repair fills do not need source geometry");
        let crossing = FacetBody::new(
            vec![
                Point3::new(-1., -1., 0.),
                Point3::new(1., -1., 0.),
                Point3::new(0., 1., 0.),
                Point3::new(0., -0.5, -1.),
                Point3::new(0., 0.5, 1.),
                Point3::new(0., 0.5, -1.),
            ],
            vec![[0, 1, 2], [3, 4, 5]],
        )
        .and_then(|body| body.with_groups(vec![0, 1]))
        .expect("crossing triangles");
        assert!(
            crossing
                .issues()
                .iter()
                .any(|issue| matches!(issue, golf_facets::FacetIssue::Crossing { .. }))
        );
        check_mesh_crossings(
            "repair crossing",
            &part,
            &crossing,
            &[true, false],
            &sources,
            &mut HashMap::new(),
            true,
        )
        .expect("a fill crossing is not a source-face crossing");
    }

    #[test]
    fn residual_crossings_between_material_bodies_are_refused_even_for_fills() {
        let part = Part::gathered_made(OPERATION, vec![cuboid(2., 2., 2.), cuboid(1., 1., 1.)])
            .expect("two bodies");
        let sources = part
            .part()
            .bodies()
            .enumerate()
            .map(|(group, (body, record))| {
                let shell = record.shells().next().expect("outer shell");
                let face = part
                    .part()
                    .shell(shell)
                    .expect("shell")
                    .record()
                    .face_keys()
                    .next()
                    .expect("source face");
                MeshSource {
                    body,
                    shell,
                    operand: 0,
                    group: group as u32,
                    face: ModellingFace::new(part.part(), face).expect("source handle"),
                }
            })
            .collect::<Vec<_>>();
        let mesh = FacetBody::new(
            vec![
                Point3::new(-1., -1., 0.),
                Point3::new(1., -1., 0.),
                Point3::new(0., 1., 0.),
                Point3::new(0., -0.5, -1.),
                Point3::new(0., 0.5, 1.),
                Point3::new(0., 0.5, -1.),
            ],
            vec![[0, 1, 2], [3, 4, 5]],
        )
        .and_then(|mesh| mesh.with_groups(vec![0, 1]))
        .expect("unresolved crossing");
        check_mesh_crossings(
            "before fusion",
            &part,
            &mesh,
            &[],
            &sources,
            &mut HashMap::new(),
            false,
        )
        .expect("different materials are sent to clipping");
        for fills in [[false, false], [true, false]] {
            let error = check_mesh_crossings(
                "after fusion",
                &part,
                &mesh,
                &fills,
                &sources,
                &mut HashMap::new(),
                true,
            )
            .expect_err("unresolved inter-body crossing");
            let MeshAttemptError::Terminal(error) = error else {
                panic!("clipping failure is terminal")
            };
            assert_eq!(error.entities.len(), 2);
            assert_eq!(error.operand_indices.as_ref(), [Some(0), Some(0)]);
            assert!(
                error
                    .message
                    .contains("unresolved crossing between material bodies")
            );
        }
    }

    #[test]
    fn a_cut_region_no_deeper_than_the_shallowest_is_left_out_and_counted() {
        let unit = |z: f64, height: f64| {
            (0..8)
                .map(|i| {
                    let top = (i % 2) as f64;
                    Point3::new((i / 4) as f64, (i / 2 % 2) as f64, z + top * height)
                })
                .collect::<Vec<_>>()
        };
        // A slab 0.001 thick on a unit cube.
        let slab = FacetBody::new(unit(1., 1e-3), unit_box(0, None)).expect("a slab");
        let cube = FacetBody::new(unit(0., 1.), unit_box(0, None)).expect("a cube");
        let result = golf_facets::FacetBoolean {
            sources: vec![None; slab.triangles().len()],
            body: slab.clone(),
        };
        let offset = Offset::new(&cube, 0.).expect("an offset");
        let found = found(&result, &slab, &offset, Some(0.01), &Arc::from(Vec::new()))
            .expect("the regions");
        assert_eq!((found.regions.len(), found.ignored), (0, 1));
    }

    #[test]
    fn cubes_that_touch_along_an_edge_are_two_closed_shells() {
        // A unit cube, and one beside it along x and y, sharing its edge at x = y = 1.
        let points =
            (0..8)
                .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2) as f64))
                .chain((0..8).map(|i| {
                    Point3::new((1 + i / 4) as f64, (1 + i / 2 % 2) as f64, (i % 2) as f64)
                }))
                .collect::<Vec<_>>();
        // The second cube's corners at x = y = 1 are the first's.
        let shared = |i: u32| match i {
            8 => 6,
            9 => 7,
            i => i,
        };
        let triangles = unit_box(0, None)
            .into_iter()
            .chain(
                unit_box(0, None)
                    .into_iter()
                    .map(|t| t.map(|i| shared(i + 8))),
            )
            .collect::<Vec<_>>();
        let body = FacetBody::new(points, triangles)
            .expect("a body")
            .with_groups((0..24).map(|t| t / 2).collect())
            .expect("source faces");
        assert_eq!(body.open_edges().len(), 1);
        let owners = (0..24).map(|t| t / 12).collect::<Vec<_>>();
        let (apart, _, _) =
            fuse_mesh_solids("the body", body, &owners, 0.01).expect("a closed body");
        // The points on the edge move into each cube by a millionth of the box diagonal, 3.
        let moved = 12. * MIN_DEVIATION * 3.;
        let volume = apart.volume().expect("a closed body has a volume");
        assert!((volume - 2.).abs() <= moved, "{volume}");
        let far = FacetBody::new(
            (0..8)
                .map(|i| Point3::new((i / 4) as f64, (i / 2 % 2) as f64, (i % 2 + 20) as f64))
                .collect(),
            unit_box(0, None),
        )
        .expect("a body");
        let cut = golf_facets::boolean(&apart, &far, FacetOp::Cut).expect("a cut");
        let cut = cut.body.volume().expect("a closed body has a volume");
        assert!((cut - 2.).abs() <= moved, "{cut}");
    }

    #[test]
    fn only_a_crack_is_filled() {
        // A square sheet with a slit 0.001 wide in it: its outside is a loop, and so is the slit.
        let points = [
            (0., 0.),
            (10., 0.),
            (10., 10.),
            (0., 10.),
            (1., 5.),
            (9., 5.),
            (9., 5.001),
            (1., 5.001),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.));
        let triangles = [
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let fill = filled(&points, &triangles, 0.01)
            .into_iter()
            .flat_map(|(_, fill)| fill)
            .collect::<Vec<_>>();
        assert_eq!(fill.len(), 2, "{fill:?}");
        assert!(fill.iter().flatten().all(|&i| i >= 4), "{fill:?}");
    }
}
