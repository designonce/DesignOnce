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
//!
//! A blend whose size follows a law along each edge has at each point of the edge the section of
//! that size, made as [`varying`](super::varying) makes it. Two such blends of the same size where
//! they meet end on one section. Where their sizes differ, their sections there are the section of
//! size one scaled about the edge by each size, in the plane square to both edges, so the smaller
//! is inside the larger. A plane face between the two sections closes the step from one to the
//! other: it meets the plane along the segment between the blends' contacts there, and the smaller
//! blend's side face along the segment of the third edge between theirs.
//!
//! A chamfer set back along its faces also takes an edge of any other curve in the plane, beside a
//! face made by moving that curve along the plane's normal: its section is the same in the plane
//! across the edge at each of its points. Its contact on the side face is the edge moved along the
//! normal, and on the plane the edge's offset in the plane, fitted. The chamfer is the ruled surface
//! between them, so it holds both exactly, and at an open end its ruling lies in the end plane.

use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Isometry;
use golf_core::geometry::Loft;
use golf_core::geometry::LoftSection;
use golf_core::geometry::OffsetBases;
use golf_core::geometry::OffsetCurve;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::TurnedOver;
use golf_core::geometry::Umm;
use golf_core::intersect::OffsetFaceError;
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
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Distances;
use super::Kind;
use super::RadiusLaw;
use super::section::Across;
use super::section::Blended;
use super::section::Turned;
use super::section::on_axis;
use super::section::refuse_reaching;
use super::varying;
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
/// The most patches a side face is cut into while proving that moving it by a chamfer's distance
/// does not turn it over.
const OFFSET_PATCHES: usize = 1 << 18;
/// How many points along an edge are tried, from its end, for where a chamfer's contact first
/// reaches its end plane.
const CROSSING_SAMPLES: usize = 64;
/// The most halvings of the step in which a chamfer's contact reaches its end plane.
const CROSSING_HALVINGS: usize = 200;
/// How far past each end a spline edge is carried on, as a multiple of a chamfer's distance along
/// the plane, for its contact on the plane to reach an end plane the edge meets at an obtuse angle.
/// A design value, not rounding.
const CARRIED_ON: f64 = 4.;

/// The section a blend has across its edge, placed along the edge.
#[derive(Clone, Debug)]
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
    /// Along another curve in the plane, beside a face made by moving it along the plane's normal:
    /// at each point of the edge, across it in the plane and the normal are the section's axes.
    Curved(Box<Curved>),
}

/// A chamfer along a curve in a plane: the curve, and where the chamfer meets each face.
#[derive(Clone, Debug)]
struct Curved {
    curve: Arc<SpaceCurve>,
    /// 1 where the strip runs the curve's way, -1 where it runs against it.
    way: f64,
    /// The plane's normal, the section's second axis.
    up: Vector3,
    /// The edge's parameters, the lower first.
    range: (f64, f64),
    /// Where the chamfer meets the plane, then the side face, from the strip's first end to its
    /// second.
    contacts: [Run; 2],
    /// The same contacts as sections of the chamfer's ruled surface.
    sections: [LoftSection; 2],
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
    /// For a blend whose size follows a law, `blended` is the blend of size one, scaled by it.
    varying: Option<Varying>,
}

/// The size of a blend along its strip, and its face.
#[derive(Clone, Debug)]
struct Varying {
    /// The law's pieces, each `(from, to, size)` in length along the strip from its first end.
    pieces: Vec<(f64, f64, golf_surfacing::Radius)>,
    /// The strip's length.
    length: f64,
    /// The largest size along the strip.
    most: f64,
    swept: varying::Swept,
}

impl Varying {
    /// The size at `along`, a length along the strip from its first end.
    fn size(&self, along: f64) -> Result<f64, OpError> {
        self.pieces
            .iter()
            .find(|(from, to, _)| *from <= along && along <= *to)
            .map(|(_, _, size)| size.at(along))
            .ok_or(OpError::Invalid("a varying blend's size past its edge"))
    }
}

struct Corners {
    /// Where the blends at each vertex they share reach its third edge; the farther, for blends of
    /// different sizes there.
    joined: BTreeMap<VertexKey, Point3>,
    /// The vertices where blends of different sizes meet.
    steps: BTreeMap<VertexKey, Step>,
    ends: BTreeMap<VertexKey, End>,
}

/// The plane face between the sections of two varying blends whose sizes differ where they meet.
struct Step {
    /// The plane the chain runs round.
    plane: FaceKey,
    /// The side face of the smaller blend.
    side: FaceKey,
    /// Where the blend that runs into the vertex, then the one that runs on from it, meet the
    /// plane and their side faces there.
    meets: [[Point3; 2]; 2],
    /// Which of `meets` is the larger blend's.
    larger: usize,
    surface: Placed<Surface>,
    same: bool,
    /// Along the plane from the second blend's contact to the first's, the first's section, along
    /// the third edge, and the second's section back.
    runs: Vec<Run>,
}

impl Step {
    /// The segment face `f`'s loop runs after its run that ends at the vertex at `finish`: along
    /// the plane, or the smaller blend's side face, to the other blend's contact.
    fn after(&self, f: FaceKey, finish: Option<Point3>) -> Result<Option<Run>, OpError> {
        let k = match f {
            f if f == self.plane => 0,
            f if f == self.side => 1,
            _ => return Ok(None),
        };
        let finish = finish.ok_or(OpError::Invalid(
            "a step between blends after a contact at one point",
        ))?;
        let [a, b] = self.meets.map(|m| m[k]);
        let to = match (finish - a).length() <= BASE_TOLERANCE * SAME_POINT {
            true => b,
            false => a,
        };
        segment(finish, to).map(Some)
    }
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
    blend_with(operation, edges, kind, None)
}

/// [`blend`], with the law a [`Kind::Law`] follows along each edge, from its start vertex.
pub(super) fn blend_with(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
    law: Option<&RadiusLaw>,
) -> Result<ChangeMap, OpError> {
    let law = match kind {
        Kind::Linear(radii) => Some(RadiusLaw {
            knots: vec![0., 0., 1., 1.],
            radii: radii.to_vec(),
        }),
        Kind::Law { .. } => Some(
            law.ok_or(OpError::Invalid("a fillet along a law without its law"))?
                .clone(),
        ),
        _ => None,
    };
    operation.step(|operation| {
        let part = operation.part()?;
        let strips = edges
            .iter()
            .map(|&e| {
                strip(
                    part,
                    e,
                    plane_of(part, e, edges)?,
                    kind,
                    law.as_ref(),
                    edges,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let Corners {
            joined: corners,
            steps,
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
                            if let Some(step) = steps.get(&v) {
                                runs.extend(step.after(f, finish)?);
                            }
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
            for (&v, step) in &steps {
                let loops = super::coedges(&mut a, std::slice::from_ref(&step.runs))?;
                let loops = a.exact_pcurves(&step.surface, loops)?;
                let made =
                    a.edit
                        .add_placed_face(&step.surface, step.same, loops, BASE_TOLERANCE)?;
                a.edit
                    .add_source(BatchEntity::Face(made), part.source(Entity::Vertex(v))?)?;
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

/// Edge `e` of the chosen edges `chosen` as a strip beside `plane`.
fn strip(
    part: &Part,
    e: EdgeKey,
    plane: FaceKey,
    kind: Kind,
    law: Option<&RadiusLaw>,
    chosen: &[EdgeKey],
) -> Result<Strip, OpError> {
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
    let fitting = beside(part, e, plane, side)?;
    let curved =
        fitting.is_none() && matches!(kind, Kind::Bevel(_)) && moved_along(part, side, up)?;
    // A curved strip's shape needs its section's blend; it is made below.
    let (shape, point, frame) = match fitting {
        Some(Beside::Straight) => {
            let across = up.cross(along);
            (
                Some(Shape::Straight { along, across, up }),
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
                Some(Shape::Round(Turned {
                    centre,
                    axis,
                    radial,
                })),
                Vector2::new(radius, 0.),
                [radial, axis],
            )
        }
        None if curved => (None, Vector2::ZERO, [up.cross(along), up]),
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
    // A varying blend is the blend of size one, scaled along the edge.
    let unit = match kind {
        Kind::Linear(_) | Kind::Law { flat: false } => Kind::Round(1.),
        Kind::Law { flat: true } => Kind::Bevel(Distances {
            first: 1.,
            second: 1.,
            reference: &[],
        }),
        _ => kind.across([plane, side])?,
    };
    let blended = across.blend(unit)?;
    let shape = match shape {
        Some(shape) => shape,
        None => Shape::Curved(Box::new(Curved::new(
            part,
            e,
            [plane, side],
            (ends, way),
            frame,
            blended.meets,
            chosen,
        )?)),
    };
    let mut strip = Strip {
        edge: e,
        faces: [plane, side],
        ends,
        shape,
        across,
        blended,
        middle,
        varying: None,
    };
    strip.varying = law.map(|law| strip.varying_of(part, law)).transpose()?;
    let most = strip.varying.as_ref().map_or(1., |v| v.most);
    // A blend may meet a face at the axis, at one point, but not reach past it.
    if let Shape::Round(_) = strip.shape
        && blended
            .meets
            .iter()
            .map(|&m| point + (m - point) * most)
            .any(|m| m.x <= BASE_TOLERANCE && !on_axis(m))
    {
        return Err(OpError::Unsupported("a blend that reaches its axis"));
    }
    Ok(strip)
}

/// Whether face `side` is made by moving a curve along `up`: an extrusion along it.
fn moved_along(part: &Part, side: FaceKey, up: Vector3) -> Result<bool, OpError> {
    let surface = part.face_record(side)?.surface_local();
    let along = surface.isometry.rotation() * Vector3::Z;
    Ok(matches!(*surface.as_geometry(), Surface::Extrusion(_))
        && along.cross(up).length() <= PARALLEL)
}

impl Curved {
    /// The chamfer along edge `e` between `faces`, the plane and the side, whose section at the
    /// strip's first end has the axes `frame` and meets the faces at `meets`. The strip runs from
    /// `ends[0]` to `ends[1]`, `way` along the edge's curve. At an end no other of the `chosen`
    /// edges shares, each contact ends where it first reaches the plane of the third face there.
    fn new(
        part: &Part,
        e: EdgeKey,
        faces: [FaceKey; 2],
        (ends, way): ([VertexKey; 2], f64),
        frame: [Vector3; 2],
        meets: [Vector2; 2],
        chosen: &[EdgeKey],
    ) -> Result<Self, OpError> {
        let rec = part.edge_record(e)?;
        let curve = rec.owned_curve_local();
        let (free, isometry) = curve.as_free().ok_or(OpError::Unsupported(
            "a chamfer of an edge whose curve is only a curve on a surface",
        ))?;
        let free = free.into_owned();
        let [across, up] = frame;
        refuse_folding(part, faces[1], ends[0], meets[0].x * across)?;
        let range = (rec.range().0.0, rec.range().1.0);
        let params = match way > 0. {
            true => [range.0, range.1],
            false => [range.1, range.0],
        };
        let tolerance = rec.tolerance().max(BASE_TOLERANCE);
        // A spline is carried on past its ends, so that the plane's contact can reach an end
        // plane the edge leaves at an obtuse angle; its parameters are `shift` more there.
        let speed = params
            .iter()
            .map(|&u| curve.tangent(Umm(u)).length())
            .fold(f64::INFINITY, f64::min);
        let (base, shift) = match &free {
            Curve::Nurbs(n)
                if speed > rounding::of(rounding::size_of([curve.point(Umm(range.0))])) =>
            {
                let reach = CARRIED_ON * meets[0].x.abs() / speed;
                let carried = n.spline().extended(reach, reach)?;
                (
                    Curve::Nurbs(golf_core::geometry::NurbsCurve::new(carried)?),
                    reach,
                )
            }
            _ => (free.clone(), 0.),
        };
        // The plane's contact is `meets[0].x` across the edge, which runs along `t × up` against
        // the strip's way; the side's is the edge moved `meets[1].y` along the normal.
        let offset = OffsetCurve::new(base, *isometry.raw(), up, -way * meets[0].x)?;
        let lift = up * meets[1].y;
        let mut spans = [[0.; 2]; 2];
        for (i, &v) in ends.iter().enumerate() {
            let (from, to) = (params[i], params[1 - i]);
            let joined = part
                .vertex_edges(v)?
                .iter()
                .any(|o| *o != e && chosen.contains(o));
            if joined {
                spans[0][i] = from;
                spans[1][i] = from;
                continue;
            }
            let plane = end_plane(part, v, faces)?;
            let beyond = (shift > 0.).then(|| from + (from - to).signum() * shift);
            spans[0][i] = crossing(
                |u| offset.point(Umm(u + shift)),
                plane,
                (from, to, beyond),
                tolerance,
            )?;
            spans[1][i] = crossing(
                |u| Some(curve.point(Umm(u)) + lift),
                plane,
                (from, to, None),
                tolerance,
            )?;
        }
        let [low, high] = [spans[0][0].min(spans[0][1]), spans[0][0].max(spans[0][1])];
        let fit = offset
            .trimmed(low + shift, high + shift)?
            .approximate(BASE_TOLERANCE)?;
        let fitted = Rigid::new(fit.isometry)?;
        let moved =
            Rigid::new(Isometry3::translation(lift.x, lift.y, lift.z))?.compose(isometry)?;
        let on_plane = spans[0].map(|u| u + shift - fit.start.0);
        let contacts = [
            Run {
                curve: Arc::new(SpaceCurve::free(Curve::Nurbs(fit.curve.clone()), fitted)),
                from: on_plane[0],
                to: on_plane[1],
                pcurve: None,
                source: None,
            },
            Run {
                curve: Arc::new(SpaceCurve::free(free.clone(), moved)),
                from: spans[1][0],
                to: spans[1][1],
                pcurve: None,
                source: None,
            },
        ];
        let sections = [
            LoftSection {
                curve: Curve::Nurbs(fit.curve),
                isometry: fitted,
                range: (on_plane[0], on_plane[1]),
            },
            LoftSection {
                curve: free,
                isometry: moved,
                range: (spans[1][0], spans[1][1]),
            },
        ];
        Ok(Self {
            curve,
            way,
            up,
            range,
            contacts,
            sections,
        })
    }

    /// The edge's point at `u`, and the unit direction across it, `up` crossed with the way the
    /// strip runs.
    fn frame_at(&self, u: f64) -> Result<(Point3, Vector3), OpError> {
        let along = self.curve.tangent(Umm(u)) * self.way;
        let across = self
            .up
            .cross(along)
            .try_normalize_over(rounding::of(along.length()))
            .ok_or(OpError::Invalid("an edge with no direction"))?;
        Ok((self.curve.point(Umm(u)), across))
    }

    /// The point of the section `m` across the edge at its point nearest `at`.
    fn place(&self, at: Point3, m: Vector2) -> Result<Point3, OpError> {
        let u = self.curve.project(&at, None)?;
        let (foot, across) = self.frame_at(u.0)?;
        Ok(foot + across * m.x + self.up * m.y)
    }

    /// The ruled surface from the contact on the plane at `v` 0 to the contact on the side.
    fn bevel_surface(&self) -> Result<Placed<Surface>, OpError> {
        let [plane, side] = &self.contacts;
        let height = (side.start() - plane.start()).length();
        let loft = Loft::new(
            self.sections.to_vec(),
            vec![0., height],
            self.range.1 - self.range.0,
            false,
            None,
        )?;
        Ok(Placed::new(
            Surface::Loft(Box::new(loft)),
            Rigid::new(Isometry::<3>::identity())?,
        ))
    }
}

/// Refuses a chamfer whose contact on the plane, `across` from the edge at vertex `at`, is past the
/// side face's radius of curvature: the side face moved that far along its normal is turned over.
fn refuse_folding(
    part: &Part,
    side: FaceKey,
    at: VertexKey,
    across: Vector3,
) -> Result<(), OpError> {
    let too_large = OpError::Invalid("a chamfer too large for a face's curvature");
    let face = part.face(side)?;
    let geometry = face
        .parametric_geometry()?
        .ok_or(OpError::Unsupported("a chamfer beside a face of triangles"))?;
    let out = face.surface_normal_at_local(part.vertex(at)?.point_local())?;
    let along = across.dot(out);
    let distance = match face.record().same_sense() {
        true => along,
        false => -along,
    };
    let options = OffsetOptions {
        max_patches: OFFSET_PATCHES,
        bases: OffsetBases::Every,
    };
    match golf_core::intersect::offset_face(&geometry, distance, &options) {
        Ok(moved) if matches!(moved.turned_over, TurnedOver::Neither) => Ok(()),
        Ok(_) | Err(OffsetFaceError::Reversed) => Err(too_large),
        Err(OffsetFaceError::Unsupported(golf_core::geometry::GeometryError::OffsetRegularity)) => {
            Err(too_large)
        }
        Err(_) => Err(OpError::Unsupported(
            "a chamfer beside a face that cannot be proven to move along its normal",
        )),
    }
}

/// The plane of the one face at vertex `v` other than `faces`, through its origin, and its outward
/// normal there.
fn end_plane(part: &Part, v: VertexKey, faces: [FaceKey; 2]) -> Result<(Point3, Vector3), OpError> {
    let unsupported = OpError::Unsupported("an open chain not ending on a plane");
    let third = part
        .vertex_query(v)?
        .incident_faces()?
        .into_iter()
        .filter(|f| !faces.contains(f))
        .collect::<Vec<_>>();
    let &[face] = third.as_slice() else {
        return Err(unsupported);
    };
    let surface = part.face_record(face)?.surface_local();
    if !matches!(*surface.as_geometry(), Surface::Plane(_)) {
        return Err(unsupported);
    }
    let out = part
        .face(face)?
        .surface_normal_at_local(part.vertex(v)?.point_local())?;
    Ok((surface.isometry * Point3::ZERO, out))
}

/// The parameter nearest `from` at which `point` reaches the plane through `on` whose outward unit
/// normal is `out`: `from` itself where its point is within `tolerance` of the plane, towards `to`
/// where it is outside the plane, and otherwise towards `beyond`, past `from` the other way.
/// Refuses a point inside the plane with no `beyond`.
fn crossing(
    point: impl Fn(f64) -> Option<Point3>,
    (on, out): (Point3, Vector3),
    (from, to, beyond): (f64, f64, Option<f64>),
    tolerance: f64,
) -> Result<f64, OpError> {
    let unplaced =
        OpError::Unsupported("a chamfer whose contact cannot be placed on its end plane");
    let height = |u: f64| point(u).map(|p| (p - on).dot(out)).ok_or(unplaced.clone());
    let first = height(from)?;
    if first.abs() <= tolerance {
        return Ok(from);
    }
    let towards = match first > 0. {
        true => to,
        false => beyond.ok_or(OpError::Unsupported(
            "a chamfer whose contact runs on past its edge's end plane",
        ))?,
    };
    // `outside` keeps the sign `from` has, and `inside` the other.
    let at = |k: usize| from + (towards - from) * k as f64 / CROSSING_SAMPLES as f64;
    let mut outside = from;
    let mut inside = None;
    for k in 1..=CROSSING_SAMPLES {
        let u = at(k);
        if height(u)? * first.signum() <= 0. {
            inside = Some(u);
            break;
        }
        outside = u;
    }
    let mut inside = inside.ok_or(OpError::Invalid(
        "a blend too large for the edges beside it",
    ))?;
    let size = rounding::size_of([on, point(from).ok_or(unplaced.clone())?]);
    let stop = rounding::stop(tolerance, size);
    for _ in 0..CROSSING_HALVINGS {
        let middle = (outside + inside) / 2.;
        let h = height(middle)?;
        // A bracket that halves to one of its ends cannot narrow further.
        if h.abs() <= stop || middle == outside || middle == inside {
            return Ok(middle);
        }
        match h * first.signum() > 0. {
            true => outside = middle,
            false => inside = middle,
        }
    }
    Err(unplaced)
}

impl Strip {
    /// The size along the strip that follows `law` from its edge's start vertex, and the face of
    /// the strip's blend of size one scaled by it.
    fn varying_of(&self, part: &Part, law: &RadiusLaw) -> Result<Varying, OpError> {
        let [start, end] = self.ends.map(|v| part.vertex(v).map(|v| v.point_local()));
        let (start, end) = (start?, end?);
        let (path, length) = match self.shape {
            Shape::Straight { along, across, up } => (
                varying::Path::Line {
                    start,
                    along,
                    across,
                    up,
                },
                (end - start).length(),
            ),
            Shape::Round(t) => {
                let flat = |p: Point3| {
                    let d = p - t.centre;
                    d - t.axis * d.dot(t.axis)
                };
                let side = t.axis.cross(t.radial);
                // The arc turns from `radial` the way its middle lies: half its angle round, which
                // is less than a half turn and far from both.
                let turn = match flat(self.middle).dot(side) >= 0. {
                    true => side,
                    false => -side,
                };
                let to = flat(end);
                let angle =
                    golf_spaces::real::atan2(to.dot(turn), to.dot(t.radial)).rem_euclid(TAU);
                let radius = self.across.point.x;
                (
                    varying::Path::Arc {
                        centre: t.centre,
                        axis: t.axis,
                        radial: t.radial,
                        turn,
                        radius,
                    },
                    radius * angle,
                )
            }
            Shape::Curved(_) => {
                return Err(OpError::Unsupported(
                    "a varying blend along an edge that is not a line or an arc",
                ));
            }
        };
        let pieces = law.pieces(length)?;
        let reversed = part.edge_record(self.edge)?.ends()[0] != self.ends[0];
        // The law runs from the edge's start vertex; the strip from its first end.
        let pieces = match reversed {
            false => pieces,
            true => pieces
                .into_iter()
                .rev()
                .map(|(from, to, size)| {
                    let coefficients = size
                        .coefficients
                        .iter()
                        .enumerate()
                        .map(|(k, c)| if k % 2 == 1 { -c } else { *c })
                        .collect();
                    let size = golf_surfacing::Radius {
                        start: length - size.start,
                        coefficients,
                    };
                    (length - to, length - from, size)
                })
                .collect(),
        };
        let most = pieces
            .iter()
            .map(|(from, to, size)| size.hull(*from, *to).1)
            .fold(0., f64::max);
        let section = varying::Section::new(&self.across, &self.blended)?;
        let swept = varying::sweep(&path, &pieces, &section)?;
        Ok(Varying {
            pieces,
            length,
            most,
            swept,
        })
    }
}

impl Strip {
    /// The point `m` of the section across the edge at its point `at`, in space.
    fn place(&self, at: Point3, m: Vector2) -> Result<Point3, OpError> {
        Ok(match &self.shape {
            &Shape::Straight { across, up, .. } => at + across * m.x + up * m.y,
            Shape::Round(t) => {
                let d = at - t.centre;
                let radial = (d - t.axis * d.dot(t.axis)).normalize();
                t.centre + radial * m.x + t.axis * m.y
            }
            Shape::Curved(c) => c.place(at, m)?,
        })
    }

    /// How far `p` is into face `k` from the edge, where it is alongside the edge, between its
    /// ends, and on the face's line across it.
    fn in_front(&self, part: &Part, p: Point3, k: usize) -> Option<f64> {
        let [a, b] = self
            .ends
            .map(|v| part.vertex(v).map(|v| v.point_local()).ok());
        let (a, b) = (a?, b?);
        let section = match &self.shape {
            &Shape::Straight { along, across, up } => {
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
            Shape::Curved(c) => {
                let u = c.curve.project(&p, None).ok()?.0;
                if !(c.range.0 < u && u < c.range.1) {
                    return None;
                }
                let (foot, across) = c.frame_at(u).ok()?;
                let d = p - foot;
                Vector2::new(d.dot(across), d.dot(c.up))
            }
        };
        let apart = section - self.across.point;
        let into = self.across.into[k];
        (apart.perp_dot(into).abs() <= BASE_TOLERANCE * SAME_POINT).then(|| apart.dot(into))
    }

    /// The direction `d` of the section across the edge at its point `at`, in space.
    fn direction(&self, at: Point3, d: Vector2) -> Result<Vector3, OpError> {
        Ok(self.place(at, d + self.across.point)? - self.place(at, self.across.point)?)
    }

    /// The point `m` of the section, scaled about the edge by the blend's size at `along`, a
    /// length along the strip from its first end; `m` itself for a blend of one size.
    fn scaled(&self, m: Vector2, along: f64) -> Result<Vector2, OpError> {
        match &self.varying {
            Some(v) => Ok(self.across.point + (m - self.across.point) * v.size(along)?),
            None => Ok(m),
        }
    }

    /// The length along a varying strip from its first end to its end `v`; 0 for a blend of one
    /// size, which [`Strip::scaled`] does not read.
    fn along_to(&self, v: VertexKey) -> f64 {
        match (&self.varying, v == self.ends[0]) {
            (Some(varying), false) => varying.length,
            _ => 0.,
        }
    }

    /// Where the blend meets the plane and the side face at its end `v`.
    fn meets_at(&self, part: &Part, v: VertexKey) -> Result<[Point3; 2], OpError> {
        if let Shape::Curved(c) = &self.shape {
            return Ok(c.contacts.each_ref().map(|run| match v == self.ends[0] {
                true => run.start(),
                false => run.end(),
            }));
        }
        let at = part.vertex(v)?.point_local();
        let along = self.along_to(v);
        let [a, b] = self.blended.meets.map(|m| self.scaled(m, along));
        Ok([self.place(at, a?)?, self.place(at, b?)?])
    }

    /// Where the blend meets face `k` (0 the plane, 1 the side), from the edge's first end to its
    /// second; `None` where it meets the face at one point, on the axis.
    fn contact(&self, part: &Part, k: usize) -> Result<Option<Run>, OpError> {
        if let Some(v) = &self.varying {
            return Ok(Some(v.swept.contacts[k].clone()));
        }
        if let Shape::Curved(c) = &self.shape {
            return Ok(Some(c.contacts[k].clone()));
        }
        let [p, q] = self.ends.map(|v| part.vertex(v).map(|v| v.point_local()));
        let m = self.blended.meets[k];
        let (start, end) = (self.place(p?, m)?, self.place(q?, m)?);
        match self.shape {
            Shape::Round(_) if on_axis(m) => Ok(None),
            Shape::Round(_) => {
                let (circle, isometry) =
                    Circle::through(&start, &self.place(self.middle, m)?, &end)?;
                Ok(Some(run(Curve::Circle(circle), isometry)?))
            }
            Shape::Straight { .. } | Shape::Curved(_) => segment(start, end).map(Some),
        }
    }

    /// The blend's section at its end `v`, from the plane to the side face.
    fn end(&self, part: &Part, v: VertexKey, kind: Kind) -> Result<Run, OpError> {
        let at = part.vertex(v)?.point_local();
        let [a, b] = self.meets_at(part, v)?;
        match kind {
            Kind::Round(_) | Kind::Linear(_) | Kind::Law { flat: false } => {
                let middle = self.scaled(self.blended.middle, self.along_to(v))?;
                let (circle, isometry) = Circle::through(&a, &self.place(at, middle)?, &b)?;
                run(Curve::Circle(circle), isometry)
            }
            Kind::Bevel(_) | Kind::Offset(_) | Kind::Law { flat: true } => segment(a, b),
        }
    }
}

/// Refuses a blend that would take in a point of another loop of the plane or a side face: one
/// alongside the edge, on the face, nearer the edge than where the blend meets the face.
fn check_room(part: &Part, strips: &[Strip]) -> Result<(), OpError> {
    let chain_edges = strips.iter().map(|s| s.edge).collect::<Vec<_>>();
    for s in strips {
        for (k, &face) in s.faces.iter().enumerate() {
            let most = s.varying.as_ref().map_or(1., |v| v.most);
            let reach = (s.blended.meets[k] - s.across.point).dot(s.across.into[k]) * most;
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
            let [on_plane, on_side] = s.meets_at(part, v)?;
            found.entry(v).or_default().push((s, on_plane, on_side));
        }
    }
    let near = |p: Point3, q: Point3| (p - q).length() <= BASE_TOLERANCE * SAME_POINT;
    found.into_iter().try_fold(
        Corners {
            joined: BTreeMap::new(),
            steps: BTreeMap::new(),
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
            let apart = !near(*plane_a, *plane_b) || !near(*side_a, *side_b);
            let varying = s.varying.is_some() || t.varying.is_some();
            if apart && !varying {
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
            let on_edge = |side: Point3| {
                golf_spaces::segment_distance(&[here, far], side) <= BASE_TOLERANCE * SAME_POINT
                    && (side - here).dot(far - here) < (far - here).length_squared()
            };
            if !on_edge(*side_a) || !on_edge(*side_b) {
                return Err(OpError::Unsupported(
                    "blends whose sides reach past the straight edge between them",
                ));
            }
            if !apart {
                result.joined.insert(v, *side_a);
                return Ok(result);
            }
            // The blend that runs into the vertex first, as the plane's loop runs them.
            let pair = [(*s, [*plane_a, *side_a]), (*t, [*plane_b, *side_b])];
            let pair = if s.ends[1] == v && t.ends[0] == v {
                pair
            } else if t.ends[1] == v && s.ends[0] == v {
                [pair[1], pair[0]]
            } else {
                return Err(OpError::Invalid(
                    "two blends at a vertex that do not run on from one to the other",
                ));
            };
            let step = step(part, v, pair, kind)?;
            result.joined.insert(v, step.meets[step.larger][1]);
            result.steps.insert(v, step);
            Ok(result)
        },
    )
}

/// The step at `v` between the blend that runs into it and the one that runs on from it, of
/// different sizes, each with where it meets the plane and its side face there. Their contacts on
/// the plane must be on one line from `v`, in the order of those on the third edge.
fn step(
    part: &Part,
    v: VertexKey,
    [(into, at_into), (on, at_on)]: [(&Strip, [Point3; 2]); 2],
    kind: Kind,
) -> Result<Step, OpError> {
    let unlike = OpError::Unsupported("varying blends meeting on sections of different shapes");
    let here = part.vertex(v)?.point_local();
    let reach = |p: Point3| (p - here).length();
    let one_point = BASE_TOLERANCE * SAME_POINT;
    let apart = [0, 1].map(|k| (at_on[k] - at_into[k]).length() > one_point);
    // Whether the blend that runs on is the larger, by its contact on each face.
    let larger = [0, 1].map(|k| reach(at_on[k]) > reach(at_into[k]));
    if larger[0] != larger[1] || !apart[0] || !apart[1] {
        return Err(unlike);
    }
    let larger = usize::from(larger[0]);
    let [small, big] = [[at_into, at_on][1 - larger], [at_into, at_on][larger]];
    let [smaller_strip, larger_strip] = [[into, on][1 - larger], [into, on][larger]];
    // The smaller contact on the plane on the line from the vertex through the larger.
    let ray = (big[0] - here).normalize();
    let off = (small[0] - here) - ray * (small[0] - here).dot(ray);
    if off.length() > one_point || (small[0] - here).dot(ray) <= one_point {
        return Err(unlike);
    }
    let (plane, isometry) = Plane::through(here, big[0], big[1])?;
    let surface = Placed::new(Surface::Plane(plane), Rigid::new(isometry)?);
    // Out of the solid is towards the larger blend, which takes more of it.
    let rec = part.edge_record(larger_strip.edge)?;
    let (from, to) = rec.range();
    let towards = match rec.ends()[0] == v {
        true => rec.curve_local().tangent(from),
        false => -rec.curve_local().tangent(to),
    };
    let runs = vec![
        segment(at_on[0], at_into[0])?,
        into.end(part, v, kind)?,
        segment(at_into[1], at_on[1])?,
        on.end(part, v, kind)?.reversed(),
    ];
    let middle = (small[0] + small[1] + big[0] + big[1]) / 4.;
    let same = orient::same_sense(&surface, middle, towards)?;
    Ok(Step {
        plane: into.faces[0],
        side: smaller_strip.faces[1],
        meets: [at_into, at_on],
        larger,
        surface,
        same,
        runs,
    })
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
    // A curved strip's contacts end on the plane, and its chamfer's end ruling lies in it.
    let normal = surface.isometry.rotation() * Vector3::Z;
    if !matches!(s.shape, Shape::Curved(_)) && normal.cross(tangent.normalize()).length() > PARALLEL
    {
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
        return Ok(Some(Run {
            source: Some(c.edge_key()),
            ..segment(p, q)?
        }));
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
    if let Some(v) = &s.varying {
        let middle = s.place(s.middle, s.scaled(b.middle, v.length / 2.)?)?;
        let surface = v.swept.surface.clone();
        let same = orient::same_sense(&surface, middle, s.direction(s.middle, b.out)?)?;
        return Ok((surface, same, loop_runs));
    }
    let surface = match (&s.shape, kind, b.centre) {
        (Shape::Curved(c), _, _) => c.bevel_surface()?,
        (&Shape::Straight { along, .. }, Kind::Round(r), Some(centre)) => {
            // `u` from the side away from the edge, so that the face is inside one period.
            let axis = s.place(at, centre)?;
            let (cylinder, isometry) = Cylinder::about(axis, along, axis - at, r)?;
            Placed::new(
                Surface::Cylinder(cylinder),
                golf_spaces::Rigid::new(isometry)?,
            )
        }
        (&Shape::Straight { along, .. }, _, _) => {
            let [p, q] = b.meets.map(|m| s.place(at, m));
            let (p, q) = (p?, q?);
            let (plane, isometry) = Plane::about(p, (q - p).cross(along), along)?;
            Placed::new(Surface::Plane(plane), golf_spaces::Rigid::new(isometry)?)
        }
        (Shape::Round(t), Kind::Round(r), Some(centre)) => {
            t.round_surface(centre, r, b.meets, b.middle)?
        }
        (Shape::Round(t), _, _) => t.bevel_surface(b.meets)?,
    };
    let out = s.direction(s.middle, b.out)?;
    let same = orient::same_sense(&surface, s.place(s.middle, b.middle)?, out)?;
    Ok((surface, same, loop_runs))
}
