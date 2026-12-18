/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use crate::geometry::EdgeKey;
use crate::geometry::Pcurve;

/// A colour in sRGB, each channel from 0 to 1, and its opacity from 0, clear, to 1, opaque, where
/// one was given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    /// The red channel, from 0 to 1.
    pub red: f32,
    /// The green channel, from 0 to 1.
    pub green: f32,
    /// The blue channel, from 0 to 1.
    pub blue: f32,
    /// The opacity, from 0 to 1, or `None` when none was given.
    pub alpha: Option<f32>,
}

/// A value that names an edge: an [`EdgeKey`] or an [`EdgeHandle`](crate::geometry::EdgeHandle).
pub trait EdgeIdentity {
    /// The key of the edge.
    fn edge_key(&self) -> EdgeKey;
}
impl EdgeIdentity for EdgeKey {
    fn edge_key(&self) -> EdgeKey {
        *self
    }
}
impl EdgeIdentity for crate::geometry::EdgeHandle {
    fn edge_key(&self) -> EdgeKey {
        self.key
    }
}

/// One use of an edge by a face's loop.
#[derive(Clone, Debug)]
///
/// `L` is how the coedge names its edge: an [`EdgeKey`] in a face record, or an
/// [`EdgeHandle`](crate::geometry::EdgeHandle) where the edge record is needed.
pub struct Coedge<L = EdgeKey> {
    /// The edge.
    pub edge: L,
    /// Whether the loop runs along the edge from its end to its start.
    pub reversed: bool,
    /// The pcurve on the face's surface, sharing the edge's curve's `u`, when the edit that made
    /// the face gave one.
    pub pcurve: Option<Arc<Pcurve>>,
}

impl<L> Coedge<L> {
    /// A use of `edge` with no pcurve.
    pub fn new(edge: L, reversed: bool) -> Self {
        Self {
            edge,
            reversed,
            pcurve: None,
        }
    }

    /// With `pcurve`.
    pub fn with_pcurve(mut self, pcurve: Option<Arc<Pcurve>>) -> Self {
        self.set_pcurve(pcurve);
        self
    }

    /// Sets the pcurve, as [`with_pcurve`](Self::with_pcurve) does, in place.
    pub fn set_pcurve(&mut self, pcurve: Option<Arc<Pcurve>>) {
        self.pcurve = pcurve;
    }

    /// The same use run the other way along the edge, keeping its pcurve.
    pub fn flipped(mut self) -> Self {
        self.reversed = !self.reversed;
        self
    }

    /// The same use and pcurve, of `edge`, leaving this coedge as it is.
    pub fn for_edge<M>(&self, edge: M) -> Coedge<M> {
        Coedge {
            edge,
            reversed: self.reversed,
            pcurve: self.pcurve.clone(),
        }
    }

    /// The same use and pcurve, of `edge`.
    pub fn with_edge<M>(self, edge: M) -> Coedge<M> {
        Coedge {
            edge,
            reversed: self.reversed,
            pcurve: self.pcurve,
        }
    }
}

impl<L: EdgeIdentity> Coedge<L> {
    /// The key of the coedge's edge.
    pub fn edge_key(&self) -> EdgeKey {
        self.edge.edge_key()
    }
}

impl Coedge<crate::geometry::EdgeHandle> {
    /// The same use and pcurve, naming the edge by its key.
    pub fn without_handle(&self) -> Coedge {
        self.clone().with_edge(self.edge.key)
    }

    /// The vertex where the loop enters the edge.
    pub fn start(&self) -> &Vertex {
        &self.edge.ends[usize::from(self.reversed)]
    }

    /// The vertex where the loop leaves the edge.
    pub fn end(&self) -> &Vertex {
        &self.edge.ends[usize::from(!self.reversed)]
    }
}

mod body;
mod edge;
pub(in crate::geometry) mod face;
mod face_note;
mod mark;
pub mod precision;
mod profile;
mod sheet;
mod shell;
mod stored_curve;
mod thread;
mod vertex;

pub use body::Body;
pub use edge::Edge;
pub use edge::EdgeBounds;
pub use face::DomainRef;
pub use face::Face;
pub use face::FaceDomain;
pub use face::FaceError;
pub use face::FaceGeometry;
pub use face::FacePrepared;
pub use face::FaceQuery;
pub(crate) use face::FaceRow;
pub(crate) use face::FaceValues;
pub use face::FacetDomain;
pub use face::ParametricDomain;
pub use face::PlaneFrame;
pub use face::PreparedGeometry;
pub use face::TrimPrecision;
pub use face::enclosure_rounding;
pub use face_note::FaceNote;
pub use face_note::FaceNoteKind;
pub use mark::Mark;
pub use profile::Profile;
pub use profile::ProfileCurve;
pub use profile::ProfileKind;
pub use profile::ProfileWire;
pub use sheet::Sheet;
pub use sheet::Wireframe;
pub use shell::Shell;
pub use shell::ShellContents;
pub use shell::ShellKind;
pub use shell::ShellRecords;
pub use shell::closed_by_face_uses;
pub use shell::coedge_uses;
pub use stored_curve::StoredCurve;
pub use thread::ThreadBound;
pub use thread::ThreadEnd;
pub use thread::ThreadNote;
pub use vertex::Vertex;
