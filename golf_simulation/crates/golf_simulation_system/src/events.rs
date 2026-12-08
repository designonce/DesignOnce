/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use crate::expr::Program;
use crate::spec::Direction;

#[derive(Clone, Debug)]
pub(crate) enum ActionKind {
    SetMode { mode: usize, value: bool },
    SetDiscrete { discrete: usize, slot: u32 },
    SetInput { input: usize, slot: u32 },
    Lock { lock: usize, enabled: bool },
    Log(String),
    Stop(String),
}

#[derive(Clone, Debug)]
pub(crate) struct CompiledAction {
    pub kind: ActionKind,
    pub value_program: Program,
    /// Slot of the delay in seconds, evaluated at the firing; the action is queued.
    pub after: Option<u32>,
    pub after_program: Program,
    pub name: Option<String>,
}

impl CompiledAction {
    /// The id a delayed action is logged under when it fires: `<event>.<name>`, or the event's
    /// id when the action has no name.
    pub fn delayed_id(&self, event: &str) -> String {
        match &self.name {
            Some(name) => format!("{event}.{name}"),
            None => event.to_string(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ActionSet {
    pub actions: Vec<CompiledAction>,
}

#[derive(Clone, Debug)]
pub(crate) struct EventInfo {
    pub id: String,
    pub guard_slot: u32,
    pub direction: Direction,
    pub hysteresis: f64,
    pub priority: i64,
    pub actions: ActionSet,
}

#[derive(Clone, Debug)]
pub(crate) struct TimedInfo {
    pub id: String,
    pub time: f64,
    pub actions: ActionSet,
}

/// Which action set a fired or queued action belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ActionSource {
    Event(usize),
    Timed(usize),
}

/// An action queued by `after`, fired at `time`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub time: f64,
    /// Orders actions queued for the same time.
    pub seq: u64,
    pub source: ActionSource,
    pub action: usize,
}

/// Arming of one guard event. `armed` is used by rising and falling events; `above` by `either`
/// events, which look for the crossing away from that side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Arm {
    pub armed: bool,
    pub above: bool,
}

impl EventInfo {
    pub fn initial_arm(&self, g: f64) -> Arm {
        let h = self.hysteresis;
        match self.direction {
            Direction::Rising => Arm {
                armed: g <= h,
                above: false,
            },
            Direction::Falling => Arm {
                armed: g >= -h,
                above: false,
            },
            Direction::Either => Arm {
                armed: true,
                above: g > 0.,
            },
        }
    }

    /// Whether the guard value `g` is past the hysteresis band in the event's direction.
    pub fn fires(&self, arm: Arm, g: f64) -> bool {
        let h = self.hysteresis;
        match self.direction {
            Direction::Rising => arm.armed && g > h,
            Direction::Falling => arm.armed && g < -h,
            Direction::Either if arm.above => g < -h,
            Direction::Either => g > h,
        }
    }

    pub fn fired(&self, arm: &mut Arm) {
        match self.direction {
            Direction::Either => arm.above = !arm.above,
            _ => arm.armed = false,
        }
    }

    /// Re-arms the event once the guard is back past the hysteresis band.
    pub fn rearm(&self, arm: &mut Arm, g: f64) {
        let h = self.hysteresis;
        match self.direction {
            Direction::Rising if g <= -h => arm.armed = true,
            Direction::Falling if g >= h => arm.armed = true,
            _ => {}
        }
    }
}

/// One fired event or timed event, as recorded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    /// When the event fired, in seconds.
    pub time: f64,
    /// The event's id, or for delayed actions the id they were queued under
    /// ([`ActionRecord::queued_as`]).
    pub id: String,
    /// For delayed actions: the event that queued them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_by: Option<String>,
    /// The actions the event applied or queued, in order.
    pub actions: Vec<ActionRecord>,
}

/// One action of a fired event, as recorded in its [`EventRecord`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionRecord {
    /// `set_mode`, `set_discrete`, `set_input`, `enable`, `disable`, `log` or `stop`.
    pub action: String,
    /// The mode, discrete variable, input or lock element the action changes; `None` for `log`
    /// and `stop`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The value set, in the target's declared unit; modes are 0 or 1. For `enable` and
    /// `disable`, the energy in joules the lock change dissipated. `None` while queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The text of a `log` or `stop` action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Set when the action was queued by `after` instead of applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_for: Option<f64>,
    /// Set with `queued_for`: the id the action is logged under when it fires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_as: Option<String>,
}
