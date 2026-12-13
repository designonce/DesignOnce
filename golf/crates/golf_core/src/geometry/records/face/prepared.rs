/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What is computed for a face together with its domain: the domain, its bindings to the face's
//! records, and each coedge's precision values.

use std::sync::Arc;

use crate::geometry::AccessError;
use crate::geometry::DomainBindings;
use crate::geometry::DomainError;
use crate::geometry::Face;
use crate::geometry::FaceDomain;
use crate::geometry::precision::CoedgePrecision;

/// A face's domain and what is made with it or cheaply from it, computed together by
/// [`FacePrepared::of`]. A part keeps one for each of its faces from when it installs the face.
#[derive(Clone, Debug)]
pub struct FacePrepared {
    /// The domain and what is made from it, or why the domain could not be made.
    pub geometry: Result<PreparedGeometry, DomainError>,
    /// Each coedge's precision values, one row for each of the record's loops and one value for
    /// each coedge of it, in the record's order. Made even where the domain could not be.
    pub precision: Arc<[Vec<CoedgePrecision>]>,
}

/// A face's domain, with its bindings.
#[derive(Clone, Debug)]
pub struct PreparedGeometry {
    /// The face's domain.
    pub domain: Arc<FaceDomain>,
    /// The domain's edges and vertices bound to the face's records. An error where a record the
    /// domain names is not among the face's.
    pub bindings: Result<Arc<DomainBindings>, AccessError>,
}

impl FacePrepared {
    /// The values of `face`, computed from its record alone.
    pub fn of(face: &Face) -> Self {
        let mut fits = Vec::new();
        let domain = crate::geometry::domain::inputs::compute_domain_and_fits(face, &mut fits);
        let precision = crate::geometry::domain::inputs::face_precision(face, &fits);
        Self {
            geometry: domain.and_then(|domain| PreparedGeometry::of(face, Arc::new(domain))),
            precision: precision.into(),
        }
    }

    /// These values for the face that replaces the face they were made for, bound to the records
    /// `edge` and `vertex` give for the keys they were bound to. `None` where a record has no
    /// replacement, or for an error.
    pub(crate) fn rebind(
        &self,
        edge: impl Fn(crate::geometry::EdgeKey) -> Option<crate::geometry::EdgeHandle>,
        vertex: impl Fn(crate::geometry::VertexKey) -> Option<crate::geometry::VertexHandle>,
    ) -> Option<Self> {
        let geometry = self.geometry.as_ref().ok()?;
        let previous = geometry.bindings.as_ref().ok().map(Arc::as_ref);
        let bindings = DomainBindings::rebind(&geometry.domain, previous, edge, vertex).ok()?;
        Some(self.with_bindings(geometry, bindings))
    }

    /// The values carried to `new`, which replaces `old` with the same domain inputs, bound through
    /// the one-to-one correspondence of their coedges. `None` where the inputs differ or the
    /// coedges do not correspond.
    pub(crate) fn for_replacement(&self, old: &Face, new: &Face) -> Option<Self> {
        if !old.same_bounds_inputs(new) {
            return None;
        }
        let geometry = self.geometry.as_ref().ok()?;
        let previous = geometry.bindings.as_ref().ok().map(Arc::as_ref);
        let bindings =
            DomainBindings::for_replacement(old, new, &geometry.domain, previous).ok()?;
        Some(self.with_bindings(geometry, bindings))
    }

    fn with_bindings(&self, geometry: &PreparedGeometry, bindings: DomainBindings) -> Self {
        Self {
            geometry: Ok(PreparedGeometry {
                domain: geometry.domain.clone(),
                bindings: Ok(Arc::new(bindings)),
            }),
            precision: self.precision.clone(),
        }
    }

    /// The domain, or why it could not be made.
    pub fn domain(&self) -> Result<&Arc<FaceDomain>, &DomainError> {
        self.geometry.as_ref().map(|geometry| &geometry.domain)
    }

    /// Whether the domain names the face's own edges and vertices by their keys, as one made for
    /// the face does. A domain carried from a face this face replaced can name that face's.
    pub(crate) fn names_own_records(&self) -> bool {
        let Ok(PreparedGeometry {
            bindings: Ok(bindings),
            ..
        }) = &self.geometry
        else {
            return false;
        };
        bindings
            .edges
            .iter()
            .all(|(&id, edge)| edge.key == crate::geometry::edge_key(id))
            && bindings
                .vertices
                .iter()
                .all(|(&id, vertex)| vertex.key == crate::geometry::vertex_key(id))
    }

    /// The approximations and repairs behind a parametric domain; empty for any other.
    pub(crate) fn report(&self) -> golf_spaces::Record {
        match self.domain().map(Arc::as_ref) {
            Ok(FaceDomain::Parametric(domain)) => domain.report.record.clone(),
            _ => golf_spaces::Record::default(),
        }
    }
}

impl PreparedGeometry {
    /// `domain` bound to `face`'s records. A domain of facets on a surface that is not a mesh is
    /// refused.
    fn of(face: &Face, domain: Arc<FaceDomain>) -> Result<Self, DomainError> {
        if let FaceDomain::Facets(_) = domain.as_ref()
            && !matches!(
                face.surface_local().geometry.as_ref(),
                crate::geometry::Surface::Mesh(_)
            )
        {
            return Err(DomainError::FacetsOffMesh);
        }
        let bindings = DomainBindings::for_face(&domain, face).map(Arc::new);
        Ok(Self { domain, bindings })
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector2;

    use super::*;
    use crate::geometry::Coedge;
    use crate::geometry::Curve;
    use crate::geometry::Edge;
    use crate::geometry::Handle;
    use crate::geometry::Line;
    use crate::geometry::Pcurve;
    use crate::geometry::Placed;
    use crate::geometry::Plane;
    use crate::geometry::StoredCurve;
    use crate::geometry::Surface;
    use crate::geometry::Umm;
    use crate::geometry::Vertex;

    /// The furthest a measured value may be from its closed form through rounding and the
    /// precision the fit's samples are projected to.
    const NEAR: f64 = 1e-9;
    /// How far above the plane the raised edge runs.
    const HEIGHT: f64 = 1e-4;

    fn vertex(n: u32, point: Point3) -> crate::geometry::VertexHandle {
        Handle::new(
            crate::geometry::VertexKey::from_parts(n, 1).expect("a nonzero key"),
            Arc::new(Vertex {
                point_local: point,
                tolerance: crate::geometry::BASE_TOLERANCE,
                maximum: false,
            }),
        )
    }

    /// A line edge with key `n` from `a` to `b`, covering `range` of the line through them, at
    /// `tolerance`.
    fn edge(
        n: u32,
        a: &crate::geometry::VertexHandle,
        b: &crate::geometry::VertexHandle,
        range: Option<(f64, f64)>,
        tolerance: f64,
    ) -> crate::geometry::EdgeHandle {
        let (line, placement) =
            Line::between(&a.point_local, &b.point_local).expect("the ends are apart");
        let line = Curve::Line(line);
        let span = line.span();
        let curve = Handle::new(
            crate::geometry::CurveKey::from_parts(n, 1).expect("a nonzero key"),
            Arc::new(StoredCurve::Free(Arc::new(line))),
        );
        let (from, to) = range.unwrap_or((0., span));
        Handle::new(
            crate::geometry::EdgeKey::from_parts(n, 1).expect("a nonzero key"),
            Arc::new(Edge::new(
                curve,
                golf_spaces::Rigid::new(placement).expect("valid test placement"),
                (Umm(from), Umm(to)),
                [a.clone(), b.clone()],
                tolerance,
                false,
            )),
        )
    }

    /// A face on the plane z = 0 bounded by `loops`.
    fn face(loops: Vec<Vec<Coedge<crate::geometry::EdgeHandle>>>) -> Face {
        Face::new(
            Handle::new(
                crate::geometry::SurfaceKey::from_parts(1, 1).expect("a nonzero key"),
                Arc::new(Surface::Plane(Plane)),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            loops,
            crate::geometry::BASE_TOLERANCE,
        )
    }

    /// The unit square's corners on the plane, the first `lift` of them raised `HEIGHT` above it.
    fn corners(lift: usize) -> [crate::geometry::VertexHandle; 4] {
        let at = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
        core::array::from_fn(|k| {
            let z = if k < lift { HEIGHT } else { 0. };
            vertex(k as u32 + 1, Point3::new(at[k].0, at[k].1, z))
        })
    }

    /// The square's four edges, the first at `tolerance`.
    fn square(
        corners: &[crate::geometry::VertexHandle; 4],
        tolerance: f64,
    ) -> Vec<crate::geometry::EdgeHandle> {
        (0..4)
            .map(|k| {
                let tolerance = if k == 0 {
                    tolerance
                } else {
                    crate::geometry::BASE_TOLERANCE
                };
                edge(
                    k as u32 + 1,
                    &corners[k],
                    &corners[(k + 1) % 4],
                    None,
                    tolerance,
                )
            })
            .collect()
    }

    fn uses(edges: &[crate::geometry::EdgeHandle]) -> Vec<Coedge<crate::geometry::EdgeHandle>> {
        edges
            .iter()
            .map(|e| Coedge::new(e.clone(), false))
            .collect()
    }

    fn near(value: Option<f64>, expected: f64) -> bool {
        value.is_some_and(|value| (value - expected).abs() <= NEAR)
    }

    #[test]
    fn a_fitted_coedge_over_its_whole_curve_takes_its_gap_from_the_fit() {
        let corners = corners(2);
        let edges = square(&corners, 1e-3);
        let prepared = FacePrepared::of(&face(vec![uses(&edges)]));
        assert!(prepared.geometry.is_ok(), "{:?}", prepared.geometry.err());
        let raised = prepared.precision[0][0];
        assert!(raised.measured);
        assert!(near(raised.curve_to_surface, HEIGHT), "{raised:?}");
        assert!(near(raised.pcurve_to_curve, HEIGHT), "{raised:?}");
        let measured = crate::geometry::precision::measure_coedge(
            edges[0].curve_local(),
            edges[0].range,
            Placed::borrowing(&Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY),
            None,
        );
        assert!(near(
            raised.curve_to_surface,
            measured.curve_to_surface.expect("measured")
        ));
        let flat = prepared.precision[0][2];
        assert!(near(flat.curve_to_surface, 0.), "{flat:?}");
        assert!(near(flat.pcurve_to_curve, 0.), "{flat:?}");
    }

    #[test]
    fn a_coedge_over_part_of_its_curve_is_measured_over_its_range() {
        const TILT: f64 = 1e-3;
        // A line tilted about the y axis through the origin, rising `TILT` per unit along x, used
        // from x = 0.2 to x = 0.8: furthest from the plane at the range's end.
        let tilted = Isometry3::from_parts(
            golf_spaces::Vector3::ZERO,
            Rotation3::from_axis_angle(golf_spaces::Vector3::Y, -TILT),
        );
        let line = Curve::Line(Line::new(1.).expect("a positive length"));
        let ends = [0.2, 0.8].map(|u| tilted * line.point(Umm(u)));
        let [a, b] = [vertex(1, ends[0]), vertex(2, ends[1])];
        let curve = Handle::new(
            crate::geometry::CurveKey::from_parts(1, 1).expect("a nonzero key"),
            Arc::new(StoredCurve::Free(Arc::new(line))),
        );
        let trimmed = Handle::new(
            crate::geometry::EdgeKey::from_parts(1, 1).expect("a nonzero key"),
            Arc::new(Edge::new(
                curve,
                golf_spaces::Rigid::new(tilted).expect("valid test placement"),
                (Umm(0.2), Umm(0.8)),
                [a.clone(), b.clone()],
                1e-2,
                false,
            )),
        );
        let back = edge(2, &b, &a, None, 1e-2);
        let prepared = FacePrepared::of(&face(vec![uses(&[trimmed, back])]));
        let value = prepared.precision[0][0];
        assert!(value.measured);
        assert!(
            near(value.curve_to_surface, 0.8 * golf_spaces::real::sin(TILT)),
            "{value:?}"
        );
    }

    #[test]
    fn a_supplied_pcurve_off_an_edge_on_the_surface_is_measured_from_it() {
        const ASIDE: f64 = 1e-3;
        let corners = corners(0);
        let edges = square(&corners, crate::geometry::BASE_TOLERANCE);
        let mut coedges = uses(&edges);
        let wrong = Pcurve::new(
            Curve::Line(Line::new(1.).expect("a positive length")),
            golf_spaces::Rigid::new(Isometry2::new(Vector2::new(0., ASIDE), 0.))
                .expect("valid test placement"),
        );
        coedges[0].set_pcurve(Some(Arc::new(wrong)));
        let prepared = FacePrepared::of(&face(vec![coedges]));
        let value = prepared.precision[0][0];
        assert!(near(value.curve_to_surface, 0.), "{value:?}");
        assert!(near(value.pcurve_to_curve, ASIDE), "{value:?}");
    }

    #[test]
    fn a_face_whose_domain_fails_keeps_each_coedge_s_values() {
        // A hole, run clockwise, beside the square rather than inside it.
        let corners = corners(0);
        let outer = square(&corners, crate::geometry::BASE_TOLERANCE);
        let at = [(2., 0.), (2., 1.), (3., 1.), (3., 0.)];
        let hole: [_; 4] =
            core::array::from_fn(|k| vertex(k as u32 + 5, Point3::new(at[k].0, at[k].1, 0.)));
        let hole = (0..4)
            .map(|k| {
                let n = k as u32 + 5;
                edge(
                    n,
                    &hole[k],
                    &hole[(k + 1) % 4],
                    None,
                    crate::geometry::BASE_TOLERANCE,
                )
            })
            .collect::<Vec<_>>();
        let prepared = FacePrepared::of(&face(vec![uses(&outer), uses(&hole)]));
        assert!(
            matches!(prepared.geometry, Err(DomainError::LooseInner(1))),
            "{:?}",
            prepared.geometry.as_ref().err()
        );
        assert_eq!(
            prepared.precision.iter().map(Vec::len).collect::<Vec<_>>(),
            [4, 4]
        );
        for value in prepared.precision.iter().flatten() {
            assert!(value.measured);
            assert!(near(value.curve_to_surface, 0.), "{value:?}");
            assert!(near(value.pcurve_to_curve, 0.), "{value:?}");
        }
    }

    #[test]
    fn each_use_of_a_seam_has_its_own_values() {
        // A cylinder's side between two circles, cut along a line from the bottom circle's start to
        // the top one's, used up and down.
        const RADIUS: f64 = 2.;
        const HEIGHT: f64 = 3.;
        let [bottom, top] = [0., HEIGHT].map(|z| Point3::new(RADIUS, 0., z));
        let (low, high) = (vertex(1, bottom), vertex(2, top));
        let circle = |n: u32, end: &crate::geometry::VertexHandle, z: f64| {
            let curve =
                Curve::Circle(crate::geometry::Circle::full(RADIUS).expect("a positive radius"));
            let span = curve.span();
            Handle::new(
                crate::geometry::EdgeKey::from_parts(n, 1).expect("a nonzero key"),
                Arc::new(Edge::new(
                    Handle::new(
                        crate::geometry::CurveKey::from_parts(n, 1).expect("a nonzero key"),
                        Arc::new(StoredCurve::Free(Arc::new(curve))),
                    ),
                    golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                        .expect("valid test placement"),
                    (Umm(0.), Umm(span)),
                    [end.clone(), end.clone()],
                    crate::geometry::BASE_TOLERANCE,
                    false,
                )),
            )
        };
        let seam = edge(3, &low, &high, None, crate::geometry::BASE_TOLERANCE);
        let loops = vec![vec![
            Coedge::new(circle(1, &low, 0.), false),
            Coedge::new(seam.clone(), false),
            Coedge::new(circle(2, &high, HEIGHT), true),
            Coedge::new(seam, true),
        ]];
        let face = Face::new(
            Handle::new(
                crate::geometry::SurfaceKey::from_parts(1, 1).expect("a nonzero key"),
                Arc::new(Surface::Cylinder(
                    crate::geometry::Cylinder::new(RADIUS).expect("a positive radius"),
                )),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            loops,
            crate::geometry::BASE_TOLERANCE,
        );
        let prepared = FacePrepared::of(&face);
        let geometry = prepared.geometry.as_ref().expect("the side closes");
        let FaceDomain::Parametric(domain) = geometry.domain.as_ref() else {
            panic!("the side is parametric");
        };
        assert_eq!(domain.report.seams.len(), 1);
        assert_eq!(prepared.precision.len(), 1);
        assert_eq!(prepared.precision[0].len(), 4);
        for value in &prepared.precision[0] {
            assert!(value.measured);
            assert!(near(value.curve_to_surface, 0.), "{value:?}");
            assert!(near(value.pcurve_to_curve, 0.), "{value:?}");
        }
    }

    #[test]
    fn values_made_again_from_the_record_are_the_same() {
        let corners = corners(2);
        let face = face(vec![uses(&square(&corners, 1e-3))]);
        let [a, b] = [FacePrepared::of(&face), FacePrepared::of(&face)];
        assert!(a.geometry.is_ok() && b.geometry.is_ok());
        assert_eq!(a.precision, b.precision);
        let fresh = face.uncached();
        assert_eq!(fresh.precision().as_deref(), Ok(&*a.precision));
        // The square is on the plane z = 0, from the origin to (1, 1).
        let bounds = fresh.bounds_local().expect("bounds");
        assert!(
            bounds.min.cmple(golf_spaces::Vector3::splat(NEAR)).all(),
            "{bounds:?}"
        );
        assert!(
            bounds
                .max
                .cmpge(golf_spaces::Vector3::new(1., 1., 0.) - NEAR)
                .all(),
            "{bounds:?}"
        );
    }

    #[test]
    fn a_trimmed_edge_with_an_off_range_departure_reports_only_its_in_range_gap() {
        // A polyline that lies on z = 0 over [1, 2] (with a tiny lift 2e-4 at t = 1.5),
        // while departing to z = 1.0 outside [1, 2].
        const IN_RANGE_GAP: f64 = 2e-4;
        let curve = Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(0., 0., 1.),
                Point3::new(0., 0., 0.),
                Point3::new(0.5, 0., IN_RANGE_GAP),
                Point3::new(1., 0., 0.),
                Point3::new(1., 0., 1.),
            ])
            .expect("distinct corners"),
        );
        let from = 1.;
        let seg1 = Point3::new(0.5, 0., IN_RANGE_GAP).length();
        let to = from + 2. * seg1;
        let [a, b] = [
            vertex(1, Point3::new(0., 0., 0.)),
            vertex(2, Point3::new(1., 0., 0.)),
        ];
        let [c, d] = [
            vertex(3, Point3::new(1., 1., 0.)),
            vertex(4, Point3::new(0., 1., 0.)),
        ];
        let trimmed = Handle::new(
            crate::geometry::EdgeKey::from_parts(1, 1).expect("nonzero key"),
            Arc::new(Edge::new(
                Handle::new(
                    crate::geometry::CurveKey::from_parts(1, 1).expect("nonzero key"),
                    Arc::new(StoredCurve::Free(Arc::new(curve))),
                ),
                golf_spaces::Rigid::IDENTITY,
                (Umm(from), Umm(to)),
                [a.clone(), b.clone()],
                1e-3,
                false,
            )),
        );
        let edges = [
            trimmed.clone(),
            edge(2, &b, &c, None, crate::geometry::BASE_TOLERANCE),
            edge(3, &c, &d, None, crate::geometry::BASE_TOLERANCE),
            edge(4, &d, &a, None, crate::geometry::BASE_TOLERANCE),
        ];
        let prepared = FacePrepared::of(&face(vec![uses(&edges)]));
        assert!(prepared.geometry.is_ok(), "{:?}", prepared.geometry.err());
        let value = prepared.precision[0][0];
        assert!(value.measured);
        assert!(near(value.curve_to_surface, IN_RANGE_GAP), "{value:?}");
        let measured = crate::geometry::precision::measure_coedge(
            trimmed.curve_local(),
            trimmed.range,
            Placed::borrowing(&Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY),
            None,
        );
        assert!(
            near(
                value.curve_to_surface,
                measured.curve_to_surface.expect("measured")
            ),
            "fit={:?} measured={:?}",
            value.curve_to_surface,
            measured.curve_to_surface
        );
    }
}
