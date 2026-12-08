/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The compiled system models of `golf_simulation::system`, with structured values as JSON text.
//! `golf_py.system` builds the specs and reads the results.

use golf_bind_macro::class;
#[cfg(feature = "python")]
use golf_simulation::system as sys;

#[cfg(feature = "python")]
use crate::api;

#[cfg(feature = "python")]
mod types {
    pub type SystemModel = std::sync::Arc<golf_simulation::system::Model>;
    pub use golf_simulation::system::Run as SystemRun;
}

#[cfg(feature = "python")]
fn error(error: sys::Error) -> api::ModelError {
    let kind = match &error {
        sys::Error::UnknownVariable(_) => api::ErrorKind::NotFound,
        sys::Error::NeedsRebuild { .. } => api::ErrorKind::Unsupported,
        sys::Error::Failed { .. } | sys::Error::Stopped { .. } | sys::Error::OperatingPoint(_) => {
            api::ErrorKind::Failed
        }
        _ => api::ErrorKind::InvalidArgument,
    };
    api::ModelError::new(kind, "system", error.to_string())
}

#[cfg(feature = "python")]
fn json_error(e: serde_json::Error) -> api::ModelError {
    error(sys::Error::Json(e))
}

#[class(wraps = types::SystemModel, python_only)]
impl SystemModel {
    /// Checks a `golf_simulation::system` model spec, given as JSON, and compiles it.
    fn compile(spec_json: String) -> api::Result<types::SystemModel> {
        sys::Model::from_json(&spec_json)
            .map(std::sync::Arc::new)
            .map_err(error)
    }
    /// The hierarchy, variables, units, parameters, connections, owners and digests, as JSON.
    fn metadata_json(&self) -> api::Result<String> {
        serde_json::to_string(self.metadata()).map_err(json_error)
    }
    /// The digest of the spec without its parameter values.
    fn model_digest(&self) -> String {
        self.digests().model.clone()
    }
    /// The digest of the spec's parameter values.
    fn parameter_digest(&self) -> String {
        self.digests().parameters.clone()
    }
}

/// A run of a compiled system model. A call runs to its end without releasing the interpreter,
/// so a host that must stay responsive advances in bounded chunks.
#[class(wraps = types::SystemRun, mutable, python_only)]
impl SystemRun {
    #[bind(constructor)]
    fn new(model: &types::SystemModel) -> api::Result<types::SystemRun> {
        sys::Run::new(model.clone()).map_err(error)
    }
    /// Advances by `seconds` of simulated time; returns the progress as JSON.
    fn advance(&mut self, seconds: f64) -> api::Result<String> {
        let progress = self
            .advance(seconds, &std::sync::atomic::AtomicBool::new(false))
            .map_err(error)?;
        serde_json::to_string(&progress).map_err(json_error)
    }
    /// Takes `steps` steps of the timestep grid; returns the progress as JSON.
    fn advance_steps(&mut self, steps: usize) -> api::Result<String> {
        let progress = self.advance_steps(steps as u64).map_err(error)?;
        serde_json::to_string(&progress).map_err(json_error)
    }
    /// Takes one step.
    fn step(&mut self) -> api::Result<String> {
        let progress = self.advance_steps(1).map_err(error)?;
        serde_json::to_string(&progress).map_err(json_error)
    }
    /// Seconds.
    fn time(&self) -> f64 {
        self.time()
    }
    fn steps(&self) -> usize {
        self.steps() as usize
    }
    /// The variable's value in its declared unit.
    fn value(&self, id: String) -> api::Result<f64> {
        self.value(&id).map_err(error)
    }
    /// The variables' values in their declared units.
    fn values(&self, ids: Vec<String>) -> api::Result<Vec<f64>> {
        ids.iter().map(|id| self.value(id).map_err(error)).collect()
    }
    /// Sets an input, in its declared unit; it holds until set again.
    fn set_input(&mut self, id: String, value: f64) -> api::Result<()> {
        self.set_input(&id, value).map_err(error)
    }
    /// Sets a parameter, in its declared unit. Returns `"live"`, or `"reinitialized"` when its
    /// change class reset the run.
    fn set_parameter(&mut self, id: String, value: f64) -> api::Result<String> {
        Ok(match self.set_parameter(&id, value).map_err(error)? {
            sys::ParameterChange::Live => "live",
            sys::ParameterChange::Reinitialized => "reinitialized",
        }
        .into())
    }
    /// Returns to time 0, keeping the current parameter and input values.
    fn reset(&mut self) {
        self.reset();
    }
    /// The run's state as JSON; `restore` continues from it bit for bit.
    fn checkpoint(&self) -> api::Result<String> {
        self.checkpoint().and_then(|cp| cp.to_json()).map_err(error)
    }
    /// Continues from a checkpoint of a run of the same model.
    fn restore(&mut self, checkpoint: String) -> api::Result<()> {
        let cp = sys::Checkpoint::from_json(&checkpoint).map_err(error)?;
        self.restore(&cp).map_err(error)
    }
    fn parameter_digest(&self) -> api::Result<String> {
        self.parameter_digest().map_err(error)
    }
    fn monitors_json(&self) -> api::Result<String> {
        serde_json::to_string(&self.monitors()).map_err(json_error)
    }
    fn recording_json(&self) -> api::Result<String> {
        let recording = self.recording().map_err(error)?;
        serde_json::to_string(&recording).map_err(json_error)
    }
    /// The system recording file of the run so far, as JSON. `spec_json` gives its `parts`,
    /// `bodies`, `views`, `precision` and `compact`; each variable they read must be recorded.
    fn export_json(&self, spec_json: String) -> api::Result<String> {
        let spec = serde_json::from_str::<sys::ExportSpec>(&spec_json).map_err(json_error)?;
        let file = self.export(spec).map_err(error)?;
        serde_json::to_string(&file).map_err(json_error)
    }
    fn events_json(&self) -> api::Result<String> {
        serde_json::to_string(self.events()).map_err(json_error)
    }
    fn energy_json(&self) -> api::Result<String> {
        serde_json::to_string(&self.energy()).map_err(json_error)
    }
    fn diagnostics_json(&self) -> api::Result<String> {
        serde_json::to_string(self.diagnostics()).map_err(json_error)
    }
    /// `{"state": "running"}`, or `"stopped"` or `"failed"` with the time and reason.
    fn status_json(&self) -> api::Result<String> {
        serde_json::to_string(self.status()).map_err(json_error)
    }
    /// Solves for an operating point without changing the run; returns it as JSON.
    fn operating_point(&self, spec_json: String) -> api::Result<String> {
        let spec =
            serde_json::from_str::<sys::OperatingPointSpec>(&spec_json).map_err(json_error)?;
        let point = self.operating_point(&spec).map_err(error)?;
        serde_json::to_string(&point).map_err(json_error)
    }
    /// Puts an operating point returned by `operating_point` into the run; with `initial`,
    /// `reset` puts it in again.
    fn apply_operating_point(
        &mut self,
        point_json: String,
        #[bind(default = false)] initial: bool,
    ) -> api::Result<()> {
        let point = serde_json::from_str::<sys::OperatingPoint>(&point_json).map_err(json_error)?;
        self.apply_operating_point(&point, initial).map_err(error)
    }
}
