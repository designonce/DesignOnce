/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face's domain: its loops closed inside one period of its parameters,
//! each coedge with its pcurve, and the coedges along the limits of the parameters where no edge
//! runs. Store-free: edges and vertices are named by the caller's own identifiers.

pub(in crate::geometry) mod bindings;
pub(in crate::geometry) mod build;
mod close;
mod face;
mod ids;
pub(in crate::geometry) mod inputs;
mod integrate;
mod leaves;
mod query;
mod shape;

pub use build::DomainEdge;
pub use build::DomainOptions;
pub use build::DomainReport;
pub use build::face_domain;
pub use close::Open;
pub use close::close;
pub(in crate::geometry) use face::BoundaryStrip;
pub use face::EnclosedMeasure;
pub(in crate::geometry) use face::FaceFlux;
pub use face::FaceMeasure;
pub(in crate::geometry) use face::GOLDEN_STEPS;
pub use face::Interior;
pub use face::Location;
pub use face::MEASURE_AGREEMENT;
pub use face::Placement;
pub use face::area;
pub use face::centre;
pub(in crate::geometry) use face::close_to_edges;
pub use face::extent_along;
pub(in crate::geometry) use face::golden_minimum;
pub use face::measure;
pub(in crate::geometry) use face::measure_turned;
pub(in crate::geometry) use face::normal_extent_along;
pub(in crate::geometry) use face::pcurve_range_box;
pub use face::tight_face_bounds;
use golf_spaces::Vector2;
pub(crate) use inputs::facet_rim_params;
pub use leaves::FaceLeafParts;
pub use leaves::FaceLeaves;
pub use leaves::face_bounds;
pub use leaves::face_leaves;
pub use query::LoopCrossing;
pub use shape::Curvature;
pub(in crate::geometry) use shape::Forms;
pub(in crate::geometry) use shape::NoForms;
pub use shape::angular_range;
pub use shape::curvature;
pub(in crate::geometry) use shape::radial_range;
pub(in crate::geometry) use shape::turns_through;
pub(in crate::geometry) use shape::u_per_radian;

use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::Pcurve;
use crate::geometry::Umm;

/// The caller's identifier for an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EdgeId(pub u64);

/// The caller's identifier for a vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VertexId(pub u64);

/// A limit of a face's parameters that a coedge runs along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    /// Where the parameters wrap round. Parameter `axis` is constant along it, at `at`.
    Period {
        /// The parameter that is constant along the limit: 0 for `u`, 1 for `v`.
        axis: usize,
        /// The value of that parameter along the limit.
        at: f64,
    },
    /// Where the surface collapses to a point, as at a pole or an apex. Parameter `axis` is
    /// constant along it, at `at`, so a sphere's two poles on one axis differ.
    Singularity {
        /// The parameter that is constant along the limit: 0 for `u`, 1 for `v`.
        axis: usize,
        /// The value of that parameter along the limit.
        at: f64,
    },
}

impl Limit {
    /// The parameter that is constant along the limit: 0 for `u`, 1 for `v`.
    pub fn axis(&self) -> usize {
        match *self {
            Limit::Period { axis, .. } | Limit::Singularity { axis, .. } => axis,
        }
    }
}

/// What a [`DomainCoedge`] runs along: an edge of the face, or a [`Limit`] of its parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CoedgeKind {
    /// All or part of an edge.
    Edge {
        /// The caller's identifier for the edge.
        edge: EdgeId,
        /// Whether the loop runs along the edge from its end to its start.
        reversed: bool,
        /// The part of the edge the loop uses, in increasing `u`, or `None` for all of it.
        range: Option<(Umm, Umm)>,
    },
    /// No edge: its pcurve is a line along the limit, which the loop runs from its start to its
    /// end.
    Limit(Limit),
}

/// Where a coedge starts in its face's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DomainCovertex {
    /// The point in the face's parameters, a [`UVmm`](crate::geometry::UVmm) value.
    pub uv: Vector2,
    /// `None` where coedges meet away from a vertex: where an edge crosses a limit, or at a corner
    /// of the limits.
    pub vertex: Option<VertexId>,
}

/// One coedge of a [`DomainLoop`]: what it runs along, its pcurve and where it starts.
#[derive(Clone, Debug)]
pub struct DomainCoedge {
    /// Whether the coedge runs along an edge or a limit of the parameters.
    pub kind: CoedgeKind,
    /// For an edge, shares the edge's `u`.
    pub pcurve: Pcurve,
    /// Where the coedge starts, the way the loop runs.
    pub start: DomainCovertex,
}

impl DomainCoedge {
    /// The `u` the loop runs along the pcurve from, and to.
    pub fn ends(&self) -> (Umm, Umm) {
        let domain = self.pcurve.domain();
        match self.kind {
            CoedgeKind::Edge {
                reversed, range, ..
            } => {
                let (from, to) = range.unwrap_or(domain);
                match reversed {
                    true => (to, from),
                    false => (from, to),
                }
            }
            CoedgeKind::Limit(_) => domain,
        }
    }

    /// The edge the coedge runs along; `None` along a limit.
    pub fn edge(&self) -> Option<EdgeId> {
        match self.kind {
            CoedgeKind::Edge { edge, .. } => Some(edge),
            CoedgeKind::Limit(_) => None,
        }
    }

    /// The length in the parameters of the pcurve between [`Self::ends`]: exact for lines and arcs,
    /// whose `u` is their length, and otherwise integrated by a Gauss–Legendre rule over each of
    /// 16 equal parts of the range.
    pub fn length(&self) -> f64 {
        let (from, to) = self.ends();
        let (lo, hi) = (from.0.min(to.0), from.0.max(to.0));
        if let Curve::Line(_) | Curve::Circle(_) = self.pcurve.curve() {
            return hi - lo;
        }
        static RULE: std::sync::OnceLock<golf_spaces::quadrature::GaussLegendre> =
            std::sync::OnceLock::new();
        let rule = RULE.get_or_init(|| golf_spaces::quadrature::GaussLegendre::new(LENGTH_RULE));
        let piece = (hi - lo) / LENGTH_PIECES as f64;
        (0..LENGTH_PIECES)
            .map(|k| {
                let a = lo + piece * k as f64;
                rule.integrate(a, a + piece, |u| self.pcurve.tangent(Umm(u)).length())
            })
            .sum()
    }
}

/// Equal parts of a coedge's range its length is integrated over.
const LENGTH_PIECES: usize = 16;
/// The degree of the Gauss–Legendre rule each part of a coedge's range is integrated by.
const LENGTH_RULE: std::num::NonZeroUsize = match std::num::NonZeroUsize::new(8) {
    Some(degree) => degree,
    None => std::num::NonZeroUsize::MIN,
};

/// Whether a closed loop bounds its face from outside or inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopKind {
    /// The loop bounds the face from outside.
    Outer,
    /// The loop bounds a hole in the face.
    Inner,
}

/// A cycle of coedges, each ending where the next starts.
#[derive(Clone, Debug)]
pub struct DomainLoop {
    /// Whether the loop bounds the face from outside or inside.
    pub kind: LoopKind,
    /// The coedges in the order the loop runs.
    pub coedges: Vec<DomainCoedge>,
}

impl AsRef<[DomainCoedge]> for DomainLoop {
    fn as_ref(&self) -> &[DomainCoedge] {
        &self.coedges
    }
}

/// A face's loops, closed inside one period of its parameters.
#[derive(Clone, Debug, Default)]
pub struct Domain {
    loops: Vec<DomainLoop>,
    /// The lowest and highest corners of the ends of the loops' leaves, made the first time they
    /// are needed.
    ends_box: std::sync::OnceLock<Option<(golf_spaces::Point2, golf_spaces::Point2)>>,
    /// The loops as leaves for locating points, made the first time they are needed.
    boundary: std::sync::OnceLock<Box<query::Boundary>>,
    /// A point inside, and the sizes near it, found the first time they are needed.
    interior: std::sync::OnceLock<Option<face::Interior>>,
}

/// The values a [`Domain`] has computed from its loops and keeps, as
/// [`Domain::snapshot_cache`] saves them for [`Domain::restore_cache`].
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct DomainCacheSnapshot {
    /// A hash of the loops the values were computed from.
    loops: u64,
    ends: Cached<Option<(Vector2, Vector2)>>,
    interior: Cached<Option<face::Interior>>,
    boundary: Option<Box<query::Boundary>>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum Cached<T> {
    Cold,
    Ready(T),
}

impl<T: Copy> Cached<T> {
    fn capture(cell: &std::sync::OnceLock<T>) -> Self {
        cell.get().copied().map_or(Self::Cold, Self::Ready)
    }

    fn restore(self) -> std::sync::OnceLock<T> {
        match self {
            Self::Cold => std::sync::OnceLock::new(),
            Self::Ready(value) => value.into(),
        }
    }
}

impl Domain {
    /// The values this domain has computed from its loops so far, to save.
    pub fn snapshot_cache(&self) -> DomainCacheSnapshot {
        DomainCacheSnapshot {
            loops: self.fingerprint(),
            ends: Cached::capture(&self.ends_box),
            interior: Cached::capture(&self.interior),
            boundary: self.boundary.get().cloned(),
        }
    }

    /// Replaces the values this domain has computed with `snapshot`, from
    /// [`Self::snapshot_cache`] on a domain with the same loops.
    ///
    /// # Errors
    ///
    /// [`ContextError::Inconsistent`](crate::geometry::ContextError::Inconsistent), with the
    /// values left as they were, where the snapshot was taken from other loops: loops of other
    /// kinds, or coedges with other edges or starts.
    pub fn restore_cache(
        &mut self,
        snapshot: DomainCacheSnapshot,
    ) -> Result<(), crate::geometry::ContextError> {
        if snapshot.loops != self.fingerprint() {
            return Err(crate::geometry::ContextError::Inconsistent);
        }
        self.ends_box = snapshot.ends.restore();
        self.interior = snapshot.interior.restore();
        self.boundary = snapshot.boundary.map(Into::into).unwrap_or_default();
        Ok(())
    }

    /// A hash, the same on every target, of each loop's kind and each coedge's start and edge.
    fn fingerprint(&self) -> u64 {
        // FNV-1a over the words' little-endian bytes.
        let mix = |hash: u64, word: u64| {
            word.to_le_bytes().iter().fold(hash, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            })
        };
        self.loops.iter().fold(0xcbf2_9ce4_8422_2325, |hash, l| {
            let hash = mix(hash, u64::from(l.kind == LoopKind::Outer));
            let hash = mix(hash, l.coedges.len() as u64);
            l.coedges.iter().fold(hash, |hash, c| {
                let hash = mix(mix(hash, c.start.uv.x.to_bits()), c.start.uv.y.to_bits());
                match c.kind {
                    CoedgeKind::Edge { edge, reversed, .. } => {
                        mix(mix(hash, edge.0), u64::from(reversed))
                    }
                    CoedgeKind::Limit(_) => mix(hash, u64::MAX),
                }
            })
        })
    }
}

impl Domain {
    /// The domain with these loops, which are not checked.
    pub fn new(loops: Vec<DomainLoop>) -> Self {
        Self {
            loops,
            ends_box: std::sync::OnceLock::new(),
            boundary: std::sync::OnceLock::new(),
            interior: std::sync::OnceLock::new(),
        }
    }

    /// The loops, which do not change once the domain is made, so that what is kept from them
    /// stays right.
    pub fn loops(&self) -> &[DomainLoop] {
        &self.loops
    }

    /// The limits of the parameters the loops run along: where the face wraps round a period, and
    /// where it reaches a pole or an apex.
    pub fn limits(&self) -> impl Iterator<Item = Limit> + '_ {
        self.loops
            .iter()
            .flat_map(|l| &l.coedges)
            .filter_map(|c| match c.kind {
                CoedgeKind::Limit(limit) => Some(limit),
                CoedgeKind::Edge { .. } => None,
            })
    }

    /// Whether the face goes all the way round the period of parameter `axis`.
    pub fn wraps(&self, axis: usize) -> bool {
        self.limits()
            .any(|l| matches!(l, Limit::Period { axis: a, .. } if a == axis))
    }
}

/// One end of the range of a surface parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParameterEnd {
    /// The lowest value.
    Low,
    /// The highest value.
    High,
}

impl std::fmt::Display for ParameterEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ParameterEnd::Low => "low",
            ParameterEnd::High => "high",
        })
    }
}

/// Why a face's [`Domain`] cannot be made or read.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DomainError {
    /// Reading the face's records from the part failed; see
    /// [`AccessError`](crate::geometry::AccessError).
    #[error(transparent)]
    Access(#[from] crate::geometry::AccessError),
    /// A curve, pcurve or placement made for the domain is not valid; see [`GeometryError`].
    #[error(transparent)]
    Geometry(#[from] GeometryError),
    /// A pcurve could not be fitted to an edge's curve on the surface; see
    /// [`FitError`](crate::geometry::FitError).
    #[error(transparent)]
    Fit(crate::geometry::FitError),
    /// No coedge starts where the coedge ending at this vertex ends.
    #[error("the coedges after vertex {0:?} do not continue the loop")]
    Open(VertexId),
    /// A loop reaches a side of the parameters where the surface neither wraps round nor
    /// collapses to a point, so it cannot be closed along that side.
    #[error(
        "a loop leaves the face's parameters where it cannot be closed: beyond the {end} end of \
         parameter {axis}"
    )]
    Unbounded {
        /// The parameter the loop goes beyond: 0 for `u`, 1 for `v`.
        axis: usize,
        /// The end of that parameter's range the loop goes beyond.
        end: ParameterEnd,
    },
    /// A piece of a loop leaves the face's parameters, and no piece comes back in along any of
    /// their sides to continue it.
    #[error("a loop leaves the face's parameters and nothing continues it along their sides")]
    NoReturn,
    /// The face's area is zero, so it has no centre of area.
    #[error("the face has no area, so it has no centre")]
    NoArea,
    /// The face has no outer loop, and its surface's parameters have no bounds to make one from.
    #[error("the face has no outer loop, and its surface's parameters are not bounded")]
    NoOuterLoop,
    /// An inner loop is inside none of the outer loops. The value is the loop's place in the
    /// loops the face was given.
    #[error("inner loop {0} of the face is inside none of its outer loops")]
    LooseInner(usize),
    /// The pieces of the loops that meet the limits of the parameters do not join, one after
    /// another, into closed loops.
    #[error("the pieces of the loops cannot be joined into closed loops along the limits")]
    Unjoined,
    /// The edge has no pcurve on the face's surface and no curve of its own to fit one to.
    #[error("edge {0:?} has neither a pcurve nor a curve of its own to fit one to")]
    NoPcurve(EdgeId),
    /// An edge of a face on a mesh surface has a point that is not a point of the mesh.
    #[error("edge {0:?} of a mesh face does not run along the face's triangles' points")]
    OffMesh(EdgeId),
    /// The face's domain is a set of facets, but its surface is not a mesh.
    #[error("the face holds a domain of facets, but its surface is not a mesh")]
    FacetsOffMesh,
}

/// The value of `result`, `None` for any [`DomainError`] but
/// [`Access`](DomainError::Access), which is returned as the error.
///
/// # Errors
///
/// The [`AccessError`](crate::geometry::AccessError) a
/// [`DomainError::Access`] holds.
pub fn available_geometry<T>(
    result: Result<T, DomainError>,
) -> Result<Option<T>, crate::geometry::AccessError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(DomainError::Access(error)) => Err(error),
        Err(_) => Ok(None),
    }
}

pub use bindings::BoundDomain;
pub use bindings::BoundaryReplacements;
pub use bindings::DomainBindings;
pub use ids::edge_id;
pub use ids::edge_key;
pub use ids::vertex_id;
pub use ids::vertex_key;
