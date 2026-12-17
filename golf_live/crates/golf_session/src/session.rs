/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use golf::facets::FacetBody;
use golf::modelling_api as api;
use golf::modelling_api::EntityId;
use golf::modelling_api::EntityKind;
use golf::transfer;
use golf_live_protocol as protocol;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::Export;
use golf_live_protocol::Format;
use golf_live_protocol::Phase;
use golf_live_protocol::SessionMethod;
use golf_live_protocol::ThreadOutput;
use serde_json::Value;
use serde_json::json;

use crate::contacts;
use crate::features::FeatureAnalysis;
use crate::features::FeatureLookupError;
use crate::features::FeatureRef;
use crate::features::parse_feature_id;
use crate::listing;
use crate::listing::ListingError;
use crate::measure;
use crate::mesh_files;
use crate::model_error;
use crate::report;
use crate::run::Run;
use crate::run::Shown;
use crate::selection::ArtifactContext;
use crate::selection::SelectionError;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod images;
#[cfg(not(target_arch = "wasm32"))]
pub use images::SceneError;

/// What the session tells its host while it works.
pub trait Events {
    /// A phase is starting.
    fn progress(&mut self, phase: Phase);
}

pub struct NoEvents;

impl Events for NoEvents {
    fn progress(&mut self, _: Phase) {}
}

/// A file a reply made, named in the reply's JSON by `name`, such as `parts/plate.step`.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    pub kind: OutputKind,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    Step,
    Stl,
    Glb,
    Png,
    Transfer,
}

impl OutputKind {
    pub fn name(self) -> &'static str {
        match self {
            OutputKind::Step => "step",
            OutputKind::Stl => "stl",
            OutputKind::Glb => "glb",
            OutputKind::Png => "png",
            OutputKind::Transfer => "golf-transfer",
        }
    }
}

impl From<Format> for OutputKind {
    fn from(format: Format) -> Self {
        match format {
            Format::Step => OutputKind::Step,
            Format::Stl => OutputKind::Stl,
            Format::Glb => OutputKind::Glb,
            Format::Transfer => OutputKind::Transfer,
        }
    }
}

/// A reply, `{"ok": ...}` or `{"error": ...}`, and the files it made.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub value: Value,
    pub outputs: Vec<Output>,
}

impl Reply {
    pub fn ok(value: Value, outputs: Vec<Output>) -> Self {
        Self {
            value: json!({ "ok": value }),
            outputs,
        }
    }

    pub fn error(error: ErrorReply) -> Self {
        Self {
            value: json!({ "error": error }),
            outputs: Vec::new(),
        }
    }

    pub fn is_ok(&self) -> bool {
        self.value.get("ok").is_some()
    }

    pub fn json(&self) -> String {
        self.value.to_string()
    }
}

fn bad_request(message: impl Into<String>) -> Reply {
    Reply::error(ErrorReply::new(ErrorKind::BadRequest, message))
}

fn not_found(message: impl Into<String>) -> Reply {
    Reply::error(ErrorReply::new(ErrorKind::NotFound, message))
}

fn feature_error_kind(error: &FeatureLookupError) -> ErrorKind {
    match error {
        FeatureLookupError::UnknownPart(_) | FeatureLookupError::NoSuchOrdinal(_) => {
            ErrorKind::NotFound
        }
        FeatureLookupError::NoVersion => ErrorKind::NoVersion,
        FeatureLookupError::Mesh(_)
        | FeatureLookupError::Model(_)
        | FeatureLookupError::NotInDefinition { .. } => ErrorKind::Golf,
        _ => ErrorKind::BadRequest,
    }
}

/// A commit of a run with no parts: it showed none, or was committed already.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the run has no parts: it showed none or was committed already")]
pub struct NothingToCommit;

/// A thread choice asked of a transfer file, which keeps each thread's record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("threads is for STEP, STL and GLB: a transfer file keeps each thread's record")]
pub struct TransferThreads;

/// How an export of `format` writes the threads parts record when asked for `threads`: as notes
/// in STEP and plain cylinders in meshes where it is not asked.
///
/// # Errors
///
/// [`TransferThreads`] where a transfer file is asked for a choice.
pub fn export_threads(
    format: Format,
    threads: Option<ThreadOutput>,
) -> Result<api::ThreadOutput, TransferThreads> {
    match (format, threads) {
        (Format::Transfer, Some(_)) => Err(TransferThreads),
        (_, Some(ThreadOutput::Modelled)) => Ok(api::ThreadOutput::Modelled),
        (_, Some(ThreadOutput::Cosmetic) | None) => Ok(api::ThreadOutput::Cosmetic),
    }
}

/// The parts of the committed run, in order, and what is asked about them.
#[derive(Clone, Debug, Default)]
pub struct Session {
    pub(crate) parts: Run,
    feature_version: Option<u32>,
    feature_cache: BTreeMap<String, FeatureAnalysis>,
    /// The saved model the parts were read from, which selections name.
    pub(crate) artifact: Option<ArtifactContext>,
}

/// The decimals a colour is given with: four give back an `f32` as it was written.
const COLOUR_DECIMALS: i32 = 4;

/// How far two measurements of the same part may differ, relative to the larger and 1.
const ROUNDING: f64 = 1e-6;

fn close(x: f64, y: f64) -> bool {
    (x - y).abs() <= ROUNDING * x.abs().max(y.abs()).max(1.)
}

/// The GLB export's file of every part that meshed, by `show`'s groups.
const ASSEMBLY_GLB: &str = "assembly.glb";

/// The transfer file a run writes of its parts, which the live viewer shows.
pub const MODEL_TRANSFER: &str = "model.golf-transfer";

/// The transfer file of the parts an analysis shows, drawn over the parts it reads.
pub const EXTRAS_TRANSFER: &str = "extras.golf-transfer";

/// The default chord for Python's export_transfer, in millimetres.
const SCRIPT_CHORD_MM: f64 = 0.1;

fn transfer_file<'a>(
    shown: impl IntoIterator<Item = &'a Shown> + Clone,
    run_display: &protocol::Display,
    occurrences: &api::GroupTransferOccurrences,
    warnings: &mut Vec<String>,
) -> api::Result<Vec<u8>> {
    let chord = measure::scene_chord(shown.clone());
    let parts = shown
        .clone()
        .into_iter()
        .filter(|shown| {
            shown.style.faint
                || shown.style.hidden
                || shown.style.opaque
                || !shown.style.highlight.is_empty()
        })
        .map(|shown| transfer::PartDisplay {
            name: shown.name.clone(),
            faint: shown.style.faint,
            hidden: shown.style.hidden,
            highlight: shown
                .style
                .highlight
                .iter()
                .map(ToString::to_string)
                .collect(),
            opaque: shown.style.opaque,
        })
        .collect::<Vec<_>>();
    let display = match (
        parts.is_empty(),
        run_display == &protocol::Display::default(),
    ) {
        (true, true) => None,
        _ => Some(transfer::Display {
            parts,
            view: run_display.view.as_ref().map(|view| match view {
                protocol::View::Named(named) => transfer::ViewDisplay::Named(named.name().into()),
                protocol::View::Direction(direction) => {
                    transfer::ViewDisplay::Direction(*direction)
                }
            }),
            section: run_display.section.clone(),
            section_ghost: run_display.section_ghost,
            show_hidden_edges: run_display.show_hidden_edges,
            frame: run_display.frame.clone(),
            frame_box: run_display.frame_box,
        }),
    };
    let group = group(shown)?;
    let export = |chord| occurrences.export(&group, chord, measure::MESH_ANGLE, display.clone());
    export_at_scene_or_script_chord(chord, export, warnings)
}

fn export_at_scene_or_script_chord(
    chord: api::Result<f64>,
    export: impl Fn(f64) -> api::Result<Vec<u8>>,
    warnings: &mut Vec<String>,
) -> api::Result<Vec<u8>> {
    if chord.as_ref().is_ok_and(|chord| *chord == SCRIPT_CHORD_MM) {
        return export(SCRIPT_CHORD_MM);
    }
    chord.and_then(&export).or_else(|first| {
        warnings.push(format!("Adaptive transfer failed ({first}). Retried with the script export tolerance of {SCRIPT_CHORD_MM} mm."));
        export(SCRIPT_CHORD_MM).map_err(|mut error| {
            error.message = format!("adaptive transfer: {first}; script tolerance: {}", error.message);
            error
        })
    })
}

/// The part as it is written to STEP: with the name and colour it was shown with.
fn shown_member(shown: &Shown) -> api::Result<api::Member> {
    let mut part = shown.world_part()?;
    if shown.colour.is_none() && part.colour().is_none() && shown.ancestor_colour.is_some() {
        let mut styled = part.fork()?;
        styled.set_colour(shown.ancestor_colour)?;
        part = Arc::new(styled);
    }
    Ok(api::Member::Shown {
        part,
        name: shown.name.clone(),
        colour: shown.colour,
    })
}

/// The STEP file of `shown`, its threads as `threads` asks.
fn step_file(shown: &Shown, threads: api::ThreadOutput) -> api::Result<Vec<u8>> {
    api::export_group_with(
        &api::Group {
            name: String::new(),
            members: vec![shown_member(shown)?],
        },
        &api::StepOptions { threads },
    )
    .map(String::into_bytes)
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// A run that collects shown parts. Nothing it does changes the session.
    pub fn start_run(&self) -> Run {
        Run::new()
    }

    pub fn names(&self) -> Vec<String> {
        self.parts.names()
    }

    /// A fork of the part shown as `name`, or `None` where no part has that name.
    pub fn fork_part(&self, name: &str) -> Option<api::Result<api::Part>> {
        self.parts
            .shown()
            .iter()
            .find(|shown| shown.name == name)
            .map(Shown::fork_world_part)
    }

    /// The names of the run's parts and their transfer file, `EXTRAS_TRANSFER`, without checking
    /// them; a run with no parts gives no file.
    pub fn extras(run: &Run) -> Reply {
        if run.is_empty() {
            return Reply::ok(json!({ "names": [] }), Vec::new());
        }
        let mut warnings = Vec::new();
        let transfer = match transfer_file(
            &run.shown,
            run.display(),
            &run.transfer_occurrences,
            &mut warnings,
        ) {
            Ok(bytes) => bytes,
            Err(e) => {
                return Reply::ok(
                    json!({ "names": run.names(), "transfer": { "error": e.to_string() } }),
                    Vec::new(),
                );
            }
        };
        Reply::ok(
            json!({ "names": run.names(), "transfer": { "file": EXTRAS_TRANSFER }, "warnings":warnings }),
            vec![Output {
                name: EXTRAS_TRANSFER.to_owned(),
                kind: OutputKind::Transfer,
                bytes: transfer,
            }],
        )
    }

    /// Checks the run's parts: metrics, validation and STEP, without a preview. The session is
    /// unchanged; the run keeps the meshes it made.
    pub fn check_run_without_preview(&self, run: &mut Run, events: &mut dyn Events) -> Reply {
        self.check(run, events, |_, _, _| json!({ "skipped": true }))
    }

    /// The reply of a run's check, with the entry `preview` makes, which may add outputs.
    fn check(
        &self,
        run: &mut Run,
        events: &mut dyn Events,
        preview: impl FnOnce(&Run, &mut Vec<Output>, &mut dyn Events) -> Value,
    ) -> Reply {
        if run.is_empty() {
            return Reply::error(ErrorReply::new(
                ErrorKind::NoShow,
                "the run shows no part; call show(part) for each part to keep",
            ));
        }
        let mut outputs = Vec::new();
        let mut parts = Vec::new();
        let mut valid = true;
        for shown in &run.shown {
            events.progress(Phase::Measure);
            let metrics = measure::metrics(shown);
            events.progress(Phase::Mesh);
            let mesh = shown.mesh();
            events.progress(Phase::Validate);
            let report = report::report(
                &shown.part,
                shown.names(),
                shown.location,
                mesh,
                shown.expected,
            );
            // A diff's regions show a change; they are not parts the script makes.
            valid &= report.valid || shown.region.is_some();
            events.progress(Phase::Step);
            let step = match step_file(shown, api::ThreadOutput::Cosmetic) {
                Ok(bytes) => {
                    let name = format!("parts/{}.step", shown.file_name());
                    outputs.push(Output {
                        name: name.clone(),
                        kind: OutputKind::Step,
                        bytes,
                    });
                    json!({ "file": name })
                }
                Err(e) => json!({ "error": e.to_string() }),
            };
            parts.push(json!({
                "name": shown.name,
                "group": shown.group(),
                "groups": shown.groups,
                "diff": shown.region,
                "colour": shown.colour().map(|c| {
                    let scale = 10f64.powi(COLOUR_DECIMALS);
                    [c.red, c.green, c.blue].map(|v| (f64::from(v) * scale).round() / scale)
                }),
                "metrics": metrics,
                "validation": report,
                "step": step,
            }));
        }
        let assembly = match run.shown.len() {
            1 => Value::Null,
            _ => {
                events.progress(Phase::Step);
                match group(&run.shown).and_then(|g| api::export_group(&g)) {
                    Ok(text) => {
                        outputs.push(Output {
                            name: "parts/assembly.step".to_owned(),
                            kind: OutputKind::Step,
                            bytes: text.into_bytes(),
                        });
                        json!({ "file": "parts/assembly.step" })
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
        };
        events.progress(Phase::Step);
        let mut warnings = Vec::new();
        let transfer = match transfer_file(
            &run.shown,
            run.display(),
            &run.transfer_occurrences,
            &mut warnings,
        ) {
            Ok(bytes) => {
                outputs.push(Output {
                    name: MODEL_TRANSFER.to_owned(),
                    kind: OutputKind::Transfer,
                    bytes,
                });
                let mut transfer = json!({ "file": MODEL_TRANSFER });
                if !warnings.is_empty() {
                    transfer["warnings"] = json!(warnings);
                }
                transfer
            }
            Err(e) => {
                json!({ "error": e.to_string(), "recovery": "Use the saved STEP files or preview for this revision. Re-export a native transfer before publishing an interactive model." })
            }
        };
        let preview = preview(run, &mut outputs, events);
        let mut reply = json!({
            "status": if valid { "ok" } else { "invalid" },
            "parts": parts,
            "diffs": diffs(run),
            "clashes": run.clashes,
            "assembly": assembly,
            "transfer": transfer,
            "preview": preview,
        });
        let warnings = contacts::thread_warnings(&run.shown.iter().collect::<Vec<_>>());
        if !warnings.is_empty() {
            reply["warnings"] = json!(warnings);
        }
        Reply::ok(reply, outputs)
    }

    /// Makes the run's parts the session's, leaving the run empty. An empty run is an error, as
    /// it was committed already or showed nothing.
    pub fn commit(&mut self, run: &mut Run) -> Result<(), NothingToCommit> {
        if run.is_empty() {
            return Err(NothingToCommit);
        }
        self.parts = std::mem::take(run);
        self.feature_version = None;
        self.feature_cache.clear();
        self.artifact = None;
        Ok(())
    }

    /// Makes the run's parts the session's, or returns an error if the run has no parts.
    pub fn restore(&mut self, run: &mut Run, _events: &mut dyn Events) -> Reply {
        match self.commit(run) {
            Ok(()) => Reply::ok(json!({ "restored": self.names() }), Vec::new()),
            Err(e) => Reply::error(ErrorReply::new(ErrorKind::NoShow, e.to_string())),
        }
    }

    /// Answers a request about the session's parts: `inspect`, `features`, `validate`,
    /// `contacts`, `export` or `describe`, as a JSON object with `method` and `params`. It draws
    /// no images: `render` gets a bad-request reply.
    pub fn handle_without_render(&mut self, request: &str, events: &mut dyn Events) -> Reply {
        match read_request(request) {
            Ok(method) => self.answer(method, events),
            Err(reply) => reply,
        }
    }

    /// The reply to a request that needs no renderer; `describe` names none.
    fn answer(&mut self, method: SessionMethod, events: &mut dyn Events) -> Reply {
        match method {
            SessionMethod::Inspect(p) => self.inspect_request(&p),
            SessionMethod::Features(p) => match self.features(&p.part, p.version) {
                Ok(analysis) => Reply::ok(json!(analysis), Vec::new()),
                Err(e) => Reply::error(self.feature_reply(&p.part, &e)),
            },
            SessionMethod::Validate(p) => self.validate(&p.part, p.chord, events),
            SessionMethod::Contacts(p) => self.contacts(&p, events),
            SessionMethod::Export(p) => self.export(&p.params, events),
            SessionMethod::Describe => Reply::ok(self.describe(), Vec::new()),
            other => Reply::error(ErrorReply::new(
                ErrorKind::BadRequest,
                format!("the session does not answer {other:?}"),
            )),
        }
    }

    fn describe(&self) -> Value {
        json!({
            "parts": self.names(),
            "diffs": self.parts.diffs.iter().map(|d| &d.name).collect::<Vec<_>>(),
        })
    }

    fn part(&self, name: &str) -> Result<&Shown, Reply> {
        self.parts
            .shown
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| {
                not_found(format!(
                    "no part named {name:?}; the parts are {:?}",
                    self.names()
                ))
            })
    }

    /// Sets the recorded version of the parts currently loaded in this session.
    pub fn set_feature_version(&mut self, version: u32) {
        if self.feature_version != Some(version) {
            self.feature_cache.clear();
            self.feature_version = Some(version);
        }
    }

    pub fn features(
        &mut self,
        part: &str,
        version: Option<u32>,
    ) -> Result<FeatureAnalysis, FeatureLookupError> {
        if let Some(version) = version {
            self.set_feature_version(version);
        }
        let version = self.feature_version.ok_or(FeatureLookupError::NoVersion)?;
        if let Some(analysis) = self.feature_cache.get(part) {
            return Ok(analysis.clone());
        }
        let shown = self
            .parts
            .shown
            .iter()
            .find(|s| s.name == part)
            .ok_or_else(|| FeatureLookupError::UnknownPart(part.into()))?;
        // The moved or chosen-bodies part keeps its owner's record keys.
        let mut analysis =
            FeatureAnalysis::build(shown.world_part()?.as_ref(), shown.owner(), part, version)?;
        analysis.selection_context = self.context_of(shown).ok();
        self.feature_cache.insert(part.into(), analysis.clone());
        Ok(analysis)
    }

    fn feature_reply(&self, part: &str, error: &FeatureLookupError) -> ErrorReply {
        if let FeatureLookupError::Model(model) = error {
            let shown = self.parts.shown.iter().find(|s| s.name == part);
            return model_error::reply(model, shown.as_slice());
        }
        ErrorReply::new(feature_error_kind(error), error.to_string())
    }

    pub fn resolve(&self, part: &str, id: &str) -> Result<FeatureRef<'_>, FeatureLookupError> {
        let (_, _, version) = parse_feature_id(id)?;
        let expected = self.feature_version.ok_or(FeatureLookupError::NoVersion)?;
        if version != expected {
            return Err(FeatureLookupError::WrongVersion {
                found: version,
                expected,
            });
        }
        if !self.parts.shown.iter().any(|s| s.name == part) {
            return Err(FeatureLookupError::UnknownPart(part.into()));
        }
        self.feature_cache
            .get(part)
            .ok_or_else(|| FeatureLookupError::Unavailable(part.into()))?
            .resolve(id)
    }

    /// The part's entities, or those `ids` names by stable id, or counts by kind. For a part of a
    /// saved model, the listing has the selection context, and each entity asked for has its
    /// selection.
    pub fn inspect(&self, name: &str, ids: Option<&[String]>, summary: bool) -> Reply {
        self.inspect_request(&protocol::Inspect {
            part: name.to_owned(),
            ids: ids.map(<[String]>::to_vec),
            debug_record_keys: Vec::new(),
            selections: Vec::new(),
            summary,
            version: None,
        })
    }

    /// `inspect` of the part with the stable ids, record keys and selections asked for. Each
    /// selection must be of the part asked about. A record key in `ids` is refused.
    fn inspect_request(&self, p: &protocol::Inspect) -> Reply {
        let name = p.part.as_str();
        let targeted =
            p.ids.is_some() || !p.selections.is_empty() || !p.debug_record_keys.is_empty();
        if self.parts.diffs.iter().any(|d| d.name == name) {
            if targeted {
                return bad_request(format!(
                    "{name:?} is a diff; give ids with one of its regions, such as \
                     \"{name}/removed[0]\""
                ));
            }
            let all = diffs(&self.parts);
            let found = all
                .as_array()
                .into_iter()
                .flatten()
                .find(|d| d["name"] == name);
            return Reply::ok(json!({ "diff": found }), Vec::new());
        }
        let shown = match self.part(name) {
            Ok(s) => s,
            Err(reply) => return reply,
        };
        let only = match targeted.then(|| self.inspected(shown, p)).transpose() {
            Ok(only) => only,
            Err(error) => return Reply::error(error.reply()),
        };
        let context = self.context_of(shown).ok();
        let names = listing::Names {
            context: context.as_ref(),
            ..shown.names()
        };
        let value = match p.summary {
            true => Ok(listing::summary(&shown.part)),
            false => listing::listing(&shown.part, shown.location, names, only.as_deref()),
        };
        let value = match value {
            Ok(v) => v,
            Err(e @ (ListingError::Missing(_) | ListingError::NoThread(_))) => {
                return not_found(e.to_string());
            }
            Err(e) => return bad_request(e.to_string()),
        };
        let mut value = json!({ "part": name, "entities": value });
        if let Some(source) = &shown.source {
            value["definition"] = json!(source.definition.part().key().to_string());
        }
        if let (Some(context), false, None) = (&context, p.summary, &only) {
            value["selection_context"] = json!(context);
        }
        Reply::ok(value, Vec::new())
    }

    /// The records of `shown` that the request's stable ids, selections and record keys name, in
    /// that order. Text is checked before any of it is resolved.
    fn inspected(
        &self,
        shown: &Shown,
        p: &protocol::Inspect,
    ) -> Result<Vec<EntityId>, SelectionError> {
        let stable = p
            .ids
            .iter()
            .flatten()
            .map(|text| crate::selection::public_entity_id(text))
            .collect::<Result<Vec<_>, _>>()?;
        let debug = p
            .debug_record_keys
            .iter()
            .map(|text| crate::selection::debug_record_key(text))
            .collect::<Result<Vec<_>, _>>()?;
        let selected = p
            .selections
            .iter()
            .map(|selection| {
                let resolved = self.resolve_selection(selection)?;
                match resolved.part == p.part {
                    true => Ok(resolved.entity),
                    false => Err(SelectionError::OtherPart {
                        selected: resolved.part,
                        asked: p.part.clone(),
                    }),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        stable
            .iter()
            .map(|id| shown.entity(id))
            .chain(selected.into_iter().map(Ok))
            .chain(debug.into_iter().map(Ok))
            .collect()
    }

    pub fn validate(&self, name: &str, chord: Option<f64>, events: &mut dyn Events) -> Reply {
        let shown = match self.part(name) {
            Ok(s) => s,
            Err(reply) => return reply,
        };
        if let Some(chord) = chord.filter(|c| !(c.is_finite() && *c >= measure::FINEST_CHORD)) {
            return bad_request(format!(
                "the chord is {chord}; give a number of millimetres from {}",
                measure::FINEST_CHORD
            ));
        }
        events.progress(Phase::Mesh);
        let finer;
        let mesh = match chord {
            None => shown.mesh(),
            Some(chord) => {
                finer = shown.mesh_at(chord);
                finer.as_ref()
            }
        };
        events.progress(Phase::Validate);
        let report = report::report(
            &shown.part,
            shown.names(),
            shown.location,
            mesh,
            shown.expected,
        );
        let mut value = json!({
            "part": name,
            "chord": chord.unwrap_or_else(|| measure::run_chord(shown)),
            "validation": report,
        });
        if let Ok(context) = self.context_of(shown) {
            value["selection_context"] = json!(context);
        }
        Reply::ok(value, Vec::new())
    }

    pub fn contacts(&self, params: &protocol::Contacts, events: &mut dyn Events) -> Reply {
        if !(params.within.is_finite() && params.within >= 0.) {
            return bad_request(format!(
                "within is {}; give zero or more millimetres",
                params.within
            ));
        }
        let Some([a, b]) = &params.between else {
            let chosen = match self.parts.chosen(params.parts.as_deref()) {
                Ok(c) => c,
                Err(error) => return Reply::error(error),
            };
            events.progress(Phase::Mesh);
            let (meshed, mut warnings) = contacts::meshed(&chosen);
            warnings.extend(contacts::thread_warnings(&chosen));
            let contexts = meshed
                .iter()
                .map(|(shown, _)| self.context_of(shown).ok())
                .collect::<Vec<_>>();
            events.progress(Phase::Measure);
            return Reply::ok(
                contacts::survey(&meshed, &contexts, params.within, params.all, warnings),
                Vec::new(),
            );
        };
        if params.parts.is_some() {
            return bad_request("give `parts` or `between`, not both");
        }
        // Every face id is checked before any selection is resolved.
        let stable = match [a, b].map(|side| {
            side.faces
                .iter()
                .flatten()
                .map(|text| crate::selection::public_entity_id(text))
                .collect::<Result<Vec<_>, _>>()
        }) {
            [Ok(a), Ok(b)] => [a, b],
            [Err(error), _] | [_, Err(error)] => return Reply::error(error.reply()),
        };
        let chosen = match (self.side(a, &stable[0]), self.side(b, &stable[1])) {
            (Ok(a), Ok(b)) => [a, b],
            (Err(reply), _) | (_, Err(reply)) => return reply,
        };
        let [(a_part, a_faces), (b_part, b_faces)] = &chosen;
        if a_part.name == b_part.name && (a_faces.is_none() || b_faces.is_none()) {
            return bad_request(format!(
                "both sides are the part {:?}; give two parts, or faces of it on each side",
                a_part.name
            ));
        }
        events.progress(Phase::Mesh);
        let meshed = |(shown, faces): &(&Shown, Option<Vec<EntityId>>)| {
            let mesh = shown
                .mesh()
                .map_err(|e| Reply::error(model_error::reply(e, &[*shown])))?;
            shown
                .world_part()
                .and_then(|part| {
                    let only = faces
                        .as_ref()
                        .map(|ids| {
                            ids.iter()
                                .map(|id| part.debug_face_by_record_key(id))
                                .collect::<api::Result<Vec<_>>>()
                        })
                        .transpose()?;
                    api::MeshedFaces::from_world_mesh(&shown.part, &part, mesh, only.as_deref())
                })
                .map_err(|e| Reply::error(model_error::reply(&e, &[*shown])))
        };
        let sides = match (meshed(&chosen[0]), meshed(&chosen[1])) {
            (Ok(a), Ok(b)) => [a, b],
            (Err(reply), _) | (_, Err(reply)) => return reply,
        };
        events.progress(Phase::Measure);
        let contexts = [*a_part, *b_part].map(|shown| self.context_of(shown).ok());
        let names = [(*a_part, &contexts[0]), (*b_part, &contexts[1])].map(|(shown, context)| {
            listing::Names {
                context: context.as_ref(),
                ..shown.names()
            }
        });
        match api::contacts(&sides[0], &sides[1], params.within) {
            Ok(c) => Reply::ok(
                contacts::pair(
                    [a_part.name.as_str(), b_part.name.as_str()],
                    names,
                    &c,
                    None,
                ),
                Vec::new(),
            ),
            Err(e) => Reply::error(model_error::reply(&e, &[chosen[0].0, chosen[1].0])),
        }
    }

    /// The drawn part a contacts side names and the faces it measures from, all of them where
    /// `None`: `stable`, the side's face ids read, then its selections. Selections must all be of
    /// one drawn part, and of `part` where it is given.
    fn side(
        &self,
        selection: &protocol::Selection,
        stable: &[golf::modelling_api::StableEntityId],
    ) -> Result<(&Shown, Option<Vec<EntityId>>), Reply> {
        let resolved = selection
            .selections
            .iter()
            .map(|s| self.resolve_selection(s))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| Reply::error(error.reply()))?;
        let name = match (&selection.part, resolved.first()) {
            (Some(part), _) => part.clone(),
            (None, Some(first)) => first.part.clone(),
            (None, None) => return Err(bad_request("give each side a part or selections")),
        };
        if let Some(other) = resolved.iter().find(|r| r.part != name) {
            return Err(Reply::error(
                SelectionError::OtherPart {
                    selected: other.part.clone(),
                    asked: name,
                }
                .reply(),
            ));
        }
        let shown = self.part(&name)?;
        let named = stable
            .iter()
            .map(|id| shown.entity(id))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| Reply::error(error.reply()))?;
        let faces: Option<Vec<EntityId>> = match (selection.faces.is_some(), resolved.is_empty()) {
            (false, true) => None,
            _ => Some(
                named
                    .into_iter()
                    .chain(resolved.into_iter().map(|r| r.entity))
                    .collect(),
            ),
        };
        if let Some(edge) = faces
            .iter()
            .flatten()
            .find(|id| id.kind != EntityKind::Face)
        {
            return Err(bad_request(format!(
                "contacts measures between faces; {edge} is not one"
            )));
        }
        Ok((shown, faces))
    }

    pub fn export(&self, params: &Export, events: &mut dyn Events) -> Reply {
        let chosen = match self.parts.chosen(params.parts.as_deref()) {
            Ok(c) => c,
            Err(error) => return Reply::error(error),
        };
        let threads = match export_threads(params.format, params.threads) {
            Ok(threads) => threads,
            Err(error) => return bad_request(error.to_string()),
        };
        events.progress(Phase::Export);
        if params.format == Format::Transfer {
            let name = format!("assembly.{}", Format::Transfer.extension());
            let mut warnings = Vec::new();
            let selected_occurrences = api::GroupTransferOccurrences::default();
            let occurrences = if params.parts.is_none() {
                &self.parts.transfer_occurrences
            } else {
                &selected_occurrences
            };
            return match transfer_file(
                chosen.iter().copied(),
                self.parts.display(),
                occurrences,
                &mut warnings,
            ) {
                Err(e) => Reply::ok(
                    json!({"format": params.format, "files": [{"error": e.to_string()}]}),
                    Vec::new(),
                ),
                Ok(bytes) => Reply::ok(
                    json!({
                        "format": params.format,
                        "warnings": warnings,
                        "files": [{
                            "file": name,
                            "parts": chosen.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                        }],
                    }),
                    vec![Output {
                        name,
                        kind: OutputKind::Transfer,
                        bytes,
                    }],
                ),
            };
        }
        // For STL and GLB, a closed mesh as single precision holds it, as those files do, so that it
        // stays closed there; a mesh with issues as it is.
        let meshes = match params.format {
            // A transfer file was written above.
            Format::Step | Format::Transfer => Vec::new(),
            Format::Stl | Format::Glb => chosen
                .iter()
                .map(|shown| {
                    let mesh = match threads {
                        api::ThreadOutput::Modelled => shown
                            .mesh_with_threads_modelled()
                            .map(Cow::Owned)
                            .map_err(|e| e.to_string()),
                        api::ThreadOutput::Cosmetic => {
                            shown.mesh().map(Cow::Borrowed).map_err(|e| e.to_string())
                        }
                    };
                    mesh.map(|m| match m.counted_issues() {
                        Some(_) => m,
                        None => Cow::Owned(m.single_precision()),
                    })
                })
                .collect(),
        };
        let mut assembly = Vec::new();
        // Each part with its file's bytes, or why it is not written, and a warning.
        let written = match params.format {
            Format::Step | Format::Transfer => chosen
                .iter()
                .map(|&shown| {
                    let bytes = step_file(shown, threads).map_err(|e| e.to_string());
                    (shown, bytes, None)
                })
                .collect::<Vec<_>>(),
            // STL holds a closed surface, so a mesh with issues is not written.
            Format::Stl => chosen
                .iter()
                .zip(&meshes)
                .map(|(&shown, mesh)| {
                    let bytes = mesh.as_deref().map_err(String::clone).and_then(|m| {
                        match m.counted_issues() {
                            Some(issues) => Err(format!(
                                "the mesh is not a closed surface ({issues}), so it is not written \
                                 as STL; validate gives where, and STEP or GLB can be written"
                            )),
                            None => Ok(mesh_files::write_stl(&[m])),
                        }
                    });
                    (shown, bytes, None)
                })
                .collect::<Vec<_>>(),
            Format::Glb => chosen
                .iter()
                .zip(&meshes)
                .map(|(&shown, mesh)| match mesh.as_deref().map_err(String::clone) {
                    Err(e) => (shown, Err(e), None),
                    Ok(m) => {
                        let part = mesh_files::GlbPart {
                            name: &shown.name,
                            mesh: m,
                            colour: shown.colour(),
                            group: shown.group(),
                        };
                        let bytes = mesh_files::write_glb(std::slice::from_ref(&part));
                        assembly.push(part);
                        let warning = m.counted_issues().map(|issues| {
                            format!("the mesh is not a closed surface ({issues}); validate gives where")
                        });
                        (shown, Ok(bytes), warning)
                    }
                })
                .collect::<Vec<_>>(),
        };
        let mut files = Vec::new();
        let mut outputs = Vec::new();
        for (i, (shown, written, warning)) in written.into_iter().enumerate() {
            let name = format!("{}.{}", shown.file_name(), params.format.extension());
            let bytes = match written {
                Ok(b) => b,
                Err(e) => {
                    files.push(json!({"part": shown.name, "error": e}));
                    continue;
                }
            };
            let mesh = meshes.get(i).and_then(|m| m.as_deref().ok());
            let check = read_back(shown, params.format, &bytes, threads, mesh);
            let mut file = json!({"part": shown.name, "file": name, "check": check});
            if let Some(warning) = warning {
                file["warning"] = json!(warning);
            }
            files.push(file);
            outputs.push(Output {
                name,
                kind: params.format.into(),
                bytes,
            });
        }
        if !assembly.is_empty() {
            let bytes = mesh_files::write_glb(&assembly);
            let check = match mesh_files::read_glb(&bytes) {
                Err(e) => json!({"ok": false, "message": e.to_string()}),
                Ok(nodes) => {
                    let open = nodes
                        .iter()
                        .zip(&assembly)
                        .filter(|((_, read), part)| !closed(read, part.mesh))
                        .map(|((name, _), _)| name.as_str())
                        .collect::<Vec<_>>();
                    json!({
                        "ok": nodes.len() == assembly.len() && open.is_empty(),
                        "parts": nodes.len(),
                        "open": open,
                    })
                }
            };
            files.push(json!({
                "file": ASSEMBLY_GLB,
                "parts": assembly.iter().map(|p| p.name).collect::<Vec<_>>(),
                "check": check,
            }));
            outputs.push(Output {
                name: ASSEMBLY_GLB.to_owned(),
                kind: OutputKind::Glb,
                bytes,
            });
        }
        Reply::ok(json!({"format": params.format, "files": files}), outputs)
    }
}

fn read_request(request: &str) -> Result<SessionMethod, Reply> {
    serde_json::from_str::<SessionMethod>(request).map_err(|e| {
        Reply::error(ErrorReply::new(
            ErrorKind::BadRequest,
            format!("the request does not read: {e}"),
        ))
    })
}

/// Each diff the run showed: its name, method, why the exact Booleans were not used, whether
/// nothing changed, its summary and its regions' part names.
fn diffs(run: &Run) -> Value {
    run.diffs
        .iter()
        .map(|d| {
            let parts = run
                .shown
                .iter()
                .filter(|s| s.region.as_ref().is_some_and(|r| r.diff == d.name))
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>();
            json!({
                "name": d.name,
                "method": d.method,
                "fallback": d.fallback,
                "same": d.same,
                "summary": d.summary,
                "parts": parts,
                "totals": {
                    "added": d.added,
                    "removed": d.removed,
                    "common": d.common,
                    "net": d.net,
                },
                "chord": d.chord,
                "deviation": d.deviation,
                "ignored": d.ignored,
            })
        })
        .collect()
}

/// Groups parts by their full nesting, with ungrouped parts first.
fn group<'a>(shown: impl IntoIterator<Item = &'a Shown>) -> api::Result<api::Group> {
    let mut members = Vec::new();
    let mut indices = BTreeMap::new();
    for s in shown {
        let path = s
            .groups
            .iter()
            .enumerate()
            .map(|(depth, name)| {
                let key = match &s.group_path {
                    Some(path) => GroupKey::Occurrence(path[..=depth].to_vec()),
                    None => GroupKey::Name(name.clone()),
                };
                (key, name.as_str())
            })
            .collect::<Vec<_>>();
        add_member(&mut members, &path, &mut indices, shown_member(s)?);
    }
    members.sort_by_key(|m| match m {
        api::Member::Part(_) | api::Member::Shown { .. } => None,
        api::Member::Group(g) => Some(g.name.clone()),
    });
    Ok(api::Group {
        name: "assembly".to_owned(),
        members,
    })
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum GroupKey {
    Name(String),
    Occurrence(Vec<usize>),
}

fn add_member(
    members: &mut Vec<api::Member>,
    path: &[(GroupKey, &str)],
    indices: &mut BTreeMap<GroupKey, usize>,
    part: api::Member,
) {
    let Some(((key, name), rest)) = path.split_first() else {
        members.push(part);
        return;
    };
    let at = *indices.entry(key.clone()).or_insert_with(|| {
        members.push(api::Member::Group(api::Group {
            name: (*name).to_owned(),
            members: Vec::new(),
        }));
        members.len() - 1
    });
    if let api::Member::Group(group) = &mut members[at] {
        add_member(&mut group.members, rest, indices, part);
    }
}

/// What reading `bytes` back found: a STEP file's volume against the part's, with its grooves cut
/// where `threads` asks; a mesh file's against `mesh`, the mesh written.
fn read_back(
    shown: &Shown,
    format: Format,
    bytes: &[u8],
    threads: api::ThreadOutput,
    mesh: Option<&api::Mesh>,
) -> Value {
    match format {
        Format::Transfer => match api::import_transfer(bytes) {
            Err(e) => json!({"ok": false, "message": e.to_string()}),
            Ok(read) => json!({"ok": read.parts.len() == 1, "parts": read.parts.len()}),
        },
        Format::Step => match api::import_step(bytes, &Default::default()) {
            Err(e) => json!({"ok": false, "message": e.to_string()}),
            Ok(read) => {
                let volumes = read
                    .parts
                    .iter()
                    .map(|p| p.volume().ok())
                    .collect::<Vec<_>>();
                let expected = match threads {
                    api::ThreadOutput::Cosmetic => shown.part.volume().ok(),
                    api::ThreadOutput::Modelled => shown
                        .part
                        .with_threads_modelled()
                        .and_then(|part| part.volume())
                        .ok(),
                };
                let same = match (volumes.as_slice(), expected) {
                    ([Some(v)], Some(e)) => close(*v, e),
                    ([_], None) => true,
                    _ => false,
                };
                json!({
                    "ok": same,
                    "parts": read.parts.len(),
                    "volume": volumes.first().copied().flatten(),
                    "message": match same {
                        true => "read back with the same volume",
                        false => "read back with another volume or another number of parts",
                    },
                })
            }
        },
        // STL is written only from a closed mesh.
        Format::Stl => match golf::facets::read_stl(bytes) {
            Err(e) => json!({"ok": false, "message": e.to_string()}),
            Ok(m) => mesh_check(&m, m.is_closed()),
        },
        Format::Glb => match (mesh_files::read_glb(bytes), mesh) {
            (Err(e), _) => json!({"ok": false, "message": e.to_string()}),
            (_, None) => json!({"ok": false, "message": "no mesh was written"}),
            (Ok(nodes), Some(written)) => match nodes.as_slice() {
                [(_, m)] => mesh_check(m, closed(m, written)),
                _ => json!({"ok": false, "message": format!("{} nodes, not 1", nodes.len())}),
            },
        },
    }
}

/// Whether a mesh read back from a GLB file is closed. Reading joins points at the same position,
/// which can close a gap the mesh written had, so it counts only if that mesh was closed too.
fn closed(read: &FacetBody, written: &api::Mesh) -> bool {
    read.is_closed() && written.issues.is_empty()
}

fn mesh_check(m: &FacetBody, closed: bool) -> Value {
    json!({
        "ok": closed,
        "triangles": m.triangles().len(),
        "closed": closed,
        "message": match closed {
            true => "read back closed",
            false => "read back with gaps: some sides are not used once each way",
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_scene_bounds_use_the_script_tolerance_and_report_both_failures() {
        let failed = || api::ModelError::new(api::ErrorKind::Failed, "bounds", "missing surface");
        let mut warnings = Vec::new();
        let bytes = export_at_scene_or_script_chord(
            Err(failed()),
            |chord| {
                assert_eq!(chord, SCRIPT_CHORD_MM);
                Ok(vec![7])
            },
            &mut warnings,
        )
        .expect("script transfer");
        assert_eq!(bytes, vec![7]);
        assert!(warnings[0].contains("missing surface"));
        let error = export_at_scene_or_script_chord(
            Err(failed()),
            |_| {
                Err(api::ModelError::new(
                    api::ErrorKind::Failed,
                    "export",
                    "bad curve",
                ))
            },
            &mut Vec::new(),
        )
        .expect_err("both exports failed");
        assert!(error.message.contains("missing surface"));
        assert!(error.message.contains("bad curve"));
    }

    #[test]
    fn feature_mesh_errors_are_geometry_errors() {
        let error = FeatureLookupError::Mesh(golf::visibility::VisibilityError::Chord(0.));
        assert_eq!(feature_error_kind(&error), ErrorKind::Golf);
        assert_eq!(
            feature_error_kind(&FeatureLookupError::Malformed("bad".into())),
            ErrorKind::BadRequest
        );
    }
}
