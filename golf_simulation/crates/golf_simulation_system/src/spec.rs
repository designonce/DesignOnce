/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The model spec: the JSON description of a system model that [`Model::compile`] and
//! [`Model::from_json`] read.
//!
//! A [`ModelSpec`] names every variable of the model: [`ParameterSpec`]s, [`InputSpec`]s,
//! [`SignalSpec`]s, [`StateSpec`]s, clocked [`DiscreteSpec`]s and [`DelaySpec`]s, [`ModeSpec`]s
//! and [`TrajectorySpec`] outputs, and the variables of its lumped physical [`NetworkSpec`]. Each
//! value is an [`Expr`] over these variables, checked for units when the model compiles.
//! [`EventSpec`]s and [`TimedEventSpec`]s change the model during a run with [`ActionSpec`]s,
//! [`MonitorSpec`]s measure it, and a [`RecordSpec`] says what to record.
//!
//! Units are text that [`Unit::parse`] reads, such as `"m/s"` or `"N·m"`; an empty unit means
//! dimensionless. Values in a declared unit are converted to SI when the model compiles. Every
//! item also re-exports at the crate root.
//!
//! [`Model::compile`]: crate::Model::compile
//! [`Model::from_json`]: crate::Model::from_json
//! [`Unit::parse`]: crate::units::Unit::parse

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;

/// The version of the spec format this crate reads. [`Model::compile`](crate::Model::compile)
/// refuses a [`ModelSpec`] with another [`schema`](ModelSpec::schema) with
/// [`Error::Schema`](crate::Error::Schema).
pub const SCHEMA: u32 = 1;

/// A whole system model: its settings, variables, network, events, monitors and recording.
///
/// Every variable id is unique across all lists, including the ids the network declares. The
/// variable `time`, in s, is always defined.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelSpec {
    /// The spec format version; must be [`SCHEMA`].
    pub schema: u32,
    /// The model's name, shown in its [`Metadata`](crate::Metadata).
    pub name: String,
    /// How the model runs: timestep, integration method and solver limits.
    #[serde(default)]
    pub settings: Settings,
    /// The model's subsystems, for viewers. Only their [`source`](ComponentSpec::source) affects
    /// compiling.
    #[serde(default)]
    pub components: Vec<ComponentSpec>,
    /// Constant values the host can change between or during runs.
    #[serde(default)]
    pub parameters: Vec<ParameterSpec>,
    /// Lookup tables that [`Expr::lookup`] reads.
    #[serde(default)]
    pub tables: Vec<TableSpec>,
    /// Values the host or an action sets.
    #[serde(default)]
    pub inputs: Vec<InputSpec>,
    /// Variables computed from an expression at each evaluation.
    #[serde(default)]
    pub signals: Vec<SignalSpec>,
    /// Continuous states, integrated from their derivatives.
    #[serde(default)]
    pub states: Vec<StateSpec>,
    /// Periodic clocks that update discrete variables and delays.
    #[serde(default)]
    pub clocks: Vec<ClockSpec>,
    /// Variables that change only at clock ticks or by actions.
    #[serde(default)]
    pub discrete: Vec<DiscreteSpec>,
    /// Variables that repeat a clocked input a number of ticks later.
    #[serde(default)]
    pub delays: Vec<DelaySpec>,
    /// Boolean variables that actions switch.
    #[serde(default)]
    pub modes: Vec<ModeSpec>,
    /// Events that fire when an expression crosses zero.
    #[serde(default)]
    pub events: Vec<EventSpec>,
    /// Events that fire at a fixed time.
    #[serde(default)]
    pub timed_events: Vec<TimedEventSpec>,
    /// Piecewise-polynomial functions of time.
    #[serde(default)]
    pub trajectories: Vec<TrajectorySpec>,
    /// The lumped physical network of nodes and elements.
    #[serde(default)]
    pub network: NetworkSpec,
    /// Measurements taken over the run.
    #[serde(default)]
    pub monitors: Vec<MonitorSpec>,
    /// What the run records; `None` records nothing.
    #[serde(default)]
    pub record: Option<RecordSpec>,
    /// Parts that model variables move. The model checks only that each
    /// [`coordinate`](BodySpec::coordinate) names a variable.
    #[serde(default)]
    pub bodies: Vec<BodySpec>,
}

impl ModelSpec {
    /// A model named `name` with no variables, at the current [`SCHEMA`] and with default
    /// [`Settings`].
    pub fn new(name: impl Into<String>) -> ModelSpec {
        ModelSpec {
            schema: SCHEMA,
            name: name.into(),
            settings: Settings::default(),
            components: Vec::new(),
            parameters: Vec::new(),
            tables: Vec::new(),
            inputs: Vec::new(),
            signals: Vec::new(),
            states: Vec::new(),
            clocks: Vec::new(),
            discrete: Vec::new(),
            delays: Vec::new(),
            modes: Vec::new(),
            events: Vec::new(),
            timed_events: Vec::new(),
            trajectories: Vec::new(),
            network: NetworkSpec::default(),
            monitors: Vec::new(),
            record: None,
            bodies: Vec::new(),
        }
    }
}

/// The method that integrates the continuous states over each step.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// Explicit Euler, except that a state whose derivative is another state (a position)
    /// advances with that state's new value (its new velocity).
    #[default]
    SemiImplicitEuler,
    /// The classic fourth-order Runge–Kutta method.
    Rk4,
    /// The trapezoidal rule, solved at each step by Newton's method within
    /// [`newton_tolerance`](Settings::newton_tolerance) and
    /// [`newton_max_iterations`](Settings::newton_max_iterations).
    ImplicitTrapezoid,
}

/// How a model runs. [`Model::compile`](crate::Model::compile) refuses a value outside the range
/// each field gives with [`Error::Setting`](crate::Error::Setting).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// The fixed step, in s; positive. Events, clock ticks and timed events cut single steps
    /// short. Default 1e-4.
    pub timestep: f64,
    /// The integration method. Default [`Method::SemiImplicitEuler`].
    pub method: Method,
    /// How closely the run locates the time an event's guard crosses, in s; positive. Default
    /// 1e-9.
    pub event_time_tolerance: f64,
    /// How many rounds of events may fire at one time before the run fails; at least 1.
    /// Default 32.
    pub max_event_iterations: u32,
    /// The seed of every noise stream. Default 0.
    pub seed: u64,
    /// [`Method::ImplicitTrapezoid`] stops its Newton iteration when each state's correction is
    /// at most this times (1 + the state's size), in SI units; positive. Default 1e-10.
    pub newton_tolerance: f64,
    /// The most Newton iterations of one [`Method::ImplicitTrapezoid`] step; at least 1.
    /// Default 20.
    pub newton_max_iterations: u32,
}

/// The default of each field, as the field's doc gives it.
impl Default for Settings {
    fn default() -> Settings {
        Settings {
            timestep: 1e-4,
            method: Method::SemiImplicitEuler,
            event_time_tolerance: 1e-9,
            max_event_iterations: 32,
            seed: 0,
            newton_tolerance: 1e-10,
            newton_max_iterations: 20,
        }
    }
}

/// A subsystem of the model, for viewers. [`Metadata`](crate::Metadata) copies it unchanged.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ComponentSpec {
    /// The id that other items' `component` fields give.
    pub path: String,
    /// The component's type, such as the name of the library class that made it.
    pub kind: String,
    /// A name to show in place of the path.
    #[serde(default)]
    pub label: Option<String>,
    /// The [`path`](Self::path) of the component that contains this one.
    #[serde(default)]
    pub parent: Option<String>,
    /// Where the host defined the component, such as a file and line. Items of this component
    /// without their own `source` report this one in errors and metadata.
    #[serde(default)]
    pub source: Option<String>,
    /// The component's connection points.
    #[serde(default)]
    pub ports: Vec<PortSpec>,
}

/// What a [`PortSpec`] connects.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PortDir {
    /// A signal the component reads.
    In,
    /// A signal the component gives.
    Out,
    /// A network node the component's elements connect to.
    Physical,
}

/// A named connection point of a component.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PortSpec {
    /// The port's name within its component.
    pub name: String,
    /// The id of the variable at the port: a signal, or the `<node>.across` variable of a
    /// physical port's node.
    pub var: String,
    /// What the port connects.
    pub dir: PortDir,
}

/// How [`Run::set_parameter`](crate::Run::set_parameter) applies a parameter's new value.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChangeClass {
    /// Takes effect at the next step; the run continues from its current time.
    #[default]
    Live,
    /// Takes effect by resetting the run to time 0, as [`Run::reset`](crate::Run::reset) does.
    Reinitialize,
    /// Needs a new compiled model: [`Run::set_parameter`](crate::Run::set_parameter) refuses the
    /// change with [`Error::NeedsRebuild`](crate::Error::NeedsRebuild).
    Rebuild,
}

/// A named constant the host can change.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ParameterSpec {
    /// The variable id.
    pub id: String,
    /// The unit of `value`; empty means dimensionless.
    #[serde(default)]
    pub unit: String,
    /// The value, in `unit`; finite.
    pub value: f64,
    /// How a change to the value applies during a run.
    #[serde(default)]
    pub change: ChangeClass,
    /// The [`path`](ComponentSpec::path) of the component the parameter belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the parameter, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
    /// Where the value comes from, such as a datasheet; copied to the metadata.
    #[serde(default)]
    pub provenance: Option<String>,
}

/// What a lookup gives outside its table's `x` range.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Extrapolation {
    /// The `y` of the nearest end point.
    #[default]
    Clamp,
    /// The line through the two nearest points.
    Linear,
    /// Above the last point, `y_last · x_last / x`; below the first, clamped.
    ConstantPower,
    /// Nothing: the run fails.
    Error,
}

/// A table of points that [`Expr::lookup`] interpolates linearly.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TableSpec {
    /// The id lookups name; tables have their own ids, apart from variables.
    pub id: String,
    /// The unit of `x`; a lookup's argument must have its dimension.
    #[serde(default)]
    pub x_unit: String,
    /// The unit of `y`, and of a lookup's result.
    #[serde(default)]
    pub y_unit: String,
    /// At least two finite values, strictly increasing.
    pub x: Vec<f64>,
    /// One finite value per entry of `x`.
    pub y: Vec<f64>,
    /// What a lookup gives outside `x`.
    #[serde(default)]
    pub extrapolate: Extrapolation,
}

/// A value the host sets with [`Run::set_input`](crate::Run::set_input), or an action with
/// [`SetInputAction`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputSpec {
    /// The variable id.
    pub id: String,
    /// The unit of `value`; empty means dimensionless.
    #[serde(default)]
    pub unit: String,
    /// The value at the start, in `unit`; finite.
    #[serde(default)]
    pub value: f64,
    /// The [`path`](ComponentSpec::path) of the component the input belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the input, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// A variable computed from an expression at each evaluation. Signals must not read each other
/// in a loop.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SignalSpec {
    /// The variable id.
    pub id: String,
    /// The declared unit; `expr` must have its dimension.
    #[serde(default)]
    pub unit: String,
    /// The signal's value.
    pub expr: Expr,
    /// The [`path`](ComponentSpec::path) of the component the signal belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the signal, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// A continuous state, integrated from its derivative.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StateSpec {
    /// The variable id.
    pub id: String,
    /// The declared unit.
    #[serde(default)]
    pub unit: String,
    /// The value at the start, in the state's dimension. It may read only parameters, inputs,
    /// modes, `time` and trajectory outputs.
    pub initial: Expr,
    /// The rate of change, in the state's dimension per second.
    pub derivative: Expr,
    /// A lower bound: the state does not move below it.
    #[serde(default)]
    pub min: Option<Expr>,
    /// An upper bound: the state does not move above it.
    #[serde(default)]
    pub max: Option<Expr>,
    /// The [`path`](ComponentSpec::path) of the component the state belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the state, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// A periodic clock that updates [`DiscreteSpec`]s and [`DelaySpec`]s at each tick.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClockSpec {
    /// The id that discrete variables and delays name; clocks have their own ids, apart from
    /// variables.
    pub id: String,
    /// The time between ticks, in s; positive and finite.
    pub period: f64,
    /// The time of the first tick, in s; at least 0.
    #[serde(default)]
    pub phase: f64,
}

/// A variable that changes only at ticks of its clock or by a [`SetDiscreteAction`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DiscreteSpec {
    /// The variable id.
    pub id: String,
    /// The declared unit.
    #[serde(default)]
    pub unit: String,
    /// The value at the start. It may read only parameters, inputs, modes, `time` and
    /// trajectory outputs.
    pub initial: Expr,
    /// The new value at each tick of `clock`; it may contain noise. Give both `update` and
    /// `clock`, or neither: without them the value changes only through actions.
    #[serde(default)]
    pub update: Option<Expr>,
    /// The id of the [`ClockSpec`] that runs `update`.
    #[serde(default)]
    pub clock: Option<String>,
    /// The [`path`](ComponentSpec::path) of the component the variable belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the variable, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// A variable that, at each tick of its clock, takes the value its input had `samples` ticks
/// earlier.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DelaySpec {
    /// The variable id.
    pub id: String,
    /// The declared unit.
    #[serde(default)]
    pub unit: String,
    /// The value sampled at each tick; it may contain noise.
    pub input: Expr,
    /// The delay in ticks; 0 takes the input at the current tick.
    pub samples: usize,
    /// The id of the [`ClockSpec`] that samples the input.
    pub clock: String,
    /// The value until the first delayed sample arrives. It may read only parameters, inputs,
    /// modes, `time` and trajectory outputs.
    pub initial: Expr,
    /// The [`path`](ComponentSpec::path) of the component the delay belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the delay, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// A boolean variable, 1 when on and 0 when off, that [`SetModeAction`]s switch.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModeSpec {
    /// The variable id.
    pub id: String,
    /// Whether the mode is on at the start.
    #[serde(default)]
    pub initial: bool,
    /// The [`path`](ComponentSpec::path) of the component the mode belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the mode, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// Which crossings of zero an event or a [`MonitorKind::Crossings`] monitor takes.
///
/// For an event with hysteresis `h`, a crossing is the guard passing `h` upwards or `-h`
/// downwards. A [`Rising`](Self::Rising) or [`Falling`](Self::Falling) event fires again only
/// after its guard has gone back past the other side of the band.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// From negative to positive.
    #[default]
    Rising,
    /// From positive to negative.
    Falling,
    /// Both ways.
    Either,
}

/// An event that fires when its guard crosses zero.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EventSpec {
    /// The id that event records give.
    pub id: String,
    /// The expression whose crossing fires the event; the run locates the crossing's time to
    /// [`event_time_tolerance`](Settings::event_time_tolerance).
    pub guard: Expr,
    /// Which crossings fire the event.
    #[serde(default)]
    pub direction: Direction,
    /// The half-width of the band around zero the guard must pass, in the SI unit of the guard;
    /// at least 0.
    #[serde(default)]
    pub hysteresis: f64,
    /// Events that fire at the same time apply in increasing priority, then by id.
    #[serde(default)]
    pub priority: i64,
    /// What the event does, in order.
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
    /// The [`path`](ComponentSpec::path) of the component the event belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the event, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// One action of an event, told apart in JSON by its key: `set_mode`, `set_discrete`,
/// `set_input`, `enable`, `disable`, `log` or `stop`.
///
/// Each action may carry `after`, a delay in seconds evaluated when the event fires (a bare number
/// is seconds), and `name`, under which the delayed action is logged when it fires. A delayed
/// action evaluates its value when it fires.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ActionSpec {
    /// Switches a mode.
    SetMode(SetModeAction),
    /// Sets a discrete variable.
    SetDiscrete(SetDiscreteAction),
    /// Sets an input.
    SetInput(SetInputAction),
    /// Engages a lock element.
    Enable(EnableAction),
    /// Releases a lock element.
    Disable(DisableAction),
    /// Records a message.
    Log(LogAction),
    /// Stops the run.
    Stop(StopAction),
}

/// Switches a [`ModeSpec`] on or off.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SetModeAction {
    /// The mode's id.
    pub set_mode: String,
    /// Whether the mode is on afterwards.
    pub value: bool,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Sets a [`DiscreteSpec`] variable.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SetDiscreteAction {
    /// The discrete variable's id.
    pub set_discrete: String,
    /// The new value, in the variable's dimension.
    pub value: Expr,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Sets an [`InputSpec`] variable.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SetInputAction {
    /// The input's id.
    pub set_input: String,
    /// The new value, in the input's dimension.
    pub value: Expr,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Engages an [`ElementLaw::Lock`] element.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EnableAction {
    /// The lock element's id.
    pub enable: String,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Releases an [`ElementLaw::Lock`] element.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DisableAction {
    /// The lock element's id.
    pub disable: String,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Records a message in the run's event records, and changes nothing else.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LogAction {
    /// The message.
    pub log: String,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Stops the run with a message, as [`Status::Stopped`](crate::Status::Stopped).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StopAction {
    /// The message.
    pub stop: String,
    /// A delay before the action applies, in s; `None` applies it at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Expr>,
    /// The name the delayed action is logged under, after the event's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// An event that fires once, at a fixed time.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TimedEventSpec {
    /// The id that event records give.
    pub id: String,
    /// The time the event fires, in s; finite.
    pub time: f64,
    /// What the event does, in order.
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
    /// The [`path`](ComponentSpec::path) of the component the event belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the event, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// Variables that are piecewise polynomials of time.
///
/// Before the first piece, each output holds the first piece's value at its `t0`. Between two
/// pieces and after the last, it holds the earlier piece's value at its `t1`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TrajectorySpec {
    /// The trajectory's id, for errors; it is not a variable.
    pub id: String,
    /// The variables the trajectory gives.
    pub outputs: Vec<TrajectoryOutputSpec>,
    /// The pieces in time order, not overlapping.
    pub pieces: Vec<TrajectoryPiece>,
    /// The [`path`](ComponentSpec::path) of the component the trajectory belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the trajectory, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// One variable a [`TrajectorySpec`] gives.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TrajectoryOutputSpec {
    /// The variable id.
    pub id: String,
    /// The declared unit, which the coefficients use.
    #[serde(default)]
    pub unit: String,
}

/// One time span of a [`TrajectorySpec`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TrajectoryPiece {
    /// The start time, in s.
    pub t0: f64,
    /// The end time, in s; at least `t0`.
    pub t1: f64,
    /// One polynomial in `t - t0` per output, lowest power first, in the output's unit per second
    /// to the power.
    pub coeffs: Vec<Vec<f64>>,
}

/// A lumped physical network: nodes that hold across values, and elements between them that
/// carry through values. [`Domain`] defines both.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct NetworkSpec {
    /// The network's nodes.
    #[serde(default)]
    pub nodes: Vec<NodeSpec>,
    /// The network's elements.
    #[serde(default)]
    pub elements: Vec<ElementSpec>,
}

/// The physical domain of a node.
///
/// Each domain has an across value, which a node holds, and a through value, which an element
/// carries: a power is their product. Translational and rotational nodes are mechanical: they
/// also have a position and an acceleration.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    /// Velocity in m/s and force in N; positions in m.
    Translational,
    /// Angular velocity in rad/s and torque in N·m; positions in rad.
    Rotational,
    /// Voltage in V and current in A.
    Electrical,
    /// Pressure in Pa and volume flow in m³/s.
    Hydraulic,
    /// Temperature in K and heat flow in W.
    Thermal,
}

/// A node of the network.
///
/// It declares the variable `<id>.across`, in its domain's across unit, and on a mechanical node
/// also `<id>.position` and `<id>.accel`. A mechanical node that is not a reference needs mass
/// or inertia: an [`ElementLaw::Storage`] on it, or on a node an ideal transformer joins it to.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodeSpec {
    /// The node's id, which prefixes its variables' ids.
    pub id: String,
    /// The node's domain.
    pub domain: Domain,
    /// Whether the node is a reference: its across value and position stay 0, such as ground or
    /// a fixed frame.
    #[serde(default)]
    pub reference: bool,
    /// Hydraulic only: the pressure is absolute instead of gauge. An element must not connect
    /// absolute and gauge nodes.
    #[serde(default)]
    pub absolute: bool,
    /// The across value at the start, in the domain's across dimension; 0 when `None`. Only a
    /// mechanical node or a node with storage takes one. It may read only parameters, inputs,
    /// modes, `time` and trajectory outputs; a reference node ignores it.
    #[serde(default)]
    pub initial_across: Option<Expr>,
    /// Mechanical only: the position at the start, in m or rad; 0 when `None`. It reads what
    /// `initial_across` may read.
    #[serde(default)]
    pub initial_position: Option<Expr>,
    /// The [`path`](ComponentSpec::path) of the component the node belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the node, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// An element of the network, between nodes.
///
/// It declares the variables `<id>.through` and `<id>.power`, in W. In JSON its `kind` and the
/// fields of its [`ElementLaw`] sit beside the fields here.
///
/// A mechanical element acts on its terms: `terms`, or `a` and `b` with their ratios. Its
/// displacement `d` is the sum of ratio · position over its terms, and its velocity `w` the sum
/// of ratio · across value. Its through value `F` acts on each term's node as −ratio · `F`. With
/// ratios of 1, `F` is in N between translational nodes and in N·m between rotational nodes. A
/// non-mechanical element has the two terminals `a` and `b`, and its through value flows from
/// `a` to `b`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ElementSpec {
    /// The element's id, which prefixes its variables' ids.
    pub id: String,
    /// The id of the first node; on a mechanical element, a term with ratio `ra`.
    #[serde(default)]
    pub a: Option<String>,
    /// The id of the second node; on a mechanical element, a term with ratio `-rb`. A mechanical
    /// element without `b` acts on `a` alone.
    #[serde(default)]
    pub b: Option<String>,
    /// Mechanical elements: replaces `a`, `b`, `ra` and `rb`, which are shorthand for
    /// `[{a, ra}, {b, -rb}]`.
    #[serde(default)]
    pub terms: Option<Vec<TermSpec>>,
    /// The ratio of `a`, read from parameters only; 1 when `None`.
    #[serde(default)]
    pub ra: Option<Expr>,
    /// The ratio of `b`, before its sign changes, read from parameters only; 1 when `None`.
    #[serde(default)]
    pub rb: Option<Expr>,
    /// The [`path`](ComponentSpec::path) of the component the element belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the element, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
    /// What the element does, with its values.
    #[serde(flatten)]
    pub law: ElementLaw,
}

/// One node of a multi-node mechanical element; the ratio reads parameters only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TermSpec {
    /// The node's id.
    pub node: String,
    /// What the node's position and velocity are multiplied by in the element's displacement
    /// and velocity; 1 when `None`. Every term's ratio times position must have one unit.
    #[serde(default)]
    pub ratio: Option<Expr>,
    /// False when the element's force does not act on this node: the node's velocity counts in
    /// the element's relative velocity, and the reaction the node would carry is external work.
    #[serde(default = "reacts", skip_serializing_if = "is_true")]
    pub reaction: bool,
}

fn reacts() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// What an element does, with its values. In JSON, `kind` gives the variant in snake case.
///
/// `F`, `d` and `w` are the element's through value, displacement and velocity, as
/// [`ElementSpec`] defines them, and `e_a`, `e_b` the across values of its terminals. A value
/// may read any variable unless its field says it reads parameters only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ElementLaw {
    /// Mass, inertia, capacitance or heat capacity on node `a`, which must not be a reference.
    /// `F` is the storage times the rate of the node's across value.
    Storage {
        /// In kg, kg·m², F, m³/Pa or J/K by the node's domain; reads parameters only.
        value: Expr,
    },
    /// Mechanical: `F = stiffness · d + damping · w + preload`.
    SpringDamper {
        /// In units of `F` per unit of `d`.
        stiffness: Expr,
        /// In units of `F` per unit of `w`; none when `None`.
        #[serde(default)]
        damping: Option<Expr>,
        /// In units of `F`; none when `None`.
        #[serde(default)]
        preload: Option<Expr>,
        /// Whether `F` is limited to max(0, `F`), so the element only pulls.
        #[serde(default)]
        tension_only: bool,
    },
    /// Mechanical: `F = damping · w`.
    Damper {
        /// In units of `F` per unit of `w`.
        damping: Expr,
    },
    /// Mechanical: `F = value`; its power is booked as dissipation.
    Dissipator {
        /// In units of `F`.
        value: Expr,
    },
    /// Between two nodes of one non-mechanical domain: `F = (e_a − e_b) / r`. With `heat`, the
    /// dissipated power flows into that thermal node with storage instead of leaving the network.
    Resistor {
        /// The resistance, in units of across per through value; reads parameters only.
        r: Expr,
        /// The id of a thermal node, not a reference, that takes the dissipated power.
        #[serde(default)]
        heat: Option<String>,
    },
    /// `F = value` on mechanical nodes, or on two nodes of one non-mechanical domain; its power
    /// is booked as external work.
    Source {
        /// In units of `F`.
        value: Expr,
    },
    /// Between two nodes of one non-mechanical domain: `e_a − e_b = value`; its power is booked
    /// as external work.
    AcrossSource {
        /// In the domain's across unit.
        value: Expr,
    },
    /// Mechanical: friction with a presliding displacement `z`, which declares `<id>.z` and
    /// `<id>.slip`.
    ///
    /// While `|z| < z_max`, `F = (limit / z_max) · z + damping · w`, at most `limit` in size, and
    /// `z` changes at the rate `w`. At `|z| = z_max` the element slides with `|F| = limit`, and
    /// `<id>.slip` is 1. `viscous · w` adds to `F` in both cases. A `limit` of 0 or less gives no
    /// friction force.
    Friction {
        /// The sliding force, in units of `F`.
        limit: Expr,
        /// The presliding displacement at which sliding starts, in units of `d`.
        z_max: Expr,
        /// The presliding damping, in units of `F` per unit of `w`; none when `None`.
        #[serde(default)]
        damping: Option<Expr>,
        /// The viscous friction coefficient, in units of `F` per unit of `w`; none when `None`.
        #[serde(default)]
        viscous: Option<Expr>,
    },
    /// An ideal transformer, which stores and loses no energy.
    ///
    /// Between two mechanical nodes that are not references, it constrains the velocities: with
    /// `a` and `b`, `v_b = ratio · ra · v_a / rb`. Between two non-mechanical nodes,
    /// `e_b = ratio · e_a`. From a non-mechanical node to a mechanical one, the force on the
    /// mechanical node is `ratio · e_a`, and the through value leaving `a` is `ratio · v_b`.
    IdealTransformer {
        /// Reads parameters only.
        ratio: Expr,
    },
    /// From a non-mechanical node to a mechanical one, neither a reference: `e_a = k · v_b`,
    /// and the force on the mechanical node is `k` times the through value leaving `a`.
    Gyrator {
        /// Reads parameters only.
        k: Expr,
    },
    /// Between two electrical or hydraulic nodes: `inductance · dF/dt = e_a − e_b`.
    Inductor {
        /// In units of across value · s per through value, such as H; reads parameters only.
        inductance: Expr,
        /// `F` at the start; 0 when `None`. It may read only parameters, inputs, modes, `time`
        /// and trajectory outputs.
        #[serde(default)]
        initial: Option<Expr>,
    },
    /// Mechanical, on one or two terms: while enabled, constrains their velocities so that
    /// `w = 0`. Its
    /// through value is the constraint force. [`EnableAction`] and [`DisableAction`] switch it.
    Lock {
        /// Whether the lock is engaged at the start.
        #[serde(default)]
        enabled: bool,
    },
    /// Mechanical: a stop that pushes back when `d` leaves the range from `lo` to `hi`.
    ///
    /// The penetration `p` is how far `d` is outside the range, declared as
    /// `<id>.penetration`; `law` gives the force from it.
    Stop {
        /// The lower end of the range, in units of `d`.
        lo: Expr,
        /// The upper end of the range, in units of `d`.
        hi: Expr,
        /// The contact stiffness, in units of `F` per unit of `d`.
        k: Expr,
        /// The contact damping, in units of `F` per unit of `w`.
        c: Expr,
        /// The force law.
        #[serde(default)]
        law: ContactLaw,
    },
}

/// The force law of a `stop` in terms of its penetration p.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContactLaw {
    /// F = max(0, k·p + c·dp/dt): a linear spring and damper that only push.
    #[default]
    KelvinVoigt,
}

impl ContactLaw {
    /// The law's JSON name and formula, as the metadata shows them.
    pub fn description(self) -> &'static str {
        match self {
            ContactLaw::KelvinVoigt => "kelvin_voigt: F = max(0, k·p + c·dp/dt)",
        }
    }
}

impl ElementLaw {
    /// The law's `kind` in JSON, such as `spring_damper`.
    pub fn kind_name(&self) -> &'static str {
        match self {
            ElementLaw::Storage { .. } => "storage",
            ElementLaw::SpringDamper { .. } => "spring_damper",
            ElementLaw::Damper { .. } => "damper",
            ElementLaw::Dissipator { .. } => "dissipator",
            ElementLaw::Resistor { .. } => "resistor",
            ElementLaw::Source { .. } => "source",
            ElementLaw::AcrossSource { .. } => "across_source",
            ElementLaw::Friction { .. } => "friction",
            ElementLaw::IdealTransformer { .. } => "ideal_transformer",
            ElementLaw::Gyrator { .. } => "gyrator",
            ElementLaw::Inductor { .. } => "inductor",
            ElementLaw::Lock { .. } => "lock",
            ElementLaw::Stop { .. } => "stop",
        }
    }
}

/// What a monitor measures. Each kind takes only samples where the monitor's `when` is true;
/// an expression is true when it is not 0.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MonitorKind {
    /// The largest value, and its time.
    Max,
    /// The smallest value, and its time.
    Min,
    /// The largest mean over the `window` seconds before a sample, and that sample's time;
    /// before `window` seconds have passed, the mean is over the time so far.
    WindowMeanMax,
    /// The integral of the value over time.
    Integral,
    /// The mean of the value over the time it was sampled.
    Mean,
    /// The first time the expression is true, in s.
    FirstTrueTime,
    /// The value at the last sample, and its time.
    Last,
    /// The total time the expression is true, in s.
    CountTrueTime,
    /// Every time the expression crosses zero in `direction`, interpolated within the step.
    Crossings,
}

/// A measurement taken at the end of each step of the run; [`MonitorResult`](crate::MonitorResult)
/// gives its value.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MonitorSpec {
    /// The id the result gives.
    pub id: String,
    /// What the monitor measures.
    pub kind: MonitorKind,
    /// The value measured.
    pub expr: Expr,
    /// A dimensionless condition: the monitor takes a sample only while it is not 0. `None`
    /// takes every sample.
    #[serde(default)]
    pub when: Option<Expr>,
    /// Seconds; `window_mean_max` only, where it must be positive.
    #[serde(default)]
    pub window: Option<f64>,
    /// `crossings` only.
    #[serde(default)]
    pub direction: Direction,
    /// The unit the value is reported in. When absent, it is the declared unit of a variable
    /// that `max`, `min`, `window_mean_max`, `mean` or `last` reads alone (or negated, or its
    /// absolute value), and otherwise SI of the inferred dimension.
    #[serde(default)]
    pub unit: Option<String>,
    /// The [`path`](ComponentSpec::path) of the component the monitor belongs to.
    #[serde(default)]
    pub component: Option<String>,
    /// Where the host defined the monitor, such as a file and line.
    #[serde(default)]
    pub source: Option<String>,
}

/// What a run records, as a [`Recording`](crate::Recording) gives it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RecordSpec {
    /// Variables recorded as a [`Series`](crate::Series): the minimum, maximum and last value in
    /// each interval.
    #[serde(default)]
    pub vars: Vec<String>,
    /// The length of one interval of `vars`, in s; positive and finite when `vars` is not
    /// empty.
    #[serde(default)]
    pub interval: f64,
    /// Variables recorded at every accepted step inside `windows`.
    #[serde(default)]
    pub full_rate: Vec<String>,
    /// Start and end times in s of the full-rate recording, with 0 ≤ start ≤ end; empty records
    /// the whole run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<[f64; 2]>,
}

/// How a [`BodySpec`] moves its part.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    /// Along the axis.
    Translate,
    /// About the axis.
    Rotate,
}

/// A part that one model variable moves along or about an axis.
///
/// The model checks only that `coordinate` names a variable. [`Run::export`](crate::Run::export)
/// takes the bodies of its file from [`ExportSpec`](crate::ExportSpec), not from here.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BodySpec {
    /// The part's name.
    pub part: String,
    /// The id of the variable that moves the part.
    pub coordinate: String,
    /// The direction of the axis.
    pub axis: [f64; 3],
    /// Whether the part moves along or about the axis.
    pub kind: BodyKind,
    /// A point on the axis, in millimetres.
    #[serde(default)]
    pub origin_mm: [f64; 3],
}

/// What [`Run::operating_point`](crate::Run::operating_point) solves for: the free states'
/// values at which the balance states' time derivatives are zero.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OperatingPointSpec {
    /// The ids of the continuous states the solve changes.
    pub free: Vec<String>,
    /// The ids of the continuous states whose derivatives must be zero; as many as `free`.
    pub balance: Vec<String>,
    /// Values set before solving, by id, in each variable's declared unit: states, inputs,
    /// discrete variables, delays or modes, none of them free.
    #[serde(default)]
    pub hold: BTreeMap<String, f64>,
    /// The solve stops when each balance derivative is at most this fraction of the larger of
    /// 1 declared unit per second and the size of the terms in it. Default 1e-9.
    #[serde(default = "default_op_tolerance")]
    pub tolerance: f64,
    /// The most Newton iterations. Default 50.
    #[serde(default = "default_op_iterations")]
    pub max_iterations: u32,
}

fn default_op_tolerance() -> f64 {
    1e-9
}

fn default_op_iterations() -> u32 {
    50
}

/// An expression; a bare number is a dimensionless constant.
///
/// Every expression has a dimension, which the model checks when it compiles. Numbers in JSON
/// are [`Number`](Self::Number); objects are told apart by their keys.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Expr {
    /// A dimensionless constant.
    Number(f64),
    /// A constant with a unit.
    Constant(ConstantExpr),
    /// The value of a variable.
    Ref(RefExpr),
    /// An operation on other expressions.
    Op(OpExpr),
}

/// A constant with a unit, written `{"c": value, "u": unit}`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ConstantExpr {
    /// The value, in `u`.
    pub c: f64,
    /// The unit.
    pub u: String,
}

/// The value of a variable, written `{"ref": id}`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RefExpr {
    /// The variable's id.
    #[serde(rename = "ref")]
    pub id: String,
}

/// An operation, written `{"op": name, "args": [...]}`.
///
/// The operations, by name:
///
/// - `add`, `min`, `max`: one or more arguments of one dimension. `min` and `max` give NaN when
///   an argument is NaN.
/// - `mul`: one or more arguments.
/// - `sub`: two arguments of one dimension. `div`: two arguments.
/// - `neg`, `abs`: one argument. `sign`: one argument; gives −1, 0 or 1.
/// - `sqrt`: one argument whose dimension has even exponents.
/// - `pow`: a base and a dimensionless exponent; a base with a dimension needs a constant
///   integer exponent.
/// - `exp`, `ln`, `sin`, `cos`, `tan`, `tanh`: one dimensionless argument, angles in radians.
/// - `atan2` (y, x), `hypot`: two arguments of one dimension. `quantize` (value, step): the
///   value rounded to the nearest multiple of the step.
/// - `lt`, `le`, `gt`, `ge`: two arguments of one dimension; give 1 when true and 0 when false.
/// - `and`, `or`: two dimensionless arguments. `not`: one. A value is true when it is not 0.
/// - `clamp` (value, lo, hi): three arguments of one dimension.
/// - `select` (condition, if true, if false): a dimensionless condition and two arguments of
///   one dimension.
/// - `lookup`: one argument, interpolated in `table`.
/// - `noise`: one argument, the scale, times a random value from `stream` and `dist`. Only a
///   [`DiscreteSpec::update`] or a [`DelaySpec::input`] may contain noise.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OpExpr {
    /// The operation's name.
    pub op: String,
    /// The operation's arguments.
    #[serde(default)]
    pub args: Vec<Expr>,
    /// `lookup` only: the id of the [`TableSpec`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// `lookup` only: whether the table reads the argument's absolute value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub abs: bool,
    /// `lookup` only: whether the result changes sign for a negative argument.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub odd: bool,
    /// `noise` only: the stream's name. Streams with one name and clock give the same values;
    /// each clock tick gives a new value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    /// `noise` only: the distribution; [`NoiseDist::Normal`] when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dist: Option<NoiseDist>,
}

/// The distribution of a `noise` operation's random values. The values depend only on the
/// [`seed`](Settings::seed), the stream's name and the clock tick.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoiseDist {
    /// The standard normal distribution.
    Normal,
    /// The uniform distribution on [−1, 1).
    Uniform,
}

impl Expr {
    /// The dimensionless constant `value`.
    pub fn num(value: f64) -> Expr {
        Expr::Number(value)
    }

    /// The constant `value` in `unit`.
    pub fn c(value: f64, unit: &str) -> Expr {
        Expr::Constant(ConstantExpr {
            c: value,
            u: unit.to_string(),
        })
    }

    /// The value of the variable `id`.
    pub fn r(id: &str) -> Expr {
        Expr::Ref(RefExpr { id: id.to_string() })
    }

    /// The operation `name` on `args`; [`OpExpr`] lists the names.
    pub fn op(name: &str, args: Vec<Expr>) -> Expr {
        Expr::Op(op_fields(name, args))
    }

    /// The value of `table` at `arg`, interpolated linearly.
    pub fn lookup(table: &str, arg: Expr) -> Expr {
        Expr::Op(OpExpr {
            table: Some(table.to_string()),
            ..op_fields("lookup", vec![arg])
        })
    }

    /// `scale` times a random value from `stream`, with the distribution `dist`.
    pub fn noise(stream: &str, dist: NoiseDist, scale: Expr) -> Expr {
        Expr::Op(OpExpr {
            stream: Some(stream.to_string()),
            dist: Some(dist),
            ..op_fields("noise", vec![scale])
        })
    }

    /// Calls `visit` with the id of every reference in the expression.
    pub fn for_each_ref<'a>(&'a self, visit: &mut impl FnMut(&'a str)) {
        match self {
            Expr::Number(_) | Expr::Constant(_) => {}
            Expr::Ref(r) => visit(&r.id),
            Expr::Op(op) => op.args.iter().for_each(|a| a.for_each_ref(visit)),
        }
    }
}

fn op_fields(name: &str, args: Vec<Expr>) -> OpExpr {
    OpExpr {
        op: name.to_string(),
        args,
        table: None,
        abs: false,
        odd: false,
        stream: None,
        dist: None,
    }
}
