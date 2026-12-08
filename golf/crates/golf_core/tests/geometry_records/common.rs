/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The part the tests build, read before its edit is committed, and the shapes they build in it.

use std::sync::Arc;

use golf_core::geometry::BASE_TOLERANCE;
use golf_core::geometry::BodyPlacement;
use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Line;
use golf_core::geometry::Plane;
use golf_core::geometry::Shell;
use golf_core::geometry::ShellKey;
use golf_core::geometry::ShellKind;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::VertexKey;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::BatchResult;
use golf_core::part::BodyFrame;
use golf_core::part::Coedge;
use golf_core::part::Operation;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// The corners of each face of a cube, anticlockwise seen from outside. Corner `i` is at
/// `(i & 1, i >> 1 & 1, i >> 2)` times the cube's size from its first corner.
pub const CUBE_FACES: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

/// A part under construction. Each record is staged in one body frame, which no owner holds yet,
/// so the part can hold shells with no body, free edges and edges of more than two faces.
pub struct Build {
    operation: Operation,
    frame: BodyFrame,
}

impl Build {
    /// A part whose records are placed in the part by `placement`.
    pub fn at(placement: BodyPlacement) -> Self {
        let mut operation = Operation::construction().expect("a part stream is available");
        let mut batch = operation.batch().expect("the operation is editable");
        let frame = batch
            .reserve_body(placement)
            .expect("the placement is finite");
        batch.materialize().expect("the frame is reserved");
        Self { operation, frame }
    }

    pub fn new() -> Self {
        Self::at(BodyPlacement::identity())
    }

    /// The part as staged so far.
    pub fn part(&self) -> &Part {
        self.operation.part().expect("the construction is open")
    }

    /// Stages one batch in the frame and materializes it.
    fn stage<T>(
        &mut self,
        stage: impl FnOnce(&mut Batch<'_>) -> Result<T, OperationError>,
    ) -> (T, BatchResult) {
        let mut batch = self.operation.batch().expect("the operation is editable");
        batch
            .stage_in_frame(self.frame)
            .expect("the frame belongs to the construction");
        let staged = stage(&mut batch).expect("the records are accepted");
        let result = batch
            .materialize()
            .expect("the records have valid structure");
        (staged, result)
    }

    pub fn add_vertex(&mut self, point: Point3) -> VertexKey {
        let (vertex, result) = self.stage(|batch| batch.add_vertex(point, BASE_TOLERANCE));
        result.vertex(vertex).expect("the vertex was installed")
    }

    /// An edge along `curve`, placed by `placement`, over `range`, from `ends[0]` to `ends[1]`.
    pub fn add_curve_edge(
        &mut self,
        curve: Curve,
        placement: Isometry3,
        range: (Umm, Umm),
        ends: [VertexKey; 2],
    ) -> EdgeKey {
        let (edge, result) = self.stage(|batch| {
            let ends = [batch.vertex(ends[0])?, batch.vertex(ends[1])?];
            let curve = batch.add_free_curve(Arc::new(curve))?;
            batch.add_edge(curve, placement, range, ends, BASE_TOLERANCE)
        });
        result.edge(edge).expect("the edge was installed")
    }

    /// A line edge from `ends[0]` to `ends[1]`.
    pub fn add_edge(&mut self, ends: [VertexKey; 2]) -> EdgeKey {
        let [a, b] = ends.map(|v| self.point(v));
        let (line, placement) = Line::between(&a, &b).expect("the ends are apart");
        self.add_curve_edge(
            Curve::Line(line),
            placement,
            (Umm(0.), Umm((b - a).length())),
            ends,
        )
    }

    /// An arc edge about `centre` from `ends[0]`, setting off along `towards`, for `length` along
    /// it to `ends[1]`.
    pub fn add_arc(
        &mut self,
        centre: Point3,
        ends: [VertexKey; 2],
        towards: Vector3,
        length: f64,
    ) -> EdgeKey {
        let start = self.point(ends[0]);
        let (circle, placement) =
            Circle::from_centre(&centre, &start, &towards, length).expect("an arc");
        self.add_curve_edge(
            Curve::Circle(circle),
            placement,
            (Umm(0.), Umm(length)),
            ends,
        )
    }

    /// A face of `surface`, placed by `placement`, bounded by `loops` of edges, each with whether
    /// the loop runs along it from its end to its start.
    pub fn add_face_on(
        &mut self,
        surface: Surface,
        placement: Isometry3,
        same_sense: bool,
        loops: &[&[(EdgeKey, bool)]],
    ) -> FaceKey {
        let (face, result) = self.stage(|batch| {
            let loops = loops
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|&(edge, reversed)| Ok(Coedge::new(batch.edge(edge)?, reversed)))
                        .collect::<Result<Vec<_>, OperationError>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            let surface = batch.add_surface(Arc::new(surface))?;
            batch.add_face(surface, placement, same_sense, loops, BASE_TOLERANCE)
        });
        result.face(face).expect("the face was installed")
    }

    /// A cube of side `size` from `origin`, as a shell of `kind`, staged in one batch: its faces in
    /// [`CUBE_FACES`] order, facing out of the cube for an outer shell and into it for a void.
    pub fn add_cube(
        &mut self,
        origin: Point3,
        size: f64,
        kind: ShellKind,
    ) -> (ShellKey, Vec<FaceKey>) {
        let ((shell, faces), result) = self.stage(|batch| stage_cube(batch, origin, size, kind));
        (
            result.shell(shell).expect("the shell was installed"),
            faces
                .into_iter()
                .map(|face| result.face(face).expect("the face was installed"))
                .collect(),
        )
    }

    /// Removes a face that no shell holds.
    pub fn remove_face(&mut self, face: FaceKey) {
        self.stage(|batch| {
            let face = batch.face(face)?;
            batch.remove_face(face)
        });
    }

    /// Makes the frame a body bounded by `shell` and commits the part.
    pub fn commit_body(mut self, shell: ShellKey) -> Part {
        let frame = self.frame;
        self.stage(|batch| {
            let shell = batch.shell(shell)?;
            batch.finish_body(frame, shell, Vec::new(), None)
        });
        self.operation
            .commit()
            .expect("the body owns every record")
            .0
    }

    fn point(&self, vertex: VertexKey) -> Point3 {
        self.part()
            .vertex(vertex)
            .expect("the vertex was added")
            .point_local
    }
}

fn stage_cube(
    batch: &mut Batch<'_>,
    origin: Point3,
    size: f64,
    kind: ShellKind,
) -> Result<(BatchRef<Shell>, Vec<BatchRef<golf_core::geometry::Face>>), OperationError> {
    let corner = |i: usize| {
        origin + Vector3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64) * size
    };
    let vertices = (0..8)
        .map(|i| batch.add_vertex(corner(i), BASE_TOLERANCE))
        .collect::<Result<Vec<_>, _>>()?;
    let mut edges: Vec<([usize; 2], BatchRef<golf_core::geometry::Edge>)> = Vec::new();
    let mut faces = Vec::new();
    for corners in CUBE_FACES {
        let mut corners = corners;
        if kind == ShellKind::Void {
            corners.reverse();
        }
        let mut coedges = Vec::new();
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            let found = edges.iter().find_map(|&(ends, e)| match ends {
                ends if ends == [a, b] => Some((e, false)),
                ends if ends == [b, a] => Some((e, true)),
                _ => None,
            });
            let (edge, reversed) = match found {
                Some(found) => found,
                None => {
                    let (line, placement) =
                        Line::between(&corner(a), &corner(b)).expect("the corners are apart");
                    let curve = batch.add_free_curve(Arc::new(Curve::Line(line)))?;
                    let edge = batch.add_edge(
                        curve,
                        placement,
                        (Umm(0.), Umm(size)),
                        [vertices[a], vertices[b]],
                        BASE_TOLERANCE,
                    )?;
                    edges.push(([a, b], edge));
                    (edge, false)
                }
            };
            coedges.push(Coedge::new(edge, reversed));
        }
        let [a, b, c, _] = corners.map(corner);
        let (plane, placement) =
            Plane::about(a, (b - a).cross(c - a), b - a).expect("the corners make a plane");
        let surface = batch.add_surface(Arc::new(Surface::Plane(plane)))?;
        faces.push(batch.add_face(surface, placement, true, vec![coedges], BASE_TOLERANCE)?);
    }
    let shell = batch.add_shell(faces.clone())?;
    Ok((shell, faces))
}

/// The unit cube, its shell and its faces in [`CUBE_FACES`] order.
pub fn cube() -> (Build, ShellKey, Vec<FaceKey>) {
    let mut build = Build::new();
    let (shell, faces) = build.add_cube(Point3::ZERO, 1., ShellKind::Outer);
    (build, shell, faces)
}
