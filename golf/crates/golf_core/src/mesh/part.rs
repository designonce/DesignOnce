/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Triangle meshes of one body, sheet or wireframe of a [`Part`].
//!
//! - [`mesh`] gives the mesh of one owner, its faces joined at their edges, and lists what it
//!   could not mesh or join; [`mesh_local`] and [`mesh_local_with_provenance`] give it in the
//!   owner's own frame. [`join_owners`] joins the meshes of several owners into one.
//! - [`mesh_faces`] meshes faces on their own, and [`edge_lines`] gives each edge's points.
//! - A request reads its faces once as a [`MeshScope`].
//!
//! The part keeps what these functions make in its cache: each edge's points, as parameters along
//! its curve ([`Part::edge_plans`]), and each face's own mesh ([`Part::face_meshes`]). A later
//! request at the same tolerance reuses them, and so does a later version of the part where the
//! record did not change. [`Part::snapshot_caches`] saves them.

use std::borrow::Cow;
use std::sync::Arc;

use golf_spaces::Error;
use golf_spaces::Point3;
use itertools::Itertools;
use rayon::prelude::*;

use crate::geometry::BoundaryReplacements;
use crate::geometry::Umm;
use crate::mesh::BodyMesh;
use crate::mesh::EdgePlan;
use crate::mesh::EdgePlans;
use crate::mesh::FirstMesh;
use crate::mesh::Joined;
use crate::mesh::KeptFaceMesh;
use crate::mesh::Mesh;
use crate::mesh::MeshError;
use crate::mesh::MeshIssue;
use crate::mesh::MeshScope;
use crate::mesh::NotJoined;
use crate::mesh::Provenance;
use crate::mesh::SideRule;
use crate::mesh::Tolerance;
use crate::mesh::UvSource;
use crate::mesh::body::PreparedFace;
use crate::part::EdgeKey;
use crate::part::FaceKey;
use crate::part::KeptSlot;
use crate::part::Owner;
use crate::part::Part;

/// Which of a record's two kept results a request is for: the coarse base, at the owner's base
/// tolerance, or the refined one, at any other tolerance.
fn kept_slot(requested: Tolerance, base: Tolerance) -> KeptSlot {
    if requested == base {
        KeptSlot::Base
    } else {
        KeptSlot::Refined
    }
}

/// The base chord as a share of a body's [`size`].
const BASE_CHORD: f64 = 1e-2;
/// The base angle, in radians.
const BASE_ANGLE: f64 = 0.5;
/// The least size a body is taken as, so that a body of no size still gets a chord.
const LEAST_SIZE: f64 = 1e-3;

/// The diagonal of the box round a part's faces ([`Part::bounds`]), or a millimetre where none
/// has a box, and at least a micrometre.
pub fn size(part: &Part) -> f64 {
    match part.bounds() {
        Ok(Some(bounds)) => (bounds.max - bounds.min).length(),
        Ok(None) | Err(_) => 1.,
    }
    .max(LEAST_SIZE)
}

/// The base tolerance of one body, sheet or wireframe: a hundredth of the diagonal of its local
/// box, and half a radian, whatever its placement.
pub fn base_tolerance(part: &Part, owner: impl Into<Owner>) -> Result<Tolerance, MeshError> {
    let mut bounds = None;
    for shell in part.owner_shells(owner.into())? {
        let record = part.shell_record(shell)?;
        let boxes = match record.contents() {
            crate::part::ShellContents::Faces(_) => record
                .face_keys()
                .map(|key| {
                    Ok(crate::geometry::available_geometry(
                        part.face(key)?.bounds_local(),
                    )?)
                })
                .collect::<Result<Vec<_>, MeshError>>()?,
            _ => vec![
                crate::geometry::available_geometry(part.shell(shell)?.bounds_local())?.flatten(),
            ],
        };
        for b in boxes.into_iter().flatten() {
            bounds = Some(bounds.map_or(b, |previous| b.union(&previous)));
        }
    }
    let size = bounds
        .map_or(1., |b| (b.max - b.min).length())
        .max(LEAST_SIZE);
    Ok(Tolerance::new(BASE_CHORD * size, BASE_ANGLE))
}

/// The least distance points merge within; each vertex and edge merges within its own tolerance
/// where that is larger.
const LEAST: f64 = crate::part::BASE_TOLERANCE;

/// What [`mesh_faces`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct FacesMeshed {
    /// How many faces it meshed rather than found kept.
    pub made: usize,
    /// The faces it could not read or mesh, in key order, each with why.
    pub failed: Vec<(FaceKey, MeshError)>,
}

/// Meshes each of `faces`, which are faces of `owner`, on its own, in parallel, or finds the mesh
/// kept for it, and keeps what it made (level 3b) with its edges' points where none of them
/// failed. `Err` only where the part cannot be read or planned, or a face is not the owner's.
pub fn mesh_faces(
    part: &Part,
    owner: impl Into<Owner>,
    faces: &[FaceKey],
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<FacesMeshed, MeshError> {
    let owner = owner.into();
    let scope = MeshScope::of_owner_faces(part, owner, faces, uv)?;
    let slot = kept_slot(*tolerance, base_tolerance(part, owner)?);
    let read = scope.faces().map(|face| face.key).collect::<Vec<_>>();
    let edges = scope
        .faces()
        .flat_map(|face| face.record.loops().iter().flatten())
        .map(|coedge| coedge.edge.key);
    let planned = EdgePlans::plan(part, scope.members(), edges, tolerance)?;
    let found = face_meshes(&scope, &read, &planned.plans, tolerance)?;
    let made = found
        .iter()
        .filter(|(_, found)| matches!(found, Found::Mesh(_, MeshOrigin::Made)))
        .count();
    let failed = scope
        .unread()
        .iter()
        .cloned()
        .chain(found.iter().filter_map(|(face, found)| match found {
            Found::Failed { error, .. } => Some((*face, error.clone())),
            Found::Mesh(..) => None,
        }))
        .sorted_by_key(|(face, _)| *face)
        .collect::<Vec<_>>();
    if failed.is_empty() {
        Publication::new(found, planned.made, slot).keep(part)?;
    }
    Ok(FacesMeshed { made, failed })
}

/// Each edge of `owner` with its points in the part's frame, at the parameters meshing at
/// `tolerance` plans for it before a face refines them.
pub fn edge_lines(
    part: &Part,
    owner: impl Into<Owner>,
    tolerance: &Tolerance,
) -> Result<Vec<(EdgeKey, Vec<Point3>)>, MeshError> {
    sample_lines(part, owner.into(), tolerance, MeshFrame::Part)
}

/// [`edge_lines`] in the owner's own frame, for display with a separate placement.
pub fn edge_lines_local(
    part: &Part,
    owner: impl Into<Owner>,
    tolerance: &Tolerance,
) -> Result<Vec<(EdgeKey, Vec<Point3>)>, MeshError> {
    sample_lines(part, owner.into(), tolerance, MeshFrame::Owner)
}

#[derive(Clone, Copy, PartialEq)]
enum MeshFrame {
    Part,
    Owner,
}

fn sample_lines(
    part: &Part,
    owner: Owner,
    tolerance: &Tolerance,
    frame: MeshFrame,
) -> Result<Vec<(EdgeKey, Vec<Point3>)>, MeshError> {
    part.validate_read()?;
    let members = part.owner_members(owner)?;
    let plans = EdgePlans::plan_all(part, &members, tolerance)?.plans;
    members
        .edges
        .iter()
        .map(|&key| {
            let edge = part.edge(key)?;
            let curve = match frame {
                MeshFrame::Part => edge.curve()?,
                MeshFrame::Owner => edge.curve_local(),
            };
            let points = plans
                .params(key)
                .iter()
                .map(|&t| curve.point(Umm(t)))
                .collect();
            Ok((key, points))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeshOrigin {
    Held,
    Rebound,
    Made,
}

/// A face's mesh for a request: one kept on the part, as it is or rebound, or one made and not yet
/// kept; or why the face could not be meshed.
enum Found {
    Mesh(Arc<KeptFaceMesh>, MeshOrigin),
    Failed { error: MeshError, flat: bool },
}

impl Found {
    /// The mesh lent without a copy, and whether this request made it; or why the face failed.
    fn first(&self) -> FirstMesh<'_> {
        match self {
            Self::Mesh(kept, origin) => FirstMesh::Meshed {
                mesh: Cow::Borrowed(&kept.mesh),
                made: *origin == MeshOrigin::Made,
            },
            Self::Failed { error, flat } => FirstMesh::Failed {
                error: error.clone(),
                flat: *flat,
            },
        }
    }
}

/// Each of `faces`' meshes, in the order given: the one kept for the tolerance, or one made. A
/// face that cannot be meshed does not stop the others; an error reading what is kept fails the
/// request.
fn face_meshes(
    scope: &MeshScope<'_>,
    faces: &[FaceKey],
    plans: &EdgePlans<'_>,
    tolerance: &Tolerance,
) -> Result<Vec<(FaceKey, Found)>, MeshError> {
    let (body, uv) = (scope.part(), scope.uv());
    let faces = faces
        .iter()
        .filter_map(|&f| scope.surface_face(f))
        .collect::<Vec<_>>();
    let mesh_face = |prepared: &&PreparedFace<'_>| {
        let face = prepared.key;
        let fits = |k: &KeptFaceMesh| k.tolerance == *tolerance && k.uv == uv;
        let kept = body.face_meshes(face)?.find(fits)?;
        if let Some(kept) = kept.as_ref().filter(|kept| kept.mesh.face() == face) {
            return Ok((face, Found::Mesh(kept.clone(), MeshOrigin::Held)));
        }
        let boundary: Arc<[_]> = prepared
            .record
            .loops()
            .iter()
            .flatten()
            .map(|coedge| (coedge.edge.key, coedge.edge.ends()))
            .collect();
        // A kept mesh that cannot be rebound is treated as not kept: the face is meshed again.
        let rebound = kept.and_then(|kept| {
            BoundaryReplacements::between(&kept.boundary, &boundary)
                .and_then(|to| kept.mesh.rebound(face, &to))
                .ok()
        });
        if let Some(mesh) = rebound {
            let rebound = KeptFaceMesh {
                tolerance: *tolerance,
                uv,
                mesh,
                boundary,
            };
            return Ok((face, Found::Mesh(Arc::new(rebound), MeshOrigin::Rebound)));
        }
        let found = match crate::mesh::first_mesh(scope, face, plans, LEAST, tolerance) {
            Ok(mesh) => {
                let made = KeptFaceMesh {
                    tolerance: *tolerance,
                    uv,
                    mesh,
                    boundary,
                };
                Found::Mesh(Arc::new(made), MeshOrigin::Made)
            }
            Err(failure) => Found::Failed {
                error: failure.error,
                flat: failure.flat,
            },
        };
        Ok((face, found))
    };
    const PARALLEL_FACES: usize = 16;
    if faces.len() < PARALLEL_FACES {
        faces.iter().map(mesh_face).collect()
    } else {
        faces.par_iter().map(mesh_face).collect()
    }
}

/// The face meshes and edge plans a request made or rebound, to keep on the part.
struct Publication {
    meshes: Vec<(FaceKey, Arc<KeptFaceMesh>)>,
    plans: Vec<(EdgeKey, Arc<EdgePlan>)>,
    slot: KeptSlot,
}

impl Publication {
    fn new(
        found: Vec<(FaceKey, Found)>,
        plans: Vec<(EdgeKey, Arc<EdgePlan>)>,
        slot: KeptSlot,
    ) -> Self {
        let meshes = found
            .into_iter()
            .filter_map(|(face, found)| match found {
                Found::Mesh(mesh, MeshOrigin::Rebound | MeshOrigin::Made) => Some((face, mesh)),
                Found::Mesh(_, MeshOrigin::Held) | Found::Failed { .. } => None,
            })
            .collect();
        Self {
            meshes,
            plans,
            slot,
        }
    }

    /// Keeps the meshes and plans in their slot, leaving the other slot as it is.
    fn keep(self, part: &Part) -> Result<(), MeshError> {
        for (face, mesh) in self.meshes {
            part.face_meshes(face)?.keep(self.slot, mesh)?;
        }
        for (edge, plan) in self.plans {
            part.edge_plans(edge)?.keep(self.slot, plan)?;
        }
        Ok(())
    }
}

/// The mesh of one body, sheet or wireframe, in the part's frame: its faces meshed on their own,
/// or taken as kept, then joined. `Err` only where the part cannot be read or planned; a face that
/// cannot be meshed, a point left out and an issue are listed in the result, with the issues
/// listed on the placed mesh. What the request made is kept on the part where every face was
/// meshed on its own and no point was left out, whatever the issues.
pub fn mesh(
    part: &Part,
    owner: impl Into<Owner>,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<BodyMesh, MeshError> {
    mesh_owner(part, owner.into(), tolerance, uv, false, MeshFrame::Part).map(|(mesh, _)| mesh)
}

/// [`mesh`] in the owner's own frame, for display with a separate placement.
pub fn mesh_local(
    part: &Part,
    owner: impl Into<Owner>,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<BodyMesh, MeshError> {
    mesh_owner(part, owner.into(), tolerance, uv, false, MeshFrame::Owner).map(|(mesh, _)| mesh)
}

/// [`mesh_local`], with the [`Provenance`] of the mesh it returns: for each of its points and
/// triangles where it came from.
pub fn mesh_local_with_provenance(
    part: &Part,
    owner: impl Into<Owner>,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<(BodyMesh, Provenance), MeshError> {
    mesh_owner(part, owner.into(), tolerance, uv, true, MeshFrame::Owner)
}

/// The mesh of `owner` in `frame`, with the provenance where `track` is true (else it is empty and
/// none of it is worked out).
fn mesh_owner(
    part: &Part,
    owner: Owner,
    tolerance: &Tolerance,
    uv: UvSource,
    track: bool,
    frame: MeshFrame,
) -> Result<(BodyMesh, Provenance), MeshError> {
    let scope = MeshScope::of_owner(part, owner, uv)?;
    let slot = kept_slot(*tolerance, base_tolerance(part, owner)?);
    let crate::mesh::Planned {
        plans,
        made: unkept,
    } = EdgePlans::plan_all(part, scope.members(), tolerance)?;
    let faces = scope.faces().map(|face| face.key).collect::<Vec<_>>();
    let found = face_meshes(&scope, &faces, &plans, tolerance)?;
    let first = found
        .iter()
        .map(|(face, found)| (*face, found.first()))
        .collect();
    let at = match frame {
        MeshFrame::Part => part.owner_placement(owner)?.rigid(),
        MeshFrame::Owner => golf_spaces::Rigid::IDENTITY,
    };
    let Joined {
        mesh,
        provenance,
        all_alone,
    } = crate::mesh::join_first(&scope, &plans, first, LEAST, tolerance, track, at);
    if all_alone && mesh.failed.is_empty() && mesh.not_joined.is_empty() {
        Publication::new(found, unkept, slot).keep(part)?;
    }
    Ok((mesh, provenance))
}

/// The results of several owners of one part, already made, as one mesh.
#[derive(Clone, Debug)]
pub struct PartMesh {
    /// The owners' meshes, joined in the order of the results.
    pub mesh: Mesh,
    /// Each owner's failed faces, in the order of the results.
    pub failed: Vec<(FaceKey, MeshError)>,
    /// Each owner's points not joined, in the order of the results.
    pub not_joined: Vec<NotJoined>,
    /// `None` if any owner's is `None`, else the largest. With no result, zero where
    /// `tolerance.chord` is above zero and finite, else `None`.
    pub deviation: Option<Error>,
    /// Each owner's issues: `Index` and `Collapsed` moved by the number of triangles before the
    /// owner's, `NotFinite`, `Side` and `Fans` by the number of points before it; then sorted,
    /// stably, by kind in the order [`Mesh::issues`] lists them: `NotFinite`, then `Index` and
    /// `Collapsed` together, then `Side`, then `Fans`.
    pub issues: Vec<MeshIssue>,
    /// Each owner's rule, moved by the number of points before it, joined.
    pub rule: SideRule,
}

/// Joins `results` in their order, with [`Mesh::extend`], one at a time. It makes no request: it
/// joins what the caller asks for, in one frame. It keeps the first result's buffers and moves
/// each later one's after them, so one owner costs no copy. It returns the first `Err` it reads,
/// or `PointLimit` as `Mesh::extend`, and reads no result after it.
pub fn join_owners(
    results: impl IntoIterator<Item = Result<BodyMesh, MeshError>>,
    tolerance: &Tolerance,
) -> Result<PartMesh, MeshError> {
    let mut joined: Option<PartMesh> = None;
    for result in results {
        let result = result?;
        let Some(all) = joined.as_mut() else {
            joined = Some(PartMesh {
                mesh: result.mesh,
                failed: result.failed,
                not_joined: result.not_joined,
                deviation: result.deviation,
                issues: result.issues,
                rule: result.rule,
            });
            continue;
        };
        let (points, triangles) = (all.mesh.positions.len(), all.mesh.triangles.len());
        all.mesh.extend(result.mesh)?;
        // `extend` checked that the points before this owner's are within `u32`.
        let points = points as u32;
        all.failed.extend(result.failed);
        all.not_joined.extend(result.not_joined);
        all.deviation = all.deviation.zip(result.deviation).map(|(a, b)| a.max(b));
        all.issues.extend(
            result
                .issues
                .into_iter()
                .map(|issue| moved(issue, points, triangles)),
        );
        all.rule.join(&result.rule, points);
    }
    let Some(mut joined) = joined else {
        let bounded = tolerance.chord > 0. && tolerance.chord.is_finite();
        return Ok(PartMesh {
            mesh: Mesh::default(),
            failed: Vec::new(),
            not_joined: Vec::new(),
            deviation: bounded.then_some(Error::ZERO),
            issues: Vec::new(),
            rule: SideRule::default(),
        });
    };
    joined.issues.sort_by_key(kind_order);
    Ok(joined)
}

/// `issue` of a mesh joined after `points` points and `triangles` triangles.
fn moved(issue: MeshIssue, points: u32, triangles: usize) -> MeshIssue {
    match issue {
        MeshIssue::Index { triangle } => MeshIssue::Index {
            triangle: triangle + triangles,
        },
        MeshIssue::Collapsed { triangle } => MeshIssue::Collapsed {
            triangle: triangle + triangles,
        },
        MeshIssue::NotFinite { point } => MeshIssue::NotFinite {
            point: point + points,
        },
        MeshIssue::Side {
            side,
            forward,
            backward,
        } => MeshIssue::Side {
            side: side.map(|p| p + points),
            forward,
            backward,
        },
        MeshIssue::Fans { point, fans } => MeshIssue::Fans {
            point: point + points,
            fans,
        },
    }
}

/// The place of `issue`'s kind in the order [`Mesh::issues`] lists them.
fn kind_order(issue: &MeshIssue) -> u8 {
    match issue {
        MeshIssue::NotFinite { .. } => 0,
        MeshIssue::Index { .. } | MeshIssue::Collapsed { .. } => 1,
        MeshIssue::Side { .. } => 2,
        MeshIssue::Fans { .. } => 3,
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::AccessError;
    use crate::geometry::ContextError;
    use crate::mesh::Triangle;
    use crate::mesh::test_parts::cube;
    use crate::part::Level;
    use crate::part::Operation;

    const TOLERANCE: Tolerance = Tolerance {
        chord: 0.01,
        angle: 0.5,
        max_length: 0.,
    };

    #[test]
    fn a_kept_mesh_that_cannot_be_rebound_is_meshed_again_and_replaced() {
        let part = cube();
        let faces = part.faces().map(|(face, _)| face).collect::<Vec<_>>();
        let owner = part.owners().next().expect("the cube is a body");
        mesh(&part, owner, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
        let kept = |face| {
            part.face_meshes(face)
                .expect("the face is the cube's")
                .find(|kept: &KeptFaceMesh| kept.tolerance == TOLERANCE)
                .expect("the part is current")
                .expect("the request keeps each face's mesh")
        };
        // Another face's mesh, with one coedge fewer than this face has.
        let mut other = KeptFaceMesh::clone(&kept(faces[1]));
        other.boundary = other.boundary[1..].into();
        let slot = kept_slot(
            TOLERANCE,
            base_tolerance(&part, owner).expect("the cube has a size"),
        );
        part.face_meshes(faces[0])
            .expect("the face is the cube's")
            .keep(slot, Arc::new(other))
            .expect("the part is current");

        let again =
            mesh(&part, owner, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes again");
        assert_eq!(again.made, 1);
        assert_eq!(kept(faces[0]).mesh.face(), faces[0]);
        let mut cold = part.fork().expect("an independent fork").0;
        cold.release(Level::EdgePoints, &faces)
            .expect("the fork is current");
        cold.release(Level::FaceMesh, &faces)
            .expect("the fork is current");
        let fresh = mesh(&cold, owner, &TOLERANCE, UvSource::Pcurve).expect("the cold cube meshes");
        assert_eq!(again.mesh, fresh.mesh);
    }

    #[test]
    fn reading_a_kept_face_mesh_of_an_ended_edit_fails_the_request() {
        let mut operation = Operation::new(cube()).expect("the cube is current");
        let pending = operation.snapshot().expect("the edit has a version");
        let owner = pending.owners().next().expect("the cube is a body");
        let scope =
            MeshScope::of_owner(&pending, owner, UvSource::Pcurve).expect("the edit is open");
        let plans = EdgePlans::plan_all(&pending, scope.members(), &TOLERANCE)
            .expect("the edit is open")
            .plans;
        let faces = scope.faces().map(|face| face.key).collect::<Vec<_>>();
        drop(operation);
        let read = face_meshes(&scope, &faces, &plans, &TOLERANCE).map(|_| ());
        assert_eq!(
            read,
            Err(MeshError::Access(AccessError::Context(
                ContextError::Aborted
            )))
        );
    }

    /// A face key for hand-built meshes.
    fn face() -> FaceKey {
        FaceKey::from_parts(1, 1).expect("a version of one is not zero")
    }

    /// A result of `points` points at the origin and the given triangles, listing `issues`.
    fn result(
        points: usize,
        triangles: &[[u32; 3]],
        issues: Vec<MeshIssue>,
        deviation: f64,
    ) -> BodyMesh {
        let face = face();
        BodyMesh {
            owner: Owner::Body(
                crate::geometry::BodyKey::from_parts(1, 1).expect("a version of one is not zero"),
            ),
            mesh: Mesh {
                positions: vec![Point3::ZERO; points],
                triangles: triangles
                    .iter()
                    .map(|&vertices| Triangle {
                        vertices,
                        face,
                        normals: [Vector3::Z; 3],
                    })
                    .collect(),
            },
            deviation: Some(Error::estimated(deviation)),
            over_tolerance: Vec::new(),
            record: golf_spaces::Record::default(),
            made: 0,
            failed: Vec::new(),
            not_joined: Vec::new(),
            issues,
            rule: SideRule::default(),
        }
    }

    #[test]
    fn joined_owners_move_each_issue_past_the_points_and_triangles_before_it_and_keep_kind_order() {
        let side = MeshIssue::Side {
            side: [0, 1],
            forward: 1,
            backward: 0,
        };
        let first = BodyMesh {
            rule: SideRule::new([[0, 1]]),
            ..result(
                5,
                &[[0, 1, 2], [0, 2, 3]],
                vec![side.clone(), MeshIssue::Fans { point: 4, fans: 2 }],
                0.1,
            )
        };
        let second = BodyMesh {
            rule: SideRule::new([[1, 2]]),
            ..result(
                3,
                &[[0, 1, 2]],
                vec![
                    MeshIssue::Collapsed { triangle: 0 },
                    MeshIssue::Fans { point: 0, fans: 2 },
                ],
                0.2,
            )
        };
        let joined = join_owners([Ok(first), Ok(second)], &TOLERANCE).expect("the owners join");
        assert_eq!(
            joined.issues,
            vec![
                MeshIssue::Collapsed { triangle: 2 },
                side,
                MeshIssue::Fans { point: 4, fans: 2 },
                MeshIssue::Fans { point: 5, fans: 2 },
            ]
        );
        assert_eq!(
            joined
                .mesh
                .triangles
                .iter()
                .map(|t| t.vertices)
                .collect::<Vec<_>>(),
            vec![[0, 1, 2], [0, 2, 3], [5, 6, 7]]
        );
        assert_eq!(joined.deviation, Some(Error::estimated(0.2)));
        assert_eq!(joined.rule, SideRule::new([[0, 1], [6, 7]]));
        let mut unbounded = result(3, &[], Vec::new(), 0.);
        unbounded.deviation = None;
        let either = join_owners(
            [Ok(result(3, &[], Vec::new(), 0.1)), Ok(unbounded)],
            &TOLERANCE,
        )
        .expect("the owners join");
        assert_eq!(either.deviation, None);
        let none = join_owners(std::iter::empty(), &TOLERANCE).expect("nothing to join");
        assert_eq!(
            (none.mesh, none.issues, none.deviation, none.rule),
            (
                Mesh::default(),
                Vec::new(),
                Some(Error::ZERO),
                SideRule::default()
            )
        );
    }

    #[test]
    fn joining_owners_stops_at_the_first_error_and_moves_one_result_without_a_copy() {
        let mut read = 0;
        let results = [
            Ok(result(3, &[], Vec::new(), 0.)),
            Err(MeshError::PointLimit),
            Ok(result(3, &[], Vec::new(), 0.)),
        ]
        .into_iter()
        .inspect(|_| read += 1);
        assert_eq!(
            join_owners(results, &TOLERANCE).map(|_| ()),
            Err(MeshError::PointLimit)
        );
        assert_eq!(read, 2);
        let one = result(3, &[[0, 1, 2]], Vec::new(), 0.);
        let buffer = one.mesh.positions.as_ptr();
        let joined = join_owners([Ok(one)], &TOLERANCE).expect("one owner joins");
        assert_eq!(joined.mesh.positions.as_ptr(), buffer);
    }
}
