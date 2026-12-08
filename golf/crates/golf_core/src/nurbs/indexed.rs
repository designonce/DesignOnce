/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curves and surfaces together with what searching them needs, worked out the first time it is
//! needed and shared by their clones. Everything else is on the curve or surface itself, which
//! these dereference to.

use std::ops::Deref;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector3;

use crate::nurbs::CurveHierarchy;
use crate::nurbs::DEFAULT_TOLERANCE;
use crate::nurbs::NURBS_LIMITS;
use crate::nurbs::NURBS_SURFACE_LIMITS;
use crate::nurbs::NurbsCurve;
use crate::nurbs::NurbsSurface;
use crate::nurbs::PatchBounds;
use crate::nurbs::SpanBound;
use crate::nurbs::StationaryBoxes;
use crate::nurbs::StationaryEquations;
use crate::nurbs::SurfaceHierarchy;
use crate::nurbs::project::DegenerateEdges;
use crate::nurbs::stationary::NormalTurns;
use crate::nurbs::stationary::boxes;
use crate::nurbs::stationary::valid_rectangle;

/// A curve with its tolerance, its hierarchy of leaves and its spans' bounds on the second
/// derivative.
#[derive(Clone, Debug)]
pub struct IndexedCurve<V: Coords = Vector3> {
    shared: Arc<CurveData<V>>,
}

#[derive(Debug)]
struct CurveData<V: Coords> {
    curve: NurbsCurve<V>,
    control_box: Aabb<V>,
    hierarchy: OnceLock<CurveHierarchy<V>>,
    bounds: OnceLock<Vec<SpanBound>>,
    tolerance: f64,
}

impl<V: Coords> IndexedCurve<V> {
    /// `curve` with the tolerance [`PROJECTION_SHARE`] of its size.
    pub fn new(curve: NurbsCurve<V>) -> Self {
        Self::from_curve(curve, None)
    }

    /// `curve` with `tolerance`: how near a projection onto it comes to the nearest point, and how
    /// near the curve a point on it is.
    pub fn with_tolerance(curve: NurbsCurve<V>, tolerance: f64) -> Self {
        Self::from_curve(curve, Some(tolerance))
    }

    fn from_curve(curve: NurbsCurve<V>, tolerance: Option<f64>) -> Self {
        let control_box = curve.control_box();
        let tolerance = tolerance
            .unwrap_or_else(|| projection_tolerance(crate::nurbs::standard::size(&control_box)));
        Self {
            shared: Arc::new(CurveData {
                curve,
                control_box,
                hierarchy: OnceLock::new(),
                bounds: OnceLock::new(),
                tolerance,
            }),
        }
    }

    /// The box around the control points, which holds the whole curve. Worked out once, when
    /// this is made.
    pub fn control_box(&self) -> Aabb<V> {
        self.shared.control_box
    }

    /// How near a projection onto the curve comes to the nearest point, and how near the curve a
    /// point on it is, in the curve's units.
    pub fn tolerance(&self) -> f64 {
        self.shared.tolerance
    }

    /// The curve's leaves cut to [`NURBS_LIMITS`], built the first time they are asked for.
    pub fn hierarchy(&self) -> &CurveHierarchy<V> {
        self.shared
            .hierarchy
            .get_or_init(|| CurveHierarchy::new(self.curve().chord_leaves(&NURBS_LIMITS), true))
    }

    /// The curve's hierarchy, where it has been built.
    pub fn built_hierarchy(&self) -> Option<&CurveHierarchy<V>> {
        self.shared.hierarchy.get()
    }

    /// The curve this holds.
    pub fn curve(&self) -> &NurbsCurve<V> {
        &self.shared.curve
    }

    /// The curve this holds, cloned only when another clone of this shares it.
    pub fn into_curve(self) -> NurbsCurve<V> {
        match Arc::try_unwrap(self.shared) {
            Ok(data) => data.curve,
            Err(shared) => shared.curve.clone(),
        }
    }

    /// The curve's [`NurbsCurve::second_bounds`], made the first time they are asked for.
    pub fn span_bounds(&self) -> &[SpanBound] {
        self.shared
            .bounds
            .get_or_init(|| self.curve().second_bounds())
    }
}

impl<V: Coords> Deref for IndexedCurve<V> {
    type Target = NurbsCurve<V>;

    fn deref(&self) -> &NurbsCurve<V> {
        &self.shared.curve
    }
}

impl<V: Coords> From<NurbsCurve<V>> for IndexedCurve<V> {
    fn from(curve: NurbsCurve<V>) -> Self {
        Self::new(curve)
    }
}

/// A surface with its tolerance, its hierarchy of leaves, its patches' bounds on the second
/// derivatives and the edges that collapse to a point.
#[derive(Clone, Debug)]
pub struct IndexedSurface {
    shared: Arc<SurfaceData>,
}

#[derive(Debug)]
struct SurfaceData {
    surface: NurbsSurface,
    hierarchy: OnceLock<SurfaceHierarchy>,
    bounds: OnceLock<Vec<PatchBounds>>,
    degenerate_edges: OnceLock<DegenerateEdges>,
    normal_turns: OnceLock<Vec<NormalTurns>>,
    tolerance: f64,
}

impl IndexedSurface {
    /// `surface` with the tolerance [`PROJECTION_SHARE`] of its size.
    pub fn new(surface: NurbsSurface) -> Self {
        let tolerance = projection_tolerance(crate::nurbs::standard::size(&surface.control_box()));
        Self::with_tolerance(surface, tolerance)
    }

    /// `surface` with `tolerance`: how near a projection onto it comes to the nearest point, and
    /// how near the surface a point on it is.
    pub fn with_tolerance(surface: NurbsSurface, tolerance: f64) -> Self {
        Self {
            shared: Arc::new(SurfaceData {
                hierarchy: OnceLock::new(),
                bounds: OnceLock::new(),
                degenerate_edges: OnceLock::new(),
                normal_turns: OnceLock::new(),
                surface,
                tolerance,
            }),
        }
    }

    /// How near a projection onto the surface comes to the nearest point, and how near the
    /// surface a point on it is, in the surface's units.
    pub fn tolerance(&self) -> f64 {
        self.shared.tolerance
    }

    /// The surface's leaves cut to [`NURBS_SURFACE_LIMITS`], built the first time they are asked
    /// for.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.shared
            .hierarchy
            .get_or_init(|| self.surface().quad_hierarchy(&NURBS_SURFACE_LIMITS))
    }

    /// The surface's hierarchy, where it has been built.
    pub fn built_hierarchy(&self) -> Option<&SurfaceHierarchy> {
        self.shared.hierarchy.get()
    }

    /// The surface this holds.
    pub fn surface(&self) -> &NurbsSurface {
        &self.shared.surface
    }

    /// The surface this holds, cloned only when another clone of this shares it.
    pub fn into_surface(self) -> NurbsSurface {
        match Arc::try_unwrap(self.shared) {
            Ok(data) => data.surface,
            Err(shared) => shared.surface.clone(),
        }
    }

    /// The surface's [`NurbsSurface::second_bounds`], made the first time they are asked for.
    pub fn patch_bounds(&self) -> &[PatchBounds] {
        self.shared
            .bounds
            .get_or_init(|| self.surface().second_bounds())
    }

    /// [`NurbsSurface::stationary_boxes`], with what [`StationaryEquations::NormalAlong`] is made
    /// from worked out the first time it is asked for, for any direction.
    pub fn stationary_boxes(
        &self,
        equations: StationaryEquations,
        lo: Point2,
        hi: Point2,
    ) -> StationaryBoxes {
        let StationaryEquations::NormalAlong(d) = equations else {
            return self.surface().stationary_boxes(equations, lo, hi);
        };
        if !valid_rectangle(lo, hi) {
            return StationaryBoxes::default();
        }
        let turns = self
            .shared
            .normal_turns
            .get_or_init(|| self.surface().normal_turns());
        boxes(
            lo,
            hi,
            turns.iter().filter_map(|turns| turns.part(d, lo, hi)),
        )
    }

    /// The edges of the surface that collapse to a point, to within its tolerance.
    pub fn degenerate_edges(&self) -> &DegenerateEdges {
        self.shared
            .degenerate_edges
            .get_or_init(|| self.surface().degenerate_edges_within(self.tolerance()))
    }
}

impl Deref for IndexedSurface {
    type Target = NurbsSurface;

    fn deref(&self) -> &NurbsSurface {
        &self.shared.surface
    }
}

impl From<NurbsSurface> for IndexedSurface {
    fn from(surface: NurbsSurface) -> Self {
        Self::new(surface)
    }
}

/// How near a projection comes to the nearest point, unless told otherwise, as a share of the size
/// of the control points' box: [`DEFAULT_TOLERANCE`] for a curve or surface a metre across.
pub const PROJECTION_SHARE: f64 = 1e-11;

/// The default projection tolerance for a net of `size`: [`PROJECTION_SHARE`] of it, or
/// [`DEFAULT_TOLERANCE`] for a net of no size.
fn projection_tolerance(size: f64) -> f64 {
    match PROJECTION_SHARE * size {
        t if t > 0. => t,
        _ => DEFAULT_TOLERANCE,
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Point3;

    use super::*;
    use crate::nurbs::KnotVector;

    #[test]
    fn clones_share_preparation_built_before_or_after_cloning() {
        let linear = || KnotVector::bezier(1).expect("linear knots");
        let net = [(0., 0., 0.), (0., 1., 0.), (1., 0., 0.), (1., 1., 1.)]
            .map(|(x, y, z)| Point3::new(x, y, z))
            .to_vec();
        let surface = IndexedSurface::new(
            NurbsSurface::new(linear(), linear(), net, None).expect("a 2 by 2 net"),
        );
        let curve = IndexedCurve::new(
            NurbsCurve::new(
                linear(),
                vec![Point2::new(0., 0.), Point2::new(1., 1.)],
                None,
            )
            .expect("two points"),
        );
        let (surface_before, curve_before) = (surface.clone(), curve.clone());
        assert!(surface.built_hierarchy().is_none() && curve.built_hierarchy().is_none());
        assert!(surface.shared.bounds.get().is_none() && curve.shared.bounds.get().is_none());
        let surface_leaves = surface.hierarchy().len();
        let leaves = curve.hierarchy().leaves().len();
        assert!(surface.built_hierarchy().is_some() && curve.built_hierarchy().is_some());
        assert_eq!(surface.patch_bounds(), surface.surface().second_bounds());
        assert_eq!(curve.span_bounds(), curve.curve().second_bounds());
        assert_eq!(curve.control_box(), curve.curve().control_box());
        [surface_before, surface.clone()]
            .into_iter()
            .for_each(|other| {
                assert!(std::ptr::eq(surface.surface(), other.surface()));
                assert!(std::ptr::eq(surface.hierarchy(), other.hierarchy()));
                assert!(std::ptr::eq(
                    surface.degenerate_edges(),
                    other.degenerate_edges()
                ));
                assert!(std::ptr::eq(surface.patch_bounds(), other.patch_bounds()));
                assert_eq!(other.hierarchy().len(), surface_leaves);
                assert_eq!(other.into_surface(), *surface.surface());
            });
        [curve_before, curve.clone()].into_iter().for_each(|other| {
            assert!(std::ptr::eq(curve.curve(), other.curve()));
            assert!(std::ptr::eq(curve.hierarchy(), other.hierarchy()));
            assert!(std::ptr::eq(curve.span_bounds(), other.span_bounds()));
            assert_eq!(other.hierarchy().leaves().len(), leaves);
            assert_eq!(other.into_curve(), *curve.curve());
        });
        let surface_net = surface.homogeneous().as_ptr();
        let curve_points = curve.homogeneous().as_ptr();
        assert_eq!(surface.into_surface().homogeneous().as_ptr(), surface_net);
        assert_eq!(curve.into_curve().homogeneous().as_ptr(), curve_points);
    }
}
