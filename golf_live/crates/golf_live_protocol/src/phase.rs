/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::time::Duration;

use serde::Deserialize;
use serde::Serialize;

/// A part of a request's work with its own time limit. Progress lines name the phase that is
/// starting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Parsing the script, applying the parameters and checking its imports.
    Prepare,
    Script,
    /// The validation report.
    Validate,
    /// Metrics and `contacts`.
    Measure,
    /// Meshing for the report, the preview and exports.
    Mesh,
    /// Writing STEP.
    Step,
    /// The preview and `render`.
    Render,
    /// `export`, including reading the files back.
    Export,
    Compare,
}

impl Phase {
    pub const ALL: [Phase; 9] = [
        Phase::Prepare,
        Phase::Script,
        Phase::Validate,
        Phase::Measure,
        Phase::Mesh,
        Phase::Step,
        Phase::Render,
        Phase::Export,
        Phase::Compare,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Phase::Prepare => "prepare",
            Phase::Script => "script",
            Phase::Validate => "validate",
            Phase::Measure => "measure",
            Phase::Mesh => "mesh",
            Phase::Step => "step",
            Phase::Render => "render",
            Phase::Export => "export",
            Phase::Compare => "compare",
        }
    }

    pub fn default_limit(self) -> Duration {
        Duration::from_secs(match self {
            Phase::Prepare => 10,
            Phase::Script | Phase::Compare => 120,
            _ => 60,
        })
    }

    /// The command-line option and project-file key of its limit, such as `timeout-script`.
    pub fn setting(self) -> String {
        format!("timeout-{}", self.name())
    }

    /// The environment variable of its limit, such as `GOLF_LIVE_TIMEOUT_SCRIPT`.
    pub fn environment_variable(self) -> String {
        format!("GOLF_LIVE_TIMEOUT_{}", self.name().to_uppercase())
    }
}
