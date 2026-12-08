/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use self::generic::EndCondition;
use self::generic::PathSplineBuilder;
use crate::api;
use crate::sketch::two;

/// The API's spline types at the vector type of a path, as classes.
mod generic {
    use golf::modelling_api::Vector3;

    use crate::api;

    pub type PathSplineBuilder = api::SplineBuilder<Vector3>;
    pub type EndCondition = api::EndCondition<Vector3>;
}

/// Lines, arcs, a helix or a spline, end to end: what a sketch is swept along.
#[class(wraps = api::Path, list)]
impl Path {
    fn line(start: Point3, end: Point3) -> api::Result<api::Path> {
        api::Path::line(start, end)
    }

    fn polyline(points: Vec<Point3>) -> api::Result<api::Path> {
        api::Path::polyline(&points)
    }

    /// The arc about the axis through `centre` along `axis`, from `start`, turning by `angle`
    /// degrees.
    fn arc(centre: Point3, axis: Vector3, start: Point3, angle: f64) -> api::Result<api::Path> {
        api::Path::arc(centre, axis, start, angle)
    }

    fn arc_through(a: Point3, b: Point3, c: Point3) -> api::Result<api::Path> {
        api::Path::arc_through(a, b, c)
    }

    /// The helix about the axis through `centre` along `direction`, `radius` from it, rising
    /// `pitch` each turn to `height`.
    fn helix(
        pitch: f64,
        height: f64,
        radius: f64,
        #[bind(default = Point3::ZERO)] centre: Point3,
        #[bind(default = Vector3::Z)] direction: Vector3,
    ) -> api::Result<api::Path> {
        api::Path::helix(pitch, height, radius, centre, direction)
    }

    /// The helix of `helix` whose distance from the axis changes linearly with the angle, from
    /// `start_radius` at its start to `end_radius` at its end.
    fn helix_tapered(
        pitch: f64,
        height: f64,
        start_radius: f64,
        end_radius: f64,
        #[bind(default = Point3::ZERO)] centre: Point3,
        #[bind(default = Vector3::Z)] direction: Vector3,
    ) -> api::Result<api::Path> {
        api::Path::helix_tapered(pitch, height, start_radius, end_radius, centre, direction)
    }

    /// The helix of `radius` rising `pitch` each turn to `height`, about the z axis from
    /// `(radius, 0, 0)` turning anticlockwise, then moved by `placement`.
    fn helix_placed(
        radius: f64,
        pitch: f64,
        height: f64,
        placement: &api::Location,
    ) -> api::Result<api::Path> {
        api::Path::helix_placed(radius, pitch, height, placement)
    }

    /// The helix of `helix_placed` whose distance from its axis changes linearly with the angle,
    /// from `start_radius` at its start to `end_radius` at `height`.
    fn helix_tapered_placed(
        start_radius: f64,
        end_radius: f64,
        pitch: f64,
        height: f64,
        placement: &api::Location,
    ) -> api::Result<api::Path> {
        api::Path::helix_tapered_placed(start_radius, end_radius, pitch, height, placement)
    }

    /// The helix about `axis` of `radius`, rising `pitch` each turn to `height`, starting from
    /// the axis's origin towards `start`.
    fn helix_about(
        axis: &api::Axis,
        start: Vector3,
        radius: f64,
        pitch: f64,
        height: f64,
    ) -> api::Result<api::Path> {
        api::Path::helix_about(axis, start, radius, pitch, height)
    }

    /// The helix of `helix_about` whose distance from the axis changes linearly with the angle,
    /// from `start_radius` at its start to `end_radius` at `height`.
    fn helix_tapered_about(
        axis: &api::Axis,
        start: Vector3,
        start_radius: f64,
        end_radius: f64,
        pitch: f64,
        height: f64,
    ) -> api::Result<api::Path> {
        api::Path::helix_tapered_about(axis, start, start_radius, end_radius, pitch, height)
    }

    /// The spline through the points in order, leaving the first and reaching the last along the
    /// two tangents where given.
    fn spline(points: Vec<Point3>, tangents: Option<Vec<Vector3>>) -> api::Result<api::Path> {
        api::Path::spline(&points, two("spline", tangents)?)
    }

    /// The spline the builder describes.
    fn spline_from(builder: &generic::PathSplineBuilder) -> api::Result<api::Path> {
        api::Path::spline_from(builder)
    }

    /// The NURBS curve of `degree` through the control `points`, with `weights` where it is
    /// rational, over the whole clamped knot vector `knots`: as many knots as points and `degree`
    /// and one more.
    fn nurbs(
        degree: usize,
        points: Vec<Point3>,
        weights: Option<Vec<f64>>,
        knots: Vec<f64>,
    ) -> api::Result<api::Path> {
        api::Path::nurbs(degree, &points, weights.as_deref(), &knots)
    }

    /// This path, then `next` from where this one ends.
    #[bind(operator = "+")]
    fn then(&self, next: &api::Path) -> api::Result<api::Path> {
        self.then(next)
    }

    fn start(&self) -> Option<Point3> {
        self.start()
    }

    fn end(&self) -> Option<Point3> {
        self.end()
    }

    fn start_direction(&self) -> Option<Vector3> {
        self.start_direction()
    }
}

/// Paths end to end round a closed loop, each run either way along: a section of `Part.skin`.
#[class(wraps = api::PathLoop, list)]
impl PathLoop {
    #[bind(constructor)]
    fn new(paths: Vec<api::Path>) -> api::Result<api::PathLoop> {
        api::PathLoop::new(paths)
    }
}

/// The points and settings of a spline through points. It starts cubic, with chord-length
/// parameters, knots at the parameters and free ends; each setting gives a new builder.
#[class(wraps = api::SplineBuilder<Vector3>)]
impl PathSplineBuilder {
    #[bind(constructor)]
    fn new() -> generic::PathSplineBuilder {
        PathSplineBuilder::new()
    }

    fn point(&self, point: Point3) -> generic::PathSplineBuilder {
        self.clone().point(point)
    }

    fn points(&self, points: Vec<Point3>) -> generic::PathSplineBuilder {
        self.clone().points(points)
    }

    /// Adds `point` at `parameter`. Either every point has a parameter or none has.
    fn point_at(&self, point: Point3, parameter: f64) -> generic::PathSplineBuilder {
        self.clone().point_at(point, parameter)
    }

    fn degree(&self, degree: usize) -> generic::PathSplineBuilder {
        self.clone().degree(degree)
    }

    fn spacing(&self, spacing: api::Spacing) -> generic::PathSplineBuilder {
        self.clone().spacing(spacing)
    }

    fn knots(&self, knots: api::Knots) -> generic::PathSplineBuilder {
        self.clone().knots(knots)
    }

    fn start(&self, condition: &generic::EndCondition) -> generic::PathSplineBuilder {
        self.clone().start(*condition)
    }

    fn end(&self, condition: &generic::EndCondition) -> generic::PathSplineBuilder {
        self.clone().end(*condition)
    }

    /// The parameter of each point: those given, or else spaced from the first at zero.
    fn parameters(&self) -> api::Result<Vec<f64>> {
        self.parameters()
    }
}

/// What a spline does at one of its ends.
#[class(wraps = api::EndCondition<Vector3>)]
impl EndCondition {
    #[bind(constant)]
    fn FREE() -> generic::EndCondition {
        EndCondition::Free
    }

    /// The derivative of the polynomial through the points nearest the end, one more than the
    /// degree, at their parameters.
    #[bind(constant)]
    fn ESTIMATED() -> generic::EndCondition {
        EndCondition::Estimated
    }

    /// This derivative, with respect to the parameters.
    fn derivative(derivative: Vector3) -> generic::EndCondition {
        EndCondition::Derivative(derivative)
    }
}

/// How a spline's parameters are spaced where its points are given without them.
#[enumeration(wraps = api::Spacing)]
pub enum Spacing {
    Uniform,
    ChordLength,
    Centripetal,
}

/// Where a spline's knots go.
#[enumeration(wraps = api::Knots)]
pub enum Knots {
    AtParameters,
    Averaged,
}
