/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

pub use golf_slotmap::Key;

use crate::geometry::Edge;
use crate::geometry::Face;
use crate::geometry::PartKey;
use crate::geometry::Shell;
use crate::geometry::StoredCurve;
use crate::geometry::Surface;
use crate::geometry::Vertex;

/// A [key](crate::part#terms) for a [`Body`](crate::geometry::Body) record.
pub type BodyKey = Key<crate::geometry::Body>;
/// A [key](crate::part#terms) for a [`Sheet`](crate::geometry::Sheet) record.
pub type SheetKey = Key<crate::geometry::Sheet>;
/// A [key](crate::part#terms) for a [`Wireframe`](crate::geometry::Wireframe) record.
pub type WireframeKey = Key<crate::geometry::Wireframe>;
/// A [key](crate::part#terms) for a [`Vertex`] record.
pub type VertexKey = Key<Vertex>;
/// A [key](crate::part#terms) for an [`Edge`] record.
pub type EdgeKey = Key<Edge>;
/// A [key](crate::part#terms) for a [`Face`] record.
pub type FaceKey = Key<Face>;
/// A [key](crate::part#terms) for a [`Shell`] record.
pub type ShellKey = Key<Shell>;
/// A [key](crate::part#terms) for a [`StoredCurve`] record.
pub type CurveKey = Key<StoredCurve>;
/// A [key](crate::part#terms) for a [`Surface`] record.
pub type SurfaceKey = Key<Surface>;
/// A [key](crate::part#terms) for a [`Mark`](crate::geometry::Mark) record.
pub type MarkKey = Key<crate::geometry::Mark>;
/// A [key](crate::part#terms) for a [`Profile`](crate::geometry::Profile) record.
pub type ProfileKey = Key<crate::geometry::Profile>;
/// A [key](crate::part#terms) for a [`ThreadNote`](crate::geometry::ThreadNote) record.
pub type ThreadKey = Key<crate::geometry::ThreadNote>;
/// A [key](crate::part#terms) for a [`FaceNote`](crate::geometry::FaceNote) record.
pub type FaceNoteKey = Key<crate::geometry::FaceNote>;

/// A record found by a [`Key`] of the kind `Kind`.
pub trait Keyed {
    /// The record kind a [`Key`] names. Each record type in this crate is its own kind.
    type Kind;
}

/// The [key](crate::part#terms) of a record of any kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Entity {
    /// A [`Vertex`] record.
    Vertex(VertexKey),
    /// An [`Edge`] record.
    Edge(EdgeKey),
    /// A [`Face`] record.
    Face(FaceKey),
    /// A [`Shell`] record.
    Shell(ShellKey),
    /// A [`Body`](crate::geometry::Body) record.
    Body(BodyKey),
    /// A [`StoredCurve`] record.
    Curve(CurveKey),
    /// A [`Surface`] record.
    Surface(SurfaceKey),
    /// A [`Sheet`](crate::geometry::Sheet) record.
    Sheet(SheetKey),
    /// A [`Wireframe`](crate::geometry::Wireframe) record.
    Wireframe(WireframeKey),
    /// A [`Mark`](crate::geometry::Mark) record.
    Mark(MarkKey),
    /// A [`Profile`](crate::geometry::Profile) record.
    Profile(ProfileKey),
    /// A [`ThreadNote`](crate::geometry::ThreadNote) record.
    Thread(ThreadKey),
    /// A [`FaceNote`](crate::geometry::FaceNote) record.
    FaceNote(FaceNoteKey),
}

/// The record that holds a shell: a solid body, a sheet or a wireframe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    /// A solid [`Body`](crate::geometry::Body).
    Body(BodyKey),
    /// A [`Sheet`](crate::geometry::Sheet) of faces with no inside.
    Sheet(SheetKey),
    /// A [`Wireframe`](crate::geometry::Wireframe) of edges or one point.
    Wireframe(WireframeKey),
}

impl Owner {
    /// The body's key, or `None` when the owner is not a body.
    pub fn body(self) -> Option<BodyKey> {
        match self {
            Self::Body(key) => Some(key),
            _ => None,
        }
    }

    /// The sheet's key, or `None` when the owner is not a sheet.
    pub fn sheet(self) -> Option<SheetKey> {
        match self {
            Self::Sheet(key) => Some(key),
            _ => None,
        }
    }

    /// The wireframe's key, or `None` when the owner is not a wireframe.
    pub fn wireframe(self) -> Option<WireframeKey> {
        match self {
            Self::Wireframe(key) => Some(key),
            _ => None,
        }
    }
}

impl From<Owner> for Entity {
    fn from(owner: Owner) -> Self {
        match owner {
            Owner::Body(key) => Self::Body(key),
            Owner::Sheet(key) => Self::Sheet(key),
            Owner::Wireframe(key) => Self::Wireframe(key),
        }
    }
}

impl From<BodyKey> for Owner {
    fn from(key: BodyKey) -> Self {
        Self::Body(key)
    }
}

impl From<SheetKey> for Owner {
    fn from(key: SheetKey) -> Self {
        Self::Sheet(key)
    }
}

impl From<WireframeKey> for Owner {
    fn from(key: WireframeKey) -> Self {
        Self::Wireframe(key)
    }
}

impl Entity {
    /// The owner this entity names, for a body, sheet or wireframe.
    pub fn owner(self) -> Option<Owner> {
        match self {
            Self::Body(key) => Some(Owner::Body(key)),
            Self::Sheet(key) => Some(Owner::Sheet(key)),
            Self::Wireframe(key) => Some(Owner::Wireframe(key)),
            _ => None,
        }
    }
}

/// A part version and one thing selected in it. Ordered by part, then by key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity<K> {
    /// The part version.
    pub part: PartKey,
    /// The key of the selected record in that version.
    pub key: K,
}

impl Keyed for Vertex {
    type Kind = Vertex;
}

impl Keyed for Edge {
    type Kind = Edge;
}

impl Keyed for Face {
    type Kind = Face;
}

impl Keyed for Shell {
    type Kind = Shell;
}

impl Keyed for StoredCurve {
    type Kind = StoredCurve;
}

impl Keyed for Surface {
    type Kind = Surface;
}

impl Keyed for crate::geometry::Mark {
    type Kind = crate::geometry::Mark;
}

impl Keyed for crate::geometry::Profile {
    type Kind = crate::geometry::Profile;
}

impl Keyed for crate::geometry::ThreadNote {
    type Kind = crate::geometry::ThreadNote;
}

impl Keyed for crate::geometry::FaceNote {
    type Kind = crate::geometry::FaceNote;
}
