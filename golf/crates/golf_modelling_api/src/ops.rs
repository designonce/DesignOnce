/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::FrameMode;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Spiral;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::nurbs::Spline;
use golf_sketch::Profile;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_surfacing::FrameOptions;
use golf_surfacing::PathSegment;
use golf_surfacing::SeparationOptions;

use crate::Axis;
use crate::Chain;
use crate::ErrorKind;
use crate::Location;
use crate::LoftMatching;
use crate::LoftPath;
use crate::ModelError;
use crate::Part;
use crate::Result;
use crate::Sketch;
use crate::SplineBuilder;
use crate::placement::ANGULAR_TOLERANCE;
use crate::sketch::JOIN;
use crate::spline::build123d_spline;

/// A path in space to sweep along: lines and arcs end to end, a helix, a tapered helix, or a
/// spline.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    route: Route,
}

/// Paths end to end round a closed loop, each run either way along: a section of [`Part::skin`].
#[derive(Clone, Debug, PartialEq)]
pub struct PathLoop {
    paths: Vec<Path>,
}

impl PathLoop {
    /// The loop of `paths` in order round it. Whether they join end to end is checked where the
    /// loop is used.
    pub fn new(paths: Vec<Path>) -> Result<Self> {
        if paths.is_empty() {
            return Err(ModelError::invalid("path_loop", "a loop needs paths"));
        }
        Ok(Self { paths })
    }

    /// The paths, in order round the loop.
    pub fn paths(&self) -> &[Path] {
        &self.paths
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Route {
    Pieces(Vec<PathSegment>),
    Helix {
        /// About z, from `(radius, 0, 0)`, turning anticlockwise about +z as it rises.
        helix: Sinusoid<Vector3>,
        placement: golf_spaces::Rigid<Isometry3>,
    },
    /// A helix whose radius changes linearly with the angle, placed as [`Helix`](Self::Helix) is.
    Taper {
        spiral: Spiral<Vector3>,
        placement: golf_spaces::Rigid<Isometry3>,
    },
    Spline(Spline<Vector3>),
    /// Routes of the other kinds end to end, a helix or a spline among them, no two runs of lines
    /// and arcs one after the other.
    Joined(Vec<Route>),
}

impl Route {
    /// The route's parts: those of a joined route, or the route itself.
    fn parts(&self) -> &[Route] {
        match self {
            Route::Joined(routes) => routes,
            route => core::slice::from_ref(route),
        }
    }

    fn start(&self) -> Option<Point3> {
        match self {
            Route::Pieces(pieces) => pieces.first().map(PathSegment::start),
            Route::Joined(routes) => routes.first()?.start(),
            _ => self
                .curve()
                .ok()
                .map(|c| c.isometry * c.geometry.point(Umm(0.))),
        }
    }

    fn end(&self) -> Option<Point3> {
        match self {
            Route::Pieces(pieces) => pieces.last()?.end().ok(),
            Route::Joined(routes) => routes.last()?.end(),
            _ => self
                .curve()
                .ok()
                .map(|c| c.isometry * c.geometry.point(Umm(c.geometry.span()))),
        }
    }

    fn start_direction(&self) -> Option<Vector3> {
        match self {
            Route::Pieces(pieces) => pieces.first()?.directions().map(|[d, _]| d),
            Route::Joined(routes) => routes.first()?.start_direction(),
            _ => {
                let c = self.curve().ok()?;
                let tangent = c.isometry.rotation() * c.geometry.tangent(Umm(0.));
                if let Curve::Nurbs(nurbs) = c.as_geometry()
                    && let Some(bounds) = nurbs
                        .spline()
                        .bezier_segments()
                        .first()
                        .and_then(|span| span.derivative_bounds::<2>())
                {
                    return tangent.try_normalize_over(golf_spaces::rounding::of(bounds[1]));
                }
                tangent.try_normalize()
            }
        }
    }

    /// A helix or spline as a placed curve whose `u` runs from zero along it.
    fn curve(&self) -> Result<Placed<Curve<Vector3>>> {
        let failed = |e: GeometryError| ModelError::new(ErrorKind::Failed, "path", e.to_string());
        match self {
            Route::Pieces(_) => Err(ModelError::invalid("path", "a path of lines and arcs")),
            Route::Joined(_) => Err(ModelError::invalid("path", "a path of joined paths")),
            Route::Helix { helix, placement } => Ok(Placed::new((*helix).into(), *placement)),
            Route::Taper { spiral, placement } => Ok(Placed::new((*spiral).into(), *placement)),
            Route::Spline(spline) => Ok(Placed::new(
                Curve::Nurbs(golf_core::geometry::NurbsCurve::new(spline.clone()).map_err(failed)?),
                golf_spaces::Rigid::IDENTITY,
            )),
        }
    }

    fn space_curves(&self) -> Result<Vec<(SpaceCurve, (Umm, Umm))>> {
        let failed = |e: GeometryError| ModelError::geometry(e).during("path");
        let pieces = match self {
            Route::Pieces(pieces) => pieces,
            Route::Joined(routes) => {
                let curves = routes
                    .iter()
                    .map(Route::space_curves)
                    .collect::<Result<Vec<_>>>()?;
                return Ok(curves.into_iter().flatten().collect());
            }
            _ => {
                let curve = self.curve()?;
                let span = curve.geometry.span();
                return Ok(vec![(
                    SpaceCurve::Free(std::sync::Arc::new(curve)),
                    (Umm(0.), Umm(span)),
                )]);
            }
        };
        pieces
            .iter()
            .map(|piece| {
                let (curve, isometry) = match *piece {
                    PathSegment::Line { from, to } => {
                        let (line, isometry) = Line::between(&from, &to).map_err(failed)?;
                        (Curve::Line(line), isometry)
                    }
                    PathSegment::Arc {
                        centre,
                        axis,
                        from,
                        angle,
                    } => {
                        let towards = axis.cross(from - centre);
                        let length = (from - centre).length() * angle;
                        let (circle, isometry) =
                            Circle::from_centre(&centre, &from, &towards, length)
                                .map_err(failed)?;
                        (Curve::Circle(circle), isometry)
                    }
                };
                let span = curve.span();
                let isometry = golf_spaces::Rigid::new(isometry).map_err(|e| failed(e.into()))?;
                Ok((SpaceCurve::free(curve, isometry), (Umm(0.), Umm(span))))
            })
            .collect()
    }
}

impl Path {
    fn of_pieces(pieces: Vec<PathSegment>) -> Result<Self> {
        for piece in &pieces {
            piece.motion().map_err(ModelError::geometry)?;
        }
        Ok(Self {
            route: Route::Pieces(pieces),
        })
    }

    /// The straight line from `from` to `to`.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the points are within a
    /// millionth of a millimetre of each other.
    pub fn line(from: Point3, to: Point3) -> Result<Self> {
        if (to - from).length() <= JOIN {
            return Err(ModelError::invalid("line", "a line needs two points apart"));
        }
        Self::of_pieces(vec![PathSegment::Line { from, to }])
    }

    /// The lines through the points in turn.
    pub fn polyline(points: &[Point3]) -> Result<Self> {
        if points.len() < 2 {
            return Err(ModelError::invalid(
                "polyline",
                "a polyline needs two or more points",
            ));
        }
        let lines = points
            .windows(2)
            .map(|w| Self::line(w[0], w[1]))
            .collect::<Result<Vec<_>>>()?;
        Self::of_pieces(
            lines
                .iter()
                .flat_map(|l| l.pieces().iter().copied())
                .collect(),
        )
    }

    /// The arc from `from` turning `angle` degrees about the axis through `centre` along `axis`,
    /// anticlockwise looking against it.
    pub fn arc(centre: Point3, axis: Vector3, from: Point3, angle: f64) -> Result<Self> {
        let axis = Axis::new(centre, axis).map_err(|e| ModelError::geometry(e).during("arc"))?;
        if angle == 0. || !angle.is_finite() {
            return Err(ModelError::invalid("arc", "an arc needs a turn"));
        }
        if (from - centre).cross(axis.direction()).length() <= JOIN {
            return Err(ModelError::invalid("arc", "the arc's start is on its axis"));
        }
        Self::of_pieces(vec![PathSegment::Arc {
            centre,
            axis: axis.direction(),
            from,
            angle: angle.to_radians(),
        }])
    }

    /// The arc from `a` through `b` to `c`.
    pub fn arc_through(a: Point3, b: Point3, c: Point3) -> Result<Self> {
        let (u, v) = (b - a, c - a);
        let w = u.cross(v);
        if w.length() <= JOIN * JOIN {
            return Err(ModelError::invalid(
                "arc_through",
                "the three points are on one line",
            ));
        }
        let centre = a
            + (v.cross(w) * u.length_squared() + w.cross(u) * v.length_squared())
                / (2. * w.length_squared());
        let n = w.normalize();
        let (ra, rc) = (a - centre, c - centre);
        let angle = golf_spaces::real::atan2(ra.cross(rc).dot(n), ra.dot(rc)).rem_euclid(TAU);
        Self::arc(centre, n, a, angle.to_degrees())
    }

    /// The helix of `radius` rising `pitch` each turn to `height`, moved by `placement` from its
    /// standard position: about the z axis, starting at `(radius, 0, 0)` and turning anticlockwise
    /// about +z as it rises. A negative pitch makes it left-handed: it rises the pitch's size each
    /// turn, turning clockwise.
    pub fn helix_placed(
        radius: f64,
        pitch: f64,
        height: f64,
        placement: &Location,
    ) -> Result<Self> {
        Self::helix_tapered_placed(radius, radius, pitch, height, placement)
    }

    /// The helix of [`Self::helix_placed`] whose distance from its axis changes linearly with the
    /// angle, from `start_radius` at its start to `end_radius` at `height`. Equal radii give
    /// [`Self::helix_placed`]'s helix; radii that differ at all give a tapered one.
    pub fn helix_tapered_placed(
        start_radius: f64,
        end_radius: f64,
        pitch: f64,
        height: f64,
        placement: &Location,
    ) -> Result<Self> {
        if ![start_radius, end_radius]
            .iter()
            .all(|r| r.is_finite() && *r > 0.)
        {
            return Err(ModelError::invalid(
                "helix",
                "a helix needs a positive radius",
            ));
        }
        if !(height.is_finite() && height > 0.) {
            return Err(ModelError::invalid(
                "helix",
                "a helix needs a positive height",
            ));
        }
        if !(pitch.is_finite() && pitch != 0.) {
            return Err(ModelError::invalid(
                "helix",
                "a helix needs a pitch that is finite and not zero",
            ));
        }
        let invalid = |e: GeometryError| ModelError::invalid("helix", e.to_string());
        let placement = placement.pose();
        // Negative turns turn clockwise; the helix rises either way.
        let turns = height / pitch;
        let route = match start_radius == end_radius {
            true => Route::Helix {
                helix: Sinusoid::helix(start_radius, pitch.abs(), turns).map_err(invalid)?,
                placement,
            },
            false => Route::Taper {
                spiral: Spiral::helix(start_radius, end_radius, pitch.abs(), turns)
                    .map_err(invalid)?,
                placement,
            },
        };
        Ok(Self { route })
    }

    /// The helix about `axis` of `radius`, rising `pitch` each turn to `height` along the axis's
    /// direction and turning anticlockwise about it. It starts at `radius` from the axis's origin,
    /// towards the part of `start` across the axis; `start` must not be along the axis.
    pub fn helix_about(
        axis: &Axis,
        start: Vector3,
        radius: f64,
        pitch: f64,
        height: f64,
    ) -> Result<Self> {
        Self::helix_tapered_about(axis, start, radius, radius, pitch, height)
    }

    /// The helix of [`Self::helix_about`] whose distance from the axis changes linearly with the
    /// angle, from `start_radius` at its start to `end_radius` at `height`.
    pub fn helix_tapered_about(
        axis: &Axis,
        start: Vector3,
        start_radius: f64,
        end_radius: f64,
        pitch: f64,
        height: f64,
    ) -> Result<Self> {
        if start.cross(axis.direction()).length() <= ANGULAR_TOLERANCE * start.length() {
            return Err(ModelError::invalid(
                "helix",
                "the helix's start must be off its axis",
            ));
        }
        let placement = isometry_from_axes(axis.origin(), axis.direction(), start)
            .map_err(|e| ModelError::invalid("helix", e.to_string()))?;
        Self::helix_tapered_placed(
            start_radius,
            end_radius,
            pitch,
            height,
            &Location::from_pose(placement)?,
        )
    }

    /// The helix build123d's `Helix(pitch, height, radius, center, direction)` makes: about the
    /// axis through `centre` along `direction`, turning anticlockwise about it, rising `pitch` each
    /// turn to `height`, or falling against it for a negative height. It starts where build123d's
    /// does, for any direction.
    pub fn helix(
        pitch: f64,
        height: f64,
        radius: f64,
        centre: Point3,
        direction: Vector3,
    ) -> Result<Self> {
        Self::helix_tapered(pitch, height, radius, radius, centre, direction)
    }

    /// The helix of [`Self::helix`] whose distance from the axis changes linearly with the angle,
    /// from `start_radius` at its start to `end_radius` at its end.
    pub fn helix_tapered(
        pitch: f64,
        height: f64,
        start_radius: f64,
        end_radius: f64,
        centre: Point3,
        direction: Vector3,
    ) -> Result<Self> {
        let axis =
            Axis::new(centre, direction).map_err(|e| ModelError::geometry(e).during("helix"))?;
        let start = build123d_helix_start(axis.direction());
        let (axis, height) = match height < 0. {
            true => (
                Axis::new(centre, -axis.direction()).map_err(ModelError::geometry)?,
                -height,
            ),
            false => (axis, height),
        };
        Self::helix_tapered_about(&axis, start, start_radius, end_radius, pitch, height)
    }

    /// The spline build123d's `Spline(*points, tangents=tangents)` makes, leaving the first point
    /// and reaching the last along the tangents where given.
    pub fn spline(points: &[Point3], tangents: Option<[Vector3; 2]>) -> Result<Self> {
        Ok(Self {
            route: Route::Spline(build123d_spline(points, tangents)?),
        })
    }

    /// The NURBS curve of `degree` through the control `points`, with `weights` where it is
    /// rational, over the whole knot vector `knots`: as many knots as points and `degree` and one
    /// more. The curve must be clamped, starting and ending at its first and last points.
    pub fn nurbs(
        degree: usize,
        points: &[Point3],
        weights: Option<&[f64]>,
        knots: &[f64],
    ) -> Result<Self> {
        let invalid =
            |e: golf_core::geometry::GeometryError| ModelError::invalid("nurbs", e.to_string());
        let knots =
            golf_core::nurbs::KnotVector::new(knots.to_vec(), degree, false).map_err(invalid)?;
        let curve =
            Spline::new(knots, points.to_vec(), weights.map(<[f64]>::to_vec)).map_err(invalid)?;
        Ok(Self {
            route: Route::Spline(curve),
        })
    }

    /// The path along a spline the builder makes.
    pub fn spline_from(builder: &SplineBuilder<Vector3>) -> Result<Self> {
        Ok(Self {
            route: Route::Spline(builder.build()?),
        })
    }

    /// This path followed by `next`, which should start where this one ends: lines, arcs, helices
    /// and splines in any order.
    pub fn then(&self, next: &Path) -> Result<Self> {
        let mut routes = self
            .route
            .parts()
            .iter()
            .chain(next.route.parts())
            .cloned()
            .fold(Vec::<Route>::new(), |mut routes, route| {
                match (routes.last_mut(), route) {
                    (Some(Route::Pieces(before)), Route::Pieces(after)) => before.extend(after),
                    (_, route) => routes.push(route),
                }
                routes
            });
        let route = match routes.len() {
            1 => routes.remove(0),
            _ => Route::Joined(routes),
        };
        Ok(Self { route })
    }

    /// The point the path starts at, or `None` where its curve cannot be made.
    pub fn start(&self) -> Option<Point3> {
        self.route.start()
    }

    /// The point the path ends at, or `None` where its curve cannot be made.
    pub fn end(&self) -> Option<Point3> {
        self.route.end()
    }

    /// The unit direction the path leaves its start in.
    pub fn start_direction(&self) -> Option<Vector3> {
        self.route.start_direction()
    }

    /// The lines and arcs of the path; none for a path with a helix or a spline.
    pub fn pieces(&self) -> &[PathSegment] {
        match &self.route {
            Route::Pieces(pieces) => pieces,
            _ => &[],
        }
    }

    /// Each piece of the path as a free curve, over the range of its `u` the piece covers.
    pub(crate) fn space_curves(&self) -> Result<Vec<(SpaceCurve, (Umm, Umm))>> {
        self.route.space_curves()
    }

    /// Each piece of the path as a free curve placed in space.
    fn free_curves(&self, operation: &'static str) -> Result<Vec<Placed<Curve<Vector3>>>> {
        self.space_curves()?
            .into_iter()
            .map(|(curve, _)| match curve {
                SpaceCurve::Free(curve) => Ok((*curve).clone()),
                _ => Err(ModelError::invalid(operation, "a path on a surface")),
            })
            .collect()
    }
}

/// The unit direction across `direction` in which build123d's helix starts. It has no component
/// along the axis where `direction` is smallest, preferring y, then x, to z where sizes tie. Of
/// the other two axes, along the larger it is minus `direction` along the smaller, and along the
/// smaller it is `direction` along the larger, the later axis counting as larger where they tie.
fn build123d_helix_start(direction: Vector3) -> Vector3 {
    let size = direction.abs();
    let (i, j) = if size.y <= size.x && size.y <= size.z {
        (0, 2)
    } else if size.x <= size.z {
        (1, 2)
    } else {
        (0, 1)
    };
    let mut start = Vector3::ZERO;
    if size[j] >= size[i] {
        (start[i], start[j]) = (direction[j], -direction[i]);
    } else {
        (start[i], start[j]) = (-direction[j], direction[i]);
    }
    start.normalize()
}

/// Whether a sweep of a sketch makes a solid, or its faces other than the caps as sheets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    Capped,
    Open,
}

type Built = core::result::Result<
    (golf_core::part::Part, golf_core::part::OperationRecord),
    golf_ops::OpError,
>;

/// `region` with each loop of one spline cut into two halves, so that the sides it sweeps are
/// extrusions with ends, which a draft carries on to meet each other.
fn halved_spline_loops(region: &golf_sketch::Region) -> Result<golf_sketch::Region, GeometryError> {
    let halved = |wire: &golf_sketch::Wire| -> Result<golf_sketch::Wire, GeometryError> {
        match wire.curves.as_slice() {
            [c] if matches!(c.pcurve.curve(), Curve::Nurbs(_)) => {
                let span = c.pcurve.span();
                let mut curves = [(0., span / 2.), (span / 2., span)]
                    .into_iter()
                    .map(|(from, to)| {
                        Ok(golf_sketch::WireCurve {
                            pcurve: c.pcurve.trimmed(from, to)?,
                            reversed: c.reversed,
                        })
                    })
                    .collect::<Result<Vec<_>, GeometryError>>()?;
                if c.reversed {
                    curves.reverse();
                }
                Ok(golf_sketch::Wire {
                    curves,
                    closed: wire.closed,
                })
            }
            _ => Ok(wire.clone()),
        }
    };
    Ok(golf_sketch::Region {
        outer: halved(&region.outer)?,
        holes: region.holes.iter().map(halved).collect::<Result<_, _>>()?,
    })
}

/// `build` of a region; a chain is refused, since a capped builder makes a solid.
fn capped(profile: Profile<'_>, build: impl FnOnce(&golf_sketch::Region) -> Built) -> Built {
    match profile {
        Profile::Region(region) => build(region),
        Profile::Chain(_) => Err(golf_ops::OpError::Invalid("an open chain cannot be capped")),
    }
}

impl Sketch {
    /// Each region swept by `build`, and the parts fused.
    fn each_region(
        &self,
        operation: &'static str,
        build: impl Fn(&golf_sketch::Region) -> Built,
    ) -> Result<Part> {
        self.each_region_as(operation, Ends::Capped, |p| capped(p, &build))
    }

    /// Each region, or a chain's open wire, swept by `build`: the solids fused where `ends` is
    /// capped, and the sheets gathered into one part where it is open.
    fn each_region_as(
        &self,
        operation: &'static str,
        ends: Ends,
        build: impl Fn(Profile<'_>) -> Built,
    ) -> Result<Part> {
        let regions = self.regions(operation)?;
        let parts = regions
            .iter()
            .map(Profile::Region)
            .chain(self.chains().into_iter().map(Profile::Chain))
            .map(|p| Part::made(operation, build(p)))
            .collect::<Result<Vec<_>>>()?;
        match ends {
            Ends::Capped => Part::fused_made(operation, parts),
            Ends::Open => Part::gathered_made(operation, parts),
        }
    }

    /// A sheet for each region of the sketch, gathered into one part and not fused: the face of the
    /// sketch's plane the region bounds, with a hole for each of its holes and an edge for each
    /// curve. Each face's normal is the plane's.
    pub fn face(&self) -> Result<Part> {
        let operation = "face";
        let plane = self.plane().isometry()?;
        let parts = self
            .regions(operation)?
            .iter()
            .map(|r| Part::made(operation, golf_ops::face_from_region(r, plane.raw())))
            .collect::<Result<Vec<_>>>()?;
        Part::gathered_made(operation, parts)
    }

    /// The solid the sketch sweeps moving `distance` along its plane's normal, or against it where
    /// negative.
    pub fn extrude(&self, distance: f64) -> Result<Part> {
        let plane = self.plane().isometry()?;
        self.each_region("extrude", |r| golf_ops::extrude(r, plane.raw(), distance))
    }

    /// The sides of [`Sketch::extrude`] without its caps: a sheet for the sides of each loop of
    /// each region, gathered into one part and not fused.
    pub fn extrude_open(&self, distance: f64) -> Result<Part> {
        let plane = self.plane().isometry()?;
        self.each_region_as("extrude_open", Ends::Open, |p| {
            golf_ops::extrude_open(p, plane.raw(), distance)
        })
    }

    /// The solid the sketch sweeps moving `distance` either way along its plane's normal.
    pub fn extrude_both_ways(&self, distance: f64) -> Result<Part> {
        let back = -self.plane().z_dir * distance;
        self.moved(&Location::translation(back.x, back.y, back.z)?)?
            .extrude(2. * distance)
            .map_err(|e| e.during("extrude_both_ways"))
    }

    /// The solid the sketch sweeps moving `distance` along `direction`, or against it where
    /// negative. The direction may lean from the plane's normal: every point of the sketch moves
    /// the same way, so the sides run along `direction` and the far end is the sketch moved
    /// `distance` along it. A direction in the sketch's plane sweeps no volume and is
    /// `InvalidArgument`.
    pub fn extrude_along(&self, direction: Vector3, distance: f64) -> Result<Part> {
        let operation = "extrude_along";
        let direction = Axis::new(Point3::ZERO, direction)
            .map_err(|e| ModelError::geometry(e).during(operation))?
            .direction();
        let normal = self.plane().z_dir;
        // Along the normal to within the angle placements are compared to, [`Sketch::extrude`]
        // makes the same solid, with the sides of its lines and arcs planes and cylinders.
        if direction.cross(normal).length() <= ANGULAR_TOLERANCE {
            return self
                .extrude(distance * direction.dot(normal).signum())
                .map_err(|e| e.during(operation));
        }
        if !distance.is_finite() || distance == 0. {
            return Err(ModelError::invalid(
                operation,
                "an extrusion needs a finite, non-zero distance",
            ));
        }
        // A sweep without turning along a straight path is the leaning extrusion; it refuses a
        // path that does not rise along the normal, which is a direction in the plane.
        let from = self.plane().origin;
        let failed = |e: GeometryError| ModelError::geometry(e).during(operation);
        let (line, isometry) =
            Line::between(&from, &(from + direction * distance)).map_err(failed)?;
        let isometry = golf_spaces::Rigid::new(isometry).map_err(|e| failed(e.into()))?;
        let path = [Placed::new(Curve::Line(line), isometry)];
        let plane = self.plane().isometry()?;
        self.each_region(operation, |r| {
            golf_ops::sweep_translated(r, plane.raw(), &path)
        })
    }

    /// The solid the sketch sweeps moving `distance` along its plane's normal, or against it where
    /// negative, its sides turned by `angle` degrees about where they meet the sketch's plane: in,
    /// so that the solid narrows away from the sketch, where the angle is positive. Holes widen
    /// where the outside narrows. A spline's side is the sweep of a straight line along it, square
    /// to it, carried on past its ends to meet the sides beside it where they move apart. A loop of
    /// one spline is cut into two halves, each with its own side. A spline whose curvature jumps is
    /// unsupported.
    pub fn extrude_tapered(&self, distance: f64, angle: f64) -> Result<Part> {
        self.tapered("extrude_tapered", distance, angle, false)
    }

    /// [`Sketch::extrude_tapered`], with each corner the sides move apart at filled by a cone
    /// about the plane's normal with its apex at the corner, so that each section across the
    /// normal is the sketch grown or shrunk with round corners.
    pub fn extrude_tapered_rounded(&self, distance: f64, angle: f64) -> Result<Part> {
        self.tapered("extrude_tapered_rounded", distance, angle, true)
    }

    fn tapered(
        &self,
        operation: &'static str,
        distance: f64,
        angle: f64,
        rounded: bool,
    ) -> Result<Part> {
        if angle == 0. {
            return self.extrude(distance).map_err(|e| e.during(operation));
        }
        let plane = self.plane();
        let iso = plane.isometry()?;
        let neutral = golf_surfacing::Through {
            point: plane.origin,
            direction: plane.z_dir * distance.signum(),
        };
        let turn = angle.to_radians();
        self.each_region(operation, |r| {
            let r = &halved_spline_loops(r)?;
            if rounded && golf_ops::taper_opens_corners(r, turn) {
                return golf_ops::extrude_tapered_rounded(r, iso.raw(), distance, turn);
            }
            let (mut part, mut made) = golf_ops::extrude(r, iso.raw(), distance)?;
            let mut sides = Vec::new();
            for (key, _) in part.faces() {
                let s = part.face(key)?.surface()?;
                let normal = s.isometry.rotation() * Vector3::Z;
                if !matches!(s.as_geometry(), golf_core::geometry::Surface::Plane(_))
                    || normal.cross(plane.z_dir).length() > ANGULAR_TOLERANCE
                {
                    sides.push(key);
                }
            }
            let drafted = golf_ops::draft(&mut part, &sides, &neutral, turn)?;
            made.revisions.then(&drafted.revisions)?;
            made.output = part.key();
            made.made = part.entities().collect();
            made.tolerances.extend(drafted.tolerances);
            Ok((part, made))
        })
    }

    /// The solid the sketch sweeps turning a positive `angle` degrees about the axis, anticlockwise
    /// looking against its direction: all the way round for 360 or more. An axis off the sketch's
    /// plane, or one the sketch lies on both sides of, is refused.
    pub fn revolve(&self, axis: &Axis, angle: f64) -> Result<Part> {
        self.revolve_as("revolve", Ends::Capped, axis, angle)
    }

    /// The faces of [`Sketch::revolve`] that the curves sweep, without the sketch at the start and
    /// end of the turn: sheets, gathered into one part and not fused. All the way round, a region's
    /// sheets are closed.
    pub fn revolve_open(&self, axis: &Axis, angle: f64) -> Result<Part> {
        self.revolve_as("revolve_open", Ends::Open, axis, angle)
    }

    fn revolve_as(
        &self,
        operation: &'static str,
        ends: Ends,
        axis: &Axis,
        angle: f64,
    ) -> Result<Part> {
        let axis = self.axis_in_plane(operation, axis)?;
        let (lo, hi) = self.side_range(axis.origin, axis.direction.normalize())?;
        if lo < -JOIN && hi > JOIN {
            return Err(ModelError::invalid(
                operation,
                "the sketch lies on both sides of the axis",
            ));
        }
        let iso = self.plane().isometry()?;
        let turn = angle.to_radians();
        self.each_region_as(operation, ends, |p| match ends {
            Ends::Capped => capped(p, |r| golf_ops::revolve(r, iso.raw(), axis, turn)),
            Ends::Open => golf_ops::revolve_open(p, iso.raw(), axis, turn),
        })
    }

    /// `axis` in the sketch's coordinates; refused where it does not lie in the sketch's plane.
    fn axis_in_plane(&self, operation: &'static str, axis: &Axis) -> Result<golf_ops::Axis> {
        let plane = self.plane();
        let origin = plane.to_local(axis.origin());
        let direction = plane.to_local(plane.origin + axis.direction());
        if origin.z.abs() > JOIN || direction.z.abs() > ANGULAR_TOLERANCE {
            return Err(ModelError::invalid(
                operation,
                "the axis must lie in the sketch's plane",
            ));
        }
        Ok(golf_ops::Axis {
            origin: Point2::new(origin.x, origin.y),
            direction: Vector2::new(direction.x, direction.y),
        })
    }

    /// The solid the sketch sweeps turning about `axis`, anticlockwise looking against its
    /// direction, and advancing `pitch` along it each turn, until it has advanced `height`. The
    /// sketch stays in the plane through the axis, so that plane cuts the solid in the sketch,
    /// repeated every pitch. A negative pitch turns clockwise (left-handed) and still advances.
    ///
    /// The axis lies in the sketch's plane, and the sketch on one side of it, off it. Each curve
    /// sweeps a helicoid face, and each corner an exact helix; the sketch caps both ends, in planes
    /// through the axis. A sketch as long along the axis as the pitch's size, or longer, is
    /// refused: the turns would overlap.
    pub fn sweep_helical(&self, axis: &Axis, pitch: f64, height: f64) -> Result<Part> {
        self.sweep_helical_as("sweep_helical", Ends::Capped, axis, pitch, height, 0.)
    }

    /// [`Sketch::sweep_helical`], with every point also moving towards the axis as it advances,
    /// along a line `angle` degrees from the axis; away from it where `angle` is negative. A sketch
    /// that would reach the axis before it has advanced `height` is refused.
    pub fn sweep_helical_tapered(
        &self,
        axis: &Axis,
        pitch: f64,
        height: f64,
        angle: f64,
    ) -> Result<Part> {
        self.sweep_helical_as(
            "sweep_helical_tapered",
            Ends::Capped,
            axis,
            pitch,
            height,
            angle,
        )
    }

    /// The faces of [`Sketch::sweep_helical`] other than the sketch at its two ends: sheets,
    /// gathered into one part and not fused. An open chain of the sketch sweeps a sheet of its own.
    pub fn sweep_helical_open(&self, axis: &Axis, pitch: f64, height: f64) -> Result<Part> {
        self.sweep_helical_as("sweep_helical_open", Ends::Open, axis, pitch, height, 0.)
    }

    fn sweep_helical_as(
        &self,
        operation: &'static str,
        ends: Ends,
        axis: &Axis,
        pitch: f64,
        height: f64,
        angle: f64,
    ) -> Result<Part> {
        if !(pitch.is_finite() && pitch != 0.) {
            return Err(ModelError::invalid(
                operation,
                format!("the pitch must be finite and not zero, not {pitch}"),
            ));
        }
        if !(height.is_finite() && height > 0.) {
            return Err(ModelError::invalid(
                operation,
                format!("the height must be positive and finite, not {height}"),
            ));
        }
        if !(angle.is_finite() && angle.abs() < 90.) {
            return Err(ModelError::invalid(
                operation,
                format!("the taper must be less than 90 degrees either way, not {angle}"),
            ));
        }
        let axis = self.axis_in_plane(operation, axis)?;
        let direction = axis.direction.normalize();
        let (lo, hi) = self.side_range(axis.origin, direction)?;
        if lo < -JOIN && hi > JOIN {
            return Err(ModelError::invalid(
                operation,
                "the sketch lies on both sides of the axis",
            ));
        }
        // The sketch's least distance from the axis, on the side it is on.
        let nearest = match hi > JOIN {
            true => lo,
            false => -hi,
        };
        if nearest <= JOIN {
            return Err(ModelError::unsupported(
                operation,
                "a helical sweep of a sketch that touches its axis",
            ));
        }
        let (low, high) = self
            .curves()?
            .iter()
            .map(|c| c.extent(direction))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| {
                (lo.min(a), hi.max(b))
            });
        if high - low >= pitch.abs() {
            return Err(ModelError::invalid(
                operation,
                format!(
                    "the sketch is {} along the axis and the pitch is {}: the turns would overlap",
                    high - low,
                    pitch.abs()
                ),
            ));
        }
        let taper = angle.to_radians();
        if nearest - height * golf_spaces::real::tan(taper) <= JOIN {
            return Err(ModelError::invalid(
                operation,
                "the taper brings the sketch to the axis before it has advanced the height",
            ));
        }
        let iso = self.plane().isometry()?;
        let helical = golf_ops::Helical {
            pitch,
            height,
            taper,
        };
        self.each_region_as(operation, ends, |p| match ends {
            Ends::Capped => capped(p, |r| golf_ops::sweep_helical(r, iso.raw(), axis, helical)),
            Ends::Open => golf_ops::sweep_helical_open(p, iso.raw(), axis, helical),
        })
    }

    /// The solid the sketch sweeps turning about an axis anywhere, placed first on the plane
    /// through the axis as it is on the XY plane: its x out from the axis towards the part of
    /// `start` across it, its y along the axis. Then as `revolve`; `start` must not be along the
    /// axis.
    pub fn revolve_about(&self, axis: &Axis, start: Vector3, angle: f64) -> Result<Part> {
        let operation = "revolve_about";
        if start.cross(axis.direction()).length() <= ANGULAR_TOLERANCE * start.length() {
            return Err(ModelError::invalid(
                operation,
                "the revolution's start must be off its axis",
            ));
        }
        let across = start - axis.direction() * start.dot(axis.direction());
        let plane = crate::Plane::new(axis.origin(), across, across.cross(axis.direction()))
            .map_err(|e| e.during(operation))?;
        self.placed_on(&plane)?
            .revolve(axis, angle)
            .map_err(|e| e.during(operation))
    }

    /// The solid the sketch sweeps along the path, each piece of it carrying the sketch in the frame
    /// its kind has. Along lines and arcs the frame keeps the plane of each arc. Along a helix the
    /// sketch keeps its angle to the helix's axis, so each of its points follows a helix; along a
    /// tapered helix it is carried by a Frenet frame, and along a spline by a frame that turns as
    /// little as it can.
    ///
    /// The sketch is first turned about the path's start so that its plane is across the path
    /// there. Along a helix or a spline the sketch's plane must pass through the path's start; its
    /// regions may have holes and curves of any kind. Along paths joined end to end, each is swept
    /// from where the one before leaves the sketch, and the pieces fused; they must run on without
    /// a corner. A sketch facing straight back along the path is turned over in place.
    pub fn sweep(&self, path: &Path) -> Result<Part> {
        self.sweep_as("sweep", Ends::Capped, path, None)
    }

    /// [`Sketch::sweep`], with every helix, tapered helix and spline piece carried by the frame
    /// `mode` names. A Frenet frame along a spline must be proven to bend all along it, and to
    /// turn about it slowly enough that no point of the sketch moves round the path faster than
    /// along it. Otherwise it is `InvalidArgument`, naming the stretch where the path may
    /// straighten; the default frame carries the sketch there. Helices of either kind always take
    /// a Frenet frame, and any frame carries a circle about the path alike.
    pub fn sweep_with(&self, path: &Path, mode: FrameMode) -> Result<Part> {
        self.sweep_as("sweep", Ends::Capped, path, Some(mode))
    }

    /// The faces of [`Sketch::sweep`] other than its caps, where the sketch is at the path's start
    /// and end: sheets, gathered into one part and not fused. Along a closed path a region's sheets
    /// are closed.
    pub fn sweep_open(&self, path: &Path) -> Result<Part> {
        self.sweep_as("sweep_open", Ends::Open, path, None)
    }

    /// [`Sketch::sweep_open`], carried by the frame `mode` names as [`Sketch::sweep_with`] is.
    pub fn sweep_open_with(&self, path: &Path, mode: FrameMode) -> Result<Part> {
        self.sweep_as("sweep_open", Ends::Open, path, Some(mode))
    }

    fn sweep_as(
        &self,
        operation: &'static str,
        ends: Ends,
        path: &Path,
        mode: Option<FrameMode>,
    ) -> Result<Part> {
        let (start, tangent) = path
            .start()
            .zip(path.start_direction())
            .ok_or_else(|| ModelError::invalid(operation, "an empty path or one of no length"))?;
        let z = self.plane().z_dir;
        let across = z.cross(tangent);
        let profile = match across.try_normalize_over(ANGULAR_TOLERANCE) {
            // Facing back along the path, it is turned over in place rather than about an axis.
            None if z.dot(tangent) < 0. => self.turned_over()?,
            None => self.clone(),
            Some(turn_axis) => {
                let angle = golf_spaces::real::atan2(across.length(), z.dot(tangent));
                let about = Axis::new(start, turn_axis)
                    .map_err(|e| ModelError::geometry(e).during(operation))?;
                self.moved(&Location::about(&about, angle.to_degrees())?)?
            }
        };
        let iso = profile.plane().isometry()?;
        if let Route::Pieces(pieces) = &path.route {
            return profile.each_region_as(operation, ends, |p| match ends {
                Ends::Capped => capped(p, |r| golf_ops::sweep(r, iso.raw(), pieces)),
                Ends::Open => golf_ops::sweep_open(p, iso.raw(), pieces),
            });
        }
        let at = profile.plane().to_local(start);
        if at.z.abs() > JOIN {
            return Err(ModelError::invalid(
                operation,
                "the sketch's plane does not pass through the path's start",
            ));
        }
        // In the frame's coordinates at the start: about the start, its x the plane's.
        let profile = profile.translated(-at.x, -at.y)?;
        if let Route::Joined(routes) = &path.route {
            let pieces = profile.sweep_pieces(operation, routes, mode)?;
            let iso = profile.plane().isometry()?;
            return profile.each_region_as(operation, ends, |p| match ends {
                Ends::Capped => capped(p, |r| golf_ops::sweep(r, iso.raw(), &pieces)),
                Ends::Open => golf_ops::sweep_open(p, iso.raw(), &pieces),
            });
        }
        let x = profile.plane().x_dir;
        let frame = std::sync::Arc::new(profile.sweep_frame(operation, &path.route, x, mode)?);
        let range = [Umm(0.), Umm(frame.path().geometry.span())];
        let separation = SeparationOptions::default();
        profile.each_region_as(operation, ends, |p| match ends {
            Ends::Capped => capped(p, |r| {
                golf_ops::sweep_framed(r, frame.clone(), range, &separation)
            }),
            Ends::Open => golf_ops::sweep_framed_open(p, frame.clone(), range, &separation),
        })
    }

    /// The frame `mode` names along `route`, a helix or a spline, from `x` at its start, that
    /// carries this sketch, drawn about the route's start in the frame's x and y. Where `mode` is
    /// `None`, a Frenet frame along a helix of either kind and one that turns as little as it can
    /// along a spline.
    fn sweep_frame(
        &self,
        operation: &'static str,
        route: &Route,
        x: Vector3,
        mode: Option<FrameMode>,
    ) -> Result<SweepFrame> {
        let mode = mode.unwrap_or(match route {
            Route::Spline(_) => FrameMode::RotationMinimizing,
            _ => FrameMode::Frenet,
        });
        let curve = route.curve()?;
        let failed =
            |e: GeometryError| ModelError::new(ErrorKind::Failed, operation, e.to_string());
        // Any frame carries a circle about the path alike; one off it, each its own way.
        let circle = matches!(
            self.curves()?.as_slice(),
            [crate::SketchCurve::Circle { centre, .. }] if centre.length() <= JOIN
        );
        Ok(match route {
            Route::Spline(_) | Route::Taper { .. } => {
                let (lo, hi) = self.bounds()?;
                let reach = [lo, hi]
                    .iter()
                    .flat_map(|c| c.iter().map(|v| v.abs()))
                    .fold(0., f64::max);
                let options = FrameOptions {
                    profile_radius: reach * core::f64::consts::SQRT_2,
                    ..FrameOptions::default()
                };
                match mode == FrameMode::Frenet && !circle {
                    true => golf_surfacing::frenet_frame(curve, x, &options),
                    false => golf_surfacing::rotation_minimizing_frame(curve, x, &options),
                }
                .map_err(|e| ModelError::kernel(operation, e.into(), &[]))?
            }
            _ => SweepFrame::analytic(curve, x, mode).map_err(failed)?,
        })
    }

    /// The pieces of the sweep of this sketch, drawn about the start of `routes` across them, along
    /// them: their lines and arcs, and along each helix and spline the frame `mode` names, or its
    /// kind's where `None`, from where the pieces before leave the sketch.
    fn sweep_pieces(
        &self,
        operation: &'static str,
        routes: &[Route],
        mode: Option<FrameMode>,
    ) -> Result<Vec<golf_ops::SweepPiece>> {
        let failed = |e: GeometryError| ModelError::geometry(e).during(operation);
        let mut placed = self.plane().isometry()?;
        let mut pieces = Vec::new();
        for route in routes {
            if let Route::Pieces(segments) = route {
                for segment in segments {
                    let motion = segment.motion().map_err(failed)?;
                    placed = motion.compose(placed).map_err(|e| failed(e.into()))?;
                    pieces.push(golf_ops::SweepPiece::Segment(*segment));
                }
                continue;
            }
            let x = placed.rotation() * Vector3::X;
            let frame = std::sync::Arc::new(self.sweep_frame(operation, route, x, mode)?);
            let span = frame.path().geometry.span();
            let end = frame
                .derivatives::<1>(Umm(span))
                .ok_or_else(|| failed(GeometryError::UndefinedFrame))?;
            let at = isometry_from_axes(end.origin[0], end.axes[2][0], end.axes[0][0])
                .map_err(failed)?;
            placed = golf_spaces::Rigid::new(at).map_err(|e| failed(e.into()))?;
            pieces.push(golf_ops::SweepPiece::Framed {
                frame,
                range: [Umm(0.), Umm(span)],
                separation: SeparationOptions::default(),
            });
        }
        Ok(pieces)
    }

    /// The solid the sketch sweeps along the path without turning: each point of the sketch
    /// follows the path moved to start there, from where the sketch is. The path must keep rising
    /// along the sketch's normal at every point, or keep falling, a helix about an axis that leans
    /// from the normal included.
    pub fn sweep_translated(&self, path: &Path) -> Result<Part> {
        let operation = "sweep_translated";
        let curves = path.free_curves(operation)?;
        let iso = self.plane().isometry()?;
        self.each_region(operation, |r| {
            golf_ops::sweep_translated(r, iso.raw(), &curves)
        })
    }

    /// The faces of [`Sketch::sweep_translated`] other than the sketch at the path's start and
    /// end: sheets, gathered into one part and not fused. An open chain of the sketch sweeps a
    /// sheet of its own.
    pub fn sweep_translated_open(&self, path: &Path) -> Result<Part> {
        let operation = "sweep_translated_open";
        let curves = path.free_curves(operation)?;
        let iso = self.plane().isometry()?;
        self.each_region_as(operation, Ends::Open, |p| {
            golf_ops::sweep_translated_open(p, iso.raw(), &curves)
        })
    }
}

impl Chain {
    /// The sheet the chain sweeps moving `distance` along its plane's normal, or against it where
    /// negative.
    pub fn extrude_open(&self, distance: f64) -> Result<Part> {
        self.sketch.extrude_open(distance)
    }

    /// The sheet the chain sweeps turning about `axis` by `angle` degrees, as
    /// [`Sketch::revolve_open`] turns a sketch.
    pub fn revolve_open(&self, axis: &Axis, angle: f64) -> Result<Part> {
        self.sketch.revolve_open(axis, angle)
    }

    /// The sheet the chain sweeps turning about `axis` while it advances along it, as
    /// [`Sketch::sweep_helical_open`] sweeps a sketch.
    pub fn sweep_helical_open(&self, axis: &Axis, pitch: f64, height: f64) -> Result<Part> {
        self.sketch.sweep_helical_open(axis, pitch, height)
    }

    /// The sheet the chain sweeps carried along the path, as [`Sketch::sweep_open`] carries a
    /// sketch.
    pub fn sweep_open(&self, path: &Path) -> Result<Part> {
        self.sketch.sweep_open(path)
    }

    /// [`Chain::sweep_open`], carried by the frame `mode` names as [`Sketch::sweep_with`] is.
    pub fn sweep_open_with(&self, path: &Path, mode: FrameMode) -> Result<Part> {
        self.sketch.sweep_open_with(path, mode)
    }

    /// The sheet the chain sweeps along the path without turning, as
    /// [`Sketch::sweep_translated_open`] sweeps a sketch.
    pub fn sweep_translated_open(&self, path: &Path) -> Result<Part> {
        self.sketch.sweep_translated_open(path)
    }
}

impl Part {
    /// The solid through the sketches in order, each of one region, their outlines matched as
    /// `matching` says. Every region has as many holes, each matched with the hole of the next
    /// region that lies where it does, as [`Part::skin`] matches them.
    pub fn loft(sections: &[Sketch], matching: LoftMatching) -> Result<Part> {
        let build = |sections: &[(Profile<'_>, golf_core::geometry::Isometry<3>)], matching| {
            let regions = sections
                .iter()
                .map(|&(p, at)| match p {
                    Profile::Region(r) => Ok((r, at)),
                    Profile::Chain(_) => {
                        Err(golf_ops::OpError::Invalid("an open chain cannot be capped"))
                    }
                })
                .collect::<core::result::Result<Vec<_>, _>>()?;
            golf_ops::loft(&regions, matching)
        };
        let sections = sections.iter().collect::<Vec<_>>();
        Self::loft_as("loft", build, &sections, matching)
    }

    /// [`Part::loft`], running between the sketches as `path` says: by [`LoftPath::Ruled`], ruled
    /// from each to the next, with edges at the sketches between.
    pub fn loft_with(sections: &[Sketch], matching: LoftMatching, path: LoftPath) -> Result<Part> {
        let build = |sections: &[(Profile<'_>, golf_core::geometry::Isometry<3>)], matching| {
            let regions = sections
                .iter()
                .map(|&(p, at)| match p {
                    Profile::Region(r) => Ok((r, at)),
                    Profile::Chain(_) => {
                        Err(golf_ops::OpError::Invalid("an open chain cannot be capped"))
                    }
                })
                .collect::<core::result::Result<Vec<_>, _>>()?;
            golf_ops::loft_with(&regions, matching, path)
        };
        let sections = sections.iter().collect::<Vec<_>>();
        Self::loft_as("loft_with", build, &sections, matching)
    }

    /// The solid through `sections` in order, each closed loops of paths in space: the one bounding
    /// the largest area the outer loop, the others holes. Each hole is matched with the hole of the
    /// next section nearest it, by their centres' offsets from their outer loops' centres over the
    /// outer loops' lengths, where that hole is nearest it in turn and no other is as near
    /// either; other holes are invalid. The loops
    /// are matched as `matching` says and joined as `path` says. Sections that are each one open
    /// run of paths, or one closed loop, give the sheet between them, which cannot be capped. Where
    /// `capped`, each end is closed by a plane where its paths lie in one, and otherwise by an
    /// exact NURBS surface: the ruled surface between two paths, or a Coons patch: of one path's
    /// quarters by parameter, which become four edges of every section of one path; of three paths;
    /// or of more, with the paths between the four sharpest joints as its sides. A cap whose
    /// surface may fold is unsupported. Without caps, the sides are one sheet.
    pub fn skin(
        sections: &[PathLoop],
        matching: LoftMatching,
        path: LoftPath,
        capped: bool,
    ) -> Result<Part> {
        let curves = sections
            .iter()
            .map(|section| {
                let pieces = section
                    .paths()
                    .iter()
                    .map(Path::space_curves)
                    .collect::<Result<Vec<_>>>()?;
                Ok(pieces.into_iter().flatten().collect::<Vec<_>>())
            })
            .collect::<Result<Vec<_>>>()?;
        Part::made("skin", golf_ops::skin(&curves, matching, path, capped))
    }

    /// The side faces of [`Part::loft`] without its caps: one sheet, and one more for each hole.
    pub fn loft_open(sections: &[Sketch], matching: LoftMatching) -> Result<Part> {
        let sections = sections.iter().collect::<Vec<_>>();
        Self::loft_as("loft_open", golf_ops::loft_open, &sections, matching)
    }

    /// The sheet through the chains in order, each chain's curves matched with the next's from end
    /// to end as `matching` says; each chain after the first runs the way that puts its ends
    /// nearer the one before's.
    pub fn loft_open_chains(sections: &[Chain], matching: LoftMatching) -> Result<Part> {
        let sections = sections.iter().map(|c| &c.sketch).collect::<Vec<_>>();
        Self::loft_as("loft_open_chains", golf_ops::loft_open, &sections, matching)
    }

    fn loft_as(
        operation: &'static str,
        build: impl Fn(&[(Profile<'_>, golf_core::geometry::Isometry<3>)], LoftMatching) -> Built,
        sections: &[&Sketch],
        matching: LoftMatching,
    ) -> Result<Part> {
        let regions = sections
            .iter()
            .map(|s| s.regions(operation))
            .collect::<Result<Vec<_>>>()?;
        let pairs = sections
            .iter()
            .zip(&regions)
            .map(|(s, regions)| {
                let profiles = regions
                    .iter()
                    .map(Profile::Region)
                    .chain(s.chains().into_iter().map(Profile::Chain))
                    .collect::<Vec<_>>();
                match profiles.as_slice() {
                    [p] => Ok((*p, *s.plane().isometry()?.raw())),
                    _ => Err(ModelError::invalid(
                        operation,
                        "each section must be one region",
                    )),
                }
            })
            .collect::<Result<Vec<_>>>()?;
        Part::made(operation, build(&pairs, matching))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_splines_start_direction_must_be_resolvable_on_its_first_span() {
        let direction = |x| {
            let curve = Spline::bezier(vec![Point3::ZERO, x * Vector3::X, Vector3::X])
                .expect("quadratic spline");
            Path {
                route: Route::Spline(curve),
            }
            .start_direction()
        };
        assert_eq!(direction(1e-13), None);
        assert_eq!(direction(1e-11), Some(Vector3::X));
    }
}
