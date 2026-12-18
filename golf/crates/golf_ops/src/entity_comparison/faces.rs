/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whether two faces on one surface share positive area.
//!
//! Two connected regions of one surface share area where a boundary point of one lies inside the
//! other. Where no boundary point of either does, their interiors are either disjoint or each
//! holds the other's interior points, which one interior point of each tells apart.

use std::collections::HashMap;

use golf_core::geometry::FaceGeometry;
use golf_core::geometry::Placement;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::Ranged;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::PartView;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::rounding;

use super::CONTACT_SHARE;
use super::UncertainReason;
use crate::boolean::Coincidence;
use crate::boolean::geometry;

/// The most halvings of the step from a boundary point into its face when looking for a point
/// inside both faces; each halving tries a step closer to the boundary.
const WITNESS_HALVINGS: usize = 24;
/// Points of each stretch of a boundary between its crossings that are placed against the other
/// face, at these shares of the stretch. They agree where no crossing was missed.
const STRETCH_SHARES: [f64; 3] = [0.25, 0.5, 0.75];
/// Steps each way of the grid of a face's parameters whose points inside it are looked at for
/// evidence that surfaces with no closed form coincide.
const GRID_STEPS: usize = 8;
/// The largest sine of the angle between two faces' normals at a point for it to be evidence that
/// their surfaces may be one. A design value: well above how far the normals of surfaces that are
/// one within the comparison distance turn, well below the angle at which faces meet at an edge.
const PARALLEL_SINE: f64 = 0.1;

/// Adjacent faces ask about the same boundary edges. Keep the cuts for
/// one comparison, by direction and exact distance, including empty results.
pub(super) struct Boundaries<'a, 'b> {
    coincidence: &'a Coincidence<'b>,
    cuts: HashMap<(usize, EdgeKey, EdgeKey, u64), Vec<f64>>,
}

impl<'a, 'b> Boundaries<'a, 'b> {
    pub(super) fn new(coincidence: &'a Coincidence<'b>) -> Self {
        Self {
            coincidence,
            cuts: HashMap::new(),
        }
    }
}

/// How two faces on one surface, facing the same way, share area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Overlap {
    /// They share area more than the comparison distance across.
    Shared,
    /// They share no area: they are apart or touch only along their boundaries.
    Disjoint,
    /// It could not be decided.
    Uncertain(UncertainReason),
}

/// One side of a pair of faces: its view, key, trim and boundary edges.
struct Side<'a> {
    view: PartView<'a>,
    face: FaceKey,
    trim: Trim<'a>,
    /// Each edge used once by the face's loops, with its curve and range; seams bound no region.
    boundary: Vec<(EdgeKey, SpaceCurveRef<'a>, (f64, f64))>,
}

impl<'a> Side<'a> {
    fn new(view: PartView<'a>, face: FaceKey) -> Option<Self> {
        let record = view.face_record(face).ok()?;
        let uses = record
            .loops()
            .iter()
            .flatten()
            .map(|c| c.edge_key())
            .collect::<Vec<_>>();
        let seams = uses
            .iter()
            .filter(|&&e| uses.iter().filter(|&&u| u == e).count() > 1)
            .map(|&e| golf_core::geometry::edge_id(e))
            .collect::<Vec<_>>();
        let trim = Trim::new(geometry(view, face)?, &seams);
        let mut boundary = Vec::new();
        for &e in &uses {
            if uses.iter().filter(|&&u| u == e).count() != 1 {
                continue;
            }
            let rec = view.edge_record(e).ok()?;
            let (from, to) = rec.range();
            boundary.push((e, rec.curve_local(), (from.0, to.0)));
        }
        Some(Self {
            view,
            face,
            trim,
            boundary,
        })
    }
}

/// A face's surface and domain, with which of its domain's coedges bound it.
struct Trim<'a> {
    geometry: FaceGeometry<'a>,
    /// By loop and coedge, whether the coedge runs along an edge that is not a seam. Limits of
    /// the parameters and seams bound no region.
    bounding: Vec<Vec<bool>>,
    /// The diagonal of the domain's box of parameters.
    diagonal: f64,
}

impl<'a> Trim<'a> {
    /// `seams` are the edges the face's loops use twice, which a domain may also split where
    /// they cross a period.
    fn new(geometry: FaceGeometry<'a>, seams: &[golf_core::geometry::EdgeId]) -> Self {
        let bounding = geometry
            .domain
            .loops()
            .iter()
            .map(|l| {
                l.coedges
                    .iter()
                    .map(|c| c.edge().is_some_and(|e| !seams.contains(&e)))
                    .collect()
            })
            .collect();
        let diagonal = geometry
            .domain
            .parameter_box()
            .map_or(0., |(lo, hi)| lo.distance(hi));
        Self {
            geometry,
            bounding,
            diagonal,
        }
    }

    /// Whether no coedge bounds the face, so it covers its whole surface.
    fn whole(&self) -> bool {
        self.bounding.iter().flatten().all(|b| !b)
    }

    /// How far `at` is from the nearest coedge that bounds the face, in the parameters, where every
    /// coedge is at least `least` away; infinite where none bounds it.
    fn clearance(&self, at: UVmm, least: f64) -> f64 {
        let mut within = least.max(rounding::of(self.diagonal));
        if within.is_nan() || within <= 0. {
            return f64::INFINITY;
        }
        loop {
            let nearest = self
                .geometry
                .domain
                .coedges_near(at, within)
                .into_iter()
                .filter(|&((l, c), _)| self.bounding[l][c])
                .map(|(_, d)| d)
                .reduce(f64::min);
            if let Some(d) = nearest {
                return d;
            }
            if within > self.diagonal {
                return f64::INFINITY;
            }
            within *= 2.;
        }
    }
}

/// Where a point is against a face, with distances on the surface in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// Inside, at least this far from the boundary.
    Inside(f64),
    /// Within the asked distance of the boundary, and inside by up to this far when positive,
    /// outside when negative.
    On(f64),
    /// Outside.
    Outside,
    /// The point could not be projected onto the face's surface.
    Unknown,
}

/// Where `p`, a point of the face's surface, lies against the face: on its boundary where it may
/// be within `within` of it. A point at a singularity of the parameters is on the boundary.
fn place(trim: &Trim<'_>, p: Point3, within: f64) -> Place {
    if trim.whole() {
        return Place::Inside(f64::INFINITY);
    }
    let g = &trim.geometry;
    let Some(uv) = project(g, p) else {
        return Place::Unknown;
    };
    place_uv(trim, uv, within)
}

/// Classify an already projected point without repeating the nearest-point search.
fn place_uv(trim: &Trim<'_>, uv: UVmm, within: f64) -> Place {
    let g = &trim.geometry;
    let periods = g.surface.geometry.periods();
    let uv = uv.into_window(UVmm(g.low()), periods);
    let [least, most] = rounding::stretches(g.surface.geometry.derivatives(uv));
    let Some(within_uv) = rounding::to_uv(within, least) else {
        return Place::On(0.);
    };
    // A point near a side of the period window is also a period away, where a face round a
    // whole period may hold it.
    let shifts = |i: usize| match periods[i] {
        Some(period) => vec![0., period, -period],
        None => vec![0.],
    };
    let mut best = Place::Outside;
    for du in shifts(0) {
        for dv in shifts(1) {
            let at = UVmm(uv.0 + golf_spaces::Point2::new(du, dv));
            let nearest = match g.domain.placement(at, within_uv) {
                Placement::Outside(_) => continue,
                Placement::Inside(d) => d,
                Placement::On => 0.,
            };
            let clearance = trim.clearance(at, nearest);
            let found = if clearance > within_uv {
                Place::Inside(rounding::from_uv(clearance, least))
            } else {
                Place::On(match g.domain.placement(at, 0.) {
                    Placement::Inside(_) => rounding::from_uv(clearance, most),
                    Placement::Outside(d) => -rounding::from_uv(d, most),
                    Placement::On => 0.,
                })
            };
            best = match (best, found) {
                (Place::Inside(a), Place::Inside(b)) => Place::Inside(a.max(b)),
                (Place::Inside(_), _) => best,
                (_, Place::Inside(_)) => found,
                (Place::On(a), Place::On(b)) => Place::On(a.max(b)),
                (Place::On(_), Place::Outside | Place::Unknown) => best,
                (Place::Outside | Place::Unknown, _) => found,
            };
        }
    }
    best
}

/// Whether two faces on one surface, facing the same way, share area. `budget` is how far apart,
/// in millimetres, their boundaries may be and still be one.
pub(super) fn overlap(
    views: [PartView<'_>; 2],
    faces: [FaceKey; 2],
    search: &mut Boundaries<'_, '_>,
    budget: f64,
) -> Overlap {
    let contact = CONTACT_SHARE * budget;
    let (Some(a), Some(b)) = (Side::new(views[0], faces[0]), Side::new(views[1], faces[1])) else {
        return Overlap::Uncertain(UncertainReason::Unreadable);
    };
    let sides = [a, b];
    if sides.iter().all(|side| side.trim.whole()) {
        return Overlap::Shared;
    }
    let mut uncertain = None;
    // A point inside one face well inside the other.
    let mut interior_inside = [false; 2];
    for s in 0..2 {
        let (own, other) = (&sides[s], &sides[1 - s]);
        if own.trim.whole() {
            continue;
        }
        let g = &own.trim.geometry;
        let Some(interior) = g.domain.interior() else {
            uncertain = Some(UncertainReason::Unreadable);
            continue;
        };
        let p = g.surface.isometry * g.surface.geometry.point(interior.point);
        let [least, _] = rounding::stretches(g.surface.geometry.derivatives(interior.point));
        let own_clearance = rounding::from_uv(
            own.trim.clearance(interior.point, interior.clearance),
            least,
        );
        match place(&other.trim, p, budget) {
            Place::Inside(d) if d > budget && own_clearance > budget => return Overlap::Shared,
            Place::Inside(_) => interior_inside[s] = true,
            Place::On(d) if d > contact => interior_inside[s] = true,
            Place::On(_) | Place::Outside => {}
            Place::Unknown => uncertain = Some(UncertainReason::Unreadable),
        }
    }
    for s in 0..2 {
        match boundary_inside(&sides[s], &sides[1 - s], s, search, budget, contact) {
            Boundary::Witness => return Overlap::Shared,
            // However narrow, a face whose boundary and interior are inside the other is shared.
            Boundary::Contained if interior_inside[s] => return Overlap::Shared,
            Boundary::Contained => uncertain = Some(UncertainReason::Sliver),
            Boundary::Inside(reason) | Boundary::Unknown(reason) => uncertain = Some(reason),
            Boundary::Outside => {}
        }
    }
    if let Some(reason) = uncertain {
        return Overlap::Uncertain(reason);
    }
    // No boundary point of either face is inside the other, so each face's interior is inside
    // the other face or apart from it, as its interior point is.
    match interior_inside {
        [false, false] => Overlap::Disjoint,
        _ => Overlap::Shared,
    }
}

/// Where the boundary of one face lies against another face.
enum Boundary {
    /// A point well inside both faces was found next to a boundary point inside the other face.
    Witness,
    /// Every boundary point lies inside the other face, crossing none of its boundary, but no
    /// point well inside both was found.
    Contained,
    /// A boundary point lies inside the other face, but no point well inside both was found.
    Inside(UncertainReason),
    /// A stretch could not be placed.
    Unknown(UncertainReason),
    /// Every boundary point is outside the other face or on its boundary.
    Outside,
}

/// Points of the boundary of `own`, side `s`, at [`STRETCH_SHARES`] of each stretch between the
/// points where it crosses the boundary of `other`, by stretch: the index of the edge in
/// `own.boundary`, the parameter and the point.
fn stretch_points(
    own: &Side<'_>,
    other: &Side<'_>,
    s: usize,
    search: &mut Boundaries<'_, '_>,
    budget: f64,
) -> Vec<[(usize, f64, Point3); 3]> {
    let mut found = Vec::new();
    for (index, &(e, ref curve, range)) in own.boundary.iter().enumerate() {
        let mut ranged = None;
        let own_box = search.coincidence.edge_box(s, e);
        let mut cuts = vec![range.0, range.1];
        for &(f, ref theirs, their_range) in &other.boundary {
            if let (Some(mine), Some(their_box)) = (own_box, search.coincidence.edge_box(1 - s, f))
                && !mine.overlaps(&their_box)
            {
                continue;
            }
            // Limit storage even where every edge box meets every other.
            const MAX_CACHED_PAIRS: usize = 16_384;
            if search.cuts.len() >= MAX_CACHED_PAIRS {
                search.cuts.clear();
            }
            let points = search
                .cuts
                .entry((s, e, f, budget.to_bits()))
                .or_insert_with(|| {
                    // For identical curve intervals the only cuts are the two
                    // endpoints already present. Nearby curves can still cross.
                    if super::records::whole(curve, range, theirs, their_range, 0.).is_some() {
                        return Vec::new();
                    }
                    let ranged = ranged.get_or_insert_with(|| Ranged::new(curve, range));
                    let meets = ranged.intersections(&Ranged::new(theirs, their_range), budget);
                    meets.iter().flat_map(Meet::on_a).collect()
                });
            cuts.extend_from_slice(points);
        }
        cuts.sort_by(f64::total_cmp);
        let same =
            |x: f64, y: f64| rounding::params_equal(x, y, rounding::range_size(range.0, range.1));
        cuts.dedup_by(|x, y| same(*x, *y));
        found.extend(cuts.windows(2).filter(|w| !same(w[0], w[1])).map(|w| {
            STRETCH_SHARES.map(|share| {
                let t = w[0] + share * (w[1] - w[0]);
                (index, t, curve.point(Umm(t)))
            })
        }));
    }
    found
}

/// Where the boundary of `own`, side `s`, lies against `other`.
fn boundary_inside(
    own: &Side<'_>,
    other: &Side<'_>,
    s: usize,
    search: &mut Boundaries<'_, '_>,
    budget: f64,
    contact: f64,
) -> Boundary {
    let mut result = Boundary::Outside;
    let stretches = stretch_points(own, other, s, search, budget);
    let mut contained = stretches.len() == own.boundary.len() && !stretches.is_empty();
    for stretch in stretches {
        let places = stretch.map(|(index, t, p)| (index, t, p, place(&other.trim, p, budget)));
        let count = |f: fn(&Place) -> bool| places.iter().filter(|x| f(&x.3)).count();
        contained &= count(|p| matches!(p, Place::Inside(_))) == places.len();
        if count(|p| matches!(p, Place::Inside(_))) > 0
            && count(|p| matches!(p, Place::Outside)) > 0
        {
            // The stretch goes in and out with no crossing found between.
            result = Boundary::Unknown(UncertainReason::Unreadable);
            continue;
        }
        for &(index, t, p, found) in &places {
            match found {
                Place::Inside(depth) => {
                    if other.trim.whole()
                        || step_inside(own, other, &own.boundary[index].1, t, p, depth, budget)
                            .is_some()
                    {
                        return Boundary::Witness;
                    }
                    result = Boundary::Inside(UncertainReason::Sliver);
                }
                Place::On(depth) if depth > contact => {
                    if !matches!(result, Boundary::Inside(_)) {
                        result = Boundary::Inside(UncertainReason::Sliver);
                    }
                }
                Place::Unknown => {
                    if matches!(result, Boundary::Outside) {
                        result = Boundary::Unknown(UncertainReason::Unreadable);
                    }
                }
                Place::On(_) | Place::Outside => {}
            }
        }
    }
    match result {
        Boundary::Inside(_) if contained => Boundary::Contained,
        _ => result,
    }
}

/// The point furthest from `p` across the boundary of `own`, up to half of `depth`, that lies on
/// `own`'s surface more than `budget` inside both faces. `p` is at `t` on `curve`, a boundary edge
/// of `own`, and `depth` inside `other`.
fn step_inside(
    own: &Side<'_>,
    other: &Side<'_>,
    curve: &SpaceCurveRef<'_>,
    t: f64,
    p: Point3,
    depth: f64,
    budget: f64,
) -> Option<Point3> {
    let normal = own
        .view
        .face(own.face)
        .ok()?
        .surface_normal_at_local(p)
        .ok()?;
    let tangent = curve.tangent(Umm(t));
    let across = normal
        .cross(tangent)
        .try_normalize_over(rounding::of(tangent.length()))?;
    // The face's extent in millimetres, from its extent in the parameters at `p`.
    let g = &own.trim.geometry;
    let extent = project(g, p).map_or(f64::INFINITY, |uv| {
        let [_, most] = rounding::stretches(g.surface.geometry.derivatives(uv));
        rounding::from_uv(own.trim.diagonal, most)
    });
    let mut step = 0.5 * depth.min(extent);
    if !step.is_finite() {
        return None;
    }
    for _ in 0..WITNESS_HALVINGS {
        if step <= budget {
            return None;
        }
        for sign in [1., -1.] {
            let Some(q) = on_surface(&own.trim.geometry, p + across * (sign * step)) else {
                continue;
            };
            if matches!(place(&own.trim, q, budget), Place::Inside(d) if d > budget)
                && matches!(place(&other.trim, q, budget), Place::Inside(d) if d > budget)
            {
                return Some(q);
            }
        }
        step *= 0.5;
    }
    None
}

/// The parameters of the point of the face's surface nearest `p`. Where several are equally
/// near, as on the axis of a cylinder, one of them.
fn project(g: &FaceGeometry<'_>, p: Point3) -> Option<UVmm> {
    match g.surface.project(&p, None) {
        Ok(uv) => Some(uv),
        Err(golf_core::geometry::ProjectError::Ambiguous) => {
            g.surface.project(&p, Some(UVmm(g.low()))).ok()
        }
        Err(_) => None,
    }
}

/// The point of the face's surface nearest `p`.
fn on_surface(g: &FaceGeometry<'_>, p: Point3) -> Option<Point3> {
    let uv = project(g, p)?;
    Some(g.surface.isometry * g.surface.geometry.point(uv))
}

/// A point inside the face, from its domain, where it has one.
pub(super) fn interior_point(view: PartView<'_>, face: FaceKey) -> Option<Point3> {
    let g = geometry(view, face)?;
    let uv = g.domain.interior_point()?;
    Some(g.surface.isometry * g.surface.geometry.point(uv))
}

/// Whether the surface is one whose coincidence with another is decided in closed form.
pub(super) fn analytic(view: PartView<'_>, face: FaceKey) -> bool {
    use golf_core::geometry::Surface;
    geometry(view, face).is_some_and(|g| {
        matches!(
            g.surface.geometry.as_ref(),
            Surface::Plane(_)
                | Surface::Cylinder(_)
                | Surface::Cone(_)
                | Surface::Sphere(_)
                | Surface::Torus(_)
        )
    })
}

/// Where `p` lies against `trim` where it is within `budget` of its surface, or cannot be
/// projected onto it; `None` where it is further.
fn near(trim: &Trim<'_>, p: Point3, budget: f64) -> Option<Place> {
    let surface = &trim.geometry.surface;
    if let golf_core::geometry::Surface::Nurbs(nurbs) = surface.as_geometry() {
        let local = surface.isometry.inverse_transform_point(p);
        let slack = rounding::of(rounding::size_of([
            p,
            local,
            surface.isometry.translation(),
        ]));
        if nurbs.excludes_ball(&local, budget + slack) {
            return None;
        }
    }
    let Some(uv) = project(&trim.geometry, p) else {
        return Some(Place::Unknown);
    };
    let q = surface.isometry * surface.geometry.point(uv);
    ((q - p).length() <= budget).then(|| {
        if trim.whole() {
            Place::Inside(f64::INFINITY)
        } else {
            place_uv(trim, uv, budget)
        }
    })
}

/// Whether the normals of `own` and `other` at `p` point the same way to within [`PARALLEL_SINE`];
/// true where either cannot be read.
fn agrees(own: &Side<'_>, other: &Side<'_>, p: Point3) -> bool {
    let normal = |side: &Side<'_>| {
        side.view
            .face(side.face)
            .ok()
            .and_then(|f| f.surface_normal_at_local(p).ok())
    };
    match (normal(own), normal(other)) {
        (Some(a), Some(b)) => a.dot(b) > 0. && a.cross(b).length() <= PARALLEL_SINE,
        _ => true,
    }
}

/// Whether faces whose surfaces a sampled test found apart may still share area: a point inside
/// one face lies within `budget` of the other's surface and inside it, or a boundary point of one
/// does and so does the point furthest beside it inside both faces, with both faces' normals
/// pointing the same way there. A point that cannot be placed is such evidence too. A boundary
/// that only lies on the other surface, as where one face stands on the other, is not.
pub(super) fn touches_inside(
    views: [PartView<'_>; 2],
    faces: [FaceKey; 2],
    search: &mut Boundaries<'_, '_>,
    budget: f64,
) -> bool {
    let (Some(a), Some(b)) = (Side::new(views[0], faces[0]), Side::new(views[1], faces[1])) else {
        return true;
    };
    let sides = [a, b];
    (0..2).any(|s| {
        let (own, other) = (&sides[s], &sides[1 - s]);
        let g = &own.trim.geometry;
        let grid = g.domain.parameter_box().into_iter().flat_map(|(lo, hi)| {
            (0..GRID_STEPS).flat_map(move |i| {
                (0..GRID_STEPS).map(move |j| {
                    let share = |k: usize| (k as f64 + 0.5) / GRID_STEPS as f64;
                    UVmm(lo + (hi - lo) * golf_spaces::Point2::new(share(i), share(j)))
                })
            })
        });
        let interior = g
            .domain
            .interior_point()
            .into_iter()
            .chain(
                grid.filter(|&uv| g.domain.locate(uv, 0.) == golf_core::geometry::Location::Inside),
            )
            .any(|uv| {
                let p = g.surface.isometry * g.surface.geometry.point(uv);
                match near(&other.trim, p, budget) {
                    Some(Place::Unknown) => true,
                    Some(Place::Inside(_)) => agrees(own, other, p),
                    Some(Place::On(_) | Place::Outside) | None => false,
                }
            });
        interior
            || stretch_points(own, other, s, search, budget)
                .iter()
                .flatten()
                .any(|&(index, t, p)| match near(&other.trim, p, budget) {
                    Some(Place::Unknown) => true,
                    Some(Place::Inside(depth)) => {
                        step_inside(own, other, &own.boundary[index].1, t, p, depth, budget)
                            .is_some_and(|q| {
                                near(&other.trim, q, budget).is_some() && agrees(own, other, q)
                            })
                    }
                    Some(Place::On(_) | Place::Outside) | None => false,
                })
    })
}

#[cfg(test)]
mod tests {
    use golf_core::part::PlacedPart;
    use golf_spaces::Point3;
    use golf_spaces::Rigid;

    use super::Place;
    use super::Side;
    use super::near;

    #[test]
    fn a_placed_nurbs_keeps_points_at_the_distance_limit() {
        use std::sync::Arc;

        use golf_core::geometry::Domain;
        use golf_core::geometry::FaceGeometry;
        use golf_core::geometry::NurbsSurface;
        use golf_core::geometry::Placed;
        use golf_core::geometry::Surface;
        use golf_core::nurbs::KnotVector;
        use golf_core::nurbs::SplineSurface;
        use golf_spaces::Isometry3;

        let knots = || KnotVector::bezier(1).expect("linear");
        let spline = SplineSurface::new(
            knots(),
            knots(),
            vec![Point3::ZERO, Point3::Y, Point3::X, Point3::X + Point3::Y],
            None,
        )
        .expect("a unit square");
        let surface = Arc::new(Surface::Nurbs(NurbsSurface::new(spline)));
        let frame = Rigid::try_from(Isometry3::translation(10., -20., 50.)).expect("translation");
        let domain = Domain::new(Vec::new());
        let trim = super::Trim::new(
            FaceGeometry {
                trim_precision: None,
                surface: Placed::from_storage(&surface, frame),
                domain: (&domain).into(),
                bounds: None,
                leaves: None,
                parts: None,
            },
            &[],
        );
        let at = |z| near(&trim, frame * Point3::new(0.5, 0.5, z), 0.125);
        assert!(matches!(at(0.125), Some(Place::Inside(_))));
        assert_eq!(at(0.25), None);
    }

    #[test]
    fn a_point_on_a_cylinders_axis_is_far_from_its_wall() {
        let part = crate::cylinder(5., 10.).expect("a cylinder").0;
        let placed = PlacedPart::in_frame(&part, Rigid::IDENTITY).expect("a placed part");
        let view = placed.view();
        let wall = view
            .faces()
            .map(|(f, _)| f)
            .find(|&f| {
                super::analytic(view, f) && Side::new(view, f).is_some_and(|s| !s.trim.whole())
            })
            .and_then(|f| {
                let side = Side::new(view, f)?;
                matches!(
                    side.trim.geometry.surface.geometry.as_ref(),
                    golf_core::geometry::Surface::Cylinder(_)
                )
                .then_some(side)
            })
            .expect("the cylinder's wall");
        assert_eq!(near(&wall.trim, Point3::new(0., 0., 5.), 1e-6), None);
        assert!(matches!(
            near(&wall.trim, Point3::new(5., 0., 5.), 1e-6),
            Some(Place::Inside(_) | Place::On(_))
        ));
    }
}
