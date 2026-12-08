/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_bvh::Aabb;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::Axis;
use crate::geometry::CurveKey;
use crate::geometry::CurveKind;
use crate::geometry::SpaceCurveError;
use crate::geometry::Umm;
use crate::geometry::VertexKey;

/// A range of a curve between two vertices: the edge record of a part.
///
/// Methods ending in `_local` give values in the frame of the body, sheet or wireframe that owns
/// the edge; [`EdgeQuery`](crate::geometry::EdgeQuery) gives them in the part's frame.
#[derive(Clone, Debug)]
pub struct Edge {
    /// The curve record the edge lies on.
    pub curve: crate::geometry::CurveHandle,
    /// Where the curve is placed in the owner's frame.
    pub placement_local: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    /// The increasing range of the curve's parameter that the edge covers.
    pub range: (Umm, Umm),
    /// The vertices at the start and the end of the range; the same vertex twice on a closed edge.
    pub ends: [crate::geometry::VertexHandle; 2],
    /// The edge's [tolerance](crate::part#terms), in millimetres.
    pub tolerance: f64,
    /// Whether [`tolerance`](Self::tolerance) is the most that work on the record may take it to
    /// be.
    pub maximum: bool,
    precision: crate::geometry::precision::EdgePrecision,
}

impl Edge {
    /// The edge, with how far its curve's ends are from its vertices measured.
    pub fn new(
        curve: crate::geometry::CurveHandle,
        placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        range: (Umm, Umm),
        ends: [crate::geometry::VertexHandle; 2],
        tolerance: f64,
        maximum: bool,
    ) -> Self {
        let mut edge = Self {
            curve,
            placement_local: placement,
            range,
            ends,
            tolerance,
            maximum,
            precision: crate::geometry::precision::EdgePrecision::default(),
        };
        edge.precision = crate::geometry::precision::EdgePrecision::between(
            edge.end_points_local(),
            edge.vertex_positions_local(),
        );
        edge
    }

    /// How far the curve's ends were found from the vertices.
    pub fn precision(&self) -> crate::geometry::precision::EdgePrecision {
        self.precision
    }

    /// The edge placed by `placement`, with `ends` its vertices after the same rigid motion.
    pub fn moved_local(
        &self,
        placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        ends: [crate::geometry::VertexHandle; 2],
    ) -> Self {
        Self {
            curve: self.curve.clone(),
            placement_local: placement,
            ends,
            ..*self
        }
    }

    /// Whether the edge starts and ends at the same vertex.
    pub fn is_closed(&self) -> bool {
        self.ends[0].key == self.ends[1].key
    }

    /// The vertex at the other end from `vertex`, or `None` when `vertex` is not an end. On a
    /// closed edge it is `vertex` itself.
    pub fn other_end(&self, vertex: VertexKey) -> Option<VertexKey> {
        let [start, end] = self.ends();
        if vertex == start {
            Some(end)
        } else if vertex == end {
            Some(start)
        } else {
            None
        }
    }

    /// The key of the curve record the edge lies on.
    pub fn curve_key(&self) -> CurveKey {
        self.curve.key
    }

    /// The range of the curve's parameter that the edge covers, start before end.
    pub fn range(&self) -> (Umm, Umm) {
        self.range
    }

    /// The vertices at the start and the end of the range.
    pub fn ends(&self) -> [VertexKey; 2] {
        self.ends.each_ref().map(|handle| handle.key)
    }

    /// The edge's [tolerance](crate::part#terms), in millimetres.
    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    /// Whether the tolerance is the most that work on the record may take it to be.
    pub fn tolerance_is_maximum(&self) -> bool {
        self.maximum
    }

    /// Applies `change`, keeping [`precision`](Self::precision) as it was. If `change` panics,
    /// the edge is left unchanged.
    pub fn update(&mut self, change: impl FnOnce(&mut Self)) {
        let mut changed = self.clone();
        change(&mut changed);
        *self = changed;
    }

    pub(crate) fn same_parameter_inputs(&self, other: &Self) -> bool {
        self.curve.key == other.curve.key
            && Arc::ptr_eq(&self.curve.pointer, &other.curve.pointer)
            && self.range == other.range
            && self.tolerance == other.tolerance
    }

    /// A box round the edge, worked out again rather than read from a part's cache, or `None`
    /// when the curve gives no finite box over the range.
    pub fn bounds_uncached_local(&self) -> Option<EdgeBounds> {
        let curve = self.curve_local();
        let ranged = crate::geometry::meet::Ranged::new(&curve, (self.range.0.0, self.range.1.0));
        Some(EdgeBounds {
            aabb: ranged.aabb()?,
            proven: ranged.proven(),
        })
    }

    /// Bounds of the trimmed edge for display and measurement, including its extrema.
    pub fn report_bounds_local(&self) -> Option<Aabb<Vector3>> {
        self.report_curve_bounds(&self.curve_local())
    }

    pub(in crate::geometry) fn report_curve_bounds(
        &self,
        curve: &crate::geometry::SpaceCurveRef<'_>,
    ) -> Option<Aabb<Vector3>> {
        use core::f64::consts::TAU;

        use crate::geometry::meet::Track;
        let Some((wave, placement)) = curve.sinusoid() else {
            return crate::geometry::meet::Ranged::new(curve, (self.range.0.0, self.range.1.0))
                .aabb();
        };
        let (start, end) = self.range();
        let lo = start.0.min(end.0);
        let hi = start.0.max(end.0);
        let origin = curve.origin();
        let (local_lo, local_hi) = (lo - origin, hi - origin);
        let mut bounds = Aabb::around([curve.at(lo), curve.at(hi)].into_iter());
        let omega = wave.omega();
        if omega > 0. {
            let a = placement.rotation() * wave.a();
            let b = placement.rotation() * wave.b();
            let d = placement.rotation() * wave.d();
            for axis in 0..3 {
                // d + omega * (b cos(t) - a sin(t)) = 0 at a stationary point.
                let ratio = -d[axis] / (omega * golf_spaces::real::hypot(a[axis], b[axis]));
                if !(-1. ..=1.).contains(&ratio) {
                    continue;
                }
                let phase = golf_spaces::real::atan2(-a[axis], b[axis]);
                let angle = golf_spaces::real::acos(ratio);
                for t in [phase + angle, phase - angle] {
                    let first = ((local_lo * omega - t) / TAU).ceil();
                    let last = ((local_hi * omega - t) / TAU).floor();
                    if first <= last {
                        for turn in [first, last] {
                            let u = ((t + turn * TAU) / omega + origin).clamp(lo, hi);
                            let p = curve.at(u);
                            bounds.min = bounds.min.min(p);
                            bounds.max = bounds.max.max(p);
                        }
                    }
                }
            }
        }
        Some(bounds)
    }

    pub(crate) fn same_bounds_inputs(&self, other: &Self) -> bool {
        self.placement_local == other.placement_local
            && Arc::ptr_eq(&self.curve.pointer, &other.curve.pointer)
            && self.range == other.range
    }

    /// The edge's curve, placed in the owner's frame.
    pub fn curve_local(&self) -> crate::geometry::SpaceCurveRef<'_> {
        self.curve_data().borrowed(self.placement_local)
    }

    /// The curve's points at the start and the end of the range. They may differ from the
    /// vertices' points by up to the [`precision`](Self::precision).
    pub fn end_points_local(&self) -> [Point3; 2] {
        [
            self.curve_local().point(self.range.0),
            self.curve_local().point(self.range.1),
        ]
    }

    /// The curve record, in its own frame.
    pub fn curve_data(&self) -> &crate::geometry::StoredCurve {
        &self.curve
    }

    /// The points of the start and end vertices.
    pub fn vertex_positions_local(&self) -> [Point3; 2] {
        self.ends.each_ref().map(|handle| handle.point_local)
    }

    /// The edge's curve, placed in the owner's frame, in a shared pointer that does not borrow
    /// the edge.
    pub fn owned_curve_local(&self) -> Arc<crate::geometry::SpaceCurve> {
        Arc::new(self.curve.placed(self.placement_local))
    }

    pub(super) fn same_domain_inputs(&self, other: &Self) -> bool {
        self.placement_local == other.placement_local
            && Arc::ptr_eq(&self.curve.pointer, &other.curve.pointer)
            && self.range == other.range
            && self.tolerance == other.tolerance
            && self
                .ends
                .iter()
                .zip(&other.ends)
                .all(|(a, b)| a.point_local == b.point_local && a.tolerance == b.tolerance)
    }
}

/// The box round the leaves of an edge's curve over its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBounds {
    /// The box.
    pub aabb: Aabb<Vector3>,
    /// Whether the leaves' bounds are proven rather than estimated from samples.
    pub proven: bool,
}

impl Edge {
    /// The edge's vertices: the start, then the end unless the edge is closed.
    pub fn vertex_keys(&self) -> impl Iterator<Item = VertexKey> {
        let [start, end] = self.ends();
        core::iter::once(start).chain((end != start).then_some(end))
    }

    /// The edge's length, in millimetres.
    pub fn length(&self) -> f64 {
        self.curve_local().length_between(self.range())
    }
    /// The point at `share` of the way through the parameter range: 0 at the start, 1 at the
    /// end.
    pub fn point_at_share_local(&self, share: f64) -> Point3 {
        self.curve_local().point_at_share(self.range(), share)
    }
    /// The unit tangent at `share` of the way through the parameter range.
    ///
    /// # Errors
    ///
    /// [`SpaceCurveError::NoTangent`] where the tangent is zero.
    pub fn tangent_at_share_local(&self, share: f64) -> Result<Vector3, SpaceCurveError> {
        self.curve_local().tangent_at_share(self.range(), share)
    }
    /// The point halfway through the parameter range.
    pub fn centre_local(&self) -> Point3 {
        self.point_at_share_local(0.5)
    }
    /// The kind of curve the edge is, with the radius in millimetres when it is a circle.
    ///
    /// A curve on a surface counts as a line or circle when its direction in the surface's
    /// parameters is within `angular_tolerance`, in radians, of one parameter direction. A circle
    /// counts only with a radius larger than `minimum_radius`, in millimetres.
    pub fn shape(&self, angular_tolerance: f64, minimum_radius: f64) -> (CurveKind, Option<f64>) {
        self.curve_local()
            .shape(self.range(), angular_tolerance, minimum_radius)
    }
    /// The axis of the edge when it is a circle, as [`shape`](Self::shape) decides, or `None`.
    ///
    /// # Errors
    ///
    /// A [`SpaceCurveError`] when the circle has no tangent or does not turn.
    pub fn axis_local(
        &self,
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> Result<Option<Axis>, SpaceCurveError> {
        self.curve_local()
            .axis(self.range(), angular_tolerance, minimum_radius)
    }
    /// Whether both edges are circles, as [`shape`](Self::shape) decides, about one axis, within
    /// the larger of the two edges' tolerances.
    ///
    /// # Errors
    ///
    /// A [`SpaceCurveError`] when a circle has no tangent or does not turn.
    pub fn is_coaxial_local(
        &self,
        other: &Self,
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> Result<bool, SpaceCurveError> {
        self.curve_local().is_coaxial(
            self.range(),
            &other.curve_local(),
            other.range(),
            self.tolerance().max(other.tolerance()),
            angular_tolerance,
            minimum_radius,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Curve;
    use crate::geometry::Handle;
    use crate::geometry::Line;
    use crate::geometry::StoredCurve;
    use crate::geometry::Vertex;

    fn vertex(n: u32, point: Point3) -> crate::geometry::VertexHandle {
        Handle::new(
            VertexKey::from_parts(n, 1).expect("a nonzero key"),
            Arc::new(Vertex {
                point_local: point,
                tolerance: crate::geometry::BASE_TOLERANCE,
                maximum: false,
            }),
        )
    }

    /// A line edge of length 1 along X.
    fn edge() -> Edge {
        let a = vertex(1, Point3::ZERO);
        let b = vertex(2, Point3::new(1., 0., 0.));
        let (line, placement) =
            Line::between(&a.point_local, &b.point_local).expect("the ends are apart");
        let line = Curve::Line(line);
        let span = line.span();
        Edge::new(
            Handle::new(
                CurveKey::from_parts(1, 1).expect("a nonzero key"),
                Arc::new(StoredCurve::Free(Arc::new(line))),
            ),
            golf_spaces::Rigid::new(placement).expect("valid test placement"),
            (Umm(0.), Umm(span)),
            [a, b],
            crate::geometry::BASE_TOLERANCE,
            false,
        )
    }

    #[test]
    fn parameter_plan_retention_requires_the_same_curve_owner_key_range_and_tolerance() {
        let edge = edge();
        enum Changed {
            CurveOwner,
            CurveKey,
            Range,
            EmptyRange,
            Tolerance,
            Placement,
            Maximum,
        }
        for change in [
            Changed::CurveOwner,
            Changed::CurveKey,
            Changed::Range,
            Changed::EmptyRange,
            Changed::Tolerance,
            Changed::Placement,
            Changed::Maximum,
        ] {
            let mut changed = edge.clone();
            let kept = matches!(change, Changed::Placement | Changed::Maximum);
            changed.update(|inputs| match change {
                Changed::CurveOwner => {
                    inputs.curve.pointer = Arc::new(inputs.curve.pointer.as_ref().clone())
                }
                Changed::CurveKey => inputs.curve.key = Default::default(),
                Changed::Range => inputs.range.1.0 *= 0.5,
                Changed::EmptyRange => inputs.range.1 = inputs.range.0,
                Changed::Tolerance => inputs.tolerance *= 2.,
                Changed::Placement => {
                    inputs.placement_local = inputs
                        .placement_local
                        .translated(Vector3::X)
                        .expect("finite translation")
                }
                Changed::Maximum => inputs.maximum = true,
            });
            assert_eq!(edge.same_parameter_inputs(&changed), kept);
        }
    }

    #[test]
    fn a_failed_update_keeps_the_same_parameter_inputs() {
        let edge = edge();
        let mut changed = edge.clone();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            changed.update(|inputs| {
                inputs.range.1 = inputs.range.0;
                panic!("the edit callback fails");
            });
        }));
        assert!(failed.is_err());
        assert_eq!(changed.range, edge.range);
        assert!(edge.same_parameter_inputs(&changed));
    }
}
