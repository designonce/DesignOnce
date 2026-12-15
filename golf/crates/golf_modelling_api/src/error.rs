/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::fmt;
use core::str::FromStr;
use std::sync::Arc;

use golf_core::geometry::DomainError;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Key;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::ShellKey;
use golf_core::part::TrackingError;
use golf_core::part::VertexKey;
use golf_ops::OpError;
use golf_sketch::SketchError;
use golf_surfacing::SurfacingError;

/// The result of an operation of this crate: its value, or a [`ModelError`].
pub type Result<T, E = ModelError> = core::result::Result<T, E>;

/// Why an operation gave no result, and the entities that caused it.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{operation}: {message}")]
pub struct ModelError {
    /// What kind of failure this is.
    pub kind: ErrorKind,
    /// The operation that failed, such as `"fillet"`.
    pub operation: &'static str,
    /// What went wrong, in words.
    pub message: String,
    /// The entities the error is about: those the kernel names, or else those the operation was
    /// given. A face of another operand is not named.
    pub entities: Vec<EntityId>,
    /// Where [`kind`](Self::kind) is [`Opened`](ErrorKind::Opened), the whole result as an
    /// independent part, with each open body turned into sheets; `None` for every other kind.
    pub opened: Option<Arc<crate::Opened>>,
}

/// What kind of failure a [`ModelError`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// An argument the operation never accepts, such as a negative radius.
    InvalidArgument,
    /// An input the kernel does not handle yet.
    Unsupported,
    /// The kernel tried and its result failed the checks every result gets.
    Failed,
    /// Entities of another part than the one operated on, or of more than one part.
    WrongPart,
    /// An id the part has no entity for.
    NotFound,
    /// A file that could not be read or written.
    Io,
    /// A handle that names several entities of the part, after an edit split its entity, where
    /// the operation takes one.
    Ambiguous,
    /// A handle whose entity an edit could not follow.
    Untracked,
    /// The result would leave a body open. The error holds the result with each such body as
    /// sheets; the part operated on is unchanged.
    Opened,
    /// A change file is from a part version the model does not have. Load the full model.
    WrongBase,
    /// A change file alters which owners make up a part the model places body by body. Load the
    /// full model.
    RefreshRequired,
    /// A requested feature check was disabled or could not run.
    FeatureUnavailable,
}

impl ModelError {
    pub(crate) fn face(operation: &'static str, error: golf_core::geometry::FaceError) -> Self {
        use golf_core::geometry::FaceError;
        match error {
            FaceError::Access(error) => crate::topology::failed("face", error),
            FaceError::Domain(error) => crate::topology::failed(operation, error),
            FaceError::BoundingBox(error) => crate::topology::failed("bounding_box", error),
            FaceError::Project(error) => crate::topology::failed(operation, format!("{error:?}")),
            FaceError::NoNormal => {
                crate::topology::failed("normal_at", "the surface has no normal there")
            }
            FaceError::Geometry(error) => Self::geometry(error),
        }
    }

    pub(crate) fn space_curve(error: golf_core::geometry::SpaceCurveError) -> Self {
        match error {
            golf_core::geometry::SpaceCurveError::Access(error) => {
                Self::new(ErrorKind::Failed, "curve", error.to_string())
            }
            golf_core::geometry::SpaceCurveError::NoTangent => {
                crate::topology::failed("tangent_at", "the curve has no tangent there")
            }
            golf_core::geometry::SpaceCurveError::NotTurning => {
                crate::topology::failed("axis", "the arc does not turn")
            }
            golf_core::geometry::SpaceCurveError::Geometry(error) => Self::geometry(error),
        }
    }

    /// An error of `kind` from `operation` with `message`, naming no entities.
    pub fn new(kind: ErrorKind, operation: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            operation,
            message: message.into(),
            entities: Vec::new(),
            opened: None,
        }
    }

    pub(crate) fn invalid(operation: &'static str, message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidArgument, operation, message)
    }

    pub(crate) fn unsupported(operation: &'static str, what: &str) -> Self {
        Self::new(
            ErrorKind::Unsupported,
            operation,
            format!("{what} is not supported yet"),
        )
    }

    /// A geometry error outside any operation: a zero or parallel axis is an invalid argument.
    pub fn geometry(error: GeometryError) -> Self {
        let kind = match error {
            GeometryError::ZeroAxis | GeometryError::ParallelAxes => ErrorKind::InvalidArgument,
            _ => geometry_kind(&error),
        };
        Self::new(kind, "geometry", error.to_string())
    }

    /// The error as one of `operation`, which called the operation that failed.
    pub(crate) fn during(self, operation: &'static str) -> Self {
        Self { operation, ..self }
    }

    pub(crate) fn with_entities(mut self, entities: impl IntoIterator<Item = EntityId>) -> Self {
        self.entities.extend(entities);
        self
    }

    /// The kernel's error from `operation`, naming the entities it names, or else `inputs`.
    pub(crate) fn kernel(operation: &'static str, error: OpError, inputs: &[EntityId]) -> Self {
        let (kind, named) = kind_and_named(&error);
        let entities = match named.is_empty() {
            true => inputs.to_vec(),
            false => named,
        };
        let refused = Self::new(kind, operation, error.to_string()).with_entities(entities);
        match opened(error).map(crate::Opened::of) {
            None => refused,
            Some(Ok(opened)) => Self {
                opened: Some(Arc::new(opened)),
                ..refused
            },
            Some(Err(unread)) => Self {
                kind: ErrorKind::Failed,
                message: format!(
                    "{}; its result could not be read: {unread}",
                    refused.message
                ),
                ..refused
            },
        }
    }
}

/// The kind of a kernel error under any context, and the entities it names where it has none.
fn kind_and_named(error: &OpError) -> (ErrorKind, Vec<EntityId>) {
    match error {
        OpError::Context { source, .. } => (kind_and_named(source).0, Vec::new()),
        OpError::Invalid(_) | OpError::Tolerance(_) => (ErrorKind::InvalidArgument, Vec::new()),
        OpError::Unsupported(_) => (ErrorKind::Unsupported, Vec::new()),
        OpError::InvalidResult(issues) => (
            ErrorKind::Failed,
            issues.iter().flat_map(issue_entities).collect(),
        ),
        OpError::FaceNotMoved(face, geometry) => {
            (geometry_kind(geometry), vec![EntityId::from(*face)])
        }
        OpError::CrossingLoops(face) => (ErrorKind::Failed, vec![EntityId::from(*face)]),
        // A face of another operand is not an entity of the part operated on.
        OpError::OpenRegion(operand, face) => (
            ErrorKind::Failed,
            match operand {
                0 => vec![EntityId::from(*face)],
                _ => Vec::new(),
            },
        ),
        OpError::InsideOut(shell) => (ErrorKind::Failed, vec![EntityId::from(*shell)]),
        OpError::EmptyResult | OpError::NotPositive(_) => (ErrorKind::Failed, Vec::new()),
        OpError::Tracking(
            TrackingError::ForeignPart { .. } | TrackingError::NotInherited { .. },
        ) => (ErrorKind::WrongPart, Vec::new()),
        OpError::Tracking(TrackingError::Unresolved { .. }) => (ErrorKind::Untracked, Vec::new()),
        OpError::Tracking(TrackingError::Missing { .. }) => (ErrorKind::Failed, Vec::new()),
        // The sheets it names are records of the result it gives back, not of the part.
        OpError::Opened(_) => (ErrorKind::Opened, Vec::new()),
        OpError::Geometry(geometry)
        | OpError::Sketch(SketchError::Geometry(geometry))
        | OpError::Surfacing(SurfacingError::Geometry(geometry))
        | OpError::Domain(DomainError::Geometry(geometry)) => (geometry_kind(geometry), Vec::new()),
        OpError::Surfacing(SurfacingError::Unsupported(_)) => (ErrorKind::Unsupported, Vec::new()),
        OpError::Sketch(SketchError::CornerCurve(_)) => (ErrorKind::Unsupported, Vec::new()),
        OpError::Surfacing(SurfacingError::Invalid(_)) => (ErrorKind::InvalidArgument, Vec::new()),
        OpError::Operation(_)
        | OpError::Part(_)
        | OpError::Sketch(_)
        | OpError::Surfacing(_)
        | OpError::Domain(_)
        | OpError::Project(_) => (ErrorKind::Failed, Vec::new()),
    }
}

fn opened(error: OpError) -> Option<golf_ops::Opened> {
    match error {
        OpError::Opened(opened) => Some(*opened),
        OpError::Context { source, .. } => opened(*source),
        _ => None,
    }
}

fn geometry_kind(error: &GeometryError) -> ErrorKind {
    match error {
        GeometryError::UnsupportedCurve
        | GeometryError::UnsupportedOffset
        | GeometryError::UnsupportedSurface => ErrorKind::Unsupported,
        _ => ErrorKind::Failed,
    }
}

/// The entities a validation issue names.
pub(crate) fn issue_entities(issue: &golf_core::part::Issue) -> Vec<EntityId> {
    use golf_core::part::Issue;
    match *issue {
        Issue::ShellContainment {
            body,
            first,
            second,
        } => vec![body.into(), first.into(), second.into()],
        Issue::ShellOrientation { body, shell } | Issue::OpenBody { body, shell } => {
            vec![body.into(), shell.into()]
        }
        Issue::Adjacency { child, parent } => vec![child.into(), parent.into()],
        Issue::StaleEdgeHandle { edge } => vec![edge.into()],
        Issue::StaleFaceHandle { face } => vec![face.into()],
        Issue::StaleShellHandle { shell } => vec![shell.into()],
        Issue::ShellIndex { face } => vec![face.into()],
        Issue::NoCurve { edge, .. } | Issue::DeadEdgeIndex { edge } => vec![edge.into()],
        Issue::NoSurface { face, .. }
        | Issue::FaceCacheReferences { face }
        | Issue::PreparedRow { face } => vec![face.into()],
        Issue::NoSupportingSurface { .. } | Issue::CurveSupport { .. } => Vec::new(),
        Issue::VertexIndex { vertex } => vec![vertex.into()],
        Issue::NoVertex { edge, vertex } => vec![edge.into(), vertex.into()],
        Issue::NoEdge { face, edge } => vec![face.into(), edge.into()],
        Issue::Range { edge }
        | Issue::VertexOff { edge, .. }
        | Issue::Index { edge }
        | Issue::Unpaired { edge, .. }
        | Issue::SameWay { edge } => vec![edge.into()],
        Issue::Unjoined { face, .. } => vec![face.into()],
        Issue::NoFace { shell, face } => vec![shell.into(), face.into()],
        Issue::SheetShell { sheet, shell } | Issue::DisconnectedSheet { sheet, shell } => {
            vec![sheet.into(), shell.into()]
        }
        Issue::WireframeShell { wireframe, shell } => vec![wireframe.into(), shell.into()],
        Issue::MarkFace { face } => vec![face.into()],
        Issue::MarkOutside { face, mark } | Issue::MarkUnchecked { face, mark, .. } => {
            vec![face.into(), mark.into()]
        }
        Issue::MarksCross {
            face,
            first,
            second,
        } => vec![face.into(), first.into(), second.into()],
        Issue::MarkAlong { face, mark, edge } => vec![face.into(), mark.into(), edge.into()],
    }
}

/// What kind of entity an [`EntityId`] names.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum EntityKind {
    /// A vertex: a point where edges end.
    Vertex,
    /// An edge: a curve between vertices, used by faces or by a wire.
    Edge,
    /// A face: a bounded piece of a surface.
    Face,
    /// A shell: connected faces, a wire, or a lone point.
    Shell,
    /// A body: a solid, bounded by shells.
    Body,
    /// The curve under an edge.
    Curve,
    /// The surface under a face.
    Surface,
    /// A sheet: a shell of faces with no inside.
    Sheet,
    /// A wireframe: a wire or a lone point.
    Wireframe,
    /// A mark: a curve on a face that bounds nothing.
    Mark,
    /// A sketch: closed curves on a plane, kept with a part.
    Sketch,
    /// A chain: an open run of curves on a plane, kept with a part.
    Chain,
}

impl EntityKind {
    fn name(self) -> &'static str {
        match self {
            EntityKind::Vertex => "Vertex",
            EntityKind::Edge => "Edge",
            EntityKind::Face => "Face",
            EntityKind::Body => "Body",
            EntityKind::Shell => "Shell",
            EntityKind::Curve => "Curve",
            EntityKind::Surface => "Surface",
            EntityKind::Sheet => "Sheet",
            EntityKind::Wireframe => "Wireframe",
            EntityKind::Mark => "Mark",
            EntityKind::Sketch => "Sketch",
            EntityKind::Chain => "Chain",
        }
    }
}

/// An entity of a part, written as its kind and key, such as `Face(3v1)` or `Mark(2v1)`. The same
/// script gives the same ids on every run, and an operation keeps the ids of the entities it does
/// not change.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct EntityId {
    /// What kind of entity the id names.
    pub kind: EntityKind,
    /// The entity's slot in the part.
    pub index: u32,
    /// The slot's version, which changes when the slot is used again, so the id of a removed entity
    /// names no later one.
    pub version: u32,
}

impl EntityId {
    pub(crate) fn of<T>(kind: EntityKind, key: Key<T>) -> Self {
        Self {
            kind,
            index: key.index(),
            version: key.version(),
        }
    }

    /// The key the id names, or `None` when it is of another kind. The kernel's keys have odd
    /// versions, so an id with an even version names no key.
    pub(crate) fn key<T>(&self, kind: EntityKind) -> Option<Key<T>> {
        (self.kind == kind && self.version % 2 == 1)
            .then(|| Key::from_parts(self.index, self.version))
            .flatten()
    }
}

impl From<VertexKey> for EntityId {
    fn from(key: VertexKey) -> Self {
        Self::of(EntityKind::Vertex, key)
    }
}

impl From<EdgeKey> for EntityId {
    fn from(key: EdgeKey) -> Self {
        Self::of(EntityKind::Edge, key)
    }
}

impl From<FaceKey> for EntityId {
    fn from(key: FaceKey) -> Self {
        Self::of(EntityKind::Face, key)
    }
}

impl From<golf_core::part::BodyKey> for EntityId {
    fn from(key: golf_core::part::BodyKey) -> Self {
        Self::of(EntityKind::Body, key)
    }
}

impl From<ShellKey> for EntityId {
    fn from(key: ShellKey) -> Self {
        Self::of(EntityKind::Shell, key)
    }
}

impl From<golf_core::part::SheetKey> for EntityId {
    fn from(key: golf_core::part::SheetKey) -> Self {
        Self::of(EntityKind::Sheet, key)
    }
}

impl From<golf_core::part::MarkKey> for EntityId {
    fn from(key: golf_core::part::MarkKey) -> Self {
        Self::of(EntityKind::Mark, key)
    }
}

impl From<golf_core::part::WireframeKey> for EntityId {
    fn from(key: golf_core::part::WireframeKey) -> Self {
        Self::of(EntityKind::Wireframe, key)
    }
}

impl From<Entity> for EntityId {
    fn from(entity: Entity) -> Self {
        match entity {
            Entity::Vertex(k) => k.into(),
            Entity::Edge(k) => k.into(),
            Entity::Face(k) => k.into(),
            Entity::Body(k) => k.into(),
            Entity::Shell(k) => k.into(),
            Entity::Curve(k) => Self::of(EntityKind::Curve, k),
            Entity::Surface(k) => Self::of(EntityKind::Surface, k),
            Entity::Sheet(k) => Self::of(EntityKind::Sheet, k),
            Entity::Wireframe(k) => Self::of(EntityKind::Wireframe, k),
            Entity::Mark(k) => Self::of(EntityKind::Mark, k),
            // The kernel does not say which; a chain's handle gives its own id.
            Entity::Profile(k) => Self::of(EntityKind::Sketch, k),
        }
    }
}

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({}v{})", self.kind.name(), self.index, self.version)
    }
}

/// An entity's identity in its part's history, written as `Face#3@` and the history's key. An
/// [`EntityId`] names a record of one version; this names the entity as edits that continue it,
/// such as a move, a mirror or a colour change, keep it. A split or merge gives the pieces new
/// identities. A fork, and each load of a saved part, is a history of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StableEntityId {
    /// The history that gave the identity out.
    pub history: golf_core::part::PartStreamKey,
    /// What kind of entity it names.
    pub kind: EntityKind,
    /// Its number, unique for its kind in the history.
    pub number: u64,
}

impl fmt::Display for StableEntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}@{}", self.kind.name(), self.number, self.history)
    }
}

/// The text that [`EntityId`]'s [`FromStr`] could not read as an id, such as `Face(3v1)`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not an entity id such as Face(3v1)")]
pub struct ParseEntityIdError(String);

impl FromStr for EntityId {
    type Err = ParseEntityIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let error = || ParseEntityIdError(s.to_owned());
        let (name, rest) = s.split_once('(').ok_or_else(error)?;
        let (index, version) = rest
            .strip_suffix(')')
            .and_then(|key| key.split_once('v'))
            .ok_or_else(error)?;
        let kind = [
            EntityKind::Vertex,
            EntityKind::Edge,
            EntityKind::Face,
            EntityKind::Body,
            EntityKind::Shell,
            EntityKind::Curve,
            EntityKind::Surface,
            EntityKind::Sheet,
            EntityKind::Wireframe,
            EntityKind::Mark,
            EntityKind::Sketch,
            EntityKind::Chain,
        ]
        .into_iter()
        .find(|k| k.name() == name)
        .ok_or_else(error)?;
        Ok(Self {
            kind,
            index: index.parse().map_err(|_| error())?,
            version: version.parse().map_err(|_| error())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_written_as_the_kernel_writes_its_key() {
        let mut keys = golf_core::geometry::SlotMap::<golf_core::geometry::Face, ()>::new();
        let _ = keys.insert(());
        let key = keys.insert(());
        let id = EntityId::from(key);
        assert_eq!(id.to_string(), format!("Face({key})"));
        assert_eq!(id.to_string().parse::<EntityId>(), Ok(id));
        assert_eq!(
            id.key::<golf_core::geometry::Face>(EntityKind::Face),
            Some(key)
        );
        assert_eq!(id.key::<golf_core::geometry::Edge>(EntityKind::Edge), None);
        let even = EntityId {
            version: id.version + 1,
            ..id
        };
        assert_eq!(
            even.key::<golf_core::geometry::Face>(EntityKind::Face),
            None
        );
    }

    #[test]
    fn a_kernel_error_names_the_entities_of_the_part_operated_on() {
        let face = golf_core::geometry::SlotMap::<golf_core::geometry::Face, ()>::new().insert(());
        let shell =
            golf_core::geometry::SlotMap::<golf_core::geometry::Shell, ()>::new().insert(());
        let input = EntityId::from(
            golf_core::geometry::SlotMap::<golf_core::geometry::Edge, ()>::new().insert(()),
        );
        let named = |error| ModelError::kernel("fuse", error, &[input]).entities;
        assert_eq!(named(OpError::OpenRegion(0, face)), vec![face.into()]);
        assert_eq!(named(OpError::OpenRegion(1, face)), vec![input]);
        assert_eq!(named(OpError::InsideOut(shell)), vec![shell.into()]);
        assert_eq!(
            named(OpError::FaceNotMoved(face, GeometryError::SurfaceDomain)),
            vec![face.into()]
        );
        assert_eq!(named(OpError::EmptyResult), vec![input]);
    }

    #[test]
    fn candidate_diagnostics_keep_their_context_instead_of_selecting_input_entities() {
        let part = golf_ops::cuboid(1., 1., 1.).expect("the box constructs").0;
        let face = part.faces().next().expect("the box has faces").0;
        let input = EntityId::from(part.edges().next().expect("the box has edges").0);
        let error = ModelError::kernel(
            "offset",
            OpError::Context {
                part: part.key(),
                source: Box::new(OpError::FaceNotMoved(
                    face,
                    GeometryError::UnsupportedOffset,
                )),
            },
            &[input],
        );
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(error.entities, vec![input]);
        assert_eq!(
            error.message,
            format!(
                "part {}: {}",
                part.key(),
                OpError::FaceNotMoved(face, GeometryError::UnsupportedOffset)
            )
        );
    }

    #[test]
    fn a_kernel_error_has_the_kind_of_its_cause() {
        let kind = |error| ModelError::kernel("sweep", error, &[]).kind;
        let face = golf_core::geometry::SlotMap::<golf_core::geometry::Face, ()>::new().insert(());
        let unsupported = GeometryError::UnsupportedCurve;
        for error in [
            OpError::Geometry(unsupported.clone()),
            OpError::FaceNotMoved(face, GeometryError::UnsupportedOffset),
            OpError::Geometry(GeometryError::UnsupportedOffset),
            OpError::Sketch(SketchError::Geometry(unsupported.clone())),
            OpError::Surfacing(SurfacingError::Geometry(unsupported.clone())),
            OpError::Domain(DomainError::Geometry(unsupported)),
            OpError::Surfacing(SurfacingError::Unsupported(
                golf_surfacing::UnsupportedInput::PathCorner,
            )),
            OpError::Sketch(SketchError::CornerCurve(golf_spaces::Point2::ZERO)),
            OpError::Unsupported("a path with a corner"),
        ] {
            assert_eq!(kind(error.clone()), ErrorKind::Unsupported, "{error:?}");
        }
        for error in [
            OpError::Surfacing(SurfacingError::Invalid(
                golf_surfacing::InvalidInput::PathGap,
            )),
            OpError::Invalid("a zero gap"),
        ] {
            assert_eq!(kind(error.clone()), ErrorKind::InvalidArgument, "{error:?}");
        }
        for error in [
            OpError::Geometry(GeometryError::Collinear),
            OpError::FaceNotMoved(face, GeometryError::SurfaceDomain),
            OpError::Surfacing(SurfacingError::Geometry(GeometryError::UndefinedFrame)),
            OpError::Surfacing(SurfacingError::SeparationUnsettled),
            OpError::Sketch(SketchError::Crossing),
            OpError::NotPositive(-1.),
        ] {
            assert_eq!(kind(error.clone()), ErrorKind::Failed, "{error:?}");
        }
    }

    #[test]
    fn text_that_is_not_an_id_is_refused() {
        for text in [
            "Face",
            "Face(3)",
            "Face(3v)",
            "Loop(3v1)",
            "Face(3v1",
            "Face(av1)",
        ] {
            assert!(text.parse::<EntityId>().is_err(), "{text}");
        }
    }
}
