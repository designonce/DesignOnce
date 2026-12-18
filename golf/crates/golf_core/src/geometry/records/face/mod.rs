/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use crate::geometry::Coedge;
use crate::geometry::EdgeKey;
use crate::geometry::SurfaceKey;

/// How many coedges a face may have for its distinct edges to be found by scanning the ones found
/// so far, rather than with a set.
const SCANNED_COEDGES: usize = 32;

/// The area of a surface inside its loops: the face record of a part.
///
/// Methods ending in `_local` give values in the frame of the body, sheet or wireframe that owns
/// the face; [`FaceQuery`](crate::geometry::FaceQuery) gives them in the part's frame.
#[derive(Clone, Debug)]
pub struct Face {
    /// The surface record the face lies on.
    pub surface: crate::geometry::SurfaceHandle,
    /// Where the surface is placed in the owner's frame.
    pub placement_local: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    /// Whether the face's normal is its surface's, rather than the reverse.
    pub same_sense: bool,
    /// The face's loops, each a list of [`Coedge`]s in the order the loop runs.
    pub loops: Vec<Vec<crate::geometry::Coedge<crate::geometry::EdgeHandle>>>,
    /// The face's [tolerance](crate::part#terms), in millimetres.
    pub tolerance: f64,
    /// Whether [`tolerance`](Self::tolerance) is the most that work on the record may take it to
    /// be.
    pub maximum: bool,
}

impl Face {
    /// A face with a tolerance that is not a maximum.
    pub fn new(
        surface: crate::geometry::SurfaceHandle,
        placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        same_sense: bool,
        loops: Vec<Vec<crate::geometry::Coedge<crate::geometry::EdgeHandle>>>,
        tolerance: f64,
    ) -> Self {
        Self {
            surface,
            placement_local: placement,
            same_sense,
            loops,
            tolerance,
            maximum: false,
        }
    }

    /// Applies `change`. If `change` panics, the face is left unchanged.
    pub fn update(&mut self, change: impl FnOnce(&mut Self)) {
        let mut changed = self.clone();
        change(&mut changed);
        *self = changed;
    }

    /// The coedges of the face's loops that use `edge`: two for a seam, one for another edge the
    /// face uses, none otherwise.
    pub fn coedges(
        &self,
        edge: EdgeKey,
    ) -> impl Iterator<Item = &crate::geometry::Coedge<crate::geometry::EdgeHandle>> {
        self.loops
            .iter()
            .flatten()
            .filter(move |coedge| coedge.edge.key == edge)
    }

    /// The mesh when the face's surface is a mesh, or `None`.
    pub fn patch(&self) -> Option<&crate::geometry::MeshPatch> {
        match &*self.surface.pointer {
            crate::geometry::Surface::Mesh(patch) => Some(patch),
            _ => None,
        }
    }

    /// The key of the face's surface record.
    pub fn surface_key(&self) -> SurfaceKey {
        self.surface.key
    }

    /// Whether the face's normal is its surface's.
    pub fn same_sense(&self) -> bool {
        self.same_sense
    }

    /// The face's loops, each a list of coedges in the order the loop runs.
    pub fn loops(&self) -> &[Vec<crate::geometry::Coedge<crate::geometry::EdgeHandle>>] {
        &self.loops
    }

    /// The face's loops, with each coedge naming its edge by key.
    pub fn key_loops(&self) -> Vec<Vec<Coedge>> {
        self.loops
            .iter()
            .map(|row| row.iter().map(Coedge::without_handle).collect())
            .collect()
    }

    /// The face's [tolerance](crate::part#terms), in millimetres.
    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    /// Whether the tolerance is the most that work on the record may take it to be.
    pub fn tolerance_is_maximum(&self) -> bool {
        self.maximum
    }

    /// The edges the face's loops use, in loop order, each once.
    pub fn edges_uncached(&self) -> Vec<EdgeKey> {
        let coedges = self.loops.iter().flatten();
        if self.loops.iter().map(Vec::len).sum::<usize>() <= SCANNED_COEDGES {
            return coedges.fold(Vec::new(), |mut edges, c| {
                if !edges.contains(&c.edge.key) {
                    edges.push(c.edge.key);
                }
                edges
            });
        }
        let mut seen = std::collections::HashSet::new();
        coedges
            .filter(|c| seen.insert(c.edge.key))
            .map(|c| c.edge.key)
            .collect()
    }

    /// The face's surface, placed in the owner's frame.
    pub fn surface_local(&self) -> crate::geometry::PlacedOwnerRef<'_, crate::geometry::Surface> {
        crate::geometry::Placed::from_storage(&self.surface.pointer, self.placement_local)
    }

    /// The face's surface, placed in the owner's frame, in a shared pointer that does not borrow
    /// the face.
    pub fn owned_surface_local(&self) -> Arc<crate::geometry::Placed<crate::geometry::Surface>> {
        Arc::new(crate::geometry::Placed::from_storage(
            self.surface.pointer.clone(),
            self.placement_local,
        ))
    }

    pub(crate) fn same_bounds_inputs(&self, other: &Self) -> bool {
        self.placement_local == other.placement_local
            && self.same_sense == other.same_sense
            && self.tolerance == other.tolerance
            && self.same_domain_handles(&other.surface, &other.loops)
    }

    fn same_domain_handles(
        &self,
        surface: &crate::geometry::SurfaceHandle,
        loops: &[Vec<crate::geometry::Coedge<crate::geometry::EdgeHandle>>],
    ) -> bool {
        Arc::ptr_eq(&self.surface.pointer, &surface.pointer)
            && self.loops.len() == loops.len()
            && self.loops.iter().zip(loops).all(|(a, b)| {
                a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| {
                        a.reversed == b.reversed
                            && match (&a.pcurve, &b.pcurve) {
                                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                                (None, None) => true,
                                _ => false,
                            }
                            && a.edge.same_domain_inputs(&b.edge)
                    })
            })
    }

    /// The face with its surface placed by `placement`, and `loops` in place of its loops: the
    /// same coedges with their edges after the same rigid motion.
    pub fn moved_local(
        &self,
        placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        loops: Vec<Vec<crate::geometry::Coedge<crate::geometry::EdgeHandle>>>,
    ) -> Self {
        Self {
            surface: self.surface.clone(),
            placement_local: placement,
            loops,
            ..*self
        }
    }
}

mod enclosure;
mod frame;
pub use enclosure::enclosure_rounding;
pub(in crate::geometry) mod geometry;
mod kept;
mod prepared;
mod queries;
mod query;

pub use geometry::DomainRef;
pub use geometry::FaceGeometry;
pub use geometry::TrimPrecision;
pub use kept::FaceDomain;
pub(crate) use kept::FaceValues;
pub use kept::FacetDomain;
pub use kept::ParametricDomain;
pub use prepared::FacePrepared;
pub use prepared::PreparedGeometry;
pub use queries::FaceError;
pub use queries::PlaneFrame;
pub use query::FaceQuery;
pub(crate) use query::FaceRow;
