/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The volume each part a build changed added and removed, for golf live's pages.
//!
//! When a page watches a build, golf live keeps a copy of each saved model as it was before the
//! build (`before/` in the live page's folder). For each part the build sends, and once the build
//! has saved its model for the parts it did not send, a child `golf` process compares the part with
//! the one of the same path in the old model, in the part's own coordinates:
//!
//! - same geometry at the same place: `same`; at another place: `moved`;
//! - changed geometry: `changed`, with a transfer of the kept, added and removed solids, from the
//!   exact Booleans (`pieces`) for parts of up to [`MESH_FACES`] faces, else, or when they fail,
//!   from Booleans of the meshes;
//! - a part the old model lacks: `new`; one the new model lacks: `removed`;
//! - anything else, a timeout included: `failed`, with the reason.
//!
//! Each outcome is a `part_change` record. golf live kills the child at the limits: a part may
//! take [`PART_LIMIT`], and a run's work may go on for [`RUN_LIMIT`] after the build ends.
//! A part sent before its assembly is placed into another is compared once it is placed, or with
//! the saved model when its build ends.
//! `golf page send` does the same work for the builds an artifact page has not seen.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::io::BufRead;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::Weak;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use golf::modelling_api as api;
use golf::spaces::rounding;
use golf::transfer::Definition;
use golf::transfer::PlacementRecord;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use super::MAX_HIDDEN_FACES;
use super::MAX_HIDDEN_SOLIDS;
use super::MAX_REASON;
use crate::project::Project;

/// The folder, in the live page's folder, of the saved models as they were before a watched build.
pub(crate) const BEFORE: &str = "before";
/// How long the exact Booleans of one part may take before the mesh Booleans take their place.
pub(crate) const EXACT_LIMIT: Duration = Duration::from_secs(5);
/// How long the work on one part may take in all.
pub(crate) const PART_LIMIT: Duration = Duration::from_secs(15);
/// How long a run's work may go on after the run ends.
pub(crate) const RUN_LIMIT: Duration = Duration::from_secs(30);
/// How long a job may read the saved models it compares before its first part starts.
pub(crate) const LOAD_LIMIT: Duration = Duration::from_secs(60);
/// How long a run's work waits for its next part before it takes the run as gone: a build process
/// that stops without ending its run leaves no other sign.
pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);
/// How long a process waits for the work it stopped to end and its children to be killed.
pub(crate) const STOP_WAIT: Duration = Duration::from_secs(2);
/// Parts with more faces are compared by their meshes only: the exact Booleans of two nearly equal
/// parts with thousands of faces take minutes.
pub(crate) const MESH_FACES: usize = 1000;
/// The largest change transfer sent to pages, as for a part's own transfer.
const MAX_CHANGE_BYTES: usize = 12 * 1024 * 1024;
/// How long the transfers of the parts a run sent stay after its work ends, for the pages to read.
/// The change transfers stay while a `part_changes` snapshot names them.
const KEEP_CHANGES: Duration = Duration::from_secs(120);
/// How old a copy of a saved model no run names must be before it is removed.
const ORPHAN_AGE: Duration = Duration::from_secs(60 * 60);
/// How old the list of the saved models a run began with must be before it is removed.
const RUN_FILE_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// How often a run's work looks at its queue and at its child's lines.
const POLL: Duration = Duration::from_millis(250);
/// The share of the larger part's volume, and the least volume in mm³, below which a piece of a
/// change is too small to show. A design value, not rounding: the pieces of the exact Booleans
/// must also make up each part within it.
const SMALL_SHARE: f64 = 1e-6;
const SMALL_VOLUME: f64 = 1e-3;
/// The share of a part's size within which a face's measured area and centre count as equal in
/// its signature. A design value: the same face built again measures far closer, and a pair that
/// falls either side of a step only costs the Booleans.
const SIGNATURE_SHARE: f64 = 1e-7;
/// The rounding terms each level of nesting adds to a placement: a matrix product sums four terms.
const PLACEMENT_TERMS: usize = 4;
/// The mesh settings of the change transfers: those of the parts' own transfers.
const CHORD: f64 = 0.1;
const ANGLE: f64 = 15.;
/// The colours of the solids in a change transfer.
const KEPT: api::Colour = colour(0.6, 0.64, 0.7);
const ADDED: api::Colour = colour(0.18, 0.72, 0.26);
const REMOVED: api::Colour = colour(0.86, 0.16, 0.14);

const fn colour(red: f32, green: f32, blue: f32) -> api::Colour {
    api::Colour {
        red,
        green,
        blue,
        alpha: None,
    }
}

/// Why a part could not be compared, or why its exact comparison gave way to the mesh one. Its
/// text is the `reason` or `fallback` of the record.
#[derive(Clone, Debug, thiserror::Error)]
enum Failure {
    #[error("the saved model before the run cannot be read: {0:#}")]
    OldModel(Arc<anyhow::Error>),
    #[error("the saved model cannot be read: {0:#}")]
    NewModel(Arc<anyhow::Error>),
    #[error("the part's transfer is not named by its SHA-256")]
    Unnamed,
    #[error("the part's transfer cannot be read: {0}")]
    Unread(Arc<io::Error>),
    #[error("the part's transfer cannot be read: {0}")]
    Unimported(Box<api::ModelError>),
    #[error("the part's transfer holds no part")]
    NoPart,
    #[error("the parts have more than {MESH_FACES} faces")]
    ManyFaces,
    #[error("the exact Booleans failed: {0}")]
    Exact(Box<api::ModelError>),
    #[error("the exact Booleans stopped with a panic")]
    Panicked,
    #[error("the exact Booleans took more than {0} s")]
    Slow(f64),
    #[error("the exact pieces cannot be read: {0}")]
    Pieces(Box<api::ModelError>),
    #[error("the {0} part's volume cannot be measured: {1}")]
    Volume(&'static str, Box<api::ModelError>),
    #[error("the exact pieces do not make up the {label} part ({total} of {volume} mm³)")]
    Unmade {
        label: &'static str,
        total: f64,
        volume: f64,
    },
    #[error("the mesh Booleans failed: {0}")]
    Mesh(Box<api::ModelError>),
    #[error("a region cannot be made a part: {0}")]
    Region(Box<api::ModelError>),
    #[error("{0}; {1}")]
    Both(Box<Failure>, Box<Failure>),
    #[error("the change cannot be written: {0}")]
    Unwritten(Box<api::ModelError>),
    #[error("the change cannot be saved: {0}")]
    Unsaved(Arc<io::Error>),
    #[error("the change's transfer is too large")]
    TooLarge,
    #[error("the change hides more than {MAX_HIDDEN_FACES} faces of {MAX_HIDDEN_SOLIDS} solids")]
    TooManyHidden,
}

/// `text` cut to at most `most` bytes, on a character boundary.
pub(crate) fn cut(mut text: String, most: usize) -> String {
    text.truncate(text.floor_char_boundary(most));
    text
}

// Copies of the saved models before a run.

fn before(project: &Project) -> PathBuf {
    project.out().join(BEFORE)
}

fn run_file(project: &Project, run: usize) -> PathBuf {
    before(project).join(format!("{run}.json"))
}

/// Keeps a copy of each configured model's saved model as it is now, for run `run` (its activity
/// id) to compare its parts with. A copy holds the model's manifest and a link to its
/// payload, so it costs little; models already copied are not copied again.
pub(crate) fn keep_models(project: &Project, run: usize) -> io::Result<()> {
    // Another thread's `prune` must not remove a copy this one names.
    static KEEPING: Mutex<()> = Mutex::new(());
    let _keeping = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
    let folder = before(project);
    fs::create_dir_all(&folder)?;
    prune(project);
    let mut kept = BTreeMap::new();
    for (name, saved) in crate::model_artifacts::model_folders(&project.root)? {
        match keep_model(&saved, &folder) {
            Ok(Some(fingerprint)) => {
                kept.insert(name, fingerprint);
            }
            Ok(None) => {}
            Err(error) => eprintln!("golf live: could not keep the saved model {name}: {error}"),
        }
    }
    write_atomic(&run_file(project, run), &serde_json::to_vec(&kept)?)
}

/// Copies the saved model in `saved` into `folder`, under its fingerprint; `None` where there is no
/// saved model, or its payload was not kept.
fn keep_model(saved: &Path, folder: &Path) -> io::Result<Option<String>> {
    // A build that publishes the model meanwhile waits until the payload is linked.
    let _read = match crate::model_artifacts::ReadLock::open(saved) {
        Ok(lock) => lock,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let manifest = match fs::read(saved.join("manifest.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let value: Value = serde_json::from_slice(&manifest)?;
    if value["build_record"]["retained"] == false {
        return Ok(None);
    }
    let (Some(fingerprint), Some(payload)) = (
        value["fingerprint"]
            .as_str()
            .filter(|s| crate::page::valid_sha(s)),
        value["payloads"]["python"]
            .as_str()
            .filter(|s| crate::page::valid_sha(s)),
    ) else {
        return Ok(None);
    };
    let copy = folder.join(fingerprint);
    if copy.is_dir() {
        // Touched, so that it counts as in use.
        let _ = fs::File::options()
            .write(true)
            .open(copy.join(".lock"))
            .and_then(|file| file.set_modified(std::time::SystemTime::now()));
        return Ok(Some(fingerprint.to_owned()));
    }
    let staged = folder.join(format!(".{fingerprint}.{}", std::process::id()));
    let _ = fs::remove_dir_all(&staged);
    fs::create_dir_all(staged.join("payloads"))?;
    let made = (|| {
        fs::write(staged.join("manifest.json"), &manifest)?;
        fs::write(staged.join(".lock"), b"")?;
        let name = format!("{payload}.pickle");
        let source = saved.join("payloads").join(&name);
        let target = staged.join("payloads").join(&name);
        // A link keeps the payload as it is when the build replaces the file.
        if fs::hard_link(&source, &target).is_err() {
            fs::copy(&source, &target)?;
        }
        fs::rename(&staged, &copy)
    })();
    if let Err(error) = made {
        let _ = fs::remove_dir_all(&staged);
        // Another run copied it first.
        if copy.is_dir() {
            return Ok(Some(fingerprint.to_owned()));
        }
        return Err(error);
    }
    Ok(Some(fingerprint.to_owned()))
}

/// The saved models run `run` began with, by name: each one's fingerprint.
pub(crate) fn kept_models(project: &Project, run: usize) -> Option<BTreeMap<String, String>> {
    serde_json::from_slice(&fs::read(run_file(project, run)).ok()?).ok()
}

/// Forgets the saved models run `run` began with.
pub(crate) fn forget_models(project: &Project, run: usize) {
    let _ = fs::remove_file(run_file(project, run));
}

/// Removes the copies of saved models no run names that are older than [`ORPHAN_AGE`], and the
/// lists of runs older than a day.
fn prune(project: &Project) {
    let folder = before(project);
    let Ok(entries) = fs::read_dir(&folder) else {
        return;
    };
    let old = |path: &Path, age: Duration| {
        fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|elapsed| elapsed > age)
    };
    let mut named = BTreeSet::new();
    let mut copies = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            if old(&path, RUN_FILE_AGE) {
                let _ = fs::remove_file(&path);
                continue;
            }
            if let Ok(models) = fs::read(&path).map_err(drop).and_then(|bytes| {
                serde_json::from_slice::<BTreeMap<String, String>>(&bytes).map_err(drop)
            }) {
                named.extend(models.into_values());
            }
        } else if path.is_dir() {
            copies.push(path);
        }
    }
    for copy in copies {
        let name = copy.file_name().map(|n| n.to_string_lossy().into_owned());
        if name.as_ref().is_some_and(|n| named.contains(n)) {
            continue;
        }
        if old(&copy.join(".lock"), ORPHAN_AGE)
            || name.as_ref().is_some_and(|n| n.starts_with('.')) && old(&copy, ORPHAN_AGE)
        {
            let _ = fs::remove_dir_all(&copy);
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let staged = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&staged, bytes)?;
    fs::rename(&staged, path)
}

// The child process.

/// What the child is given first: the project, the old saved model's copy, and where to write.
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Start {
    root: PathBuf,
    /// The copy of the saved model before the run.
    old: PathBuf,
    /// The folder the change transfers go in, which holds the parts' own transfers.
    parts: PathBuf,
    /// How long the exact Booleans of one part may take, in seconds.
    exact_seconds: f64,
}

/// One piece of work for the child.
#[derive(Deserialize, serde::Serialize, Clone, Debug)]
// Not `deny_unknown_fields`: with `flatten`, serde would refuse every field.
struct Job {
    id: u64,
    #[serde(flatten)]
    work: Work,
}

#[derive(Deserialize, serde::Serialize, Clone, Debug)]
#[serde(untagged)]
enum Work {
    /// A part a run sent: its path, its transfer in the parts folder and its location there.
    Sent {
        part: String,
        blob: String,
        location: [f64; 16],
    },
    /// Every part of a saved model but those in `skip`, against the old saved model, and the old
    /// saved model's parts the new one lacks.
    Rest {
        model: PathBuf,
        fingerprint: String,
        skip: BTreeSet<String>,
    },
}

/// `golf live diff-parts`: reads a [`Start`] line, then [`Job`] lines, from standard input, and
/// writes a line for each part it starts, each outcome, and the end of each job.
pub(crate) fn child() -> ExitCode {
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let start: Start = match lines.next().map(|line| {
        line.map_err(|e| e.to_string())
            .and_then(|l| serde_json::from_str(&l).map_err(|e| e.to_string()))
    }) {
        Some(Ok(start)) => start,
        Some(Err(error)) => {
            eprintln!("golf live diff-parts: {error}");
            return ExitCode::FAILURE;
        }
        None => return ExitCode::FAILURE,
    };
    let mut differ = Differ::new(start);
    for line in lines {
        let Ok(line) = line else { break };
        let job: Job = match serde_json::from_str(&line) {
            Ok(job) => job,
            Err(error) => {
                eprintln!("golf live diff-parts: {error}");
                return ExitCode::FAILURE;
            }
        };
        let id = job.id;
        differ.run(job, &mut |line| {
            let mut out = io::stdout().lock();
            let mut line = line;
            line["id"] = json!(id);
            writeln!(out, "{line}").and_then(|()| out.flush())
        });
        if differ.abandoned {
            // An exact comparison still runs on a thread: a new child does the rest.
            return ExitCode::SUCCESS;
        }
        if emit(id, json!({"done": true})).is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}

fn emit(id: u64, mut line: Value) -> io::Result<()> {
    line["id"] = json!(id);
    let mut out = io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush())
}

/// A part placed in a saved model: its path, its part and its location.
struct Placed {
    path: String,
    name: String,
    part: usize,
    matrix: [f64; 16],
}

/// The parts `model` places, with their paths: the names of the placements down to each part.
fn placed(model: &api::AssemblyModel) -> Vec<Placed> {
    fn walk(
        model: &api::AssemblyModel,
        placements: &[PlacementRecord],
        prefix: &[String],
        parent: &[f64; 16],
        depth: usize,
        out: &mut Vec<Placed>,
    ) {
        if depth > golf::transfer::AssemblyLayout::MAX_DEPTH {
            return;
        }
        for placement in placements {
            let own = match placement.target {
                Definition::Part(index) => model
                    .parts
                    .get(index)
                    .and_then(|part| part.name())
                    .unwrap_or("part")
                    .to_owned(),
                Definition::Assembly(index) => model
                    .layout
                    .assemblies
                    .get(index)
                    .map_or_else(|| "assembly".to_owned(), |a| a.name.clone()),
            };
            let name = placement.name.clone().unwrap_or(own);
            let matrix = multiply(parent, &transform(&placement.location));
            let mut path = prefix.to_vec();
            path.push(name.clone());
            match placement.target {
                Definition::Part(index) if index < model.parts.len() => out.push(Placed {
                    path: path.join("."),
                    name,
                    part: index,
                    matrix,
                }),
                Definition::Assembly(index) => {
                    if let Some(assembly) = model.layout.assemblies.get(index) {
                        walk(model, &assembly.children, &path, &matrix, depth + 1, out);
                    }
                }
                Definition::Part(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(model, &model.layout.roots, &[], &IDENTITY, 0, &mut out);
    out
}

/// The index in `items` of the part a record names: by its whole path, else by its name, else by
/// its last segment, else by a path that ends with the other, where one item matches.
fn find(items: &[Placed], part: &str) -> Option<usize> {
    if let Some(index) = items.iter().position(|item| item.path == part) {
        return Some(index);
    }
    if let Some(index) = items.iter().position(|item| item.name == part) {
        return Some(index);
    }
    let only = |hits: Vec<usize>| (hits.len() == 1).then(|| hits[0]);
    let last = part.rsplit('.').next().unwrap_or(part);
    only(
        items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.name == last)
            .map(|(i, _)| i)
            .collect(),
    )
    .or_else(|| {
        only(
            items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    part.ends_with(&format!(".{}", item.path))
                        || item.path.ends_with(&format!(".{part}"))
                })
                .map(|(i, _)| i)
                .collect(),
        )
    })
}

const IDENTITY: [f64; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

/// The 4x4 matrix, column by column, of a placement.
fn transform(location: &golf::transfer::geometry::Transform) -> [f64; 16] {
    let [x, y, z, w] = location.rotation;
    let [tx, ty, tz] = location.translation;
    [
        1. - 2. * (y * y + z * z),
        2. * (x * y + z * w),
        2. * (x * z - y * w),
        0.,
        2. * (x * y - z * w),
        1. - 2. * (x * x + z * z),
        2. * (y * z + x * w),
        0.,
        2. * (x * z + y * w),
        2. * (y * z - x * w),
        1. - 2. * (x * x + y * y),
        0.,
        tx,
        ty,
        tz,
        1.,
    ]
}

fn multiply(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.; 16];
    for column in 0..4 {
        for row in 0..4 {
            out[column * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[column * 4 + k]).sum();
        }
    }
    out
}

/// Whether a part a run sent at `path` is placed relative to an assembly that the old model, whose
/// parts are `placed`, places inside another: the old part's path ends with `path`. Such a part is
/// sent again once its assembly is placed; until then its location is in another frame.
fn unplaced(placed: &[Placed], path: &str) -> bool {
    find(placed, path).is_some_and(|index| {
        let old = &placed[index].path;
        old.len() > path.len() && old.ends_with(&format!(".{path}"))
    })
}

/// The point `p` placed by the matrix `m`.
fn place(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|row| m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row])
}

/// Whether a part whose box has the corners `corners` is at the same place under the locations
/// `a` and `b`, made by `levels` levels of nesting in all: each corner lands at the same point
/// within the rounding of the placements.
fn same_place(a: &[f64; 16], b: &[f64; 16], levels: usize, corners: &[[f64; 3]]) -> bool {
    let placed = corners
        .iter()
        .map(|&corner| (place(a, corner), place(b, corner)))
        .collect::<Vec<_>>();
    let size = placed
        .iter()
        .flat_map(|(p, q)| p.iter().chain(q))
        .chain(corners.iter().flatten())
        .fold(0., |size: f64, value| size.max(value.abs()));
    let bound = rounding::over(PLACEMENT_TERMS * levels, size);
    placed
        .iter()
        .all(|(p, q)| (0..3).all(|axis| (p[axis] - q[axis]).abs() <= bound))
}

/// The levels of nesting of the part at `path`.
fn levels(path: &str) -> usize {
    path.split('.').count()
}

/// The corners of `part`'s box, in its own coordinates; its origin alone where it has no box.
fn corners(part: &api::Part) -> Vec<[f64; 3]> {
    let Ok(bounds) = part.bounding_box() else {
        return vec![[0.; 3]];
    };
    let (lo, hi) = (bounds.min, bounds.max);
    (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            ]
        })
        .collect()
}

/// The volume below which a piece of a change between parts of up to `volume` is too small.
fn small(volume: f64) -> f64 {
    (volume.abs() * SMALL_SHARE).max(SMALL_VOLUME)
}

/// What a comparison of a part with its old self found, for every place it is at.
#[derive(Clone)]
struct Outcome {
    change: &'static str,
    fields: Value,
}

impl Outcome {
    /// A `failed` outcome, its reason cut to what a record holds.
    fn failed(reason: impl std::fmt::Display) -> Self {
        Self {
            change: "failed",
            fields: json!({"reason": cut(reason.to_string(), MAX_REASON)}),
        }
    }
}

struct Differ {
    start: Start,
    /// The old saved model and its placed parts, read at the first job.
    old: Option<Result<(api::AssemblyModel, Vec<Placed>), Failure>>,
    /// The parts' own transfers read, by SHA-256.
    sent: HashMap<String, Result<Arc<api::Part>, Failure>>,
    /// The outcome of each pair of old part and new geometry compared.
    done: HashMap<(Option<usize>, String), Outcome>,
    /// Whether an exact comparison that ran too long still runs on a thread.
    abandoned: bool,
}

impl Differ {
    fn new(start: Start) -> Self {
        Self {
            start,
            old: None,
            sent: HashMap::new(),
            done: HashMap::new(),
            abandoned: false,
        }
    }

    fn old(&mut self) -> Result<&(api::AssemblyModel, Vec<Placed>), Failure> {
        let root = &self.start.root;
        let folder = &self.start.old;
        self.old
            .get_or_insert_with(|| {
                let saved = crate::model_artifacts::SavedModel::read(root, Some(folder))
                    .map_err(|e| Failure::OldModel(Arc::new(e)))?;
                let placed = placed(&saved.group);
                Ok((saved.group, placed))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn run(&mut self, job: Job, out: &mut dyn FnMut(Value) -> io::Result<()>) {
        match job.work {
            Work::Sent {
                part,
                blob,
                location,
            } => {
                if self.unplaced(&part) {
                    return;
                }
                let new = self.sent_part(&blob);
                let outcome = match new {
                    Err(reason) => Outcome::failed(reason),
                    Ok(new) => self.part(&part, Some(&location), &new, &blob, out),
                };
                let _ = out(outcome.line(&part, &location, &blob));
            }
            Work::Rest {
                model,
                fingerprint,
                skip,
            } => self.rest(&model, &fingerprint, &skip, out),
        }
    }

    fn unplaced(&mut self, path: &str) -> bool {
        self.old().is_ok_and(|(_, placed)| unplaced(placed, path))
    }

    fn sent_part(&mut self, blob: &str) -> Result<Arc<api::Part>, Failure> {
        let parts = &self.start.parts;
        self.sent
            .entry(blob.to_owned())
            .or_insert_with(|| {
                if !crate::page::valid_sha(blob) {
                    return Err(Failure::Unnamed);
                }
                let bytes = fs::read(parts.join(blob)).map_err(|e| Failure::Unread(Arc::new(e)))?;
                let read =
                    api::import_transfer(&bytes).map_err(|e| Failure::Unimported(Box::new(e)))?;
                read.parts.into_iter().next().ok_or(Failure::NoPart)
            })
            .clone()
    }

    /// Compares the new part at `path`, at `location` where it is known, with the old part of that
    /// path.
    fn part(
        &mut self,
        path: &str,
        location: Option<&[f64; 16]>,
        new: &Arc<api::Part>,
        key: &str,
        out: &mut dyn FnMut(Value) -> io::Result<()>,
    ) -> Outcome {
        let (old, old_location) = match self.old() {
            Err(reason) => return Outcome::failed(reason),
            Ok((model, placed)) => match find(placed, path) {
                None => (None, None),
                Some(index) => (
                    Some((placed[index].part, model.parts[placed[index].part].clone())),
                    Some((placed[index].matrix, levels(&placed[index].path))),
                ),
            },
        };
        let cache = (old.as_ref().map(|(index, _)| *index), key.to_owned());
        let mut outcome = match self.done.get(&cache) {
            Some(outcome) => outcome.clone(),
            None => {
                let _ = out(json!({"start": path}));
                let outcome = match &old {
                    None => self.whole(new, "added", ADDED, None),
                    Some((_, old)) => self.compare(old, new),
                };
                self.done.insert(cache, outcome.clone());
                outcome
            }
        };
        // A part whose geometry is the same is `moved` where it is now at another place, and a
        // changed one names the old place too.
        if let (Some((old_location, old_levels)), Some(location)) = (old_location, location)
            && !same_place(
                &old_location,
                location,
                old_levels + levels(path),
                &corners(new),
            )
        {
            match outcome.change {
                "same" => {
                    if let Some((_, old)) = &old {
                        let mut moved = self.whole(old, "kept", KEPT, None);
                        if moved.change != "failed" {
                            moved.change = "moved";
                        }
                        outcome = moved;
                    }
                    outcome.fields["old_location"] = json!(old_location);
                }
                "changed" => outcome.fields["old_location"] = json!(old_location),
                _ => {}
            }
        }
        outcome
    }

    /// Every part of the saved model in `folder` but those in `skip`, and the old parts it lacks.
    fn rest(
        &mut self,
        folder: &Path,
        fingerprint: &str,
        skip: &BTreeSet<String>,
        out: &mut dyn FnMut(Value) -> io::Result<()>,
    ) {
        let saved = match crate::model_artifacts::SavedModel::read(&self.start.root, Some(folder)) {
            Ok(saved) if saved.fingerprint == fingerprint => saved,
            // The model was built again since: a later run compares it.
            Ok(_) => return,
            Err(error) => {
                // Each old part not compared yet gets the reason.
                let failed = Outcome::failed(Failure::NewModel(Arc::new(error)));
                let left = match self.old() {
                    Ok((_, old)) => old
                        .iter()
                        .filter(|item| !skip.contains(&item.path))
                        .map(|item| (item.path.clone(), item.matrix))
                        .collect(),
                    Err(_) => Vec::new(),
                };
                for (path, matrix) in left {
                    if out(failed.line(&path, &matrix, "")).is_err() {
                        return;
                    }
                }
                return;
            }
        };
        let new_placed = placed(&saved.group);
        let mut matched = BTreeSet::new();
        for item in &new_placed {
            if let Ok((_, old)) = self.old()
                && let Some(index) = find(old, &item.path)
            {
                matched.insert(old[index].path.clone());
            }
            if skip.contains(&item.path) {
                continue;
            }
            let new = saved.group.parts[item.part].clone();
            let key = format!("{fingerprint}#{}", item.part);
            let outcome = self.part(&item.path, Some(&item.matrix), &new, &key, out);
            // A part that is the same gets no record; the parent still learns it is done.
            let line = match outcome.change {
                "same" => json!({"same": item.path}),
                _ => outcome.line(&item.path, &item.matrix, ""),
            };
            if out(line).is_err() || self.abandoned {
                return;
            }
        }
        let gone = match self.old() {
            Ok((model, old)) => old
                .iter()
                .filter(|item| !matched.contains(&item.path) && !skip.contains(&item.path))
                .map(|item| {
                    (
                        item.path.clone(),
                        item.matrix,
                        model.parts[item.part].clone(),
                    )
                })
                .collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        for (path, matrix, part) in gone {
            let _ = out(json!({"start": path}));
            let mut outcome = self.whole(&part, "removed", REMOVED, None);
            if outcome.change != "failed" {
                outcome.change = "removed";
            }
            if out(outcome.line(&path, &matrix, "")).is_err() {
                return;
            }
        }
    }

    /// A change transfer of `part` alone as the solid `role`, as a `new` outcome.
    fn whole(
        &self,
        part: &Arc<api::Part>,
        role: &str,
        colour: api::Colour,
        hidden: Option<Value>,
    ) -> Outcome {
        let members = vec![(format!("{role}[0]"), (**part).snapshot(), colour)];
        match self.write(members) {
            Ok((blob, bytes)) => Outcome {
                change: "new",
                fields: json!({"blob": blob, "bytes": bytes, "hidden": hidden.unwrap_or_else(|| json!({}))}),
            },
            Err(reason) => Outcome::failed(reason),
        }
    }

    /// Compares two parts: `same`, or `changed` with the change transfer, or `failed`.
    fn compare(&mut self, old: &Arc<api::Part>, new: &Arc<api::Part>) -> Outcome {
        if signature(old).is_some_and(|sign| Some(sign) == signature(new)) {
            return Outcome {
                change: "same",
                fields: json!({}),
            };
        }
        let faces = old.num_faces().max(new.num_faces());
        let mut reason = None;
        let exact = if faces > MESH_FACES {
            reason = Some(Failure::ManyFaces);
            None
        } else {
            match self.exact(old, new) {
                Ok(change) => Some(change),
                Err(why) => {
                    reason = Some(why);
                    None
                }
            }
        };
        let change = match exact {
            Some(change) => change,
            None => match mesh(old, new) {
                Ok(change) => change,
                Err(why) => {
                    return Outcome::failed(match reason {
                        Some(first) => Failure::Both(Box::new(first), Box::new(why)),
                        None => why,
                    });
                }
            },
        };
        let Change {
            method,
            solids,
            hidden,
            ignored,
        } = change;
        let floor = small(old.volume().unwrap_or(0.).max(new.volume().unwrap_or(0.)));
        let mut kept = Vec::new();
        let mut dropped = ignored;
        let mut added = 0.;
        let mut removed = 0.;
        for solid in solids {
            if solid.role != "kept" && solid.volume < floor {
                dropped += 1;
                continue;
            }
            match solid.role {
                "added" => added += solid.volume,
                "removed" => removed += solid.volume,
                _ => {}
            }
            kept.push(solid);
        }
        if kept.iter().all(|solid| solid.role == "kept") {
            return Outcome {
                change: "same",
                fields: json!({"ignored": dropped}),
            };
        }
        if hidden.len() > MAX_HIDDEN_FACES {
            return Outcome::failed(Failure::TooManyHidden);
        }
        let mut counts = BTreeMap::<&str, usize>::new();
        let mut members = Vec::new();
        let mut hidden_by_name = serde_json::Map::new();
        for solid in kept {
            let index = counts.entry(solid.role).or_default();
            let name = format!("{}[{index}]", solid.role);
            *index += 1;
            let ids = solid
                .faces
                .iter()
                .filter(|id| hidden.contains(*id))
                .cloned()
                .collect::<Vec<_>>();
            if !ids.is_empty() {
                hidden_by_name.insert(name.clone(), json!(ids));
            }
            let colour = match solid.role {
                "added" => ADDED,
                "removed" => REMOVED,
                _ => KEPT,
            };
            members.push((name, solid.part, colour));
        }
        if hidden_by_name.len() > MAX_HIDDEN_SOLIDS {
            return Outcome::failed(Failure::TooManyHidden);
        }
        match self.write(members) {
            Ok((blob, bytes)) => {
                let mut fields = json!({"blob": blob, "bytes": bytes, "method": method,
                    "added_mm3": round(added), "removed_mm3": round(removed), "ignored": dropped,
                    "hidden": hidden_by_name});
                if let Some(reason) = reason {
                    fields["fallback"] = json!(cut(reason.to_string(), MAX_REASON));
                }
                Outcome {
                    change: "changed",
                    fields,
                }
            }
            Err(reason) => Outcome::failed(reason),
        }
    }

    /// The exact pieces of the two parts, on a thread given [`Start::exact_seconds`]. Past it, the
    /// thread is left to run and this child ends after the part.
    fn exact(&mut self, old: &Arc<api::Part>, new: &Arc<api::Part>) -> Result<Change, Failure> {
        let (send, receive) = mpsc::channel();
        let (old, new) = (old.clone(), new.clone());
        std::thread::spawn(move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exact(&old, &new)))
                .unwrap_or(Err(Failure::Panicked));
            let _ = send.send(made);
        });
        let limit = Duration::from_secs_f64(self.start.exact_seconds.max(0.));
        match receive.recv_timeout(limit) {
            Ok(made) => made,
            Err(_) => {
                self.abandoned = true;
                Err(Failure::Slow(self.start.exact_seconds))
            }
        }
    }

    /// Writes a change transfer of `members` (name, part, colour) into the parts folder, keeping
    /// each entity's id; gives its SHA-256 and size.
    fn write(
        &self,
        members: Vec<(String, api::Part, api::Colour)>,
    ) -> Result<(String, usize), Failure> {
        let group = api::Group {
            name: "change".to_owned(),
            members: members
                .into_iter()
                .map(|(name, part, colour)| api::Member::Shown {
                    part: Arc::new(part),
                    name,
                    colour: Some(colour),
                })
                .collect(),
        };
        let bytes = api::export_transfer_snapshot(&group, CHORD, ANGLE)
            .map_err(|e| Failure::Unwritten(Box::new(e)))?;
        if bytes.len() > MAX_CHANGE_BYTES {
            return Err(Failure::TooLarge);
        }
        let blob = super::site_push::sha256_hex(&bytes);
        let path = self.start.parts.join(&blob);
        if !fs::metadata(&path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
            fs::create_dir_all(&self.start.parts)
                .and_then(|()| write_atomic(&path, &bytes))
                .map_err(|e| Failure::Unsaved(Arc::new(e)))?;
        }
        Ok((blob, bytes.len()))
    }
}

impl Outcome {
    /// The line for the part at `path`, at `location`, compared from the transfer `of`.
    fn line(&self, path: &str, location: &[f64; 16], of: &str) -> Value {
        let mut line = self.fields.clone();
        line["part"] = json!(path);
        line["change"] = json!(self.change);
        line["location"] = json!(location);
        if !of.is_empty() {
            line["of"] = json!(of);
        }
        line
    }
}

fn round(value: f64) -> f64 {
    (value * 1000.).round() / 1000.
}

/// A part's faces, each as its area and centre rounded to steps of [`SIGNATURE_SHARE`] of the
/// part's size, in order, with its counts of edges and vertices: equal for equal geometry. `None`
/// where a face cannot be measured.
fn signature(part: &api::Part) -> Option<Vec<[i64; 4]>> {
    let size = corners(part)
        .iter()
        .flatten()
        .fold(0., |size: f64, value| size.max(value.abs()));
    // A part with no extent has nothing to measure.
    if size == 0. {
        return None;
    }
    let length = size * SIGNATURE_SHARE;
    let area = size * size * SIGNATURE_SHARE;
    let step = |value: f64, size: f64| (value / size).round() as i64;
    let mut faces = part
        .faces()
        .into_iter()
        .map(|face| {
            let face_area = face.area(part).ok()?;
            let centre = face.centre(part).ok()?;
            Some([
                step(face_area, area),
                step(centre.x, length),
                step(centre.y, length),
                step(centre.z, length),
            ])
        })
        .collect::<Option<Vec<_>>>()?;
    faces.sort_unstable();
    faces.push([
        part.num_edges() as i64,
        part.num_vertices() as i64,
        part.bodies().len() as i64,
        0,
    ]);
    Some(faces)
}

/// One solid of a change: its role, part, volume and face ids.
struct Solid {
    role: &'static str,
    part: api::Part,
    volume: f64,
    faces: Vec<String>,
}

/// The solids of a change and the ids of their faces not to draw: those inside what is drawn, or
/// that lie on a drawn face.
struct Change {
    method: &'static str,
    solids: Vec<Solid>,
    hidden: BTreeSet<String>,
    ignored: usize,
}

/// Which faces of two solids that lie on each other are not drawn: between kept and added
/// material both are inside the new part; a removed face lies on the face drawn in its place.
fn hide_shared(a: &str, b: &str) -> (bool, bool) {
    match (a, b) {
        ("kept", "added") | ("added", "kept") => (true, true),
        ("removed", _) => (true, false),
        (_, "removed") => (false, true),
        _ => (false, false),
    }
}

/// The exact pieces: old less new removed, what both hold kept, new less old added.
fn exact(old: &api::Part, new: &api::Part) -> Result<Change, Failure> {
    let pieces = old.pieces(new).map_err(|e| Failure::Exact(Box::new(e)))?;
    let solids = pieces
        .part
        .solids()
        .map_err(|e| Failure::Pieces(Box::new(e)))?;
    let mut out = Vec::new();
    let mut roles = HashMap::new();
    for solid in solids {
        let Some(body) = solid
            .bodies()
            .first()
            .map(api::ModellingBody::debug_record_key)
        else {
            continue;
        };
        let Some(piece) = pieces
            .pieces
            .iter()
            .find(|piece| piece.body.debug_record_key() == body)
        else {
            continue;
        };
        let role = match (piece.in_target, piece.in_tool) {
            (true, true) => "kept",
            (true, false) => "removed",
            (false, true) => "added",
            (false, false) => continue,
        };
        let volume = solid
            .volume()
            .map_err(|e| Failure::Volume("piece", Box::new(e)))?;
        let faces = solid
            .faces()
            .into_iter()
            .map(|face| face.debug_record_key().to_string())
            .collect::<Vec<_>>();
        for face in &faces {
            roles.insert(face.clone(), role);
        }
        out.push(Solid {
            role,
            part: solid,
            volume,
            faces,
        });
    }
    // The pieces must make up both parts, as `Part::diff` checks its exact regions.
    let sum = |a: &str, b: &str| -> f64 {
        out.iter()
            .filter(|s| s.role == a || s.role == b)
            .map(|s| s.volume)
            .sum()
    };
    for (label, part, total) in [
        ("old", old, sum("kept", "removed")),
        ("new", new, sum("kept", "added")),
    ] {
        let volume = part
            .volume()
            .map_err(|e| Failure::Volume(label, Box::new(e)))?;
        if (volume - total).abs() > small(volume) {
            return Err(Failure::Unmade {
                label,
                total,
                volume,
            });
        }
    }
    let mut hidden = BTreeSet::new();
    for pair in &pieces.shared {
        let (a, b) = (
            pair.a.debug_record_key().to_string(),
            pair.b.debug_record_key().to_string(),
        );
        let (Some(role_a), Some(role_b)) = (roles.get(&a), roles.get(&b)) else {
            continue;
        };
        let (hide_a, hide_b) = hide_shared(role_a, role_b);
        if hide_a {
            hidden.insert(a);
        }
        if hide_b {
            hidden.insert(b);
        }
    }
    Ok(Change {
        method: "exact",
        solids: out,
        hidden,
        ignored: 0,
    })
}

/// The regions of the Booleans of the parts' meshes. A region's face is not drawn where it lies on
/// a face of the other side's part, as [`hide_shared`] says.
fn mesh(old: &api::Part, new: &api::Part) -> Result<Change, Failure> {
    let options = api::DiffOptions {
        method: api::DiffMethod::Mesh,
        ..api::DiffOptions::default()
    };
    let diff = old
        .diff(new, &options)
        .map_err(|e| Failure::Mesh(Box::new(e)))?;
    let mut solids = Vec::new();
    let mut hidden = BTreeSet::new();
    for (role, regions) in [
        ("kept", &diff.common),
        ("added", &diff.added),
        ("removed", &diff.removed),
    ] {
        for region in regions {
            // The part and its faces' sources come together, as the sources name the part's
            // faces. Where they are not known, the part is drawn with every face.
            let (part, sources) = match region.part_with_sources() {
                Ok(made) => made,
                Err(_) => (
                    region.part().map_err(|e| Failure::Region(Box::new(e)))?,
                    Vec::new(),
                ),
            };
            for face in sources {
                let [on_old, on_new] = &face.sources;
                let hide = match role {
                    "kept" => on_new.is_empty() && !on_old.is_empty(),
                    "added" => !on_old.is_empty(),
                    _ => !on_new.is_empty(),
                };
                if hide {
                    hidden.insert(face.face.debug_record_key().to_string());
                }
            }
            let faces = part
                .faces()
                .into_iter()
                .map(|face| face.debug_record_key().to_string())
                .collect();
            solids.push(Solid {
                role,
                part,
                volume: region.volume,
                faces,
            });
        }
    }
    Ok(Change {
        method: "mesh",
        solids,
        hidden,
        ignored: diff.ignored,
    })
}

/// Compares the parts of the builds that ran with no page server and kept the saved models before
/// them (for an artifact page), and records each change in the live page's log, for `golf page
/// send` to deliver. Where a page server runs, it compares them itself.
pub(crate) fn compare_for_send(project: &Project) -> io::Result<()> {
    if !before(project).is_dir() {
        return Ok(());
    }
    let Ok(_lock) = super::http::lock_for_start(&project.out()) else {
        return Ok(());
    };
    let read = super::headless::records_after(&project.root, 0)?;
    let mut runs = Vec::new();
    for record in read
        .records
        .iter()
        .filter(|r| r["type"] == "activity_finished")
    {
        let data = &record["data"];
        let item = &data["activity"];
        if item["tool"] != "build" || item["error"] == true {
            continue;
        }
        let Some(run) = item["id"].as_u64().map(|id| id as usize) else {
            continue;
        };
        let result = &item["result"];
        if let (Some(target), Some(fingerprint)) =
            (result["artifact"].as_str(), result["fingerprint"].as_str())
            && kept_models(project, run).is_some()
        {
            runs.push((run, target.to_owned(), fingerprint.to_owned()));
        }
    }
    if runs.is_empty() {
        return Ok(());
    }
    compare_runs(&super::Live::new(project.clone()), &runs)
}

/// Compares the parts of `runs` (each run's activity id, its target and the fingerprint it saved)
/// on `live`, within the limits of its comparisons.
fn compare_runs(live: &Arc<super::Live>, runs: &[(usize, String, String)]) -> io::Result<()> {
    live.load_log()?;
    live.compare_parts();
    for (run, target, fingerprint) in runs {
        live.diffs.ended(*run, Some((target, fingerprint)), false);
    }
    let limits = live.diffs.limits;
    live.diffs.wait(limits.run + limits.part);
    // The children of work past its time are killed before this process ends.
    live.diffs.stop();
    live.diffs.wait(STOP_WAIT);
    Ok(())
}

// The server's side.

/// The limits of a run's work. Tests make them short.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub exact: Duration,
    pub part: Duration,
    pub run: Duration,
    pub load: Duration,
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            exact: EXACT_LIMIT,
            part: PART_LIMIT,
            run: RUN_LIMIT,
            load: LOAD_LIMIT,
            idle: IDLE_LIMIT,
        }
    }
}

/// Where the outcomes go: the run (its activity id), the target and the record's data.
pub(crate) type Sink = Arc<dyn Fn(usize, &str, Value) + Send + Sync>;

/// The work of each run (its activity id) on each target.
type Units = BTreeMap<(usize, String), Arc<Unit>>;

/// The comparisons of the parts of watched runs, each run and target on a thread of its own with
/// one child process at a time.
pub(crate) struct Diffs {
    project: Project,
    program: Vec<OsString>,
    limits: Limits,
    sink: Mutex<Option<Sink>>,
    units: Mutex<Units>,
    /// When the work of each run ended, for keeping its transfers a while.
    ended: Mutex<BTreeMap<usize, Instant>>,
    /// Told when a unit's work ends.
    idle: Condvar,
}

/// The work of one run on one target.
struct Unit {
    old: PathBuf,
    queue: Mutex<Queue>,
    wake: Condvar,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Work>,
    /// The parts with an outcome already, so the end of the run does not compare them again.
    done: BTreeSet<String>,
    /// When the run ended; its work may go on for [`Limits::run`] after.
    ended: Option<Instant>,
    /// The run failed or another took its place: its work stops.
    cancelled: bool,
    /// Whether the unit's thread runs.
    running: bool,
}

impl Diffs {
    pub(crate) fn new(project: Project) -> Self {
        let program = std::env::current_exe()
            .map(|exe| vec![exe.into_os_string(), "live".into(), "diff-parts".into()])
            .unwrap_or_default();
        Self::with(project, program, Limits::default())
    }

    pub(crate) fn with(project: Project, program: Vec<OsString>, limits: Limits) -> Self {
        Self {
            project,
            program,
            limits,
            sink: Mutex::new(None),
            units: Mutex::new(BTreeMap::new()),
            ended: Mutex::new(BTreeMap::new()),
            idle: Condvar::new(),
        }
    }

    /// Sets where the outcomes go. Until then nothing is compared, and the kept models stay for
    /// the process that compares them (the server, or `golf page send`).
    pub(crate) fn connect(&self, sink: Sink) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }

    fn connected(&self) -> bool {
        self.sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    fn units(&self) -> std::sync::MutexGuard<'_, Units> {
        self.units.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The unit of `run` and `target`, made if the run kept the target's saved model and no newer
    /// run of the target has work.
    fn unit(self: &Arc<Self>, run: usize, target: &str) -> Option<Arc<Unit>> {
        let key = (run, target.to_owned());
        if let Some(unit) = self.units().get(&key) {
            return Some(unit.clone());
        }
        let fingerprint = kept_models(&self.project, run)?.remove(target)?;
        let mut units = self.units();
        // Another request may have made it meanwhile.
        if let Some(unit) = units.get(&key) {
            return Some(unit.clone());
        }
        // A newer run of the target takes the place of an older one's work.
        if units
            .keys()
            .any(|(other, name)| name == target && *other > run)
        {
            return None;
        }
        let unit = Arc::new(Unit {
            old: before(&self.project).join(fingerprint),
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
        });
        for ((other, name), older) in units.iter() {
            if name == target && *other < run {
                older.cancel();
            }
        }
        units.insert(key, unit.clone());
        Some(unit)
    }

    /// Compares a part run `run` sent with its old self. A part sent again at the longer path
    /// its assembly gives it `replaces` the one at the shorter path, which is not compared.
    pub(crate) fn sent(
        self: &Arc<Self>,
        run: usize,
        target: &str,
        part: &str,
        blob: &str,
        location: [f64; 16],
        replaces: Option<&str>,
    ) {
        if !self.connected() {
            return;
        }
        let Some(unit) = self.unit(run, target) else {
            return;
        };
        {
            let mut queue = unit.lock();
            if queue.cancelled || queue.ended.is_some() {
                return;
            }
            if let Some(replaced) = replaces {
                queue.jobs.retain(
                    |job| !matches!(job, Work::Sent { part, .. } if part.as_str() == replaced),
                );
            }
            queue.jobs.push_back(Work::Sent {
                part: part.to_owned(),
                blob: blob.to_owned(),
                location,
            });
        }
        self.start(run, target, &unit);
    }

    /// Run `run` ended. Where it saved `target`'s model, with `fingerprint`, the parts it did not
    /// send are compared too; a run that failed stops its work.
    pub(crate) fn ended(self: &Arc<Self>, run: usize, saved: Option<(&str, &str)>, failed: bool) {
        if !self.connected() {
            return;
        }
        let now = Instant::now();
        let kept = kept_models(&self.project, run).unwrap_or_default();
        let rest = saved.filter(|_| !failed).and_then(|(target, fingerprint)| {
            // A model the run saved as it was has nothing to compare.
            if kept.get(target).is_some_and(|old| old == fingerprint) {
                return None;
            }
            let folder =
                crate::model_artifacts::model_folder(&self.project.root, Some(Path::new(target)))
                    .ok()?;
            self.unit(run, target)?;
            Some((target, fingerprint, folder))
        });
        let units = self
            .units()
            .iter()
            .filter(|((other, _), _)| *other == run)
            .map(|((_, target), unit)| (target.clone(), unit.clone()))
            .collect::<Vec<_>>();
        for (target, unit) in &units {
            let mut queue = unit.lock();
            queue.ended = Some(now);
            if failed {
                queue.cancelled = true;
            }
            // Queued with the end, so the unit's thread cannot end before it.
            if let Some((_, fingerprint, folder)) = rest.as_ref().filter(|rest| rest.0 == target) {
                // Its `skip` gets the parts with an outcome when it starts.
                queue.jobs.push_back(Work::Rest {
                    model: folder.clone(),
                    fingerprint: (*fingerprint).to_owned(),
                    skip: BTreeSet::new(),
                });
            }
            unit.wake.notify_all();
        }
        if let Some((target, unit)) =
            rest.and_then(|(target, ..)| units.iter().find(|(name, _)| name == target))
        {
            self.start(run, target, unit);
        }
        if self.units().keys().all(|(other, _)| *other != run) {
            forget_models(&self.project, run);
        }
    }

    /// Whether the transfers of run `run` must stay: its work goes on, or ended a short while ago.
    pub(crate) fn holds(&self, run: usize) -> bool {
        self.units().keys().any(|(other, _)| *other == run)
            || self
                .ended
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&run)
                .is_some_and(|at| at.elapsed() < KEEP_CHANGES)
    }

    /// Stops every run's work. Each unit's thread kills its child within [`POLL`]; wait for them
    /// with [`Diffs::wait`].
    pub(crate) fn stop(&self) {
        for unit in self.units().values() {
            unit.cancel();
        }
    }

    fn start(self: &Arc<Self>, run: usize, target: &str, unit: &Arc<Unit>) {
        {
            let mut queue = unit.lock();
            if queue.running {
                unit.wake.notify_all();
                return;
            }
            queue.running = true;
        }
        let me = Arc::downgrade(self);
        let spawned = std::thread::Builder::new()
            .name("golf part diffs".into())
            .spawn({
                let unit = unit.clone();
                let target = target.to_owned();
                move || work(&me, run, &target, &unit)
            });
        if let Err(error) = spawned {
            eprintln!("golf live: could not start comparing parts: {error}");
            unit.lock().running = false;
            self.finish(run, target);
        }
    }

    /// Gives the outcome `data` of a part of `unit` to the sink.
    fn emit(&self, run: usize, target: &str, unit: &Unit, data: Value) {
        if let Some(part) = data["part"].as_str() {
            unit.lock().done.insert(part.to_owned());
        }
        let sink = self.sink.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(sink) = sink {
            sink(run, target, data);
        }
    }

    /// Waits until no run's work goes on, at most `most`.
    pub(crate) fn wait(&self, most: Duration) {
        let until = Instant::now() + most;
        let mut units = self.units();
        while !units.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            units = self
                .idle
                .wait_timeout(units, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn finish(&self, run: usize, target: &str) {
        let mut units = self.units();
        units.remove(&(run, target.to_owned()));
        let last = units.keys().all(|(other, _)| *other != run);
        // Recorded while the units are still locked, so `holds` never sees the run with neither
        // work nor an end.
        if last {
            let mut ended = self.ended.lock().unwrap_or_else(|e| e.into_inner());
            ended.retain(|_, at| at.elapsed() < KEEP_CHANGES);
            ended.insert(run, Instant::now());
        }
        self.idle.notify_all();
        drop(units);
        if last {
            forget_models(&self.project, run);
        }
    }
}

impl Unit {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cancel(&self) {
        let mut queue = self.lock();
        // The unit's thread sees it within a quarter of a second and stops its child.
        queue.cancelled = true;
        self.wake.notify_all();
    }
}

/// A running child: its process, its input and the lines it writes.
struct Child {
    process: std::process::Child,
    input: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// How a job ended.
enum Ended {
    /// It finished, or its run's work stops; the child goes on.
    Done,
    /// The child ended or was stopped. A rest job's parts left are given to a new child.
    ChildGone(Option<Work>),
}

/// The thread of one run's work on one target: one job at a time, one child at a time.
fn work(diffs: &Weak<Diffs>, run: usize, target: &str, unit: &Arc<Unit>) {
    let mut child: Option<Child> = None;
    let mut retry: Option<Work> = None;
    loop {
        let Some(diffs) = diffs.upgrade() else {
            return;
        };
        let limits = diffs.limits;
        // The next job, or the end once the run ended with none left, or once it sent no part for
        // the idle limit.
        let waiting = Instant::now();
        let job = {
            let mut queue = unit.lock();
            loop {
                if queue.cancelled {
                    break None;
                }
                if let Some(mut job) = retry.take().or_else(|| queue.jobs.pop_front()) {
                    if let Work::Rest { skip, .. } = &mut job {
                        skip.extend(queue.done.iter().cloned());
                    }
                    break Some(job);
                }
                if queue.ended.is_some() {
                    break None;
                }
                if waiting.elapsed() >= limits.idle {
                    // Later parts of the run are not compared.
                    queue.cancelled = true;
                    break None;
                }
                queue = unit
                    .wake
                    .wait_timeout(queue, POLL)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        let Some(job) = job else {
            unit.lock().running = false;
            drop(child.take());
            diffs.finish(run, target);
            return;
        };
        // Past the run's limit, the parts left are not compared.
        let deadline = unit.lock().ended.map(|ended| ended + limits.run);
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            if let Work::Sent {
                part,
                blob,
                location,
            } = &job
            {
                let data = Outcome::failed(format!(
                    "timeout: the run's comparisons took more than {} s after it ended",
                    limits.run.as_secs()
                ))
                .line(part, location, blob);
                diffs.emit(run, target, unit, data);
            }
            continue;
        }
        if child.is_none() {
            match spawn(&diffs, unit, limits) {
                Ok(started) => child = Some(started),
                Err(error) => {
                    if let Work::Sent {
                        part,
                        blob,
                        location,
                    } = &job
                    {
                        let data =
                            Outcome::failed(format!("the comparison could not start: {error}"))
                                .line(part, location, blob);
                        diffs.emit(run, target, unit, data);
                    }
                    continue;
                }
            }
        }
        let Some(running) = child.as_mut() else {
            continue;
        };
        if let Ended::ChildGone(again) = one(&diffs, run, target, unit, running, job, limits) {
            child = None;
            retry = again;
        }
    }
}

fn spawn(diffs: &Diffs, unit: &Unit, limits: Limits) -> io::Result<Child> {
    let (program, args) = diffs
        .program
        .split_first()
        .ok_or_else(|| io::Error::other("no golf program to compare parts with"))?;
    let mut process = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut input = process
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("no input"))?;
    let output = process
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no output"))?;
    let start = Start {
        root: diffs.project.root.clone(),
        old: unit.old.clone(),
        parts: diffs.project.out().join(super::PARTS),
        exact_seconds: limits.exact.as_secs_f64(),
    };
    writeln!(input, "{}", serde_json::to_string(&start)?)?;
    let (send, lines) = mpsc::channel();
    std::thread::Builder::new()
        .name("golf part diff output".into())
        .spawn(move || {
            for line in io::BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if send.send(line).is_err() {
                    break;
                }
            }
        })?;
    Ok(Child {
        process,
        input,
        lines,
    })
}

/// Runs one job on `child`, giving each outcome to the sink, within the limits.
fn one(
    diffs: &Diffs,
    run: usize,
    target: &str,
    unit: &Unit,
    child: &mut Child,
    work: Work,
    limits: Limits,
) -> Ended {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let line = serde_json::to_string(&Job {
        id,
        work: work.clone(),
    })
    .unwrap_or_default();
    let mut done = BTreeSet::new();
    let mut current: Option<String> = None;
    // Until its first part starts, the job reads the saved models it compares.
    let mut loading = true;
    let mut part_deadline = Instant::now() + limits.load;
    // The child stopped, or was stopped, before the job ended: the part it was on fails with
    // `reason`, and a rest job's parts left go to a new child.
    let gone = |reason: String, current: Option<String>, done: &BTreeSet<String>| match &work {
        Work::Sent {
            part,
            blob,
            location,
        } => {
            if done.is_empty() {
                diffs.emit(
                    run,
                    target,
                    unit,
                    Outcome::failed(reason).line(part, location, blob),
                );
            }
            Ended::ChildGone(None)
        }
        Work::Rest {
            model,
            fingerprint,
            skip,
        } => {
            let progressed = current.is_some() || !done.is_empty();
            let mut skip = skip.clone();
            skip.extend(done.iter().cloned());
            if let Some(path) = current {
                let mut data = Outcome::failed(reason).line(&path, &IDENTITY, "");
                if let Some(object) = data.as_object_mut() {
                    object.remove("location");
                }
                diffs.emit(run, target, unit, data);
                skip.insert(path);
            }
            // A child that stops before any part would stop again.
            Ended::ChildGone(progressed.then(|| Work::Rest {
                model: model.clone(),
                fingerprint: fingerprint.clone(),
                skip,
            }))
        }
    };
    if let Err(error) = writeln!(child.input, "{line}").and_then(|()| child.input.flush()) {
        return gone(
            format!("failed: the comparison stopped: {error}"),
            None,
            &done,
        );
    }
    loop {
        let (cancelled, run_deadline) = {
            let queue = unit.lock();
            (queue.cancelled, queue.ended.map(|ended| ended + limits.run))
        };
        if cancelled {
            return Ended::ChildGone(None);
        }
        let deadline = run_deadline.map_or(part_deadline, |run| run.min(part_deadline));
        let wait = deadline.saturating_duration_since(Instant::now()).min(POLL);
        match child.lines.recv_timeout(wait) {
            Ok(line) => {
                let Ok(mut value) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                if value["id"] != json!(id) {
                    continue;
                }
                if value["done"] == true {
                    return Ended::Done;
                }
                loading = false;
                if let Some(path) = value["start"].as_str() {
                    current = Some(path.to_owned());
                    part_deadline = Instant::now() + limits.part;
                    continue;
                }
                if let Some(path) = value["same"].as_str() {
                    done.insert(path.to_owned());
                    unit.lock().done.insert(path.to_owned());
                    current = None;
                    part_deadline = Instant::now() + limits.part;
                    continue;
                }
                let Some(path) = value["part"].as_str().map(str::to_owned) else {
                    continue;
                };
                if let Some(object) = value.as_object_mut() {
                    object.remove("id");
                }
                diffs.emit(run, target, unit, value);
                done.insert(path);
                current = None;
                part_deadline = Instant::now() + limits.part;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() < deadline {
                    continue;
                }
                let reason = if run_deadline.is_some_and(|run| run <= part_deadline) {
                    format!(
                        "timeout: the run's comparisons went on for more than {} s after it ended",
                        limits.run.as_secs()
                    )
                } else if loading {
                    format!(
                        "timeout: reading the saved models took more than {} s",
                        limits.load.as_secs()
                    )
                } else {
                    format!(
                        "timeout: the comparison took more than {} s",
                        limits.part.as_secs()
                    )
                };
                return gone(reason, current, &done);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return gone(
                    "failed: the comparison process stopped".to_owned(),
                    current,
                    &done,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_of_job_line_are_read() {
        let sent: Job = serde_json::from_value(json!({
            "id": 1, "part": "stand.block", "blob": "ab", "location": vec![0.0; 16],
        }))
        .expect("a sent part's job");
        assert!(matches!(sent.work, Work::Sent { ref part, .. } if part == "stand.block"));
        let rest: Job = serde_json::from_value(json!({
            "id": 2, "model": "models/stand", "fingerprint": "f", "skip": ["stand.block"],
        }))
        .expect("the rest of a model's job");
        assert!(matches!(rest.work, Work::Rest { ref skip, .. } if skip.contains("stand.block")));
    }

    #[test]
    fn a_path_finds_its_part_as_pages_find_it() {
        let item = |path: &str| Placed {
            path: path.to_owned(),
            name: path.rsplit('.').next().unwrap_or(path).to_owned(),
            part: 0,
            matrix: IDENTITY,
        };
        let items = [
            item("machine.frame.web"),
            item("machine.wheel"),
            item("other.wheel"),
        ];
        assert_eq!(find(&items, "machine.frame.web"), Some(0));
        assert_eq!(find(&items, "web"), Some(0));
        assert_eq!(find(&items, "gantry.web"), Some(0), "by its last segment");
        assert_eq!(find(&items, "frame.web"), Some(0));
        assert_eq!(find(&items, "big.wheel"), None, "two parts have that name");
        assert_eq!(find(&items, "machine.wheel"), Some(1));
    }

    #[test]
    fn a_placement_turns_and_moves_as_its_matrix_says() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        // A quarter turn about Z, then 10 mm along X.
        let location = golf::transfer::geometry::Transform {
            translation: [10., 0., 0.],
            rotation: [0., 0., half, half],
        };
        let m = transform(&location);
        let near = |a: [f64; 3], b: [f64; 3]| {
            (0..3).all(|axis| (a[axis] - b[axis]).abs() <= rounding::over(8, 10.))
        };
        assert!(near(place(&m, [1., 0., 0.]), [10., 1., 0.]));
        let twice = multiply(&m, &m);
        assert!(near(place(&twice, [1., 0., 0.]), [9., 10., 0.]));
        let unit = corners_of([0.; 3], [1.; 3]);
        assert!(same_place(&m, &m, 2, &unit));
        assert!(!same_place(&m, &IDENTITY, 2, &unit));
    }

    /// The corners of the box from `lo` to `hi`.
    fn corners_of(lo: [f64; 3], hi: [f64; 3]) -> Vec<[f64; 3]> {
        (0..8)
            .map(|i| {
                [0, 1, 2].map(|axis| {
                    if i >> axis & 1 == 0 {
                        lo[axis]
                    } else {
                        hi[axis]
                    }
                })
            })
            .collect()
    }

    #[test]
    fn a_move_of_a_micrometre_counts_and_rounding_far_from_the_origin_does_not() {
        let at = |x: f64| {
            let mut m = IDENTITY;
            m[12] = x;
            m
        };
        let small = corners_of([0.; 3], [10.; 3]);
        assert!(!same_place(&at(0.), &at(1e-3), 2, &small), "a micrometre");
        // A metre-long part a kilometre away, turned half a turn at once or by two quarter turns,
        // which round differently.
        let far = corners_of([0.; 3], [1000.; 3]);
        let turn = |rotation| {
            transform(&golf::transfer::geometry::Transform {
                translation: [0.; 3],
                rotation,
            })
        };
        let quarter = turn([
            0.,
            0.,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ]);
        let a = multiply(&at(1e6), &turn([0., 0., 1., 0.]));
        let b = multiply(&at(1e6), &multiply(&quarter, &quarter));
        assert_ne!(a, b, "the products round differently");
        assert!(same_place(&a, &b, 3, &far));
        let moved = multiply(&at(1e6 + 1e-3), &turn([0., 0., 1., 0.]));
        assert!(!same_place(&a, &moved, 3, &far), "a micrometre there too");
    }

    #[test]
    fn a_part_sent_inside_an_unplaced_assembly_waits_for_its_placement() {
        let item = |path: &str| Placed {
            path: path.to_owned(),
            name: path.rsplit('.').next().unwrap_or(path).to_owned(),
            part: 0,
            matrix: IDENTITY,
        };
        let old = [item("stand.leg.foot"), item("stand.top")];
        assert!(unplaced(&old, "leg.foot"), "its leg is not placed yet");
        assert!(unplaced(&old, "foot"));
        assert!(!unplaced(&old, "stand.leg.foot"), "placed");
        assert!(
            !unplaced(&old, "frame.stand.top"),
            "a longer path is placed"
        );
        assert!(!unplaced(&old, "wheel"), "a new part");
    }

    #[test]
    fn a_reason_too_long_for_its_record_arrives_cut() {
        // One byte, then two-byte characters: the limit falls inside one.
        let reason = format!("x{}", "é".repeat(400));
        let data = Outcome::failed(&reason).line("stand.top", &IDENTITY, "");
        let cut = data["reason"].as_str().expect("a reason");
        assert!(reason.starts_with(cut));
        assert_eq!(cut.len(), MAX_REASON - 1, "the last whole character fits");
        super::super::check_part_change("stand", &data).expect("the record fits");
    }

    #[test]
    fn faces_between_kept_and_added_material_and_removed_faces_on_others_are_hidden() {
        assert_eq!(hide_shared("kept", "added"), (true, true));
        assert_eq!(hide_shared("removed", "kept"), (true, false));
        assert_eq!(hide_shared("kept", "removed"), (false, true));
        assert_eq!(hide_shared("added", "removed"), (false, true));
        assert_eq!(hide_shared("kept", "kept"), (false, false));
    }

    fn differ(dir: &Path, exact_seconds: f64) -> Differ {
        Differ::new(Start {
            root: dir.to_owned(),
            old: dir.join("old"),
            parts: dir.join("parts"),
            exact_seconds,
        })
    }

    fn plate() -> Arc<api::Part> {
        Arc::new(api::Part::cuboid(40., 30., 5., None).expect("plate"))
    }

    fn plate_with_hole() -> Arc<api::Part> {
        let mut part = api::Part::cuboid(40., 30., 5., None).expect("plate");
        part.cut(&api::Part::cylinder(4., 10., None).expect("tool"))
            .expect("hole");
        Arc::new(part)
    }

    /// The names of the solids a change transfer holds, and each one's face ids.
    fn solids(dir: &Path, blob: &str) -> BTreeMap<String, BTreeSet<String>> {
        let bytes = fs::read(dir.join("parts").join(blob)).expect("the change's transfer");
        assert_eq!(super::super::site_push::sha256_hex(&bytes), blob);
        let read = api::import_transfer(&bytes).expect("a transfer");
        read.parts
            .iter()
            .zip(&read.entities)
            .map(|(part, entities)| {
                (
                    part.name().unwrap_or_default().to_owned(),
                    entities
                        .iter()
                        .filter(|row| row.file_id.starts_with("Face"))
                        .map(|row| row.file_id.clone())
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_hole_in_a_plate_is_one_removed_cylinder_with_its_faces_on_the_plate_hidden() {
        let dir = tempfile::tempdir().expect("folder");
        let mut differ = differ(dir.path(), 60.);
        let outcome = differ.compare(&plate(), &plate_with_hole());
        assert_eq!(outcome.change, "changed", "{}", outcome.fields);
        let fields = &outcome.fields;
        assert_eq!(fields["method"], "exact");
        let hole = std::f64::consts::PI * 16. * 5.;
        let removed = fields["removed_mm3"].as_f64().expect("removed volume");
        assert!((removed - hole).abs() < 0.01, "{removed} against {hole}");
        assert_eq!(fields["added_mm3"], 0.0);
        let solids = solids(dir.path(), fields["blob"].as_str().expect("blob"));
        assert_eq!(
            solids.keys().collect::<Vec<_>>(),
            ["kept[0]", "removed[0]"],
            "the plate as it is and the cylinder it lost"
        );
        // The cylinder's wall lies on the hole's wall: it is not drawn, its ends are.
        let hidden = fields["hidden"]["removed[0]"]
            .as_array()
            .expect("hidden faces of the removed cylinder");
        assert_eq!(hidden.len(), 1, "{fields}");
        assert!(
            hidden
                .iter()
                .all(|id| solids["removed[0]"].contains(id.as_str().expect("id")))
        );
        assert!(
            fields["hidden"].get("kept[0]").is_none(),
            "the plate's faces all show"
        );
        assert!(!differ.abandoned);
    }

    #[test]
    fn equal_parts_are_the_same_and_slow_exact_booleans_give_way_to_the_mesh() {
        let dir = tempfile::tempdir().expect("folder");
        assert_eq!(
            differ(dir.path(), 60.).compare(&plate(), &plate()).change,
            "same"
        );
        let mut slow = differ(dir.path(), 0.);
        let outcome = slow.compare(&plate(), &plate_with_hole());
        assert_eq!(outcome.change, "changed", "{}", outcome.fields);
        assert_eq!(outcome.fields["method"], "mesh");
        assert!(
            outcome.fields["fallback"]
                .as_str()
                .is_some_and(|why| why.contains("exact Booleans took more than")),
            "{}",
            outcome.fields
        );
        let removed = outcome.fields["removed_mm3"]
            .as_f64()
            .expect("removed volume");
        assert!(
            (removed - std::f64::consts::PI * 80.).abs() < 20.,
            "{removed}"
        );
        assert!(slow.abandoned, "the child ends after the part");
        let solids = solids(dir.path(), outcome.fields["blob"].as_str().expect("blob"));
        for (name, ids) in outcome.fields["hidden"].as_object().expect("hidden") {
            for id in ids.as_array().expect("ids") {
                assert!(
                    solids[name].contains(id.as_str().expect("id")),
                    "{name} {id}"
                );
            }
        }
    }

    #[test]
    fn a_change_record_is_checked_against_the_servers_limits() {
        let location = json!(IDENTITY);
        let good = json!({"part": "stand.top", "change": "changed", "location": location,
            "blob": "a".repeat(64), "bytes": 10, "method": "exact", "added_mm3": 1.5,
            "removed_mm3": 0.0, "ignored": 0, "hidden": {"removed[0]": ["Face(1v1)"]}});
        super::super::check_part_change("stand", &good).expect("a change");
        let failed = json!({"part": "stand.top", "change": "failed", "reason": "timeout: slow"});
        super::super::check_part_change("stand", &failed).expect("a failure");
        let with = |key: &str, value: Value| {
            let mut data = good.clone();
            data[key] = value;
            data
        };
        for bad in [
            with("change", json!("bigger")),
            with("blob", json!("not a sha")),
            with("location", json!([1, 2, 3])),
            with("method", json!("guess")),
            with("extra", json!(1)),
            with("part", json!("x".repeat(600))),
            with("hidden", json!({"removed[0]": vec!["Face(1v1)"; 9000]})),
            with("reason", json!("x".repeat(500))),
        ] {
            super::super::check_part_change("stand", &bad).expect_err("refused");
        }
        let mut no_size = good.clone();
        no_size.as_object_mut().expect("object").remove("bytes");
        super::super::check_part_change("stand", &no_size).expect_err("a blob needs its size");
        super::super::check_part_change("", &good).expect_err("a target");
    }

    /// The limits of the scheduler tests, the run's as given.
    #[cfg(unix)]
    fn short(run: Duration) -> Limits {
        Limits {
            exact: Duration::from_millis(100),
            part: Duration::from_millis(400),
            run,
            load: Duration::from_millis(400),
            idle: Duration::from_secs(60),
        }
    }

    /// Diffs of the project in `dir` that run `script` with `sh` as their child, where runs 1 and
    /// 2 kept the saved model of `stand`, with `limits`; and the outcomes they give, with their
    /// run and target.
    #[cfg(unix)]
    fn diffs_in(dir: &Path, script: &str, limits: Limits) -> (Arc<Diffs>, Outcomes) {
        let project = Project::new(dir);
        fs::create_dir_all(before(&project)).expect("before folder");
        for run in [1, 2] {
            fs::write(
                run_file(&project, run),
                serde_json::to_vec(&json!({"stand": "b".repeat(64)})).expect("json"),
            )
            .expect("kept models");
        }
        let diffs = Arc::new(Diffs::with(
            project,
            vec!["sh".into(), "-c".into(), script.into()],
            limits,
        ));
        let outcomes = Arc::new(Mutex::new(Vec::new()));
        let seen = outcomes.clone();
        diffs.connect(Arc::new(move |run, target, data| {
            assert_eq!(target, "stand");
            seen.lock().expect("outcomes").push((run, data));
        }));
        (diffs, outcomes)
    }

    #[cfg(unix)]
    type Outcomes = Arc<Mutex<Vec<(usize, Value)>>>;

    /// [`diffs_in`] a new folder, with the run's limit `run_limit`.
    #[cfg(unix)]
    fn scheduler(script: &str, run_limit: Duration) -> (tempfile::TempDir, Arc<Diffs>, Outcomes) {
        let dir = tempfile::tempdir().expect("project");
        let (diffs, outcomes) = diffs_in(dir.path(), script, short(run_limit));
        (dir, diffs, outcomes)
    }

    // Reads a job's id and part, as serde writes a job: `{"id":3,"part":"stand.leg",...}`.
    #[cfg(unix)]
    const READ_JOB: &str =
        r#"id=${job#*\"id\":}; id=${id%%,*}; part=${job#*\"part\":\"}; part=${part%%\"*}"#;

    #[cfg(unix)]
    fn send(diffs: &Arc<Diffs>, part: &str) {
        diffs.sent(1, "stand", part, &"c".repeat(64), IDENTITY, None);
    }

    /// Each outcome's part, change and reason.
    #[cfg(unix)]
    fn found(outcomes: &Outcomes) -> Vec<(String, String, String)> {
        outcomes
            .lock()
            .expect("outcomes")
            .iter()
            .map(|(_, data)| {
                let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
                (text("part"), text("change"), text("reason"))
            })
            .collect()
    }

    /// Ends run 1, where it saved the model `saved`, and gives the outcomes once its work ends.
    #[cfg(unix)]
    fn end(
        diffs: &Arc<Diffs>,
        outcomes: &Outcomes,
        saved: Option<(&str, &str)>,
    ) -> Vec<(String, String, String)> {
        diffs.ended(1, saved, false);
        diffs.wait(Duration::from_secs(20));
        assert!(diffs.units().is_empty(), "the work ended");
        assert!(diffs.holds(1), "its transfers stay a while");
        found(outcomes)
    }

    #[cfg(unix)]
    fn finish(diffs: &Arc<Diffs>, outcomes: &Outcomes) -> Vec<(String, String, String)> {
        end(diffs, outcomes, None)
    }

    #[cfg(unix)]
    #[test]
    fn each_part_sent_gets_the_outcome_the_child_gives() {
        let script = format!(
            r#"read start; while read job; do {READ_JOB}; echo "{{\"id\":$id,\"start\":\"$part\"}}"; echo "noise"; echo "{{\"id\":$id,\"part\":\"$part\",\"change\":\"same\"}}"; echo "{{\"id\":$id,\"done\":true}}"; done"#
        );
        let (_dir, diffs, outcomes) = scheduler(&script, Duration::from_secs(10));
        send(&diffs, "stand.leg");
        send(&diffs, "stand.top");
        assert_eq!(
            finish(&diffs, &outcomes),
            [
                ("stand.leg".into(), "same".into(), String::new()),
                ("stand.top".into(), "same".into(), String::new())
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_part_past_its_limit_fails_and_the_next_gets_a_new_child() {
        // The first child hangs on its part; each later one answers.
        let script = format!(
            r#"read start; while read job; do {READ_JOB}; echo "{{\"id\":$id,\"start\":\"$part\"}}"; if [ "$part" = stand.slow ]; then read never; fi; echo "{{\"id\":$id,\"part\":\"$part\",\"change\":\"same\"}}"; echo "{{\"id\":$id,\"done\":true}}"; done"#
        );
        let (_dir, diffs, outcomes) = scheduler(&script, Duration::from_secs(10));
        send(&diffs, "stand.slow");
        send(&diffs, "stand.top");
        let found = finish(&diffs, &outcomes);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            (found[0].0.as_str(), found[0].1.as_str()),
            ("stand.slow", "failed")
        );
        assert!(
            found[0]
                .2
                .starts_with("timeout: the comparison took more than"),
            "{found:?}"
        );
        assert_eq!(found[1], ("stand.top".into(), "same".into(), String::new()));
    }

    #[cfg(unix)]
    #[test]
    fn a_child_that_stops_fails_its_part() {
        let (_dir, diffs, outcomes) =
            scheduler("read start; read job; exit 3", Duration::from_secs(10));
        send(&diffs, "stand.leg");
        assert_eq!(
            finish(&diffs, &outcomes),
            [(
                "stand.leg".into(),
                "failed".into(),
                "failed: the comparison process stopped".into()
            )]
        );
    }

    #[cfg(unix)]
    #[test]
    fn parts_left_past_the_runs_limit_fail_without_a_comparison() {
        let script = format!(r#"read start; while read job; do {READ_JOB}; read never; done"#);
        let (_dir, diffs, outcomes) = scheduler(&script, Duration::from_millis(200));
        send(&diffs, "stand.leg");
        send(&diffs, "stand.top");
        let found = finish(&diffs, &outcomes);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found
                .iter()
                .all(|(_, change, reason)| change == "failed" && reason.contains("after it ended")),
            "{found:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_run_without_kept_models_compares_nothing_and_a_failed_run_stops() {
        let (_dir, diffs, outcomes) = scheduler(
            "read start; while read job; do read never; done",
            Duration::from_secs(10),
        );
        diffs.sent(3, "stand", "stand.leg", &"c".repeat(64), IDENTITY, None);
        assert!(diffs.units().is_empty(), "run 3 kept no models");
        send(&diffs, "stand.leg");
        diffs.ended(1, None, true);
        diffs.wait(Duration::from_secs(20));
        assert!(diffs.units().is_empty());
        assert!(
            outcomes.lock().expect("outcomes").is_empty(),
            "a failed run's parts give nothing"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_part_sent_again_inside_its_assembly_takes_the_place_of_its_queued_job() {
        // The first child hangs on its part, so the next parts wait in the queue.
        let script = format!(
            r#"read start; while read job; do {READ_JOB}; if [ "$part" = stand.slow ]; then read never; fi; echo "{{\"id\":$id,\"part\":\"$part\",\"change\":\"same\"}}"; echo "{{\"id\":$id,\"done\":true}}"; done"#
        );
        let dir = tempfile::tempdir().expect("project");
        // Long enough that the later parts are queued before the slow one fails.
        let limits = Limits {
            load: Duration::from_secs(2),
            ..short(Duration::from_secs(10))
        };
        let (diffs, outcomes) = diffs_in(dir.path(), &script, limits);
        send(&diffs, "stand.slow");
        send(&diffs, "leg.foot");
        let blob = "c".repeat(64);
        diffs.sent(
            1,
            "stand",
            "stand.leg.foot",
            &blob,
            IDENTITY,
            Some("leg.foot"),
        );
        let found = finish(&diffs, &outcomes);
        let parts = found
            .iter()
            .map(|(part, ..)| part.as_str())
            .collect::<Vec<_>>();
        assert_eq!(parts, ["stand.slow", "stand.leg.foot"], "{found:?}");
    }

    #[cfg(unix)]
    #[test]
    fn the_end_of_a_run_compares_the_parts_without_an_outcome_and_a_new_child_goes_on() {
        // A sent part gets its outcome. The first child for the rest of the model compares
        // stand.a and stops on stand.b; the next is given both to skip, with the sent part.
        let script = format!(
            r#"read start; while read job; do {READ_JOB}; case "$job" in
            *'"part":'*) echo "{{\"id\":$id,\"part\":\"$part\",\"change\":\"same\"}}"; echo "{{\"id\":$id,\"done\":true}}";;
            *'"skip":["stand.a","stand.b","stand.sent"]'*) echo "{{\"id\":$id,\"part\":\"stand.c\",\"change\":\"new\"}}"; echo "{{\"id\":$id,\"done\":true}}";;
            *'"skip":["stand.sent"]'*) echo "{{\"id\":$id,\"start\":\"stand.a\"}}"; echo "{{\"id\":$id,\"same\":\"stand.a\"}}"; echo "{{\"id\":$id,\"start\":\"stand.b\"}}"; exit 3;;
            esac; done"#
        );
        let (_dir, diffs, outcomes) = scheduler(&script, Duration::from_secs(10));
        send(&diffs, "stand.sent");
        let found = end(&diffs, &outcomes, Some(("stand", "f")));
        assert_eq!(
            found,
            [
                ("stand.sent".into(), "same".into(), String::new()),
                (
                    "stand.b".into(),
                    "failed".into(),
                    "failed: the comparison process stopped".into()
                ),
                ("stand.c".into(), "new".into(), String::new()),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_newer_run_of_a_target_stops_the_older_runs_work() {
        let script = format!(
            r#"read start; while read job; do {READ_JOB}; if [ "$part" = stand.old ]; then read never; fi; echo "{{\"id\":$id,\"part\":\"$part\",\"change\":\"same\"}}"; echo "{{\"id\":$id,\"done\":true}}"; done"#
        );
        let dir = tempfile::tempdir().expect("project");
        // Long enough that only the newer run stops the older one's part.
        let limits = Limits {
            load: Duration::from_secs(10),
            part: Duration::from_secs(10),
            ..short(Duration::from_secs(10))
        };
        let (diffs, outcomes) = diffs_in(dir.path(), &script, limits);
        send(&diffs, "stand.old");
        diffs.sent(2, "stand", "stand.new", &"c".repeat(64), IDENTITY, None);
        // A late part of the older run is not compared either.
        send(&diffs, "stand.late");
        diffs.ended(2, None, false);
        diffs.wait(Duration::from_secs(20));
        assert!(diffs.units().is_empty(), "both runs' work ended");
        let runs = outcomes
            .lock()
            .expect("outcomes")
            .iter()
            .map(|(run, data)| (*run, data["part"].as_str().unwrap_or_default().to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(runs, [(2, "stand.new".to_owned())], "run 1 gives nothing");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_that_never_ends_stops_its_work_after_the_idle_limit() {
        let script = format!(
            r#"read start; while read job; do {READ_JOB}; echo "{{\"id\":$id,\"part\":\"$part\",\"change\":\"same\"}}"; echo "{{\"id\":$id,\"done\":true}}"; done"#
        );
        let dir = tempfile::tempdir().expect("project");
        let limits = Limits {
            idle: Duration::from_millis(300),
            ..short(Duration::from_secs(10))
        };
        let (diffs, outcomes) = diffs_in(dir.path(), &script, limits);
        send(&diffs, "stand.leg");
        diffs.wait(Duration::from_secs(20));
        assert!(
            diffs.units().is_empty(),
            "the work ended with no end of its run"
        );
        assert_eq!(found(&outcomes).len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_send_records_the_changes_of_a_finished_build_and_kills_children_past_its_limits() {
        for (hangs, want) in [(false, vec!["stand.top"]), (true, vec![])] {
            let dir = tempfile::tempdir().expect("project");
            let project = Project::new(dir.path());
            // A build recorded with no page server, as an artifact page's build is.
            let recording = super::super::Live::new(project.clone());
            recording.load_log().expect("the log loads");
            let entry = recording
                .before("build", &json!({}), None)
                .expect("begin")
                .expect("recorded");
            let mut outcome = crate::server::Outcome {
                value: json!({"artifact": "stand", "fingerprint": "f"}),
                images: vec![],
                error: false,
            };
            recording.after(
                Some(entry),
                &mut outcome,
                &std::sync::atomic::AtomicBool::new(false),
            );
            let answer = if hangs {
                "read never"
            } else {
                r#"echo "{\"id\":$id,\"part\":\"stand.top\",\"change\":\"failed\",\"reason\":\"x\"}"; echo "{\"id\":$id,\"done\":true}""#
            };
            let script = format!("read start; while read job; do {READ_JOB}; {answer}; done");
            let limits = Limits {
                part: Duration::from_millis(200),
                load: Duration::from_secs(10),
                ..short(Duration::from_millis(300))
            };
            let (diffs, _) = diffs_in(dir.path(), &script, limits);
            fs::copy(run_file(&project, 1), run_file(&project, entry)).expect("kept models");
            let live = super::super::Live::with_diffs(project.clone(), diffs.clone());
            let started = Instant::now();
            compare_runs(&live, &[(entry, "stand".into(), "f".into())]).expect("compared");
            assert!(diffs.units().is_empty(), "every child is gone");
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{:?}",
                started.elapsed()
            );
            let records = super::super::headless::records_after(dir.path(), 0)
                .expect("records")
                .records;
            let changed = records
                .iter()
                .filter(|record| record["type"] == "part_change")
                .map(|record| record["data"]["part"].as_str().unwrap_or_default())
                .collect::<Vec<_>>();
            assert_eq!(changed, want, "hangs: {hangs}");
        }
    }

    /// A saved model of `name` in `root` as a build publishes it, with `retained` its payload.
    fn save(root: &Path, name: &str, fingerprint: &str, retained: bool) -> PathBuf {
        let folder = root.join("build").join(name);
        fs::create_dir_all(folder.join("payloads")).expect("folder");
        fs::write(folder.join(".lock"), b"").expect("lock");
        let manifest = json!({"fingerprint": fingerprint, "payloads": {"python": fingerprint},
            "build_record": {"retained": retained}});
        fs::write(folder.join("manifest.json"), manifest.to_string()).expect("manifest");
        fs::write(
            folder
                .join("payloads")
                .join(format!("{fingerprint}.pickle")),
            b"payload",
        )
        .expect("payload");
        folder
    }

    /// Sets the modification time of `path` to `age` ago.
    fn age(path: &Path, age: Duration) {
        let file = fs::File::options().write(true).open(path).expect("open");
        file.set_modified(std::time::SystemTime::now() - age)
            .expect("set the time");
    }

    #[test]
    fn a_run_keeps_its_models_and_old_unnamed_copies_and_run_lists_go() {
        let dir = tempfile::tempdir().expect("project");
        let root = dir.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema = 2\ndefault = \"stand\"\n\
             [tool.golf.models.stand]\nentry = \"stand:build\"\n\
             [tool.golf.models.leg]\nentry = \"leg:build\"\n",
        )
        .expect("pyproject");
        let project = Project::new(root);
        let (stand, leg) = ("a".repeat(64), "b".repeat(64));
        let saved = save(root, "stand", &stand, true);
        save(root, "leg", &leg, false);
        keep_models(&project, 1).expect("kept");
        assert_eq!(
            kept_models(&project, 1),
            Some(BTreeMap::from([("stand".to_owned(), stand.clone())])),
            "a model whose payload was not retained is not kept"
        );
        let copy = before(&project).join(&stand);
        let payload = Path::new("payloads").join(format!("{stand}.pickle"));
        assert_eq!(fs::read(copy.join(&payload)).expect("the copy"), b"payload");
        // The build replaces the payload; the copy keeps the old one.
        fs::remove_file(saved.join(&payload)).expect("remove");
        fs::write(saved.join(&payload), b"rebuilt").expect("rebuilt");
        assert_eq!(fs::read(copy.join(&payload)).expect("the copy"), b"payload");

        // An hour later the copy is old, but run 1 still names it.
        age(&copy.join(".lock"), ORPHAN_AGE * 2);
        let unnamed = before(&project).join("c".repeat(64));
        fs::create_dir_all(&unnamed).expect("unnamed copy");
        fs::write(unnamed.join(".lock"), b"").expect("lock");
        age(&unnamed.join(".lock"), ORPHAN_AGE * 2);
        prune(&project);
        assert!(copy.is_dir(), "a named copy stays");
        assert!(!unnamed.exists(), "an old unnamed copy goes");

        // A day later run 1's list goes, and then its copy.
        age(&run_file(&project, 1), RUN_FILE_AGE * 2);
        prune(&project);
        assert_eq!(kept_models(&project, 1), None);
        assert!(!copy.exists());
    }
}
