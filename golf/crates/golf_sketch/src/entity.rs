/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Polyline;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::real;

use crate::SketchError;

/// Where a sketch lies.
#[derive(Clone, Debug)]
pub enum SketchSurface {
    /// A plane, placed by the isometry from the sketch's `(x, y, 0)` to the part's frame. The
    /// sketch's coordinates are the plane's.
    Plane(golf_spaces::Rigid<Isometry<3>>),
    /// Any surface: the sketch's coordinates are its [`UVmm`]. On a cylinder they are true lengths
    /// on the surface; on a cone, sphere, torus or NURBS they are parameters, not lengths.
    Surface(Arc<Placed<Surface>>),
}

impl SketchSurface {
    /// The part's XY plane, with the sketch's coordinates the part's `x` and `y`.
    pub const XY: Self = Self::Plane(golf_spaces::Rigid::IDENTITY);

    /// The plane that `pose` places, from the sketch's `(x, y, 0)` to the part's frame.
    ///
    /// # Errors
    ///
    /// [`SketchError::Geometry`] where `pose` is not finite or its rotation is not near unit
    /// length.
    pub fn plane(pose: Isometry<3>) -> Result<Self, SketchError> {
        Ok(Self::Plane(
            golf_spaces::Rigid::new(pose).map_err(golf_core::geometry::GeometryError::from)?,
        ))
    }

    /// The point of the part's frame at sketch point `p`.
    pub fn point(&self, p: Point2) -> Point3 {
        match self {
            SketchSurface::Plane(isometry) => *isometry * Point3::new(p.x, p.y, 0.),
            SketchSurface::Surface(s) => s.isometry * s.geometry.point(UVmm(p)),
        }
    }

    /// The surface, placed in the part's frame.
    pub fn surface(&self) -> Arc<Placed<Surface>> {
        match self {
            SketchSurface::Plane(isometry) => {
                Arc::new(Placed::new(Surface::Plane(Plane), *isometry))
            }
            SketchSurface::Surface(s) => s.clone(),
        }
    }
}

/// An entity's place in its sketch's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(pub usize);

/// A point or curve of a sketch, in the sketch's coordinates. Lines, arcs and circles refer to
/// their points, so curves that share a point meet there.
#[derive(Clone, Debug, PartialEq)]
pub enum Entity {
    /// A point.
    Point(Point2),
    /// The segment from one point to another.
    Line {
        /// The point it starts at.
        start: EntityId,
        /// The point it ends at.
        end: EntityId,
    },
    /// The arc of the circle about `centre` through `start`, running anticlockwise from `start` to
    /// where the circle meets the ray from `centre` through `end`; the whole circle where `end`
    /// is at `start`. This is the one arc there is: the constructors build every
    /// other description of an arc into it.
    Arc {
        /// The point at the circle's centre.
        centre: EntityId,
        /// The point the arc starts at, on the circle.
        start: EntityId,
        /// The point on the ray from `centre` where the arc ends.
        end: EntityId,
    },
    /// Whole, anticlockwise from the point at `centre + (radius, 0)`.
    Circle {
        /// The point at the centre.
        centre: EntityId,
        /// The radius, in the sketch's units.
        radius: f64,
    },
    /// Straight segments through these points, in order. Its points are not entities of the
    /// sketch.
    Polyline(Vec<Point2>),
    /// A NURBS curve in the sketch's coordinates.
    Spline(golf_core::nurbs::Spline<Vector2>),
}

/// A condition between a sketch's entities, which [`solve`](crate::solve) makes hold.
#[derive(Clone, Debug, PartialEq)]
pub enum Constraint {
    /// A point kept where it is.
    Fixed(EntityId),
    /// Two points at one place.
    Coincident(EntityId, EntityId),
    /// A line and an arc or circle, or two arcs or circles, touching: on the side of the line the
    /// centre is on, and from outside or inside as the two are nearer to.
    Tangent(EntityId, EntityId),
    /// Two points, or a point and a line, this far apart. A point keeps the side of the line it
    /// is on.
    Distance(EntityId, EntityId, f64),
    /// The second line turned this many radians anticlockwise from the first.
    Angle(EntityId, EntityId, f64),
    /// Two lines in one direction or opposite directions.
    Parallel(EntityId, EntityId),
    /// Two lines at right angles.
    Perpendicular(EntityId, EntityId),
    /// A line along x.
    Horizontal(EntityId),
    /// A line along y.
    Vertical(EntityId),
    /// An arc's or circle's radius.
    Radius(EntityId, f64),
    /// A point on the circle of an arc or circle. It may lie past the ends of an arc.
    OnCircle {
        /// The point.
        point: EntityId,
        /// The arc or circle.
        circle: EntityId,
    },
    /// Two lines of one length, or two arcs or circles of one radius.
    Equal(EntityId, EntityId),
    /// A point halfway between a line's ends.
    Midpoint {
        /// The point.
        point: EntityId,
        /// The line.
        line: EntityId,
    },
    /// Two points, each the other's reflection in a line.
    Symmetric {
        /// The points.
        points: [EntityId; 2],
        /// The line they are reflected in.
        line: EntityId,
    },
}

/// The points and curves of a sketch on a surface, and the constraints between them.
#[derive(Clone, Debug)]
pub struct Sketch {
    /// The plane or surface the sketch lies on.
    pub on: SketchSurface,
    /// The points and curves, each named by its index as an [`EntityId`].
    pub entities: Vec<Entity>,
    /// The conditions [`solve`](crate::solve) makes hold.
    pub constraints: Vec<Constraint>,
}

impl Sketch {
    /// An empty sketch on `on`.
    pub fn new(on: SketchSurface) -> Self {
        Self {
            on,
            entities: Vec::new(),
            constraints: Vec::new(),
        }
    }

    /// Adds `entity` and returns its id. Nothing checks that the ids it refers to exist.
    pub fn add(&mut self, entity: Entity) -> EntityId {
        self.entities.push(entity);
        EntityId(self.entities.len() - 1)
    }

    /// Adds a point at `p` and returns its id.
    pub fn point(&mut self, p: Point2) -> EntityId {
        self.add(Entity::Point(p))
    }

    /// The segment from `a` to `b`, with a point of its own at each end.
    pub fn segment(&mut self, a: Point2, b: Point2) -> EntityId {
        let (start, end) = (self.point(a), self.point(b));
        self.add(Entity::Line { start, end })
    }

    /// The closed polygon through `corners`, its sides sharing a point at each corner.
    pub fn polygon(&mut self, corners: &[Point2]) -> Vec<EntityId> {
        let points = corners.iter().map(|&c| self.point(c)).collect::<Vec<_>>();
        let n = points.len();
        (0..n)
            .map(|i| {
                self.add(Entity::Line {
                    start: points[i],
                    end: points[(i + 1) % n],
                })
            })
            .collect()
    }

    /// The circle about `centre` of `radius`.
    pub fn circle(&mut self, centre: Point2, radius: f64) -> EntityId {
        let centre = self.point(centre);
        self.add(Entity::Circle { centre, radius })
    }

    /// The arc about `centre` from `start`, turning `angle` radians, anticlockwise where positive:
    /// one turned the other way is the arc run anticlockwise from its far end. An angle of a whole
    /// turn either way is the whole circle; one of none, or of more than a turn, is refused.
    pub fn arc(
        &mut self,
        centre: Point2,
        start: Point2,
        angle: f64,
    ) -> Result<EntityId, SketchError> {
        if !(angle != 0. && angle.abs() <= TAU) {
            return Err(SketchError::Geometry(
                golf_core::geometry::GeometryError::Arc(angle),
            ));
        }
        let end = match angle.abs() == TAU {
            true => start,
            false => centre + real::rotation2(angle) * (start - centre),
        };
        let (from, to) = match angle > 0. {
            true => (start, end),
            false => (end, start),
        };
        let centre = self.point(centre);
        let (start, end) = (self.point(from), self.point(to));
        Ok(self.add(Entity::Arc { centre, start, end }))
    }

    /// The arc from `a` through `b` to `c`.
    pub fn arc_through(
        &mut self,
        a: Point2,
        b: Point2,
        c: Point2,
    ) -> Result<EntityId, SketchError> {
        let (_, isometry) = Circle::through(&a, &b, &c)?;
        let centre = isometry * Point2::ZERO;
        // Anticlockwise where `b` is to the right of the way from `a` to `c`.
        let (from, to) = match (c - a).perp_dot(b - a) < 0. {
            true => (a, c),
            false => (c, a),
        };
        let centre = self.point(centre);
        let (start, end) = (self.point(from), self.point(to));
        Ok(self.add(Entity::Arc { centre, start, end }))
    }

    /// The point entity `id` is.
    pub fn point_at(&self, id: EntityId) -> Result<Point2, SketchError> {
        match self.entities.get(id.0) {
            Some(Entity::Point(p)) => Ok(*p),
            Some(_) => Err(SketchError::NotAPoint(id)),
            None => Err(SketchError::NoEntity(id)),
        }
    }

    /// The curve of entity `id` in standard position and the isometry that places it, or `None`
    /// for a point.
    pub fn pcurve(&self, id: EntityId) -> Result<Option<Pcurve>, SketchError> {
        let entity = self.entities.get(id.0).ok_or(SketchError::NoEntity(id))?;
        let (curve, isometry) = match entity {
            Entity::Point(_) => return Ok(None),
            Entity::Line { start, end } => {
                let (line, isometry) =
                    Line::between(&self.point_at(*start)?, &self.point_at(*end)?)?;
                (Curve::Line(line), isometry)
            }
            Entity::Arc { centre, start, end } => {
                let [c, a, b] = [*centre, *start, *end].map(|p| self.point_at(p));
                let (c, a, b) = (c?, a?, b?);
                let radius = (a - c).length();
                let turn = real::atan2((a - c).perp_dot(b - c), (a - c).dot(b - c));
                let angle = match turn.rem_euclid(TAU) {
                    turned if turned > 0. => turned,
                    _ => TAU,
                };
                // Anticlockwise from `start` is towards its radius turned a quarter.
                let towards = golf_spaces::Vector2::new(-(a - c).y, (a - c).x);
                let (circle, isometry) = Circle::from_centre(&c, &a, &towards, angle * radius)?;
                (Curve::Circle(circle), isometry)
            }
            Entity::Circle { centre, radius } => {
                let isometry = Isometry2::from_translation(self.point_at(*centre)?);
                (Curve::Circle(Circle::full(*radius)?), isometry)
            }
            Entity::Polyline(points) => (
                Curve::Polyline(Polyline::new(points.clone())?),
                Isometry2::IDENTITY,
            ),
            Entity::Spline(nurbs) => {
                let (curve, isometry) = NurbsCurve::standardised(nurbs.clone())?;
                (Curve::Nurbs(curve), isometry)
            }
        };
        Ok(Some(Pcurve::new(
            curve,
            golf_spaces::Rigid::new(isometry).map_err(golf_core::geometry::GeometryError::from)?,
        )))
    }
}
