/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A compiled, unit-checked system model: signals, states, clocks, events and a lumped physical
//! network, run natively from a [`ModelSpec`].
//!
//! A host describes the system as a [`ModelSpec`], usually JSON. Its parts are:
//!
//! - parameters and inputs, which the host sets;
//! - signals, expressions of other variables, and continuous states with their derivatives;
//! - clocks with discrete variables and delays, modes, events and timed events, and trajectories;
//! - a network of nodes and elements in the translational, rotational, electrical, hydraulic and
//!   thermal domains;
//! - monitors, which reduce a variable over the run to one result, and a recording plan.
//!
//! [`Model::compile`] (or [`Model::from_json`]) checks the spec, its units and its dimensions,
//! and gives a [`Model`] or an [`Error`] that names the item at fault. A [`Run`] simulates a
//! model from time 0. It advances by time or by steps, reads and sets variables by id, and gives
//! [`MonitorResult`]s, the [`Recording`], the network's [`Energy`] balance and a [`Checkpoint`]
//! to continue from. [`Run::operating_point`] solves for a steady state.
//! [`Run::export`] writes a [`SystemRecordingFile`] that a viewer plays back.
//!
//! # Units
//!
//! Every variable has a declared [`Unit`], read from text such as `"mm"` or `"N·m/s"` (see
//! [`Unit::parse`]). Values are set and read in that unit; the model holds them in SI. Time is in
//! seconds.
//!
//! # Examples
//!
//! A state that decays at a rate set by a parameter, run for two seconds:
//!
//! ```
//! use std::sync::Arc;
//! use std::sync::atomic::AtomicBool;
//!
//! use golf_simulation_system::Model;
//! use golf_simulation_system::Run;
//!
//! let model = Model::from_json(
//!     r#"{
//!         "schema": 1,
//!         "name": "decay",
//!         "settings": {"timestep": 0.001, "method": "rk4"},
//!         "parameters": [{"id": "rate", "unit": "1/s", "value": 0.5}],
//!         "states": [{
//!             "id": "x", "unit": "mm",
//!             "initial": {"c": 100, "u": "mm"},
//!             "derivative": {"op": "neg", "args": [
//!                 {"op": "mul", "args": [{"ref": "rate"}, {"ref": "x"}]}
//!             ]}
//!         }],
//!         "monitors": [{"id": "lowest", "kind": "min", "expr": {"ref": "x"}}]
//!     }"#,
//! )?;
//! let mut run = Run::new(Arc::new(model));
//! let progress = run.advance(2., &AtomicBool::new(false))?;
//! assert!(progress.complete);
//! // x = 100 mm · e^(-0.5 · 2); RK4's error at this step is far below 1e-6 mm.
//! assert!((run.value("x")? - 100. * (-1f64).exp()).abs() < 1e-6);
//! assert_eq!(run.monitors()[0].id, "lowest");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod compile;
mod events;
mod expr;
mod linalg;
mod metadata;
mod monitor;
mod network;
mod operating_point;
mod record;
mod run;
pub mod spec;
pub mod units;

use std::fmt;

pub use compile::Model;
pub use compile::Owner;
pub use compile::VarKind;
pub use events::ActionRecord;
pub use events::EventRecord;
pub use metadata::Digests;
pub use metadata::ElementMeta;
pub use metadata::EventMeta;
pub use metadata::GroupKind;
pub use metadata::GroupMeta;
pub use metadata::Metadata;
pub use metadata::MonitorMeta;
pub use metadata::NodeMeta;
pub use metadata::ParameterMeta;
pub use metadata::TermMeta;
pub use metadata::VariableMeta;
pub use monitor::MonitorResult;
pub use network::Energy;
pub use operating_point::OperatingPoint;
pub use operating_point::OperatingPointError;
pub use operating_point::Residual;
pub use operating_point::SolvedValue;
pub use record::ExaggerationView;
pub use record::ExportError;
pub use record::ExportSpec;
pub use record::FullRateSeries;
pub use record::Interval;
pub use record::LineStyle;
pub use record::MeasureView;
pub use record::Motion;
pub use record::MotionKind;
pub use record::RECORDING_FILE_FORMAT;
pub use record::RECORDING_FILE_PLAIN_VERSION;
pub use record::RECORDING_FILE_VERSION;
pub use record::Recording;
pub use record::RecordingBody;
pub use record::RecordingPart;
pub use record::ScopeLimit;
pub use record::ScopeSeries;
pub use record::ScopeView;
pub use record::Segment;
pub use record::Sense;
pub use record::Series;
pub use record::SystemRecordingFile;
pub use record::TraceView;
pub use record::Views;
pub use run::CHECKPOINT_SCHEMA;
pub use run::Checkpoint;
pub use run::CheckpointMismatch;
pub use run::Diagnostics;
pub use run::ParameterChange;
pub use run::Progress;
pub use run::Run;
pub use run::Status;
pub use spec::*;
pub use units::Dim;
pub use units::Unit;
pub use units::UnitError;

/// [`std::result::Result`] with this crate's [`Error`] by default.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Where a definition comes from in the host's model.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    /// The path of the [`ComponentSpec`] the definition belongs to.
    pub component: Option<String>,
    /// Where the host defined it, such as `"model.py:12"`; the component's source when the
    /// definition has none.
    pub source: Option<String>,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.component, &self.source) {
            (Some(c), Some(s)) => write!(f, "component {c}, {s}"),
            (Some(c), None) => write!(f, "component {c}"),
            (None, Some(s)) => write!(f, "{s}"),
            (None, None) => f.write_str("no source"),
        }
    }
}

/// One variable of an algebraic loop.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopMember {
    /// The variable's id, or the network stage that takes part.
    pub id: String,
    /// Where the variable is defined.
    pub origin: Origin,
}

fn format_loop(members: &[LoopMember]) -> String {
    let mut parts = members
        .iter()
        .map(|m| match m.origin == Origin::default() {
            true => m.id.clone(),
            false => format!("{} ({})", m.id, m.origin),
        })
        .collect::<Vec<_>>();
    if let Some(first) = members.first() {
        parts.push(first.id.clone());
    }
    parts.join(" -> ")
}

fn format_via(via: &[String]) -> String {
    match via.is_empty() {
        true => String::new(),
        false => format!(" through {}", via.join(" -> ")),
    }
}

/// Why compiling a [`ModelSpec`] or an operation on a [`Run`] fails.
///
/// Compile errors name the spec item at fault by its JSON path, such as `signals[2].expr`, and
/// its [`Origin`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// JSON text is not a spec or checkpoint, or a value cannot be written as JSON.
    #[error("invalid JSON spec: {0}")]
    Json(#[from] serde_json::Error),
    /// The spec's [`schema`](ModelSpec::schema) is not [`SCHEMA`].
    #[error("spec schema {found} is not supported (expected {expected})")]
    Schema {
        /// The spec's schema.
        found: u32,
        /// The schema this crate reads.
        expected: u32,
    },
    /// A [`Settings`] value is out of range.
    #[error("setting {name} = {value} is invalid: {requirement}")]
    Setting {
        /// The setting's field name.
        name: &'static str,
        /// The value given.
        value: f64,
        /// What the value must be, such as "positive".
        requirement: &'static str,
    },
    /// A unit's text cannot be read.
    #[error("{path}: {source}")]
    Unit {
        /// The spec path of the item with the unit.
        path: String,
        /// Why the text is not a unit.
        source: UnitError,
    },
    /// Two definitions have the same id.
    #[error(transparent)]
    Duplicate(Box<DuplicateDetails>),
    /// An item refers to a variable, clock, table, node or component that does not exist.
    #[error(transparent)]
    Unknown(Box<UnknownDetails>),
    /// An expression's dimension is not that of its variable's declared unit.
    #[error(transparent)]
    DeclaredUnit(Box<DeclaredUnitDetails>),
    /// An operation in an expression has arguments of the wrong dimensions.
    #[error(transparent)]
    ExprUnits(Box<ExprUnitsDetails>),
    /// An expression has another problem, such as an unknown operation.
    #[error(transparent)]
    Expression(Box<ExpressionDetails>),
    /// Signals, or signals and the network, depend on each other in a cycle with no state or delay
    /// between them. Holds the cycle in order.
    #[error("algebraic loop: {}", format_loop(.0))]
    AlgebraicLoop(Vec<LoopMember>),
    /// A spec item, or the network, is not valid outside its expressions.
    #[error(transparent)]
    Invalid(Box<InvalidDetails>),
    /// A network element's law reads the across value of a node the network solves for.
    #[error(transparent)]
    ImplicitRelation(Box<ImplicitRelationDetails>),
    /// A run was asked for a variable id the model does not have.
    #[error("unknown variable {0:?}")]
    UnknownVariable(String),
    /// A run was asked to set a variable of another kind, such as a signal as an input.
    #[error("{id} is a {kind}, not {expected}")]
    WrongKind {
        /// The variable's id.
        id: String,
        /// The variable's kind, as [`VarKind::name`] gives it.
        kind: &'static str,
        /// The kind the operation needs.
        expected: &'static str,
    },
    /// A value given to a run is not finite.
    #[error("value {value} for {id} is not finite")]
    NotFinite {
        /// The variable's id, or the argument's name.
        id: String,
        /// The value given.
        value: f64,
    },
    /// [`Run::advance`] was asked to advance by a negative time.
    #[error("cannot advance by a negative time, {seconds} s")]
    NegativeTime {
        /// The time given, in seconds.
        seconds: f64,
    },
    /// A parameter of [`ChangeClass::Rebuild`] cannot change in a run: change the spec and
    /// compile a new model.
    #[error("parameter {id} needs a rebuilt model to change")]
    NeedsRebuild {
        /// The parameter's id.
        id: String,
    },
    /// A step failed, or a run that had failed was asked to advance. The run's [`Status`] is
    /// [`Status::Failed`] with the same values.
    #[error("the run failed at t = {time} s: {reason} ({})", .variables.join(", "))]
    Failed {
        /// When the step failed, in seconds.
        time: f64,
        /// What went wrong.
        reason: String,
        /// Ids of the variables or spec paths involved.
        variables: Vec<String>,
    },
    /// A run that a `stop` action ended was asked to advance.
    #[error("the run stopped at t = {time} s: {message}")]
    Stopped {
        /// When the action applied, in seconds.
        time: f64,
        /// The action's message.
        message: String,
    },
    /// A [`Checkpoint`] does not fit the run's model, or is not consistent in itself.
    #[error("checkpoint {what} {found} does not match {expected}")]
    Checkpoint {
        /// What differs.
        what: CheckpointMismatch,
        /// The value the run needs.
        expected: String,
        /// The checkpoint's value.
        found: String,
    },
    /// An [`OperatingPoint`] was solved for another model.
    #[error("the operating point's model digest {found} is not the model's {expected}")]
    OperatingPointModel {
        /// The model's [`Digests::model`].
        expected: String,
        /// The operating point's [`model_digest`](OperatingPoint::model_digest).
        found: String,
    },
    /// An [`ExportSpec`] does not fit the run's recording.
    #[error("export: {0}")]
    Export(#[from] record::ExportError),
    /// [`Run::operating_point`] cannot solve its spec.
    #[error("operating point: {0}")]
    OperatingPoint(#[from] operating_point::OperatingPointError),
}

/// Two definitions with the same id.
#[derive(Debug, thiserror::Error)]
#[error("{id} is defined twice: by {first} and by {second}")]
pub struct DuplicateDetails {
    /// The id.
    pub id: String,
    /// Where the first definition is.
    pub first: Origin,
    /// Where the second definition is.
    pub second: Origin,
}

/// A reference to a variable, clock, table, node or component that does not exist.
#[derive(Debug, thiserror::Error)]
#[error("{variable} ({path}, {origin}) refers to unknown {kind} {id:?}")]
pub struct UnknownDetails {
    /// The id of the item with the reference.
    pub variable: String,
    /// The spec path of the reference.
    pub path: String,
    /// Where the item is defined.
    pub origin: Origin,
    /// What the reference names: `"variable"`, `"clock"`, `"table"`, `"node"` or `"component"`.
    pub kind: &'static str,
    /// The id that does not exist.
    pub id: String,
}

/// An expression whose dimension is not that of its variable's declared unit.
#[derive(Debug, thiserror::Error)]
#[error(
    "{variable} ({path}, {origin}) is declared in {declared} ({declared_dim}) but its \
     expression is in {found}"
)]
pub struct DeclaredUnitDetails {
    /// The variable's id.
    pub variable: String,
    /// The spec path of the expression.
    pub path: String,
    /// Where the variable is defined.
    pub origin: Origin,
    /// The declared unit's text.
    pub declared: String,
    /// The declared unit's dimension.
    pub declared_dim: Dim,
    /// The expression's dimension.
    pub found: Dim,
}

/// An operation whose arguments have the wrong dimensions.
#[derive(Debug, thiserror::Error)]
#[error("{variable} ({path}, {origin}): {op} needs {requirement}, got {found}")]
pub struct ExprUnitsDetails {
    /// The id of the item with the expression.
    pub variable: String,
    /// The spec path of the expression.
    pub path: String,
    /// Where the item is defined.
    pub origin: Origin,
    /// The operation.
    pub op: String,
    /// What the operation needs, such as "equal units".
    pub requirement: String,
    /// The dimensions it got.
    pub found: String,
}

/// An expression with a problem other than its dimensions.
#[derive(Debug, thiserror::Error)]
#[error("{variable} ({path}, {origin}): {problem}")]
pub struct ExpressionDetails {
    /// The id of the item with the expression.
    pub variable: String,
    /// The spec path of the expression.
    pub path: String,
    /// Where the item is defined.
    pub origin: Origin,
    /// What is wrong.
    pub problem: ExprProblem,
}

/// A spec item that is not valid, outside its expressions.
#[derive(Debug, thiserror::Error)]
#[error("{path} ({origin}): {problem}")]
pub struct InvalidDetails {
    /// The spec path of the item.
    pub path: String,
    /// Where the item is defined.
    pub origin: Origin,
    /// What is wrong.
    pub problem: Problem,
}

/// A network element whose law reads the across value of a node without storage.
///
/// The network solves such a node's across value from its linear elements, so an expression of
/// it would be an implicit equation, which the model does not solve.
#[derive(Debug, thiserror::Error)]
#[error(
    "network element {element} ({origin}) reads {node}.across{}: node {node} has no storage, \
     so its across value is solved from linear elements and this expression would be an \
     implicit constitutive relation",
    format_via(.via)
)]
pub struct ImplicitRelationDetails {
    /// The element's id.
    pub element: String,
    /// Where the element is defined.
    pub origin: Origin,
    /// The node whose across value it reads.
    pub node: String,
    /// The signals through which it reads it, in order; empty when it reads it directly.
    pub via: Vec<String>,
}

macro_rules! boxed_error_from {
    ($($details:ident => $variant:ident),* $(,)?) => {$(
        impl From<$details> for Error {
            fn from(details: $details) -> Error {
                Error::$variant(Box::new(details))
            }
        }
    )*};
}

boxed_error_from! {
    DuplicateDetails => Duplicate,
    UnknownDetails => Unknown,
    DeclaredUnitDetails => DeclaredUnit,
    ExprUnitsDetails => ExprUnits,
    ExpressionDetails => Expression,
    InvalidDetails => Invalid,
    ImplicitRelationDetails => ImplicitRelation,
}

/// A problem in one expression, found at compile.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ExprProblem {
    /// The operation's name is not known.
    #[error("unknown operation {0:?}")]
    UnknownOp(String),
    /// The operation has the wrong number of arguments.
    #[error("{op} takes {expected} arguments, got {found}")]
    Arity {
        /// The operation.
        op: String,
        /// The number it takes, such as "2" or "at least 1".
        expected: &'static str,
        /// The number it got.
        found: usize,
    },
    /// A `noise` operation is outside a discrete update or a delay input.
    #[error("noise is allowed only in discrete updates and delay inputs")]
    NoiseNotAllowed,
    /// The operation lacks a field it needs, such as a table's name.
    #[error("{op} needs a {field}")]
    MissingField {
        /// The operation.
        op: String,
        /// The field it needs.
        field: &'static str,
    },
    /// `pow` of a base with a dimension has an exponent that is not a constant integer.
    #[error("pow of a base in {base} needs a constant integer exponent")]
    PowExponent {
        /// The base's dimension.
        base: Dim,
    },
    /// An initial value reads the named variable, which is not a parameter, input, mode, time or
    /// trajectory output.
    #[error(
        "an initial value may read only parameters, inputs, modes, time and trajectories, not {0}"
    )]
    InitialReads(String),
    /// An expression of the named item, such as a network element's ratio, that may read only
    /// parameters reads another variable.
    #[error("{0} may read only parameters and constants")]
    ParametersOnly(String),
}

/// A problem with one spec item that is not in an expression.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Problem {
    /// A table has fewer than two points, x and y of different lengths, or x not increasing.
    #[error("table needs at least two points, equal x and y lengths and increasing x")]
    BadTable,
    /// A clock's period is not positive and finite, or its phase is negative.
    #[error("clock period must be positive and finite and phase non-negative")]
    BadClock,
    /// A trajectory's pieces are out of order, overlap, or do not give one polynomial for each
    /// output.
    #[error("trajectory pieces must be ordered, not overlap, and give one polynomial per output")]
    BadTrajectory,
    /// A number in the spec, such as a parameter's value, is not finite.
    #[error("value {0} is not finite")]
    NotFinite(f64),
    /// A `window_mean_max` monitor's window is missing, or not positive and finite.
    #[error("window must be positive for window_mean_max")]
    BadWindow,
    /// The recording interval is not positive and finite.
    #[error("record interval must be positive")]
    BadInterval,
    /// A full-rate recording window does not have finite times with 0 ≤ start ≤ end.
    #[error("a full-rate window needs finite times with 0 ≤ start ≤ end")]
    BadRecordWindow,
    /// The named mechanical node has no storage, and no ideal transformer joins it to a node
    /// that has.
    #[error(
        "mechanical node {0} has no storage and no ideal transformer joins it to a node with \
         storage (massless node)"
    )]
    MasslessNode(String),
    /// A loop of ideal transformers and locks, described in the text, whose ratios do not
    /// multiply to 1.
    #[error("constraint loop {0} is inconsistent: its ratios do not multiply to 1")]
    InconsistentLoop(String),
    /// The network's node equations cannot be solved; the text names the node or element at
    /// fault.
    #[error(
        "the node equations are singular at {0}: a node without storage needs a path of \
         resistors, sources or transformers to a node with storage or a reference"
    )]
    SingularNetwork(String),
    /// An element or node is joined to nodes it cannot use, such as an element of one domain
    /// joined to nodes of another.
    #[error("{kind} {id} needs {requirement}")]
    Terminals {
        /// The element's or node's kind.
        kind: &'static str,
        /// Its id.
        id: String,
        /// What it needs, such as "mechanical nodes".
        requirement: &'static str,
    },
    /// The element (first) would fix the across value of a node with storage (second).
    #[error("{0} would fix the across value of node {1}, which has storage (derivative causality)")]
    DerivativeCausality(String, String),
    /// The named element joins a gauge hydraulic node and an absolute one.
    #[error("{0} connects gauge and absolute hydraulic nodes")]
    PressureReference(String),
    /// The named node has an initial position but is not mechanical.
    #[error("node {0} is not mechanical and has no position")]
    NoPosition(String),
    /// A reference node is given what it cannot hold, such as a storage element or an initial
    /// value; the text names it.
    #[error("a reference node cannot hold {0}")]
    ReferenceNode(String),
    /// A discrete variable has an update without a clock, or a clock without an update.
    #[error("a discrete variable needs both update and clock, or neither")]
    DiscreteClock,
}
