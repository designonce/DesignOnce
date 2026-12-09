/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face of a part read once for meshing: its record, and its domain with the records the
//! domain's ids are bound to.

use std::collections::HashMap;
use std::sync::Arc;

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;

use super::UvSource;
use crate::geometry::CoedgeKind;
use crate::geometry::DomainBindings;
use crate::geometry::DomainCoedge;
use crate::geometry::DomainError;
use crate::geometry::EdgeKey;
use crate::geometry::Face;
use crate::geometry::FaceDomain;
use crate::geometry::FaceKey;
use crate::geometry::Limit;
use crate::geometry::Location;
use crate::geometry::PlacedOwnerRef;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::VertexKey;
use crate::geometry::facet_rim_params;
use crate::mesh::MeshError;
use crate::part::Part;

/// How far a point of a face's parameters may be from its boundary by rounding, as a share of the
/// size of the parameters, which is at least 1.
const PARAMETER_ROUNDING: f64 = 64. * f64::EPSILON;

/// A face read once for meshing.
pub(in crate::mesh) struct PreparedFace<'a> {
    pub key: FaceKey,
    pub record: &'a Face,
    /// The face's surface, placed in its owner's frame.
    pub surface: PlacedOwnerRef<'a, Surface>,
    /// Whether the face's normal is the surface's.
    pub same_sense: bool,
    pub domain: Arc<FaceDomain>,
    /// Names a record for every edge and vertex `domain` names.
    pub bindings: Arc<DomainBindings>,
    pub uv: UvSource,
}

/// The point of a mesh face's boundary that its domain matched a patch point to, in the owner's
/// frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::mesh) enum Matched {
    Vertex {
        key: VertexKey,
        at: Point3,
    },
    /// The corner of the edge's curve at parameter `t`.
    Corner {
        edge: EdgeKey,
        t: f64,
        at: Point3,
    },
}

impl Matched {
    pub(in crate::mesh) fn at(&self) -> Point3 {
        match *self {
            Matched::Vertex { at, .. } | Matched::Corner { at, .. } => at,
        }
    }
}

/// One coedge of a prepared face: the domain's coedge and, for an edge, its current key.
pub(in crate::mesh) struct PreparedCoedge<'f> {
    pub coedge: &'f DomainCoedge,
    pub kind: CoedgeUse,
    /// Where the coedge starts in the face's parameters.
    pub start: Point2,
    /// The vertex it starts at, where it starts at one.
    pub start_vertex: Option<VertexKey>,
}

/// What a coedge of a face's loops runs along.
#[derive(Clone, Copy, Debug)]
pub(in crate::mesh) enum CoedgeUse {
    /// Part of an edge: the loop runs along it from parameter `from` to `to`.
    Edge { edge: EdgeKey, from: f64, to: f64 },
    /// Along a cut of a periodic parameter, which the mesh crosses without a vertex.
    Period { axis: usize },
    /// Along a pole or an apex, where every point is one vertex.
    Pole { axis: usize },
}

impl<'a> PreparedFace<'a> {
    /// `Err(MeshError::Access)` where the face's query cannot be opened, and `Err(MeshError::Domain)`
    /// where its domain cannot be read: where it has none, or where an edge or a vertex the domain
    /// names is bound to no record, which is then the error's `Unbound` entity.
    pub(in crate::mesh) fn read(
        part: &'a Part,
        key: FaceKey,
        uv: UvSource,
    ) -> Result<Self, MeshError> {
        let query = part.face(key)?;
        let record = query.record();
        let domain_error = |error: DomainError| MeshError::Domain { face: key, error };
        let bound = query.bound_domain().map_err(domain_error)?;
        if let Some(entity) = bound.bindings.unbound(&bound.domain) {
            return Err(domain_error(
                crate::geometry::AccessError::Unbound(entity).into(),
            ));
        }
        Ok(Self {
            key,
            record,
            surface: record.surface_local(),
            same_sense: record.same_sense(),
            domain: bound.domain,
            bindings: bound.bindings,
            uv,
        })
    }

    pub(in crate::mesh) fn is_facets(&self) -> bool {
        matches!(self.domain.as_ref(), FaceDomain::Facets(_))
    }

    pub(in crate::mesh) fn periods(&self) -> [Option<f64>; 2] {
        self.surface.geometry.periods()
    }

    /// Its loops, coedge by coedge, for a face with a parametric domain; empty for a mesh face.
    pub(in crate::mesh) fn loops(
        &self,
    ) -> impl Iterator<Item = impl Iterator<Item = PreparedCoedge<'_>>> {
        let loops = match self.domain.as_ref() {
            FaceDomain::Parametric(domain) => domain.domain.loops(),
            FaceDomain::Facets(_) => &[],
        };
        loops
            .iter()
            .map(|l| l.coedges.iter().filter_map(|c| self.coedge(c)))
    }

    /// The coedge at place `i` of loop `l` of a parametric domain.
    pub(in crate::mesh) fn coedge_at(&self, (l, i): (usize, usize)) -> Option<&DomainCoedge> {
        self.domain
            .parametric()?
            .domain
            .loops()
            .get(l)?
            .coedges
            .get(i)
    }

    /// `coedge` with its edge's and its start vertex's keys; `None` only where `bindings` does not
    /// cover the domain.
    fn coedge<'f>(&'f self, coedge: &'f DomainCoedge) -> Option<PreparedCoedge<'f>> {
        let kind = match coedge.kind {
            CoedgeKind::Edge { edge, .. } => {
                let (from, to) = coedge.ends();
                CoedgeUse::Edge {
                    edge: self.bindings.edges.get(&edge)?.key,
                    from: from.0,
                    to: to.0,
                }
            }
            CoedgeKind::Limit(Limit::Period { axis, .. }) => CoedgeUse::Period { axis },
            CoedgeKind::Limit(Limit::Singularity { axis, .. }) => CoedgeUse::Pole { axis },
        };
        let start_vertex = match coedge.start.vertex {
            Some(vertex) => Some(self.bindings.vertices.get(&vertex)?.key),
            None => None,
        };
        Some(PreparedCoedge {
            coedge,
            kind,
            start: coedge.start.uv,
            start_vertex,
        })
    }

    /// The point of the face's parameters at parameter `t` of `coedge`: its pcurve's, or with
    /// [`UvSource::Lower`] the edge's point projected onto the surface, the copy by whole periods
    /// nearest `near`. `None` where the projection fails.
    pub(in crate::mesh) fn coedge_uv(
        &self,
        coedge: &DomainCoedge,
        t: f64,
        near: Point2,
    ) -> Option<Point2> {
        let uv = match (self.uv, coedge.kind) {
            (UvSource::Lower, CoedgeKind::Edge { edge, .. }) => {
                let record = self.bindings.edges.get(&edge)?;
                let local = self
                    .surface
                    .isometry
                    .inverse_transform_point(record.curve_local().point(Umm(t)));
                // The edge's point is known only to within the edge's tolerance.
                self.surface
                    .geometry
                    .project_within(&local, Some(UVmm(near)), record.tolerance())
                    .ok()?
            }
            _ => coedge.pcurve.point(Umm(t)),
        };
        Some(uv.nearest_period(UVmm(near), self.periods()).0)
    }

    /// Whether a copy of `uv` by whole periods is inside the face or on its boundary, within
    /// rounding. A face with no parametric domain holds every point.
    pub(in crate::mesh) fn holds(&self, uv: Point2) -> bool {
        let Some(domain) = self.domain.parametric() else {
            return true;
        };
        let domain = &domain.domain;
        let Some((lo, hi)) = domain.ends_box() else {
            return true;
        };
        let periods = self.periods();
        let size = [lo, hi]
            .map(|p| p.abs().max_element())
            .into_iter()
            .chain(periods.into_iter().flatten())
            .fold(1_f64, f64::max);
        let tolerance = PARAMETER_ROUNDING * size;
        let Some(window) = domain.period_window(periods) else {
            return true;
        };
        let middle = Vector2::from_fn(|i| window[i] + periods[i].map_or(0., |p| p / 2.));
        let uv = UVmm(uv).nearest_period(UVmm(middle), periods).0;
        // A point on an edge of the window, as on the seam of a face that wraps a whole period,
        // has a copy on the other edge too.
        let copies = |i: usize| {
            let other = match periods[i] {
                Some(p) if uv[i] - window[i] <= tolerance => Some(uv[i] + p),
                Some(p) if window[i] + p - uv[i] <= tolerance => Some(uv[i] - p),
                _ => None,
            };
            [Some(uv[i]), other].into_iter().flatten()
        };
        copies(0).any(|u| {
            copies(1)
                .any(|v| domain.locate(UVmm(Point2::new(u, v)), tolerance) != Location::Outside)
        })
    }

    /// A mesh face's points in its owner's frame, each with the point of its boundary its domain
    /// matched to it, as [`Self::facet_matches`] gives; empty for a face with no patch.
    pub(in crate::mesh) fn facet_points(&self) -> Vec<(Point3, Option<Matched>)> {
        let Some(patch) = self.record.patch() else {
            return Vec::new();
        };
        let isometry = self.surface.isometry;
        let mut matches = self.facet_matches();
        (0..)
            .zip(patch.facets().points())
            .map(|(index, p)| (isometry * *p, matches.remove(&index)))
            .collect()
    }

    /// The index of each point of a mesh face's patch that its domain matched to its boundary,
    /// with the point of the boundary it is matched to in the owner's frame: a vertex before a
    /// corner of an edge, and otherwise the first in the loops' order.
    pub(in crate::mesh) fn facet_matches(&self) -> HashMap<u32, Matched> {
        let mut matches = HashMap::new();
        let (Some(patch), FaceDomain::Facets(domain)) = (self.record.patch(), self.domain.as_ref())
        else {
            return matches;
        };
        let count = patch.facets().points().len();
        let mut matched = |index: u32, to: Matched| {
            if (index as usize) < count {
                matches.entry(index).or_insert(to);
            }
        };
        for &(vertex, index) in &domain.vertices {
            if let Some(vertex) = self.bindings.vertices.get(&vertex) {
                let at = vertex.point_local();
                matched(
                    index,
                    Matched::Vertex {
                        key: vertex.key,
                        at,
                    },
                );
            }
        }
        // Each loop's points in order, coedge by coedge: where the coedge starts, which is a
        // vertex, then its edge's corners.
        for (row, chain) in self.record.loops().iter().zip(&domain.loops) {
            let corners = row
                .iter()
                .flat_map(|coedge| {
                    let curve = coedge.edge.curve_local();
                    facet_rim_params(coedge)
                        .into_iter()
                        .enumerate()
                        .map(move |(k, t)| {
                            (k > 0).then(|| Matched::Corner {
                                edge: coedge.edge.key,
                                t,
                                at: curve.point(Umm(t)),
                            })
                        })
                })
                .collect::<Vec<_>>();
            // A chain of another length was matched along other curves.
            if corners.len() != chain.len() {
                continue;
            }
            for (&index, corner) in chain.iter().zip(corners) {
                if let Some(corner) = corner {
                    matched(index, corner);
                }
            }
        }
        matches
    }

    /// A mesh face's triangles, turned over where the face runs against them.
    pub(in crate::mesh) fn facet_triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        let same = self.same_sense;
        self.record
            .patch()
            .into_iter()
            .flat_map(|patch| patch.facets().triangles())
            .map(move |&[a, b, c]| if same { [a, b, c] } else { [a, c, b] })
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;
    use core::f64::consts::TAU;

    use super::*;
    use crate::mesh::test_parts::cylinder_side;

    #[test]
    fn a_point_of_a_face_s_parameters_is_inside_it_by_its_loops_in_any_period() {
        let (r, h) = (2., 3.);
        let body = cylinder_side(r, h, 0.);
        let scope = body.scope();
        let side = scope.face(body.faces[0]).expect("the side is read");
        let period = TAU * r;
        for (u, v, inside) in [
            (1., 1.5, true),
            (1. + period, 1.5, true),
            (1. - 3. * period, 1.5, true),
            (1., h, true),
            (1., h + 0.5, false),
            (1. + period, -0.5, false),
        ] {
            assert_eq!(side.holds(Point2::new(u, v)), inside, "{u}, {v}");
        }
    }

    #[test]
    fn a_point_on_the_seam_of_a_face_that_wraps_a_whole_period_is_inside_it() {
        // Loops that start half a turn from the surface's seam, so that the seam is at an edge of
        // the window they are in.
        let (r, h) = (0.4, 60.);
        let body = cylinder_side(r, h, PI * r);
        let scope = body.scope();
        let side = scope.face(body.faces[0]).expect("the side is read");
        let period = TAU * r;
        for v in (0..=60).map(f64::from) {
            for u in [0., period, 2. * period] {
                assert!(side.holds(Point2::new(u, v)), "{u}, {v}");
            }
        }
        assert!(!side.holds(Point2::new(0., h + 0.5)));
    }

    /// How far the parameters of a circle's point projected onto its cylinder are from its
    /// pcurve's, by rounding.
    const PROJECTED: f64 = 1e-14;

    #[test]
    fn a_coedge_s_point_is_its_pcurve_s_or_its_edge_s_projected_on_the_copy_nearest_the_hint() {
        let r = 2.;
        let body = cylinder_side(r, 3., 0.);
        let period = TAU * r;
        let near = Point2::new(1. + period, 0.);
        let uv = |source: UvSource, limit: bool| {
            let face =
                PreparedFace::read(&body.part, body.faces[0], source).expect("the side is read");
            let coedge = face
                .domain
                .parametric()
                .expect("the side has a parametric domain")
                .domain
                .loops()
                .iter()
                .flat_map(|l| &l.coedges)
                .find(|c| matches!(c.kind, CoedgeKind::Limit(_)) == limit)
                .expect("the side has a coedge of each kind")
                .clone();
            face.coedge_uv(&coedge, 1., near)
                .expect("the point has parameters")
        };
        let along = uv(UvSource::Pcurve, false);
        assert_eq!(along, Point2::new(1. + period, 0.));
        let projected = uv(UvSource::Lower, false);
        assert!((projected - along).length() <= PROJECTED, "{projected:?}");
        // A coedge along a limit has no edge to project, so both take its pcurve's point.
        assert_eq!(uv(UvSource::Lower, true), uv(UvSource::Pcurve, true));
    }

    #[test]
    fn a_mesh_face_s_points_are_its_patch_s_with_the_vertex_or_corner_its_domain_matched() {
        // A 3 by 3 grid of points half a unit apart, as a sheet of one face with one rim edge.
        let points = (0..9)
            .map(|i| Point3::new((i % 3) as f64 / 2., (i / 3) as f64 / 2., 0.))
            .collect::<Vec<_>>();
        let triangles = (0..2)
            .flat_map(|j| (0..2).map(move |i| 3 * j + i))
            .flat_map(|a| [[a, a + 1, a + 4], [a, a + 4, a + 3]])
            .collect::<Vec<_>>();
        let facets =
            golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
        let part = crate::part::from_facets(&facets, PI).expect("the grid converts");
        let (face, _) = part.faces().next().expect("the sheet has a face");
        let (vertex, record) = part.vertices().next().expect("the rim has a vertex");
        let prepared = PreparedFace::read(&part, face, UvSource::Pcurve).expect("the face is read");
        let patch = prepared
            .record
            .patch()
            .expect("the face has a patch")
            .facets();
        let found = prepared.facet_points();
        assert_eq!(
            found.iter().map(|&(p, _)| p).collect::<Vec<_>>(),
            patch.points()
        );
        let (edge, _) = part.edges().next().expect("the rim has an edge");
        let vertices = found
            .iter()
            .filter_map(|&(p, m)| match m? {
                Matched::Vertex { key, at } => Some((p, key, at)),
                Matched::Corner { .. } => None,
            })
            .collect::<Vec<_>>();
        let point = record.point_local();
        assert_eq!(vertices, vec![(point, vertex, point)]);
        // The rim's seven other points are corners of its edge, where the patch's points are.
        let corners = found
            .iter()
            .filter_map(|&(p, m)| match m? {
                Matched::Corner { edge, at, .. } => Some((edge, at == p)),
                Matched::Vertex { .. } => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(corners, vec![(edge, true); 7]);
        assert_eq!(
            prepared.facet_triangles().collect::<Vec<_>>(),
            patch.triangles()
        );
    }
}
