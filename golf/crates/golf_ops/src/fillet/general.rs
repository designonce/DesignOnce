/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The round or chamfer of an edge between any two faces whose surfaces move along their normals,
//! in place.
//!
//! The ball's centre runs along where the two faces, each moved by the radius into the solid (out
//! of it at a concave edge), meet: [`between::spine`] over the faces carried on past the edge's
//! ends. The round is a cylinder or a surface turned about the spine where its contacts keep their
//! place about a line or circle, and otherwise the pipe about it. A chamfer by offsets moves each
//! face by its own distance and is the plane, cone or cylinder through its contacts, or otherwise
//! the ruled strip between them; it is made as the round is, its arcs straight lines, and its
//! corner of three is the plane through the three feet. Each face takes the curve the ball touches
//! it along in place of the edge. At an end, the round is cut where it crosses the
//! third face, which takes that cut in place of the vertex; a closed edge alone in its loops has
//! no ends. Where two chosen edges meet and the faces beside them run on smoothly, their rounds
//! end on the circle of the one ball touching both, and meet tangentially there.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::Umm;
use golf_core::intersect::Meeting;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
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
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_surfacing::FrameOptions;
use itertools::Itertools;

use super::Distances;
use super::Kind;
use super::NewFace;
use super::between;
use super::between::Bounds;
use super::between::Face;
use super::between::Section;
use super::between::Spine;
use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::orient;

/// How far past the edge's ends the faces beside a round are carried on, as multiples of the
/// radius: first, and once more where its ends were not found. A design value, not rounding.
const REACHES: [f64; 2] = [4., 8.];
/// The share of a pipe's circle at each side of its seam that the face its ends are cut from
/// leaves out. The pipe's seam is opposite the round's arc. A design value, not rounding.
const SEAM_MARGIN: f64 = 0.05;
/// How far a pipe runs past an end cut by a face, as a share of how far the faces are carried
/// on, so that the pipe's parameters stay inside theirs. A design value, not rounding.
const PIPE_MARGIN: f64 = 0.5;
/// The most steps a ball's centre, or where a contact crosses a face, is solved in.
const SOLVE_STEPS: usize = 60;
/// The first secant step along the spine where a contact crosses an end face, as a share of the
/// radius: a step that stays near the end. Not rounding.
const FIRST_STEP: f64 = 1. / 8.;
/// The share of the fit share a pipe's path takes where it is fitted again as a polynomial
/// spline.
const PATH_SHARE: f64 = 1. / 64.;

/// Why a round is refused where chosen edges share a vertex other than as two edges of a chain.
const MEETING: &str = "blends of edges that meet at a vertex, beside faces that are not planes";
/// Why a round is refused where it does not cross the third face at an end.
const UNCUT: &str = "a fillet's end that does not cross its end face";
/// Why a round is refused where it needs more of a face's surface than there is.
const SHORT: &str = "a fillet whose ball runs past a face's surface";
/// Why a round is refused where it ends at a vertex past which a face runs on smoothly.
const SMOOTH_END: &str = "a blend ending at a smooth vertex";
/// Why a round is refused where it ends at a smooth vertex and its cut there, nearly tangent to
/// the face beyond, is not proved within the tolerance.
const SMOOTH_UNBOUNDED: &str =
    "a blend ending at a smooth vertex, whose cut there cannot be bounded within the tolerance";
/// Why a round is refused where a solve does not settle.
const UNSOLVED: OpError = OpError::Unsupported("a fillet whose ball could not be placed");

/// A blend's section, and how far the centre of its ball is from each face.
#[derive(Clone, Copy, Debug)]
struct Profile<'a> {
    section: Section,
    distances: Distances<'a>,
}

impl<'a> Profile<'a> {
    /// The profile of a fillet of one radius or a chamfer by offsets.
    fn of(kind: Kind<'a>) -> Result<Self, OpError> {
        match kind {
            Kind::Round(r) => Ok(Profile {
                section: Section::Circle,
                distances: Distances {
                    first: r,
                    second: r,
                    reference: &[],
                },
            }),
            Kind::Offset(distances) => Ok(Profile {
                section: Section::Flat,
                distances,
            }),
            Kind::Bevel(_) | Kind::Linear(_) | Kind::Law { .. } => Err(OpError::Unsupported(
                "a chamfer set back along its faces, or a varying fillet, of an edge beside a face \
                 that is not a plane",
            )),
        }
    }

    /// How far the ball's centre is from `face` along the face's outward normal: into the solid
    /// at a `convex` edge, out of it otherwise.
    fn signed(&self, face: FaceKey, convex: bool) -> f64 {
        let d = match self.distances.reference.contains(&face) {
            true => self.distances.first,
            false => self.distances.second,
        };
        match convex {
            true => -d,
            false => d,
        }
    }

    /// The larger distance, which the blend's steps and margins are measured in, and a round's
    /// radius.
    fn reach(&self) -> f64 {
        self.distances.first.max(self.distances.second)
    }
}

/// Rounds `edges`, each between any two faces whose surfaces move along their normals, by `kind`,
/// which must be a fillet of one radius or a chamfer by offsets. Edges that share a vertex form
/// chains through vertices past which their faces run on smoothly.
pub(super) fn blend(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
) -> Result<ChangeMap, OpError> {
    let profile = Profile::of(kind)?;
    // A chamfer's refusals that a round words by its ball, worded as the rims' step words them.
    let worded = |e: OpError| match (profile.section, e) {
        (Section::Flat, OpError::Invalid(m)) if m == between::CURVATURE => {
            OpError::Invalid("a chamfer too large for a face's curvature")
        }
        (Section::Flat, OpError::Invalid(m)) if m == between::UNREACHED => {
            OpError::Invalid("a chamfer too large for the faces beside it")
        }
        (_, e) => e,
    };
    operation
        .step(|operation| {
            let part = operation.part()?;
            edges.iter().try_for_each(|&e| {
                profile
                    .distances
                    .across(part.edge(e)?.two_faces()?)
                    .map(|_| ())
            })?;
            let joints = joints(part, edges, profile)?;
            let rounds = edges
                .iter()
                .map(|&e| Round::new(part, e, profile, &joints))
                .collect::<Result<Vec<_>, _>>()?;
            let by_edge = rounds
                .iter()
                .map(|r| (r.edge, r))
                .collect::<HashMap<_, _>>();
            let ends = rounds
                .iter()
                .flat_map(|r| &r.ends)
                .map(|end| ((end.vertex, end.face), end))
                .collect::<BTreeMap<_, _>>();
            let end_vertices = ends
                .keys()
                .map(|(v, _)| *v)
                .filter(|v| !rounds.iter().any(|r| r.kept_vertices.contains(v)))
                .collect::<BTreeSet<_>>();
            // Where each round meets each edge beside it, with the round's tolerance.
            let points = rounds
                .iter()
                .flat_map(|r| r.sides.iter().map(|&(key, p)| (key, (p, r.tolerance))))
                .collect::<HashMap<_, _>>();
            let reach = rounds
                .iter()
                .map(|r| r.tolerance)
                .fold(BASE_TOLERANCE, f64::max);
            let touched = rounds
                .iter()
                .flat_map(|r| r.faces.into_iter().chain(r.ends.iter().map(|end| end.face)))
                .collect::<BTreeSet<_>>();
            let before = part.faces().map(|(f, _)| f).collect::<Vec<_>>();
            // The shell of the sheet each edge is on, which takes the faces of its round and of the
            // corners at its ends.
            let sheet_of = |e: EdgeKey| -> Result<Option<golf_core::part::ShellKey>, OpError> {
                Ok(match crate::solids::edge_owner(part, e)? {
                    golf_core::part::Owner::Sheet(key) => Some(part.sheet(key)?.shell),
                    _ => None,
                })
            };
            let sheets = edges
                .iter()
                .map(|&e| Ok((e, sheet_of(e)?)))
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            let ((), result) = crate::stage(operation, |edit, part| {
                let mut added = Vec::new();
                // Points within the rounds' tolerances of each other are one vertex.
                let mut a = Assembler::new(edit, reach.max(BASE_TOLERANCE));
                a.adopt_part(part, |v| {
                    !end_vertices.contains(&v) && !joints.contains_key(&v)
                })?;
                for &f in &touched {
                    let record = part.face_record(f)?;
                    let loops = record
                        .loops()
                        .iter()
                        .map(|l| {
                            l.iter()
                                .enumerate()
                                .try_fold(Vec::new(), |mut runs, (k, c)| {
                                    let e = c.edge_key();
                                    let edge = part.edge_record(e)?;
                                    let [first, last] = edge.ends();
                                    let [start, end] = match c.reversed {
                                        false => [first, last],
                                        true => [last, first],
                                    };
                                    match by_edge.get(&e) {
                                        Some(round) => {
                                            let tolerance = round.tolerance;
                                            runs.extend(
                                                round
                                                    .contact(f, c.reversed)?
                                                    .into_iter()
                                                    .map(|run| Piece::new(run, tolerance)),
                                            );
                                        }
                                        None => {
                                            // Each moved end is one vertex with the round's point, as far
                                            // from it as the edge's curve is from its faces and the round
                                            // from its; each other end with the edge's own vertex.
                                            let moved = [start, end].map(|v| {
                                                points
                                                    .get(&(e, v))
                                                    .map(|&(p, own)| (p, edge.tolerance() + own))
                                            });
                                            // An edge the round takes whole adds no run.
                                            if let Some(run) = side(edge, c, moved)? {
                                                let anchors =
                                                    [start, end].iter().zip(moved).try_fold(
                                                        Vec::new(),
                                                        |mut all, (&v, moved)| {
                                                            let vertex = part.vertex(v)?;
                                                            all.push(moved.or(Some((
                                                                vertex.point_local(),
                                                                edge.tolerance()
                                                                    + vertex.tolerance()
                                                                    + reach,
                                                            ))));
                                                            Ok::<_, OpError>(all)
                                                        },
                                                    )?;
                                                runs.push(Piece {
                                                    run,
                                                    tolerance: edge.tolerance(),
                                                    anchors: [anchors[0], anchors[1]],
                                                });
                                            }
                                        }
                                    }
                                    // Where this run already ends where the next starts, as a seam
                                    // moved to a round's contact and that contact do, no cut lies
                                    // between them. The next starts on its round's contact, or where a
                                    // round moved its first vertex to.
                                    let next = &l[(k + 1) % l.len()];
                                    let onto = match by_edge.get(&next.edge_key()) {
                                        Some(round) => {
                                            round.contact(f, next.reversed)?.first().map(Run::start)
                                        }
                                        None => {
                                            let ends = part.edge_record(next.edge_key())?.ends();
                                            let first = ends[usize::from(next.reversed)];
                                            points.get(&(next.edge_key(), first)).map(|&(p, _)| p)
                                        }
                                    };
                                    if let Some(cut) = ends.get(&(end, f)) {
                                        let from = runs
                                            .last()
                                            .map(|piece: &Piece| piece.run.end())
                                            .ok_or(OpError::Invalid(
                                                "a round's end on an edge it does not cut",
                                            ))?;
                                        let tolerance = cut.tolerance;
                                        if onto.is_some_and(|p| (p - from).length() <= tolerance) {
                                            return Ok(runs);
                                        }
                                        runs.extend(
                                            chain_from(&cut.cut, from, &cut.stops, tolerance)
                                                .into_iter()
                                                .map(|run| Piece::new(run, tolerance)),
                                        );
                                    }
                                    Ok::<_, OpError>(runs)
                                })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let loops = coedges(&mut a, &loops)?;
                    let loops = a.keep_pcurves(loops, record.loops())?;
                    let loops = a.exact_pcurves(record.surface_local(), loops)?;
                    let reference = a.edit.face(f)?;
                    a.edit.set_face_loops(reference, loops)?;
                    a.edit.add_continuation(
                        BatchEntity::Face(reference),
                        part.source(Entity::Face(f))?,
                    )?;
                }
                for (&v, joint) in &joints {
                    let Some(face) = &joint.sphere else {
                        continue;
                    };
                    let sheet = rounds
                        .iter()
                        .find(|r| {
                            part.edge_record(r.edge)
                                .is_ok_and(|e| e.ends().contains(&v))
                        })
                        .and_then(|r| sheets.get(&r.edge).copied().flatten());
                    // The corner is as far from the arcs as the rounds that end on them are.
                    let tolerance = rounds.iter().try_fold(BASE_TOLERANCE, |most, r| {
                        Ok::<_, OpError>(match part.edge_record(r.edge)?.ends().contains(&v) {
                            true => most.max(r.tolerance),
                            false => most,
                        })
                    })?;
                    let loops = face
                        .loops
                        .iter()
                        .map(|l| {
                            l.iter()
                                .map(|run| Piece::new(run.clone(), tolerance))
                                .collect()
                        })
                        .collect::<Vec<_>>();
                    let loops = coedges(&mut a, &loops)?;
                    let loops = a.exact_pcurves(&face.surface, loops)?;
                    let made =
                        a.edit
                            .add_placed_face(&face.surface, face.same, loops, tolerance)?;
                    a.edit
                        .add_source(BatchEntity::Face(made), part.source(Entity::Vertex(v))?)?;
                    added.push((sheet, made));
                }
                for round in &rounds {
                    for face in &round.made {
                        let loops = face
                            .loops
                            .iter()
                            .map(|l| {
                                l.iter()
                                    .map(|run| Piece::new(run.clone(), round.tolerance))
                                    .collect()
                            })
                            .collect::<Vec<_>>();
                        let loops = coedges(&mut a, &loops)?;
                        let loops = a.exact_pcurves(&face.surface, loops)?;
                        let made = a.edit.add_placed_face(
                            &face.surface,
                            face.same,
                            loops,
                            round.tolerance,
                        )?;
                        a.edit.add_source(
                            BatchEntity::Face(made),
                            part.source(Entity::Edge(round.edge))?,
                        )?;
                        added.push((sheets.get(&round.edge).copied().flatten(), made));
                    }
                }
                let by_shell = added.into_iter().fold(
                    BTreeMap::<_, Vec<_>>::new(),
                    |mut by_shell, (shell, made)| {
                        if let Some(shell) = shell {
                            by_shell.entry(shell).or_default().push(made);
                        }
                        by_shell
                    },
                );
                for (shell, made) in by_shell {
                    let faces = part
                        .shell_record(shell)?
                        .face_keys()
                        .map(|f| a.edit.face(f))
                        .chain(made.into_iter().map(Ok))
                        .collect::<Result<Vec<_>, _>>()?;
                    let reference = a.edit.shell(shell)?;
                    a.edit.set_shell_faces(reference, faces)?;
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
            let kept = before
                .iter()
                .filter_map(|&f| changes.face(f).ok().flatten())
                .collect::<BTreeSet<_>>();
            refuse_cutting(operation.part()?, &kept)?;
            Ok(changes)
        })
        .map_err(worded)
}

/// Refuses a round that crosses a face of the part it does not meet along an edge or at a
/// vertex: each face not in `kept` is a round, and is met with every face whose box meets its
/// box and that shares no vertex with it.
fn refuse_cutting(part: &Part, kept: &BTreeSet<FaceKey>) -> Result<(), OpError> {
    let cutting = OpError::Unsupported("a fillet that cuts another face of the part");
    let vertices = |f: FaceKey| -> Result<BTreeSet<VertexKey>, OpError> {
        part.face_record(f)?
            .loops()
            .iter()
            .flatten()
            .try_fold(BTreeSet::new(), |mut all, c| {
                all.extend(part.edge_record(c.edge_key())?.ends());
                Ok(all)
            })
    };
    for (round, rec) in part.faces().filter(|(f, _)| !kept.contains(f)) {
        let own = vertices(round)?;
        let query = part.face(round)?;
        let Some(geometry) = query.parametric_geometry()? else {
            continue;
        };
        let bounds = geometry.bounds;
        for (other, _) in part.faces().filter(|(f, _)| *f != round) {
            if !vertices(other)?.is_disjoint(&own) {
                continue;
            }
            let other_query = part.face(other)?;
            let Some(other_geometry) = other_query.parametric_geometry()? else {
                continue;
            };
            if let (Some(a), Some(b)) = (bounds, other_geometry.bounds)
                && !a.grown(rec.tolerance()).overlaps(&b)
            {
                continue;
            }
            match golf_core::intersect::face_face(geometry.clone(), other_geometry, rec.tolerance())
            {
                Ok(Meeting::Segments(segments)) if segments.is_empty() => {}
                _ => return Err(cutting),
            }
        }
    }
    Ok(())
}

/// The joints and three-edge corners among `edges`. Every shared vertex must have supported
/// chain or corner adjacency.
fn joints(
    part: &Part,
    edges: &[EdgeKey],
    profile: Profile,
) -> Result<BTreeMap<VertexKey, Joint>, OpError> {
    let mut at = BTreeMap::<VertexKey, Vec<EdgeKey>>::new();
    for &e in edges {
        let [v0, v1] = part.edge_record(e)?.ends();
        if v0 == v1 {
            at.entry(v0).or_default().extend([e, e]);
            continue;
        }
        for v in [v0, v1] {
            at.entry(v).or_default().push(e);
        }
    }
    // A closed edge alone at its vertex is in it twice. Plan every joint before fitting one.
    let planned = at
        .into_iter()
        .filter(|(_, chosen)| match chosen.as_slice() {
            [_] => false,
            [a, b] => a != b,
            _ => true,
        })
        .map(|(vertex, chosen)| {
            let around = part
                .vertex_edges(vertex)?
                .iter()
                .copied()
                .collect::<Vec<_>>();
            let shape = match *chosen.as_slice() {
                [a, b] if a != b && matches!(around.len(), 2 | 3) => {
                    JointPlan::Pair([a, b], around)
                }
                [a, b, c]
                    if a != b
                        && b != c
                        && a != c
                        && around.len() == 3
                        && around.iter().all(|e| chosen.contains(e)) =>
                {
                    JointPlan::Corner([a, b, c])
                }
                _ => return Err(OpError::Unsupported(MEETING)),
            };
            Ok((vertex, shape))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    planned
        .into_iter()
        .map(|(vertex, shape)| {
            let made = match shape {
                JointPlan::Pair(edges, around) => joint(part, vertex, edges, &around, profile),
                JointPlan::Corner(edges) => sphere_corner(part, vertex, edges, profile),
            }?;
            Ok((vertex, made))
        })
        .collect()
}

enum JointPlan {
    Pair([EdgeKey; 2], Vec<EdgeKey>),
    Corner([EdgeKey; 3]),
}

/// Where the rounds of two chained edges meet.
struct Joint {
    /// The centre of the ball that touches both rounds' faces there, in the part's frame.
    centre: Point3,
    /// Where that ball touches each face, in the part's frame.
    feet: Vec<(FaceKey, Point3)>,
    /// The edge between the faces that meet smoothly there, and where the ball touches it, in the
    /// part's frame; none at a vertex of the two edges alone.
    side: Option<(EdgeKey, Point3)>,
    /// The face that closes the corner where three rounds meet: the part of the ball between
    /// where it touches the three faces, or for chamfers the plane through those points, in the
    /// body's frame.
    sphere: Option<NewFace>,
    /// Where two rounds meet at a vertex whose third edge is not rounded.
    mitre: Option<Mitre>,
}

/// The curve two rounds meet along where they meet at a vertex whose third edge is not rounded:
/// from where both touch the face they share, to where both reach the third edge.
struct Mitre {
    /// The crossing curve in the part's frame, over its own parameter span.
    curve: Placed<Curve<Vector3>>,
    /// For each face, the centre of the ball whose foot on it ends the round's contact there, in
    /// the part's frame.
    centres: Vec<(FaceKey, Point3)>,
    /// Where the rounds reach the third edge apart: the round of the edge that runs on past the
    /// crossing, the side face that cuts it, and the cut's ends, from the crossing's end.
    cut: Option<(EdgeKey, FaceKey, [Point3; 2])>,
}

impl Mitre {
    fn centre(&self, face: FaceKey) -> Result<Point3, OpError> {
        self.centres
            .iter()
            .find_map(|&(f, p)| (f == face).then_some(p))
            .ok_or(OpError::Invalid(
                "a mitre of rounds on a face it does not touch",
            ))
    }
}

impl Joint {
    fn foot(&self, face: FaceKey) -> Result<Point3, OpError> {
        self.feet
            .iter()
            .find_map(|&(f, p)| (f == face).then_some(p))
            .ok_or(OpError::Invalid(
                "a joint of rounds on a face it does not touch",
            ))
    }
}

/// Where the rounds of `edges`, which share vertex `v`, meet: at a vertex of the two edges alone,
/// between the same two faces; or at a vertex of three edges, the chosen ones sharing a face and
/// the third between faces that meet smoothly. The ball there touches the shared face and the
/// third edge. Refuses other vertices, as corners, and edges that curve opposite ways.
fn joint(
    part: &Part,
    v: VertexKey,
    edges: [EdgeKey; 2],
    around: &[EdgeKey],
    profile: Profile,
) -> Result<Joint, OpError> {
    let convex = edges
        .iter()
        .map(|&e| {
            part.edge(e)?
                .sharp_at_middle(PARALLEL)?
                .ok_or(OpError::Invalid(between::TANGENT))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    if convex[0] != convex[1] {
        return Err(OpError::Unsupported(
            "blends meeting at a vertex that curve both ways",
        ));
    }
    let convex = convex[0];
    let distance = |f: FaceKey| profile.signed(f, convex);
    let reach = profile.reach();
    let faces = [
        part.edge(edges[0])?.two_faces()?,
        part.edge(edges[1])?.two_faces()?,
    ];
    let tolerance = edges
        .iter()
        .map(|&e| part.edge_record(e).map(|r| r.tolerance()))
        .chain(
            faces
                .iter()
                .flatten()
                .map(|&f| part.face_record(f).map(|r| r.tolerance())),
        )
        .try_fold(BASE_TOLERANCE, |most, t| Ok::<_, OpError>(most.max(t?)))?;
    let to_part = part.edge(edges[0])?.body_placement()?.rigid();
    let here = to_part * part.vertex(v)?.point_local();
    let foot = |face: &Face<'_>, p: Point3| -> Result<(Point3, Vector3), OpError> {
        let surface = &face.geometry.surface;
        let uv = surface.project(&p, None)?;
        Ok((surface.point(uv), face.normal(uv)?))
    };
    match around {
        [_, _] => {
            let same = faces[0].contains(&faces[1][0]) && faces[0].contains(&faces[1][1]);
            if !same {
                return Err(OpError::Unsupported(MEETING));
            }
            let sides = [Face::of(part, faces[0][0])?, Face::of(part, faces[0][1])?];
            let rec = part.edge_record(edges[0])?;
            let (from, to) = rec.range();
            let at = match rec.ends()[0] == v {
                true => from,
                false => to,
            };
            let tangent = (to_part.rotation() * rec.curve_local().tangent(at)).normalize_or_zero();
            let centre = ball_centre(
                [&sides[0], &sides[1]],
                faces[0].map(distance),
                (here, tangent),
                None,
                tolerance,
            )?;
            let feet = (0..2)
                .map(|k| Ok((faces[0][k], foot(&sides[k], centre)?.0)))
                .collect::<Result<Vec<_>, OpError>>()?;
            Ok(Joint {
                centre,
                feet,
                side: None,
                sphere: None,
                mitre: None,
            })
        }
        [_, _, _] => {
            let shared = faces[0]
                .iter()
                .copied()
                .filter(|f| faces[1].contains(f))
                .collect::<Vec<_>>();
            let &[common] = shared.as_slice() else {
                return Err(OpError::Unsupported(MEETING));
            };
            let other = |k: usize| faces[k].iter().copied().find(|&f| f != common);
            let (Some(key1), Some(key2)) = (other(0), other(1)) else {
                return Err(OpError::Unsupported(MEETING));
            };
            let third = around
                .iter()
                .copied()
                .find(|e| !edges.contains(e))
                .ok_or(OpError::Unsupported(MEETING))?;
            let beside = part.edge_faces(third)?;
            if !(beside.contains(&key1) && beside.contains(&key2)) {
                return Err(OpError::Unsupported(MEETING));
            }
            if !part.edge(third)?.smooth_at_middle(PARALLEL)? {
                let faces = [
                    Face::of(part, common)?,
                    Face::of(part, key1)?,
                    Face::of(part, key2)?,
                ];
                return mitre_joint(
                    part,
                    v,
                    (edges, third),
                    [common, key1, key2],
                    &faces,
                    (profile, convex, tolerance, here),
                );
            }
            let [a, b1, b2] = [
                Face::of(part, common)?,
                Face::of(part, key1)?,
                Face::of(part, key2)?,
            ];
            // The side faces meet smoothly at the vertex too, not only half way along the edge.
            let [(_, n1), (_, n2)] = [foot(&b1, here)?, foot(&b2, here)?];
            if n1.cross(n2).length() > PARALLEL || n1.dot(n2) < 0. {
                return Err(OpError::Unsupported(MEETING));
            }
            let (centre, on_third) = ball_on_edge(
                part,
                third,
                v,
                [&a, &b1],
                [distance(common), distance(key1)],
                reach,
                tolerance,
            )?;
            // The second side face meets the first smoothly, so the ball touches it there too, at
            // the first's distance: the edges' distances agree on the side faces, as neither is
            // the reference where both edges bound it.
            let (on_b2, normal) = foot(&b2, centre)?;
            let size = rounding::size_of([centre]) + reach;
            if ((centre - on_b2).dot(normal) - distance(key1)).abs()
                > tolerance + rounding::of(size)
            {
                return Err(OpError::Unsupported(
                    "blends meeting at a vertex where their faces are not tangent",
                ));
            }
            let on_a = foot(&a, centre)?.0;
            Ok(Joint {
                centre,
                feet: vec![(common, on_a), (key1, on_third), (key2, on_third)],
                side: Some((third, on_third)),
                sphere: None,
                mitre: None,
            })
        }
        _ => Err(OpError::Unsupported(MEETING)),
    }
}

/// Why a corner of three rounds is refused where the ball touches its faces on one great circle.
const FLAT_CORNER: &str = "a corner whose ball touches its three faces on one great circle";

/// Where the rounds of `edges`, the three edges at vertex `v`, meet: the ball touching the vertex's
/// three faces, each moved by its distance into the solid, or out of it where the edges are
/// concave, solved by Newton steps from where the planes tangent to them at the vertex meet. Each
/// round ends on its circle between its faces, a great circle of the ball, and the part of the
/// ball between the three closes the corner; each chamfer ends on the line between its feet, and
/// the plane through the three feet closes the corner. Refuses a vertex of other edges or faces,
/// edges that curve opposite ways, and a ball that touches the faces on one great circle.
fn sphere_corner(
    part: &Part,
    v: VertexKey,
    edges: [EdgeKey; 3],
    profile: Profile,
) -> Result<Joint, OpError> {
    let keys = part
        .vertex_query(v)
        .and_then(|vertex| vertex.incident_faces())?;
    let &[ka, kb, kc] = keys.as_slice() else {
        return Err(OpError::Unsupported(MEETING));
    };
    let convex = edges
        .iter()
        .map(|&e| {
            part.edge(e)?
                .sharp_at_middle(PARALLEL)?
                .ok_or(OpError::Invalid(between::TANGENT))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    if convex.iter().any(|&c| c != convex[0]) {
        return Err(OpError::Unsupported(
            "blends meeting at a vertex that curve both ways",
        ));
    }
    let distances = [ka, kb, kc].map(|f| profile.signed(f, convex[0]));
    let radius = profile.reach();
    let tolerance = edges
        .iter()
        .map(|&e| part.edge_record(e).map(|r| r.tolerance()))
        .chain(
            keys.iter()
                .map(|&f| part.face_record(f).map(|r| r.tolerance())),
        )
        .try_fold(BASE_TOLERANCE, |most, t| Ok::<_, OpError>(most.max(t?)))?;
    let to_part = part.edge(edges[0])?.body_placement()?.rigid();
    let to_body = to_part.inverse()?;
    let here = to_part * part.vertex(v)?.point_local();
    let faces = [
        Face::of(part, ka)?,
        Face::of(part, kb)?,
        Face::of(part, kc)?,
    ];
    let foot = |face: &Face<'_>, p: Point3| -> Result<(Point3, Vector3), OpError> {
        let surface = &face.geometry.surface;
        let uv = surface.project(&p, None)?;
        Ok((surface.point(uv), face.normal(uv)?))
    };
    let start = into_corner(part, v, here, radius)?;
    let centre = three_ball(
        [&faces[0], &faces[1], &faces[2]],
        distances,
        start,
        tolerance,
    )?;
    let feet = faces
        .iter()
        .map(|f| foot(f, centre).map(|(p, _)| p))
        .collect::<Result<Vec<_>, _>>()?;
    // A round's feet are at its radius from the centre; a chamfer's at its distances.
    let directions = feet
        .iter()
        .map(|p| match profile.section {
            Section::Circle => (*p - centre) / radius,
            Section::Flat => (*p - centre).normalize_or_zero(),
        })
        .collect::<Vec<_>>();
    let volume = directions[0].dot(directions[1].cross(directions[2]));
    if volume.abs() <= PARALLEL {
        return Err(OpError::Unsupported(FLAT_CORNER));
    }
    let bisector = (directions[0] + directions[1] + directions[2])
        .try_normalize_over(rounding::of(1.))
        .ok_or(OpError::Unsupported(FLAT_CORNER))?;
    let body = |p: Point3| to_body * p;
    if profile.section == Section::Flat {
        let corner = flat_corner(&feet, centre, convex[0], to_body)?;
        return Ok(Joint {
            centre,
            feet: keys.iter().copied().zip(feet).collect(),
            side: None,
            sphere: Some(corner),
            mitre: None,
        });
    }
    // The ball's poles square to its part's middle, the one most clear of the feet, and its seam
    // opposite that middle.
    let axis = directions
        .iter()
        .filter_map(|d| bisector.cross(*d).try_normalize_over(rounding::of(1.)))
        .min_by(|a, b| {
            let most = |x: &Vector3| {
                directions
                    .iter()
                    .map(|d| d.dot(*x).abs())
                    .fold(0., f64::max)
            };
            most(a).total_cmp(&most(b))
        })
        .ok_or(OpError::Unsupported(FLAT_CORNER))?;
    let (sphere, placement) = golf_core::geometry::Sphere::about(
        body(centre),
        to_body.rotation() * axis,
        -(to_body.rotation() * bisector),
        radius,
    )?;
    let surface = Arc::new(Placed::new(Surface::Sphere(sphere), Rigid::new(placement)?));
    let out = match convex[0] {
        true => bisector,
        false => -bisector,
    };
    let middle = body(centre + bisector * radius);
    let same = orient::same_sense(&surface, middle, to_body.rotation() * out)?;
    // Each round's arc between its two faces, as the round makes it, then the loop the way that
    // has the ball's part on its left about its outward normal.
    let arc = |i: usize, j: usize| -> Result<Run, OpError> {
        let near = centre
            + ((feet[i] - centre).normalize_or_zero() + (feet[j] - centre).normalize_or_zero())
                .try_normalize_over(rounding::of(1.))
                .ok_or(OpError::Unsupported(FLAT_CORNER))?
                * radius;
        let (circle, isometry) = Circle::through(&body(feet[i]), &body(near), &body(feet[j]))?;
        let span = circle.span();
        Ok(Run {
            curve: Arc::new(SpaceCurve::free(
                Curve::Circle(circle),
                Rigid::new(isometry)?,
            )),
            from: 0.,
            to: span,
            pcurve: None,
            source: None,
        })
    };
    let around = vec![arc(0, 1)?, arc(1, 2)?, arc(2, 0)?];
    let anticlockwise = out.dot((feet[1] - feet[0]).cross(feet[2] - feet[0])) > 0.;
    let loops = match anticlockwise {
        true => vec![around],
        false => vec![around.iter().rev().map(Run::reversed).collect()],
    };
    Ok(Joint {
        centre,
        feet: keys.iter().copied().zip(feet).collect(),
        side: None,
        sphere: Some(NewFace {
            surface,
            same,
            loops,
        }),
        mitre: None,
    })
}

/// The plane through the three `feet`, in the part's frame, that closes a corner of three
/// chamfers, as a face in the body's frame bounded by the lines between them, the way round that
/// has it on the left about its outward normal: away from `centre` where `convex`.
fn flat_corner(
    feet: &[Point3],
    centre: Point3,
    convex: bool,
    to_body: Rigid<Isometry3>,
) -> Result<NewFace, OpError> {
    let &[a, b, c] = feet else {
        return Err(OpError::Invalid(
            "a corner of chamfers that is not of three faces",
        ));
    };
    let size = rounding::size_of([a, b, c, centre]);
    let normal = (b - a)
        .cross(c - a)
        .try_normalize_over(rounding::of(size * size))
        .ok_or(OpError::Unsupported(FLAT_CORNER))?;
    let middle = (a + b + c) / 3.;
    let away = match (middle - centre).dot(normal) >= 0. {
        true => normal,
        false => -normal,
    };
    let out = match convex {
        true => away,
        false => -away,
    };
    let body = |p: Point3| to_body * p;
    let (plane, isometry) =
        golf_core::geometry::Plane::about(body(a), to_body.rotation() * out, body(b) - body(a))?;
    let surface = Arc::new(Placed::new(Surface::Plane(plane), Rigid::new(isometry)?));
    let same = orient::same_sense(&surface, body(middle), to_body.rotation() * out)?;
    let around = vec![
        crate::planar::segment(body(a), body(b))?,
        crate::planar::segment(body(b), body(c))?,
        crate::planar::segment(body(c), body(a))?,
    ];
    let loops = match out.dot(normal) > 0. {
        true => vec![around],
        false => vec![around.iter().rev().map(Run::reversed).collect()],
    };
    Ok(NewFace {
        surface,
        same,
        loops,
    })
}

/// The most points the first fits of a curve where two rounds meet are made through, one with
/// each parameter. A design value, not rounding.
const FEW_SAMPLES: usize = 1 << 10;
/// The most points the fits tried after those are made through. A design value, not rounding.
const MOST_SAMPLES: usize = 1 << 16;

struct PlaneMitre {
    ends: [Point3; 2],
    travel: Vector3,
    normal: Vector3,
    radial: Vector3,
    across: Vector3,
    radius: f64,
}

impl PlaneMitre {
    fn curve_or_fit(
        &self,
        centre: Point3,
        axes: [Vector3; 2],
        need: f64,
        fit: impl FnOnce() -> Result<Placed<Curve<Vector3>>, OpError>,
    ) -> Result<Placed<Curve<Vector3>>, OpError> {
        if let Some(curve) = self.curve(centre)? {
            let bounded = axes.into_iter().try_fold(true, |bounded, axis| {
                let placement = Rigid::new(Isometry3::from_parts(
                    centre,
                    golf_spaces::Rotation3::from_rotation_arc(Vector3::Z, axis),
                ))?;
                let bound = SurfaceBound::Implicit {
                    surface: golf_surfacing::Implicit::Cylinder {
                        radius: self.radius,
                    },
                    to_surface: placement.inverse()?,
                };
                Ok::<_, OpError>(
                    bounded
                        && bound
                            .ellipse_error(&curve)?
                            .is_some_and(|error| error <= need),
                )
            })?;
            if bounded {
                return Ok(curve);
            }
        }
        fit()
    }

    fn curve(&self, centre: Point3) -> Result<Option<Placed<Curve<Vector3>>>, OpError> {
        let sine = -self.travel.dot(self.normal) / (self.radius * self.across.dot(self.normal));
        if !(sine > 0. && sine <= 1. + rounding::of(1.)) {
            return Ok(None);
        }
        let sine = sine.min(1.);
        let across = self.travel / sine + self.across * self.radius;
        let radii = (self.radius, across.length());
        let angle = golf_spaces::real::atan2(
            self.ends[1].dot(across) / across.length_squared(),
            self.ends[1].dot(self.radial) / self.radius,
        );
        let arc = angle * (radii.0 + radii.1) / 2.;
        if !(radii.1 > 0. && radii.1.is_finite() && arc > 0. && arc.is_finite()) {
            return Ok(None);
        }
        let (ellipse, placed) = golf_core::geometry::Ellipse::from_centre(
            &centre,
            &self.radial,
            &across,
            radii,
            0.,
            arc,
        )?;
        Ok(Some(Placed::new(
            Curve::Ellipse(ellipse),
            Rigid::new(placed)?,
        )))
    }

    fn point(&self, t: f64) -> Option<Point3> {
        if t <= 0. {
            return Some(self.ends[0]);
        }
        if t >= 1. {
            return Some(self.ends[1]);
        }
        // Equal-radius cylinders whose axes lie in one plane meet in its angle-bisector
        // planes. On an arc no longer than a quarter turn, its sine selects one point.
        let ball = self.travel * t;
        let sine = -ball.dot(self.normal) / (self.radius * self.across.dot(self.normal));
        (0. ..=1.).contains(&sine).then(|| {
            let cosine = ((1. - sine) * (1. + sine)).sqrt();
            ball + (self.radial * cosine + self.across * sine) * self.radius
        })
    }
}

/// The crossing of two blends at `v`, from their common contact to the unrounded third edge
/// or an intervening side face. `keys` and `faces` put the shared face first.
fn mitre_joint(
    part: &Part,
    v: VertexKey,
    (edges, third): ([EdgeKey; 2], EdgeKey),
    keys: [FaceKey; 3],
    faces: &[Face<'_>; 3],
    (profile, convex, tolerance, here): (Profile, bool, f64, Point3),
) -> Result<Joint, OpError> {
    let [a, b, c] = [&faces[0], &faces[1], &faces[2]];
    let radius = profile.reach();
    let distances = keys.map(|f| profile.signed(f, convex));
    // The distances of the blend on the shared face and the side face `k`.
    let pair = |k: usize| [distances[0], distances[k]];
    let foot = |face: &Face<'_>, p: Point3| -> Result<(Point3, Vector3), OpError> {
        let surface = &face.geometry.surface;
        let uv = surface.project(&p, None)?;
        Ok((surface.point(uv), face.normal(uv)?))
    };
    let centre = three_ball(
        [a, b, c],
        distances,
        into_corner(part, v, here, radius)?,
        tolerance,
    )?;
    let touch = foot(a, centre)?.0;
    let (on_b, end_b) = ball_on_edge(part, third, v, [a, b], pair(1), radius, tolerance)?;
    let (on_c, end_c) = ball_on_edge(part, third, v, [a, c], pair(2), radius, tolerance)?;
    // The curve's points are solved to rounding, for a fit far within the tolerance.
    let size = rounding::size_of([centre]) + radius;
    let exact = rounding::of(size);
    let planar = faces
        .iter()
        .all(|face| matches!(face.geometry.surface.geometry.as_ref(), Surface::Plane(_)));
    // The centre of the ball of the blend on `a` and side face `k` in the plane through `x`
    // across it, solved from `from`.
    let ball_through = |k: usize, x: Point3, from: Point3| -> Result<Point3, OpError> {
        let side = &faces[k];
        let mut ball = from;
        for _ in 0..SOLVE_STEPS {
            let along = a
                .normal_at(ball)?
                .cross(side.normal_at(ball)?)
                .try_normalize_over(rounding::of(1.))
                .ok_or(OpError::Invalid(between::TANGENT))?;
            if planar {
                return Ok(centre + along * (x - centre).dot(along));
            }
            let next = ball_centre([a, side], pair(k), (x, along), Some(ball), exact)?;
            let moved = (next - ball).length();
            ball = next;
            if moved <= rounding::stop(exact, size) {
                return Ok(ball);
            }
        }
        Err(UNSOLVED)
    };
    // How far `x` is outside the blend on `a` and side face `k`, toward the edge it blends, where
    // it is between the directions to where the blend's ball through it touches the two faces, as
    // the part the blend takes off is: its distance from the ball less the radius for a round,
    // and from the line between the feet for a chamfer; `-radius` elsewhere, which the blend
    // keeps; with that ball, solved from `from`.
    let outside = |k: usize, x: Point3, from: Point3| -> Result<(f64, Point3), OpError> {
        let ball = ball_through(k, x, from)?;
        let [fa, fs] = [foot(a, ball)?.0, foot(&faces[k], ball)?.0];
        let wa = (fa - ball).normalize_or_zero();
        let ws = (fs - ball).normalize_or_zero();
        let d = x - ball;
        let (aa, as_, ss) = (wa.dot(wa), wa.dot(ws), ws.dot(ws));
        let det = aa * ss - as_ * as_;
        let along_a = (ss * d.dot(wa) - as_ * d.dot(ws)) / det;
        let along_s = (aa * d.dot(ws) - as_ * d.dot(wa)) / det;
        if !(along_a >= 0. && along_s >= 0.) {
            return Ok((-radius, ball));
        }
        match profile.section {
            Section::Circle => Ok((d.length() - radius, ball)),
            Section::Flat => {
                let chord = fs - fa;
                let to_line = fa - ball;
                let away = (to_line - chord * (to_line.dot(chord) / chord.length_squared()))
                    .try_normalize_over(exact)
                    .ok_or(OpError::Invalid(between::TANGENT))?;
                Ok(((x - fa).dot(away), ball))
            }
        }
    };
    // The ball of the blend on `a` and side face `k` from `centre` toward `to`, at `t` of the way,
    // in the plane through that point square to the way.
    let ball_along = |k: usize, to: Point3, t: f64| -> Result<Point3, OpError> {
        if planar {
            return Ok(centre + (to - centre) * t);
        }
        let way = (to - centre).try_normalize_over(exact).ok_or(UNSOLVED)?;
        let at = centre + (to - centre) * t;
        ball_centre([a, &faces[k]], pair(k), (at, way), Some(at), exact)
    };
    // The point by bisection on `[0, 1]` where `outside` of what `point` gives turns positive,
    // from at most zero at 0 to positive at 1.
    let turning = |point: &dyn Fn(f64) -> Result<Point3, OpError>,
                   off: &dyn Fn(Point3) -> Result<f64, OpError>|
     -> Result<(f64, Point3), OpError> {
        let (mut low, mut high) = (0_f64, 1_f64);
        for _ in 0..2 * SOLVE_STEPS {
            let middle = (low + high) / 2.;
            if !(low < middle && middle < high) {
                break;
            }
            match off(point(middle)?)? > 0. {
                true => high = middle,
                false => low = middle,
            }
        }
        let t = (low + high) / 2.;
        Ok((t, point(t)?))
    };
    let [shared, side_b, side_c] = keys;
    // Where the curve ends, the first round's ball there, the ball whose foot ends each side
    // face's contact, where the third edge is cut back to, and the cut of a round running on.
    // The curve is solved on the circles of the round it ends inside, `first`, from `centre` to
    // that round's ball through its end, for the other round, `second`, crosses each of them
    // between its contacts.
    let (end, end_centre, centres, edge_end, cut) = if (end_b - end_c).length() <= tolerance {
        (end_b, on_b, [on_b, on_c], end_b, None)
    } else if outside(1, end_c, centre)?.0 > 0. {
        // The second round reaches the edge inside the first: its contact on its side face
        // meets the first round, which runs on to the edge, cut by that side face.
        let contact = |t: f64| Ok(foot(c, ball_along(2, on_c, t)?)?.0);
        let (t, end) = turning(&contact, &|x| Ok(outside(1, x, centre)?.0))?;
        let ball = ball_along(2, on_c, t)?;
        let through = ball_through(1, end, centre)?;
        (
            end,
            through,
            [on_b, ball],
            end_b,
            Some((edges[0], side_c, [end, end_b])),
        )
    } else if outside(2, end_b, centre)?.0 > 0. {
        let contact = |t: f64| Ok(foot(b, ball_along(1, on_b, t)?)?.0);
        let (t, end) = turning(&contact, &|x| Ok(outside(2, x, centre)?.0))?;
        let ball = ball_along(1, on_b, t)?;
        let through = ball_through(2, end, centre)?;
        (
            end,
            through,
            [ball, on_c],
            end_c,
            Some((edges[1], side_b, [end, end_c])),
        )
    } else {
        return Err(UNSOLVED);
    };
    let (first, second) = match &cut {
        Some((_, face, _)) if *face == side_b => (2, 1),
        _ => (1, 2),
    };
    let way = (end_centre - centre)
        .try_normalize_over(rounding::of(size))
        .ok_or(UNSOLVED)?;
    let plane = if matches!(profile.section, Section::Circle) && planar {
        a.normal_at(centre)?
            .cross(end - centre)
            .try_normalize_over(rounding::of(size))
    } else {
        None
    };
    let plane_section = if let Some(normal) = plane {
        let wa = -a.normal_at(centre)? * pair(first)[0].signum();
        let wb = -faces[first].normal_at(centre)? * pair(first)[1].signum();
        match (wb - wa * wa.dot(wb)).try_normalize_over(rounding::of(1.)) {
            Some(across) if wa.dot(wb) >= -rounding::of(1.) => Some(PlaneMitre {
                ends: [touch - centre, end - centre],
                travel: end_centre - centre,
                normal,
                radial: wa,
                across,
                radius,
            }),
            _ => None,
        }
    } else {
        None
    };
    let point_at = |t: f64| -> Result<Point3, OpError> {
        if t <= 0. {
            return Ok(touch);
        }
        if t >= 1. {
            return Ok(end);
        }
        // The intersection can turn back along a tube before it meets
        // the side face. Slice both tubes normal to the chord instead
        // of advancing along the first one.
        if matches!(profile.section, Section::Circle)
            && matches!(a.geometry.surface.as_geometry(), Surface::Cylinder(_))
        {
            let chord = end - touch;
            let dir = chord.try_normalize_over(exact).ok_or(UNSOLVED)?;
            // At the common contact both tubes have the same normal.
            // Start along the bisector in their common tangent plane.
            let radial = a.normal_at(centre)?;
            let along = |f: &Face<'_>| -> Result<Vector3, OpError> {
                let n = f.normal_at(centre)?;
                (n - radial * n.dot(radial))
                    .try_normalize_over(rounding::of(1.))
                    .ok_or(UNSOLVED)
            };
            let bisector = along(b)? + along(c)?;
            let advance = bisector.dot(dir);
            if advance.abs() <= rounding::of(2.) {
                return Err(UNSOLVED);
            }
            let tangent = bisector * (chord.length() / advance);
            let mut x = touch + (tangent * (1. - t) + chord * t) * t;
            let mut balls = [centre; 2];
            let need = tolerance * between::FIT_SHARE * PATH_SHARE;
            let surface = &a.geometry.surface;
            let axis = surface.isometry.rotation() * Vector3::Z;
            let off = |p: Point3| {
                let delta = p - surface.isometry.translation();
                delta - axis * axis.dot(delta)
            };
            let major = off(centre).length();
            for _ in 0..SOLVE_STEPS {
                balls = [ball_through(1, x, balls[0])?, ball_through(2, x, balls[1])?];
                // Each tube's residual is (|x - ball|² - r²) / 2 and
                // its gradient is x - ball. Evaluate the common radial
                // part once: near contact, subtracting two independently
                // rounded distances loses the difference between them.
                let rho = off(x);
                let distance = rho.length();
                let unit = rho.try_normalize_over(exact).ok_or(UNSOLVED)?;
                let h = (distance - major).abs();
                let common = (h - radius) * (h + radius);
                let residual = |ball: Point3| -> Result<f64, OpError> {
                    let diff = unit - off(ball).try_normalize_over(exact).ok_or(UNSOLVED)?;
                    Ok((common
                        + distance * major * diff.length_squared()
                        + (x - ball).dot(axis).powi(2))
                        / 2.)
                };
                let [u, v] = balls.map(|p| x - p);
                let det = u.dot(v.cross(dir));
                if det.abs() <= rounding::of_cross(size, u.length(), v.length()) {
                    return Err(UNSOLVED);
                }
                let step =
                    (v.cross(dir) * residual(balls[0])? + dir.cross(u) * residual(balls[1])?) / det;
                x -= step;
                if step.length() <= rounding::stop(need, size) {
                    return Ok(x);
                }
            }
            return Err(UNSOLVED);
        }
        let at = centre + (end_centre - centre) * t;
        let ball = match planar {
            true => at,
            false => ball_centre([a, &faces[first]], pair(first), (at, way), Some(at), exact)?,
        };
        let [fa, fb] = [foot(a, ball)?.0, foot(&faces[first], ball)?.0];
        let wa = (fa - ball).normalize_or_zero();
        let wb = (fb - ball).normalize_or_zero();
        let across = (wb - wa * wa.dot(wb))
            .try_normalize_over(rounding::of(1.))
            .ok_or(OpError::Invalid(between::TANGENT))?;
        // The section from the shared face's foot to the side face's: the arc over its angle, or
        // the line over its share; with its length per unit of that parameter.
        let (top, per) = match profile.section {
            Section::Circle => (golf_spaces::real::atan2(wb.dot(across), wb.dot(wa)), radius),
            Section::Flat => (1., (fb - fa).length()),
        };
        let x = |s: f64| match profile.section {
            Section::Circle => {
                let (sin, cos) = golf_spaces::real::sin_cos(s);
                ball + (wa * cos + across * sin) * radius
            }
            Section::Flat => fa + (fb - fa) * s,
        };
        // Outside the second blend where the section leaves the shared face, inside where it
        // reaches the side face; where it reaches that face on the second blend, as the curve
        // nears its end there, that point, whose distance the blends' proofs bound.
        let (mut low, mut high) = (0., top);
        let (mut g_low, mut last) = outside(second, x(low), ball)?;
        if g_low <= 0. {
            return Ok(x(low));
        }
        let (mut g_high, _) = outside(second, x(high), last)?;
        if g_high >= 0. {
            return match g_high <= tolerance {
                true => Ok(x(high)),
                false => Err(UNSOLVED),
            };
        }
        // False position, the side kept twice halved (the Illinois rule), each second ball
        // solved from the last, until the bracket is within rounding along the circle or has no
        // point between its ends; a miss where neither holds after the steps.
        let mut kept = 0_i8;
        let mut settled = false;
        for _ in 0..2 * SOLVE_STEPS {
            if (high - low) * per <= exact {
                settled = true;
                break;
            }
            let mut middle = (low * g_high - high * g_low) / (g_high - g_low);
            if !(low < middle && middle < high) {
                middle = (low + high) / 2.;
            }
            if !(low < middle && middle < high) {
                settled = true;
                break;
            }
            let (g, ball) = outside(second, x(middle), last)?;
            last = ball;
            match g > 0. {
                true => {
                    (low, g_low) = (middle, g);
                    if kept == 1 {
                        g_high /= 2.;
                    }
                    kept = 1;
                }
                false => {
                    (high, g_high) = (middle, g);
                    if kept == -1 {
                        g_low /= 2.;
                    }
                    kept = -1;
                }
            }
        }
        match settled {
            true => Ok(x((low + high) / 2.)),
            false => Err(UNSOLVED),
        }
    };
    // Where the circle through the curve's end runs along the second round there, the circles'
    // points on it move as the square root of the way to the end, and are taken at the sine of a
    // quarter turn over the curve's `u`; where it crosses the second round, at the `u` itself.
    // Each is fitted with at most [`FEW_SAMPLES`] points, the plain `u` first, then with at most
    // [`MOST_SAMPLES`].
    let points = std::cell::RefCell::new(HashMap::<u64, Point3>::new());
    let fitted = |squared: bool,
                  most: usize|
     -> Result<Option<golf_core::geometry::Approximation<Vector3>>, OpError> {
        let failed = std::cell::RefCell::new(None);
        let count = std::cell::Cell::new(0_usize);
        let fit = NurbsCurve::approximate(
            |u| {
                count.set(count.get() + 1);
                if count.get() > most {
                    return Point3::splat(f64::NAN);
                }
                // At the end of `u` the sine is 1 exactly, not within rounding of it.
                let t = match (u.0 >= 1., squared) {
                    (true, _) => 1.,
                    (false, true) => {
                        golf_spaces::real::sin_cos(u.0 * core::f64::consts::FRAC_PI_2).0
                    }
                    (false, false) => u.0,
                };
                if let Some(point) = points.borrow().get(&t.to_bits()).copied() {
                    return point;
                }
                let point = match plane_section.as_ref().and_then(|plane| plane.point(t)) {
                    Some(point) => Ok(point),
                    None => point_at(t).map(|point| point - centre),
                };
                match point {
                    Ok(point) => {
                        points.borrow_mut().insert(t.to_bits(), point);
                        point
                    }
                    Err(error) => {
                        failed.borrow_mut().get_or_insert(error);
                        Point3::splat(f64::NAN)
                    }
                }
            },
            (Umm(0.), Umm(1.)),
            tolerance * between::FIT_SHARE * PATH_SHARE,
        );
        if let Some(error) = failed.into_inner() {
            return Err(error);
        }
        Ok(fit.ok())
    };
    let fit_curve = || {
        let tries = [
            (false, FEW_SAMPLES),
            (true, FEW_SAMPLES),
            (false, MOST_SAMPLES),
            (true, MOST_SAMPLES),
        ];
        let fit = tries
            .into_iter()
            .try_fold(None, |found, (squared, most)| match found {
                Some(fit) => Ok(Some(fit)),
                None => fitted(squared, most),
            })?
            .ok_or(UNSOLVED)?;
        let placement =
            Rigid::new(Isometry3::from_translation(centre))?.compose(Rigid::new(fit.isometry)?)?;
        Ok(Placed::new(Curve::Nurbs(fit.curve), placement))
    };
    let curve = match plane_section.as_ref() {
        Some(plane) => {
            let axes = [b, c].map(|side| {
                a.normal_at(centre)?
                    .cross(side.normal_at(centre)?)
                    .try_normalize_over(rounding::of(1.))
                    .ok_or(OpError::Invalid(between::TANGENT))
            });
            plane.curve_or_fit(
                centre,
                [axes[0].clone()?, axes[1].clone()?],
                tolerance * between::FIT_SHARE,
                fit_curve,
            )?
        }
        None => fit_curve()?,
    };
    let feet_b = match &cut {
        Some((_, face, _)) if *face == side_b => end,
        _ => end_b,
    };
    let feet_c = match &cut {
        Some((_, face, _)) if *face == side_c => end,
        _ => end_c,
    };
    Ok(Joint {
        centre,
        feet: vec![(shared, touch), (side_b, feet_b), (side_c, feet_c)],
        side: Some((third, edge_end)),
        sphere: None,
        mitre: Some(Mitre {
            curve,
            centres: vec![(shared, centre), (side_b, centres[0]), (side_c, centres[1])],
            cut,
        }),
    })
}

/// A point `radius` from vertex `v`, at `here` in the part's frame, along the sum of the
/// directions its edges leave it in: inside the corner they bound, away from points such as an
/// axis of a face's surface that the vertex may be on.
fn into_corner(part: &Part, v: VertexKey, here: Point3, radius: f64) -> Result<Point3, OpError> {
    let sum = part
        .vertex_edges(v)?
        .iter()
        .try_fold(Vector3::ZERO, |sum, &e| {
            let rec = part.edge_record(e)?;
            let to_part = part.edge(e)?.body_placement()?.rigid();
            let (from, to) = rec.range();
            let (at, way) = match rec.ends()[0] == v {
                true => (from, 1.),
                false => (to, -1.),
            };
            let tangent = to_part.rotation() * rec.curve_local().tangent(at);
            Ok::<_, OpError>(sum + tangent.normalize_or_zero() * way)
        })?;
    Ok(here
        + sum
            .try_normalize_over(rounding::of(1.))
            .unwrap_or(Vector3::ZERO)
            * radius)
}

/// The centre of the ball touching all three `faces`, `distances` along their outward normals from
/// them: Newton steps from `start` until a step is within a solver's share of `tolerance`.
fn three_ball(
    faces: [&Face<'_>; 3],
    distances: [f64; 3],
    start: Point3,
    tolerance: f64,
) -> Result<Point3, OpError> {
    let foot = |face: &Face<'_>, p: Point3| -> Result<(Point3, Vector3), OpError> {
        let surface = &face.geometry.surface;
        let uv = surface.project(&p, None)?;
        Ok((surface.point(uv), face.normal(uv)?))
    };
    let size =
        rounding::size_of([start]) + distances.iter().fold(0_f64, |most, d| most.max(d.abs()));
    let stop = rounding::stop(tolerance, size);
    let mut centre = start;
    for _ in 0..SOLVE_STEPS {
        let found = faces
            .iter()
            .map(|f| foot(f, centre))
            .collect::<Result<Vec<_>, _>>()?;
        let rows = [found[0].1, found[1].1, found[2].1];
        let f = [0, 1, 2].map(|i| (centre - found[i].0).dot(rows[i]) - distances[i]);
        let det = rows[0].dot(rows[1].cross(rows[2]));
        if rounding::sign(det, rounding::of(1.)) == rounding::Sign::Zero {
            return Err(OpError::Unsupported(FLAT_CORNER));
        }
        let step = (rows[1].cross(rows[2]) * f[0]
            + rows[2].cross(rows[0]) * f[1]
            + rows[0].cross(rows[1]) * f[2])
            / det;
        centre -= step;
        if !step.length().is_finite() {
            break;
        }
        if step.length() <= stop {
            return Ok(centre);
        }
    }
    Err(UNSOLVED)
}

/// The centre of the ball that touches face `faces[0]` and edge `e` of `faces[1]` from vertex
/// `v`, each face moved by its one of `distances` along its outward normal to it, and where it
/// touches the edge, in the part's frame: secant steps along the edge from `v`, the first
/// `radius` times [`FIRST_STEP`] long.
fn ball_on_edge(
    part: &Part,
    e: EdgeKey,
    v: VertexKey,
    faces: [&Face<'_>; 2],
    distances: [f64; 2],
    radius: f64,
    tolerance: f64,
) -> Result<(Point3, Point3), OpError> {
    let rec = part.edge_record(e)?;
    let to_part = part.edge(e)?.body_placement()?.rigid();
    let curve = rec.curve_local();
    let (from, to) = rec.range();
    let (start, way) = match rec.ends()[0] == v {
        true => (from.0, 1.),
        false => (to.0, -1.),
    };
    let on = |t: f64| to_part * curve.point(Umm(t));
    let centre = |t: f64| -> Result<(Point3, f64), OpError> {
        let p = on(t);
        let side = &faces[1].geometry.surface;
        let q = p + faces[1].normal(side.project(&p, None)?)? * distances[1];
        let surface = &faces[0].geometry.surface;
        let uv = surface.project(&q, None)?;
        Ok((
            q,
            (q - surface.point(uv)).dot(faces[0].normal(uv)?) - distances[0],
        ))
    };
    let speed = curve.tangent(Umm(start)).length();
    if speed.is_nan() || speed <= 0. {
        return Err(UNSOLVED);
    }
    let size = rounding::size_of([on(start)]) + radius;
    let stop = rounding::stop(tolerance, size) / speed;
    let (mut t0, mut g0) = (start, centre(start)?.1);
    let mut t1 = start + way * radius * FIRST_STEP / speed;
    let mut g1 = centre(t1)?.1;
    for _ in 0..SOLVE_STEPS {
        if g1 == g0 {
            break;
        }
        // A step past an end of the edge stops there; the ball touches the edge between its ends,
        // or reaches past it where the steps stay at an end.
        let (low, high) = (from.0.min(to.0), from.0.max(to.0));
        let t2 = (t1 - g1 * (t1 - t0) / (g1 - g0)).clamp(low, high);
        if t2 == t1 && (t2 == low || t2 == high) {
            return Err(OpError::Unsupported(
                "a blend reaching another feature of the face",
            ));
        }
        (t0, g0) = (t1, g1);
        t1 = t2;
        let (q1, g) = centre(t1)?;
        g1 = g;
        if (t1 - t0).abs() <= stop {
            return match g1.abs() <= tolerance {
                true => Ok((q1, on(t1))),
                false => Err(UNSOLVED),
            };
        }
    }
    Err(UNSOLVED)
}

/// `runs` the way that starts nearer `start`.
fn starting_at(runs: &[Run], start: Point3) -> Vec<Run> {
    let first = runs.first().map_or(start, Run::start);
    let last = runs.last().map_or(start, Run::end);
    match (first - start).length() <= (last - start).length() {
        true => runs.to_vec(),
        false => runs.iter().rev().map(Run::reversed).collect(),
    }
}

/// The runs of `cut` from its end nearest `from` on, each the way that carries on from the last,
/// until one ends at a point of `stops`, or none carries on; points within `reach` of each other
/// are one.
fn chain_from(cut: &[Run], from: Point3, stops: &[Point3], reach: f64) -> Vec<Run> {
    let mut left = cut.to_vec();
    let mut chain = Vec::new();
    // The first run is the one with an end nearest `from`, which may be as far from it as the
    // edge it follows is from its faces.
    let gap = |run: &Run, at: Point3| (run.start() - at).length().min((run.end() - at).length());
    let mut at = left
        .iter()
        .map(|run| (gap(run, from), run))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(from, |(_, run)| {
            match (run.start() - from).length() <= (run.end() - from).length() {
                true => run.start(),
                false => run.end(),
            }
        });
    while let Some(k) = left.iter().position(|run| gap(run, at) <= reach) {
        let run = left.remove(k);
        let run = match (run.start() - at).length() <= reach {
            true => run,
            false => run.reversed(),
        };
        at = run.end();
        chain.push(run);
        if stops.iter().any(|p| (*p - at).length() <= reach) {
            break;
        }
    }
    chain
}

/// A run of a face's new loop and the tolerance of an edge made along it. An end with an anchor
/// is one vertex with the vertex nearest the anchor's point within its distance, or a new vertex
/// there; any other end, with the vertex within the assembler's merging distance.
struct Piece {
    run: Run,
    tolerance: f64,
    anchors: [Option<(Point3, f64)>; 2],
}

impl Piece {
    fn new(run: Run, tolerance: f64) -> Self {
        Self {
            run,
            tolerance,
            anchors: [None; 2],
        }
    }
}

/// The coedges along `loops`, each run's new edge with the tolerance beside it.
fn coedges(
    a: &mut Assembler<'_, '_>,
    loops: &[Vec<Piece>],
) -> Result<Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>, OpError> {
    loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|piece| {
                    let run = &pieced(piece.run.clone());
                    let ends = [run.start(), run.end()]
                        .into_iter()
                        .zip(piece.anchors)
                        .map(|(p, anchor)| match anchor {
                            Some((q, within)) => match a.made_within(&q, within) {
                                Some(v) => Ok(v),
                                None => a.new_vertex(q, piece.tolerance.max((p - q).length())),
                            },
                            None => match a.made_at(&p) {
                                Some(v) => Ok(v),
                                None => a.new_vertex(p, piece.tolerance),
                            },
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(a.coedge_at(run, [ends[0], ends[1]], piece.tolerance)?.0)
                })
                .collect()
        })
        .collect()
}

/// Coedge `c` of `edge` along its own curve, its ends moved to `moved` where given, each projected
/// onto the curve. A round shortens the edges beside it, or where the third face meets the round's
/// face in a concave corner, carries one on past its end, along a line or a curve that goes round.
/// A moved end that is not on the curve, or that passes the edge's other end, has run off the
/// face. A moved end is given with how far from the curve it may be. `None` where the round takes
/// the whole of an open edge: its ends are within that distance of each other.
fn side(
    edge: &golf_core::part::Edge,
    c: &Coedge<golf_core::geometry::EdgeHandle>,
    moved: [Option<(Point3, f64)>; 2],
) -> Result<Option<Run>, OpError> {
    let run = Run::along(edge, c);
    if moved.iter().all(Option::is_none) {
        return Ok(Some(run));
    }
    let line = run
        .curve
        .as_free()
        .is_some_and(|(curve, _)| matches!(curve.as_ref(), Curve::Line(_)));
    let along = |p: Option<(Point3, f64)>, at: f64| -> Result<f64, OpError> {
        let Some((p, reach)) = p else {
            return Ok(at);
        };
        // A line's projection stops at its ends, but a moved end may be on it past them: its
        // parameter is linear, so the foot is found from the tangent at the old end.
        let u = match line {
            true => {
                let tangent = run.curve.tangent(Umm(at));
                at + (p - run.curve.point(Umm(at))).dot(tangent) / tangent.length_squared()
            }
            false => run.curve.project(&p, Some(Umm(at)))?.0,
        };
        // On a curve that goes round, the turn nearest the old end.
        let u = match run.curve.period() {
            Some(period) => u - period * ((u - at) / period).round(),
            None => u,
        };
        match (run.curve.point(Umm(u)) - p).length() <= reach {
            true => Ok(u),
            false => Err(OpError::Unsupported(
                "a blend reaching another feature of the face",
            )),
        }
    };
    let [from, to] = [along(moved[0], run.from)?, along(moved[1], run.to)?];
    let reach = moved
        .iter()
        .flatten()
        .map(|&(_, reach)| reach)
        .fold(0., f64::max);
    let [first, last] = edge.ends();
    if first != last && (run.curve.point(Umm(to)) - run.curve.point(Umm(from))).length() <= reach {
        return Ok(None);
    }
    let (low, high) = (run.from.min(run.to), run.from.max(run.to));
    let size = rounding::range_size(low, high);
    let inside = |u: f64| low - rounding::of(size) <= u && u <= high + rounding::of(size);
    // A moved end may pass its own old end where the curve carries on: a line, or a curve that
    // goes round, short of a whole turn.
    let carries_on = match run.curve.period() {
        Some(period) => (to - from).abs() < period,
        None => line,
    };
    let beyond = |u: f64, end: f64, other: f64| (u - end) * (end - other) >= 0.;
    let fits = |u: f64, end: f64, other: f64, is_moved: bool| {
        inside(u) || (is_moved && carries_on && beyond(u, end, other))
    };
    let fit = fits(from, run.from, run.to, moved[0].is_some())
        && fits(to, run.to, run.from, moved[1].is_some());
    if !fit || (to - from) * (run.to - run.from) <= 0. {
        return Err(OpError::Unsupported(
            "a blend reaching another feature of the face",
        ));
    }
    // A line carried on past its end is the segment between its new ends.
    if line && !(inside(from) && inside(to)) {
        let segment = crate::planar::segment(run.curve.point(Umm(from)), run.curve.point(Umm(to)))?;
        return Ok(Some(Run {
            source: run.source,
            ..segment
        }));
    }
    Ok(Some(pieced(Run { from, to, ..run })))
}

/// Where `contact`, a closed run of runs in the body's frame, crosses `seam`, from the point of
/// the contact nearest `near`: projected onto each in turn until a step is within rounding of
/// `tolerance`. Refuses a contact that does not reach the seam within `tolerance`.
fn seam_crossing(
    contact: &[Run],
    seam: &golf_core::part::Edge,
    near: Point3,
    tolerance: f64,
) -> Result<Point3, OpError> {
    let seam = seam.owned_curve_local();
    let size = rounding::size_of([near]);
    let stop = rounding::stop(tolerance, size);
    let mut p = nearest_on(contact, near)?.2;
    for _ in 0..SOLVE_STEPS {
        let q = seam.point(seam.project(&p, None)?);
        let next = nearest_on(contact, q)?.2;
        let moved = (next - p).length();
        p = next;
        if moved <= stop {
            return match (q - p).length() <= tolerance {
                true => Ok(p),
                false => Err(OpError::Unsupported(MEETING)),
            };
        }
    }
    Err(UNSOLVED)
}

/// The run of `runs` nearest `p`, the `u` of its curve there within the run's range, and that
/// point.
fn nearest_on(runs: &[Run], p: Point3) -> Result<(usize, f64, Point3), OpError> {
    let mut best: Option<(usize, f64, Point3)> = None;
    for (k, run) in runs.iter().enumerate() {
        let (low, high) = (run.from.min(run.to), run.from.max(run.to));
        let u = run.curve.project(&p, Some(Umm((low + high) / 2.)))?.0;
        // On a curve that goes round, the turn inside the run.
        let u = match run.curve.period() {
            Some(period) => low + (u - low).rem_euclid(period),
            None => u,
        };
        let u = u.clamp(low, high);
        let at = run.curve.point(Umm(u));
        if best.is_none_or(|(_, _, b)| (at - p).length() < (b - p).length()) {
            best = Some((k, u, at));
        }
    }
    best.ok_or(OpError::Invalid("a closed contact of no runs"))
}

/// Each run of `loops` that holds `p` within `tolerance`, not at its ends, cut there: a whole
/// circle alone in its loop is turned to start there, and any other run is cut in two.
fn cut_at(loops: &mut [Vec<Run>], p: Point3, tolerance: f64) -> Result<(), OpError> {
    for runs in loops.iter_mut() {
        let Ok((k, u, at)) = nearest_on(runs, p) else {
            continue;
        };
        let run = runs[k].clone();
        let (low, high) = (run.from.min(run.to), run.from.max(run.to));
        if (at - p).length() > tolerance
            || (run.start() - p).length() <= tolerance
            || (run.end() - p).length() <= tolerance
            || !(low < u && u < high)
        {
            continue;
        }
        if let (1, Some((Curve::Circle(circle), isometry))) = (
            runs.len(),
            run.curve.as_free().map(|(c, i)| (c.into_owned(), i)),
        ) && high - low == circle.span()
        {
            let way = circle.arc().signum();
            let turn = golf_spaces::Rotation3::from_rotation_z(way * u / circle.radius());
            let turned =
                isometry.compose(Rigid::new(Isometry3::from_parts(Vector3::ZERO, turn))?)?;
            let length = high - low;
            let [from, to] = match run.from <= run.to {
                true => [0., length],
                false => [length, 0.],
            };
            runs[0] = Run {
                curve: Arc::new(SpaceCurve::free(Curve::Circle(circle), turned)),
                from,
                to,
                pcurve: None,
                source: run.source,
            };
            continue;
        }
        let pieces = [
            Run {
                to: u,
                ..run.clone()
            },
            Run { from: u, ..run },
        ];
        runs.splice(k..=k, pieces);
    }
    Ok(())
}

/// `run` with its pcurve cut to the run's part of its curve, or none where it cannot be.
fn pieced(run: Run) -> Run {
    let (low, high) = (run.from.min(run.to), run.from.max(run.to));
    Run {
        pcurve: run
            .pcurve
            .as_ref()
            .and_then(|p| p.piece(low, high).ok())
            .map(Arc::new),
        ..run
    }
}

/// The round of one edge.
struct Round {
    edge: EdgeKey,
    faces: [FaceKey; 2],
    /// Where the round meets each face, in runs from the edge's first vertex to its last, or for a
    /// closed edge, the way the edge runs.
    contacts: [Vec<Run>; 2],
    /// The round's ends cut by a third face.
    ends: Vec<End>,
    /// Where the round meets each edge beside it at a vertex at its ends, in the body's frame.
    sides: Vec<((EdgeKey, VertexKey), Point3)>,
    /// Original vertices that still bound a face beyond a ledge's cap.
    kept_vertices: Vec<VertexKey>,
    /// The faces the round adds.
    made: Vec<NewFace>,
    /// The tolerance of the round's faces and edges.
    tolerance: f64,
}

/// Where a round ends on the third face at a vertex.
struct End {
    vertex: VertexKey,
    face: FaceKey,
    /// Where the round crosses the third face, from where it meets the edge beside its first face
    /// to the second's, with its pcurves on the third face.
    cut: Vec<Run>,
    /// Where seams of the face end on the cut, which the face's loop leaves the cut at.
    stops: Vec<Point3>,
    tolerance: f64,
}

/// How a round ends at a vertex: cut by the third face there, or joined to the next round of its
/// chain.
enum Terminal<'a> {
    Cut(Corner),
    Joint(VertexKey, &'a Joint),
    Open(OpenEnd),
    Smooth(SmoothEnd),
}

/// A vertex of three edges and three faces at an end of an edge, where one of the edge's faces
/// runs on smoothly into the third face. Where the other face's contact crosses the third face,
/// the round is cut by the third face, from there to where the first contact reaches the smooth
/// edge. Otherwise the round ends on the plane through the vertex square to the edge, and that
/// plane's part between the round and the two faces closes the end.
struct SmoothEnd {
    vertex: VertexKey,
    face: FaceKey,
    /// The edges between the third face and each of the edge's faces.
    sides: [EdgeKey; 2],
    /// Which of the edge's faces runs on smoothly into the third face.
    smooth: usize,
    /// The seams at the vertex, each with its face, as [`Corner::seams`].
    seams: Vec<(EdgeKey, FaceKey)>,
}

/// How a round ends at a smooth end: cut by the third face, or by the plane square to the edge of
/// that index in the planes found.
enum SmoothMode {
    Leaving,
    Capped(usize),
}

/// The smooth end at vertex `v` of edge `e` between `faces`; `None` at a vertex other than of
/// three edges and three faces, one of whose side edges, not both, is smooth.
fn smooth_end(
    part: &Part,
    e: EdgeKey,
    faces: [FaceKey; 2],
    v: VertexKey,
) -> Result<Option<SmoothEnd>, OpError> {
    let mut edges = Vec::new();
    let mut seams = Vec::new();
    for &o in part.vertex_edges(v)?.iter() {
        match super::is_seam(part, o)? {
            true => {
                let Some([face]) = part.edge_faces(o)?.iter().copied().collect_array::<1>() else {
                    return Ok(None);
                };
                seams.push((o, face));
            }
            false => edges.push(o),
        }
    }
    if edges.len() != 3 {
        return Ok(None);
    }
    let mut sides = [None; 2];
    let mut third = None;
    for &other in edges.iter().filter(|&&o| o != e) {
        let Some(pair) = part.edge_faces(other)?.iter().copied().collect_array::<2>() else {
            return Ok(None);
        };
        let Some(k) = (0..2).find(|&k| pair.contains(&faces[k])) else {
            return Ok(None);
        };
        let beyond = if pair[0] == faces[k] {
            pair[1]
        } else {
            pair[0]
        };
        if faces.contains(&beyond) || third.is_some_and(|t| t != beyond) || sides[k].is_some() {
            return Ok(None);
        }
        third = Some(beyond);
        sides[k] = Some(other);
    }
    let ([Some(a), Some(b)], Some(face)) = (sides, third) else {
        return Ok(None);
    };
    let smooth = [
        part.edge(a)?.smooth_at_middle(PARALLEL)?,
        part.edge(b)?.smooth_at_middle(PARALLEL)?,
    ];
    let smooth = match smooth {
        [true, false] => 0,
        [false, true] => 1,
        _ => return Ok(None),
    };
    Ok(Some(SmoothEnd {
        vertex: v,
        face,
        sides: [a, b],
        smooth,
        seams,
    }))
}

/// A vertex at an end of an edge of a sheet where each of the edge's faces ends at a free edge,
/// one on each face, in the edge's faces' order. The round ends between where its contacts cross
/// them, along the line between those points in the round's parameters.
struct OpenEnd {
    vertex: VertexKey,
    sides: [EdgeKey; 2],
}

/// The open end at vertex `v` of edge `e` between `faces`, where the vertex has three edges and
/// the other two are free, one on each face; `None` otherwise.
fn open_end(
    part: &Part,
    e: EdgeKey,
    faces: [FaceKey; 2],
    v: VertexKey,
) -> Result<Option<OpenEnd>, OpError> {
    let Some(edges) = part.vertex_edges(v)?.iter().copied().collect_array::<3>() else {
        return Ok(None);
    };
    let mut sides = [None; 2];
    for &other in edges.iter().filter(|&&o| o != e) {
        let Some([face]) = part.edge_faces(other)?.iter().copied().collect_array::<1>() else {
            return Ok(None);
        };
        match faces.iter().position(|&f| f == face) {
            Some(k) if sides[k].is_none() && !super::is_seam(part, other)? => {
                sides[k] = Some(other)
            }
            _ => return Ok(None),
        }
    }
    Ok(match sides {
        [Some(a), Some(b)] => Some(OpenEnd {
            vertex: v,
            sides: [a, b],
        }),
        _ => None,
    })
}

impl Round {
    /// Where the round meets `face`, the way a coedge of the edge runs, against the edge where
    /// `reversed`.
    fn contact(&self, face: FaceKey, reversed: bool) -> Result<Vec<Run>, OpError> {
        let k = self
            .faces
            .iter()
            .position(|&f| f == face)
            .ok_or(OpError::Invalid(
                "a round's contact on a face it does not touch",
            ))?;
        let runs = &self.contacts[k];
        Ok(match reversed {
            false => runs.clone(),
            true => runs.iter().rev().map(Run::reversed).collect(),
        })
    }

    fn new(
        part: &Part,
        e: EdgeKey,
        profile: Profile,
        joints: &BTreeMap<VertexKey, Joint>,
    ) -> Result<Self, OpError> {
        let rec = part.edge_record(e)?;
        let [v0, v1] = rec.ends();
        let view = part.edge(e)?;
        let faces = view.two_faces()?;
        let convex = view
            .sharp_at_middle(PARALLEL)?
            .ok_or(OpError::Invalid(between::TANGENT))?;
        let radius = profile.reach();
        let distances = faces.map(|f| profile.signed(f, convex));
        let to_part = part.edge(e)?.body_placement()?.rigid();
        let to_body = to_part.inverse()?;
        let tolerance = faces
            .iter()
            .map(|&f| part.face_record(f).map(|r| r.tolerance()))
            .try_fold(rec.tolerance().max(BASE_TOLERANCE), |most, t| {
                Ok::<_, OpError>(most.max(t?))
            })?;
        let (from, to) = rec.range();
        let half = Umm((from.0 + to.0) / 2.);
        let middle = to_part * rec.curve_local().point(half);
        let tangent = to_part.rotation() * rec.curve_local().tangent(half);
        let edge = Edge {
            key: e,
            faces,
            convex,
            section: profile.section,
            radius,
            distances,
            middle,
            tangent,
            tolerance,
            to_body,
        };
        if v0 == v1 {
            return edge.closed(part);
        }
        let terminals = [v0, v1]
            .map(|v| match joints.get(&v) {
                Some(joint) => Ok(Terminal::Joint(v, joint)),
                None => match (open_end(part, e, faces, v)?, smooth_end(part, e, faces, v)?) {
                    (Some(end), _) => Ok(Terminal::Open(end)),
                    (None, Some(end)) => Ok(Terminal::Smooth(end)),
                    (None, None) => corner(part, e, faces, v).map(Terminal::Cut),
                },
            })
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        let mut last = None;
        for reach in REACHES {
            match edge.open(part, &terminals, reach * radius) {
                Ok(round) => return Ok(round),
                Err(Attempt::Short(error)) => last = Some(error),
                Err(Attempt::Failed(error)) => return Err(error),
            }
        }
        Err(last.unwrap_or(OpError::Unsupported(UNCUT)))
    }
}

/// The edge a round or chamfer is made along, in the part's frame.
struct Edge {
    key: EdgeKey,
    faces: [FaceKey; 2],
    convex: bool,
    section: Section,
    /// A round's radius; for a chamfer, the larger of its distances. The steps and margins along
    /// the blend are measured in it.
    radius: f64,
    /// How far each face is moved along its outward normal to the ball's centre.
    distances: [f64; 2],
    /// The edge's point and unit direction half way along it.
    middle: Point3,
    tangent: Vector3,
    tolerance: f64,
    /// From the part's frame to the edge's body's, which the part's records are in.
    to_body: Rigid<Isometry3>,
}

/// A vertex at an end of an edge: its other faces, in order round it from the edge's first face to
/// its second, and the edges between each two faces next to each other there, from the edge
/// between the first face and the first other face.
struct Corner {
    vertex: VertexKey,
    faces: Vec<FaceKey>,
    sides: Vec<EdgeKey>,
    /// The seams at the vertex, each with its face, which the round's contact or cut on that face
    /// shortens.
    seams: Vec<(EdgeKey, FaceKey)>,
}

/// The corner at vertex `v` of edge `e` between `faces`, its other faces found by going round the
/// vertex, passing over seams. Refuses a vertex where a face comes round twice, and one where an
/// edge's face meets the next face round smoothly.
fn corner(part: &Part, e: EdgeKey, faces: [FaceKey; 2], v: VertexKey) -> Result<Corner, OpError> {
    let not_round =
        OpError::Unsupported("blending at a vertex whose faces do not go round it once");
    let mut around = Vec::new();
    let mut seams = Vec::new();
    for &o in part.vertex_edges(v)?.iter().filter(|&&o| o != e) {
        match super::is_seam(part, o)? {
            true => {
                let [face] = part
                    .edge_faces(o)?
                    .iter()
                    .copied()
                    .collect_array::<1>()
                    .ok_or(not_round.clone())?;
                seams.push((o, face));
            }
            false => around.push(o),
        }
    }
    let (mut others, mut sides) = (Vec::new(), Vec::new());
    let (mut face, mut previous) = (faces[0], e);
    while sides.len() < around.len() {
        let on_face = around
            .iter()
            .map(|&o| Ok((o, part.edge_faces(o)?.iter().copied().collect_array::<2>())))
            .collect::<Result<Vec<_>, OpError>>()?
            .into_iter()
            .filter_map(|(o, pair)| {
                let pair = pair?;
                (o != previous && pair.contains(&face))
                    .then(|| (o, if pair[0] == face { pair[1] } else { pair[0] }))
            })
            .collect::<Vec<_>>();
        let &[(next, beyond)] = on_face.as_slice() else {
            return Err(not_round);
        };
        sides.push(next);
        if beyond == faces[1] {
            break;
        }
        if beyond == faces[0] || others.contains(&beyond) {
            return Err(not_round);
        }
        others.push(beyond);
        (face, previous) = (beyond, next);
    }
    if others.is_empty() || sides.len() != around.len() || sides.len() != others.len() + 1 {
        return Err(not_round);
    }
    for &side in [sides[0], sides[sides.len() - 1]].iter() {
        if part.edge(side)?.smooth_at_middle(PARALLEL)? {
            return Err(OpError::Unsupported(SMOOTH_END));
        }
    }
    Ok(Corner {
        vertex: v,
        faces: others,
        sides,
        seams,
    })
}

/// Why an attempt at a round with one reach failed: for want of reach, which a longer reach may
/// give, or otherwise.
enum Attempt {
    Short(OpError),
    Failed(OpError),
}

impl From<OpError> for Attempt {
    fn from(error: OpError) -> Self {
        Attempt::Failed(error)
    }
}

impl From<golf_spaces::PlacementError> for Attempt {
    fn from(error: golf_spaces::PlacementError) -> Self {
        Attempt::Failed(error.into())
    }
}

impl From<golf_core::part::OperationError> for Attempt {
    fn from(error: golf_core::part::OperationError) -> Self {
        Attempt::Failed(error.into())
    }
}

impl From<golf_core::geometry::AccessError> for Attempt {
    fn from(error: golf_core::geometry::AccessError) -> Self {
        Attempt::Failed(error.into())
    }
}

/// The round's surface along a spine, and where it meets each face.
enum Shape {
    /// A cylinder or a surface turned about the spine, with the rectangle of its parameters
    /// between the contacts, and the contacts.
    Rigid {
        surface: Placed<Surface>,
        rectangle: [f64; 4],
        contacts: Box<[between::Contact; 2]>,
    },
    /// Pipes about pieces of the spine, or for a chamfer the strips between its contacts.
    Pipes(Vec<Pipe>),
}

/// The pipe about a piece of the spine, or the strip between its contacts, from `from` to `to` of
/// its `u`, in the part's frame.
struct Pipe {
    surface: Arc<Placed<Surface>>,
    from: f64,
    to: f64,
    /// The rectangle of the surface's parameters on which the blend's end cuts are traced.
    sheet: [f64; 4],
    /// Where the ball touches each face, its `u` a linear function of the spine's less `from`.
    contacts: [between::Contact; 2],
    /// Each contact's pcurve on its face, sharing its curve's `u`, where one is known.
    pcurves: [Option<Pcurve>; 2],
    /// The path a pipe is swept along, from its start.
    path: Option<Placed<NurbsCurve>>,
    /// How far each contact's curve may be from the pipe and from its face.
    error: f64,
}

impl Edge {
    /// The round of a closed edge, alone in its loop on each of its faces.
    fn closed(&self, part: &Part) -> Result<Round, OpError> {
        let rec = part.edge_record(self.key)?;
        let [v, _] = rec.ends();
        // The seams at the vertex, each with the index of the face it is on: the edge runs round
        // it, and the seam is shortened to where the round touches that face.
        let seams = part
            .vertex_edges(v)?
            .iter()
            .filter(|&&o| o != self.key)
            .map(|&o| {
                let on = part.edge_faces(o)?.iter().copied().collect_array::<1>();
                match (super::is_seam(part, o)?, on) {
                    (true, Some([f])) => self
                        .faces
                        .iter()
                        .position(|&g| g == f)
                        .map(|k| (o, k))
                        .ok_or(OpError::Unsupported(MEETING)),
                    _ => Err(OpError::Unsupported(MEETING)),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let alone = self
            .faces
            .iter()
            .enumerate()
            .try_fold(true, |all, (k, &f)| {
                Ok::<_, OpError>(
                    all && (seams.iter().any(|&(_, on)| on == k)
                        || part
                            .face_record(f)?
                            .loops()
                            .iter()
                            .any(|l| l.len() == 1 && l[0].edge_key() == self.key)),
                )
            })?;
        if !alone {
            return Err(OpError::Unsupported(MEETING));
        }
        let sides = [
            Face::of(part, self.faces[0])?,
            Face::of(part, self.faces[1])?,
        ];
        let (spine, at) = self.spine(&sides)?;
        if !(spine.segment.closed && spine.segment.complete) {
            return Err(OpError::Unsupported("a fillet whose spine does not close"));
        }
        let span = spine.span();
        // Whether the spine runs the way the edge does.
        let along = (spine.segment.isometry.rotation() * spine.segment.curve.tangent(Umm(at)))
            .dot(self.tangent)
            >= 0.;
        let shape = self.shape(&spine, vec![[0., span / 2.], [span / 2., span]])?;
        let out = self.out(&spine, span / 2.)?;
        let (contacts, made, error) = match &shape {
            Shape::Rigid {
                surface, contacts, ..
            } => {
                let runs = (0..2)
                    .map(|i| {
                        let c = &contacts[i];
                        self.contact_run(&spine, c, [0., span])
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let [a, b] = [runs[0].clone(), runs[1].clone()];
                let surface = Arc::new(surface.moved(self.to_body)?);
                let same = orient::same_sense(&surface, out.0, out.1)?;
                // Each loop has the face on its left about the outward normal.
                let around = |run: &Run, other: &Run| {
                    let ahead = run.curve.tangent(Umm((run.from + run.to) / 2.))
                        * (run.to - run.from).signum();
                    match self
                        .body_vector(out.1)
                        .cross(ahead)
                        .dot(other.middle() - run.middle())
                        > 0.
                    {
                        true => run.clone(),
                        false => run.reversed(),
                    }
                };
                let loops = vec![vec![around(&a, &b)], vec![around(&b, &a)]];
                let error = contacts.iter().map(|c| c.error).fold(0., f64::max);
                (
                    [vec![a], vec![b]],
                    vec![NewFace {
                        surface,
                        same,
                        loops,
                    }],
                    error,
                )
            }
            Shape::Pipes(pipes) => {
                let mut contacts = [Vec::new(), Vec::new()];
                let mut made = Vec::new();
                for pipe in pipes {
                    let runs = self.pipe_runs(pipe)?;
                    let arcs = [
                        self.across(&spine, pipe, 0.)?,
                        self.across(&spine, pipe, pipe.to - pipe.from)?,
                    ];
                    made.push(self.panel(pipe, &runs, &arcs.map(|a| vec![a]), &spine)?);
                    for (k, run) in runs.into_iter().enumerate() {
                        contacts[k].push(run);
                    }
                }
                let error = pipes.iter().map(|p| p.error).fold(0., f64::max);
                (contacts, made, error)
            }
        };
        let mut contacts = match along {
            true => contacts,
            false => contacts.map(|runs| runs.iter().rev().map(Run::reversed).collect()),
        };
        let tolerance = self.tolerance.max(error);
        let mut made = made;
        let mut sides = Vec::with_capacity(seams.len());
        for (seam, k) in seams {
            let near = part.vertex(v)?.point_local();
            let crossing = seam_crossing(&contacts[k], part.edge_record(seam)?, near, tolerance)?;
            // The contact, and the round's loops along it, get a vertex where the seam ends.
            cut_at(std::slice::from_mut(&mut contacts[k]), crossing, tolerance)?;
            for face in &mut made {
                cut_at(&mut face.loops, crossing, tolerance)?;
            }
            let first = contacts[k]
                .iter()
                .position(|run| (run.start() - crossing).length() <= tolerance)
                .ok_or(OpError::Invalid(
                    "a closed contact not cut where its seam ends",
                ))?;
            contacts[k].rotate_left(first);
            sides.push(((seam, v), crossing));
        }
        Ok(Round {
            edge: self.key,
            faces: self.faces,
            contacts,
            ends: Vec::new(),
            sides,
            kept_vertices: Vec::new(),
            made,
            tolerance,
        })
    }

    /// The round of an open edge whose ends are `terminals`, the faces carried on by `reach`.
    fn open(&self, part: &Part, terminals: &[Terminal<'_>], reach: f64) -> Result<Round, Attempt> {
        let extended = self
            .faces
            .iter()
            .map(|&f| between::extended(part, f, reach))
            .collect::<Result<Vec<_>, _>>()?;
        let short_sides = extended.iter().any(|(_, short)| *short);
        let ends_extended = terminals
            .iter()
            .map(|t| match t {
                Terminal::Cut(c) => c
                    .faces
                    .iter()
                    .map(|&f| between::extended(part, f, reach))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Some),
                Terminal::Smooth(end) => {
                    between::extended(part, end.face, reach).map(|e| Some(vec![e]))
                }
                Terminal::Joint(..) | Terminal::Open(_) => Ok(None),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let short = short_sides
            || ends_extended
                .iter()
                .flatten()
                .flatten()
                .any(|(_, short)| *short);
        let lacking = |why: &'static str| match short {
            true => Attempt::Short(OpError::Unsupported(SHORT)),
            false => Attempt::Short(OpError::Unsupported(why)),
        };
        let only = |sheet: &Part| -> Result<FaceKey, OpError> {
            sheet
                .faces()
                .next()
                .map(|(f, _)| f)
                .ok_or(OpError::Invalid("a carried-on face that is not one face"))
        };
        let sides = [
            Face::of(&extended[0].0, only(&extended[0].0)?)?,
            Face::of(&extended[1].0, only(&extended[1].0)?)?,
        ];
        let (spine, at) = self.spine(&sides)?;
        let span = spine.span();
        // Where each contact ends at each terminal, along the spine, and the end face of a cut.
        let mut found = Vec::with_capacity(2);
        // How each smooth end ends, and the planes of those that end on one.
        let mut modes = Vec::with_capacity(2);
        let mut caps = Vec::new();
        let mut ledges = HashMap::new();
        for (terminal, sheet) in terminals.iter().zip(&ends_extended) {
            if !matches!(terminal, Terminal::Smooth(_)) {
                modes.push(None);
            }
            match (terminal, sheet) {
                (Terminal::Cut(corner), Some(sheets)) => {
                    let faces = sheets
                        .iter()
                        .map(|(sheet, _)| Face::of(sheet, only(sheet)?))
                        .collect::<Result<Vec<_>, _>>()?;
                    let near = part.vertex(corner.vertex)?.point_local();
                    let near = self.to_body.inverse()? * near;
                    // The first face's contact crosses the first face round the vertex, the
                    // second's the last.
                    let ends = [&faces[0], &faces[faces.len() - 1]];
                    let us = [0, 1]
                        .map(|i| crossing(&spine, i, ends[i], near, self.radius, self.tolerance))
                        .into_iter()
                        .collect::<Result<Vec<_>, _>>()?;
                    let us = match us.as_slice() {
                        [Some(a), Some(b)] => [*a, *b],
                        [Some(_), None] | [None, Some(_)] if !self.convex && faces.len() == 2 => {
                            let k = usize::from(us[0].is_none());
                            // At a ledge, the opposite end face is the reverse of the first
                            // contact's plane. The added material ends on the crossing plane.
                            let flat = sides.iter().chain(&faces).all(|face| {
                                matches!(face.geometry.surface.geometry.as_ref(), Surface::Plane(_))
                            });
                            let [side, opposite, cap] = [&sides[k], ends[1 - k], ends[k]];
                            let parallel = flat
                                && side.normal_at(near)?.dot(opposite.normal_at(near)?) < 0.
                                && side
                                    .normal_at(near)?
                                    .cross(opposite.normal_at(near)?)
                                    .length()
                                    <= rounding::of(1.)
                                && cap
                                    .normal_at(near)?
                                    .cross(self.tangent.normalize_or_zero())
                                    .length()
                                    <= rounding::of(1.);
                            if !parallel {
                                return Err(lacking(UNCUT));
                            }
                            let at = [0, 1]
                                .map(|i| {
                                    crossing(&spine, i, cap, near, self.radius, self.tolerance)
                                })
                                .into_iter()
                                .collect::<Result<Option<Vec<_>>, _>>()?
                                .ok_or_else(|| lacking(UNCUT))?;
                            ledges.insert(corner.vertex, k);
                            [at[0], at[1]]
                        }
                        _ => return Err(lacking(UNCUT)),
                    };
                    found.push(([us[0], us[1]], Some((faces, near))));
                }
                (Terminal::Joint(_, joint), _) => {
                    let curve =
                        SpaceCurve::free(spine.segment.curve.clone(), spine.segment.isometry);
                    // Each contact ends at the foot of its ball: the joint's, or at a mitre, the
                    // one whose foot on that face ends it.
                    let centres = match &joint.mitre {
                        Some(mitre) => [mitre.centre(self.faces[0])?, mitre.centre(self.faces[1])?],
                        None => [joint.centre; 2],
                    };
                    let mut us = [0.; 2];
                    for (u, centre) in us.iter_mut().zip(centres) {
                        *u = curve
                            .project(&centre, Some(Umm(at)))
                            .map_err(OpError::from)?
                            .0;
                        let gap = (spine.point(*u) - centre).length();
                        if gap > self.tolerance + spine.segment.error.bound() {
                            return Err(lacking(UNCUT));
                        }
                    }
                    found.push((us, None));
                }
                (Terminal::Smooth(end), Some(sheets)) => {
                    let near = self.to_body.inverse()? * part.vertex(end.vertex)?.point_local();
                    let (k, j) = (end.smooth, 1 - end.smooth);
                    let third = Face::of(&sheets[0].0, only(&sheets[0].0)?)?;
                    // The crossing past the vertex, where the round leaves the part.
                    let ahead = self.edge_ahead(part, end.vertex)?;
                    let beyond = near - ahead * self.radius;
                    let mut across =
                        crossing(&spine, j, &third, beyond, self.radius, self.tolerance)?.filter(
                            |&u| {
                                spine
                                    .contact(j, u)
                                    .is_ok_and(|(p, _)| (p - near).dot(ahead) < 0.)
                            },
                        );
                    if let Some(u) = across {
                        let side = Face::of(part, self.faces[j])?;
                        let point = spine.contact(j, u)?.0;
                        if !side.geometry.contains(&point, self.tolerance) {
                            // A contact can leave a curved end twice. Keep its crossing on the
                            // supporting face when the crossing beyond the vertex misses it.
                            let within = near + ahead * self.radius;
                            if let Some(inner) =
                                crossing(&spine, j, &third, within, self.radius, self.tolerance)?
                            {
                                let point = spine.contact(j, inner)?.0;
                                if side.geometry.contains(&point, self.tolerance) {
                                    across = Some(inner);
                                }
                            }
                        }
                    }
                    let mut us = [0.; 2];
                    let (faces, mode) = match across {
                        // The other contact crosses the third face: the round leaves the part
                        // through it, the smooth face's contact ending at the smooth edge.
                        Some(u) => {
                            us[j] = u;
                            us[k] = self
                                .contact_meets_edge(part, &spine, k, end.sides[k], near)?
                                .ok_or_else(|| lacking(UNCUT))?;
                            (vec![third], SmoothMode::Leaving)
                        }
                        None => {
                            let (sheet, plane) = self.square_plane(part, end.vertex, &spine, at)?;
                            let cap = Face::of(&sheet, only(&sheet)?)?;
                            for (i, u) in us.iter_mut().enumerate() {
                                *u = crossing(&spine, i, &cap, near, self.radius, self.tolerance)?
                                    .ok_or_else(|| lacking(UNCUT))?;
                            }
                            caps.push((sheet, plane));
                            (Vec::new(), SmoothMode::Capped(caps.len() - 1))
                        }
                    };
                    modes.push(Some(mode));
                    found.push((us, Some((faces, near))));
                    continue;
                }
                (Terminal::Open(end), _) => {
                    // Each contact ends where it crosses the free edge of its face.
                    let near = self.to_body.inverse()? * part.vertex(end.vertex)?.point_local();
                    let us = [0, 1]
                        .map(|i| self.contact_meets_edge(part, &spine, i, end.sides[i], near))
                        .into_iter()
                        .collect::<Result<Option<Vec<_>>, _>>()?
                        .ok_or_else(|| lacking(UNCUT))?;
                    found.push(([us[0], us[1]], None));
                }
                (Terminal::Cut(_) | Terminal::Smooth(_), None) => {
                    return Err(Attempt::Failed(OpError::Invalid(
                        "a round's end with no end face",
                    )));
                }
            }
        }
        // On a closed spine, each end the turn nearest the edge's middle, from the spine's seam on.
        if spine.segment.closed {
            for (us, _) in &mut found {
                for u in us.iter_mut() {
                    *u = at - span / 2. + (*u - at + span / 2.).rem_euclid(span);
                }
            }
            let least = found
                .iter()
                .flat_map(|(us, _)| *us)
                .fold(f64::INFINITY, f64::min);
            if least < 0. {
                for (us, _) in &mut found {
                    us.iter_mut().for_each(|u| *u += span);
                }
            }
        }
        let [us_first, us_last] = [found[0].0, found[1].0];
        let low = us_first[0].min(us_last[0]).min(us_first[1]).min(us_last[1]);
        let high = us_first[0].max(us_last[0]).max(us_first[1]).max(us_last[1]);
        if !spine.segment.closed && !(0. <= low && high <= span) {
            return Err(lacking(UNCUT));
        }
        // A pipe runs past an end cut by a face by a share of the reach, short of where the faces
        // stop being carried on, and at least the radius times the tangent of the angle between
        // the face's normal and the spine there, which the cut runs along the spine at most; it
        // runs past a mitre by that share too, since the crossing can
        // turn back before reaching a contact. A strip needs this margin at every joint.
        let past = |u: f64| -> Result<f64, OpError> {
            let mut most = 0_f64;
            for (t, (us, end)) in terminals.iter().zip(&found) {
                if let Terminal::Joint(_, joint) = t
                    && (matches!(self.section, Section::Flat) || joint.mitre.is_some())
                    && us.contains(&u)
                {
                    most = most.max(reach * PIPE_MARGIN);
                }
                let (Terminal::Cut(_) | Terminal::Smooth(_), Some((faces, _))) = (t, end) else {
                    continue;
                };
                for (i, &at) in us.iter().enumerate() {
                    if at != u {
                        continue;
                    }
                    // A plane square to the edge, which no face holds, runs across the spine.
                    let Some(face) = [faces.first(), faces.last()][i] else {
                        most = most.max(reach * PIPE_MARGIN);
                        continue;
                    };
                    let point = spine.contact(i, at)?.0;
                    let normal = face.normal(face.geometry.surface.project(&point, None)?)?;
                    let along = spine.tangent(at);
                    let slant =
                        self.radius * normal.cross(along).length() / normal.dot(along).abs();
                    most = most.max(slant.max(reach * PIPE_MARGIN).min(reach));
                }
            }
            Ok(most)
        };
        let [before, after] = [past(low)?, past(high)?];
        let range = match spine.segment.closed {
            true => {
                let room = (span - (high - low)).max(0.);
                let share = match before + after > room {
                    true => room / (before + after),
                    false => 1.,
                };
                [low - before * share, high + after * share]
            }
            false => [(low - before).max(0.), (high + after).min(span)],
        };
        let shape = self.shape(&spine, vec![range])?;
        let (made_surface, rectangle) = match &shape {
            Shape::Rigid {
                surface, rectangle, ..
            } => (surface.clone(), *rectangle),
            Shape::Pipes(pipes) => {
                let [pipe] = pipes.as_slice() else {
                    return Err(Attempt::Failed(OpError::Invalid(
                        "an open round of more than one pipe",
                    )));
                };
                (pipe.surface.as_ref().clone(), pipe.sheet)
            }
        };
        let (made_sheet, _) =
            crate::face_on_domain(made_surface.clone(), true, rectangle, self.tolerance)?;
        let made_face = only(&made_sheet)?;
        // How far a cut may be from a pipe's surface beyond its bound from the pipe about its
        // path: the frame's share, which the sweep's circles are within.
        let frame_share = match (&shape, self.section) {
            (Shape::Pipes(_), Section::Circle) => self.tolerance * between::FIT_SHARE,
            _ => 0.,
        };
        // Where the round crosses `face` between `points`, as `face_face` traces it, the piece
        // nearer `near` on a closed curve, with its distance from the round and from `face`.
        let traced = |face: &Face<'_>, points: [Point3; 2], near: Point3| -> Result<Cut, Attempt> {
            let made = Face::of(&made_sheet, made_face)?;
            let segments = match golf_core::intersect::face_face(
                made.geometry,
                face.geometry.clone(),
                self.tolerance * between::FIT_SHARE,
            ) {
                Ok(Meeting::Segments(segments)) => segments,
                _ => return Err(lacking(UNCUT)),
            };
            let reach =
                self.tolerance + segments.iter().map(|s| s.error.bound()).fold(0., f64::max);
            let end_surface = face.geometry.surface;
            let prove = |segment: &golf_core::intersect::Segment, range: (f64, f64)| {
                let bound = self.made_bound(&shape, &made_surface, Some(&segment.pcurves[0]))?;
                let need = self.tolerance - frame_share;
                prove_cut(segment, range, &bound, end_surface, need)
            };
            let (runs, error) = cut(&segments, points, near, reach, self.to_body, prove)
                .map_err(Attempt::Failed)?
                .ok_or_else(|| lacking(UNCUT))?;
            Ok((runs, error + frame_share))
        };
        let mut cut_error = 0_f64;
        let mut ends = Vec::with_capacity(2);
        let mut round_sides = Vec::with_capacity(2);
        let mut across = Vec::with_capacity(2);
        let mut capped = Vec::new();
        for ((terminal, (us, end_face)), mode) in terminals.iter().zip(&found).zip(&modes) {
            let (runs, error) = match (terminal, end_face) {
                (Terminal::Joint(v, joint), _) => {
                    let points = [joint.foot(self.faces[0])?, joint.foot(self.faces[1])?];
                    if let Some((side, on)) = joint.side {
                        round_sides.push(((side, *v), self.body_point(on)));
                    }
                    match &joint.mitre {
                        Some(mitre) => {
                            // The curve is within the tolerance where it is within what the
                            // frame's share leaves of it.
                            let need = self.tolerance - frame_share;
                            let error = self.on_made(&shape, &made_surface, &mitre.curve, need)?
                                + frame_share;
                            if error.is_nan() || error > self.tolerance {
                                return Err(Attempt::Failed(OpError::Unsupported(
                                    "a fillet whose end cannot be bounded within the tolerance",
                                )));
                            }
                            let run = Run {
                                curve: Arc::new(SpaceCurve::free(
                                    mitre.curve.as_geometry().clone(),
                                    self.to_body.compose(mitre.curve.isometry)?,
                                )),
                                from: 0.,
                                to: mitre.curve.geometry.span(),
                                pcurve: None,
                                source: None,
                            };
                            match &mitre.cut {
                                Some((edge, cut_face, cut_points)) if *edge == self.key => {
                                    // This round runs on past the crossing to the side face it does
                                    // not touch, which cuts it. The face is carried on past its
                                    // edges: at concave edges the cut lies beyond them, and the
                                    // face takes it.
                                    let (sheet, _) = between::extended(part, *cut_face, reach)?;
                                    let face = Face::of(&sheet, only(&sheet)?)?;
                                    let (runs, cut_error) =
                                        traced(&face, *cut_points, cut_points[0])?;
                                    if cut_error.is_nan() || cut_error > self.tolerance {
                                        return Err(Attempt::Failed(OpError::Unsupported(
                                            "a fillet whose end cannot be bounded within the tolerance",
                                        )));
                                    }
                                    ends.push(End {
                                        vertex: *v,
                                        face: *cut_face,
                                        cut: runs
                                            .iter()
                                            .map(|(_, on_end)| on_end.clone())
                                            .collect(),
                                        stops: Vec::new(),
                                        tolerance: self.tolerance.max(cut_error),
                                    });
                                    let mut chain = vec![run];
                                    chain.extend(cut_on_made(&runs));
                                    (chain, error.max(cut_error))
                                }
                                _ => (vec![run], error),
                            }
                        }
                        None => {
                            let (arc, error) = match self.section {
                                Section::Circle => {
                                    self.joint_arc(&spine, &shape, joint.centre, points, us[0])?
                                }
                                Section::Flat => {
                                    self.flat_line(&shape, &made_surface, points, true)?
                                }
                            };
                            (vec![arc], error)
                        }
                    }
                }
                (Terminal::Cut(corner), Some((faces, near))) => {
                    let points = [0, 1].map(|i| spine.contact(i, us[i]).map(|(p, _)| p));
                    let points = [points[0].clone()?, points[1].clone()?];
                    if let Some(&k) = ledges.get(&corner.vertex) {
                        let cap = &faces[k];
                        let (runs, error) = traced(cap, points, *near)?;
                        if error.is_nan() || error > self.tolerance {
                            return Err(Attempt::Failed(OpError::Unsupported(
                                "a fillet whose end cannot be bounded within the tolerance",
                            )));
                        }
                        let here = self.body_point(*near);
                        let trace = crate::planar::segment(here, self.body_point(points[1 - k]))?;
                        let side = corner.sides[if k == 0 { 0 } else { corner.sides.len() - 1 }];
                        round_sides.push(((side, corner.vertex), self.body_point(points[k])));
                        ends.push(End {
                            vertex: corner.vertex,
                            face: self.faces[1 - k],
                            cut: vec![trace.clone()],
                            stops: Vec::new(),
                            tolerance: self.tolerance.max(error),
                        });
                        let mut cut = runs.iter().map(|(_, on)| on.clone()).collect::<Vec<_>>();
                        cut.push(trace);
                        ends.push(End {
                            vertex: corner.vertex,
                            face: corner.faces[k],
                            cut,
                            stops: Vec::new(),
                            tolerance: self.tolerance.max(error),
                        });
                        cut_error = cut_error.max(error);
                        across.push(cut_on_made(&runs));
                        continue;
                    }
                    // Where each edge between two faces round the vertex crosses the round, from
                    // where the first face's contact ends to where the second's does.
                    let mut stops = vec![points[0]];
                    for &side in &corner.sides[1..corner.sides.len() - 1] {
                        let at = self.edge_on_round(part, side, corner.vertex, &made_surface)?;
                        stops.push(at.ok_or_else(|| lacking(UNCUT))?);
                    }
                    stops.push(points[1]);
                    for (&side, &point) in corner.sides.iter().zip(&stops) {
                        round_sides.push(((side, corner.vertex), self.body_point(point)));
                    }
                    let square = match (&shape, faces.as_slice(), self.section) {
                        (_, [face], Section::Flat) => {
                            self.flat_end(&shape, &made_surface, face, points)?
                        }
                        (Shape::Pipes(pipes), [face], Section::Circle) => {
                            self.square_end(&pipes[0], face, points)?
                        }
                        (Shape::Rigid { .. }, [face], Section::Circle) => {
                            self.meridian_end(&spine, face, points)?
                        }
                        _ => None,
                    };
                    let cuts = match square {
                        Some(square) => vec![square],
                        None => faces
                            .iter()
                            .zip(stops.windows(2))
                            .map(|(face, pair)| traced(face, [pair[0], pair[1]], *near))
                            .collect::<Result<Vec<_>, _>>()?,
                    };
                    let mut on_made = Vec::new();
                    let mut most = 0_f64;
                    for (&face, (runs, error)) in corner.faces.iter().zip(&cuts) {
                        if error.is_nan() || *error > self.tolerance {
                            return Err(Attempt::Failed(OpError::Unsupported(
                                "a fillet whose end cannot be bounded within the tolerance",
                            )));
                        }
                        ends.push(End {
                            vertex: corner.vertex,
                            face,
                            cut: runs.iter().map(|(_, on_end)| on_end.clone()).collect(),
                            stops: Vec::new(),
                            tolerance: self.tolerance.max(*error),
                        });
                        on_made.extend(cut_on_made(runs));
                        most = most.max(*error);
                    }
                    (on_made, most)
                }
                (Terminal::Smooth(end), Some((faces, near))) => {
                    let points = [0, 1].map(|i| spine.contact(i, us[i]).map(|(p, _)| p));
                    let points = [points[0].clone()?, points[1].clone()?];
                    let bounded = |error: f64| match error.is_nan() || error > self.tolerance {
                        true => Err(Attempt::Failed(OpError::Unsupported(SMOOTH_UNBOUNDED))),
                        false => Ok(error),
                    };
                    match mode {
                        Some(SmoothMode::Capped(c)) => {
                            let (sheet, plane) = &caps[*c];
                            let cap = Face::of(sheet, only(sheet)?)?;
                            let square = match (&shape, self.section) {
                                (_, Section::Flat) => {
                                    self.flat_end(&shape, &made_surface, &cap, points)?
                                }
                                (Shape::Pipes(pipes), Section::Circle) => {
                                    self.square_end(&pipes[0], &cap, points)?
                                }
                                (Shape::Rigid { .. }, Section::Circle) => {
                                    self.meridian_end(&spine, &cap, points)?
                                }
                            };
                            let (runs, error) = match square {
                                Some(square) => square,
                                None => traced(&cap, points, *near)?,
                            };
                            let error = bounded(error)?;
                            let here =
                                self.to_body.inverse()? * part.vertex(end.vertex)?.point_local();
                            // Where the plane meets each of the edge's faces, from the vertex to
                            // the contact's end.
                            let mut traces = Vec::with_capacity(2);
                            for (i, &point) in points.iter().enumerate() {
                                let face = Face::of(part, self.faces[i])?;
                                // A line between the two points that lies on a plane, cylinder or
                                // cone at its middle too lies on it all the way.
                                let surface = part.face_record(self.faces[i])?.surface_local();
                                let ruled = matches!(
                                    surface.as_geometry(),
                                    Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_)
                                );
                                let middle = self.body_point((here + point) / 2.);
                                let size = rounding::size_of([here, point]);
                                let flat = ruled
                                    && surface.project(&middle, None).is_ok_and(|uv| {
                                        (surface.point(uv) - middle).length() <= rounding::of(size)
                                    });
                                let trace = match flat {
                                    true => {
                                        vec![crate::planar::segment(
                                            self.body_point(here),
                                            self.body_point(point),
                                        )?]
                                    }
                                    false => {
                                        let (on, trace_error) =
                                            self.plane_meets(&cap, &face, plane, [here, point])?;
                                        bounded(trace_error)?;
                                        on
                                    }
                                };
                                // Where the plane holds the smooth edge, the trace is its part
                                // past the contact: the edge ends at the contact, and that part
                                // bounds the third face instead.
                                let side = part.edge_record(end.sides[i])?.owned_curve_local();
                                let on_side = trace.iter().all(|run| {
                                    [run.start(), run.middle(), run.end()].into_iter().all(|p| {
                                        side.project(&p, None).is_ok_and(|t| {
                                            (side.point(t) - p).length() <= self.tolerance
                                        })
                                    })
                                });
                                let face = match i == end.smooth && on_side {
                                    true => {
                                        round_sides.push((
                                            (end.sides[i], end.vertex),
                                            self.body_point(point),
                                        ));
                                        end.face
                                    }
                                    false => self.faces[i],
                                };
                                ends.push(End {
                                    vertex: end.vertex,
                                    face,
                                    cut: trace.clone(),
                                    stops: Vec::new(),
                                    tolerance: self.tolerance.max(error),
                                });
                                traces.push(trace);
                            }
                            // The cap: along the round's cut, back along the second face's trace
                            // and on along the first's.
                            let mut around = runs
                                .iter()
                                .map(|(_, on)| Run {
                                    pcurve: None,
                                    ..on.clone()
                                })
                                .collect::<Vec<_>>();
                            around = starting_at(&around, self.body_point(points[0]));
                            around.extend(starting_at(&traces[1], self.body_point(points[1])));
                            around.extend(starting_at(&traces[0], self.body_point(here)));
                            let surface = Arc::new(plane.moved(self.to_body)?);
                            let ahead = self.edge_ahead(part, end.vertex)?;
                            let middle = (points[0] + points[1] + here) / 3.;
                            let same = orient::same_sense(
                                &surface,
                                self.body_point(middle),
                                self.body_vector(ahead),
                            )
                            .map_err(OpError::from)?;
                            let normal = (around[0].end() - around[0].start())
                                .cross(self.body_point(here) - around[0].start());
                            let around = match normal.dot(self.body_vector(ahead)) > 0. {
                                true => around,
                                false => around.iter().rev().map(Run::reversed).collect(),
                            };
                            capped.push(NewFace {
                                surface,
                                same,
                                loops: vec![around],
                            });
                            (cut_on_made(&runs), error)
                        }
                        _ => {
                            for (side, point) in end.sides.into_iter().zip(points) {
                                round_sides.push(((side, end.vertex), self.body_point(point)));
                            }
                            let (runs, error) = traced(&faces[0], points, *near)?;
                            let error = bounded(error)?;
                            ends.push(End {
                                vertex: end.vertex,
                                face: end.face,
                                cut: runs.iter().map(|(_, on_end)| on_end.clone()).collect(),
                                stops: Vec::new(),
                                tolerance: self.tolerance.max(error),
                            });
                            (cut_on_made(&runs), error)
                        }
                    }
                }
                (Terminal::Open(end), _) => {
                    let points = [0, 1].map(|i| spine.contact(i, us[i]).map(|(p, _)| p));
                    let points = [points[0].clone()?, points[1].clone()?];
                    for (side, point) in end.sides.into_iter().zip(points) {
                        round_sides.push(((side, end.vertex), self.body_point(point)));
                    }
                    // The line between the contacts' ends in the round's parameters: on the round
                    // exactly.
                    let [a, b] = points.map(|p| made_surface.project(&p, None));
                    let (a, b) = (a.map_err(OpError::from)?.0, b.map_err(OpError::from)?.0);
                    let (line, placement) =
                        golf_core::geometry::Line::between(&a, &b).map_err(OpError::from)?;
                    let length = line.length();
                    let pcurve = Pcurve::new(Curve::Line(line), Rigid::new(placement)?);
                    let on = Arc::new(made_surface.moved(self.to_body)?);
                    let curve = SpaceCurve::on_surface(on, pcurve).map_err(OpError::from)?;
                    let run = Run {
                        curve: Arc::new(curve),
                        from: 0.,
                        to: length,
                        pcurve: None,
                        source: None,
                    };
                    (vec![run], 0.)
                }
                (Terminal::Cut(_) | Terminal::Smooth(_), None) => {
                    return Err(Attempt::Failed(OpError::Invalid(
                        "a round's end with no end face",
                    )));
                }
            };
            cut_error = cut_error.max(error);
            across.push(runs);
        }
        let [across_first, across_last] = [across[0].clone(), across[1].clone()];
        let (contacts, error, surface) = match &shape {
            Shape::Rigid {
                surface, contacts, ..
            } => {
                let runs = (0..2)
                    .map(|i| self.contact_run(&spine, &contacts[i], [us_first[i], us_last[i]]))
                    .collect::<Result<Vec<_>, OpError>>()?;
                let error = contacts.iter().map(|c| c.error).fold(0., f64::max);
                (
                    [runs[0].clone(), runs[1].clone()],
                    error,
                    Arc::new(surface.moved(self.to_body)?),
                )
            }
            Shape::Pipes(pipes) => {
                let pipe = &pipes[0];
                let length = pipe.to - pipe.from;
                let runs = (0..2)
                    .map(|i| {
                        let contact = &pipe.contacts[i];
                        let curve = Arc::new(SpaceCurve::free(
                            contact.curve.as_geometry().clone(),
                            self.to_body.compose(contact.curve.isometry)?,
                        ));
                        Ok(Run {
                            curve,
                            from: contact.at(us_first[i] - pipe.from, length),
                            to: contact.at(us_last[i] - pipe.from, length),
                            pcurve: pipe.pcurves[i].clone().map(Arc::new),
                            source: None,
                        })
                    })
                    .collect::<Result<Vec<_>, OpError>>()?;
                let surface = Arc::new(pipe.surface.moved(self.to_body)?);
                ([runs[0].clone(), runs[1].clone()], pipe.error, surface)
            }
        };
        let face = self.panel_on(
            surface,
            &contacts,
            &[across_first, across_last],
            &spine,
            (low + high) / 2.,
        )?;
        let [a, b] = contacts;
        let mut contacts = [vec![a], vec![b]];
        let mut made = vec![face];
        made.extend(capped);
        let tolerance = self.tolerance.max(error).max(cut_error);
        // Each seam at an end is shortened to where the contact or cut on its face crosses it.
        for terminal in terminals {
            let (vertex, seams) = match terminal {
                Terminal::Cut(corner) => (corner.vertex, &corner.seams),
                Terminal::Smooth(end) => (end.vertex, &end.seams),
                _ => continue,
            };
            let near = part.vertex(vertex)?.point_local();
            for &(seam, face) in seams {
                let seam_edge = part.edge_record(seam)?;
                let crossing = match self.faces.iter().position(|&f| f == face) {
                    Some(k) => {
                        let crossing = seam_crossing(&contacts[k], seam_edge, near, tolerance)?;
                        cut_at(std::slice::from_mut(&mut contacts[k]), crossing, tolerance)?;
                        crossing
                    }
                    None => {
                        let end = ends
                            .iter_mut()
                            .find(|end| end.vertex == vertex && end.face == face)
                            .ok_or(OpError::Invalid(
                                "a seam on a face no end of the round cuts",
                            ))?;
                        let crossing = seam_crossing(&end.cut, seam_edge, near, tolerance)?;
                        cut_at(std::slice::from_mut(&mut end.cut), crossing, tolerance)?;
                        end.stops.push(crossing);
                        crossing
                    }
                };
                for face in &mut made {
                    cut_at(&mut face.loops, crossing, tolerance)?;
                }
                round_sides.push(((seam, vertex), crossing));
            }
        }
        Ok(Round {
            edge: self.key,
            faces: self.faces,
            contacts,
            ends,
            sides: round_sides,
            kept_vertices: ledges.into_keys().collect(),
            made,
            tolerance,
        })
    }

    /// The spine's `u` at which the contact on face `i` crosses edge `e` of that face: secant
    /// steps from the `u` nearest `near` on its distance from the edge across it in the face.
    /// `None` where the steps leave the spine.
    fn contact_meets_edge(
        &self,
        part: &Part,
        spine: &Spine<'_>,
        i: usize,
        e: EdgeKey,
        near: Point3,
    ) -> Result<Option<f64>, OpError> {
        let curve = part.edge_record(e)?.owned_curve_local();
        let to_part = self.to_body.inverse()?;
        let face = spine.face(i);
        let off = |u: f64| -> Result<f64, OpError> {
            let p = spine.contact(i, u)?.0;
            let t = curve.project(&(self.to_body * p), None)?;
            let q = to_part * curve.point(t);
            let along = to_part.rotation() * curve.tangent(t);
            let normal = face.normal(face.geometry.surface.project(&q, None)?)?;
            Ok((p - q).dot(normal.cross(along).normalize_or_zero()))
        };
        secant_on_spine(spine, off, near, self.radius, self.tolerance)
    }

    /// The unit direction from vertex `v` along the edge, in the part's frame.
    fn edge_ahead(&self, part: &Part, v: VertexKey) -> Result<Vector3, OpError> {
        let rec = part.edge_record(self.key)?;
        let (from, to) = rec.range();
        let (at, way) = match rec.ends()[0] == v {
            true => (from, 1.),
            false => (to, -1.),
        };
        let tangent = self.to_body.inverse()?.rotation() * rec.curve_local().tangent(at) * way;
        tangent
            .try_normalize_over(rounding::of(1.))
            .ok_or(OpError::Invalid(between::TANGENT))
    }

    /// The plane through vertex `v` square to the edge, as a sheet of one face large enough to
    /// hold the round's end, and as a surface, in the part's frame.
    fn square_plane(
        &self,
        part: &Part,
        v: VertexKey,
        spine: &Spine<'_>,
        at: f64,
    ) -> Result<(Part, Placed<Surface>), OpError> {
        let ahead = self.edge_ahead(part, v)?;
        let here = self.to_body.inverse()? * part.vertex(v)?.point_local();
        let rotation = golf_spaces::Rotation3::from_rotation_arc(Vector3::Z, ahead);
        let plane = Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            Rigid::new(Isometry3::from_parts(here, rotation))?,
        );
        let half = 4. * self.radius + (spine.point(at) - here).length();
        let (sheet, _) = crate::face_on_domain(
            plane.clone(),
            true,
            [-half, -half, half, half],
            self.tolerance,
        )?;
        Ok((sheet, plane))
    }

    /// Where `cap`, on `plane`, meets `face` between `points`, in the part's frame, as runs in the
    /// body's frame with their pcurves on the face, and how far they are from both.
    fn plane_meets(
        &self,
        cap: &Face<'_>,
        face: &Face<'_>,
        plane: &Placed<Surface>,
        points: [Point3; 2],
    ) -> Result<(Vec<Run>, f64), OpError> {
        let segments = match golf_core::intersect::face_face(
            cap.geometry.clone(),
            face.geometry.clone(),
            self.tolerance * between::FIT_SHARE,
        ) {
            Ok(Meeting::Segments(segments)) => segments,
            _ => return Err(OpError::Unsupported(UNCUT)),
        };
        let reach = self.tolerance + segments.iter().map(|s| s.error.bound()).fold(0., f64::max);
        let bound = SurfaceBound::implicit(&plane.borrowed())?.ok_or(UNBOUNDED)?;
        let prove = |segment: &golf_core::intersect::Segment, range: (f64, f64)| {
            prove_cut(
                segment,
                range,
                &bound,
                face.geometry.surface,
                self.tolerance,
            )
        };
        let (runs, error) = cut(&segments, points, points[1], reach, self.to_body, prove)?
            .ok_or(OpError::Unsupported(UNCUT))?;
        Ok((
            runs.into_iter().map(|(_, on_face)| on_face).collect(),
            error,
        ))
    }

    /// Where edge `e`, from vertex `v`, crosses `round`, in the part's frame: secant steps along
    /// the edge from `v` on its distance from the round along the round's normal. `None` where
    /// the steps leave the edge.
    fn edge_on_round(
        &self,
        part: &Part,
        e: EdgeKey,
        v: VertexKey,
        round: &Placed<Surface>,
    ) -> Result<Option<Point3>, OpError> {
        let rec = part.edge_record(e)?;
        let curve = rec.curve_local();
        let to_part = self.to_body.inverse()?;
        let (from, to) = rec.range();
        let (start, way) = match rec.ends()[0] == v {
            true => (from.0, 1.),
            false => (to.0, -1.),
        };
        let on = |t: f64| to_part * curve.point(Umm(t));
        let off = |t: f64| -> Result<f64, OpError> {
            let p = on(t);
            let uv = round.project(&p, None)?;
            let normal = round.outward_normal(uv, true).ok_or(UNSOLVED)?;
            Ok((p - round.point(uv)).dot(normal))
        };
        let speed = curve.tangent(Umm(start)).length();
        if speed.is_nan() || speed <= 0. {
            return Err(UNSOLVED);
        }
        let size = rounding::size_of([on(start)]) + self.radius;
        let stop = rounding::stop(self.tolerance, size) / speed;
        let (low, high) = (from.0.min(to.0), from.0.max(to.0));
        let (mut t0, mut g0) = (start, off(start)?);
        let mut t1 = start + way * self.radius * FIRST_STEP / speed;
        let mut g1 = off(t1)?;
        for _ in 0..SOLVE_STEPS {
            if g1 == g0 {
                break;
            }
            let t2 = t1 - g1 * (t1 - t0) / (g1 - g0);
            if !(low..=high).contains(&t2) {
                return Ok(None);
            }
            (t0, g0) = (t1, g1);
            t1 = t2;
            g1 = off(t1)?;
            if (t1 - t0).abs() <= stop {
                return match g1.abs() <= self.tolerance {
                    true => Ok(Some(on(t1))),
                    false => Err(UNSOLVED),
                };
            }
        }
        Err(UNSOLVED)
    }

    /// The arc of the ball centred at `centre`, the joint of two rounds, between where it touches
    /// the faces, `points`, in the body's frame, and how far it is from the round of `shape`
    /// along `spine`, whose `u` at the joint is `u`. The round holds the circle of the ball about
    /// its path at each point of the path, so the arc is within the gap between `centre` and the
    /// path's nearest point, plus the radius times `√2` times the sine of the angle between the
    /// arc's normal and the path's direction there, plus how far its feet are from the radius.
    fn joint_arc(
        &self,
        spine: &Spine<'_>,
        shape: &Shape,
        centre: Point3,
        points: [Point3; 2],
        u: f64,
    ) -> Result<(Run, f64), OpError> {
        let [a, b] = points.map(|p| (p - centre).normalize_or_zero());
        let fold = OpError::Invalid("a round whose faces fold back");
        let bisector = (a + b)
            .try_normalize_over(rounding::of(1.))
            .ok_or(fold.clone())?;
        let normal = a
            .cross(b)
            .try_normalize_over(rounding::of(1.))
            .ok_or(fold)?;
        let near = centre + bisector * self.radius;
        let (path_point, path_way, share) = match shape {
            Shape::Pipes(pipes) => {
                let pipe = &pipes[0];
                let path = pipe.path.as_ref().ok_or(UNBOUNDED)?;
                let local = path.isometry.inverse_transform_point(centre);
                let v = path.geometry.project(&local, Some(Umm(u - pipe.from)), 0.);
                (
                    path.isometry * path.geometry.point(v),
                    path.isometry.rotation() * path.geometry.tangent(v),
                    self.tolerance * between::FIT_SHARE,
                )
            }
            Shape::Rigid { .. } => match &spine.segment.curve {
                Curve::Line(_) => {
                    let start = spine.point(0.);
                    let way = (spine.point(spine.span()) - start).normalize_or_zero();
                    (start + way * (centre - start).dot(way), way, 0.)
                }
                Curve::Circle(circle) => {
                    let isometry = spine.segment.isometry;
                    let middle = isometry * Point3::ZERO;
                    let axis = isometry.rotation() * Vector3::Z;
                    let e = centre - middle;
                    let radial = (e - axis * e.dot(axis))
                        .try_normalize_over(rounding::of(rounding::size_of([centre, middle])))
                        .ok_or(OpError::Unsupported(
                            "a fillet whose contact is on its spine's axis",
                        ))?;
                    (middle + radial * circle.radius(), axis.cross(radial), 0.)
                }
                _ => {
                    return Err(OpError::Invalid(
                        "a rigid round along a spine of no fixed section",
                    ));
                }
            },
        };
        let way = path_way.normalize_or_zero();
        // The arc is the ball's circle only as far as its feet are at the radius from its centre.
        let off_radius = points
            .iter()
            .map(|p| ((p - centre).length() - self.radius).abs())
            .fold(0., f64::max);
        let error = (centre - path_point).length()
            + off_radius
            + core::f64::consts::SQRT_2 * self.radius * normal.cross(way).length()
            + share
            + rounding::of(rounding::size_of([centre, path_point]) + self.radius);
        if error.is_nan() || error > self.tolerance {
            return Err(OpError::Unsupported(
                "a fillet whose end cannot be bounded within the tolerance",
            ));
        }
        let [a, near, b] = [points[0], near, points[1]].map(|p| self.body_point(p));
        let (circle, isometry) = Circle::through(&a, &near, &b)?;
        let span = circle.span();
        Ok((
            Run {
                curve: Arc::new(SpaceCurve::free(
                    Curve::Circle(circle),
                    Rigid::new(isometry)?,
                )),
                from: 0.,
                to: span,
                pcurve: None,
                source: None,
            },
            error,
        ))
    }

    /// Where `pipe` crosses an end face that is a plane square to its path, through the path's
    /// point there: the arc of the pipe's circle in that plane between `points`, the ends of the
    /// contacts, on the round and on the end face, and how far it is from both. `None` for any
    /// other end face.
    fn square_end(
        &self,
        pipe: &Pipe,
        face: &Face<'_>,
        points: [Point3; 2],
    ) -> Result<Option<Cut>, OpError> {
        let placed = &face.geometry.surface;
        if !matches!(placed.geometry.as_ref(), Surface::Plane(_)) {
            return Ok(None);
        }
        let normal = placed.isometry.rotation() * Vector3::Z;
        let origin = placed.isometry * Point3::ZERO;
        let path = pipe.path.as_ref().ok_or(UNBOUNDED)?;
        let middle = path
            .isometry
            .inverse_transform_point((points[0] + points[1]) / 2.);
        let v = path.geometry.project(&middle, None, 0.);
        let centre = path.isometry * path.geometry.point(v);
        let tangent = (path.isometry.rotation() * path.geometry.tangent(v)).normalize_or_zero();
        let square = normal.cross(tangent).length() <= self.tolerance / self.radius
            && (centre - origin).dot(normal).abs() <= self.tolerance;
        if !square {
            return Ok(None);
        }
        let bisector = ((points[0] - centre).normalize_or_zero()
            + (points[1] - centre).normalize_or_zero())
        .try_normalize_over(rounding::of(1.))
        .ok_or(OpError::Invalid("a round whose faces fold back"))?;
        let near = centre + bisector * self.radius;
        let [a, near, b] = [points[0], near, points[1]].map(|p| self.body_point(p));
        let (circle, isometry) = Circle::through(&a, &near, &b)?;
        let span = circle.span();
        let run = Run {
            curve: Arc::new(SpaceCurve::free(
                Curve::Circle(circle),
                Rigid::new(isometry)?,
            )),
            from: 0.,
            to: span,
            pcurve: None,
            source: None,
        };
        // The arc is in the plane of the pipe's circle, through the contacts' ends.
        let error = points
            .iter()
            .map(|p| ((p - centre).length() - self.radius).abs())
            .fold(0., f64::max)
            + self.tolerance * between::FIT_SHARE
            + rounding::of(rounding::size_of([centre]) + self.radius);
        Ok(Some((vec![(run.clone(), run)], error)))
    }

    /// Where a round turned about a circular spine crosses an end face that is a plane through
    /// the spine's axis to rounding: the round's circle about the spine's point in that plane,
    /// between `points`, the ends of the contacts, which is on the round, and how far it may be
    /// from the round and the plane. `None` for any other spine or end face.
    fn meridian_end(
        &self,
        spine: &Spine<'_>,
        face: &Face<'_>,
        points: [Point3; 2],
    ) -> Result<Option<Cut>, OpError> {
        let Curve::Circle(circle) = &spine.segment.curve else {
            return Ok(None);
        };
        let placed = &face.geometry.surface;
        if !matches!(placed.geometry.as_ref(), Surface::Plane(_)) {
            return Ok(None);
        }
        let normal = placed.isometry.rotation() * Vector3::Z;
        let origin = placed.isometry * Point3::ZERO;
        let middle = spine.segment.isometry * Point3::ZERO;
        let axis = spine.segment.isometry.rotation() * Vector3::Z;
        let big = circle.radius();
        // The plane holds the axis to rounding, and what rounding leaves is added to the error;
        // any other plane is cut as `face_face` traces it.
        let size = rounding::size_of([middle, origin]) + big + self.radius;
        let tilt = normal.dot(axis).abs();
        let apart = (middle - origin).dot(normal).abs();
        if tilt > rounding::of(1.) || apart > rounding::of(size) {
            return Ok(None);
        }
        // The spine's point in the plane on the contacts' side of the axis.
        let between = (points[0] + points[1]) / 2. - middle;
        let radial = (between - axis * between.dot(axis) - normal * between.dot(normal))
            .try_normalize_over(rounding::of(rounding::size_of([middle]) + big))
            .ok_or(OpError::Unsupported(
                "a fillet whose contact is on its spine's axis",
            ))?;
        let centre = middle + radial * big;
        let error = points
            .iter()
            .map(|p| ((p - centre).length() - self.radius).abs())
            .fold(0., f64::max)
            + apart
            + tilt * (big + self.radius)
            + rounding::of(size);
        let bisector = ((points[0] - centre).normalize_or_zero()
            + (points[1] - centre).normalize_or_zero())
        .try_normalize_over(rounding::of(1.))
        .ok_or(OpError::Invalid("a round whose faces fold back"))?;
        let near = centre + bisector * self.radius;
        let [a, near, b] = [points[0], near, points[1]].map(|p| self.body_point(p));
        let (circle, isometry) = Circle::through(&a, &near, &b)?;
        let span = circle.span();
        let run = Run {
            curve: Arc::new(SpaceCurve::free(
                Curve::Circle(circle),
                Rigid::new(isometry)?,
            )),
            from: 0.,
            to: span,
            pcurve: None,
            source: None,
        };
        Ok(Some((vec![(run.clone(), run)], error)))
    }

    /// How far `curve`, a polynomial spline in the part's frame, may be from the round `bound`
    /// bounds: each Bézier piece halved until it is within `need`.
    fn on_round(
        &self,
        bound: &SurfaceBound<'_>,
        curve: &Placed<Curve<Vector3>>,
        need: f64,
    ) -> Result<f64, OpError> {
        if let Some(error) = bound.ellipse_error(curve)? {
            return Ok(error);
        }
        let Curve::Nurbs(nurbs) = curve.as_geometry() else {
            return Err(UNBOUNDED);
        };
        if nurbs.spline().is_rational() {
            return Err(UNBOUNDED);
        }
        nurbs
            .spline()
            .bezier_segments()
            .iter()
            .try_fold(0_f64, |most, piece| {
                let points = piece
                    .points
                    .iter()
                    .map(|h| curve.isometry * h.point())
                    .collect::<Vec<_>>();
                Ok(most.max(bound.error(&points, piece.domain, need)?))
            })
    }

    fn body_point(&self, p: Point3) -> Point3 {
        self.to_body * p
    }

    fn body_vector(&self, v: Vector3) -> Vector3 {
        self.to_body.rotation() * v
    }

    /// The piece of the spine of `sides` that holds the centre of the ball at the edge's middle,
    /// and the spine's `u` nearest that centre.
    fn spine<'a>(&self, sides: &'a [Face<'a>; 2]) -> Result<(Spine<'a>, f64), OpError> {
        let pieces = between::spine(sides, self.distances, self.tolerance)?;
        let centre = ball_centre(
            [&sides[0], &sides[1]],
            self.distances,
            (self.middle, self.tangent),
            None,
            self.tolerance,
        )?;
        let mut best: Option<(f64, f64, usize)> = None;
        for (k, piece) in pieces.iter().enumerate() {
            let curve = SpaceCurve::free(piece.segment.curve.clone(), piece.segment.isometry);
            let u = curve.project(&centre, None)?;
            let gap = (curve.point(u) - centre).length();
            let reach = self.tolerance + piece.segment.error.bound();
            if gap <= reach && best.is_none_or(|(g, _, _)| gap < g) {
                best = Some((gap, u.0, k));
            }
        }
        let (_, u, k) = best.ok_or(OpError::Invalid(between::UNREACHED))?;
        let spine = pieces
            .into_iter()
            .nth(k)
            .ok_or(OpError::Invalid(between::UNREACHED))?;
        Ok((spine, u))
    }

    /// The blend's surface along `spine`: for a round a cylinder or turned surface, for a chamfer a
    /// plane, cone or cylinder, where its contacts keep their place about a line or circle;
    /// otherwise pipes, or strips between the contacts, over `ranges` of the spine's `u`.
    fn shape(&self, spine: &Spine<'_>, ranges: Vec<[f64; 2]>) -> Result<Shape, OpError> {
        let rigid = match &spine.segment.curve {
            Curve::Line(_) => between::straight(
                spine,
                self.radius,
                self.section,
                between::SectionArc::Short,
                self.tolerance,
            )?,
            Curve::Circle(circle) => between::turned(
                spine,
                circle,
                self.radius,
                self.section,
                between::SectionArc::Short,
                self.tolerance,
            )?,
            _ => None,
        };
        if let Some(fillet) = rigid {
            let rectangle = match fillet.bounds {
                Bounds::Rectangle(rectangle) => rectangle,
                // The square of the plane's parameters about the axis that holds the annulus.
                Bounds::Annulus {
                    radii: [_, outer], ..
                } => [-outer, -outer, outer, outer],
            };
            return Ok(Shape::Rigid {
                surface: fillet.surface,
                rectangle,
                contacts: Box::new([exact_contact(spine, 0)?, exact_contact(spine, 1)?]),
            });
        }
        ranges
            .into_iter()
            .map(|range| match self.section {
                Section::Circle => self.pipe(spine, range),
                Section::Flat => {
                    let strip = strip(spine, range, self.tolerance)?;
                    let [from, to] = range;
                    let error = strip.contacts.iter().map(|c| c.error).fold(0., f64::max);
                    Ok(Pipe {
                        surface: Arc::new(strip.surface),
                        from,
                        to,
                        sheet: strip.rectangle,
                        contacts: strip.contacts,
                        pcurves: strip.pcurves,
                        path: None,
                        error,
                    })
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Shape::Pipes)
    }

    /// The pipe about `spine` from `from` to `to`, with its seam opposite the round's arc, and
    /// the curves where it touches each face, whose distance from the pipe is proven.
    fn pipe(&self, spine: &Spine<'_>, [from, to]: [f64; 2]) -> Result<Pipe, OpError> {
        let r = self.radius;
        let share = self.tolerance * between::FIT_SHARE;
        let length = to - from;
        let path = centre_path(spine, [from, to], share)?;
        let bisector = self.bisector(spine, from)?;
        let options = FrameOptions {
            profile_radius: r,
            tolerance: share,
            ..FrameOptions::default()
        };
        let along = Placed::new(Curve::Nurbs((*path.geometry).clone()), path.isometry);
        let frame = golf_surfacing::rotation_minimizing_frame(along, -bisector, &options)?;
        let profile = Pcurve::new(Curve::Circle(Circle::new(r, TAU * r)?), Rigid::IDENTITY);
        let sweep =
            Sweep::new(profile, Arc::new(frame), [Umm(0.), Umm(length)]).map_err(|e| match e {
                GeometryError::SweepRegularity => OpError::Unsupported(
                    "a fillet whose radius is not below its spine's radius of curvature",
                ),
                e => e.into(),
            })?;
        let surface = Arc::new(Placed::new(Surface::from(sweep), Rigid::IDENTITY));
        let fitted = fit_contacts(spine, &path, [from, to], Some(r), self.tolerance)?;
        let margin = TAU * r * SEAM_MARGIN;
        let error = fitted.error;
        Ok(Pipe {
            surface,
            from,
            to,
            sheet: [margin, 0., TAU * r - margin, length],
            contacts: fitted.contacts.map(|curve| between::Contact {
                curve,
                range: (0., length),
                error,
            }),
            pcurves: fitted.pcurves.map(Some),
            path: Some(path),
            error,
        })
    }

    /// The unit direction from the spine's point at `u` half way between where the ball there
    /// touches the two faces.
    fn bisector(&self, spine: &Spine<'_>, u: f64) -> Result<Vector3, OpError> {
        let centre = spine.point(u);
        let [a, b] = [spine.contact(0, u)?.0, spine.contact(1, u)?.0];
        let bisector = (a - centre).normalize_or_zero() + (b - centre).normalize_or_zero();
        bisector
            .try_normalize_over(rounding::of(1.))
            .ok_or(OpError::Invalid("a round whose faces fold back"))
    }

    /// A point of the blend at the spine's `u`, half way between the contacts, and the blend's
    /// outward normal there, in the part's frame.
    fn out(&self, spine: &Spine<'_>, u: f64) -> Result<(Point3, Vector3), OpError> {
        if self.section == Section::Flat {
            let centre = spine.point(u);
            let [a, b] = [spine.contact(0, u)?.0, spine.contact(1, u)?.0];
            let middle = (a + b) / 2.;
            let chord = b - a;
            let off = middle - centre;
            let size = rounding::size_of([centre]) + self.radius;
            let away = (off - chord * (off.dot(chord) / chord.length_squared()))
                .try_normalize_over(rounding::of(size))
                .ok_or(OpError::Invalid("a round whose faces fold back"))?;
            return Ok((
                self.body_point(middle),
                match self.convex {
                    true => away,
                    false => -away,
                },
            ));
        }
        let bisector = self.bisector(spine, u)?;
        let point = spine.point(u) + bisector * self.radius;
        Ok((
            self.body_point(point),
            match self.convex {
                true => bisector,
                false => -bisector,
            },
        ))
    }

    /// The run along `contact`, a line or circle, from the spine's `u` of `range[0]` to
    /// `range[1]`, in the body's frame; its exact pcurve on the face is found from its kind.
    fn contact_run(
        &self,
        spine: &Spine<'_>,
        contact: &between::Contact,
        range: [f64; 2],
    ) -> Result<Run, OpError> {
        let span = spine.span();
        let [from, to] = range.map(|u| contact.at(u, span));
        // A run along a circle starts at the circle's start, where its range may come round.
        let (geometry, placement, from, to) = match contact.curve.as_geometry() {
            Curve::Circle(circle) => {
                let way = circle.arc().signum();
                let turn =
                    golf_spaces::Rotation3::from_rotation_z(way * from.min(to) / circle.radius());
                let turned = contact
                    .curve
                    .isometry
                    .compose(Rigid::new(Isometry3::from_parts(Vector3::ZERO, turn))?)?;
                let length = (to - from).abs();
                let circle = Circle::new(circle.radius(), way * circle.span().max(length))?;
                let [from, to] = match from <= to {
                    true => [0., length],
                    false => [length, 0.],
                };
                (Curve::Circle(circle), turned, from, to)
            }
            geometry => (geometry.clone(), contact.curve.isometry, from, to),
        };
        Ok(Run {
            curve: Arc::new(SpaceCurve::free(geometry, self.to_body.compose(placement)?)),
            from,
            to,
            pcurve: None,
            source: None,
        })
    }

    /// The runs along `pipe`'s contacts over the whole pipe, in the body's frame, with their
    /// pcurves on the faces.
    fn pipe_runs(&self, pipe: &Pipe) -> Result<[Run; 2], OpError> {
        let run = |i: usize| -> Result<Run, OpError> {
            let contact = &pipe.contacts[i];
            Ok(Run {
                curve: Arc::new(SpaceCurve::free(
                    contact.curve.as_geometry().clone(),
                    self.to_body.compose(contact.curve.isometry)?,
                )),
                from: contact.range.0,
                to: contact.range.1,
                pcurve: pipe.pcurves[i].clone().map(Arc::new),
                source: None,
            })
        };
        Ok([run(0)?, run(1)?])
    }

    /// The blend's section across `pipe` at `v` of its length, in the body's frame: the arc of the
    /// ball at the spine's `u` there for a round; for a chamfer, the line between the ends of the
    /// strip's contacts there, which is the strip's ruling.
    fn across(&self, spine: &Spine<'_>, pipe: &Pipe, v: f64) -> Result<Run, OpError> {
        match self.section {
            Section::Circle => self.arc(spine, pipe.from + v),
            Section::Flat => {
                let length = pipe.to - pipe.from;
                let [a, b] = pipe.contacts.each_ref().map(|c| {
                    let at = Umm(c.at(v, length));
                    self.body_point(c.curve.isometry * c.curve.geometry.point(at))
                });
                crate::planar::segment(a, b)
            }
        }
    }

    /// The bound on how far a curve may be from the blend's surface `made`, of `shape`: from the
    /// surface's implicit form for a rigid shape, the pipe about its path for a round, and for a
    /// chamfer's strip from `pcurve`, the curve's on the strip sharing its `u`.
    fn made_bound<'s>(
        &self,
        shape: &'s Shape,
        made: &'s Placed<Surface>,
        pcurve: Option<&'s Pcurve>,
    ) -> Result<SurfaceBound<'s>, OpError> {
        Ok(match (shape, self.section) {
            (Shape::Rigid { .. }, _) => {
                SurfaceBound::implicit(&made.borrowed())?.ok_or(UNBOUNDED)?
            }
            (Shape::Pipes(pipes), Section::Circle) => {
                let path = pipes[0].path.as_ref().ok_or(UNBOUNDED)?;
                SurfaceBound::Pipe {
                    path,
                    radius: self.radius,
                }
            }
            (Shape::Pipes(_), Section::Flat) => {
                SurfaceBound::new(made.borrowed(), pcurve.ok_or(UNBOUNDED)?)?
            }
        })
    }

    /// An upper bound on the distance from `curve` to the blend's surface.
    fn on_made(
        &self,
        shape: &Shape,
        made: &Placed<Surface>,
        curve: &Placed<Curve<Vector3>>,
        need: f64,
    ) -> Result<f64, OpError> {
        let pcurve = match (shape, self.section) {
            (Shape::Pipes(_), Section::Flat) => {
                let Curve::Nurbs(nurbs) = curve.as_geometry() else {
                    return Err(UNBOUNDED);
                };
                let (low, high) = nurbs.spline().domain();
                let surface = made.borrowed();
                let foot = |u: Umm| -> Result<golf_spaces::Point2, OpError> {
                    let p = curve.isometry * curve.geometry.point(u);
                    let uv = surface.project(&p, None)?;
                    Ok(refined(&surface, p, uv, rounding::size_of([p]) + self.radius).0)
                };
                let fit = NurbsCurve::approximate(
                    |u| foot(u).unwrap_or(golf_spaces::Point2::splat(f64::NAN)),
                    (Umm(low), Umm(high)),
                    self.tolerance * between::FIT_SHARE * PATH_SHARE,
                )?;
                Some(Pcurve::new(
                    Curve::Nurbs(fit.curve),
                    Rigid::new(fit.isometry)?,
                ))
            }
            _ => None,
        };
        self.on_round(&self.made_bound(shape, made, pcurve.as_ref())?, curve, need)
    }

    /// The line from `points[0]` to `points[1]` on a chamfer's surface `made`, of `shape`, in the
    /// body's frame, and how far it may be from `made`: from its implicit form, or on a strip from
    /// the line between the points' feet in its parameters. Where `bounded`, a distance past the
    /// tolerance is refused.
    fn flat_line(
        &self,
        shape: &Shape,
        made: &Placed<Surface>,
        [a, b]: [Point3; 2],
        bounded: bool,
    ) -> Result<(Run, f64), OpError> {
        let need = self.tolerance;
        let error = match shape {
            Shape::Rigid { .. } => {
                let bound = SurfaceBound::implicit(&made.borrowed())?.ok_or(UNBOUNDED)?;
                bound.error(&[a, b], (0., 1.), need)?
            }
            Shape::Pipes(_) => {
                let surface = made.borrowed();
                let [ua, ub] = [a, b].map(|p| {
                    let size = rounding::size_of([p]) + self.radius;
                    surface
                        .project(&p, None)
                        .map(|uv| refined(&surface, p, uv, size).0)
                });
                let (line, placement) = golf_core::geometry::Line::between(&ua?, &ub?)?;
                let length = line.length();
                let pcurve = Pcurve::new(Curve::Line(line), Rigid::new(placement)?);
                SurfaceBound::new(surface, &pcurve)?.error(&[a, b], (0., length), need)?
            }
        };
        if bounded && (error.is_nan() || error > self.tolerance) {
            return Err(OpError::Unsupported(
                "a fillet whose end cannot be bounded within the tolerance",
            ));
        }
        let run = crate::planar::segment(self.body_point(a), self.body_point(b))?;
        Ok((run, error))
    }

    /// Where a chamfer of surface `made`, of `shape`, crosses an end face that is a plane, as the
    /// line between `points`, the ends of the contacts, and how far it may be from both, where
    /// that is within the tolerance: a line between two points that far from the plane is that
    /// far from it. `None` for another end face, or a line further from either.
    fn flat_end(
        &self,
        shape: &Shape,
        made: &Placed<Surface>,
        face: &Face<'_>,
        points: [Point3; 2],
    ) -> Result<Option<Cut>, OpError> {
        let placed = &face.geometry.surface;
        if !matches!(placed.geometry.as_ref(), Surface::Plane(_)) {
            return Ok(None);
        }
        let normal = placed.isometry.rotation() * Vector3::Z;
        let origin = placed.isometry * Point3::ZERO;
        let size = rounding::size_of([points[0], points[1], origin]);
        let off_plane = points
            .iter()
            .map(|p| (p - origin).dot(normal).abs())
            .fold(0., f64::max)
            + rounding::of(size);
        let (run, on_made) = self.flat_line(shape, made, points, false)?;
        // `max` passes over a bound that is not a number, which is no bound.
        let error = match on_made.is_nan() {
            true => f64::INFINITY,
            false => off_plane.max(on_made),
        };
        Ok((error <= self.tolerance).then(|| (vec![(run.clone(), run)], error)))
    }

    /// The arc of the ball at the spine's `u` from where it touches the first face to where it
    /// touches the second, through the round, in the body's frame.
    fn arc(&self, spine: &Spine<'_>, u: f64) -> Result<Run, OpError> {
        let centre = spine.point(u);
        let [a, b] = [spine.contact(0, u)?.0, spine.contact(1, u)?.0];
        let near = centre + self.bisector(spine, u)? * self.radius;
        let [a, near, b] = [a, near, b].map(|p| self.body_point(p));
        let (circle, isometry) = Circle::through(&a, &near, &b)?;
        let span = circle.span();
        Ok(Run {
            curve: Arc::new(SpaceCurve::free(
                Curve::Circle(circle),
                Rigid::new(isometry)?,
            )),
            from: 0.,
            to: span,
            pcurve: None,
            source: None,
        })
    }

    /// One face of a closed round's pipe: along the first contact, across at the pipe's end,
    /// back along the second and across at its start.
    fn panel(
        &self,
        pipe: &Pipe,
        runs: &[Run; 2],
        arcs: &[Vec<Run>; 2],
        spine: &Spine<'_>,
    ) -> Result<NewFace, OpError> {
        let surface = Arc::new(pipe.surface.moved(self.to_body)?);
        self.panel_on(surface, runs, arcs, spine, (pipe.from + pipe.to) / 2.)
    }

    /// The face on `surface` along `runs[0]`, across along `across[1]` from its end to the end
    /// of `runs[1]`, back along `runs[1]` and across along `across[0]`, the way round that has
    /// it on the left about its outward normal at the spine's `u` of `middle`.
    fn panel_on(
        &self,
        surface: Arc<Placed<Surface>>,
        runs: &[Run; 2],
        across: &[Vec<Run>; 2],
        spine: &Spine<'_>,
        middle: f64,
    ) -> Result<NewFace, OpError> {
        let (point, out) = self.out(spine, middle)?;
        let out = self.body_vector(out);
        let same = orient::same_sense(&surface, point, out)?;
        // The contacts' pcurves are on the faces the round touches, not on the round.
        let [a, b] = runs.clone().map(|run| Run {
            pcurve: None,
            ..run
        });
        let (a, b) = (&a, &b);
        let mut forward = vec![a.clone()];
        forward.extend(starting_at(&across[1], a.end()));
        forward.push(b.reversed());
        forward.extend(starting_at(&across[0], b.start()));
        let ahead = a.curve.tangent(Umm((a.from + a.to) / 2.)) * (a.to - a.from).signum();
        let loops = match out.cross(ahead).dot(b.middle() - a.middle()) > 0. {
            true => vec![forward],
            false => vec![forward.iter().rev().map(Run::reversed).collect()],
        };
        Ok(NewFace {
            surface,
            same,
            loops,
        })
    }
}

/// The path of the ball's centre along `spine` from `from` to `to` of its `u`, its own `u` the
/// spine's less `from`: a polynomial spline placed in the part's frame.
/// It is fitted, within `share` times [`PATH_SHARE`], through the centres of the balls solved in
/// the planes across the spine: the traced spine's direction may stray by more than its distance
/// from the true spine, and a pipe's distance from its contacts grows with the radius times the
/// angle between them.
fn centre_path(
    spine: &Spine<'_>,
    [from, to]: [f64; 2],
    share: f64,
) -> Result<Placed<NurbsCurve>, OpError> {
    let r = spine.distances[0].abs().max(spine.distances[1].abs());
    let centre_at = |u: f64| -> Result<Point3, OpError> {
        let at = spine.point(from + u);
        let tangent = spine.tangent(from + u);
        let size = rounding::size_of([at]) + r;
        let faces = [spine.face(0), spine.face(1)];
        ball_centre(
            faces,
            spine.distances,
            (at, tangent),
            Some(at),
            rounding::of(size),
        )
    };
    let fit = NurbsCurve::approximate(
        |u| centre_at(u.0).unwrap_or(Point3::splat(f64::NAN)),
        (Umm(0.), Umm(to - from)),
        share * PATH_SHARE,
    )
    .map_err(|_| UNSOLVED)?;
    Ok(Placed::new(fit.curve, Rigid::new(fit.isometry)?))
}

/// Where the balls centred on a path touch each face of a spine: the curves, their pcurves on
/// the faces sharing the path's `u`, and how far each curve may be from its face, from the pipe
/// about the path where there is one, and the path from where the ball's centre is.
struct Fitted {
    contacts: [Placed<Curve<Vector3>>; 2],
    pcurves: [Pcurve; 2],
    error: f64,
}

/// Where the balls centred on `path`, from `from` to `to` of `spine`'s `u`, touch each face of the
/// spine, each as [`fit_contact`] fits it; the path's distance from both faces moved to the centre
/// is proven too.
fn fit_contacts(
    spine: &Spine<'_>,
    path: &Placed<NurbsCurve>,
    range: [f64; 2],
    tube: Option<f64>,
    tolerance: f64,
) -> Result<Fitted, OpError> {
    let share = tolerance * between::FIT_SHARE;
    let (a, pcurve_a, error_a) = fit_contact(spine, path, range, 0, tube, tolerance)?;
    let (b, pcurve_b, error_b) = fit_contact(spine, path, range, 1, tube, tolerance)?;
    let path_error =
        [&pcurve_a, &pcurve_b]
            .into_iter()
            .enumerate()
            .try_fold(0_f64, |most, (i, pcurve)| {
                Ok::<_, OpError>(most.max(path_error(spine, path, i, pcurve, tolerance)?))
            })?;
    Ok(Fitted {
        contacts: [a, b],
        pcurves: [pcurve_a, pcurve_b],
        error: error_a.max(error_b).max(path_error + share),
    })
}

/// Where the balls centred on `path`, from `from` to `to` of `spine`'s `u`, touch face `i` of the
/// spine: the foot of each centre on the face, whose parameters are fitted as the contact's
/// pcurve, and the curve that pcurve raises, fitted as a polynomial spline whose distance from the
/// face, and from the pipe of radius `tube` about the path where given, is proven within
/// `tolerance` less the fits' share; with how far it may be from them.
fn fit_contact(
    spine: &Spine<'_>,
    path: &Placed<NurbsCurve>,
    [from, to]: [f64; 2],
    i: usize,
    tube: Option<f64>,
    tolerance: f64,
) -> Result<(Placed<Curve<Vector3>>, Pcurve, f64), OpError> {
    let r = spine.distances[0].abs().max(spine.distances[1].abs());
    let share = tolerance * between::FIT_SHARE;
    let length = to - from;
    let size = rounding::size_of([spine.point(from)]) + r + length;
    // The sweep's circles are within the frame's share of the pipe's.
    let need = tolerance - share;
    let local = |p: Point3| path.isometry.inverse_transform_point(p);
    let on_path = |u: f64| path.isometry * path.geometry.point(Umm(u));
    let face = spine.face(i);
    let placed = &face.geometry.surface;
    let foot = |u: f64| -> Result<golf_spaces::Point2, OpError> {
        let hint = golf_core::geometry::UVmm(spine.contact_uv(i, from + u));
        let p = on_path(u);
        let uv = placed.project(&p, Some(hint))?;
        Ok(refined(placed, p, uv, rounding::size_of([p]) + r).0)
    };
    // A pipe's contacts are measured from the pipe at the path's `u`, so their pcurves follow
    // the feet closely; a strip holds its contacts wherever they are, and the path's proven
    // distance from the moved faces at the pcurves' points takes in how far they stray.
    let fit_share = match tube {
        Some(_) => share * PATH_SHARE,
        None => share,
    };
    let fitted = NurbsCurve::approximate(
        |u| foot(u.0).unwrap_or(golf_spaces::Point2::splat(f64::NAN)),
        (Umm(0.), Umm(length)),
        fit_share,
    )?;
    let pcurve = Pcurve::new(Curve::Nurbs(fitted.curve), Rigid::new(fitted.isometry)?);
    let bound = SurfaceBound::new(face.geometry.surface, &pcurve)?;
    let Some(r) = tube else {
        // The curve the pcurve raises, fitted where the face's derivatives jump as anywhere
        // else, each Bézier piece's distance from the face proven.
        let fit = NurbsCurve::approximate(
            |u| placed.point(pcurve.point(u)),
            (Umm(0.), Umm(length)),
            share,
        )?;
        let nurbs = fit.curve.spline();
        if nurbs.is_rational() {
            return Err(UNBOUNDED);
        }
        let error = nurbs
            .bezier_segments()
            .iter()
            .try_fold(0_f64, |most, piece| {
                let points = piece
                    .points
                    .iter()
                    .map(|h| fit.isometry * h.point())
                    .collect::<Vec<_>>();
                Ok::<_, OpError>(most.max(bound.error(&points, piece.domain, need)?))
            })?;
        if error.is_nan() || error > need {
            return Err(OpError::Unsupported(between::UNPLACED));
        }
        let curve = Placed::new(Curve::Nurbs(fit.curve), Rigid::new(fit.isometry)?);
        return Ok((curve, pcurve, error));
    };
    let point = |u: f64| local(placed.point(pcurve.point(Umm(u))));
    // Each piece's distance from the face, and from the pipe, both proven.
    let fit = golf_surfacing::fit_on_balls(
        &[0., length],
        |u| Ok::<_, OpError>((point(u), u)),
        |(u0, u1), x, _| -> Result<f64, OpError> {
            let on_pipe = golf_surfacing::tube_error(path.geometry.spline(), (u0, u1), x, r, size)?;
            let placed = x.iter().map(|p| path.isometry * *p).collect::<Vec<_>>();
            let on_face = bound.error(&placed, (u0, u1), need)?;
            Ok(on_pipe.max(on_face))
        },
        need,
    )
    .map_err(|e| match e {
        OpError::Surfacing(_) => OpError::Unsupported(between::UNPLACED),
        e => e,
    })?;
    let curve = Placed::new(Curve::Nurbs(NurbsCurve::new(fit.curve)?), path.isometry);
    Ok((curve, pcurve, fit.error + share))
}

/// How far `path` may be from where the ball's centre is, as face `i` moved to the centre places
/// it: from that moved face at the point `pcurve`, which shares the path's `u`, gives; each Bézier
/// piece is halved until it meets `tolerance` less the fits' share. A centre within this of both
/// moved faces is the centre of a ball within it of touching both faces: a pipe's error bounds how
/// far its circles are from touching both, not its distance from the round about the true centres.
/// `UNPLACED` past that need.
fn path_error(
    spine: &Spine<'_>,
    path: &Placed<NurbsCurve>,
    i: usize,
    pcurve: &Pcurve,
    tolerance: f64,
) -> Result<f64, OpError> {
    let nurbs = path.geometry.spline();
    if nurbs.is_rational() {
        return Err(UNBOUNDED);
    }
    let need = tolerance * (1. - between::FIT_SHARE);
    let moved = spine.moved.as_ref().ok_or(OpError::Invalid(
        "a spine without the faces it was traced between",
    ))?;
    let on_moved = moved[i].parameters.pcurve(pcurve)?;
    let bound = SurfaceBound::new(moved[i].surface.borrowed(), &on_moved)?;
    let error = nurbs
        .bezier_segments()
        .iter()
        .try_fold(0_f64, |most, piece| {
            let points = piece
                .points
                .iter()
                .map(|h| path.isometry * h.point())
                .collect::<Vec<_>>();
            Ok::<_, OpError>(most.max(bound.error(&points, piece.domain, need)?))
        })?;
    match error <= need {
        true => Ok(error),
        false => Err(OpError::Unsupported(between::UNPLACED)),
    }
}

/// The strip between where the ball along `spine` touches each face from `from` to `to` of the
/// spine's `u`, its own `u` the spine's less `from`: the ruled surface between the two contacts,
/// which lie on it as its sides, its rulings joining the contacts of one ball; all the way round
/// where the range is the whole of a closed spine. Each contact is the ellipse
/// [`affine_contact`] gives; or over the whole spine, the line, circle or ellipse the traced
/// contact is on its face ([`free_contact`]); or else fitted as [`fit_contact`] fits it. The
/// latter two are proven, with the path through the balls' centres, to be where a ball within
/// their errors of touching both faces touches theirs.
pub(super) fn strip(
    spine: &Spine<'_>,
    [from, to]: [f64; 2],
    tolerance: f64,
) -> Result<between::Strip, OpError> {
    let length = to - from;
    let whole = from == 0. && to == spine.span();
    let affine = [
        affine_contact(spine, 0, [from, to])?,
        affine_contact(spine, 1, [from, to])?,
    ];
    let path = match affine {
        [Some(_), Some(_)] => None,
        _ => Some(centre_path(
            spine,
            [from, to],
            tolerance * between::FIT_SHARE,
        )?),
    };
    let contact = |i: usize, affine: Option<between::Contact>| match (affine, &path) {
        (Some(contact), _) => Ok((contact, None)),
        (None, Some(path)) => {
            let free = match whole {
                true => free_contact(spine, i)?,
                false => None,
            };
            let (curve, pcurve, error) = match free {
                Some((curve, pcurve)) => {
                    let size = rounding::size_of([spine.point(0.)]) + length;
                    (curve, pcurve, rounding::of(size))
                }
                None => fit_contact(spine, path, [from, to], i, None, tolerance)?,
            };
            let error = error.max(path_error(spine, path, i, &pcurve, tolerance)?);
            Ok((
                between::Contact {
                    curve,
                    range: (0., length),
                    error,
                },
                Some(pcurve),
            ))
        }
        (None, None) => Err(OpError::Invalid("a strip's contact with no path")),
    };
    let [first, second] = affine;
    let (a, pcurve_a) = contact(0, first)?;
    let (b, pcurve_b) = contact(1, second)?;
    let contacts = [a, b];
    let middle = |c: &between::Contact| {
        c.curve.isometry * c.curve.geometry.point(Umm(c.at(length / 2., length)))
    };
    let width = (middle(&contacts[1]) - middle(&contacts[0])).length();
    let closed = spine.segment.closed && whole;
    let sections = contacts
        .iter()
        .map(|c| golf_core::geometry::LoftSection {
            curve: c.curve.as_geometry().clone(),
            isometry: c.curve.isometry,
            range: c.range,
        })
        .collect();
    let loft = golf_core::geometry::Loft::new(sections, vec![0., width], length, closed, None)?;
    Ok(between::Strip {
        surface: Placed::new(Surface::from(loft), Rigid::IDENTITY),
        rectangle: [0., 0., length, width],
        contacts,
        pcurves: [pcurve_a, pcurve_b],
    })
}

/// A contact as a curve in space and the pcurve it raises from.
type FreeContact = (Placed<Curve<Vector3>>, Pcurve);

/// Where the ball along the whole of `spine` touches face `i`, where the traced contact's pcurve
/// raises on the face to a line, circle or ellipse: that curve, on the face to rounding, its `u`
/// the spine's, and the pcurve. `None` otherwise.
fn free_contact(spine: &Spine<'_>, i: usize) -> Result<Option<FreeContact>, OpError> {
    let pcurve = spine.contacts[i].clone();
    let raised = SpaceCurve::on_surface(
        Arc::new(spine.face(i).geometry.surface.retained()),
        pcurve.clone().rebased(),
    )?;
    Ok(match raised.as_free() {
        Some((free, isometry))
            if matches!(
                free.as_ref(),
                Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_)
            ) =>
        {
            Some((Placed::new(free.into_owned(), isometry), pcurve))
        }
        _ => None,
    })
}

/// Where the ball along `spine`, a circle or ellipse in closed form, touches face `i` from `from`
/// to `to` of the spine's `u`, where the face is a plane, or a cylinder about an axis the spine
/// keeps one distance from: the foot of each point of the spine, which there is an affine map of
/// the point, so that the feet make an ellipse whose `u` runs linearly with the spine's. The
/// spine in closed form is where the moved faces meet, so the contact is where the ball touches
/// the face, to rounding times how far the map stretches. `None` for other spines and faces, and
/// where the feet make no ellipse.
fn affine_contact(
    spine: &Spine<'_>,
    i: usize,
    [from, to]: [f64; 2],
) -> Result<Option<between::Contact>, OpError> {
    if spine.segment.curve_error.bound() != 0. {
        return Ok(None);
    }
    let isometry = spine.segment.isometry;
    // The spine's centre and two conjugate half diameters, `θ` at its `u` of zero, the way `θ`
    // turns, and its `u` per radian.
    let (x, y, start, way, rate) = match &spine.segment.curve {
        Curve::Circle(c) => (c.radius(), c.radius(), 0., c.arc().signum(), c.radius()),
        Curve::Ellipse(e) => (
            e.x_radius(),
            e.y_radius(),
            e.start(),
            e.arc().signum(),
            e.scale(),
        ),
        _ => return Ok(None),
    };
    let centre = isometry * Point3::ZERO;
    let [hx, hy] = [Vector3::X * x, Vector3::Y * y].map(|v| isometry.rotation() * v);
    let surface = &spine.face(i).geometry.surface;
    let origin = surface.isometry * Point3::ZERO;
    let axis = surface.isometry.rotation() * Vector3::Z;
    let size = rounding::size_of([centre, origin]) + x.max(y);
    let bound = rounding::of(size);
    // The map's linear part, and how far it stretches.
    let (linear, stretch): (Box<dyn Fn(Vector3) -> Vector3>, f64) = match surface.geometry.as_ref()
    {
        Surface::Plane(_) => (Box::new(move |v: Vector3| v - axis * v.dot(axis)), 1.),
        Surface::Cylinder(cylinder) => {
            let across = |v: Vector3| v - axis * v.dot(axis);
            let [ax, ay] = [across(hx), across(hy)];
            let distance = ax.length();
            let round = across(centre - origin).length() <= bound
                && (ay.length() - distance).abs() <= bound
                && ax.dot(ay).abs() <= bound * distance;
            if !round || distance <= bound {
                return Ok(None);
            }
            let scale = cylinder.radius() / distance;
            (
                Box::new(move |v: Vector3| axis * v.dot(axis) + across(v) * scale),
                scale.max(1.),
            )
        }
        _ => return Ok(None),
    };
    let middle = origin + linear(centre - origin);
    let (mx, my) = (linear(hx), linear(hy));
    // The feet's half diameters turned to the ellipse's axes, square to each other.
    let turn =
        golf_spaces::real::atan2(2. * mx.dot(my), mx.length_squared() - my.length_squared()) / 2.;
    let (sin, cos) = golf_spaces::real::sin_cos(turn);
    let [major, minor] = [mx * cos + my * sin, my * cos - mx * sin];
    let radii = (major.length(), minor.length());
    if radii.0 <= bound || radii.1 <= bound {
        return Ok(None);
    }
    let scale = (radii.0 + radii.1) / 2.;
    let length = (to - from) * scale / rate;
    let Ok((ellipse, placed)) = golf_core::geometry::Ellipse::from_centre(
        &middle,
        &major,
        &minor,
        radii,
        start + way * from / rate - turn,
        way * length,
    ) else {
        return Ok(None);
    };
    let error = (spine.segment.curve_error.bound() + bound) * stretch;
    Ok(Some(between::Contact {
        curve: Placed::new(Curve::Ellipse(ellipse), Rigid::new(placed)?),
        range: (0., length),
        error,
    }))
}

/// The line or circle the ball along a straight or circular `spine` touches face `i` along, whose
/// kind keeps the contact's place about the spine: through the foot of the ball's centre at the
/// spine's start, along the spine or turned about its axis, its `u` a linear function of the
/// spine's. It is as far from the round as the traced spine is from its contacts.
fn exact_contact(spine: &Spine<'_>, i: usize) -> Result<between::Contact, OpError> {
    let span = spine.span();
    let foot = spine.foot(i, 0.)?;
    let error = spine
        .segment
        .error
        .bound()
        .max(spine.segment.curve_error.bound())
        + rounding::of(rounding::size_of([foot, spine.segment.point(0.)]) + span);
    match &spine.segment.curve {
        Curve::Line(_) => {
            let along = spine.segment.point(span) - spine.segment.point(0.);
            let (line, isometry) = golf_core::geometry::Line::between(&foot, &(foot + along))?;
            Ok(between::Contact {
                curve: Placed::new(Curve::Line(line), Rigid::new(isometry)?),
                range: (0., span),
                error,
            })
        }
        Curve::Circle(circle) => {
            let isometry = spine.segment.isometry;
            let centre = isometry * Point3::ZERO;
            let axis = isometry.rotation() * Vector3::Z * circle.arc().signum();
            let height = (foot - centre).dot(axis);
            let middle = centre + axis * height;
            let reach = foot - middle;
            let radius = reach.length();
            let radial = reach
                .try_normalize_over(rounding::of(rounding::size_of([foot, centre])))
                .ok_or(OpError::Unsupported(
                    "a fillet whose contact is on its spine's axis",
                ))?;
            let angle = match spine.segment.closed {
                true => TAU,
                false => span / circle.radius(),
            };
            let turned = golf_core::geometry::isometry_from_axes(middle, axis, radial)?;
            Ok(between::Contact {
                curve: Placed::new(
                    Curve::Circle(Circle::new(radius, radius * angle)?),
                    Rigid::new(turned)?,
                ),
                range: (0., radius * angle),
                error,
            })
        }
        _ => Err(OpError::Invalid(
            "an exact contact along a spine of no fixed section",
        )),
    }
}

/// The cut's runs on the round, from the pairs of runs on the round and on the end face.
fn cut_on_made(runs: &[(Run, Run)]) -> Vec<Run> {
    runs.iter().map(|(on_made, _)| on_made.clone()).collect()
}

/// The most parts a piece of curve is split into to prove its distance from a surface.
const MOST_PROOF_PIECES: usize = 1 << 12;

/// Why a round is refused where a curve's distance from a surface has no proven bound.
const UNBOUNDED: OpError = OpError::Unsupported(
    "a fillet on a face whose distance from the round's curves cannot be bounded",
);

/// How far a piece of curve may be from a surface, proven: from the surface's implicit form
/// where it has one; from a curve on the surface that shares the piece's `u`; or from the pipe
/// of a radius about a path.
enum SurfaceBound<'a> {
    Implicit {
        surface: golf_surfacing::Implicit,
        /// From the part's frame to the surface's.
        to_surface: Rigid<Isometry3>,
    },
    Parametric {
        surface: golf_core::geometry::PlacedOwnerRef<'a, Surface>,
        pcurve: &'a Pcurve,
        /// Each patch's parameters and bounds on `|S_u|`, `|S_v|`, `|S_uu|`, `|S_uv|`, `|S_vv|`, for
        /// a NURBS surface; none for a surface that bounds them over any box of its parameters.
        patches: Option<Vec<([f64; 4], [f64; 5])>>,
        /// Each span's parameters, as the pcurve's, and bounds on `|p'|` and `|p''|`.
        spans: Vec<((f64, f64), [f64; 2])>,
    },
    Pipe {
        path: &'a Placed<NurbsCurve>,
        radius: f64,
    },
}

impl<'a> SurfaceBound<'a> {
    fn ellipse_error(&self, curve: &Placed<Curve<Vector3>>) -> Result<Option<f64>, OpError> {
        if let (
            Curve::Ellipse(ellipse),
            SurfaceBound::Implicit {
                surface: golf_surfacing::Implicit::Cylinder { radius },
                to_surface,
            },
        ) = (curve.as_geometry(), self)
        {
            let local = to_surface.compose(curve.isometry)?;
            let centre = local * Point3::ZERO;
            let radial = |p: Vector3| Vector3::new(p.x, p.y, 0.);
            let c = radial(centre);
            let a = radial(local.rotation() * Vector3::X * ellipse.x_radius());
            let b = radial(local.rotation() * Vector3::Y * ellipse.y_radius());
            // The squared radial distance is a trigonometric polynomial. The sum of its
            // coefficient magnitudes bounds its residual over the entire ellipse.
            let residual = (c.length_squared() + (a.length_squared() + b.length_squared()) / 2.
                - radius * radius)
                .abs()
                + 2. * c.dot(a).abs()
                + 2. * c.dot(b).abs()
                + (a.length_squared() - b.length_squared()).abs() / 2.
                + a.dot(b).abs();
            let size = rounding::size_of([curve.isometry * Point3::ZERO, centre])
                + ellipse.x_radius().max(ellipse.y_radius())
                + radius;
            let squared_size =
                c.length_squared() + a.length_squared() + b.length_squared() + radius * radius;
            return Ok(Some(
                (residual + rounding::over(32, squared_size)) / radius + rounding::over(16, size),
            ));
        }
        Ok(None)
    }

    /// The bound from `surface`'s implicit form where it has one, and otherwise, for a NURBS
    /// surface, or one whose derivatives have proven bounds over boxes of its parameters, from the
    /// curve `pcurve` raises on it.
    fn new(
        surface: golf_core::geometry::PlacedOwnerRef<'a, Surface>,
        pcurve: &'a Pcurve,
    ) -> Result<Self, OpError> {
        if let Some(bound) = Self::implicit(&surface)? {
            return Ok(bound);
        }
        let patches = match surface.geometry.as_ref() {
            Surface::Nurbs(nurbs) => Some(
                nurbs
                    .spline()
                    .bezier_patches()
                    .into_iter()
                    .map(|patch| {
                        let [[_, sv, svv], [su, suv, _], [suu, _, _]] =
                            patch.derivative_bounds::<3>().ok_or(UNBOUNDED)?;
                        Ok((
                            [patch.u.0, patch.v.0, patch.u.1, patch.v.1],
                            [su, sv, suu, suv, svv],
                        ))
                    })
                    .collect::<Result<Vec<_>, OpError>>()?,
            ),
            Surface::Extrusion(_)
            | Surface::Revolution(_)
            | Surface::Loft(_)
            | Surface::Sweep(_)
            | Surface::Helicoid(_)
            | Surface::Offset(_) => None,
            _ => return Err(UNBOUNDED),
        };
        let origin = pcurve.origin();
        let spans = match pcurve.curve() {
            Curve::Nurbs(c) => c
                .spline()
                .bezier_segments()
                .into_iter()
                .map(|segment| {
                    let [_, first, second] = segment.derivative_bounds::<3>().ok_or(UNBOUNDED)?;
                    Ok((
                        (segment.domain.0 + origin, segment.domain.1 + origin),
                        [first, second],
                    ))
                })
                .collect::<Result<Vec<_>, OpError>>()?,
            Curve::Line(_) => {
                let speed = pcurve.derivatives::<2>(Umm(origin)).ok_or(UNBOUNDED)?[1].length();
                vec![((f64::NEG_INFINITY, f64::INFINITY), [speed, 0.])]
            }
            _ => return Err(UNBOUNDED),
        };
        Ok(SurfaceBound::Parametric {
            surface,
            pcurve,
            patches,
            spans,
        })
    }

    /// The bound from `surface`'s implicit form, where it is a plane, cylinder, sphere, cone or
    /// torus.
    fn implicit(
        surface: &golf_core::geometry::PlacedOwnerRef<'_, Surface>,
    ) -> Result<Option<Self>, OpError> {
        let implicit = match surface.geometry.as_ref() {
            Surface::Plane(_) => golf_surfacing::Implicit::Plane,
            Surface::Cylinder(c) => golf_surfacing::Implicit::Cylinder { radius: c.radius() },
            Surface::Sphere(s) => golf_surfacing::Implicit::Sphere { radius: s.radius() },
            Surface::Cone(c) => {
                let (sin, cos) = golf_spaces::real::sin_cos(c.half_angle());
                golf_surfacing::Implicit::Cone {
                    radius: c.radius(),
                    slope: sin / cos,
                }
            }
            Surface::Torus(t) => golf_surfacing::Implicit::Torus {
                major: t.major_radius(),
                minor: t.minor_radius(),
            },
            _ => return Ok(None),
        };
        Ok(Some(SurfaceBound::Implicit {
            surface: implicit,
            to_surface: surface.isometry.inverse()?,
        }))
    }

    /// How far the Bézier piece with control points `x`, in the part's frame, over `range` of a
    /// parametric bound's pcurve's `u`, may be from the surface. The piece is split in halves
    /// until the bound of each part meets `need`, or into [`MOST_PROOF_PIECES`] parts; a part
    /// with no finite bound is split too where a smaller part may have one. A bound that is not a
    /// number is taken as infinite.
    fn error(&self, x: &[Point3], range: (f64, f64), need: f64) -> Result<f64, OpError> {
        let size = rounding::size_of(x.iter().copied());
        let mut most = 0_f64;
        let mut parts = vec![(0., 1., x.to_vec())];
        let mut count = 1;
        while let Some((a, b, part)) = parts.pop() {
            let (bound, smaller) = self.part_error(&part, (a, b), range, size)?;
            let bound = match bound.is_nan() {
                true => f64::INFINITY,
                false => bound,
            };
            if bound <= need || count >= MOST_PROOF_PIECES || (bound.is_infinite() && !smaller) {
                most = most.max(bound);
                continue;
            }
            let (left, right) = bezier_halves(&part);
            let middle = (a + b) / 2.;
            parts.push((a, middle, left));
            parts.push((middle, b, right));
            count += 1;
        }
        Ok(most)
    }

    /// The bound for the part of a piece from `a` to `b` of its range, with control points `part`.
    ///
    /// For a parametric bound, over a part of width `h`, the gap `e = x - S(p)` between the part
    /// and the curve on the surface is at most the larger gap at its ends plus `h² / 8` times a
    /// bound on `|e''|`: `|x''|` from the part's second differences, and `|S_uu| |p_u'|² +
    /// 2 |S_uv| |p_u'| |p_v'| + |S_vv| |p_v'|² + |S_u| |p_u''| + |S_v| |p_v''|` from the surface's
    /// bounds over the patches the part's parameters may reach and the pcurve's over its spans.
    /// For a pipe, the part is measured with [`golf_surfacing::tube_error`] against the piece of
    /// path between the feet of its ends, its parameter running linearly with the part's. With
    /// the bound, whether a smaller part may have a finite bound where this one has none: not
    /// where the part's parameters start outside a surface that stops there, the surface has no
    /// bounds at a point, or a pipe's feet of the part's ends are one.
    fn part_error(
        &self,
        part: &[Vector3],
        (a, b): (f64, f64),
        (u0, u1): (f64, f64),
        size: f64,
    ) -> Result<(f64, bool), OpError> {
        match self {
            SurfaceBound::Implicit {
                surface,
                to_surface,
            } => {
                let local = part.iter().map(|p| *to_surface * *p).collect::<Vec<_>>();
                let local_size = rounding::size_of(local.iter().copied());
                // The polynomial is evaluated in the surface's frame. The rigid transform's
                // rounding is a distance, not an operand of that polynomial.
                let placed = rounding::over(4, size + local_size);
                Ok((
                    golf_surfacing::implicit_error(*surface, &local, local_size) + placed,
                    true,
                ))
            }
            SurfaceBound::Parametric {
                surface,
                pcurve,
                patches,
                spans,
            } => {
                let (ua, ub) = (u0 + (u1 - u0) * a, u0 + (u1 - u0) * b);
                let h = ub - ua;
                let gap = |u: f64, end: f64| {
                    (bezier_at(part, end) - surface.point(pcurve.point(Umm(u)))).length()
                };
                let [p1, p2] = spans
                    .iter()
                    .filter(|((s0, s1), _)| *s0 <= ub && ua <= *s1)
                    .fold([0_f64; 2], |[f, s], (_, [g, t])| [f.max(*g), s.max(*t)]);
                let centre = pcurve.point(Umm(ua)).0;
                let reach = p1 * h;
                let [su, sv, suu, suv, svv] = match patches {
                    Some(patches) => {
                        // The box the part's parameters may reach: along a periodic parameter,
                        // the whole period where it runs past the patches; past the patches
                        // along another, no bound, as the surface stops at their end.
                        let Surface::Nurbs(nurbs) = surface.geometry.as_ref() else {
                            return Ok((f64::INFINITY, false));
                        };
                        let (low, high) = nurbs.spline().domain();
                        let periods = nurbs.periods();
                        let mut reached = [
                            [centre.x - reach, centre.x + reach],
                            [centre.y - reach, centre.y + reach],
                        ];
                        for axis in 0..2 {
                            let range = &mut reached[axis];
                            if range[0] >= low[axis] && range[1] <= high[axis] {
                                continue;
                            }
                            match periods[axis] {
                                Some(_) => *range = [low[axis], high[axis]],
                                None => {
                                    let inside = (low[axis]..=high[axis]).contains(&centre[axis]);
                                    return Ok((f64::INFINITY, inside));
                                }
                            }
                        }
                        let [[u0, u1], [v0, v1]] = reached;
                        patches
                            .iter()
                            .filter(|([pu0, pv0, pu1, pv1], _)| {
                                *pu0 <= u1 && u0 <= *pu1 && *pv0 <= v1 && v0 <= *pv1
                            })
                            .fold([0_f64; 5], |most, (_, b)| {
                                std::array::from_fn(|k| most[k].max(b[k]))
                            })
                    }
                    None => {
                        let near = golf_spaces::Vector2::splat(reach);
                        let bounds = |near: golf_spaces::Vector2| {
                            let (mut lo, mut hi) = (centre - near, centre + near);
                            // A loft of two sections is the line between them at each `u`, also past
                            // them: each derivative at a share `t` across is the sections' weighted
                            // by `1 - t` and `t`, so its bound over the sections times
                            // `|1 - t| + |t|` bounds it past them.
                            let past = match surface.geometry.as_ref() {
                                Surface::Loft(loft) if loft.sections().len() == 2 => {
                                    let [a, b] = loft.rectangle();
                                    let width = b.v() - a.v();
                                    let over = (a.v() - lo.y).max(hi.y - b.v()).max(0.) / width;
                                    (lo.y, hi.y) = (a.v(), b.v());
                                    1. + 2. * over
                                }
                                _ => 1.,
                            };
                            surface
                                .geometry
                                .as_ref()
                                .box_derivative_bounds(
                                    golf_core::geometry::UVmm(lo),
                                    golf_core::geometry::UVmm(hi),
                                )
                                .map(|bounds| bounds.map(|b| b * past))
                        };
                        match bounds(near) {
                            Some(found) => found,
                            None => {
                                let at_point = bounds(golf_spaces::Vector2::ZERO).is_some();
                                return Ok((f64::INFINITY, at_point));
                            }
                        }
                    }
                };
                let degree = part.len().saturating_sub(1);
                let x2 = match degree >= 2 {
                    true => {
                        part.windows(3)
                            .map(|w| (w[2] - w[1] * 2. + w[0]).length())
                            .fold(0., f64::max)
                            * (degree * (degree - 1)) as f64
                            / (h * h)
                    }
                    false => 0.,
                };
                let bend = x2 + (suu + 2. * suv + svv) * p1 * p1 + (su + sv) * p2;
                Ok((
                    gap(ua, 0.).max(gap(ub, 1.)) + h * h / 8. * bend + rounding::of(size),
                    true,
                ))
            }
            SurfaceBound::Pipe { path, radius } => {
                let local = part
                    .iter()
                    .map(|p| path.isometry.inverse_transform_point(*p))
                    .collect::<Vec<_>>();
                let foot = |p: Point3| path.geometry.project(&p, None, 0.).0;
                let [va, vb] = [foot(local[0]), foot(local[local.len() - 1])];
                let (low, high) = (va.min(vb), va.max(vb));
                if rounding::params_equal(low, high, rounding::range_size(low, high) + size) {
                    return Ok((f64::INFINITY, false));
                }
                // Preserve the path's tangent even when the two feet
                // nearly coincide. Let tube_error restrict the derivative
                // of the original spine alongside the spine itself.
                let mut points = local;
                if va > vb {
                    points.reverse();
                }
                let e = golf_surfacing::tube_error(
                    path.geometry.spline(),
                    (low, high),
                    &points,
                    *radius,
                    size,
                )?;
                Ok((e, true))
            }
        }
    }
}

/// The point at `t` from 0 to 1 of the Bézier piece with control points `x`.
fn bezier_at(x: &[Vector3], t: f64) -> Vector3 {
    let mut level = x.to_vec();
    while level.len() > 1 {
        level = level
            .windows(2)
            .map(|w| w[0] * (1. - t) + w[1] * t)
            .collect();
    }
    level.first().copied().unwrap_or(Vector3::ZERO)
}

/// How far the part from `lo` to `hi` of `segment`'s `u`, where the round crosses the end face
/// `end`, may be from the round, as `round` bounds it, and from the end face, from its implicit
/// form or the segment's pcurve on it. A meeting in closed form is exact to rounding; otherwise
/// the segment's curve must be a polynomial spline.
fn prove_cut(
    segment: &golf_core::intersect::Segment,
    (lo, hi): (f64, f64),
    round: &SurfaceBound<'_>,
    end: golf_core::geometry::PlacedOwnerRef<'_, Surface>,
    need: f64,
) -> Result<f64, OpError> {
    let size = rounding::size_of(segment.ends());
    if segment.curve_error == golf_spaces::Error::ZERO {
        return Ok(rounding::of(size));
    }
    let Curve::Nurbs(curve) = &segment.curve else {
        return Err(UNBOUNDED);
    };
    if curve.spline().is_rational() {
        return Err(UNBOUNDED);
    }
    let on_end = SurfaceBound::new(end, &segment.pcurves[1])?;
    curve
        .spline()
        .bezier_segments()
        .iter()
        .try_fold(0_f64, |most, piece| {
            let (d0, d1) = piece.domain;
            let (a, b) = (d0.max(lo), d1.min(hi));
            if a.partial_cmp(&b) != Some(core::cmp::Ordering::Less) {
                return Ok(most);
            }
            let points = piece.points.iter().map(|h| h.point()).collect::<Vec<_>>();
            let part = bezier_between(&points, (a - d0) / (d1 - d0), (b - d0) / (d1 - d0));
            let placed = part
                .iter()
                .map(|p| segment.isometry * *p)
                .collect::<Vec<_>>();
            let from_end = on_end.error(&placed, (a, b), need)?;
            let from_round = round.error(&placed, (a, b), need)?;
            Ok(most.max(from_end).max(from_round))
        })
}

/// The control points of the part from `t0` to `t1`, each from 0 to 1, of the Bézier piece with
/// control points `x`.
fn bezier_between(x: &[Vector3], t0: f64, t1: f64) -> Vec<Vector3> {
    let split = |x: &[Vector3], t: f64| -> (Vec<Vector3>, Vec<Vector3>) {
        let mut level = x.to_vec();
        let (mut left, mut right) = (vec![level[0]], vec![level[level.len() - 1]]);
        while level.len() > 1 {
            level = level
                .windows(2)
                .map(|w| w[0] * (1. - t) + w[1] * t)
                .collect();
            left.push(level[0]);
            right.push(level[level.len() - 1]);
        }
        right.reverse();
        (left, right)
    };
    let (before, _) = split(x, t1);
    match t1 > 0. {
        true => split(&before, t0 / t1).1,
        false => before,
    }
}

/// The control points of the two halves of the Bézier piece with control points `x`.
fn bezier_halves(x: &[Vector3]) -> (Vec<Vector3>, Vec<Vector3>) {
    let mut level = x.to_vec();
    let (mut left, mut right) = (vec![level[0]], vec![level[level.len() - 1]]);
    while level.len() > 1 {
        level = level.windows(2).map(|w| (w[0] + w[1]) / 2.).collect();
        left.push(level[0]);
        right.push(level[level.len() - 1]);
    }
    right.reverse();
    (left, right)
}

/// `start` moved by Gauss-Newton steps toward where `surface` is nearest `p`, until a step moves
/// its point by no more than rounding of `size`, or [`SOLVE_STEPS`] are taken; `start` where `p`
/// is no nearer the normal where the steps end.
fn refined(
    surface: &golf_core::geometry::PlacedOwnerRef<'_, Surface>,
    p: Point3,
    start: golf_core::geometry::UVmm,
    size: f64,
) -> golf_core::geometry::UVmm {
    let mut uv = start;
    for _ in 0..SOLVE_STEPS {
        let (at, [su, sv]) = surface.point_and_derivatives(uv);
        let d = p - at;
        let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = a * c - b * b;
        if det.is_nan() || det <= 0. {
            break;
        }
        let (gu, gv) = (su.dot(d), sv.dot(d));
        let step = golf_spaces::Vector2::new((c * gu - b * gv) / det, (a * gv - b * gu) / det);
        if !(step.x.is_finite() && step.y.is_finite()) {
            break;
        }
        uv = golf_core::geometry::UVmm(uv.0 + step);
        if (su * step.x + sv * step.y).length() <= rounding::of(size) {
            break;
        }
    }
    // How far `p` is off the normal at a point, along each parameter's direction there.
    let aside = |uv: golf_core::geometry::UVmm| {
        let (at, [su, sv]) = surface.point_and_derivatives(uv);
        let d = p - at;
        golf_spaces::real::hypot(d.dot(su.normalize_or_zero()), d.dot(sv.normalize_or_zero()))
    };
    match aside(uv) < aside(start) {
        true => uv,
        false => start,
    }
}

/// The centre of the ball touching both faces, `distances` along their outward normals from them,
/// in the plane through `middle` square to `tangent`: Newton steps from `start`, or from beside
/// `middle`, until a step is within a solver's share of `need`.
fn ball_centre(
    faces: [&Face<'_>; 2],
    distances: [f64; 2],
    (middle, tangent): (Point3, Vector3),
    start: Option<Point3>,
    need: f64,
) -> Result<Point3, OpError> {
    let foot = |i: usize, p: Point3| -> Result<(Point3, Vector3), OpError> {
        let surface = &faces[i].geometry.surface;
        let uv = surface.project(&p, None)?;
        Ok((surface.point(uv), faces[i].normal(uv)?))
    };
    let mut centre = match start {
        Some(start) => start,
        // Beside `middle` along the faces' normals there: by the distance where both are equal,
        // otherwise where the planes tangent there, moved by their distances, meet.
        None => {
            let [(_, na), (_, nb)] = [foot(0, middle)?, foot(1, middle)?];
            match distances[0] == distances[1] {
                true => middle + (na + nb).normalize_or_zero() * distances[0],
                false => {
                    let det = na.dot(nb.cross(tangent));
                    if rounding::sign(det, rounding::of(1.)) == rounding::Sign::Zero {
                        return Err(OpError::Invalid(between::TANGENT));
                    }
                    middle
                        + (nb.cross(tangent) * distances[0] + tangent.cross(na) * distances[1])
                            / det
                }
            }
        }
    };
    let size = rounding::size_of([middle]) + distances[0].abs().max(distances[1].abs());
    let stop = rounding::stop(need, size);
    for _ in 0..SOLVE_STEPS {
        let [(pa, na), (pb, nb)] = [foot(0, centre)?, foot(1, centre)?];
        let f = [
            (centre - pa).dot(na) - distances[0],
            (centre - pb).dot(nb) - distances[1],
            (centre - middle).dot(tangent),
        ];
        let rows = [na, nb, tangent];
        let det = rows[0].dot(rows[1].cross(rows[2]));
        if rounding::sign(det, rounding::of(1.)) == rounding::Sign::Zero {
            return Err(OpError::Invalid(between::TANGENT));
        }
        let step = (rows[1].cross(rows[2]) * f[0]
            + rows[2].cross(rows[0]) * f[1]
            + rows[0].cross(rows[1]) * f[2])
            / det;
        centre -= step;
        if !step.length().is_finite() {
            break;
        }
        if step.length() <= stop {
            return Ok(centre);
        }
    }
    Err(UNSOLVED)
}

/// The spine's `u` at which the ball touches face `i` of the spine on `face`'s surface, found by
/// secant steps from the `u` nearest `near`; `None` where the steps leave the spine.
fn crossing(
    spine: &Spine<'_>,
    i: usize,
    face: &Face<'_>,
    near: Point3,
    radius: f64,
    tolerance: f64,
) -> Result<Option<f64>, OpError> {
    let surface = &face.geometry.surface;
    let off = |u: f64| -> Result<f64, OpError> {
        let p = spine.contact(i, u)?.0;
        let uv = surface.project(&p, None)?;
        Ok((p - surface.point(uv)).dot(face.normal(uv)?))
    };
    secant_on_spine(spine, off, near, radius, tolerance)
}

/// The spine's `u` at which `off` is zero, within `tolerance`, found by secant steps from the `u`
/// nearest `near`; `None` where the steps leave the spine, or where `off` is the same at two
/// steps and not within `tolerance` of zero there.
fn secant_on_spine(
    spine: &Spine<'_>,
    off: impl Fn(f64) -> Result<f64, OpError>,
    near: Point3,
    radius: f64,
    tolerance: f64,
) -> Result<Option<f64>, OpError> {
    let span = spine.span();
    let curve = SpaceCurve::free(spine.segment.curve.clone(), spine.segment.isometry);
    let start = curve.project(&near, None)?.0.clamp(0., span);
    let size = rounding::size_of([near]) + radius;
    let stop = rounding::stop(tolerance, size);
    // A closed spine goes round: the steps may go a turn either way from the start.
    let inside = |u: f64| match spine.segment.closed {
        true => (u - start).abs() <= span,
        false => (0. ..=span).contains(&u),
    };
    let (mut u0, mut g0) = (start, off(start)?);
    let mut u1 = match spine.segment.closed || start + radius * FIRST_STEP <= span {
        true => start + radius * FIRST_STEP,
        false => start - radius * FIRST_STEP,
    };
    if !inside(u1) {
        return Ok(None);
    }
    let mut g1 = off(u1)?;
    for _ in 0..SOLVE_STEPS {
        if g1 == g0 {
            return Ok((g1.abs() <= tolerance).then_some(u1));
        }
        let u2 = u1 - g1 * (u1 - u0) / (g1 - g0);
        if !inside(u2) {
            return Ok(None);
        }
        (u0, g0) = (u1, g1);
        u1 = u2;
        g1 = off(u1)?;
        if (u1 - u0).abs() <= stop {
            return match g1.abs() <= tolerance {
                true => Ok(Some(u1)),
                false => Err(UNSOLVED),
            };
        }
    }
    Err(UNSOLVED)
}

/// The runs of a round's cut on the round and on the end face, and how far it is from both.
type Cut = (Vec<(Run, Run)>, f64);

/// Where the round crosses the end face, between `points`, from `segments` of the round and the
/// end face: the runs on the round and on the end face, with their pcurves, in the body's frame,
/// and how far they are from both surfaces as `prove` bounds each range of a segment's `u`. A
/// segment holds a point within `reach` of it. On a closed segment, the part whose middle is
/// nearer `near`. `None` where no segment holds both points.
fn cut(
    segments: &[golf_core::intersect::Segment],
    points: [Point3; 2],
    near: Point3,
    reach: f64,
    to_body: Rigid<Isometry3>,
    prove: impl Fn(&golf_core::intersect::Segment, (f64, f64)) -> Result<f64, OpError>,
) -> Result<Option<Cut>, OpError> {
    for segment in segments.iter().filter(|s| s.complete && !s.touching) {
        let curve = SpaceCurve::free(segment.curve.clone(), segment.isometry);
        let span = segment.curve.span();
        // A projection onto a curve that goes round may land a period away from its range.
        let period = segment.curve.period();
        let at = |p: Point3| -> Result<Option<f64>, OpError> {
            let u = curve.project(&p, None)?;
            let u = match period {
                Some(period) if !(0. ..=span).contains(&u.0) => {
                    let wrapped = u.0.rem_euclid(period);
                    match wrapped > span && period - wrapped < wrapped - span {
                        true => wrapped - period,
                        false => wrapped,
                    }
                }
                _ => u.0,
            };
            Ok(((curve.point(Umm(u)) - p).length() <= reach).then_some(u))
        };
        let (Some(ua), Some(ub)) = (at(points[0])?, at(points[1])?) else {
            continue;
        };
        let body = Arc::new(SpaceCurve::free(
            segment.curve.clone(),
            to_body.compose(segment.isometry)?,
        ));
        // Pieces of the curve's `u`, from `ua` to `ub`.
        let pieces: Vec<[f64; 2]> = match segment.closed {
            false => vec![[ua, ub]],
            true => {
                let forward = match ua <= ub {
                    true => (ua + ub) / 2.,
                    false => ((ua + ub + span) / 2.).rem_euclid(span),
                };
                let backward = (forward + span / 2.).rem_euclid(span);
                let near_forward = (curve.point(Umm(forward)) - near).length()
                    <= (curve.point(Umm(backward)) - near).length();
                match (near_forward, ua <= ub) {
                    (true, true) | (false, false) => vec![[ua, ub]],
                    (true, false) => vec![[ua, span], [0., ub]],
                    (false, true) => vec![[ua, 0.], [span, ub]],
                }
            }
        };
        let pieces = pieces
            .into_iter()
            .filter(|[a, b]| a != b)
            .collect::<Vec<_>>();
        let error = pieces.iter().try_fold(0_f64, |most, [a, b]| {
            Ok::<_, OpError>(most.max(prove(segment, (a.min(*b), a.max(*b)))?))
        })?;
        let runs = pieces
            .into_iter()
            .map(|[from, to]| {
                let run = |k: usize| Run {
                    curve: body.clone(),
                    from,
                    to,
                    pcurve: Some(Arc::new(segment.pcurves[k].clone())),
                    source: None,
                };
                (run(0), run(1))
            })
            .collect();
        return Ok(Some((runs, error)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planar_mitre_is_the_ellipse_where_equal_cylinders_cross() {
        for radius in [0.5, 1., 2.] {
            for offset in [0., 1e3, 1e6] {
                let centre = Point3::splat(offset);
                let rotation = golf_spaces::Rotation3::from_rotation_x(0.63)
                    * golf_spaces::Rotation3::from_rotation_z(0.37);
                let at = |point: Point3| centre + rotation * point * radius;
                let mitre = PlaneMitre {
                    ends: [
                        rotation * -Vector3::Z * radius,
                        rotation * Vector3::new(1., -1., 0.) * radius,
                    ],
                    travel: rotation * -Vector3::Y * radius,
                    normal: rotation * Vector3::new(1., 1., 0.).normalize(),
                    radial: rotation * -Vector3::Z,
                    across: rotation * Vector3::X,
                    radius,
                };
                let need = rounding::over(8, offset + radius);
                let curve = mitre
                    .curve(centre)
                    .expect("the ellipse is valid")
                    .expect("the quarter turn has an ellipse");
                for k in 0..=16 {
                    let t = k as f64 / 16.;
                    let expected = at(Point3::new(t, -t, -((1. - t) * (1. + t)).sqrt()));
                    let point = centre + mitre.point(t).expect("the quarter ellipse has one point");
                    assert!(
                        (point - expected).length() <= need,
                        "{point:?} != {expected:?}"
                    );
                    let u = curve
                        .as_ref()
                        .project(&expected, None)
                        .expect("the ellipse projects its point");
                    assert!((curve.as_ref().point(u) - expected).length() <= need);
                }
            }
        }
    }

    #[test]
    fn nearly_parallel_planar_mitres_keep_a_certified_polynomial_fallback() {
        let sine = 1e-8;
        let normal = Vector3::new(1., sine, 0.).normalize();
        let axes = [-Vector3::Y, -Vector3::Y + normal * (2. * normal.y)];
        let need = 1e-5;
        let mitre = PlaneMitre {
            ends: [
                -Vector3::Z,
                Vector3::new(sine, -1., -((1. - sine) * (1. + sine)).sqrt()),
            ],
            travel: -Vector3::Y,
            normal,
            radial: -Vector3::Z,
            across: Vector3::X,
            radius: 1.,
        };
        let curve = mitre
            .curve_or_fit(Point3::ZERO, axes, need, || {
                let fitted = NurbsCurve::approximate(
                    |u| {
                        mitre
                            .point(u.0)
                            .expect("the short cylindrical section exists")
                    },
                    (Umm(0.), Umm(1.)),
                    need * PATH_SHARE,
                )?;
                Ok(Placed::new(
                    Curve::Nurbs(fitted.curve),
                    Rigid::new(fitted.isometry)?,
                ))
            })
            .expect("the crossing has a certified representation");
        let Curve::Nurbs(fitted) = curve.as_geometry() else {
            panic!("the short arc uses its polynomial representation");
        };
        for axis in axes {
            let frame = Rigid::new(Isometry3::from_parts(
                Point3::ZERO,
                golf_spaces::Rotation3::from_rotation_arc(Vector3::Z, axis),
            ))
            .expect("a cylinder frame");
            let bound = SurfaceBound::Implicit {
                surface: golf_surfacing::Implicit::Cylinder { radius: 1. },
                to_surface: frame.inverse().expect("a rigid inverse"),
            };
            for piece in fitted.spline().bezier_segments() {
                let points = piece
                    .points
                    .iter()
                    .map(|h| curve.isometry * h.point())
                    .collect::<Vec<_>>();
                let error = bound
                    .error(&points, piece.domain, need)
                    .expect("a polynomial bound");
                assert!(
                    error <= need,
                    "the whole crossing meets the cylinder: {error}"
                );
            }
        }
    }

    #[test]
    fn ellipse_cylinder_bound_matches_closed_form_residuals() {
        for radius in [0.5, 1., 2.] {
            for offset in [0., 1e3, 1e6] {
                let frame = Rigid::new(Isometry3::from_parts(
                    Vector3::splat(offset),
                    golf_spaces::Rotation3::from_rotation_x(0.37),
                ))
                .expect("a rigid frame");
                let bound = SurfaceBound::Implicit {
                    surface: golf_surfacing::Implicit::Cylinder { radius },
                    to_surface: frame.inverse().expect("a rigid inverse"),
                };
                let tilt = Isometry3::from_parts(
                    Vector3::ZERO,
                    golf_spaces::Rotation3::from_rotation_y(core::f64::consts::FRAC_PI_4),
                );
                for (x_radius, placement, expected) in [
                    (core::f64::consts::SQRT_2 * radius, tilt, 0.),
                    (2. * radius, Isometry3::IDENTITY, 3. * radius),
                    (
                        radius,
                        Isometry3::from_translation(Vector3::X * radius),
                        3. * radius,
                    ),
                ] {
                    let ellipse = golf_core::geometry::Ellipse::full(x_radius, radius)
                        .expect("positive radii");
                    let curve = Placed::new(
                        Curve::Ellipse(ellipse),
                        frame
                            .compose(Rigid::new(placement).expect("a rigid frame"))
                            .expect("a composed frame"),
                    );
                    let error = bound
                        .ellipse_error(&curve)
                        .expect("the ellipse has a bound")
                        .expect("a cylindrical bound");
                    // The tilted ellipse has radial distance r everywhere. Both displaced
                    // curves have squared-distance residual coefficients summing to 3r².
                    let need = rounding::over(64, offset + 8. * radius);
                    assert!((error - expected).abs() <= need, "{error} != {expected}");
                }
            }
        }
    }

    #[test]
    fn torus_cut_bound_uses_the_surface_frame() {
        for offset in [0., 10., 1e6] {
            let to_surface =
                Rigid::new(Isometry3::translation(-offset, 0., 0.)).expect("a finite translation");
            let bound = SurfaceBound::Implicit {
                surface: golf_surfacing::Implicit::Torus {
                    major: 2.,
                    minor: 1.,
                },
                to_surface,
            };
            let points = [Point3::new(offset + 1., 0., 0.); 4];
            let need = golf_core::part::BASE_TOLERANCE + rounding::over(16, offset);
            let error = bound.error(&points, (0., 1.), need).expect("a bounded cut");
            assert!(error <= need, "a point on the torus at {offset}: {error}");
            for gap in [-2. * need, 2. * need] {
                let points = [Point3::new(offset + 1. + gap, 0., 0.); 4];
                let error = bound.error(&points, (0., 1.), need).expect("a bounded cut");
                assert!(
                    error >= gap.abs(),
                    "a point {gap} off the torus at {offset}: {error}"
                );
            }
        }
    }
}
