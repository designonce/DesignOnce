/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::VecDeque;

use serde::Deserialize;
use serde::Serialize;

use crate::compile::MonitorInfo;
use crate::spec::Direction;
use crate::spec::MonitorKind;

/// A monitor's result over a run so far, from [`Run::monitors`](crate::Run::monitors).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorResult {
    /// The monitor's id.
    pub id: String,
    /// What the monitor measures.
    pub kind: MonitorKind,
    /// The unit of [`value`](Self::value).
    pub unit: String,
    /// In `unit`; `None` before the monitor has a value.
    pub value: Option<f64>,
    /// When the extremum or last value was taken, in s.
    pub time: Option<f64>,
    /// `crossings` only, in s.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<f64>,
    /// `false` when the run's last advance was cancelled or the run failed, so the result covers
    /// less than the requested time.
    pub complete: bool,
}

/// One step of a window: its start and end time and its value.
type WindowStep = (f64, f64, f64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum MonitorState {
    Extremum {
        value: Option<f64>,
        time: Option<f64>,
    },
    Window {
        steps: VecDeque<WindowStep>,
        sum: f64,
        elapsed: f64,
        best: Option<f64>,
        time: Option<f64>,
    },
    Integral {
        value: f64,
    },
    Mean {
        integral: f64,
        duration: f64,
    },
    FirstTrue {
        time: Option<f64>,
    },
    Last {
        value: Option<f64>,
        time: Option<f64>,
    },
    CountTrue {
        seconds: f64,
    },
    Crossings {
        times: Vec<f64>,
        previous: Option<(f64, f64)>,
    },
}

impl MonitorState {
    pub fn new(kind: MonitorKind) -> MonitorState {
        match kind {
            MonitorKind::Max | MonitorKind::Min => MonitorState::Extremum {
                value: None,
                time: None,
            },
            MonitorKind::WindowMeanMax => MonitorState::Window {
                steps: VecDeque::new(),
                sum: 0.,
                elapsed: 0.,
                best: None,
                time: None,
            },
            MonitorKind::Integral => MonitorState::Integral { value: 0. },
            MonitorKind::Mean => MonitorState::Mean {
                integral: 0.,
                duration: 0.,
            },
            MonitorKind::FirstTrueTime => MonitorState::FirstTrue { time: None },
            MonitorKind::Last => MonitorState::Last {
                value: None,
                time: None,
            },
            MonitorKind::CountTrueTime => MonitorState::CountTrue { seconds: 0. },
            MonitorKind::Crossings => MonitorState::Crossings {
                times: Vec::new(),
                previous: None,
            },
        }
    }

    /// Takes the sample at the end of an accepted step of length `h` ending at `t`; `h` is 0 for
    /// the sample at reset.
    pub fn sample(&mut self, info: &MonitorInfo, t: f64, h: f64, value: f64, when: bool) {
        match self {
            MonitorState::Extremum { value: best, time } => {
                let better = match (*best, info.kind) {
                    (None, _) => true,
                    (Some(b), MonitorKind::Max) => value > b,
                    (Some(b), _) => value < b,
                };
                if when && better {
                    *best = Some(value);
                    *time = Some(t);
                }
            }
            MonitorState::Window {
                steps,
                sum,
                elapsed,
                best,
                time,
            } => {
                if h > 0. {
                    steps.push_back((t - h, t, value));
                    *sum += value * h;
                    *elapsed += h;
                }
                let start = t - info.window;
                while let Some(&(s, e, v)) = steps.front()
                    && e <= start
                {
                    *sum -= v * (e - s);
                    steps.pop_front();
                }
                let partial = steps
                    .front()
                    .map_or(0., |&(s, _, v)| v * (start - s).max(0.));
                let span = elapsed.min(info.window);
                if when && span > 0. {
                    let mean = (*sum - partial) / span;
                    if best.is_none_or(|b| mean > b) {
                        *best = Some(mean);
                        *time = Some(t);
                    }
                }
            }
            MonitorState::Integral { value: total } => {
                if when {
                    *total += value * h;
                }
            }
            MonitorState::Mean { integral, duration } => {
                if when {
                    *integral += value * h;
                    *duration += h;
                }
            }
            MonitorState::FirstTrue { time } => {
                if when && value != 0. && time.is_none() {
                    *time = Some(t);
                }
            }
            MonitorState::Last { value: last, time } => {
                if when {
                    *last = Some(value);
                    *time = Some(t);
                }
            }
            MonitorState::CountTrue { seconds } => {
                if when && value != 0. {
                    *seconds += h;
                }
            }
            MonitorState::Crossings { times, previous } => {
                if let Some((tp, vp)) = *previous
                    && when
                {
                    let rising = vp < 0. && value >= 0.;
                    let falling = vp > 0. && value <= 0.;
                    let counts = match info.direction {
                        Direction::Rising => rising,
                        Direction::Falling => falling,
                        Direction::Either => rising || falling,
                    };
                    if counts {
                        times.push(tp + (t - tp) * (-vp) / (value - vp));
                    }
                }
                *previous = Some((t, value));
            }
        }
    }

    pub fn result(&self, info: &MonitorInfo, complete: bool) -> MonitorResult {
        let (value, time, times) = match self {
            MonitorState::Extremum { value, time } => (*value, *time, Vec::new()),
            MonitorState::Window { best, time, .. } => (*best, *time, Vec::new()),
            MonitorState::Integral { value } => (Some(*value), None, Vec::new()),
            MonitorState::Mean { integral, duration } => (
                (*duration > 0.).then(|| integral / duration),
                None,
                Vec::new(),
            ),
            MonitorState::FirstTrue { time } => (*time, *time, Vec::new()),
            MonitorState::Last { value, time } => (*value, *time, Vec::new()),
            MonitorState::CountTrue { seconds } => (Some(*seconds), None, Vec::new()),
            MonitorState::Crossings { times, .. } => (None, None, times.clone()),
        };
        MonitorResult {
            id: info.id.clone(),
            kind: info.kind,
            unit: info.unit_text.clone(),
            value: value.map(|v| info.unit.from_si(v)),
            time,
            times,
            complete,
        }
    }
}
