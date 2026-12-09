/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use crate::geometry::DomainError;
use crate::geometry::EdgeKey;
use crate::geometry::Face;
use crate::geometry::FaceHandle;
use crate::geometry::FaceKey;

/// Whether a closed shell bounds a solid from outside or bounds a void inside one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShellKind {
    /// The shell bounds a solid from outside.
    #[default]
    Outer,
    /// The shell bounds a void inside a solid.
    Void,
}

impl ShellKind {
    /// The kind of a shell inside `held` other shells: [`Outer`](Self::Outer) for an even
    /// number, [`Void`](Self::Void) for an odd one.
    pub fn held_by(held: usize) -> Self {
        match held % 2 {
            0 => Self::Outer,
            _ => Self::Void,
        }
    }
}

/// What a shell holds: faces, a wire of edges, or one vertex.
#[derive(Clone, Debug, PartialEq)]
pub enum ShellContents<F, E, V> {
    /// Faces joined at their edges.
    Faces(Vec<F>),
    /// Edges joined at their vertices.
    Wire(Vec<E>),
    /// One vertex.
    Point(V),
}

impl<F, E, V> ShellContents<F, E, V> {
    /// The faces, or none when the shell is a wire or point.
    pub fn faces(&self) -> &[F] {
        match self {
            Self::Faces(faces) => faces,
            _ => &[],
        }
    }

    /// The same contents, with each face, edge or vertex passed through `face`, `edge` or
    /// `vertex`.
    ///
    /// # Errors
    ///
    /// The first error a function returns.
    pub fn try_map<A, B, C, X>(
        &self,
        face: impl FnMut(&F) -> Result<A, X>,
        edge: impl FnMut(&E) -> Result<B, X>,
        vertex: impl FnOnce(&V) -> Result<C, X>,
    ) -> Result<ShellContents<A, B, C>, X> {
        Ok(match self {
            Self::Faces(faces) => {
                ShellContents::Faces(faces.iter().map(face).collect::<Result<_, _>>()?)
            }
            Self::Wire(edges) => {
                ShellContents::Wire(edges.iter().map(edge).collect::<Result<_, _>>()?)
            }
            Self::Point(point) => ShellContents::Point(vertex(point)?),
        })
    }
}

/// The [`ShellContents`] of a [`Shell`] record, with a handle to each record it holds.
pub type ShellRecords =
    ShellContents<FaceHandle, crate::geometry::EdgeHandle, crate::geometry::VertexHandle>;

type Enclosure = (golf_bvh::Aabb<golf_spaces::Vector3>, f64);

/// A set of faces joined at their edges, or a wire of edges, or one vertex: the shell record of a
/// part. Each shell has one [`Owner`](crate::geometry::Owner).
#[derive(Clone, Debug)]
pub struct Shell {
    contents: ShellRecords,
    coordinate_limit: f64,
    enclosure: std::sync::OnceLock<Option<Enclosure>>,
    closed: std::sync::OnceLock<bool>,
}

impl Default for Shell {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl Shell {
    /// A shell of `faces`.
    pub fn new(faces: Vec<FaceHandle>) -> Self {
        Self::from_contents(ShellContents::Faces(faces))
    }

    /// A shell that holds `contents`.
    pub fn from_contents(contents: ShellRecords) -> Self {
        let mut record = Self {
            contents,
            coordinate_limit: 0.,
            enclosure: Default::default(),
            closed: Default::default(),
        };
        record.coordinate_limit = record
            .placement_inputs()
            .map(|p| p.abs().max_element())
            .fold(0., f64::max);
        record
    }

    /// The largest absolute component of a vertex or a record placement translation.
    pub(crate) fn coordinate_limit_local(&self) -> f64 {
        self.coordinate_limit
    }

    fn placement_inputs(&self) -> impl Iterator<Item = golf_spaces::Vector3> + '_ {
        let (wire, point) = match self.contents() {
            ShellContents::Wire(edges) => (edges.as_slice(), None),
            ShellContents::Point(vertex) => (&[][..], Some(vertex.point_local())),
            ShellContents::Faces(_) => (&[][..], None),
        };
        let faces = self.face_handles();
        let edges = faces
            .iter()
            .flat_map(|f| f.loops().iter().flatten().map(|c| &c.edge))
            .chain(wire);
        edges
            .flat_map(|e| {
                let [a, b] = e.vertex_positions_local();
                [a, b, e.placement_local.translation()]
            })
            .chain(faces.iter().map(|f| f.placement_local.translation()))
            .chain(point)
    }

    /// Exact finite-coordinate check for a placement close to the numerical limit.
    pub(crate) fn fits_placement(
        &self,
        placement: golf_spaces::Rigid<golf_spaces::Isometry3>,
    ) -> bool {
        self.placement_inputs().all(|p| (placement * p).is_finite())
    }

    /// What the shell holds.
    pub fn contents(&self) -> &ShellRecords {
        &self.contents
    }

    /// The keys of the shell's faces, in shell order.
    pub fn face_keys(&self) -> impl ExactSizeIterator<Item = FaceKey> + DoubleEndedIterator + '_ {
        self.face_handles().iter().map(|face| face.key)
    }

    /// The shell's faces, in shell order; none for a wire or point shell.
    pub fn face_handles(&self) -> &[FaceHandle] {
        self.contents.faces()
    }

    /// The key of the edge of each coedge of each face, or of each edge of a wire. An edge used
    /// twice appears twice.
    pub fn edge_keys(&self) -> impl Iterator<Item = crate::geometry::EdgeKey> + '_ {
        let wire = match &self.contents {
            ShellContents::Wire(edges) => edges.as_slice(),
            _ => &[],
        };
        self.face_handles()
            .iter()
            .flat_map(|f| f.loops().iter().flatten().map(|c| c.edge.key))
            .chain(wire.iter().map(|edge| edge.key))
    }

    /// The keys of the ends of each edge [`edge_keys`](Self::edge_keys) gives, or of a point
    /// shell's vertex. A vertex may appear more than once.
    pub fn vertex_keys(&self) -> impl Iterator<Item = crate::geometry::VertexKey> + '_ {
        let (wire, point) = match &self.contents {
            ShellContents::Wire(edges) => (edges.as_slice(), None),
            ShellContents::Point(vertex) => (&[][..], Some(vertex.key)),
            _ => (&[][..], None),
        };
        self.face_handles()
            .iter()
            .flat_map(|f| f.loops().iter().flatten().flat_map(|c| c.edge.ends()))
            .chain(wire.iter().flat_map(|edge| edge.ends()))
            .chain(point)
    }

    /// The shell's face records, in shell order.
    pub fn face_records(&self) -> impl ExactSizeIterator<Item = &Face> {
        self.face_handles().iter().map(|face| &**face)
    }

    /// Whether the shell has a face and every edge its faces' loops use is used twice. The
    /// result is worked out once and kept.
    pub fn closed_by_face_uses(&self) -> bool {
        *self
            .closed
            .get_or_init(|| closed_by_face_uses(self.face_records()))
    }

    /// A conservative box of all faces and the largest topology tolerance in the shell.
    pub fn face_enclosure(&self, placement: crate::geometry::BodyPlacement) -> Option<Enclosure> {
        let (local, tolerance) = (*self.enclosure.get_or_init(|| {
            let mut bounds = None;
            let mut tolerance = 0_f64;
            for face in self.face_records() {
                let b = face.uncached().enclosing_bounds_local()?;
                bounds = Some(bounds.map_or(b, |previous| b.union(&previous)));
                tolerance = tolerance.max(face.tolerance());
                for coedge in face.loops().iter().flatten() {
                    tolerance = tolerance.max(coedge.edge.tolerance());
                    for end in &coedge.edge.ends {
                        tolerance = tolerance.max(end.tolerance());
                    }
                }
            }
            Some((bounds?, tolerance))
        }))?;
        Some((
            crate::geometry::typed::placed_enclosure(local, placement.rigid())?,
            tolerance,
        ))
    }

    pub(in crate::geometry) fn bounds_with_local<'a>(
        &'a self,
        mut query: impl FnMut(
            &'a FaceHandle,
        )
            -> Result<crate::geometry::FaceQuery<'a>, crate::geometry::AccessError>,
    ) -> Result<Option<golf_bvh::Aabb<golf_spaces::Vector3>>, DomainError> {
        match self.contents() {
            ShellContents::Point(vertex) => {
                return Ok(Some(golf_bvh::Aabb::around(std::iter::once(
                    vertex.point_local(),
                ))));
            }
            ShellContents::Wire(edges) => {
                return Ok(edges
                    .iter()
                    .filter_map(|edge| edge.bounds_uncached_local().map(|bounds| bounds.aabb))
                    .reduce(|a, b| a.union(&b)));
            }
            ShellContents::Faces(_) => {}
        }
        self.face_handles()
            .iter()
            .try_fold(None, |bounds: Option<golf_bvh::Aabb<_>>, handle| {
                let next = query(handle)?.bounds_local()?;
                Ok(Some(bounds.map_or(next, |bounds| bounds.union(&next))))
            })
    }

    pub(in crate::geometry) fn boxes_with_local<'a>(
        &'a self,
        mut query: impl FnMut(
            &'a FaceHandle,
        )
            -> Result<crate::geometry::FaceQuery<'a>, crate::geometry::AccessError>,
    ) -> Result<Vec<Option<golf_bvh::Aabb<golf_spaces::Vector3>>>, crate::geometry::AccessError>
    {
        self.face_handles()
            .iter()
            .map(|handle| {
                crate::geometry::domain::available_geometry(query(handle)?.bounds_local())
            })
            .collect()
    }

    pub(in crate::geometry) fn ray_faces_with_local<'a>(
        &'a self,
        mut query: impl FnMut(
            &'a FaceHandle,
        )
            -> Result<crate::geometry::FaceQuery<'a>, crate::geometry::AccessError>,
    ) -> Result<
        Vec<(FaceKey, Option<crate::geometry::FaceGeometry<'a>>)>,
        crate::geometry::AccessError,
    > {
        self.face_handles()
            .iter()
            .map(|handle| Ok((handle.key, query(handle)?.try_ray_geometry_local()?)))
            .collect()
    }
}

/// Whether there is a face, and every edge the faces' loops use is used twice.
pub fn closed_by_face_uses<'a>(faces: impl IntoIterator<Item = &'a Face>) -> bool {
    let faces = faces.into_iter().collect::<Vec<_>>();
    let closed_alone = |face: &Face| {
        let surface = face.surface_local().geometry.as_ref();
        match surface {
            crate::geometry::Surface::Mesh(patch) => patch.facets().is_closed(),
            _ => {
                let periods = surface.periods();
                let poles = surface.singularities(face.tolerance());
                (0..2)
                    .all(|axis| periods[axis].is_some() || poles[axis].iter().all(Option::is_some))
            }
        }
    };
    !faces.is_empty()
        && faces
            .iter()
            .all(|face| !face.loops().is_empty() || closed_alone(face))
        && coedge_uses(faces.iter().copied()).values().all(|&n| n == 2)
}

/// How many coedges of `faces` use each edge. An edge no face uses is not in the map.
pub fn coedge_uses<'a>(faces: impl IntoIterator<Item = &'a Face>) -> HashMap<EdgeKey, usize> {
    faces
        .into_iter()
        .flat_map(|face| face.loops().iter().flatten())
        .fold(HashMap::new(), |mut uses, coedge| {
            *uses.entry(coedge.edge_key()).or_default() += 1;
            uses
        })
}
