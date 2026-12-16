/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Shells of faces into parts, at level 0: no pcurve is fitted and no seam removed here; each
//! face's domain does both when the part's batch installs the face, after the gaps between edges
//! and their faces have raised the edges' tolerances.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Placed;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Batch;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
use golf_core::part::BatchResult;
use golf_core::part::Colour;
use golf_core::part::ShellKind;
use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_step::Entity;
use golf_step::Id;
use golf_step::StepData;
use rayon::prelude::*;

use crate::ReadReport;
use crate::error::At;
use crate::error::InstanceKind;
use crate::error::Problem;
use crate::error::Read;
use crate::error::ReadWarning;
use crate::error::problem;
use crate::error::unsupported;
use crate::geometry::FileCurve;
use crate::geometry::FileSurface;
use crate::geometry::Geometry;
use crate::geometry::trimmed;
use crate::slivers::Slivers;

type VertexKey = BatchRef<golf_core::geometry::Vertex>;
type EdgeKey = BatchRef<golf_core::geometry::Edge>;
type FaceKey = BatchRef<golf_core::geometry::Face>;
type Coedge = golf_core::geometry::Coedge<EdgeKey>;

/// The cosine of the smallest turn at a knot of a NURBS edge that is a corner.
const CORNER_COSINE: f64 = 0.999_999_5;
/// The share of the distance between the vertices of an edge no longer than the tolerance that
/// it, its vertices and its faces are read at.
const CHORD_SHARE: f64 = 0.1;

/// A face's bounds and surface, read before its edges are made.
struct FaceRead {
    id: Id,
    /// Each loop's `EDGE_CURVE`s, outer loop first, each with whether it runs along the loop.
    uses: Vec<Vec<(Id, bool)>>,
    surface: FileSurface,
    /// Whether the face's normal is its surface's, as the file has them.
    same_sense: bool,
}

/// Builds one part from shells, keeping what it can: a face that can't be read is left out (the
/// part is then open there) with a warning. Every record is made at `made`, or a smaller tolerance
/// of its own beside a short edge, raised by how far its geometry was moved from the file's. The
/// file's tolerance decides what is recognised, split or left out; a vertex merges with another
/// only within the other's tolerance.
pub(crate) struct BodyBuilder<'a, 'b> {
    geometry: Geometry<'a>,
    colors: &'a HashMap<Id, Colour>,
    batch: Batch<'b>,
    vertex_inputs: HashMap<VertexKey, (Point3, f64)>,
    edge_inputs: HashMap<EdgeKey, Arc<SpaceCurve>>,
    /// The surfaces of the faces that use each edge.
    edge_surfaces: HashMap<EdgeKey, Vec<Arc<Placed<Surface>>>>,
    edge_ends: HashMap<EdgeKey, [VertexKey; 2]>,
    edge_tolerances: HashMap<EdgeKey, f64>,
    face_tolerances: HashMap<FaceKey, f64>,
    vertices: HashMap<Id, VertexKey>,
    /// Each edge read, as the edges it is split into at poles, apexes and corners, in its
    /// direction. Empty for one shorter than its tolerance.
    edges: HashMap<Id, Vec<EdgeKey>>,
    /// The vertices made, by the cell of a grid the size of the tolerance they are in.
    places: HashMap<[i64; 3], Vec<VertexKey>>,
    /// The points where the faces' surfaces collapse, as at a pole or an apex, each with its
    /// vertex once an edge is split there.
    poles: Vec<(Point3, Option<VertexKey>)>,
    /// For each `EDGE_CURVE`, the poles of the faces that use it, as indices into `poles`.
    edge_poles: HashMap<Id, Vec<usize>>,
    /// The `EDGE_CURVE`s that are the only edge of a loop.
    lone: HashSet<Id>,
    pub warnings: Vec<ReadWarning>,
    pub report: ReadReport,
    /// Each face read with a style of its own, and its colour.
    face_colours: Vec<(FaceKey, Colour)>,
    /// Each face read, by the file's face it was read from.
    pub faces: HashMap<Id, FaceKey>,
    /// The tolerance of each `EDGE_CURVE`, `VERTEX_POINT` and face read at less than the part's.
    own: HashMap<Id, f64>,
    /// The records made at a tolerance from `own`, or widened by a collapsed strip, whose tolerance
    /// is a maximum.
    maxima: Vec<BatchEntity>,
    /// The file's own tolerance, which a face must be no wider than to be collapsed.
    sliver_tolerance: f64,
    /// The tolerance a record is made at where nothing of its own lowers or raises it.
    made: f64,
    /// The faces collapsed, and the vertices and edges merged by collapsing them.
    slivers: Slivers,
}

impl<'a, 'b> BodyBuilder<'a, 'b> {
    pub fn new(
        batch: Batch<'b>,
        geometry: Geometry<'a>,
        colors: &'a HashMap<Id, Colour>,
        sliver_tolerance: f64,
        made: f64,
    ) -> Self {
        Self {
            geometry,
            colors,
            batch,
            vertex_inputs: HashMap::new(),
            edge_inputs: HashMap::new(),
            edge_surfaces: HashMap::new(),
            edge_ends: HashMap::new(),
            edge_tolerances: HashMap::new(),
            face_tolerances: HashMap::new(),
            vertices: HashMap::new(),
            edges: HashMap::new(),
            places: HashMap::new(),
            poles: Vec::new(),
            edge_poles: HashMap::new(),
            lone: HashSet::new(),
            warnings: Vec::new(),
            report: ReadReport::default(),
            face_colours: Vec::new(),
            faces: HashMap::new(),
            own: HashMap::new(),
            maxima: Vec::new(),
            sliver_tolerance,
            made,
            slivers: Slivers::default(),
        }
    }

    fn tolerance(&self) -> f64 {
        self.geometry.tolerance
    }

    /// The tolerance instance `id` is read at.
    fn own(&self, id: Id) -> f64 {
        self.own.get(&id).copied().unwrap_or(self.tolerance())
    }

    /// The tolerance kept instance `id` is made at, covering what a collapsed strip merged into
    /// it, and whether that is a maximum: where its own tolerance lowered it, or a strip widened it.
    fn made_at(&self, id: Id) -> (f64, bool) {
        let widened = self.slivers.widened(id);
        let own = self.own.get(&id).copied().filter(|&own| own < self.made);
        (
            own.unwrap_or(self.made).max(widened),
            own.is_some() || widened > 0.,
        )
    }

    /// Reads instance `id` at no more than `tolerance`.
    fn lower(&mut self, id: Id, tolerance: f64) {
        let own = self.own.entry(id).or_insert(tolerance);
        *own = own.min(tolerance);
    }

    /// Reads each edge of `uses` whose vertices are no further apart than the tolerance, its
    /// vertices and the faces that use it at [`CHORD_SHARE`] of that distance, so that the edge is
    /// kept. An edge too short for that to be at least the base tolerance is not, nor one a
    /// collapsed strip leaves out; one of a kept strip is not counted again.
    fn lower_short_edges(&mut self, uses: HashMap<Id, EdgeUse>, kept: &HashSet<Id>) {
        let tolerance = self.tolerance();
        let shortest = golf_core::part::BASE_TOLERANCE / CHORD_SHARE;
        for (edge, used) in uses {
            if used.chord < shortest || used.chord > tolerance || self.slivers.ends.contains(&edge)
            {
                continue;
            }
            self.report.edges_lowered += usize::from(!kept.contains(&edge));
            let lowered = CHORD_SHARE * used.chord;
            for id in [edge].into_iter().chain(used.vertices).chain(used.faces) {
                self.lower(id, lowered);
            }
        }
    }

    /// The part, coloured by the first of `color_of`, a solid or shell, that has a style, and each
    /// face by its own; with the warnings and the report.
    pub fn finish(
        mut self,
        color_of: &[Id],
    ) -> (Result<BatchResult, Problem>, Vec<ReadWarning>, ReadReport) {
        let colour = color_of.iter().find_map(|id| self.colors.get(id)).copied();
        let result = (|| {
            self.batch.set_colour(colour)?;
            for &(face, own) in &self.face_colours {
                self.batch.set_face_colour(face, Some(own))?;
            }
            for &entity in &self.maxima {
                match entity {
                    BatchEntity::Vertex(vertex) => {
                        let tolerance = self.vertex_inputs[&vertex].1;
                        self.batch.set_vertex_tolerance(vertex, tolerance, true)?;
                    }
                    BatchEntity::Edge(edge) => {
                        let tolerance = self.edge_tolerances[&edge];
                        self.batch.set_edge_tolerance(edge, tolerance, true)?;
                    }
                    BatchEntity::Face(face) => {
                        let tolerance = self.face_tolerances[&face];
                        self.batch.set_face_tolerance(face, tolerance, true)?;
                    }
                    _ => {}
                }
            }
            raise_to_face_gaps(
                &mut self.batch,
                &self.edge_inputs,
                &self.edge_tolerances,
                &self.edge_surfaces,
                self.geometry.search_limit,
                &mut self.report,
            )?;
            Ok(self.batch.materialize()?)
        })();
        (result, self.warnings, self.report)
    }

    /// Adds shells, each a `CLOSED_SHELL`, an `OPEN_SHELL` or an oriented one, of the kind given.
    /// Every face's surface is read first, so that each edge is split at the poles of the faces
    /// that use it. Fails where finding the faces to collapse needs more than the search limit.
    pub fn add_shells(
        &mut self,
        shells: &[(Id, ShellKind)],
        reverse: &HashSet<Id>,
    ) -> Result<(), Problem> {
        let uses = edge_uses(&self.geometry, shells);
        self.slivers = crate::slivers::find(&self.geometry, shells, &uses, self.sliver_tolerance)?;
        for &(face, width) in &self.slivers.faces {
            self.warnings.push(problem(face, Problem::Sliver(width)));
            self.report.slivers_collapsed += 1;
            self.report.widest_sliver = self.report.widest_sliver.max(width);
        }
        // A strip that would not join its neighbours is kept, its records at a tenth of its width
        // so that nothing across it is merged.
        let mut kept = HashSet::new();
        for (face, width, records) in std::mem::take(&mut self.slivers.kept) {
            self.warnings
                .push(problem(face, Problem::SliverKept(width)));
            self.report.slivers_kept += 1;
            let lowered = (CHORD_SHARE * width).max(golf_core::part::BASE_TOLERANCE);
            for &id in &records {
                self.lower(id, lowered);
            }
            kept.extend(records);
        }
        let collapsed = self
            .slivers
            .faces
            .iter()
            .map(|&(face, _)| face)
            .collect::<HashSet<_>>();
        self.lower_short_edges(uses, &kept);
        let read = shells
            .iter()
            .map(|&(id, _)| {
                let (faces, flip) = shell(self.geometry.data, id)?;
                let faces = faces
                    .into_iter()
                    .filter(|face| !collapsed.contains(face))
                    .map(|face| self.read_face(face, flip != reverse.contains(&id)))
                    .collect::<Vec<_>>();
                Ok((id, faces))
            })
            .collect::<Vec<Read<_>>>();
        for face in read.iter().flatten().flat_map(|(_, faces)| faces).flatten() {
            self.add_poles(face);
            self.lone
                .extend(face.uses.iter().filter_map(|edges| match edges[..] {
                    [(edge, _)] => Some(edge),
                    _ => None,
                }));
        }
        for shell in read {
            let (shell, faces) = match shell {
                Ok(read) => read,
                Err(warning) => {
                    self.warnings.push(warning);
                    continue;
                }
            };
            if let Err(error) = self
                .batch
                .reserve_body(golf_spaces::typed::Isometry::identity())
                .at(shell)
            {
                self.warnings.push(error);
                continue;
            }
            self.vertices.clear();
            self.edges.clear();
            self.places.clear();
            for (_, vertex) in &mut self.poles {
                *vertex = None;
            }
            let mut added = Vec::new();
            for face in faces {
                match face.and_then(|face| self.add_face(face)) {
                    Ok(face) => {
                        added.push(face);
                        self.report.faces += 1;
                    }
                    Err(warning) => {
                        self.warnings.push(warning);
                        self.report.faces_skipped += 1;
                    }
                }
            }
            if !added.is_empty()
                && let Err(warning) = self.batch.add_shell(added).at(shell)
            {
                self.warnings.push(warning);
            }
        }
        Ok(())
    }

    /// Notes where `face`'s surface collapses, as a pole of each edge it uses: an edge through a
    /// pole has no pcurve that is one curve there, so it is split there.
    fn add_poles(&mut self, face: &FaceRead) {
        let tolerance = self.own(face.id);
        let surface = &face.surface;
        for pole in surface.surface.singular_points(tolerance) {
            let pole = surface.isometry * pole;
            let i = match self
                .poles
                .iter()
                .position(|(p, _)| (p - pole).length() <= tolerance)
            {
                Some(i) => i,
                None => {
                    self.poles.push((pole, None));
                    self.poles.len() - 1
                }
            };
            for &(edge, _) in face.uses.iter().flatten() {
                let poles = self.edge_poles.entry(edge).or_default();
                if !poles.contains(&i) {
                    poles.push(i);
                }
            }
        }
    }

    /// A face's bounds and surface, read before any of its edges is made.
    fn read_face(&self, id: Id, flip: bool) -> Read<FaceRead> {
        let data = self.geometry.data;
        let FaceBounds {
            uses,
            surface,
            same_sense,
        } = face_bounds(data, id, flip)?;
        let uses = uses
            .into_iter()
            .map(|edges| self.kept_edges(edges))
            .collect::<Read<Vec<_>>>()?;
        // The vertices first, to size swept surfaces.
        let mut points = Vec::new();
        for &(edge, _) in uses.iter().flatten() {
            for v in self.geometry.edge_vertices(edge)? {
                points.push(self.geometry.vertex_point(v)?);
            }
        }
        let geometry = Geometry {
            tolerance: self.own(id),
            ..self.geometry
        };
        let surface = geometry.surface(surface, &points)?;
        Ok(FaceRead {
            id,
            uses,
            surface,
            same_sense,
        })
    }

    fn add_face(&mut self, face: FaceRead) -> Read<FaceKey> {
        let FaceRead {
            id,
            uses,
            surface:
                FileSurface {
                    surface,
                    isometry,
                    recognised,
                    reversed,
                    apart,
                    snapped,
                },
            same_sense,
        } = face;
        self.report.surfaces_recognised += usize::from(recognised);
        self.report.largest_recognised = self.report.largest_recognised.max(apart.bound());
        let same_sense = same_sense != reversed;

        let mut loops = Vec::new();
        for oriented in uses {
            let mut coedges = Vec::new();
            for (edge, orientation) in oriented {
                // Each edge runs from the file's start vertex to its end vertex. One shorter than
                // the tolerance bounds nothing.
                let parts = self.edge(edge)?;
                let coedge = |edge, reversed| Coedge::new(edge, reversed);
                match orientation {
                    true => coedges.extend(parts.into_iter().map(|e| coedge(e, false))),
                    false => coedges.extend(parts.into_iter().rev().map(|e| coedge(e, true))),
                }
            }
            match coedges.is_empty() {
                true => self.warnings.push(problem(id, Problem::EmptyLoop)),
                false => loops.push(coedges),
            }
        }
        loops.iter().enumerate().try_for_each(|(row, coedges)| {
            let ends = coedges
                .iter()
                .map(|coedge| {
                    let ends = self.edge_ends[&coedge.edge];
                    [
                        ends[usize::from(coedge.reversed)],
                        ends[usize::from(!coedge.reversed)],
                    ]
                })
                .collect::<Vec<_>>();
            golf_core::part::check_loop(row, &ends).at(id)
        })?;
        let surface = Arc::new(Placed::new(surface, isometry));
        if turns_right_at_seams(&self.edge_inputs, &surface, same_sense, &loops) {
            for coedges in &mut loops {
                coedges.reverse();
                coedges.iter_mut().for_each(|c| c.reversed = !c.reversed);
            }
        }
        // The surface is as far from the file's as recognition found, or as snapping moved it.
        let (own, maximum) = self.made_at(id);
        let tolerance = own + apart.bound() + snapped;
        let placement = surface.isometry;
        golf_core::part::check_input_frame(tolerance, placement).at(id)?;
        let edges = loops.iter().flatten().map(|c| c.edge).collect::<Vec<_>>();
        let stored = self.batch.add_surface(surface.geometry.clone()).at(id)?;
        let face = self
            .batch
            .add_face(stored, placement, same_sense, loops, tolerance)
            .at(id)?;
        for edge in edges {
            let surfaces = self.edge_surfaces.entry(edge).or_default();
            if !surfaces.iter().any(|s| Arc::ptr_eq(s, &surface)) {
                surfaces.push(Arc::clone(&surface));
            }
        }
        self.face_tolerances.insert(face, tolerance);
        if maximum {
            self.maxima.push(BatchEntity::Face(face));
        }
        if let Some(&own) = self.colors.get(&id) {
            self.face_colours.push((face, own));
        }
        self.faces.insert(id, face);
        Ok(face)
    }

    /// A loop's `EDGE_CURVE`s with each merged edge replaced by the one kept, run the way its
    /// merged vertices say, and the ends of collapsed faces left out.
    fn kept_edges(&self, edges: Vec<(Id, bool)>) -> Read<Vec<(Id, bool)>> {
        let ends = |e: Id| {
            Read::Ok(
                self.geometry
                    .edge_vertices(e)?
                    .map(|v| self.slivers.vertex(v)),
            )
        };
        edges
            .into_iter()
            .filter(|(e, _)| !self.slivers.ends.contains(e))
            .map(|(e, forward)| {
                let kept = self.slivers.edge(e);
                if kept == e {
                    return Ok((e, forward));
                }
                let same = ends(e)?[0] == ends(kept)?[0];
                Ok((kept, forward == same))
            })
            .collect()
    }

    fn point(&self, v: VertexKey) -> Point3 {
        self.vertex_inputs[&v].0
    }

    fn vertex(&mut self, id: Id) -> Read<VertexKey> {
        let id = self.slivers.vertex(id);
        if let Some(&v) = self.vertices.get(&id) {
            return Ok(v);
        }
        let point = self.geometry.vertex_point(id)?;
        // A vertex within the tolerance of a pole or an apex is there, so that edges to it end
        // there rather than passing it.
        let reach = self.own(id).max(self.slivers.widened(id));
        let (tolerance, maximum) = self.made_at(id);
        golf_core::part::check_vertex(point, tolerance).at(id)?;
        let pole = self
            .poles
            .iter()
            .position(|(pole, _)| (pole - point).length() <= reach);
        let v = match pole {
            Some(i) => self.pole_vertex(i, id)?,
            None => match self.near(&point, reach) {
                Some(v) => v,
                None => {
                    let v = self.add_vertex(point, tolerance, id)?;
                    self.places.entry(self.cell(&point)).or_default().push(v);
                    if maximum {
                        self.maxima.push(BatchEntity::Vertex(v));
                    }
                    v
                }
            },
        };
        self.vertices.insert(id, v);
        Ok(v)
    }

    /// The vertex at pole `i`, made the first time instance `id` needs it.
    fn pole_vertex(&mut self, i: usize, id: Id) -> Read<VertexKey> {
        match self.poles[i].1 {
            Some(v) => Ok(v),
            None => {
                let v = self.add_vertex(self.poles[i].0, self.made, id)?;
                self.poles[i].1 = Some(v);
                Ok(v)
            }
        }
    }

    fn add_vertex(&mut self, point: Point3, tolerance: f64, id: Id) -> Read<VertexKey> {
        golf_core::part::check_vertex(point, tolerance).at(id)?;
        let vertex = self.batch.add_vertex(point, tolerance).at(id)?;
        self.vertex_inputs.insert(vertex, (point, tolerance));
        Ok(vertex)
    }

    /// Which cell of a grid the size of the tolerance `point` is in.
    fn cell(&self, point: &Point3) -> [i64; 3] {
        [0, 1, 2].map(|i| (point[i] / self.tolerance()).floor() as i64)
    }

    /// A vertex already made within `tolerance` of `point`, and within its own. Points that close
    /// are one, as STEP has it.
    fn near(&self, point: &Point3, tolerance: f64) -> Option<VertexKey> {
        let [x, y, z] = self.cell(point);
        (-1..=1)
            .flat_map(|i| {
                (-1..=1).flat_map(move |j| {
                    (-1..=1).map(move |k| {
                        [
                            x.saturating_add(i),
                            y.saturating_add(j),
                            z.saturating_add(k),
                        ]
                    })
                })
            })
            .filter_map(|cell| self.places.get(&cell))
            .flatten()
            .copied()
            .find(|&v| {
                let own = self.vertex_inputs[&v].1;
                (self.point(v) - point).length() <= tolerance.min(own)
            })
    }

    /// The edges for an `EDGE_CURVE`, made on first use: none for one shorter than its tolerance,
    /// and more than one for one through a pole, an apex or a corner.
    fn edge(&mut self, id: Id) -> Read<Vec<EdgeKey>> {
        if let Some(edges) = self.edges.get(&id) {
            return Ok(edges.clone());
        }
        let made = self.make_edge(id)?;
        self.edges.insert(id, made.clone());
        Ok(made)
    }

    /// An edge on `curve`, `apart` from the file's curve where it was recognised.
    fn add_edge(
        &mut self,
        curve: Curve,
        isometry: golf_core::geometry::Isometry<3>,
        ends: [VertexKey; 2],
        apart: Error,
        id: Id,
    ) -> Read<EdgeKey> {
        let span = curve.span();
        let curve = SpaceCurve::free(
            curve,
            golf_spaces::Rigid::new(isometry)
                .map_err(golf_core::geometry::GeometryError::from)
                .at(id)?,
        );
        // The file's curve can end further from its vertices than its tolerance: the edge then
        // takes the gap measured as its tolerance.
        let gap = [Umm(0.), Umm(span)]
            .iter()
            .zip(ends)
            .map(|(&u, v)| (curve.point(u) - self.point(v)).length())
            .fold(0., f64::max);
        let (own, maximum) = self.made_at(id);
        let tolerance = own + apart.bound();
        if gap > tolerance {
            self.report.tolerances_raised += 1;
            self.report.largest_gap = self.report.largest_gap.max(gap);
        }
        let geometry = Arc::new(curve);
        golf_core::part::check_input_frame(tolerance.max(gap), isometry).at(id)?;
        golf_core::geometry::check_parameter_range(span, geometry.period(), (Umm(0.), Umm(span)))
            .at(id)?;
        let (curve, placement) = self.batch.add_placed_curve(&geometry).at(id)?;
        let e = self
            .batch
            .add_edge(
                curve,
                placement,
                (Umm(0.), Umm(span)),
                ends,
                tolerance.max(gap),
            )
            .at(id)?;
        self.edge_inputs.insert(e, geometry);
        self.edge_ends.insert(e, ends);
        self.edge_tolerances.insert(e, tolerance.max(gap));
        if maximum {
            self.maxima.push(BatchEntity::Edge(e));
        }
        Ok(e)
    }

    fn make_edge(&mut self, id: Id) -> Read<Vec<EdgeKey>> {
        let data = self.geometry.data;
        let r = data.record(id, "EDGE_CURVE").at(id)?;
        let (start, end) = (r.reference(1).at(id)?, r.reference(2).at(id)?);
        let (start, end) = (self.slivers.vertex(start), self.slivers.vertex(end));
        let same_sense = r.boolean(4).at(id)?;
        let curve = self.geometry.curve(r.reference(3).at(id)?)?;
        let (start_v, end_v) = (self.vertex(start)?, self.vertex(end)?);
        let (p, q) = (self.point(start_v), self.point(end_v));
        let tolerance = self.own(id);
        // An edge whose two vertices are one goes all the way round where the file gives it one
        // vertex, two at one place, or where it is the only edge of a loop. Elsewhere, two vertices
        // merged because they are close are more often the ends of a short edge.
        let round = start == end
            || start_v == end_v
                && (self.lone.contains(&id)
                    || self.geometry.vertex_point(start)? == self.geometry.vertex_point(end)?);
        let Some((whole, isometry, apart)) =
            trimmed(&curve, &p, &q, round, same_sense, tolerance).at(id)?
        else {
            self.warnings.push(problem(id, Problem::ShortEdge));
            return Ok(Vec::new());
        };
        if matches!(curve, FileCurve::Nurbs(_)) && !matches!(whole, Curve::Nurbs(_)) {
            self.report.recognised += 1;
            self.report.largest_recognised = self.report.largest_recognised.max(apart.bound());
        }
        // Where the edge is split, away from its ends, in order along it: at the poles it passes
        // through, and, on a NURBS curve, at corners, which a smooth pcurve could only follow by
        // ever smaller spans.
        let span = whole.span();
        let creases = match (&curve, &whole) {
            (FileCurve::Nurbs(nurbs), Curve::Nurbs(_)) => creases(nurbs),
            _ => Vec::new(),
        };
        let poles = self.edge_poles.get(&id).map_or(&[][..], Vec::as_slice);
        let candidates = poles
            .iter()
            .map(|&i| (self.poles[i].0, Some(i)))
            .chain(creases.into_iter().map(|p| (p, None)));
        let mut through = candidates
            .filter_map(|(point, pole)| {
                let local = isometry.inverse_transform_point(point);
                let t = whole
                    .project_for_or(&local, None, ProjectionRequest::Parameter(tolerance))
                    .ok()?
                    .0;
                let on = (isometry * whole.point(Umm(t)) - point).length() <= tolerance;
                (on && t > tolerance && t < span - tolerance).then_some((t, point, pole))
            })
            .collect::<Vec<_>>();
        if through.is_empty() {
            return Ok(vec![self.add_edge(
                whole,
                isometry,
                [start_v, end_v],
                apart,
                id,
            )?]);
        }
        through.sort_by(|a, b| a.0.total_cmp(&b.0));
        through.dedup_by(|b, a| b.0 - a.0 <= tolerance);
        let mut stops = vec![start_v];
        let (made, maximum) = self.made_at(id);
        for &(_, point, pole) in &through {
            let vertex = match pole {
                Some(i) => self.pole_vertex(i, id)?,
                None => {
                    let v = self.add_vertex(point, made, id)?;
                    if maximum {
                        self.maxima.push(BatchEntity::Vertex(v));
                    }
                    v
                }
            };
            stops.push(vertex);
        }
        stops.push(end_v);
        let mut edges = Vec::new();
        for pair in stops.windows(2) {
            let (a, b) = (self.point(pair[0]), self.point(pair[1]));
            if let Some((curve, isometry, apart)) =
                trimmed(&curve, &a, &b, false, same_sense, tolerance).at(id)?
            {
                edges.push(self.add_edge(curve, isometry, [pair[0], pair[1]], apart, id)?);
            }
        }
        Ok(edges)
    }
}

/// The sine of the smallest turn between two edges at a vertex that has a direction.
const TURN_SINE: f64 = 1e-6;

/// Whether `loops` turn right, seen against the face's normal, at every corner where they run into
/// or out of a seam, an edge they use once each way, and there is such a corner. Loops that run the
/// right way round a seam, which is inside the face, turn left at one of the two corners at each of
/// its ends.
fn turns_right_at_seams(
    inputs: &HashMap<EdgeKey, Arc<SpaceCurve>>,
    surface: &Placed<golf_core::geometry::Surface>,
    same_sense: bool,
    loops: &[Vec<Coedge>],
) -> bool {
    let uses = loops
        .iter()
        .flatten()
        .fold(HashMap::<EdgeKey, Vec<bool>>::new(), |mut uses, c| {
            uses.entry(c.edge).or_default().push(c.reversed);
            uses
        });
    let seam = |c: &Coedge| {
        uses.get(&c.edge)
            .is_some_and(|r| matches!(r[..], [a, b] if a != b))
    };
    // The point and direction where the coedge starts (`end` false) or ends, as the loop runs.
    let along = |c: &Coedge, end: bool| {
        let edge = inputs.get(&c.edge)?;
        let share = if end != c.reversed { 1. } else { 0. };
        let sign = if c.reversed { -1. } else { 1. };
        let parameter = Umm(share * edge.span());
        let tangent = edge
            .tangent(parameter)
            .try_normalize_over(f64::MIN_POSITIVE)?;
        Some((edge.point(parameter), tangent * sign))
    };
    let turns = loops.iter().flat_map(|coedges| {
        coedges
            .iter()
            .zip(coedges.iter().cycle().skip(1))
            .filter(|&(before, after)| seam(before) != seam(after))
            .map(|(before, after)| {
                let (_, arriving) = along(before, true)?;
                let (at, leaving) = along(after, false)?;
                let normal = surface.outward_normal_at(at, same_sense).ok()?;
                let sine = arriving.cross(leaving).dot(normal);
                (sine.abs() > TURN_SINE).then_some(sine < 0.)
            })
    });
    let turns = turns.collect::<Vec<_>>();
    !turns.is_empty() && turns.iter().all(|&right| right == Some(true))
}

/// The points of `nurbs` at its knots inside its domain that repeat as many times as its degree,
/// where it turns a corner.
fn creases(nurbs: &golf_core::nurbs::Spline<Vector3>) -> Vec<Point3> {
    let (min, max) = nurbs.domain();
    let degree = nurbs.degree();
    let step = (max - min) * 1e-9;
    let direction = |t: f64| nurbs.derivatives::<2>(t)[1].try_normalize_over(f64::MIN_POSITIVE);
    nurbs
        .knots()
        .knots()
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= degree && min < run[0] && run[0] < max)
        .map(|run| run[0])
        .filter(|&t| match (direction(t - step), direction(t + step)) {
            (Some(before), Some(after)) => before.dot(after) < CORNER_COSINE,
            _ => true,
        })
        .map(|t| nurbs.point(t))
        .collect()
}

/// A shell's faces, and whether an oriented shell turns them over.
pub(crate) fn shell(data: &StepData, id: Id) -> Read<(Vec<Id>, bool)> {
    let entity = data.entity(id).at(id)?;
    match entity.simple() {
        Some(record)
            if matches!(
                record.name.as_str(),
                "ORIENTED_CLOSED_SHELL" | "ORIENTED_OPEN_SHELL"
            ) =>
        {
            let element = record.reference(2).at(id)?;
            let faces = shell_faces(data.entity(element).at(element)?)?;
            Ok((faces, !record.boolean(3).at(id)?))
        }
        _ => Ok((shell_faces(entity)?, false)),
    }
}

/// A face's bounds, as the file gives them.
pub(crate) struct FaceBounds {
    /// Each loop's `EDGE_CURVE`s, outer loop first, each with whether it runs along the loop.
    pub uses: Vec<Vec<(Id, bool)>>,
    pub surface: Id,
    /// Whether the face's normal is its surface's.
    same_sense: bool,
}

pub(crate) fn face_bounds(data: &StepData, id: Id, flip: bool) -> Read<FaceBounds> {
    let entity = data.entity(id).at(id)?;
    let record = entity
        .record("ADVANCED_FACE")
        .or_else(|| entity.record("FACE_SURFACE"))
        .ok_or_else(|| unsupported(id, InstanceKind::Face, entity.name()))?;
    let bounds = record.references(1).at(id)?;
    let surface = record.reference(2).at(id)?;
    let same_sense = record.boolean(3).at(id)? != flip;

    // Outer bound first; each bound an EDGE_LOOP of ORIENTED_EDGEs.
    let mut bound_list = Vec::new();
    for bound in bounds {
        let b = data.entity(bound).at(bound)?;
        let r = b
            .records
            .iter()
            .find(|r| r.name.contains("BOUND"))
            .ok_or_else(|| unsupported(bound, InstanceKind::Bound, b.name()))?;
        let outer = r.name == "FACE_OUTER_BOUND";
        let loop_id = r.reference(1).at(bound)?;
        let orientation = r.boolean(2).at(bound)? != flip;
        bound_list.push((outer, loop_id, orientation));
    }
    bound_list.sort_by_key(|&(outer, ..)| !outer);

    let mut uses = Vec::new();
    for &(_, loop_id, orientation) in &bound_list {
        let entity = data.entity(loop_id).at(loop_id)?;
        if entity.is("VERTEX_LOOP") {
            // A loop of one vertex, at a pole or an apex: the face's domain runs along the
            // singularity there instead.
            continue;
        }
        let record = entity.expect("EDGE_LOOP").at(loop_id)?;
        let mut oriented = Vec::new();
        for oe in record.references(1).at(loop_id)? {
            let r = data.record(oe, "ORIENTED_EDGE").at(oe)?;
            oriented.push((r.reference(3).at(oe)?, r.boolean(4).at(oe)?));
        }
        if !orientation {
            oriented.reverse();
            for o in &mut oriented {
                o.1 = !o.1;
            }
        }
        uses.push(oriented);
    }
    Ok(FaceBounds {
        uses,
        surface,
        same_sense,
    })
}

/// An `EDGE_CURVE` of a part.
pub(crate) struct EdgeUse {
    /// How far apart its vertices are, in millimetres.
    pub chord: f64,
    pub vertices: [Id; 2],
    /// The faces whose loops use it.
    pub faces: Vec<Id>,
}

/// Each `EDGE_CURVE` of the faces of `shells`. Shells, faces and edges that can't be read are
/// passed over: reading the part reports them.
pub(crate) fn edge_uses(geometry: &Geometry, shells: &[(Id, ShellKind)]) -> HashMap<Id, EdgeUse> {
    let data = geometry.data;
    let point = |v: Id| geometry.vertex_point(v).ok();
    let ends = |edge: Id| {
        let vertices = geometry.edge_vertices(edge).ok()?;
        Some((vertices, point(vertices[0])?, point(vertices[1])?))
    };
    let faces = shells
        .iter()
        .filter_map(|&(s, _)| shell(data, s).ok())
        .flat_map(|(faces, _)| faces);
    let mut uses = HashMap::<Id, EdgeUse>::new();
    for face in faces {
        let Ok(bounds) = face_bounds(data, face, false) else {
            continue;
        };
        for (edge, _) in bounds.uses.into_iter().flatten() {
            if let Some(known) = uses.get_mut(&edge) {
                if !known.faces.contains(&face) {
                    known.faces.push(face);
                }
                continue;
            }
            if let Some((vertices, p, q)) = ends(edge) {
                uses.insert(
                    edge,
                    EdgeUse {
                        chord: (p - q).length(),
                        vertices,
                        faces: vec![face],
                    },
                );
            }
        }
    }
    uses
}

/// The faces of a `CLOSED_SHELL`, `OPEN_SHELL` or `CONNECTED_FACE_SET`, given simply or as a
/// complex instance.
pub(crate) fn shell_faces(entity: &Entity) -> Read<Vec<Id>> {
    let id = entity.id;
    match entity.simple() {
        Some(record) => match record.name.as_str() {
            "CLOSED_SHELL" | "OPEN_SHELL" | "CONNECTED_FACE_SET" => record.references(1).at(id),
            other => Err(unsupported(id, InstanceKind::Shell, other.to_string())),
        },
        // A complex instance holds each part's own parameters in that part's record.
        None => match entity.record("CONNECTED_FACE_SET") {
            Some(record) => record.references(0).at(id),
            None => Err(unsupported(id, InstanceKind::Shell, entity.name())),
        },
    }
}

/// Raises the tolerance of each edge further from the surface of a face that uses it than its
/// tolerance, to that distance, in `batch`: the file's tolerance does not hold there. Before the
/// part is made, so that what is computed from its edges' tolerances is computed once.
fn raise_to_face_gaps(
    batch: &mut Batch<'_>,
    inputs: &HashMap<EdgeKey, Arc<SpaceCurve>>,
    tolerances: &HashMap<EdgeKey, f64>,
    surfaces: &HashMap<EdgeKey, Vec<Arc<Placed<Surface>>>>,
    search_limit: usize,
    report: &mut ReadReport,
) -> Result<(), Problem> {
    let raised = surfaces
        .par_iter()
        .filter_map(|(&edge, surfaces)| {
            let tolerance = tolerances[&edge];
            let golf_core::geometry::SpaceCurveRef::Free(curve) = inputs[&edge].borrowed() else {
                return None;
            };
            let range = (Umm(0.), Umm(curve.geometry.span()));
            let surfaces = surfaces.iter().map(|surface| (**surface).as_ref());
            crate::gaps::face_gap(curve, range, tolerance, surfaces, search_limit)
                .map(|gap| gap.filter(|&gap| gap > tolerance).map(|gap| (edge, gap)))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    for &(edge, gap) in &raised {
        batch.raise_edge_tolerance(edge, gap, golf_core::part::Reason::Sampled)?;
    }
    report.tolerances_raised_to_faces = raised.len();
    report.largest_face_gap = raised.iter().map(|&(_, gap)| gap).fold(0., f64::max);
    Ok(())
}
