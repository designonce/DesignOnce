/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Placed surfaces described by their axes and sizes in the part's frame.

use golf_spaces::Isometry2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::Surface;
use crate::geometry::Umm;

#[derive(Clone, Copy, Debug)]
pub(in crate::intersect) enum Analytic {
    /// Through `origin`, with unit normal `normal`.
    Plane {
        origin: Point3,
        normal: Vector3,
    },
    Cylinder {
        origin: Point3,
        axis: Vector3,
        radius: f64,
    },
    Sphere {
        centre: Point3,
        radius: f64,
    },
    /// `radius` across at `origin`, growing by `tan(half_angle)` along `axis`.
    Cone {
        origin: Point3,
        axis: Vector3,
        radius: f64,
        half_angle: f64,
    },
    Torus {
        centre: Point3,
        axis: Vector3,
        major: f64,
        minor: f64,
    },
}

impl Analytic {
    pub fn of(placed: crate::geometry::PlacedOwnerRef<'_, Surface>) -> Option<Self> {
        let iso = &placed.isometry;
        let origin = iso * Point3::ZERO;
        let z = iso.rotation() * Vector3::Z;
        Some(match placed.as_geometry() {
            Surface::Plane(_) => Analytic::Plane { origin, normal: z },
            Surface::Cylinder(c) => Analytic::Cylinder {
                origin,
                axis: z,
                radius: c.radius(),
            },
            Surface::Sphere(s) => Analytic::Sphere {
                centre: origin,
                radius: s.radius(),
            },
            Surface::Cone(c) => Analytic::Cone {
                origin,
                axis: z,
                radius: c.radius(),
                half_angle: c.half_angle(),
            },
            Surface::Torus(t) => Analytic::Torus {
                centre: origin,
                axis: z,
                major: t.major_radius(),
                minor: t.minor_radius(),
            },
            Surface::Revolution(r) => {
                let turned = |p: Vector2| origin + z * p.y;
                match placed_profile(r.profile(), r.placed())? {
                    Profile::Line { at, flat, .. } if flat[1] => Analytic::Plane {
                        origin: turned(at),
                        normal: z,
                    },
                    Profile::Line { at, flat, .. } if flat[0] && at.x > 0. => Analytic::Cylinder {
                        origin: turned(at),
                        axis: z,
                        radius: at.x,
                    },
                    // Out from the axis by `|along.x| / |along.y|` for each step along it, the
                    // way the line runs out.
                    Profile::Line { at, along, .. } if at.x >= 0. => Analytic::Cone {
                        origin: turned(at),
                        axis: z * (along.x * along.y).signum(),
                        radius: at.x,
                        half_angle: real::atan2(along.x.abs(), along.y.abs()),
                    },
                    Profile::Circle {
                        centre,
                        radius,
                        on_axis: true,
                    } => Analytic::Sphere {
                        centre: turned(centre),
                        radius,
                    },
                    // A circle past the axis turns to a spindle torus, which the closed forms
                    // for a torus do not cover.
                    Profile::Circle { centre, radius, .. } if centre.x > 0. && !r.past_axis() => {
                        Analytic::Torus {
                            centre: turned(centre),
                            axis: z,
                            major: centre.x,
                            minor: radius,
                        }
                    }
                    _ => return None,
                }
            }
            Surface::Extrusion(e) => {
                let raised = |p: Vector2| iso * Point3::new(p.x, p.y, 0.);
                match placed_profile(e.section(), e.placed())? {
                    Profile::Line { at, along, .. } => Analytic::Plane {
                        origin: raised(at),
                        normal: iso.rotation() * Vector3::new(-along.y, along.x, 0.),
                    },
                    Profile::Circle { centre, radius, .. } => Analytic::Cylinder {
                        origin: raised(centre),
                        axis: z,
                        radius,
                    },
                }
            }
            _ => return None,
        })
    }
}

/// A line or circle profile of a surface turned about z or moved along it, in the plane of its
/// placement, where the surface is analytic.
enum Profile {
    /// Through `at`, along unit `along`. `flat[k]` says `along`'s coordinate `k` is zero to
    /// rounding: the line, over its span, strays no further than the rounding of its points from
    /// the line square to axis `k` through `at`.
    Line {
        at: Vector2,
        along: Vector2,
        flat: [bool; 2],
    },
    /// `on_axis` says the centre's first coordinate is zero to its rounding.
    Circle {
        centre: Vector2,
        radius: f64,
        on_axis: bool,
    },
}

/// The profile `curve`, placed by `placed`, where it is a line or a circle.
fn placed_profile(curve: &Curve<Vector2>, placed: Rigid<Isometry2>) -> Option<Profile> {
    match curve {
        Curve::Line(_) => {
            let span = curve.span();
            let at = placed * curve.point(Umm(0.));
            let end = placed * curve.point(Umm(span));
            let along = placed.rotation() * curve.tangent(Umm(0.));
            let size = rounding::size_of([at, end]);
            let flat = [0, 1].map(|k| along[k].abs() * span <= rounding::of(size));
            Some(Profile::Line { at, along, flat })
        }
        Curve::Circle(c) => {
            let centre = placed * Vector2::ZERO;
            let size = rounding::size_of([centre]).max(c.radius());
            Some(Profile::Circle {
                centre,
                radius: c.radius(),
                on_axis: centre.x.abs() <= rounding::of(size),
            })
        }
        _ => None,
    }
}

/// A unit vector at right angles to `n`, the same for the same `n`.
pub(in crate::intersect) fn across(n: &Vector3) -> Vector3 {
    let pick = match n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        true => Vector3::X,
        false => match n.y.abs() <= n.z.abs() {
            true => Vector3::Y,
            false => Vector3::Z,
        },
    };
    (pick - n * n.dot(pick)).normalize()
}
