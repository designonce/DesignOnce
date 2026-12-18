/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The file's tables, as they are written. References inside a part are indices into that part's
//! tables in the file; [`Id`] is the record's key in the part that wrote it.

use serde::Deserialize;
use serde::Serialize;

use crate::geometry::PcurveRecord;
use crate::geometry::StoredCurveRecord;
use crate::geometry::SurfaceRecord;
use crate::geometry::Transform;
use crate::snapshot::snapshot_enum;
use crate::snapshot::snapshot_record;

/// A transfer file: a whole model, a split model index, one part of a split model, or a change
/// from one model to the next.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum File {
    /// A whole model.
    Model {
        /// The model.
        model: Box<Model>,
    },
    /// A split model whose parts live in separate [`File::Part`] files named by SHA-256 digest.
    Index {
        /// The model index.
        index: Box<Index>,
    },
    /// One part of a split model, with `ownership.part` set to
    /// [`PartRevision::file_local(1)`](PartRevision::file_local).
    Part {
        /// The part.
        part: Box<Part>,
        /// The part's vacant slot generations, matching one row of [`Model::script_slots`].
        #[serde(default)]
        slots: Option<[Vec<u32>; 3]>,
    },
    /// A change to apply to a model read before, with [`Model::apply`].
    Change {
        /// The change.
        change: Box<Change>,
    },
}

/// One part row of an [`Index`], naming its [`File::Part`] file by SHA-256 digest and byte length.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PartRef {
    /// The SHA-256 digest of the encoded [`File::Part`] bytes, as 64 lowercase hex digits.
    pub sha256: String,
    /// The byte length of the encoded [`File::Part`] file.
    pub size: u64,
}

/// A split model index: the assembly tree, layout, script uses, display and warnings, with its
/// parts referenced by [`PartRef`] in row order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Index {
    /// The part files in row order. The same SHA-256 may appear in several rows.
    pub parts: Vec<PartRef>,
    /// What could not be written, such as a face that did not mesh.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// How a viewer draws the model, where the writer chose: styles of parts, a view, sections and
    /// framing.
    #[serde(default)]
    pub display: Option<Box<Display>>,
    /// The tree of nodes and leaves that places the parts.
    pub assembly: Assembly,
    /// Each use of a whole part by a script, including uses of a part with no bodies.
    #[serde(default)]
    pub script_uses: Option<Vec<ScriptUse>>,
    /// The script's assembly definitions, which the [`assembly`](Self::assembly) tree expands.
    #[serde(default)]
    pub layout: Option<crate::AssemblyLayout>,
    /// One identity map per part row for views that preserve tracking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identities: Option<Vec<crate::DefinitionIds>>,
}

/// Parts and the assembly tree that places them: what a viewer draws, and what
/// [`read_assembly`](Self::read_assembly) rebuilds as a kernel
/// [`Assembly`](golf_core::part::Assembly).
///
/// The default is an empty model: no parts, and an assembly of a root node alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// The part versions the assembly's leaves use, each once however many leaves use it.
    pub parts: Vec<Part>,
    /// What could not be written, such as a face that did not mesh.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// How a viewer draws the model, where the writer chose: styles of parts, a view, sections and
    /// framing.
    #[serde(default)]
    pub display: Option<Box<Display>>,
    /// The tree of nodes and leaves that places the parts.
    pub assembly: Assembly,
    /// Each use of a whole part by a script, set by [`set_script_uses`](Self::set_script_uses),
    /// including uses of a part with no bodies. Replaying a part-only change needs it.
    #[serde(default)]
    pub script_uses: Option<Vec<ScriptUse>>,
    /// For a saved snapshot only: one row per part, in the order of [`parts`](Self::parts), of the
    /// versions of the empty vertex, edge and face slots, each in index order. They let
    /// [`Part::to_part_with_slots`] give the rebuilt part the slots of the part written. A model
    /// with slots must have [`script_uses`](Self::script_uses).
    #[serde(default)]
    pub script_slots: Option<Vec<[Vec<u32>; 3]>>,
    /// The script's assembly definitions, which the [`assembly`](Self::assembly) tree expands.
    #[serde(default)]
    pub layout: Option<crate::AssemblyLayout>,
    /// One identity map per part row for views that preserve tracking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identities: Option<Vec<crate::DefinitionIds>>,
}

impl Default for Model {
    fn default() -> Self {
        let root = golf_core::part::Assembly::new().root_key().into();
        Self {
            parts: Vec::new(),
            display: None,
            warnings: Vec::new(),
            script_uses: None,
            script_slots: None,
            identities: None,
            layout: None,
            assembly: Assembly {
                root,
                nodes: vec![AssemblyNode {
                    id: root,
                    name: String::new(),
                    placement: Transform::default(),
                    colour: None,
                    children: Vec::new(),
                    occurrence_id: crate::OccurrenceId::new(),
                }],
                leaves: Vec::new(),
                retired: Vec::new(),
            },
        }
    }
}

/// One use of a part by a script: a leaf for each owner it places, all at one place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptUse {
    /// The id of the [`AssemblyNode`] the use is in.
    pub parent: Id,
    /// The use's index among the placements of its parent's assembly definition.
    pub position: u32,
    /// The part version used.
    pub part: PartRevision,
    /// The name of the leaves when neither the use nor the part has one.
    pub fallback_name: String,
    /// The name the use gives its leaves, in place of the part's name.
    pub name: Option<String>,
    /// The colour the use gives its leaves.
    pub colour: Option<Colour>,
    /// Where the part is placed in its parent's frame.
    pub location: Transform,
    /// The owners this use places, in the order of the part's owners: `None` for the part's
    /// product, possibly an empty list.
    pub owners: Option<Vec<OwnerId>>,
    /// The durable identity of this placement.
    pub occurrence_id: crate::OccurrenceId,
}

/// An assembly tree: nodes that place their children, and leaves that each place one body, sheet
/// or wireframe of a part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assembly {
    /// The id of the root node.
    pub root: Id,
    /// Every node, the root included.
    pub nodes: Vec<AssemblyNode>,
    /// Every leaf.
    pub leaves: Vec<Leaf>,
    /// Each leaf the assembly's edits removed, with the leaves that replace it, possibly none.
    pub retired: Vec<(LeafId, Vec<LeafId>)>,
}

/// A node of an assembly tree, which places its children.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblyNode {
    /// The node's key, a [`NodeKey`](golf_core::part::NodeKey).
    pub id: Id,
    /// The node's name; empty where it has none.
    pub name: String,
    /// Where the node is placed in its parent's frame.
    pub placement: Transform,
    /// The colour the node gives its children, where it has one.
    pub colour: Option<Colour>,
    /// The node's children, in order.
    pub children: Vec<Child>,
    /// The durable identity of this placement, or of the root assembly.
    pub occurrence_id: crate::OccurrenceId,
}

/// One child of an [`AssemblyNode`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Child {
    /// Another node, by its id.
    Node(Id),
    /// A leaf, by its id.
    Leaf(LeafId),
}

/// Assembly leaves use their generational key. Script groups give each part use its own
/// namespace, so a fresh export can identify the same body after a sibling splits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LeafId {
    /// A leaf of a kernel assembly, by its [`LeafKey`](golf_core::part::LeafKey).
    Assembly(Id),
    /// A leaf of a script's use of a part: the use's index in [`Model::script_uses`], and the
    /// first key of the body, sheet or wireframe the leaf places.
    Script(u32, OwnerId),
}

impl From<golf_core::part::LeafKey> for LeafId {
    fn from(key: golf_core::part::LeafKey) -> Self {
        Self::Assembly(key.into())
    }
}

/// A leaf of an assembly tree: one body, sheet or wireframe of a part, placed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leaf {
    /// The leaf's id.
    pub id: LeafId,
    /// The part version, one of [`Model::parts`].
    pub part: PartRevision,
    /// The body, sheet or wireframe of the part that the leaf places.
    pub owner: OwnerId,
    /// The leaf's name.
    pub name: String,
    /// Where the leaf is placed in its parent's frame.
    pub placement: Transform,
    /// The leaf's own colour, where it has one.
    pub colour: Option<Colour>,
    /// The durable part placement shared by this use's owners.
    pub occurrence_id: crate::OccurrenceId,
}

/// How a viewer draws a model. Golf's live page and renderer read it; the kernel does not.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Display {
    /// How to draw each part named; parts not named are drawn as usual.
    #[serde(default)]
    pub parts: Vec<PartDisplay>,
    /// The direction to look along, where one was chosen.
    #[serde(default)]
    pub view: Option<ViewDisplay>,
    /// A section view: up to three planes `[nx, ny, nz, d]`, each keeping the material where
    /// `n·p ≥ d`, with `d` in millimetres. Empty for no section.
    #[serde(default)]
    pub section: Vec<[f64; 4]>,
    /// Whether to draw the material a section leaves out, faint.
    #[serde(default)]
    pub section_ghost: bool,
    /// Whether to draw edges behind faces dashed.
    #[serde(default)]
    pub show_hidden_edges: bool,
    /// The names of the parts to frame the view on; empty for every part that is not hidden.
    #[serde(default)]
    pub frame: Vec<String>,
    /// A box to frame the view on, in place of [`frame`](Self::frame), as
    /// `[x_min, y_min, z_min, x_max, y_max, z_max]` in millimetres.
    #[serde(default)]
    pub frame_box: Option<[f64; 6]>,
}

/// How a viewer draws one part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PartDisplay {
    /// The name of the part's leaves.
    pub name: String,
    /// Whether to draw the part pale.
    #[serde(default)]
    pub faint: bool,
    /// Whether to leave the part out.
    #[serde(default)]
    pub hidden: bool,
    /// The faces and edges to draw in the highlight colour, by id text such as `Face(3v1)`.
    #[serde(default)]
    pub highlight: Vec<String>,
    /// Drawn solid though some of its faces are highlighted: a part with highlighted faces is
    /// otherwise drawn faint, with those faces solid on both sides.
    #[serde(default)]
    pub opaque: bool,
}

/// The direction a viewer looks along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ViewDisplay {
    /// A named view: `front`, `back`, `left`, `right`, `top`, `bottom` or `iso`.
    Named(String),
    /// The direction the camera looks along, not where it stands: `[0, 0, -1]` looks down.
    Direction([f64; 3]),
}

/// A colour in sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colour {
    /// Red, green and blue, each from 0 to 1.
    pub rgb: [f32; 3],
    /// The opacity from 0, clear, to 1, opaque, where one was given.
    #[serde(default)]
    pub alpha: Option<f32>,
}

/// A record's key: its slot index and version, which is odd.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Id {
    /// The slot index.
    pub index: u32,
    /// The slot's version.
    pub version: u32,
}

/// A part version's key, its [`PartKey`](golf_core::part::PartKey): the build its history was
/// started in, the history's number there and the version's number in the history.
///
/// Written as three lowercase hex strings of 48, 16 and 16 digits, so a reader without 64-bit
/// integers keeps every digit. Reading refuses any other spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PartRevision(pub golf_core::part::PartKey);

impl Serialize for PartRevision {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let key = self.0;
        (
            key.build().to_string(),
            format!("{:016x}", key.part()),
            format!("{:016x}", key.version()),
        )
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PartRevision {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let (build, part, version) = <(String, String, String)>::deserialize(deserializer)?;
        let hex = |text: &str, digits: usize| {
            (text.len() == digits && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
                .then_some(())
                .ok_or_else(|| {
                    D::Error::custom(format!("a part revision field is not {digits} hex digits"))
                })
        };
        hex(&build, 48)?;
        hex(&part, 16)?;
        hex(&version, 16)?;
        let parse64 = |text: &str| u64::from_str_radix(text, 16).map_err(D::Error::custom);
        let build = build.parse().map_err(D::Error::custom)?;
        let stream = golf_core::part::PartStreamKey::new(build, parse64(&part)?);
        Ok(Self(golf_core::part::PartKey::new(
            stream,
            parse64(&version)?,
        )))
    }
}

impl PartRevision {
    /// The build of [`file_local`](Self::file_local) revisions, which no run of the kernel has.
    pub const FILE_LOCAL_BUILD: golf_core::part::BuildId = golf_core::part::BuildId {
        epoch: 0,
        attempt: 0,
    };

    /// A part's row in one file, from 1, written where the file does not name part versions. Such
    /// a revision means nothing outside that file.
    pub fn file_local(row: u64) -> Self {
        Self(golf_core::part::PartKey::new(
            golf_core::part::PartStreamKey::new(Self::FILE_LOCAL_BUILD, row),
            1,
        ))
    }

    /// Whether this is a [`file_local`](Self::file_local) row number.
    pub fn is_file_local(self) -> bool {
        self.0.build() == Self::FILE_LOCAL_BUILD
    }
}

impl From<golf_core::part::PartKey> for PartRevision {
    fn from(key: golf_core::part::PartKey) -> Self {
        Self(key)
    }
}

snapshot_record! {
    /// One version of a part: a table of each kind of record, each record with its key as an
    /// [`Id`]. A record refers to another of the same part by its index in these tables, or in a
    /// change by [`Id`] (see [`Reference`]).
    ///
    /// Each curve and surface is written once however many edges and faces use it.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Part as SnapshotPart {
        /// The part's curves.
        #[serde(default)]
        pub curves: Vec<CurveEntry>,
        /// The part's surfaces.
        #[serde(default)]
        pub surfaces: Vec<SurfaceEntry>,
        /// The part's vertices.
        #[serde(default)]
        pub vertices: Vec<Vertex>,
        /// The part's edges.
        #[serde(default)]
        pub edges: Vec<Edge>,
        /// The part's faces.
        #[serde(default)]
        pub faces: Vec<Face>,
        /// The part's colour, where it has one. In a change, the current colour, `None` where it
        /// was cleared.
        #[serde(default)]
        pub colour: Option<Colour>,
        /// The part's name, where it has one.
        #[serde(default)]
        pub name: Option<String>,
        /// The part's bodies, sheets and wireframes, and the shells each owns.
        pub ownership: Ownership,
        /// The marks of each face that has marks. In a change, each row replaces its face's
        /// marks, and a row with no marks clears them.
        pub marks: Vec<FaceMarks>,
        /// The threads the part records on its cylinders and does not model. In a change, each
        /// row adds a thread or replaces the thread with its id.
        pub threads: Vec<Thread>,
        /// Text a file gave about some of the part's faces. In a change, each row adds a note or
        /// replaces the note with its id.
        pub face_notes: Vec<FaceNote>,
        /// The program that wrote the file the part was read from, where the file said. In a
        /// change, the current program.
        pub program: Option<String>,
    }
}

snapshot_record! {
    /// Text a file gave about some of a part's faces, such as a callout or a face's name.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct FaceNote as SnapshotFaceNote {
        /// The note's id. A note keeps it through edits that keep the note.
        pub id: Id,
        /// The faces the text is about.
        pub faces: Vec<Reference>,
        /// What the text is.
        pub kind: FaceNoteKind,
        /// The text, as the file gave it.
        pub text: String,
    }
}

/// What a [`FaceNote`]'s text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceNoteKind {
    /// A callout or other annotation that points at the faces.
    Callout,
    /// The name the file gave the faces.
    Name,
}

snapshot_record! {
    /// A thread a part records on a cylinder and does not model: the cylinder's faces stay plain,
    /// as a drawing's thread note leaves them. Reading does not use the fields for viewers.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Thread as SnapshotThread {
        /// The thread's id. A thread keeps it through edits that keep the thread.
        pub id: Id,
        /// The faces of the thread's cylinder.
        pub faces: Vec<Reference>,
        /// The thread's standard size, hand, starts, class and allowance.
        pub spec: ThreadSpec,
        /// For viewers: the thread's designation with its class, such as `M6x1-6H`.
        pub designation: String,
        /// On a shaft or in a hole.
        pub side: ThreadSide,
        /// For viewers: which way the thread turns.
        pub hand: ThreadHand,
        /// For viewers: the number of separate ridges that wind side by side.
        pub starts: u32,
        /// For viewers: the distance between neighbouring ridges along the axis.
        pub pitch: f64,
        /// In the part's frame: the origin on the axis, z the way the thread runs along it, and x
        /// where the middle of a ridge (on a shaft) or of a groove (in a hole) crosses the xy
        /// plane at `phase`.
        pub frame: Transform,
        /// The radius of the cylinder.
        pub radius: f64,
        /// Where the thread starts and stops along the frame's z, as it was placed.
        pub band: [f64; 2],
        /// Whether each end of the band follows the end of the cylinder, which was at the
        /// `band` value when the thread was placed.
        pub band_ends: [bool; 2],
        /// How the groove ends at each end of the band, as asked; `None` where the caller left
        /// it to the default.
        pub ends: [Option<ThreadEnd>; 2],
        /// Where along the frame's z the middle of the ridge or groove crosses the frame's +x
        /// side.
        pub phase: f64,
        /// For viewers: where the thread starts and stops along the frame's z now. An end that
        /// follows the cylinder is where the cylinder's faces end.
        pub extent: [f64; 2],
        /// For viewers: the thread's major diameter on its side.
        pub major: f64,
        /// For viewers: the thread's minor diameter on its side.
        pub minor: f64,
    }
}

snapshot_enum! {
    /// A thread's standard size, hand, starts, class and allowance, as
    /// [`golf_threads::Spec`] holds them.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum ThreadSpec as SnapshotThreadSpec {
        /// A listed thread.
        Listed {
            /// The designation with its starts, hand and class, as golf spells it.
            designation: String,
            /// The allowance on the diameter in place of the class's.
            allowance: Option<f64>,
        },
        /// The ISO metric form at a size the designations do not list.
        IsoForm {
            /// The major diameter.
            diameter: f64,
            /// The pitch.
            pitch: f64,
            /// The number of starts.
            starts: u32,
            /// The hand.
            hand: ThreadHand,
            /// The class, such as `6g`.
            class: Option<String>,
            /// The allowance on the diameter in place of the class's.
            allowance: Option<f64>,
        },
    }
}

/// Which of the two mating threads a [`Thread`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadSide {
    /// On the outside of a shaft.
    External,
    /// Inside a hole.
    Internal,
}

/// Which way a thread turns as it advances.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadHand {
    /// Advances when turned clockwise.
    Right,
    /// Advances when turned anticlockwise.
    Left,
}

/// How a thread's groove ends at one end of its band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadEnd {
    /// At full depth to the end.
    Through,
    /// Rising out of the face over the last pitch.
    RunOut,
    /// At full depth to the end, after the open end of the cylinder is chamfered.
    Chamfer,
}

snapshot_record! {
    /// The marks of one face: curves on it that bound nothing.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct FaceMarks as SnapshotFaceMarks {
        /// The face.
        pub face: Reference,
        /// The face's marks.
        pub marks: Vec<FaceMark>,
    }
}

snapshot_record! {
    /// One mark: a curve on a face that bounds nothing.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct FaceMark as SnapshotFaceMark {
        /// The mark's id. A mark keeps it through edits that keep the mark; a piece of a cut mark
        /// gets a new one.
        pub id: Id,
        /// The mark's curve in the face's surface's parameters, with origin 0.
        pub pcurve: PcurveRecord,
        /// The range of the mark in the pcurve's `u`, increasing.
        pub range: [f64; 2],
        /// How far the mark may be from where it should be, in millimetres.
        pub tolerance: f64,
        /// A line through points on the mark, in the face's frame, written with
        /// [`Options::meshes`](crate::Options::meshes).
        #[serde(default)]
        pub line: Option<EdgeLine>,
    }
}

/// A part version's key, and its bodies, sheets and wireframes with the shells each owns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ownership {
    /// The part version's key.
    pub part: PartRevision,
    /// The part's bodies.
    pub bodies: Vec<Body>,
    /// The part's sheets, then its wireframes.
    pub sheets_and_wireframes: Vec<SheetOrWireframe>,
    /// The owners that make up the part, in the order of the owners: `None` for the automatic
    /// choice, all bodies where there are any, otherwise all sheets, otherwise all wireframes.
    pub product: Option<Vec<OwnerId>>,
}

/// A body by its id alone, or a sheet or wireframe by its kind and id. Bodies, sheets and
/// wireframes have separate tables, so an id alone names one only with its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OwnerId {
    /// A body, by its id.
    Body(Id),
    /// A sheet or wireframe, by its kind and id.
    Other(ShellOwner, Id),
}

/// The owners of one shell: a sheet holds one face shell, a wireframe one wire or point shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellOwner {
    /// A sheet: one shell of faces with no inside.
    Sheet,
    /// A wireframe: one wire or point shell.
    Wireframe,
}

/// A sheet or wireframe of a part, with the one shell it owns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetOrWireframe {
    /// Whether it is a sheet or a wireframe.
    pub kind: ShellOwner,
    /// Its key.
    pub id: Id,
    /// The key it had when it was made, which stays the same as edits revise it.
    pub first_key: Id,
    /// Where it is placed in the part's frame.
    pub placement: Transform,
    /// Its own colour, where it has one.
    pub colour: Option<Colour>,
    /// The shell it owns.
    pub shell: OwnedShell,
}

/// A body of a part: the space inside its bounding shell and outside its void shells.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// The body's key.
    pub id: Id,
    /// The key the body had when it was made, which stays the same as edits revise it.
    pub first_key: Id,
    /// Where the body is placed in the part's frame.
    pub placement: Transform,
    /// The body's own colour, where it has one.
    pub colour: Option<Colour>,
    /// The closed face shell around the body. [`File::to_bytes`] and [`File::from_bytes`] refuse
    /// any other.
    pub bounding: OwnedShell,
    /// The shells of the body's voids.
    pub voids: Vec<OwnedShell>,
}

/// A shell and what it holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OwnedShell {
    /// The shell's key.
    pub id: Id,
    /// The faces, edges or vertex the shell holds.
    pub contents: Members,
    /// Whether the shell has faces and every edge their loops use is used twice.
    pub closed: bool,
}

/// What a shell holds, by id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Members {
    /// Faces joined at their edges.
    Faces(Vec<Id>),
    /// A wire of edges.
    Wire(Vec<Id>),
    /// One vertex.
    Point(Id),
}

snapshot_record! {
    /// A curve of a part.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct CurveEntry as SnapshotCurveEntry {
        /// The curve's key.
        pub id: Id,
        /// The curve.
        pub curve: StoredCurveRecord,
    }
}

snapshot_record! {
    /// A surface of a part, in its own frame.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct SurfaceEntry as SnapshotSurfaceEntry {
        /// The surface's key.
        pub id: Id,
        /// The surface.
        pub surface: SurfaceRecord,
    }
}

/// A vertex of a part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vertex {
    /// The vertex's key.
    pub id: Id,
    /// Where the vertex is in the part's frame, in millimetres.
    pub point: [f64; 3],
    /// How far the vertex may be from where it should be, in millimetres.
    pub tolerance: f64,
    /// Whether the tolerance is the most that work on the vertex may take it to be.
    #[serde(default)]
    pub maximum: bool,
}

/// A record's table index, or an existing record's id in a change.
/// Written as the index, or as `[index, version]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    /// The record's index in its table in the same part.
    Index(u32),
    /// The id of a record the model already has, in a change.
    Id {
        /// The record's id.
        id: Id,
    },
}

impl Serialize for Reference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Reference::Index(index) => serializer.serialize_u32(*index),
            Reference::Id { id } => id.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Reference {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Either;
        impl<'de> serde::de::Visitor<'de> for Either {
            type Value = Reference;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a table index, or an id as [index, version]")
            }
            fn visit_u64<E: serde::de::Error>(self, index: u64) -> Result<Reference, E> {
                u32::try_from(index)
                    .map(Reference::Index)
                    .map_err(|_| E::custom("a table index past u32"))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Reference, A::Error> {
                let mut next = |what| {
                    seq.next_element::<u32>()?.ok_or_else(|| {
                        serde::de::Error::custom(format!("an id without its {what}"))
                    })
                };
                let index = next("index")?;
                let version = next("version")?;
                if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                    return Err(serde::de::Error::custom(
                        "an id with more than an index and a version",
                    ));
                }
                Ok(Reference::Id {
                    id: Id { index, version },
                })
            }
        }
        deserializer.deserialize_any(Either)
    }
}

snapshot_record! {
    /// An edge of a part: a range of a curve between two vertices.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Edge as SnapshotEdge {
        /// The edge's key.
        pub id: Id,
        /// The edge's curve.
        pub curve: Reference,
        /// Where the curve is placed in the part's frame.
        pub placement: Transform,
        /// The range of the curve's `u` the edge runs over, from its start to its end.
        pub range: [f64; 2],
        /// The vertices at the edge's start and end.
        pub ends: [Reference; 2],
        /// How far the edge may be from where it should be, in millimetres.
        pub tolerance: f64,
        /// Whether the tolerance is the most that work on the edge may take it to be.
        #[serde(default)]
        pub maximum: bool,
        /// A line through points on the edge, in the part's frame, written with
        /// [`Options::meshes`](crate::Options::meshes).
        #[serde(default)]
        pub line: Option<EdgeLine>,
    }
}

snapshot_record! {
    /// One use of an edge by a face's loop.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Coedge as SnapshotCoedge {
        /// The edge.
        pub edge: Reference,
        /// Whether the loop runs along the edge from its end to its start.
        pub reversed: bool,
        /// The edge as a curve in the face's surface's parameters, where the part has one.
        #[serde(default)]
        pub pcurve: Option<PcurveRecord>,
    }
}

snapshot_record! {
    /// A face of a part: the area of a surface inside its loops.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Face as SnapshotFace {
        /// The face's key.
        pub id: Id,
        /// The face's surface.
        pub surface: Reference,
        /// Where the surface is placed in the part's frame.
        pub placement: Transform,
        /// Whether the face's outward normal is the surface's normal rather than its opposite.
        pub same_sense: bool,
        /// The face's loops, each a list of coedges in order.
        pub loops: Vec<Vec<Coedge>>,
        /// How far the face may be from where it should be, in millimetres.
        pub tolerance: f64,
        /// Whether the tolerance is the most that work on the face may take it to be.
        #[serde(default)]
        pub maximum: bool,
        /// The face's own colour, where it has one.
        #[serde(default)]
        pub colour: Option<Colour>,
        /// The face's triangles, written with [`Options::meshes`](crate::Options::meshes); `None`
        /// where the face did not mesh.
        #[serde(default)]
        pub mesh: Option<FaceMesh>,
        /// Why the face did not mesh, where it did not.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub mesh_warning: Option<String>,
    }
}

/// A face's own triangles, in the part's frame. Its points are not shared with other faces.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FaceMesh {
    /// The points the triangles use, in millimetres.
    #[serde(with = "crate::packed")]
    pub positions: Vec<[f32; 3]>,
    /// One per position, or one for every position of a flat face.
    #[serde(with = "crate::packed")]
    pub normals: Vec<[f32; 3]>,
    /// The triangles, each three indices into [`positions`](Self::positions).
    #[serde(with = "crate::packed::indices")]
    pub triangles: Vec<[u32; 3]>,
}

/// An edge drawn as a line through these points, in the part's frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EdgeLine {
    /// The points, in order along the edge, in millimetres.
    #[serde(with = "crate::packed")]
    pub points: Vec<[f32; 3]>,
}

/// The change from one model to the next, for parts that were edited, not rebuilt.
///
/// A change holds either part changes or an assembly change, not both.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The change of each part that was edited.
    pub parts: Vec<PartChange>,
    /// What the edit made, changed and removed, where it was recorded.
    #[serde(default)]
    pub record: Option<Record>,
    /// The change to the assembly tree, where it changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<OccurrenceChange>,
}

/// A change to an assembly tree and to the parts its leaves use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OccurrenceChange {
    /// The durable identity of the assembly root to which this change applies.
    pub source_root: crate::OccurrenceId,
    /// The ids of the model's parts before the change, in order.
    pub source_parts: Vec<PartRevision>,
    /// The ids of the model's parts after the change, in order.
    pub target_parts: Vec<PartRevision>,
    /// The parts in [`target_parts`](Self::target_parts) that the model does not have before.
    pub added_parts: Vec<Part>,
    /// Each leaf that changed, by id: the leaf before and after, `None` where it is added or
    /// removed.
    pub leaves: Vec<(Option<Leaf>, Option<Leaf>)>,
    /// Each node that changed, by id: the node before and after, `None` where it is added or
    /// removed.
    pub nodes: Vec<(Option<AssemblyNode>, Option<AssemblyNode>)>,
    /// The steps that made and replaced leaves, in order.
    pub steps: Vec<SuccessorStep<LeafId>>,
    /// The script's assembly definitions and part uses, before and after the change, for a
    /// change between scripted models. They include uses of parts with no bodies, which have no
    /// leaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authoring: Option<[Authoring; 2]>,
}

/// A scripted model's assembly definitions and part uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Authoring {
    /// The assembly definitions, as in [`Model::layout`].
    pub layout: crate::AssemblyLayout,
    /// The uses of whole parts, as in [`Model::script_uses`].
    pub uses: Vec<ScriptUse>,
}

/// The change from one version of a part to a later one in its history: geometry records
/// removed and added, and edits to colours and the name under existing keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartChange {
    /// The ids of the records the later version does not have.
    pub removed: Removed,
    /// The records the later version adds, with the current part colour, `None` where it was
    /// cleared. Their references to records the model has are by [`Id`].
    pub added: Part,
    /// Each existing face whose colour changed, with its new colour, `None` where it was cleared.
    pub face_colours: Vec<(Id, Option<Colour>)>,
    /// The part's names before and after, where the name changed.
    pub rename: Option<Rename>,
    /// The two versions, and how the bodies, sheets and wireframes of one became the other's.
    pub versions: PartVersions,
    /// Tracking numbers for the target, sorted by record key in each table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<crate::DefinitionIds>,
}

/// The versions a [`PartChange`] goes between, and how their bodies, sheets and wireframes were
/// replaced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartVersions {
    /// The earlier version's key.
    pub source: PartRevision,
    /// The later version's key.
    pub target: PartRevision,
    /// The version the earlier one was forked from, where the earlier one is a fork not yet
    /// edited.
    pub origin: Option<PartRevision>,
    /// The steps that made and replaced bodies, sheets and wireframes, in order.
    pub steps: Vec<SuccessorStep<OwnerId>>,
}

/// One step that makes and replaces things, such as one edit's bodies or one assembly edit's
/// leaves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SuccessorStep<K> {
    /// The ids the step makes.
    pub created: Vec<K>,
    /// Each id the step replaces, with the ids that replace it, possibly none.
    pub successors: Vec<(K, Vec<K>)>,
}

/// A part's names before and after a change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rename {
    /// The name before, where there was one.
    pub old: Option<String>,
    /// The name after, where there is one.
    pub new: Option<String>,
}

/// The ids of the records a [`PartChange`] removes, by table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Removed {
    /// The removed curves.
    #[serde(default)]
    pub curves: Vec<Id>,
    /// The removed surfaces.
    #[serde(default)]
    pub surfaces: Vec<Id>,
    /// The removed vertices.
    #[serde(default)]
    pub vertices: Vec<Id>,
    /// The removed edges.
    #[serde(default)]
    pub edges: Vec<Id>,
    /// The removed faces.
    #[serde(default)]
    pub faces: Vec<Id>,
    /// The removed threads.
    #[serde(default)]
    pub threads: Vec<Id>,
    /// The removed face notes.
    #[serde(default)]
    pub face_notes: Vec<Id>,
}

/// What an edit did, by entity id text such as `Face(3v1)`, from a kernel
/// [`OperationRecord`](golf_core::part::OperationRecord).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The entities the edit made.
    pub made: Vec<String>,
    /// The entities the edit changed.
    pub changed: Vec<String>,
    /// The entities the edit removed.
    pub removed: Vec<String>,
    /// The entity each entity of the result came from, where the edit recorded one.
    pub sources: Vec<RecordSource>,
    /// For a Boolean, the bodies each result body came from: those of the target part, then
    /// those of the tool, each list in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_operands: Option<[Vec<RecordSource>; 2]>,
}

/// The entity an entity of an edit's result came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordSource {
    /// The entity of the result, as id text such as `Face(3v1)`.
    pub entity: String,
    /// The source part version.
    pub part: PartRevision,
    /// The source entity, as id text.
    pub from: String,
}
