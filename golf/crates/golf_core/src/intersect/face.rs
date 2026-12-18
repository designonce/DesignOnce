/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where two faces meet: their surfaces' curves, clipped to both faces' domains.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::HashSet;

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::IntoTolerance;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Tolerance;
use golf_spaces::ToleranceError;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Circle;
use crate::geometry::CoedgeKind;
use crate::geometry::Curve;
use crate::geometry::Ellipse;
use crate::geometry::FaceGeometry;
use crate::geometry::FaceLeafParts;
use crate::geometry::FitOptions;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::Line;
use crate::geometry::NurbsCurve;
use crate::geometry::Pcurve;
use crate::geometry::QuadLeaf;
use crate::geometry::SpaceCurve;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::isometry_from_axes;
use crate::geometry::meet::Raised;
use crate::geometry::meet::Ranged;
use crate::geometry::meet::Track;
use crate::intersect::Branch;
use crate::intersect::IntersectError;
use crate::intersect::UnresolvedSection;
use crate::intersect::band;
use crate::intersect::branch::hyperbola_arc;
use crate::intersect::closed::MOST_SAME_TURN;
use crate::intersect::closed::SAME_GRID;
use crate::intersect::closed::SAME_TURN;
use crate::intersect::closed::has_closed_form;
use crate::intersect::closed::in_closed_form;
use crate::intersect::closed::marched;
use crate::intersect::crossing::section_seeds_near;
use crate::intersect::march;
use crate::intersect::march::SAG_SHARE;
use crate::intersect::march::TURN;
use crate::intersect::pieces;

/// Minimum requested error for numerically fitted intersection pcurves, in millimetres.
const MIN_PCURVE_TOLERANCE: f64 = 1e-8;
/// Points fitted in each span of a marched piece.
const POINTS_PER_SPAN: usize = 4;

/// A piece of curve along which two faces meet: in standard position, placed by `isometry`, from
/// `u = 0` to its span, with its pcurve on each face.
#[derive(Clone, Debug)]
pub struct Segment {
    /// The curve in standard position, from `u = 0` to its span.
    pub curve: Curve<Vector3>,
    /// Where the curve is placed.
    pub isometry: golf_spaces::Rigid<Isometry<3>>,
    /// On the first face, then the second, each sharing the curve's `u`.
    pub pcurves: [Pcurve; 2],
    /// Whether the piece is a closed loop, ending where it starts.
    pub closed: bool,
    /// The furthest the pcurves, raised onto their surfaces, were found from the curve, at samples:
    /// for a marched piece, at each sample of its curve's last round as well.
    pub error: Error,
    /// How far the curve is from both surfaces: for a curve fitted through marched points, the
    /// furthest it was found from points corrected onto them plus how far those may be from them;
    /// for a piece of an ellipse given as its chord, a bound on how far it strays from the ellipse;
    /// zero for a curve in closed form.
    pub curve_error: Error,
    /// Whether the piece meets its contract: its branch traced until it left its box or closed,
    /// every point of it found on both surfaces, and its curve and pcurves fitted within the
    /// tolerance.
    pub complete: bool,
    /// Whether the faces only touch along it, rather than crossing there.
    pub touching: bool,
    /// For a piece that bounds where the faces are one surface, within the tolerance: how far the
    /// first face is from the second's surface along the second's normal there. The curve lies on
    /// one face's surface and that far from the other's, and the faces are one on the side where
    /// they are nearer. `None` for a piece where the faces meet.
    pub apart: Option<f64>,
}

impl Segment {
    /// The placed point of the curve at `u`.
    pub fn point(&self, u: f64) -> Point3 {
        self.isometry * self.curve.point(Umm(u))
    }

    /// The placed points at `u = 0` and at the curve's span.
    pub fn ends(&self) -> [Point3; 2] {
        [self.point(0.), self.point(self.curve.span())]
    }
}

/// How two faces meet, as [`face_face`] gives it.
#[derive(Clone, Debug)]
pub enum Meeting {
    /// The faces' surfaces are one surface.
    Coincident,
    /// The pieces of curve along which the faces meet; none where they do not meet.
    Segments(Vec<Segment>),
}

/// How many times the tolerance from the other face's surface [`face_face`] looks for where a
/// face's edges meet it.
const BOUNDARY_REACH: f64 = 20.;

/// The pieces of curve along which faces `a` and `b` meet, or that their surfaces are one:
/// [`face_face_given`] with the points where each face's edges meet the other face within
/// 20 tolerances of its surface, inside it. Faces whose surfaces are one, as [`on_one_surface`]
/// finds them, are coincident. Refuses a tolerance that is not finite and above zero; the default
/// is golf's base tolerance, or the rounding of the faces' coordinates where that is larger.
pub fn face_face(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    tolerance: impl IntoTolerance,
) -> Result<Meeting, IntersectError> {
    let tolerance = faces_tolerance(tolerance, [&a, &b])?;
    let parts = [a.leaf_parts(), b.leaf_parts()];
    let [a, b] = with_parts([a, b], &parts);
    if on_one_surface(a.clone(), b.clone(), tolerance)? {
        return Ok(Meeting::Coincident);
    }
    let reach = BOUNDARY_REACH * tolerance;
    let points = [(a.clone(), b.clone()), (b.clone(), a.clone())]
        .into_iter()
        .map(|(face, other)| edge_meetings(face, other, reach))
        .collect::<Result<Vec<_>, _>>()?
        .concat();
    meeting(a, b, || points, &[], reach, tolerance, true)
}

/// The distance `tolerance` asks for between `faces`: for the default, the base tolerance or the
/// rounding of the faces' largest coordinate.
fn faces_tolerance(
    tolerance: impl IntoTolerance,
    faces: [&FaceGeometry<'_>; 2],
) -> Result<f64, IntersectError> {
    Ok(match tolerance.into_tolerance()? {
        Tolerance::Given(given) => given.get(),
        Tolerance::Default => Tolerance::Default.resolve(
            crate::geometry::BASE_TOLERANCE,
            golf_spaces::rounding::size_of(faces.iter().flat_map(|f| {
                let bounds = f.bounds();
                [bounds.min, bounds.max]
            })),
        ),
    })
}

/// `faces`, each given its leaf parts from `parts`.
fn with_parts<'f>(
    faces: [FaceGeometry<'f>; 2],
    parts: &'f [Option<std::borrow::Cow<'f, FaceLeafParts<'f>>>; 2],
) -> [FaceGeometry<'f>; 2] {
    let [a, b] = faces;
    [(a, &parts[0]), (b, &parts[1])].map(|(face, parts)| FaceGeometry {
        parts: parts.as_deref(),
        ..face
    })
}

/// Where the edges of `face`, its coedges raised onto its surface, meet `other` within `reach` of
/// its surface, inside it.
fn edge_meetings(
    face: FaceGeometry<'_>,
    other: FaceGeometry<'_>,
    reach: f64,
) -> Result<Vec<Point3>, IntersectError> {
    let Some(parts) = other.leaf_parts() else {
        return Ok(Vec::new());
    };
    let surface = std::sync::Arc::new(face.surface.retained());
    let met = face
        .domain
        .loops()
        .iter()
        .flat_map(|l| &l.coedges)
        .filter(|c| matches!(c.kind, CoedgeKind::Edge { .. }))
        .map(|c| {
            let origin = c.pcurve.origin();
            let curve = SpaceCurve::on_surface(surface.clone(), c.pcurve.clone().rebased())?;
            let (from, to) = c.ends();
            Ok(section_seeds_near(
                &curve,
                (from.0 - origin, to.0 - origin),
                other.surface,
                &parts,
                reach,
            ))
        })
        .collect::<Result<Vec<_>, IntersectError>>()?;
    Ok(met
        .into_iter()
        .flatten()
        .map(|m| m.point)
        .filter(|p| other.contains_trim(p, reach))
        .collect())
}

/// The pieces of curve along which faces `a` and `b` meet, or that their surfaces are one, where
/// `points` gives every point where an edge of either face meets the other face, inside it, within
/// `reach` of its surface, but for edges along the `known` stretches; it is called only where it
/// is needed. Curves in closed form are cut at boundary curves, the points and known stretches'
/// ends. Others are traced from the points, and closed pieces through none are looked for where
/// they can be. No piece runs along a known stretch, but where faces are marched from their cells,
/// as when a traced piece runs along an edge of either face that is not on a known stretch.
/// Refuses a tolerance as [`face_face`] does.
pub fn face_face_given(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    points: impl FnOnce() -> Vec<Point3>,
    known: &[Known<'_>],
    reach: f64,
    tolerance: impl IntoTolerance,
) -> Result<Meeting, IntersectError> {
    let tolerance = faces_tolerance(tolerance, [&a, &b])?;
    meeting(a, b, points, known, reach, tolerance, false)
}

/// [`face_face_given`], where `not_one` says the faces are already found not to be one surface by
/// [`same_faces`].
fn meeting(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    points: impl FnOnce() -> Vec<Point3>,
    known: &[Known<'_>],
    reach: f64,
    tolerance: f64,
    not_one: bool,
) -> Result<Meeting, IntersectError> {
    let Some(bounds) = meeting_box(a.clone(), b.clone(), tolerance) else {
        return Ok(Meeting::Segments(Vec::new()));
    };
    if let Some(found) = in_closed_form(a.surface, b.surface, &bounds, tolerance, || {
        overlap_box(a.clone(), b.clone(), tolerance)
    }) {
        if found.coincident {
            return Ok(Meeting::Coincident);
        }
        let mut points = points();
        points.extend(known.iter().flat_map(Known::ends));
        let cuts = Cuts {
            points: &points,
            reach,
        };
        let mut segments = clipped(
            a,
            b,
            &found.branches,
            &bounds,
            tolerance,
            Some(&cuts),
            known,
        )?;
        for s in &mut segments {
            s.touching = found.touching;
        }
        return Ok(Meeting::Segments(segments));
    }
    // Surfaces with no closed form are marched, which costs much: not at all where the faces'
    // leaves keep apart. Their leaf parts are made once for all that follows.
    let parts = [a.leaf_parts(), b.leaf_parts()];
    let [a, b] = with_parts([a, b], &parts);
    let mut near = NearRegions::new(a.clone(), b.clone(), tolerance);
    if near
        .as_mut()
        .is_some_and(|n| n.search(1) && n.regions.is_empty())
    {
        return Ok(Meeting::Segments(Vec::new()));
    }
    if pieces::neighbours(a.surface, b.surface, &bounds, tolerance).is_some() {
        return by_regions(a, b, &bounds, tolerance, near, not_one, known);
    }
    // Faces one over a part are near parallel there, which their leaves show.
    let band = match near.as_ref() {
        Some(n) if !n.may_be_parallel() => None,
        _ => {
            let boxes = near.as_ref().map(NearRegions::boxes);
            band::band(&a, &b, &bounds, boxes.as_deref(), known, tolerance)?
        }
    };
    let surfaces = [a.surface, b.surface];
    let pair = Pair {
        faces: [a, b],
        bounds,
        tolerance,
    };
    let Some(band) = band else {
        return traced(pair, points, known, reach, near, not_one);
    };
    let curves = match band {
        // One over all of the grid: coincident where they are one surface.
        band::Band::Whole
            if !not_one && same_faces(pair.faces[0].clone(), pair.faces[1].clone(), tolerance) =>
        {
            return Ok(Meeting::Coincident);
        }
        band::Band::Whole => Vec::new(),
        band::Band::Bounded(curves) => curves,
    };
    // Where the faces are one over part of them, the pieces marched where they are tangent all
    // along are not curves; the others are kept, traced to the end or not.
    match traced(pair, points, known, reach, near, not_one)? {
        Meeting::Coincident if curves.is_empty() => Ok(Meeting::Coincident),
        Meeting::Coincident => Ok(Meeting::Segments(curves)),
        Meeting::Segments(found) => Ok(Meeting::Segments(
            found
                .into_iter()
                .filter(|s| !tangent_along(s, surfaces, tolerance))
                .chain(curves)
                .collect(),
        )),
    }
}

/// Two faces whose surfaces have no closed form, the box they meet in, and the tolerance.
struct Pair<'f> {
    faces: [FaceGeometry<'f>; 2],
    bounds: Aabb<Vector3>,
    tolerance: f64,
}

/// Whether the surfaces of `a` and `b` are tangent all along `segment`, their normals within
/// [`MOST_SAME_TURN`] of parallel, as sines, at each of [`TANGENT_SAMPLES`] steps inside it.
fn tangent_along(
    segment: &Segment,
    [a, b]: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    tolerance: f64,
) -> bool {
    let span = segment.curve.span();
    (1..TANGENT_SAMPLES).all(|k| {
        let p = segment.point(span * k as f64 / TANGENT_SAMPLES as f64);
        let normal = |surface| march::nearest(surface, &p, None, tolerance).map(|n| n.1);
        normal(a)
            .zip(normal(b))
            .is_some_and(|(na, nb)| na.cross(nb).length() <= MOST_SAME_TURN)
    })
}

/// Steps along a marched piece at which the faces are looked at for being tangent there.
const TANGENT_SAMPLES: usize = 8;

/// The pieces where the faces of `pair` meet, marched from the points and from closed branches'
/// seeds.
fn traced<'f>(
    pair: Pair<'f>,
    points: impl FnOnce() -> Vec<Point3>,
    known: &[Known<'_>],
    reach: f64,
    near: Option<NearRegions<'f>>,
    not_one: bool,
) -> Result<Meeting, IntersectError> {
    let Pair {
        faces: [a, b],
        bounds,
        tolerance,
    } = pair;
    let points = points();
    let Some(traced) = march::between([a.clone(), b.clone()], &points, known, &bounds, tolerance)
    else {
        return by_regions(a, b, &bounds, tolerance, near, not_one, known);
    };
    let poles = singular_points(&[a.clone(), b.clone()], tolerance);
    let mut segments = Vec::new();
    for branch in &traced {
        let Branch::Points {
            lengths, closed, ..
        } = branch
        else {
            continue;
        };
        let length = lengths.last().copied().unwrap_or(0.);
        // An open branch no longer than the reach is a point where the faces touch, as where
        // tangent surfaces meet at a corner; its samples, corrected across tangent surfaces, scatter
        // too far along it to fit a curve through.
        if !closed && length <= reach {
            continue;
        }
        let found = between_poles(branch, length, &poles, tolerance)
            .into_iter()
            .filter(|&((s0, s1), _)| s1 - s0 > tolerance)
            .map(|(range, ends)| segment(branch, range, ends, a.clone(), b.clone(), tolerance))
            .collect::<Result<Vec<_>, _>>()?;
        segments.extend(resolved(branch, found)?);
    }
    // A closed branch through no point lies inside both faces.
    let look = where_loops(a.clone(), b.clone(), &bounds, tolerance);
    if !look.discs && look.round.iter().flatten().all(|&r| !r) {
        return Ok(Meeting::Segments(segments));
    }
    let already = traced
        .iter()
        .flat_map(|branch| match branch {
            Branch::Points { points, .. } => points.clone(),
            _ => Vec::new(),
        })
        .collect::<Vec<_>>();
    // An open branch inside the faces passes through the points, and is traced from them already.
    let loops = march::loops([a.clone(), b.clone()], &bounds, tolerance, &already, look);
    segments.extend(clipped(a, b, &loops, &bounds, tolerance, None, known)?);
    Ok(Meeting::Segments(segments))
}

/// Whether two placed surfaces meet in closed form, so that [`face_face_given`] cuts their curves
/// at the points it is given. Refuses a tolerance that is not finite and above zero.
pub fn meet_in_closed_form(
    a: crate::geometry::PlacedOwnerRef<'_, Surface>,
    b: crate::geometry::PlacedOwnerRef<'_, Surface>,
    tolerance: f64,
) -> Result<bool, ToleranceError> {
    Tolerance::given(tolerance)?;
    Ok(has_closed_form(a, b, tolerance))
}

/// The pieces where faces `a` and `b`, whose surfaces have no closed form, meet inside `bounds`:
/// marched from the middles of the regions where their leaves come near (`near`, searched on to
/// the end), or from a grid over the box where there are none, and from their edges' points nearest
/// the box, and clipped to both faces by meeting each curve with every coedge; a branch whose
/// corrector stops by one of the `known` stretches ends where it crosses it. Coincident where
/// [`same_faces`] finds them one, unless `not_one` says it has already found them not.
fn by_regions<'a>(
    a: FaceGeometry<'a>,
    b: FaceGeometry<'a>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    near: Option<NearRegions<'a>>,
    not_one: bool,
    known: &[Known<'_>],
) -> Result<Meeting, IntersectError> {
    if !not_one && same_faces(a.clone(), b.clone(), tolerance) {
        return Ok(Meeting::Coincident);
    }
    let regions = near.and_then(NearRegions::all);
    let regions = regions.as_deref();
    // A meeting along a face's edge may be too short for the regions to find.
    let seeds = [a.clone(), b.clone()]
        .iter()
        .flat_map(|f| f.boundary_points(bounds))
        .collect::<Vec<_>>();
    let found = marched(
        a.surface, b.surface, bounds, tolerance, regions, &seeds, known,
    );
    if found.coincident {
        return Ok(Meeting::Coincident);
    }
    let mut segments = clipped(a, b, &found.branches, bounds, tolerance, None, &[])?;
    for s in &mut segments {
        s.touching |= found.touching;
    }
    Ok(Meeting::Segments(without_repeats(
        segments, bounds, tolerance,
    )))
}

/// `segments` but those stopped short that lie all along a complete one: that curve again, traced
/// from another seed up to where its tracing stopped. They lie within the shortest step and a
/// step's sag of it, for the march's steps over `bounds`.
fn without_repeats(
    mut segments: Vec<Segment>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> Vec<Segment> {
    let step = (bounds.max - bounds.min).length().max(tolerance) / march::STEPS_ACROSS;
    let near = march::LEAST_TOLERANCES * tolerance + step * march::TURN;
    let repeated = segments
        .iter()
        .map(|s| {
            !s.complete
                && segments
                    .iter()
                    .any(|other| other.complete && lies_along(s, other, near))
        })
        .collect::<Vec<_>>();
    let mut repeated = repeated.into_iter();
    segments.retain(|_| !repeated.next().unwrap_or(false));
    segments
}

/// Samples along a piece looked at for its lying along another.
const ALONG_SAMPLES: usize = 8;

/// Whether every one of [`ALONG_SAMPLES`] + 1 points evenly along `s`, its ends included, is within
/// `near` of `other`'s curve.
fn lies_along(s: &Segment, other: &Segment, near: f64) -> bool {
    let span = s.curve.span();
    (0..=ALONG_SAMPLES).all(|k| {
        let p = s.point(span * k as f64 / ALONG_SAMPLES as f64);
        let local = other.isometry.inverse_transform_point(p);
        other.curve.project(&local, None).is_ok_and(|u| {
            let u = u.0.clamp(0., other.curve.span());
            (other.curve.point(Umm(u)) - local).length() <= near
        })
    })
}

/// The share of a period a face's parameters must span for it to count as going round it.
const ROUND_SHARE: f64 = 0.999;
/// Radians added to the angle within which two faces' normal cones count as parallel.
const GAUSS_SLACK: f64 = 1e-3;

/// Where faces `a` and `b` may meet in a closed curve inside both. First checks the transversal
/// normal-cone theorem inside `bounds` (grown by the march reach): when both faces have proven
/// single-hemisphere normal cones `(u_a, s_a)` and `(u_b, s_b)` with `s_a + s_b < arccos(|u_a ·
/// u_b|)`, the direction `v = u_a × u_b` has `v · (n_a × n_b) > 0` everywhere on any intersection
/// inside the box, ruling out all closed loops (including on NURBS surfaces). Otherwise, a curve
/// bounding a disc on both surfaces holds an interior distance extremum with collinear normals,
/// ruled out when certified normal cones over one face's full parameter box and the other surface's
/// witness region cannot overlap; any uncertified surface fails open. Any other closed branch runs
/// round a period that a face goes round.
fn where_loops(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> march::LoopSearch {
    if no_closed_loop_by_transversal_cones(&a, &b, bounds, tolerance) {
        return march::LoopSearch {
            discs: false,
            round: [[false; 2]; 2],
        };
    }
    // A face goes round a period where its parameters span it.
    let round = |f: FaceGeometry<'_>| {
        let periods = f.surface.geometry.periods();
        match f.domain.parameter_box() {
            Some((lo, hi)) => {
                [0, 1].map(|i| periods[i].is_some_and(|p| hi[i] - lo[i] >= p * ROUND_SHARE))
            }
            None => periods.map(|p| p.is_some()),
        }
    };
    let discs = may_have_disc_loop(&a, &b, bounds) && may_have_disc_loop(&b, &a, bounds);
    march::LoopSearch {
        discs,
        round: [round(a), round(b)],
    }
}

enum BoxLeaves {
    Plane(Vector3, golf_spaces::Rigid<Isometry<3>>),
    Leaves(Vec<(Aabb<Vector3>, Vector3, f64)>),
    Uncertified,
}

/// Proven leaves (world AABB + world normal cone) of `face` overlapping `box_world` (and `face`'s
/// enclosing parameter box when available), or the exact plane normal/frame for planar faces.
fn face_box_leaves(face: &FaceGeometry<'_>, box_world: &Aabb<Vector3>) -> BoxLeaves {
    let iso = face.surface.isometry;
    let rot = iso.rotation();
    if matches!(*face.surface.as_geometry(), Surface::Plane(_)) {
        return BoxLeaves::Plane(rot * Vector3::Z, iso);
    }
    let Some(local_box) = box_in_local(box_world, iso) else {
        return BoxLeaves::Uncertified;
    };
    let uv_box = face.domain.enclosing_parameter_box();
    let hierarchy = match (face.surface.as_geometry(), uv_box) {
        (Surface::Nurbs(n), _) => Some(std::borrow::Cow::Borrowed(n.hierarchy())),
        (_, Some((lo, hi))) => face.surface.geometry.hierarchy(UVmm(lo), UVmm(hi)),
        (_, None) => smooth_analytic_hierarchy(face.surface.as_geometry(), &local_box),
    };
    let Some(hierarchy) = hierarchy else {
        return BoxLeaves::Uncertified;
    };
    if !hierarchy.proven() || hierarchy.is_empty() {
        return BoxLeaves::Uncertified;
    }
    let periods = face.surface.geometry.periods();
    let mut leaves = Vec::new();
    let mut uncertified = false;
    hierarchy.bvh().overlapping(&local_box, |k| {
        if uncertified {
            return;
        }
        let leaf = hierarchy.leaf(k);
        if let Some((lo, hi)) = uv_box
            && !leaf_overlaps_uv(&leaf, lo, hi, periods)
        {
            return;
        }
        let spread = leaf.bounds.spread;
        let heading = leaf.bounds.heading;
        if !spread.is_finite() || spread >= FRAC_PI_2 || heading == Vector3::ZERO {
            uncertified = true;
            return;
        }
        match (rot * heading).try_normalize() {
            Some(unit_h) => leaves.push((leaf.placed(iso).aabb(), unit_h, spread)),
            None => uncertified = true,
        }
    });
    if uncertified {
        return BoxLeaves::Uncertified;
    }
    BoxLeaves::Leaves(leaves)
}

/// Whether `world_box` comes within `tolerance` of the plane with frame `plane_iso` (`z = 0`).
fn box_near_plane(
    world_box: &Aabb<Vector3>,
    plane_iso: golf_spaces::Rigid<Isometry<3>>,
    tolerance: f64,
) -> bool {
    let Some(local) = box_in_local(world_box, plane_iso) else {
        return true;
    };
    local.min.z <= tolerance && local.max.z >= -tolerance
}

/// Whether transversal proven normal cones of `a` and `b` over their mutually overlapping leaves
/// inside `bounds` (grown by the march reach) prove that no closed intersection curve can lie
/// inside both faces within `bounds`.
fn no_closed_loop_by_transversal_cones(
    a: &FaceGeometry<'_>,
    b: &FaceGeometry<'_>,
    bounds: &Aabb<Vector3>,
    tolerance: f64,
) -> bool {
    let size = (bounds.max - bounds.min).length().max(tolerance);
    let step = size / march::STEPS_ACROSS;
    let loop_box = bounds.grown(step + tolerance);
    let pad = tolerance.max(rounding::of(
        loop_box.min.abs().max(loop_box.max.abs()).max_element(),
    ));
    match (face_box_leaves(a, &loop_box), face_box_leaves(b, &loop_box)) {
        (BoxLeaves::Plane(na, _), BoxLeaves::Plane(nb, _)) => {
            !cones_may_be_parallel((na, 0.), (nb, 0.))
        }
        (BoxLeaves::Plane(n_plane, plane_iso), BoxLeaves::Leaves(leaves))
        | (BoxLeaves::Leaves(leaves), BoxLeaves::Plane(n_plane, plane_iso)) => {
            let active: Vec<NormalCone> = leaves
                .iter()
                .filter(|(b_aabb, _, _)| box_near_plane(b_aabb, plane_iso, pad))
                .map(|&(_, h, s)| (h, s))
                .collect();
            if active.is_empty() {
                return true;
            }
            merged_cone(&active).is_some_and(|cone| !cones_may_be_parallel(cone, (n_plane, 0.)))
        }
        (BoxLeaves::Leaves(la), BoxLeaves::Leaves(lb)) => {
            if la.is_empty() || lb.is_empty() {
                return true;
            }
            let bvh_b = golf_bvh::Bvh::new(
                &lb.iter()
                    .map(|(box_b, _, _)| box_b.grown(pad))
                    .collect::<Vec<_>>(),
            );
            let mut keep_a = vec![false; la.len()];
            let mut keep_b = vec![false; lb.len()];
            for (ia, (box_a, _, _)) in la.iter().enumerate() {
                bvh_b.overlapping(box_a, |ib| {
                    keep_a[ia] = true;
                    keep_b[ib] = true;
                });
            }
            let cones_a: Vec<NormalCone> = la
                .iter()
                .zip(keep_a)
                .filter_map(|(&(_, h, s), k)| k.then_some((h, s)))
                .collect();
            let cones_b: Vec<NormalCone> = lb
                .iter()
                .zip(keep_b)
                .filter_map(|(&(_, h, s), k)| k.then_some((h, s)))
                .collect();
            if cones_a.is_empty() || cones_b.is_empty() {
                return true;
            }
            let (Some(ca), Some(cb)) = (merged_cone(&cones_a), merged_cone(&cones_b)) else {
                return false;
            };
            !cones_may_be_parallel(ca, cb)
        }
        _ => false,
    }
}

/// Whether `leaf`'s UV rectangle overlaps `[lo, hi]` modulo `periods`.
fn leaf_overlaps_uv(leaf: &QuadLeaf, lo: Point2, hi: Point2, periods: [Option<f64>; 2]) -> bool {
    (0..2).all(|i| match periods[i] {
        Some(p) if p > 0. => {
            hi[i] - lo[i] >= p
                || ((lo[i] - leaf.hi[i]) / p).ceil() <= ((hi[i] - leaf.lo[i]) / p).floor()
        }
        _ => leaf.lo[i] <= hi[i] && leaf.hi[i] >= lo[i],
    })
}

type NormalCone = (Vector3, f64);
type FaceCones = (Vec<NormalCone>, Aabb<Vector3>);

/// Relative axial pad on a flat cylinder/cone local box so its hierarchy span is nonzero.
const DEGENERATE_AXIS_SHARE: f64 = 1e-6;

/// World-space normal cones and world AABB covering `face`'s certified parameter enclosure.
/// Returns `None` when the trim enclosure or surface hierarchy is unavailable, unproven, or has an
/// unbounded/singular normal cone.
fn face_parameter_box_cones(face: &FaceGeometry<'_>) -> Option<FaceCones> {
    let (lo, hi) = face.domain.enclosing_parameter_box()?;
    let hierarchy = face.surface.geometry.hierarchy(UVmm(lo), UVmm(hi))?;
    if !hierarchy.proven() || hierarchy.is_empty() {
        return None;
    }
    let periods = face.surface.geometry.periods();
    let iso = face.surface.isometry;
    let rot = iso.rotation();
    let mut cones = Vec::new();
    let mut world_box: Option<Aabb<Vector3>> = None;
    for k in 0..hierarchy.len() {
        let leaf = hierarchy.leaf(k);
        if !leaf_overlaps_uv(&leaf, lo, hi, periods) {
            continue;
        }
        let spread = leaf.bounds.spread;
        let heading = leaf.bounds.heading;
        if !spread.is_finite() || spread >= PI || heading == Vector3::ZERO {
            return None;
        }
        let unit_h = (rot * heading).try_normalize()?;
        cones.push((unit_h, spread));
        let placed_box = leaf.placed(iso).aabb();
        world_box = Some(match world_box {
            Some(acc) => acc.union(&placed_box),
            None => placed_box,
        });
    }
    Some((cones, world_box?))
}

fn farthest_pair_corners(a: &Aabb<Vector3>, b: &Aabb<Vector3>) -> f64 {
    let dx = (a.max.x - b.min.x).abs().max((b.max.x - a.min.x).abs());
    let dy = (a.max.y - b.min.y).abs().max((b.max.y - a.min.y).abs());
    let dz = (a.max.z - b.min.z).abs().max((b.max.z - a.min.z).abs());
    Vector3::new(dx, dy, dz).length()
}

pub(in crate::intersect) fn box_in_local(
    world_box: &Aabb<Vector3>,
    iso: golf_spaces::Rigid<Isometry<3>>,
) -> Option<Aabb<Vector3>> {
    let inv = iso.inverse().ok()?;
    let xs = [world_box.min.x, world_box.max.x];
    let ys = [world_box.min.y, world_box.max.y];
    let zs = [world_box.min.z, world_box.max.z];
    let mut corners = [Point3::ZERO; 8];
    let mut idx = 0;
    for x in xs {
        for y in ys {
            for z in zs {
                corners[idx] = inv * Point3::new(x, y, z);
                idx += 1;
            }
        }
    }
    let pad = rounding::of(rounding::size_of(corners));
    Some(Aabb::around(corners.into_iter()).grown(pad))
}

/// Returns a proven hierarchy covering `local_box` for smooth analytic surfaces where `local_box`
/// excludes every projection singularity (axis, sphere center, torus major circle). Returns `None`
/// for surfaces that can clamp at a boundary or have competing interior sheets.
pub(in crate::intersect) fn smooth_analytic_hierarchy<'a>(
    surface: &'a Surface,
    local_box: &Aabb<Vector3>,
) -> Option<std::borrow::Cow<'a, crate::geometry::SurfaceHierarchy>> {
    let hits_z_axis = local_box.min.x <= 0.
        && local_box.max.x >= 0.
        && local_box.min.y <= 0.
        && local_box.max.y >= 0.;
    let axial_pad = |u_period: f64| -> f64 {
        if local_box.min.z == local_box.max.z {
            (u_period * DEGENERATE_AXIS_SHARE).max(rounding::of(local_box.min.z.abs()))
        } else {
            0.
        }
    };
    match surface {
        Surface::Cylinder(c) if !hits_z_axis => {
            let z_pad = axial_pad(c.u_period());
            surface.hierarchy(
                UVmm(Point2::new(0., local_box.min.z - z_pad)),
                UVmm(Point2::new(c.u_period(), local_box.max.z + z_pad)),
            )
        }
        Surface::Cone(c) if !hits_z_axis => {
            let z_pad = axial_pad(c.u_period());
            if c.apex().is_some_and(|apex| {
                if c.half_angle() > 0. {
                    local_box.min.z - z_pad <= apex
                } else {
                    local_box.max.z + z_pad >= apex
                }
            }) {
                return None;
            }
            surface.hierarchy(
                UVmm(Point2::new(0., local_box.min.z - z_pad)),
                UVmm(Point2::new(c.u_period(), local_box.max.z + z_pad)),
            )
        }
        Surface::Sphere(s) if !(hits_z_axis && local_box.min.z <= 0. && local_box.max.z >= 0.) => {
            let half_v = FRAC_PI_2 * s.radius();
            surface.hierarchy(
                UVmm(Point2::new(0., -half_v)),
                UVmm(Point2::new(s.u_period(), half_v)),
            )
        }
        Surface::Torus(t) if !hits_z_axis => {
            let [Some(pu), Some(pv)] = t.periods() else {
                return None;
            };
            let cx = 0.0_f64.clamp(local_box.min.x, local_box.max.x);
            let cy = 0.0_f64.clamp(local_box.min.y, local_box.max.y);
            let r_min = real::hypot(cx, cy);
            let fx = local_box.min.x.abs().max(local_box.max.x.abs());
            let fy = local_box.min.y.abs().max(local_box.max.y.abs());
            let r_max = real::hypot(fx, fy);
            let hits_core_ring = local_box.min.z <= 0.
                && local_box.max.z >= 0.
                && r_min <= t.major_radius()
                && t.major_radius() <= r_max;
            if hits_core_ring {
                return None;
            }
            surface.hierarchy(UVmm(Point2::ZERO), UVmm(Point2::new(pu, pv)))
        }
        _ => None,
    }
}

/// World-space normal cones covering every point of `surface` inside `witness_world`, or `None`
/// when a unique smooth interior projection sheet cannot be certified.
fn surface_witness_cones(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    witness_world: &Aabb<Vector3>,
) -> Option<Vec<(Vector3, f64)>> {
    let iso = surface.isometry;
    let rot = iso.rotation();
    if matches!(*surface.as_geometry(), Surface::Plane(_)) {
        return Some(vec![(rot * Vector3::Z, 0.)]);
    }
    let local_box = box_in_local(witness_world, iso)?;
    let hierarchy = smooth_analytic_hierarchy(surface.geometry, &local_box)?;
    if !hierarchy.proven() || hierarchy.is_empty() {
        return None;
    }
    let mut cones = Vec::new();
    let mut uncertified = false;
    hierarchy.bvh().overlapping(&local_box, |k| {
        if uncertified {
            return;
        }
        let leaf = hierarchy.leaf(k);
        let spread = leaf.bounds.spread;
        let heading = leaf.bounds.heading;
        if !spread.is_finite() || spread >= PI || heading == Vector3::ZERO {
            uncertified = true;
            return;
        }
        match (rot * heading).try_normalize() {
            Some(unit_h) => cones.push((unit_h, spread)),
            None => uncertified = true,
        }
    });
    (!uncertified).then_some(cones)
}

/// Whether two normal cones `(h1, s1)` and `(h2, s2)` can contain parallel or antiparallel normals.
fn cones_may_be_parallel((h1, s1): (Vector3, f64), (h2, s2): (Vector3, f64)) -> bool {
    let limit = s1 + s2 + GAUSS_SLACK;
    if limit >= FRAC_PI_2 {
        return true;
    }
    let between = real::acos(h1.dot(h2).abs().min(1.));
    between <= limit
}

/// Bounding cone `(heading, spread)` with `spread < FRAC_PI_2` containing all `cones`, or `None`.
pub(in crate::intersect) fn merged_cone(cones: &[(Vector3, f64)]) -> Option<(Vector3, f64)> {
    if cones.is_empty() {
        return None;
    }
    let sum = cones.iter().fold(Vector3::ZERO, |acc, &(h, _)| acc + h);
    let heading = sum.try_normalize()?;
    let spread = cones
        .iter()
        .map(|&(h, s)| real::acos(heading.dot(h).clamp(-1., 1.)) + s)
        .fold(0., f64::max);
    (spread.is_finite() && spread < FRAC_PI_2).then_some((heading, spread))
}

/// Whether a closed branch bounding a disc on `a` inside `bounds` may attain an interior distance
/// extremum whose normal is parallel to `b`'s normal at its nearest foot. Fails open (`true`) when
/// either side cannot be certified.
fn may_have_disc_loop(a: &FaceGeometry<'_>, b: &FaceGeometry<'_>, bounds: &Aabb<Vector3>) -> bool {
    let Some((cones_a, box_a)) = face_parameter_box_cones(a) else {
        return true;
    };
    let loop_box = bounds.grown((bounds.max - bounds.min).length() / march::STEPS_ACROSS);
    let r_b = farthest_pair_corners(&box_a, &loop_box);
    if !r_b.is_finite() {
        return true;
    }
    let witness_b = box_a.grown(r_b);
    let Some(cones_b) = surface_witness_cones(b.surface, &witness_b) else {
        return true;
    };
    if cones_b.is_empty() {
        return false;
    }
    if let Some(merged_b) = merged_cone(&cones_b)
        && !cones_a
            .iter()
            .any(|&ca| cones_may_be_parallel(ca, merged_b))
    {
        return false;
    }
    cones_a
        .iter()
        .any(|&ca| cones_b.iter().any(|&cb| cones_may_be_parallel(ca, cb)))
}

/// Points a branch is cut at, where they are within `reach` of it.
pub(in crate::intersect) struct Cuts<'a> {
    pub points: &'a [Point3],
    pub reach: f64,
}

/// A stretch of curve the caller knows lies on both faces' surfaces, as an edge of one face that
/// lies on the other face's surface does. [`face_face_given`] gives no piece along it.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    /// The placed curve the stretch is on.
    pub curve: crate::geometry::SpaceCurveRef<'a>,
    /// The stretch's parameters on the curve, increasing.
    pub range: (f64, f64),
    /// A box holding the stretch, where one is kept.
    pub bounds: Option<Aabb<Vector3>>,
    /// How near a point must be to the stretch to be on it.
    pub reach: f64,
}

impl Known<'_> {
    /// Whether `p` is within the reach of the stretch.
    pub(in crate::intersect) fn holds(&self, p: &Point3) -> bool {
        if self
            .bounds
            .is_some_and(|b| b.distance_squared(p) > self.reach * self.reach)
        {
            return false;
        }
        self.nearest(p)
            .is_some_and(|q| (q - p).length() <= self.reach)
    }

    /// The point of the stretch nearest `p`: its curve's, or else the stretch's nearer end.
    /// `None` where `p` does not project onto the curve.
    pub(in crate::intersect) fn nearest(&self, p: &Point3) -> Option<Point3> {
        let t = self.curve.project(p, None).ok()?;
        let (from, to) = self.range;
        // Round a period, the parameter in the range, or else the end of it nearer round.
        let t = match self.curve.period() {
            Some(period) => {
                let t = from + (t.0 - from).rem_euclid(period);
                match t > to && from + period - t < t - to {
                    true => from,
                    false => t,
                }
            }
            None => t.0,
        };
        Some(self.curve.point(Umm(t.clamp(from, to))))
    }

    fn ends(&self) -> [Point3; 2] {
        [self.range.0, self.range.1].map(|t| self.curve.point(Umm(t)))
    }
}

/// Whether `p` is on one of the `known` stretches.
pub(in crate::intersect) fn on_known(known: &[Known<'_>], p: &Point3) -> bool {
    known.iter().any(|k| k.holds(p))
}

/// The box where faces `a` and `b` may meet: where their boxes overlap, grown by the tolerance, or
/// by [`BOX_ROUNDINGS`] roundings of its coordinates where more. `None` where the boxes do not
/// overlap or meet only at a point within the tolerance.
fn meeting_box(a: FaceGeometry<'_>, b: FaceGeometry<'_>, tolerance: f64) -> Option<Aabb<Vector3>> {
    let (ba, bb) = (a.bounds(), b.bounds());
    if (0..3).all(|i| ba.max[i].min(bb.max[i]) - ba.min[i].max(bb.min[i]) <= tolerance) {
        return None;
    }
    let (low, high) = (ba.min.max(bb.min), ba.max.min(bb.max));
    let largest = low.abs().max(high.abs()).max_element();
    let pad = tolerance.max(BOX_ROUNDINGS * f64::EPSILON * largest);
    let bounds = Aabb {
        min: low - Vector3::splat(pad),
        max: high + Vector3::splat(pad),
    };
    (0..3)
        .all(|i| bounds.min[i] <= bounds.max[i])
        .then_some(bounds)
}

/// Whether the surfaces of faces `a` and `b` are one surface where the faces' boxes overlap: in
/// closed form for surfaces that have one, and otherwise by projecting points of a grid over that
/// box onto both, as [`face_face`] finds them coincident. Refuses a tolerance that is not finite
/// and above zero.
pub fn on_one_surface(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    tolerance: f64,
) -> Result<bool, ToleranceError> {
    Tolerance::given(tolerance)?;
    let Some(bounds) = meeting_box(a.clone(), b.clone(), tolerance) else {
        return Ok(false);
    };
    Ok(
        match in_closed_form(a.surface, b.surface, &bounds, tolerance, || {
            overlap_box(a.clone(), b.clone(), tolerance)
        }) {
            Some(found) => found.coincident,
            None => same_faces(a, b, tolerance),
        },
    )
}

/// The steps each way of the coarsest grid over a part of a face's leaves that points where two
/// faces overlap are looked for at.
const OVERLAP_GRID_LEAST: usize = 2;
/// The most steps each way of a grid over a part of a face's leaves, doubled from
/// [`OVERLAP_GRID_LEAST`] while fewer than [`SAME_GRID`] points are found where the faces overlap.
const OVERLAP_GRID_MOST: usize = 16;

/// A refit must cover the whole trim. Ordinary coincidence tests only the overlap.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Coverage {
    Overlap,
    Whole,
}

/// In whole-face mode every interior sample of `a` must project onto the surface of `b`,
/// even on leaves too far away to overlap. Otherwise take the points of `a` over `b`, each with its
/// unit normal and the nearest point of `b`'s surface with its normal there, more than `tolerance`
/// inside both boundaries in the parameters. `visit` stops the search where it returns false;
/// the points found are returned, each once where parts share it. Points that `b`'s leaves show
/// are further than `tolerance` from it are projected only once [`SAME_GRID`] points are found.
/// `None` where `b` has no leaves.
fn overlap(
    a: FaceGeometry<'_>,
    parts: &FaceLeafParts<'_>,
    b: FaceGeometry<'_>,
    tolerance: f64,
    coverage: Coverage,
    mut visit: impl FnMut(Point3, Vector3, Point3, Vector3) -> bool,
) -> Option<Vec<Point3>> {
    // Over the parts of `a`'s leaves whose boxes come within the tolerance of `b`'s.
    let theirs = b
        .leaf_parts()?
        .parts()
        .map(|part| part.placed(b.surface.isometry))
        .collect::<Vec<_>>();
    let boxes = theirs.iter().map(QuadLeaf::aabb).collect::<Vec<_>>();
    let tree = golf_bvh::Bvh::new(&boxes);
    let near = match coverage {
        Coverage::Overlap => near_parts(parts, a.clone(), &boxes, &tree, tolerance),
        Coverage::Whole => parts.parts().collect(),
    };
    let tolerance_squared = tolerance * tolerance;
    let (lows, periods) = (
        [a.low(), b.low()],
        [a.surface.geometry.periods(), b.surface.geometry.periods()],
    );
    // The nearest point of `b`'s surface to `p`, at `at` of `a`, with its normal, where both are
    // inside their faces.
    let over_both = |at: UVmm, p: Point3| {
        if a.domain.locate(at, tolerance) != crate::geometry::Location::Inside {
            return None;
        }
        let (q, nb, on) = march::nearest(b.surface, &p, None, 0.)?;
        let on = on.into_window(UVmm(lows[1]), periods[1]);
        (b.domain.locate(on, tolerance) == crate::geometry::Location::Inside).then_some((q, nb))
    };
    let mut found = Vec::new();
    let mut away = Vec::new();
    let mut seen = HashSet::new();
    let mut n = OVERLAP_GRID_LEAST;
    while n <= OVERLAP_GRID_MOST && found.len() < SAME_GRID {
        for part in &near {
            for (i, j) in (0..=n).flat_map(|i| (0..=n).map(move |j| (i, j))) {
                // A finer grid holds the coarser's points, which were looked at already.
                if n > OVERLAP_GRID_LEAST && i % 2 == 0 && j % 2 == 0 {
                    continue;
                }
                // The far sides are taken as they are, so that neighbours' shared points are equal.
                let step = |lo: f64, hi: f64, k: usize| {
                    if k == n {
                        hi
                    } else {
                        lo + (hi - lo) * k as f64 / n as f64
                    }
                };
                let uv = UVmm::new(step(part.lo.x, part.hi.x, i), step(part.lo.y, part.hi.y, j));
                let at = uv.into_window(UVmm(lows[0]), periods[0]);
                if !seen.insert(at.0.to_array().map(f64::to_bits)) {
                    continue;
                }
                let (p, derivatives) = a.surface.geometry.point_and_derivatives(uv);
                let Some(na) = march::unit_normal(a.surface.geometry, derivatives) else {
                    continue;
                };
                let (p, na) = (a.surface.isometry * p, a.surface.isometry.rotation() * na);
                if coverage == Coverage::Whole {
                    if a.domain.locate(at, tolerance) == crate::geometry::Location::Inside {
                        let (q, nb, _) = march::nearest(b.surface, &p, None, 0.)?;
                        found.push(p);
                        if !visit(p, na, q, nb) {
                            return Some(found);
                        }
                    }
                    continue;
                }
                let near_b = tree
                    .find(
                        |t| t.distance_squared(&p) <= tolerance_squared,
                        |k| theirs[k].nearest_possible(&p) <= tolerance,
                    )
                    .is_some();
                if !near_b {
                    away.push((at, p, na));
                    continue;
                }
                let Some((q, nb)) = over_both(at, p) else {
                    continue;
                };
                found.push(p);
                if !visit(p, na, q, nb) {
                    return Some(found);
                }
            }
        }
        n *= 2;
    }
    if found.len() >= SAME_GRID {
        for (at, p, na) in away {
            let Some((q, nb)) = over_both(at, p) else {
                continue;
            };
            found.push(p);
            if !visit(p, na, q, nb) {
                break;
            }
        }
    }
    Some(found)
}

/// The parts of `parts`, face `a`'s leaves, whose boxes come within `tolerance` of one of `boxes`,
/// held in `tree`.
fn near_parts<'p>(
    parts: &'p FaceLeafParts<'_>,
    a: FaceGeometry<'_>,
    boxes: &[Aabb<Vector3>],
    tree: &golf_bvh::Bvh<Vector3>,
    tolerance: f64,
) -> Vec<&'p QuadLeaf> {
    parts
        .parts()
        .filter(|part| {
            let mine = part.placed(a.surface.isometry).aabb().grown(tolerance);
            tree.find(|t| t.overlaps(&mine), |i| boxes[i].overlaps(&mine))
                .is_some()
        })
        .collect()
}

/// Where faces `a` and `b` overlap, from their leaves: the box holding each face's parts that come
/// within `tolerance` of the other's, cut to the other's. `None` where a face has no leaves or no
/// part comes near the other's.
fn overlap_box(a: FaceGeometry<'_>, b: FaceGeometry<'_>, tolerance: f64) -> Option<Aabb<Vector3>> {
    let boxes = |face: FaceGeometry<'_>| {
        let parts = face.leaf_parts()?;
        Some(
            parts
                .parts()
                .map(|part| part.placed(face.surface.isometry).aabb())
                .collect::<Vec<_>>(),
        )
    };
    let (ba, bb) = (boxes(a)?, boxes(b)?);
    let held = |mine: &[Aabb<Vector3>], theirs: &[Aabb<Vector3>]| {
        let tree = golf_bvh::Bvh::new(theirs);
        mine.iter()
            .filter(|m| {
                let grown = m.grown(tolerance);
                tree.find(|t| t.overlaps(&grown), |i| theirs[i].overlaps(&grown))
                    .is_some()
            })
            .copied()
            .reduce(|p, q| p.union(&q))
    };
    let (ha, hb) = (held(&ba, &bb)?, held(&bb, &ba)?);
    let cut = Aabb {
        min: ha.min.max(hb.min),
        max: ha.max.min(hb.max),
    };
    (0..3).all(|i| cut.min[i] <= cut.max[i]).then_some(cut)
}

/// Whether the surfaces of faces `a` and `b` are one where the faces overlap: at every point of `a`
/// where it overlaps `b` ([`overlap`]), `b`'s surface is within `tolerance`, its normal along one
/// line with `a`'s to within [`SAME_TURN`] tolerances over the spacing of the coarsest grid on the
/// largest of `a`'s leaf parts (and [`MOST_SAME_TURN`] at most), and at least [`SAME_GRID`] such
/// points are found. Not one where `a` has no leaves.
fn same_faces(a: FaceGeometry<'_>, b: FaceGeometry<'_>, tolerance: f64) -> bool {
    let Some(parts) = a.leaf_parts() else {
        return false;
    };
    let spacing = parts
        .parts()
        .map(QuadLeaf::diagonal)
        .reduce(f64::max)
        .map_or(0., |d| d / OVERLAP_GRID_LEAST as f64);
    let turn = (SAME_TURN * tolerance / spacing).clamp(PARALLEL_TURN, MOST_SAME_TURN);
    same_over_grid(a, &parts, b, tolerance, turn, Coverage::Overlap)
}

/// Compare two independent NURBS fits of a patch whose complete trims already agree. Their
/// derivatives can differ even where the points agree. Keep the normal guard against crossings,
/// but use the measured distance in both directions to decide whether the fits agree.
pub fn coincident_refits(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    tolerance: f64,
) -> Result<bool, ToleranceError> {
    Tolerance::given(tolerance)?;
    if !matches!(a.surface.as_geometry(), Surface::Nurbs(_))
        || !matches!(b.surface.as_geometry(), Surface::Nurbs(_))
    {
        return Ok(false);
    }
    Ok([(a.clone(), b.clone()), (b, a)]
        .into_iter()
        .all(|(source, target)| {
            source.leaf_parts().is_some_and(|parts| {
                same_over_grid(
                    source.clone(),
                    &parts,
                    target,
                    tolerance,
                    MOST_SAME_TURN,
                    Coverage::Whole,
                )
            })
        }))
}

fn same_over_grid(
    a: FaceGeometry<'_>,
    parts: &FaceLeafParts<'_>,
    b: FaceGeometry<'_>,
    tolerance: f64,
    turn: f64,
    coverage: Coverage,
) -> bool {
    let mut apart = false;
    let found = overlap(a, parts, b, tolerance, coverage, |p, na, q, nb| {
        apart = (q - p).length() > tolerance || na.cross(nb).length() > turn;
        !apart
    });
    !apart && found.is_some_and(|points| points.len() >= SAME_GRID)
}

/// The least sine of the angle two surfaces that are one may turn apart by, however large the
/// faces.
const PARALLEL_TURN: f64 = 1e-6;

/// How many times a pair of leaves' parts may be split to find them apart.
const APART_SPLITS: usize = 6;
/// The most pairs of parts looked at to find two faces apart.
const APART_PAIRS: usize = 1 << 16;

/// A part of a face's leaves: the index of its leaf, the part in the surface's frame, and placed.
type PlacedPart = (usize, QuadLeaf, QuadLeaf);

/// A search for the boxes that hold every place where part of one face may come within `gap` of
/// the other, from their leaves ([`crate::geometry::face_leaves`]): the overlaps of the pairs of
/// their parts, split up to [`APART_SPLITS`] times, that are not apart. Two parts are apart where
/// their boxes are, or where along either's plane they keep more than `gap` apart.
struct NearRegions<'a> {
    faces: [FaceGeometry<'a>; 2],
    parts: [std::borrow::Cow<'a, FaceLeafParts<'a>>; 2],
    gap: f64,
    /// The pairs of parts left to look at, each with how many times it has been split.
    pending: Vec<(PlacedPart, PlacedPart, usize)>,
    looked: usize,
    regions: Vec<Aabb<Vector3>>,
    /// Whether the parts of each region may be near parallel: their planes' normals within
    /// [`MOST_SAME_TURN`] of parallel, as a sine, or one has no plane.
    parallel: Vec<bool>,
}

impl<'a> NearRegions<'a> {
    /// `None` where a face has no leaves.
    fn new(a: FaceGeometry<'a>, b: FaceGeometry<'a>, gap: f64) -> Option<Self> {
        let (pa, pb) = (a.leaf_parts()?, b.leaf_parts()?);
        if pa.is_empty() || pb.is_empty() {
            return None;
        }
        let placed = |parts: &FaceLeafParts<'_>, isometry: golf_spaces::Rigid<Isometry<3>>| {
            parts
                .indexed()
                .map(|(k, part)| (k, *part, part.placed(isometry)))
                .collect::<Vec<_>>()
        };
        let (la, lb) = (
            placed(&pa, a.surface.isometry),
            placed(&pb, b.surface.isometry),
        );
        let boxes = |parts: &[PlacedPart]| {
            parts
                .iter()
                .map(|(_, _, placed)| placed.aabb().grown(gap))
                .collect::<Vec<_>>()
        };
        let tree = golf_bvh::Bvh::new(&boxes(&lb));
        let mut pending = Vec::new();
        tree.pairs(&boxes(&la), |i, j| pending.push((la[i], lb[j], 0)));
        Some(Self {
            faces: [a, b],
            parts: [pa, pb],
            gap,
            pending,
            looked: 0,
            regions: Vec::new(),
            parallel: Vec::new(),
        })
    }

    /// Whether the faces may be near parallel where they come within the gap of each other: the
    /// parts of a region found or of a pair left to look at may be.
    fn may_be_parallel(&self) -> bool {
        self.parallel.iter().any(|&p| p)
            || self
                .pending
                .iter()
                .any(|((_, _, px), (_, _, py), _)| near_parallel(px, py))
    }

    /// The boxes found so far and the overlaps of the pairs of parts left to look at: every place
    /// where the faces may come within the gap of each other is in one.
    fn boxes(&self) -> Vec<Aabb<Vector3>> {
        let overlap = |(_, _, px): &PlacedPart, (_, _, py): &PlacedPart| {
            px.aabb().grown(self.gap).intersection(&py.aabb())
        };
        self.regions
            .iter()
            .copied()
            .chain(self.pending.iter().filter_map(|(x, y, _)| overlap(x, y)))
            .collect()
    }

    /// Looks on until `most` boxes are found or every pair is looked at; false where more than
    /// [`APART_PAIRS`] pairs are looked at in all.
    fn search(&mut self, most: usize) -> bool {
        let gap = self.gap;
        let separated = |x: &QuadLeaf, y: &QuadLeaf| {
            !x.aabb().grown(gap).overlaps(&y.aabb())
                || [x.plane_normal(), y.plane_normal()]
                    .into_iter()
                    .flatten()
                    .any(|n| {
                        let ((xl, xh), (yl, yh)) = (x.along(n), y.along(n));
                        yl > xh + gap || xl > yh + gap
                    })
        };
        let [ia, ib] = self.faces.each_ref().map(|f| f.surface.isometry);
        while self.regions.len() < most {
            let Some(((kx, x, px), (ky, y, py), splits)) = self.pending.pop() else {
                break;
            };
            self.looked += 1;
            if self.looked > APART_PAIRS {
                return false;
            }
            if separated(&px, &py) {
                continue;
            }
            if splits == APART_SPLITS {
                // Not separated, so the grown boxes overlap.
                if let Some(region) = px.aabb().grown(gap).intersection(&py.aabb()) {
                    self.regions.push(region);
                    self.parallel.push(near_parallel(&px, &py));
                }
                continue;
            }
            // The larger part is split.
            let [pa, pb] = &self.parts;
            match px.diagonal() >= py.diagonal() {
                true => self
                    .pending
                    .extend(quarters(pa, kx, &x, ia).map(|x| (x, (ky, y, py), splits + 1))),
                false => self
                    .pending
                    .extend(quarters(pb, ky, &y, ib).map(|y| ((kx, x, px), y, splits + 1))),
            }
        }
        self.looked <= APART_PAIRS
    }

    /// Every box, in increasing order of their lowest corners and then their highest. Empty where
    /// the faces keep apart; `None` where more than [`APART_PAIRS`] pairs are looked at.
    fn all(mut self) -> Option<Vec<Aabb<Vector3>>> {
        if !self.search(usize::MAX) {
            return None;
        }
        // In an order of their own, so that what is found from them first does not depend on the
        // order the parts were split in.
        self.regions.sort_by(|r, s| {
            (0..3)
                .map(|k| r.min[k].total_cmp(&s.min[k]))
                .chain((0..3).map(|k| r.max[k].total_cmp(&s.max[k])))
                .find(|o| o.is_ne())
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        Some(self.regions)
    }
}

/// Whether two placed parts of faces' leaves may be near parallel: their planes' normals within
/// [`MOST_SAME_TURN`] of parallel, as a sine, or either has no plane.
fn near_parallel(x: &QuadLeaf, y: &QuadLeaf) -> bool {
    match (x.plane_normal(), y.plane_normal()) {
        (Some(nx), Some(ny)) => nx.cross(ny).length() <= MOST_SAME_TURN * nx.length() * ny.length(),
        _ => true,
    }
}

/// `part`, of leaf `k` of a face's surface, cut in four at the middle of its parameters, each in
/// the surface's frame and placed by `isometry`, with the leaf's index: in turn round the middle
/// from the low corner, first along `u`.
fn quarters(
    parts: &FaceLeafParts<'_>,
    k: usize,
    part: &QuadLeaf,
    isometry: golf_spaces::Rigid<Isometry<3>>,
) -> [(usize, QuadLeaf, QuadLeaf); 4] {
    let [low, low_high, high_low, high] = crate::nurbs::quartered(part.lo, part.hi);
    [low, high_low, high, low_high].map(|(a, b)| {
        let quarter = parts.part(k, a, b);
        (k, quarter, quarter.placed(isometry))
    })
}

/// The pieces of `branches` inside both faces ([`kept`]). A branch that stopped short makes its
/// pieces incomplete, and is unresolved where it gives none.
pub(in crate::intersect) fn clipped(
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    branches: &[Branch],
    bounds: &Aabb<Vector3>,
    tolerance: f64,
    cuts: Option<&Cuts<'_>>,
    known: &[Known<'_>],
) -> Result<Vec<Segment>, IntersectError> {
    let mut segments = Vec::new();
    let lows = [a.low(), b.low()];
    let poles = singular_points(&[a.clone(), b.clone()], tolerance);
    for (branch, range) in branches.iter().flat_map(|b| b.ranges(bounds)) {
        // An end of a piece is on a face's boundary where it is cut there, or where the branch
        // ends on it.
        let bounded = |s: f64, end: f64| {
            s != end
                || [&a, &b]
                    .into_iter()
                    .zip(lows)
                    .any(|(face, low)| face.on_boundary(&branch.point(s), low, tolerance))
        };
        let found = match kept(
            &branch,
            range,
            &[a.clone(), b.clone()],
            tolerance,
            cuts,
            known,
            &poles,
        ) {
            Kept::Whole => vec![segment(
                &branch,
                range,
                Ends::Closed,
                a.clone(),
                b.clone(),
                tolerance,
            )?],
            Kept::WholeFrom(s) => {
                let round = (s, s + range.1 - range.0);
                vec![segment(
                    &branch,
                    round,
                    Ends::Touching,
                    a.clone(),
                    b.clone(),
                    tolerance,
                )?]
            }
            // A piece on the faces' boundaries at both ends is all of the branch on the faces,
            // wherever its tracing stopped.
            Kept::Pieces(pieces) => pieces
                .into_iter()
                .filter(|&(s0, s1)| branch.length(s0, s1) > tolerance)
                .map(|(s0, s1)| {
                    let ends = match bounded(s0, range.0) && bounded(s1, range.1) {
                        true => Ends::Bounded,
                        false => Ends::Open,
                    };
                    segment(&branch, (s0, s1), ends, a.clone(), b.clone(), tolerance)
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        segments.extend(resolved(&branch, found)?);
    }
    Ok(segments)
}

/// The stretches of a branch from 0 to `length` between the places where it runs through any of
/// `poles`, within the tolerance and its chords' sag, each with how it ends. A branch through none
/// is one stretch.
fn between_poles(
    branch: &Branch,
    length: f64,
    poles: &[Point3],
    tolerance: f64,
) -> Vec<((f64, f64), Ends)> {
    let closed = branch.closed();
    let reach = tolerance + longest_chord(branch) * TURN * SAG_SHARE;
    let track = Ranged::new(branch, (0., length));
    let mut cuts = poles
        .iter()
        .filter_map(|p| track.on(*p, reach))
        .filter(|&s| closed || (s > 0. && s < length))
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    let stops = match (closed, cuts.first()) {
        (true, None) => return vec![((0., length), Ends::Closed)],
        (false, None) => return vec![((0., length), Ends::Open)],
        // Round a closed branch, from each cut to the next, the last round to the first.
        (true, Some(&first)) => [cuts.as_slice(), &[first + length]].concat(),
        (false, Some(_)) => [&[0.], cuts.as_slice(), &[length]].concat(),
    };
    stops
        .windows(2)
        .map(|w| ((w[0], w[1]), Ends::Open))
        .collect()
}

/// The longest chord of a marched branch; zero for a branch in closed form.
fn longest_chord(branch: &Branch) -> f64 {
    match branch {
        Branch::Points { lengths, .. } => {
            lengths.windows(2).map(|w| w[1] - w[0]).fold(0., f64::max)
        }
        _ => 0.,
    }
}

/// The points where the surfaces of `faces` collapse, as at a pole or an apex.
fn singular_points(faces: &[FaceGeometry<'_>], tolerance: f64) -> Vec<Point3> {
    faces
        .iter()
        .flat_map(|f| {
            let isometry = f.surface.isometry;
            f.surface
                .geometry
                .singular_points(tolerance)
                .into_iter()
                .map(move |p| isometry * p)
        })
        .collect()
}

/// What of a branch is on faces.
pub(in crate::intersect) enum Kept {
    /// All of a closed branch, round from the start of its range.
    Whole,
    /// All of a closed branch, round from this parameter.
    WholeFrom(f64),
    /// Stretches of the parameter, in order; round a closed branch the last may run past the end
    /// of its range.
    Pieces(Vec<(f64, f64)>),
}

/// What of `branch` over `range` is on every one of `faces`, within `tolerance`, and on none of the
/// `known` stretches, cut where it meets any of their boundaries. A piece reaching an end of an
/// open range is kept only where that end is on all of them, and all of a closed branch kept in
/// one piece is whole. A marched branch is met within its chords' sag, and each meeting moved to
/// where the side of that face's boundary changes, no further than halfway to the next meeting
/// with that face either way.
///
/// The branch is also cut where it runs through one of `poles`, and the pieces either side of
/// such a cut are never joined.
pub(in crate::intersect) fn kept(
    branch: &Branch,
    (from, to): (f64, f64),
    faces: &[FaceGeometry<'_>],
    tolerance: f64,
    cuts: Option<&Cuts<'_>>,
    known: &[Known<'_>],
    poles: &[Point3],
) -> Kept {
    let lows = faces.iter().map(FaceGeometry::low).collect::<Vec<_>>();
    // A curve in closed form may run on past where a surface ends, as a line through a cone's apex
    // runs on along the other half of the double cone, whose points the face's parameters, found
    // from the nearest point of its surface, would place inside it.
    let closed_form = !matches!(branch, Branch::Points { .. });
    let on_all = |p: &Point3| {
        faces.iter().zip(&lows).all(|(face, &low)| {
            face.holds_trim(p, low, tolerance)
                && (!closed_form
                    || face.surface.geometry.comes_within(
                        &face.surface.isometry.inverse_transform_point(*p),
                        tolerance,
                    ))
        })
    };
    // The branch's leaves, found once for every question asked of it here.
    let track = Ranged::new(branch, (from, to));
    let chord = longest_chord(branch);
    let epsilon = tolerance + chord * TURN * SAG_SHARE;
    // A marched branch's chords sag off the curve by more than a known stretch's reach, so a
    // point of one is moved onto both surfaces before it is looked for on a stretch.
    let on_a_known = |p: Point3| {
        let p = match (branch, faces) {
            (Branch::Points { .. }, [a, b]) if !known.is_empty() => {
                march::corrected(a.surface, b.surface, p, None, tolerance).map_or(p, |c| c.point)
            }
            _ => p,
        };
        on_known(known, &p)
    };
    let whole = branch.period().filter(|&period| to - from >= period);
    let given = cuts.map(|cuts| {
        cuts.points
            .iter()
            .filter_map(|p| {
                let found = track.nearest(*p);
                (found.distance <= cuts.reach).then_some((found.u, true))
            })
            .collect::<Vec<_>>()
    });
    let mut met = given.unwrap_or_default();
    met.extend({
        faces
            .iter()
            .zip(&lows)
            .flat_map(|(face, &low)| {
                let mut met = face.boundary_meetings(&track, epsilon);
                met.sort_by(f64::total_cmp);
                if chord == 0. {
                    return met.into_iter().map(|s| (s, true)).collect::<Vec<_>>();
                }
                // Each meeting's crossing is looked for only up to halfway to the next meeting
                // either way, so that two meetings within a chord keep a crossing each.
                let halfway = |i: usize, j: usize| (met[i] + met[j]) / 2.;
                (0..met.len())
                    .map(|i| {
                        let lo = if i > 0 { halfway(i - 1, i) } else { from };
                        let hi = if i + 1 < met.len() {
                            halfway(i, i + 1)
                        } else {
                            to
                        };
                        crossed(branch, face.clone(), low, met[i], chord, (lo, hi))
                    })
                    .collect()
            })
            .collect::<Vec<_>>()
    });
    // Where a surface collapses to a point its parameters turn round, so no one pcurve runs on
    // through it, and a piece's middle there may not be found on the face. Each cut is marked
    // with whether it is at a pole.
    let through_poles = poles
        .iter()
        .filter_map(|p| track.on(*p, epsilon))
        .map(|s| (s, true));
    // A marched branch that only touches one face's boundary within a chord of where it crosses
    // another's is cut where it crosses, which is found exactly, as where a blend's surface leaves
    // a face it is tangent to.
    let mut cuts = met
        .iter()
        .filter(|&&(s, crosses)| {
            crosses
                || !met
                    .iter()
                    .any(|&(t, other)| other && (t - s).abs() <= chord)
        })
        .map(|&(s, _)| (s, false))
        .chain(through_poles)
        .filter_map(|(s, pole)| match whole {
            // Round all of a closed branch, a cut at its start is one too.
            Some(period) => Some((from + (s - from).rem_euclid(period), pole)),
            None => (s > from && s < to).then_some((s, pole)),
        })
        .collect::<Vec<_>>();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    cuts.dedup_by(|x, y| {
        let same = branch.point(x.0).distance(branch.point(y.0)) <= tolerance;
        y.1 |= same && x.1;
        same
    });
    if let (Some(period), [first, .., last]) = (whole, cuts.as_slice())
        && branch.point(last.0).distance(branch.point(first.0)) <= tolerance
        && last.0 - first.0 > period / 2.
    {
        let pole = last.1;
        cuts.pop();
        cuts[0].1 |= pole;
    }
    // All of a closed branch, cut nowhere, is one closed piece; cut, its pieces run from each cut
    // to the next, the last round past the end to the first.
    if whole.is_some() && cuts.is_empty() {
        let middle = branch.point((from + to) / 2.);
        return match on_all(&middle) && !on_a_known(middle) {
            true => Kept::Whole,
            false => Kept::Pieces(Vec::new()),
        };
    }
    let ends = match whole {
        Some(period) => [cuts.as_slice(), &[(cuts[0].0 + period, cuts[0].1)]].concat(),
        None => [&[(from, false)], cuts.as_slice(), &[(to, false)]].concat(),
    };
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    for ((s0, pole), (s1, _)) in ends.windows(2).map(|w| (w[0], w[1])) {
        let past_an_end = [s0, s1]
            .into_iter()
            .any(|s| whole.is_none() && (s == from || s == to) && !on_all(&branch.point(s)));
        let middle = branch.point((s0 + s1) / 2.);
        if past_an_end || !on_all(&middle) || on_a_known(middle) {
            continue;
        }
        match pieces.last_mut() {
            Some(last) if last.1 == s0 && !pole => last.1 = s1,
            _ => pieces.push((s0, s1)),
        }
    }
    // Round a closed branch, the last piece kept runs on into the first where they meet, but at a
    // pole, and one piece round the whole of it, cut only where it touches a boundary, is all of
    // it: a marched one from where it touches, where its start is fixed by the boundary.
    if let (Some(period), [first, .., last]) = (whole, pieces.as_slice())
        && last.1 == first.0 + period
        && !cuts[0].1
    {
        let joined = (last.0, first.1 + period);
        pieces.pop();
        pieces[0] = joined;
    }
    // The end is compared as it was made, the start plus the period, as their difference can
    // round below the period.
    if let (Some(period), [(s0, s1)]) = (whole, pieces.as_slice())
        && *s1 >= s0 + period
        && cuts.iter().all(|&(_, pole)| !pole)
    {
        return match chord == 0. {
            true => Kept::Whole,
            false => Kept::WholeFrom(*s0),
        };
    }
    Kept::Pieces(pieces)
}

/// Where `branch`, within `reach` of `s` and inside `range`, crosses from inside `face` to outside
/// or back, as its points are placed on the face's surface in the window from `low`: halved to
/// where that changes, or `s` where the ends of the stretch are on one side, as at a touch; and
/// whether it crosses.
fn crossed(
    branch: &Branch,
    face: FaceGeometry<'_>,
    low: Point2,
    s: f64,
    reach: f64,
    range: (f64, f64),
) -> (f64, bool) {
    let (mut lo, mut hi) = ((s - reach).max(range.0), (s + reach).min(range.1));
    let side = |t: f64| face.holds(&branch.point(t), low, 0.);
    let start = side(lo);
    if side(hi) == start {
        return (s, false);
    }
    for _ in 0..CROSSING_HALVINGS {
        let m = (lo + hi) / 2.;
        match side(m) == start {
            true => lo = m,
            false => hi = m,
        }
    }
    ((lo + hi) / 2., true)
}

/// Halvings finding where a marched branch crosses a face's edge.
const CROSSING_HALVINGS: usize = 60;

/// `found`, unless it is empty and `branch` stopped short of leaving its box or closing.
fn resolved(branch: &Branch, found: Vec<Segment>) -> Result<Vec<Segment>, IntersectError> {
    let stopped = matches!(branch, Branch::Points { stopped, .. } if stopped.iter().any(crate::intersect::Stop::short));
    match found.is_empty() && stopped {
        true => Err(IntersectError::Unresolved(UnresolvedSection::StoppedShort)),
        false => Ok(found),
    }
}

trait BoundarySearch {
    fn boundary_points(&self, bounds: &Aabb<Vector3>) -> Vec<Point3>;

    fn boundary_meetings<T: Track<Vector3>>(
        &self,
        track: &Ranged<'_, Vector3, T>,
        tolerance: f64,
    ) -> Vec<f64>;
}

impl BoundarySearch for FaceGeometry<'_> {
    /// For each of the face's edges, its point nearest `bounds`: the nearest of
    /// [`BOUNDARY_SAMPLES`] evenly spread, refined between its neighbours.
    fn boundary_points(&self, bounds: &Aabb<Vector3>) -> Vec<Point3> {
        let off = |p: Point3| (p - p.clamp(bounds.min, bounds.max)).length();
        self.domain
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .filter(|c| matches!(c.kind, CoedgeKind::Edge { .. }))
            .filter_map(|c| {
                let (from, to) = c.ends();
                let raised = Raised {
                    surface: &self.surface,
                    pcurve: &c.pcurve,
                };
                let at = |k: usize| from.0 + (to.0 - from.0) * k as f64 / BOUNDARY_SAMPLES as f64;
                let k = (0..=BOUNDARY_SAMPLES)
                    .min_by(|&i, &j| off(raised.at(at(i))).total_cmp(&off(raised.at(at(j)))))?;
                let (mut lo, mut hi) = (at(k.saturating_sub(1)), at((k + 1).min(BOUNDARY_SAMPLES)));
                for _ in 0..BOUNDARY_REFINES {
                    let (x, y) = (lo + (hi - lo) / 3., hi - (hi - lo) / 3.);
                    match off(raised.at(x)) <= off(raised.at(y)) {
                        true => hi = y,
                        false => lo = x,
                    }
                }
                Some(raised.at((lo + hi) / 2.))
            })
            .collect()
    }

    /// The parameters along `track` where it meets the face's boundary within `tolerance`: the
    /// coedges' pcurves raised onto the surface, but for those along limits of the parameters,
    /// which the face continues across or which are single points. Where they run along each
    /// other, both ends of that stretch.
    fn boundary_meetings<T: Track<Vector3>>(
        &self,
        track: &Ranged<'_, Vector3, T>,
        tolerance: f64,
    ) -> Vec<f64> {
        self.domain
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .filter(|c| matches!(c.kind, CoedgeKind::Edge { .. }))
            .flat_map(|c| {
                let (from, to) = c.ends();
                let raised = Raised {
                    surface: &self.surface,
                    pcurve: &c.pcurve,
                };
                let range = (from.0, to.0);
                match raised.as_free() {
                    Some((curve, isometry)) => {
                        let free = crate::geometry::meet::placed(&curve, isometry);
                        track.intersections(&Ranged::new(&free, range), tolerance)
                    }
                    None => track.intersections(&Ranged::new(&raised, range), tolerance),
                }
            })
            .flat_map(|m| m.on_a())
            .collect()
    }
}

/// Points along each edge of a face looked at for the one nearest the box marching is in.
const BOUNDARY_SAMPLES: usize = 32;
/// Steps refining the point of an edge nearest the box, each keeping two thirds of the stretch.
const BOUNDARY_REFINES: usize = 20;

/// Most spans a curve fitted through a marched piece may have.
const MOST_SPANS: usize = 1 << 12;

/// How a piece of a branch ends.
#[derive(Clone, Copy, PartialEq)]
enum Ends {
    /// It is all of a closed branch.
    Closed,
    /// It is all of a closed branch, from where it touches a face's boundary round to there.
    Touching,
    /// It ends on the faces' boundaries at both ends.
    Bounded,
    /// It runs to an end of its branch's range.
    Open,
}

/// The piece of `branch` from `s0` to `s1` as a curve of its own, with its pcurves.
fn segment(
    branch: &Branch,
    (s0, s1): (f64, f64),
    ends: Ends,
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    tolerance: f64,
) -> Result<Segment, IntersectError> {
    let closed = matches!(ends, Ends::Closed | Ends::Touching);
    let mut curve_error = Error::ZERO;
    let mut complete = match branch {
        Branch::Points { stopped, .. } => {
            ends == Ends::Bounded || !stopped.iter().any(crate::intersect::Stop::short)
        }
        _ => true,
    };
    // A marched piece's pcurves, fitted with it through its samples, where they can be.
    let mut joint = [None, None];
    // A marched piece's curve at the samples of its last round, where its pcurves are checked.
    let mut checked: Vec<f64> = Vec::new();
    // The parameters on each surface of those samples, where they were found.
    let mut hints = Vec::new();
    let (curve, isometry) = match branch {
        Branch::Line { .. } => {
            let (line, isometry) = Line::between(&branch.point(s0), &branch.point(s1))?;
            (Curve::Line(line), isometry)
        }
        Branch::Circle { centre, normal, .. } => {
            let start = branch.point(s0);
            let towards = normal.cross(start - centre);
            let (circle, isometry) = Circle::from_centre(centre, &start, &towards, s1 - s0)?;
            (Curve::Circle(circle), isometry)
        }
        Branch::Ellipse {
            centre,
            major,
            normal,
            radii,
            start,
        } => match flat(*radii, start + s0, start + s1) {
            Some(gap) if !closed && gap <= FLAT_SHARE * tolerance => {
                curve_error = Error::proven(gap);
                let (line, isometry) = Line::between(&branch.point(s0), &branch.point(s1))?;
                (Curve::Line(line), isometry)
            }
            _ => {
                let arc = (s1 - s0) * (radii.0 + radii.1) / 2.;
                let ellipse = Ellipse::new(radii.0, radii.1, start + s0, arc)?;
                let isometry = isometry_from_axes(*centre, *normal, *major)?;
                (Curve::Ellipse(ellipse), isometry)
            }
        },
        Branch::Hyperbola {
            centre,
            major,
            normal,
            radii,
            start,
        } => {
            let arc = hyperbola_arc((centre, major, normal), *radii, *start, (s0, s1))?;
            let (nurbs, isometry) = NurbsCurve::standardised(arc)?;
            (Curve::Nurbs(nurbs), isometry)
        }
        Branch::Points { .. } => {
            // An end where the branch was cut at a boundary is only as near the boundary as the
            // chords' sag; it is put on the boundary where that meets the other face's surface.
            let longest = longest_chord(branch);
            let reach = ON_BOUNDARY_REACH
                * match ends {
                    Ends::Touching => longest,
                    _ => tolerance + longest * TURN * SAG_SHARE,
                };
            let ends = match ends {
                Ends::Closed => [None, None],
                // Where a closed branch touches a boundary, both its ends are put on it there.
                Ends::Touching => {
                    [on_boundary(
                        branch.point(s0),
                        a.clone(),
                        b.clone(),
                        reach,
                        tolerance,
                        true,
                    ); 2]
                }
                Ends::Bounded | Ends::Open => [s0, s1].map(|s| {
                    on_boundary(
                        branch.point(s),
                        a.clone(),
                        b.clone(),
                        reach,
                        tolerance,
                        false,
                    )
                }),
            };
            // Ends moved past each other, as on a piece shorter than the reach cut twice on one
            // edge, are left where they were.
            let along = branch.point(s1) - branch.point(s0);
            let moved = [(s0, ends[0]), (s1, ends[1])]
                .map(|(s, end)| end.unwrap_or_else(|| branch.point(s)));
            let ends = match ends == [None, None] || closed || (moved[1] - moved[0]).dot(along) > 0.
            {
                true => ends,
                false => [None, None],
            };
            // A piece whose ends are both put on a boundary is cut there, however its march
            // stopped, as where a surface ends at the face's edge.
            if !closed && ends.iter().all(Option::is_some) {
                complete = true;
            }
            // Where an end was moved, the piece is a branch of its own, from one end to the other
            // through the points between them, so that its parameter keeps pace with its points.
            let own = trim_points_branch(branch, (s0, s1), ends, reach);
            let mut samples = match &own {
                None => Samples::new(
                    branch,
                    (s0, s1),
                    [a.surface, b.surface],
                    tolerance,
                    [None; 2],
                ),
                Some((own, length)) => {
                    Samples::new(own, (0., *length), [a.surface, b.surface], tolerance, ends)
                }
            };
            let fit = samples.curve(MOST_SPANS)?;
            curve_error = Error::estimated(fit.worst);
            complete &= fit.met;
            // A pcurve on a plane is exact from the curve.
            for (i, face) in [a.clone(), b.clone()].into_iter().enumerate() {
                if !matches!(*face.surface.as_geometry(), Surface::Plane(_)) {
                    joint[i] = samples.pcurve(i, &fit);
                }
            }
            checked = fit.along.iter().map(|&(_, u)| u).collect();
            hints = fit
                .along
                .iter()
                .map(|&(s, u)| (u, samples.at(s).uv))
                .collect();
            (fit.curve, *fit.isometry.raw())
        }
    };
    let isometry =
        golf_spaces::Rigid::new(isometry).map_err(crate::geometry::GeometryError::from)?;
    let view = crate::geometry::Placed::borrowing(&curve, isometry);
    let options = FitOptions {
        tolerance: tolerance.max(MIN_PCURVE_TOLERANCE),
        keep_best: true,
        ..FitOptions::default()
    };
    let (mut error, mut met) = (0f64, true);
    let mut pcurve = |face: FaceGeometry<'_>, joint: Option<(Pcurve, f64)>| {
        if let Some((pcurve, worst)) = joint {
            error = error.max(worst);
            return Ok::<_, IntersectError>(pcurve);
        }
        let fitted = crate::geometry::fit_pcurve(
            face.surface.geometry,
            &face.surface.isometry,
            view,
            &options,
        )?;
        let pcurve = fitted.toleranced(options.tolerance).value;
        let gap = gap(&pcurve, face.surface, &curve, isometry.raw(), &checked);
        error = error.max(fitted.error).max(gap);
        met &= fitted.converged;
        Ok(pcurve)
    };
    let [ja, jb] = joint;
    let pcurves = [pcurve(a.clone(), ja)?, pcurve(b.clone(), jb)?];
    // A marched piece the surfaces do not cross along, as in a band where they are tangent and
    // within the tolerance of each other, separates nothing.
    // A piece fitted short of the tolerance is looked at through its marched points instead.
    let touching = matches!(branch, Branch::Points { .. })
        && match complete && met {
            true => !crosses(
                &curve,
                isometry.raw(),
                [a.surface, b.surface],
                &hints,
                tolerance,
            ),
            false => !crosses_through(branch, (s0, s1), [a.surface, b.surface], tolerance),
        };
    Ok(Segment {
        curve,
        isometry,
        pcurves,
        closed,
        error: Error::estimated(error),
        curve_error,
        complete: complete && met,
        touching,
        apart: None,
    })
}

/// How many points along a marched piece [`crosses`] looks either side of.
const CROSS_POINTS: usize = 5;
/// The nearest, in tolerances, [`crosses`] looks either side of a piece.
const CROSS_FIRST: f64 = 100.;
/// The furthest, in tolerances, [`crosses`] looks either side of a piece shorter than that.
const CROSS_FURTHEST: f64 = 1000.;
/// The share of how far [`crosses`] looks across a piece within which a surface's nearest point
/// there counts as the surface ending before that point.
const CROSS_ENDS_SHARE: f64 = 0.5;
/// Factor applied to the tangency-band half-width `sqrt(2 R * tolerance)` so power-of-two doubling
/// steps in [`crosses_at`] reach past the band.
const TANGENCY_BAND_CLEARANCE: f64 = 2.;

fn tangency_band(
    [a, b]: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    p: Point3,
    tangent: Vector3,
    tolerance: f64,
) -> f64 {
    let widest = [a, b]
        .iter()
        .filter_map(|s| match s.as_geometry() {
            Surface::Cylinder(c) => Some(c.radius()),
            Surface::Sphere(s) => Some(s.radius()),
            Surface::Torus(t) => Some(t.major_radius() + t.minor_radius()),
            _ => None,
        })
        .fold(0f64, f64::max);
    let local = [a, b]
        .iter()
        .any(|s| {
            !matches!(
                s.as_geometry(),
                Surface::Plane(_) | Surface::Cylinder(_) | Surface::Sphere(_) | Surface::Torus(_)
            )
        })
        .then(|| march::tangency_radius([a, b], p, tangent, tolerance))
        .flatten();
    TANGENCY_BAND_CLEARANCE * (2. * widest.max(local.unwrap_or(0.)) * tolerance).sqrt()
}

/// Whether surface `a` passes from one side of `b` to the other across the curve, at any of
/// [`CROSS_POINTS`] points along it. A point where that cannot be told counts as crossing.
/// `hints` gives, in increasing `u`, the parameters on each surface of points along the curve,
/// where they are known, from which the surfaces' points near it are found.
fn crosses(
    curve: &Curve,
    isometry: &Isometry<3>,
    [a, b]: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    hints: &[(f64, Option<[UVmm; 2]>)],
    tolerance: f64,
) -> bool {
    let span = curve.span();
    let furthest = span.max(CROSS_FURTHEST * tolerance);
    (1..=CROSS_POINTS).any(|k| {
        let u = span * k as f64 / (CROSS_POINTS + 1) as f64;
        let p = isometry * curve.point(Umm(u));
        // The hint of the point along the curve nearest `u`.
        let i = hints.partition_point(|&(at, _)| at < u);
        let near = [i.checked_sub(1), (i < hints.len()).then_some(i)]
            .into_iter()
            .flatten()
            .min_by(|&x, &y| (hints[x].0 - u).abs().total_cmp(&(hints[y].0 - u).abs()));
        let hint = near.and_then(|i| hints[i].1);
        let Some([_, d]) = curve.derivatives::<2>(Umm(u)) else {
            return true;
        };
        let d = isometry.rotation * d;
        let furthest = furthest.max(tangency_band([a, b], p, d, tolerance));
        crosses_at([a, b], p, d, hint, furthest, tolerance)
    })
}

/// [`crosses`] at [`CROSS_POINTS`] of the points of a marched piece between `s0` and `s1`, each
/// looked at across the chord through it, where its curve may not be near them.
fn crosses_through(
    branch: &Branch,
    (s0, s1): (f64, f64),
    [a, b]: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    tolerance: f64,
) -> bool {
    let Branch::Points {
        points, lengths, ..
    } = branch
    else {
        return true;
    };
    let band = tangency_band(
        [a, b],
        branch.point((s0 + s1) / 2.),
        branch.point(s1) - branch.point(s0),
        tolerance,
    );
    let furthest = (s1 - s0).max(CROSS_FURTHEST * tolerance).max(band);
    let inside = (0..points.len().min(lengths.len()))
        .filter(|&i| s0 < lengths[i] && lengths[i] < s1 && i > 0 && i + 1 < points.len())
        .collect::<Vec<_>>();
    if inside.is_empty() {
        // Only a single chord contained within the tangency band can be tested without interior
        // marched points; a longer untraced jump counts as crossing.
        if s1 - s0 > band {
            return true;
        }
        let d = branch.point(s1) - branch.point(s0);
        return (1..=CROSS_POINTS).any(|k| {
            let s = s0 + (s1 - s0) * k as f64 / (CROSS_POINTS + 1) as f64;
            let p = branch.point(s);
            let on_both = march::nearest(a, &p, None, 0.)
                .zip(march::nearest(b, &p, None, 0.))
                .is_some_and(|((qa, _, _), (qb, _, _))| {
                    (qa - p).length() <= tolerance && (qb - p).length() <= tolerance
                });
            !on_both || crosses_at([a, b], p, d, None, furthest, tolerance)
        });
    }
    (1..=CROSS_POINTS).any(|k| {
        let i = inside[(inside.len() - 1) * k / (CROSS_POINTS + 1)];
        let d = points[i + 1] - points[i - 1];
        crosses_at([a, b], points[i], d, None, furthest, tolerance)
    })
}

/// Whether surface `a` passes from one side of `b` to the other across a curve through `p` along
/// `d`, looked at either side up to `furthest`; `hint` gives the parameters on each surface of a
/// point near `p`. Where that cannot be told, it counts as crossing.
fn crosses_at(
    [a, b]: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    p: Point3,
    d: Vector3,
    hint: Option<[UVmm; 2]>,
    furthest: f64,
    tolerance: f64,
) -> bool {
    let [ha, hb] = match hint {
        Some([ha, hb]) => [Some(ha), Some(hb)],
        None => [None, None],
    };
    let across = march::nearest(a, &p, ha, 0.)
        .and_then(|(_, na, _)| na.cross(d).try_normalize_over(rounding::of(d.length())));
    let Some(w) = across else {
        return true;
    };
    // How far `a` is from `b` at `side` across the curve, along `b`'s normal; `None` where `a`
    // ends nearer the curve than that, so that its nearest point is not across.
    let signed = |side: f64| {
        let (qa, _, _) = march::nearest(a, &(p + w * side), ha, 0.)?;
        if (qa - p).length() < CROSS_ENDS_SHARE * side.abs() {
            return None;
        }
        let (qb, nb, _) = march::nearest(b, &qa, hb, 0.)?;
        Some((qa - qb).dot(nb))
    };
    // Twice as far each time, up to `furthest`, until both sides are further than the tolerance
    // from `b`. Where one side leaves and the other stays within it, or `a` ends there, the
    // surfaces do not cross, as along a line where they are tangent.
    let mut side = CROSS_FIRST * tolerance;
    loop {
        let (x, y) = (signed(side), signed(-side));
        let off = |s: Option<f64>| s.is_some_and(|s| s.abs() > tolerance);
        match (x, y) {
            (Some(x), Some(y)) if off(Some(x)) && off(Some(y)) => return x * y < 0.,
            _ if side < furthest && !(off(x) && y.is_none() || off(y) && x.is_none()) => {
                side *= 2.;
            }
            _ => return off(x) == off(y),
        }
    }
}

/// How many roundings of its coordinates the meeting box is grown by, at least.
const BOX_ROUNDINGS: f64 = 8.;
/// How many times the chords' sag an end may move to a boundary, or their length at a touch.
const ON_BOUNDARY_REACH: f64 = 2.;
/// The share of the tolerance an end put on a boundary may be from the other surface.
const ON_BOUNDARY: f64 = 1e-3;
/// The most secant steps taken to put an end on a boundary.
const ON_BOUNDARY_STEPS: usize = 32;

/// A point within `reach` of `p` on a boundary of either face, on that face's surface and within
/// [`ON_BOUNDARY`] of the tolerance of the other face's surface. At a touch its tangent is in
/// the other surface's tangent plane. `None` where none is found.
fn on_boundary(
    p: Point3,
    a: FaceGeometry<'_>,
    b: FaceGeometry<'_>,
    reach: f64,
    tolerance: f64,
    touching: bool,
) -> Option<Point3> {
    let mut best: Option<(f64, Point3)> = None;
    for (face, other) in [(a.clone(), b.clone()), (b, a)] {
        let coedges = face
            .domain
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .filter(|c| matches!(c.kind, CoedgeKind::Edge { .. }));
        for c in coedges {
            let (from, to) = c.ends();
            let (lo, hi) = (from.0.min(to.0), from.0.max(to.0));
            let raised = Raised {
                surface: &face.surface,
                pcurve: &c.pcurve,
            };
            let near = crate::geometry::meet::nearest(&raised, (lo, hi), p);
            if near.distance > reach {
                continue;
            }
            // At a touch the distance has a double root: its slope locates the touch without
            // accepting a point still far along the boundary from it.
            let f = |t: f64| {
                if touching {
                    let (_, normal, _) = march::nearest(other.surface, &raised.at(t), None, 0.)?;
                    Some(normal.dot(raised.along(t)))
                } else {
                    off_surface(other.surface, raised.at(t))
                }
            };
            // From the nearest point, so that a boundary on the other surface all along is met
            // there.
            let mut t1 = near.u;
            let mut t0 = match near.u + reach <= hi {
                true => near.u + reach,
                false => (near.u - reach).max(lo),
            };
            let (Some(mut f0), Some(mut f1)) = (f(t0), f(t1)) else {
                continue;
            };
            for _ in 0..ON_BOUNDARY_STEPS {
                if f1 == 0. || f1 == f0 || (!touching && f1.abs() <= ON_BOUNDARY * tolerance) {
                    break;
                }
                let t2 = (t1 - f1 * (t1 - t0) / (f1 - f0)).clamp(lo, hi);
                let Some(f2) = f(t2) else {
                    break;
                };
                (t0, f0, t1, f1) = (t1, f1, t2, f2);
            }
            let q = raised.at(t1);
            let moved = (q - p).length();
            if off_surface(other.surface, q).is_some_and(|d| d.abs() <= ON_BOUNDARY * tolerance)
                && moved <= reach
                && best.is_none_or(|(d, _)| moved < d)
            {
                best = Some((moved, q));
            }
        }
    }
    best.map(|(_, q)| q)
}

/// How far `q` is from the placed surface, along its normal at the nearest point.
fn off_surface(surface: crate::geometry::PlacedOwnerRef<'_, Surface>, q: Point3) -> Option<f64> {
    let local = surface.isometry.inverse_transform_point(q);
    let uv = surface.geometry.project(&local, None).ok()?;
    let n =
        crate::intersect::march::unit_normal(surface.geometry, surface.geometry.derivatives(uv))?;
    Some((local - surface.geometry.point(uv)).dot(n))
}

/// The share of the tolerance an ellipse's piece may stray from its chord to be given as the chord.
const FLAT_SHARE: f64 = 0.1;

/// A bound on how far the arc of the ellipse with `radii` from angle `t0` to `t1` strays from its
/// chord; `None` where the arc may turn by more than a radian.
fn flat(radii: (f64, f64), t0: f64, t1: f64) -> Option<f64> {
    let (a, b) = radii;
    let speed = |t: f64| real::hypot(a * real::sin(t), b * real::cos(t));
    // The speeds at the ends, and at the axes the arc passes, `offset` from whole half turns.
    let passes = |offset: f64| ((t0 - offset) / PI).floor() != ((t1 - offset) / PI).floor();
    let speeds = [speed(t0), speed(t1)]
        .into_iter()
        .chain(passes(0.).then_some(b))
        .chain(passes(FRAC_PI_2).then_some(a));
    let (slowest, fastest) =
        speeds.fold((f64::INFINITY, 0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
    // The curvature is at most a b / slowest³ and the length at most (t1 - t0) fastest; an arc
    // of length L whose curvature is at most k is within k L² / 8 of its chord while k L <= 1.
    let curvature = a * b / slowest.powi(3);
    let length = (t1 - t0) * fastest;
    (curvature * length <= 1.).then(|| curvature * length * length / 8.)
}

/// A marched point corrected onto both surfaces, with how far it may be from them and its
/// parameters on each; where it could not be corrected, the branch's own point, with neither.
#[derive(Clone, Copy, Debug)]
struct Sample {
    point: Point3,
    off: Option<f64>,
    uv: Option<[UVmm; 2]>,
}

/// A marched piece's curve, with the samples of its last round at the curve's own parameter, the
/// furthest any was found from it, and whether that is within the tolerance with every sample
/// corrected.
struct CurveFit {
    curve: Curve<Vector3>,
    isometry: golf_spaces::Rigid<Isometry<3>>,
    spans: usize,
    /// Each sample's place along the branch and along the curve.
    along: Vec<(f64, f64)>,
    worst: f64,
    met: bool,
}

/// The spans of the first round of a marched piece's fits, doubled each round after.
const FIRST_SPANS: usize = 4;
/// The share of a marched piece's length either side of a sample over which the branch's
/// direction there is found, along which the sample is corrected onto the surfaces.
const DIRECTION_STEP: f64 = 1e-6;

/// The samples of a marched piece from `range.0` to `range.1`, each corrected onto both surfaces
/// once and kept by its place along the branch.
struct Samples<'a> {
    branch: &'a Branch,
    range: (f64, f64),
    surfaces: [crate::geometry::PlacedOwnerRef<'a, Surface>; 2],
    tolerance: f64,
    /// How far the curve may be from a point of the branch: the tolerance and its chords' sag.
    reach: f64,
    /// By [`place_key`] of their places.
    kept: BTreeMap<u64, Sample>,
}

/// A key of a place along a branch that sorts as the places do.
fn place_key(s: f64) -> u64 {
    let bits = s.to_bits();
    match bits >> 63 {
        0 => bits | 1 << 63,
        _ => !bits,
    }
}

/// The place [`place_key`] gives `key` for.
fn place_of(key: u64) -> f64 {
    match key >> 63 {
        1 => f64::from_bits(key & !(1 << 63)),
        _ => f64::from_bits(!key),
    }
}

impl<'a> Samples<'a> {
    /// The samples, with the piece ending at `ends` where they are given: points on both surfaces,
    /// taken as they are rather than corrected.
    fn new(
        branch: &'a Branch,
        range: (f64, f64),
        surfaces: [crate::geometry::PlacedOwnerRef<'a, Surface>; 2],
        tolerance: f64,
        ends: [Option<Point3>; 2],
    ) -> Self {
        let kept = [range.0, range.1]
            .into_iter()
            .zip(ends)
            .filter_map(|(s, end)| {
                let point = end?;
                let uv = surfaces.map(|surface| {
                    let local = surface.isometry.inverse_transform_point(point);
                    surface.geometry.project(&local, None).ok()
                });
                let uv = match uv {
                    [Some(ua), Some(ub)] => Some([ua, ub]),
                    _ => None,
                };
                Some((
                    place_key(s),
                    Sample {
                        point,
                        off: Some(0.),
                        uv,
                    },
                ))
            })
            .collect();
        Self {
            branch,
            range,
            surfaces,
            tolerance,
            reach: tolerance + longest_chord(branch) * TURN * SAG_SHARE,
            kept,
        }
    }

    fn at(&mut self, s: f64) -> Sample {
        let (s0, s1) = self.range;
        let (branch, [a, b], tolerance) = (self.branch, self.surfaces, self.tolerance);
        let key = place_key(s);
        if let Some(&kept) = self.kept.get(&key) {
            return kept;
        }
        // The feet are refined from those of the nearest sample either side already corrected.
        let corrected = |(at, sample): (&u64, &Sample)| Some((*at, sample.uv?));
        let before = self.kept.range(..key).rev().find_map(corrected);
        let after = self.kept.range(key..).find_map(corrected);
        let gap = |at: u64| (place_of(at) - s).abs();
        let hints = [before, after]
            .into_iter()
            .flatten()
            .min_by(|x, y| gap(x.0).total_cmp(&gap(y.0)))
            .map(|(_, uv)| uv);
        let reach = self.reach;
        *self.kept.entry(key).or_insert_with(|| {
            let p = branch.point(s);
            let step = (s1 - s0) * DIRECTION_STEP;
            let along = branch.point(s + step) - branch.point(s - step);
            // Refined from a sample further along, the feet may settle on another part of the
            // surfaces' meeting, as another turn of a helix; the point is then corrected from `p`
            // alone, and is no sample of the branch where that too is beyond the reach.
            let correct = |hints| {
                crate::intersect::march::corrected_within(
                    a,
                    b,
                    p,
                    Some(along),
                    None,
                    hints,
                    tolerance,
                )
                .ok()
                .filter(|c| (c.point - p).length() <= reach)
            };
            match correct(hints).or_else(|| hints.and_then(|_| correct(None))) {
                Some(c) => Sample {
                    point: c.point,
                    off: Some(c.off),
                    uv: Some(c.uv),
                },
                None => Sample {
                    point: p,
                    off: None,
                    uv: None,
                },
            }
        })
    }

    /// The places along the branch of the `steps + 1` samples of a round, evenly over the range.
    fn places(&self, steps: usize) -> impl Iterator<Item = f64> {
        let (s0, s1) = self.range;
        (0..=steps).map(move |k| match k == steps {
            true => s1,
            false => s0 + (s1 - s0) * k as f64 / steps as f64,
        })
    }

    /// The `steps + 1` samples of a round, evenly along the branch.
    fn round(&mut self, steps: usize) -> Vec<(f64, Sample)> {
        self.places(steps)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|s| (s, self.at(s)))
            .collect()
    }

    /// A cubic through the corrected points, with `POINTS_PER_SPAN` of them a span, its spans
    /// doubled until they and the middles between them are within the tolerance of it or it has
    /// `most_spans`. The spans also stop doubling, the fit missing the tolerance, where a corrected
    /// point may be further than the tolerance from a surface, and where the worst miss is no less
    /// than it was two doublings before. Its parameter is the length along each round's corrected points, which are
    /// on the curve, rather than along the marched chords, which bend at each marched point.
    fn curve(&mut self, most_spans: usize) -> Result<CurveFit, IntersectError> {
        let mut spans = FIRST_SPANS;
        let mut fewer = None;
        // The worst of the round before the last.
        let mut before = None;
        loop {
            let round = self.round(2 * spans * POINTS_PER_SPAN);
            let points = round
                .iter()
                .map(|(s, sample)| (*s, sample.point))
                .collect::<Vec<_>>();
            let Along {
                curve,
                isometry,
                along,
            } = match fit_along(&points, spans) {
                Ok(fitted) => fitted,
                // Where the corrected samples fix no curve of these spans, as where they run back
                // on themselves where the surfaces are tangent, the fit with fewer spans stands;
                // with none, the piece is the branch's own. Either misses the tolerance.
                Err(GeometryError::ControlPointNotFinite { .. } | GeometryError::EmptyDomain) => {
                    return match fewer {
                        Some(fit) => Ok(fit),
                        None => self.uncorrected(spans),
                    };
                }
                Err(e) => return Err(e.into()),
            };
            let worst = along
                .iter()
                .zip(&round)
                .map(|(&(_, u), (_, sample))| {
                    (isometry * curve.point(Umm(u)) - sample.point).length()
                        + sample.off.unwrap_or(0.)
                })
                .fold(0., f64::max);
            let missed = round.iter().any(|(_, sample)| sample.off.is_none());
            let fit = CurveFit {
                curve,
                isometry,
                spans,
                along,
                worst,
                met: worst <= self.tolerance && !missed,
            };
            // A sample further than the tolerance from a surface is in every later round, which
            // takes this round's places and the middles between them, so no fit meets the
            // tolerance: the fit stops there. The fit also stops where its worst miss is no less
            // than the worst of two doublings before, as happens where the surfaces are tangent
            // along the piece. Both stops miss the tolerance.
            let unmeetable = round
                .iter()
                .any(|(_, sample)| sample.off.is_some_and(|off| off > self.tolerance));
            let stalled = before.is_some_and(|b| worst >= b);
            if worst <= self.tolerance || spans >= most_spans || unmeetable || stalled {
                return Ok(fit);
            }
            before = fewer.as_ref().map(|f: &CurveFit| f.worst);
            fewer = Some(fit);
            spans *= 2;
        }
    }

    /// A cubic of `spans` through the branch's own points over the range, not corrected onto the
    /// surfaces, marked as missing the tolerance; its worst is the furthest it was found from
    /// either surface.
    fn uncorrected(&self, spans: usize) -> Result<CurveFit, IntersectError> {
        let points = self
            .places(2 * spans * POINTS_PER_SPAN)
            .map(|s| (s, self.branch.point(s)))
            .collect::<Vec<_>>();
        let Along {
            curve,
            isometry,
            along,
        } = fit_along(&points, spans)?;
        let worst = along
            .iter()
            .zip(&points)
            .map(|(&(_, u), (_, traced))| {
                let p = isometry * curve.point(Umm(u));
                // Where a surface has no point nearest, the traced point stands in for it.
                self.surfaces
                    .iter()
                    .map(|surface| {
                        let foot = march::nearest(*surface, &p, None, 0.).map(|(q, _, _)| q);
                        (foot.unwrap_or(*traced) - p).length()
                    })
                    .fold(0., f64::max)
            })
            .fold(0., f64::max);
        Ok(CurveFit {
            curve,
            isometry,
            spans,
            along,
            worst,
            met: false,
        })
    }

    /// The pcurve on surface `i` through the samples' parameters on it, each run on from the one
    /// before by whole periods, at the parameter `fit` gives them, with its spans doubled until,
    /// raised onto the surface, it is within the tolerance of the curve at each sample of the
    /// curve's last round; with how far it was found from the curve. `None` where a sample has no
    /// parameters, or it misses the tolerance with as many spans as the curve.
    fn pcurve(&mut self, i: usize, fit: &CurveFit) -> Option<(Pcurve, f64)> {
        let surface = self.surfaces[i];
        let periods = surface.geometry.periods();
        let length = fit.along.last().map_or(0., |&(_, u)| u);
        let mut spans = FIRST_SPANS;
        while spans <= fit.spans {
            // This round's samples are every `stride`th of the curve's last round.
            let stride = fit.spans / spans;
            let mut before: Option<UVmm> = None;
            let mut points = Vec::with_capacity(spans * POINTS_PER_SPAN + 1);
            for &(s, u) in fit.along.iter().step_by(2 * stride) {
                let mut uv = self.at(s).uv?[i];
                if let Some(before) = before {
                    uv.0 += uv.period_offset(before, periods);
                }
                before = Some(uv);
                points.push((u, uv.0));
            }
            let (curve, isometry) =
                NurbsCurve::fit_and_standardised(&breaks(spans, length), &points).ok()?;
            let pcurve = Pcurve::new(curve.into(), golf_spaces::Rigid::new(isometry).ok()?);
            // This round's own samples first, as most rounds miss there, then every one.
            let at = |stride: usize| {
                fit.along
                    .iter()
                    .step_by(stride)
                    .map(|&(_, u)| u)
                    .collect::<Vec<_>>()
            };
            let near = |at: &[f64]| gap(&pcurve, surface, &fit.curve, fit.isometry.raw(), at);
            if near(&at(stride)) <= self.tolerance {
                let worst = near(&at(1));
                if worst <= self.tolerance {
                    return Some((pcurve, worst));
                }
            }
            spans *= 2;
        }
        None
    }
}

/// The furthest `pcurve`, raised onto `surface`, is from `curve` placed by `isometry`, at each of
/// `at`, parameters they share.
pub(in crate::intersect) fn gap(
    pcurve: &Pcurve,
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    curve: &Curve<Vector3>,
    isometry: &Isometry<3>,
    at: &[f64],
) -> f64 {
    at.iter()
        .map(|&u| {
            let uv = pcurve.point(Umm(u));
            let raised = surface.isometry * surface.geometry.point(uv);
            (raised - isometry * curve.point(Umm(u))).length()
        })
        .fold(0., f64::max)
}

/// A cubic through points at their length along them.
struct Along {
    curve: Curve<Vector3>,
    isometry: golf_spaces::Rigid<Isometry<3>>,
    /// Each point's place along the branch and along the curve.
    along: Vec<(f64, f64)>,
}

/// A cubic of `spans` through every second of `points`, places along the branch with their
/// points, each at its length along them.
fn fit_along(points: &[(f64, Point3)], spans: usize) -> Result<Along, GeometryError> {
    let along = points
        .iter()
        .scan((0., None::<Point3>), |(length, before), &(s, point)| {
            *length += before.map_or(0., |b| (point - b).length());
            *before = Some(point);
            Some((s, *length))
        })
        .collect::<Vec<_>>();
    let length = along.last().map_or(0., |&(_, u)| u);
    let fitted = along
        .iter()
        .zip(points)
        .step_by(2)
        .map(|(&(_, u), &(_, point))| (u, point))
        .collect::<Vec<_>>();
    let (curve, isometry) = NurbsCurve::fit_and_standardised(&breaks(spans, length), &fitted)?;
    Ok(Along {
        curve: curve.into(),
        isometry: golf_spaces::Rigid::new(isometry)?,
        along,
    })
}

/// A cubic curve fitted through a traced [`Branch::Points`] on two surfaces, with pcurves fitted
/// through its corrected samples where each surface is non-planar.
#[derive(Clone, Debug)]
pub struct FittedBranch {
    /// The fitted cubic NURBS curve in standard position, from `u = 0` to its span.
    pub curve: Curve<Vector3>,
    /// Where the curve is placed.
    pub isometry: golf_spaces::Rigid<Isometry<3>>,
    /// Fitted pcurves on the first and second surfaces, sharing `curve`'s parameter, with each
    /// pcurve's worst measured distance from the curve in millimetres.
    pub pcurves: [Option<(Pcurve, f64)>; 2],
    /// The furthest the curve was found from points corrected onto both surfaces, in millimetres.
    pub worst: f64,
    /// Whether every sample was corrected onto both surfaces and `worst` is within the tolerance.
    pub met: bool,
}

/// Fits a cubic curve to `range` of a traced [`Branch::Points`] where `surfaces` meet, correcting
/// samples onto both surfaces within `tolerance` millimetres.
///
/// Any point given in `ends` replaces the corresponding end of `range` without correction.
///
/// # Errors
///
/// [`IntersectError::Tolerance`] when `tolerance` is not finite and above zero.
/// [`IntersectError::Geometry`] when `range` does not increase or the curve cannot be fitted or
/// placed.
pub fn fit_branch_points<'a, 'b>(
    branch: &Branch,
    range: (f64, f64),
    a: impl Into<crate::geometry::PlacedOwnerRef<'a, Surface>>,
    b: impl Into<crate::geometry::PlacedOwnerRef<'b, Surface>>,
    ends: [Option<Point3>; 2],
    tolerance: f64,
) -> Result<FittedBranch, IntersectError> {
    Tolerance::given(tolerance)?;
    let (s0, s1) = range;
    if !(s0.is_finite() && s1.is_finite() && s0 < s1) {
        return Err(GeometryError::EmptyDomain.into());
    }
    let surfaces = [a.into(), b.into()];
    let reach = tolerance + longest_chord(branch) * TURN * SAG_SHARE;
    let own = trim_points_branch(branch, (s0, s1), ends, reach);
    let mut samples = match &own {
        None => Samples::new(branch, (s0, s1), surfaces, tolerance, [None; 2]),
        Some((own, length)) => Samples::new(own, (0., *length), surfaces, tolerance, ends),
    };
    let fit = samples.curve(MOST_SPANS)?;
    let mut pcurves = [None, None];
    for (i, surface) in surfaces.into_iter().enumerate() {
        if !matches!(*surface.as_geometry(), Surface::Plane(_)) {
            pcurves[i] = samples.pcurve(i, &fit);
        }
    }
    Ok(FittedBranch {
        curve: fit.curve,
        isometry: fit.isometry,
        pcurves,
        worst: fit.worst,
        met: fit.met,
    })
}

/// Trims a `Branch::Points` to `range` with exact `ends`, dropping marched points that an end
/// moved past within `reach`. Returns `None` when `ends` are both `None`.
fn trim_points_branch(
    branch: &Branch,
    (s0, s1): (f64, f64),
    ends: [Option<Point3>; 2],
    reach: f64,
) -> Option<(Branch, f64)> {
    if ends == [None, None] {
        return None;
    }
    let Branch::Points {
        points,
        lengths,
        stopped,
        ..
    } = branch
    else {
        return None;
    };
    if !(s0.is_finite() && s1.is_finite() && s0 < s1) {
        return None;
    }
    let longest = longest_chord(branch);
    let [first, last] =
        [(s0, ends[0]), (s1, ends[1])].map(|(s, end)| end.unwrap_or_else(|| branch.point(s)));
    let laps = match branch.period() {
        Some(period) if period > 0. => {
            let first_lap = (s0 / period).floor() as i64;
            let last_lap = (s1 / period).floor() as i64;
            (first_lap..=last_lap).map(|k| k as f64 * period).collect()
        }
        Some(_) => return None,
        None => vec![0.],
    };
    let step = longest.min(s1 - s0);
    let ahead = [
        (first, branch.point(s0 + step) - branch.point(s0)),
        (last, branch.point(s1 - step) - branch.point(s1)),
    ];
    let passed = move |p: &Point3| {
        ahead
            .iter()
            .any(|(end, d)| (p - end).length() <= reach && (p - end).dot(*d) <= 0.)
    };
    let between = laps.into_iter().flat_map(|lap| {
        points
            .iter()
            .zip(lengths)
            .filter(move |&(_, &l)| s0 < l + lap && l + lap < s1)
            .map(|(p, _)| *p)
            .filter(move |p| !passed(p))
    });
    let through = core::iter::once(first)
        .chain(between)
        .chain([last])
        .collect::<Vec<_>>();
    let length = through
        .windows(2)
        .map(|w| (w[1] - w[0]).length())
        .sum::<f64>();
    Some((Branch::points(through, false, stopped.clone()), length))
}

/// `spans` equal spans from 0 to `length`.
fn breaks(spans: usize, length: f64) -> Vec<f64> {
    (0..=spans)
        .map(|k| match k == spans {
            true => length,
            false => length * k as f64 / spans as f64,
        })
        .collect()
}

#[cfg(test)]
pub(in crate::intersect) mod tests {
    use core::f64::consts::TAU;

    use golf_spaces::Isometry3;

    use super::*;
    use crate::geometry::CoedgeKind;
    use crate::geometry::Cylinder;
    use crate::geometry::Domain;
    use crate::geometry::DomainCoedge;
    use crate::geometry::DomainCovertex;
    use crate::geometry::DomainLoop;
    use crate::geometry::EdgeId;
    use crate::geometry::LoopKind;
    use crate::geometry::Placed;
    use crate::geometry::Plane;
    use crate::geometry::Sphere;
    use crate::intersect::Stop;

    #[test]
    fn a_two_point_spline_revolution_contact_is_not_a_crossing() {
        const TOLERANCE: f64 = 1e-7;
        const SEPARATION: f64 = 6e-8;
        const LENGTH: f64 = 5e-4;
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("clamped quadratic knots");
        let profile = crate::nurbs::Spline::new(
            knots,
            vec![
                Point2::new(5. - 1. / 24., -1.),
                Point2::new(5. + 1. / 24., -0.5),
                Point2::new(5. - 1. / 24., 0.),
            ],
            None,
        )
        .expect("quadratic profile with an interior maximum");
        let (curve, placement) = NurbsCurve::standardised(profile).expect("nonzero profile");
        let revolution = crate::geometry::Revolution::new(Curve::Nurbs(curve), placement)
            .expect("profile stays off the axis");
        let round = Placed::new(
            Surface::Revolution(Box::new(revolution)),
            golf_spaces::Rigid::IDENTITY,
        );
        for (offset, crossing) in [(SEPARATION, false), (-1e-5, true)] {
            let plane = Placed::new(
                Surface::Plane(Plane),
                golf_spaces::Rigid::new(
                    crate::geometry::isometry_from_axes(
                        Point3::new(5. + offset, 0., -0.5),
                        Vector3::X,
                        Vector3::Y,
                    )
                    .expect("orthogonal axes"),
                )
                .expect("finite placement"),
            );
            let points = if crossing {
                [-LENGTH / 2., LENGTH / 2.]
                    .map(|z| {
                        let r = 5. - z * z / 6.;
                        let x = 5. + offset;
                        Point3::new(x, ((r - x) * (r + x)).sqrt(), -0.5 + z)
                    })
                    .to_vec()
            } else {
                vec![Point3::new(5., 0., -0.5), Point3::new(5., LENGTH, -0.5)]
            };
            let branch = Branch::points(points, false, vec![Stop::Corrector]);
            for surfaces in [
                [round.borrowed(), plane.borrowed()],
                [plane.borrowed(), round.borrowed()],
            ] {
                assert_eq!(
                    crosses_through(&branch, (0., LENGTH), surfaces, TOLERANCE),
                    crossing
                );
            }
        }
    }

    #[test]
    fn a_known_stretch_of_a_circle_holds_points_across_its_start() {
        // The unit circle about the origin in z = 0, its parameter the angle from +x: a stretch
        // round from 3/4 of a turn to 5/4, across the circle's start at +x, and one from its start.
        let (circle, isometry) =
            Circle::from_centre(&Point3::ZERO, &Point3::new(1., 0., 0.), &Vector3::Y, TAU)
                .expect("a circle of radius 1");
        let curve = SpaceCurve::free(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        );
        let at = |turn: f64| {
            let angle = TAU * turn;
            Point3::new(real::cos(angle), real::sin(angle), 0.)
        };
        let known = |range: (f64, f64)| Known {
            curve: curve.borrowed(),
            range,
            bounds: None,
            reach: 1e-9,
        };
        let across = known((0.75 * TAU, 1.25 * TAU));
        for turn in [0.8, 0., 0.2] {
            assert!(across.holds(&at(turn)), "{turn}");
        }
        for turn in [0.3, 0.5, 0.7] {
            assert!(!across.holds(&at(turn)), "{turn}");
        }
        // A point just short of a whole turn is off a stretch from the start: it is measured from
        // the stretch's start, the end nearer it round the circle.
        let first = known((0., 0.25 * TAU));
        assert!(first.holds(&at(0.)) && first.holds(&at(0.25)));
        assert!(!first.holds(&at(0.9)) && !first.holds(&at(0.5)));
    }

    #[test]
    fn the_meeting_box_of_faces_of_any_size_is_their_overlap_grown_by_the_tolerance_or_rounding() {
        /// The tolerance faces are met within here.
        const TOLERANCE: f64 = 1e-7;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = Domain::default();
        for size in [1., 1e9] {
            let face = |lo: f64, hi: f64| FaceGeometry {
                trim_precision: None,
                surface: plane.borrowed(),
                domain: (&domain).into(),
                bounds: Some(Aabb {
                    min: Point3::new(lo, lo, 0.),
                    max: Point3::new(hi, hi, 0.),
                }),
                leaves: None,
                parts: None,
            };
            let bounds = meeting_box(face(0., size), face(size / 2., 2. * size), TOLERANCE)
                .expect("the boxes overlap");
            let pad = TOLERANCE.max(BOX_ROUNDINGS * f64::EPSILON * size);
            let expected = Aabb {
                min: Point3::new(size / 2., size / 2., 0.) - Vector3::splat(pad),
                max: Point3::new(size, size, 0.) + Vector3::splat(pad),
            };
            assert_eq!(bounds, expected, "faces {size} across");
            assert!(meeting_box(face(0., size), face(size, 2. * size), TOLERANCE).is_none());
        }
    }

    /// A loop of `kind` through `corners`, one line pcurve a side, its edges numbered from `first`.
    fn polygon(corners: &[(f64, f64)], kind: LoopKind, first: u64) -> DomainLoop {
        let corners = corners
            .iter()
            .map(|&(x, y)| Point2::new(x, y))
            .collect::<Vec<_>>();
        let n = corners.len();
        let coedges = (0..n)
            .map(|i| {
                let (line, isometry) =
                    Line::between(&corners[i], &corners[(i + 1) % n]).expect("the corners differ");
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(first + i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve: Pcurve::new(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                    ),
                    start: DomainCovertex {
                        uv: corners[i],
                        vertex: None,
                    },
                }
            })
            .collect();
        DomainLoop { kind, coedges }
    }

    /// The corners of the unit square, anticlockwise.
    const UNIT: [(f64, f64); 4] = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];

    /// The rectangle of parameters from `lo` to `hi`, one line pcurve a side.
    pub(in crate::intersect) fn rectangle(lo: Point2, hi: Point2) -> Domain {
        let corners = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)];
        Domain::new(vec![polygon(&corners, LoopKind::Outer, 0)])
    }

    /// The unit square, one line pcurve a side.
    fn square() -> Domain {
        Domain::new(vec![polygon(&UNIT, LoopKind::Outer, 0)])
    }

    #[test]
    fn boundary_curves_clip_an_oblique_intersection_with_offset_edge_points() {
        const TOLERANCE: f64 = 0.01;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let tilted = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(
                isometry_from_axes(
                    Point3::new(0., 0.5, 0.),
                    Vector3::new(0., -1., 1.),
                    Vector3::X,
                )
                .expect("independent axes"),
            )
            .expect("finite fixture placement"),
        );
        let domain = square();
        let wide = Domain::new(vec![polygon(
            &[(-1., -1.), (2., -1.), (2., 1.), (-1., 1.)],
            LoopKind::Outer,
            4,
        )]);
        let face = |surface, domain| FaceGeometry {
            trim_precision: None,
            surface,
            domain,
            bounds: None,
            leaves: None,
            parts: None,
        };
        for points in [
            vec![Point3::new(0., 0.51, 0.01), Point3::new(1., 0.51, 0.01)],
            vec![Point3::new(0., 0.5, 0.)],
            vec![],
        ] {
            let meeting = face_face_given(
                face(plane.borrowed(), (&domain).into()),
                face(tilted.borrowed(), (&wide).into()),
                || points,
                &[],
                TOLERANCE,
                TOLERANCE,
            )
            .expect("the planes intersect");
            let Meeting::Segments(segments) = meeting else {
                panic!("the planes are not coincident");
            };
            assert_eq!(segments.len(), 1);
            assert!(segments[0].complete);
            assert!(!segments[0].closed);
            let mut ends = segments[0].ends();
            ends.sort_by(|a, b| a.x.total_cmp(&b.x));
            for (actual, expected) in ends
                .into_iter()
                .zip([Point3::new(0., 0.5, 0.), Point3::new(1., 0.5, 0.)])
            {
                assert!(actual.distance(expected) <= rounding::of(1.), "{actual:?}");
            }
        }
    }

    /// The unit square with a hole of the rectangle from `lo` to `hi`.
    fn holed(lo: (f64, f64), hi: (f64, f64)) -> Domain {
        let hole = [lo, (lo.0, hi.1), hi, (hi.0, lo.1)];
        Domain::new(vec![
            polygon(&UNIT, LoopKind::Outer, 0),
            polygon(&hole, LoopKind::Inner, 4),
        ])
    }

    /// How far a cut may be from where the branch crosses a side: rounding.
    const CUT_ROUNDING: f64 = 1e-12;

    #[test]
    fn faces_tangent_only_along_their_boundaries_are_not_one_surface() {
        const TOLERANCE: f64 = 1e-7;
        let plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::X,
                golf_spaces::Rotation3::from_rotation_y(-FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let cylinder = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive")),
            golf_spaces::Rigid::IDENTITY,
        );
        let plane_domain = Domain::new(vec![polygon(
            &[(0., -1.), (1., -1.), (1., 0.), (0., 0.)],
            LoopKind::Outer,
            0,
        )]);
        let cylinder_domain = square();
        let face = |surface, domain| FaceGeometry {
            trim_precision: None,
            surface,
            domain: crate::geometry::DomainRef::Borrowed(domain),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let (a, b) = (
            face(plane.borrowed(), &plane_domain),
            face(cylinder.borrowed(), &cylinder_domain),
        );
        assert!(!same_faces(a.clone(), b.clone(), TOLERANCE));
        assert!(!same_faces(b, a, TOLERANCE));
    }

    #[test]
    fn a_boundary_touch_is_refined_to_the_tangency() {
        const TOLERANCE: f64 = 1e-7;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let cylinder = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::translation(0.5, 1., 0.)).expect("finite placement"),
        );
        let domain = square();
        let empty = Domain::default();
        let face = |surface, domain| FaceGeometry {
            trim_precision: None,
            surface,
            domain: crate::geometry::DomainRef::Borrowed(domain),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let found = on_boundary(
            Point3::new(0.49, 0., 0.),
            face(plane.borrowed(), &domain),
            face(cylinder.borrowed(), &empty),
            0.1,
            TOLERANCE,
            true,
        )
        .expect("the cylinder touches the square's bottom side");
        assert!(
            found.distance(Point3::new(0.5, 0., 0.)) <= CUT_ROUNDING,
            "{found:?}"
        );
    }

    #[test]
    fn a_marched_line_across_a_hole_narrower_than_its_chord_is_cut_at_both_sides_of_it() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = holed((0.3, 0.3), (0.7, 0.7));
        let face = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        // One chord from x = 0.1, inside the face, to 1.5, outside it, longer than the hole and
        // the side beyond it together: its parameter is x - 0.1.
        let branch = Branch::points(
            vec![Point3::new(0.1, 0.5, 0.), Point3::new(1.5, 0.5, 0.)],
            false,
            Vec::new(),
        );
        let Kept::Pieces(pieces) = kept(&branch, (0., 1.4), &[face], 1e-7, None, &[], &[]) else {
            panic!("an open branch is kept in pieces");
        };
        let expected = [(0., 0.2), (0.6, 0.9)];
        assert_eq!(pieces.len(), expected.len(), "{pieces:?}");
        for ((s0, s1), (e0, e1)) in pieces.iter().zip(expected) {
            assert!(
                (s0 - e0).abs() <= CUT_ROUNDING && (s1 - e1).abs() <= CUT_ROUNDING,
                "{pieces:?}"
            );
        }
    }

    #[test]
    fn a_circle_starting_on_a_hole_s_side_is_cut_there_too() {
        const RADIUS: f64 = 0.25;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = holed((0.2, 0.5), (0.8, 0.8));
        let face = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        // About (0.5, 0.5), starting at (0.75, 0.5) on the hole's lower side: its upper half is in
        // the hole.
        let branch = Branch::Circle {
            centre: Point3::new(0.5, 0.5, 0.),
            normal: Vector3::Z,
            radius: RADIUS,
        };
        let Kept::Pieces(pieces) = kept(&branch, (0., TAU * RADIUS), &[face], 1e-7, None, &[], &[])
        else {
            panic!("the circle is cut");
        };
        let [(s0, s1)] = pieces[..] else {
            panic!("one piece is kept: {pieces:?}");
        };
        assert!((s1 - s0 - PI * RADIUS).abs() <= CUT_ROUNDING, "{pieces:?}");
        assert!(branch.point((s0 + s1) / 2.).y < 0.5, "{pieces:?}");
    }

    #[test]
    fn a_marched_piece_cut_at_both_faces_boundaries_is_complete_wherever_its_tracing_stopped() {
        // The unit square in z = 0, and one in y = 0.5 standing across it: they meet along
        // y = 0.5, z = 0 from x = 0 to 1.
        let flat = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let standing = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0., 0.5, -0.5),
                golf_spaces::Rotation3::from_rotation_x(core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let domain = square();
        let face = |surface| FaceGeometry {
            trim_precision: None,
            surface,
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let (a, b) = (face(flat.borrowed()), face(standing.borrowed()));
        let along = |from: f64, to: f64| {
            let points = (0..=10)
                .map(|k| Point3::new(from + (to - from) * k as f64 / 10., 0.5, 0.))
                .collect();
            Branch::points(points, false, vec![Stop::Corrector; 2])
        };
        let bounds = Aabb {
            min: Vector3::new(-1., -1., -1.),
            max: Vector3::new(2., 2., 2.),
        };
        // Stopped past the faces' sides: the piece between them is all there is.
        let found = clipped(
            a.clone(),
            b.clone(),
            &[along(-0.5, 1.5)],
            &bounds,
            1e-7,
            None,
            &[],
        )
        .expect("it is resolved");
        let [piece] = &found[..] else {
            panic!("one piece is kept: {}", found.len());
        };
        assert!(piece.complete);
        // Stopped inside both faces: more of the curve may be on them.
        let found =
            clipped(a, b, &[along(0.2, 0.8)], &bounds, 1e-7, None, &[]).expect("it is resolved");
        let [piece] = &found[..] else {
            panic!("one piece is kept: {}", found.len());
        };
        assert!(!piece.complete);
    }

    #[test]
    fn shallow_clipping_refines_the_trim_not_its_allowance() {
        const ALLOWANCE: f64 = 0.001;
        const SLOPE: f64 = 0.02;
        for (scale, shift) in [(1., 0.), (10., 1e6)] {
            let placement = golf_spaces::Rigid::new(Isometry3::translation(shift, shift, shift))
                .expect("finite translation");
            let plane = Placed::new(Surface::Plane(Plane), placement);
            let corners = [Point2::ZERO, Point2::X, Point2::ONE, Point2::Y].map(|p| p * scale);
            let domain = Domain::new(vec![DomainLoop {
                kind: LoopKind::Outer,
                coedges: (0..4)
                    .map(|i| {
                        let (line, at) =
                            Line::between(&corners[i], &corners[(i + 1) % 4]).expect("square side");
                        DomainCoedge {
                            kind: CoedgeKind::Edge {
                                edge: EdgeId(i as u64),
                                reversed: false,
                                range: None,
                            },
                            pcurve: Pcurve::new(
                                Curve::Line(line),
                                golf_spaces::Rigid::new(at).expect("rigid side"),
                            ),
                            start: DomainCovertex {
                                uv: corners[i],
                                vertex: None,
                            },
                        }
                    })
                    .collect(),
            }]);
            // Cross the bottom at x=0.5*scale, then the right side at x=scale.
            let face = FaceGeometry {
                trim_precision: Some(std::sync::Arc::new(crate::geometry::TrimPrecision {
                    coedges: domain
                        .loops()
                        .iter()
                        .map(|l| vec![ALLOWANCE * scale; l.coedges.len()])
                        .collect(),
                })),
                surface: plane.borrowed(),
                domain: (&domain).into(),
                bounds: None,
                leaves: None,
                parts: None,
            };
            let at = |x| placement * Point3::new(x, SLOPE * (x - 0.5 * scale), 0.);
            let branch = Branch::points(
                (0..=14)
                    .map(|i| at((-0.2 + i as f64 * 0.1) * scale))
                    .collect(),
                false,
                vec![Stop::Corrector; 2],
            );
            let bounds = Aabb {
                min: placement * Point3::splat(-2. * scale),
                max: placement * Point3::splat(2. * scale),
            };
            let standing = Placed::new(
                Surface::Plane(Plane),
                golf_spaces::Rigid::new(
                    isometry_from_axes(
                        at(0.25 * scale) - Vector3::Z * (0.5 * scale),
                        Vector3::new(SLOPE, -1., 0.),
                        Vector3::new(1., SLOPE, 0.),
                    )
                    .expect("orthogonal plane axes"),
                )
                .expect("rigid plane"),
            );
            let other = FaceGeometry {
                surface: standing.borrowed(),
                ..face.clone()
            };
            let found = clipped(
                face,
                other,
                &[branch],
                &bounds,
                ALLOWANCE * scale,
                None,
                &[],
            )
            .expect("the straight section clips");
            assert_eq!(found.len(), 1);
            assert!(found[0].complete);
            let rounding = golf_spaces::rounding::of(shift.abs().max(scale));
            for (actual, expected) in found[0]
                .ends()
                .into_iter()
                .zip([at(0.5 * scale), at(scale)])
            {
                assert!(
                    actual.distance(expected) <= rounding,
                    "{actual:?} != {expected:?}"
                );
            }
        }
    }

    #[test]
    fn a_piece_stopped_short_along_a_complete_one_is_left_out() {
        // As above: the piece stopped inside both faces lies along the one cut at their sides.
        let flat = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let standing = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0., 0.5, -0.5),
                golf_spaces::Rotation3::from_rotation_x(core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let domain = square();
        let face = |surface| FaceGeometry {
            trim_precision: None,
            surface,
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let along = |from: f64, to: f64| {
            let points = (0..=10)
                .map(|k| Point3::new(from + (to - from) * k as f64 / 10., 0.5, 0.))
                .collect();
            Branch::points(points, false, vec![Stop::Corrector; 2])
        };
        let bounds = Aabb {
            min: Vector3::new(-1., -1., -1.),
            max: Vector3::new(2., 2., 2.),
        };
        let found = clipped(
            face(flat.borrowed()),
            face(standing.borrowed()),
            &[along(0.2, 0.8), along(-0.5, 1.5)],
            &bounds,
            1e-7,
            None,
            &[],
        )
        .expect("it is resolved");
        assert_eq!(
            found.iter().map(|s| s.complete).collect::<Vec<_>>(),
            [false, true]
        );
        let kept = without_repeats(found, &bounds, 1e-7);
        assert_eq!(kept.iter().map(|s| s.complete).collect::<Vec<_>>(), [true]);
    }

    #[test]
    fn a_marched_piece_stopped_just_short_of_both_sides_is_complete_once_its_ends_are_put_on_them()
    {
        // As where a NURBS surface ends at the face's edge: the march stops just before it, within
        // the reach its ends are moved onto the boundary from.
        let flat = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let standing = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0., 0.5, -0.5),
                golf_spaces::Rotation3::from_rotation_x(core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let domain = square();
        let face = |surface| FaceGeometry {
            trim_precision: None,
            surface,
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let (a, b) = (face(flat.borrowed()), face(standing.borrowed()));
        let points = (0..=10)
            .map(|k| Point3::new(0.001 + 0.998 * k as f64 / 10., 0.5, 0.))
            .collect();
        let branch = Branch::points(points, false, vec![Stop::Corrector; 2]);
        let Branch::Points { lengths, .. } = &branch else {
            panic!("a branch of points");
        };
        let length = lengths.last().copied().expect("the branch has points");
        let piece = segment(&branch, (0., length), Ends::Open, a, b, 1e-7).expect("a piece");
        assert!(piece.complete);
        let [p, q] = piece.ends();
        assert!(
            p.x.abs() <= CUT_ROUNDING && (q.x - 1.).abs() <= CUT_ROUNDING,
            "{p:?} {q:?}"
        );
    }

    #[test]
    fn a_line_where_a_cylinder_rests_on_a_plane_touches_and_one_where_two_planes_meet_crosses() {
        let flat = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        // Radius 2 along x, resting on z = 0 along the x axis.
        let resting = Placed::new(
            Surface::Cylinder(crate::geometry::Cylinder::new(2.).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0., 0., 2.),
                golf_spaces::Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        for (tilt, crossing) in [(0.5e-12, true), (2e-12, false)] {
            assert_eq!(
                crosses_at(
                    [flat.borrowed(), resting.borrowed()],
                    Point3::ZERO,
                    Vector3::new(tilt, 0., 1.),
                    None,
                    1.,
                    1e-7
                ),
                crossing,
            );
        }
        let standing = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(core::f64::consts::FRAC_PI_2),
            ))
            .expect("finite placement"),
        );
        let (line, isometry) =
            Line::between(&Point3::ZERO, &Point3::new(1., 0., 0.)).expect("the ends are apart");
        // Turned 0.3 degrees about the x axis: at a hundred tolerances either side it is not yet a
        // tolerance away, so the sides are looked at further out.
        let shallow = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(0.3f64.to_radians()),
            ))
            .expect("finite placement"),
        );
        let line = Curve::Line(line);
        assert!(!crosses(
            &line,
            &isometry,
            [(&flat).into(), (&resting).into()],
            &[],
            1e-7
        ));
        assert!(crosses(
            &line,
            &isometry,
            [(&flat).into(), (&standing).into()],
            &[],
            1e-7
        ));
        assert!(crosses(
            &line,
            &isometry,
            [(&flat).into(), (&shallow).into()],
            &[],
            1e-7
        ));
    }

    #[test]
    fn a_circle_touching_every_side_of_a_square_is_kept_closed() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = square();
        let face = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let branch = Branch::Circle {
            centre: Point3::new(0.5, 0.5, 0.),
            normal: Vector3::Z,
            radius: 0.5,
        };
        let found = clipped(
            face.clone(),
            face.clone(),
            &[branch],
            &face.bounds(),
            1e-7,
            None,
            &[],
        )
        .expect("it is resolved");
        assert_eq!(found.len(), 1);
        assert!(found[0].closed);
    }

    #[test]
    fn smaller_intersection_tolerances_preserve_the_pcurve_fitting_floor() {
        const FLOOR: f64 = 1e-8;
        let sphere = Placed::new(
            Surface::Sphere(Sphere::new(10.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        let normal = Vector3::new(real::sin(1_f64), 0., real::cos(1_f64));
        let plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(
                isometry_from_axes(8. * normal, normal, Vector3::Y).expect("independent axes"),
            )
            .expect("finite fixture placement"),
        );
        let domain = Domain::new(vec![]);
        let a = FaceGeometry {
            trim_precision: None,
            surface: sphere.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let b = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let branch = Branch::Circle {
            centre: 8. * normal,
            normal,
            radius: 6.,
        };
        let reference = segment(
            &branch,
            (0., 12. * PI),
            Ends::Closed,
            a.clone(),
            b.clone(),
            FLOOR,
        )
        .expect("the circle lies on both surfaces");
        let tighter = segment(&branch, (0., 12. * PI), Ends::Closed, a, b, 1e-12)
            .expect("the fitting floor still applies");
        assert!(matches!(reference.pcurves[0].curve(), Curve::Nurbs(_)));
        assert_eq!(tighter.pcurves, reference.pcurves);
        assert_eq!(tighter.error, reference.error);
    }

    #[test]
    fn edge_meetings_handles_shifted_reversed_domain_coedge() {
        let plane_a = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let plane_b = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(0.5, 0., 0.),
                golf_spaces::Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point2::new(x, y));
        let coedges = (0..4)
            .map(|i| {
                // Reverse coedge 0 and give it a nonzero parameter origin.
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let reversed = i == 0;
                let (p0, p1) = if reversed { (b, a) } else { (a, b) };
                let (line, isometry) = Line::between(&p0, &p1).expect("apart");
                let pcurve = Pcurve::at_origin(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("rigid"),
                    7.5 + i as f64,
                )
                .expect("valid shifted pcurve");
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(i as u64),
                        reversed,
                        range: None,
                    },
                    pcurve,
                    start: DomainCovertex {
                        uv: a,
                        vertex: None,
                    },
                }
            })
            .collect();
        let domain_a = Domain::new(vec![DomainLoop {
            kind: LoopKind::Outer,
            coedges,
        }]);
        let domain_b = square();
        let fa = FaceGeometry {
            trim_precision: None,
            surface: plane_a.borrowed(),
            domain: (&domain_a).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: plane_b.borrowed(),
            domain: (&domain_b).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        const TOLERANCE: f64 = 1e-6;
        let pts = edge_meetings(fa, fb, TOLERANCE).expect("shifted coedges intersect cleanly");
        assert!(
            pts.iter()
                .any(|p| p.distance(Point3::new(0.5, 0., 0.)) <= TOLERANCE),
            "{pts:?}"
        );
    }

    #[test]
    fn a_line_whose_range_ends_just_past_a_side_is_kept_only_to_the_side() {
        const TOLERANCE: f64 = 1e-5;
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = square();
        let face = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let branch = Branch::Line {
            origin: Point3::new(0., 0.5, 0.),
            direction: Vector3::X,
        };
        // The box ends past the side at x = 1 by more than the tolerance, but less than twice it,
        // so the piece beyond the side has its middle within the tolerance of the face.
        let bounds = golf_bvh::Aabb {
            min: Point3::new(0.5, 0., -1.),
            max: Point3::new(1. + 1.5 * TOLERANCE, 1., 1.),
        };
        let found = clipped(face.clone(), face, &[branch], &bounds, TOLERANCE, None, &[])
            .expect("a line is resolved");
        assert_eq!(found.len(), 1);
        let [_, end] = found[0].ends();
        assert!((end.x - 1.).abs() <= 1e-12, "{end:?}");
    }

    #[test]
    fn a_branch_that_stopped_and_gave_no_piece_is_unresolved() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let domain = square();
        let face = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        // Traced from its seed, inside both faces, and stopped there both ways.
        let branch = Branch::points(
            vec![Point3::new(0.5, 0.5, 0.)],
            false,
            vec![Stop::Corrector, Stop::Corrector],
        );
        let found = clipped(
            face.clone(),
            face.clone(),
            &[branch],
            &face.bounds(),
            1e-7,
            None,
            &[],
        );
        assert!(
            matches!(found, Err(IntersectError::Unresolved(_))),
            "{found:?}"
        );
    }

    /// A line from distance 4 to 6 from the z axis, at height 0, turned `turns` turns from +x,
    /// rising 1 each turn: the flank of a square thread.
    pub(in crate::intersect) fn flank(turns: f64) -> Placed<Surface> {
        let (line, placed) = crate::geometry::Line::between(
            &golf_spaces::Point2::new(4., 0.),
            &golf_spaces::Point2::new(6., 0.),
        )
        .expect("the points differ");
        let profile = Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(placed).expect("a rigid placement"),
        );
        let helicoid = crate::geometry::Helicoid::new(profile, 1. / TAU, 0., [0., turns * TAU])
            .expect("the flank is off the axis");
        Placed::new(
            Surface::Helicoid(Box::new(helicoid)),
            golf_spaces::Rigid::IDENTITY,
        )
    }

    #[test]
    fn a_piece_round_many_turns_of_a_helicoid_fits_on_the_turn_it_was_traced_on() {
        // The helix where a cylinder of radius 5 meets twenty turns of a flank, traced in steps of
        // a hundredth of a radian. The first round's samples are 5/8 of a turn apart, nearer
        // the flank's next turn round from the sample before than its own.
        let turns = 20.;
        let cylinder = Placed::new(
            Surface::Cylinder(Cylinder::new(5.).expect("the radius is positive")),
            golf_spaces::Rigid::IDENTITY,
        );
        let flank = flank(turns);
        let steps = (turns * TAU * 100.) as usize;
        let points = (0..=steps)
            .map(|k| {
                let angle = turns * TAU * k as f64 / steps as f64;
                let (sin, cos) = golf_spaces::real::sin_cos(angle);
                Point3::new(5. * cos, 5. * sin, angle / TAU)
            })
            .collect();
        let branch = Branch::points(points, false, Vec::new());
        let Branch::Points { lengths, .. } = &branch else {
            unreachable!("made from points")
        };
        let length = lengths.last().copied().expect("the branch has points");
        let mut samples = Samples::new(
            &branch,
            (0., length),
            [cylinder.borrowed(), flank.borrowed()],
            1e-7,
            [None; 2],
        );
        let fit = samples.curve(MOST_SPANS).expect("the piece fits");
        assert!(fit.met, "the fit misses by {}", fit.worst);
    }

    #[test]
    fn a_fit_that_runs_out_of_spans_says_it_missed_its_tolerance() {
        // An off-axis sphere and a cylinder, marched, fitted with too few spans for 1e-12.
        let cylinder = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive")),
            golf_spaces::Rigid::IDENTITY,
        );
        let sphere = Placed::new(
            Surface::Sphere(Sphere::new(1.5).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::translation(0.8, 0., 0.)).expect("finite placement"),
        );
        let bounds = golf_bvh::Aabb {
            min: Point3::new(-3., -3., -3.),
            max: Point3::new(3., 3., 3.),
        };
        let found = crate::intersect::surfaces(&cylinder, &sphere, &bounds, 1e-7)
            .expect("a positive tolerance");
        let branch = found
            .branches
            .iter()
            .find(|b| matches!(b, Branch::Points { .. }))
            .expect("the pair is marched");
        let end = match branch.ranges(&bounds).as_slice() {
            [(_, (_, end))] => *end,
            _ => panic!("a marched branch has one range"),
        };
        let mut samples = Samples::new(
            branch,
            (0., end),
            [cylinder.borrowed(), sphere.borrowed()],
            1e-12,
            [None; 2],
        );
        let fit = samples.curve(4).expect("the piece fits");
        assert!(!fit.met);
        assert!(fit.worst > 1e-12);
        // Its pcurves miss too, so the face's own fit is left to find them.
        assert!(samples.pcurve(0, &fit).is_none());
        assert!(samples.pcurve(1, &fit).is_none());
    }

    /// How far points traced a little above the x axis are from it.
    const ABOVE: f64 = 1e-4;
    /// How far a cubic through points on a line may be from the line: rounding.
    const LINE_ROUNDING: f64 = 1e-12;

    /// The planes z = 0 and y = 0, which meet along the x axis.
    fn flat_and_upright() -> [Placed<Surface>; 2] {
        [
            Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY),
            Placed::new(
                Surface::Plane(Plane),
                golf_spaces::Rigid::new(Isometry3::from_parts(
                    Vector3::ZERO,
                    golf_spaces::Rotation3::from_rotation_x(core::f64::consts::FRAC_PI_2),
                ))
                .expect("finite placement"),
            ),
        ]
    }

    /// Points traced along the x axis from 0 to 1, [`ABOVE`] it.
    fn above_the_axis() -> Branch {
        let points = (0..=10)
            .map(|k| Point3::new(f64::from(k) / 10., 0., ABOVE))
            .collect();
        Branch::points(points, false, Vec::new())
    }

    /// The fit of `branch` from 0 to 1 on `surfaces`, its first round's samples taken as corrected
    /// onto the x axis, but for the one at place `far`, corrected 100 off it.
    fn fit_with_one_far(
        branch: &Branch,
        surfaces: &[Placed<Surface>; 2],
        far: impl Fn(usize, usize) -> bool,
    ) -> CurveFit {
        fit_with_one_off(branch, surfaces, far, 100., 0.)
    }

    /// [`fit_with_one_far`], the sample at place `far` corrected `off` above the axis, with
    /// `bound` its bound on how far it is from each surface.
    fn fit_with_one_off(
        branch: &Branch,
        surfaces: &[Placed<Surface>; 2],
        far: impl Fn(usize, usize) -> bool,
        off: f64,
        bound: f64,
    ) -> CurveFit {
        let mut samples = Samples::new(
            branch,
            (0., 1.),
            [surfaces[0].borrowed(), surfaces[1].borrowed()],
            1e-7,
            [None; 2],
        );
        let places = samples
            .places(2 * FIRST_SPANS * POINTS_PER_SPAN)
            .collect::<Vec<_>>();
        for (k, &s) in places.iter().enumerate() {
            let (point, off) = match far(k, places.len()) {
                true => (Point3::new(s, 0., off), bound),
                false => (Point3::new(s, 0., 0.), 0.),
            };
            let sample = Sample {
                point,
                off: Some(off),
                uv: None,
            };
            samples.kept.insert(place_key(s), sample);
        }
        samples.curve(MOST_SPANS).expect("the points fit")
    }

    #[test]
    fn a_piece_whose_corrected_points_fix_no_curve_is_the_curve_through_its_traced_points() {
        let surfaces = flat_and_upright();
        let branch = above_the_axis();
        // The last sample far off: the length along the samples jumps there, so that every other
        // is in the first span, and no curve of those spans is fixed by them.
        let fit = fit_with_one_far(&branch, &surfaces, |k, n| k + 1 == n);
        assert!(!fit.met);
        assert_eq!(fit.spans, FIRST_SPANS);
        // Through the traced points, and as far from the flat plane as they are.
        for &(s, u) in &fit.along {
            let p = fit.isometry * fit.curve.point(Umm(u));
            assert!(p.distance(branch.point(s)) <= LINE_ROUNDING, "{p:?} at {s}");
        }
        assert!((fit.worst - ABOVE).abs() <= LINE_ROUNDING, "{}", fit.worst);
    }

    #[test]
    fn a_piece_whose_corrected_points_fix_no_curve_of_more_spans_keeps_the_fit_of_fewer() {
        let surfaces = flat_and_upright();
        let branch = above_the_axis();
        // The middle sample far off: a curve of the first round's spans fits the samples, but
        // misses them there, and none of twice as many spans is fixed by them.
        let fit = fit_with_one_far(&branch, &surfaces, |k, n| k == n / 2);
        assert!(!fit.met);
        assert_eq!(fit.spans, FIRST_SPANS);
        // Through the corrected samples at its ends, on the axis.
        for u in [0., fit.curve.span()] {
            let p = fit.isometry * fit.curve.point(Umm(u));
            assert!(
                p.y.abs() <= LINE_ROUNDING && p.z.abs() <= LINE_ROUNDING,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_piece_whose_fits_two_doublings_do_not_bring_nearer_its_samples_stops_there() {
        let surfaces = flat_and_upright();
        let branch = above_the_axis();
        // The sample a quarter along 1e-5 off the axis: every round's fit is fixed, but each
        // misses that sample by about as much, so the fits stop at four times the first spans.
        let fit = fit_with_one_off(&branch, &surfaces, |k, n| k == n / 4, 1e-5, 0.);
        assert!(!fit.met);
        assert_eq!(fit.spans, 4 * FIRST_SPANS);
    }

    #[test]
    fn a_piece_with_a_sample_further_than_the_tolerance_from_a_surface_stops_at_its_first_fit() {
        let surfaces = flat_and_upright();
        let branch = above_the_axis();
        // The sample a quarter along on the axis, but bounded only to twice the tolerance of 1e-7
        // from the surfaces: no fit can meet the tolerance through it.
        let fit = fit_with_one_off(&branch, &surfaces, |k, n| k == n / 4, 0., 2e-7);
        assert!(!fit.met);
        assert_eq!(fit.spans, FIRST_SPANS);
    }

    #[test]
    fn a_piece_whose_first_fits_come_slowly_nearer_its_samples_is_fitted_on_to_the_tolerance() {
        // A quadratic spline through sharp bends, its curvature jumping at each knot, extruded
        // along z, and the plane z = 1 across it. The fits of 4, 8 and 16 spans miss by 0.22,
        // 0.14 and 0.06, but more spans come within the tolerance.
        const TOLERANCE: f64 = 1e-5;
        let points = [
            (3.117, 6.223),
            (3.951, 3.183),
            (4.859, 3.703),
            (5.781, 2.907),
            (6.601, 6.4),
            (7.341, 3.374),
            (7.98, 3.882),
        ]
        .map(|(x, y)| golf_spaces::Point2::new(x, y))
        .to_vec();
        let knots = crate::nurbs::KnotVector::new(
            vec![0., 0., 0., 0.2, 0.4, 0.6, 0.8, 1., 1., 1.],
            2,
            false,
        )
        .expect("a clamped knot vector");
        let profile = crate::nurbs::Spline::new(knots, points, None).expect("a quadratic spline");
        let (section, placed_section) =
            crate::geometry::NurbsCurve::standardised(profile).expect("the profile has length");
        let wall = crate::geometry::Extrusion::new(Curve::Nurbs(section), placed_section)
            .expect("one deep");
        let wall = Placed::new(Surface::from(wall), golf_spaces::Rigid::IDENTITY);
        let flat = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.)).expect("finite placement"),
        );
        let bounds = golf_bvh::Aabb {
            min: Point3::new(2., 2., 0.),
            max: Point3::new(9., 7., 2.),
        };
        let found = crate::intersect::surfaces(&wall, &flat, &bounds, TOLERANCE)
            .expect("a positive tolerance");
        let [branch @ Branch::Points { .. }] = found.branches.as_slice() else {
            panic!("{found:?} is not one marched branch");
        };
        let end = match branch.ranges(&bounds).as_slice() {
            [(_, (_, end))] => *end,
            _ => panic!("a marched branch has one range"),
        };
        let mut samples = Samples::new(
            branch,
            (0., end),
            [wall.borrowed(), flat.borrowed()],
            TOLERANCE,
            [None; 2],
        );
        let fit = samples.curve(MOST_SPANS).expect("the piece fits");
        assert!(fit.met, "{} at {} spans", fit.worst, fit.spans);
    }

    #[test]
    fn a_partial_band_uses_the_other_nurbs_offset_when_only_one_is_smooth() {
        use crate::intersect::band::Band;
        use crate::nurbs::KnotVector;
        use crate::nurbs::SplineSurface;

        // A plane and a ramp z = 0.002 x. The ramp's internal knot prevents
        // constructing its offset. The band ends at x = 1/4 in either order.
        const TOLERANCE: f64 = 0.001;
        let flat = nurbs_dome(0., 0.);
        let u = KnotVector::new(vec![0., 0., 0.75, 1., 1.], 1, false).expect("linear");
        let v = KnotVector::bezier(1).expect("linear");
        // Reverse both axes so interchanging the pcurves would put them in the wrong place.
        let points = [1., 0.25, 0.]
            .into_iter()
            .flat_map(|x| [1., 0.].map(|y| Point3::new(x, y, 0.002 * x)))
            .collect();
        let ramp = Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(
                SplineSurface::new(u, v, points, None).expect("a ramp"),
            )),
            golf_spaces::Rigid::IDENTITY,
        );
        let domain = square();
        let [flat, ramp] = [&flat, &ramp].map(|surface| FaceGeometry {
            trim_precision: None,
            surface: surface.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        });
        assert!(
            crate::intersect::band::offset_face(
                &ramp,
                TOLERANCE / 2.,
                &crate::geometry::OffsetOptions::default()
            )
            .is_err()
        );
        let bounds = meeting_box(flat.clone(), ramp.clone(), TOLERANCE).expect("the faces meet");
        for (a, b, sign) in [(&ramp, &flat, 1.), (&flat, &ramp, -1.)] {
            let Some(Band::Bounded(curves)) =
                crate::intersect::band::band(a, b, &bounds, None, &[], TOLERANCE)
                    .expect("a regular band")
            else {
                panic!("the ramp leaves the band");
            };
            let [edge] = curves.as_slice() else {
                panic!("one straight boundary, got {}", curves.len())
            };
            assert_eq!(edge.apart, Some(sign * TOLERANCE / 2.));
            for share in [0., 0.5, 1.] {
                let t = crate::geometry::Umm(share * edge.curve.span());
                let p = edge.point(t.0);
                assert!((p.x - 0.25).abs() <= TOLERANCE, "{p:?}");
                for (face, pc) in [a, b].into_iter().zip(&edge.pcurves) {
                    let q = face.surface.isometry * face.surface.geometry.point(pc.point(t));
                    assert!((q - p).length() <= TOLERANCE);
                }
            }
        }
    }

    #[test]
    fn flat_patches_in_one_plane_that_share_only_a_side_are_not_one_over_a_part() {
        // Each patch's points beyond the shared side are nearest the other at that side, along
        // the plane: not within the tolerance of it, however near the plane they are.
        const TOLERANCE: f64 = 1e-6;
        let patch = |x: f64| {
            let corners = [(x, 0.), (x, 1.), (x + 1., 0.), (x + 1., 1.)]
                .map(|(x, y)| Point3::new(x, y, 0.))
                .to_vec();
            let knots = || crate::nurbs::KnotVector::bezier(1).expect("linear");
            let nurbs = crate::nurbs::SplineSurface::new(knots(), knots(), corners, None)
                .expect("a flat patch");
            Placed::new(
                Surface::Nurbs(crate::geometry::NurbsSurface::new(nurbs)),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        let (left, right, domain) = (patch(0.), patch(1.), square());
        let [left, right] = [&left, &right].map(|surface| FaceGeometry {
            trim_precision: None,
            surface: surface.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        });
        let bounds =
            meeting_box(left.clone(), right.clone(), TOLERANCE).expect("the patches' boxes meet");
        let found = crate::intersect::band::band(&left, &right, &bounds, None, &[], TOLERANCE)
            .expect("the patches are regular");
        assert!(found.is_none());
    }

    #[test]
    fn a_two_point_branch_between_externally_tangent_cylinders_touches_not_crosses() {
        const TOLERANCE: f64 = 1e-7;
        // Cylinder A about y (radius 7.29, x <= 51.61329) and cylinder B about z (radius 24.29,
        // x >= 51.61329) meet only at the single tangency point (51.61329, 0, 72.8603).
        for shift in [Vector3::ZERO, Vector3::splat(1e6)] {
            let a = Placed::new(
                Surface::Cylinder(
                    crate::geometry::Cylinder::new(7.2865804426810845).expect("positive radius"),
                ),
                golf_spaces::Rigid::new(Isometry3::from_parts(
                    Point3::new(44.326709557318914, 4.250509999999991, 72.86030044268104) + shift,
                    golf_spaces::Rotation3::from_xyzw(
                        0.5000000151882308,
                        0.4999999848117686,
                        -0.49999998481176855,
                        0.5000000151882308,
                    ),
                ))
                .expect("finite placement"),
            );
            let b = Placed::new(
                Surface::Cylinder(
                    crate::geometry::Cylinder::new(24.288750799311586).expect("positive radius"),
                ),
                golf_spaces::Rigid::new(Isometry3::from_parts(
                    Point3::new(75.90204079931159, 0.0, 50.39886) + shift,
                    golf_spaces::Rotation3::from_xyzw(
                        0.0,
                        0.0,
                        0.993730436555053,
                        0.11180259149100141,
                    ),
                ))
                .expect("finite placement"),
            );
            let p0 = Point3::new(51.613289999999985, 0.0, 72.86029999999997) + shift;
            let p1 =
                Point3::new(51.61328999935453, -0.0002445075776901784, 72.86019854893289) + shift;
            let short =
                Branch::points(vec![p0, p1], false, vec![crate::intersect::Stop::Corrector]);
            assert!(!crosses_through(
                &short,
                (0., (p1 - p0).length()),
                [a.borrowed(), b.borrowed()],
                TOLERANCE,
            ));

            // A two-point jump longer than the tangency band has no marched interior and still
            // counts as crossing.
            let far = p0 + Vector3::Y * 0.1;
            let long = Branch::points(
                vec![p0, far],
                false,
                vec![crate::intersect::Stop::Corrector],
            );
            assert!(crosses_through(
                &long,
                (0., (far - p0).length()),
                [a.borrowed(), b.borrowed()],
                TOLERANCE,
            ));
        }
    }

    fn rect_domain(lo: Point2, hi: Point2) -> Domain {
        let corners = [
            Point2::new(lo.x, lo.y),
            Point2::new(hi.x, lo.y),
            Point2::new(hi.x, hi.y),
            Point2::new(lo.x, hi.y),
        ];
        let coedges = (0..4)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let (line, isometry) = Line::between(&a, &b).expect("distinct corners");
                let pcurve = Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("rigid"),
                );
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve,
                    start: DomainCovertex {
                        uv: a,
                        vertex: None,
                    },
                }
            })
            .collect();
        Domain::new(vec![DomainLoop {
            kind: LoopKind::Outer,
            coedges,
        }])
    }

    fn square_with_hole() -> Domain {
        let outer = rect_domain(Point2::new(0., 0.), Point2::new(1., 1.));
        let hole_corners = [
            Point2::new(0.4, 0.4),
            Point2::new(0.4, 0.6),
            Point2::new(0.6, 0.6),
            Point2::new(0.6, 0.4),
        ];
        let hole_coedges = (0..4)
            .map(|i| {
                let (a, b) = (hole_corners[i], hole_corners[(i + 1) % 4]);
                let (line, isometry) = Line::between(&a, &b).expect("distinct hole corners");
                let pcurve = Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("rigid"),
                );
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(10 + i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve,
                    start: DomainCovertex {
                        uv: a,
                        vertex: None,
                    },
                }
            })
            .collect();
        let mut loops = outer.loops().to_vec();
        loops.push(DomainLoop {
            kind: LoopKind::Inner,
            coedges: hole_coedges,
        });
        Domain::new(loops)
    }

    /// Quadratic Bezier dome over `[0, 1]^2` with corners at `z = base` and apex height `peak`.
    fn nurbs_dome(base: f64, peak: f64) -> Placed<Surface> {
        let knots = || crate::nurbs::KnotVector::bezier(2).expect("quadratic");
        let mut points = Vec::with_capacity(9);
        for i in 0..3 {
            let u = f64::from(i) * 0.5;
            for j in 0..3 {
                let v = f64::from(j) * 0.5;
                let z = if i == 1 && j == 1 {
                    base + 4. * peak
                } else {
                    base
                };
                points.push(Point3::new(u, v, z));
            }
        }
        let nurbs =
            crate::nurbs::SplineSurface::new(knots(), knots(), points, None).expect("valid dome");
        Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(nurbs)),
            golf_spaces::Rigid::IDENTITY,
        )
    }

    #[test]
    fn where_loops_keeps_discs_when_face_has_a_hole_encircled_by_closed_loop() {
        let dome = nurbs_dome(0., 1.);
        let plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::translation(0., 0., 0.25)).expect("rigid"),
        );
        let domain_a = square_with_hole();
        let domain_b = square();
        let fa = FaceGeometry {
            trim_precision: None,
            surface: dome.borrowed(),
            domain: (&domain_a).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&domain_b).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = meeting_box(fa.clone(), fb.clone(), 1e-6).expect("overlap");
        assert!(where_loops(fa, fb, &bounds, 1e-6).discs);
    }

    #[test]
    fn where_loops_covers_bulging_disc_whose_foot_on_b_lies_outside_near_box() {
        // Dome `a` bulges up to z = 10; dome `b` peaks at z = 11. Even when `bounds` only spans
        // the intersection near z = 0..1, the extremum lies at the apex (z = 10) and its nearest
        // foot on `b` lies at z = 11 (far outside `bounds`).
        let dome_a = nurbs_dome(0., 10.);
        let dome_b = nurbs_dome(0.2, 10.8);
        let dom = square();
        let fa = FaceGeometry {
            trim_precision: None,
            surface: dome_a.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: dome_b.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let narrow_bounds = Aabb {
            min: Point3::new(0., 0., -0.5),
            max: Point3::new(1., 1., 0.5),
        };
        assert!(where_loops(fa, fb, &narrow_bounds, 1e-6).discs);
    }

    #[test]
    fn where_loops_rotates_normal_cones_into_common_world_frame() {
        let dom = square();
        // Two planes with identical local normal +Z, rotated 90 deg apart -> cannot be parallel.
        let plane_a = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let plane_b = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let fa = FaceGeometry {
            trim_precision: None,
            surface: plane_a.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: plane_b.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(2., 2., 2.),
        };
        assert!(!where_loops(fa, fb, &bounds, 1e-6).discs);

        // Same local cylinder patch rotated 90 deg so its world normals match plane_a's +Z,
        // placed touching the plane at z = -1.
        let cyl = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("positive radius")),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let plane_at_cyl = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::translation(0., 0., -1.)).expect("rigid"),
        );
        let cyl_dom = rect_domain(Point2::new(-0.2, 0.), Point2::new(0.2, 1.));
        let fc = FaceGeometry {
            trim_precision: None,
            surface: cyl.borrowed(),
            domain: (&cyl_dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fa2 = FaceGeometry {
            trim_precision: None,
            surface: plane_at_cyl.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        assert!(where_loops(fa2, fc, &bounds, 1e-6).discs);

        // Pair with a pruned case from the same geometry: rotate the plane so its normal (+X)
        // stays strictly transverse to the cylinder strip (normals near +Z), and also check far
        // from the origin (1e6).
        let far_shift = Isometry3::translation(1e6, -1e6, 1e6);
        let plane_pruned = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(
                far_shift
                    * Isometry3::from_parts(
                        Vector3::ZERO,
                        golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
                    ),
            )
            .expect("rigid"),
        );
        let cyl_far = Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("positive radius")),
            golf_spaces::Rigid::new(
                far_shift
                    * Isometry3::from_parts(
                        Vector3::ZERO,
                        golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
                    ),
            )
            .expect("rigid"),
        );
        let fp_far = FaceGeometry {
            trim_precision: None,
            surface: plane_pruned.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fc_far = FaceGeometry {
            trim_precision: None,
            surface: cyl_far.borrowed(),
            domain: (&cyl_dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let far_bounds = Aabb {
            min: far_shift * bounds.min,
            max: far_shift * bounds.max,
        };
        assert!(!where_loops(fp_far, fc_far, &far_bounds, 1e-6).discs);
    }

    #[test]
    fn clamped_parameter_box_preserves_periodic_axes_on_closed_loft_and_clamps_open_axis() {
        let circ = |z: f64| crate::geometry::LoftSection {
            curve: Curve::Circle(crate::geometry::Circle::full(1.).expect("circle")),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z)).expect("rigid"),
            range: (0., core::f64::consts::TAU),
        };
        let loft = crate::geometry::Loft::new(
            vec![circ(0.), circ(2.)],
            vec![0., 2.],
            core::f64::consts::TAU,
            true,
            None,
        )
        .expect("closed loft");
        let u_period = loft.periods()[0].expect("periodic u");
        let surf = Placed::new(Surface::Loft(Box::new(loft)), golf_spaces::Rigid::IDENTITY);
        // Seam-straddling periodic u in [period - 0.5, period + 0.5], open v slightly outside [0, 2].
        let dom_seam = rect_domain(
            Point2::new(u_period - 0.5, -0.1),
            Point2::new(u_period + 0.5, 2.1),
        );
        let face_seam = FaceGeometry {
            trim_precision: None,
            surface: surf.borrowed(),
            domain: (&dom_seam).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let (lo, hi) = march::clamped_parameter_box(&face_seam).expect("box");
        assert!((lo.x - (u_period - 0.5)).abs() <= 1e-12, "{lo:?}");
        assert!((hi.x - (u_period + 0.5)).abs() <= 1e-12, "{hi:?}");
        assert!((lo.y - 0.).abs() <= 1e-12, "{lo:?}");
        assert!((hi.y - 2.).abs() <= 1e-12, "{hi:?}");

        // Shifted full-lap periodic u in [period, 2 * period] must not collapse to a line.
        let dom_shifted = rect_domain(Point2::new(u_period, 0.), Point2::new(2. * u_period, 2.));
        let face_shifted = FaceGeometry {
            trim_precision: None,
            surface: surf.borrowed(),
            domain: (&dom_shifted).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let (s_lo, s_hi) = march::clamped_parameter_box(&face_shifted).expect("box");
        assert!((s_lo.x - u_period).abs() <= 1e-12, "{s_lo:?}");
        assert!((s_hi.x - 2. * u_period).abs() <= 1e-12, "{s_hi:?}");
    }

    #[test]
    fn where_loops_accounts_for_competing_off_trim_projection_foot() {
        // Face `b` is trimmed to a corner strip `[0.05, 0.25]^2` whose own normals are tilted,
        // while its untrimmed surface has an apex at `(0.5, 0.5)` with normal +Z parallel to `a`.
        let dome_a = nurbs_dome(0., 0.5);
        let dome_b = nurbs_dome(0.1, 0.6);
        let dom_a = square();
        let dom_b = rect_domain(Point2::new(0.05, 0.05), Point2::new(0.25, 0.25));
        let fa = FaceGeometry {
            trim_precision: None,
            surface: dome_a.borrowed(),
            domain: (&dom_a).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: dome_b.borrowed(),
            domain: (&dom_b).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = Aabb {
            min: Point3::new(0., 0., -0.5),
            max: Point3::new(1., 1., 1.),
        };
        assert!(where_loops(fa, fb, &bounds, 1e-6).discs);
    }

    #[test]
    fn small_free_closed_branch_on_non_analytic_nurbs_surfaces_is_found() {
        const TOLERANCE: f64 = 1e-6;
        let dome = nurbs_dome(0., 0.25);
        let flat_patch = nurbs_dome(0.05, 0.);
        let dom = square();
        let fa = FaceGeometry {
            trim_precision: None,
            surface: dome.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: flat_patch.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let meeting = face_face(fa, fb, TOLERANCE).expect("intersection resolves");
        let Meeting::Segments(segments) = meeting else {
            panic!("expected intersecting segments, got {meeting:?}");
        };
        assert!(
            segments.iter().any(|s| s.closed),
            "expected a closed branch, got {segments:?}"
        );
    }

    #[test]
    fn where_loops_handles_shifted_periodic_trim() {
        let cyl_geom = Cylinder::new(1.).expect("positive radius");
        let u_per = cyl_geom.u_period();
        let cyl = Placed::new(Surface::Cylinder(cyl_geom), golf_spaces::Rigid::IDENTITY);
        let plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let dom_full = rect_domain(Point2::new(u_per, 0.), Point2::new(2. * u_per, 1.));
        let dom_part = rect_domain(Point2::new(u_per + 0.1, 0.), Point2::new(u_per + 0.3, 1.));
        let dom_plane = rect_domain(Point2::new(-2., -2.), Point2::new(2., 2.));
        let bounds = Aabb {
            min: Point3::new(-2., -2., -1.),
            max: Point3::new(2., 2., 2.),
        };
        let fp = FaceGeometry {
            trim_precision: None,
            surface: plane.borrowed(),
            domain: (&dom_plane).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fc_full = FaceGeometry {
            trim_precision: None,
            surface: cyl.borrowed(),
            domain: (&dom_full).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let search_full = where_loops(fc_full, fp.clone(), &bounds, 1e-6);
        assert!(search_full.round[0][0]);
        assert!(search_full.discs);

        let fc_part = FaceGeometry {
            trim_precision: None,
            surface: cyl.borrowed(),
            domain: (&dom_part).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let search_part = where_loops(fc_part, fp, &bounds, 1e-6);
        assert!(!search_part.round[0][0]);
        // Partial arc around theta in [0.1, 0.3] has normals near +X, far from plane normal -Y.
        assert!(!search_part.discs);
    }

    #[test]
    fn where_loops_prunes_proven_extrusion_and_fails_open_for_unproven_loft() {
        // Two orthogonal linear extrusions have proven flat hierarchies with perpendicular normals,
        // so the transversal normal-cone theorem rules out closed loops (`discs = false`).
        let (line, line_iso) =
            Line::between(&Point2::new(0., 0.), &Point2::new(1., 0.)).expect("line");
        let extrude =
            crate::geometry::Extrusion::new(Curve::Line(line), line_iso).expect("valid extrusion");
        let ext_a = Placed::new(
            Surface::Extrusion(Box::new(extrude.clone())),
            golf_spaces::Rigid::IDENTITY,
        );
        let ext_b = Placed::new(
            Surface::Extrusion(Box::new(extrude)),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let dom = square();
        let fa = FaceGeometry {
            trim_precision: None,
            surface: ext_a.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: ext_b.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(2., 2., 2.),
        };
        assert!(!where_loops(fa, fb, &bounds, 1e-6).discs);

        // A 2-section flat loft with NURBS sections whose hierarchy is unproven against an
        // orthogonal plane: `!hierarchy.proven()` fails open on both sides.
        let section = |y: f64| {
            let knots = crate::nurbs::KnotVector::bezier(1).expect("linear");
            let nurbs = crate::nurbs::Spline::new(
                knots,
                vec![Point3::new(0., y, 0.), Point3::new(1., y, 0.)],
                None,
            )
            .expect("nurbs");
            crate::geometry::LoftSection {
                curve: Curve::Nurbs(NurbsCurve::new(nurbs).expect("nurbs curve")),
                isometry: golf_spaces::Rigid::IDENTITY,
                range: (0., 1.),
            }
        };
        let loft = crate::geometry::Loft::new(
            vec![section(0.), section(1.)],
            vec![0., 1.],
            1.,
            false,
            None,
        )
        .expect("valid loft");
        assert!(
            !loft.hierarchy().proven(),
            "test relies on unproven loft hierarchy"
        );
        let loft_surf = Placed::new(Surface::Loft(Box::new(loft)), golf_spaces::Rigid::IDENTITY);
        let ortho_plane = Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let fl = FaceGeometry {
            trim_precision: None,
            surface: loft_surf.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fp = FaceGeometry {
            trim_precision: None,
            surface: ortho_plane.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        assert!(where_loops(fl, fp, &bounds, 1e-6).discs);
    }

    #[test]
    fn where_loops_prunes_transversal_nurbs_pairs_by_overlapping_leaf_cones() {
        // Two gentle quadratic NURBS patches rotated 90 deg apart: proven single-hemisphere cones
        // are mutually transverse, so no closed loop can exist inside their meeting box.
        let patch_a = nurbs_dome(0., 0.05);
        let patch_b_raw = nurbs_dome(0., 0.05);
        let patch_b = Placed::from_storage(
            patch_b_raw.geometry.clone(),
            golf_spaces::Rigid::new(
                Isometry3::translation(0.5, 0., -0.5)
                    * Isometry3::from_parts(
                        Vector3::ZERO,
                        golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
                    ),
            )
            .expect("rigid"),
        );
        let dom = square();
        let fa = FaceGeometry {
            trim_precision: None,
            surface: patch_a.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let fb = FaceGeometry {
            trim_precision: None,
            surface: patch_b.borrowed(),
            domain: (&dom).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = Aabb {
            min: Point3::new(0., 0., -0.2),
            max: Point3::new(1., 1., 0.3),
        };
        let search = where_loops(fa, fb, &bounds, 1e-6);
        assert!(!search.discs);
        assert!(search.round.iter().flatten().all(|&r| !r));
    }
}
