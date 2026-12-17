/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What each operand's vertices, edges and faces are in the other operand.
//!
//! An entity with no entry has not been looked at. An operation that made the tool from the target
//! may fill in what it knows before the Boolean; the Boolean fills in the rest and looks again at
//! nothing already there.

use std::collections::HashMap;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_core::geometry::ChordLeaf;
use golf_core::geometry::Curve;
use golf_core::geometry::PlacedOwnerRef;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::meet::Track;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::PartView;
use golf_core::part::PlacedPart;
use golf_core::part::VertexKey;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::FaceId;
use super::OperandEdge;
use super::sections::Builder;
use super::sections::face_pairs;
use super::sections::geometry;
use super::tolerances::Tolerances;

/// What the two operands of a Boolean share, by operand: 0 the target, 1 the tool.
#[derive(Clone, Debug, Default)]
pub struct Mapping {
    faces: [HashMap<FaceKey, Vec<SharedFace>>; 2],
    edges: [HashMap<EdgeKey, EdgeMatch>; 2],
    vertices: [HashMap<VertexKey, VertexMatch>; 2],
}

/// A face of the other operand on the same surface, where the two faces' boxes overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedFace {
    /// The face of the other operand.
    pub face: FaceKey,
    /// Whether the two faces' outward normals point the same way.
    pub same_direction: bool,
}

/// What an edge runs along in the other operand.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeMatch {
    /// The other operand's edges along the same curve.
    pub along: Vec<EdgeAlong>,
    /// The other operand's faces whose surfaces the edge lies on all along, of those whose boxes
    /// its box, grown by the reach of their tolerances, overlaps.
    pub on_faces: Vec<FaceKey>,
}

/// How an edge runs along an edge of the other operand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeAlong {
    /// Each edge runs along all of the other.
    Whole {
        /// The edge of the other operand.
        edge: EdgeKey,
        /// Whether the two edges run the same way.
        same_direction: bool,
    },
    /// The edges run along each other between parameters `own`, on this edge, and `other`, on the
    /// other edge, each pair increasing.
    Part {
        /// The edge of the other operand.
        edge: EdgeKey,
        /// Where the edges meet, as parameters on this edge's curve.
        own: (f64, f64),
        /// Where the edges meet, as parameters on the other edge's curve.
        other: (f64, f64),
    },
}

/// Where a vertex lies in the other operand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VertexMatch {
    /// Within the merging distance of a vertex of the other operand.
    Vertex(VertexKey),
    /// On an edge of the other operand, at its parameter `t`, and at none of its vertices.
    OnEdge {
        /// The edge of the other operand.
        edge: EdgeKey,
        /// The parameter on the edge's curve.
        t: f64,
    },
    /// On a face of the other operand, at its parameters `uv`, and on none of its edges.
    OnFace {
        /// The face of the other operand.
        face: FaceKey,
        /// The parameters on the face's surface.
        uv: Point2,
    },
    /// On no vertex, edge or face of the other operand.
    New,
}

impl EdgeMatch {
    pub(crate) fn has_whole(&self) -> bool {
        self.along
            .iter()
            .any(|a| matches!(a, EdgeAlong::Whole { .. }))
    }

    pub(crate) fn whole_to(&self, target: EdgeKey) -> bool {
        self.along
            .iter()
            .any(|a| matches!(a, EdgeAlong::Whole { edge, .. } if *edge == target))
    }
}

impl EdgeAlong {
    /// The edge of the other operand.
    pub fn edge(&self) -> EdgeKey {
        match *self {
            EdgeAlong::Whole { edge, .. } | EdgeAlong::Part { edge, .. } => edge,
        }
    }
}

impl Mapping {
    /// Carries established topology relations through a change of working coordinates.
    pub(super) fn for_parts(&self, parts: [&golf_core::part::Part; 2]) -> Self {
        let mut subset = Self::new();
        for side in 0..2 {
            let own = parts[side];
            let other = parts[1 - side];
            for (&key, faces) in &self.faces[side] {
                if own.face_record(key).is_ok() {
                    subset.set_face(
                        side,
                        key,
                        faces
                            .iter()
                            .copied()
                            .filter(|f| other.face_record(f.face).is_ok())
                            .collect(),
                    );
                }
            }
            for (&key, matched) in &self.edges[side] {
                if own.edge_record(key).is_ok() {
                    let mut matched = matched.clone();
                    matched
                        .along
                        .retain(|a| other.edge_record(a.edge()).is_ok());
                    matched.on_faces.retain(|&f| other.face_record(f).is_ok());
                    subset.set_edge(side, key, matched);
                }
            }
            for (&key, &matched) in &self.vertices[side] {
                if own.vertex(key).is_ok() {
                    let present = match matched {
                        VertexMatch::Vertex(k) => other.vertex(k).is_ok(),
                        VertexMatch::OnEdge { edge, .. } => other.edge_record(edge).is_ok(),
                        VertexMatch::OnFace { face, .. } => other.face_record(face).is_ok(),
                        VertexMatch::New => true,
                    };
                    subset.set_vertex(side, key, if present { matched } else { VertexMatch::New });
                }
            }
        }
        subset
    }

    pub(super) fn revised(
        self,
        changes: [&golf_core::part::ChangeMap; 2],
    ) -> Result<Self, golf_core::part::OperationError> {
        let mut revised = Self::new();
        for (side, entries) in self.faces.into_iter().enumerate() {
            for (key, mut faces) in entries {
                for entry in &mut faces {
                    entry.face = changes[1 - side]
                        .face(entry.face)?
                        .ok_or(golf_core::part::OperationError::Removed)?;
                }
                revised.set_face(
                    side,
                    changes[side]
                        .face(key)?
                        .ok_or(golf_core::part::OperationError::Removed)?,
                    faces,
                );
            }
        }
        for (side, entries) in self.edges.into_iter().enumerate() {
            for (key, mut matched) in entries {
                for along in &mut matched.along {
                    let (EdgeAlong::Whole { edge, .. } | EdgeAlong::Part { edge, .. }) = along;
                    *edge = changes[1 - side]
                        .edge(*edge)?
                        .ok_or(golf_core::part::OperationError::Removed)?;
                }
                for face in &mut matched.on_faces {
                    *face = changes[1 - side]
                        .face(*face)?
                        .ok_or(golf_core::part::OperationError::Removed)?;
                }
                revised.set_edge(
                    side,
                    changes[side]
                        .edge(key)?
                        .ok_or(golf_core::part::OperationError::Removed)?,
                    matched,
                );
            }
        }
        for (side, entries) in self.vertices.into_iter().enumerate() {
            for (key, mut matched) in entries {
                let other = changes[1 - side];
                match &mut matched {
                    VertexMatch::Vertex(key) => {
                        *key = other
                            .vertex(*key)?
                            .ok_or(golf_core::part::OperationError::Removed)?
                    }
                    VertexMatch::OnEdge { edge, .. } => {
                        *edge = other
                            .edge(*edge)?
                            .ok_or(golf_core::part::OperationError::Removed)?
                    }
                    VertexMatch::OnFace { face, .. } => {
                        *face = other
                            .face(*face)?
                            .ok_or(golf_core::part::OperationError::Removed)?
                    }
                    VertexMatch::New => {}
                }
                revised.set_vertex(
                    side,
                    changes[side]
                        .vertex(key)?
                        .ok_or(golf_core::part::OperationError::Removed)?,
                    matched,
                );
            }
        }
        Ok(revised)
    }

    /// A mapping with no entries.
    pub fn new() -> Self {
        Self::default()
    }

    /// The faces of the other operand on the same surface as `face` of `operand`, where it has been
    /// looked at.
    pub fn face(&self, operand: usize, face: FaceKey) -> Option<&[SharedFace]> {
        self.faces[operand].get(&face).map(Vec::as_slice)
    }

    /// What `edge` of `operand` runs along or lies on in the other operand, where it has been
    /// looked at.
    pub fn edge(&self, operand: usize, edge: EdgeKey) -> Option<&EdgeMatch> {
        self.edges[operand].get(&edge)
    }

    /// Where `vertex` of `operand` lies in the other operand, where it has been looked at.
    pub fn vertex(&self, operand: usize, vertex: VertexKey) -> Option<VertexMatch> {
        self.vertices[operand].get(&vertex).copied()
    }

    /// A vertex pair that the two directions of the mapping agree on.
    pub(crate) fn reciprocal_vertex(&self, side: usize, key: VertexKey) -> Option<VertexKey> {
        let VertexMatch::Vertex(other) = self.vertex(side, key)? else {
            return None;
        };
        (self.vertex(1 - side, other) == Some(VertexMatch::Vertex(key))).then_some(other)
    }

    /// Records every face of the other operand on the same surface as `face` of `operand`; none
    /// where `shared` is empty.
    pub fn set_face(&mut self, operand: usize, face: FaceKey, shared: Vec<SharedFace>) {
        self.faces[operand].insert(face, shared);
    }

    /// Records everything `edge` of `operand` runs along or lies on in the other operand.
    pub fn set_edge(&mut self, operand: usize, edge: EdgeKey, found: EdgeMatch) {
        self.edges[operand].insert(edge, found);
    }

    /// Records where `vertex` of `operand` lies in the other operand.
    pub fn set_vertex(&mut self, operand: usize, vertex: VertexKey, found: VertexMatch) {
        self.vertices[operand].insert(vertex, found);
    }

    /// Fills in what the mapping has no entry for, between `target` and `tool`, as a Boolean of
    /// them does.
    ///
    /// # Errors
    ///
    /// [`OpError::Operation`](crate::OpError::Operation) when a record of either part cannot be
    /// read. Other errors when the parts' geometry cannot be evaluated or compared.
    pub fn fill(&mut self, target: &Part, tool: &Part) -> Result<(), crate::OpError> {
        self.fill_within(target, tool, golf_core::part::BASE_TOLERANCE)
    }

    /// [`Mapping::fill`], taking faces, edges and points within `tolerance` of each other as on one
    /// surface, curve or point where their own tolerances are smaller.
    ///
    /// # Errors
    ///
    /// [`OpError::Operation`](crate::OpError::Operation) when a record of either part cannot be
    /// read. Other errors when the parts' geometry cannot be evaluated or compared.
    pub fn fill_within(
        &mut self,
        target: &Part,
        tool: &Part,
        tolerance: f64,
    ) -> Result<(), crate::OpError> {
        let frame = golf_spaces::Rigid::IDENTITY;
        let placed = [
            PlacedPart::in_frame(target, frame)?,
            PlacedPart::in_frame(tool, frame)?,
        ];
        self.fill_views([placed[0].view(), placed[1].view()], tolerance)
    }

    /// [`Mapping::fill_within`] between two views whose records are in one frame.
    pub(crate) fn fill_views(
        &mut self,
        operands: [PartView<'_>; 2],
        tolerance: f64,
    ) -> Result<(), crate::OpError> {
        let tolerances = Tolerances::new(tolerance.max(golf_core::part::BASE_TOLERANCE));
        let builder = Builder::new(operands, tolerances, Mapping::new())?;
        let pairs = face_pairs(operands, tolerances, builder.owns())
            .into_iter()
            .map(|(fa, fb)| (fa.1, fb.1))
            .collect::<Vec<_>>();
        builder.classify(self, &pairs)
    }

    /// Whether `edge` of `operand` lies on the surface of `face` of the other operand, or along one
    /// of that face's edges.
    pub(crate) fn edge_on(
        &self,
        operands: [PartView<'_>; 2],
        operand: usize,
        edge: EdgeKey,
        face: FaceKey,
    ) -> bool {
        let Some(found) = self.edge(operand, edge) else {
            return false;
        };
        found.on_faces.contains(&face)
            || operands[1 - operand]
                .face(face)
                .ok()
                .and_then(|query| query.edges().ok())
                .is_some_and(|edges| {
                    found
                        .along
                        .iter()
                        .any(|a| matches!(a, EdgeAlong::Whole { .. }) && edges.contains(&a.edge()))
                })
    }
}

/// Which records of two operands, in one frame, lie on one surface, curve or point, read the way a
/// Boolean of them reads it, for a comparison that changes neither.
pub(crate) struct Coincidence<'b> {
    builder: Builder<'b>,
    tolerances: Tolerances,
}

impl<'b> Coincidence<'b> {
    /// `tolerance` is the comparison's distance, raised to the kernel's base tolerance.
    pub(crate) fn new(operands: [PartView<'b>; 2], tolerance: f64) -> Result<Self, crate::OpError> {
        let tolerances = Tolerances::new(tolerance.max(golf_core::part::BASE_TOLERANCE));
        Ok(Self {
            builder: Builder::new(operands, tolerances, Mapping::new())?,
            tolerances,
        })
    }

    /// The pairs of faces, the first operand's and the second's, whose boxes grown by their reach
    /// overlap, in face order.
    pub(crate) fn face_pairs(&self) -> Vec<(FaceKey, FaceKey)> {
        face_pairs(
            self.builder.operands(),
            self.tolerances,
            self.builder.owns(),
        )
        .into_iter()
        .map(|(fa, fb)| (fa.1, fb.1))
        .collect()
    }

    /// Whether faces `fa` of the first operand and `fb` of the second lie on one surface and, if
    /// so, whether their outward normals point the same way. `inside` holds a point inside each
    /// face where it has one; a sampled test reads one face's points against the other's surface,
    /// so it is asked from each face that has a point. `None` where neither order shows one
    /// surface, or where either face cannot be read.
    /// Revision comparison deliberately omits the Boolean's extra refit
    /// allowance for two independently fitted NURBS patches.
    pub(crate) fn same_surface(
        &self,
        fa: FaceKey,
        fb: FaceKey,
        inside: [Option<Point3>; 2],
    ) -> Result<Option<bool>, crate::OpError> {
        let operands = self.builder.operands();
        let (Ok(a), Ok(b)) = (operands[0].face(fa), operands[1].face(fb)) else {
            return Ok(None);
        };
        let (Some(ga), Some(gb)) = (a.ray_geometry_local(), b.ray_geometry_local()) else {
            return Ok(None);
        };
        let tolerance = self.builder.pair_tolerance(FaceId(0, fa), FaceId(1, fb));
        let reach = self.builder.reach_of(tolerance);
        let mut found = None;
        if ga.surface.same_geometry(&gb.surface) {
            found = inside[0].or(inside[1]);
        } else {
            for (p, own, other) in [(inside[0], &ga, &gb), (inside[1], &gb, &ga)] {
                let Some(p) = p else { continue };
                if super::sections::on_surface(other.surface, &p, reach)
                    && golf_core::intersect::on_one_surface(
                        own.clone(),
                        other.clone(),
                        tolerance.bounded(),
                    )?
                {
                    found = Some(p);
                    break;
                }
            }
        }
        let Some(p) = found else {
            return Ok(None);
        };
        let (Ok(na), Ok(nb)) = (a.surface_normal_at_local(p), b.surface_normal_at_local(p)) else {
            return Ok(None);
        };
        Ok(Some(na.dot(nb) > 0.))
    }

    /// Vertex and whole-edge witnesses for measuring a chosen pose. Edge overlap
    /// uses endpoints in both directions, but needs no edge-on-face classification.
    pub(crate) fn source_witnesses(&self) -> Result<Mapping, crate::OpError> {
        let mut mapping = Mapping::new();
        for side in [0, 1] {
            self.builder.classify_vertices(&mut mapping, side);
        }
        self.builder.classify_edges(&mut mapping, 0, &[])?;
        Ok(mapping)
    }

    /// How edge `a` of the first operand runs along edge `b` of the second, where it does.
    pub(crate) fn along(&self, a: EdgeKey, b: EdgeKey) -> Vec<EdgeAlong> {
        let operands = self.builder.operands();
        let (Ok(ra), Ok(rb)) = (operands[0].edge_record(a), operands[1].edge_record(b)) else {
            return Vec::new();
        };
        let (ca, cb) = (ra.curve_local(), rb.curve_local());
        let range = |r: &golf_core::part::Edge| (r.range().0.0, r.range().1.0);
        let (ranged_a, ranged_b) = (Ranged::new(&ca, range(ra)), Ranged::new(&cb, range(rb)));
        self.builder.along(
            (OperandEdge(0, a), &ranged_a),
            (OperandEdge(1, b), &ranged_b),
        )
    }

    /// The edge's box, grown by its reach; `None` where it has none.
    pub(crate) fn edge_box(&self, operand: usize, edge: EdgeKey) -> Option<Aabb<Vector3>> {
        self.builder.edge_box(OperandEdge(operand, edge))
    }

    /// The face's own tolerance, no more than its maximum.
    pub(crate) fn face_tolerance(&self, operand: usize, face: FaceKey) -> f64 {
        self.builder.owns().face(operand, face).bounded()
    }

    /// The edge's own tolerance, no more than its maximum.
    pub(crate) fn edge_tolerance(&self, operand: usize, edge: EdgeKey) -> f64 {
        self.builder.owns().edge(operand, edge).bounded()
    }

    /// The vertex's own tolerance, no more than its maximum.
    pub(crate) fn vertex_tolerance(&self, operand: usize, vertex: VertexKey) -> f64 {
        self.builder.owns().vertex(operand, vertex).bounded()
    }
}

/// Points along an edge looked at in the estimated fallback for whether an unproven curve lies on
/// a surface.
const ALONG_SAMPLES: usize = 8;
/// Maximum adaptive leaf halvings when verifying a non-analytic curve lies on a face.
const MAX_ON_FACE_HALVINGS: usize = 4;

impl Builder<'_> {
    /// Fills in what `mapping` has no entry for. `face_pairs` are the pairs of faces, the target's
    /// and the tool's, whose boxes overlap.
    pub(super) fn classify(
        &self,
        mapping: &mut Mapping,
        face_pairs: &[(FaceKey, FaceKey)],
    ) -> Result<(), crate::OpError> {
        // Edges run along each other only where two of their ends are on the other edge, which
        // the vertices say.
        for operand in 0..2 {
            self.classify_vertices(mapping, operand);
        }
        self.classify_faces(mapping, face_pairs)?;
        for operand in 0..2 {
            self.classify_edges(mapping, operand, face_pairs)?;
        }
        Ok(())
    }

    fn classify_faces(
        &self,
        mapping: &mut Mapping,
        face_pairs: &[(FaceKey, FaceKey)],
    ) -> Result<(), crate::OpError> {
        let operands = self.operands();
        let mut found: [HashMap<FaceKey, Vec<SharedFace>>; 2] = Default::default();
        let mut inside = HashMap::<FaceKey, Option<Point3>>::new();
        for &(fa, fb) in face_pairs {
            let shared = match (mapping.face(0, fa), mapping.face(1, fb)) {
                (Some(known), _) => known
                    .iter()
                    .find(|s| s.face == fb)
                    .map(|s| s.same_direction),
                (_, Some(known)) => known
                    .iter()
                    .find(|s| s.face == fa)
                    .map(|s| s.same_direction),
                (None, None) => {
                    let p = *inside.entry(fa).or_insert_with(|| {
                        let g = geometry(operands[0], fa)?;
                        g.domain
                            .interior_point()
                            .map(|uv| g.surface.isometry * g.surface.geometry.point(uv))
                    });
                    match p {
                        Some(p) => self.shared(FaceId(0, fa), FaceId(1, fb), p)?,
                        None => None,
                    }
                }
            };
            if let Some(same_direction) = shared {
                found[0].entry(fa).or_default().push(SharedFace {
                    face: fb,
                    same_direction,
                });
                found[1].entry(fb).or_default().push(SharedFace {
                    face: fa,
                    same_direction,
                });
            }
        }
        for (operand, part) in operands.iter().enumerate() {
            for (f, _) in part.faces() {
                if mapping.face(operand, f).is_none() {
                    let shared = found[operand].remove(&f).unwrap_or_default();
                    mapping.set_face(operand, f, shared);
                }
            }
        }
        Ok(())
    }

    /// Whether the faces share a surface, and if so whether they face the same way at `p`, inside
    /// the first face.
    fn shared(&self, fa: FaceId, fb: FaceId, p: Point3) -> Result<Option<bool>, crate::OpError> {
        let operands = self.operands();
        let (Ok(a), Ok(b)) = (operands[0].face(fa.1), operands[1].face(fb.1)) else {
            return Ok(None);
        };
        let (Some(ga), Some(gb)) = (a.ray_geometry_local(), b.ray_geometry_local()) else {
            return Ok(None);
        };
        let tolerance = self.pair_tolerance(fa, fb);
        let one = if ga.surface.same_geometry(&gb.surface) {
            true
        } else if let (Surface::Nurbs(x), Surface::Nurbs(y)) =
            (ga.surface.as_geometry(), gb.surface.as_geometry())
            && let Some(bound) = self.owns().refit_bound(fa.1, fb.1, tolerance)
            && (x.spline().u_knots().knots() != y.spline().u_knots().knots()
                || x.spline().v_knots().knots() != y.spline().v_knots().knots())
            && super::sections::on_surface(gb.surface, &p, bound)
            && same_boundary(
                operands[0].face_record(fa.1)?,
                operands[1].face_record(fb.1)?,
                bound,
            )
        {
            golf_core::intersect::coincident_refits(ga, gb, bound)?
        } else {
            super::sections::on_surface(gb.surface, &p, self.reach_of(tolerance))
                && golf_core::intersect::on_one_surface(ga, gb, tolerance.bounded())?
        };
        if !one {
            return Ok(None);
        }
        let (Ok(na), Ok(nb)) = (a.surface_normal_at_local(p), b.surface_normal_at_local(p)) else {
            return Ok(None);
        };
        Ok(Some(na.dot(nb) > 0.))
    }

    fn classify_edges(
        &self,
        mapping: &mut Mapping,
        operand: usize,
        face_pairs: &[(FaceKey, FaceKey)],
    ) -> Result<(), crate::OpError> {
        let operands = self.operands();
        let (own, other) = (operands[operand], operands[1 - operand]);
        let index = EdgeIndex::new(self, 1 - operand);
        let other_curves = edge_curves(other);
        let other_ranged = ranged(&other_curves);
        // The other operand's faces whose boxes overlap each of this operand's faces.
        let near_faces = face_pairs.iter().fold(
            HashMap::<FaceKey, Vec<FaceKey>>::new(),
            |mut near, &(fa, fb)| {
                let (mine, theirs) = if operand == 0 { (fa, fb) } else { (fb, fa) };
                near.entry(mine).or_default().push(theirs);
                near
            },
        );
        for (e, rec) in own.edges() {
            if mapping.edge(operand, e).is_some() && !(self.discover && operand == 0) {
                continue;
            }
            let id = OperandEdge(operand, e);
            let edge_box = self.edge_box(id);
            let (from, to) = rec.range();
            let mut found = EdgeMatch::default();
            let curve = rec.curve_local();
            let own_ranged = Ranged::new(&curve, (from.0, to.0));
            for other_edge in index.near(edge_box.as_ref()) {
                let other_id = OperandEdge(1 - operand, other_edge);
                if self.discover
                    && operand == 0
                    && let Some(rhs) = other_ranged.get(&other_edge)
                {
                    self.discover_pair(id, other_id, |reach| own_ranged.intersections(rhs, reach));
                }
                if mapping.edge(operand, e).is_some()
                    || self.ends_on(mapping, id, other_id) + self.ends_on(mapping, other_id, id) < 2
                {
                    continue;
                }
                let Some(other_ranged) = other_ranged.get(&other_edge) else {
                    continue;
                };
                found
                    .along
                    .extend(self.along((id, &own_ranged), (other_id, other_ranged)));
            }
            if mapping.edge(operand, e).is_some() {
                continue;
            }
            let mut faces = own
                .edge_faces(e)?
                .iter()
                .flat_map(|f| near_faces.get(f).into_iter().flatten().copied())
                .collect::<Vec<_>>();
            faces.sort();
            faces.dedup();
            let middle = curve.point(Umm((from.0 + to.0) * 0.5));
            for f in faces {
                let Some(g) = geometry(other, f) else {
                    continue;
                };
                let owns = self.owns();
                let reach = self.reach_of(owns.edge(operand, e).looser(owns.face(1 - operand, f)));
                if edge_box.is_some_and(|b| !b.grown(reach).overlaps(&g.bounds())) {
                    continue;
                }
                // The middle first, which rules most faces out with one projection.
                if super::sections::on_surface(g.surface, &middle, reach)
                    && curve_on_surface(&curve, (from.0, to.0), &own_ranged, g.surface, reach)
                {
                    found.on_faces.push(f);
                }
            }
            mapping.set_edge(operand, e, found);
        }
        Ok(())
    }

    /// How many of the ends of edge `a` the mapping puts on edge `b`: at one of its vertices, or on
    /// it between them.
    fn ends_on(&self, mapping: &Mapping, a: OperandEdge, b: OperandEdge) -> usize {
        let operands = self.operands();
        let (Ok(ra), Ok(rb)) = (
            operands[a.0].edge_record(a.1),
            operands[b.0].edge_record(b.1),
        ) else {
            return 0;
        };
        ra.ends()
            .iter()
            .filter(|&&v| match mapping.vertex(a.0, v) {
                Some(VertexMatch::Vertex(w)) => rb.ends().contains(&w),
                Some(VertexMatch::OnEdge { edge, .. }) => edge == b.1,
                _ => false,
            })
            .count()
    }

    /// How edge `a` runs along edge `b`, where it does; each edge with its curve over its range.
    fn along(
        &self,
        (a, ranged_a): (OperandEdge, &Ranged<'_, Vector3, SpaceCurveRef<'_>>),
        (b, ranged_b): (OperandEdge, &Ranged<'_, Vector3, SpaceCurveRef<'_>>),
    ) -> Vec<EdgeAlong> {
        let operands = self.operands();
        let (Ok(ra), Ok(rb)) = (
            operands[a.0].edge_record(a.1),
            operands[b.0].edge_record(b.1),
        ) else {
            return Vec::new();
        };
        let reach_a = self.reach_of(self.owns().edge(a.0, a.1));
        let reach_b = self.reach_of(self.owns().edge(b.0, b.1));
        let (a_from, a_to) = ra.range();
        let (b_from, b_to) = rb.range();
        let a_range = (a_from.0.min(a_to.0), a_from.0.max(a_to.0));
        let b_range = (b_from.0.min(b_to.0), b_from.0.max(b_to.0));
        let curve_a = ra.curve_local();
        let curve_b = rb.curve_local();
        // Classify analytic sinusoids (Straight vs Conic), including OnSurface curves and
        // Ellipses. A Straight curve and a Conic never produce `Meet::Overlap` in
        // `analytic::intersections`, so skip the intersection call for mixed pairs.
        let analytic_kind = |c: &SpaceCurveRef<'_>| {
            c.sinusoid().and_then(|(s, _)| {
                if s.omega() == 0. {
                    Some(0u8)
                } else if s.d().length_squared() == 0. {
                    Some(1u8)
                } else {
                    None
                }
            })
        };
        let (ka, kb) = (analytic_kind(&curve_a), analytic_kind(&curve_b));
        let mid_a = (a_range.0 + a_range.1) * 0.5;
        let a_tol = Tolerances::same_parameter((a_range.1 - a_range.0).max(0.));
        if ka.zip(kb).is_none_or(|(x, y)| x == y) {
            let meets = self
                .overlaps(a, b, curve_a)
                .unwrap_or_else(|| ranged_a.intersections(ranged_b, reach_a.min(reach_b)));
            let found = aggregate_overlaps(
                b.1,
                a_range,
                b_range,
                &curve_a,
                &curve_b,
                (reach_a, reach_b),
                &meets,
            );
            if !found.is_empty() {
                return found;
            }
        }
        let near_b = |p: &Point3| self.on_edge_near(b, ranged_b, p);
        let a_on_b = curve_within_curve(&curve_a, a_range, ranged_a, ranged_b, reach_b);
        if a_on_b && curve_within_curve(&curve_b, b_range, ranged_b, ranged_a, reach_a) {
            let pa = curve_a.point(Umm(mid_a));
            let same_direction = if let Some(ub) = near_b(&pa) {
                curve_a.tangent(Umm(mid_a)).dot(curve_b.tangent(Umm(ub))) >= 0.
            } else {
                let [ea0, ea1] = [a_range.0, a_range.1].map(|t| curve_a.point(Umm(t)));
                let [eb0, eb1] = [b_range.0, b_range.1].map(|t| curve_b.point(Umm(t)));
                (ea0 - eb0).length() + (ea1 - eb1).length()
                    <= (ea0 - eb1).length() + (ea1 - eb0).length()
            };
            return vec![EdgeAlong::Whole {
                edge: b.1,
                same_direction,
            }];
        }
        // When `a` does not lie within `b` as a whole, `fallback_overlaps` can only discover a
        // partial overlap if at least one endpoint of `b` projects strictly inside `a`'s range.
        if !a_on_b
            && [b_range.0, b_range.1].into_iter().all(|t| {
                ranged_a
                    .on(curve_b.point(Umm(t)), reach_a)
                    .is_none_or(|u| u <= a_range.0 + a_tol || u >= a_range.1 - a_tol)
            })
        {
            return Vec::new();
        }
        fallback_overlaps(
            b.1,
            a_range,
            b_range,
            ranged_a,
            ranged_b,
            (reach_a, reach_b),
        )
    }

    fn classify_vertices(&self, mapping: &mut Mapping, operand: usize) {
        let operands = self.operands();
        let (own, other) = (operands[operand], operands[1 - operand]);
        let others = other
            .vertices()
            .map(|(v, rec)| {
                let reach = self.reach_of(self.owns().vertex(1 - operand, v));
                (v, rec.point_local(), reach)
            })
            .collect::<Vec<_>>();
        let tree = Bvh::new(
            &others
                .iter()
                .map(|&(_, p, reach)| Aabb { min: p, max: p }.grown(reach))
                .collect::<Vec<_>>(),
        );
        let index = EdgeIndex::new(self, 1 - operand);
        let other_curves = edge_curves(other);
        let other_ranged = ranged(&other_curves);
        let other_faces = other
            .faces()
            .filter_map(|(f, _)| Some((f, geometry(other, f)?)))
            .collect::<Vec<_>>();
        let face_tree = Bvh::new(
            &other_faces
                .iter()
                .map(|(f, g)| {
                    let reach = self.reach_of(self.owns().face(1 - operand, *f));
                    g.bounds().grown(reach)
                })
                .collect::<Vec<_>>(),
        );
        for (v, rec) in own.vertices() {
            if mapping.vertex(operand, v).is_some() {
                continue;
            }
            let p = rec.point_local();
            let point_box = Aabb { min: p, max: p };
            let reach = self.reach_of(self.owns().vertex(operand, v));
            let mut nearest: Option<(f64, VertexKey)> = None;
            tree.overlapping(&point_box.grown(reach), |i| {
                let (w, q, _) = others[i];
                let d = (q - p).length();
                if d <= self.reach_of(
                    self.owns()
                        .vertex(operand, v)
                        .looser(self.owns().vertex(1 - operand, w)),
                ) && nearest.is_none_or(|(b, _)| d < b)
                {
                    nearest = Some((d, w));
                }
            });
            if let Some((_, w)) = nearest {
                mapping.set_vertex(operand, v, VertexMatch::Vertex(w));
                continue;
            }
            let on_edge = index.near(Some(&point_box)).into_iter().find_map(|e| {
                let t =
                    self.on_edge_near(OperandEdge(1 - operand, e), other_ranged.get(&e)?, &p)?;
                Some(VertexMatch::OnEdge { edge: e, t })
            });
            if let Some(found) = on_edge {
                mapping.set_vertex(operand, v, found);
                continue;
            }
            let mut on_face = None;
            face_tree.overlapping(&point_box, |i| {
                let (f, g) = &other_faces[i];
                if on_face.is_some() {
                    return;
                }
                let reach = self.reach_of(
                    self.owns()
                        .face(1 - operand, *f)
                        .looser(self.owns().vertex(operand, v)),
                );
                if super::sections::on_surface(g.surface, &p, reach)
                    && g.contains(&p, self.base_tolerance())
                    && let Some(uv) = g.uv(&p)
                {
                    on_face = Some(VertexMatch::OnFace { face: *f, uv });
                }
            });
            mapping.set_vertex(operand, v, on_face.unwrap_or(VertexMatch::New));
        }
    }
}

impl Builder<'_> {
    /// [`Builder::on_edge`], for a point near the edge's box and its leaves, proven or estimated,
    /// where `curve` is the edge's curve over its range.
    fn on_edge_near(
        &self,
        edge: OperandEdge,
        curve: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
        p: &Point3,
    ) -> Option<f64> {
        if self
            .edge_box(edge)
            .is_some_and(|b| b.distance_squared(p) > 0.)
            || !self.near_edge(edge, curve, p)
        {
            return None;
        }
        self.on_edge(edge, p)
    }
}

/// Compare complete trims within the measured gaps. One export can split an edge where the
/// other has a single curve, so test each sample against the union of the other trimmed edges.
fn same_boundary(a: &golf_core::part::Face, b: &golf_core::part::Face, tolerance: f64) -> bool {
    if a.loops().is_empty() || a.loops().len() != b.loops().len() {
        return false;
    }
    [(a, b), (b, a)].into_iter().all(|(source, target)| {
        let curves = target
            .loops()
            .iter()
            .flatten()
            .map(|c| {
                let (start, end) = c.edge.range();
                (c.edge_key(), (c.edge.curve_local(), (start.0, end.0)))
            })
            .collect();
        let edges = ranged(&curves);
        let near = |p| edges.values().any(|edge| edge.is_within(p, tolerance));
        source.loops().iter().flatten().all(|c| {
            let curve = c.edge.curve_local();
            let (start, end) = c.edge.range();
            let range = Ranged::new(&curve, (start.0, end.0));
            (0..=ALONG_SAMPLES).all(|k| {
                let t = start.0 + (end.0 - start.0) * k as f64 / ALONG_SAMPLES as f64;
                near(curve.point(Umm(t)))
            }) && range.leaves().iter().all(|leaf| {
                let (lo, hi) = leaf.domain;
                leaf.ends.into_iter().all(near) && near(curve.point(Umm((lo + hi) * 0.5)))
            })
        })
    })
}

/// Each of `part`'s edges' curves, in the part's frame, with its range.
fn edge_curves(part: PartView<'_>) -> HashMap<EdgeKey, (SpaceCurveRef<'_>, (f64, f64))> {
    part.edges()
        .map(|(e, rec)| {
            let (from, to) = rec.range();
            (e, (rec.curve_local(), (from.0, to.0)))
        })
        .collect()
}

/// Each of `curves` over its range, its leaves found the first time a query of it needs them.
fn ranged<'c, 'b>(
    curves: &'c HashMap<EdgeKey, (SpaceCurveRef<'b>, (f64, f64))>,
) -> HashMap<EdgeKey, Ranged<'c, Vector3, SpaceCurveRef<'b>>> {
    curves
        .iter()
        .map(|(&e, (curve, range))| (e, Ranged::new(curve, *range)))
        .collect()
}

/// One operand's edges by their boxes; an edge with no box is near everything.
struct EdgeIndex {
    boxed: Vec<EdgeKey>,
    tree: Bvh<Vector3>,
    unboxed: Vec<EdgeKey>,
}

impl EdgeIndex {
    fn new(builder: &Builder<'_>, operand: usize) -> Self {
        let (boxed, unboxed): (Vec<_>, Vec<_>) = builder.operands()[operand]
            .edges()
            .map(|(e, _)| (e, builder.edge_box(OperandEdge(operand, e))))
            .partition(|(_, b)| b.is_some());
        let tree = Bvh::new(&boxed.iter().filter_map(|(_, b)| *b).collect::<Vec<_>>());
        Self {
            boxed: boxed.into_iter().map(|(e, _)| e).collect(),
            tree,
            unboxed: unboxed.into_iter().map(|(e, _)| e).collect(),
        }
    }

    /// The edges whose boxes overlap `query`, in key order.
    fn near(&self, query: Option<&Aabb<Vector3>>) -> Vec<EdgeKey> {
        let mut found = match query {
            Some(q) => {
                let mut found = self.unboxed.clone();
                self.tree.overlapping(q, |i| found.push(self.boxed[i]));
                found
            }
            None => [self.boxed.as_slice(), &self.unboxed].concat(),
        };
        found.sort();
        found
    }
}

/// Aggregates `Meet::Overlap` records between `a` over `(a_lo, a_hi)` and `b` over `(b_lo, b_hi)`
/// into `EdgeAlong` records without ever merging across a gap or collapsing a seam wrap into a
/// single `EdgeAlong::Part`.
fn aggregate_overlaps(
    other_edge: EdgeKey,
    (a_lo, a_hi): (f64, f64),
    (b_lo, b_hi): (f64, f64),
    curve_a: &SpaceCurveRef<'_>,
    curve_b: &SpaceCurveRef<'_>,
    (reach_a, reach_b): (f64, f64),
    meets: &[Meet<Vector3>],
) -> Vec<EdgeAlong> {
    let a_span = (a_hi - a_lo).max(0.);
    let b_span = (b_hi - b_lo).max(0.);
    let a_tol = Tolerances::same_parameter(a_span);
    let b_tol = Tolerances::same_parameter(b_span);

    #[derive(Clone, Copy)]
    struct Piece {
        a: (f64, f64),
        b: (f64, f64),
        same_direction: bool,
    }

    let mut pieces: Vec<Piece> = Vec::new();
    for m in meets {
        let Meet::Overlap { a, b } = *m else {
            continue;
        };
        let (oa, ob) = if a.0 <= a.1 {
            (a, b)
        } else {
            ((a.1, a.0), (b.1, b.0))
        };
        if oa.1 - oa.0 <= a_tol || (ob.1 - ob.0).abs() <= b_tol {
            continue;
        }
        let same_direction = ob.1 > ob.0;
        pieces.push(Piece {
            a: oa,
            b: ob,
            same_direction,
        });
    }
    if pieces.is_empty() {
        return Vec::new();
    }
    pieces.sort_by(|x, y| x.a.0.total_cmp(&y.a.0));

    let mut merged: Vec<Piece> = Vec::new();
    for p in pieces {
        match merged.last_mut() {
            Some(last)
                if last.same_direction == p.same_direction
                    && (p.a.0 - last.a.1).abs() <= a_tol
                    && (p.b.0 - last.b.1).abs() <= b_tol =>
            {
                last.a.1 = p.a.1;
                last.b.1 = p.b.1;
            }
            _ => merged.push(p),
        }
    }

    let end_close =
        |curve: &SpaceCurveRef<'_>, u: f64, end: f64, span: f64, tol: f64, reach: f64| {
            if (u - end).abs() <= tol {
                return true;
            }
            if curve.period().is_some() && (end - u).abs() >= 0.5 * span {
                return false;
            }
            let p_end = curve.point(Umm(end));
            curve.point(Umm(u)).distance(p_end) <= reach
                && curve.point(Umm(0.5 * (u + end))).distance(p_end) <= reach
        };
    let a_span = a_hi - a_lo;
    let b_span = b_hi - b_lo;
    let at_either_end = |ua: f64, ub: f64| {
        end_close(curve_a, ua, a_lo, a_span, a_tol, reach_b)
            || end_close(curve_a, ua, a_hi, a_span, a_tol, reach_b)
            || end_close(curve_b, ub, b_lo, b_span, b_tol, reach_a)
            || end_close(curve_b, ub, b_hi, b_span, b_tol, reach_a)
    };
    // Two edges on the same curve can only begin or end their overlap at an endpoint of one of
    // them; a stretch ending strictly inside both edges is a tangent grazing where distinct curves
    // diverge.
    merged.retain(|p| at_either_end(p.a.0, p.b.0) && at_either_end(p.a.1, p.b.1));
    if merged.is_empty() {
        return Vec::new();
    }

    let dir = merged[0].same_direction;
    let same_dir = merged.iter().all(|p| p.same_direction == dir);
    let covers_a = end_close(curve_a, merged[0].a.0, a_lo, a_span, a_tol, reach_b)
        && merged
            .last()
            .is_some_and(|l| end_close(curve_a, l.a.1, a_hi, a_span, a_tol, reach_b))
        && merged.windows(2).all(|w| w[1].a.0 <= w[0].a.1 + a_tol);
    let mut b_intervals: Vec<(f64, f64)> = merged
        .iter()
        .map(|p| (p.b.0.min(p.b.1), p.b.0.max(p.b.1)))
        .collect();
    b_intervals.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut b_end = b_intervals[0].1;
    let mut covers_b = end_close(curve_b, b_intervals[0].0, b_lo, b_span, b_tol, reach_a);
    for &(lo, hi) in &b_intervals[1..] {
        if lo > b_end + b_tol {
            covers_b = false;
            break;
        }
        b_end = b_end.max(hi);
    }
    covers_b = covers_b && end_close(curve_b, b_end, b_hi, b_span, b_tol, reach_a);

    if same_dir && covers_a && covers_b {
        return vec![EdgeAlong::Whole {
            edge: other_edge,
            same_direction: dir,
        }];
    }

    merged
        .into_iter()
        .map(|p| EdgeAlong::Part {
            edge: other_edge,
            own: (p.a.0.clamp(a_lo, a_hi), p.a.1.clamp(a_lo, a_hi)),
            other: (
                p.b.0.min(p.b.1).clamp(b_lo, b_hi),
                p.b.0.max(p.b.1).clamp(b_lo, b_hi),
            ),
        })
        .collect()
}

/// Approximate overlap fallback when `Ranged::intersections` returns no `Meet::Overlap` (for
/// example, analytic edges shifted within `reach` but past arithmetic coincidence).
fn fallback_overlaps(
    other_edge: EdgeKey,
    a_range: (f64, f64),
    b_range: (f64, f64),
    ranged_a: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
    ranged_b: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
    (reach_a, reach_b): (f64, f64),
) -> Vec<EdgeAlong> {
    let curve_a = ranged_a.track();
    let curve_b = ranged_b.track();
    let near_a = |p: &Point3| {
        let f = ranged_a.nearest(*p);
        (f.distance <= reach_a).then_some(f.u)
    };
    let near_b = |p: &Point3| {
        let f = ranged_b.nearest(*p);
        (f.distance <= reach_b).then_some(f.u)
    };
    let ea = [a_range.0, a_range.1].map(|t| curve_a.point(Umm(t)));
    let eb = [b_range.0, b_range.1].map(|t| curve_b.point(Umm(t)));
    let mut cuts = vec![a_range.0, a_range.1];
    cuts.extend(eb.iter().chain(&ea).filter_map(&near_a));
    let a_tol = Tolerances::same_parameter(a_range.1 - a_range.0);
    let b_tol = Tolerances::same_parameter(b_range.1 - b_range.0);
    let b_per = curve_b.period().filter(|&p| p.is_finite() && p > 0.);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() <= a_tol);
    let mut synth = Vec::new();
    for w in cuts.windows(2) {
        let (u0, u1) = (w[0], w[1]);
        if u1 - u0 <= a_tol {
            continue;
        }
        let sub_a = Ranged::new(curve_a, (u0, u1));
        if !curve_within_curve(curve_a, (u0, u1), &sub_a, ranged_b, reach_b) {
            continue;
        }
        let (Some(b0), Some(b1)) = (
            near_b(&curve_a.point(Umm(u0))),
            near_b(&curve_a.point(Umm(u1))),
        ) else {
            continue;
        };
        if let Some(per) = b_per
            && let Some(bm) = near_b(&curve_a.point(Umm((u0 + u1) * 0.5)))
        {
            let unwrap_near = |u: f64, r: f64| u + ((r - u) / per).round() * per;
            let mut bu0 = unwrap_near(b0, bm);
            let mut bu1 = unwrap_near(b1, bm);
            let mid_b = 0.5 * (bu0 + bu1);
            let shift = ((mid_b - b_range.0) / per).floor() * per;
            bu0 -= shift;
            bu1 -= shift;
            if bu0.min(bu1) >= b_range.0 - b_tol && bu0.max(bu1) <= b_range.1 + b_tol {
                synth.push(Meet::Overlap {
                    a: (u0, u1),
                    b: (
                        bu0.clamp(b_range.0, b_range.1),
                        bu1.clamp(b_range.0, b_range.1),
                    ),
                });
            } else {
                let seam = if bu0.min(bu1) < b_range.0 - b_tol {
                    b_range.0
                } else {
                    b_range.1
                };
                let u_seam = near_a(&eb[0])
                    .filter(|&u| u > u0 + a_tol && u < u1 - a_tol)
                    .unwrap_or_else(|| {
                        let frac = ((seam - bu0) / (bu1 - bu0)).clamp(0., 1.);
                        u0 + frac * (u1 - u0)
                    });
                let place_in = |s0: f64, s1: f64| {
                    let s = ((0.5 * (s0 + s1) - b_range.0) / per).floor() * per;
                    (
                        (s0 - s).clamp(b_range.0, b_range.1),
                        (s1 - s).clamp(b_range.0, b_range.1),
                    )
                };
                synth.push(Meet::Overlap {
                    a: (u0, u_seam),
                    b: place_in(bu0, seam),
                });
                synth.push(Meet::Overlap {
                    a: (u_seam, u1),
                    b: place_in(seam, bu1),
                });
            }
        } else {
            synth.push(Meet::Overlap {
                a: (u0, u1),
                b: (b0, b1),
            });
        }
    }
    aggregate_overlaps(
        other_edge,
        a_range,
        b_range,
        curve_a,
        curve_b,
        (reach_a, reach_b),
        &synth,
    )
}

/// Maximum adaptive leaf halvings when checking whether a curved edge stays within `reach` of
/// another curve in the offset-analytic fallback.
const MAX_ALONG_HALVINGS: usize = 6;

/// Whether `curve` over `(lo, hi)` stays within `reach` of `target`.
fn curve_within_curve(
    curve: &SpaceCurveRef<'_>,
    (lo, hi): (f64, f64),
    ranged: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
    target: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
    reach: f64,
) -> bool {
    if !target.is_within(curve.point(Umm((lo + hi) * 0.5)), reach) {
        return false;
    }
    if let (Some((ca, ia)), Some((cb, ib))) = (curve.as_free(), target.track().as_free()) {
        match (ca.as_ref(), cb.as_ref()) {
            (Curve::Line(_), Curve::Line(_)) => {
                return target.is_within(curve.point(Umm(lo)), reach)
                    && target.is_within(curve.point(Umm(hi)), reach);
            }
            (Curve::Circle(circ_a), Curve::Circle(circ_b))
                if target.track().period().is_some_and(|per| {
                    let (t0, t1) = (
                        target.leaves().first().map_or(0., |l| l.domain.0),
                        target.leaves().last().map_or(0., |l| l.domain.1),
                    );
                    rounding::is_whole_period(t0, t1, per)
                }) =>
            {
                let c_diff = (ia * Point3::ZERO - ib * Point3::ZERO).length();
                let r_diff = (circ_a.radius() - circ_b.radius()).abs();
                let na = ia.rotation() * Vector3::Z;
                let nb = ib.rotation() * Vector3::Z;
                let cos_a = na.dot(nb).abs().min(1.);
                let tilt = circ_a.radius() * (2. * (1. - cos_a)).max(0.).sqrt();
                if c_diff + r_diff + tilt <= reach {
                    return true;
                }
            }
            _ => {}
        }
    }
    if let Some(leaves) = ranged.proven_leaves() {
        if !target.is_within(curve.point(Umm(lo)), reach)
            || !target.is_within(curve.point(Umm(hi)), reach)
        {
            return false;
        }
        let mut stack: Vec<(ChordLeaf<Vector3>, usize)> =
            leaves.iter().rev().map(|&l| (l, 0)).collect();
        let mut had_unresolved = false;
        while let Some((leaf, depth)) = stack.pop() {
            let [e0, e1] = leaf.ends;
            if !target.is_within(e0, reach) || !target.is_within(e1, reach) {
                return false;
            }
            let (a, b) = leaf.domain;
            let half_chord = 0.5 * e0.distance(e1);
            let radius = half_chord + leaf.bounds.sag;
            if radius <= reach {
                let chord_mid = (e0 + e1) * 0.5;
                if target.is_within(chord_mid, reach - radius) {
                    continue;
                }
            }
            let rem = MAX_ALONG_HALVINGS - depth;
            if depth < MAX_ALONG_HALVINGS
                && half_chord <= reach * (1_u32 << rem) as f64
                && let Some(children) = golf_core::geometry::meet::proven_children(curve, (a, b))
            {
                for child in children.into_iter().rev() {
                    stack.push((child, depth + 1));
                }
                continue;
            }
            // Unresolved leaf: verify `ALONG_SAMPLES` subdivisions before accepting.
            if !(1..ALONG_SAMPLES).all(|k| {
                let t = a + (b - a) * k as f64 / ALONG_SAMPLES as f64;
                target.is_within(curve.point(Umm(t)), reach)
            }) {
                return false;
            }
            had_unresolved = true;
        }
        return !had_unresolved
            || (0..=ALONG_SAMPLES).all(|k| {
                let t = lo + (hi - lo) * k as f64 / ALONG_SAMPLES as f64;
                target.is_within(curve.point(Umm(t)), reach)
            });
    }
    let leaves = ranged.leaves();
    let leaves_ok = leaves.iter().all(|leaf| {
        let mid = curve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5));
        target.is_within(leaf.ends[0], reach)
            && target.is_within(leaf.ends[1], reach)
            && target.is_within(mid, reach)
    });
    leaves_ok
        && (0..=ALONG_SAMPLES).all(|k| {
            let t = lo + (hi - lo) * k as f64 / ALONG_SAMPLES as f64;
            target.is_within(curve.point(Umm(t)), reach)
        })
}

/// Analytic checks proving `curve` over `(lo, hi)` lies within or outside `reach` of `surface`.
fn analytic_curve_on_surface(
    curve: &SpaceCurveRef<'_>,
    (lo, hi): (f64, f64),
    ranged: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
    surface: PlacedOwnerRef<'_, Surface>,
    reach: f64,
) -> Option<bool> {
    if let SpaceCurveRef::OnSurface {
        surface: own_surface,
        free: None,
        ..
    } = curve
        && own_surface.same_geometry(&surface)
    {
        return Some(true);
    }
    if matches!(*surface.as_geometry(), Surface::Plane(_)) {
        if let Some((s, iso)) = curve.sinusoid() {
            let local_o = surface.isometry.inverse_transform_point(iso * Point3::ZERO);
            let rot = surface.isometry.rotation().inverse() * iso.rotation();
            let dz = (rot * s.d()).z;
            let az = (rot * s.a()).z;
            let bz = (rot * s.b()).z;
            let amp = real::hypot(az, bz);
            let origin = curve.origin();
            let u0 = lo - origin;
            let u1 = hi - origin;
            let linear_max = (local_o.z + dz * u0).abs().max((local_o.z + dz * u1).abs());
            if linear_max + amp <= reach {
                return Some(true);
            }
            if amp == 0. {
                return Some(false);
            }
        }
        if let Some((free_curve, free_iso)) = curve.as_free()
            && let Curve::Nurbs(n) = free_curve.as_ref()
        {
            let (dom_lo, dom_hi) = n.spline().domain();
            if n.period().is_some() || (lo >= dom_lo && hi <= dom_hi) {
                let all_cp_in_plane = n.spline().control_points().all(|cp| {
                    surface
                        .isometry
                        .inverse_transform_point(free_iso * cp)
                        .z
                        .abs()
                        <= reach
                });
                if all_cp_in_plane {
                    return Some(true);
                }
            }
        }
        if let Some(leaves) = ranged.proven_leaves() {
            let mut stack: Vec<(ChordLeaf<Vector3>, usize)> =
                leaves.iter().rev().map(|&l| (l, 0)).collect();
            while let Some((leaf, depth)) = stack.pop() {
                let d0 = surface
                    .isometry
                    .inverse_transform_point(leaf.ends[0])
                    .z
                    .abs();
                let d1 = surface
                    .isometry
                    .inverse_transform_point(leaf.ends[1])
                    .z
                    .abs();
                if d0 > reach || d1 > reach {
                    return Some(false);
                }
                if d0.max(d1) + leaf.bounds.sag <= reach {
                    continue;
                }
                if depth >= MAX_ON_FACE_HALVINGS {
                    return None;
                }
                let children = golf_core::geometry::meet::proven_children(curve, leaf.domain)?;
                for child in children.into_iter().rev() {
                    stack.push((child, depth + 1));
                }
            }
            return Some(true);
        }
        return None;
    }

    enum AnalyticCurve {
        Line,
        Circle {
            centre: Point3,
            normal: Vector3,
            radius: f64,
            eccentricity: f64,
        },
    }
    let analytic = if let Some((free_curve, free_iso)) = curve.as_free() {
        match free_curve.as_ref() {
            Curve::Line(_) => Some(AnalyticCurve::Line),
            Curve::Circle(circ) => Some(AnalyticCurve::Circle {
                centre: free_iso * Point3::ZERO,
                normal: free_iso.rotation() * Vector3::Z,
                radius: circ.radius(),
                eccentricity: 0.,
            }),
            _ => None,
        }
    } else if let Some((s, iso)) = curve.sinusoid() {
        if s.omega() == 0. {
            Some(AnalyticCurve::Line)
        } else if s.d().length_squared() == 0. {
            let a = iso.rotation() * s.a();
            let b = iso.rotation() * s.b();
            let (aa, bb, ab) = (a.length_squared(), b.length_squared(), a.dot(b));
            let err = rounding::of(aa.max(bb));
            if (aa - bb).abs() <= err && ab.abs() <= err {
                let mid = 0.5 * (aa + bb);
                let half = real::hypot(0.5 * (aa - bb), ab);
                let r_max = (mid + half).max(0.).sqrt();
                let r_min = (mid - half).max(0.).sqrt();
                a.cross(b)
                    .try_normalize()
                    .map(|normal| AnalyticCurve::Circle {
                        centre: iso * Point3::ZERO,
                        normal,
                        radius: 0.5 * (r_max + r_min),
                        eccentricity: 0.5 * (r_max - r_min),
                    })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    }?;

    match (analytic, surface.as_geometry()) {
        (AnalyticCurve::Line, Surface::Cylinder(cyl)) => {
            let p0 = surface
                .isometry
                .inverse_transform_point(curve.point(Umm(lo)));
            let p1 = surface
                .isometry
                .inverse_transform_point(curve.point(Umm(hi)));
            let r_cyl = cyl.radius();
            let r0 = real::hypot(p0.x, p0.y);
            let r1 = real::hypot(p1.x, p1.y);
            let dx = p1.x - p0.x;
            let dy = p1.y - p0.y;
            let d_xy_sq = dx * dx + dy * dy;
            let r_min = if d_xy_sq > 0. {
                let s = (-(p0.x * dx + p0.y * dy) / d_xy_sq).clamp(0., 1.);
                real::hypot(p0.x + s * dx, p0.y + s * dy)
            } else {
                r0
            };
            let max_err = (r0.max(r1) - r_cyl).abs().max((r_min - r_cyl).abs());
            Some(max_err <= reach)
        }
        (AnalyticCurve::Line, Surface::Cone(cone)) => {
            let p0 = surface
                .isometry
                .inverse_transform_point(curve.point(Umm(lo)));
            let p1 = surface
                .isometry
                .inverse_transform_point(curve.point(Umm(hi)));
            let (sin_a, cos_a) = real::sin_cos(cone.half_angle());
            let tan_a = sin_a / cos_a;
            let r_cone = |z: f64| cone.radius() + z * tan_a;
            let rc0 = r_cone(p0.z);
            let rc1 = r_cone(p1.z);
            if rc0 >= 0. && rc1 >= 0. {
                let r0 = real::hypot(p0.x, p0.y);
                let r1 = real::hypot(p1.x, p1.y);
                let dot_xy = p0.x * p1.x + p0.y * p1.y;
                if dot_xy >= 0. {
                    let radial_sag = if r0 > 0. && r1 > 0. {
                        let prod = r0 * r1;
                        let cos_d = (dot_xy / prod).clamp(0., 1.);
                        let sin_d = ((p0.x * p1.y - p0.y * p1.x).abs() / prod).min(1.);
                        let one_minus_cos = (sin_d * sin_d) / (1. + cos_d);
                        let cos_half = (0.5 * (1. + cos_d)).sqrt();
                        r0.max(r1) * (one_minus_cos / (2. * (1. + cos_half)))
                    } else {
                        0.
                    };
                    let err = ((r0 - rc0).abs().max((r1 - rc1).abs()) + radial_sag) * cos_a;
                    if err <= reach {
                        return Some(true);
                    }
                }
            }
            None
        }
        (
            AnalyticCurve::Circle {
                centre: w_centre,
                normal: w_normal,
                radius: r,
                eccentricity,
            },
            Surface::Cylinder(cyl),
        ) => {
            let centre = surface.isometry.inverse_transform_point(w_centre);
            let normal = surface.isometry.rotation().inverse() * w_normal;
            let r_cyl = cyl.radius();
            let c_xy = real::hypot(centre.x, centre.y);
            let bound =
                c_xy + eccentricity + (r - r_cyl).abs().max((r * normal.z.abs() - r_cyl).abs());
            (bound <= reach).then_some(true)
        }
        (
            AnalyticCurve::Circle {
                centre: w_centre,
                normal: w_normal,
                radius: r,
                eccentricity,
            },
            Surface::Cone(cone),
        ) => {
            let centre = surface.isometry.inverse_transform_point(w_centre);
            let normal = surface.isometry.rotation().inverse() * w_normal;
            let (sin_a, cos_a) = real::sin_cos(cone.half_angle());
            let tan_a = sin_a / cos_a;
            let sin_tilt = real::hypot(normal.x, normal.y);
            let r_hi = r + eccentricity;
            let z_lo = centre.z - r_hi * sin_tilt;
            let z_hi = centre.z + r_hi * sin_tilt;
            let rc_mid = cone.radius() + centre.z * tan_a;
            if cone.radius() + z_lo * tan_a >= 0. && cone.radius() + z_hi * tan_a >= 0. {
                let c_xy = real::hypot(centre.x, centre.y);
                let radial_err = c_xy
                    + eccentricity
                    + (r - rc_mid).abs().max((r * normal.z.abs() - rc_mid).abs())
                    + r_hi * sin_tilt * tan_a.abs();
                if radial_err * cos_a <= reach {
                    return Some(true);
                }
            }
            None
        }
        (
            AnalyticCurve::Circle {
                centre: w_centre,
                normal: w_normal,
                radius: r,
                eccentricity,
            },
            Surface::Sphere(sph),
        ) => {
            let centre = surface.isometry.inverse_transform_point(w_centre);
            let normal = surface.isometry.rotation().inverse() * w_normal;
            let r_s = sph.radius();
            let h = centre.dot(normal);
            let c_perp = (centre - normal * h).length();
            let d_min = real::hypot((c_perp - r).abs(), h);
            let d_max = real::hypot(c_perp + r, h);
            let bound = eccentricity + (d_min - r_s).abs().max((d_max - r_s).abs());
            (bound <= reach).then_some(true)
        }
        (
            AnalyticCurve::Circle {
                centre: w_centre,
                normal: w_normal,
                radius: r,
                eccentricity,
            },
            Surface::Torus(tor),
        ) => {
            let centre = surface.isometry.inverse_transform_point(w_centre);
            let normal = surface.isometry.rotation().inverse() * w_normal;
            let r_maj = tor.major_radius();
            let r_min = tor.minor_radius();
            let c_xy = real::hypot(centre.x, centre.y);
            let sin_tilt = real::hypot(normal.x, normal.y);
            let lat_bound = (real::hypot(r - r_maj, centre.z) - r_min).abs()
                + c_xy
                + eccentricity
                + r * (1. - normal.z.abs())
                + r * sin_tilt;
            if lat_bound <= reach {
                return Some(true);
            }
            if c_xy > 0. {
                let spine_err = real::hypot(c_xy - r_maj, centre.z);
                let e_phi = Vector3::new(-centre.y / c_xy, centre.x / c_xy, 0.);
                let cos_mer = normal.dot(e_phi).abs().min(1.);
                let mer_tilt = r * (2. * (1. - cos_mer)).max(0.).sqrt();
                let mer_bound = spine_err + eccentricity + (r - r_min).abs() + mer_tilt;
                if mer_bound <= reach {
                    return Some(true);
                }
            }
            None
        }
        _ => None,
    }
}

/// Whether `curve` over `(lo, hi)` lies within `reach` of `surface`.
fn curve_on_surface(
    curve: &SpaceCurveRef<'_>,
    range: (f64, f64),
    ranged: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
    surface: PlacedOwnerRef<'_, Surface>,
    reach: f64,
) -> bool {
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    if let Some(decided) = analytic_curve_on_surface(curve, (lo, hi), ranged, surface, reach) {
        return decided;
    }
    if let Some(leaves) = ranged.proven_leaves() {
        if !super::sections::on_surface(surface, &curve.point(Umm(lo)), reach)
            || !super::sections::on_surface(surface, &curve.point(Umm(hi)), reach)
        {
            return false;
        }
        for (i, leaf) in leaves.iter().enumerate() {
            let param_mid = curve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5));
            if (i > 0 && !super::sections::on_surface(surface, &leaf.ends[0], reach))
                || !super::sections::on_surface(surface, &param_mid, reach)
            {
                return false;
            }
        }
        let mut stack: Vec<(ChordLeaf<Vector3>, usize)> =
            leaves.iter().rev().map(|&l| (l, 0)).collect();
        let mut had_unresolved = false;
        while let Some((leaf, depth)) = stack.pop() {
            let [e0, e1] = leaf.ends;
            if depth > 0 {
                let param_mid = curve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5));
                if !super::sections::on_surface(surface, &e0, reach)
                    || !super::sections::on_surface(surface, &e1, reach)
                    || !super::sections::on_surface(surface, &param_mid, reach)
                {
                    return false;
                }
            }
            let chord_mid = (e0 + e1) * 0.5;
            let half_chord = 0.5 * e0.distance(e1);
            let radius = half_chord + leaf.bounds.sag;
            if radius <= reach && super::sections::on_surface(surface, &chord_mid, reach - radius) {
                continue;
            }
            let (a, b) = leaf.domain;
            let rem = MAX_ON_FACE_HALVINGS - depth;
            if depth < MAX_ON_FACE_HALVINGS
                && half_chord <= reach * (1_u32 << rem) as f64
                && let Some(children) = golf_core::geometry::meet::proven_children(curve, (a, b))
            {
                for child in children.into_iter().rev() {
                    stack.push((child, depth + 1));
                }
                continue;
            }
            // Unresolved leaf: verify `ALONG_SAMPLES` subdivisions before accepting.
            if !(1..ALONG_SAMPLES).all(|k| {
                let t = a + (b - a) * k as f64 / ALONG_SAMPLES as f64;
                super::sections::on_surface(surface, &curve.point(Umm(t)), reach)
            }) {
                return false;
            }
            had_unresolved = true;
        }
        return !had_unresolved
            || (0..=ALONG_SAMPLES).all(|k| {
                let t = lo + (hi - lo) * k as f64 / ALONG_SAMPLES as f64;
                super::sections::on_surface(surface, &curve.point(Umm(t)), reach)
            });
    }

    let leaves = ranged.leaves();
    let leaves_ok = leaves.iter().all(|leaf| {
        let mid = curve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5));
        super::sections::on_surface(surface, &leaf.ends[0], reach)
            && super::sections::on_surface(surface, &leaf.ends[1], reach)
            && super::sections::on_surface(surface, &mid, reach)
    });
    leaves_ok
        && (0..=ALONG_SAMPLES).all(|k| {
            let t = lo + (hi - lo) * k as f64 / ALONG_SAMPLES as f64;
            super::sections::on_surface(surface, &curve.point(Umm(t)), reach)
        })
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_1_SQRT_2;
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::TAU;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Cylinder;
    use golf_core::geometry::EdgeId;
    use golf_core::geometry::Line;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Sphere;
    use golf_core::geometry::Torus;
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;

    use super::*;

    fn dummy_edge_key() -> EdgeKey {
        golf_core::part::edge_key(EdgeId(1))
    }

    fn nurbs_circle(centre: Point3, r: f64) -> golf_core::geometry::NurbsCurve<Vector3> {
        let p = |x: f64, y: f64| centre + Vector3::new(x * r, y * r, 0.);
        let s = FRAC_1_SQRT_2;
        let knots = golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
            2,
            false,
        )
        .expect("circle knots");
        let pts = vec![
            p(1., 0.),
            p(1., 1.),
            p(0., 1.),
            p(-1., 1.),
            p(-1., 0.),
            p(-1., -1.),
            p(0., -1.),
            p(1., -1.),
            p(1., 0.),
        ];
        let weights = vec![1., s, 1., s, 1., s, 1., s, 1.];
        golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(knots, pts, Some(weights)).expect("nurbs circle"),
        )
        .expect("valid nurbs")
    }

    #[test]
    fn aggregate_overlaps_handles_partial_disconnected_and_seam_wrapping_arcs() {
        const TOL: f64 = 1e-6;
        let key = dummy_edge_key();

        // 1. Partial overlap where neither midpoint lies in the overlap:
        // Line a on [0, 10], line b on [9, 19]: midpoints are 5 and 14 (neither in [9, 10]).
        let la = SpaceCurve::free(
            Curve::Line(Line::new(10.).expect("line a")),
            golf_spaces::Rigid::IDENTITY,
        );
        let lb = SpaceCurve::free(
            Curve::Line(Line::new(10.).expect("line b")),
            golf_spaces::Rigid::new(Isometry3::translation(9., 0., 0.)).expect("rigid"),
        );
        let la_ref = la.borrowed();
        let lb_ref = lb.borrowed();
        let ra = Ranged::new(&la_ref, (0., 10.));
        let rb = Ranged::new(&lb_ref, (0., 10.));
        let meets = ra.intersections(&rb, TOL);
        let res = aggregate_overlaps(
            key,
            (0., 10.),
            (0., 10.),
            &la_ref,
            &lb_ref,
            (TOL, TOL),
            &meets,
        );
        assert_eq!(res.len(), 1);
        let EdgeAlong::Part { own, other, .. } = res[0] else {
            panic!("expected partial overlap, got {res:?}");
        };
        assert!((own.0 - 9.).abs() <= 1e-6 && (own.1 - 10.).abs() <= 1e-6);
        assert!((other.0 - 0.).abs() <= 1e-6 && (other.1 - 1.).abs() <= 1e-6);

        // 2. Two disconnected endpoint-delimited overlaps on one edge pair (e.g., two arcs on one
        // closed curve meeting in two separate stretches) stay separate without merging across the
        // gap, while interior-ending tangent grazings are rejected.
        let disc = aggregate_overlaps(
            key,
            (0., 10.),
            (0., 10.),
            &la_ref,
            &la_ref,
            (TOL, TOL),
            &[
                Meet::Overlap {
                    a: (0., 3.),
                    b: (7., 10.),
                },
                Meet::Overlap {
                    a: (7., 10.),
                    b: (0., 3.),
                },
            ],
        );
        assert_eq!(disc.len(), 2);
        assert!(matches!(
            disc[0],
            EdgeAlong::Part {
                own: (0., 3.),
                other: (7., 10.),
                ..
            }
        ));
        assert!(matches!(
            disc[1],
            EdgeAlong::Part {
                own: (7., 10.),
                other: (0., 3.),
                ..
            }
        ));

        let grazing = aggregate_overlaps(
            key,
            (0., 10.),
            (0., 10.),
            &la_ref,
            &la_ref,
            (TOL, TOL),
            &[
                Meet::Overlap {
                    a: (0., 0.5),
                    b: (0., 0.5),
                },
                Meet::Overlap {
                    a: (4., 6.),
                    b: (4., 6.),
                },
            ],
        );
        assert!(
            grazing.is_empty(),
            "interior-ending tangent grazings must be rejected, got {grazing:?}"
        );

        // 3. Open arc overlapping a closed circle across its shifted seam in BOTH forward and
        // reverse travel directions: MUST emit two separate in-range `Part` records (never one
        // `Part` spanning the complementary middle!).
        let r = 2.0;
        let per = TAU * r;
        let closed = SpaceCurve::free(
            Curve::Circle(Circle::full(r).expect("full circle")),
            golf_spaces::Rigid::IDENTITY,
        );
        let closed_ref = closed.borrowed();
        // Closed edge with shifted range [0.5, 0.5 + per] (seam at angle 0.5 / r).
        let b_lo = 0.5;
        let b_hi = b_lo + per;
        // Forward open arc starting before seam (u = 0.0) and ending after seam (u = 1.0).
        let fwd_arc = SpaceCurve::free(
            Curve::Circle(Circle::new(r, 1.0).expect("arc")),
            golf_spaces::Rigid::IDENTITY,
        );
        let fwd_ref = fwd_arc.borrowed();
        let r_fwd = Ranged::new(&fwd_ref, (0., 1.0));
        let r_closed = Ranged::new(&closed_ref, (b_lo, b_hi));
        let fwd_meets = r_fwd.intersections(&r_closed, TOL);
        let fwd_parts = aggregate_overlaps(
            key,
            (0., 1.0),
            (b_lo, b_hi),
            &fwd_ref,
            &closed_ref,
            (TOL, TOL),
            &fwd_meets,
        );
        assert_eq!(
            fwd_parts.len(),
            2,
            "forward seam-wrapping arc must emit 2 Parts, got {fwd_parts:?}"
        );
        // Piece 0: a in [0.0, 0.5] matches b in [b_hi - 0.5, b_hi].
        // Piece 1: a in [0.5, 1.0] matches b in [b_lo, b_lo + 0.5].
        let EdgeAlong::Part {
            own: o0, other: b0, ..
        } = fwd_parts[0]
        else {
            panic!("expected Part");
        };
        let EdgeAlong::Part {
            own: o1, other: b1, ..
        } = fwd_parts[1]
        else {
            panic!("expected Part");
        };
        assert!((o0.0 - 0.).abs() <= 1e-5 && (o0.1 - 0.5).abs() <= 1e-5);
        assert!((b0.0 - (b_hi - 0.5)).abs() <= 1e-5 && (b0.1 - b_hi).abs() <= 1e-5);
        assert!((o1.0 - 0.5).abs() <= 1e-5 && (o1.1 - 1.0).abs() <= 1e-5);
        assert!((b1.0 - b_lo).abs() <= 1e-5 && (b1.1 - (b_lo + 0.5)).abs() <= 1e-5);

        // Reverse open arc traversing from u_closed = 1.0 backwards across seam 0.5 to u_closed = 0.0.
        let rev_iso = golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_axis_angle(Vector3::Z, 1.0 / r),
        ))
        .expect("rigid");
        let rev_arc = SpaceCurve::free(
            Curve::Circle(Circle::new(r, -1.0).expect("reverse arc")),
            rev_iso,
        );
        let rev_ref = rev_arc.borrowed();
        let r_rev = Ranged::new(&rev_ref, (0., 1.0));
        let rev_meets = r_rev.intersections(&r_closed, TOL);
        let rev_parts = aggregate_overlaps(
            key,
            (0., 1.0),
            (b_lo, b_hi),
            &rev_ref,
            &closed_ref,
            (TOL, TOL),
            &rev_meets,
        );
        assert_eq!(
            rev_parts.len(),
            2,
            "reverse seam-wrapping arc must emit 2 Parts, got {rev_parts:?}"
        );
        let EdgeAlong::Part {
            own: ro0,
            other: rb0,
            ..
        } = rev_parts[0]
        else {
            panic!("expected Part");
        };
        let EdgeAlong::Part {
            own: ro1,
            other: rb1,
            ..
        } = rev_parts[1]
        else {
            panic!("expected Part");
        };
        assert!((ro0.0 - 0.).abs() <= 1e-5 && (ro0.1 - 0.5).abs() <= 1e-5);
        assert!((rb0.0 - b_lo).abs() <= 1e-5 && (rb0.1 - (b_lo + 0.5)).abs() <= 1e-5);
        assert!((ro1.0 - 0.5).abs() <= 1e-5 && (ro1.1 - 1.0).abs() <= 1e-5);
        assert!((rb1.0 - (b_hi - 0.5)).abs() <= 1e-5 && (rb1.1 - b_hi).abs() <= 1e-5);

        // 4. Reverse-travel closed circle with offset seam -> Whole { same_direction: false }.
        let rev_closed = SpaceCurve::free(
            Curve::Circle(Circle::new(r, -per).expect("reverse full circle")),
            rev_iso,
        );
        let rev_closed_ref = rev_closed.borrowed();
        let r_rev_closed = Ranged::new(&rev_closed_ref, (0., per));
        let whole_meets = r_rev_closed.intersections(&r_closed, TOL);
        let whole = aggregate_overlaps(
            key,
            (0., per),
            (b_lo, b_hi),
            &rev_closed_ref,
            &closed_ref,
            (TOL, TOL),
            &whole_meets,
        );
        assert_eq!(
            whole,
            vec![EdgeAlong::Whole {
                edge: key,
                same_direction: false,
            }]
        );

        // 5. Cross-kind NURBS circle vs analytic Circle -> Whole.
        let nurbs_circ = nurbs_circle(Point3::ZERO, r);
        let n_span = nurbs_circ.span();
        let nurbs_space = SpaceCurve::free(Curve::Nurbs(nurbs_circ), golf_spaces::Rigid::IDENTITY);
        let nurbs_ref = nurbs_space.borrowed();
        let r_nurbs = Ranged::new(&nurbs_ref, (0., n_span));
        let r_analytic = Ranged::new(&closed_ref, (0., per));
        let cross_meets = r_nurbs.intersections(&r_analytic, 1e-5);
        let cross = aggregate_overlaps(
            key,
            (0., n_span),
            (0., per),
            &nurbs_ref,
            &closed_ref,
            (1e-5, 1e-5),
            &cross_meets,
        );
        assert_eq!(
            cross,
            vec![EdgeAlong::Whole {
                edge: key,
                same_direction: true,
            }]
        );
    }

    #[test]
    fn curve_on_surface_accepts_analytic_quadrics_and_rejects_mid_interval_dip() {
        const REACH: f64 = 1e-5;
        fn owner_ref(p: &Placed<Surface>) -> PlacedOwnerRef<'_, Surface> {
            PlacedOwnerRef::from_storage(&p.geometry, p.isometry)
        }
        // 1. Line generator on Cylinder.
        let cyl = Placed::new(
            Surface::Cylinder(Cylinder::new(3.).expect("cyl")),
            golf_spaces::Rigid::IDENTITY,
        );
        let (ruling, ruling_iso) =
            Line::between(&Point3::new(3., 0., 0.), &Point3::new(3., 0., 5.)).expect("ruling");
        let gen_curve = SpaceCurve::free(
            Curve::Line(ruling),
            golf_spaces::Rigid::new(ruling_iso).expect("rigid"),
        );
        let gen_ref = gen_curve.borrowed();
        let r_gen = Ranged::new(&gen_ref, (0., 5.));
        assert!(curve_on_surface(
            &gen_ref,
            (0., 5.),
            &r_gen,
            owner_ref(&cyl),
            REACH,
        ));

        // 2. Circle on Sphere (small circle at z = 1 on sphere R = 2 -> r = sqrt(3)).
        let sph = Placed::new(
            Surface::Sphere(Sphere::new(2.).expect("sphere")),
            golf_spaces::Rigid::IDENTITY,
        );
        let r_small = 3_f64.sqrt();
        let sph_circ = SpaceCurve::free(
            Curve::Circle(Circle::full(r_small).expect("small circle")),
            golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.)).expect("rigid"),
        );
        let sph_ref = sph_circ.borrowed();
        let r_sph_c = Ranged::new(&sph_ref, (0., TAU * r_small));
        assert!(curve_on_surface(
            &sph_ref,
            (0., TAU * r_small),
            &r_sph_c,
            owner_ref(&sph),
            REACH,
        ));

        // 3. Meridian circle on Torus (R_maj = 4, R_min = 1).
        let tor = Placed::new(
            Surface::Torus(Torus::new(4., 1.).expect("torus")),
            golf_spaces::Rigid::IDENTITY,
        );
        let mer_iso = golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(4., 0., 0.),
            Rotation3::from_axis_angle(Vector3::X, FRAC_PI_2),
        ))
        .expect("rigid");
        let mer_circ =
            SpaceCurve::free(Curve::Circle(Circle::full(1.).expect("meridian")), mer_iso);
        let mer_ref = mer_circ.borrowed();
        let r_mer = Ranged::new(&mer_ref, (0., TAU));
        assert!(curve_on_surface(
            &mer_ref,
            (0., TAU),
            &r_mer,
            owner_ref(&tor),
            REACH,
        ));

        // 4. Curved edge lying on Cylinder at all 1/8th points (0, 1/8, ..., 1) but dipping off
        // the cylinder between 0 and 1/8 (at u = 1/16): MUST be rejected!
        let mut knots = vec![0., 0., 1. / 16.];
        for k in 1..8 {
            knots.push(k as f64 / 8.);
        }
        knots.extend([1., 1.]);
        let mut pts = vec![Point3::new(3., 0., 0.), Point3::new(3.05, 0., 5. / 16.)];
        for k in 1..=8 {
            pts.push(Point3::new(3., 0., 5. * k as f64 / 8.));
        }
        let dip = SpaceCurve::free(
            Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::new(
                        golf_core::nurbs::KnotVector::new(knots, 1, false).expect("knots"),
                        pts,
                        None,
                    )
                    .expect("dip nurbs"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let dip_ref = dip.borrowed();
        let r_dip = Ranged::new(&dip_ref, (0., 1.));
        assert!(
            !curve_on_surface(&dip_ref, (0., 1.), &r_dip, owner_ref(&cyl), REACH),
            "curve dipping off cylinder between 1/8th samples must be rejected"
        );

        // 5. Straight line against a wavy NURBS face (on at 0, 0.5, 1 but off at 1/8 and 3/8):
        // must NOT be accepted on just 3 points!
        let knots_u =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.125, 0.25, 0.5, 1., 1.], 1, false)
                .expect("u knots");
        let knots_v = golf_core::nurbs::KnotVector::bezier(1).expect("v knots");
        let mut s_pts = Vec::new();
        for &(x, z) in &[(0., 0.), (0.125, 0.05), (0.25, 0.), (0.5, 0.), (1., 0.)] {
            s_pts.push(Point3::new(x, -1., z));
            s_pts.push(Point3::new(x, 1., z));
        }
        let wavy = Placed::new(
            Surface::Nurbs(golf_core::geometry::NurbsSurface::new(
                golf_core::nurbs::SplineSurface::new(knots_u, knots_v, s_pts, None).expect("wavy"),
            )),
            golf_spaces::Rigid::IDENTITY,
        );
        let (straight, s_iso) =
            Line::between(&Point3::new(0., 0., 0.), &Point3::new(1., 0., 0.)).expect("line");
        let straight_curve = SpaceCurve::free(
            Curve::Line(straight),
            golf_spaces::Rigid::new(s_iso).expect("rigid"),
        );
        let straight_ref = straight_curve.borrowed();
        let r_straight = Ranged::new(&straight_ref, (0., 1.));
        assert!(
            !curve_on_surface(
                &straight_ref,
                (0., 1.),
                &r_straight,
                owner_ref(&wavy),
                REACH
            ),
            "line on wavy NURBS face must be rejected when off at 1/8"
        );

        // 5b. Two-span straight spline along x in [0, 8] with knot at x = 3 against a NURBS face
        // recessed only on [0.99, 1.01]: all local 3/8-grid probes on leaf 0 pass, while the
        // edge-wide 1/8 sample at x = 1 lies outside REACH and must reject.
        let rec_u =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.99, 1.0, 1.01, 8., 8.], 1, false)
                .expect("recess u");
        let rec_v = golf_core::nurbs::KnotVector::bezier(1).expect("recess v");
        let mut rec_pts = Vec::new();
        for &(x, z) in &[(0., 0.), (0.99, 0.), (1.0, 0.05), (1.01, 0.), (8., 0.)] {
            rec_pts.push(Point3::new(x, -1., z));
            rec_pts.push(Point3::new(x, 1., z));
        }
        let recessed = Placed::new(
            Surface::Nurbs(golf_core::geometry::NurbsSurface::new(
                golf_core::nurbs::SplineSurface::new(rec_u, rec_v, rec_pts, None)
                    .expect("recessed"),
            )),
            golf_spaces::Rigid::IDENTITY,
        );
        let two_span = SpaceCurve::free(
            Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::new(
                        golf_core::nurbs::KnotVector::new(vec![0., 0., 3., 8., 8.], 1, false)
                            .expect("two-span knots"),
                        vec![
                            Point3::new(0., 0., 0.),
                            Point3::new(3., 0., 0.),
                            Point3::new(8., 0., 0.),
                        ],
                        None,
                    )
                    .expect("two-span spline"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let ts_ref = two_span.borrowed();
        let r_ts = Ranged::new(&ts_ref, (0., 8.));
        // Confirm all local leaf-0 subdivision probes (k * 3/8) are on-surface while x = 1 is off.
        assert!((0..=ALONG_SAMPLES).all(|k| {
            let x = 3. * k as f64 / ALONG_SAMPLES as f64;
            crate::boolean::sections::on_surface(
                owner_ref(&recessed),
                &Point3::new(x, 0., 0.),
                REACH,
            )
        }));
        assert!(!crate::boolean::sections::on_surface(
            owner_ref(&recessed),
            &Point3::new(1., 0., 0.),
            REACH
        ));
        assert!(
            !curve_on_surface(&ts_ref, (0., 8.), &r_ts, owner_ref(&recessed), REACH),
            "two-span spline must reject local recess at edge-wide 1/8 sample x=1"
        );

        // 6. Distant axial cone ruling (z = 1e6): exact ruling accepted, slightly skewed chord
        // whose inward radial sag exceeds REACH rejected.
        let cone = Placed::new(
            Surface::Cone(golf_core::geometry::Cone::new(1., 0.1).expect("cone")),
            golf_spaces::Rigid::IDENTITY,
        );
        let z0 = 1e6;
        let z1 = 1e6 + 10.;
        let tan_a = real::sin(0.1) / real::cos(0.1);
        let rc0 = 1. + z0 * tan_a;
        let rc1 = 1. + z1 * tan_a;
        let (exact_ruling, er_iso) =
            Line::between(&Point3::new(rc0, 0., z0), &Point3::new(rc1, 0., z1)).expect("ruling");
        let er_curve = SpaceCurve::free(
            Curve::Line(exact_ruling),
            golf_spaces::Rigid::new(er_iso).expect("rigid"),
        );
        let er_ref = er_curve.borrowed();
        let r_er = Ranged::new(&er_ref, (0., exact_ruling.length()));
        assert!(curve_on_surface(
            &er_ref,
            (0., exact_ruling.length()),
            &r_er,
            owner_ref(&cone),
            REACH,
        ));
        // Skew end angle by 1e-4 rad: radial sag ~ 1e5 * (1e-4)^2 / 8 ~ 1.25e-4 > REACH -> rejected.
        let skew = 1e-4;
        let (skew_ruling, sk_iso) = Line::between(
            &Point3::new(rc0, 0., z0),
            &Point3::new(rc1 * real::cos(skew), rc1 * real::sin(skew), z1),
        )
        .expect("skewed");
        let sk_curve = SpaceCurve::free(
            Curve::Line(skew_ruling),
            golf_spaces::Rigid::new(sk_iso).expect("rigid"),
        );
        let sk_ref = sk_curve.borrowed();
        let r_sk = Ranged::new(&sk_ref, (0., skew_ruling.length()));
        assert!(!curve_on_surface(
            &sk_ref,
            (0., skew_ruling.length()),
            &r_sk,
            owner_ref(&cone),
            REACH,
        ));
    }

    #[test]
    fn fallback_overlaps_resolves_seam_and_grazing_closed_circles() {
        const REACH: f64 = 1e-4;
        const FALLBACK_ROUNDING: f64 = 1e-5;
        let key = dummy_edge_key();

        // 1. Unit arc spanning [-0.1, 0.3] axially offset by 2e-5 (< REACH) across full circle
        // seam [0, TAU]: must emit [TAU - 0.1, TAU] and [0, 0.3], never the complementary arc!
        let full = SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("unit circle")),
            golf_spaces::Rigid::IDENTITY,
        );
        let full_ref = full.borrowed();
        let r_full = Ranged::new(&full_ref, (0., TAU));
        let arc_iso = golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(0., 0., 2e-5),
            Rotation3::from_axis_angle(Vector3::Z, -0.1),
        ))
        .expect("rigid");
        let arc = SpaceCurve::free(Curve::Circle(Circle::new(1., 0.4).expect("arc")), arc_iso);
        let arc_ref = arc.borrowed();
        let r_arc = Ranged::new(&arc_ref, (0., 0.4));
        let parts = fallback_overlaps(key, (0., 0.4), (0., TAU), &r_arc, &r_full, (REACH, REACH));
        assert_eq!(parts.len(), 2, "expected 2 seam-split parts, got {parts:?}");
        let EdgeAlong::Part { other: b0, .. } = parts[0] else {
            panic!("expected Part, got {:?}", parts[0]);
        };
        let EdgeAlong::Part { other: b1, .. } = parts[1] else {
            panic!("expected Part, got {:?}", parts[1]);
        };
        assert!(
            (b0.0 - (TAU - 0.1)).abs() <= FALLBACK_ROUNDING
                && (b0.1 - TAU).abs() <= FALLBACK_ROUNDING,
            "{b0:?}"
        );
        assert!(
            b1.0.abs() <= FALLBACK_ROUNDING && (b1.1 - 0.3).abs() <= FALLBACK_ROUNDING,
            "{b1:?}"
        );

        // 1b. Reversed travel across a shifted full-circle range [TAU, 2*TAU].
        let r_shifted = Ranged::new(&full_ref, (TAU, 2. * TAU));
        let rev_iso = golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(0., 0., 2e-5),
            Rotation3::from_axis_angle(Vector3::Z, 0.3)
                * Rotation3::from_axis_angle(Vector3::X, core::f64::consts::PI),
        ))
        .expect("rigid");
        let rev_arc = SpaceCurve::free(Curve::Circle(Circle::new(1., 0.4).expect("arc")), rev_iso);
        let rev_ref = rev_arc.borrowed();
        let r_rev = Ranged::new(&rev_ref, (0., 0.4));
        let rev_parts = fallback_overlaps(
            key,
            (0., 0.4),
            (TAU, 2. * TAU),
            &r_rev,
            &r_shifted,
            (REACH, REACH),
        );
        assert_eq!(
            rev_parts.len(),
            2,
            "expected 2 shifted reversed seam-split parts, got {rev_parts:?}"
        );
        let mut rev_others: Vec<(f64, f64)> = rev_parts
            .iter()
            .map(|p| match *p {
                EdgeAlong::Part { other, .. } => other,
                other => panic!("expected Part, got {other:?}"),
            })
            .collect();
        rev_others.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(
            (rev_others[0].0 - TAU).abs() <= FALLBACK_ROUNDING
                && (rev_others[0].1 - (TAU + 0.3)).abs() <= FALLBACK_ROUNDING,
            "expected [TAU, TAU + 0.3], got {:?}",
            rev_others[0]
        );
        assert!(
            (rev_others[1].0 - (2. * TAU - 0.1)).abs() <= FALLBACK_ROUNDING
                && (rev_others[1].1 - 2. * TAU).abs() <= FALLBACK_ROUNDING,
            "expected [2*TAU - 0.1, 2*TAU], got {:?}",
            rev_others[1]
        );

        // 2. Grazing closed circles with a tiny near-seam overlap must NOT emit `EdgeAlong::Whole`.
        let tiny = aggregate_overlaps(
            key,
            (0., TAU),
            (0., TAU),
            &full_ref,
            &full_ref,
            (REACH, REACH),
            &[Meet::Overlap {
                a: (0., 0.5 * REACH),
                b: (0., 0.5 * REACH),
            }],
        );
        assert!(
            !tiny.iter().any(|m| matches!(m, EdgeAlong::Whole { .. })),
            "tiny near-seam overlap on closed circles must not become Whole: {tiny:?}"
        );
    }
}
