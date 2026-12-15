/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Non-uniform rational B-spline curves and surfaces, in `f64`.
//!
//! Curves and surfaces are immutable once built. Parameters outside the domain are wrapped where a
//! direction is closed and clamped otherwise.
//!
//! [`Spline`] and [`SplineSurface`] hold only their knots and control points. Searching them
//! needs a hierarchy of their pieces, which [`NurbsCurve`](crate::geometry::NurbsCurve) and
//! [`NurbsSurface`](crate::geometry::NurbsSurface) build the first time it is needed.
//!
//! A curve's points are any [`Coords`], such as [`Point`] in two or three
//! dimensions; a surface's are three-dimensional. Parameters are plain `f64` in the knots' own
//! units, not [`Umm`](crate::geometry::Umm). [`KnotVector`] checks knots, and [`GeometryError`]
//! says why a curve, surface or knot vector could not be built or changed.

mod basis_maximum;
mod bernstein;
mod bezier;
mod bounds;
mod chords;
mod curvature;
mod curve;
mod edit;
mod homogeneous;
mod insert;
mod interpolate;
mod knots;
mod length;
mod outside;
mod patch;
mod pivot;
mod project;
mod quads;
mod root;
mod standard;
pub(crate) mod stationary;
mod surface;
#[cfg(test)]
pub(crate) mod test_surfaces;
mod torsion;
mod trim;

pub use bounds::PatchBounds;
pub use bounds::SpanBound;
pub use chords::ChordBounds;
pub use chords::ChordLeaf;
pub use chords::CurveHierarchy;
pub use chords::LeafLimits;
pub use chords::bezier_split;
pub(crate) use chords::middle;
pub(crate) use chords::too_narrow;
pub use curve::BezierSegment;
pub use curve::Spline;
pub use edit::EndEdit;
pub use edit::EndTangent;
use golf_spaces::Coords;
pub use golf_spaces::Point;
pub use golf_spaces::Vector;
pub use homogeneous::Homogeneous;
pub use knots::KnotVector;
pub use knots::MAX_DEGREE;
pub use knots::ParameterMap;
pub(crate) use pivot::PivotEquations;
pub(crate) use pivot::PivotPair;
pub use project::CurveProjection;
pub use project::DEFAULT_TOLERANCE;
pub use project::DegenerateEdges;
pub use project::Ending;
pub use project::ProjectionRequest;
pub(crate) use project::ProjectionStop;
pub use project::SurfaceProjection;
pub(crate) use project::default_tolerance;
pub(crate) use project::settles_within;
pub(crate) use quads::LeafData;
pub(crate) use quads::LeafNet;
pub use quads::QuadBounds;
pub use quads::QuadLeaf;
pub use quads::QuadLimits;
pub use quads::SurfaceBounds;
pub use quads::SurfaceHierarchy;
pub(crate) use quads::cone;
pub(crate) use quads::cut_to_limits;
pub use quads::halved;
pub use quads::quartered;
pub(crate) use quads::rectangle_corners;
pub(crate) use root::bracketed_root;
pub(crate) use root::settled;
pub use standard::MIN_DOMAIN_SHARE;
pub use stationary::NormalSign;
pub(crate) use stationary::StationaryBoxes;
pub(crate) use stationary::StationaryEquations;
pub use surface::BezierPatch;
pub(crate) use surface::RowBasis;
pub use surface::SplineSurface;
pub use surface::SurfaceRow;
pub use torsion::Twist;
pub use trim::CurveEnd;
pub(crate) use trim::Meeting;

use crate::error::GeometryError;

fn check_count(expected: usize, got: usize) -> Result<(), GeometryError> {
    match expected == got {
        true => Ok(()),
        false => Err(GeometryError::ControlPointCount { expected, got }),
    }
}

fn check_points<V: Coords>(points: &[Homogeneous<V>]) -> Result<(), GeometryError> {
    if let Some(index) = points
        .iter()
        .position(|point| !(point.weight.is_finite() && point.weight > 0.))
    {
        return Err(GeometryError::Weight {
            index,
            weight: points[index].weight,
        });
    }
    match points.iter().position(|point| {
        let finite = |v: &V| v.is_finite();
        !(finite(&point.weighted) && finite(&point.point()))
    }) {
        Some(index) => Err(GeometryError::ControlPointNotFinite { index }),
        None => Ok(()),
    }
}

fn homogeneous_points<V: Coords>(
    points: Vec<V>,
    weights: Option<Vec<f64>>,
) -> Result<Vec<Homogeneous<V>>, GeometryError> {
    let Some(weights) = weights else {
        return Ok(points
            .into_iter()
            .map(|p| Homogeneous::new(p, 1.))
            .collect());
    };
    if weights.len() != points.len() {
        return Err(GeometryError::WeightCount {
            expected: points.len(),
            got: weights.len(),
        });
    }
    Ok(points
        .into_iter()
        .zip(weights)
        .map(|(p, w)| Homogeneous::new(p, w))
        .collect())
}

/// Whether the weights differ. Where they are all equal, they are divided out to one.
fn normalize_weights<V: Coords>(points: &mut [Homogeneous<V>]) -> bool {
    let first = points.first().map_or(1., |point| point.weight);
    if points.iter().any(|point| point.weight != first) {
        return true;
    }
    if first != 1. {
        for point in points.iter_mut() {
            *point = Homogeneous::new(point.point(), 1.);
        }
    }
    false
}
