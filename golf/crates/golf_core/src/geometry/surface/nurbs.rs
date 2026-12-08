/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::search;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::UVmm;
use crate::nurbs::IndexedSurface;
use crate::nurbs::PatchBounds;
use crate::nurbs::SurfaceHierarchy;

/// A NURBS surface whose knots are its `u` and `v`.
#[derive(Clone, Debug)]
pub struct NurbsSurface {
    surface: IndexedSurface,
    /// The balls the surface was built from, as their envelope or as the ruled surface between
    /// their contacts, where it was built from balls.
    canal: Option<Arc<CanalRecord>>,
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
    pub fn standardised(
        surface: crate::nurbs::NurbsSurface,
    ) -> Result<(Self, Isometry<3>), GeometryError> {
        let (by_length, _) = surface.parameterized_by_length()?;
        let (centred, translation) = by_length.recentred()?;
        let back = Isometry3::from_translation(-translation);
        Ok((
            Self {
                surface: IndexedSurface::new(centred),
                canal: None,
            },
            back,
        ))
    }

    /// `surface` as it is, its knots its `u` and `v`.
    pub fn new(surface: crate::nurbs::NurbsSurface) -> Self {
        Self {
            surface: IndexedSurface::new(surface),
            canal: None,
        }
    }

    /// `surface` as it is, recorded as the canal of `canal`'s balls, which the caller has built it
    /// as. Refuses a record whose numbers are not finite, whose directions are not unit, or whose
    /// pieces have no radius, are empty or do not run on from each other.
    pub fn with_canal(
        surface: crate::nurbs::NurbsSurface,
        canal: CanalRecord,
    ) -> Result<Self, GeometryError> {
        canal.check()?;
        Ok(Self {
            surface: IndexedSurface::new(surface),
            canal: Some(Arc::new(canal)),
        })
    }

    /// The balls the surface was built from, where it holds a record of them.
    pub fn canal(&self) -> Option<&CanalRecord> {
        self.canal.as_deref()
    }

    /// Whether the surface, holding a canal record, is the ruled surface between the contacts of
    /// its balls, of degree one in `v`, rather than their envelope.
    pub fn chords(&self) -> bool {
        self.canal.is_some() && self.surface.v_knots().degree() == 1
    }

    /// The [`NurbsSurface`](crate::nurbs::NurbsSurface) this surface holds; its parameters are this
    /// surface's `u` and `v`.
    pub fn nurbs(&self) -> &crate::nurbs::NurbsSurface {
        &self.surface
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
            (self.surface.isocurve_v(start.y), start.x, velocity.x)
        } else if velocity.x.abs() <= super::loft::ACROSS * velocity.y.abs() {
            (self.surface.isocurve_u(start.x), start.y, velocity.y)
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

    /// The surface's hierarchy, cut to [`crate::nurbs::NURBS_SURFACE_LIMITS`], built the first time
    /// it is asked for and shared by its clones.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.surface.hierarchy()
    }

    pub(super) fn indexed(&self) -> &IndexedSurface {
        &self.surface
    }

    /// Each Bézier patch's second-derivative bounds.
    pub fn patch_bounds(&self) -> &[PatchBounds] {
        self.surface.patch_bounds()
    }

    /// The periods along `u` and `v`, where the surface is closed that way.
    pub fn periods(&self) -> [Option<f64>; 2] {
        let (min, max) = self.surface.domain();
        [
            self.surface.u_knots().is_closed().then_some(max.x - min.x),
            self.surface.v_knots().is_closed().then_some(max.y - min.y),
        ]
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        self.surface.point(uv.0)
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.surface.point_and_derivatives(uv.0).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        self.surface.point_and_derivatives(uv.0)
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
            &self.surface,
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
        match search::nurbs_near(&self.surface, p, hint.0, tolerance) {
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
        let local = match search::nurbs_near(&self.surface, p, hint, tolerance) {
            Ok(local) => return Ok(local.uv),
            Err(local) => local,
        };
        let found = search::nurbs_nearest(&self.surface, p, tolerance, limit)?;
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
            return Ok(UVmm(
                search::nurbs_nearest(&self.surface, p, tolerance, limit)?.uv,
            ));
        };
        let mut uv = self.nearest_from(p, hint.0, tolerance, limit)?;
        let (min, max) = self.surface.domain();
        let near =
            |at: f64, axis: usize, end: f64| (at - end).abs() <= 1e-9 * (max[axis] - min[axis]);
        if !(0..2).any(|axis| near(uv[axis], axis, min[axis]) || near(uv[axis], axis, max[axis])) {
            return Ok(UVmm(uv));
        }
        let edges = self
            .surface
            .degenerate_edges_within(tolerance.max(self.surface.tolerance()));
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

    #[test]
    fn a_collapsed_patch_projects_onto_its_curve() {
        let row = [
            Point3::ZERO,
            Point3::new(0.5, 0., 0.),
            Point3::new(1., 1., 0.),
        ];
        let surface = NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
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
        let sheet = crate::nurbs::NurbsSurface::new(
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
        let sheet = crate::nurbs::NurbsSurface::new(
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
        let coarse = crate::geometry::Surface::from(NurbsSurface {
            surface: IndexedSurface::with_tolerance(sheet.nurbs().clone(), 4.),
            canal: None,
        });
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
            let raw = crate::nurbs::NurbsSurface::new(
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
                    nurbs.indexed().degenerate_edges(),
                    &crate::nurbs::DegenerateEdges::NONE
                );
            }
        }
    }

    #[test]
    fn a_hint_that_settles_on_the_point_leaves_the_hierarchy_unbuilt() {
        let surface = NurbsSurface::new(
            crate::nurbs::NurbsSurface::new(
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
        assert!(surface.indexed().built_hierarchy().is_none());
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
}
