/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Curvature;
use golf_core::geometry::CurveKind;
use golf_core::geometry::Edge;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::Face;
use golf_core::geometry::FaceKey;
use golf_core::geometry::PlaneFrame;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::VertexKey;
use golf_core::intersect::IntersectError;
use golf_core::part::Part;
use golf_ops::blends::FilletKind;
use golf_ops::blends::WHOLE_TURN;
use golf_ops::blends::fillet_bend;
use golf_ops::blends::fillet_shape;
use golf_ops::blends::shares_wide_cylinder;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use crate::EDGE_ANGLE;
use crate::EDGE_RADIUS;
use crate::FeatureError;
use crate::Join;
use crate::Judged;
use crate::Skipped;
use crate::components::components;
use crate::components::walks;

/// How far apart, in mm, the widths a chamfer's faces and edges give may be.
const WIDTH_TOLERANCE: f64 = 1e-3;

/// The largest cosine of the angle between an edge across a chamfer and the rim edges at its ends.
const ACROSS: f64 = 1e-3;

/// The largest sine of the angle between parallel line rims or parallel neighbour planes.
const PARALLEL_RIM: f64 = 1e-3;

/// Each neighbour across a one-plane chamfer's rim must extend at least this many times the
/// chamfer's slant width away from the rim.
const MIN_NEIGHBOUR_WIDTH: f64 = 2.;

/// Smallest normal angle, in radians, between a one-plane chamfer and each rim neighbour.
/// Design value, excluding faces nearly coplanar with a neighbour.
const MIN_CHAMFER_ANGLE: f64 = 10. * PI / 180.;

/// Upper limit, in radians (exclusive), on the normal angle between a one-plane chamfer and each
/// rim neighbour. Design value, excluding right-angle faces, 15-degree drafted rib tops, and
/// weld-prep lands.
const MAX_CHAMFER_ANGLE: f64 = 75. * PI / 180.;

/// How many chamfer slant widths a search box grows by when checking whether non-planar neighbours
/// meet beyond a planar chamfer.
const MEETING_BOX_FACTOR: f64 = 4.;

/// How many points along a line of a NURBS face are checked for lying on its chord.
const RULING_POINTS: usize = 8;

/// How far, in mm, a point of a ruling may be from its chord.
const RULING_TOLERANCE: f64 = 1e-6;

/// What a region's faces together are.
#[derive(Clone, Debug, PartialEq)]
pub enum RegionClass {
    /// Every face is a fillet face, and the faces do not bend both ways.
    Fillet {
        /// Convex or concave where any face is; `None` where none is.
        curvature: Option<Curvature>,
        /// The first face's radius, in mm.
        radius: f64,
    },
    /// The faces are a band of one width between two rims.
    Chamfer(Chamfer),
}

/// A band of planes, cones and NURBS faces straight across, of one width, between two rims.
#[derive(Clone, Debug, PartialEq)]
pub struct Chamfer {
    /// The longer rim's edges, face by face.
    pub long: Vec<EdgeKey>,
    /// The shorter rim's edges, face by face.
    pub short: Vec<EdgeKey>,
    /// How far across the band is, in mm.
    pub width: f64,
    /// In the order the rims were followed.
    pub faces: Vec<ChamferFace>,
}

/// One face of a chamfer.
#[derive(Clone, Debug, PartialEq)]
pub struct ChamferFace {
    /// The face.
    pub face: FaceKey,
    /// The least dihedral angle, in radians, along its part of the long rim; `None` where none is
    /// known.
    pub long_angle: Option<f64>,
    /// The least dihedral angle, in radians, along its part of the short rim; `None` where none is
    /// known.
    pub short_angle: Option<f64>,
    /// The least distance from the ends and middles of its long run's edges to its short run's
    /// edges, in mm; `None` where none was found.
    pub rim_distance: Option<f64>,
}

struct PlaneChamfer {
    ends: Vec<EdgeKey>,
    rim_neighbours: [FaceKey; 2],
    width: f64,
}

struct ChamferCandidate {
    ends: BTreeSet<EdgeKey>,
    width: f64,
    plane: Option<PlaneChamfer>,
}

fn push_skipped(skipped: &mut Vec<Skipped>, face: FaceKey, error: FeatureError) {
    let entity = Entity::Face(face);
    if !skipped
        .iter()
        .any(|s| s.entity == entity && s.error == error)
    {
        skipped.push(Skipped { entity, error });
    }
}

pub(crate) fn classes(
    part: &Part,
    faces: &[FaceKey],
    joins: &BTreeMap<EdgeKey, Join>,
    skipped: &mut Vec<Skipped>,
) -> Vec<RegionClass> {
    [fillet(part, faces), chamfer(part, faces, joins)]
        .into_iter()
        .filter_map(|found| match found {
            Ok(class) => class,
            Err((face, error)) => {
                push_skipped(skipped, face, error);
                None
            }
        })
        .collect()
}

/// All chamfers of `part`, from candidate planes, cones and NURBS faces joined across their end
/// edges into bands and checked with the band chamfer rule. Each face appears in at most one
/// chamfer.
pub(crate) fn chamfers(
    part: &Part,
    joins: &BTreeMap<EdgeKey, Join>,
    skipped: &mut Vec<Skipped>,
) -> Vec<Chamfer> {
    let mut candidates = BTreeMap::new();
    let mut failed_planes = BTreeSet::new();
    for (key, face) in part.faces() {
        match chamfer_candidate(part, key, face, joins) {
            Ok(Some(candidate)) => {
                candidates.insert(key, candidate);
            }
            Ok(None) => {}
            Err(error) => {
                if matches!(face.surface_local().geometry.as_ref(), Surface::Plane(_)) {
                    failed_planes.insert(key);
                }
                push_skipped(skipped, key, error);
            }
        }
    }
    let plane_keys = candidates
        .iter()
        .filter_map(|(&key, c)| c.plane.as_ref().map(|_| key))
        .collect::<BTreeSet<_>>();
    candidates.retain(|_, c| {
        c.plane.as_ref().is_none_or(|p| {
            !p.rim_neighbours
                .iter()
                .any(|n| plane_keys.contains(n) || failed_planes.contains(n))
        })
    });
    let links = joins
        .iter()
        .filter_map(|(&edge, join)| {
            let [a, b] = join.faces;
            let (ca, cb) = (candidates.get(&a)?, candidates.get(&b)?);
            let joined = ca.ends.contains(&edge)
                && cb.ends.contains(&edge)
                && (ca.width - cb.width).abs() <= WIDTH_TOLERANCE;
            joined.then_some((a, b))
        })
        .collect::<Vec<_>>();
    let plane_info = candidates
        .iter()
        .filter_map(|(&key, c)| c.plane.as_ref().map(|p| (key, p)))
        .collect::<BTreeMap<_, _>>();
    components(candidates.keys().copied(), links)
        .into_iter()
        .filter_map(
            |group| match chamfer_with(part, &group, joins, &plane_info) {
                Ok(Some(RegionClass::Chamfer(chamfer))) => Some(chamfer),
                Ok(_) => None,
                Err((face, error)) => {
                    push_skipped(skipped, face, error);
                    None
                }
            },
        )
        .collect()
}

fn chamfer_candidate(
    part: &Part,
    key: FaceKey,
    face: &Face,
    joins: &BTreeMap<EdgeKey, Join>,
) -> Result<Option<ChamferCandidate>, FeatureError> {
    match face.surface_local().geometry.as_ref() {
        Surface::Plane(_) => {
            let Some(plane) = raw_one_plane_chamfer(part, key, joins)? else {
                return Ok(None);
            };
            Ok(Some(ChamferCandidate {
                ends: plane.ends.iter().copied().collect(),
                width: plane.width,
                plane: Some(plane),
            }))
        }
        Surface::Cone(c) => {
            let query = part.face(key)?;
            let (Some(sweep), Some((lo, hi))) = (query.angular_range()?, query.parameter_box()?)
            else {
                return Ok(None);
            };
            let width = (hi.y - lo.y) / real::cos(c.half_angle());
            if sweep + WHOLE_TURN > TAU {
                return Ok(Some(ChamferCandidate {
                    ends: BTreeSet::new(),
                    width,
                    plane: None,
                }));
            }
            let Some(outer) = face.loops().first() else {
                return Ok(None);
            };
            let mut circles = 0usize;
            let mut ends = BTreeSet::new();
            for coedge in outer.iter().filter(|co| co.edge.length() > 0.) {
                if coedge.edge.shape(EDGE_ANGLE, EDGE_RADIUS).0 == CurveKind::Circle {
                    circles += 1;
                } else {
                    ends.insert(coedge.edge.key);
                }
            }
            if circles < 2 || ends.is_empty() {
                return Ok(None);
            }
            Ok(Some(ChamferCandidate {
                ends,
                width,
                plane: None,
            }))
        }
        Surface::Nurbs(_) => {
            let Some(width) = ruling(&part.face(key)?)? else {
                return Ok(None);
            };
            let loops = face
                .loops()
                .iter()
                .filter(|row| row.iter().any(|c| c.edge.length() > 0.))
                .collect::<Vec<_>>();
            let ends = match loops.as_slice() {
                [_, _] => BTreeSet::new(),
                [outer] => outer
                    .iter()
                    .filter(|c| {
                        c.edge.length() > 0.
                            && c.edge.shape(EDGE_ANGLE, EDGE_RADIUS).0 == CurveKind::Line
                            && (c.edge.length() - width).abs() <= WIDTH_TOLERANCE
                    })
                    .map(|c| c.edge.key)
                    .collect(),
                _ => return Ok(None),
            };
            Ok(Some(ChamferCandidate {
                ends,
                width,
                plane: None,
            }))
        }
        _ => Ok(None),
    }
}

fn fillet(part: &Part, faces: &[FaceKey]) -> Judged<RegionClass> {
    let mut found = Vec::new();
    for &key in faces {
        let Some(shape) = fillet_shape(part, key).map_err(|e| (key, e.into()))? else {
            return Ok(None);
        };
        if matches!(shape.0, FilletKind::Cylindrical { .. })
            && shares_wide_cylinder(part, key).map_err(|e| (key, e.into()))?
        {
            return Ok(None);
        }
        let curvature = fillet_bend(part, key).map_err(|e| (key, e.into()))?;
        found.push((shape, curvature));
    }
    let bends = |bend| found.iter().any(|(_, c)| *c == Some(bend));
    let curvature = match (bends(Curvature::Convex), bends(Curvature::Concave)) {
        (true, true) => return Ok(None),
        (true, false) => Some(Curvature::Convex),
        (false, true) => Some(Curvature::Concave),
        (false, false) => None,
    };
    Ok(found.first().map(|((kind, _), _)| RegionClass::Fillet {
        curvature,
        radius: kind.radius(),
    }))
}

fn chamfer(part: &Part, faces: &[FaceKey], joins: &BTreeMap<EdgeKey, Join>) -> Judged<RegionClass> {
    let owned = match faces {
        [key] => one_plane_chamfer(part, *key, joins)?.map(|plane| (*key, plane)),
        _ => None,
    };
    let plane_info = owned
        .as_ref()
        .map(|(k, p)| (*k, p))
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    chamfer_with(part, faces, joins, &plane_info)
}

fn chamfer_with(
    part: &Part,
    faces: &[FaceKey],
    joins: &BTreeMap<EdgeKey, Join>,
    plane_info: &BTreeMap<FaceKey, &PlaneChamfer>,
) -> Judged<RegionClass> {
    let records = faces
        .iter()
        .map(|&key| Ok((key, part.face_record(key).map_err(|e| (key, e.into()))?)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut widths = Vec::new();
    for &(key, face) in &records {
        match face.surface_local().geometry.as_ref() {
            Surface::Plane(_) => {
                if let Some(plane) = plane_info.get(&key) {
                    widths.push(plane.width);
                }
            }
            Surface::Cone(c) => {
                let Some((lo, hi)) = part
                    .face(key)
                    .map_err(|e| (key, e.into()))?
                    .parameter_box()
                    .map_err(|e| (key, e.into()))?
                else {
                    return Ok(None);
                };
                widths.push((hi.y - lo.y) / real::cos(c.half_angle()));
            }
            Surface::Nurbs(_) => {
                match ruling(&part.face(key).map_err(|e| (key, e.into()))?).map_err(|e| (key, e))? {
                    Some(width) => widths.push(width),
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        }
    }
    let inside = faces.iter().copied().collect::<BTreeSet<_>>();
    let internal = |edge: &EdgeKey| joins.get(edge).is_some_and(|join| join.within(&inside));
    let Some(rims) = rims(part, &records, &internal, plane_info)? else {
        return Ok(None);
    };
    for &edge in rims.edges.keys().filter(|e| internal(e)) {
        if let Some(width) = across(part, edge).map_err(|e| (faces[0], e))? {
            widths.push(width);
        }
    }
    let Some(&width) = widths.first() else {
        return Ok(None);
    };
    if widths.iter().any(|w| (w - width).abs() > WIDTH_TOLERANCE) {
        return Ok(None);
    }
    let least_angle = |run: &[EdgeKey]| {
        run.iter()
            .filter_map(|edge| joins.get(edge).map(|join| join.dihedral.range().0))
            .min_by(f64::total_cmp)
    };
    let chamfer_faces = rims
        .runs
        .iter()
        .map(|(face, long, short)| ChamferFace {
            face: *face,
            long_angle: least_angle(long),
            short_angle: least_angle(short),
            rim_distance: rim_distance(&rims.edges, long, short),
        })
        .collect();
    Ok(Some(RegionClass::Chamfer(Chamfer {
        long: rims.long,
        short: rims.short,
        width,
        faces: chamfer_faces,
    })))
}

/// Whether planar face `key` is a one-plane chamfer, excluding faces next to another candidate.
fn one_plane_chamfer(
    part: &Part,
    key: FaceKey,
    joins: &BTreeMap<EdgeKey, Join>,
) -> Result<Option<PlaneChamfer>, (FaceKey, FeatureError)> {
    let Some(plane) = raw_one_plane_chamfer(part, key, joins).map_err(|e| (key, e))? else {
        return Ok(None);
    };
    for neighbour in plane.rim_neighbours {
        if raw_one_plane_chamfer(part, neighbour, joins)
            .map_err(|e| (neighbour, e))?
            .is_some()
        {
            return Ok(None);
        }
    }
    Ok(Some(plane))
}

fn raw_one_plane_chamfer(
    part: &Part,
    key: FaceKey,
    joins: &BTreeMap<EdgeKey, Join>,
) -> Result<Option<PlaneChamfer>, FeatureError> {
    let face = part.face_record(key)?;
    if !matches!(face.surface_local().geometry.as_ref(), Surface::Plane(_)) {
        return Ok(None);
    }
    let Some(outer) = face.loops().first() else {
        return Ok(None);
    };
    let loop_edges = outer
        .iter()
        .filter(|c| c.edge.length() > 0.)
        .map(|c| c.edge.key)
        .collect::<Vec<_>>();
    let n = loop_edges.len();
    if n < 4 {
        return Ok(None);
    }
    let query = part.face(key)?;
    let Some(frame) = query.plane_frame_local()? else {
        return Ok(None);
    };
    let bounds = query.bounds_local()?;
    let mut passing = Vec::new();
    for i in 0..n {
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (e0, e1) = (loop_edges[i], loop_edges[j]);
            if let Some((width, rim_neighbours)) =
                check_plane_rim_pair(part, key, &frame, &bounds, [e0, e1], joins)?
            {
                passing.push((e0, e1, width, rim_neighbours));
            }
        }
    }
    let [(e0, e1, width, rim_neighbours)] = passing.as_slice() else {
        return Ok(None);
    };
    let ends = loop_edges
        .into_iter()
        .filter(|e| e != e0 && e != e1)
        .collect();
    Ok(Some(PlaneChamfer {
        ends,
        rim_neighbours: *rim_neighbours,
        width: *width,
    }))
}

fn check_plane_rim_pair(
    part: &Part,
    key: FaceKey,
    frame: &PlaneFrame,
    bounds: &Aabb<Vector3>,
    [e0, e1]: [EdgeKey; 2],
    joins: &BTreeMap<EdgeKey, Join>,
) -> Result<Option<(f64, [FaceKey; 2])>, FeatureError> {
    if e0 == e1 {
        return Ok(None);
    }
    let (Some(j0), Some(j1)) = (joins.get(&e0), joins.get(&e1)) else {
        return Ok(None);
    };
    if !j0.dihedral.is_convex() || !j1.dihedral.is_convex() {
        return Ok(None);
    }
    let other_face = |join: &Join| match join.faces {
        [a, b] if a == key && b != key => Some(b),
        [a, b] if b == key && a != key => Some(a),
        _ => None,
    };
    let (Some(n0), Some(n1)) = (other_face(j0), other_face(j1)) else {
        return Ok(None);
    };
    if n0 == n1 {
        return Ok(None);
    }
    let (r0, r1) = (part.edge_record(e0)?, part.edge_record(e1)?);
    let tol = part
        .face_record(key)?
        .tolerance()
        .max(r0.tolerance())
        .max(r1.tolerance());
    let p0 = r0.point_at_share_local(0.5);
    let p1 = r1.point_at_share_local(0.5);
    let (Some(norm0), Some(norm1)) = (
        neighbour_outward_normal(part, n0, p0)?,
        neighbour_outward_normal(part, n1, p1)?,
    ) else {
        return Ok(None);
    };
    for normal in [norm0, norm1] {
        let angle = real::acos(frame.z_dir.dot(normal).clamp(-1., 1.));
        if angle < MIN_CHAMFER_ANGLE || angle + rounding::of(PI) >= MAX_CHAMFER_ANGLE {
            return Ok(None);
        }
    }
    let width = match (
        r0.shape(EDGE_ANGLE, EDGE_RADIUS),
        r1.shape(EDGE_ANGLE, EDGE_RADIUS),
    ) {
        ((CurveKind::Line, _), (CurveKind::Line, _)) => {
            let (d0, d1) = (
                r0.tangent_at_share_local(0.5)?,
                r1.tangent_at_share_local(0.5)?,
            );
            if d0.cross(d1).length() > PARALLEL_RIM {
                return Ok(None);
            }
            let diff = p1 - p0;
            (diff - d0 * diff.dot(d0)).length()
        }
        ((CurveKind::Circle, Some(rad0)), (CurveKind::Circle, Some(rad1))) => {
            let (Some(a0), Some(a1)) = (
                r0.axis_local(EDGE_ANGLE, EDGE_RADIUS)?,
                r1.axis_local(EDGE_ANGLE, EDGE_RADIUS)?,
            ) else {
                return Ok(None);
            };
            if !a0.coaxial(&a1, bounds, tol) {
                return Ok(None);
            }
            (rad0 - rad1).abs()
        }
        _ => return Ok(None),
    };
    if width <= tol {
        return Ok(None);
    }
    if !neighbours_meet_beyond(part, frame, bounds, [(n0, p0), (n1, p1)], width, tol)? {
        return Ok(None);
    }
    if !neighbour_wide_enough(part, n0, norm0, e0, p0, width)?
        || !neighbour_wide_enough(part, n1, norm1, e1, p1, width)?
    {
        return Ok(None);
    }
    Ok(Some((width, [n0, n1])))
}

/// Whether `n0` and `n1` meet on the `+frame.z_dir` side of `frame`.
fn neighbours_meet_beyond(
    part: &Part,
    frame: &PlaneFrame,
    bounds: &Aabb<Vector3>,
    [(n0, p0), (n1, p1)]: [(FaceKey, Point3); 2],
    width: f64,
    tol: f64,
) -> Result<bool, FeatureError> {
    let (q0, q1) = (part.face(n0)?, part.face(n1)?);
    if let (Some(f0), Some(f1)) = (q0.plane_frame_local()?, q1.plane_frame_local()?) {
        let dir = f0.z_dir.cross(f1.z_dir);
        if dir.length() <= PARALLEL_RIM {
            return Ok(false);
        }
        let a = (p0 - frame.origin).dot(f0.z_dir);
        let b = (p1 - frame.origin).dot(f1.z_dir);
        let v = (f1.z_dir.cross(dir) * a + dir.cross(f0.z_dir) * b) / dir.length_squared();
        let size = rounding::size_of([frame.origin, p0, p1]);
        return Ok(v.dot(frame.z_dir) > tol + rounding::of(size));
    }
    let pad = Vector3::splat(MEETING_BOX_FACTOR * width);
    let search_box = Aabb {
        min: bounds.min - pad,
        max: bounds.max + pad,
    };
    let found = match golf_core::intersect::surfaces(
        q0.record().surface_local(),
        q1.record().surface_local(),
        &search_box,
        tol,
    ) {
        Ok(found) => found,
        Err(IntersectError::Tolerance(e)) => return Err(e.into()),
        Err(_) => return Ok(false),
    };
    if found.coincident {
        return Ok(false);
    }
    Ok(found.branches.iter().any(|branch| {
        branch.ranges(&search_box).into_iter().any(|(b, (s0, s1))| {
            [s0, 0.5 * (s0 + s1), s1].into_iter().any(|s| {
                let p = b.point(s);
                let size = rounding::size_of([frame.origin, p]);
                (p - frame.origin).dot(frame.z_dir) > tol + rounding::of(size)
            })
        })
    }))
}

fn neighbour_outward_normal(
    part: &Part,
    neighbour: FaceKey,
    p_mid: Point3,
) -> Result<Option<Vector3>, FeatureError> {
    let query = part.face(neighbour)?;
    if let Some(frame) = query.plane_frame_local()? {
        return Ok(Some(frame.z_dir));
    }
    let record = query.record();
    Ok(record
        .surface_local()
        .outward_normal_at(p_mid, record.same_sense())
        .ok())
}

fn neighbour_wide_enough(
    part: &Part,
    neighbour: FaceKey,
    normal: Vector3,
    rim: EdgeKey,
    p_mid: Point3,
    width: f64,
) -> Result<bool, FeatureError> {
    let query = part.face(neighbour)?;
    let record = query.record();
    let Some(coedge) = record.loops().iter().flatten().find(|c| c.edge.key == rim) else {
        return Ok(false);
    };
    let raw_tangent = coedge.edge.tangent_at_share_local(0.5)?;
    let tangent = match coedge.reversed {
        false => raw_tangent,
        true => -raw_tangent,
    };
    let Some(into) = normal.cross(tangent).try_normalize() else {
        return Ok(false);
    };
    let Some((_, hi)) = query.extent_along_local(into)? else {
        return Ok(false);
    };
    let extent = hi - p_mid.dot(into);
    let size = rounding::size_of([p_mid]).max(hi.abs());
    Ok(extent + rounding::of(size) >= MIN_NEIGHBOUR_WIDTH * width)
}

/// The length of the straight lines across a NURBS face. Its lines of constant `u` at the ends and
/// middle of its parameter box are tried first, then those of constant `v`.
fn ruling(query: &golf_core::geometry::FaceQuery<'_>) -> Result<Option<f64>, FeatureError> {
    let face = query.record();
    let Some((lo, hi)) = query.parameter_box()? else {
        return Ok(None);
    };
    let surface = face.surface_local();
    let point = |uv: Point2| surface.point(UVmm(uv));
    let family = |across: usize| -> Option<f64> {
        let along = 1 - across;
        let lengths = [0., 0.5, 1.].map(|share| {
            let at = lo[across] + (hi[across] - lo[across]) * share;
            let on = |t: f64| {
                let mut uv = lo;
                uv[across] = at;
                uv[along] = lo[along] + (hi[along] - lo[along]) * t;
                point(uv)
            };
            let (start, end) = (on(0.), on(1.));
            let chord = end - start;
            let length = chord.length();
            let straight = (1..RULING_POINTS).all(|k| {
                let p: Point3 = on(k as f64 / RULING_POINTS as f64);
                let off = p - start;
                (off - chord * (off.dot(chord) / (length * length))).length() <= RULING_TOLERANCE
            });
            (straight && length > 0.).then_some(length)
        });
        lengths
            .into_iter()
            .collect::<Option<Vec<_>>>()?
            .first()
            .copied()
    };
    Ok(family(0).or_else(|| family(1)))
}

/// The length of an edge between two faces of a chamfer, where its ends are square to the faces'
/// other edges there. `None` otherwise, and where no other edge meets it.
fn across(part: &Part, edge: EdgeKey) -> Result<Option<f64>, FeatureError> {
    let record = part.edge_record(edge)?;
    let faces = part.edge_faces(edge)?;
    let ends = record.ends();
    let mut compared = false;
    for (k, vertex) in ends.into_iter().enumerate() {
        let tangent = record.tangent_at_share_local(k as f64)?;
        let incident = part.vertex_edges(vertex)?;
        for &face in faces {
            let edges = part.face(face)?.edges()?;
            let others = edges
                .iter()
                .copied()
                .filter(|&other| other != edge && incident.contains(&other));
            for other in others {
                let other_record = part.edge_record(other)?;
                let share = match other_record.ends() {
                    [start, _] if start == vertex => 0.,
                    _ => 1.,
                };
                if tangent
                    .dot(other_record.tangent_at_share_local(share)?)
                    .abs()
                    > ACROSS
                {
                    return Ok(None);
                }
                compared = true;
            }
        }
    }
    Ok(compared.then(|| record.length()))
}

/// The two rims of a chamfer region, each face's runs of them, and the region's edges.
struct Rims<'a> {
    long: Vec<EdgeKey>,
    short: Vec<EdgeKey>,
    runs: Vec<(FaceKey, Vec<EdgeKey>, Vec<EdgeKey>)>,
    edges: BTreeMap<EdgeKey, &'a Edge>,
}

/// The rims of a region of `records`. `None` where a face does not give two runs of its loops cut
/// at internal edges (or known end edges of planar chamfers), or a face's runs do not meet the
/// rims so far.
fn rims<'a>(
    part: &Part,
    records: &[(FaceKey, &'a Face)],
    internal: &impl Fn(&EdgeKey) -> bool,
    plane_info: &BTreeMap<FaceKey, &PlaneChamfer>,
) -> Result<Option<Rims<'a>>, (FaceKey, FeatureError)> {
    let edges = records
        .iter()
        .flat_map(|(_, face)| face.loops().iter().flatten())
        .map(|c| (c.edge.key, &*c.edge))
        .collect::<BTreeMap<EdgeKey, &Edge>>();
    let links = edges.keys().filter(|e| internal(e)).filter_map(|&e| {
        let [a, b] = part.edge_faces(e).ok()?.iter().copied().collect_array()?;
        Some((a, b))
    });
    let by_key = records.iter().copied().collect::<BTreeMap<_, _>>();
    let order = walks(records.iter().map(|(key, _)| *key), links)
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if let [(key, face)] = records[..]
        && !alone(part, key, face, plane_info).map_err(|e| (key, e))?
    {
        return Ok(None);
    }
    let vertices = |run: &[EdgeKey]| {
        run.iter()
            .filter_map(|e| edges.get(e))
            .flat_map(|edge| edge.ends())
            .collect::<BTreeSet<VertexKey>>()
    };
    let (mut a, mut b): (Vec<EdgeKey>, Vec<EdgeKey>) = (Vec::new(), Vec::new());
    let mut runs = Vec::new();
    for key in order {
        let Some(face) = by_key.get(&key) else {
            continue;
        };
        let cut = |e: &EdgeKey| {
            internal(e)
                || plane_info
                    .get(&key)
                    .is_some_and(|plane| plane.ends.contains(e))
        };
        let loops_to_split: &[Vec<golf_core::geometry::Coedge<golf_core::geometry::EdgeHandle>>] =
            match plane_info.contains_key(&key) {
                true => face.loops().get(..1).unwrap_or(&[]),
                false => face.loops(),
            };
        let found = loops_to_split
            .iter()
            .filter(|row| row.iter().any(|c| c.edge.length() > 0.))
            .flat_map(|row| {
                let nonzero = row
                    .iter()
                    .filter(|c| c.edge.length() > 0.)
                    .map(|c| c.edge.key)
                    .collect::<Vec<_>>();
                split(&nonzero, &cut)
            })
            .collect::<Vec<_>>();
        let [first, second] = found.as_slice() else {
            return Ok(None);
        };
        if a.is_empty() {
            (a, b) = (first.clone(), second.clone());
            runs.push((key, first.clone(), second.clone()));
            continue;
        }
        let meets = |rim: &[EdgeKey], run: &[EdgeKey]| !vertices(rim).is_disjoint(&vertices(run));
        let (to_a, to_b) = if meets(&a, first) && meets(&b, second) {
            (first, second)
        } else if meets(&a, second) && meets(&b, first) {
            (second, first)
        } else {
            return Ok(None);
        };
        a.extend(to_a);
        b.extend(to_b);
        runs.push((key, to_a.clone(), to_b.clone()));
    }
    let length = |rim: &[EdgeKey]| {
        rim.iter()
            .filter_map(|e| edges.get(e))
            .map(|edge| edge.length())
            .sum::<f64>()
    };
    // An edge's length is measured from its range, as exact as its ends' coordinates, so rims as
    // long as each other to within the rounding of those are a tie, and the rim followed first is
    // the long one.
    let size = rounding::size_of(
        a.iter()
            .chain(&b)
            .filter_map(|e| edges.get(e))
            .flat_map(|edge| [0., 1.].map(|share| edge.point_at_share_local(share))),
    );
    let tie = rounding::over(a.len() + b.len(), size);
    Ok(Some(match length(&a) >= length(&b) - tie {
        true => Rims {
            long: a,
            short: b,
            runs,
            edges,
        },
        false => Rims {
            long: b,
            short: a,
            runs: runs.into_iter().map(|(f, x, y)| (f, y, x)).collect(),
            edges,
        },
    }))
}

fn alone(
    part: &Part,
    key: FaceKey,
    face: &Face,
    plane_info: &BTreeMap<FaceKey, &PlaneChamfer>,
) -> Result<bool, FeatureError> {
    if plane_info.contains_key(&key) {
        return Ok(true);
    }
    Ok(match face.surface_local().geometry.as_ref() {
        Surface::Nurbs(_) => true,
        Surface::Cone(_) => part
            .face(key)?
            .angular_range()?
            .is_some_and(|sweep| sweep + WHOLE_TURN > TAU),
        _ => false,
    })
}

/// The runs of a loop's edges between internal edges, in loop order; the whole loop where none is
/// internal.
fn split(row: &[EdgeKey], internal: &impl Fn(&EdgeKey) -> bool) -> Vec<Vec<EdgeKey>> {
    let start = row.iter().position(internal).map_or(0, |k| k + 1);
    let mut runs = Vec::new();
    let mut run = Vec::new();
    for &edge in row.iter().cycle().skip(start).take(row.len()) {
        match internal(&edge) {
            true if !run.is_empty() => runs.push(std::mem::take(&mut run)),
            true => {}
            false => run.push(edge),
        }
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// The least distance from the ends and middle of each edge of `long` to the edges of `short`.
fn rim_distance(
    edges: &BTreeMap<EdgeKey, &Edge>,
    long: &[EdgeKey],
    short: &[EdgeKey],
) -> Option<f64> {
    long.iter()
        .filter_map(|e| edges.get(e))
        .flat_map(|edge| [0., 0.5, 1.].map(|share| edge.point_at_share_local(share)))
        .flat_map(|p| {
            short.iter().filter_map(|e| edges.get(e)).map(move |edge| {
                let (from, to) = edge.range();
                golf_core::geometry::meet::nearest(&edge.curve_local(), (from.0, to.0), p).distance
            })
        })
        .min_by(f64::total_cmp)
}
