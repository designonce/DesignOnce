/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The shapes and placements the model scripts share.

use golf_modelling_api::Axis;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Group;
use golf_modelling_api::Location;
use golf_modelling_api::Member;
use golf_modelling_api::ModelError;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::Vector3;

pub fn at(x: f64, y: f64, z: f64) -> Location {
    Location::translation(x, y, z).expect("finite location")
}

pub fn turned(x: f64, y: f64, z: f64) -> Location {
    Location::rotation(x, y, z).expect("finite location")
}

pub fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

/// The closed outline of (radius, z) points turned a whole way about the z axis.
pub fn revolve_profile(points: &[(f64, f64)]) -> Result<Part> {
    let corners = points.iter().map(|&(r, z)| p(r, z)).collect::<Vec<_>>();
    Sketch::polygon(&corners)?
        .placed_on(&Plane::XZ)
        .expect("finite plane placement")
        .revolve(&Axis::Z, 360.)
}

/// A cylinder about the z axis through (x, y), from z0 to z1.
pub fn zcyl(r: f64, z0: f64, z1: f64, x: f64, y: f64) -> Result<Part> {
    Part::cylinder(r, z1 - z0, Some(&at(x, y, (z0 + z1) / 2.)))
}

/// The plane across the path at its start, with its x along `x`, as build123d's
/// `Plane(path @ 0, x_dir=x, z_dir=path % 0)`.
pub fn across(path: &Path, x: Vector3) -> Result<Plane> {
    let along = path
        .start_direction()
        .ok_or_else(|| refused("a direction at its start"))?;
    Plane::new(start(path)?, x, along)
}

pub fn start(path: &Path) -> Result<Point3> {
    path.start().ok_or_else(|| refused("a start"))
}

fn refused(what: &str) -> ModelError {
    ModelError::new(
        ErrorKind::InvalidArgument,
        "plane across a path",
        format!("the path has no {what}"),
    )
}

pub fn group(name: &str, parts: Vec<Part>) -> Group {
    Group {
        name: name.to_owned(),
        members: parts
            .into_iter()
            .map(|part| Member::Part(std::sync::Arc::new(part.snapshot())))
            .collect(),
    }
}
