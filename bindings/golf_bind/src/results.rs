/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Point3;
use golf::modelling_api::ShapeList;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;
use golf_bind_macro::function;

use crate::api;

/// The box round a part or face, along the axes.
#[class(wraps = api::BoundingBox)]
impl BoundingBox {
    fn min(&self) -> Point3 {
        self.min
    }

    fn max(&self) -> Point3 {
        self.max
    }

    fn size(&self) -> Vector3 {
        self.size()
    }

    fn centre(&self) -> Point3 {
        self.centre()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "BoundingBox({:?}, {:?})",
            self.min.to_array(),
            self.max.to_array()
        )
    }
}

/// An edge's length and the integrals along it, by arc length, of its points and of the products
/// of their coordinates, in the part's frame.
#[class(wraps = api::CurveMoments)]
impl CurveMoments {
    fn length(&self) -> f64 {
        self.length
    }

    /// The integral of the point.
    fn first(&self) -> Vector3 {
        self.first
    }

    /// The integrals of x², y² and z².
    fn squares(&self) -> Vector3 {
        self.squares
    }

    /// The integrals of yz, zx and xy.
    fn products(&self) -> Vector3 {
        self.products
    }

    /// Whether every integral is exact or agreed to golf's measuring agreement.
    fn converged(&self) -> bool {
        self.converged
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "CurveMoments(length={}, first={:?})",
            self.length,
            self.first.to_array()
        )
    }
}

/// The nearest points of two parts or faces, the faces they are on, and the distance between
/// them, measured on the faces.
#[class(wraps = api::Distance)]
impl Distance {
    fn distance(&self) -> f64 {
        self.distance
    }

    /// The point on the first part or face, then the one on the second.
    fn points(&self) -> Vec<Point3> {
        self.points.to_vec()
    }

    /// The faces the points are on, in the same order.
    fn faces(&self) -> Vec<api::Face> {
        self.faces.to_vec()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Distance({}, {} to {})",
            self.distance,
            self.faces[0].id(),
            self.faces[1].id()
        )
    }
}

/// Faces of two parts that are the same, or a face of one alone, and how it changed.
#[class(wraps = api::FaceMatch)]
impl FaceMatch {
    fn change(&self) -> api::FaceChange {
        self.change
    }

    /// The faces of the first part, the one `match_faces` was called on, for 0, or of
    /// the second for 1, each in key order.
    fn faces(&self, part: usize) -> api::Result<Vec<api::Face>> {
        self.faces.get(part).cloned().ok_or_else(|| {
            crate::__convert::invalid(
                "faces",
                format!("part {part}; give 0 for the first part or 1 for the second"),
            )
        })
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let list = |ids: &[api::Face]| {
            ids.iter()
                .map(|f| f.id().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "FaceMatch({:?}, [{}] -> [{}])",
            self.change,
            list(&self.faces[0]),
            list(&self.faces[1])
        )
    }
}

/// How a face of one part is in another, as `match_faces` finds it.
#[enumeration(wraps = api::FaceChange)]
pub enum FaceChange {
    /// One face each side, on one surface, facing the same way, with the same edges, and a point
    /// inside the first inside the second.
    Identical,
    /// One face each side, on one surface, facing the same way, that are not `Identical`.
    Reshaped,
    /// One face each side, on one surface, facing opposite ways.
    Flipped,
    /// One face of the first part on the surface of several of the second.
    Split,
    /// Several faces of the first part on the surface of one of the second.
    Merged,
    /// Several faces each side on surfaces they share.
    Regrouped,
    /// A face of the second part on no surface of the first.
    Added,
    /// A face of the first part on no surface of the second.
    Removed,
}

/// Something wrong with a part, and the entities it is about.
#[class(wraps = api::Issue)]
impl Issue {
    fn kind(&self) -> api::IssueKind {
        self.kind
    }

    fn message(&self) -> String {
        self.message.clone()
    }

    fn debug_record_keys(&self) -> Vec<api::VolatileRecordKey> {
        self.debug_record_keys.clone()
    }
    fn entities(&self) -> Vec<Option<api::EntityHandle>> {
        self.entities.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.message.clone()
    }
}

/// What an operation made, changed and removed, by entity id.
#[class(wraps = api::Record)]
impl Record {
    fn input_revision_id(&self) -> String {
        self.input.to_string()
    }
    fn output_revision_id(&self) -> String {
        self.output.to_string()
    }
    fn made_handles(&self) -> Vec<Option<api::EntityHandle>> {
        self.made_handles.clone()
    }
    fn changed_handles(&self) -> Vec<Option<api::EntityHandle>> {
        self.changed_handles.clone()
    }
    fn made(&self) -> Vec<api::VolatileRecordKey> {
        self.made.clone()
    }

    fn changed(&self) -> Vec<api::VolatileRecordKey> {
        self.changed.clone()
    }

    fn removed(&self) -> Vec<api::VolatileRecordKey> {
        self.removed.clone()
    }

    /// The target bodies that contributed to each Boolean result body.
    fn target_bodies(&self) -> Vec<api::RecordSource> {
        self.body_operands[0].clone()
    }

    /// The tool bodies that contributed to each Boolean result body.
    fn tool_bodies(&self) -> Vec<api::RecordSource> {
        self.body_operands[1].clone()
    }

    /// Where each made or changed entity came from.
    fn sources(&self) -> Vec<api::RecordSource> {
        self.sources.clone()
    }

    /// The faces of the parts operated on whose marks the operation left out: those of a face
    /// removed or rebuilt on another surface, and those now part of a boundary. How many each
    /// lost is in `dropped_mark_counts`, in the same order.
    fn dropped_marks(&self) -> Vec<api::RecordSource> {
        self.dropped_marks.iter().map(|(face, _)| *face).collect()
    }

    /// How many marks each face of `dropped_marks` lost.
    fn dropped_mark_counts(&self) -> Vec<usize> {
        self.dropped_marks.iter().map(|(_, n)| *n).collect()
    }
}

/// A made or changed entity, its source part version, and the source entity.
#[class(wraps = api::RecordSource)]
impl RecordSource {
    /// The source handle only on the exact operand revision.
    fn source_handle(&self, part: &api::Part) -> Option<api::EntityHandle> {
        if part.part().key() == self.part {
            part.entity_handle(self.from)
        } else {
            None
        }
    }

    fn entity(&self) -> api::VolatileRecordKey {
        self.entity
    }

    /// The source part's complete stream slot and version.
    fn part(&self) -> String {
        self.part.to_string()
    }

    /// The entity it came from, in its source part version.
    fn from_entity(&self) -> api::VolatileRecordKey {
        self.from
    }
}

/// Triangles of a part's faces. Each call of `points`, `triangles`, `unique_faces` or `open_edges`
/// gives a new list, so keep the list to use it many times.
#[class(wraps = api::Mesh)]
impl Mesh {
    /// In JavaScript, one flat array of x, y and z.
    fn points(&self) -> Vec<Point3> {
        self.points.clone()
    }

    /// Three point indices each; in JavaScript, one flat array.
    fn triangles(&self) -> Vec<[u32; 3]> {
        self.triangles.clone()
    }

    /// The distinct faces of this mesh, in first triangle order.
    fn unique_faces(&self) -> Vec<api::Face> {
        self.unique_faces.clone()
    }

    /// One index into unique_faces per triangle.
    fn triangle_face_indices(&self) -> Vec<u32> {
        self.triangle_face_indices.clone()
    }

    /// The face a triangle belongs to.
    fn face(&self, triangle_index: usize) -> api::Result<api::Face> {
        self.face(triangle_index).ok_or_else(|| {
            crate::__convert::invalid("face", "triangle index out of range".to_string())
        })
    }

    /// How far the triangles may be from the faces, where a bound was found.
    fn deviation(&self) -> Option<f64> {
        self.deviation
    }

    /// The sides of triangles, as two point indices each, that leave the mesh open; in
    /// JavaScript, one flat array.
    fn open_edges(&self) -> Vec<[u32; 2]> {
        self.open_edges.clone()
    }

    /// What keeps the mesh from being a closed surface: none where it is one.
    fn issues(&self) -> Vec<api::MeshIssue> {
        self.issues.clone()
    }
}

/// The options of a difference: `method` is `"auto"` where it is `None`.
pub(crate) fn diff_options(
    chord: Option<f64>,
    angle: f64,
    method: Option<String>,
) -> api::Result<api::DiffOptions> {
    Ok(api::DiffOptions {
        chord,
        angle,
        method: method.as_deref().unwrap_or("auto").parse()?,
    })
}

/// Where `b` differs from `a`, as `a.diff(b)` gives it.
#[function]
fn diff(
    a: &api::Part,
    b: &api::Part,
    chord: Option<f64>,
    #[bind(default = 15.0)] angle: f64,
    method: Option<String>,
) -> api::Result<api::Diff> {
    a.diff(b, &diff_options(chord, angle, method)?)
}

/// What two parts enclose together, as `Part.overlap` finds it.
#[class(wraps = api::Clash)]
impl Clash {
    /// Each solid the parts enclose together, largest first. For the mesh method, each region's
    /// `sources()` gives the face of either part each of its faces lies on.
    fn regions(&self) -> Vec<api::DiffRegion> {
        self.regions.clone()
    }

    /// `"exact"` where the kernel's intersection made the regions, `"mesh"` where the meshes' did.
    fn method(&self) -> String {
        self.method.name().to_owned()
    }

    /// Why the exact intersection was not used, for the mesh method.
    fn fallback(&self) -> Option<String> {
        self.fallback.clone()
    }

    fn volume(&self) -> f64 {
        self.volume
    }

    /// Zero for exact intersections; otherwise each triangle's area times its source face's mesh
    /// deviation, which is zero for flat faces.
    fn uncertainty(&self) -> f64 {
        self.uncertainty
    }

    /// Each thread of the first part in a thread of the second that it fits. What the threads'
    /// plain cylinders enclose together is here, not in `regions()` or `volume()`.
    fn thread_fits(&self) -> Vec<api::ThreadFit> {
        self.thread_fits.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Clash({} regions, volume {:.6} ± {:.6}, {}, {} thread fits)",
            self.regions.len(),
            self.volume,
            self.uncertainty,
            self.method.name(),
            self.thread_fits.len()
        )
    }
}

/// A thread of one part in a thread of the other that it fits, as `Part.overlap` finds it. A
/// shaft's plain cylinder is at the major diameter and a hole's at the minor, so the parts enclose
/// up to the thread's depth together there.
#[class(wraps = api::ThreadFit)]
impl ThreadFit {
    /// The first part's thread and the second's.
    fn threads(&self) -> Vec<api::CosmeticThread> {
        self.threads.to_vec()
    }

    /// Each solid the parts enclose together between the two cylinders, over the length both
    /// threads run, largest first.
    fn regions(&self) -> Vec<api::DiffRegion> {
        self.regions.clone()
    }

    fn volume(&self) -> f64 {
        self.volume
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let [first, second] = [0, 1].map(|i| {
            let id = self.threads[i].id();
            let thread = format!("CosmeticThread({}v{})", id.index, id.version);
            match &self.parts[i] {
                Some(part) => format!("{part}'s {thread}"),
                None => thread,
            }
        });
        format!(
            "ThreadFit({first} and {second}, {} regions, volume {:.6})",
            self.regions.len(),
            self.volume
        )
    }
}

/// Where two parts differ and what they share, each as its solids, largest first.
#[class(wraps = api::Diff)]
impl Diff {
    /// Inside the first part and outside the second.
    fn removed(&self) -> Vec<api::DiffRegion> {
        self.removed.clone()
    }

    /// Inside the second part and outside the first.
    fn added(&self) -> Vec<api::DiffRegion> {
        self.added.clone()
    }

    /// Inside both. With `removed` it makes up the first part, so the removed and added regions
    /// can be drawn on it.
    fn common(&self) -> Vec<api::DiffRegion> {
        self.common.clone()
    }

    /// `"exact"` where the kernel's Booleans made the regions, `"mesh"` where Booleans of the
    /// parts' meshes did.
    fn method(&self) -> String {
        self.method.name().to_owned()
    }

    /// Why the exact Booleans were not used, where `method="auto"` fell back to the meshes.
    fn fallback(&self) -> Option<String> {
        self.fallback.clone()
    }

    fn face_matching_fallback(&self) -> Option<String> {
        self.face_matching_fallback.clone()
    }

    /// The chord the regions were meshed at.
    fn chord(&self) -> f64 {
        self.chord
    }

    /// For the mesh Booleans, how far either part's mesh may be from its faces.
    fn deviation(&self) -> Option<f64> {
        self.deviation
    }

    /// How many removed or added regions of the mesh Booleans were left out: those no deeper than
    /// `deviation()`, those of no volume, and pairs of a removed and an added region that fill the
    /// same space, with each mesh vertex within twice `deviation()` of the other's triangles.
    fn ignored(&self) -> usize {
        self.ignored
    }

    /// The volumes of the added, removed and common regions in mm³, and added minus removed.
    fn totals(&self) -> api::DiffTotals {
        self.totals()
    }

    /// Whether no region is in one part only, and none was left out as too shallow.
    fn is_same(&self) -> bool {
        self.is_same()
    }

    /// How the difference was computed, each kind of region's count and total volume, then each
    /// region's summary, at most twenty of each kind.
    fn summary(&self) -> String {
        self.summary()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.summary()
    }
}

/// Two parts as the solids of one part: the first less the second, what they share, and the
/// second less the first, with the pairs of their faces that lie on each other.
#[class(wraps = api::Pieces)]
impl Pieces {
    /// A new editable fork on each call. Resolve the result's handles on the fork you keep.
    fn part(&self) -> api::Result<api::Part> {
        self.part.fork()
    }

    /// Each piece in that order, the empty ones left out.
    fn pieces(&self) -> Vec<api::Piece> {
        self.pieces.clone()
    }

    /// The pairs of faces of different pieces on one surface, facing opposite ways, over the same
    /// area.
    fn shared(&self) -> Vec<api::SharedFaces> {
        self.shared.clone()
    }

    /// For an entity sweep, the sheets it added. For a sheet tool, the portions outside the
    /// target. Resolve these handles on the fork returned by `part()`.
    fn sheets(&self) -> Vec<api::Sheet> {
        self.sheets.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Pieces(pieces={}, shared={}, sheets={})",
            self.pieces.len(),
            self.shared.len(),
            self.sheets.len()
        )
    }
}

/// What `imprint` made, as entities of the imprinted part.
#[class(wraps = api::Imprinted, identity_copy)]
impl Imprinted {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// The edges along the other part's faces and edges.
    fn edges(&self) -> ShapeList<api::Edge> {
        self.edges.clone()
    }

    /// The pieces of each face cut.
    fn faces(&self) -> ShapeList<api::Face> {
        self.faces.clone()
    }

    /// The marks made where a cut ends inside a face.
    fn marks(&self) -> Vec<api::Mark> {
        self.marks.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Imprinted(edges={}, faces={})",
            self.edges.len(),
            self.faces.len()
        )
    }
}

/// One solid of `Pieces` and the parts it lies inside.
#[class(wraps = api::Piece)]
impl Piece {
    fn body(&self) -> api::Body {
        self.body
    }

    /// Whether the piece lies inside the part `pieces` was called on.
    fn in_target(&self) -> bool {
        self.in_target
    }

    /// Whether the piece lies inside the other part.
    fn in_tool(&self) -> bool {
        self.in_tool
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "Piece(body={}, in_target={}, in_tool={})",
            self.body.id(),
            self.in_target,
            self.in_tool
        )
    }
}

/// Two faces of two pieces that lie on each other, facing opposite ways.
#[class(wraps = api::SharedFaces)]
impl SharedFaces {
    /// The face of the piece listed first.
    fn a(&self) -> api::Face {
        self.a
    }

    fn b(&self) -> api::Face {
        self.b
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("SharedFaces(a={}, b={})", self.a.id(), self.b.id())
    }
}

/// The volumes of a difference's regions in mm³.
#[class(wraps = api::DiffTotals)]
impl DiffTotals {
    fn added(&self) -> f64 {
        self.added
    }

    fn removed(&self) -> f64 {
        self.removed
    }

    fn common(&self) -> f64 {
        self.common
    }

    /// Added minus removed.
    fn net(&self) -> f64 {
        self.net
    }
}

/// One solid of a difference: a closed mesh in the parts' coordinates, with its measurements.
/// Each call of `points` or `triangles` gives a new list.
#[class(wraps = api::DiffRegion)]
impl DiffRegion {
    /// In JavaScript, one flat array of x, y and z.
    fn points(&self) -> Vec<Point3> {
        self.points.clone()
    }

    /// Three point indices each, anticlockwise from outside; in JavaScript, one flat array.
    fn triangles(&self) -> Vec<[u32; 3]> {
        self.triangles.clone()
    }

    fn volume(&self) -> f64 {
        self.volume
    }

    fn centre(&self) -> Point3 {
        self.centre
    }

    fn bounding_box(&self) -> api::BoundingBox {
        self.bounding_box
    }

    /// For a removed or added region of the mesh Booleans, the furthest the corners, side
    /// midpoints and centres of its triangles are from the other part's mesh.
    fn depth(&self) -> Option<f64> {
        self.depth
    }

    /// The region as a part: the exact solid where the exact Booleans made it, otherwise a part
    /// of mesh faces.
    fn part(&self) -> api::Result<api::Part> {
        self.part()
    }

    /// Each mesh-region face with its source faces, grouping faces of both parts on one surface.
    /// Empty for an exact region.
    fn part_with_sources(&self) -> api::Result<api::MaterializedRegion> {
        let (part, rows) = self.part_with_sources()?;
        Ok(api::MaterializedRegion(std::sync::Arc::new(part), rows))
    }

    /// The region's volume, depth, centre and box, in one line.
    fn summary(&self) -> String {
        self.summary()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("DiffRegion({})", self.summary())
    }
}

/// An explicit read-only part and its corresponding source map.
#[class(wraps = api::MaterializedRegion)]
impl MaterializedRegion {
    fn part(&self) -> api::Part {
        self.0.snapshot()
    }
    fn sources(&self) -> Vec<api::RegionFace> {
        self.1.clone()
    }
}

/// A face of a mesh region's part and the faces of the two parts it lies on.
#[class(wraps = api::RegionFace)]
impl RegionFace {
    fn face(&self) -> api::Face {
        self.face
    }

    /// Source faces in key order: the first operand's for 0, the second's for 1.
    fn sources(&self, part: usize) -> api::Result<Vec<api::Face>> {
        self.sources.get(part).cloned().ok_or_else(|| {
            crate::__convert::invalid(
                "sources",
                format!("part {part}; give 0 for the first part or 1 for the second"),
            )
        })
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let list = |ids: &[api::Face]| {
            ids.iter()
                .map(|f| f.id().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "RegionFace({}: [{}], [{}])",
            self.face.id(),
            list(&self.sources[0]),
            list(&self.sources[1])
        )
    }
}

/// Something that keeps a mesh from being a closed surface, where it is, the faces whose
/// triangles it is in, and the edge it is on where it is on one.
#[class(wraps = api::MeshIssue)]
impl MeshIssue {
    fn kind(&self) -> api::MeshIssueKind {
        self.kind
    }

    fn message(&self) -> String {
        self.message.clone()
    }

    fn position(&self) -> Option<Point3> {
        self.position
    }

    fn debug_face_keys(&self) -> Vec<api::VolatileRecordKey> {
        self.debug_face_keys.clone()
    }
    fn faces(&self) -> Vec<Option<api::EntityHandle>> {
        self.faces.clone()
    }

    fn debug_edge_keys(&self) -> Vec<api::VolatileRecordKey> {
        self.debug_edge_keys.clone()
    }
    fn edges(&self) -> Vec<Option<api::EntityHandle>> {
        self.edges.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.message.clone()
    }
}

/// What kind of disagreement an `Issue` is.
#[enumeration(wraps = api::IssueKind)]
pub enum IssueKind {
    /// Shells touch, cross or have the wrong containment.
    ShellContainment,
    /// An edge names a vertex the part does not have.
    MissingVertex,
    /// A face's loop names an edge the part does not have.
    MissingEdge,
    /// A shell names a face the part does not have.
    MissingFace,
    /// An edge's range does not increase, or leaves its curve.
    EdgeRange,
    /// An edge's curve ends further from its vertex than their tolerances allow.
    VertexOff,
    /// A face's loop does not join up.
    OpenLoop,
    /// The faces recorded for an edge differ from the faces whose loops use it.
    EdgeIndex,
    /// An edge is used by other than two faces.
    EdgeUses,
    /// An edge is used twice the same way, so the faces either side face opposite ways.
    Flipped,
    /// An edge, face or curve names a curve or surface the part does not have.
    MissingGeometry,
    /// A curve on a surface is not on the surface the part records for it.
    CurveSupport,
    /// A record holds a copy of an edge, face or shell other than the one the part has under its
    /// key.
    StaleHandle,
    /// What the part records about which records use which differs from the records.
    CacheIndex,
    /// A sheet holds a shell that is not a face shell with at least one face.
    SheetShell,
    /// A sheet's faces do not all join through edges they share.
    DisconnectedSheet,
    /// A wireframe holds a shell that is not a wire or point shell.
    WireframeShell,
    /// A face's mark leaves the face, meets its loops or another of its marks other than at its
    /// ends, runs along one of its edges, or is held for a face the part does not have.
    Mark,
}

/// What kind of defect a `MeshIssue` is.
#[enumeration(wraps = api::MeshIssueKind)]
pub enum MeshIssueKind {
    /// A triangle names a point the mesh does not have, or one point twice.
    BadTriangle,
    /// A point has a coordinate that is not a finite number.
    NotFinite,
    /// A triangle's corners lie on one line.
    Collapsed,
    /// A side of a triangle is not used once each way.
    Side,
    /// The triangles round a point form more than one fan.
    Fans,
    /// A face could not be meshed, so it has no triangles.
    FaceNotMeshed,
    /// A face could not take a point the faces beside it put on their edge, so the mesh has a gap
    /// between them there.
    PointNotJoined,
    /// Two points of the mesh are one point in single precision (`f32`), as STL and GLB files hold
    /// them, so the mesh is not closed in such a file.
    SamePointInF32,
}

/// The parts of a transfer file, each placed where its instance is.
#[class(wraps = api::TransferImport)]
impl TransferImport {
    /// Each direct part in order. Each call gives new parts that can be edited independently.
    fn fork_parts(&self) -> api::Result<Vec<api::Part>> {
        self.fork_parts()
    }

    /// An independent fork of the part at this position.
    fn fork_part(&self, index: usize) -> api::Result<api::Part> {
        self.fork_part(index)
    }

    fn num_parts(&self) -> usize {
        self.num_parts()
    }

    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    fn display(&self) -> api::Result<Option<String>> {
        self.display
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| {
                api::ModelError::new(
                    api::ErrorKind::Failed,
                    "TransferImport.display",
                    error.to_string(),
                )
            })
    }
}

/// The parts of a STEP file, each placed where its instance is, and what reading it found.
/// Parasolid imports also return this result.
#[class(wraps = api::StepImport)]
impl StepImport {
    /// Each direct part in order. Each call gives new parts that can be edited independently.
    fn fork_parts(&self) -> api::Result<Vec<api::Part>> {
        self.fork_parts()
    }

    /// An independent fork of the part at this position.
    fn fork_part(&self, index: usize) -> api::Result<api::Part> {
        self.fork_part(index)
    }

    fn num_parts(&self) -> usize {
        self.num_parts()
    }

    /// The named product tree, containing the same placed parts as `parts`.
    fn group(&self) -> api::Group {
        self.group.clone()
    }

    /// Whether the CAD conversion and STEP reader kept the source geometry.
    fn is_complete(&self) -> bool {
        self.complete
    }

    /// STEP warnings name their instance.
    /// If Parasolid conversion is incomplete, warnings give counts by reason.
    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    fn num_faces(&self) -> usize {
        self.report.faces
    }

    fn faces_skipped(&self) -> usize {
        self.report.faces_skipped
    }

    fn num_edges(&self) -> usize {
        self.report.edges
    }

    fn recognised(&self) -> usize {
        self.report.recognised
    }

    fn surfaces_recognised(&self) -> usize {
        self.report.surfaces_recognised
    }

    fn tolerances_raised(&self) -> usize {
        self.report.tolerances_raised
    }

    fn largest_gap(&self) -> f64 {
        self.report.largest_gap
    }

    fn tolerances_raised_to_faces(&self) -> usize {
        self.report.tolerances_raised_to_faces
    }

    fn largest_face_gap(&self) -> f64 {
        self.report.largest_face_gap
    }

    fn largest_recognised(&self) -> f64 {
        self.report.largest_recognised
    }

    fn tolerances_capped(&self) -> usize {
        self.report.tolerances_capped
    }

    fn largest_stated_tolerance(&self) -> f64 {
        self.report.largest_stated_tolerance
    }

    fn edges_lowered(&self) -> usize {
        self.report.edges_lowered
    }

    fn slivers_collapsed(&self) -> usize {
        self.report.slivers_collapsed
    }

    fn widest_sliver(&self) -> f64 {
        self.report.widest_sliver
    }

    fn slivers_kept(&self) -> usize {
        self.report.slivers_kept
    }
}
