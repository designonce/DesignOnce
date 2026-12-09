/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use crate::Error;
use crate::Result;
use crate::compile::Model;
use crate::compile::VarKind;
use crate::linalg;
use crate::run::Run;
use crate::spec::OperatingPointSpec;

/// Halvings of the Newton step before the solve gives up on reducing the residual.
const MAX_HALVINGS: u32 = 30;

/// The time derivative of one balance state, in its declared unit per second.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Residual {
    /// The balance state's id.
    pub id: String,
    /// The derivative, in [`unit`](Self::unit).
    pub value: f64,
    /// The state's declared unit per second, such as `m/s`.
    pub unit: String,
    /// The size of the terms in the derivative, in the same unit; 0 for a state outside the
    /// network. The balance holds when |value| ≤ tolerance · max(1, scale).
    pub scale: f64,
}

/// One variable's value at an [`OperatingPoint`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolvedValue {
    /// The variable's id.
    pub id: String,
    /// The value, in [`unit`](Self::unit).
    pub value: f64,
    /// The variable's declared unit.
    pub unit: String,
}

fn format_residuals(residuals: &[Residual]) -> String {
    residuals
        .iter()
        .map(|r| format!("{} = {} {} (scale {})", r.id, r.value, r.unit, r.scale))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Why [`Run::operating_point`] cannot solve an [`OperatingPointSpec`].
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum OperatingPointError {
    /// The spec has a different number of free and balance states.
    #[error("{free} free variables but {balance} balance variables")]
    Shape {
        /// The number of free states.
        free: usize,
        /// The number of balance states.
        balance: usize,
    },
    /// A free or balance id names a variable that is not a continuous state.
    #[error("{0} is not a continuous state")]
    NotAState(String),
    /// A held id names a variable that is not a state, input, discrete variable, delay or mode.
    #[error("{0} cannot be held: it is not a state, input, discrete variable, delay or mode")]
    NotHoldable(String),
    /// An id is both free and held.
    #[error("{0} is both free and held")]
    FreeAndHeld(String),
    /// The balance derivatives do not depend on the free states independently. Holds the free
    /// states that have no effect, or else the one where the solve found the dependence.
    #[error("the Jacobian is singular; free variables with no effect: {}", .0.join(", "))]
    Singular(Vec<String>),
    /// The residuals were still above the tolerance after
    /// [`max_iterations`](OperatingPointSpec::max_iterations) Newton steps.
    #[error("no convergence after {iterations} iterations; residuals: {}", format_residuals(.residuals))]
    NotConverged {
        /// The Newton steps taken.
        iterations: u32,
        /// The balance derivatives at the last point.
        residuals: Vec<Residual>,
    },
    /// No Newton step, even halved 30 times, made the residuals smaller.
    #[error(
        "stagnated after {iterations} iterations: no Newton step reduces the residuals {}",
        format_residuals(.residuals)
    )]
    Stagnated {
        /// The Newton steps taken.
        iterations: u32,
        /// The balance derivatives at the last point.
        residuals: Vec<Residual>,
    },
    /// The derivatives of these balance states are not finite at the starting point.
    #[error("non-finite derivative of {}", .0.join(", "))]
    NonFinite(Vec<String>),
}

/// A solved operating point; [`Run::apply_operating_point`] puts it into a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperatingPoint {
    /// The [`Digests::model`](crate::Digests::model) of the model it was solved for.
    pub model_digest: String,
    /// The run's time when it was solved, in seconds.
    pub time: f64,
    /// The solved values of the free states.
    pub free: Vec<SolvedValue>,
    /// The held values, as the spec gave them.
    pub held: Vec<SolvedValue>,
    /// The balance derivatives at the solution.
    pub residuals: Vec<Residual>,
    /// The Newton steps taken.
    pub iterations: u32,
    /// Warnings about the result, such as friction states whose value depends on the loading
    /// history.
    pub notes: Vec<String>,
}

struct Problem<'a> {
    model: &'a Model,
    free: Vec<usize>,
    balance: Vec<usize>,
    /// By balance, the network node whose across value it is.
    balance_node: Vec<Option<usize>>,
    time: f64,
}

/// The balance derivatives at one point, and the size of their terms.
struct Point {
    r: Vec<f64>,
    scale: Vec<f64>,
}

impl Point {
    fn new(n: usize) -> Point {
        Point {
            r: vec![0.; n],
            scale: vec![0.; n],
        }
    }
}

impl Problem<'_> {
    /// Fills `p` with the balance derivatives at `x` and their scales; `false` when a derivative
    /// is not finite.
    fn residual(
        &self,
        ws: &mut crate::run::Workspace,
        x: &[f64],
        dx: &mut [f64],
        p: &mut Point,
    ) -> bool {
        self.model.evaluate(ws, self.time, x);
        self.model.derivatives(&ws.values, x, dx);
        self.balance
            .iter()
            .zip(p.r.iter_mut())
            .for_each(|(&b, r)| *r = dx[b]);
        if self.balance_node.iter().any(Option::is_some) {
            let scales = self.model.network.rate_scales(&ws.values, &ws.net);
            self.balance_node
                .iter()
                .zip(p.scale.iter_mut())
                .for_each(|(node, s)| *s = node.map_or(0., |n| scales[n]));
        }
        p.r.iter().all(|v| v.is_finite())
    }

    /// The largest balance derivative as a fraction of max(1 declared unit/s, its scale).
    fn size(&self, p: &Point) -> f64 {
        self.balance
            .iter()
            .zip(p.r.iter().zip(&p.scale))
            .map(|(&b, (r, scale))| {
                let unit = self.model.states[b]
                    .name
                    .map_or(1., |v| self.model.names.vars[v].unit.to_si(1.));
                r.abs() / unit.max(*scale)
            })
            .fold(0., f64::max)
    }

    fn state_id(&self, state: usize) -> String {
        self.model.states[state].name.map_or_else(
            || format!("state {state}"),
            |v| self.model.names.vars[v].id.clone(),
        )
    }

    fn residuals(&self, p: &Point) -> Vec<Residual> {
        self.balance
            .iter()
            .zip(p.r.iter().zip(&p.scale))
            .map(|(&b, (&value, &scale))| {
                let var = self.model.states[b].name.map(|v| &self.model.names.vars[v]);
                let declared = |x: f64| var.map_or(x, |v| v.unit.from_si(x));
                Residual {
                    id: self.state_id(b),
                    value: declared(value),
                    scale: declared(scale),
                    unit: match var.map(|v| v.unit_text.as_str()) {
                        None | Some("") | Some("1") => "1/s".to_string(),
                        Some(text) => format!("{text}/s"),
                    },
                }
            })
            .collect()
    }
}

/// States which friction presliding states were held and which were solved: either way the result
/// depends on the loading history.
fn friction_notes(model: &Model, free: &[String]) -> Vec<String> {
    let (solved, held): (Vec<String>, Vec<String>) = model
        .network
        .friction_states()
        .map(|var| model.names.vars[var].id.clone())
        .partition(|id| free.contains(id));
    let note = |ids: &[String], how: &str| {
        (!ids.is_empty()).then(|| {
            format!(
                "friction presliding states {} {how}; the result depends on the loading history",
                ids.join(", ")
            )
        })
    };
    note(&held, "are held at their current values")
        .into_iter()
        .chain(note(&solved, "are solved as free"))
        .collect()
}

impl Run {
    /// Solves for the free states so that the balance states' derivatives vanish, with the held
    /// values set. The run is not changed.
    ///
    /// The solve uses Newton steps from the run's current state, at the run's current time. It
    /// stops when each balance derivative is within [`tolerance`](OperatingPointSpec::tolerance)
    /// of max(1 declared unit/s, its [`scale`](Residual::scale)).
    ///
    /// # Errors
    ///
    /// - [`Error::UnknownVariable`] when the spec names a variable the model does not have.
    /// - [`Error::OperatingPoint`] when the spec does not fit the model or the solve fails; the
    ///   [`OperatingPointError`] says why.
    pub fn operating_point(&self, spec: &OperatingPointSpec) -> Result<OperatingPoint> {
        let model = self.model().clone();
        let state_of = |id: &str| -> Result<usize> {
            let var = model
                .names
                .find(id)
                .ok_or_else(|| Error::UnknownVariable(id.to_string()))?;
            model
                .states
                .iter()
                .position(|s| s.name == Some(var))
                .ok_or_else(|| OperatingPointError::NotAState(id.to_string()).into())
        };
        let free = spec
            .free
            .iter()
            .map(|id| state_of(id))
            .collect::<Result<Vec<_>>>()?;
        let balance = spec
            .balance
            .iter()
            .map(|id| state_of(id))
            .collect::<Result<Vec<_>>>()?;
        if free.len() != balance.len() {
            return Err(OperatingPointError::Shape {
                free: free.len(),
                balance: balance.len(),
            }
            .into());
        }
        let mut ws = self.workspace().clone();
        let mut x = self.state_vector().to_vec();
        let mut held = Vec::new();
        for (id, &value) in &spec.hold {
            if spec.free.contains(id) {
                return Err(OperatingPointError::FreeAndHeld(id.clone()).into());
            }
            let var = model
                .names
                .find(id)
                .ok_or_else(|| Error::UnknownVariable(id.clone()))?;
            let info = &model.names.vars[var];
            let si = info.unit.to_si(value);
            match model.states.iter().position(|s| s.name == Some(var)) {
                Some(state) => x[state] = si,
                None if matches!(
                    info.kind,
                    VarKind::Input | VarKind::Discrete | VarKind::Delay | VarKind::Mode
                ) =>
                {
                    ws.values[var] = si
                }
                None => return Err(OperatingPointError::NotHoldable(id.clone()).into()),
            }
            held.push(crate::operating_point::SolvedValue {
                id: id.clone(),
                value,
                unit: info.unit_text.clone(),
            });
        }
        let balance_node = balance
            .iter()
            .map(|&b| {
                let rate = model.states[b].deriv_slot as usize;
                model.network.nodes.iter().position(|n| {
                    !n.reference && (n.position.is_some() || n.storage) && n.rate == rate
                })
            })
            .collect();
        let problem = Problem {
            model: &model,
            free,
            balance,
            balance_node,
            time: self.time(),
        };
        let n = problem.free.len();
        let mut dx = vec![0.; x.len()];
        let mut r = Point::new(n);
        let mut r_try = Point::new(n);
        let mut jac = vec![0.; n * n];
        let mut perm = vec![0; n];
        let mut step = vec![0.; n];
        let mut x_try = x.clone();
        let non_finite = |problem: &Problem, p: &Point| {
            OperatingPointError::NonFinite(
                problem
                    .balance
                    .iter()
                    .zip(&p.r)
                    .filter(|(_, v)| !v.is_finite())
                    .map(|(&b, _)| problem.state_id(b))
                    .collect(),
            )
        };
        if !problem.residual(&mut ws, &x, &mut dx, &mut r) {
            return Err(non_finite(&problem, &r).into());
        }
        let mut iterations = 0;
        while problem.size(&r) > spec.tolerance {
            if iterations == spec.max_iterations {
                return Err(OperatingPointError::NotConverged {
                    iterations,
                    residuals: problem.residuals(&r),
                }
                .into());
            }
            iterations += 1;
            for (j, &f) in problem.free.iter().enumerate() {
                let saved = x[f];
                let h = linalg::jacobian_step(saved);
                x[f] = saved + h;
                problem.residual(&mut ws, &x, &mut dx, &mut r_try);
                x[f] = saved;
                (0..n).for_each(|k| jac[k * n + j] = (r_try.r[k] - r.r[k]) / h);
            }
            let columns = jac.clone();
            if let Err(col) = linalg::factor(&mut jac, n, &mut perm) {
                let no_effect = (0..n)
                    .filter(|&j| (0..n).all(|k| columns[k * n + j] == 0.))
                    .map(|j| problem.state_id(problem.free[j]))
                    .collect::<Vec<_>>();
                let named = if no_effect.is_empty() {
                    vec![problem.state_id(problem.free[col])]
                } else {
                    no_effect
                };
                return Err(OperatingPointError::Singular(named).into());
            }
            let rhs = r.r.iter().map(|v| -v).collect::<Vec<_>>();
            linalg::solve(&jac, n, &perm, &rhs, &mut step);
            let norm = problem.size(&r);
            let mut scale = 1.;
            let accepted = (0..=MAX_HALVINGS).any(|_| {
                x_try.copy_from_slice(&x);
                problem
                    .free
                    .iter()
                    .zip(&step)
                    .for_each(|(&f, &s)| x_try[f] += scale * s);
                let finite = problem.residual(&mut ws, &x_try, &mut dx, &mut r_try);
                let better = finite && problem.size(&r_try) < norm;
                scale *= 0.5;
                better
            });
            if !accepted {
                return Err(OperatingPointError::Stagnated {
                    iterations,
                    residuals: problem.residuals(&r),
                }
                .into());
            }
            x.copy_from_slice(&x_try);
            std::mem::swap(&mut r, &mut r_try);
        }
        let free_values = problem
            .free
            .iter()
            .map(|&f| {
                let var = &model.names.vars[model.states[f].name.unwrap_or(0)];
                SolvedValue {
                    id: var.id.clone(),
                    value: var.unit.from_si(x[f]),
                    unit: var.unit_text.clone(),
                }
            })
            .collect();
        Ok(OperatingPoint {
            model_digest: model.digests.model.clone(),
            time: self.time(),
            free: free_values,
            held,
            residuals: problem.residuals(&r),
            iterations,
            notes: friction_notes(&model, &spec.free),
        })
    }

    /// Sets the solved free states and the held values, in their declared units. Before the
    /// first step this state is the run's start for monitors, the recording and the energy
    /// balance. With `initial`, [`Run::reset`] applies the point again after returning to time 0.
    ///
    /// # Errors
    ///
    /// - [`Error::OperatingPointModel`] when `op` was solved for another model.
    /// - [`Error::UnknownVariable`] when `op` names a variable the model does not have.
    /// - [`Error::NotFinite`] when a free or held value is not finite.
    ///
    /// The run is unchanged on an error.
    pub fn apply_operating_point(&mut self, op: &OperatingPoint, initial: bool) -> Result<()> {
        let model = self.model().clone();
        if op.model_digest != model.digests.model {
            return Err(Error::OperatingPointModel {
                expected: model.digests.model.clone(),
                found: op.model_digest.clone(),
            });
        }
        let values = op
            .free
            .iter()
            .chain(&op.held)
            .map(|value| {
                let var = model
                    .names
                    .find(&value.id)
                    .ok_or_else(|| Error::UnknownVariable(value.id.clone()))?;
                if !value.value.is_finite() {
                    return Err(Error::NotFinite {
                        id: value.id.clone(),
                        value: value.value,
                    });
                }
                Ok((var, model.names.vars[var].unit.to_si(value.value)))
            })
            .collect::<Result<Vec<_>>>()?;
        self.set_values(&values);
        if initial {
            self.set_initial_point(values);
        }
        Ok(())
    }
}
