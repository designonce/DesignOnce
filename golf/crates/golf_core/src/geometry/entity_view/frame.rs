/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Part;
use golf_spaces::typed::Point;
use golf_spaces::typed::Vector;

use super::EdgeQuery;
use super::ShellQuery;
use super::VertexQuery;
use crate::geometry::AccessError;
use crate::geometry::DomainError;
use crate::geometry::SpaceCurveError;
use crate::geometry::typed;

impl VertexQuery<'_> {
    /// The vertex's point in the part's frame.
    ///
    /// # Errors
    ///
    /// The errors of [`body_placement`](Self::body_placement).
    pub fn point(&self) -> Result<Point<Part, 3>, AccessError> {
        Ok(self.body_placement()? * Point::from_raw(self.point_local()))
    }
}

impl EdgeQuery<'_> {
    /// The edge's curve, placed in the part's frame.
    ///
    /// # Errors
    ///
    /// The errors of [`body_placement`](Self::body_placement), and
    /// [`AccessError::InvalidPlacement`] when the placements do not compose into a finite one.
    pub fn curve(&self) -> Result<crate::geometry::SpaceCurveRef<'_>, AccessError> {
        let at = self
            .body_placement()?
            .rigid()
            .compose(self.placement_local)
            .map_err(|_| AccessError::InvalidPlacement)?;
        Ok(self.curve_data().borrowed(at))
    }

    /// The edge's curve, placed in the part's frame, in a shared pointer that does not borrow the
    /// part.
    ///
    /// # Errors
    ///
    /// As [`curve`](Self::curve).
    pub fn owned_curve(&self) -> Result<Arc<crate::geometry::SpaceCurve>, AccessError> {
        let at = self
            .body_placement()?
            .rigid()
            .compose(self.placement_local)
            .map_err(|_| AccessError::InvalidPlacement)?;
        Ok(Arc::new(self.curve_data().placed(at)))
    }

    /// The points of the edge's start and end vertices, in the part's frame.
    ///
    /// # Errors
    ///
    /// The errors of [`body_placement`](Self::body_placement).
    pub fn vertex_positions(&self) -> Result<[Point<Part, 3>; 2], AccessError> {
        let frame = self.body_placement()?;
        Ok(self
            .vertex_positions_local()
            .map(|p| frame * Point::from_raw(p)))
    }

    /// The curve's points at the start and end of the edge's range, in the part's frame. They may
    /// differ from the [`vertex_positions`](Self::vertex_positions) by up to the edge's precision.
    ///
    /// # Errors
    ///
    /// As [`curve`](Self::curve).
    pub fn end_points(&self) -> Result<[Point<Part, 3>; 2], AccessError> {
        let curve = self.curve()?;
        let (start, end) = self.range();
        Ok([start, end].map(|u| Point::from_raw(curve.point(u))))
    }

    /// The point halfway through the edge's parameter range, in the part's frame.
    ///
    /// # Errors
    ///
    /// As [`curve`](Self::curve).
    pub fn centre(&self) -> Result<Point<Part, 3>, AccessError> {
        self.point_at_share(0.5)
    }

    /// The point at `share` of the way through the edge's parameter range, in the part's frame: 0
    /// at the start, 1 at the end.
    ///
    /// # Errors
    ///
    /// As [`curve`](Self::curve).
    pub fn point_at_share(&self, share: f64) -> Result<Point<Part, 3>, AccessError> {
        Ok(Point::from_raw(
            self.curve()?.point_at_share(self.range(), share),
        ))
    }

    /// The unit tangent at `share` of the way through the edge's parameter range, in the part's
    /// frame.
    ///
    /// # Errors
    ///
    /// The errors of [`curve`](Self::curve), and [`SpaceCurveError::NoTangent`] where the
    /// tangent is zero.
    pub fn tangent_at_share(&self, share: f64) -> Result<Vector<Part, 3>, SpaceCurveError> {
        Ok(Vector::from_raw(
            self.curve()?.tangent_at_share(self.range(), share)?,
        ))
    }

    /// The axis of the edge in the part's frame when it is a circle, or `None`. See
    /// [`Edge::shape`](crate::geometry::Edge::shape) for the arguments.
    ///
    /// # Errors
    ///
    /// The errors of [`curve`](Self::curve), and a [`SpaceCurveError`] when the circle has no
    /// tangent or does not turn.
    pub fn axis(
        &self,
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> Result<Option<typed::Axis<Part>>, SpaceCurveError> {
        Ok(self
            .curve()?
            .axis(self.range(), angular_tolerance, minimum_radius)?
            .map(typed::Axis::from_raw))
    }

    /// A box round the edge in the part's frame, through the extreme points of a helix or
    /// circle, for display and measurement. `None` when the curve gives no finite box.
    ///
    /// # Errors
    ///
    /// As [`curve`](Self::curve).
    pub fn report_bounds(&self) -> Result<Option<typed::Bounds<Part>>, AccessError> {
        Ok(self
            .report_curve_bounds(&self.curve()?)
            .map(typed::Bounds::from_raw))
    }

    /// The edge's [`bounds_local`](Self::bounds_local), moved into the part's frame. The
    /// box is the one round the moved corners, so it may be larger than the edge needs.
    ///
    /// # Errors
    ///
    /// The errors of [`body_placement`](Self::body_placement).
    pub fn bounds(&self) -> Result<Option<typed::EdgeBounds<Part>>, AccessError> {
        let frame = self.body_placement()?.rigid();
        Ok(self.bounds_local()?.map(|bounds| typed::EdgeBounds {
            aabb: typed::Bounds::from_raw(typed::placed_bounds(bounds.aabb, frame)),
            proven: bounds.proven,
        }))
    }

    /// Whether both edges are circles about one axis, within the larger of their tolerances. See
    /// [`Edge::shape`](crate::geometry::Edge::shape) for the arguments.
    ///
    /// # Errors
    ///
    /// The errors of [`curve`](Self::curve), and a [`SpaceCurveError`] when a circle has no
    /// tangent or does not turn.
    pub fn is_coaxial(
        &self,
        other: &EdgeQuery<'_>,
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> Result<bool, SpaceCurveError> {
        self.curve()?.is_coaxial(
            self.range(),
            &other.curve()?,
            other.range(),
            self.tolerance().max(other.tolerance()),
            angular_tolerance,
            minimum_radius,
        )
    }
}

impl ShellQuery<'_> {
    /// The shell's [`bounds_local`](Self::bounds_local), moved into the part's frame.
    ///
    /// # Errors
    ///
    /// The errors of `bounds_local` and of [`body_placement`](Self::body_placement).
    pub fn bounds(&self) -> Result<Option<typed::Bounds<Part>>, DomainError> {
        let at = self.body_placement()?.rigid();
        Ok(self
            .bounds_local()?
            .map(|bounds| typed::Bounds::from_raw(typed::placed_bounds(bounds, at))))
    }
}
