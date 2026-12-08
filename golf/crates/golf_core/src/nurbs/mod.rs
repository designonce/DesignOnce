/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Non-uniform rational B-spline curves and surfaces, in `f64`.
//!
//! Curves and surfaces are immutable once built. Parameters outside the domain are wrapped where a
//! direction is closed and clamped otherwise.
//!
//! [`NurbsCurve`] and [`NurbsSurface`] hold only their knots and control points. Searching them
//! needs a hierarchy of their pieces, which [`IndexedCurve`] and [`IndexedSurface`] build the first
//! time it is needed. Both dereference to the curve or surface they hold.
//!
//! A curve's points are any [`Coords`], such as [`Point`] in two or three
//! dimensions; a surface's are three-dimensional. Parameters are plain `f64` in the knots' own
//! units, not [`Umm`](crate::geometry::Umm). [`KnotVector`] checks knots, and [`NurbsError`] says
//! why a curve, surface or knot vector could not be built or changed.

mod basis_maximum;
mod bernstein;
mod bezier;
mod bounds;
mod chords;
mod curvature;
mod curve;
mod edit;
mod homogeneous;
mod indexed;
mod insert;
mod interpolate;
mod knots;
mod length;
mod outside;
mod patch;
mod pivot;
mod project;
mod quads;
mod standard;
mod stationary;
mod surface;
mod trim;

pub use bounds::PatchBounds;
pub use bounds::SpanBound;
pub use chords::ChordBounds;
pub use chords::ChordLeaf;
pub use chords::CurveHierarchy;
pub use chords::LeafLimits;
pub use chords::NURBS_LIMITS;
pub use chords::bezier_split;
pub use chords::middle;
pub use chords::too_narrow;
pub use curve::BezierSegment;
pub use curve::NurbsCurve;
pub use edit::EndEdit;
pub use edit::EndTangent;
use golf_spaces::Coords;
pub use golf_spaces::Point;
pub use golf_spaces::Vector;
pub use homogeneous::Homogeneous;
pub use indexed::IndexedCurve;
pub use indexed::IndexedSurface;
pub use indexed::PROJECTION_SHARE;
pub use knots::KnotVector;
pub use knots::MAX_DEGREE;
pub use knots::ParameterMap;
pub use pivot::PivotEquations;
pub use pivot::pivot_boxes;
pub use project::CurveProjection;
pub use project::DEFAULT_TOLERANCE;
pub use project::DegenerateEdges;
pub use project::Ending;
pub use project::ProjectionRequest;
pub use project::ProjectionStop;
pub use project::SurfaceProjection;
pub use project::settles_within;
pub use quads::LeafData;
pub use quads::LeafNet;
pub use quads::NURBS_SURFACE_LIMITS;
pub use quads::QuadBounds;
pub use quads::QuadLeaf;
pub use quads::QuadLimits;
pub use quads::SurfaceBounds;
pub use quads::SurfaceHierarchy;
pub use quads::cone;
pub use quads::cut_to_limits;
pub use quads::halved;
pub use quads::quartered;
pub use quads::rectangle_corners;
pub use standard::MIN_DOMAIN_SHARE;
pub use stationary::NormalSign;
pub use stationary::StationaryBoxes;
pub use stationary::StationaryEquations;
pub use surface::BezierPatch;
pub use surface::NurbsSurface;
pub use surface::RowBasis;
pub use surface::SurfaceRow;
pub use trim::CurveEnd;

/// Why a NURBS curve, surface or knot vector could not be built or changed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum NurbsError {
    /// The degree is 0 or above [`MAX_DEGREE`].
    #[error("degree {degree} is outside 1..={MAX_DEGREE}")]
    Degree {
        /// The degree asked for.
        degree: usize,
    },
    /// There are fewer than `2 * (degree + 1)` knots.
    #[error("degree {degree} needs at least {needed} knots, got {got}")]
    TooFewKnots {
        /// The degree of the knots.
        degree: usize,
        /// The fewest knots that degree needs.
        needed: usize,
        /// The number of knots given.
        got: usize,
    },
    /// A knot is infinite or NaN.
    #[error("knot {index} is not finite")]
    KnotNotFinite {
        /// The index of the first such knot.
        index: usize,
    },
    /// The first knots, which must be equal within rounding, differ.
    #[error("the first {count} knots are not equal")]
    UnclampedStart {
        /// How many knots at the start must be equal: `degree + 1` for clamped knots, else 1.
        count: usize,
    },
    /// The last knots, which must be equal within rounding, differ.
    #[error("the last {count} knots are not equal")]
    UnclampedEnd {
        /// How many knots at the end must be equal: `degree + 1` for clamped knots, else 1.
        count: usize,
    },
    /// An inner knot is below the first knot or above the last.
    #[error("knot {index} is outside the first and last knots")]
    KnotOutOfRange {
        /// The index of the knot.
        index: usize,
    },
    /// A knot is smaller than the one before it by more than rounding.
    #[error("knot {index} is smaller than the knot before it")]
    KnotsDecrease {
        /// The index of the knot.
        index: usize,
    },
    /// The knots give a domain whose start is not below its end.
    #[error("the domain has no width")]
    EmptyDomain,
    /// The number of control points is not `k * degree + 1` for a whole `k` of at least 1, which
    /// [`KnotVector::piecewise_bezier`] needs.
    #[error("{control_points} control points of degree {degree} are not a chain of Bézier spans")]
    NotPiecewiseBezier {
        /// The degree asked for.
        degree: usize,
        /// The number of control points asked for.
        control_points: usize,
    },
    /// The ends asked for a domain are not finite, or `min` is not below `max`.
    #[error("a domain from {min} to {max} is not finite and increasing")]
    InvalidDomain {
        /// The start asked for.
        min: f64,
        /// The end asked for.
        max: f64,
    },
    /// A parameter given is outside the domain, or at its end where it must be inside.
    #[error("parameter {t} is not inside the domain")]
    ParameterOutsideDomain {
        /// The parameter given.
        t: f64,
    },
    /// Inserting a knot would repeat it more times than the degree.
    #[error("knot {t} would have multiplicity {multiplicity}, above the degree {degree}")]
    KnotMultiplicity {
        /// The knot to insert.
        t: f64,
        /// How many times the knot would then appear.
        multiplicity: usize,
        /// The degree of the curve.
        degree: usize,
    },
    /// A segment of an open curve was asked for with `to` not after `from`.
    #[error("an open curve has no segment from {from} to {to}")]
    EmptySegment {
        /// The start of the segment asked for.
        from: f64,
        /// The end of the segment asked for.
        to: f64,
    },
    /// A point is too far from the curve.
    #[error("the point is {distance} from the curve")]
    NotOnCurve {
        /// The distance from the point to the curve.
        distance: f64,
    },
    /// The knots are not clamped at an end where the change needs the curve to end at a control
    /// point.
    #[error("the curve is not clamped at its {end:?}")]
    NotClamped {
        /// The end that is not clamped.
        end: CurveEnd,
    },
    /// The number of control points does not match the knots and degree, or there are too few
    /// points to interpolate at that degree.
    #[error("the knots need {expected} control points, got {got}")]
    ControlPointCount {
        /// The number of control points needed.
        expected: usize,
        /// The number given.
        got: usize,
    },
    /// The number of weights differs from the number of control points.
    #[error("{got} weights for {expected} control points")]
    WeightCount {
        /// The number of control points.
        expected: usize,
        /// The number of weights given.
        got: usize,
    },
    /// A control point, or a point to interpolate, is not finite.
    #[error("control point {index} is not finite")]
    ControlPointNotFinite {
        /// The index of the first such point.
        index: usize,
    },
    /// A weight is not finite or not above zero.
    #[error("weight {index} is {weight}; weights must be finite and positive")]
    Weight {
        /// The index of the first such weight.
        index: usize,
        /// Its value.
        weight: f64,
    },
    /// Interpolation was given fewer than two points, or a different number of parameters and
    /// points.
    #[error("interpolation needs at least two points and one parameter per point")]
    InterpolationCount,
    /// An interpolation parameter is not finite or not above the one before it.
    #[error("interpolation parameter {index} is not finite and strictly increasing")]
    InterpolationParameter {
        /// The index of the parameter.
        index: usize,
    },
    /// An end derivative given for interpolation is not finite.
    #[error("endpoint derivative {end} is not finite")]
    InterpolationDerivative {
        /// 0 for the start, 1 for the end.
        end: usize,
    },
    /// The interpolation equations have no single solution that can be found to rounding.
    #[error("interpolation constraints do not determine a well-conditioned curve")]
    InterpolationCondition,
    /// The interpolated curve misses a point or derivative by more than the rounding of its
    /// control points and the points allows.
    #[error("interpolation residual {residual} exceeds rounding allowance {allowance}")]
    InterpolationResidual {
        /// The largest miss, in the units of the points.
        residual: f64,
        /// The miss allowed for rounding, in the same units.
        allowance: f64,
    },
    /// The direction asked for an end tangent is zero or not finite.
    #[error("the direction for the curve's {end:?} is zero or not finite")]
    EndDirection {
        /// The end whose direction is wrong.
        end: CurveEnd,
    },
    /// The curve's derivative at an end is zero, so it cannot be turned along a direction.
    #[error("the curve's derivative at its {end:?} is zero, so it has no direction to turn")]
    ZeroEndDerivative {
        /// The end whose derivative is zero.
        end: CurveEnd,
    },
}

fn check_count(expected: usize, got: usize) -> Result<(), NurbsError> {
    match expected == got {
        true => Ok(()),
        false => Err(NurbsError::ControlPointCount { expected, got }),
    }
}

fn check_points<V: Coords>(points: &[Homogeneous<V>]) -> Result<(), NurbsError> {
    if let Some(index) = points
        .iter()
        .position(|point| !(point.weight.is_finite() && point.weight > 0.))
    {
        return Err(NurbsError::Weight {
            index,
            weight: points[index].weight,
        });
    }
    match points.iter().position(|point| {
        let finite = |v: &V| v.is_finite();
        !(finite(&point.weighted) && finite(&point.point()))
    }) {
        Some(index) => Err(NurbsError::ControlPointNotFinite { index }),
        None => Ok(()),
    }
}

fn homogeneous_points<V: Coords>(
    points: Vec<V>,
    weights: Option<Vec<f64>>,
) -> Result<Vec<Homogeneous<V>>, NurbsError> {
    let Some(weights) = weights else {
        return Ok(points
            .into_iter()
            .map(|p| Homogeneous::new(p, 1.))
            .collect());
    };
    if weights.len() != points.len() {
        return Err(NurbsError::WeightCount {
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
