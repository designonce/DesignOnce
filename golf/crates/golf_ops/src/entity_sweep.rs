/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sweeps of a part's own faces, edges and vertices, kept beside the part as owners of their own.

use core::f64::consts::TAU;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_core::part::ShellInput;
use golf_core::part::VertexKey;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::OpError;
use crate::Piece;
use crate::Pieces;
use crate::check::Containment;
use crate::check::Empty;
use crate::check::checked;
use crate::revolve::Axis;

mod planar;
mod turned;
mod wave;

use planar::PlaneMotion;
use planar::Seg;
use turned::EdgeCurve;

/// The faces, edges and vertices of a part that [`sweep_entities`] sweeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entities {
    /// The faces to sweep.
    pub faces: Vec<FaceKey>,
    /// The edges to sweep.
    pub edges: Vec<EdgeKey>,
    /// The vertices to sweep.
    pub vertices: Vec<VertexKey>,
}

/// How [`sweep_entities`] moves what it sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Along the vector, for its length.
    Translate(Vector3),
    /// About the line through `origin` along `direction`, by `angle` radians: anticlockwise about
    /// the direction where positive, the other way where negative, all the way round where it is
    /// [`TAU`](std::f64::consts::TAU) or more either way.
    Turn {
        /// A point on the axis, in millimetres.
        origin: Point3,
        /// The direction of the axis; it need not be a unit vector.
        direction: Vector3,
        /// The angle to turn by, in radians.
        angle: f64,
    },
}

impl Motion {
    fn check(self) -> Result<Self, OpError> {
        match self {
            Self::Translate(t) if t.is_finite() && t != Vector3::ZERO => Ok(self),
            Self::Translate(_) => Err(OpError::Invalid(
                "a translation needs a finite, non-zero vector",
            )),
            Self::Turn {
                origin,
                direction,
                angle,
            } => {
                let direction = direction
                    .try_normalize_over(f64::MIN_POSITIVE)
                    .filter(|d| d.is_finite() && origin.is_finite())
                    .ok_or(OpError::Invalid(
                        "a turn needs a finite axis with a direction",
                    ))?;
                if !angle.is_finite() || angle == 0. {
                    return Err(OpError::Invalid("a turn needs a finite, non-zero angle"));
                }
                // A negative turn is a positive one about the reversed axis.
                Ok(Self::Turn {
                    origin,
                    direction: direction * angle.signum(),
                    angle: angle.abs().min(TAU),
                })
            }
        }
    }
}

/// The part with each of `entities` swept by `motion`, as owners of their own beside the part's:
/// each face a solid, each edge a sheet, and each vertex a wireframe line or arc. A sweep that
/// stays in a plane gives a sheet there, an edge along the axis or moved along its line a line, and
/// a vertex on the axis a point. Each face's solid is a piece of its own, split against the others
/// and the part's solids as [`crate::pieces`] splits two parts. A face of a sheet is replaced by
/// what it sweeps; an edge or vertex of something swept adds nothing.
///
/// Faces must be planar, and their curves lines, arcs of circles or ellipses, or NURBS curves.
/// Faces are swept only of a part whose owners are all solids, or all sheets. An edge that is a
/// line, an arc of a circle or an ellipse, a polyline or a NURBS curve sweeps exactly. A sinusoid
/// edge, such as a helix, free or along `v` of a sweep whose frame carries it as a circular helix
/// ([`Track::sinusoid`](golf_core::geometry::meet::Track::sinusoid)), sweeps exactly where it is
/// translated (an extrusion of its projection across the translation, or a circular helix's
/// cylinder along its axis) or a circular helix is turned about its own axis (its cylinder). Any other edge or turn
/// sweeps a cubic B-spline within the edge's tolerance of it where the fit is checked. An arc across an axis through its centre, turned more than half a turn, is
/// [`Unsupported`](OpError::Unsupported).
///
/// # Errors
///
/// [`OpError::Operation`] when `part` is not a committed version. [`OpError::Invalid`] when
/// `motion` is a zero or not finite translation or turn, or a chosen face is not planar.
/// [`OpError::Unsupported`] for faces of a part whose owners are not all solids or all sheets, or
/// face curves that are not lines, arcs of circles or ellipses, or NURBS curves.
/// [`OpError::Unsupported`] also for an arc across an axis through its centre turned more than
/// half a turn. [`OpError::Geometry`] when an edge's curve cannot be fitted. Other errors as
/// [`crate::pieces`] gives them, or when a record cannot be read.
pub fn sweep_entities(part: &Part, entities: &Entities, motion: Motion) -> Result<Pieces, OpError> {
    part.check_committed_source()?;
    let motion = motion.check()?;
    let chosen = chosen(part, entities)?;
    let has_bodies = part.bodies().next().is_some();
    let has_sheets = part.sheets().next().is_some();
    let has_wireframes = part.wireframes().next().is_some();
    if !chosen.faces.is_empty() && (has_wireframes || has_bodies && has_sheets) {
        return Err(OpError::Unsupported(
            "sweeping faces of a part whose owners are not all solids or all sheets",
        ));
    }
    let mut solids = Vec::new();
    let mut others = Vec::new();
    for &face in &chosen.faces {
        match face_sweep(part, face, motion)? {
            FaceSweep::Solid(solid) => solids.push(solid),
            FaceSweep::Sheets(sheets) => others.extend(sheets),
        }
    }
    for &edge in &chosen.edges {
        others.extend(edge_sweep(part, edge, motion)?);
    }
    for &vertex in &chosen.vertices {
        others.push(vertex_sweep(part, vertex, motion)?);
    }
    let mut operation = match (has_bodies, chosen.faces.is_empty()) {
        (true, false) if !solids.is_empty() => Operation::new(Part::new()?)?,
        (false, false) => {
            let kept = part
                .faces()
                .map(|(face, _)| face)
                .filter(|face| !chosen.faces.contains(face))
                .collect::<Vec<_>>();
            match kept.is_empty() {
                true => Operation::new(Part::new()?)?,
                false => {
                    let mut operation = Operation::new(part.fork()?.0)?;
                    crate::sheets::apply_sheets_from_faces(&mut operation, &kept)?;
                    operation
                }
            }
        }
        _ => Operation::new(part.fork()?.0)?,
    };
    let pieces = match solids.is_empty() {
        true => None,
        false => {
            let target = has_bodies.then_some(part);
            Some(crate::boolean::add_cells(&mut operation, target, &solids)?)
        }
    };
    let sheets = if others.is_empty() {
        Vec::new()
    } else {
        let retained = operation
            .part()?
            .sheets()
            .map(|(key, _)| key)
            .collect::<HashSet<_>>();
        let others = others.iter().collect::<Vec<_>>();
        crate::boolean::gather(&mut operation, &others, Containment::Returned)?;
        operation
            .part()?
            .sheets()
            .map(|(key, _)| key)
            .filter(|key| !retained.contains(key))
            .collect()
    };
    let (result, record) = operation.commit_report()?;
    let pieces = pieces.unwrap_or_else(|| {
        result
            .bodies()
            .map(|(body, _)| Piece {
                body,
                in_target: true,
                in_tool: false,
            })
            .collect()
    });
    let result = Arc::new(result);
    let shared = crate::boolean::shared_faces(&result, &pieces)?;
    let part = Arc::try_unwrap(result)
        .map_err(|_| OpError::Invalid("the swept part is still borrowed"))?;
    Ok(Pieces {
        part,
        record,
        pieces,
        shared,
        sheets,
    })
}

/// [`Entities`] once each, in the order given, without the edges and vertices that add nothing.
fn chosen(part: &Part, entities: &Entities) -> Result<Entities, OpError> {
    let mut seen = HashSet::new();
    let faces = entities
        .faces
        .iter()
        .copied()
        .filter(|&face| seen.insert(face))
        .collect::<Vec<_>>();
    let mut covered = BTreeSet::new();
    for &face in &faces {
        covered.extend(part.face(face)?.edges()?.iter().copied());
    }
    let edges = entities
        .edges
        .iter()
        .copied()
        .filter(|&edge| covered.insert(edge))
        .collect::<Vec<_>>();
    let mut ends = BTreeSet::new();
    for &edge in &covered {
        ends.extend(part.edge_record(edge)?.ends());
    }
    let vertices = entities
        .vertices
        .iter()
        .copied()
        .filter(|&vertex| ends.insert(vertex))
        .collect::<Vec<_>>();
    Ok(Entities {
        faces,
        edges,
        vertices,
    })
}

/// Where an owner's records are placed in the part.
fn placement(part: &Part, owner: Owner) -> Result<Rigid<Isometry3>, OpError> {
    Ok(part.owner_placement(owner)?.rigid())
}

/// What a face sweeps.
enum FaceSweep {
    Solid(Part),
    /// The sheets of the area a face sweeps in its own plane.
    Sheets(Vec<Part>),
}

/// The solid a planar face sweeps, capped by the face where it starts and ends, or the sheets of
/// the area it sweeps in its plane.
fn face_sweep(part: &Part, face: FaceKey, motion: Motion) -> Result<FaceSweep, OpError> {
    let plane = crate::sheets::plane_of(part, face)?;
    let region = crate::sheets::region_of_face(part, face, plane.raw())?;
    let normal = plane.rotation() * Vector3::Z;
    let tolerance = part.face_record(face)?.tolerance();
    let loops = || {
        std::iter::once(&region.outer)
            .chain(&region.holes)
            .map(|wire| {
                Ok(Seg::joined(
                    wire.curves
                        .iter()
                        .map(Seg::of)
                        .collect::<Result<_, OpError>>()?,
                ))
            })
            .collect::<Result<Vec<Vec<Seg>>, OpError>>()
    };
    let in_plane = |motion: PlaneMotion| -> Result<FaceSweep, OpError> {
        Ok(FaceSweep::Sheets(planar::swept_area(
            &loops()?,
            true,
            plane,
            motion,
            tolerance,
        )?))
    };
    let (solid, _) = match motion {
        Motion::Translate(t) => {
            if t.cross(normal).length() <= tolerance {
                crate::extrude::extrude(&region, plane.raw(), t.dot(normal))?
            } else if t.dot(normal).abs() <= tolerance {
                let along = plane.inverse_transform_vector(t);
                return in_plane(PlaneMotion::Translate(Vector2::new(along.x, along.y)));
            } else {
                let start = plane.translation();
                let (line, isometry) = Line::between(&start, &(start + t))?;
                let path = Placed::new(Curve::Line(line), Rigid::new(isometry)?);
                crate::sweep_translated::sweep_translated(&region, plane.raw(), &[path])?
            }
        }
        Motion::Turn {
            origin,
            direction,
            angle,
        } => {
            let at = plane.inverse_transform_point(origin);
            let along = plane.inverse_transform_vector(direction);
            let centre = Point2::new(at.x, at.y);
            let extent = real::hypot(
                loops()?
                    .iter()
                    .flatten()
                    .flat_map(|seg| {
                        [Vector2::X, Vector2::Y]
                            .into_iter()
                            .flat_map(|d| seg.extremes(d, tolerance))
                    })
                    .fold(Vector2::ZERO, |size, p| size.max((p - centre).abs()))
                    .length(),
                at.z,
            );
            if turn_displacement(direction, normal, angle, extent) <= tolerance {
                return in_plane(PlaneMotion::Turn {
                    centre: Point2::new(at.x, at.y),
                    angle: angle.copysign(along.z),
                });
            }
            // The axis is in the face's plane where it is within the tolerance of it across the
            // face's extent along it.
            let flat = Vector2::new(along.x, along.y);
            let off_plane = loops()?
                .iter()
                .flatten()
                .flat_map(|seg| seg.extremes(flat, tolerance))
                .map(|q| at.z + along.z * (q - centre).dot(flat) / flat.length_squared())
                .any(|height| height.abs() > tolerance);
            if off_plane {
                return Ok(FaceSweep::Solid(turned::face_solid(
                    &loops()?,
                    plane,
                    (origin, direction, angle),
                    tolerance,
                )?));
            }
            let axis = Axis {
                origin: centre,
                direction: flat,
            };
            // A face across the axis is cut along it, and each side turned.
            let across = flat.perp().normalize();
            let sides = turned::halves(&region, &loops()?, centre, across, tolerance)?;
            let mut solids = sides.iter().map(|side| {
                Ok::<_, OpError>(crate::revolve::revolve(side, plane.raw(), axis, angle)?.0)
            });
            let mut fused: Part = solids
                .next()
                .ok_or(OpError::Invalid("a face of no area"))??;
            for solid in solids {
                crate::boolean::boolean(&mut fused, &solid?, crate::BooleanOp::Fuse)?;
            }
            return Ok(FaceSweep::Solid(fused));
        }
    };
    Ok(FaceSweep::Solid(solid))
}

/// The sheets an edge sweeps, or the wireframe a line moved along itself or an arc turned about its
/// own axis sweeps.
fn edge_sweep(part: &Part, edge: EdgeKey, motion: Motion) -> Result<Vec<Part>, OpError> {
    let tolerance = part.edge_record(edge)?.tolerance();
    let curve = EdgeCurve::of(part, edge)?;
    if let EdgeCurve::Line(ends) = curve {
        return line_sweep(ends, motion, tolerance);
    }
    let Some((frame, seg)) = curve.planar(tolerance)? else {
        return turned::swept_sheets(curve, motion, tolerance);
    };
    let normal = frame.rotation() * Vector3::Z;
    let in_plane = match motion {
        Motion::Translate(t) => (t.dot(normal).abs() <= tolerance).then(|| {
            let t = frame.inverse_transform_vector(t);
            PlaneMotion::Translate(Vector2::new(t.x, t.y))
        }),
        Motion::Turn {
            origin,
            direction,
            angle,
        } => (turn_displacement(direction, normal, angle, curve.reach(origin)) <= tolerance).then(
            || {
                let at = frame.inverse_transform_point(origin);
                PlaneMotion::Turn {
                    centre: Point2::new(at.x, at.y),
                    angle: angle.copysign(direction.dot(normal)),
                }
            },
        ),
    };
    let Some(in_plane) = in_plane else {
        return turned::swept_sheets(curve, motion, tolerance);
    };
    let sheets = planar::swept_area(&[vec![seg]], false, frame, in_plane, tolerance)?;
    match (sheets.is_empty(), in_plane, curve) {
        (false, ..) => Ok(sheets),
        // An arc turned about its own axis sweeps a longer arc of its circle.
        (
            true,
            PlaneMotion::Turn { angle, .. },
            EdgeCurve::Arc {
                frame,
                radius,
                from,
                to,
            },
        ) => Ok(vec![longer_arc(
            frame,
            radius,
            [from, to],
            angle,
            tolerance,
        )?]),
        (true, ..) => Err(OpError::Invalid(
            "a curve moved along its plane sweeps no area",
        )),
    }
}

/// The wireframe arc of the circle of `radius` about the origin of `frame`'s x and y plane that
/// the arc from the angle `from` to `to` covers turned `angle` about that origin.
fn longer_arc(
    frame: Rigid<Isometry3>,
    radius: f64,
    [from, to]: [f64; 2],
    angle: f64,
    tolerance: f64,
) -> Result<Part, OpError> {
    let (low, high) = (from.min(to), from.max(to));
    let (start, span) = match angle > 0. {
        true => (low, high - low + angle),
        false => (low + angle, high - low - angle),
    };
    let span = span.min(TAU);
    let start = frame * Point3::new(radius * real::cos(start), radius * real::sin(start), 0.);
    let centre = frame * Point3::ZERO;
    let towards = frame.rotation() * Vector3::Z;
    let towards = towards.cross(start - centre);
    let (circle, isometry) = Circle::from_centre(&centre, &start, &towards, span * radius)?;
    let length = circle.span();
    wire_part(
        Curve::Circle(circle),
        isometry,
        length,
        span >= TAU,
        tolerance,
    )
}

// Replacing an axis by a parallel normal changes Rodrigues' formula by at most four
// times the radius, sine of half the turn (capped at a half turn), and sine of the axes' angle.
fn turn_displacement(direction: Vector3, normal: Vector3, angle: f64, radius: f64) -> f64 {
    const AXIS_CHANGE: f64 = 4.;
    AXIS_CHANGE
        * radius
        * real::sin(angle.min(core::f64::consts::PI) / 2.)
        * direction.cross(normal).length()
}

/// The sheets a line from `a` to `b` sweeps, or the wireframe line it sweeps moved along itself.
fn line_sweep([a, b]: [Point3; 2], motion: Motion, tolerance: f64) -> Result<Vec<Part>, OpError> {
    let along = b - a;
    match motion {
        Motion::Translate(t) => {
            let normal = along.cross(t);
            if normal.length() <= tolerance * along.length() {
                // Moved along its line, the edge sweeps the line from its back end to its front
                // end moved.
                let [back, front] = match along.dot(t) > 0. {
                    true => [a, b],
                    false => [b, a],
                };
                let span = (front + t - back).length();
                let (line, isometry) = Line::between(&back, &(front + t))?;
                return Ok(vec![wire_part(
                    Curve::Line(line),
                    isometry,
                    span,
                    false,
                    tolerance,
                )?]);
            }
            let (_, isometry) = Plane::about(a, normal, along)?;
            let plane = Rigid::new(isometry)?;
            let corners = [a, b, b + t, a + t].map(|p| {
                let p = plane.inverse_transform_point(p);
                Point2::new(p.x, p.y)
            });
            let (sheet, _) = crate::sheets::face_from_region(&polygon(&corners)?, plane.raw())?;
            Ok(vec![sheet])
        }
        Motion::Turn {
            origin,
            direction,
            angle,
        } => {
            if along.dot(direction).abs() <= tolerance {
                // Across the axis, the edge sweeps an area of its plane.
                let foot = origin + direction * (a - origin).dot(direction);
                let (_, isometry) = Plane::about(foot, direction, along)?;
                let plane = Rigid::new(isometry)?;
                let [p, q] = [a, b].map(|p| {
                    let p = plane.inverse_transform_point(p);
                    Point2::new(p.x, p.y)
                });
                return planar::swept_area(
                    &[vec![Seg::Line([p, q])]],
                    false,
                    plane,
                    PlaneMotion::Turn {
                        centre: Point2::ZERO,
                        angle,
                    },
                    tolerance,
                );
            }
            let across = |p: Point3| {
                let off = p - origin;
                off - direction * off.dot(direction)
            };
            let out = [across(a), across(b), across(a.midpoint(b))]
                .into_iter()
                .max_by(|p, q| p.length().total_cmp(&q.length()))
                .and_then(|p| p.try_normalize_over(tolerance));
            let Some(out) = out else {
                // Along the axis, the edge stays where it is.
                let (line, isometry) = Line::between(&a, &b)?;
                let span = along.length();
                return Ok(vec![wire_part(
                    Curve::Line(line),
                    isometry,
                    span,
                    false,
                    tolerance,
                )?]);
            };
            let (_, isometry) = Plane::about(origin, out.cross(direction), out)?;
            let plane = Rigid::new(isometry)?;
            let [a, b] = [a, b].map(|p| plane.inverse_transform_point(p));
            if a.z.abs().max(b.z.abs()) > tolerance {
                // Skew to the axis, the line sweeps part of a hyperboloid of one sheet.
                let ends = [a, b].map(|p| plane * p);
                return turned::swept_sheets(EdgeCurve::Line(ends), motion, tolerance);
            }
            // In a plane with the axis, the y axis of `plane`, each piece of the line on one side
            // of it sweeps a cone, or a disk or cylinder; a line across it is cut there.
            let [a, b] = [a, b].map(|p| Point2::new(p.x, p.y));
            let mut ends = vec![a];
            if a.x.abs() > tolerance && b.x.abs() > tolerance && (a.x < 0.) != (b.x < 0.) {
                ends.push(a + (b - a) * (a.x / (a.x - b.x)));
            }
            ends.push(b);
            let axis = Axis {
                origin: Point2::ZERO,
                direction: Vector2::Y,
            };
            ends.windows(2)
                .map(|w| {
                    let chain = Wire {
                        curves: vec![WireCurve {
                            pcurve: crate::extrude::line_pcurve(w[0], w[1])?,
                            reversed: false,
                        }],
                        closed: false,
                    };
                    let (sheet, _) = crate::revolve::revolve_open(
                        Profile::Chain(&chain),
                        plane.raw(),
                        axis,
                        angle,
                    )?;
                    Ok(sheet)
                })
                .collect()
        }
    }
}

/// The region inside the polygon through `corners`, whichever way round they run.
fn polygon(corners: &[Point2]) -> Result<Region, OpError> {
    let curves = |points: &[Point2]| {
        (0..points.len())
            .map(|i| {
                Ok(WireCurve {
                    pcurve: crate::extrude::line_pcurve(points[i], points[(i + 1) % points.len()])?,
                    reversed: false,
                })
            })
            .collect::<Result<Vec<_>, OpError>>()
    };
    let outer = Wire {
        curves: curves(corners)?,
        closed: true,
    };
    let outer = match outer.signed_area() < 0. {
        true => {
            let reversed = corners.iter().rev().copied().collect::<Vec<_>>();
            Wire {
                curves: curves(&reversed)?,
                closed: true,
            }
        }
        false => outer,
    };
    Ok(Region {
        outer,
        holes: Vec::new(),
    })
}

/// The wireframe line or arc a vertex sweeps, or the point it stays at on the axis.
fn vertex_sweep(part: &Part, vertex: VertexKey, motion: Motion) -> Result<Part, OpError> {
    let record = part.vertex(vertex)?;
    let tolerance = record.tolerance();
    let shell = part
        .vertex_shells(vertex)?
        .iter()
        .next()
        .copied()
        .ok_or(OpError::Invalid("a vertex must belong to a shell"))?;
    let owner = part
        .shell_owner(shell)?
        .ok_or(OpError::Invalid("a shell must belong to one owner"))?;
    let start = placement(part, owner)? * record.point_local();
    match motion {
        Motion::Translate(t) => {
            let (line, isometry) = Line::between(&start, &(start + t))?;
            wire_part(Curve::Line(line), isometry, t.length(), false, tolerance)
        }
        Motion::Turn {
            origin,
            direction,
            angle,
        } => {
            let foot = origin + direction * (start - origin).dot(direction);
            let radius = (start - foot).length();
            if radius <= tolerance {
                return point_part(start, tolerance);
            }
            let towards = direction.cross(start - foot);
            let (circle, isometry) = Circle::from_centre(&foot, &start, &towards, angle * radius)?;
            let span = circle.span();
            wire_part(
                Curve::Circle(circle),
                isometry,
                span,
                angle >= TAU,
                tolerance,
            )
        }
    }
}

/// A part of one wireframe of one edge along `curve`, placed by `isometry`, from 0 to `span`,
/// its ends one vertex where `closed`.
fn wire_part(
    curve: Curve<Vector3>,
    isometry: Isometry<3>,
    span: f64,
    closed: bool,
    tolerance: f64,
) -> Result<Part, OpError> {
    let start = isometry * curve.point(Umm(0.));
    let end = isometry * curve.point(Umm(span));
    let mut operation = Operation::construction()?;
    {
        let mut batch = operation.batch()?;
        let first = batch.add_vertex(start, tolerance)?;
        let last = match closed {
            true => first,
            false => batch.add_vertex(end, tolerance)?,
        };
        let curve = batch.add_free_curve(Arc::new(curve))?;
        let edge = batch.add_edge(
            curve,
            isometry,
            (Umm(0.), Umm(span)),
            [first, last],
            tolerance,
        )?;
        let wire = batch.add_shell_contents(ShellInput::Wire(vec![edge]))?;
        batch.add_wireframe(wire, None)?;
        batch.materialize()?;
    }
    lone(operation)
}

/// A part of one wireframe of one point.
fn point_part(at: Point3, tolerance: f64) -> Result<Part, OpError> {
    let mut operation = Operation::construction()?;
    {
        let mut batch = operation.batch()?;
        let vertex = batch.add_vertex(at, tolerance)?;
        let point = batch.add_shell_contents(ShellInput::Point(vertex))?;
        batch.add_wireframe(point, None)?;
        batch.materialize()?;
    }
    lone(operation)
}

/// The operation's part, checked: the check of a result with no faces passes it as empty, so it
/// is validated here.
fn lone(operation: Operation) -> Result<Part, OpError> {
    let (part, _) = checked(operation, Empty::Allowed)?;
    let issues = part.validate();
    if !issues.is_empty() {
        return Err(OpError::InvalidResult(issues).in_part(part.key()));
    }
    Ok(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_translation_nearly_normal_to_a_face_keeps_its_lateral_displacement() {
        let cube = crate::cuboid(10., 10., 10.).expect("a cube").0;
        let top = cube
            .faces()
            .find_map(|(f, _)| {
                let (_, p) = cube.face(f).ok()?.point_inside_local()?;
                (p.z == 10.).then_some(f)
            })
            .expect("a top face");
        let motion = Vector3::new(0.0005, 0., 1e6);
        let FaceSweep::Solid(swept) = face_sweep(&cube, top, Motion::Translate(motion))
            .expect("the face sweeps a slanted prism")
        else {
            panic!("a solid prism")
        };
        let end = Point3::new(0., 0., 10.) + motion;
        assert!(
            swept
                .vertices()
                .any(|(_, v)| (v.point_local() - end).length()
                    <= golf_spaces::rounding::of(motion.length()))
        );
    }

    /// A wireframe of a helix of radius 5 and pitch 4 about the line through `(1, 2, 3)` along
    /// `(1, 1, 2)`, over one and a half turns, and its edge.
    fn helix_wire() -> (Part, EdgeKey) {
        let helix = golf_core::geometry::Sinusoid::helix(5., 4., 1.5).expect("a helix");
        let placement = Isometry3::from_parts(
            Vector3::new(1., 2., 3.),
            golf_spaces::Rotation3::from_rotation_arc(
                Vector3::Z,
                Vector3::new(1., 1., 2.).normalize(),
            ),
        );
        let wire = wire_part(
            Curve::Sinusoid(helix),
            placement,
            helix.span(),
            false,
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("a wireframe of the helix");
        let (edge, _) = wire.edges().next().expect("the helix's edge");
        (wire, edge)
    }

    /// The kinds of the surfaces of the faces of `edge` of `part` swept by `motion`, checked
    /// valid, one sheet, with the corners `corners` gives from the edge's ends.
    fn helix_sheet_kinds(
        (part, edge): (Part, EdgeKey),
        motion: Motion,
        corners: impl Fn([Point3; 2]) -> Vec<Point3>,
    ) -> Vec<golf_core::geometry::SurfaceKind> {
        let ends = part.edge_record(edge).expect("the edge").end_points_local();
        let swept = sweep_entities(
            &part,
            &Entities {
                edges: vec![edge],
                ..Entities::default()
            },
            motion,
        )
        .expect("the helix sweeps a sheet");
        assert!(swept.part.validate().is_empty());
        assert_eq!(swept.part.sheets().count(), 1);
        for corner in corners(ends) {
            assert!(
                swept
                    .part
                    .vertices()
                    .any(|(_, v)| (v.point_local() - corner).length()
                        <= golf_core::part::BASE_TOLERANCE),
                "no corner at {corner:?}"
            );
        }
        swept
            .part
            .faces()
            .map(|(_, f)| f.surface_local().as_geometry().kind())
            .collect()
    }

    #[test]
    fn a_helix_moved_across_its_axis_sweeps_an_extrusion_of_its_projection() {
        use golf_core::geometry::SurfaceKind;
        let motion = Vector3::new(3., 1., 0.);
        let kinds = helix_sheet_kinds(helix_wire(), Motion::Translate(motion), |ends| {
            ends.into_iter().chain(ends.map(|p| p + motion)).collect()
        });
        assert_eq!(kinds, [SurfaceKind::Extrusion]);
    }

    #[test]
    fn a_helix_moved_along_its_axis_sweeps_a_piece_of_its_cylinder() {
        use golf_core::geometry::SurfaceKind;
        let motion = Vector3::new(1., 1., 2.) * 0.5;
        let kinds = helix_sheet_kinds(helix_wire(), Motion::Translate(motion), |ends| {
            ends.into_iter().chain(ends.map(|p| p + motion)).collect()
        });
        assert_eq!(kinds, [SurfaceKind::Cylinder]);
    }

    #[test]
    fn a_helix_turned_about_its_axis_sweeps_a_piece_of_its_cylinder() {
        use golf_core::geometry::SurfaceKind;
        let (origin, direction) = (Point3::new(1., 2., 3.), Vector3::new(1., 1., 2.));
        for angle in [1_f64, -2.5] {
            let turned =
                super::turned::turn(origin, direction.normalize() * angle.signum(), angle.abs())
                    .expect("a turn");
            let kinds = helix_sheet_kinds(
                helix_wire(),
                Motion::Turn {
                    origin,
                    direction,
                    angle,
                },
                |ends| ends.into_iter().chain(ends.map(|p| turned * p)).collect(),
            );
            assert_eq!(kinds, [SurfaceKind::Cylinder], "{angle}");
        }
    }

    #[test]
    fn a_helix_turned_a_whole_turn_about_its_axis_sweeps_a_band_of_its_cylinder() {
        use golf_core::geometry::SurfaceKind;
        let motion = Motion::Turn {
            origin: Point3::new(1., 2., 3.),
            direction: Vector3::new(1., 1., 2.),
            angle: TAU,
        };
        // The band's edges are circles, each with one vertex level with the helix's start.
        let kinds = helix_sheet_kinds(helix_wire(), motion, |[start, _]| vec![start]);
        assert_eq!(kinds, [SurfaceKind::Cylinder]);
    }

    #[test]
    fn a_helix_turned_about_another_axis_sweeps_a_fitted_surface() {
        use golf_core::geometry::SurfaceKind;
        let (origin, direction, angle) = (Point3::new(0., 0., -20.), Vector3::X, 0.5);
        let turned = super::turned::turn(origin, direction, angle).expect("a turn");
        let kinds = helix_sheet_kinds(
            helix_wire(),
            Motion::Turn {
                origin,
                direction,
                angle,
            },
            |ends| ends.into_iter().chain(ends.map(|p| turned * p)).collect(),
        );
        assert_eq!(kinds, [SurfaceKind::Nurbs]);
    }

    #[test]
    fn a_long_edge_nearly_across_a_turn_axis_keeps_both_ends_heights() {
        let end = Point3::new(1e6, 0., 0.0005);
        let swept = line_sweep(
            [Point3::X, end],
            Motion::Turn {
                origin: Point3::ZERO,
                direction: Vector3::Z,
                angle: core::f64::consts::FRAC_PI_2,
            },
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("the slanted edge sweeps a cone");
        assert_eq!(swept.len(), 1);
        assert!(
            swept[0]
                .vertices()
                .any(|(_, v)| (v.point_local() - end).length() <= golf_core::part::BASE_TOLERANCE)
        );
    }
}
