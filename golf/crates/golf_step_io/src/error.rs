/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::GeometryError;
use golf_step::DecodeError;
use golf_step::Id;
use golf_step::ParseError;

/// The error from [`read`](crate::read) and [`read_data`](crate::read_data) when a file can't be
/// loaded at all. Problems with single instances are [`ReadWarning`]s instead.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ReadError {
    /// The assembly could not be built: a placement in the product structure is not a finite
    /// rigid transform ([`AssemblyError::Placement`](golf_core::part::AssemblyError::Placement)),
    /// or the assembly refused a node or body.
    #[error(transparent)]
    Assembly(#[from] golf_core::part::AssemblyError),
    /// The text is not a STEP physical file: any [`ParseError`] case.
    #[error(transparent)]
    Parse(#[from] ParseError),
}

/// Something in a file that was skipped, or read less accurately than its tolerance, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadWarning {
    /// The instance concerned, where there is one.
    pub id: Option<Id>,
    /// What went wrong.
    pub problem: Problem,
}

impl core::fmt::Display for ReadWarning {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.id {
            Some(id) => write!(f, "#{id}: {}", self.problem),
            None => write!(f, "{}", self.problem),
        }
    }
}

impl std::error::Error for ReadWarning {}

/// The kind of instance that was expected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceKind {
    /// A curve, such as an edge's geometry.
    Curve,
    /// A surface, such as a face's geometry.
    Surface,
    /// A solid or surface model that holds shells.
    Solid,
    /// A shell of faces.
    Shell,
    /// A face.
    Face,
    /// A face's bound: a loop of edges or a polygon.
    Bound,
}

impl core::fmt::Display for InstanceKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            InstanceKind::Curve => "curve",
            InstanceKind::Surface => "surface",
            InstanceKind::Solid => "solid",
            InstanceKind::Shell => "shell",
            InstanceKind::Face => "face",
            InstanceKind::Bound => "bound",
        })
    }
}

/// What went wrong with an instance.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Problem {
    /// Building the part from what was read failed: any
    /// [`OperationError`](golf_core::part::OperationError).
    #[error(transparent)]
    Operation(#[from] golf_core::part::OperationError),
    /// An instance or parameter is missing or of the wrong kind: any [`DecodeError`].
    #[error(transparent)]
    Decode(#[from] DecodeError),
    /// A curve or surface could not be made from the values read: any [`GeometryError`].
    #[error(transparent)]
    Geometry(#[from] GeometryError),
    /// A search for a nearest point failed, such as one that needs more than
    /// [`ReadOptions::search_limit`](crate::ReadOptions::search_limit):
    /// [`ProjectError::SearchLimit`](golf_core::geometry::ProjectError::SearchLimit). The solid is
    /// left out.
    #[error(transparent)]
    Project(#[from] golf_core::geometry::ProjectError),
    /// The part refused a record: any [`PartError`](golf_core::part::PartError).
    #[error("the part could not take it: {0}")]
    Part(#[from] golf_core::part::PartError),
    /// A faceted face could not be made: any [`FacetError`](golf_facets::FacetError).
    #[error(transparent)]
    Facets(#[from] golf_facets::FacetError),
    /// An instance the parser skipped.
    #[error("line {line}: {message}")]
    Parse {
        /// The line the instance starts on, counted from 1.
        line: usize,
        /// What was expected, and the text near the error.
        message: String,
    },

    /// An entity of a kind the reader does not read, by its name.
    #[error("the {kind} {name} isn't supported")]
    Unsupported {
        /// The kind of instance expected.
        kind: InstanceKind,
        /// The entity's name, as [`Entity::name`](golf_step::Entity::name) gives it.
        name: String,
    },
    /// A void faced out of the cavity even after applying the shell's orientation.
    #[error("reversed an outward-facing void shell to enclose the cavity")]
    ReversedVoid,
    /// A face's fitted pcurve was repaired without changing its spatial geometry or tolerances.
    #[error("repaired crossing face trims within the existing measured edge gap")]
    RepairedFaceTrims,
    /// A faceted face with more than one bound.
    #[error("a faceted face with holes isn't supported")]
    FacetedHoles,
    /// An edge that starts and ends at one vertex, on a curve whose ends do not meet.
    #[error("a closed edge on a curve whose ends do not meet isn't supported")]
    ClosedOpenCurve,
    /// A `MAPPED_ITEM` whose mapping can't be read as one set of axes placed onto another.
    #[error("a MAPPED_ITEM not mapping one set of axes onto another isn't supported")]
    Mapping,
    /// Items of shape representations of a kind the reader does not read, as wires, points and
    /// meshes are, by entity name: the warning names the first.
    #[error("{count} {name} items of shape representations are not read")]
    Unread {
        /// The first entity name.
        name: String,
        /// How many items are not read.
        count: usize,
    },

    /// A `CARTESIAN_POINT` with fewer coordinates than needed.
    #[error("{found} coordinates, not {needed}")]
    Coordinates {
        /// The number of coordinates in the file.
        found: usize,
        /// The number needed: 2 or 3.
        needed: usize,
    },
    /// A `DIRECTION` with fewer than 3 ratios; the value is how many it has.
    #[error("{0} ratios, not 3")]
    Ratios(usize),
    /// A `DIRECTION` whose ratios are all zero.
    #[error("a zero direction")]
    ZeroDirection,
    /// An axis placement whose reference direction is parallel to its axis.
    #[error("its reference direction is along its axis")]
    ReferenceAlongAxis,
    /// A `LINE` whose vector has zero length.
    #[error("a line with no direction")]
    LineDirection,
    /// A surface of revolution whose profile lies on its axis.
    #[error("its profile lies on its axis")]
    ProfileOnAxis,
    /// A B-spline surface's control points are not a list of lists.
    #[error("control points aren't a list of lists")]
    ControlRows,
    /// A B-spline control point is not a reference.
    #[error("a control point isn't a reference")]
    ControlPoint,
    /// A B-spline surface's rows of control points differ in length.
    #[error("rows of control points of different lengths")]
    RowLengths,
    /// A rational B-spline surface's weights are not a list of lists.
    #[error("weights aren't a list of lists")]
    WeightRows,
    /// A rational B-spline weight is not a number.
    #[error("a weight isn't a number")]
    Weight,
    /// A rational B-spline's weights do not match its control points one for one.
    #[error("its weights are not one for each control point")]
    WeightCount,
    /// A B-spline degree below 1; the value is the degree in the file.
    #[error("degree {0}")]
    Degree(i64),
    /// A B-spline with no more control points than its degree.
    #[error("{count} control points are too few for degree {degree}")]
    TooFewPoints {
        /// The number of control points.
        count: usize,
        /// The degree.
        degree: usize,
    },
    /// A B-spline whose lists of knot multiplicities and knot values differ in length.
    #[error("{multiplicities} knot multiplicities for {knots} knots")]
    Multiplicities {
        /// The number of multiplicities.
        multiplicities: usize,
        /// The number of knot values.
        knots: usize,
    },
    /// A B-spline knot multiplicity below 1 or above the degree plus 1.
    #[error("a knot multiplicity of {multiplicity} for degree {degree}")]
    Multiplicity {
        /// The multiplicity in the file.
        multiplicity: i64,
        /// The degree.
        degree: usize,
    },
    /// A B-spline whose knot multiplicities do not add up to its control points plus its degree
    /// plus 1.
    #[error("{sum} knots for {count} control points of degree {degree}")]
    KnotCount {
        /// The sum of the multiplicities.
        sum: usize,
        /// The number of control points.
        count: usize,
        /// The degree.
        degree: usize,
    },
    /// An edge on a line whose end vertex is before its start along the line; the value is how
    /// far, in millimetres.
    #[error("its vertices are {0} apart the wrong way along its line")]
    WrongWay(f64),
    /// An edge on a curve whose ends do not meet, with its end vertex before its start.
    #[error("its vertices are in the wrong order along its curve ({low} to {high})")]
    WrongOrder {
        /// The parameter of the start vertex on the curve.
        low: f64,
        /// The parameter of the end vertex on the curve.
        high: f64,
    },
    /// A faceted face's polygon that can't be split into triangles.
    #[error("a polygon that does not split into triangles")]
    Polygon,
    /// A length or coordinate, in millimetres, larger than
    /// [`ReadOptions::max_length`](crate::ReadOptions::max_length).
    #[error("a length of {length} mm is larger than the limit of {limit} mm")]
    TooLarge {
        /// The length, in millimetres.
        length: f64,
        /// The limit it is over, in millimetres.
        limit: f64,
    },

    /// An edge whose curve between its vertices is no longer than the tolerance. It is left out.
    #[error("the edge is shorter than the tolerance, so it is left out")]
    ShortEdge,
    /// A loop whose edges are all left out as too short. The loop is left out.
    #[error("every edge of a loop is shorter than the tolerance, so it bounds nothing")]
    EmptyLoop,
    /// A face no wider than its representation's uncertainty, collapsed to one of its long sides;
    /// the value is its width, in millimetres.
    #[error(
        "the face is no wider than the file's tolerance ({0} mm across), so it is collapsed to one \
         of its sides"
    )]
    Sliver(f64),
    /// A face no wider than its representation's uncertainty that is kept at a tenth of its width,
    /// as collapsing it would not join the faces beside it; the value is its width, in
    /// millimetres.
    #[error(
        "the face is no wider than the file's tolerance ({0} mm across), but collapsing it would \
         not join the faces beside it within that, so it is kept at a tenth of its width"
    )]
    SliverKept(f64),
    /// A component usage with no placement. The component is left out.
    #[error("the component has no placement, so it is left out")]
    Unplaced,
    /// A component usage whose placement could not be read. The component is left out.
    #[error("the component's placement could not be read, so it is left out")]
    UnreadPlacement,
    /// A component usage that makes a product a component of itself. It is left out.
    #[error("the component is one of its own ancestors, so it is left out")]
    Cycle,
    /// A solid in a file with products that no product holds. It is left out.
    #[error("no product reaches the solid, so it is left out")]
    Unreached,
    /// A solid whose products are never placed in the assembly. It is left out.
    #[error("no product placed in the assembly holds the solid, so it is left out")]
    NotPlaced,
    /// Product structure that nests more than 64 levels deep. The deeper components are left out.
    #[error("its assembly nests too deep")]
    AssemblyDepth,
    /// Mapped items that nest more than 16 levels deep, as a cycle of them does. The deeper items
    /// are left out.
    #[error("mapped items nest too deep (a cycle?)")]
    MappedDepth,

    /// A thread's designation or numbers that golf does not list or refuses: any
    /// [`ThreadError`](golf_threads::ThreadError). The thread is left out.
    #[error(transparent)]
    Thread(#[from] golf_threads::ThreadError),
    /// A question about a thread's faces that could not be answered: any
    /// [`FaceError`](golf_core::geometry::FaceError). The thread is left out.
    #[error(transparent)]
    Face(#[from] golf_core::geometry::FaceError),
    /// A thread attribute without the item named, or with a value golf does not write there. The
    /// thread is left out.
    #[error("the thread has no {0} that golf reads, so it is left out")]
    ThreadItem(String),
    /// A thread whose class is for the other side from the faces it lies on: an external class
    /// in a hole, or an internal one on a shaft. The thread is left out.
    #[error("the thread's class is for the other side from its faces, so it is left out")]
    ThreadSide,
    /// A hole callout whose diameter is not the nominal diameter of the thread its text names.
    /// The thread is left out.
    #[error("the callout's diameter of {nominal} mm is not {designation}'s, so it is left out")]
    ThreadNominal {
        /// The designation the callout's text names.
        designation: String,
        /// The callout's diameter, in millimetres.
        nominal: f64,
    },
    /// A thread no face read lies under: its faces were left out, or no hole read is on its axis.
    /// The thread is left out.
    #[error("no face read lies under the thread, so it is left out")]
    ThreadNotPlaced,
    /// A thread whose spec does not fit the cylinder it lies on: a diameter outside
    /// [`Spec::recorded_diameters`](golf_threads::Spec::recorded_diameters) by more than
    /// [`diameter_allowance`](golf_threads::diameter_allowance). The thread is left out, and its
    /// callout stays on the faces as a face note.
    #[error(
        "{designation} thread on a Ø{} face does not fit: on a {} it needs Ø{} to {}, so it is left out",
        mm(*diameter),
        match side { golf_threads::Side::External => "shaft", golf_threads::Side::Internal => "hole" },
        mm(diameters[0]),
        mm(diameters[1])
    )]
    ThreadMisfit {
        /// The thread's callout.
        designation: String,
        /// The side of the cylinder: outside a shaft or inside a hole.
        side: golf_threads::Side,
        /// The cylinder's diameter, in millimetres.
        diameter: f64,
        /// The least and greatest diameters the thread takes on that side, in millimetres.
        diameters: [f64; 2],
    },
}

/// A length for a message, in millimetres: to a ten-thousandth, with no trailing zeros.
fn mm(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" => "0".to_owned(),
        _ => text.to_owned(),
    }
}

/// A problem with instance `id`.
pub(crate) fn problem(id: Id, problem: impl Into<Problem>) -> ReadWarning {
    ReadWarning {
        id: Some(id),
        problem: problem.into(),
    }
}

/// An entity `id` of a kind the reader does not read where it expects a `kind`.
pub(crate) fn unsupported(id: Id, kind: InstanceKind, name: String) -> ReadWarning {
    problem(id, Problem::Unsupported { kind, name })
}

/// Results of reading one instance: a warning naming it on failure.
pub(crate) type Read<T> = Result<T, ReadWarning>;

/// Attaches `id` to an error.
pub(crate) trait At<T> {
    fn at(self, id: Id) -> Read<T>;
}

impl<T, E: Into<Problem>> At<T> for Result<T, E> {
    fn at(self, id: Id) -> Read<T> {
        self.map_err(|e| problem(id, e))
    }
}
