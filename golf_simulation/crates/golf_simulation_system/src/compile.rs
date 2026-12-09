/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use itertools::Itertools;
use serde::Deserialize;
use serde::Serialize;

use crate::DeclaredUnitDetails;
use crate::DuplicateDetails;
use crate::Error;
use crate::InvalidDetails;
use crate::LoopMember;
use crate::Origin;
use crate::Problem;
use crate::Result;
use crate::UnknownDetails;
use crate::events::ActionKind;
use crate::events::ActionSet;
use crate::events::CompiledAction;
use crate::events::EventInfo;
use crate::events::TimedInfo;
use crate::expr::ExprSite;
use crate::expr::Lowerer;
use crate::expr::NoiseStream;
use crate::expr::Program;
use crate::expr::ProgramBuilder;
use crate::expr::Reads;
use crate::expr::Slots;
use crate::expr::Table;
use crate::metadata::Digests;
use crate::metadata::Metadata;
use crate::network::NetStage;
use crate::network::NetworkLayout;
use crate::spec::ActionSpec;
use crate::spec::ChangeClass;
use crate::spec::ComponentSpec;
use crate::spec::Direction;
use crate::spec::Expr;
use crate::spec::ModelSpec;
use crate::spec::MonitorKind;
use crate::spec::SCHEMA;
use crate::spec::Settings;
use crate::units::Dim;
use crate::units::Unit;

/// What a named variable of a [`Model`] is. Network variables have ids of the form
/// `<node>.<suffix>` or `<element>.<suffix>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VarKind {
    /// The run's time, `time`, in seconds.
    Time,
    /// A parameter of the spec.
    Parameter,
    /// An input of the spec, which the host sets during a run.
    Input,
    /// A signal: an expression of other variables.
    Signal,
    /// A continuous state, integrated from its derivative.
    State,
    /// A discrete variable, updated on its clock's ticks.
    Discrete,
    /// A delay's output: its input some clock ticks earlier.
    Delay,
    /// A mode, on or off, that events set.
    Mode,
    /// One output of a trajectory, a piecewise polynomial of time.
    TrajectoryOutput,
    /// A node's across value (`.across`): velocity, voltage, pressure or temperature.
    NodeAcross,
    /// A mechanical node's position (`.position`), in m or rad.
    NodePosition,
    /// A mechanical node's acceleration (`.accel`).
    NodeAccel,
    /// An element's through value (`.through`): force, torque, current, flow or heat flow.
    ElementThrough,
    /// The power an element takes from the network (`.power`), in W.
    ElementPower,
    /// A friction element's slip flag (`.slip`): 1 while it slips, 0 while it sticks.
    ElementSlip,
    /// A friction element's presliding displacement (`.z`), in m or rad, or the unit of its terms'
    /// ratio times position.
    ElementState,
    /// A stop element's distance past its nearer limit (`.penetration`), in m or rad, or the unit
    /// of its terms' ratio times position; 0 between the limits.
    Penetration,
}

impl VarKind {
    /// The kind's name in words, such as `"discrete variable"`, for messages.
    pub fn name(self) -> &'static str {
        match self {
            VarKind::Time => "time",
            VarKind::Parameter => "parameter",
            VarKind::Input => "input",
            VarKind::Signal => "signal",
            VarKind::State => "state",
            VarKind::Discrete => "discrete variable",
            VarKind::Delay => "delay",
            VarKind::Mode => "mode",
            VarKind::TrajectoryOutput => "trajectory output",
            VarKind::NodeAcross => "node across variable",
            VarKind::NodePosition => "node position",
            VarKind::NodeAccel => "node acceleration",
            VarKind::ElementThrough => "element through variable",
            VarKind::ElementPower => "element power",
            VarKind::ElementSlip => "element slip flag",
            VarKind::ElementState => "element state",
            VarKind::Penetration => "stop penetration",
        }
    }
}

/// What computes or holds a variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// The run itself: the time.
    Run,
    /// The host, which sets parameters and inputs.
    Host,
    /// The signal expressions and the integrator: signals and states.
    SignalGraph,
    /// The physical network: node and element variables.
    Network,
    /// Clock ticks: discrete variables and delays.
    Discrete,
    /// Event actions: modes.
    Mode,
    /// The trajectories: their outputs.
    Trajectory,
}

#[derive(Clone, Debug)]
pub(crate) struct VarInfo {
    pub id: String,
    pub kind: VarKind,
    pub unit: Unit,
    pub unit_text: String,
    pub origin: Origin,
    pub owner: Owner,
}

/// Every named variable; a variable's index is its value slot.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names {
    pub vars: Vec<VarInfo>,
    index: HashMap<String, usize>,
}

impl Names {
    pub fn declare(
        &mut self,
        id: &str,
        kind: VarKind,
        unit_text: &str,
        origin: Origin,
        path: &str,
        owner: Owner,
    ) -> Result<usize> {
        if let Some(&first) = self.index.get(id) {
            return Err(Error::from(DuplicateDetails {
                id: id.to_string(),
                first: self.vars[first].origin.clone(),
                second: origin,
            }));
        }
        let unit = Unit::parse(unit_text).map_err(|source| Error::Unit {
            path: format!("{path} ({id})"),
            source,
        })?;
        self.index.insert(id.to_string(), self.vars.len());
        self.vars.push(VarInfo {
            id: id.to_string(),
            kind,
            unit,
            unit_text: unit_text.to_string(),
            origin,
            owner,
        });
        Ok(self.vars.len() - 1)
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    pub fn len(&self) -> usize {
        self.vars.len()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StateInfo {
    /// `None` for the network's energy accumulators.
    pub name: Option<usize>,
    pub slot: u32,
    pub deriv_slot: u32,
    pub initial_slot: u32,
    pub min_slot: Option<u32>,
    pub max_slot: Option<u32>,
    /// The state whose value this state's derivative is, when that state is not itself one.
    pub position_of: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct DiscreteInfo {
    pub var: usize,
    /// The initial value's slot for a variable changed only by `set_discrete` actions.
    pub update_slot: u32,
    pub initial_slot: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct DelayInfo {
    pub var: usize,
    pub input_slot: u32,
    pub initial_slot: u32,
    pub samples: usize,
    /// Start of this delay's samples in the run's delay buffer.
    pub offset: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ClockInfo {
    pub period: f64,
    pub phase: f64,
    pub program: Program,
    pub discrete: Vec<usize>,
    pub delays: Vec<usize>,
}

impl ClockInfo {
    pub fn tick_time(&self, tick: u64) -> f64 {
        self.phase + tick as f64 * self.period
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub t0: f64,
    pub t1: f64,
    /// SI coefficients, one polynomial per output.
    pub coeffs: Vec<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub(crate) struct TrajectoryInfo {
    pub outputs: Vec<usize>,
    pub pieces: Vec<Piece>,
}

impl TrajectoryInfo {
    /// Writes each output's value at `t` into `v`.
    pub fn evaluate(&self, t: f64, v: &mut [f64]) {
        let Some(first) = self.pieces.first() else {
            return;
        };
        let index = self.pieces.partition_point(|p| p.t0 <= t);
        let (piece, at) = match index {
            0 => (first, first.t0),
            i => {
                let p = &self.pieces[i - 1];
                (p, t.min(p.t1))
            }
        };
        let s = at - piece.t0;
        for (out, coeffs) in self.outputs.iter().zip(&piece.coeffs) {
            v[*out] = coeffs.iter().rev().fold(0., |acc, c| acc * s + c);
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct MonitorInfo {
    pub id: String,
    pub kind: MonitorKind,
    pub value_slot: u32,
    pub when_slot: Option<u32>,
    pub window: f64,
    pub direction: Direction,
    pub unit: Unit,
    pub unit_text: String,
}

#[derive(Clone, Debug)]
pub(crate) struct RecordInfo {
    pub vars: Vec<usize>,
    pub interval: f64,
    pub full_rate: Vec<usize>,
    pub windows: Vec<[f64; 2]>,
}

impl RecordInfo {
    /// Whether the full-rate series take the sample at `t`; `snap` widens each window.
    pub fn full_rate_at(&self, t: f64, snap: f64) -> bool {
        !self.full_rate.is_empty()
            && (self.windows.is_empty()
                || self
                    .windows
                    .iter()
                    .any(|&[start, end]| t >= start - snap && t <= end + snap))
    }
}

/// A compiled model: a [`ModelSpec`] with its names resolved, units and dimensions checked, and
/// expressions ordered for evaluation. Immutable; each [`Run`](crate::Run) holds it in an
/// [`Arc`](std::sync::Arc) and runs share it.
#[derive(Debug)]
pub struct Model {
    pub(crate) spec: ModelSpec,
    pub(crate) settings: Settings,
    pub(crate) names: Names,
    pub(crate) n_slots: usize,
    pub(crate) constants: Vec<(u32, f64)>,
    pub(crate) tables: Vec<Table>,
    pub(crate) noise: Vec<NoiseStream>,
    pub(crate) parameters: Vec<usize>,
    pub(crate) inputs: Vec<usize>,
    pub(crate) states: Vec<StateInfo>,
    pub(crate) discrete: Vec<DiscreteInfo>,
    pub(crate) delays: Vec<DelayInfo>,
    pub(crate) delay_buffer_len: usize,
    pub(crate) modes: Vec<usize>,
    pub(crate) clocks: Vec<ClockInfo>,
    pub(crate) trajectories: Vec<TrajectoryInfo>,
    pub(crate) events: Vec<EventInfo>,
    /// Event indices by (priority, id).
    pub(crate) event_order: Vec<usize>,
    /// Sorted by (time, id).
    pub(crate) timed: Vec<TimedInfo>,
    pub(crate) network: NetworkLayout,
    pub(crate) monitors: Vec<MonitorInfo>,
    pub(crate) record: Option<RecordInfo>,
    pub(crate) initial: Program,
    pub(crate) stage_a: Program,
    pub(crate) stage_c: Program,
    pub(crate) stage_f: Program,
    pub(crate) guards: Program,
    pub(crate) monitor_program: Program,
    /// Ids of states the network's energy terms do not cover.
    pub(crate) unaccounted: Vec<String>,
    pub(crate) digests: Digests,
    pub(crate) metadata: Metadata,
}

fn check_setting(
    name: &'static str,
    value: f64,
    ok: bool,
    requirement: &'static str,
) -> Result<()> {
    if ok && value.is_finite() {
        Ok(())
    } else {
        Err(Error::Setting {
            name,
            value,
            requirement,
        })
    }
}

/// Checks that component paths are unique and that each parent is a listed component.
fn check_component_paths(components: &[ComponentSpec]) -> Result<()> {
    let origin = |c: &ComponentSpec| Origin {
        component: Some(c.path.clone()),
        source: c.source.clone(),
    };
    let mut first = HashMap::new();
    for c in components {
        if let Some(earlier) = first.insert(c.path.as_str(), c) {
            return Err(Error::from(DuplicateDetails {
                id: c.path.clone(),
                first: origin(earlier),
                second: origin(c),
            }));
        }
    }
    components.iter().enumerate().try_for_each(|(i, c)| {
        match c.parent.as_deref().filter(|p| !first.contains_key(p)) {
            Some(parent) => Err(Error::from(UnknownDetails {
                variable: c.path.clone(),
                path: format!("components[{i}].parent"),
                origin: origin(c),
                kind: "component",
                id: parent.to_string(),
            })),
            None => Ok(()),
        }
    })
}

/// Checks that each port's variable exists.
fn check_ports(components: &[ComponentSpec], names: &Names) -> Result<()> {
    components.iter().enumerate().try_for_each(|(i, c)| {
        c.ports
            .iter()
            .enumerate()
            .try_for_each(|(j, port)| match names.find(&port.var) {
                Some(_) => Ok(()),
                None => Err(Error::from(UnknownDetails {
                    variable: c.path.clone(),
                    path: format!("components[{i}].ports[{j}].var"),
                    origin: Origin {
                        component: Some(c.path.clone()),
                        source: c.source.clone(),
                    },
                    kind: "variable",
                    id: port.var.clone(),
                })),
            })
    })
}

fn validate_settings(s: &Settings) -> Result<()> {
    check_setting("timestep", s.timestep, s.timestep > 0., "positive")?;
    check_setting(
        "event_time_tolerance",
        s.event_time_tolerance,
        s.event_time_tolerance > 0.,
        "positive",
    )?;
    check_setting(
        "newton_tolerance",
        s.newton_tolerance,
        s.newton_tolerance > 0.,
        "positive",
    )?;
    check_setting(
        "max_event_iterations",
        f64::from(s.max_event_iterations),
        s.max_event_iterations > 0,
        "at least 1",
    )?;
    check_setting(
        "newton_max_iterations",
        f64::from(s.newton_max_iterations),
        s.newton_max_iterations > 0,
        "at least 1",
    )
}

const NET_ONE: &str = "network stage b (spring, damper and stop forces)";
const NET_TWO: &str = "network stage d (source, friction and dissipator forces)";
const NET_SOLVE: &str = "network solve (accelerations and reactions)";

/// Orders the signals and assigns each to the earliest evaluation stage: (a) before the network,
/// (c) after network stage one, (f) after the solve.
fn order_signals(
    spec: &ModelSpec,
    names: &Names,
    network: &NetworkLayout,
    origin_of: &dyn Fn(&Option<String>, &Option<String>) -> Origin,
) -> Result<[Vec<usize>; 3]> {
    let n = spec.signals.len();
    let (one, two, solve) = (n, n + 1, n + 2);
    let signal_of = spec
        .signals
        .iter()
        .enumerate()
        .filter_map(|(i, s)| names.find(&s.id).map(|v| (v, i)))
        .collect::<HashMap<_, _>>();
    let deps_of = |e: &Expr, out: &mut Vec<usize>| {
        e.for_each_ref(&mut |id| {
            let Some(var) = names.find(id) else {
                return;
            };
            if let Some(&s) = signal_of.get(&var) {
                out.push(s);
            } else if let Some(stage) = network.output_stage.get(&var) {
                out.push(match stage {
                    NetStage::One => one,
                    NetStage::Two => two,
                    NetStage::Solve => solve,
                });
            }
        })
    };
    let mut deps = vec![Vec::new(); n + 3];
    spec.signals
        .iter()
        .enumerate()
        .for_each(|(i, s)| deps_of(&s.expr, &mut deps[i]));
    for (_, stage, e) in NetworkLayout::continuous_exprs(&spec.network) {
        let node = if stage == NetStage::One { one } else { two };
        deps_of(e, &mut deps[node]);
    }
    deps[two].push(one);
    deps[solve].extend([one, two]);
    let member = |node: usize| match node {
        _ if node == one => LoopMember {
            id: NET_ONE.to_string(),
            origin: Origin::default(),
        },
        _ if node == two => LoopMember {
            id: NET_TWO.to_string(),
            origin: Origin::default(),
        },
        _ if node == solve => LoopMember {
            id: NET_SOLVE.to_string(),
            origin: Origin::default(),
        },
        s => LoopMember {
            id: spec.signals[s].id.clone(),
            origin: origin_of(&spec.signals[s].component, &spec.signals[s].source),
        },
    };
    let mut colour = vec![0u8; n + 3];
    let mut stack = Vec::new();
    let mut order = Vec::new();
    for start in 0..n + 3 {
        if colour[start] == 0 {
            visit(start, &deps, &mut colour, &mut stack, &mut order)
                .map_err(|cycle| Error::AlgebraicLoop(cycle.into_iter().map(member).collect()))?;
        }
    }
    let mut level = vec![0u8; n + 3];
    let mut stages: [Vec<usize>; 3] = Default::default();
    for &node in &order {
        let l = deps[node]
            .iter()
            .map(|&d| match d {
                _ if d == one => 1,
                _ if d == two || d == solve => 2,
                _ => level[d],
            })
            .max()
            .unwrap_or(0);
        level[node] = l;
        if node < n {
            stages[l as usize].push(node);
        }
    }
    Ok(stages)
}

/// Depth-first post-order; returns the cycle, in reading order, when one is found.
fn visit(
    node: usize,
    deps: &[Vec<usize>],
    colour: &mut [u8],
    stack: &mut Vec<usize>,
    order: &mut Vec<usize>,
) -> std::result::Result<(), Vec<usize>> {
    colour[node] = 1;
    stack.push(node);
    for &d in &deps[node] {
        match colour[d] {
            0 => visit(d, deps, colour, stack, order)?,
            1 => {
                let start = stack.iter().position(|&s| s == d).unwrap_or(0);
                return Err(stack[start..].to_vec());
            }
            _ => {}
        }
    }
    stack.pop();
    colour[node] = 2;
    order.push(node);
    Ok(())
}

fn invalid(path: String, origin: Origin, problem: Problem) -> Error {
    Error::from(InvalidDetails {
        path,
        origin,
        problem,
    })
}

impl Model {
    /// Reads a [`ModelSpec`] from JSON text and compiles it, as [`compile`](Self::compile) does.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] when the text is not a spec, and the errors of
    /// [`compile`](Self::compile).
    pub fn from_json(text: &str) -> Result<Model> {
        Model::compile(serde_json::from_str(text)?)
    }

    /// Checks `spec` and compiles it into a model that runs can share.
    ///
    /// # Errors
    ///
    /// - [`Error::Schema`] when [`spec.schema`](ModelSpec::schema) is not [`SCHEMA`].
    /// - [`Error::Setting`] when a [`Settings`] value is out of range.
    /// - [`Error::Duplicate`] when two definitions have the same id, or two components the same
    ///   path.
    /// - [`Error::Unit`] when a unit's text cannot be read.
    /// - [`Error::Unknown`] when an item refers to a variable, clock, table, node or component
    ///   that does not exist, such as a port's variable or a component's parent.
    /// - [`Error::DeclaredUnit`], [`Error::ExprUnits`] or [`Error::Expression`] when an
    ///   expression has the wrong dimension or another problem.
    /// - [`Error::AlgebraicLoop`] when signals depend on each other in a cycle.
    /// - [`Error::Invalid`] or [`Error::ImplicitRelation`] when a spec item or the network is not
    ///   valid.
    pub fn compile(spec: ModelSpec) -> Result<Model> {
        if spec.schema != SCHEMA {
            return Err(Error::Schema {
                found: spec.schema,
                expected: SCHEMA,
            });
        }
        validate_settings(&spec.settings)?;
        check_component_paths(&spec.components)?;
        let component_sources = spec
            .components
            .iter()
            .map(|c| (c.path.clone(), c.source.clone()))
            .collect::<HashMap<_, _>>();
        let origin_of = |component: &Option<String>, source: &Option<String>| Origin {
            component: component.clone(),
            source: source.clone().or_else(|| {
                component
                    .as_ref()
                    .and_then(|c| component_sources.get(c).cloned().flatten())
            }),
        };
        let mut names = Names::default();
        names.declare(
            "time",
            VarKind::Time,
            "s",
            Origin::default(),
            "time",
            Owner::Run,
        )?;
        let parameters = spec
            .parameters
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let path = format!("parameters[{i}]");
                let origin = origin_of(&p.component, &p.source);
                if !p.value.is_finite() {
                    return Err(invalid(path, origin, Problem::NotFinite(p.value)));
                }
                names.declare(
                    &p.id,
                    VarKind::Parameter,
                    &p.unit,
                    origin,
                    &path,
                    Owner::Host,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let inputs = spec
            .inputs
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let path = format!("inputs[{i}]");
                let origin = origin_of(&p.component, &p.source);
                if !p.value.is_finite() {
                    return Err(invalid(path, origin, Problem::NotFinite(p.value)));
                }
                names.declare(&p.id, VarKind::Input, &p.unit, origin, &path, Owner::Host)
            })
            .collect::<Result<Vec<_>>>()?;
        let signal_vars = spec
            .signals
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let origin = origin_of(&s.component, &s.source);
                let path = format!("signals[{i}]");
                names.declare(
                    &s.id,
                    VarKind::Signal,
                    &s.unit,
                    origin,
                    &path,
                    Owner::SignalGraph,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let state_vars = spec
            .states
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let origin = origin_of(&s.component, &s.source);
                let path = format!("states[{i}]");
                names.declare(
                    &s.id,
                    VarKind::State,
                    &s.unit,
                    origin,
                    &path,
                    Owner::SignalGraph,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let discrete_vars = spec
            .discrete
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let origin = origin_of(&s.component, &s.source);
                let path = format!("discrete[{i}]");
                names.declare(
                    &s.id,
                    VarKind::Discrete,
                    &s.unit,
                    origin,
                    &path,
                    Owner::Discrete,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let delay_vars = spec
            .delays
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let origin = origin_of(&s.component, &s.source);
                let path = format!("delays[{i}]");
                names.declare(
                    &s.id,
                    VarKind::Delay,
                    &s.unit,
                    origin,
                    &path,
                    Owner::Discrete,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let modes = spec
            .modes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let origin = origin_of(&s.component, &s.source);
                let path = format!("modes[{i}]");
                names.declare(&s.id, VarKind::Mode, "1", origin, &path, Owner::Mode)
            })
            .collect::<Result<Vec<_>>>()?;
        let trajectories = spec
            .trajectories
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let origin = origin_of(&t.component, &t.source);
                let path = format!("trajectories[{i}]");
                let outputs = t
                    .outputs
                    .iter()
                    .map(|o| {
                        names.declare(
                            &o.id,
                            VarKind::TrajectoryOutput,
                            &o.unit,
                            origin.clone(),
                            &path,
                            Owner::Trajectory,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                let ordered = t
                    .pieces
                    .iter()
                    .all(|p| p.t0 <= p.t1 && p.coeffs.len() == outputs.len())
                    && t.pieces.iter().tuple_windows().all(|(p, q)| p.t1 <= q.t0);
                if !ordered {
                    return Err(invalid(path, origin, Problem::BadTrajectory));
                }
                let pieces = t
                    .pieces
                    .iter()
                    .map(|p| Piece {
                        t0: p.t0,
                        t1: p.t1,
                        coeffs: p
                            .coeffs
                            .iter()
                            .zip(&outputs)
                            .map(|(poly, &out)| {
                                let scale = names.vars[out].unit.scale;
                                poly.iter().map(|c| c * scale).collect()
                            })
                            .collect(),
                    })
                    .collect();
                Ok(TrajectoryInfo { outputs, pieces })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut network = NetworkLayout::declare(&spec.network, &mut names, &origin_of)?;
        let couplings = network.check_reads(&spec, &names)?;

        let tables = spec
            .tables
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let path = format!("tables[{i}]");
                let unit = |text: &str| {
                    Unit::parse(text).map_err(|source| Error::Unit {
                        path: path.clone(),
                        source,
                    })
                };
                let (xu, yu) = (unit(&t.x_unit)?, unit(&t.y_unit)?);
                let valid = t.x.len() >= 2
                    && t.x.len() == t.y.len()
                    && t.x.iter().chain(&t.y).all(|v| v.is_finite())
                    && t.x.iter().tuple_windows().all(|(a, b)| a < b);
                if !valid {
                    return Err(invalid(path, Origin::default(), Problem::BadTable));
                }
                Ok(Table {
                    id: t.id.clone(),
                    x: t.x.iter().map(|&x| xu.to_si(x)).collect(),
                    y: t.y.iter().map(|&y| yu.to_si(y)).collect(),
                    extrapolate: t.extrapolate,
                    x_dim: xu.dim,
                    y_dim: yu.dim,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let table_index = tables
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.clone(), i as u32))
            .collect::<HashMap<_, _>>();
        spec.clocks.iter().enumerate().try_for_each(|(i, c)| {
            let ok = c.period > 0. && c.period.is_finite() && c.phase >= 0. && c.phase.is_finite();
            match ok {
                true => Ok(()),
                false => Err(invalid(
                    format!("clocks[{i}]"),
                    Origin::default(),
                    Problem::BadClock,
                )),
            }
        })?;
        let clock_index = spec
            .clocks
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect::<HashMap<_, _>>();
        let find_clock = |id: &str, variable: &str, path: &str, origin: &Origin| {
            clock_index.get(id).copied().ok_or_else(|| {
                Error::from(UnknownDetails {
                    variable: variable.to_string(),
                    path: path.to_string(),
                    origin: origin.clone(),
                    kind: "clock",
                    id: id.to_string(),
                })
            })
        };

        let [order_a, order_c, order_f] = order_signals(&spec, &names, &network, &origin_of)?;

        let mut slots = Slots::new(names.len());
        let mut noise = Vec::new();
        let mut initial = ProgramBuilder::default();
        let mut stage_a = ProgramBuilder::default();
        let mut stage_c = ProgramBuilder::default();
        let mut stage_f = ProgramBuilder::default();
        let mut guards = ProgramBuilder::default();
        let mut monitor_program = ProgramBuilder::default();
        let through_units = {
            let mut lw = Lowerer {
                names: &names,
                tables: &tables,
                table_index: &table_index,
                noise: &mut noise,
                slots: &mut slots,
            };
            network.lower_ratios(&spec.network, &mut lw, &mut stage_a)?
        };
        for (var, unit, text) in through_units {
            names.vars[var].unit = unit;
            names.vars[var].unit_text = text;
        }
        let mut lw = Lowerer {
            names: &names,
            tables: &tables,
            table_index: &table_index,
            noise: &mut noise,
            slots: &mut slots,
        };

        let signal_origins = spec
            .signals
            .iter()
            .map(|s| origin_of(&s.component, &s.source))
            .collect::<Vec<_>>();
        for (order, prog) in [(&order_a, &mut stage_a), (&order_c, &mut stage_c)] {
            for &i in order {
                lower_signal(
                    &spec,
                    &names,
                    &signal_vars,
                    &signal_origins,
                    &mut lw,
                    prog,
                    i,
                )?;
            }
        }
        network.lower(
            &spec.network,
            &mut lw,
            &mut stage_a,
            &mut stage_c,
            &mut initial,
        )?;
        for &i in &order_f {
            lower_signal(
                &spec,
                &names,
                &signal_vars,
                &signal_origins,
                &mut lw,
                &mut stage_f,
                i,
            )?;
        }

        let mut states = spec
            .states
            .iter()
            .zip(&state_vars)
            .enumerate()
            .map(|(i, (s, &var))| {
                let origin = origin_of(&s.component, &s.source);
                let info = &names.vars[var];
                let path = format!("states[{i}]");
                let mk = |field: &str, reads: Reads| ExprSite {
                    variable: &s.id,
                    path: format!("{path}.{field}"),
                    origin: &origin,
                    noise_clock: None,
                    reads,
                };
                let deriv = lw.lower(&mut stage_f, &mk("derivative", Reads::Any), &s.derivative)?;
                let rate = info.unit.dim / Dim::TIME;
                if deriv.dim != rate {
                    return Err(Error::from(DeclaredUnitDetails {
                        variable: s.id.clone(),
                        path: format!("{path}.derivative"),
                        origin: origin.clone(),
                        declared: if info.unit_text.is_empty() {
                            "1/s".to_string()
                        } else {
                            format!("{}/s", info.unit_text)
                        },
                        declared_dim: rate,
                        found: deriv.dim,
                    }));
                }
                let site_initial = mk("initial", Reads::Initial);
                let initial_slot = lw
                    .lower_declared(
                        &mut initial,
                        &site_initial,
                        &s.initial,
                        &info.unit,
                        &info.unit_text,
                    )?
                    .slot;
                let mut bound = |field: &str, e: &Option<Expr>| -> Result<Option<u32>> {
                    e.as_ref()
                        .map(|e| {
                            lw.lower_declared(
                                &mut stage_f,
                                &mk(field, Reads::Any),
                                e,
                                &info.unit,
                                &info.unit_text,
                            )
                            .map(|v| v.slot)
                        })
                        .transpose()
                };
                Ok(StateInfo {
                    name: Some(var),
                    slot: var as u32,
                    deriv_slot: deriv.slot,
                    initial_slot,
                    min_slot: bound("min", &s.min)?,
                    max_slot: bound("max", &s.max)?,
                    position_of: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let unaccounted = spec
            .states
            .iter()
            .map(|s| s.id.clone())
            .chain(couplings)
            .collect();
        states.extend(network.states.iter().map(|ns| StateInfo {
            name: ns.var,
            slot: ns.slot,
            deriv_slot: ns.deriv_slot,
            initial_slot: ns.initial_slot,
            min_slot: None,
            max_slot: None,
            position_of: None,
        }));
        let state_by_slot = states
            .iter()
            .enumerate()
            .map(|(i, s)| (s.slot, i))
            .collect::<HashMap<_, _>>();
        let derivative_is_state = states
            .iter()
            .map(|s| state_by_slot.get(&s.deriv_slot).copied())
            .collect::<Vec<_>>();
        for (i, s) in states.iter_mut().enumerate() {
            s.position_of =
                derivative_is_state[i].filter(|&j| j != i && derivative_is_state[j].is_none());
        }

        let mut clock_builders = (0..spec.clocks.len())
            .map(|_| ProgramBuilder::default())
            .collect::<Vec<_>>();
        let mut clock_discrete = vec![Vec::new(); spec.clocks.len()];
        let mut clock_delays = vec![Vec::new(); spec.clocks.len()];
        let discrete = spec
            .discrete
            .iter()
            .zip(&discrete_vars)
            .enumerate()
            .map(|(i, (d, &var))| {
                let origin = origin_of(&d.component, &d.source);
                let path = format!("discrete[{i}]");
                let info = &names.vars[var];
                let site_initial = ExprSite {
                    variable: &d.id,
                    path: format!("{path}.initial"),
                    origin: &origin,
                    noise_clock: None,
                    reads: Reads::Initial,
                };
                let initial_slot = lw
                    .lower_declared(
                        &mut initial,
                        &site_initial,
                        &d.initial,
                        &info.unit,
                        &info.unit_text,
                    )?
                    .slot;
                let update_slot = match (&d.clock, &d.update) {
                    (Some(clock), Some(update)) => {
                        let c = find_clock(clock, &d.id, &path, &origin)?;
                        let site = ExprSite {
                            variable: &d.id,
                            path: format!("{path}.update"),
                            origin: &origin,
                            noise_clock: Some(c as u32),
                            reads: Reads::Any,
                        };
                        let slot = lw
                            .lower_declared(
                                &mut clock_builders[c],
                                &site,
                                update,
                                &info.unit,
                                &info.unit_text,
                            )?
                            .slot;
                        clock_discrete[c].push(i);
                        slot
                    }
                    (None, None) => initial_slot,
                    _ => return Err(invalid(path, origin, Problem::DiscreteClock)),
                };
                Ok(DiscreteInfo {
                    var,
                    update_slot,
                    initial_slot,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut offset = 0;
        let delays = spec
            .delays
            .iter()
            .zip(&delay_vars)
            .enumerate()
            .map(|(i, (d, &var))| {
                let origin = origin_of(&d.component, &d.source);
                let path = format!("delays[{i}]");
                let info = &names.vars[var];
                let clock = find_clock(&d.clock, &d.id, &path, &origin)?;
                let site = ExprSite {
                    variable: &d.id,
                    path: format!("{path}.input"),
                    origin: &origin,
                    noise_clock: Some(clock as u32),
                    reads: Reads::Any,
                };
                let input_slot = lw
                    .lower_declared(
                        &mut clock_builders[clock],
                        &site,
                        &d.input,
                        &info.unit,
                        &info.unit_text,
                    )?
                    .slot;
                let site_initial = ExprSite {
                    variable: &d.id,
                    path: format!("{path}.initial"),
                    origin: &origin,
                    noise_clock: None,
                    reads: Reads::Initial,
                };
                let initial_slot = lw
                    .lower_declared(
                        &mut initial,
                        &site_initial,
                        &d.initial,
                        &info.unit,
                        &info.unit_text,
                    )?
                    .slot;
                clock_delays[clock].push(i);
                let info = DelayInfo {
                    var,
                    input_slot,
                    initial_slot,
                    samples: d.samples,
                    offset,
                };
                offset += d.samples;
                Ok(info)
            })
            .collect::<Result<Vec<_>>>()?;
        let clocks = spec
            .clocks
            .iter()
            .zip(clock_builders)
            .zip(clock_discrete.into_iter().zip(clock_delays))
            .map(|((c, b), (discrete, delays))| ClockInfo {
                period: c.period,
                phase: c.phase,
                program: b.finish(),
                discrete,
                delays,
            })
            .collect();

        let discrete_index = |id: &str| spec.discrete.iter().position(|d| d.id == id);
        let input_index = |id: &str| spec.inputs.iter().position(|d| d.id == id);
        let mode_index = |id: &str| spec.modes.iter().position(|d| d.id == id);
        let compile_actions = |lw: &mut Lowerer,
                               owner: &str,
                               path: &str,
                               origin: &Origin,
                               actions: &[ActionSpec]|
         -> Result<ActionSet> {
            let unknown = |kind: &'static str, id: &str, j: usize| {
                Error::from(UnknownDetails {
                    variable: owner.to_string(),
                    path: format!("{path}.actions[{j}]"),
                    origin: origin.clone(),
                    kind,
                    id: id.to_string(),
                })
            };
            let compiled = actions
                .iter()
                .enumerate()
                .map(|(j, a)| {
                    let site = ExprSite {
                        variable: owner,
                        path: format!("{path}.actions[{j}].value"),
                        origin,
                        noise_clock: None,
                        reads: Reads::Any,
                    };
                    let mut value_program = ProgramBuilder::default();
                    let (kind, after, name) = match a {
                        ActionSpec::SetMode(m) => (
                            ActionKind::SetMode {
                                mode: mode_index(&m.set_mode)
                                    .ok_or_else(|| unknown("mode", &m.set_mode, j))?,
                                value: m.value,
                            },
                            &m.after,
                            &m.name,
                        ),
                        ActionSpec::SetDiscrete(d) => {
                            let discrete = discrete_index(&d.set_discrete)
                                .ok_or_else(|| unknown("discrete variable", &d.set_discrete, j))?;
                            let info = &lw.names.vars[discrete_vars[discrete]];
                            let (unit, text) = (info.unit, info.unit_text.clone());
                            let slot = lw
                                .lower_declared(&mut value_program, &site, &d.value, &unit, &text)?
                                .slot;
                            (
                                ActionKind::SetDiscrete { discrete, slot },
                                &d.after,
                                &d.name,
                            )
                        }
                        ActionSpec::SetInput(d) => {
                            let input = input_index(&d.set_input)
                                .ok_or_else(|| unknown("input", &d.set_input, j))?;
                            let info = &lw.names.vars[inputs[input]];
                            let (unit, text) = (info.unit, info.unit_text.clone());
                            let slot = lw
                                .lower_declared(&mut value_program, &site, &d.value, &unit, &text)?
                                .slot;
                            (ActionKind::SetInput { input, slot }, &d.after, &d.name)
                        }
                        ActionSpec::Enable(l) => (
                            ActionKind::Lock {
                                lock: network
                                    .lock_index(&l.enable)
                                    .ok_or_else(|| unknown("lock", &l.enable, j))?,
                                enabled: true,
                            },
                            &l.after,
                            &l.name,
                        ),
                        ActionSpec::Disable(l) => (
                            ActionKind::Lock {
                                lock: network
                                    .lock_index(&l.disable)
                                    .ok_or_else(|| unknown("lock", &l.disable, j))?,
                                enabled: false,
                            },
                            &l.after,
                            &l.name,
                        ),
                        ActionSpec::Log(l) => (ActionKind::Log(l.log.clone()), &l.after, &l.name),
                        ActionSpec::Stop(s) => {
                            (ActionKind::Stop(s.stop.clone()), &s.after, &s.name)
                        }
                    };
                    let after_site = ExprSite {
                        path: format!("{path}.actions[{j}].after"),
                        ..site
                    };
                    let mut after_program = ProgramBuilder::default();
                    let after = match after {
                        None => None,
                        Some(Expr::Number(seconds)) if *seconds >= 0. && seconds.is_finite() => {
                            Some(lw.slots.constant(*seconds))
                        }
                        Some(Expr::Number(seconds)) => {
                            return Err(invalid(
                                after_site.path,
                                origin.clone(),
                                Problem::NotFinite(*seconds),
                            ));
                        }
                        Some(e) => Some(
                            lw.lower_declared(
                                &mut after_program,
                                &after_site,
                                e,
                                &Unit::si(Dim::TIME),
                                "s",
                            )?
                            .slot,
                        ),
                    };
                    Ok(CompiledAction {
                        kind,
                        value_program: value_program.finish(),
                        after,
                        after_program: after_program.finish(),
                        name: name.clone(),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(ActionSet { actions: compiled })
        };

        let events = spec
            .events
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let origin = origin_of(&e.component, &e.source);
                let path = format!("events[{i}]");
                if !(e.hysteresis >= 0. && e.hysteresis.is_finite()) {
                    return Err(invalid(path, origin, Problem::NotFinite(e.hysteresis)));
                }
                let site = ExprSite {
                    variable: &e.id,
                    path: format!("{path}.guard"),
                    origin: &origin,
                    noise_clock: None,
                    reads: Reads::Any,
                };
                let guard_slot = lw.lower(&mut guards, &site, &e.guard)?.slot;
                let actions = compile_actions(&mut lw, &e.id, &path, &origin, &e.actions)?;
                Ok(EventInfo {
                    id: e.id.clone(),
                    guard_slot,
                    direction: e.direction,
                    hysteresis: e.hysteresis,
                    priority: e.priority,
                    actions,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let event_order = (0..events.len())
            .sorted_by(|&a, &b| {
                (events[a].priority, &events[a].id).cmp(&(events[b].priority, &events[b].id))
            })
            .collect();
        let timed = spec
            .timed_events
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let origin = origin_of(&e.component, &e.source);
                let path = format!("timed_events[{i}]");
                if !e.time.is_finite() {
                    return Err(invalid(path, origin, Problem::NotFinite(e.time)));
                }
                let actions = compile_actions(&mut lw, &e.id, &path, &origin, &e.actions)?;
                Ok(TimedInfo {
                    id: e.id.clone(),
                    time: e.time,
                    actions,
                })
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .sorted_by(|a, b| a.time.total_cmp(&b.time).then_with(|| a.id.cmp(&b.id)))
            .collect();

        let monitors = spec
            .monitors
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let origin = origin_of(&m.component, &m.source);
                let path = format!("monitors[{i}]");
                let site = |field: &str| ExprSite {
                    variable: &m.id,
                    path: format!("{path}.{field}"),
                    origin: &origin,
                    noise_clock: None,
                    reads: Reads::Any,
                };
                let value = lw.lower(&mut monitor_program, &site("expr"), &m.expr)?;
                let when_slot = m
                    .when
                    .as_ref()
                    .map(|w| {
                        lw.lower_declared(&mut monitor_program, &site("when"), w, &Unit::NONE, "1")
                    })
                    .transpose()?
                    .map(|v| v.slot);
                let window = match (m.kind, m.window) {
                    (MonitorKind::WindowMeanMax, Some(w)) if w > 0. && w.is_finite() => w,
                    (MonitorKind::WindowMeanMax, _) => {
                        return Err(invalid(path, origin, Problem::BadWindow));
                    }
                    _ => 0.,
                };
                let dim = match m.kind {
                    MonitorKind::Integral => value.dim * Dim::TIME,
                    MonitorKind::FirstTrueTime
                    | MonitorKind::CountTrueTime
                    | MonitorKind::Crossings => Dim::TIME,
                    _ => value.dim,
                };
                let (unit, unit_text) = match &m.unit {
                    Some(text) => {
                        let unit = Unit::parse(text).map_err(|source| Error::Unit {
                            path: format!("{path}.unit"),
                            source,
                        })?;
                        if unit.dim != dim {
                            return Err(Error::from(DeclaredUnitDetails {
                                variable: m.id.clone(),
                                path: format!("{path}.unit"),
                                origin,
                                declared: text.clone(),
                                declared_dim: unit.dim,
                                found: dim,
                            }));
                        }
                        (unit, text.clone())
                    }
                    None => single_variable(&m.expr)
                        .filter(|_| {
                            matches!(
                                m.kind,
                                MonitorKind::Max
                                    | MonitorKind::Min
                                    | MonitorKind::WindowMeanMax
                                    | MonitorKind::Mean
                                    | MonitorKind::Last
                            )
                        })
                        .and_then(|id| names.find(id))
                        .map(|var| &names.vars[var])
                        .filter(|var| var.unit.dim == dim)
                        .map_or_else(
                            || (Unit::si(dim), dim.to_string()),
                            |var| (var.unit, var.unit_text.clone()),
                        ),
                };
                Ok(MonitorInfo {
                    id: m.id.clone(),
                    kind: m.kind,
                    value_slot: value.slot,
                    when_slot,
                    window,
                    direction: m.direction,
                    unit,
                    unit_text,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        let find_var = |id: &str, path: &str| {
            names.find(id).ok_or_else(|| {
                Error::from(UnknownDetails {
                    variable: "record".to_string(),
                    path: path.to_string(),
                    origin: Origin::default(),
                    kind: "variable",
                    id: id.to_string(),
                })
            })
        };
        let record = spec
            .record
            .as_ref()
            .map(|r| {
                if !r.vars.is_empty() && !(r.interval > 0. && r.interval.is_finite()) {
                    return Err(invalid(
                        "record".to_string(),
                        Origin::default(),
                        Problem::BadInterval,
                    ));
                }
                if !r.windows.iter().all(|&[start, end]| {
                    start.is_finite() && end.is_finite() && 0. <= start && start <= end
                }) {
                    return Err(invalid(
                        "record.windows".to_string(),
                        Origin::default(),
                        Problem::BadRecordWindow,
                    ));
                }
                // A variable named twice, or by two ids that resolve to it, is recorded once.
                let unique = |ids: &[String], path: &str| {
                    ids.iter()
                        .map(|v| find_var(v, path))
                        .collect::<Result<Vec<_>>>()
                        .map(|vars| vars.into_iter().unique().collect())
                };
                Ok(RecordInfo {
                    vars: unique(&r.vars, "record.vars")?,
                    interval: r.interval,
                    full_rate: unique(&r.full_rate, "record.full_rate")?,
                    windows: r.windows.clone(),
                })
            })
            .transpose()?;

        check_ports(&spec.components, &names)?;

        let digests = crate::metadata::digests(&spec)?;
        let mut model = Model {
            settings: spec.settings.clone(),
            names,
            n_slots: slots.next as usize,
            constants: slots.constants,
            tables,
            noise,
            parameters,
            inputs,
            states,
            discrete,
            delays,
            delay_buffer_len: offset,
            modes,
            clocks,
            trajectories,
            events,
            event_order,
            timed,
            network,
            monitors,
            record,
            initial: initial.finish(),
            stage_a: stage_a.finish(),
            stage_c: stage_c.finish(),
            stage_f: stage_f.finish(),
            guards: guards.finish(),
            monitor_program: monitor_program.finish(),
            unaccounted,
            digests,
            metadata: Metadata::default(),
            spec,
        };
        let values = model.static_values();
        model.network.check(&values)?;
        model.metadata = Metadata::build(&model, [&order_a, &order_c, &order_f]);
        Ok(model)
    }

    /// What a viewer needs to show the model: its variables, network, events and monitors.
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// The digests of the spec and of its parameter values.
    pub fn digests(&self) -> &Digests {
        &self.digests
    }

    /// The spec the model was compiled from.
    pub fn spec(&self) -> &ModelSpec {
        &self.spec
    }

    pub(crate) fn parameter_change(&self, index: usize) -> ChangeClass {
        self.spec.parameters[index].change
    }
}

fn lower_signal(
    spec: &ModelSpec,
    names: &Names,
    signal_vars: &[usize],
    origins: &[Origin],
    lw: &mut Lowerer,
    prog: &mut ProgramBuilder,
    i: usize,
) -> Result<()> {
    let s = &spec.signals[i];
    let var = signal_vars[i];
    let info = &names.vars[var];
    let site = ExprSite {
        variable: &s.id,
        path: format!("signals[{i}].expr"),
        origin: &origins[i],
        noise_clock: None,
        reads: Reads::Any,
    };
    let since = prog.len();
    let val = lw.lower_declared(prog, &site, &s.expr, &info.unit, &info.unit_text)?;
    prog.store(val, var as u32, since);
    Ok(())
}

/// The variable an expression reads when it is that variable, its negation or its absolute
/// value, which have the variable's unit.
fn single_variable(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Ref(r) => Some(&r.id),
        Expr::Op(op) if matches!(op.op.as_str(), "neg" | "abs") => match op.args.as_slice() {
            [arg] => single_variable(arg),
            _ => None,
        },
        _ => None,
    }
}
