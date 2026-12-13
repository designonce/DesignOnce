/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sheets thickened into solids, and sheets moved along their faces' normals.

use core::f64::consts::TAU;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::EdgeFaces;
use golf_core::geometry::OffsetParameters;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BodyKey;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::SheetKey;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::rounding::Sign;

use super::sew::Patch;
use super::sew::Source;
use super::sew::as_bodies;
use super::sew::remove_sheet;
use super::sew::sew_patches;
use super::sew::turn_outward;
use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Run;
use crate::check::Empty;
use crate::check::validate;
use crate::offset::moved_surface;
use crate::orient;
use crate::planar::check_ahead;
use crate::planar::flat;
use crate::planar::segment;
use crate::resurface;
use crate::resurface::CanalCut;
use crate::resurface::Path;
use crate::resurface::Shape;

/// Replaces each of `sheets` with a solid: the sheet's faces turned over, the faces moved by
/// `distance` along their normals (against them where negative), and a face along each boundary
/// edge between the two. Where two faces meet at a crease, the moved faces are rounded about it
/// where the move takes them apart and trimmed where they meet where it takes them into each
/// other. Gives one solid for each of `sheets`, in their order: a sheet given more than once is
/// thickened once, and its solid given at each place.
///
/// # Errors
///
/// [`OpError::Invalid`] when `sheets` is empty or a sheet is closed. It is also
/// [`OpError::Invalid`] when `distance` is zero or not finite, or no more than the sheet's largest
/// face or edge tolerance, so that no solid is thinner than that. [`OpError::Invalid`], or
/// [`OpError::FaceNotMoved`] in an [`OpError::Context`], when `distance` is past a face's own
/// limit, such as a cylinder's axis. [`OpError::Unsupported`] when a crease or boundary edge needs
/// a new face with no closed form, or creases meet at a vertex in a way it does not build.
/// [`OpError::Operation`] when a key of `sheets` is not a sheet of the part. Other errors when a
/// record of the part cannot be read or the result is not valid.
pub fn thicken(
    part: &mut Part,
    sheets: &[SheetKey],
    distance: f64,
) -> Result<(Vec<BodyKey>, OperationRecord), OpError> {
    let mut bodies = Vec::new();
    let record = part.edit_with_report(|operation| {
        bodies = apply_thicken(operation, sheets, distance)?;
        Ok::<_, OpError>(())
    })?;
    Ok((bodies, record))
}

/// [`thicken`] in the caller's operation, validating its result.
///
/// # Errors
///
/// The errors of [`thicken`].
pub fn apply_thicken(
    operation: &mut Operation,
    sheets: &[SheetKey],
    distance: f64,
) -> Result<Vec<BodyKey>, OpError> {
    check_distance(distance)?;
    if sheets.is_empty() {
        return Err(OpError::Invalid("no sheets given"));
    }
    operation.step(|operation| {
        let made = sheets.iter().try_fold(HashMap::new(), |mut made, &sheet| {
            if let Entry::Vacant(entry) = made.entry(sheet) {
                entry.insert(thicken_sheet(operation, sheet, distance)?);
            }
            Ok::<_, OpError>(made)
        })?;
        validate(operation, Empty::Refused)?;
        Ok(sheets.iter().map(|sheet| made[sheet]).collect())
    })
}

/// Replaces every sheet of the operation's part with the sheet of its faces moved by `distance`
/// along their normals, rounded and trimmed at creases as [`thicken`] moves them.
pub(crate) fn apply_offset_sheets(
    operation: &mut Operation,
    distance: f64,
    opened: crate::offset::Opened,
) -> Result<(), OpError> {
    let sheets = operation
        .part()?
        .sheets()
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    if sheets.is_empty() {
        return Ok(());
    }
    check_distance(distance)?;
    operation.step(|operation| {
        for sheet in sheets {
            let mut moved = Moved::of(operation.part()?, sheet, distance)?;
            if opened == crate::offset::Opened::Sharp && !moved.rounds.is_empty() {
                return Err(OpError::Unsupported(
                    "a sharp offset of a sheet whose faces move apart at a crease",
                ));
            }
            let mut patches = moved.patches(operation.part()?)?;
            patches.append(&mut moved.rounds);
            replace(operation, sheet, &patches, moved.tolerance)?;
        }
        validate(operation, Empty::Allowed)
    })
}

fn check_distance(distance: f64) -> Result<(), OpError> {
    match distance.is_finite() && distance != 0. {
        true => Ok(()),
        false => Err(OpError::Invalid("moving a sheet needs a non-zero distance")),
    }
}

fn thicken_sheet(
    operation: &mut Operation,
    sheet: SheetKey,
    distance: f64,
) -> Result<BodyKey, OpError> {
    let part = operation.part()?;
    let uses = Uses::of(part, sheet)?;
    if distance.abs() <= uses.tolerance {
        return Err(OpError::Invalid(
            "moving a sheet by a distance no more than its largest face or edge tolerance",
        ));
    }
    let mut moved = Moved::from_uses(part, uses, distance)?;
    if moved.boundary.is_empty() {
        return Err(OpError::Invalid(
            "thickening a closed sheet, which has no boundary for side faces to join its two sides",
        ));
    }
    let mut patches = moved
        .faces
        .iter()
        .map(|face| own_patch(part, face.face, &moved))
        .collect::<Result<Vec<_>, _>>()?;
    patches.extend(moved.patches(part)?);
    patches.append(&mut moved.rounds);
    patches.append(&mut moved.ends);
    let sides = moved
        .boundary
        .iter()
        .map(|&(edge, face)| side_patch(part, edge, face, &moved, distance))
        .collect::<Result<Vec<_>, _>>()?;
    patches.extend(sides);
    let made = replace(operation, sheet, &patches, moved.tolerance)?;
    let made = turn_outward(operation, &[made])?;
    match as_bodies(operation, &made)?.as_slice() {
        [body] => Ok(*body),
        _ => Err(OpError::Invalid(
            "a thickened sheet that makes more than one solid",
        )),
    }
}

/// Replaces `sheet` with one sheet sewn from `patches`, given in its frame, with its placement and
/// colour, and gives the new sheet.
fn replace(
    operation: &mut Operation,
    sheet: SheetKey,
    patches: &[Patch],
    tolerance: f64,
) -> Result<SheetKey, OpError> {
    let record = operation.part()?.sheet(sheet)?;
    let (placement, colour) = (record.placement, record.colour);
    let made = match sew_patches(operation, patches, tolerance, colour)?.as_slice() {
        [made] => *made,
        _ => return Err(OpError::Invalid("a moved sheet whose faces do not join")),
    };
    let changes = remove_sheet(operation, sheet)?;
    let made = changes.sheet(made)?.unwrap_or(made);
    let mut batch = operation.batch()?;
    let owner = batch.sheet(made)?;
    batch.set_owner_placement(owner.into(), placement)?;
    let changes = batch.materialize()?.changes().clone();
    Ok(changes.sheet(made)?.unwrap_or(made))
}

/// How the faces of a sheet meet at one of its edges.
#[derive(Clone, Copy)]
enum Around {
    /// Two faces, or one face twice, tangent along the edge, or at so small an angle that a face
    /// rounded about the edge would be no wider than the sheet's tolerance.
    Inner,
    /// One face, once.
    Boundary(FaceKey),
    /// Two faces at an angle, which the move takes apart where `opens` and into each other where
    /// not.
    Crease { faces: [FaceKey; 2], opens: bool },
}

/// How the sheet's faces meet at `edge`, which `uses` coedges of them run along, as they move by
/// `distance`, with `tolerance` the sheet's. Refuses two faces whose normals are opposite along the
/// edge.
fn around(
    part: &Part,
    edge: EdgeKey,
    uses: usize,
    distance: f64,
    tolerance: f64,
) -> Result<Around, OpError> {
    let view = part.edge(edge)?;
    match (view.faces_around()?, uses) {
        (EdgeFaces::Two(faces), _) => {
            let (start, end) = view.range();
            let turn = view.dihedral(Umm((start.0 + end.0) / 2.))? - core::f64::consts::PI;
            let angle = turn.abs();
            if core::f64::consts::PI - angle <= PARALLEL {
                return Err(OpError::Unsupported(
                    "moving a sheet whose faces fold back onto each other at an edge",
                ));
            }
            if angle <= PARALLEL || distance.abs() * angle <= tolerance {
                return Ok(Around::Inner);
            }
            Ok(Around::Crease {
                faces,
                opens: (turn > 0.) == (distance > 0.),
            })
        }
        (EdgeFaces::One(_), 2) => Ok(Around::Inner),
        (EdgeFaces::One(face), _) => Ok(Around::Boundary(face)),
        (EdgeFaces::None, _) => Err(OpError::Invalid("a sheet's edge with no face")),
    }
}

/// A sheet's faces moved along their normals, in the sheet's frame.
struct Moved {
    faces: Vec<MovedFace>,
    /// Each face's moved copy of each of its edges. The faces at a crease that opens each have
    /// their own; the faces at any other edge share one.
    edges: HashMap<(EdgeKey, FaceKey), MovedEdge>,
    /// The free line or circle of each edge whose curve is one raised from a pcurve, so that the
    /// side faces can find their own pcurves on it, as the edge runs.
    own: HashMap<EdgeKey, Run>,
    /// The boundary edges, each with its face, in the order the faces' loops reach them.
    boundary: Vec<(EdgeKey, FaceKey)>,
    /// The faces about each crease that opens, and about each corner where only such creases
    /// meet, between the moved faces there.
    rounds: Vec<Patch>,
    /// The flat face between the two side faces where a crease that opens meets the boundary.
    ends: Vec<Patch>,
    /// The largest tolerance of the sheet's faces and edges.
    tolerance: f64,
}

struct MovedFace {
    face: FaceKey,
    surface: Arc<Placed<Surface>>,
    parameters: OffsetParameters,
    same: bool,
}

/// An edge's curve moved with its faces.
#[derive(Clone)]
struct MovedEdge {
    curve: Arc<SpaceCurve>,
    /// The edge's range on the moved curve.
    from: f64,
    to: f64,
    /// What to take from the origin of a face's moved pcurve for it to share the moved curve's
    /// `u`, where it can.
    shift: Option<f64>,
    /// Whether the moved curve is the edge's curve moved, a line or a circle, rather than raised
    /// from a pcurve.
    closed_form: bool,
}

impl MovedEdge {
    fn run(&self) -> Run {
        Run {
            curve: self.curve.clone(),
            from: self.from,
            to: self.to,
            pcurve: None,
            source: None,
        }
    }

    /// The moved point of the edge's start, or of its end.
    fn point(&self, at_start: bool) -> Point3 {
        self.curve.point(Umm(match at_start {
            true => self.from,
            false => self.to,
        }))
    }
}

/// A crease and its two faces.
type Crease = (EdgeKey, [FaceKey; 2]);

/// An edge and one face at it, which moved edges are keyed by.
type OnFace = (EdgeKey, FaceKey);

/// The faces and edges of a sheet that meet at one vertex.
#[derive(Default)]
struct AtVertex {
    faces: Vec<FaceKey>,
    edges: Vec<EdgeKey>,
}

/// A sheet's faces, edges and vertices, each in the order the faces' loops reach it.
struct Uses {
    faces: Vec<FaceKey>,
    edges: Vec<EdgeKey>,
    /// The face of each coedge along each edge.
    faces_at: HashMap<EdgeKey, Vec<FaceKey>>,
    vertices: Vec<VertexKey>,
    at_vertex: HashMap<VertexKey, AtVertex>,
    /// The largest tolerance of the faces and edges.
    tolerance: f64,
}

impl Uses {
    fn of(part: &Part, sheet: SheetKey) -> Result<Self, OpError> {
        let shell = part.sheet(sheet)?.shell;
        let mut uses = Self {
            faces: part.shell_record(shell)?.face_keys().collect(),
            edges: Vec::new(),
            faces_at: HashMap::new(),
            vertices: Vec::new(),
            at_vertex: HashMap::new(),
            tolerance: 0.,
        };
        for &face in &uses.faces {
            let record = part.face_record(face)?;
            uses.tolerance = uses.tolerance.max(record.tolerance());
            for coedge in record.loops().iter().flatten() {
                let key = coedge.edge.key;
                let at = uses.faces_at.entry(key).or_default();
                if at.is_empty() {
                    uses.edges.push(key);
                    uses.tolerance = uses.tolerance.max(part.edge_record(key)?.tolerance());
                }
                at.push(face);
                for vertex in part.edge_record(key)?.ends() {
                    let here = uses.at_vertex.entry(vertex).or_insert_with(|| {
                        uses.vertices.push(vertex);
                        AtVertex::default()
                    });
                    if !here.faces.contains(&face) {
                        here.faces.push(face);
                    }
                    if !here.edges.contains(&key) {
                        here.edges.push(key);
                    }
                }
            }
        }
        Ok(uses)
    }
}

/// Where a sheet's vertices move.
struct MovedVertices {
    /// Where each face moves each of its vertices: along its normal, or onto where the faces meet
    /// at a crease that closes.
    points: HashMap<(VertexKey, FaceKey), Point3>,
    /// The vertices moved onto where the faces meet at a crease that closes.
    trimmed: HashSet<VertexKey>,
    /// Each vertex inside the sheet where only creases that open meet, with those creases.
    corners: Vec<(VertexKey, Vec<Crease>)>,
    /// Each vertex where one crease that opens meets the boundary, with the crease and its faces.
    boundary_ends: Vec<(VertexKey, EdgeKey, [FaceKey; 2])>,
}

/// A sheet as it moves by `distance`: its faces, edges and vertices, and how its faces meet at
/// each edge.
struct Moving<'a> {
    part: &'a Part,
    uses: Uses,
    arounds: HashMap<EdgeKey, Around>,
    distance: f64,
}

impl Moving<'_> {
    /// The creases that open where `opens`, and those that close where not, each with its faces.
    fn creases(&self, opens: bool) -> impl Iterator<Item = Crease> + '_ {
        self.uses
            .edges
            .iter()
            .filter_map(move |&edge| match self.arounds[&edge] {
                Around::Crease { faces, opens: o } if o == opens => Some((edge, faces)),
                _ => None,
            })
    }

    /// The boundary edges among `edges`, each with its face.
    fn boundary<'b>(
        &'b self,
        edges: &'b [EdgeKey],
    ) -> impl Iterator<Item = (EdgeKey, FaceKey)> + 'b {
        edges.iter().filter_map(|&edge| match self.arounds[&edge] {
            Around::Boundary(face) => Some((edge, face)),
            _ => None,
        })
    }

    /// The smooth edge at `vertex` where a recorded canal face touches a plane, with the canal
    /// face and the plane, where there is one.
    fn touches_canal(&self, vertex: VertexKey) -> Result<Option<(EdgeKey, [FaceKey; 2])>, OpError> {
        for &edge in &self.uses.at_vertex[&vertex].edges {
            if !matches!(self.arounds[&edge], Around::Inner) {
                continue;
            }
            if let Some(faces) = canal_and_plane(self.part, edge)? {
                return Ok(Some((edge, faces)));
            }
        }
        Ok(None)
    }

    fn faces(&self) -> Result<Vec<MovedFace>, OpError> {
        self.uses
            .faces
            .iter()
            .map(|&face| {
                let moved = moved_surface(self.part, face, self.distance)?;
                if moved.parameters.reverses_orientation() {
                    return Err(OpError::Unsupported(
                        "moving a face whose parameters the move turns over",
                    ));
                }
                Ok(MovedFace {
                    face,
                    surface: Arc::new(moved.surface),
                    parameters: moved.parameters,
                    same: moved.same,
                })
            })
            .collect()
    }

    /// Where the two moved faces at each crease that closes meet.
    fn meets(
        &self,
        by_face: &HashMap<FaceKey, &MovedFace>,
    ) -> Result<HashMap<EdgeKey, Path>, OpError> {
        self.creases(false)
            .map(|(edge, faces)| {
                let shape = meeting_of(
                    self.part,
                    edge,
                    faces,
                    by_face,
                    self.distance,
                    self.uses.tolerance,
                )?;
                Ok((edge, shape))
            })
            .collect()
    }

    fn vertices(
        &self,
        by_face: &HashMap<FaceKey, &MovedFace>,
        meets: &HashMap<EdgeKey, Path>,
    ) -> Result<MovedVertices, OpError> {
        let part = self.part;
        let mut moved = MovedVertices {
            points: self
                .uses
                .vertices
                .iter()
                .flat_map(|&vertex| {
                    self.uses.at_vertex[&vertex]
                        .faces
                        .iter()
                        .map(move |&face| (vertex, face))
                })
                .map(|(vertex, face)| {
                    let p = part.vertex(vertex)?.point_local();
                    let normal = part.face(face)?.surface_normal_at_local(p)?;
                    Ok(((vertex, face), p + normal * self.distance))
                })
                .collect::<Result<_, OpError>>()?,
            trimmed: HashSet::new(),
            corners: Vec::new(),
            boundary_ends: Vec::new(),
        };
        for &vertex in &self.uses.vertices {
            let here = &self.uses.at_vertex[&vertex];
            let creases = here
                .edges
                .iter()
                .filter_map(|&edge| match self.arounds[&edge] {
                    Around::Crease { faces, opens } => Some((edge, faces, opens)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let Some(&(first, [a, b], opens)) = creases.first() else {
                continue;
            };
            if creases.iter().any(|&(.., o)| o != opens) {
                return Err(OpError::Unsupported(
                    "moving a sheet at a vertex where a crease that opens meets one that closes",
                ));
            }
            let sides = self.boundary(&here.edges).collect::<Vec<_>>();
            let [start, end] = part.edge_record(first)?.ends();
            let guess = moved.points[&(vertex, a)];
            let met = match (opens, creases.len(), sides.as_slice()) {
                // The vertex of a closed crease that meets no other crease.
                (true, 1, []) if start == end => None,
                (false, 1, []) if start == end => {
                    let shape = &meets[&first];
                    Some(shape.at(shape.nearest(guess)?)?)
                }
                (true, 1, [_, _]) => {
                    moved.boundary_ends.push((vertex, first, [a, b]));
                    None
                }
                // The end of a law fillet's canal, where the creases' rounded faces end on one
                // circle about the vertex, the same for both.
                (true, 2, []) if here.edges.len() == 3 && self.touches_canal(vertex)?.is_some() => {
                    None
                }
                (true, 2.., []) => {
                    let around = creases
                        .iter()
                        .map(|&(edge, faces, _)| (edge, faces))
                        .collect::<Vec<_>>();
                    moved.corners.push((vertex, around));
                    None
                }
                (false, 3, []) if here.faces.len() == 3 => {
                    let third = here
                        .faces
                        .iter()
                        .find(|&&f| f != a && f != b)
                        .ok_or(OpError::Invalid("a corner of three faces with two"))?;
                    Some(resurface::onto(
                        meets[&first].clone(),
                        &by_face[third].surface,
                        guess,
                    )?)
                }
                // The end of a law fillet's canal: where the canal's contact with the plane it
                // touches, moved, meets the third face's moved plane.
                (false, 2, []) if here.edges.len() == 3 => {
                    let (inner, [_, plane]) =
                        self.touches_canal(vertex)?.ok_or(OpError::Unsupported(
                            "trimming the faces at a vertex of two creases and a smooth edge \
                             other than at a law fillet's end",
                        ))?;
                    let third = here
                        .faces
                        .iter()
                        .find(|f| !part.edge_faces(inner).is_ok_and(|on| on.contains(f)))
                        .ok_or(OpError::Invalid("a vertex of three faces with two"))?;
                    let moved = contact_moved(part, inner, plane, self.distance)?;
                    Some(resurface::onto(
                        Path::Curve(moved),
                        &by_face[third].surface,
                        guess,
                    )?)
                }
                (false, 1, &[(e1, f1), (e2, f2)])
                    if here.edges.len() == 3 && ([f1, f2] == [a, b] || [f2, f1] == [a, b]) =>
                {
                    Some(boundary_meeting(
                        part,
                        meets[&first].clone(),
                        [(e1, f1), (e2, f2)],
                        guess,
                        self.uses.tolerance,
                    )?)
                }
                (true, ..) => {
                    return Err(OpError::Unsupported(
                        "rounding the creases at a vertex other than a corner inside the sheet \
                         or one crease at its boundary",
                    ));
                }
                (false, ..) => {
                    return Err(OpError::Unsupported(
                        "trimming the faces at a vertex other than three creases at a corner or \
                         one crease at the boundary",
                    ));
                }
            };
            if let Some(q) = met {
                moved
                    .points
                    .extend(here.faces.iter().map(|&face| ((vertex, face), q)));
                moved.trimmed.insert(vertex);
            }
        }
        Ok(moved)
    }

    /// Each face's moved copy of each of its edges.
    fn edges(
        &self,
        by_face: &HashMap<FaceKey, &MovedFace>,
        meets: &HashMap<EdgeKey, Path>,
        vertices: &MovedVertices,
    ) -> Result<HashMap<(EdgeKey, FaceKey), MovedEdge>, OpError> {
        let copies = self
            .uses
            .edges
            .iter()
            .map(|&edge| self.edge_copies(edge, by_face, meets, vertices))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(copies.into_iter().flatten().collect())
    }

    /// The moved copies of `edge`, each with the face it is for: one that its faces share, or one
    /// for each face at a crease that opens.
    fn edge_copies(
        &self,
        edge: EdgeKey,
        by_face: &HashMap<FaceKey, &MovedFace>,
        meets: &HashMap<EdgeKey, Path>,
        vertices: &MovedVertices,
    ) -> Result<Vec<(OnFace, MovedEdge)>, OpError> {
        let (part, distance, tolerance) = (self.part, self.distance, self.uses.tolerance);
        let [start, end] = part.edge_record(edge)?.ends();
        let ends_on = |face: FaceKey| {
            [
                vertices.points[&(start, face)],
                vertices.points[&(end, face)],
            ]
        };
        let trims = vertices.trimmed.contains(&start) || vertices.trimmed.contains(&end);
        match self.arounds[&edge] {
            Around::Crease {
                faces,
                opens: false,
            } => {
                let moved = trimmed_edge(part, edge, &meets[&edge], ends_on(faces[0]), tolerance)?;
                Ok(faces.map(|face| ((edge, face), moved.clone())).to_vec())
            }
            Around::Crease { faces, opens: true } => faces
                .into_iter()
                .map(|face| {
                    let ends = trims.then(|| ends_on(face));
                    let moved =
                        moved_edge(part, edge, &[face], by_face, ends, distance, tolerance)?;
                    Ok(((edge, face), moved))
                })
                .collect(),
            Around::Inner | Around::Boundary(_) => {
                let at = self.uses.faces_at[&edge]
                    .iter()
                    .fold(Vec::new(), |mut at, &face| {
                        if !at.contains(&face) {
                            at.push(face);
                        }
                        at
                    });
                let first = *at.first().ok_or(OpError::Invalid("an edge with no face"))?;
                let ends = trims.then(|| ends_on(first));
                let moved = moved_edge(part, edge, &at, by_face, ends, distance, tolerance)?;
                Ok(at
                    .into_iter()
                    .map(|face| ((edge, face), moved.clone()))
                    .collect())
            }
        }
    }
}

impl Moved {
    fn of(part: &Part, sheet: SheetKey, distance: f64) -> Result<Self, OpError> {
        Self::from_uses(part, Uses::of(part, sheet)?, distance)
    }

    fn from_uses(part: &Part, uses: Uses, distance: f64) -> Result<Self, OpError> {
        let tolerance = uses.tolerance;
        let arounds = uses
            .edges
            .iter()
            .map(|&edge| {
                let count = uses.faces_at[&edge].len();
                Ok((edge, around(part, edge, count, distance, tolerance)?))
            })
            .collect::<Result<HashMap<_, _>, OpError>>()?;
        let moving = Moving {
            part,
            uses,
            arounds,
            distance,
        };
        let faces = moving.faces()?;
        let by_face = faces.iter().map(|f| (f.face, f)).collect::<HashMap<_, _>>();
        let meets = moving.meets(&by_face)?;
        let vertices = moving.vertices(&by_face, &meets)?;
        let edges = moving.edges(&by_face, &meets, &vertices)?;
        let rounds = moving
            .creases(true)
            .map(|(edge, faces)| rounded(part, edge, faces, &edges, distance, tolerance))
            .chain(vertices.corners.iter().map(|(vertex, creases)| {
                corner(part, *vertex, creases, &edges, distance, tolerance)
            }))
            .collect::<Result<Vec<_>, _>>()?;
        let ends = vertices
            .boundary_ends
            .iter()
            .map(|&(vertex, edge, faces)| flat_end(part, vertex, edge, faces, &edges, tolerance))
            .collect::<Result<Vec<_>, _>>()?;
        let own = moving
            .uses
            .edges
            .iter()
            .map(|&edge| Ok(free_form(part, edge)?.map(|run| (edge, run))))
            .filter_map(Result::transpose)
            .collect::<Result<HashMap<_, _>, OpError>>()?;
        let boundary = moving.boundary(&moving.uses.edges).collect();
        Ok(Self {
            faces,
            edges,
            own,
            boundary,
            rounds,
            ends,
            tolerance,
        })
    }

    /// The moved faces, each with its face's loops on its moved curves.
    fn patches(&self, part: &Part) -> Result<Vec<Patch>, OpError> {
        self.faces
            .iter()
            .map(|moved| {
                let record = part.face_record(moved.face)?;
                let loops = record
                    .loops()
                    .iter()
                    .map(|l| {
                        l.iter()
                            .map(|c| {
                                let edge = &self.edges[&(c.edge.key, moved.face)];
                                let pcurve = match (edge.shift, &c.pcurve) {
                                    (Some(shift), Some(p)) => {
                                        let mapped = moved.parameters.pcurve(p)?;
                                        Some(Arc::new(Pcurve::at_origin(
                                            mapped.curve().clone(),
                                            mapped.isometry(),
                                            mapped.origin() - shift,
                                        )?))
                                    }
                                    _ => None,
                                };
                                let (from, to) = match c.reversed {
                                    true => (edge.to, edge.from),
                                    false => (edge.from, edge.to),
                                };
                                Ok(Run {
                                    curve: edge.curve.clone(),
                                    from,
                                    to,
                                    pcurve,
                                    source: None,
                                })
                            })
                            .collect::<Result<Vec<_>, OpError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Patch {
                    surface: moved.surface.clone(),
                    same_sense: moved.same,
                    loops,
                    face_tolerance: record.tolerance(),
                    edge_tolerance: self.tolerance,
                    source: Source::Own(Entity::Face(moved.face)),
                })
            })
            .collect()
    }
}

/// Where the moved surfaces of `faces`, the faces at crease `edge`, meet near it.
fn meeting_of(
    part: &Part,
    edge: EdgeKey,
    [a, b]: [FaceKey; 2],
    by_face: &HashMap<FaceKey, &MovedFace>,
    distance: f64,
    tolerance: f64,
) -> Result<Path, OpError> {
    let record = part.edge_record(edge)?;
    // A law fillet's canal ends on a plane where the moved plane cuts the moved canal.
    for [canal, plane] in [[a, b], [b, a]] {
        let Some(flat) = flat(part, plane) else {
            continue;
        };
        let moved = crate::planar::Flat {
            point: flat.point + flat.normal * distance,
            normal: flat.normal,
        };
        if let Some(cut) = CanalCut::of(&by_face[&canal].surface, moved) {
            return Ok(Path::Cut(Box::new(cut?)));
        }
    }
    let old = Shape::of_edge(record).ok_or(OpError::Unsupported(
        "trimming the faces at a crease that is not a line or circle",
    ))?;
    let samples = resurface::samples(record);
    let middle = samples[samples.len() / 2];
    let near = middle + part.face(a)?.surface_normal_at_local(middle)? * distance;
    resurface::meeting(
        &by_face[&a].surface,
        &by_face[&b].surface,
        &samples,
        near,
        distance.abs().max(tolerance),
        old,
    )
    .map(Path::Shape)
}

/// The side face along boundary edge `edge` of `face`, with the point at the middle of the edge,
/// its direction there and the face's normal there.
struct Side {
    surface: Arc<Placed<Surface>>,
    at: Point3,
    along: Vector3,
    normal: Vector3,
}

fn side_of(part: &Part, edge: EdgeKey, face: FaceKey) -> Result<Side, OpError> {
    let record = part.edge_record(edge)?;
    let curve = record.owned_curve_local();
    let middle = Umm((record.range().0.0 + record.range().1.0) / 2.);
    let at = curve.point(middle);
    let along =
        direction(record, middle.0).ok_or(OpError::Invalid("a boundary edge with no direction"))?;
    let normal = part.face(face)?.surface_normal_at_local(at)?;
    let surface = side_surface(part, edge, face, at, along, normal)?;
    Ok(Side {
        surface,
        at,
        along,
        normal,
    })
}

/// Where the trimmed crease `shape` ends at a boundary vertex whose boundary edges are `sides`,
/// each with its face: on the side faces of both. Refuses side faces that are not planes or that
/// the crease's moved faces do not meet at one point.
fn boundary_meeting(
    part: &Part,
    shape: Path,
    sides: [(EdgeKey, FaceKey); 2],
    guess: Point3,
    tolerance: f64,
) -> Result<Point3, OpError> {
    let [first, second] = sides.map(|(edge, face)| side_of(part, edge, face));
    let (first, second) = (first?.surface, second?.surface);
    let met = resurface::onto(shape, &first, guess)?;
    let off_plane = |surface: &Placed<Surface>| match *surface.as_geometry() {
        Surface::Plane(_) => {
            let normal = surface.isometry.rotation() * Vector3::Z;
            (met - surface.isometry * Point3::ZERO).dot(normal).abs() > tolerance
        }
        _ => true,
    };
    match off_plane(&first) || off_plane(&second) {
        true => Err(OpError::Unsupported(
            "trimming the faces at a crease that meets the boundary where its side faces are \
             not planes through one point of it",
        )),
        false => Ok(met),
    }
}

/// The moved copy of crease `edge`, shared by its two faces, on `shape` where their moved
/// surfaces meet, from `ends[0]` to `ends[1]`. Refuses a line that runs against the edge or no
/// more than `tolerance` along it.
fn trimmed_edge(
    part: &Part,
    edge: EdgeKey,
    shape: &Path,
    ends: [Point3; 2],
    tolerance: f64,
) -> Result<MovedEdge, OpError> {
    let record = part.edge_record(edge)?;
    let curve = record.owned_curve_local();
    let (from, to) = (record.range().0.0, record.range().1.0);
    let [start, end] = record.ends();
    let run = match shape {
        Path::Shape(Shape::Line { .. }) => {
            let before = curve.point(Umm(to)) - curve.point(Umm(from));
            check_ahead(before, ends[0], ends[1], tolerance)?;
            segment(ends[0], ends[1])?
        }
        Path::Shape(Shape::Circle { centre, normal, .. }) => {
            let way = curve.tangent(Umm(from)) * (to - from).signum();
            arc_through(*centre, *normal, ends, way, start == end)?
        }
        Path::Cut(cut) => cut.run(ends[0], ends[1])?,
        Path::Curve(_) => {
            return Err(OpError::Invalid(
                "a crease trimmed along a curve of its own",
            ));
        }
    };
    Ok(MovedEdge {
        curve: run.curve,
        from: run.from,
        to: run.to,
        shift: None,
        closed_form: true,
    })
}

/// The face about crease `edge` that opens, between its faces' moved copies of it: a cylinder of
/// radius |`distance`| about a line, or a torus about a circle.
fn rounded(
    part: &Part,
    edge: EdgeKey,
    [a, b]: [FaceKey; 2],
    edges: &HashMap<(EdgeKey, FaceKey), MovedEdge>,
    distance: f64,
    tolerance: f64,
) -> Result<Patch, OpError> {
    let record = part.edge_record(edge)?;
    let curve = record.owned_curve_local();
    let from = record.range().0.0;
    let [start, end] = record.ends();
    let (on_a, on_b) = (&edges[&(edge, a)], &edges[&(edge, b)]);
    let unsupported = OpError::Unsupported(
        "rounding a crease that is not a line or circle along which its faces keep their normals",
    );
    let canal_end = canal_and_plane(part, edge)?;
    if !(on_a.closed_form && on_b.closed_form) && canal_end.is_none() {
        return Err(unsupported);
    }
    let at = curve.point(Umm(from));
    // Across the crease, halfway between the faces' moved points, on the side the faces move to.
    let (to_a, to_b) = (on_a.point(true), on_b.point(true));
    let middle = ((to_a - at) + (to_b - at))
        .try_normalize_over(rounding::over(2, rounding::size_of([at, to_a, to_b])))
        .ok_or(OpError::Invalid("a crease whose faces fold back"))?;
    let radius = distance.abs();
    let surface = match Shape::of_edge(record) {
        // Where a law fillet's canal ends on a plane: the pipe about the edge, which lies in the
        // plane, its frame's x away from the side the faces move to.
        _ if let Some([_, plane]) = canal_end => {
            let normal = flat(part, plane)
                .ok_or(OpError::Invalid("a crease with no plane"))?
                .normal;
            let (form, isometry) = curve.as_free().ok_or(unsupported.clone())?;
            let (Curve::Nurbs(nurbs), true) = (form.as_ref(), record.range().0.0 == 0.) else {
                return Err(unsupported);
            };
            let points = nurbs
                .spline()
                .control_points()
                .map(|q| isometry * q)
                .collect::<Vec<_>>();
            let spine =
                golf_core::nurbs::Spline::new(nurbs.spline().knots().clone(), points, None)?;
            if spine.domain() != (record.range().0.0, record.range().1.0) {
                return Err(unsupported);
            }
            crate::fillet::pipe_about(&spine, normal * -distance.signum(), radius)?
        }
        Some(Shape::Line { .. }) => {
            let axis =
                direction(record, from).ok_or(OpError::Invalid("a crease with no direction"))?;
            let (cylinder, isometry) = Cylinder::about(at, axis, middle, radius)?;
            Placed::new(Surface::Cylinder(cylinder), Rigid::new(isometry)?)
        }
        Some(Shape::Circle {
            centre: origin,
            normal: axis,
            ..
        }) => {
            let centre = origin + axis * (at - origin).dot(axis);
            let out = at - centre;
            let major = out.length();
            if major <= radius {
                return Err(OpError::Unsupported(
                    "rounding a circular crease whose radius is no more than the distance",
                ));
            }
            let (torus, isometry) = Torus::about(centre, axis, out, major, radius)?;
            Placed::new(Surface::Torus(torus), Rigid::new(isometry)?)
        }
        None => return Err(unsupported),
    };
    let loops = match start == end {
        true => vec![vec![on_a.run()], vec![on_b.run().reversed()]],
        false => vec![vec![
            on_a.run(),
            end_arc(part, edge, [a, b], end, edges)?,
            on_b.run().reversed(),
            end_arc(part, edge, [a, b], start, edges)?.reversed(),
        ]],
    };
    // The loops run along the crease on the first face and then across to the second, so the
    // face's normal is their cross product.
    let along = curve.tangent(Umm(from)) * (record.range().1.0 - from).signum();
    let (first, across) = (on_a.point(true), on_b.point(true) - on_a.point(true));
    let out = along.cross(across - along * (across.dot(along) / along.dot(along)));
    let same = orient::same_sense(&surface, first, out)?;
    Ok(Patch {
        surface: Arc::new(surface),
        same_sense: same,
        loops,
        face_tolerance: tolerance,
        edge_tolerance: tolerance,
        source: Source::Own(Entity::Edge(edge)),
    })
}

/// The arc about crease `edge` at its end `vertex`, from the end of the crease's moved copy on
/// its first face to that on its second, square to the crease.
fn end_arc(
    part: &Part,
    edge: EdgeKey,
    [a, b]: [FaceKey; 2],
    vertex: VertexKey,
    edges: &HashMap<(EdgeKey, FaceKey), MovedEdge>,
) -> Result<Run, OpError> {
    let record = part.edge_record(edge)?;
    let at_start = record.ends()[0] == vertex;
    let u = match at_start {
        true => record.range().0.0,
        false => record.range().1.0,
    };
    let axis = direction(record, u).ok_or(OpError::Invalid("a crease with no direction"))?;
    let centre = part.vertex(vertex)?.point_local();
    let ends = [
        edges[&(edge, a)].point(at_start),
        edges[&(edge, b)].point(at_start),
    ];
    let [to_a, to_b] = ends.map(|p| p - centre);
    if canal_and_plane(part, edge)?.is_some() {
        // A law fillet's canal's end: the circle through both moved ends and the point between
        // them, which the edge's fitted curve is square to within its fit.
        let half = (to_a + to_b)
            .try_normalize()
            .ok_or(OpError::Invalid("a crease whose faces fold back"))?;
        let middle = centre + half * to_a.length();
        let (circle, isometry) = Circle::through(&ends[0], &middle, &ends[1])?;
        return crate::planar::run(Curve::Circle(circle), isometry);
    }
    let way = to_b - to_a * (to_a.dot(to_b) / to_a.dot(to_a));
    arc_through(centre, axis, ends, way, false)
}

/// The part of the sphere of radius |`distance`| about `vertex` between the arcs that end the
/// rounded faces of `creases`, the creases that open at it.
fn corner(
    part: &Part,
    vertex: VertexKey,
    creases: &[(EdgeKey, [FaceKey; 2])],
    edges: &HashMap<(EdgeKey, FaceKey), MovedEdge>,
    distance: f64,
    tolerance: f64,
) -> Result<Patch, OpError> {
    let centre = part.vertex(vertex)?.point_local();
    let mut arcs = creases
        .iter()
        .map(|&(edge, faces)| end_arc(part, edge, faces, vertex, edges))
        .collect::<Result<Vec<_>, _>>()?;
    let unjoined =
        OpError::Unsupported("rounding a corner whose creases' rounded faces do not end round it");
    let near = |a: Point3, b: Point3| (a - b).length() <= tolerance;
    let mut chain = vec![arcs.remove(0)];
    while !arcs.is_empty() {
        let last = chain
            .last()
            .map(Run::end)
            .ok_or(OpError::Invalid("no arcs"))?;
        let next = arcs
            .iter()
            .position(|r| near(r.start(), last) || near(r.end(), last))
            .ok_or(unjoined.clone())?;
        let arc = arcs.remove(next);
        chain.push(match near(arc.start(), last) {
            true => arc,
            false => arc.reversed(),
        });
    }
    let closed = chain
        .first()
        .zip(chain.last())
        .is_some_and(|(first, last)| near(first.start(), last.end()));
    if !closed {
        return Err(unjoined);
    }
    let size = rounding::size_of(chain.iter().map(Run::start).chain([centre]));
    let middle = chain
        .iter()
        .fold(Vector3::ZERO, |sum, arc| sum + (arc.start() - centre))
        .try_normalize_over(rounding::over(chain.len(), size))
        .ok_or(OpError::Invalid("a corner whose faces' normals cancel"))?;
    let radius = distance.abs();
    // Its poles across the corner's middle, so that the face is away from them and its seam.
    let (sphere, isometry) = Sphere::about(centre, orient::any_square(middle), middle, radius)?;
    let surface = Placed::new(Surface::Sphere(sphere), Rigid::new(isometry)?);
    // The face's normal is the way round the middle that the loop turns.
    let turn = chain
        .iter()
        .map(|arc| (arc.start() - centre).cross(arc.end() - centre).dot(middle))
        .sum::<f64>();
    let same = orient::same_sense(&surface, centre + middle * radius, middle * turn.signum())?;
    Ok(Patch {
        surface: Arc::new(surface),
        same_sense: same,
        loops: vec![chain],
        face_tolerance: tolerance,
        edge_tolerance: tolerance,
        source: Source::Own(Entity::Vertex(vertex)),
    })
}

/// The flat face where crease `edge`, which opens, meets the boundary at `vertex`: between the
/// vertex and the arc that ends its rounded face.
fn flat_end(
    part: &Part,
    vertex: VertexKey,
    edge: EdgeKey,
    faces: [FaceKey; 2],
    edges: &HashMap<(EdgeKey, FaceKey), MovedEdge>,
    tolerance: f64,
) -> Result<Patch, OpError> {
    let centre = part.vertex(vertex)?.point_local();
    let arc = end_arc(part, edge, faces, vertex, edges)?;
    let (a, b) = (arc.start(), arc.end());
    let bound = rounding::of_cross(
        rounding::size_of([centre, a, b]),
        (a - centre).length(),
        (b - centre).length(),
    );
    let normal = (a - centre)
        .cross(b - centre)
        .try_normalize_over(bound)
        .ok_or(OpError::Invalid("a crease whose faces fold back"))?;
    let (plane, isometry) = Plane::about(centre, normal, a - centre)?;
    let loops = vec![vec![segment(centre, a)?, arc, segment(b, centre)?]];
    Ok(Patch {
        surface: Arc::new(Placed::new(Surface::Plane(plane), Rigid::new(isometry)?)),
        same_sense: true,
        loops,
        face_tolerance: tolerance,
        edge_tolerance: tolerance,
        source: Source::Own(Entity::Vertex(vertex)),
    })
}

/// Which surfaces a face's normal is the same at every point of a line on it.
fn rules_lines(surface: &Surface) -> bool {
    matches!(
        surface,
        Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_)
    )
}

/// Whether `surface` is a plane square to the axis through `origin` along `axis`, or a cylinder or
/// cone about it within `tolerance`.
fn about(surface: &Placed<Surface>, origin: Point3, axis: Vector3, tolerance: f64) -> bool {
    let turned = surface.isometry.rotation() * Vector3::Z;
    let off = surface.isometry * Point3::ZERO - origin;
    let parallel = turned.cross(axis).length() <= PARALLEL;
    match *surface.as_geometry() {
        Surface::Plane(_) => parallel,
        Surface::Cylinder(_) | Surface::Cone(_) => {
            parallel && (off - axis * off.dot(axis)).length() <= tolerance
        }
        _ => false,
    }
}

/// `edge`'s curve moved with `faces`, the faces at it, from `ends[0]` to `ends[1]` where given and
/// otherwise from its ends moved along its first face's normal: a line on planes, cylinders or
/// cones moved along their normal, a circle about the axis of the planes, cylinders or cones it is
/// on widened or narrowed with them, any curve between planes moved along their normal, and
/// otherwise the edge's pcurve on its first face raised onto that face's moved surface. Refuses
/// `ends` for an edge that is not such a line or circle, and a line to `ends` that runs against the
/// edge or no more than `tolerance` along it.
fn moved_edge(
    part: &Part,
    edge: EdgeKey,
    faces: &[FaceKey],
    moved: &HashMap<FaceKey, &MovedFace>,
    ends: Option<[Point3; 2]>,
    distance: f64,
    tolerance: f64,
) -> Result<MovedEdge, OpError> {
    let record = part.edge_record(edge)?;
    let curve = record.owned_curve_local();
    let (from, to) = (record.range().0.0, record.range().1.0);
    let first = *faces
        .first()
        .ok_or(OpError::Invalid("an edge with no face"))?;
    let face_view = part.face(first)?;
    let normal_at = |p: Point3| face_view.surface_normal_at_local(p);
    let moved_at = |u: f64| -> Result<Point3, OpError> {
        let p = curve.point(Umm(u));
        Ok(p + normal_at(p)? * distance)
    };
    let surfaces = faces
        .iter()
        .map(|&f| Ok(part.face_record(f)?.owned_surface_local()))
        .collect::<Result<Vec<_>, OpError>>()?;
    let [start, end] = record.ends();
    let closed_form = |run: Run| MovedEdge {
        curve: run.curve,
        from: run.from,
        to: run.to,
        shift: None,
        closed_form: true,
    };
    let between = match ends {
        Some(given) => given,
        None => [moved_at(from)?, moved_at(to)?],
    };
    if faces.len() == 2
        && let Some([_, plane]) = canal_and_plane(part, edge)?
    {
        let curve = contact_moved(part, edge, plane, distance)?;
        let (from, to) = match ends {
            None => (from, to),
            Some([a, b]) => {
                let along = |p: Point3, hint: f64| -> Result<f64, OpError> {
                    let u = curve.project(&p, Some(Umm(hint)))?;
                    match (curve.point(u) - p).length() <= tolerance.max(BASE_TOLERANCE) {
                        true => Ok(u.0),
                        false => Err(OpError::Invalid("a moved edge that misses its vertex")),
                    }
                };
                (along(a, from)?, along(b, to)?)
            }
        };
        return Ok(MovedEdge {
            curve,
            from,
            to,
            shift: Some(0.),
            closed_form: true,
        });
    }
    match Shape::of_edge(record) {
        Some(Shape::Line { .. }) if surfaces.iter().all(|s| rules_lines(&s.geometry)) => {
            if ends.is_some() {
                let before = curve.point(Umm(to)) - curve.point(Umm(from));
                check_ahead(before, between[0], between[1], tolerance)?;
            }
            return Ok(closed_form(segment(between[0], between[1])?));
        }
        Some(Shape::Circle {
            centre: origin,
            normal: axis,
            ..
        }) if surfaces
            .iter()
            .all(|s| about(s, origin, axis, record.tolerance())) =>
        {
            let way = curve.tangent(Umm(from)) * (to - from).signum();
            return Ok(closed_form(arc_through(
                origin,
                axis,
                between,
                way,
                start == end,
            )?));
        }
        _ => {}
    }
    if ends.is_some() {
        return Err(OpError::Unsupported(
            "trimming a face at a crease where its edge is not a line or circle",
        ));
    }
    // The canal's side of the edge where a law fillet's canal ends on a plane.
    if let (&[face], Some([canal, _])) = (faces, canal_and_plane(part, edge)?)
        && face == canal
    {
        let run = crate::fillet::moved_on_canal(part, face, &curve, (from, to), distance)?;
        return Ok(MovedEdge {
            curve: run.curve,
            from: run.from,
            to: run.to,
            shift: None,
            closed_form: false,
        });
    }
    let all_planes = surfaces
        .iter()
        .all(|s| matches!(*s.as_geometry(), Surface::Plane(_)));
    if let (true, Some((form, isometry))) = (all_planes, curve.as_free()) {
        let normal = normal_at(curve.point(Umm((from + to) / 2.)))?;
        let by = Rigid::IDENTITY.translated(normal * distance)?;
        return Ok(MovedEdge {
            curve: Arc::new(SpaceCurve::free(form.into_owned(), by.compose(isometry)?)),
            from,
            to,
            shift: Some(0.),
            closed_form: true,
        });
    }
    let face = moved[&first];
    let pcurve = part
        .face_record(first)?
        .loops()
        .iter()
        .flatten()
        .find(|c| c.edge.key == edge)
        .and_then(|c| c.pcurve.clone())
        .ok_or(OpError::Unsupported(
            "moving an edge with no pcurve on a curved face",
        ))?;
    let mapped = face.parameters.pcurve(&pcurve)?;
    let shift = mapped.origin();
    let raised = SpaceCurve::on_surface(face.surface.clone(), mapped.rebased())?;
    Ok(MovedEdge {
        curve: Arc::new(raised),
        from: from - shift,
        to: to - shift,
        shift: Some(shift),
        closed_form: false,
    })
}

/// The recorded canal face and the plane at `edge`, in that order, where it is between such faces.
fn canal_and_plane(part: &Part, edge: EdgeKey) -> Result<Option<[FaceKey; 2]>, OpError> {
    let faces = part.edge_faces(edge)?.iter().copied().collect::<Vec<_>>();
    let &[f, g] = faces.as_slice() else {
        return Ok(None);
    };
    let canal = |face: FaceKey| -> Result<bool, OpError> {
        Ok(matches!(
            part.face_record(face)?.surface_local().as_geometry(),
            Surface::Nurbs(n) if n.canal().is_some() && !n.chords()
        ))
    };
    for [a, b] in [[f, g], [g, f]] {
        if canal(a)? && flat(part, b).is_some() {
            return Ok(Some([a, b]));
        }
    }
    Ok(None)
}

/// Where a canal touches `plane` along `edge`, both moved by `distance`: the edge's curve moved
/// along the plane's normal, its `u` the edge's. The canal's normal along the edge is the plane's,
/// so its moved surface touches the moved plane there.
fn contact_moved(
    part: &Part,
    edge: EdgeKey,
    plane: FaceKey,
    distance: f64,
) -> Result<Arc<SpaceCurve>, OpError> {
    let normal = flat(part, plane)
        .ok_or(OpError::Invalid("a contact with no plane"))?
        .normal;
    let curve = part.edge_record(edge)?.owned_curve_local();
    let (form, isometry) = curve.as_free().ok_or(OpError::Unsupported(
        "moving a law fillet's contact raised from a pcurve",
    ))?;
    let by = Rigid::IDENTITY.translated(normal * distance)?;
    Ok(Arc::new(SpaceCurve::free(
        form.into_owned(),
        by.compose(isometry)?,
    )))
}

/// Face `face` of the sheet, in the sheet's frame, to sew as it is.
fn own_patch(part: &Part, face: FaceKey, moved: &Moved) -> Result<Patch, OpError> {
    let record = part.face_record(face)?;
    let loops = record
        .loops()
        .iter()
        .map(|l| {
            l.iter()
                .map(|c| {
                    Ok(match (moved.own.get(&c.edge.key), c.reversed) {
                        (Some(run), true) => run.reversed(),
                        (Some(run), false) => run.clone(),
                        (None, _) => Run::along(part.edge_record(c.edge.key)?, c),
                    })
                })
                .collect::<Result<Vec<_>, OpError>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Patch {
        surface: record.owned_surface_local(),
        same_sense: record.same_sense(),
        loops,
        face_tolerance: record.tolerance(),
        edge_tolerance: moved.tolerance,
        source: Source::Own(Entity::Face(face)),
    })
}

/// A free line or circle along `edge`, as the edge runs, where its curve is a line or circle
/// raised from a pcurve.
fn free_form(part: &Part, edge: EdgeKey) -> Result<Option<Run>, OpError> {
    let record = part.edge_record(edge)?;
    let curve = record.owned_curve_local();
    if curve.as_free().is_some() {
        return Ok(None);
    }
    let (from, to) = (record.range().0.0, record.range().1.0);
    let ends = [curve.point(Umm(from)), curve.point(Umm(to))];
    let [start, end] = record.ends();
    Ok(match Shape::of_edge(record) {
        Some(Shape::Line { .. }) => Some(segment(ends[0], ends[1])?),
        Some(Shape::Circle {
            centre: origin,
            normal: axis,
            ..
        }) => Some(arc_through(
            origin,
            axis,
            ends,
            curve.tangent(Umm(from)),
            start == end,
        )?),
        None => None,
    })
}

/// The face between boundary edge `edge` of `face` and the edge moved, on the surface the
/// segments from the edge along the face's normal sweep.
fn side_patch(
    part: &Part,
    edge: EdgeKey,
    face: FaceKey,
    moved: &Moved,
    distance: f64,
) -> Result<Patch, OpError> {
    let record = part.edge_record(edge)?;
    let face_record = part.face_record(face)?;
    let curve = record.owned_curve_local();
    let (from, to) = (record.range().0.0, record.range().1.0);
    let other = &moved.edges[&(edge, face)];
    if !other.closed_form {
        return Err(OpError::Unsupported(
            "thickening a sheet at an edge whose side face has no closed form",
        ));
    }
    let Side {
        surface,
        at,
        along,
        normal,
    } = side_of(part, edge, face)?;
    let edge_run = match moved.own.get(&edge) {
        Some(run) => run.clone(),
        None => Run {
            curve,
            from,
            to,
            pcurve: None,
            source: None,
        },
    };
    let moved_run = other.run();
    let [start, end] = record.ends();
    let loops = match start == end {
        true => vec![vec![edge_run], vec![moved_run.reversed()]],
        false => {
            let up = segment(edge_run.end(), moved_run.end())?;
            let down = segment(moved_run.start(), edge_run.start())?;
            vec![vec![edge_run, up, moved_run.reversed(), down]]
        }
    };
    // The loops run along the edge and then along the move, so the face's normal is their cross
    // product.
    let out = along.cross(normal) * distance.signum();
    let same = orient::same_sense(&surface, at + normal * (distance / 2.), out)?;
    Ok(Patch {
        surface,
        same_sense: same,
        loops,
        face_tolerance: face_record.tolerance(),
        edge_tolerance: moved.tolerance,
        source: Source::Own(Entity::Edge(edge)),
    })
}

/// The surface the segments from boundary edge `edge` of `face` along the face's normal sweep:
/// extrude's side surface on a plane, a plane along a line on a plane, cylinder or cone, and a
/// plane, cylinder or cone along a circle about the axis of the face's surface.
fn side_surface(
    part: &Part,
    edge: EdgeKey,
    face: FaceKey,
    at: Point3,
    along: Vector3,
    normal: Vector3,
) -> Result<Arc<Placed<Surface>>, OpError> {
    let record = part.face_record(face)?;
    let surface = record.surface_local();
    let pcurve = record
        .loops()
        .iter()
        .flatten()
        .find(|c| c.edge.key == edge)
        .and_then(|c| c.pcurve.clone());
    if let (Surface::Plane(_), Some(pcurve)) = (surface.as_geometry(), pcurve) {
        return Ok(crate::extrude::side_surface(surface.isometry, &pcurve)?.0);
    }
    let unsupported =
        OpError::Unsupported("thickening a sheet at an edge whose side face has no closed form");
    let placed = |surface: Surface, isometry| -> Result<_, OpError> {
        Ok(Arc::new(Placed::new(surface, Rigid::new(isometry)?)))
    };
    match Shape::of_edge(part.edge_record(edge)?) {
        Some(Shape::Line { .. }) if rules_lines(surface.geometry) => {
            let (plane, isometry) = Plane::about(at, along.cross(normal), along)?;
            placed(Surface::Plane(plane), isometry)
        }
        Some(Shape::Circle {
            centre: origin,
            normal: axis,
            ..
        }) => {
            let centre = origin + axis * (at - origin).dot(axis);
            let off = at - centre;
            let radial = off - axis * off.dot(axis);
            let radius = radial.length();
            let across = radial
                .try_normalize_over(rounding::of(rounding::size_of([at, origin])))
                .ok_or(OpError::Invalid("a circle of no radius"))?;
            let rise = normal.dot(axis);
            let out = normal.dot(across);
            if rise.abs() <= PARALLEL {
                let (plane, isometry) = Plane::about(centre, axis, across)?;
                placed(Surface::Plane(plane), isometry)
            } else if out.abs() <= PARALLEL {
                let (cylinder, isometry) = Cylinder::about(centre, axis, across, radius)?;
                placed(Surface::Cylinder(cylinder), isometry)
            } else {
                let up = axis * rise.signum();
                let half = real::atan(out / rise.abs());
                let (cone, isometry) = Cone::about(centre, up, across, radius, half)?;
                placed(Surface::Cone(cone), isometry)
            }
        }
        _ => Err(unsupported),
    }
}

/// The unit tangent of the edge's curve at `u`, or `None` where it is no longer than the rounding
/// of the curve's point there spread over the edge's parameter range.
fn direction(record: &golf_core::part::Edge, u: f64) -> Option<Vector3> {
    let curve = record.curve_local();
    let span = (record.range().1.0 - record.range().0.0).abs();
    let bound = rounding::of(rounding::size_of([curve.point(Umm(u))])) / span;
    curve.tangent(Umm(u)).try_normalize_over(bound)
}

/// The run of the circle about the axis through `origin` along `axis` from `ends[0]` to `ends[1]`,
/// leaving the first along `way`, once round where `closed`. Its `u` is the length along it.
fn arc_through(
    origin: Point3,
    axis: Vector3,
    [start, end]: [Point3; 2],
    way: Vector3,
    closed: bool,
) -> Result<Run, OpError> {
    let centre = origin + axis * (start - origin).dot(axis);
    let radial = start - centre;
    let radius = radial.length();
    let size = rounding::size_of([start, end, origin]);
    let x = radial
        .try_normalize_over(rounding::of(size))
        .ok_or(OpError::Invalid("a moved circle of no radius"))?;
    // A circle turns from its first axis towards its second, so its normal is the one that makes
    // the second axis the way it leaves its start.
    let normal = match axis.cross(x).dot(way) < 0. {
        true => -axis,
        false => axis,
    };
    let turn = match closed {
        true => TAU,
        false => {
            let to = end - centre;
            let angle = real::atan2(to.dot(normal.cross(x)), to.dot(x));
            match rounding::sign(radius * angle, rounding::of(size)) {
                Sign::Positive => angle,
                Sign::Negative => angle + TAU,
                Sign::Zero | Sign::Unknown => {
                    return Err(OpError::Invalid("an open arc whose ends are one point"));
                }
            }
        }
    };
    let length = radius * turn;
    let (_, isometry) = Plane::about(centre, normal, x)?;
    let circle = Circle::new(radius, length)?;
    Ok(Run {
        curve: Arc::new(SpaceCurve::free(
            Curve::Circle(circle),
            Rigid::new(isometry)?,
        )),
        from: 0.,
        to: length,
        pcurve: None,
        source: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_arc_whose_end_is_within_rounding_of_its_start_is_refused() {
        let origin = Point3::new(1e3, 0., 0.);
        let start = origin + Vector3::X * 2.;
        let size = rounding::size_of([start, origin]);
        // Behind the start, as the arc leaves it, by a tenth of the rounding.
        let end = start - Vector3::Y * (rounding::of(size) / 10.);
        assert_eq!(
            arc_through(origin, Vector3::Z, [start, end], Vector3::Y, false).err(),
            Some(OpError::Invalid("an open arc whose ends are one point"))
        );
        let quarter = arc_through(
            origin,
            Vector3::Z,
            [start, origin + Vector3::Y * 2.],
            Vector3::Y,
            false,
        )
        .expect("a quarter of a circle");
        assert!(
            (quarter.to - core::f64::consts::PI).abs() <= rounding::of(size),
            "a quarter of the circle of radius 2 is {} long",
            quarter.to
        );
    }
}
