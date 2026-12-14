/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fillets and chamfers of chains of lines and arcs on a plane that meet one another tangentially,
//! as round the edge of an extruded sketch with rounded corners.
//!
//! Each edge is between the plane and a side face that is the same across the edge all along it:
//! a plane beside a line, or a cylinder or cone about an arc's axis. So the blend across the edge
//! is the same all along it: a cylinder or plane along a line, and a torus, turned arc or cone
//! about an arc's axis. Where two blends meet, their side faces are tangent across a straight
//! third edge, and the two blends end on one section across the edges there.

use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::collections::HashMap;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchEntity;
use golf_core::part::ChangeMap;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use super::Kind;
use super::section::Across;
use super::section::Blended;
use super::section::Turned;
use super::section::on_axis;
use super::section::refuse_reaching;
use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::orient;
use crate::planar::is_line;
use crate::planar::run;
use crate::planar::segment;

/// How far, as a multiple of the base tolerance, two blends' points at a vertex they share may be
/// apart and still be one point.
const SAME_POINT: f64 = 10.;

/// The section a blend has across its edge, placed along the edge.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// Along a line: across it in the plane, and the plane's normal, are the section's axes, with
    /// the edge at their origin.
    Straight {
        along: Vector3,
        across: Vector3,
        up: Vector3,
    },
    /// About an arc's axis, the edge at its radius.
    Round(Turned),
}

/// One edge of a chain.
#[derive(Clone, Debug)]
struct Strip {
    edge: EdgeKey,
    /// The plane, then the side face.
    faces: [FaceKey; 2],
    /// The edge's ends in the order the plane's loop runs it.
    ends: [VertexKey; 2],
    shape: Shape,
    across: Across,
    blended: Blended,
    /// The edge's point half way along it.
    middle: Point3,
}

struct Corners {
    joined: BTreeMap<VertexKey, Point3>,
    ends: BTreeMap<VertexKey, End>,
}

struct End {
    face: FaceKey,
    plane: FaceKey,
    contacts: [Point3; 2],
    section: Run,
}

/// Blends `edges`, chains of lines and arcs on planes that meet tangentially, of `part`.
pub(super) fn blend(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
) -> Result<ChangeMap, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let strips = edges
            .iter()
            .map(|&e| strip(part, e, plane_of(part, e, edges)?, kind))
            .collect::<Result<Vec<_>, _>>()?;
        let Corners {
            joined: corners,
            ends,
        } = corners(part, &strips, kind)?;
        check_room(part, &strips)?;
        let touched = strips
            .iter()
            .flat_map(|s| s.faces)
            .chain(ends.values().map(|e| e.face))
            .collect::<std::collections::BTreeSet<_>>();
        let ((), result) = crate::stage(operation, |edit, part| {
            let mut a = Assembler::new(edit, BASE_TOLERANCE);
            a.adopt_part(part, |v| {
                !corners.contains_key(&v) && !ends.contains_key(&v)
            })?;
            let by_edge = strips
                .iter()
                .map(|s| (s.edge, s))
                .collect::<HashMap<_, _>>();
            for &f in &touched {
                let face = part.face_record(f)?;
                let loops = face
                    .loops()
                    .iter()
                    .map(|l| {
                        l.iter().try_fold(Vec::new(), |mut runs, c| {
                            let edge_ends = part.edge_record(c.edge_key())?.ends();
                            let v = edge_ends[usize::from(!c.reversed)];
                            let run = face_run(part, f, c, &by_edge, &corners, &ends)?;
                            let finish = run.as_ref().map(Run::end);
                            runs.extend(run);
                            if let Some(end) = ends.get(&v).filter(|e| e.face == f) {
                                // A contact at one point ends where the blend's section starts.
                                let finish = finish.unwrap_or(end.contacts[0]);
                                runs.push(
                                    if (finish - end.contacts[0]).length()
                                        <= BASE_TOLERANCE * SAME_POINT
                                    {
                                        end.section.clone()
                                    } else {
                                        end.section.reversed()
                                    },
                                );
                            }
                            Ok::<_, OpError>(runs)
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let loops = super::coedges(&mut a, &loops)?;
                let loops = a.keep_pcurves(loops, face.loops())?;
                let loops = a.exact_pcurves(face.surface_local(), loops)?;
                let reference = a.edit.face(f)?;
                a.edit.set_face_loops(reference, loops)?;
                a.edit.add_continuation(
                    BatchEntity::Face(reference),
                    part.source(Entity::Face(f))?,
                )?;
            }
            for s in &strips {
                let (surface, same, loop_runs) = blend_face(part, s, kind)?;
                let loops = super::coedges(&mut a, &[loop_runs])?;
                let loops = a.exact_pcurves(&surface, loops)?;
                let made = a
                    .edit
                    .add_placed_face(&surface, same, loops, BASE_TOLERANCE)?;
                a.edit
                    .add_source(BatchEntity::Face(made), part.source(Entity::Edge(s.edge))?)?;
            }
            Ok(())
        })?;
        let touched = touched
            .into_iter()
            .map(|f| {
                result
                    .changes()
                    .face(f)?
                    .ok_or(golf_core::part::OperationError::Removed)
            })
            .collect::<Result<Vec<_>, _>>()?;
        super::refuse_crossing_loops(operation.part()?, touched)?;
        let mut changes = result.changes().clone();
        changes.then(operation.remove_unused()?.changes())?;
        changes.then(&crate::assemble::shells(operation)?)?;
        Ok(changes)
    })
}

/// Whether edge `e` is of a kind this module blends: a line between two planes, or an arc between
/// a plane and a cylinder or cone about the arc's axis, square to the plane.
pub(super) fn fits(part: &Part, e: EdgeKey) -> Result<bool, OpError> {
    let [f, g] = part.edge(e)?.two_faces()?;
    Ok(beside(part, e, f, g)?.is_some() || beside(part, e, g, f)?.is_some())
}

/// Whether the chains of `set` meet and end as this module blends them: no three edges share a
/// vertex, two edges at a vertex run on tangentially, and each open end is a vertex whose one other face is a plane square to the
/// edge there, met by a line on each of the edge's faces that runs from the vertex into that face,
/// so that the blend stays within the end face.
pub(super) fn ends_fit(part: &Part, set: &[EdgeKey]) -> Result<bool, OpError> {
    for &e in set {
        let rec = part.edge_record(e)?;
        let faces = part.edge_faces(e)?.iter().copied().collect::<Vec<_>>();
        for (k, v) in rec.ends().into_iter().enumerate() {
            let chosen = part
                .vertex_edges(v)?
                .iter()
                .copied()
                .filter(|o| set.contains(o))
                .collect::<Vec<_>>();
            if let &[a, b] = chosen.as_slice() {
                let [ahead, onward] = [a, b].map(|o| super::edge_direction_at(part, o, v));
                let (ahead, onward) = (ahead?, onward?);
                if ahead.cross(onward).length() > PARALLEL || ahead.dot(onward) > 0. {
                    return Ok(false);
                }
            }
            match chosen.len() {
                1 => {}
                2 => continue,
                _ => return Ok(false),
            }
            let third = part
                .vertex_query(v)?
                .incident_faces()?
                .into_iter()
                .filter(|f| !faces.contains(f))
                .collect::<Vec<_>>();
            let &[face] = third.as_slice() else {
                return Ok(false);
            };
            let surface = part.face_record(face)?.surface_local();
            if !matches!(*surface.as_geometry(), Surface::Plane(_)) {
                return Ok(false);
            }
            let u = match k {
                0 => rec.range().0,
                _ => rec.range().1,
            };
            let tangent = rec.curve_local().tangent(u).normalize();
            let normal = surface.isometry.rotation() * Vector3::Z;
            if normal.cross(tangent).length() > PARALLEL {
                return Ok(false);
            }
            let here = part.vertex(v)?.point_local();
            for &side in &faces {
                let lines = part.vertex_edges(v)?.iter().try_fold(true, |all, &o| {
                    Ok::<_, OpError>(
                        all && (o == e || !part.edge_faces(o)?.contains(&side) || is_line(part, o)),
                    )
                })?;
                if !lines {
                    return Ok(false);
                }
                // The way into the face from the edge, square to it: its outward normal across
                // the way its loop runs the edge.
                let reversed = part
                    .face_record(side)?
                    .loops()
                    .iter()
                    .flatten()
                    .find(|c| c.edge_key() == e)
                    .is_some_and(|c| c.reversed);
                let way = match reversed {
                    true => -tangent,
                    false => tangent,
                };
                let into = part.face(side)?.surface_normal_at_local(here)?.cross(way);
                for &o in part.vertex_edges(v)?.iter() {
                    if o != e
                        && part.edge_faces(o)?.contains(&side)
                        && super::edge_direction_at(part, o, v)?.dot(into) <= 0.
                    {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

/// How edge `e` runs beside `plane`, against `side`.
enum Beside {
    /// A line, `side` a plane.
    Straight,
    /// An arc in `plane` about the axis through `centre` along `axis` of `side`, a cylinder or cone
    /// square to the plane.
    Arc { centre: Point3, axis: Vector3 },
}

/// How edge `e` runs beside `plane` against `side`, where it is a line between them, both planes,
/// or an arc in `plane` about the axis of `side`, a cylinder or cone square to it, at the same
/// height and distance from the axis at its ends and middle within its tolerance; `None` for any
/// other edge.
fn beside(
    part: &Part,
    e: EdgeKey,
    plane: FaceKey,
    side: FaceKey,
) -> Result<Option<Beside>, OpError> {
    let rec = part.edge_record(e)?;
    let [a, b] = rec.ends();
    let plane = part.face_record(plane)?.surface_local();
    if !matches!(*plane.as_geometry(), Surface::Plane(_)) {
        return Ok(None);
    }
    let side = part.face_record(side)?.surface_local();
    Ok(match (is_line(part, e), side.as_geometry()) {
        (true, Surface::Plane(_)) => Some(Beside::Straight),
        (false, Surface::Cylinder(_) | Surface::Cone(_)) if a != b => {
            let origin = side.isometry * Point3::ZERO;
            let axis = side.isometry.rotation() * Vector3::Z;
            let up = plane.isometry.rotation() * Vector3::Z;
            let centre = origin + axis * (plane.isometry.translation() - origin).dot(axis);
            let (from, to) = rec.range();
            let tolerance = rec.tolerance().max(BASE_TOLERANCE);
            let offsets = [0., 0.5, 1.].map(|t| {
                let d = rec.curve_local().point(Umm(from.0 + (to.0 - from.0) * t)) - centre;
                let h = d.dot(axis);
                (h, (d - axis * h).length())
            });
            let fits = up.cross(axis).length() <= PARALLEL
                && offsets[0].1 > tolerance
                && offsets.iter().all(|&(h, reach)| {
                    h.abs() <= tolerance && (reach - offsets[0].1).abs() <= tolerance
                });
            fits.then_some(Beside::Arc { centre, axis })
        }
        _ => None,
    })
}

fn plane_of(part: &Part, e: EdgeKey, chosen: &[EdgeKey]) -> Result<FaceKey, OpError> {
    let mut candidates = part.edge_faces(e)?.iter().copied().collect::<Vec<_>>();
    for v in part.edge_record(e)?.ends() {
        let beside = part
            .vertex_edges(v)?
            .iter()
            .copied()
            .filter(|&o| o != e && chosen.contains(&o))
            .collect::<Vec<_>>();
        match beside.as_slice() {
            [] => {}
            &[other] => {
                let faces = part.edge_faces(other)?;
                candidates.retain(|f| faces.contains(f));
            }
            _ => {
                return Err(OpError::Unsupported(
                    "a chain of blends that does not close, or that branches",
                ));
            }
        }
    }
    for face in candidates {
        if matches!(
            part.face_record(face)?.surface_local().as_geometry(),
            Surface::Plane(_)
        ) {
            return Ok(face);
        }
    }
    Err(OpError::Unsupported(
        "a chain of blends that leaves the plane it runs round",
    ))
}

fn strip(part: &Part, e: EdgeKey, plane: FaceKey, kind: Kind) -> Result<Strip, OpError> {
    let unsupported = OpError::Unsupported(
        "blending an edge of a chain that is not a line beside a plane, or an arc beside a \
         cylinder or cone about its axis",
    );
    let rec = part.edge_record(e)?;
    let [a, b] = rec.ends();
    let [f, g] = part.edge(e)?.two_faces()?;
    let side = if f == plane { g } else { f };
    let plane_rec = part.face_record(plane)?;
    if !matches!(*plane_rec.surface_local().as_geometry(), Surface::Plane(_)) {
        return Err(unsupported);
    }
    let up = plane_rec.surface_local().isometry.rotation() * Vector3::Z;
    let reversed = plane_rec
        .loops()
        .iter()
        .flatten()
        .find(|c| c.edge_key() == e)
        .is_some_and(|c| c.reversed);
    let (from, to) = rec.range();
    let (ends, start, way) = match reversed {
        false => ([a, b], from, 1.),
        true => ([b, a], to, -1.),
    };
    let at = part.vertex(ends[0])?.point_local();
    let along = (rec.curve_local().tangent(start) * way).normalize();
    let middle = rec.curve_local().point(Umm((from.0 + to.0) / 2.));
    let (shape, point, frame) = match beside(part, e, plane, side)? {
        Some(Beside::Straight) => {
            let across = up.cross(along);
            (
                Shape::Straight { along, across, up },
                Vector2::ZERO,
                [across, up],
            )
        }
        Some(Beside::Arc { centre, axis }) => {
            let reach = at - centre;
            let reach = reach - axis * reach.dot(axis);
            let radius = reach.length();
            let radial = reach / radius;
            (
                Shape::Round(Turned {
                    centre,
                    axis,
                    radial,
                }),
                Vector2::new(radius, 0.),
                [radial, axis],
            )
        }
        None => return Err(unsupported),
    };
    let in_section = |v: Vector3| Vector2::new(v.dot(frame[0]), v.dot(frame[1])).normalize();
    let mut into = [Vector2::ZERO; 2];
    let mut normals = [Vector2::ZERO; 2];
    for (k, face) in [plane, side].into_iter().enumerate() {
        // The side face runs the edge the other way.
        let way = if k == 0 { along } else { -along };
        let out = part.face(face)?.surface_normal_at_local(at)?;
        into[k] = in_section(out.cross(way));
        normals[k] = in_section(out);
    }
    let across = Across {
        point,
        into,
        normals,
    };
    let blended = across.blend(kind.across([plane, side])?)?;
    // A blend may meet a face at the axis, at one point, but not reach past it.
    if let Shape::Round(_) = shape
        && blended
            .meets
            .iter()
            .any(|&m| m.x <= BASE_TOLERANCE && !on_axis(m))
    {
        return Err(OpError::Unsupported("a blend that reaches its axis"));
    }
    Ok(Strip {
        edge: e,
        faces: [plane, side],
        ends,
        shape,
        across,
        blended,
        middle,
    })
}

impl Strip {
    /// The point `m` of the section across the edge at its point `at`, in space.
    fn place(&self, at: Point3, m: Vector2) -> Point3 {
        match self.shape {
            Shape::Straight { across, up, .. } => at + across * m.x + up * m.y,
            Shape::Round(t) => {
                let d = at - t.centre;
                let radial = (d - t.axis * d.dot(t.axis)).normalize();
                t.centre + radial * m.x + t.axis * m.y
            }
        }
    }

    /// How far `p` is into face `k` from the edge, where it is alongside the edge, between its
    /// ends, and on the face's line across it.
    fn in_front(&self, part: &Part, p: Point3, k: usize) -> Option<f64> {
        let [a, b] = self
            .ends
            .map(|v| part.vertex(v).map(|v| v.point_local()).ok());
        let (a, b) = (a?, b?);
        let section = match self.shape {
            Shape::Straight { along, across, up } => {
                let t = (p - a).dot(along);
                if t <= 0. || t >= (b - a).dot(along) {
                    return None;
                }
                let d = p - (a + along * t);
                Vector2::new(d.dot(across), d.dot(up))
            }
            Shape::Round(turned) => {
                // Angles about the axis from the first end, the way the edge runs.
                let angle = |q: Point3| {
                    let d = q - turned.centre;
                    let radial = d - turned.axis * d.dot(turned.axis);
                    golf_spaces::real::atan2(
                        turned.axis.dot(turned.radial.cross(radial)),
                        turned.radial.dot(radial),
                    )
                };
                let way = match angle(self.middle) >= 0. {
                    true => 1.,
                    false => -1.,
                };
                let turned_to = |q: Point3| (way * angle(q)).rem_euclid(TAU);
                if !(0. < turned_to(p) && turned_to(p) < turned_to(b)) {
                    return None;
                }
                let d = p - turned.centre;
                let height = d.dot(turned.axis);
                Vector2::new((d - turned.axis * height).length(), height)
            }
        };
        let apart = section - self.across.point;
        let into = self.across.into[k];
        (apart.perp_dot(into).abs() <= BASE_TOLERANCE * SAME_POINT).then(|| apart.dot(into))
    }

    /// The direction `d` of the section across the edge at its point `at`, in space.
    fn direction(&self, at: Point3, d: Vector2) -> Vector3 {
        self.place(at, d + self.across.point) - self.place(at, self.across.point)
    }

    /// Where the blend meets face `k` (0 the plane, 1 the side), from the edge's first end to its
    /// second; `None` where it meets the face at one point, on the axis.
    fn contact(&self, part: &Part, k: usize) -> Result<Option<Run>, OpError> {
        let [p, q] = self.ends.map(|v| part.vertex(v).map(|v| v.point_local()));
        let m = self.blended.meets[k];
        let (start, end) = (self.place(p?, m), self.place(q?, m));
        match self.shape {
            Shape::Straight { .. } => segment(start, end).map(Some),
            Shape::Round(_) if on_axis(m) => Ok(None),
            Shape::Round(_) => {
                let (circle, isometry) =
                    Circle::through(&start, &self.place(self.middle, m), &end)?;
                Ok(Some(run(Curve::Circle(circle), isometry)?))
            }
        }
    }

    /// The blend's section at its end `v`, from the plane to the side face.
    fn end(&self, part: &Part, v: VertexKey, kind: Kind) -> Result<Run, OpError> {
        let at = part.vertex(v)?.point_local();
        let [a, b] = self.blended.meets.map(|m| self.place(at, m));
        match kind {
            Kind::Round(_) => {
                let middle = self.place(at, self.blended.middle);
                let (circle, isometry) = Circle::through(&a, &middle, &b)?;
                run(Curve::Circle(circle), isometry)
            }
            Kind::Bevel(_) | Kind::Offset(_) => segment(a, b),
            Kind::Linear(_) | Kind::Law { .. } => Err(OpError::Unsupported(
                "a varying fillet on an edge that is not a line",
            )),
        }
    }
}

/// Refuses a blend that would take in a point of another loop of the plane or a side face: one
/// alongside the edge, on the face, nearer the edge than where the blend meets the face.
fn check_room(part: &Part, strips: &[Strip]) -> Result<(), OpError> {
    let chain_edges = strips.iter().map(|s| s.edge).collect::<Vec<_>>();
    for s in strips {
        for (k, &face) in s.faces.iter().enumerate() {
            let reach = (s.blended.meets[k] - s.across.point).dot(s.across.into[k]);
            let loops = part.face_record(face)?.loops();
            for l in loops
                .iter()
                .filter(|l| !l.iter().any(|c| chain_edges.contains(&c.edge_key())))
            {
                refuse_reaching(part, l, reach, |p| s.in_front(part, p, k))?;
            }
        }
    }
    Ok(())
}

fn corners(part: &Part, strips: &[Strip], kind: Kind) -> Result<Corners, OpError> {
    let mut found: BTreeMap<VertexKey, Vec<(&Strip, Point3, Point3)>> = BTreeMap::new();
    for s in strips {
        for v in s.ends {
            let at = part.vertex(v)?.point_local();
            let [on_plane, on_side] = s.blended.meets.map(|m| s.place(at, m));
            found.entry(v).or_default().push((s, on_plane, on_side));
        }
    }
    let near = |p: Point3, q: Point3| (p - q).length() <= BASE_TOLERANCE * SAME_POINT;
    found.into_iter().try_fold(
        Corners {
            joined: BTreeMap::new(),
            ends: BTreeMap::new(),
        },
        |mut result, (v, at)| {
            if let [(s, on_plane, on_side)] = at.as_slice() {
                result
                    .ends
                    .insert(v, terminal(part, s, v, [*on_plane, *on_side], kind)?);
                return Ok(result);
            }
            let [(s, plane_a, side_a), (t, plane_b, side_b)] = at.as_slice() else {
                return Err(OpError::Unsupported(
                    "a chain of blends that does not close, or that branches",
                ));
            };
            if !near(*plane_a, *plane_b) || !near(*side_a, *side_b) {
                return Err(OpError::Unsupported(
                    "blends meeting at a vertex where their faces are not tangent",
                ));
            }
            let third = part
                .vertex_edges(v)?
                .iter()
                .copied()
                .filter(|&e| e != s.edge && e != t.edge)
                .collect::<Vec<_>>();
            let &[f] = third.as_slice() else {
                return Err(OpError::Unsupported(
                    "blends meeting at a vertex of more than three edges",
                ));
            };
            let [p, q] = part
                .edge_record(f)?
                .ends()
                .map(|w| part.vertex(w).map(|w| w.point_local()));
            let (p, q) = (p?, q?);
            let far = if part.edge_record(f)?.ends()[0] == v {
                q
            } else {
                p
            };
            let here = part.vertex(v)?.point_local();
            if !is_line(part, f) {
                return Err(OpError::Unsupported(
                    "a chain whose side faces meet along an edge that is not a line",
                ));
            }
            let on_edge = golf_spaces::segment_distance(&[here, far], *side_a)
                <= BASE_TOLERANCE * SAME_POINT
                && (*side_a - here).dot(far - here) < (far - here).length_squared();
            if !on_edge {
                return Err(OpError::Unsupported(
                    "blends whose sides reach past the straight edge between them",
                ));
            }
            result.joined.insert(v, *side_a);
            Ok(result)
        },
    )
}

fn terminal(
    part: &Part,
    s: &Strip,
    v: VertexKey,
    contacts: [Point3; 2],
    kind: Kind,
) -> Result<End, OpError> {
    let unsupported = OpError::Unsupported("an open chain not ending on a perpendicular plane");
    let third = part
        .vertex_query(v)?
        .incident_faces()?
        .into_iter()
        .filter(|f| !s.faces.contains(f))
        .collect::<Vec<_>>();
    let &[face] = third.as_slice() else {
        return Err(unsupported);
    };
    let surface = part.face_record(face)?.surface_local();
    let rec = part.edge_record(s.edge)?;
    let u = if rec.ends()[0] == v {
        rec.range().0
    } else {
        rec.range().1
    };
    let tangent = rec.curve_local().tangent(u);
    if !matches!(*surface.as_geometry(), Surface::Plane(_)) {
        return Err(unsupported);
    }
    let normal = surface.isometry.rotation() * Vector3::Z;
    if normal.cross(tangent.normalize()).length() > PARALLEL {
        return Err(unsupported);
    }
    for (k, &side) in s.faces.iter().enumerate() {
        let edge = part
            .vertex_edges(v)?
            .iter()
            .copied()
            .map(|e| Ok((e, part.edge_faces(e)?.contains(&side))))
            .collect::<Result<Vec<_>, OpError>>()?
            .into_iter()
            .find_map(|(e, on)| (e != s.edge && on).then_some(e))
            .ok_or(unsupported.clone())?;
        let rec = part.edge_record(edge)?;
        let far = rec
            .ends()
            .into_iter()
            .find(|&w| w != v)
            .ok_or(unsupported.clone())?;
        let here = part.vertex(v)?.point_local();
        let far = part.vertex(far)?.point_local();
        if !is_line(part, edge) {
            return Err(unsupported);
        }
        if (contacts[k] - here).dot((far - here).normalize()) < -BASE_TOLERANCE * SAME_POINT {
            return Err(OpError::Unsupported(
                "an open chain whose blend extends past its end face",
            ));
        }
        if golf_spaces::segment_distance(&[here, far], contacts[k]) > BASE_TOLERANCE * SAME_POINT
            || (contacts[k] - here).dot(far - here) >= (far - here).length_squared()
        {
            return Err(OpError::Invalid(
                "a blend too large for the edges beside it",
            ));
        }
    }
    Ok(End {
        face,
        plane: s.faces[0],
        contacts,
        section: s.end(part, v, kind)?,
    })
}

/// The run of face `f`'s coedge `c` after the blends: a blended edge's contact with the face, a
/// third edge at a chain's vertex shortened to the blends, or the coedge as it was; `None` where
/// the contact is one point.
fn face_run(
    part: &Part,
    f: FaceKey,
    c: &Coedge<impl golf_core::geometry::EdgeIdentity>,
    strips: &HashMap<EdgeKey, &Strip>,
    corners: &BTreeMap<VertexKey, Point3>,
    terminal: &BTreeMap<VertexKey, End>,
) -> Result<Option<Run>, OpError> {
    let e = part.edge_record(c.edge_key())?;
    if let Some(s) = strips.get(&c.edge_key()) {
        let k = usize::from(s.faces[1] == f);
        let contact = s.contact(part, k)?;
        // The plane's loop runs the edge as the strip does; the side face's the other way.
        return Ok(match k {
            0 => contact,
            _ => contact.map(|c| c.reversed()),
        });
    }
    let ends = e.ends();
    let ends = if c.reversed { [ends[1], ends[0]] } else { ends };
    if ends
        .iter()
        .any(|v| corners.contains_key(v) || terminal.contains_key(v))
    {
        let [p, q] =
            ends.map(|v| match corners.get(&v) {
                Some(&p) => Ok(p),
                None => match terminal.get(&v) {
                    Some(end) => Ok(end.contacts
                        [usize::from(!part.edge_faces(c.edge_key())?.contains(&end.plane))]),
                    None => part.vertex(v).map(|v| v.point_local()),
                },
            });
        let [a, b] = ends.map(|v| part.vertex(v).map(|v| v.point_local()));
        let (p, q) = (p?, q?);
        // Blends at both ends must leave the edge running its own way.
        if (q - p).dot(b? - a?) <= 0. || (q - p).length() <= BASE_TOLERANCE * SAME_POINT {
            return Err(OpError::Invalid(
                "a blend too large for the edges beside it",
            ));
        }
        return segment(p, q).map(Some);
    }
    Ok(Some(Run::along(e, c)))
}

/// The strip's blend face: its surface, its sense, and its loop along the plane's contact back
/// from the second end, round the first end, along the side's contact and round the second end.
fn blend_face(
    part: &Part,
    s: &Strip,
    kind: Kind,
) -> Result<(Placed<Surface>, bool, Vec<Run>), OpError> {
    let loop_runs = [
        s.contact(part, 0)?.map(|c| c.reversed()),
        Some(s.end(part, s.ends[0], kind)?),
        s.contact(part, 1)?,
        Some(s.end(part, s.ends[1], kind)?.reversed()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let at = part.vertex(s.ends[0])?.point_local();
    let b = &s.blended;
    let surface = match (s.shape, kind, b.centre) {
        (Shape::Straight { along, .. }, Kind::Round(r), Some(centre)) => {
            // `u` from the side away from the edge, so that the face is inside one period.
            let axis = s.place(at, centre);
            let (cylinder, isometry) = Cylinder::about(axis, along, axis - at, r)?;
            Placed::new(
                Surface::Cylinder(cylinder),
                golf_spaces::Rigid::new(isometry)?,
            )
        }
        (Shape::Straight { along, .. }, _, _) => {
            let [p, q] = b.meets.map(|m| s.place(at, m));
            let (plane, isometry) = Plane::about(p, (q - p).cross(along), along)?;
            Placed::new(Surface::Plane(plane), golf_spaces::Rigid::new(isometry)?)
        }
        (Shape::Round(t), Kind::Round(r), Some(centre)) => {
            t.round_surface(centre, r, b.meets, b.middle)?
        }
        (Shape::Round(t), _, _) => t.bevel_surface(b.meets)?,
    };
    let out = s.direction(s.middle, b.out);
    let same = orient::same_sense(&surface, s.place(s.middle, b.middle), out)?;
    Ok((surface, same, loop_runs))
}
