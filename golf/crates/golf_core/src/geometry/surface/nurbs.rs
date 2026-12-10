/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::OnceLock;

use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::NURBS_SURFACE_LIMITS;
use super::search;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::UVmm;
use crate::nurbs::DegenerateEdges;
use crate::nurbs::KnotVector;
use crate::nurbs::PatchBounds;
use crate::nurbs::ProjectionStop;
use crate::nurbs::SplineSurface;
use crate::nurbs::StationaryBoxes;
use crate::nurbs::StationaryEquations;
use crate::nurbs::SurfaceHierarchy;
use crate::nurbs::SurfaceProjection;
use crate::nurbs::default_tolerance;
use crate::nurbs::stationary::NormalTurns;
use crate::nurbs::stationary::normal_along_boxes;

/// A NURBS surface whose knots are its `u` and `v`, with what searching it needs, worked out the
/// first time it is needed and shared by its clones.
#[derive(Clone, Debug)]
pub struct NurbsSurface {
    shared: Arc<SurfaceData>,
}

#[derive(Debug)]
struct SurfaceData {
    spline: SplineSurface,
    /// The balls the surface was built from, as their envelope or as the ruled surface between
    /// their contacts, where it was built from balls.
    canal: Option<CanalRecord>,
    hierarchy: OnceLock<SurfaceHierarchy>,
    bounds: OnceLock<Vec<PatchBounds>>,
    degenerate_edges: OnceLock<DegenerateEdges>,
    normal_turns: OnceLock<Vec<NormalTurns>>,
    tolerance: f64,
}

/// The balls along a line a NURBS surface was built from, as their envelope or, of degree one in
/// `v`, as the ruled surface between their contacts, in the surface's frame: the surface's
/// `u` is the distance `s` along the line, and its `v` runs from where the balls touch the first
/// face (0) to where they touch the second (1). The ball at `s` has its centre at
/// `origin + along s + centre r(s)`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanalRecord {
    /// The point of the line at `s = 0`.
    pub origin: Point3,
    /// A unit direction.
    pub along: Vector3,
    /// The direction a ball's centre is moved from the line, per unit of its radius.
    pub centre: Vector3,
    /// The unit directions from a ball's centre to where it touches each face.
    pub contacts: [Vector3; 2],
    /// The radius over the surface's `u`, each piece starting where the one before ends.
    pub pieces: Vec<CanalPiece>,
}

/// The radius from `from` to `to`: `r(s) = Σ coefficients[k] (s - start)^k`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanalPiece {
    /// The `s` where the piece starts, in millimetres.
    pub from: f64,
    /// The `s` where the piece ends, in millimetres.
    pub to: f64,
    /// The `s` the polynomial is taken about, in millimetres.
    pub start: f64,
    /// The polynomial's coefficients, from the constant term up.
    pub coefficients: Vec<f64>,
}

/// The fraction of its distance by which a nearest point far from a hint in a surface's parameters
/// must be nearer than the one beside the hint to be taken instead.
const FAR_NEARER: f64 = 0.5;
/// How many times its distance from the point two nearest points can be apart in the parameters and
/// still be beside each other.
const BESIDE: f64 = 4.;

impl NurbsSurface {
    /// `surface` with its knots scaled so each domain runs from zero to about the length of the
    /// surface that way, and moved so its control points' box is centred on the origin, and the
    /// isometry that moves it back.
    pub fn standardised(surface: SplineSurface) -> Result<(Self, Isometry<3>), GeometryError> {
        let (by_length, _) = surface.parameterized_by_length()?;
        let (centred, translation) = by_length.recentred()?;
        let back = Isometry3::from_translation(-translation);
        Ok((Self::from_spline(centred, None), back))
    }

    /// `surface`, read from a file, in standard position as [`Self::standardised`] gives it:
    /// closed in each parameter whose two end edges are within `tolerance` of each other at eleven
    /// points along them, and with each clamped edge whose control points are within `tolerance`
    /// of its first collapsed to one point, edges that share a corner to the same point. With it,
    /// the isometry that moves it back and the furthest collapsing the edges moved a control point
    /// from where it was, which no point of the surface moved further than.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::UnclampedStart`], [`GeometryError::UnclampedEnd`]: a parameter whose
    ///   end edges do not meet has knots that are not clamped at that end.
    /// - [`GeometryError::EmptyDomain`]: the knots of a parameter leave no domain.
    /// - [`GeometryError::ControlPointNotFinite`]: moving the control points to centre their box
    ///   overflows.
    pub fn imported(
        surface: SplineSurface,
        tolerance: f64,
    ) -> Result<(Self, Isometry<3>, f64), GeometryError> {
        let (min, max) = surface.domain();
        // Whether the edges at the two ends of parameter `axis` are within the tolerance of each
        // other at eleven points along them.
        let closed = |axis: usize| {
            (0..=10).all(|k| {
                let along = k as f64 / 10.;
                let at = |end: f64| {
                    let mut uv = min + (max - min) * along;
                    uv[axis] = end;
                    surface.point(uv)
                };
                (at(min[axis]) - at(max[axis])).length() <= tolerance
            })
        };
        let knots = |knots: &KnotVector, closed: bool| {
            KnotVector::new(knots.knots().to_vec(), knots.degree(), closed)
        };
        let (surface, snapped) = SplineSurface::from_homogeneous(
            knots(surface.u_knots(), closed(0))?,
            knots(surface.v_knots(), closed(1))?,
            surface.homogeneous().to_vec(),
        )?
        // An edge that nearly collapses to a point is a pole.
        .with_degenerate_edges_snapped(tolerance);
        let (surface, back) = Self::standardised(surface)?;
        Ok((surface, back, snapped))
    }

    /// `surface` as it is, its knots its `u` and `v`.
    pub fn new(surface: SplineSurface) -> Self {
        Self::from_spline(surface, None)
    }

    /// `surface` as it is, recorded as the canal of `canal`'s balls, which the caller has built it
    /// as. Refuses a record whose numbers are not finite, whose directions are not unit, or whose
    /// pieces have no radius, are empty or do not run on from each other.
    pub fn with_canal(surface: SplineSurface, canal: CanalRecord) -> Result<Self, GeometryError> {
        canal.check()?;
        Ok(Self::from_spline(surface, Some(canal)))
    }

    /// `spline` with `canal`, and the tolerance [`default_tolerance`] gives for its control points'
    /// box.
    fn from_spline(spline: SplineSurface, canal: Option<CanalRecord>) -> Self {
        let tolerance = default_tolerance(&spline.control_box());
        Self {
            shared: Arc::new(SurfaceData {
                spline,
                canal,
                hierarchy: OnceLock::new(),
                bounds: OnceLock::new(),
                degenerate_edges: OnceLock::new(),
                normal_turns: OnceLock::new(),
                tolerance,
            }),
        }
    }

    /// `spline` with `tolerance` in place of the default.
    #[cfg(test)]
    fn with_tolerance(spline: SplineSurface, tolerance: f64) -> Self {
        let mut surface = Self::from_spline(spline, None);
        Arc::get_mut(&mut surface.shared)
            .expect("nothing else holds the data of a surface just made")
            .tolerance = tolerance;
        surface
    }

    /// The balls the surface was built from, where it holds a record of them.
    pub fn canal(&self) -> Option<&CanalRecord> {
        self.shared.canal.as_ref()
    }

    /// Whether the surface, holding a canal record, is the ruled surface between the contacts of
    /// its balls, of degree one in `v`, rather than their envelope.
    pub fn chords(&self) -> bool {
        self.canal().is_some() && self.spline().v_knots().degree() == 1
    }

    /// The [`SplineSurface`] this surface holds; its parameters are this surface's `u` and `v`.
    pub fn spline(&self) -> &SplineSurface {
        &self.shared.spline
    }

    /// How near a projection onto the surface comes to the nearest point, and how near the surface
    /// a point on it is, in the surface's units: 1e-11 of the size of the control points' box, or
    /// [`DEFAULT_TOLERANCE`](crate::nurbs::DEFAULT_TOLERANCE) for a box of no size.
    pub fn tolerance(&self) -> f64 {
        self.shared.tolerance
    }

    /// The straight pcurve from `start` at `velocity` over `span` raised onto the surface, as a
    /// NURBS curve with the pcurve's `u` from zero to `span`, where it runs along `u` or `v`: the
    /// surface's curve at the other parameter. `None` for a pcurve that leans across both, or runs
    /// past the surface's domain.
    pub(in crate::geometry) fn straight(
        &self,
        start: golf_spaces::Vector2,
        velocity: golf_spaces::Vector2,
        span: f64,
    ) -> Option<crate::geometry::Curve<Vector3>> {
        let (iso, from, rate) = if velocity.y.abs() <= super::loft::ACROSS * velocity.x.abs() {
            (self.spline().isocurve_v(start.y), start.x, velocity.x)
        } else if velocity.x.abs() <= super::loft::ACROSS * velocity.y.abs() {
            (self.spline().isocurve_u(start.x), start.y, velocity.y)
        } else {
            return None;
        };
        // The surface's parameter along the pcurve is `from + rate u`.
        let to = from + rate * span;
        let piece = iso.segment(from.min(to), from.max(to)).ok()?;
        let piece = match rate > 0. {
            true => piece,
            false => piece.reversed(),
        };
        let curve = piece.reparameterized(0., span).ok()?;
        Some(crate::geometry::Curve::Nurbs(
            crate::geometry::NurbsCurve::new(curve).ok()?,
        ))
    }

    /// The surface's leaves cut to [`NURBS_SURFACE_LIMITS`](crate::geometry::NURBS_SURFACE_LIMITS),
    /// with a BVH of their nets' boxes, built the first time they are asked for and shared by its
    /// clones.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.shared
            .hierarchy
            .get_or_init(|| self.spline().quad_hierarchy(&NURBS_SURFACE_LIMITS))
    }

    /// The surface's hierarchy, where it has been built.
    pub(crate) fn built_hierarchy(&self) -> Option<&SurfaceHierarchy> {
        self.shared.hierarchy.get()
    }

    /// Each Bézier patch's second-derivative bounds, [`SplineSurface::second_bounds`], built the
    /// first time they are asked for and shared by its clones.
    pub fn patch_bounds(&self) -> &[PatchBounds] {
        self.shared
            .bounds
            .get_or_init(|| self.spline().second_bounds())
    }

    /// The edges that collapse to a point within the surface's tolerance.
    pub(in crate::geometry) fn degenerate_edges(&self) -> &DegenerateEdges {
        self.shared
            .degenerate_edges
            .get_or_init(|| self.spline().degenerate_edges_within(self.tolerance()))
    }

    /// The nearest point to `p` that Newton steps reach from `hint`, wrapped or clamped into the
    /// domain, to `tolerance` as given, stepping off the collapsed edges; no other leaf is looked
    /// at.
    pub fn newton_steps(&self, p: &Point3, hint: Point2, tolerance: f64) -> SurfaceProjection {
        search::newton(
            self,
            p,
            self.spline().constrain(hint),
            ProjectionStop::Stored(tolerance),
        )
    }

    /// [`SplineSurface::stationary_boxes`], with what [`StationaryEquations::NormalAlong`] is made
    /// from worked out the first time it is asked for, for any direction.
    pub(in crate::geometry) fn stationary_boxes(
        &self,
        equations: StationaryEquations,
        lo: Point2,
        hi: Point2,
    ) -> StationaryBoxes {
        let StationaryEquations::NormalAlong(d) = equations else {
            return self.spline().stationary_boxes(equations, lo, hi);
        };
        let turns = || {
            self.shared
                .normal_turns
                .get_or_init(|| self.spline().normal_turns())
                .as_slice()
        };
        normal_along_boxes(turns, d, lo, hi)
    }

    /// The periods along `u` and `v`, where the surface is closed that way.
    pub fn periods(&self) -> [Option<f64>; 2] {
        let (min, max) = self.spline().domain();
        [
            self.spline().u_knots().is_closed().then_some(max.x - min.x),
            self.spline().v_knots().is_closed().then_some(max.y - min.y),
        ]
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        self.spline().point(uv.0)
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.spline().point_and_derivatives(uv.0).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        self.spline().point_and_derivatives(uv.0)
    }

    /// Tries one seed at the requested accuracy. Another patch that could be nearer leaves the
    /// search unsettled.
    pub(in crate::geometry) fn project_near_for(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: crate::geometry::ProjectionRequest,
    ) -> Result<UVmm, crate::geometry::ProjectError> {
        let seed = hint
            .map(|uv| uv.0)
            .or_else(|| self.hierarchy().first(p, |_| true).map(|(_, seed)| seed))
            .ok_or(crate::geometry::ProjectError::Unsettled)?;
        let found = search::near_with_stop(
            self,
            p,
            seed,
            crate::nurbs::ProjectionStop::Requested(request),
        )
        .map_err(|_| crate::geometry::ProjectError::Unsettled)?;
        let uv = UVmm(found.uv);
        Ok(hint.map_or(uv, |h| uv.nearest_period(h, self.periods())))
    }

    /// The nearest point Newton iteration reaches from `hint`, without searching the rest of the
    /// surface.
    pub(super) fn refine_from(&self, p: &Point3, hint: UVmm, tolerance: f64) -> UVmm {
        match search::nurbs_near(self, p, hint.0, tolerance) {
            Ok(found) | Err(found) => UVmm(found.uv),
        }
    }

    /// The nearest point Newton iteration reaches from `hint`, unless the nearest point over the
    /// whole surface is nearer: by any amount beside it in the parameters, and by [`FAR_NEARER`] of
    /// its distance elsewhere. The point from `hint` is taken alone where it settles at a minimum
    /// that no other part of the surface could beat by more than the tolerance.
    fn nearest_from(
        &self,
        p: &Point3,
        hint: Point2,
        tolerance: f64,
        limit: usize,
    ) -> Result<Point2, crate::geometry::ProjectError> {
        let local = match search::nurbs_near(self, p, hint, tolerance) {
            Ok(local) => return Ok(local.uv),
            Err(local) => local,
        };
        let found = search::nurbs_nearest(self, p, tolerance, limit)?;
        // Measured in the parameters, which are scaled to about a millimetre each: two points a
        // little apart in space can be across a surface's parameters from each other near a side
        // that nearly collapses, and only the one beside the hint follows on from it.
        let beside = (found.uv - local.uv).length() <= BESIDE * local.distance;
        let needed = match beside {
            true => local.distance,
            false => local.distance * (1. - FAR_NEARER),
        };
        Ok(match found.distance < needed || local.distance.is_nan() {
            true => found.uv,
            false => local.uv,
        })
    }

    /// Where the nearest point is on an edge of the surface that collapses to a point within the
    /// larger of `tolerance` and the surface's own, every value of the parameter along that edge
    /// is equally near, so the hint's is kept. Fails where a search examines more than `limit`
    /// parts of the surface.
    pub(super) fn project(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        tolerance: f64,
        limit: usize,
    ) -> Result<UVmm, crate::geometry::ProjectError> {
        let Some(hint) = hint else {
            return Ok(UVmm(search::nurbs_nearest(self, p, tolerance, limit)?.uv));
        };
        let mut uv = self.nearest_from(p, hint.0, tolerance, limit)?;
        let (min, max) = self.spline().domain();
        let near =
            |at: f64, axis: usize, end: f64| (at - end).abs() <= 1e-9 * (max[axis] - min[axis]);
        if !(0..2).any(|axis| near(uv[axis], axis, min[axis]) || near(uv[axis], axis, max[axis])) {
            return Ok(UVmm(uv));
        }
        let edges = self
            .spline()
            .degenerate_edges_within(tolerance.max(self.tolerance()));
        for (axis, ends) in [(0, edges.u), (1, edges.v)] {
            if ends
                .into_iter()
                .flatten()
                .any(|end| near(uv[axis], axis, end))
            {
                uv[1 - axis] = hint.0[1 - axis];
            }
        }
        Ok(UVmm(uv))
    }
}

impl CanalRecord {
    fn check(&self) -> Result<(), GeometryError> {
        let points = [
            self.origin,
            self.along,
            self.centre,
            self.contacts[0],
            self.contacts[1],
        ];
        let numbers = self.pieces.iter().flat_map(|p| {
            [p.from, p.to, p.start]
                .into_iter()
                .chain(p.coefficients.iter().copied())
        });
        let finite = points.iter().all(|v| v.is_finite()) && numbers.clone().all(f64::is_finite);
        let unit = [self.along, self.contacts[0], self.contacts[1]]
            .iter()
            .all(|v| (v.length() - 1.).abs() <= golf_spaces::rounding::of(1.));
        let runs_on = self.pieces.windows(2).all(|w| w[0].to == w[1].from);
        let filled = !self.pieces.is_empty()
            && self
                .pieces
                .iter()
                .all(|p| p.to > p.from && !p.coefficients.is_empty());
        match finite && unit && runs_on && filled {
            true => Ok(()),
            false => Err(GeometryError::CanalRecord),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::KnotVector;
    use crate::nurbs::test_surfaces::bowl;
    use crate::nurbs::test_surfaces::nearly_a_cone;
    use crate::nurbs::test_surfaces::tube;

    #[test]
    fn a_collapsed_patch_projects_onto_its_curve() {
        let row = [
            Point3::ZERO,
            Point3::new(0.5, 0., 0.),
            Point3::new(1., 1., 0.),
        ];
        let surface = NurbsSurface::new(
            SplineSurface::new(
                KnotVector::bezier(1).expect("linear knots"),
                KnotVector::bezier(2).expect("quadratic knots"),
                [row, row].concat(),
                None,
            )
            .expect("a collapsed quadratic patch"),
        );
        const ROUNDING: f64 = 1e-6;
        for expected in [Point3::ZERO, Point3::new(0.5, 0.25, 0.)] {
            let p = expected + Vector3::Z;
            let found = surface
                .project(&p, None, 0., crate::geometry::SEARCH_LIMIT)
                .expect("the search ends within its limit");
            assert!((surface.point(found) - expected).length() <= ROUNDING);
        }
    }

    /// A sheet whose side at `v = 1` bows out and back, with its ends 0.02 apart, and a point just
    /// past them, a little nearer the end at the highest `u`.
    fn pinched() -> (NurbsSurface, Isometry<3>) {
        let sheet = SplineSurface::new(
            KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("valid"),
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            vec![
                Point3::new(-1., 0., 0.),
                Point3::new(-0.01, 1., 0.),
                Point3::new(0., 0., 2.),
                Point3::new(0., 1., 1.),
                Point3::new(1., 0., 0.),
                Point3::new(0.01, 1., 0.),
            ],
            None,
        )
        .expect("a degree 2 by 1 patch with matching knots is valid");
        NurbsSurface::standardised(sheet).expect("the sheet has size")
    }

    #[test]
    fn a_point_past_a_pinch_stays_beside_the_hint() {
        const EXPECTED_HINTED: UVmm = UVmm(Point2::new(0., 1.4071602609511114));
        const EXPECTED_ANYWHERE: UVmm = UVmm(Point2::new(2.957885715089194, 1.4071602609511114));
        let (sheet, placed) = pinched();
        let local = |p: Point3| placed.inverse_transform_point(p);
        let hint = sheet
            .project(
                &local(Point3::new(-0.01, 1., 0.)),
                None,
                0.,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        let past = local(Point3::new(0.002, 1.05, -0.01));
        assert_eq!(
            sheet
                .project(&past, Some(hint), 0., crate::geometry::SEARCH_LIMIT)
                .expect("the search ends within its limit"),
            EXPECTED_HINTED
        );
        assert_eq!(
            sheet
                .project(&past, None, 0., crate::geometry::SEARCH_LIMIT)
                .expect("the search ends within its limit"),
            EXPECTED_ANYWHERE
        );
    }

    /// The sheet `(u, v, u²)` for `u` in -2..2 and `v` in 0..1, standardised.
    fn parabolic() -> (NurbsSurface, Isometry<3>) {
        let sheet = SplineSurface::new(
            KnotVector::new(vec![-2., -2., -2., 2., 2., 2.], 2, false).expect("valid"),
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            vec![
                Point3::new(-2., 0., 4.),
                Point3::new(-2., 1., 4.),
                Point3::new(0., 0., -4.),
                Point3::new(0., 1., -4.),
                Point3::new(2., 0., 4.),
                Point3::new(2., 1., 4.),
            ],
            None,
        )
        .expect("a degree 2 by 1 patch with matching knots is valid");
        NurbsSurface::standardised(sheet).expect("the sheet has size")
    }

    /// The tolerance a point is projected to in these tests: an edge's, as STEP files give.
    const POINT_TOLERANCE: f64 = 1e-5;

    #[test]
    fn a_point_off_the_sheet_near_the_hint_lands_where_the_whole_search_does() {
        let (sheet, placed) = parabolic();
        let local = |p: Point3| placed.inverse_transform_point(p);
        // A millimetre off the sheet, beside (0.5, 0.5, 0.25), on the side away from its axis.
        let normal = golf_spaces::Vector3::new(-1., 0., 1.).normalize();
        let p = local(Point3::new(0.5, 0.5, 0.25) + normal * 1e-3);
        let near = sheet
            .project(
                &local(Point3::new(0.45, 0.5, 0.2025)),
                None,
                0.,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        let hinted = sheet
            .project(
                &p,
                Some(near),
                POINT_TOLERANCE,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        let anywhere = sheet
            .project(&p, None, 0., crate::geometry::SEARCH_LIMIT)
            .expect("the search ends within its limit");
        let foot = |uv: UVmm| sheet.point(uv);
        assert!((foot(hinted) - foot(anywhere)).length() <= POINT_TOLERANCE);
    }

    #[test]
    fn fine_projection_visits_a_competing_surface_leaf() {
        let (sheet, placed) = parabolic();
        let hint = sheet
            .project(
                &placed.inverse_transform_point(Point3::new(1., 0.5, 1.)),
                None,
                0.,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        let coarse = crate::geometry::Surface::from(NurbsSurface::with_tolerance(
            sheet.spline().clone(),
            4.,
        ));
        let query = placed.inverse_transform_point(Point3::new(-1.5, 0.5, 2.25));
        let old = coarse.project(&query, Some(hint)).expect("valid hint");
        assert!((coarse.point(old) - query).length() > 1.);
        const NEED: f64 = 1e-8;
        let uv = coarse
            .project_for(
                &query,
                Some(hint),
                crate::geometry::ProjectionRequest::Foot(NEED),
            )
            .expect("regular sheet");
        assert!((coarse.point(uv) - query).length() <= NEED);
    }

    #[test]
    fn request_order_preserves_a_short_edge() {
        const WIDTH: f64 = 0.001;
        for needs in [[0.1, 1e-9], [1e-9, 0.1]] {
            let raw = SplineSurface::new(
                KnotVector::bezier(1).expect("linear knots"),
                KnotVector::bezier(1).expect("linear knots"),
                vec![
                    Point3::ZERO,
                    WIDTH * Point3::Y,
                    Point3::X,
                    Point3::X + Point3::Y,
                ],
                None,
            )
            .expect("bilinear patch");
            let nurbs = NurbsSurface::new(raw);
            let surface = crate::geometry::Surface::from(nurbs.clone());
            let expected = UVmm::new(0., 0.75);
            let query = surface.point(expected);
            for need in needs {
                let found = surface
                    .project_for(
                        &query,
                        Some(UVmm::new(0., 0.25)),
                        crate::geometry::ProjectionRequest::Foot(need),
                    )
                    .expect("regular short edge");
                assert!((surface.point(found) - query).length() <= need);
                assert_eq!(
                    nurbs.degenerate_edges(),
                    &crate::nurbs::DegenerateEdges::NONE
                );
            }
        }
    }

    #[test]
    fn a_hint_that_settles_on_the_point_leaves_the_hierarchy_unbuilt() {
        let surface = NurbsSurface::new(
            SplineSurface::new(
                KnotVector::bezier(1).expect("linear u knots"),
                KnotVector::bezier(1).expect("linear v knots"),
                vec![Point3::ZERO, Point3::Y, Point3::X, Point3::X + Point3::Y],
                None,
            )
            .expect("a planar patch"),
        );
        let hint = UVmm(Point2::splat(0.5));
        let found = surface
            .project(
                &Point3::new(0.5, 0.5, 0.),
                Some(hint),
                0.,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        assert_eq!(found, hint);
        assert!(surface.built_hierarchy().is_none());
    }

    #[test]
    fn a_hint_at_a_further_nearest_point_still_finds_the_nearer() {
        let (sheet, placed) = parabolic();
        let local = |p: Point3| placed.inverse_transform_point(p);
        // On the sheet at u = -1.5. From u = 1 the line to it is normal to the sheet, and the
        // distance is least there along the sheet: a nearest point, but not the nearest.
        let p = local(Point3::new(-1.5, 0.5, 2.25));
        let further = sheet
            .project(
                &local(Point3::new(1., 0.5, 1.)),
                None,
                0.,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        let found = sheet
            .project(
                &p,
                Some(further),
                POINT_TOLERANCE,
                crate::geometry::SEARCH_LIMIT,
            )
            .expect("the search ends within its limit");
        assert!((sheet.point(found) - p).length() <= POINT_TOLERANCE);
    }

    #[test]
    fn clones_share_preparation_built_before_or_after_cloning() {
        let linear = || KnotVector::bezier(1).expect("linear knots");
        let net = [(0., 0., 0.), (0., 1., 0.), (1., 0., 0.), (1., 1., 1.)]
            .map(|(x, y, z)| Point3::new(x, y, z))
            .to_vec();
        let record = CanalRecord {
            origin: Point3::ZERO,
            along: Vector3::X,
            centre: Vector3::ZERO,
            contacts: [Vector3::Y, Vector3::Z],
            pieces: vec![CanalPiece {
                from: 0.,
                to: 1.,
                start: 0.,
                coefficients: vec![1.],
            }],
        };
        let surface = NurbsSurface::with_canal(
            SplineSurface::new(linear(), linear(), net, None).expect("a 2 by 2 net"),
            record.clone(),
        )
        .expect("a valid record");
        let surface_before = surface.clone();
        assert!(surface.built_hierarchy().is_none());
        assert!(surface.shared.bounds.get().is_none());
        let surface_leaves = surface.hierarchy().len();
        assert!(surface.built_hierarchy().is_some());
        assert_eq!(surface.patch_bounds(), surface.spline().second_bounds());
        [surface_before, surface.clone()]
            .into_iter()
            .for_each(|other| {
                assert!(std::ptr::eq(surface.spline(), other.spline()));
                assert!(std::ptr::eq(surface.hierarchy(), other.hierarchy()));
                assert!(std::ptr::eq(
                    surface.degenerate_edges(),
                    other.degenerate_edges()
                ));
                assert!(std::ptr::eq(surface.patch_bounds(), other.patch_bounds()));
                assert_eq!(other.hierarchy().len(), surface_leaves);
                assert_eq!(other.canal(), Some(&record));
            });
    }

    #[test]
    fn newton_steps_take_a_hint_outside_the_domain_into_it() {
        let tube = NurbsSurface::new(tube());
        let p = tube.point(UVmm::new(0.5, 0.25));
        let tolerance = crate::nurbs::DEFAULT_TOLERANCE;
        let outside = Point2::new(2.2, 1.75);
        let found = tube.newton_steps(&p, outside, tolerance);
        assert_eq!(
            found,
            tube.newton_steps(&p, tube.spline().constrain(outside), tolerance)
        );
        assert!(found.distance <= tolerance, "{found:?}");
    }

    /// The edge collapsed to the cone's apex.
    const APEX: DegenerateEdges = DegenerateEdges {
        u: [Some(0.), None],
        v: [None, None],
    };

    #[test]
    fn a_cone_apex_is_a_degenerate_edge() {
        assert_eq!(
            *NurbsSurface::new(nearly_a_cone(Vector3::ZERO)).degenerate_edges(),
            APEX
        );
    }

    /// The apex is kept as collapsed only within the tolerance the surface is given.
    #[test]
    fn an_apex_written_apart_is_a_pole_within_the_tolerance() {
        let surface = nearly_a_cone(Vector3::new(1e-7, 0., 0.));
        assert_eq!(
            *NurbsSurface::with_tolerance(surface.clone(), 1.2e-7).degenerate_edges(),
            APEX
        );
        assert_eq!(
            *NurbsSurface::new(surface).degenerate_edges(),
            DegenerateEdges::NONE
        );
    }

    /// The cone's points have no negative coordinate, so a point with no positive one is nearest
    /// the apex, the side `u = 0`, where every `v` is the same point: a projection with a hint
    /// lands within the surface's tolerance, 1e-15, of it and keeps the hint's `v`.
    #[test]
    fn points_behind_a_cone_apex_project_to_it_keeping_the_hint_s_v() {
        let cone = NurbsSurface::with_tolerance(nearly_a_cone(Vector3::ZERO), 1e-15);
        let behind = [
            Point3::ZERO,
            Point3::new(-0.1, -0.2, -0.3),
            Point3::new(-0.5, 0., -0.5),
            Point3::new(0., 0., -1.),
        ];
        for k in 0..=20 {
            let v = k as f64 / 20.;
            for p in behind {
                let found = cone
                    .project(
                        &p,
                        Some(UVmm::new(0.25, v)),
                        0.,
                        crate::geometry::SEARCH_LIMIT,
                    )
                    .expect("the search ends within its limit");
                assert_eq!(found.v(), v, "{p:?} came back at {found:?}");
                assert!(
                    cone.point(found).length() <= cone.tolerance(),
                    "{p:?} came back at {found:?}"
                );
            }
        }
    }

    /// The apex written apart by more than the surface's own tolerance is a side `u = 0` with a
    /// lowest point, which a projection to that tolerance finds; to a tolerance the side collapses
    /// within, the projection keeps the hint's `v`.
    #[test]
    fn a_projection_to_a_tolerance_an_apex_collapses_within_keeps_the_hint_s_v() {
        let cone = NurbsSurface::new(nearly_a_cone(Vector3::new(0., 0., -1e-7)));
        let p = Point3::new(0., 0., -1.);
        let hint = UVmm::new(0.25, 0.2);
        let project = |tolerance: f64| {
            cone.project(&p, Some(hint), tolerance, crate::geometry::SEARCH_LIMIT)
                .expect("the search ends within its limit")
        };
        // The side `u = 0` is symmetric about `v = 0.5`, where it is lowest, so nearest `p`. The
        // projection comes within the surface's tolerance of that point: the side's speed is zero
        // there, so the tolerance bounds the point, not `v`. The hint's point is about 1.6e-8
        // higher, well past the tolerance.
        let stored = project(0.);
        assert_eq!(stored.u(), 0., "{stored:?}");
        let lowest = cone.point(UVmm::new(0., 0.5));
        assert!(
            cone.point(stored).distance(lowest) <= cone.tolerance(),
            "{stored:?}"
        );
        assert_eq!(project(1e-6), UVmm::new(0., hint.v()));
    }

    #[test]
    fn the_kept_normal_turns_give_the_spline_s_boxes_for_any_direction() {
        let surface = NurbsSurface::new(bowl());
        for d in [Vector3::Z, Vector3::new(1., 2., 2.) / 3.] {
            let equations = StationaryEquations::NormalAlong(d);
            assert_eq!(
                surface.stationary_boxes(equations, Point2::ZERO, Point2::ONE),
                bowl().stationary_boxes(equations, Point2::ZERO, Point2::ONE)
            );
        }
    }

    #[test]
    fn a_rectangle_with_no_inside_gives_no_boxes_without_working_out_the_normal_turns() {
        let surface = NurbsSurface::new(bowl());
        let equations = StationaryEquations::NormalAlong(Vector3::Z);
        let boxes = surface.stationary_boxes(equations, Point2::ONE, Point2::ZERO);
        assert_eq!(boxes, StationaryBoxes::default());
        assert!(surface.shared.normal_turns.get().is_none());
    }
}
