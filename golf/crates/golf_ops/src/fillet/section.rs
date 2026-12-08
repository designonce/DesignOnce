/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A blend across its edge: in a plane across the edge at a point of it, each of the edge's two
//! faces is a line through that point. Also the frame about an axis that a blend round it is
//! drawn in, and the check that a blend reaches no other loop of its faces.

use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Revolution;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Coedge;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Kind;
use crate::OpError;
use crate::PARALLEL;

/// The edge's two faces in a plane across it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Across {
    /// The edge's point.
    pub point: Vector2,
    /// The unit direction into each face from the edge.
    pub into: [Vector2; 2],
    /// Each face's unit outward normal.
    pub normals: [Vector2; 2],
}

/// What a blend makes across its edge.
#[derive(Clone, Copy, Debug)]
pub(super) struct Blended {
    /// Where the blend meets each face.
    pub meets: [Vector2; 2],
    /// A point of the blend between them.
    pub middle: Vector2,
    /// The direction out of the solid at `middle`.
    pub out: Vector2,
    /// The centre of a fillet's ball; `None` for a chamfer.
    pub centre: Option<Vector2>,
}

impl Across {
    pub fn convex(&self) -> bool {
        self.into[0].dot(self.normals[1]) < 0.
    }

    /// The blend across the edge: a fillet's arc touching both faces, or a chamfer's line between
    /// the points its distances along each face, or between the feet of the point its distances
    /// from each, `kind` taken [`Kind::across`] the faces in order. One that would meet a face
    /// behind the edge is too large for the faces beside it.
    pub fn blend(&self, kind: Kind) -> Result<Blended, OpError> {
        let x = self.point;
        let [n0, n1] = self.normals;
        let blended = match kind {
            Kind::Round(r) => {
                // The ball's centre is `r` inside both faces for a convex edge, outside for a
                // concave one.
                let side = if self.convex() { -r } else { r };
                let det = n0.perp_dot(n1);
                if det.abs() <= PARALLEL {
                    return Err(OpError::Invalid("blending faces that meet tangentially"));
                }
                let centre = x + Vector2::new(side * (n1.y - n0.y), side * (n0.x - n1.x)) / det;
                let middle = centre + (x - centre).normalize() * r;
                Blended {
                    meets: [centre - n0 * side, centre - n1 * side],
                    middle,
                    out: match self.convex() {
                        true => middle - centre,
                        false => centre - middle,
                    },
                    centre: Some(centre),
                }
            }
            Kind::Linear(_) | Kind::Law { .. } => {
                return Err(OpError::Unsupported(
                    "a varying fillet on an edge that is not a line",
                ));
            }
            Kind::Bevel(distances) => self.chamfer([
                x + self.into[0] * distances.first,
                x + self.into[1] * distances.second,
            ]),
            Kind::Offset(distances) => {
                // The point `first` from face 0 and `second` from face 1, inside both for a convex
                // edge and outside for a concave one, and its feet on the faces.
                let [k0, k1] = match self.convex() {
                    true => [-distances.first, -distances.second],
                    false => [distances.first, distances.second],
                };
                let det = n0.perp_dot(n1);
                if det.abs() <= PARALLEL {
                    return Err(OpError::Invalid("blending faces that meet tangentially"));
                }
                let spine = x + Vector2::new(k0 * n1.y - k1 * n0.y, k1 * n0.x - k0 * n1.x) / det;
                self.chamfer([spine - n0 * k0, spine - n1 * k1])
            }
        };
        let behind = blended
            .meets
            .iter()
            .zip(self.into)
            .any(|(m, into)| (m - x).dot(into) <= 0.);
        match behind {
            true => Err(OpError::Invalid(
                "a blend too large for the faces beside it",
            )),
            false => Ok(blended),
        }
    }

    /// The chamfer across the edge from `meets[0]` on face 0 to `meets[1]` on face 1.
    fn chamfer(&self, meets: [Vector2; 2]) -> Blended {
        let middle = (meets[0] + meets[1]) / 2.;
        let along = (meets[1] - meets[0]).normalize();
        let towards_edge = (self.point - middle) - along * (self.point - middle).dot(along);
        Blended {
            meets,
            middle,
            out: match self.convex() {
                true => towards_edge,
                false => -towards_edge,
            },
            centre: None,
        }
    }
}

/// A frame about an axis, in which a point of the half plane through the axis and `radial` is a
/// distance from the axis and a height along it from `centre`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Turned {
    pub centre: Point3,
    /// The axis's unit direction.
    pub axis: Vector3,
    /// A unit direction across the axis.
    pub radial: Vector3,
}

impl Turned {
    /// The point of the half plane in space.
    pub fn in_space(&self, p: Vector2) -> Point3 {
        self.centre + self.radial * p.x + self.axis * p.y
    }

    /// The fillet whose ball of radius `r` is centred at `centre` of the half plane, touching the
    /// faces at `meets` and passing `middle`, turned about the axis: a torus, the ball itself where
    /// its centre is on the axis, with its poles along it, or the arc turned where the centre is
    /// no further from the axis than `r`.
    pub fn round_surface(
        &self,
        centre: Vector2,
        r: f64,
        meets: [Vector2; 2],
        middle: Vector2,
    ) -> Result<Placed<Surface>, OpError> {
        if on_axis(centre) {
            let (sphere, isometry) = Sphere::about(
                self.in_space(Vector2::new(0., centre.y)),
                self.axis,
                self.radial,
                r,
            )?;
            return Ok(Placed::new(
                Surface::Sphere(sphere),
                golf_spaces::Rigid::new(isometry)?,
            ));
        }
        if centre.x > r {
            let (torus, isometry) = Torus::about(
                self.in_space(Vector2::new(0., centre.y)),
                self.axis,
                self.radial,
                centre.x,
                r,
            )?;
            return Ok(Placed::new(
                Surface::Torus(torus),
                golf_spaces::Rigid::new(isometry)?,
            ));
        }
        // The arc is symmetric about the line from the ball's centre through the edge, so it
        // passes nearest the axis at its ends unless it holds the point nearest the axis.
        let bisector = (middle - centre) / r;
        let nearest = match -bisector.x >= (meets[0] - centre).dot(bisector) / r {
            true => centre.x - r,
            false => meets[0].x.min(meets[1].x),
        };
        if nearest <= BASE_TOLERANCE {
            return Err(OpError::Unsupported("a blend that reaches its axis"));
        }
        let (arc, placed) = Circle::through(&meets[0], &middle, &meets[1])?;
        let revolution = Revolution::new(Curve::Circle(arc), placed)?;
        let isometry = isometry_from_axes(self.centre, self.axis, self.radial)?;
        Ok(Placed::new(
            Surface::Revolution(Box::new(revolution)),
            golf_spaces::Rigid::new(isometry)?,
        ))
    }

    /// The surface through the two circles where a chamfer meets the faces: a plane square to the
    /// axis where the circles are at one height, a cylinder where they have one radius, each
    /// within rounding, and otherwise [`Self::bevel_surface`]'s cone.
    pub fn simplest_bevel_surface(&self, meets: [Vector2; 2]) -> Result<Placed<Surface>, OpError> {
        let meets = meets.map(|m| match on_axis(m) {
            true => Vector2::new(0., m.y),
            false => m,
        });
        let d = meets[1] - meets[0];
        let rounding = rounding::of(rounding::size_of(meets));
        let origin = self.in_space(Vector2::new(0., meets[0].y));
        if d.y.abs() <= rounding {
            let (plane, isometry) = Plane::about(origin, self.axis, self.radial)?;
            return Ok(Placed::new(
                Surface::Plane(plane),
                golf_spaces::Rigid::new(isometry)?,
            ));
        }
        if d.x.abs() <= rounding {
            let (cylinder, isometry) =
                Cylinder::about(origin, self.axis * d.y.signum(), self.radial, meets[0].x)?;
            return Ok(Placed::new(
                Surface::Cylinder(cylinder),
                golf_spaces::Rigid::new(isometry)?,
            ));
        }
        self.bevel_surface(meets)
    }

    /// The cone through the two circles where a chamfer meets the faces.
    pub fn bevel_surface(&self, meets: [Vector2; 2]) -> Result<Placed<Surface>, OpError> {
        let meets = meets.map(|m| match on_axis(m) {
            true => Vector2::new(0., m.y),
            false => m,
        });
        let d = meets[1] - meets[0];
        let (cone, isometry) = Cone::about(
            self.in_space(Vector2::new(0., meets[0].y)),
            self.axis * d.y.signum(),
            self.radial,
            meets[0].x,
            golf_spaces::real::atan(d.x / d.y.abs()),
        )?;
        Ok(Placed::new(
            Surface::Cone(cone),
            golf_spaces::Rigid::new(isometry)?,
        ))
    }
}

/// Whether a point of the half plane is on the axis, within rounding.
pub(super) fn on_axis(p: Vector2) -> bool {
    p.x.abs() <= BASE_TOLERANCE
}

/// How many points along each edge of a face's other loops are checked against a blend's reach.
const LOOP_SAMPLES: usize = 16;

/// Refuses a blend that reaches a point of the edges of `l`: one that `into` puts in front of the
/// blended edge, no further into the face than `reach`.
pub(super) fn refuse_reaching(
    part: &Part,
    l: &[Coedge<impl golf_core::geometry::EdgeIdentity>],
    reach: f64,
    into: impl Fn(Point3) -> Option<f64>,
) -> Result<(), OpError> {
    l.iter().try_for_each(|c| {
        let rec = part.edge_record(c.edge_key())?;
        let (from, to) = rec.range();
        let reached = (0..=LOOP_SAMPLES).any(|i| {
            let t = from.0 + (to.0 - from.0) * i as f64 / LOOP_SAMPLES as f64;
            into(rec.curve_local().point(Umm(t))).is_some_and(|along| along > 0. && along <= reach)
        });
        match reached {
            true => Err(OpError::Unsupported(
                "a blend reaching another feature of the face",
            )),
            false => Ok(()),
        }
    })
}
