/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::VERSION;

/// Why writing, reading or applying a transfer file failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The tracking numbers do not match the definition rows.
    #[error("invalid transfer definition identities")]
    Identity,
    /// A placement in the file or the assembly is not a rigid placement
    /// ([`PlacementError`](golf_spaces::PlacementError)).
    #[error(transparent)]
    Placement(#[from] golf_spaces::PlacementError),
    /// The kernel refused to build or read the assembly
    /// ([`AssemblyError`](golf_core::part::AssemblyError)).
    #[error(transparent)]
    Assembly(#[from] golf_core::part::AssemblyError),
    /// The kernel refused to read or rebuild a part
    /// ([`OperationError`](golf_core::part::OperationError)), such as a part that is not
    /// committed when it is written.
    #[error(transparent)]
    Operation(#[from] golf_core::part::OperationError),
    /// The owners that make up a part could not be found
    /// ([`TrackingError`](golf_core::part::TrackingError)).
    #[error(transparent)]
    Tracking(#[from] golf_core::part::TrackingError),
    /// A record refers to a table index past the end of its table.
    #[error("invalid reference {index} into the {table} table of length {len}")]
    Reference {
        /// The table the index is into.
        table: Table,
        /// The index.
        index: u32,
        /// The table's length.
        len: usize,
    },
    /// The file is of an older version, from 2 to one below [`VERSION`]: run the script again
    /// with the current tool.
    #[error(
        "transfer version {0} came from an older golf-live; \
         rerun the script or re-export the model with the current tool"
    )]
    OlderVersion(u16),
    /// The file is of a version this reader does not read, other than an older one.
    #[error("unsupported transfer version {0}; this reader reads version {VERSION}")]
    Version(u16),
    /// The bytes do not start with the header `GOLFTRNS`.
    #[error("invalid transfer: not a transfer file")]
    NotTransferFile,
    /// Bytes follow the file's MessagePack value.
    #[error("invalid transfer: bytes after the end of the file")]
    TrailingBytes,
    /// A number in a record is outside the values the format allows.
    #[error("invalid transfer: {0}")]
    Value(#[from] ValueError),
    /// A part's tables do not make a valid part.
    #[error("invalid transfer: {0}")]
    Records(#[from] RecordError),
    /// The assembly tree, its layout, its leaf ids or its script uses break a rule of the format.
    #[error("invalid transfer: {0}")]
    Tree(#[from] TreeError),
    /// A change does not fit the model it is applied to, or its rows do not agree.
    #[error("invalid transfer: {0}")]
    Change(#[from] ChangeError),
    /// A split index or part file breaks a rule of the split format, or cannot be joined.
    #[error("invalid transfer: {0}")]
    Split(#[from] SplitError),
    /// A part holds geometry the format cannot write.
    #[error("unsupported geometry: {0}")]
    Unsupported(#[from] Unsupported),
    /// The kernel refused a curve or surface read from the file, among them a NURBS whose knots,
    /// weights or control points are not valid
    /// ([`GeometryError`](golf_core::geometry::GeometryError)).
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// A face's extent along a thread's axis could not be found
    /// ([`FaceError`](golf_core::geometry::FaceError)).
    #[error(transparent)]
    Face(#[from] golf_core::geometry::FaceError),
    /// golf does not list a thread's designation, or refuses a number, class or allowance of its
    /// spec ([`ThreadError`](golf_threads::ThreadError)).
    #[error("invalid transfer: {0}")]
    Thread(#[from] golf_threads::ThreadError),
    /// A mesh surface read from the file is not a valid mesh body
    /// ([`FacetError`](golf_facets::FacetError)).
    #[error(transparent)]
    Facets(#[from] golf_facets::FacetError),
    /// The kernel refused a part read from the file ([`PartError`](golf_core::part::PartError)).
    #[error(transparent)]
    Part(#[from] golf_core::part::PartError),
    /// A part read from the file is not valid; the value lists each
    /// [`Issue`](golf_core::part::Issue).
    #[error("the part read is not valid: {0:?}")]
    Issues(Vec<golf_core::part::Issue>),
    /// Meshing a part's faces or edges failed ([`MeshError`](golf_core::mesh::MeshError)).
    #[error(transparent)]
    Mesh(#[from] golf_core::mesh::MeshError),
    /// A table index or count does not fit in a `u32`.
    #[error("transfer index exceeds u32")]
    Index(#[from] std::num::TryFromIntError),
    /// MessagePack could not encode the file.
    #[error(transparent)]
    Encode(#[from] rmp_serde::encode::Error),
    /// Writing the bytes failed.
    #[error(transparent)]
    Write(#[from] std::io::Error),
    /// The bytes after the header are not a file of this version: they are cut short, a record has
    /// fields it should not, or a value has the wrong type.
    #[error(transparent)]
    Decode(#[from] rmp_serde::decode::Error),
}

impl From<golf_core::geometry::AccessError> for Error {
    fn from(error: golf_core::geometry::AccessError) -> Self {
        Self::Operation(error.into())
    }
}

/// A table of a part's records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Table {
    /// The curves.
    Curves,
    /// The surfaces.
    Surfaces,
    /// The vertices.
    Vertices,
    /// The edges.
    Edges,
    /// The faces.
    Faces,
}

impl std::fmt::Display for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Curves => "curve",
            Self::Surfaces => "surface",
            Self::Vertices => "vertex",
            Self::Edges => "edge",
            Self::Faces => "face",
        })
    }
}

/// A number in a record that is outside the values the format allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ValueError {
    /// A coordinate, length or parameter is infinite or NaN.
    #[error("non-finite coordinate")]
    NotFinite,
    /// A point or vector has a number of coordinates other than its curve's or surface's.
    #[error("coordinate dimension")]
    Dimension,
    /// A [`Transform`](crate::geometry::Transform) has a value that is not finite, or a rotation
    /// that is not a unit quaternion.
    #[error("non-finite translation or non-unit rotation")]
    Placement,
    /// A pcurve's origin is not finite.
    #[error("non-finite pcurve origin")]
    PcurveOrigin,
    /// A pcurve's rotation is not a unit cosine and sine.
    #[error("non-unit pcurve rotation")]
    PcurveRotation,
    /// A sinusoid's parameter scale is so large that its squared steps are not finite.
    #[error("sinusoid parameter scale exceeds the finite range for squared steps")]
    SinusoidScale,
    /// A loft spline's inverse matrix does not have one row and column per section.
    #[error("loft inverse dimensions")]
    LoftInverse,
    /// An extrusion's section has an origin other than 0.
    #[error("shifted extrusion section")]
    ShiftedExtrusion,
    /// A revolution's profile has an origin other than 0.
    #[error("shifted revolution profile")]
    ShiftedRevolution,
    /// A revolution's `extent_scale` is not the one its profile gives.
    #[error("inconsistent revolution parameter scale")]
    RevolutionScale,
    /// A colour's channel or opacity is outside 0 to 1.
    #[error("colour outside [0, 1]")]
    Colour,
}

/// A rule of a part's tables that the tables break.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RecordError {
    /// Two records of one table have the same id.
    #[error("two records with one id")]
    RepeatedId,
    /// A vertex, edge or face id has a version of zero.
    #[error("invalid topology key")]
    TopologyKey,
    /// A whole model refers to a record by id; ids are only for changes.
    #[error("an id reference outside a change")]
    IdReference,
    /// A part being written refers to a record of this table that the part does not hold.
    #[error("a reference to a missing {0} record")]
    Missing(Table),
    /// Two bodies, sheets or wireframes have the same id.
    #[error("duplicate body, sheet or wireframe id")]
    RepeatedOwner,
    /// A part's product or a use names an owner the part does not have, or names one twice or
    /// out of order.
    #[error("a product or use names an owner the part does not have, twice or out of order")]
    ChosenOwner,
    /// Two shells have the same id.
    #[error("duplicate shell id")]
    RepeatedShell,
    /// A shell names a member that is not in its part.
    #[error("missing shell member")]
    MissingShellMember,
    /// A body, sheet or wireframe owns no shell.
    #[error("empty shell group")]
    EmptyShellGroup,
    /// A sheet or wireframe has void shells; only a body has them.
    #[error("a sheet or wireframe with voids")]
    VoidsOutsideBody,
    /// A body's bounding shell is open, a wire or a point; such a shell belongs to a sheet or
    /// wireframe.
    #[error("a body whose bounding shell is open, a wire or a point")]
    OpenBody,
    /// A shell's closed flag is not what its faces give.
    #[error("shell closed flag disagrees with its faces")]
    ClosedFlag,
    /// Two shells hold the same vertex, edge or face.
    #[error("topology shared between imported shells")]
    SharedTopology,
    /// A vertex, edge or face is in no shell.
    #[error("unowned topology in imported part")]
    UnownedTopology,
    /// A rebuilt shell has no frame to place it with its body, sheet or wireframe.
    #[error("missing shell frame")]
    MissingShellFrame,
    /// A rebuilt vertex, edge or face is not in exactly one shell.
    #[error("entity has no unique shell")]
    NoUniqueShell,
    /// A rebuilt shell has no body, sheet or wireframe.
    #[error("shell has no owner")]
    UnownedShell,
    /// A body, sheet or wireframe the file names is not in the rebuilt part.
    #[error("missing body")]
    MissingOwner,
    /// A face's marks name a face outside the part's shells.
    #[error("a mark on a face outside the part's shells")]
    MarkOutsideShells,
    /// A thread names a face outside the part's shells.
    #[error("a thread on a face outside the part's shells")]
    ThreadOutsideShells,
    /// A face note names a face outside the part's shells, or none.
    #[error("a face note on a face outside the part's shells")]
    FaceNoteOutsideShells,
}

/// A rule of the assembly tree, its layout, its leaf ids or its script uses that a model breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TreeError {
    /// An occurrence identity is repeated or groups inconsistent owner rows.
    #[error("inconsistent assembly occurrence identity")]
    OccurrenceIdentity,

    /// A node or part id has index `u32::MAX` or an even version, or two have the same id.
    #[error("invalid or repeated assembly id")]
    AssemblyId,
    /// A leaf id is not an assembly leaf id with an index from 1 to `u32::MAX - 1` and an odd
    /// version.
    #[error("invalid assembly leaf id")]
    LeafId,
    /// A node is not in the tree's table, or is a child more than once.
    #[error("missing or repeated assembly node")]
    Node,
    /// A leaf is not in the tree's table, or is a child more than once.
    #[error("missing or repeated assembly leaf")]
    Leaf,
    /// Two live leaves use one leaf slot.
    #[error("repeated live leaf slot")]
    RepeatedLeafSlot,
    /// The root is a leaf, not a node.
    #[error("leaf outside a node")]
    LeafOutsideNode,
    /// A node or leaf is not reached from the root.
    #[error("unreachable assembly node or leaf")]
    Unreachable,
    /// A leaf names a part version the model does not hold.
    #[error("missing leaf part version")]
    MissingLeafPart,
    /// A leaf names a body, sheet or wireframe its part does not hold.
    #[error("missing leaf body")]
    MissingLeafOwner,
    /// The model mixes script leaf ids with assembly leaf ids or retired leaves.
    #[error("mixed script and assembly leaf ids")]
    MixedLeafIds,
    /// A retired leaf is listed twice.
    #[error("repeated retired leaf")]
    RepeatedRetired,
    /// A retired leaf has one replacement, or its slot is still live at a later version.
    #[error("invalid retired leaf")]
    RetiredLeaf,
    /// A replacement is not after the leaf it replaces, is listed twice, or is neither live nor
    /// retired.
    #[error("invalid replacement chain")]
    ReplacementChain,
    /// A leaf that was live before is gone without a retirement, or a retirement changed.
    #[error("missing leaf retirement")]
    MissingRetirement,
    /// A new retirement's replacement is a leaf that existed before.
    #[error("replacement reuses an existing leaf")]
    ReusedLeaf,
    /// The layout has more definitions or roots than a `u32` counts.
    #[error("too many assembly definitions or roots")]
    TooManyDefinitions,
    /// A placement in the layout refers to a part or assembly definition it does not hold.
    #[error("assembly placement refers to a missing definition")]
    MissingDefinition,
    /// A placement of an assembly chooses bodies, which only a placement of a part can.
    #[error("a placement of an assembly chooses bodies")]
    ChosenBodiesOfAssembly,
    /// The layout's definitions contain a cycle.
    #[error("assembly definitions contain a cycle")]
    DefinitionCycle,
    /// The layout nests deeper than the reader allows.
    #[error("assembly nesting limit exceeded")]
    NestingLimit,
    /// The layout expands to more uses than the reader allows.
    #[error("assembly occurrence limit exceeded")]
    OccurrenceLimit,
    /// The layout lists one part version twice.
    #[error("duplicate authored part version")]
    RepeatedAuthoredPart,
    /// A model with a layout has retired leaves.
    #[error("native leaf history in an authored model")]
    NativeHistory,
    /// The expanded layout is not the model's assembly tree.
    #[error("assembly layout differs from its occurrence tree")]
    LayoutMismatch,
    /// The model's `script_slots` has no script uses, or not one row per part.
    #[error("invalid script topology layout table")]
    ScriptSlots,
    /// A leaf has no script use.
    #[error("missing script part use")]
    MissingScriptUse,
    /// A leaf's body is not one of its part's script bodies.
    #[error("missing script body")]
    MissingScriptBody,
    /// A node's child is a leaf with no script use.
    #[error("missing script leaf")]
    MissingScriptLeaf,
    /// A script use names a parent node the tree does not hold.
    #[error("missing script use parent")]
    MissingScriptParent,
    /// Two script uses have one position under one parent, or a position is past its parent's
    /// children.
    #[error("invalid script member position")]
    ScriptPosition,
}

/// A rule of changes that a change breaks, or a way it does not fit the model it is applied to.
///
/// [`StaleDefinitions`](Self::StaleDefinitions), [`MergedDefinitions`](Self::MergedDefinitions),
/// [`NativeChange`](Self::NativeChange) and [`ChangedRoot`](Self::ChangedRoot) mean the viewer
/// needs the full model, not a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ChangeError {
    /// A change holds both part changes and an assembly change.
    #[error("mixed assembly and part-only changes")]
    Mixed,
    /// A part change does not name its own versions consistently.
    #[error("part change version mismatch")]
    PartVersion,
    /// A part change is from a part version the model does not hold, or from a version that only
    /// names a row of a view export. The model is unchanged; load the full model instead.
    #[error("the change is from a part version this model does not have; load the full model")]
    WrongBase,
    /// A part change moves the product of a part that the model's tree places body by body in a
    /// way the placed bodies cannot follow. The model is unchanged; load the full model instead.
    #[error("the change alters which owners make up a placed part; load the full model")]
    RefreshRequired,
    /// A part change removes one id twice.
    #[error("repeated removed id")]
    RepeatedRemoved,
    /// A part change removes a record the part does not hold.
    #[error("removed a missing record")]
    RemovedMissing,
    /// A part change's marks or colours name a face by index after the part's references became
    /// ids.
    #[error("a mark face by index after by_id")]
    MarkByIndex,
    /// A part change's marks name a face the changed part does not hold.
    #[error("marks refer to a missing face")]
    MarksMissingFace,
    /// A part change's threads name a face the changed part does not hold.
    #[error("a thread refers to a missing face")]
    ThreadsMissingFace,
    /// A part change's face notes name a face the changed part does not hold.
    #[error("a face note refers to a missing face")]
    FaceNotesMissingFace,
    /// A part change's colours name a face the changed part does not hold.
    #[error("colour refers to a missing face")]
    ColourMissingFace,
    /// The later part has no record of how its bodies follow from the earlier one's.
    #[error("missing body successor history for the requested versions")]
    NoSuccessorHistory,
    /// A part change has no successor step.
    #[error("missing successor step")]
    MissingSuccessorStep,
    /// A successor step does not follow every live body once, or its created bodies are wrong.
    #[error("invalid body successor step")]
    SuccessorStep,
    /// The successor steps end at a body the target part does not hold, or the target is another
    /// part version.
    #[error("missing terminal body")]
    MissingTerminalBody,
    /// A successor step lists one body twice.
    #[error("duplicate body successor rule")]
    RepeatedSuccessorRule,
    /// A leaf's body has no successor rule.
    #[error("missing body successor rule")]
    MissingSuccessorRule,
    /// A successor rule names a body the changed part does not hold.
    #[error("missing successor body")]
    MissingSuccessorBody,
    /// Replacing a leaf would raise its version or slot past `u32::MAX`.
    #[error("leaf id overflow")]
    LeafIdOverflow,
    /// An assembly change row has neither a row before nor a row after.
    #[error("empty occurrence change")]
    EmptyRow,
    /// An assembly change row's row before is not the model's, or the row is listed twice.
    #[error("stale or repeated occurrence change")]
    StaleRow,
    /// An assembly change's source parts are not the model's parts.
    #[error("stale assembly part versions")]
    StaleParts,
    /// An assembly change adds one part version twice.
    #[error("repeated added part")]
    RepeatedAddedPart,
    /// An assembly change's target parts name a part it neither keeps nor adds.
    #[error("missing target part")]
    MissingTargetPart,
    /// A leaf step retires a leaf that is not live, retires it twice, or gives it one
    /// replacement.
    #[error("replacement has no source leaf")]
    ReplacementSource,
    /// A leaf step creates a leaf that is live, retired, or not in a new slot.
    #[error("invalid leaf creation")]
    LeafCreation,
    /// The leaf steps do not give the change's live leaves.
    #[error("missing leaf retirement or creation")]
    StepsMismatch,
    /// The leaf steps cannot give the later assembly's retired leaves.
    #[error("missing occurrence history")]
    MissingOccurrenceHistory,
    /// A model given to [`Change::between_authored_models`](crate::Change::between_authored_models)
    /// has no assembly layout or no script uses.
    #[error("missing assembly definitions or script uses")]
    NotAuthored,
    /// An authored change also has leaf steps, or the model has retired leaves.
    #[error("native leaf history in a scripted assembly change")]
    NativeHistory,
    /// An authored change's source layout or script uses are not the model's: send the full
    /// model.
    #[error("stale assembly definitions; refresh the full model")]
    StaleDefinitions,
    /// A change without layouts is for a model with a layout or script uses: send the full model.
    #[error("missing assembly definitions; refresh the full model")]
    NativeChange,
    /// A part change is for a model whose layout uses the part more than once: send the full
    /// model.
    #[error("merged assembly definitions; refresh the full model")]
    MergedDefinitions,
    /// The models differ in their assembly root, or have retired leaves: send the full model.
    #[error("changed assembly root or native history; refresh the full model")]
    ChangedRoot,
}

/// A rule of split index and part files that a file or [`join`](crate::join) call breaks.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SplitError {
    /// A [`PartRef`](crate::PartRef) digest is not 64 lowercase hex digits.
    #[error("part digest is not 64 lowercase hex digits")]
    InvalidDigest,
    /// A [`File::Part`](crate::File::Part) does not have `ownership.part` set to
    /// [`PartRevision::file_local(1)`](crate::PartRevision::file_local).
    #[error("part file must use file-local row 1")]
    PartRevision,
    /// [`join`](crate::join) did not receive part bytes for a SHA-256 listed in the index.
    #[error("missing part file {sha256}")]
    MissingPart {
        /// The missing part file's SHA-256 hex digest.
        sha256: String,
    },
    /// Part bytes supplied to [`join`](crate::join) do not match the SHA-256 digest in the index.
    #[error("part file digest mismatch: expected {expected}, got {actual}")]
    DigestMismatch {
        /// The SHA-256 digest listed in the index.
        expected: String,
        /// The SHA-256 digest of the bytes supplied.
        actual: String,
    },
    /// A part file's byte length disagrees with the size recorded in the index.
    #[error("part file {sha256} size mismatch: expected {expected}, got {actual}")]
    SizeMismatch {
        /// The part file's SHA-256 hex digest.
        sha256: String,
        /// The byte length recorded in the index.
        expected: u64,
        /// The actual or conflicting byte length.
        actual: u64,
    },
    /// Bytes supplied for a part decoded to a transfer file kind other than
    /// [`File::Part`](crate::File::Part).
    #[error("expected a part file for {sha256}")]
    NotAPart {
        /// The SHA-256 hex digest listed in the index.
        sha256: String,
    },
    /// Some part files in a [`join`](crate::join) carry vacant slot rows and others do not.
    #[error("split parts disagree on whether script_slots is present")]
    MixedSlots,
}

/// Geometry that a part holds and the format cannot write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Unsupported {
    /// An offset surface needs more patches than the reader's default patch budget.
    #[error("offset exceeds the transfer reader's patch budget")]
    OffsetPatches,
    /// A sweep's frame is neither analytic nor given by Hermite samples.
    #[error("sweep frame")]
    SweepFrame,
}
