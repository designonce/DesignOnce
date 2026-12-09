/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use itertools::Itertools;
use serde::Deserialize;
use serde::Serialize;

use crate::Error;
use crate::Result;
use crate::compile::Model;
use crate::compile::VarKind;
use crate::events::ActionKind;
use crate::events::ActionRecord;
use crate::events::ActionSet;
use crate::events::ActionSource;
use crate::events::Arm;
use crate::events::EventRecord;
use crate::events::Pending;
use crate::expr::EvalCtx;
use crate::expr::Fault;
use crate::linalg;
use crate::metadata::parameter_digest;
use crate::monitor::MonitorResult;
use crate::monitor::MonitorState;
use crate::network::ElasticSample;
use crate::network::Energy;
use crate::network::NetSolve;
use crate::network::Stored;
use crate::record::ExportSpec;
use crate::record::FullRateSeries;
use crate::record::RECORDING_FILE_FORMAT;
use crate::record::RECORDING_FILE_PLAIN_VERSION;
use crate::record::RECORDING_FILE_VERSION;
use crate::record::Recording;
use crate::record::Series;
use crate::record::SystemRecordingFile;
use crate::spec::ChangeClass;
use crate::spec::Method;

/// Two scheduled times closer than this fraction of the timestep are the same instant. It is a
/// design value well above the rounding of times built from sums of steps, not a rounding bound.
const TIME_SNAP: f64 = 1e-6;

/// The [`schema`](Checkpoint::schema) of the checkpoints this crate writes and restores.
pub const CHECKPOINT_SCHEMA: u32 = 3;

/// What part of a [`Checkpoint`] does not fit a run, in [`Error::Checkpoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointMismatch {
    /// The [`schema`](Checkpoint::schema) is not [`CHECKPOINT_SCHEMA`].
    Schema,
    /// The [`model_digest`](Checkpoint::model_digest) is not the run's model's.
    ModelDigest,
    /// The [`parameter_digest`](Checkpoint::parameter_digest) is not the digest of the
    /// checkpoint's parameter values.
    ParameterDigest,
    /// A list of values has a length that does not fit the model.
    Length,
    /// The recording, the full-rate samples or the event log are out of order, not finite, or
    /// name other variables than the model records.
    History,
    /// The initial operating point names a variable the model does not have, or has a value
    /// that is not finite.
    InitialPoint,
}

impl fmt::Display for CheckpointMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CheckpointMismatch::Schema => "schema",
            CheckpointMismatch::ModelDigest => "model digest",
            CheckpointMismatch::ParameterDigest => "parameter digest",
            CheckpointMismatch::Length => "length",
            CheckpointMismatch::History => "recording history",
            CheckpointMismatch::InitialPoint => "initial operating point",
        })
    }
}

/// Whether a [`Run`] can still advance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// The run can advance.
    Running,
    /// A `stop` action of an event ended the run; [`Run::reset`] starts it again.
    Stopped {
        /// When the action applied, in seconds.
        time: f64,
        /// The action's message.
        message: String,
    },
    /// A step failed, for example on a value that is not finite; [`Run::reset`] starts the run
    /// again.
    Failed {
        /// When the step failed, in seconds.
        time: f64,
        /// What went wrong.
        reason: String,
        /// Ids of the variables or spec paths involved.
        variables: Vec<String>,
    },
}

/// What one call of [`Run::advance`] or [`Run::advance_steps`] did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// The run's time after the call, in seconds.
    pub time: f64,
    /// Steps accepted by this call.
    pub steps: u64,
    /// The requested time or step count was reached.
    pub complete: bool,
    /// The call returned early because its cancel flag was set.
    pub cancelled: bool,
    /// The message of the `stop` action that ended the run during this call, if one did.
    pub stopped: Option<String>,
    /// The requested end was not on the step grid, so the last step was shortened to it.
    pub end_cut: bool,
}

/// How [`Run::set_parameter`] applied a new value, from the parameter's [`ChangeClass`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParameterChange {
    /// The value takes effect at the next step.
    Live,
    /// The run was reset with the new value.
    Reinitialized,
}

/// Counts and notes about a run's numerics since time 0, from [`Run::diagnostics`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Diagnostics {
    /// Advances whose end shortened a step.
    pub end_cuts: u64,
    /// Consistent loops of ideal transformers and locks, found with every lock enabled. Their
    /// redundant constraints carry no reaction.
    pub redundant_constraints: Vec<String>,
    /// Regularizations and contact laws of network elements.
    pub network_notes: Vec<String>,
    /// Accepted steps in which a dissipator put power into the network.
    pub dissipator_generated_steps: u64,
    /// Energy dissipators put into the network, in J.
    pub dissipator_generated: f64,
}

/// The run's state at one time; continuing from it reproduces the run bit for bit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// The checkpoint format's version; [`Run::restore`] refuses any other.
    pub schema: u32,
    /// The [`Digests::model`](crate::Digests::model) of the model the run was made from.
    pub model_digest: String,
    /// The digest of the run's parameter values, as [`Run::parameter_digest`] gives it.
    pub parameter_digest: String,
    /// The run's time, in seconds.
    pub time: f64,
    /// Steps the run had accepted, as [`Run::steps`] gives it.
    pub step: u64,
    pub(crate) parameters: Vec<f64>,
    pub(crate) inputs: Vec<f64>,
    pub(crate) grid_steps: u64,
    pub(crate) x: Vec<f64>,
    pub(crate) discrete: Vec<f64>,
    pub(crate) delays: Vec<f64>,
    pub(crate) delay_buffer: Vec<f64>,
    pub(crate) delay_heads: Vec<usize>,
    pub(crate) modes: Vec<bool>,
    pub(crate) ticks: Vec<u64>,
    pub(crate) timed_next: usize,
    pub(crate) pending: Vec<Pending>,
    pub(crate) pending_seq: u64,
    pub(crate) arms: Vec<Arm>,
    pub(crate) network: crate::network::NetworkRunState,
    pub(crate) monitors: Vec<MonitorState>,
    #[serde(default)]
    pub(crate) series: Vec<Series>,
    #[serde(default)]
    pub(crate) full_rate_times: Vec<f64>,
    #[serde(default)]
    pub(crate) full_rate: Vec<FullRateSeries>,
    #[serde(default)]
    pub(crate) events: Vec<EventRecord>,
    #[serde(default)]
    pub(crate) interrupted: bool,
    #[serde(default)]
    pub(crate) initial_point: Option<Vec<(usize, f64)>>,
    pub(crate) stored0: Stored,
    pub(crate) status: Status,
    pub(crate) diagnostics: Diagnostics,
}

impl Checkpoint {
    /// The checkpoint as JSON text, which [`from_json`](Self::from_json) reads back exactly.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] when serde cannot write a value.
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    /// Reads a checkpoint from JSON text. It checks only the JSON; [`Run::restore`] checks the
    /// checkpoint against a model.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] when the text is not a checkpoint.
    pub fn from_json(text: &str) -> Result<Checkpoint> {
        Ok(serde_json::from_str(text)?)
    }

    fn valid_history(&self, model: &Model) -> bool {
        let valid_time = |t: f64| t.is_finite() && t >= 0. && t <= self.time;
        if !self.time.is_finite()
            || self.time < 0.
            || self.events.iter().any(|event| {
                !valid_time(event.time)
                    || event.actions.iter().any(|a| {
                        a.value.is_some_and(|v| !v.is_finite())
                            || a.queued_for
                                .is_some_and(|t| !t.is_finite() || t < event.time)
                    })
            })
            || self
                .events
                .windows(2)
                .any(|pair| pair[0].time > pair[1].time)
        {
            return false;
        }
        let Some(record) = &model.record else {
            return self.full_rate_times.is_empty();
        };
        let matches_var = |var: usize, id: &str, unit: &str| {
            let info = &model.names.vars[var];
            info.id == id && info.unit_text == unit
        };
        if self
            .full_rate_times
            .iter()
            .any(|&t| !valid_time(t) || !record.full_rate_at(t, model.snap()))
            || self
                .full_rate_times
                .windows(2)
                .any(|pair| pair[0] >= pair[1])
            || self
                .full_rate
                .iter()
                .zip(&record.full_rate)
                .any(|(s, &var)| {
                    !matches_var(var, &s.id, &s.unit)
                        || s.values.len() != self.full_rate_times.len()
                        || s.values.iter().any(|v| !v.is_finite())
                })
        {
            return false;
        }
        let last_index = ((self.time + model.snap()) / record.interval).floor() as u64;
        self.series.iter().zip(&record.vars).all(|(s, &var)| {
            matches_var(var, &s.id, &s.unit)
                && s.valid_history(
                    last_index,
                    self.time,
                    record.interval,
                    model.settings.timestep,
                )
        })
    }
}

/// The value table and what evaluation reads besides it.
#[derive(Clone, Debug)]
pub(crate) struct Workspace {
    pub values: Vec<f64>,
    pub ticks: Vec<u64>,
    pub fault: Option<Fault>,
    pub net: NetSolve,
}

struct Failure {
    reason: String,
    variables: Vec<String>,
}

impl Model {
    /// Evaluates signals and the network at `(t, x)` with everything else held.
    pub(crate) fn evaluate(&self, ws: &mut Workspace, t: f64, x: &[f64]) {
        let Workspace {
            values: v,
            ticks,
            fault,
            net,
        } = ws;
        v[0] = t;
        self.states
            .iter()
            .zip(x)
            .for_each(|(s, &xi)| v[s.slot as usize] = xi);
        self.trajectories.iter().for_each(|tr| tr.evaluate(t, v));
        let mut cx = self.context(ticks);
        self.stage_a.run(v, &mut cx);
        if net.dirty {
            self.network.rebuild(v, net);
        }
        self.network.stage_one(v);
        self.stage_c.run(v, &mut cx);
        self.network.stage_two(v);
        self.network.solve(v, net);
        self.stage_f.run(v, &mut cx);
        if let Some(f) = cx.fault {
            fault.get_or_insert(f);
        }
    }

    fn evaluate_guards(&self, ws: &mut Workspace, t: f64, x: &[f64]) {
        self.evaluate(ws, t, x);
        let mut cx = self.context(&ws.ticks);
        self.guards.run(&mut ws.values, &mut cx);
        if let Some(f) = cx.fault {
            ws.fault.get_or_insert(f);
        }
    }

    pub(crate) fn context<'a>(&'a self, ticks: &'a [u64]) -> EvalCtx<'a> {
        EvalCtx {
            tables: &self.tables,
            noise: &self.noise,
            ticks,
            seed: self.settings.seed,
            fault: None,
        }
    }

    /// Time derivatives from the last evaluation; a state at a bound does not move past it.
    pub(crate) fn derivatives(&self, v: &[f64], x: &[f64], dx: &mut [f64]) {
        for (i, s) in self.states.iter().enumerate() {
            let d = v[s.deriv_slot as usize];
            let below = s.min_slot.is_some_and(|m| x[i] <= v[m as usize] && d < 0.);
            let above = s.max_slot.is_some_and(|m| x[i] >= v[m as usize] && d > 0.);
            dx[i] = if d.is_finite() && (below || above) {
                0.
            } else {
                d
            };
        }
    }

    /// Writes the state bounds and the network's projection limits of the evaluation in `v`.
    pub(crate) fn capture_bounds(&self, v: &[f64], out: &mut Vec<f64>) {
        out.clear();
        for s in &self.states {
            out.push(s.min_slot.map_or(f64::NEG_INFINITY, |m| v[m as usize]));
            out.push(s.max_slot.map_or(f64::INFINITY, |m| v[m as usize]));
        }
        self.network.capture_bounds(v, out);
    }

    /// Puts network states back on their constraints and clamps states to `bounds`, from
    /// [`Model::capture_bounds`].
    pub(crate) fn project(&self, bounds: &[f64], net: &NetSolve, x: &mut [f64]) {
        let n = self.states.len();
        let base = self.network_base();
        self.network.project(&bounds[2 * n..], net, &mut x[base..]);
        for (i, x) in x.iter_mut().enumerate() {
            *x = x.max(bounds[2 * i]).min(bounds[2 * i + 1]);
        }
    }

    /// Index of the first network state in the state vector.
    pub(crate) fn network_base(&self) -> usize {
        self.states.len() - self.network.states.len()
    }

    /// Values after a parameter-only evaluation at reset: constants, parameters and stage (a).
    pub(crate) fn static_values(&self) -> Vec<f64> {
        let mut v = vec![0.; self.n_slots];
        self.constants
            .iter()
            .for_each(|&(slot, c)| v[slot as usize] = c);
        for (&var, p) in self.parameters.iter().zip(&self.spec.parameters) {
            v[var] = self.names.vars[var].unit.to_si(p.value);
        }
        let ticks = vec![0; self.clocks.len()];
        let mut cx = self.context(&ticks);
        self.stage_a.run(&mut v, &mut cx);
        v
    }

    fn evaluation_failure(&self, fault: Fault) -> Failure {
        match fault {
            Fault::TableRange { table, x } => {
                let table = &self.tables[table as usize];
                Failure {
                    reason: format!("lookup of {x} is outside table {}", table.id),
                    variables: vec![table.id.clone()],
                }
            }
        }
    }

    fn check_evaluation_fault(&self, ws: &mut Workspace) -> Result<(), Failure> {
        if let Some(fault) = &ws.net.fault {
            return Err(Failure {
                reason: fault.reason.clone(),
                variables: fault.variables.clone(),
            });
        }
        if let Some(fault) = ws.fault.take() {
            return Err(self.evaluation_failure(fault));
        }
        Ok(())
    }

    fn check_finite(&self, ws: &mut Workspace, x: &[f64]) -> Result<(), Failure> {
        self.check_evaluation_fault(ws)?;
        let named = self.names.len();
        if x.iter().all(|v| v.is_finite()) && ws.values[..named].iter().all(|v| v.is_finite()) {
            return Ok(());
        }
        let variables = (0..named)
            .filter(|&i| !ws.values[i].is_finite() && self.names.vars[i].kind != VarKind::State)
            .map(|i| self.names.vars[i].id.clone())
            .chain(
                x.iter()
                    .enumerate()
                    .filter(|(_, v)| !v.is_finite())
                    .map(|(i, _)| self.state_name(i)),
            )
            .unique()
            .collect();
        Err(Failure {
            reason: "non-finite value".to_string(),
            variables,
        })
    }

    fn snap(&self) -> f64 {
        TIME_SNAP * self.settings.timestep
    }

    fn state_name(&self, i: usize) -> String {
        match self.states[i].name {
            Some(var) => self.names.vars[var].id.clone(),
            None => {
                let net = &self.network;
                match i + net.states.len() - self.states.len() {
                    j if j == net.external_work_state => "network.external_work",
                    _ => "network.dissipated",
                }
                .to_string()
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Scratch {
    x0: Vec<f64>,
    k1: Vec<f64>,
    x1: Vec<f64>,
    xh: Vec<f64>,
    k2: Vec<f64>,
    k3: Vec<f64>,
    k4: Vec<f64>,
    tmp: Vec<f64>,
    f1: Vec<f64>,
    resid: Vec<f64>,
    delta: Vec<f64>,
    jac: Vec<f64>,
    perm: Vec<usize>,
    staged: Vec<f64>,
    due: Vec<bool>,
    bounds: Vec<f64>,
    elastic: Vec<ElasticSample>,
}

impl Scratch {
    fn new(n: usize, method: Method) -> Scratch {
        let v = || vec![0.; n];
        let dense = if method == Method::ImplicitTrapezoid {
            n * n
        } else {
            0
        };
        Scratch {
            x0: v(),
            k1: v(),
            x1: v(),
            xh: v(),
            k2: v(),
            k3: v(),
            k4: v(),
            tmp: v(),
            f1: v(),
            resid: v(),
            delta: v(),
            jac: vec![0.; dense],
            perm: vec![0; n],
            staged: Vec::new(),
            due: Vec::new(),
            bounds: Vec::new(),
            elastic: Vec::new(),
        }
    }
}

/// Integrates from `sc.x0` at `t` over `h` into `sc.x1`, given `sc.k1 = f(t, x0)`.
fn integrate(
    model: &Model,
    ws: &mut Workspace,
    sc: &mut Scratch,
    t: f64,
    h: f64,
) -> Result<(), Failure> {
    let n = model.states.len();
    match model.settings.method {
        Method::SemiImplicitEuler => {
            for i in 0..n {
                if model.states[i].position_of.is_none() {
                    sc.x1[i] = sc.x0[i] + h * sc.k1[i];
                }
            }
            for i in 0..n {
                if let Some(j) = model.states[i].position_of {
                    sc.x1[i] = sc.x0[i] + h * sc.x1[j];
                }
            }
        }
        Method::Rk4 => {
            let Scratch {
                x0,
                k1,
                x1,
                k2,
                k3,
                k4,
                tmp,
                ..
            } = sc;
            let mut stage =
                |base: &[f64], scale: f64, time: f64, out: &mut [f64], tmp: &mut [f64]| {
                    (0..n).for_each(|i| tmp[i] = x0[i] + scale * base[i]);
                    model.evaluate(ws, time, tmp);
                    model.derivatives(&ws.values, tmp, out);
                };
            stage(k1, 0.5 * h, t + 0.5 * h, k2, tmp);
            stage(k2, 0.5 * h, t + 0.5 * h, k3, tmp);
            stage(k3, h, t + h, k4, tmp);
            (0..n).for_each(|i| x1[i] = x0[i] + h / 6. * (k1[i] + 2. * k2[i] + 2. * k3[i] + k4[i]));
        }
        Method::ImplicitTrapezoid => {
            let Scratch {
                x0,
                k1,
                x1,
                tmp,
                f1,
                resid,
                delta,
                jac,
                perm,
                ..
            } = sc;
            (0..n).for_each(|i| x1[i] = x0[i] + h * k1[i]);
            let tolerance = model.settings.newton_tolerance;
            for _ in 0..model.settings.newton_max_iterations {
                model.evaluate(ws, t + h, x1);
                model.derivatives(&ws.values, x1, f1);
                (0..n).for_each(|i| resid[i] = -(x1[i] - x0[i] - 0.5 * h * (k1[i] + f1[i])));
                for j in 0..n {
                    let saved = x1[j];
                    let step = linalg::jacobian_step(saved);
                    x1[j] = saved + step;
                    model.evaluate(ws, t + h, x1);
                    model.derivatives(&ws.values, x1, tmp);
                    x1[j] = saved;
                    for i in 0..n {
                        let identity = if i == j { 1. } else { 0. };
                        jac[i * n + j] = identity - 0.5 * h * (tmp[i] - f1[i]) / step;
                    }
                }
                if let Err(col) = linalg::factor(jac, n, perm) {
                    return Err(Failure {
                        reason: "implicit_trapezoid: singular Newton matrix".to_string(),
                        variables: vec![model.state_name(col)],
                    });
                }
                linalg::solve(jac, n, perm, resid, delta);
                (0..n).for_each(|i| x1[i] += delta[i]);
                if (0..n).all(|i| delta[i].abs() <= tolerance * (1. + x1[i].abs())) {
                    return Ok(());
                }
            }
            let worst = (0..n)
                .filter(|&i| delta[i].abs() > tolerance * (1. + x1[i].abs()))
                .map(|i| model.state_name(i))
                .collect();
            return Err(Failure {
                reason: "implicit_trapezoid: Newton did not converge".to_string(),
                variables: worst,
            });
        }
    }
    Ok(())
}

/// One simulation of a [`Model`] through time, from time 0.
///
/// A run holds the states, the recording, the monitors and the event log. It advances with
/// [`advance`](Self::advance) or [`advance_steps`](Self::advance_steps). Values are read and set
/// by variable id, in the variable's declared unit. [`checkpoint`](Self::checkpoint) and
/// [`restore`](Self::restore) save and continue it.
#[derive(Clone, Debug)]
pub struct Run {
    model: Arc<Model>,
    ws: Workspace,
    x: Vec<f64>,
    sc: Scratch,
    time: f64,
    step: u64,
    /// Steps of the timestep grid completed: the next grid time is `(grid_steps + 1) · dt`.
    grid_steps: u64,
    timed_next: usize,
    pending: Vec<Pending>,
    pending_seq: u64,
    delay_buffer: Vec<f64>,
    delay_heads: Vec<usize>,
    arms: Vec<Arm>,
    parameters: Vec<f64>,
    monitors: Vec<MonitorState>,
    series: Vec<Series>,
    full_rate_times: Vec<f64>,
    full_rate: Vec<FullRateSeries>,
    events: Vec<EventRecord>,
    status: Status,
    interrupted: bool,
    stored0: Stored,
    diagnostics: Diagnostics,
    /// Variables and their values in SI that [`Run::reset`] sets after returning to time 0.
    initial_point: Option<Vec<(usize, f64)>>,
}

impl Run {
    /// A run of `model` at time 0, with the spec's parameter and input values.
    ///
    /// A failure while evaluating the start sets the [`Status::Failed`] status.
    pub fn new(model: Arc<Model>) -> Run {
        let n = model.states.len();
        let mut run = Run {
            ws: Workspace {
                values: vec![0.; model.n_slots],
                ticks: vec![0; model.clocks.len()],
                fault: None,
                net: model.network.new_solve(),
            },
            x: vec![0.; n],
            sc: Scratch::new(n, model.settings.method),
            time: 0.,
            step: 0,
            grid_steps: 0,
            timed_next: 0,
            pending: Vec::new(),
            pending_seq: 0,
            delay_buffer: vec![0.; model.delay_buffer_len],
            delay_heads: vec![0; model.delays.len()],
            arms: Vec::new(),
            parameters: model.spec.parameters.iter().map(|p| p.value).collect(),
            monitors: Vec::new(),
            series: Vec::new(),
            full_rate_times: Vec::new(),
            full_rate: Vec::new(),
            events: Vec::new(),
            status: Status::Running,
            interrupted: false,
            stored0: Stored::default(),
            diagnostics: Diagnostics::default(),
            initial_point: None,
            model,
        };
        let inputs = run
            .model
            .spec
            .inputs
            .iter()
            .zip(&run.model.inputs)
            .map(|(i, &var)| run.model.names.vars[var].unit.to_si(i.value))
            .collect::<Vec<_>>();
        run.reset_with(&inputs);
        run
    }

    /// The model this run simulates.
    pub fn model(&self) -> &Arc<Model> {
        &self.model
    }

    /// The run's time, in seconds.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// The steps accepted since time 0, including steps that clocks, events or an end time
    /// shortened.
    pub fn steps(&self) -> u64 {
        self.step
    }

    /// Whether the run can advance, or why not.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The events that fired since time 0, in order.
    pub fn events(&self) -> &[EventRecord] {
        &self.events
    }

    /// Counts and notes about the run's numerics since time 0.
    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }

    fn var(&self, id: &str) -> Result<usize> {
        self.model
            .names
            .find(id)
            .ok_or_else(|| Error::UnknownVariable(id.to_string()))
    }

    /// The variable's value in its declared unit.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownVariable`] when the model has no variable `id`.
    pub fn value(&self, id: &str) -> Result<f64> {
        let var = self.var(id)?;
        Ok(self.model.names.vars[var].unit.from_si(self.ws.values[var]))
    }

    fn values_of(&self, ids: &[usize]) -> Vec<f64> {
        ids.iter().map(|&v| self.ws.values[v]).collect()
    }

    /// Sets input `id` to `value`, in its declared unit. Before the first step, the run's start
    /// takes the new value.
    ///
    /// # Errors
    ///
    /// - [`Error::UnknownVariable`] when the model has no variable `id`.
    /// - [`Error::WrongKind`] when `id` is not an input.
    /// - [`Error::NotFinite`] when `value` is not finite.
    pub fn set_input(&mut self, id: &str, value: f64) -> Result<()> {
        let var = self.var(id)?;
        let info = &self.model.names.vars[var];
        if info.kind != VarKind::Input {
            return Err(Error::WrongKind {
                id: id.to_string(),
                kind: info.kind.name(),
                expected: "an input",
            });
        }
        if !value.is_finite() {
            return Err(Error::NotFinite {
                id: id.to_string(),
                value,
            });
        }
        self.ws.values[var] = info.unit.to_si(value);
        self.refresh();
        self.restart_before_first_step();
        Ok(())
    }

    /// Sets parameter `id` to `value`, in its declared unit, as its [`ChangeClass`] allows.
    ///
    /// A [`ChangeClass::Live`] parameter changes at the run's current time; before the first step,
    /// the run's start takes the new value. A [`ChangeClass::Reinitialize`] parameter changes and
    /// the run returns to time 0, as [`reset`](Self::reset) does.
    ///
    /// # Errors
    ///
    /// - [`Error::UnknownVariable`] when the model has no variable `id`.
    /// - [`Error::WrongKind`] when `id` is not a parameter.
    /// - [`Error::NotFinite`] when `value` is not finite.
    /// - [`Error::NeedsRebuild`] when the parameter is [`ChangeClass::Rebuild`]: change its value
    ///   in the spec and compile a new [`Model`].
    pub fn set_parameter(&mut self, id: &str, value: f64) -> Result<ParameterChange> {
        let var = self.var(id)?;
        let info = &self.model.names.vars[var];
        if info.kind != VarKind::Parameter {
            return Err(Error::WrongKind {
                id: id.to_string(),
                kind: info.kind.name(),
                expected: "a parameter",
            });
        }
        if !value.is_finite() {
            return Err(Error::NotFinite {
                id: id.to_string(),
                value,
            });
        }
        let index = self
            .model
            .parameters
            .iter()
            .position(|&p| p == var)
            .unwrap_or(0);
        match self.model.parameter_change(index) {
            ChangeClass::Rebuild => Err(Error::NeedsRebuild { id: id.to_string() }),
            ChangeClass::Live => {
                self.parameters[index] = value;
                self.ws.values[var] = info.unit.to_si(value);
                self.ws.net.dirty = true;
                self.refresh();
                self.engage_network();
                self.restart_before_first_step();
                Ok(ParameterChange::Live)
            }
            ChangeClass::Reinitialize => {
                self.parameters[index] = value;
                self.reset();
                Ok(ParameterChange::Reinitialized)
            }
        }
    }

    /// Returns to time 0: states, discrete values, delays, modes, locks, events, monitors and the
    /// recording start again; parameters and inputs keep their current values. An operating
    /// point applied as initial is applied again.
    pub fn reset(&mut self) {
        let inputs = self.values_of(&self.model.inputs);
        self.reset_with(&inputs);
        if let Some(values) = self.initial_point.take() {
            self.set_values(&values);
            self.initial_point = Some(values);
        }
    }

    fn reset_with(&mut self, inputs: &[f64]) {
        let model = self.model.clone();
        let v = &mut self.ws.values;
        v.iter_mut().for_each(|x| *x = 0.);
        model
            .constants
            .iter()
            .for_each(|&(slot, c)| v[slot as usize] = c);
        model
            .parameters
            .iter()
            .zip(&self.parameters)
            .for_each(|(&var, &p)| v[var] = model.names.vars[var].unit.to_si(p));
        model
            .inputs
            .iter()
            .zip(inputs)
            .for_each(|(&var, &value)| v[var] = value);
        for (&var, m) in model.modes.iter().zip(&model.spec.modes) {
            v[var] = if m.initial { 1. } else { 0. };
        }
        self.ws.ticks.iter_mut().for_each(|t| *t = 0);
        self.ws.fault = None;
        model.trajectories.iter().for_each(|tr| tr.evaluate(0., v));
        let mut cx = model.context(&self.ws.ticks);
        model.initial.run(v, &mut cx);
        self.x
            .iter_mut()
            .zip(&model.states)
            .for_each(|(x, s)| *x = v[s.initial_slot as usize]);
        model
            .discrete
            .iter()
            .for_each(|d| v[d.var] = v[d.initial_slot as usize]);
        for (i, d) in model.delays.iter().enumerate() {
            let initial = v[d.initial_slot as usize];
            v[d.var] = initial;
            self.delay_buffer[d.offset..d.offset + d.samples]
                .iter_mut()
                .for_each(|b| *b = initial);
            self.delay_heads[i] = 0;
        }
        self.time = 0.;
        self.step = 0;
        self.grid_steps = 0;
        self.timed_next = 0;
        self.pending.clear();
        self.pending_seq = 0;
        self.ws.net = model.network.new_solve();
        self.status = Status::Running;
        self.interrupted = false;
        self.diagnostics = Diagnostics {
            redundant_constraints: model.network.redundant.clone(),
            network_notes: model.network.notes.clone(),
            ..Diagnostics::default()
        };
        self.events.clear();
        self.refresh();
        self.engage_network();
        self.arms = model
            .events
            .iter()
            .map(|e| e.initial_arm(self.ws.values[e.guard_slot as usize]))
            .collect();
        self.restart_observation();
    }

    /// Takes the current state as the start of the energy balance, the monitors and the
    /// recording, and samples it.
    fn restart_observation(&mut self) {
        let model = self.model.clone();
        self.stored0 = model.network.stored(&self.ws.values);
        let net = &mut self.ws.net.state;
        net.parametric_work = 0.;
        net.elastic.clear();
        net.elastic
            .extend(model.network.elastic_samples(&self.ws.values));
        self.monitors = model
            .monitors
            .iter()
            .map(|m| MonitorState::new(m.kind))
            .collect();
        let record = model.record.as_ref();
        self.series = record
            .map(|r| {
                r.vars
                    .iter()
                    .map(|&var| {
                        Series::new(
                            model.names.vars[var].id.clone(),
                            model.names.vars[var].unit_text.clone(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.full_rate_times.clear();
        self.full_rate = record
            .map(|r| {
                r.full_rate
                    .iter()
                    .map(|&var| FullRateSeries {
                        id: model.names.vars[var].id.clone(),
                        unit: model.names.vars[var].unit_text.clone(),
                        values: Vec::new(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Err(failure) = self.observe(0.) {
            self.fail(failure);
        }
    }

    /// Projects the velocities of every mechanical group onto its constraints by momentum and
    /// records position offsets, then re-evaluates.
    fn engage_network(&mut self) {
        let base = self.model.network_base();
        let model = self.model.clone();
        model
            .network
            .engage(&self.ws.values, &mut self.ws.net, &mut self.x[base..], None);
        self.refresh();
    }

    /// Re-evaluates at the current time and state, guards included.
    fn refresh(&mut self) {
        self.model.evaluate_guards(&mut self.ws, self.time, &self.x);
    }

    fn check_status(&self) -> Result<()> {
        match &self.status {
            Status::Running => Ok(()),
            Status::Stopped { time, message } => Err(Error::Stopped {
                time: *time,
                message: message.clone(),
            }),
            Status::Failed {
                time,
                reason,
                variables,
            } => Err(Error::Failed {
                time: *time,
                reason: reason.clone(),
                variables: variables.clone(),
            }),
        }
    }

    /// Advances by `seconds` of simulated time, checking `cancel` between steps.
    ///
    /// The run stops early when `cancel` is set or a `stop` action applies; [`Progress`] says
    /// which. When the end is not on the timestep grid, the last step is shortened to it.
    ///
    /// # Errors
    ///
    /// - [`Error::Stopped`] or [`Error::Failed`] when the run had already stopped or failed.
    /// - [`Error::NotFinite`] when `seconds` is not finite.
    /// - [`Error::NegativeTime`] when `seconds` is negative.
    /// - [`Error::Failed`] when a step fails; the run's [`Status`] is then
    ///   [`Failed`](Status::Failed).
    pub fn advance(&mut self, seconds: f64, cancel: &AtomicBool) -> Result<Progress> {
        self.check_status()?;
        if !seconds.is_finite() {
            return Err(Error::NotFinite {
                id: "seconds".to_string(),
                value: seconds,
            });
        }
        if seconds < 0. {
            return Err(Error::NegativeTime { seconds });
        }
        let end = self.time + seconds;
        let snap = self.model.snap();
        let start = self.step;
        let mut end_cut = false;
        self.interrupted = false;
        while self.time < end - snap {
            if cancel.load(Ordering::Relaxed) {
                self.interrupted = true;
                return Ok(self.progress(start, false, true, end_cut));
            }
            end_cut |= self.step_once(Some(end))?;
            if let Status::Stopped { .. } = self.status {
                return Ok(self.progress(start, false, false, end_cut));
            }
        }
        if end_cut {
            self.diagnostics.end_cuts += 1;
        }
        Ok(self.progress(start, true, false, end_cut))
    }

    /// Takes `n` steps of the timestep grid, shortened only by clocks and events. A `stop`
    /// action ends the call early.
    ///
    /// # Errors
    ///
    /// - [`Error::Stopped`] or [`Error::Failed`] when the run had already stopped or failed.
    /// - [`Error::Failed`] when a step fails; the run's [`Status`] is then
    ///   [`Failed`](Status::Failed).
    pub fn advance_steps(&mut self, n: u64) -> Result<Progress> {
        self.check_status()?;
        let start = self.step;
        self.interrupted = false;
        for _ in 0..n {
            self.step_once(None)?;
            if let Status::Stopped { .. } = self.status {
                return Ok(self.progress(start, false, false, false));
            }
        }
        Ok(self.progress(start, true, false, false))
    }

    fn progress(&self, start: u64, complete: bool, cancelled: bool, end_cut: bool) -> Progress {
        Progress {
            time: self.time,
            steps: self.step - start,
            complete,
            cancelled,
            stopped: match &self.status {
                Status::Stopped { message, .. } => Some(message.clone()),
                _ => None,
            },
            end_cut,
        }
    }

    fn fail(&mut self, failure: Failure) -> Error {
        self.status = Status::Failed {
            time: self.time,
            reason: failure.reason.clone(),
            variables: failure.variables.clone(),
        };
        self.refresh();
        Error::Failed {
            time: self.time,
            reason: failure.reason,
            variables: failure.variables,
        }
    }

    /// One accepted step; returns whether `end` shortened it.
    fn step_once(&mut self, end: Option<f64>) -> Result<bool> {
        let model = self.model.clone();
        let snap = model.snap();
        let dt = model.settings.timestep;
        model
            .check_finite(&mut self.ws, &self.x)
            .map_err(|f| self.fail(f))?;
        self.fire_due().map_err(|f| self.fail(f))?;
        if self.status != Status::Running {
            return Ok(false);
        }
        self.add_parametric_work();
        let t = self.time;
        let nominal = (self.grid_steps + 1) as f64 * dt;
        let mut target = nominal;
        let scheduled = model
            .clocks
            .iter()
            .zip(&self.ws.ticks)
            .map(|(c, &k)| c.tick_time(k))
            .chain(model.timed.get(self.timed_next).map(|e| e.time))
            .chain(self.pending.first().map(|p| p.time));
        for time in scheduled {
            if time < target - snap {
                target = time;
            }
        }
        let mut end_cut = false;
        if let Some(end) = end
            && end < target - snap
        {
            target = end;
            end_cut = true;
        }
        let mut on_grid = target == nominal;
        let mut h = target - t;

        self.sc.x0.copy_from_slice(&self.x);
        model.derivatives(&self.ws.values, &self.x, &mut self.sc.k1);
        model.capture_bounds(&self.ws.values, &mut self.sc.bounds);
        self.trial(h).map_err(|f| self.fail(f))?;
        let crossing = model
            .events
            .iter()
            .zip(&self.arms)
            .any(|(e, &arm)| e.fires(arm, self.ws.values[e.guard_slot as usize]));
        if crossing {
            let tolerance = model.settings.event_time_tolerance;
            let (mut lo, mut hi) = (0., h);
            self.sc.xh.copy_from_slice(&self.sc.x1);
            while hi - lo > tolerance {
                let mid = lo + 0.5 * (hi - lo);
                self.trial(mid).map_err(|f| self.fail(f))?;
                let fires = model
                    .events
                    .iter()
                    .zip(&self.arms)
                    .any(|(e, &arm)| e.fires(arm, self.ws.values[e.guard_slot as usize]));
                if fires {
                    hi = mid;
                    self.sc.xh.copy_from_slice(&self.sc.x1);
                } else {
                    lo = mid;
                }
            }
            h = hi;
            self.sc.x1.copy_from_slice(&self.sc.xh);
            self.evaluate_at(t + h);
            on_grid = false;
            end_cut = false;
        }
        self.add_step_parametric_work(t, h);
        self.time = if on_grid { nominal } else { t + h };
        self.x.copy_from_slice(&self.sc.x1);
        self.step += 1;
        // A step cut short by an event, a clock tick or the advance end leaves the rest of its
        // grid interval to the next step.
        if on_grid || self.time >= nominal - snap {
            self.grid_steps += 1;
        }
        self.settle().map_err(|f| self.fail(f))?;
        self.observe(h).map_err(|f| self.fail(f))?;
        Ok(end_cut)
    }

    /// Adds the parametric work since the last call, from the elastic elements in the current
    /// evaluation.
    fn add_parametric_work(&mut self) {
        let net = &self.model.network;
        let samples = &mut self.sc.elastic;
        samples.clear();
        samples.extend(net.elastic_samples(&self.ws.values));
        let state = &mut self.ws.net.state;
        state.parametric_work += net.parametric_work(&state.elastic, samples);
        std::mem::swap(&mut state.elastic, samples);
    }

    /// Adds the parametric work of the step from `t` over `h` that ends at `sc.x1`, evaluated,
    /// and takes what friction and stops stored in the step out of the dissipated energy.
    fn add_step_parametric_work(&mut self, t: f64, h: f64) {
        let model = self.model.clone();
        let net = &model.network;
        let mut end = std::mem::take(&mut self.sc.elastic);
        end.clear();
        end.extend(net.elastic_samples(&self.ws.values));
        let start = &self.ws.net.state.elastic;
        let changed = start
            .iter()
            .zip(&end)
            .any(|(a, b)| a.parameters != b.parameters);
        let work = if changed && model.settings.method == Method::Rk4 {
            let Scratch {
                x0,
                k1,
                x1,
                tmp,
                f1,
                ..
            } = &mut self.sc;
            model.derivatives(&self.ws.values, x1, f1);
            // Cubic Hermite interpolation preserves fourth-order accuracy of the work.
            (0..x0.len()).for_each(|i| tmp[i] = 0.5 * (x0[i] + x1[i]) + h / 8. * (k1[i] - f1[i]));
            let mid_state = std::mem::take(tmp);
            self.evaluate_state(t + 0.5 * h, &mid_state);
            self.sc.tmp = mid_state;
            let mid = net.elastic_samples(&self.ws.values).collect::<Vec<_>>();
            self.evaluate_at(t + h);
            // The end's faults were taken when the step was tried.
            self.ws.fault = None;
            net.parametric_work_fourth_order(&self.ws.net.state.elastic, &mid, &end)
        } else {
            net.parametric_work(start, &end)
        };
        let dissipated = model.network_base() + net.dissipated_state;
        self.sc.x1[dissipated] -= net.stored_by_dissipators(&self.ws.net.state.elastic, &end);
        let state = &mut self.ws.net.state;
        state.parametric_work += work;
        self.sc.elastic = std::mem::replace(&mut state.elastic, end);
    }

    /// Integrates from the step start over `h` into `sc.x1`, projects, evaluates there and
    /// rejects non-finite values.
    fn trial(&mut self, h: f64) -> Result<(), Failure> {
        let model = self.model.clone();
        let t = self.time;
        integrate(&model, &mut self.ws, &mut self.sc, t, h)?;
        model.check_evaluation_fault(&mut self.ws)?;
        self.check_states()?;
        let has_bounds = self.sc.bounds.len() > 2 * model.states.len()
            || model
                .states
                .iter()
                .any(|s| s.min_slot.is_some() || s.max_slot.is_some());
        if has_bounds {
            // Only the projected state is accepted, but the bounds must be read at its
            // candidate time, before projection.
            self.evaluate_at(t + h);
            model.capture_bounds(&self.ws.values, &mut self.sc.bounds);
            let bad_bounds = model
                .states
                .iter()
                .enumerate()
                .filter(|(i, s)| {
                    s.min_slot.is_some() && !self.sc.bounds[2 * i].is_finite()
                        || s.max_slot.is_some() && !self.sc.bounds[2 * i + 1].is_finite()
                })
                .map(|(i, _)| model.state_name(i))
                .collect::<Vec<_>>();
            if !bad_bounds.is_empty()
                || self.sc.bounds[2 * model.states.len()..]
                    .iter()
                    .any(|v| !v.is_finite())
            {
                model.check_evaluation_fault(&mut self.ws)?;
                return Err(Failure {
                    reason: "non-finite projection bound".to_string(),
                    variables: bad_bounds,
                });
            }
            // Unprojected values may be outside the domain of a signal. The final evaluation
            // checks their validity again after projection.
            self.ws.fault = None;
        }
        model.project(&self.sc.bounds, &self.ws.net, &mut self.sc.x1);
        self.evaluate_at(t + h);
        model.check_finite(&mut self.ws, &self.sc.x1)
    }

    fn evaluate_at(&mut self, t: f64) {
        let x1 = std::mem::take(&mut self.sc.x1);
        self.evaluate_state(t, &x1);
        self.sc.x1 = x1;
    }

    fn evaluate_state(&mut self, t: f64, x: &[f64]) {
        self.model.evaluate_guards(&mut self.ws, t, x);
    }

    fn check_states(&self) -> Result<(), Failure> {
        let variables = self
            .sc
            .x1
            .iter()
            .enumerate()
            .filter(|(_, x)| !x.is_finite())
            .map(|(i, _)| self.model.state_name(i))
            .collect::<Vec<_>>();
        if variables.is_empty() {
            Ok(())
        } else {
            Err(Failure {
                reason: "non-finite value".to_string(),
                variables,
            })
        }
    }

    /// Fires timed events, queued actions and clock ticks due at the current time, then settles
    /// guard events.
    fn fire_due(&mut self) -> Result<(), Failure> {
        let model = self.model.clone();
        let snap = model.snap();
        let t = self.time;
        let timed_due = model
            .timed
            .get(self.timed_next)
            .is_some_and(|e| e.time <= t + snap);
        let pending_due = self.pending.first().is_some_and(|p| p.time <= t + snap);
        let tick_due = model
            .clocks
            .iter()
            .zip(&self.ws.ticks)
            .any(|(c, &k)| c.tick_time(k) <= t + snap);
        if !timed_due && !pending_due && !tick_due {
            return Ok(());
        }
        let mut items = Vec::new();
        while let Some(e) = model.timed.get(self.timed_next)
            && e.time <= t + snap
        {
            items.push((ActionSource::Timed(self.timed_next), None));
            self.timed_next += 1;
        }
        while let Some(p) = self.pending.first()
            && p.time <= t + snap
        {
            let p = self.pending.remove(0);
            items.push((p.source, Some(p.action)));
        }
        if !items.is_empty() {
            self.fire_actions(&items)?;
            self.refresh();
            model.check_finite(&mut self.ws, &self.x)?;
            if self.status != Status::Running {
                return self.observe(0.);
            }
        }
        if tick_due {
            let mut due = std::mem::take(&mut self.sc.due);
            due.clear();
            due.extend(
                model
                    .clocks
                    .iter()
                    .zip(&self.ws.ticks)
                    .map(|(c, &k)| c.tick_time(k) <= t + snap),
            );
            let result = self.tick(&due);
            self.sc.due = due;
            result?;
            self.refresh();
        }
        self.settle()?;
        if matches!(self.status, Status::Stopped { .. }) {
            self.observe(0.)?;
        }
        Ok(())
    }

    /// Runs the updates of the due clocks: all read the values at this time, then all are written.
    fn tick(&mut self, due: &[bool]) -> Result<(), Failure> {
        let model = self.model.clone();
        let Workspace {
            values: v, ticks, ..
        } = &mut self.ws;
        let mut cx = model.context(ticks);
        let staged = &mut self.sc.staged;
        staged.clear();
        for clock in model
            .clocks
            .iter()
            .zip(due)
            .filter(|(_, d)| **d)
            .map(|(c, _)| c)
        {
            clock.program.run(v, &mut cx);
            staged.extend(
                clock
                    .discrete
                    .iter()
                    .map(|&d| v[model.discrete[d].update_slot as usize]),
            );
            staged.extend(
                clock
                    .delays
                    .iter()
                    .map(|&d| v[model.delays[d].input_slot as usize]),
            );
        }
        if let Some(fault) = cx.fault {
            return Err(model.evaluation_failure(fault));
        }
        if staged.iter().any(|v| !v.is_finite()) {
            let variables = model
                .clocks
                .iter()
                .zip(due)
                .filter(|(_, d)| **d)
                .flat_map(|(clock, _)| {
                    clock
                        .discrete
                        .iter()
                        .map(|&d| model.discrete[d].var)
                        .chain(clock.delays.iter().map(|&d| model.delays[d].var))
                })
                .zip(staged.iter())
                .filter(|(_, v)| !v.is_finite())
                .map(|(var, _)| model.names.vars[var].id.clone())
                .collect();
            return Err(Failure {
                reason: "non-finite clock update".to_string(),
                variables,
            });
        }
        let mut next = staged.iter();
        for clock in model
            .clocks
            .iter()
            .zip(due)
            .filter(|(_, d)| **d)
            .map(|(c, _)| c)
        {
            for &d in &clock.discrete {
                if let Some(&value) = next.next() {
                    v[model.discrete[d].var] = value;
                }
            }
            for &d in &clock.delays {
                let Some(&input) = next.next() else {
                    continue;
                };
                let delay = &model.delays[d];
                v[delay.var] = if delay.samples == 0 {
                    input
                } else {
                    let slot = delay.offset + self.delay_heads[d];
                    let out = self.delay_buffer[slot];
                    self.delay_buffer[slot] = input;
                    self.delay_heads[d] = (self.delay_heads[d] + 1) % delay.samples;
                    out
                };
            }
        }
        ticks
            .iter_mut()
            .zip(due)
            .filter(|(_, d)| **d)
            .for_each(|(t, _)| *t += 1);
        Ok(())
    }

    /// Fires guard events at the current time until none fires, up to the iteration limit.
    fn settle(&mut self) -> Result<(), Failure> {
        let model = self.model.clone();
        let mut repeated = Vec::new();
        for iteration in 0..=model.settings.max_event_iterations {
            model.check_finite(&mut self.ws, &self.x)?;
            let v = &self.ws.values;
            for (e, arm) in model.events.iter().zip(&mut self.arms) {
                e.rearm(arm, v[e.guard_slot as usize]);
            }
            let any = model
                .events
                .iter()
                .zip(&self.arms)
                .any(|(e, &arm)| e.fires(arm, v[e.guard_slot as usize]));
            if !any {
                return Ok(());
            }
            let fired = model
                .event_order
                .iter()
                .copied()
                .filter(|&i| {
                    model.events[i].fires(self.arms[i], v[model.events[i].guard_slot as usize])
                })
                .collect::<Vec<_>>();
            if fired.is_empty() {
                return Ok(());
            }
            fired
                .iter()
                .for_each(|&i| model.events[i].fired(&mut self.arms[i]));
            let items = fired
                .iter()
                .map(|&i| (ActionSource::Event(i), None))
                .collect::<Vec<_>>();
            self.fire_actions(&items)?;
            self.refresh();
            if self.status != Status::Running {
                return Ok(());
            }
            if iteration > 0 {
                repeated.extend(fired);
            }
        }
        Err(Failure {
            reason: format!(
                "events kept firing at the same time after {} iterations",
                model.settings.max_event_iterations
            ),
            variables: model
                .event_order
                .iter()
                .filter(|i| repeated.contains(i))
                .map(|&i| model.events[i].id.clone())
                .collect(),
        })
    }

    /// Evaluates the values and delays of every listed action, then applies them in order.
    /// Invalid expressions or delays reject the entire action batch.
    fn fire_actions(&mut self, items: &[(ActionSource, Option<usize>)]) -> Result<(), Failure> {
        let model = self.model.clone();
        let t = self.time;
        let set_of = |source: ActionSource| -> (&ActionSet, &str) {
            match source {
                ActionSource::Event(i) => (&model.events[i].actions, &model.events[i].id),
                ActionSource::Timed(i) => (&model.timed[i].actions, &model.timed[i].id),
            }
        };
        let mut cx = model.context(&self.ws.ticks);
        let slot_value = |kind: &ActionKind, v: &[f64]| match kind {
            ActionKind::SetDiscrete { slot, .. } | ActionKind::SetInput { slot, .. } => {
                v[*slot as usize]
            }
            _ => 0.,
        };
        let planned = items
            .iter()
            .flat_map(|&(source, only)| {
                let (set, _) = set_of(source);
                (0..set.actions.len())
                    .filter(move |a| only.is_none_or(|o| o == *a))
                    .map(move |a| (source, a, only.is_some()))
            })
            .map(|(source, a, from_queue)| {
                let action = &set_of(source).0.actions[a];
                let v = &mut self.ws.values;
                let after = action.after.filter(|_| !from_queue).map(|slot| {
                    action.after_program.run(v, &mut cx);
                    v[slot as usize]
                });
                let value = if after.is_some() {
                    0.
                } else {
                    action.value_program.run(v, &mut cx);
                    slot_value(&action.kind, v)
                };
                (source, a, from_queue, after, value)
            })
            .collect::<Vec<_>>();
        if let Some(fault) = cx.fault {
            return Err(model.evaluation_failure(fault));
        }
        let bad_delays = planned
            .iter()
            .filter(|p| p.3.is_some_and(|after| !(after >= 0. && after.is_finite())))
            .map(|&(source, a, ..)| format!("{}.actions[{a}].after", set_of(source).1))
            .collect::<Vec<_>>();
        if !bad_delays.is_empty() {
            return Err(Failure {
                reason: "an action's delay is negative or not finite".to_string(),
                variables: bad_delays,
            });
        }
        let bad_values = planned
            .iter()
            .filter(|p| !p.4.is_finite())
            .map(|&(source, a, ..)| format!("{}.actions[{a}].value", set_of(source).1))
            .collect::<Vec<_>>();
        if !bad_values.is_empty() {
            return Err(Failure {
                reason: "non-finite action value".to_string(),
                variables: bad_values,
            });
        }
        let mut records: Vec<EventRecord> = Vec::new();
        for (source, a, from_queue, after, value) in planned {
            let (set, event_id) = set_of(source);
            let action = &set.actions[a];
            let (id, scheduled_by) = match from_queue {
                true => (action.delayed_id(event_id), Some(event_id)),
                false => (event_id.to_string(), None),
            };
            let continues = matches!(
                records.last(),
                Some(r) if r.id == id && r.scheduled_by.as_deref() == scheduled_by
            );
            if !continues {
                records.push(EventRecord {
                    time: t,
                    id,
                    scheduled_by: scheduled_by.map(str::to_string),
                    actions: Vec::new(),
                });
            }
            let last = records.len() - 1;
            let record = &mut records[last];
            if let Some(after) = after {
                let pending = Pending {
                    time: t + after,
                    seq: self.pending_seq,
                    source,
                    action: a,
                };
                self.pending_seq += 1;
                let at = self
                    .pending
                    .partition_point(|p| (p.time, p.seq) <= (pending.time, pending.seq));
                self.pending.insert(at, pending);
                let mut queued = describe_action(&model, &action.kind, None);
                queued.queued_for = Some(t + after);
                queued.queued_as = Some(action.delayed_id(event_id));
                record.actions.push(queued);
                continue;
            }
            let v = &mut self.ws.values;
            let mut value = value;
            match &action.kind {
                ActionKind::SetMode { mode, value } => {
                    v[model.modes[*mode]] = if *value { 1. } else { 0. }
                }
                ActionKind::SetDiscrete { discrete, .. } => {
                    v[model.discrete[*discrete].var] = value
                }
                ActionKind::SetInput { input, .. } => v[model.inputs[*input]] = value,
                ActionKind::Lock { lock, enabled } => {
                    let base = model.network_base();
                    let lost = model.network.set_lock(
                        *lock,
                        *enabled,
                        &self.ws.values,
                        &mut self.ws.net,
                        &mut self.x[base..],
                    );
                    self.ws.net.state.event_dissipation += lost;
                    value = lost;
                }
                ActionKind::Log(_) => {}
                ActionKind::Stop(message) => {
                    self.status = Status::Stopped {
                        time: t,
                        message: message.clone(),
                    };
                }
            }
            record
                .actions
                .push(describe_action(&model, &action.kind, Some(value)));
        }
        self.events.extend(records);
        Ok(())
    }

    /// Samples monitors and the recording. A zero-length sample adds no elapsed time, and
    /// replaces the full-rate sample if its time is already recorded.
    fn observe(&mut self, h: f64) -> Result<(), Failure> {
        let model = self.model.clone();
        let t = self.time;
        model.check_finite(&mut self.ws, &self.x)?;
        let mut cx = model.context(&self.ws.ticks);
        model.monitor_program.run(&mut self.ws.values, &mut cx);
        if let Some(fault) = cx.fault {
            self.ws.fault.get_or_insert(fault);
        }
        model.check_evaluation_fault(&mut self.ws)?;
        let v = &self.ws.values;
        let invalid = model
            .monitors
            .iter()
            .filter(|m| {
                !v[m.value_slot as usize].is_finite()
                    || m.when_slot.is_some_and(|s| !v[s as usize].is_finite())
            })
            .map(|m| m.id.clone())
            .collect::<Vec<_>>();
        if !invalid.is_empty() {
            return Err(Failure {
                reason: "non-finite monitor value".to_string(),
                variables: invalid,
            });
        }
        for (state, info) in self.monitors.iter_mut().zip(&model.monitors) {
            let when = info.when_slot.is_none_or(|s| v[s as usize] != 0.);
            state.sample(info, t, h, v[info.value_slot as usize], when);
        }
        let generated = v[model.network.generated_power_slot as usize];
        if generated > 0. && h > 0. {
            self.diagnostics.dissipator_generated_steps += 1;
            self.diagnostics.dissipator_generated += generated * h;
        }
        if let Some(record) = &model.record {
            if !record.vars.is_empty() {
                let index = ((t + model.snap()) / record.interval).floor() as u64;
                // Steps an event shortens round to the nearest step of the grid.
                let step = ((t - index as f64 * record.interval) / model.settings.timestep)
                    .round()
                    .max(0.) as u64;
                for (series, &var) in self.series.iter_mut().zip(&record.vars) {
                    series.sample(index, step, model.names.vars[var].unit.from_si(v[var]));
                }
            }
            if record.full_rate_at(t, model.snap()) {
                let replace = self.full_rate_times.last() == Some(&t);
                if !replace {
                    self.full_rate_times.push(t);
                }
                for (series, &var) in self.full_rate.iter_mut().zip(&record.full_rate) {
                    let value = model.names.vars[var].unit.from_si(v[var]);
                    if replace && let Some(last) = series.values.last_mut() {
                        *last = value;
                    } else {
                        series.values.push(value);
                    }
                }
            }
        }
        Ok(())
    }

    fn complete(&self) -> bool {
        !self.interrupted && !matches!(self.status, Status::Failed { .. })
    }

    /// Each monitor's result since time 0, in the spec's order.
    pub fn monitors(&self) -> Vec<MonitorResult> {
        let complete = self.complete();
        self.monitors
            .iter()
            .zip(&self.model.monitors)
            .map(|(state, info)| state.result(info, complete))
            .collect()
    }

    /// The series, full-rate samples and events recorded since time 0.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] when the parameter digest cannot be computed.
    pub fn recording(&self) -> Result<Recording> {
        Ok(Recording {
            interval: self
                .model
                .record
                .as_ref()
                .map_or(self.model.settings.timestep, |r| r.interval),
            timestep: self.model.settings.timestep,
            end_time: self.time,
            series: self.series.clone(),
            full_rate_times: self.full_rate_times.clone(),
            full_rate_windows: self
                .model
                .record
                .as_ref()
                .map(|r| r.windows.clone())
                .unwrap_or_default(),
            full_rate: self.full_rate.clone(),
            events: self.events.clone(),
            complete: self.complete(),
            digests: crate::Digests {
                model: self.model.digests.model.clone(),
                parameters: self.parameter_digest()?,
            },
        })
    }

    /// The run's recording file: the model's [`Metadata`](crate::Metadata), the recording, the
    /// monitors and the energy, with the parts, bodies and views of `spec`.
    ///
    /// The file is [`RECORDING_FILE_VERSION`] when [`ExportSpec::compact`] is set,
    /// [`RECORDING_FILE_PLAIN_VERSION`] otherwise.
    ///
    /// # Errors
    ///
    /// - [`Error::Export`] when `spec` does not fit the recording; the [`ExportError`] says how.
    /// - [`Error::Json`] when the parameter digest cannot be computed.
    ///
    /// [`ExportError`]: crate::ExportError
    pub fn export(&self, spec: ExportSpec) -> Result<SystemRecordingFile> {
        let mut recording = self.recording()?;
        let monitors = self.monitors();
        let spec = spec.checked(&recording, &monitors)?;
        if let Some(digits) = spec.precision {
            // Times closer than the snap are one time to the run, so its decimal places suffice.
            let time_decimals = (-self.model.snap().log10()).ceil() as i32;
            recording.round(digits, time_decimals);
        }
        Ok(SystemRecordingFile {
            format: RECORDING_FILE_FORMAT.to_string(),
            version: if spec.compact {
                RECORDING_FILE_VERSION
            } else {
                RECORDING_FILE_PLAIN_VERSION
            },
            metadata: self.model.metadata().clone(),
            recording,
            monitors,
            energy: Some(self.energy()),
            parts: spec.parts,
            bodies: spec.bodies,
            views: spec.views,
        })
    }

    /// The BLAKE3 digest, in hex, of the run's current parameter values, made as
    /// [`Digests::parameters`](crate::Digests::parameters) is.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] when the values cannot be written in canonical JSON.
    pub fn parameter_digest(&self) -> Result<String> {
        parameter_digest(
            self.model
                .spec
                .parameters
                .iter()
                .zip(&self.parameters)
                .map(|(p, &v)| (p.id.as_str(), v)),
        )
    }

    /// The energy balance of the physical network at the run's current time.
    pub fn energy(&self) -> Energy {
        let model = &self.model;
        let net = &model.network;
        let stored = net.stored(&self.ws.values);
        let state = |i: usize| self.x[model.network_base() + i];
        let external_work = state(net.external_work_state);
        let dissipated = state(net.dissipated_state);
        let now = net.elastic_samples(&self.ws.values).collect::<Vec<_>>();
        let parametric_work = self.ws.net.state.parametric_work
            + net.parametric_work(&self.ws.net.state.elastic, &now);
        let event_dissipation = self.ws.net.state.event_dissipation;
        let change = stored.total() - self.stored0.total();
        Energy {
            time: self.time,
            kinetic: stored.kinetic,
            spring: stored.spring,
            capacitor: stored.capacitor,
            hydraulic: stored.hydraulic,
            inductor: stored.inductor,
            friction: stored.friction,
            heat: stored.heat - self.stored0.heat,
            stored: stored.total() - self.stored0.heat,
            external_work,
            dissipated,
            event_dissipation,
            parametric_work,
            residual: change - (external_work - dissipated - event_dissipation) - parametric_work,
            unaccounted: model.unaccounted.clone(),
        }
    }

    /// The run's state at its current time. [`restore`](Self::restore) on a run of the same
    /// model continues from it with the same results, bit for bit.
    ///
    /// # Errors
    ///
    /// [`Error::Json`] when the parameter digest cannot be computed.
    pub fn checkpoint(&self) -> Result<Checkpoint> {
        let model = &self.model;
        Ok(Checkpoint {
            schema: CHECKPOINT_SCHEMA,
            model_digest: model.digests.model.clone(),
            parameter_digest: self.parameter_digest()?,
            time: self.time,
            step: self.step,
            parameters: self.parameters.clone(),
            inputs: self.values_of(&model.inputs),
            grid_steps: self.grid_steps,
            x: self.x.clone(),
            discrete: model
                .discrete
                .iter()
                .map(|d| self.ws.values[d.var])
                .collect(),
            delays: model.delays.iter().map(|d| self.ws.values[d.var]).collect(),
            delay_buffer: self.delay_buffer.clone(),
            delay_heads: self.delay_heads.clone(),
            modes: model
                .modes
                .iter()
                .map(|&m| self.ws.values[m] != 0.)
                .collect(),
            ticks: self.ws.ticks.clone(),
            timed_next: self.timed_next,
            pending: self.pending.clone(),
            pending_seq: self.pending_seq,
            arms: self.arms.clone(),
            network: self.ws.net.state.clone(),
            monitors: self.monitors.clone(),
            series: self.series.clone(),
            full_rate_times: self.full_rate_times.clone(),
            full_rate: self.full_rate.clone(),
            events: self.events.clone(),
            interrupted: self.interrupted,
            initial_point: self.initial_point.clone(),
            stored0: self.stored0,
            status: self.status.clone(),
            diagnostics: self.diagnostics.clone(),
        })
    }

    /// Restores the state, recording, monitors and event log from `cp`.
    ///
    /// # Errors
    ///
    /// - [`Error::Checkpoint`] when `cp` has another [`schema`](Checkpoint::schema), another
    ///   model's digest, a parameter digest that is not that of its parameter values, lengths
    ///   that do not fit the model, or an inconsistent history.
    /// - [`Error::Json`] when its parameter values cannot be written in canonical JSON.
    ///
    /// The run is unchanged on an error.
    pub fn restore(&mut self, cp: &Checkpoint) -> Result<()> {
        let model = self.model.clone();
        let mismatch = |what: CheckpointMismatch, expected: String, found: String| {
            Err(Error::Checkpoint {
                what,
                expected,
                found,
            })
        };
        if cp.schema != CHECKPOINT_SCHEMA {
            return mismatch(
                CheckpointMismatch::Schema,
                CHECKPOINT_SCHEMA.to_string(),
                cp.schema.to_string(),
            );
        }
        if cp.model_digest != model.digests.model {
            return mismatch(
                CheckpointMismatch::ModelDigest,
                model.digests.model.clone(),
                cp.model_digest.clone(),
            );
        }
        let shapes = [
            (cp.parameters.len(), model.parameters.len()),
            (cp.inputs.len(), model.inputs.len()),
            (cp.x.len(), model.states.len()),
            (cp.discrete.len(), model.discrete.len()),
            (cp.delays.len(), model.delays.len()),
            (cp.delay_buffer.len(), model.delay_buffer_len),
            (cp.delay_heads.len(), model.delays.len()),
            (cp.modes.len(), model.modes.len()),
            (cp.ticks.len(), model.clocks.len()),
            (cp.arms.len(), model.events.len()),
            (cp.monitors.len(), model.monitors.len()),
            (
                cp.series.len(),
                model.record.as_ref().map_or(0, |r| r.vars.len()),
            ),
            (
                cp.full_rate.len(),
                model.record.as_ref().map_or(0, |r| r.full_rate.len()),
            ),
            (cp.network.locks.len(), model.network.locks.len()),
            (cp.network.offsets.len(), model.network.nodes.len()),
            (cp.network.elastic.len(), model.network.elastic.len()),
        ];
        if let Some((found, expected)) = shapes.iter().find(|(f, e)| f != e) {
            return mismatch(
                CheckpointMismatch::Length,
                expected.to_string(),
                found.to_string(),
            );
        }
        let digest = parameter_digest(
            model
                .spec
                .parameters
                .iter()
                .zip(&cp.parameters)
                .map(|(p, &v)| (p.id.as_str(), v)),
        )?;
        if cp.parameter_digest != digest {
            return mismatch(
                CheckpointMismatch::ParameterDigest,
                digest,
                cp.parameter_digest.clone(),
            );
        }
        if !cp.valid_history(&model) {
            return mismatch(
                CheckpointMismatch::History,
                "ordered samples and matching recorded variables".into(),
                "inconsistent history".into(),
            );
        }
        if cp.initial_point.as_ref().is_some_and(|values| {
            values
                .iter()
                .any(|&(var, value)| var >= model.names.len() || !value.is_finite())
        }) {
            return mismatch(
                CheckpointMismatch::InitialPoint,
                "valid variable indices and finite values".into(),
                "invalid operating point".into(),
            );
        }
        self.parameters = cp.parameters.clone();
        let v = &mut self.ws.values;
        v.iter_mut().for_each(|x| *x = 0.);
        model
            .constants
            .iter()
            .for_each(|&(slot, c)| v[slot as usize] = c);
        model
            .parameters
            .iter()
            .zip(&cp.parameters)
            .for_each(|(&var, &p)| v[var] = model.names.vars[var].unit.to_si(p));
        model
            .inputs
            .iter()
            .zip(&cp.inputs)
            .for_each(|(&var, &x)| v[var] = x);
        model
            .discrete
            .iter()
            .zip(&cp.discrete)
            .for_each(|(d, &x)| v[d.var] = x);
        model
            .delays
            .iter()
            .zip(&cp.delays)
            .for_each(|(d, &x)| v[d.var] = x);
        model
            .modes
            .iter()
            .zip(&cp.modes)
            .for_each(|(&m, &on)| v[m] = if on { 1. } else { 0. });
        self.ws.ticks.clone_from(&cp.ticks);
        self.ws.fault = None;
        self.time = cp.time;
        self.step = cp.step;
        self.grid_steps = cp.grid_steps;
        self.x.clone_from(&cp.x);
        self.delay_buffer.clone_from(&cp.delay_buffer);
        self.delay_heads.clone_from(&cp.delay_heads);
        self.timed_next = cp.timed_next;
        self.pending.clone_from(&cp.pending);
        self.pending_seq = cp.pending_seq;
        self.arms.clone_from(&cp.arms);
        self.ws.net = model.network.new_solve();
        self.ws.net.state = cp.network.clone();
        self.monitors.clone_from(&cp.monitors);
        self.series.clone_from(&cp.series);
        self.full_rate_times.clone_from(&cp.full_rate_times);
        self.full_rate.clone_from(&cp.full_rate);
        self.events.clone_from(&cp.events);
        self.stored0 = cp.stored0;
        self.status = cp.status.clone();
        self.diagnostics = cp.diagnostics.clone();
        self.interrupted = cp.interrupted;
        self.initial_point.clone_from(&cp.initial_point);
        self.refresh();
        Ok(())
    }

    /// Continuous state values in SI, in the model's state order.
    pub(crate) fn state_vector(&self) -> &[f64] {
        &self.x
    }

    pub(crate) fn workspace(&self) -> &Workspace {
        &self.ws
    }

    /// Sets continuous states and held values, given by variable in SI, then re-evaluates;
    /// before the first step, the result is the run's start.
    pub(crate) fn set_values(&mut self, values: &[(usize, f64)]) {
        let model = self.model.clone();
        for &(var, value) in values {
            match model.states.iter().position(|s| s.name == Some(var)) {
                Some(state) => self.x[state] = value,
                None => self.ws.values[var] = value,
            }
        }
        self.refresh();
        self.restart_before_first_step();
    }

    /// Makes [`Run::reset`] set these values, as [`Run::set_values`] takes them, after returning
    /// to time 0.
    pub(crate) fn set_initial_point(&mut self, values: Vec<(usize, f64)>) {
        self.initial_point = Some(values);
    }

    fn restart_before_first_step(&mut self) {
        if self.step == 0 && self.status == Status::Running {
            self.restart_observation();
        }
    }
}

fn describe_action(model: &Model, kind: &ActionKind, value: Option<f64>) -> ActionRecord {
    let names = &model.names;
    let declared = |var: usize, v: Option<f64>| v.map(|v| names.vars[var].unit.from_si(v));
    let (action, target, value, message) = match kind {
        ActionKind::SetMode { mode, value: on } => (
            "set_mode",
            Some(names.vars[model.modes[*mode]].id.clone()),
            Some(if *on { 1. } else { 0. }),
            None,
        ),
        ActionKind::SetDiscrete { discrete, .. } => {
            let var = model.discrete[*discrete].var;
            (
                "set_discrete",
                Some(names.vars[var].id.clone()),
                declared(var, value),
                None,
            )
        }
        ActionKind::SetInput { input, .. } => {
            let var = model.inputs[*input];
            (
                "set_input",
                Some(names.vars[var].id.clone()),
                declared(var, value),
                None,
            )
        }
        ActionKind::Lock { lock, enabled } => {
            let element = &model.network.elements[model.network.locks[*lock]].id;
            (
                if *enabled { "enable" } else { "disable" },
                Some(element.clone()),
                value,
                None,
            )
        }
        ActionKind::Log(message) => ("log", None, None, Some(message.clone())),
        ActionKind::Stop(message) => ("stop", None, None, Some(message.clone())),
    };
    ActionRecord {
        action: action.to_string(),
        target,
        value,
        message,
        queued_for: None,
        queued_as: None,
    }
}
