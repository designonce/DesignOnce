/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where rays cross faces, and whether faces that close round a solid hold a point.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::Matrix3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use crate::geometry::FaceGeometry;
use crate::geometry::FaceLeafParts;
use crate::geometry::Location;
use crate::geometry::ProjectionRequest;
use crate::geometry::Surface;
use crate::geometry::UVmm;

/// The directions a ray is tried along, in order, until one crosses no face where it touches it
/// or meets its boundary. None lies along an axis or a diagonal, which planar and turned parts
/// favour.
pub const RAY_DIRECTIONS: [[f64; 3]; 6] = [
    [0.577, 0.613, 0.539],
    [-0.383, 0.709, 0.593],
    [0.831, -0.261, 0.492],
    [0.197, 0.343, -0.918],
    [-0.703, -0.557, 0.441],
    [0.262, -0.864, -0.429],
];
/// The sine of the angle under which a ray only touches a surface.
const GRAZING: f64 = 1e-6;
/// The least distance, in surface parameters, within which a ray's meeting with a face is on its
/// boundary.
const ON_BOUNDARY: f64 = 1e-9;
/// The most Newton steps taken to where a ray meets a surface from one start.
const NEWTON_STEPS: usize = 32;
/// The share of the tolerance within which a Newton step's point is on the surface and the ray.
const SETTLES: f64 = 1e-3;
/// The Newton steps taken after a meeting settles, which bring two found from different starts to
/// the same point but for rounding.
const POLISH_STEPS: usize = 2;
/// The share of a leaf part's size, in the parameters, by which a meeting found from the part may
/// lie past its sides and still be its own.
const PART_SLACK: f64 = 1e-9;
/// How many stretches the line is cut into across a leaf part it may cross twice or touch, to
/// look for where its distance from the surface changes sign or comes near zero.
const SCAN_STRETCHES: usize = 8;
/// The most halvings, or golden-section steps, taken to find where the distance from the surface
/// along a line is zero or least.
const HALVINGS: usize = 64;
/// The most halvings from a sample with no distance, as past the surface's edge, towards the other
/// end of its stretch to find one that has one.
const TOWARDS_DEFINED: usize = 16;

/// Faces, with trees of their boxes, for counting where rays cross them.
pub struct Walls<'b> {
    /// `None` for a face on a mesh or with no domain, which no ray crosses.
    faces: Vec<Option<FaceGeometry<'b>>>,
    /// Each face's leaf parts, made when a ray first needs them.
    parts: Vec<OnceLock<Option<FaceLeafParts<'b>>>>,
    /// Trees of the faces' boxes, each with the place in `faces` of its first item.
    trees: Vec<(Arc<Bvh<Vector3>>, usize)>,
    tolerance: f64,
}

/// Faces in shell order and the bounding tree that indexes that order.
pub type PreparedShell<'a> = (
    Vec<(crate::geometry::FaceKey, Option<FaceGeometry<'a>>)>,
    Arc<Bvh<Vector3>>,
);

/// [`Walls`] of faces with their keys, which give the face's key for each crossing.
pub struct FaceWalls<'b> {
    keys: Vec<crate::geometry::FaceKey>,
    walls: Walls<'b>,
    tolerance: f64,
}

impl<'b> FaceWalls<'b> {
    /// The walls of the faces of each shell, met within `tolerance` in millimetres, with each
    /// shell's tree of its faces' boxes.
    pub fn with_prepared_trees(
        groups: impl IntoIterator<Item = PreparedShell<'b>>,
        tolerance: f64,
    ) -> Self {
        let mut keys = Vec::new();
        let mut walls = Walls {
            faces: Vec::new(),
            parts: Vec::new(),
            trees: Vec::new(),
            tolerance,
        };
        for (faces, tree) in groups {
            walls.trees.push((tree, walls.faces.len()));
            for (key, geometry) in faces {
                keys.push(key);
                walls.faces.push(geometry);
                walls.parts.push(OnceLock::new());
            }
        }
        Self {
            keys,
            walls,
            tolerance,
        }
    }

    /// The walls of `faces`, met within `tolerance` in millimetres, with a tree of their boxes
    /// made for them.
    pub fn from_prepared(
        faces: impl IntoIterator<Item = (crate::geometry::FaceKey, Option<FaceGeometry<'b>>)>,
        tolerance: f64,
    ) -> Self {
        let (keys, faces) = faces.into_iter().unzip();
        Self {
            keys,
            walls: Walls::new(faces, tolerance),
            tolerance,
        }
    }

    /// Whether the faces hold `point`, as [`Walls::encloses`] says.
    pub fn encloses(&self, point: &Point3) -> Option<bool> {
        self.walls.encloses(point)
    }

    /// The faces `point` is within ten times the tolerance of, as [`Walls::touching`] finds
    /// them.
    pub fn touching(&self, point: &Point3) -> Vec<crate::geometry::FaceKey> {
        self.walls
            .touching(point, TOUCHING * self.tolerance)
            .into_iter()
            .map(|i| self.keys[i])
            .collect()
    }

    /// The faces the ray from `point` along the unit `direction` crosses, one for each
    /// crossing, as [`Walls::crossed`] finds them; `None` where the ray cannot be counted.
    pub fn crossed(
        &self,
        point: &Point3,
        direction: &Vector3,
    ) -> Option<Vec<crate::geometry::FaceKey>> {
        Some(
            self.walls
                .crossed(point, direction)?
                .into_iter()
                .map(|i| self.keys[i])
                .collect(),
        )
    }
}

/// How many times the walls' tolerance a point may lie from a face to count as touching it.
const TOUCHING: f64 = 10.;

/// The tree of `boxes`, in which a face with no box is an empty one that nothing meets.
pub(in crate::geometry) fn face_tree(
    boxes: impl Iterator<Item = Option<Aabb<Vector3>>>,
) -> Bvh<Vector3> {
    let empty = Aabb::around(core::iter::empty());
    Bvh::new(&boxes.map(|b| b.unwrap_or(empty)).collect::<Vec<_>>())
}

/// Where a ray meets a face.
enum Hit {
    /// Through the face's inside.
    Crosses,
    /// Touching it, or through its boundary: the ray cannot be counted.
    Grazes,
}

impl<'b> Walls<'b> {
    /// The walls of `faces`, each met within `tolerance`, with a tree of their boxes made for them.
    pub fn new(faces: Vec<Option<FaceGeometry<'b>>>, tolerance: f64) -> Self {
        let tree = face_tree(faces.iter().map(|f| f.as_ref().map(FaceGeometry::bounds)));
        Self {
            parts: faces.iter().map(|_| OnceLock::new()).collect(),
            faces,
            trees: vec![(Arc::new(tree), 0)],
            tolerance,
        }
    }

    /// The walls of `faces`, each met within `tolerance`, with `tree`, a tree of their boxes in
    /// order.
    pub fn with_tree(
        faces: Vec<Option<FaceGeometry<'b>>>,
        tree: Arc<Bvh<Vector3>>,
        tolerance: f64,
    ) -> Self {
        Self {
            parts: faces.iter().map(|_| OnceLock::new()).collect(),
            faces,
            trees: vec![(tree, 0)],
            tolerance,
        }
    }

    /// Whether the faces, which close round a solid, hold `p`, which lies on none of them: a ray
    /// from it crosses them an odd number of times. A ray that touches a face or meets a face's
    /// boundary is tried again along the next of [`RAY_DIRECTIONS`]; `None` where every one does.
    pub fn encloses(&self, p: &Point3) -> Option<bool> {
        RAY_DIRECTIONS.into_iter().find_map(|direction| {
            let crossed = self.crossed(p, &Vector3::from(direction).normalize())?;
            Some(crossed.len() % 2 == 1)
        })
    }

    /// The faces `p` is within `reach` of: of the surface, and of the face in its parameters.
    pub fn touching(&self, p: &Point3, reach: f64) -> Vec<usize> {
        let mut near = Vec::new();
        for (tree, first) in &self.trees {
            tree.visit_within(p, reach, |i| near.push(first + i));
        }
        near.sort_unstable();
        near.retain(|&i| {
            let Some(face) = &self.faces[i] else {
                return false;
            };
            let surface = face.surface;
            let local = surface.isometry.inverse_transform_point(*p);
            surface
                .geometry
                .project_for_or_within(&local, None, ProjectionRequest::Distance(reach), 0.)
                .is_ok_and(|uv| (surface.geometry.point(uv) - local).length() <= reach)
                && face.contains(p, reach)
        });
        near
    }

    /// The places among the faces of those the ray from `p` along unit `d` crosses beyond the
    /// tolerance, as from a point on a face, one for each crossing; `None` where it touches a face
    /// or meets a face's boundary within the tolerance in space, so that it cannot be counted.
    pub fn crossed(&self, p: &Point3, d: &Vector3) -> Option<Vec<usize>> {
        let reach = self.tolerance;
        let mut met = Vec::new();
        for (tree, first) in &self.trees {
            tree.visit(
                |b| span(&b.grown(reach), p, d).is_some_and(|(_, hi)| hi > 0.),
                |i| met.push((first + i, tree.aabb(i))),
            );
        }
        met.sort_unstable_by_key(|&(i, _)| i);
        let mut crossed = Vec::new();
        for (i, bounds) in met {
            let Some(face) = &self.faces[i] else {
                continue;
            };
            // The face is inside its box, so a ray that only passes within the tolerance of the
            // box, as one off a face's edge does, misses it.
            let Some((lo, hi)) = span(&bounds, p, d).filter(|&(_, hi)| hi > reach) else {
                continue;
            };
            // From a tolerance along, where a ray from a point on a face is clear of it, as hits
            // nearer are not counted.
            for hit in self.hits(i, face, p, d, (lo - reach).max(reach), hi + reach)? {
                match hit {
                    Hit::Crosses => crossed.push(i),
                    Hit::Grazes => return None,
                }
            }
        }
        Some(crossed)
    }

    /// Where the ray from `p` along unit `d`, for `t` from `lo` to `hi`, meets the face, the `i`th;
    /// `None` where its meetings cannot be found.
    fn hits(
        &self,
        i: usize,
        face: &FaceGeometry<'b>,
        p: &Point3,
        d: &Vector3,
        lo: f64,
        hi: f64,
    ) -> Option<Vec<Hit>> {
        let iso = &face.surface.isometry;
        let (o, v) = (
            iso.inverse_transform_point(*p),
            iso.inverse_transform_vector(*d),
        );
        let geometry = face.surface.as_geometry();
        // Each meeting's `t`, its parameters where they are already known, and whether the line
        // only touches the surface there.
        let meets: Vec<(f64, Option<Point2>, bool)> = match geometry {
            Surface::Plane(_) => match v.z.abs() <= GRAZING {
                true => match o.z.abs() <= self.tolerance {
                    true => return Some(vec![Hit::Grazes]),
                    false => vec![],
                },
                false => vec![(-o.z / v.z, None, false)],
            },
            geometry => match RayQuadric::of(geometry) {
                Some(quadric) => quadric
                    .meetings(o, v, self.tolerance)
                    .into_iter()
                    .map(|(t, touches)| (t, None, touches))
                    .collect(),
                None => {
                    let parts =
                        self.parts[i].get_or_init(|| face.leaf_parts().map(Cow::into_owned));
                    let face = FaceGeometry {
                        parts: parts.as_ref(),
                        ..face.clone()
                    };
                    leaf_meetings(&face, o, v, self.tolerance)?
                }
                .into_iter()
                .map(|m| (m.t, Some(m.uv), m.touches))
                .collect(),
            },
        };
        let low = face.low();
        let periods = geometry.periods();
        let mut hits = Vec::new();
        for (t, uv, touches) in meets {
            if t < lo || t > hi {
                continue;
            }
            let uv = match uv {
                Some(uv) => UVmm(uv),
                None => geometry
                    .project_for_or_within(
                        &(o + v * t),
                        None,
                        ProjectionRequest::Foot(self.tolerance),
                        0.,
                    )
                    .ok()?,
            };
            let at = uv.into_window(UVmm(low), periods);
            // On the boundary where within the tolerance of it in space: in the parameters, the
            // tolerance over the least a step there stretches. Where a step may not stretch at
            // all, the meeting cannot be placed.
            let [least, _] = rounding::stretches(geometry.derivatives(uv));
            if least <= 0. {
                return Some(vec![Hit::Grazes]);
            }
            let within = (self.tolerance / least).max(ON_BOUNDARY);
            hits.push(match (touches, face.domain.locate(at, within)) {
                (_, Location::Outside) => continue,
                (true, _) | (_, Location::On) => Hit::Grazes,
                (false, Location::Inside) => Hit::Crosses,
            });
        }
        Some(hits)
    }
}

/// Where a line meets a surface.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LineMeeting {
    t: f64,
    uv: Point2,
    /// Whether the line only touches the surface there.
    touches: bool,
}

/// Where the line `o + v t`, in the frame of `face`'s surface, meets the surface within the parts
/// of the face's leaves, by `t` in order. A meeting at an angle whose sine is at most [`GRAZING`],
/// or two at other points within `tolerance` along the line, only touch. `None` where the face has
/// no leaves.
fn leaf_meetings(
    face: &FaceGeometry<'_>,
    o: Point3,
    v: Vector3,
    tolerance: f64,
) -> Option<Vec<LineMeeting>> {
    let parts = face.leaf_parts()?;
    let geometry = face.surface.as_geometry();
    // Each meeting's `t` and parameters, and whether it was found as a touch.
    let mut found: Vec<(f64, Point2, bool)> = Vec::new();
    for part in parts.parts() {
        let Some((t0, t1)) = span(&part.aabb().grown(tolerance), &o, &v) else {
            continue;
        };
        let hint = |t: f64| {
            let (st, _) = part.guess(&(o + v * t));
            part.lo + (part.hi - part.lo) * st
        };
        // Each part keeps its own meetings, which a neighbour's steps may also reach.
        let slack = (part.hi - part.lo) * PART_SLACK;
        let inside = |uv: &Point2| {
            (0..2).all(|k| part.lo[k] - slack[k] <= uv[k] && uv[k] <= part.hi[k] + slack[k])
        };
        let settled = [t0, (t0 + t1) / 2., t1]
            .into_iter()
            .filter_map(|t| newton(geometry, o, v, hint(t), t, tolerance))
            .filter(|(_, uv)| inside(uv))
            .map(|(t, uv)| (t, uv, false))
            .collect::<Vec<_>>();
        // A part whose normals all lean one way along the line is crossed at most once, so a
        // meeting found is all there is, and the distance at its ends tells whether the steps
        // missed one.
        let bounds = &part.bounds;
        let once = bounds.spread < core::f64::consts::FRAC_PI_2
            && bounds.heading.dot(v).abs() > real::sin(bounds.spread);
        if once && !settled.is_empty() {
            found.extend(settled);
            continue;
        }
        let stretches = match once {
            true => 1,
            false => SCAN_STRETCHES,
        };
        let apart = |t: f64| distance(geometry, o, v, t, hint(t), tolerance);
        // A crossing found by halving is settled by Newton steps where they stay near it.
        let scanned = scanned(&apart, t0, t1, stretches, tolerance)
            .into_iter()
            .map(
                |(t, uv, touch)| match newton(geometry, o, v, uv, t, tolerance) {
                    Some((s, near)) if !touch && (s - t).abs() <= tolerance => (s, near, false),
                    _ => (t, uv, touch),
                },
            );
        found.extend(settled);
        found.extend(scanned);
    }
    found.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut meetings: Vec<LineMeeting> = Vec::new();
    for (t, uv, touch) in found {
        let [su, sv] = geometry.derivatives(UVmm(uv));
        let touches = touch
            || su
                .cross(sv)
                .try_normalize_over(rounding::of(su.length() * sv.length()))
                .is_none_or(|n| n.dot(v).abs() <= GRAZING);
        match meetings.last_mut() {
            Some(last) if t - last.t <= tolerance => {
                // The same meeting found again comes to the same point once both are settled to
                // rounding; two others within the tolerance along the line, as through a fold of
                // the surface, cannot be told apart, so the line only touches.
                let first = polished(geometry, o, v, last.t, last.uv);
                let again = polished(geometry, o, v, t, uv);
                match (again - first).abs() <= SETTLES * tolerance {
                    true => last.touches |= touches,
                    false => last.touches = true,
                }
            }
            _ => meetings.push(LineMeeting { t, uv, touches }),
        }
    }
    Some(meetings)
}

/// The distance of the line's point at `t` from `geometry` along the surface's normal at its foot,
/// and the foot's parameters, found from `hint`; `None` where the foot or the normal is not found,
/// or the foot is not within `tolerance` of straight across from the point.
fn distance(
    geometry: &Surface,
    o: Point3,
    v: Vector3,
    t: f64,
    hint: Point2,
    tolerance: f64,
) -> Option<(f64, Point2)> {
    let q = o + v * t;
    let uv = geometry
        .refine_from(&q, UVmm(hint), SETTLES * tolerance)
        .ok()?;
    let (foot, [su, sv]) = geometry.point_and_derivatives(uv);
    let normal = su
        .cross(sv)
        .try_normalize_over(rounding::of(su.length() * sv.length()))?;
    let off = q - foot;
    let along = off.dot(normal);
    // A foot at the surface's edge, not straight across from the point, gives no distance.
    ((off - normal * along).length() <= tolerance).then_some((along, uv.0))
}

/// Where `distance`, the signed distance from a surface along a line with the foot's parameters,
/// is zero for `t` from `t0` to `t1`, sampled at the ends of `stretches` equal stretches. Each is
/// `(t, parameters, whether it is a touch)`: a touch comes within `tolerance` of zero without
/// changing sign, or is a stretch with no distance found near one end.
fn scanned(
    distance: &impl Fn(f64) -> Option<(f64, Point2)>,
    t0: f64,
    t1: f64,
    stretches: usize,
    tolerance: f64,
) -> Vec<(f64, Point2, bool)> {
    let at = |k: usize| t0 + (t1 - t0) * k as f64 / stretches as f64;
    let samples = (0..=stretches)
        .map(|k| distance(at(k)).map(|(d, uv)| (at(k), d, uv)))
        .collect::<Vec<_>>();
    // The sample nearest `to` from `from`, which has a distance, that has one.
    let defined = |from: (f64, f64, Point2), to: f64| {
        let mut t = to;
        (0..TOWARDS_DEFINED).find_map(|_| {
            t = (from.0 + t) / 2.;
            distance(t).map(|(d, uv)| (t, d, uv))
        })
    };
    let mut found = Vec::new();
    for (k, (a, b)) in samples.iter().copied().tuple_windows().enumerate() {
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (None, None) => continue,
            (Some(a), None) => match defined(a, at(k + 1)) {
                Some(b) => (a, b),
                None => {
                    found.push((a.0, a.2, true));
                    continue;
                }
            },
            (None, Some(b)) => match defined(b, at(k)) {
                Some(a) => (a, b),
                None => {
                    found.push((b.0, b.2, true));
                    continue;
                }
            },
        };
        if (a.1 < 0.) != (b.1 < 0.) {
            found.extend(halved(distance, a, b, tolerance).map(|(t, uv)| (t, uv, false)));
        }
    }
    // Where the distance dips towards zero at a sample, with the samples beside it on its side,
    // its least near there may be on the other side, or within the tolerance of zero. A part with
    // one stretch leans one way along the line, so its distance has no least inside it.
    if stretches == 1 {
        return found;
    }
    for k in 0..=stretches {
        let Some(m) = samples[k] else {
            continue;
        };
        let (a, b) = (
            k.checked_sub(1).and_then(|i| samples[i]),
            samples.get(k + 1).copied().flatten(),
        );
        let side = m.1.signum();
        let beside = [a, b].into_iter().flatten().map(|n| n.1 * side);
        if beside.clone().any(|d| d < m.1 * side) || a.is_none() && b.is_none() {
            continue;
        }
        // How far the distance falls to this sample: its least is at most about that far below.
        let fall = beside.fold(0., f64::max) - m.1 * side;
        if m.1 * side > fall + tolerance {
            continue;
        }
        let (a, b) = (a.unwrap_or(m), b.unwrap_or(m));
        let Some(least) = least(distance, side, a.0, b.0, tolerance) else {
            continue;
        };
        match least.1 * side <= 0. {
            true => {
                found.extend(
                    [
                        halved(distance, a, least, tolerance),
                        halved(distance, least, b, tolerance),
                    ]
                    .into_iter()
                    .flatten()
                    .map(|(t, uv)| (t, uv, false)),
                );
            }
            false if least.1.abs() <= tolerance => found.push((least.0, least.2, true)),
            false => {}
        }
    }
    found
}

/// The point between `a` and `b`, each `(t, distance, parameters)` with distances of opposite
/// signs, where the distance is zero, found by halving; `None` where it jumps across zero there
/// rather than passing through it, as where the foot moves to another sheet.
fn halved(
    distance: &impl Fn(f64) -> Option<(f64, Point2)>,
    a: (f64, f64, Point2),
    b: (f64, f64, Point2),
    tolerance: f64,
) -> Option<(f64, Point2)> {
    let (mut x, mut y) = (a, b);
    for _ in 0..HALVINGS {
        if (y.0 - x.0).abs() <= SETTLES * tolerance {
            break;
        }
        let t = (x.0 + y.0) / 2.;
        let (d, uv) = distance(t)?;
        match (d < 0.) == (x.1 < 0.) {
            true => x = (t, d, uv),
            false => y = (t, d, uv),
        }
    }
    let near = match x.1.abs() <= y.1.abs() {
        true => x,
        false => y,
    };
    (near.1.abs() <= tolerance).then_some((near.0, near.2))
}

/// The point from `t0` to `t1` where `distance` times `side` is least, by golden-section steps, as
/// `(t, distance, parameters)`.
fn least(
    distance: &impl Fn(f64) -> Option<(f64, Point2)>,
    side: f64,
    t0: f64,
    t1: f64,
    tolerance: f64,
) -> Option<(f64, f64, Point2)> {
    let share = (5f64.sqrt() - 1.) / 2.;
    let (mut x, mut y) = (t0, t1);
    let probe = |t: f64| distance(t).map(|(d, uv)| (t, d, uv));
    let mut c = probe(y - share * (y - x))?;
    let mut d = probe(x + share * (y - x))?;
    for _ in 0..HALVINGS {
        if (y - x).abs() <= SETTLES * tolerance {
            break;
        }
        match c.1 * side <= d.1 * side {
            true => {
                y = d.0;
                d = c;
                c = probe(y - share * (y - x))?;
            }
            false => {
                x = c.0;
                c = d;
                d = probe(x + share * (y - x))?;
            }
        }
    }
    Some(match c.1 * side <= d.1 * side {
        true => c,
        false => d,
    })
}

/// Where the line `o + v t` meets `geometry`, by Newton steps on `S(uv) = o + v t` from `uv` and
/// `t`: the line's parameter and the surface's there. Returns `None` when the residual exceeds the
/// tolerance at the rounding floor or the iterations cannot resolve a meeting.
fn newton(
    geometry: &Surface,
    o: Point3,
    v: Vector3,
    mut uv: Point2,
    mut t: f64,
    tolerance: f64,
) -> Option<(f64, Point2)> {
    for _ in 0..NEWTON_STEPS {
        let (off, step) = newton_step(geometry, o, v, uv, t);
        let size = rounding::size_of([o, v * t, o + v * t]);
        let need = SETTLES * tolerance;
        if off <= tolerance
            && off <= rounding::stop(need, size)
            && (off <= need || step.is_some_and(|d| d.z.abs() <= need))
        {
            return Some((t, uv));
        }
        let step = step?;
        uv -= Point2::new(step.x, step.y);
        t -= step.z;
        if !(uv.is_finite() && t.is_finite()) {
            return None;
        }
    }
    None
}

/// The line's parameter at its meeting with `geometry` from `t` and `uv`, a meeting found by
/// [`newton`], after [`POLISH_STEPS`] more steps.
fn polished(geometry: &Surface, o: Point3, v: Vector3, mut t: f64, mut uv: Point2) -> f64 {
    for _ in 0..POLISH_STEPS {
        let (_, Some(step)) = newton_step(geometry, o, v, uv, t) else {
            break;
        };
        uv -= Point2::new(step.x, step.y);
        t -= step.z;
    }
    t
}

/// How far the line's point at `t` is from the surface's at `uv`, and the Newton step from there
/// towards where the line `o + v t` meets `geometry`, as the change of `u`, `v` and `t`: `None`
/// when rounding can change the correction by more than its allowed share.
fn newton_step(
    geometry: &Surface,
    o: Point3,
    v: Vector3,
    uv: Point2,
    t: f64,
) -> (f64, Option<Vector3>) {
    let (q, [su, sv]) = geometry.point_and_derivatives(UVmm(uv));
    let off = q - (o + v * t);
    let lengths = Vector3::new(su.length(), sv.length(), v.length());
    let residual = off.length();
    if lengths.min_element() <= 0. {
        return (residual, None);
    }
    let m = Matrix3::from_cols(su / lengths.x, sv / lengths.y, -v / lengths.z);
    let condition = rounding::condition3(m);
    if !condition.is_finite() || m.determinant() == 0. {
        return (residual, None);
    }
    let correction = m.inverse() * off;
    let length = correction.length();
    let size = length.max(residual);
    let error = rounding::solution_error(condition, size);
    let step =
        (error.is_finite() && error <= rounding::stop(length, size)).then(|| correction / lengths);
    (residual, step)
}

/// The part of the ray from `p` along `d` inside the box, as `t` from and to.
fn span(b: &Aabb<Vector3>, p: &Point3, d: &Vector3) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for k in 0..3 {
        match d[k] == 0. {
            true if p[k] < b.min[k] || p[k] > b.max[k] => return None,
            true => {}
            false => {
                let (a, c) = ((b.min[k] - p[k]) / d[k], (b.max[k] - p[k]) / d[k]);
                lo = lo.max(a.min(c));
                hi = hi.min(a.max(c));
            }
        }
    }
    (lo <= hi).then_some((lo, hi))
}

/// How far apart, as a share of their size, two roots of a quadratic are taken for one.
const ROOT_ROUNDING: f64 = 64. * f64::EPSILON;

/// A cylinder, sphere or cone in its own frame: the points where `x² + y² + s z² = ρ²`, with
/// `ρ = r + k z`. `ρ` is found before it is squared, so that it keeps its precision near a cone's
/// tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayQuadric {
    s: f64,
    r: f64,
    k: f64,
}

impl RayQuadric {
    /// The quadric of a cylinder, sphere or cone, in its own frame; `None` for any other surface.
    pub fn of(surface: &Surface) -> Option<Self> {
        Some(match surface {
            Surface::Cylinder(c) => Self {
                s: 0.,
                r: c.radius(),
                k: 0.,
            },
            Surface::Sphere(sphere) => Self {
                s: 1.,
                r: sphere.radius(),
                k: 0.,
            },
            Surface::Cone(c) => Self {
                s: 0.,
                r: c.radius(),
                k: real::tan(c.half_angle()),
            },
            _ => return None,
        })
    }

    fn rho(&self, z: f64) -> f64 {
        self.r + self.k * z
    }

    fn value(&self, q: Point3) -> f64 {
        let rho = self.rho(q.z);
        q.x * q.x + q.y * q.y + self.s * q.z * q.z - rho * rho
    }

    /// The size of the terms of [`Self::value`] at `q`, which its rounding is a share of.
    fn size(&self, q: Point3) -> f64 {
        let rho = self.rho(q.z);
        q.x * q.x + q.y * q.y + self.s * q.z * q.z + rho * rho
    }

    fn gradient(&self, q: Point3) -> Vector3 {
        2. * Vector3::new(q.x, q.y, self.s * q.z - self.k * self.rho(q.z))
    }

    /// Where the line `o + v t` meets the surface, by `t` in order, each with whether it only
    /// touches there: at an angle whose sine is at most `GRAZING`. Two meetings between which
    /// the line goes no further than `near` past the surface are one touch.
    pub fn meetings(&self, o: Point3, v: Vector3, near: f64) -> Vec<(f64, bool)> {
        let kv = self.k * v.z;
        let a = v.x * v.x + v.y * v.y + self.s * v.z * v.z - kv * kv;
        let b = 2. * (o.x * v.x + o.y * v.y + self.s * o.z * v.z - self.rho(o.z) * kv);
        let c = self.value(o);
        // The ray is unbounded. Even a small quadratic term can supply a second crossing.
        if a == 0. {
            return match b == 0. {
                true => vec![],
                false => vec![(-c / b, false)],
            };
        }
        // Where the line comes nearest the surface, or goes furthest past it. The discriminant is
        // the same from there, -4a times the quadratic there, and rounded less where the line
        // starts far from it.
        let middle = -b / (2. * a);
        let nearest = o + v * middle;
        let plain = (b * b - 4. * a * c, b * b + (4. * a * c).abs());
        let shifted = (
            -4. * a * self.value(nearest),
            4. * a.abs() * self.size(nearest),
        );
        let disc = match shifted.1 < plain.1 {
            true => shifted.0,
            false => plain.0,
        };
        // How far the line goes from the surface there, to first order.
        let apart = disc.abs() / (4. * a.abs() * self.gradient(nearest).length());
        let width = disc.abs().sqrt() / a.abs();
        if apart <= near || width <= ROOT_ROUNDING * middle.abs() {
            return vec![(middle, true)];
        }
        if disc < 0. {
            return vec![];
        }
        // The root without cancellation, and the other from their product.
        let q = -(b + b.signum() * disc.sqrt()) / 2.;
        let mut roots = [q / a, c / q].map(|t| {
            let slope = GRAZING * v.length() * self.gradient(o + v * t).length();
            (t, disc.sqrt() <= slope)
        });
        roots.sort_by(|x, y| x.0.total_cmp(&y.0));
        roots.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How near a line must come to a surface to touch it, in these tests.
    const NEAR: f64 = 1e-7;

    #[test]
    fn a_signed_ray_distance_requires_a_resolved_surface_normal() {
        for (sine, resolved) in [(0.5e-12, false), (2e-12, true)] {
            let knots = crate::nurbs::KnotVector::bezier(1).expect("linear basis");
            let side = Vector3::new(1., sine, 0.);
            let patch = crate::nurbs::SplineSurface::new(
                knots.clone(),
                knots,
                vec![Point3::ZERO, side, Vector3::X, Vector3::X + side],
                None,
            )
            .expect("bilinear patch");
            let surface = Surface::Nurbs(crate::geometry::NurbsSurface::new(patch));
            let uv = Point2::splat(0.5);
            let at = surface.point(UVmm(uv));
            let found = distance(&surface, at, Vector3::Z, 0., uv, NEAR);
            assert_eq!(found.map(|(d, _)| d), resolved.then_some(0.));
            let surface = crate::geometry::Placed::new(surface, golf_spaces::Rigid::IDENTITY);
            let domain = patch_domain(Point2::ZERO, Point2::ONE);
            let face = FaceGeometry {
                trim_precision: None,
                surface: surface.borrowed(),
                domain: (&domain).into(),
                bounds: None,
                leaves: None,
                parts: None,
            };
            let walls = Walls::new(vec![Some(face)], 1e-16);
            assert_eq!(
                walls.crossed(&(at - Vector3::Z), &Vector3::Z),
                resolved.then(|| vec![0])
            );
        }
    }

    #[test]
    fn a_nearly_parallel_ray_needs_a_resolved_step_to_reach_the_plane() {
        let plane = Surface::Plane(crate::geometry::Plane);
        for (rise, resolved) in [(1e-15, false), (1e-13, true)] {
            let o = Point3::new(0., 0., -rise);
            let v = Vector3::new(1., 0., rise);
            let hit = newton(&plane, o, v, Point2::ZERO, 0., rise * SETTLES);
            assert_eq!(hit.map(|(t, _)| t), resolved.then_some(1.));
        }
    }

    #[test]
    fn a_ray_along_a_cone_generator_has_one_root_and_one_just_off_it_has_two() {
        let cone = RayQuadric {
            s: 0.,
            r: 1.,
            k: 1.,
        };
        let origin = Point3::new(-2., 0., 0.);
        assert_eq!(
            cone.meetings(origin, Vector3::new(1., 0., 1.), 0.),
            vec![(0.5, false)]
        );
        let hits = cone.meetings(origin, Vector3::new(1., 0., 1.0f64.next_down()), 0.);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, 0.5);
    }

    fn cylinder(r: f64) -> RayQuadric {
        RayQuadric::of(&Surface::Cylinder(
            crate::geometry::Cylinder::new(r).expect("the radius is positive"),
        ))
        .expect("a cylinder is a quadric")
    }

    #[test]
    fn a_crossing_beside_an_end_with_no_distance_is_found() {
        // The distance is t - 0.3 up to 0.9 and not found past it, as past a surface's edge.
        const TOLERANCE: f64 = 1e-7;
        let distance = |t: f64| (t < 0.9).then_some((t - 0.3, Point2::new(t, 0.)));
        let found = scanned(&distance, 0., 1., 1, TOLERANCE);
        assert_eq!(found.len(), 1);
        assert!((found[0].0 - 0.3).abs() <= TOLERANCE && !found[0].2);
    }

    #[test]
    fn a_line_through_a_circle_meets_it_twice_and_one_along_its_edge_touches() {
        let unit = cylinder(1.);
        assert_eq!(
            unit.meetings(Point3::new(-2., 0., 0.), Vector3::X, NEAR),
            vec![(1., false), (3., false)]
        );
        assert_eq!(
            unit.meetings(Point3::new(-2., 1., 0.), Vector3::X, NEAR),
            vec![(2., true)]
        );
        assert_eq!(
            unit.meetings(Point3::new(-2., 2., 0.), Vector3::X, NEAR),
            vec![]
        );
    }

    #[test]
    fn a_shallow_crossing_meets_twice_however_far_along_the_line_it_is() {
        // A line 0.02 below the top of a cylinder of radius 10, which it crosses at about 3.6°.
        let (r, depth): (f64, f64) = (10., 0.02);
        let half = (r * r - (r - depth) * (r - depth)).sqrt();
        /// How far a root may be from its closed form, as a share of how far along the line it is.
        const ROOT: f64 = 1e-12;
        for along in [1., 1000., 1e6, 1e8] {
            let roots = cylinder(r).meetings(Point3::new(-along, r - depth, 0.), Vector3::X, NEAR);
            assert_eq!(roots.len(), 2, "{along}: {roots:?}");
            for ((t, touches), expected) in roots.into_iter().zip([along - half, along + half]) {
                assert!(!touches, "{along}: a crossing at {t}");
                assert!(
                    (t - expected).abs() <= ROOT * along,
                    "{along}: {t} against {expected}"
                );
            }
        }
    }

    #[test]
    fn a_line_tangent_to_a_surface_or_within_the_tolerance_of_it_touches_it_once() {
        let r = 10.;
        for (along, off) in [(1., 0.), (1000., 0.), (1., NEAR / 2.), (1000., -NEAR / 2.)] {
            let roots = cylinder(r).meetings(Point3::new(-along, r + off, 0.), Vector3::X, NEAR);
            assert_eq!(roots, vec![(along, true)], "{along}, {off}");
        }
    }

    #[test]
    fn a_ray_from_inside_a_box_spans_from_behind_it_to_its_far_side() {
        let b = Aabb {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(1., 1., 1.),
        };
        assert_eq!(span(&b, &Point3::ZERO, &Vector3::X), Some((-1., 1.)));
        assert_eq!(span(&b, &Point3::new(0., 2., 0.), &Vector3::X), None);
    }

    /// The tolerance the hump's meetings are found within.
    const HUMP_TOLERANCE: f64 = 1e-3;
    /// The hump's height.
    const HUMP: f64 = 0.1;

    /// The hump `z = HUMP (1 - x²)` for `x` from -1 to 1 and `y` from 0 to 1, as a quadratic NURBS,
    /// and the domain of the face over all of it.
    fn hump() -> (crate::geometry::Placed<Surface>, crate::geometry::Domain) {
        patch([(-1., 0.), (0., 2. * HUMP), (1., 0.)].map(|(x, z)| ([x, x], z)))
    }

    /// The patch quadratic along `u` through the control points at `x` (at `y` = 0 and 1) and `z`,
    /// and straight along `v` from `y` = 0 to 1, and the domain of the face over all of it.
    fn patch(
        controls: [([f64; 2], f64); 3],
    ) -> (crate::geometry::Placed<Surface>, crate::geometry::Domain) {
        let knots = |degree: usize| {
            crate::nurbs::KnotVector::new(
                [vec![0.; degree + 1], vec![1.; degree + 1]].concat(),
                degree,
                false,
            )
            .expect("a valid knot vector")
        };
        let points = controls
            .into_iter()
            .flat_map(|(x, z)| [0, 1].map(|y| Point3::new(x[y], y as f64, z)))
            .collect();
        let nurbs = crate::nurbs::SplineSurface::new(knots(2), knots(1), points, None)
            .expect("a quadratic patch");
        let (surface, isometry) =
            crate::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
        let (lo, hi) = surface.spline().domain();
        (
            crate::geometry::Placed::new(
                Surface::Nurbs(surface),
                golf_spaces::Rigid::new(isometry).expect("valid test placement"),
            ),
            patch_domain(lo, hi),
        )
    }

    fn patch_domain(lo: Point2, hi: Point2) -> crate::geometry::Domain {
        let corners = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)]
            .map(|(u, v)| Point2::new(u, v));
        let coedges = (0..4)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let (line, placed) =
                    crate::geometry::Line::between(&a, &b).expect("the corners differ");
                crate::geometry::DomainCoedge {
                    kind: crate::geometry::CoedgeKind::Edge {
                        edge: crate::geometry::EdgeId(i as u64),
                        reversed: false,
                        range: None,
                    },
                    pcurve: crate::geometry::Pcurve::new(
                        crate::geometry::Curve::Line(line),
                        golf_spaces::Rigid::new(placed).expect("finite pcurve placement"),
                    ),
                    start: crate::geometry::DomainCovertex {
                        uv: a,
                        vertex: None,
                    },
                }
            })
            .collect();
        crate::geometry::Domain::new(vec![crate::geometry::DomainLoop {
            kind: crate::geometry::LoopKind::Outer,
            coedges,
        }])
    }

    /// Where the line from `start` along unit `direction` meets the hump, and the hump's parts.
    fn hump_meetings(
        start: Point3,
        direction: Vector3,
    ) -> (Vec<LineMeeting>, Vec<crate::nurbs::QuadLeaf>) {
        patch_meetings(hump(), start, direction)
    }

    /// Where the line from `start` along unit `direction` meets a face over all of a patch, and
    /// the patch's parts.
    fn patch_meetings(
        (surface, domain): (crate::geometry::Placed<Surface>, crate::geometry::Domain),
        start: Point3,
        direction: Vector3,
    ) -> (Vec<LineMeeting>, Vec<crate::nurbs::QuadLeaf>) {
        let face = FaceGeometry {
            trim_precision: None,
            surface: surface.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let o = surface.isometry.inverse_transform_point(start);
        let v = surface.isometry.inverse_transform_vector(direction);
        let parts = face.leaf_parts().expect("the hump has leaves");
        (
            leaf_meetings(&face, o, v, HUMP_TOLERANCE).expect("the hump has leaves"),
            parts.parts().copied().collect(),
        )
    }

    #[test]
    fn a_line_across_a_nurbs_face_s_part_twice_meets_it_twice() {
        // A line rising a tenth as fast as it runs along x, through the hump at x = -0.8 and -0.2,
        // both in the part from x = -1 to the top.
        let height = |x: f64| HUMP * (1. - x * x);
        let direction = Vector3::new(1., 0., 0.1).normalize();
        let start = Point3::new(-2., 0.5, height(-0.2) - 0.1 * 1.8);
        let (found, parts) = hump_meetings(start, direction);
        let [first, second] = found[..] else {
            panic!("two meetings: {found:?}");
        };
        for (m, x) in [(first, -0.8), (second, -0.2)] {
            assert!(!m.touches, "{m:?}");
            let expected = (x + 2.) * Vector3::new(1., 0., 0.1).length();
            assert!(
                (m.t - expected).abs() <= HUMP_TOLERANCE,
                "{m:?} against {x}"
            );
        }
        let holds = |part: &crate::nurbs::QuadLeaf, uv: Point2| {
            (0..2).all(|k| part.lo[k] <= uv[k] && uv[k] <= part.hi[k])
        };
        assert!(
            parts
                .iter()
                .any(|part| holds(part, first.uv) && holds(part, second.uv)),
            "both meetings are in one part"
        );
    }

    #[test]
    fn a_line_past_a_nurbs_face_s_edge_meets_it_only_on_the_face() {
        // A sheared patch rising from z = 0 to 4/3 HUMP and falling to HUMP at its far side, which
        // runs from x = 1 at y = 0 to 1.5 at y = 1. A line along x at y = 0.1 and z = 0.9 HUMP
        // crosses it once where it rises, and past the far side meets where the surface would run
        // on, which is not on it.
        let sheared = patch([([0., 0.5], 0.), ([0.5, 1.], 2. * HUMP), ([1., 1.5], HUMP)]);
        let (found, _) = patch_meetings(sheared, Point3::new(-1., 0.1, 0.9 * HUMP), Vector3::X);
        let [m] = found[..] else {
            panic!("one meeting: {found:?}");
        };
        // Where 4 u (1 - u) + u² = 0.9, at x = 0.05 + u.
        let u = (4. - 5.2f64.sqrt()) / 6.;
        assert!(!m.touches, "{m:?}");
        assert!((m.t - (1.05 + u)).abs() <= HUMP_TOLERANCE, "{m:?}");
    }

    #[test]
    fn a_ray_along_a_nurbs_face_or_within_the_tolerance_of_it_cannot_be_counted() {
        // Tangent at the top, half a tolerance above it, and through it twice a quarter of a
        // tolerance either side of the top.
        let (surface, domain) = hump();
        let face = FaceGeometry {
            trim_precision: None,
            surface: surface.borrowed(),
            domain: (&domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let walls = Walls::new(vec![Some(face)], HUMP_TOLERANCE);
        let through = HUMP * (HUMP_TOLERANCE / 4.) * (HUMP_TOLERANCE / 4.);
        for depth in [0., -HUMP_TOLERANCE / 2., through] {
            let start = Point3::new(-2., 0.5, HUMP - depth);
            assert_eq!(walls.crossed(&start, &Vector3::X), None, "{depth}");
        }
    }
}
