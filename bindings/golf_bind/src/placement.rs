/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A rotation then a translation, which moves locations, parts, sketches, planes and axes.
#[class(wraps = api::Location, list)]
impl Location {
    #[bind(constant)]
    fn IDENTITY() -> api::Location {
        api::Location::IDENTITY
    }

    fn translation(x: f64, y: f64, z: f64) -> api::Result<api::Location> {
        api::Location::translation(x, y, z)
    }

    /// Turns by `x` degrees about the x axis, then `y` about the turned y axis, then `z` about the
    /// turned z axis.
    fn rotation(x: f64, y: f64, z: f64) -> api::Result<api::Location> {
        api::Location::rotation(x, y, z)
    }

    /// Turns about the axis by the angle in degrees.
    fn about(axis: &api::Axis, angle: f64) -> api::Result<api::Location> {
        api::Location::about(axis, angle)
    }

    /// Locations on a grid in the xy plane, centred on the origin, running along y for each x in
    /// turn.
    fn grid(
        x_spacing: f64,
        y_spacing: f64,
        x_count: usize,
        y_count: usize,
    ) -> api::Result<Vec<api::Location>> {
        api::Location::grid(x_spacing, y_spacing, x_count, y_count)
    }

    /// Locations on a circle about z, from `start_angle` over `angular_range` degrees, each
    /// turned to face out from the centre where `rotate`.
    fn polar(
        radius: f64,
        count: usize,
        #[bind(default = 0.)] start_angle: f64,
        #[bind(default = 360.)] angular_range: f64,
        #[bind(default = true)] rotate: bool,
    ) -> api::Result<Vec<api::Location>> {
        api::Location::polar(radius, count, start_angle, angular_range, rotate)
    }

    fn position(&self) -> Point3 {
        self.position()
    }

    /// The rotation's matrix, by rows; in JavaScript one flat array of nine.
    fn matrix(&self) -> [[f64; 3]; 3] {
        let m = self.matrix().transpose();
        [m.x_axis, m.y_axis, m.z_axis].map(|r| r.to_array())
    }

    fn inverse(&self) -> api::Result<api::Location> {
        self.inverse()
    }

    fn point(&self, p: Point3) -> Point3 {
        self.point(p)
    }

    fn vector(&self, v: Vector3) -> Vector3 {
        self.vector(v)
    }

    /// Moves by `other`, then by this.
    #[bind(operator = "*")]
    fn mul(&self, other: &api::Location) -> api::Result<api::Location> {
        *self * *other
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let m = self.matrix().transpose();
        let rows = [m.x_axis, m.y_axis, m.z_axis].map(|r| r.to_array());
        format!("Location({:?}, {:?})", self.position().to_array(), rows)
    }
}

/// A line through a point along a direction.
#[class(wraps = api::Axis)]
impl Axis {
    #[bind(constant)]
    fn X() -> api::Axis {
        api::Axis::X
    }

    #[bind(constant)]
    fn Y() -> api::Axis {
        api::Axis::Y
    }

    #[bind(constant)]
    fn Z() -> api::Axis {
        api::Axis::Z
    }

    #[bind(constructor)]
    fn new(origin: Point3, direction: Vector3) -> api::Result<api::Axis> {
        api::Axis::new(origin, direction).map_err(api::ModelError::geometry)
    }

    fn origin(&self) -> Point3 {
        self.origin()
    }

    fn direction(&self) -> Vector3 {
        self.direction()
    }

    fn moved(&self, location: &api::Location) -> api::Axis {
        self.moved(location.pose())
    }

    /// How far the point is along the axis from its origin.
    fn position_of(&self, p: Point3) -> f64 {
        self.position_of(p)
    }

    /// The point of the axis nearest the point: the same for any origin along the axis.
    fn closest_point(&self, p: Point3) -> Point3 {
        self.closest_point(p)
    }

    /// The angle between the two axes' lines in degrees, from 0 (parallel either way) to 90.
    fn angle_to(&self, other: &api::Axis) -> f64 {
        self.angle_to(other).to_degrees()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Axis({:?}, {:?})",
            self.origin().to_array(),
            self.direction().to_array()
        )
    }
}

/// A plane: an origin, and x and z directions, z its normal.
#[class(wraps = api::Plane)]
impl Plane {
    #[bind(constant)]
    fn XY() -> api::Plane {
        api::Plane::XY
    }

    #[bind(constant)]
    fn YZ() -> api::Plane {
        api::Plane::YZ
    }

    #[bind(constant)]
    fn ZX() -> api::Plane {
        api::Plane::ZX
    }

    #[bind(constant)]
    fn XZ() -> api::Plane {
        api::Plane::XZ
    }

    #[bind(constant)]
    fn YX() -> api::Plane {
        api::Plane::YX
    }

    #[bind(constant)]
    fn ZY() -> api::Plane {
        api::Plane::ZY
    }

    #[bind(constant)]
    fn FRONT() -> api::Plane {
        api::Plane::FRONT
    }

    #[bind(constant)]
    fn BACK() -> api::Plane {
        api::Plane::BACK
    }

    #[bind(constant)]
    fn LEFT() -> api::Plane {
        api::Plane::LEFT
    }

    #[bind(constant)]
    fn RIGHT() -> api::Plane {
        api::Plane::RIGHT
    }

    #[bind(constant)]
    fn TOP() -> api::Plane {
        api::Plane::TOP
    }

    #[bind(constant)]
    fn BOTTOM() -> api::Plane {
        api::Plane::BOTTOM
    }

    #[bind(constructor)]
    fn new(
        #[bind(default = Point3::ZERO)] origin: Point3,
        #[bind(default = Vector3::X)] x_dir: Vector3,
        #[bind(default = Vector3::Z)] z_dir: Vector3,
    ) -> api::Result<api::Plane> {
        api::Plane::new(origin, x_dir, z_dir)
    }

    fn from_location(location: &api::Location) -> api::Plane {
        api::Plane::from_location(location)
    }

    fn origin(&self) -> Point3 {
        self.origin()
    }

    fn x_dir(&self) -> Vector3 {
        self.x_dir()
    }

    fn y_dir(&self) -> Vector3 {
        self.y_dir()
    }

    fn z_dir(&self) -> Vector3 {
        self.z_dir()
    }

    fn location(&self) -> api::Result<api::Location> {
        self.location()
    }

    fn moved(&self, location: &api::Location) -> api::Result<api::Plane> {
        self.moved(location)
    }

    /// Moved by the location given in the plane's own coordinates.
    fn moved_local(&self, location: &api::Location) -> api::Result<api::Plane> {
        self.moved_local(location)
    }

    /// Moved along its normal by the distance.
    fn offset(&self, distance: f64) -> api::Result<api::Plane> {
        self.offset(distance)
    }

    fn to_world(&self, p: Point3) -> Point3 {
        self.to_world(p)
    }

    fn to_local(&self, p: Point3) -> Point3 {
        self.to_local(p)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Plane({:?}, {:?}, {:?})",
            self.origin().to_array(),
            self.x_dir().to_array(),
            self.z_dir().to_array()
        )
    }
}

/// Where a box is placed against a point along one axis.
#[enumeration(wraps = api::Align)]
pub enum Align {
    Min,
    Centre,
    Max,
}
