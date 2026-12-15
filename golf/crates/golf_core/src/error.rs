/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::nurbs::CurveEnd;
use crate::nurbs::MAX_DEGREE;

/// The deepest geometry built on other geometry may be.
pub const MAX_DEPTH: u8 = 32;

/// The most spans an approximation may have: none is shorter than its range over this.
pub const MOST_APPROXIMATION_SPANS: usize = 1 << 16;

/// Why a curve, surface, frame or knot vector cannot be built from the given values, or a spline
/// cannot be changed as asked.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GeometryError {
    /// The placement is not a finite isometry; see
    /// [`PlacementError`](golf_spaces::PlacementError).
    #[error(transparent)]
    Placement(#[from] golf_spaces::PlacementError),
    /// An axis or direction has zero length.
    #[error("an axis or direction is zero")]
    ZeroAxis,
    /// Two directions that should fix a frame's axes are parallel.
    #[error("the x axis is parallel to the z axis")]
    ParallelAxes,
    /// Three points that should fix a circle or plane are on one line.
    #[error("the points are on one line")]
    Collinear,
    /// A frame in one dimension was asked to reverse its axis, which no rotation does.
    #[error("in one dimension no rotation reverses the axis")]
    Reversed,
    /// The radius, in millimetres, is not finite and positive.
    #[error("radius {0} is not finite and positive")]
    Radius(f64),
    /// The length, in millimetres, is not finite and positive.
    #[error("length {0} is not finite and positive")]
    Length(f64),
    /// The angle, in radians, is not finite.
    #[error("angle {0} is not finite")]
    Angle(f64),
    /// The arc or number of turns, in radians or turns, is not finite or is zero.
    #[error("arc {0} is not finite and non-zero")]
    Arc(f64),
    /// The half angle of a cone, in radians, is not inside (-π/2, π/2).
    #[error("half angle {0} is not inside (-π/2, π/2)")]
    HalfAngle(f64),
    /// A cone with a zero half angle, which is a cylinder, has a radius that is not positive.
    #[error("a cone with a zero half angle needs a positive radius, not {0}")]
    FlatCone(f64),
    /// The frequency of a sinusoid or spiral is not finite and positive, and the curve is not
    /// straight.
    #[error("frequency {0} is not finite and positive, or zero for a straight curve")]
    Frequency(f64),
    /// A coefficient of a pcurve is not finite.
    #[error("a coefficient is not finite")]
    Coefficient,
    /// A helicoid's rise for each radian is zero or not finite.
    #[error("rise {0} for each radian is not finite and non-zero")]
    Rise(f64),
    /// A spiral's amplitudes do not grow from turn to turn.
    #[error("a spiral's amplitudes do not grow")]
    NoGrowth,
    /// The operation does not accept this kind of curve.
    #[error("this curve kind is not supported by the operation")]
    UnsupportedCurve,
    /// The path or frame has no defined direction at some point, such as where its tangent is zero.
    #[error("the path or frame is numerically degenerate")]
    UndefinedFrame,
    /// The samples of a frame are not valid, or its path does not have C2 continuity.
    #[error("invalid frame samples or a path without C2 continuity")]
    FrameSamples,
    /// The frame could not be shown to be regular on this parameter interval.
    #[error("frame regularity is unresolved on [{from}, {to}]")]
    FrameInterval {
        /// The start of the interval.
        from: f64,
        /// The end of the interval.
        to: f64,
    },
    /// A swept surface could not be shown to have parameter directions that cross everywhere.
    #[error("a sweep's parameters could not be shown to run across each other everywhere")]
    SweepRegularity,
    /// The parameter interval is not inside the curve's span.
    #[error("parameter interval [{from}, {to}] is not inside [0, {span}]")]
    ParameterRange {
        /// The start of the interval.
        from: f64,
        /// The end of the interval.
        to: f64,
        /// The length of the curve's parameter span, which starts at zero.
        span: f64,
    },
    /// An offset surface cannot be built on this kind of surface.
    #[error("this surface kind is not supported as an offset base")]
    UnsupportedOffset,
    /// The operation does not accept this kind of surface.
    #[error("this surface kind is not supported by the operation")]
    UnsupportedSurface,
    /// The base surface of an offset does not have C2 continuity inside the domain.
    #[error("the offset base does not have C2 continuity inside the domain")]
    OffsetContinuity,
    /// An offset surface could not be shown to have parameter directions that cross everywhere.
    #[error("an offset's parameters could not be shown to run across each other everywhere")]
    OffsetRegularity,
    /// An offset surface was not shown to be regular before its search split the domain into
    /// the number of boxes held.
    #[error("an offset was not proven regular within {0} boxes")]
    OffsetPatchLimit(usize),
    /// The base surface of an offset has a point where its parameter directions do not cross.
    #[error("the offset base's parameters do not run across each other everywhere")]
    OffsetBaseIrregular,
    /// The parameter rectangle is not finite and ordered, or not inside the surface's domain.
    #[error(
        "the parameter rectangle is not finite and ordered, or not inside the surface's domain"
    )]
    SurfaceDomain,
    /// A pcurve raised onto a surface starts at the parameter held, not at zero.
    #[error("the first parameter is {0}, not zero")]
    Start(f64),
    /// There are no points to fit a curve through.
    #[error("there are no points to fit")]
    NoPoints,
    /// The tolerance, in millimetres, is not finite, or is not above zero (below zero for a
    /// [`Mark`](crate::geometry::Mark)).
    #[error("tolerance {0} is not finite and positive")]
    Tolerance(f64),
    /// A point on the curve that is fitted or checked is not finite.
    #[error("a point of the curve is not finite")]
    NotFinite,
    /// No cubic curve with at most [`MOST_APPROXIMATION_SPANS`] spans is within the tolerance
    /// held, in millimetres, of the curve.
    #[error("no cubic of at most {MOST_APPROXIMATION_SPANS} spans is within {0} of the curve")]
    Approximation(f64),
    /// A loft has fewer than two sections, sections at parameters that do not increase, a length
    /// that is not finite and positive, or a spline that does not fit its sections, has a degree
    /// above 3, has knots that are closed or not clamped at both ends, or has a domain that does
    /// not hold every section's parameter.
    #[error(
        "a loft needs two or more sections at increasing parameters, a positive length and, for \
         three or more, a clamped spline of degree up to 3 over their parameters"
    )]
    Loft,
    /// The major radius of a torus is not larger than its minor radius.
    #[error("major radius {major} is not larger than minor radius {minor}")]
    TorusRadii {
        /// The radius of the circle the tube's centre follows, in millimetres.
        major: f64,
        /// The radius of the tube, in millimetres.
        minor: f64,
    },
    /// The geometry is built on other geometry more than [`MAX_DEPTH`] levels deep.
    #[error("geometry {0} deep is past the limit of {MAX_DEPTH}; approximate it instead")]
    Depth(u8),
    /// A curve on a surface is given a depth that is not more than the surface's.
    #[error("a curve on a surface of depth {} cannot have depth {depth}", least - 1)]
    ShallowDepth {
        /// The depth given.
        depth: u8,
        /// The least depth the curve can have: one more than the surface's.
        least: u8,
    },
    /// A canal surface record has numbers that are not finite, directions that are not unit, or
    /// pieces that are empty or do not join end to end.
    #[error(
        "a canal record whose numbers are not finite, whose directions are not unit, or whose \
         pieces are empty or do not run on from each other"
    )]
    CanalRecord,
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
    /// [`KnotVector::piecewise_bezier`](crate::nurbs::KnotVector::piecewise_bezier) needs.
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
