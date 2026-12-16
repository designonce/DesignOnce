/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fillets made with tools swept along lines or revolved about circular edges, or swept along any
//! other curve in a plane in the frame that keeps the plane's normal as one axis.
//! Convex tools are cut away; concave tools are fused on and clipped to supported terminating surfaces.
//! Tools may change only the selected edges' faces and the faces at their ends.

use core::f64::consts::TAU;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::HermiteFrame;
use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Surface;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::Matrix2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::BooleanOp;
use crate::OpError;
use crate::PARALLEL;
use crate::boolean::geometry;
use crate::orient;
use crate::planar::is_line;
use crate::revolve::Axis;

/// How far, in radii, a tool runs on past an end of its edge, so that its blend leaves the part
/// there.
const RUN_ON: f64 = 4.;
/// How far, in radii, a tool reaches out of the part past where the ball touches the faces.
const OUTSIDE: f64 = 1.;
/// The most Newton steps finding the ball's centre.
const CENTRE_STEPS: usize = 50;
/// Points along an edge where each face's surface is checked to carry the ball's contact.
const RUN_CHECKS: usize = 8;
/// How far apart, in sketch units, the tool's profile's ends may be and still join.
const JOIN: f64 = 1e-9;
/// The most equal pieces each span of a curved edge's path is cut into, for the frame along it to
/// be proven regular between them.
const MOST_FRAME_PIECES: usize = 64;

/// The way an edge runs.
#[derive(Clone, Debug)]
enum Run {
    /// A line from `start` along unit `along` for `length`.
    Line {
        start: Point3,
        along: Vector3,
        length: f64,
    },
    /// An arc about `centre`, turning about unit `axis` from `start`, a unit direction from the
    /// centre, through `angle` radians.
    Arc {
        centre: Point3,
        axis: Vector3,
        start: Vector3,
        angle: f64,
    },
    /// Along a curve in a plane, from `from` to `to` of the path of `frame`, whose x axis is the
    /// plane's normal all along. The path runs on past the edge's ends, where it leaves them at
    /// `speeds`.
    Curved {
        frame: Arc<SweepFrame>,
        from: f64,
        to: f64,
        speeds: [f64; 2],
    },
}

impl Run {
    fn arc(
        circle: &golf_core::geometry::Circle,
        isometry: &Isometry3,
        (from, to): (Umm, Umm),
        closed: bool,
    ) -> Self {
        let angle =
            if closed || golf_spaces::rounding::is_whole_period(from.0, to.0, circle.period()) {
                TAU
            } else {
                (to.0 - from.0) / circle.radius()
            };
        Self::Arc {
            centre: isometry.translation,
            axis: isometry.rotation * Vector3::Z * circle.arc().signum(),
            start: isometry.rotation * circle.point::<Vector3>(from).normalize(),
            angle,
        }
    }
}

/// A chosen edge, the section across it where the ball touches its faces, and the tool's profile
/// in that section.
struct Blended {
    edge: EdgeKey,
    run: Run,
    ends: [VertexKey; 2],
    /// The tool's profile in section coordinates, closed by the ball's arc about `centre`.
    outline: Vec<Point2>,
    centre: Point2,
    convex: bool,
}

/// Each made blend face has its selected edge as source.
pub(super) fn cut(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<(), OpError> {
    operation.step(|operation| {
        if !(radius.is_finite() && radius > 0.) {
            return Err(OpError::Invalid("a fillet needs a positive radius"));
        }
        let part = operation.part()?;
        let edges = super::cornered(part, edges)?;
        let edges = edges.as_slice();
        let blended = edges
            .iter()
            .map(|&e| blended(part, e, radius))
            .collect::<Result<Vec<_>, _>>()?;
        let convex = blended
            .first()
            .ok_or(OpError::Invalid("no edges to blend"))?
            .convex;
        if blended.iter().any(|b| b.convex != convex) {
            return Err(OpError::Unsupported(
                "blending convex and concave edges together with tools",
            ));
        }
        let mut runs = vec![[0.; 2]; blended.len()];
        // Corners the part turns three quarters of the way round, by each blend and its end there.
        let mut reflex_corners = Vec::new();
        for (i, b) in blended.iter().enumerate() {
            for (end, &v) in b.ends.iter().enumerate() {
                let others = (0..blended.len())
                    .filter(|&j| j != i && blended[j].ends.contains(&v))
                    .collect::<Vec<_>>();
                match others.as_slice() {
                    [] => {
                        if !convex {
                            runs[i][end] = RUN_ON * radius;
                            continue;
                        }
                        if !caps(part, v, b.edge)? {
                            return Err(OpError::Unsupported(
                                "a blend ending where the faces do not close round it convexly",
                            ));
                        }
                        runs[i][end] = RUN_ON * radius;
                    }
                    &[j] => {
                        if !convex {
                            return Err(OpError::Unsupported("concave blends meeting at a vertex"));
                        }
                        let faces = part.edge_faces(blended[j].edge)?;
                        if !part.edge_faces(b.edge)?.iter().any(|f| faces.contains(f)) {
                            return Err(OpError::Unsupported(
                                "blends meeting at a vertex where their edges share no face",
                            ));
                        }
                        let there = blended[j].ends.iter().position(|&w| w == v);
                        if let (true, Some(there)) = (i < j, there)
                            && reflex(part, v, [b.edge, blended[j].edge])?
                        {
                            // Past three quarters of a turn, the edges leave the corner less than a
                            // quarter turn apart, and the tools' common part does not fill the gap.
                            // Short of it, fusing the common part with the tools fails.
                            let apart =
                                leaving(part, b.edge, v)?.dot(leaving(part, blended[j].edge, v)?);
                            if apart > PARALLEL {
                                return Err(OpError::Unsupported(
                                    "blends meeting at a corner the part turns more than three \
                                 quarters of the way round",
                                ));
                            }
                            if apart < -PARALLEL {
                                return Err(OpError::Unsupported(
                                    "blends meeting at a corner the part turns more than half way \
                                 round but less than three quarters",
                                ));
                            }
                            reflex_corners.push([(i, end), (j, there)]);
                        }
                    }
                    _ => {
                        return Err(OpError::Unsupported(
                            "blends meeting at a vertex of more than two",
                        ));
                    }
                }
            }
        }
        // The tools as one part, with each blend surface paired with its selected edge.
        let mut blends = Vec::new();
        let mut tools = blended.iter().zip(&runs).map(|(b, run)| {
            let mut tool = tool(b, *run)?;
            blends.extend(blend_surface(&tool, &b.run, radius).map(|s| (s, b.edge)));
            if !convex {
                clip_ends(part, b, &mut tool, radius)?;
            }
            Ok::<_, OpError>(tool)
        });
        let mut removed = tools
            .next()
            .ok_or(OpError::Invalid("no edges to blend"))??;
        tools.try_for_each(|tool| {
            crate::boolean(&mut removed, &tool?, BooleanOp::Fuse).map(|_| ())
        })?;
        // At a corner the part turns three quarters of the way round, the surface is the higher of
        // the two blends: what both tools, run on past the corner, take away.
        for corner in &reflex_corners {
            let [both, other] = corner.map(|(i, end)| {
                let mut run = [0.; 2];
                run[end] = RUN_ON * radius;
                let tool = tool(&blended[i], run)?;
                blends.extend(
                    blend_surface(&tool, &blended[i].run, radius).map(|s| (s, blended[i].edge)),
                );
                Ok::<_, OpError>(tool)
            });
            let (mut both, other) = (both?, other?);
            crate::boolean(&mut both, &other, BooleanOp::Common)?;
            crate::boolean(&mut removed, &both, BooleanOp::Fuse)?;
        }
        // The tools were constructed in the selected edges' body frame.
        let frame = part.edge(blended[0].edge)?.body_placement()?;
        if frame != golf_core::geometry::BodyPlacement::identity() {
            removed.edit(|op| op.move_by(frame.raw()))?;
        }
        let allowed = cut_faces(part, &blended)?;
        let face_edge = |face: FaceKey| {
            let surface = removed.face_record(face).ok()?.surface_local();
            blends
                .iter()
                .find(|(s, _)| s.same_geometry(&surface))
                .map(|&(_, edge)| Entity::Edge(edge))
        };
        let edge_edge = |edge: EdgeKey| -> Result<Option<Entity>, OpError> {
            Ok(removed
                .edge_faces(edge)?
                .iter()
                .find_map(|&face| face_edge(face)))
        };
        let mut sources = crate::boolean::Copied::new();
        for entity in crate::entities(&removed) {
            let origin = match entity {
                Entity::Face(face) => {
                    if let Some(edge) = face_edge(face) {
                        Some(edge)
                    } else {
                        let surface = removed.face_record(face)?.surface_local();
                        let cap = allowed.iter().any(|&key| {
                            part.face_record(key).is_ok_and(|face| {
                                same_cap_surface(
                                    &face.surface_local(),
                                    &surface,
                                    face.tolerance().max(BASE_TOLERANCE),
                                )
                            })
                        });
                        if cap {
                            // A clipped tool cap has no unique original on a shared surface.
                            // Its merged target face supplies the exact source instead.
                            sources.insert(entity, Vec::new());
                        }
                        None
                    }
                }
                Entity::Edge(edge) => edge_edge(edge)?,
                Entity::Vertex(vertex) => {
                    let mut origin = None;
                    for &edge in removed.vertex_edges(vertex)? {
                        if let Some(found) = edge_edge(edge)? {
                            origin = Some(found);
                            break;
                        }
                    }
                    origin
                }
                Entity::Body(_) => {
                    // Only the constructed cutter’s mapped geometry has input sources.
                    sources.insert(entity, Vec::new());
                    None
                }
                Entity::Shell(_)
                | Entity::Curve(_)
                | Entity::Surface(_)
                | Entity::Sheet(_)
                | Entity::Wireframe(_)
                | Entity::Mark(..)
                | Entity::Profile(_)
                | Entity::Thread(_)
                | Entity::FaceNote(_) => None,
            };
            if let Some(origin) = origin {
                sources.insert(entity, vec![part.source(origin)?.contribution_only()]);
            }
        }
        let selected = blended
            .iter()
            .map(|b| {
                operation
                    .source_origins(&part.source(Entity::Edge(b.edge))?)
                    .map(|sources| (b.edge, sources))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let permitted = allowed
            .iter()
            .map(|&face| operation.source_origins(&part.source(Entity::Face(face))?))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect::<BTreeSet<_>>();
        crate::boolean::apply_boolean(
            operation,
            &removed,
            if convex {
                BooleanOp::Cut
            } else {
                BooleanOp::Fuse
            },
            crate::Mapping::new(),
            Some(&sources),
            crate::boolean::ToolThreads::Plain,
        )?;
        let result = operation.part()?;
        let report = operation.report()?;
        let away = OpError::Unsupported("a blend whose tool cuts the part away from its edge");
        if report
            .sources
            .iter()
            .any(|(_, source)| source.part == removed.key())
        {
            return Err(away);
        }
        let mut rounded = HashSet::new();
        let mut allowed_faces = HashSet::new();
        for &(entity, source) in &report.sources {
            if let Entity::Face(face) = entity {
                if selected
                    .iter()
                    .any(|(_, origins)| origins.contains(&source))
                {
                    rounded.insert(face);
                }
                if permitted.contains(&source) {
                    allowed_faces.insert(face);
                }
            }
        }
        for (edge, _) in result.edges() {
            let faces = result.edge_faces(edge)?;
            if faces.iter().any(|f| rounded.contains(f))
                && faces
                    .iter()
                    .any(|f| !rounded.contains(f) && !allowed_faces.contains(f))
            {
                return Err(away);
            }
        }
        if selected.iter().any(|(_, origins)| {
            !report.sources.iter().any(|(entity, source)| {
                matches!(entity, Entity::Face(_)) && origins.contains(source)
            })
        }) {
            return Err(OpError::Unsupported(
                "a blend whose tool leaves no rounded face for an edge",
            ));
        }
        Ok(())
    })
}

fn same_cap_surface(
    a: &Placed<Surface, impl golf_core::geometry::Stored<Surface>>,
    b: &Placed<Surface, impl golf_core::geometry::Stored<Surface>>,
    tolerance: f64,
) -> bool {
    let axis = a.isometry.rotation() * Vector3::Z;
    let other_axis = b.isometry.rotation() * Vector3::Z;
    let parallel = axis.cross(other_axis).length() <= PARALLEL;
    let offset = b.isometry.translation() - a.isometry.translation();
    match (a.as_geometry(), b.as_geometry()) {
        (Surface::Plane(_), Surface::Plane(_)) => parallel && axis.dot(offset).abs() <= tolerance,
        (Surface::Cylinder(a), Surface::Cylinder(b)) => {
            parallel
                && axis.cross(offset).length() <= tolerance
                && (a.radius() - b.radius()).abs() <= tolerance
        }
        _ => false,
    }
}

fn clip_ends(part: &Part, blended: &Blended, tool: &mut Part, radius: f64) -> Result<(), OpError> {
    if blended.ends[0] == blended.ends[1] {
        return Ok(());
    }
    let side_faces = part.edge_faces(blended.edge)?;
    let mut caps = BTreeSet::new();
    for &vertex in &blended.ends {
        for &edge in part.vertex_edges(vertex)? {
            caps.extend(
                part.edge_faces(edge)?
                    .iter()
                    .copied()
                    .filter(|f| !side_faces.contains(f))
                    .map(|face| (vertex, face)),
            );
        }
    }
    let mut clipped = Vec::<(Arc<Placed<Surface>>, bool)>::new();
    for (vertex, face) in caps {
        let face = part.face(face)?;
        let surface = face.surface_local();
        let point = part.vertex(vertex)?.point_local();
        if let Surface::Cylinder(cylinder) = surface.as_geometry() {
            let Run::Line {
                start,
                along,
                length,
            } = blended.run
            else {
                return Err(OpError::Unsupported(
                    "a circular concave blend ending on a cylinder",
                ));
            };
            let radial = |p: Point3| {
                let local = surface.isometry.inverse_transform_point(p);
                Point3::new(local.x, local.y, 0.)
            };
            let direction =
                surface
                    .isometry
                    .inverse_transform_vector(leaving(part, blended.edge, vertex)?);
            let into = radial(point).dot(direction);
            if into.abs() <= PARALLEL * cylinder.radius() {
                return Err(OpError::Unsupported(
                    "a concave blend tangent to its end cylinder",
                ));
            }
            let inside = into < 0.;
            if clipped.iter().any(|(previous, side)| {
                *side == inside && same_cap_surface(previous, &surface, BASE_TOLERANCE)
            }) {
                continue;
            }
            let ends = [radial(start), radial(start + along * length)];
            let tolerance = face.tolerance().max(BASE_TOLERANCE);
            let contained = if inside {
                ends.iter()
                    .all(|p| p.length() <= cylinder.radius() + tolerance)
            } else {
                golf_spaces::segment_distance(&ends, Point3::ZERO) >= cylinder.radius() - tolerance
            };
            if !contained {
                return Err(OpError::Unsupported(
                    "a concave blend whose end cylinder crosses its line",
                ));
            }
            let bounds = tool
                .bounds()
                .map_err(golf_core::part::OperationError::from)?
                .ok_or(OpError::Invalid("a blend's tool has no bounds"))?;
            let reach = (bounds.max - bounds.min).length() + radius;
            let middle = surface
                .isometry
                .inverse_transform_point((bounds.min + bounds.max) / 2.);
            let placement =
                surface
                    .isometry
                    .compose(golf_spaces::Rigid::new(Isometry3::translation(
                        0.,
                        0.,
                        middle.z - reach,
                    ))?)?;
            let (mut cylinder_tool, _) = crate::cylinder(cylinder.radius(), reach + reach)?;
            cylinder_tool.edit(|op| op.move_by(placement.raw()))?;
            crate::boolean(
                tool,
                &cylinder_tool,
                if inside {
                    BooleanOp::Common
                } else {
                    BooleanOp::Cut
                },
            )?;
            clipped.push((Arc::new(surface.retained()), inside));
            continue;
        }
        if !matches!(*surface.as_geometry(), Surface::Plane(_)) {
            return Err(OpError::Unsupported(
                "a concave blend ending on an unsupported surface",
            ));
        }
        let mut normal = face.surface_normal_at_local(point)?;
        let into = leaving(part, blended.edge, vertex)?.dot(normal);
        if into.abs() <= PARALLEL {
            return Err(OpError::Unsupported(
                "a concave blend tangent to its end plane",
            ));
        }
        if into > 0. {
            normal = -normal;
        }
        if let Run::Arc {
            centre,
            axis,
            start,
            angle,
        } = blended.run
        {
            let radius = (point - centre).length();
            let a = radius * start.dot(normal);
            let b = radius * axis.cross(start).dot(normal);
            let base = (centre - point).dot(normal);
            let peak = golf_spaces::real::atan2(b, a).rem_euclid(TAU);
            let height =
                |t: f64| base + a * golf_spaces::real::cos(t) + b * golf_spaces::real::sin(t);
            let mut maximum = height(0.).max(height(angle));
            if peak <= angle {
                maximum = maximum.max(height(peak));
            }
            if maximum > BASE_TOLERANCE {
                return Err(OpError::Unsupported(
                    "a concave blend whose end plane crosses its arc",
                ));
            }
        }
        let bounds = tool
            .bounds()
            .map_err(golf_core::part::OperationError::from)?
            .ok_or(OpError::Invalid("a blend's tool has no bounds"))?;
        let reach = (bounds.max - bounds.min).length() + radius;
        let placed = isometry_from_axes(point, -normal, orient::any_square(normal))?;
        let mut sketch = Sketch::new(SketchSurface::plane(placed)?);
        sketch.polygon(&[
            Point2::new(-reach, -reach),
            Point2::new(reach, -reach),
            Point2::new(reach, reach),
            Point2::new(-reach, reach),
        ]);
        let region = golf_sketch::regions(&golf_sketch::wires(&sketch, JOIN)?)
            .into_iter()
            .next()
            .ok_or(OpError::Invalid("a cap bounds no region"))?;
        let (half, _) = crate::extrude(&region, &placed, reach)?;
        crate::boolean(tool, &half, BooleanOp::Common)?;
    }
    Ok(())
}

/// The faces the tools may cut: those of each chosen edge, and those round each end of one.
fn cut_faces(part: &Part, blended: &[Blended]) -> Result<HashSet<FaceKey>, OpError> {
    let mut faces = HashSet::new();
    for blend in blended {
        for &vertex in &blend.ends {
            for &edge in part.vertex_edges(vertex)? {
                faces.extend(part.edge_faces(edge)?.iter().copied());
            }
        }
        faces.extend(part.edge_faces(blend.edge)?.iter().copied());
    }
    Ok(faces)
}

/// The surface of the tool's face the ball sweeps: a cylinder of `radius` along a line; round an
/// arc, a torus whose tube has `radius`, a circle of `radius` turned, or a ball of `radius`; along
/// another curve, a circle of `radius` swept.
fn blend_surface(tool: &Part, run: &Run, radius: f64) -> Option<Arc<Placed<Surface>>> {
    let near = |r: f64| (r - radius).abs() <= JOIN * radius.max(1.);
    tool.faces()
        .map(|(_, f)| f.surface_local())
        .find(|s| match (run, s.as_geometry()) {
            (Run::Line { .. }, Surface::Cylinder(c)) => near(c.radius()),
            (Run::Arc { .. }, Surface::Torus(t)) => near(t.minor_radius()),
            (Run::Arc { .. }, Surface::Sphere(b)) => near(b.radius()),
            (Run::Arc { .. }, Surface::Revolution(r)) => {
                matches!(r.profile(), Curve::Circle(c) if near(c.radius()))
            }
            (Run::Curved { .. }, Surface::Sweep(w)) => {
                matches!(w.profile().curve(), Curve::Circle(c) if near(c.radius()))
            }
            _ => false,
        })
        .map(|surface| Arc::new(surface.retained()))
}

/// The edge, its run, and its tool's profile, from where the ball of `radius` touches both faces in
/// the section through the middle of the edge.
fn blended(part: &Part, edge: EdgeKey, radius: f64) -> Result<Blended, OpError> {
    let rec = part.edge_record(edge)?;
    let [f, g] = part.edge(edge)?.two_faces()?;
    let (from, to) = rec.range();
    let curve = rec.curve_local();
    let run = match is_line(part, edge) {
        true => {
            let (start, end) = (curve.point(from), curve.point(to));
            Run::Line {
                start,
                along: (end - start).normalize(),
                length: (end - start).length(),
            }
        }
        false => {
            let free = curve.as_free();
            match free.as_ref().map(|(c, i)| (c.as_ref(), i)) {
                Some((Curve::Circle(circle), isometry)) => {
                    let [a, b] = rec.ends();
                    Run::arc(circle, isometry.raw(), (from, to), a == b)
                }
                _ => curved(part, edge, [f, g], radius)?,
            }
        }
    };
    let middle = curve.point(Umm((from.0 + to.0) / 2.));
    // The section's plane: across a line, through an arc's axis, or the frame's across a curve.
    let (across, up) = match &run {
        &Run::Line { along, .. } => {
            let across = orient::any_square(along);
            (across, along.cross(across))
        }
        &Run::Arc { centre, axis, .. } => ((middle - centre).normalize(), axis),
        Run::Curved {
            frame, from, to, ..
        } => {
            let at = frame
                .derivatives::<1>(Umm((from + to) / 2.))
                .ok_or(golf_core::geometry::GeometryError::UndefinedFrame)?;
            (at.axes[0][0], at.axes[1][0])
        }
    };
    // The face whose loop runs along the edge first, as the edge's tangent runs.
    let runs_along = |face: FaceKey| -> Result<bool, OpError> {
        Ok(part
            .face_record(face)?
            .loops()
            .iter()
            .flatten()
            .find(|c| c.edge_key() == edge)
            .is_some_and(|c| !c.reversed))
    };
    let [f, g] = match runs_along(f)? {
        true => [f, g],
        false => [g, f],
    };
    let convex = part
        .edge(edge)?
        .sharp_at_middle(crate::PARALLEL)?
        .ok_or(OpError::Invalid("no corner at the edge"))?;
    let (nf, ng) = (
        part.face(f)?.surface_normal_at_local(middle)?,
        part.face(g)?.surface_normal_at_local(middle)?,
    );
    let signed_radius = if convex { radius } else { -radius };
    let (centre, touches) = ball(part, [f, g], middle, [across, up], signed_radius)?;
    // The ball must touch each face at the middle, and each face's surface along the whole edge.
    for (&face, &(p, _)) in [f, g].iter().zip(&touches) {
        let tolerance = part.face_record(face)?.tolerance().max(BASE_TOLERANCE);
        let on_face = geometry(part.view(), face).is_some_and(|g| g.contains(&p, tolerance));
        let carried = (0..=RUN_CHECKS).all(|i| {
            along_run(&run, middle, [across, up], p, i as f64 / RUN_CHECKS as f64)
                .and_then(|q| off_surface(part, face, q, tolerance))
                .is_some_and(|d| d <= tolerance)
        });
        if !on_face {
            return Err(OpError::Unsupported("a blend too large for its faces"));
        }
        if !carried {
            return Err(OpError::Unsupported(
                "blending by cutting faces not made along the edge",
            ));
        }
    }
    // The section's own coordinates: from the middle across a line or a curve, from the axis round
    // an arc.
    let origin = match run {
        Run::Line { .. } | Run::Curved { .. } => middle,
        Run::Arc { centre, .. } => centre,
    };
    let flat = |p: Point3| Point2::new((p - origin).dot(across), (p - origin).dot(up));
    let lean = |n: Vector3| Vector2::new(n.dot(across), n.dot(up));
    let out = OUTSIDE * signed_radius;
    let [(pf, nf_at), (pg, ng_at)] = touches;
    let outline = vec![
        flat(pf),
        flat(pf) + lean(nf_at) * out,
        flat(middle) + lean(nf + ng) * out,
        flat(pg) + lean(ng_at) * out,
        flat(pg),
    ];
    Ok(Blended {
        edge,
        run,
        ends: rec.ends(),
        outline,
        centre: flat(centre),
        convex,
    })
}

/// The point `p`, in the section through `middle` whose axes are `axes`, carried a share `s` of the
/// way along the run from its start; `None` where the frame of a curved run is not defined there.
fn along_run(run: &Run, middle: Point3, axes: [Vector3; 2], p: Point3, s: f64) -> Option<Point3> {
    match *run {
        Run::Line {
            start,
            along,
            length,
        } => Some(p + along * (start + along * (length * s) - middle).dot(along)),
        Run::Arc {
            centre,
            axis,
            start,
            angle,
        } => {
            let at = (middle - centre).normalize();
            let from = golf_spaces::real::atan2(start.cross(at).dot(axis), start.dot(at));
            Some(centre + Rotation3::from_axis_angle(axis, angle * s - from) * (p - centre))
        }
        Run::Curved {
            ref frame,
            from,
            to,
            ..
        } => {
            let at = frame.derivatives::<1>(Umm(from + (to - from) * s))?;
            let d = p - middle;
            Some(at.origin[0] + at.axes[0][0] * d.dot(axes[0]) + at.axes[1][0] * d.dot(axes[1]))
        }
    }
}

/// The run along edge `e`, a curve in the plane of one of `faces`: the frame along the edge's curve
/// whose x axis is the plane's normal, its path run on past each end by [`RUN_ON`] radii. Refuses
/// an edge that is in no plane of its faces, or whose curve is not a spline.
fn curved(part: &Part, e: EdgeKey, faces: [FaceKey; 2], radius: f64) -> Result<Run, OpError> {
    let unsupported = OpError::Unsupported(
        "blending by cutting an edge that is not a line, an arc or a spline in a plane",
    );
    let rec = part.edge_record(e)?;
    let (from, to) = (rec.range().0.0, rec.range().1.0);
    let curve = rec.curve_local();
    let up = faces
        .iter()
        .map(|&f| part.face_record(f).map(|r| r.surface_local()))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|s| matches!(*s.as_geometry(), Surface::Plane(_)))
        .map(|s| s.isometry.rotation() * Vector3::Z)
        .ok_or(unsupported.clone())?;
    let free = curve.as_free().ok_or(unsupported.clone())?;
    let (Curve::Nurbs(nurbs), isometry) = (free.0.as_ref(), free.1) else {
        return Err(unsupported);
    };
    let speeds = [from, to].map(|u| curve.tangent(Umm(u)).length());
    let size = rounding::size_of([curve.point(Umm(from)), curve.point(Umm(to))]);
    if speeds.iter().any(|&v| v <= rounding::of(size)) {
        return Err(OpError::Invalid("an edge with no direction at an end"));
    }
    // Carried on along its end spans, the path is the curve past its ends, as smooth as the
    // frame needs; its parameters are `before` more than the edge's.
    let [before, after] = speeds.map(|v| RUN_ON * radius / v);
    let carried = nurbs.spline().extended(before, after)?;
    let path = Placed::new(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(carried)?),
        isometry,
    );
    let mut knots = match path.as_geometry() {
        Curve::Nurbs(n) => n.spline().knots().knots().to_vec(),
        _ => Vec::new(),
    };
    knots.dedup();
    // The frame is proven regular between its samples; more samples between the knots narrow
    // what each interval must prove.
    let mut pieces = 1;
    let frame = loop {
        let samples = knots
            .windows(2)
            .flat_map(|w| (0..pieces).map(move |k| w[0] + (w[1] - w[0]) * k as f64 / pieces as f64))
            .chain(knots.last().copied())
            .map(|u| (Umm(u), up))
            .collect::<Vec<_>>();
        match HermiteFrame::new(path.clone(), &samples) {
            Err(golf_core::geometry::GeometryError::FrameInterval { .. })
                if pieces < MOST_FRAME_PIECES =>
            {
                pieces *= 2;
            }
            frame => break frame?,
        }
    };
    Ok(Run::Curved {
        frame: Arc::new(SweepFrame::interpolated(frame)),
        from: from + before,
        to: to + before,
        speeds,
    })
}

/// How far `p` is from the surface of `face`.
fn off_surface(part: &Part, face: FaceKey, p: Point3, tolerance: f64) -> Option<f64> {
    let surface = part.face_record(face).ok()?.surface_local();
    let local = surface.isometry.inverse_transform_point(p);
    let uv = surface
        .geometry
        .project_for_or_within(&local, None, ProjectionRequest::Distance(tolerance), 0.)
        .ok()?;
    Some((surface.geometry.point(uv) - local).length())
}

/// The ball's centre and contacts in the plane through `middle` spanned by unit `axes`.
/// A positive radius places the centre inside both faces; a negative radius places it outside.
fn ball(
    part: &Part,
    faces: [FaceKey; 2],
    middle: Point3,
    axes: [Vector3; 2],
    radius: f64,
) -> Result<(Point3, [(Point3, Vector3); 2]), OpError> {
    let unsettled = OpError::Unsupported("a blend whose ball cannot be placed");
    let foot = |face: FaceKey, p: Point3| -> Result<(Point3, Vector3), OpError> {
        let surface = part.face_record(face)?.surface_local();
        let local = surface.isometry.inverse_transform_point(p);
        let uv = surface.geometry.project_for_or_within(
            &local,
            None,
            ProjectionRequest::Foot(JOIN),
            0.,
        )?;
        let at = surface.point(uv);
        let normal = surface
            .outward_normal(uv, part.face_record(face)?.same_sense())
            .ok_or(golf_core::geometry::FaceError::NoNormal)?;
        Ok((at, normal))
    };
    let [na, nb] = faces.map(|f| Ok::<_, OpError>(part.face(f)?.surface_normal_at_local(middle)?));
    let (na, nb) = (na?, nb?);
    let mut centre = middle - (na + nb) * (radius / (1. + na.dot(nb)));
    for _ in 0..CENTRE_STEPS {
        let [(pa, na), (pb, nb)] = [foot(faces[0], centre)?, foot(faces[1], centre)?];
        // A positive radius places the centre inward, a negative radius outward.
        let residual = Vector2::new(
            (centre - pa).dot(na) + radius,
            (centre - pb).dot(nb) + radius,
        );
        let (a, b, c, d) = (
            na.dot(axes[0]),
            na.dot(axes[1]),
            nb.dot(axes[0]),
            nb.dot(axes[1]),
        );
        let matrix = Matrix2::from_cols(Vector2::new(a, c), Vector2::new(b, d));
        let det = matrix.determinant();
        let condition = rounding::condition2(matrix);
        if !condition.is_finite() {
            return Err(unsettled);
        }
        let step = Vector2::new(
            (d * residual.x - b * residual.y) / det,
            (a * residual.y - c * residual.x) / det,
        );
        if rounding::solution_error(condition, step.length().max(radius.abs())) > JOIN {
            return Err(unsettled);
        }
        centre -= axes[0] * step.x + axes[1] * step.y;
        // The centre is the axis of the stored blend, so it is needed to rounding. Its steps stop
        // at a tenth of that, or at the error of the solve where that is larger.
        let size = rounding::size_of([centre]).max(radius.abs());
        let stop =
            rounding::stop(rounding::of(size), size).max(rounding::solution_error(condition, size));
        if step.length() <= stop {
            let contacts = [foot(faces[0], centre)?, foot(faces[1], centre)?];
            if contacts
                .iter()
                .all(|(p, n)| ((centre - p).dot(*n) + radius).abs() <= JOIN)
            {
                return Ok((centre, contacts));
            }
        }
    }
    Err(unsettled)
}

/// Whether the faces round vertex `v` other than those of `edge` close round it convexly: every
/// other edge at `v` is convex.
fn caps(part: &Part, v: VertexKey, edge: EdgeKey) -> Result<bool, OpError> {
    part.vertex_edges(v)?
        .iter()
        .filter(|&&e| e != edge)
        .try_fold(true, |all, &e| {
            Ok(all && part.edge(e)?.convex_at_middle(crate::PARALLEL)?)
        })
}

/// Whether two chosen edges meeting at `v` turn there with the part inside more than half a turn:
/// whether the other edge there is concave.
fn reflex(part: &Part, v: VertexKey, edges: [EdgeKey; 2]) -> Result<bool, OpError> {
    part.vertex_edges(v)?
        .iter()
        .filter(|e| !edges.contains(e))
        .try_fold(false, |any, &e| {
            if any {
                return Ok(true);
            }
            let edge = part.edge(e)?;
            Ok(!edge.convex_at_middle(crate::PARALLEL)?
                && !edge.smooth_at_middle(crate::PARALLEL)?)
        })
}

/// The unit direction in which edge `e` leaves its vertex `v`.
fn leaving(part: &Part, e: EdgeKey, v: VertexKey) -> Result<Vector3, OpError> {
    let rec = part.edge_record(e)?;
    let (from, to) = rec.range();
    let along = match rec.ends()[0] == v {
        true => rec.curve_local().tangent(from),
        false => -rec.curve_local().tangent(to),
    };
    Ok(along.normalize())
}

/// The tool of a blended edge, run on past its ends by `runs`.
fn tool(b: &Blended, runs: [f64; 2]) -> Result<Part, OpError> {
    let region = |isometry: Isometry<3>| -> Result<Region, OpError> {
        let mut sketch = Sketch::new(SketchSurface::plane(isometry)?);
        let n = b.outline.len();
        for w in b.outline.windows(2) {
            sketch.segment(w[0], w[1]);
        }
        // The arc faces the edge, on the same side of the centre as the outline's corner.
        let bearing = |p: Point2| {
            let d = p - b.centre;
            golf_spaces::real::atan2(d.y, d.x)
        };
        let start = bearing(b.outline[n - 1]);
        let anticlockwise = (bearing(b.outline[0]) - start).rem_euclid(TAU);
        let past_corner = (bearing(b.outline[2]) - start).rem_euclid(TAU);
        let angle = match past_corner < anticlockwise {
            true => anticlockwise,
            false => anticlockwise - TAU,
        };
        sketch.arc(b.centre, b.outline[n - 1], angle)?;
        golf_sketch::regions(&golf_sketch::wires(&sketch, JOIN)?)
            .into_iter()
            .next()
            .ok_or(OpError::Invalid("a blend's tool bounds no region"))
    };
    match b.run {
        Run::Curved {
            ref frame,
            from,
            to,
            speeds,
        } => {
            // At most the path's own ends, which the runs reach but for rounding.
            let span = frame.path().as_geometry().span();
            let range = [
                (from - runs[0] / speeds[0]).max(0.),
                (to + runs[1] / speeds[1]).min(span),
            ];
            let (tool, _) = crate::sweep_framed(
                &region(Isometry::<3>::identity())?,
                frame.clone(),
                range.map(Umm),
                &golf_surfacing::SeparationOptions::default(),
            )?;
            Ok(tool)
        }
        Run::Line {
            start,
            along,
            length,
        } => {
            let middle = start + along * (length / 2.);
            let across = orient::any_square(along);
            // The section's coordinates are from the middle; the sketch starts back along the run.
            let from = middle - along * (length / 2. + runs[0]);
            let placed = isometry_from_axes(from, along, across)?;
            let (tool, _) = crate::extrude(&region(placed)?, &placed, length + runs[0] + runs[1])?;
            Ok(tool)
        }
        Run::Arc {
            centre,
            axis,
            start,
            angle,
        } => {
            let reach = b.outline.iter().map(|p| p.x).fold(0., f64::max);
            let back = runs[0] / reach;
            let first = Rotation3::from_axis_angle(axis, -back) * start;
            // Sketch x out from the axis, y along it.
            let placed = isometry_from_axes(centre, first.cross(axis), first)?;
            let up = Axis {
                origin: Point2::ZERO,
                direction: Vector2::Y,
            };
            let turn = (angle + back + runs[1] / reach).min(TAU);
            let (tool, _) = crate::revolve(&region(placed)?, &placed, up, turn)?;
            Ok(tool)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_circular_edge_keeps_its_short_arc() {
        let circle = golf_core::geometry::Circle::full(2.).expect("positive radius");
        let span = 1e-14;
        let Run::Arc { angle, .. } =
            Run::arc(&circle, &Isometry3::IDENTITY, (Umm(0.), Umm(span)), false)
        else {
            panic!("the edge is circular");
        };
        assert_eq!(angle, span / 2.);
    }

    #[test]
    fn closed_circular_edge_blends_through_a_whole_turn() {
        let body = crate::cylinder(13., 5.).expect("the cylinder is valid").0;
        let edge = body
            .edges()
            .find(|(_, e)| e.ends()[0] == e.ends()[1])
            .expect("the cylinder has a circular rim")
            .0;
        let blend = blended(&body, edge, 1.).expect("the rim admits a blend");
        let Run::Arc { angle, .. } = blend.run else {
            panic!("the rim is circular")
        };
        assert_eq!(angle, TAU);
    }

    fn positive_sides(part: &Part, middle: Point3) -> [FaceKey; 2] {
        [Vector3::X, Vector3::Y].map(|normal| {
            part.faces()
                .find(|(_, f)| f.surface_normal_at_local(middle).expect("plane normal") == normal)
                .expect("positive side of the cube")
                .0
        })
    }

    #[test]
    fn a_translated_ball_checks_contact_when_its_centre_cannot_move_further() {
        let place = |shift: f64| {
            let mut body = crate::cuboid(1., 1., 1.).expect("unit cube").0;
            body.edit(|op| op.move_by(&Isometry3::translation(shift, shift, 0.)))
                .expect("translated cube");
            let middle = Point3::new(shift + 1., shift + 1., 0.5);
            let faces = positive_sides(&body, middle);
            ball(&body, faces, middle, [Vector3::X, Vector3::Y], 0.1)
        };
        let (centre, contacts) = place(1e6).expect("contacts within the profile tolerance");
        for (point, _) in contacts {
            assert!((centre.distance(point) - 0.1).abs() <= JOIN);
        }
        assert!(place(1e8).is_err());
    }

    #[test]
    fn the_ball_needs_two_resolvable_contact_directions_in_its_section() {
        let body = crate::cuboid(1., 1., 1.).expect("unit cube").0;
        let middle = Point3::new(1., 1., 0.5);
        let faces = positive_sides(&body, middle);
        let place = |tilt: f64| {
            ball(
                &body,
                faces,
                middle,
                [Vector3::X, (Vector3::Z + Vector3::Y * tilt).normalize()],
                0.25,
            )
        };
        assert!(place(0.5e-7).is_err());
        let (centre, _) = place(2e-7).expect("both contact distances resolve");
        assert!((centre - Point3::new(0.75, 0.75, 0.5)).length() <= JOIN);
    }
}
