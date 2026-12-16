/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The threads a document's features give, recorded on the parts built from its bodies: cosmetic
//! threads and threaded holes. A thread whose spec the feature gives becomes a thread note; one
//! with a size but no pitch becomes a face note, which golf's thread guesses read.

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::part::FaceKey;
use golf_core::part::FaceNote;
use golf_core::part::FaceNoteKind;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_step_io::FoundThread;
use golf_step_io::Problem;
use golf_step_io::SIZE_ROUNDING;
use golf_threads::Designation;
use golf_threads::Series;
use golf_threads::Side;
use golf_threads::Spec;
use serde::Deserialize;

use crate::wire::CadIr;
use crate::wire::IrBody;
use crate::wire::IrFace;
use crate::wire::Transform;
use crate::wire::Xyz;
use crate::wire::rows;

/// The series whose threads a major diameter and a pitch name: those with one major diameter
/// along their length.
const PARALLEL_SERIES: [Series; 4] = [
    Series::Metric,
    Series::Unified,
    Series::ParallelPipe,
    Series::Trapezoidal,
];

/// A thread a feature gives, before it is placed on the parts built from the document's bodies.
struct Source<'ir> {
    feature: &'ir Feature,
    at: At,
    /// The thread, or `None` where the feature gives no pitch or designation golf reads.
    spec: Option<Spec>,
    /// How far it runs from its cylinder's open end, in millimetres; `None` for the whole
    /// cylinder.
    depth: Option<f64>,
    /// What the file says about the thread, for a face note where no thread is recorded.
    text: String,
}

/// Where a source's thread lies.
enum At {
    /// On these faces of the file.
    Faces(HashSet<String>),
    /// In the narrowest bores on these axes, each a point and a unit direction in model
    /// coordinates.
    Holes {
        axes: Vec<(Point3, Vector3)>,
        bodies: HashSet<String>,
    },
    /// Nowhere golf can find, for this reason.
    Unfound(String),
}

/// What became of a source.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// It is on no part built so far.
    Unplaced,
    /// It was placed, as a thread note, a face note, or on faces that already had one.
    Placed,
    /// It failed on a part, with a warning.
    Failed,
}

/// The document's threads and what became of each.
pub(crate) struct Threads<'ir> {
    sources: Vec<Source<'ir>>,
    outcomes: Vec<Outcome>,
    tolerance: f64,
}

impl<'ir> Threads<'ir> {
    /// The threads the unsuppressed features of `ir` give, those with a spec first; `tolerance` is
    /// the file's, in millimetres. A thread modelled in the geometry gives none.
    pub(crate) fn new(ir: &'ir CadIr, tolerance: f64) -> Self {
        let features = &ir.design.features;
        let mut sources = features
            .iter()
            .filter(|_| ir.scope.design)
            .filter_map(|f| source(f, ir))
            .collect::<Vec<_>>();
        // A source with a spec goes first, so that a note does not stand for a thread recorded on
        // the same faces.
        sources.sort_by_key(|source| source.spec.is_none());
        Self {
            outcomes: vec![Outcome::Unplaced; sources.len()],
            sources,
            tolerance,
        }
    }

    /// Records on `part` the threads that lie on its faces, made from the file's `faces` of a body
    /// placed by `transform`. Gives a warning for each thread that lies on them and cannot be
    /// recorded; a face note on its faces says what the file gives.
    pub(crate) fn place(
        &mut self,
        part: &mut Part,
        faces: &HashMap<FaceKey, &IrFace>,
        body: &IrBody,
    ) -> Vec<String> {
        let mut warnings = Vec::new();
        for (source, outcome) in self.sources.iter().zip(&mut self.outcomes) {
            let found = match &source.at {
                At::Faces(ids) => {
                    let mut keys = faces
                        .iter()
                        .filter(|(_, face)| ids.contains(face.id.as_str()))
                        .map(|(&key, _)| key)
                        .collect::<Vec<_>>();
                    keys.sort();
                    Ok(keys)
                }
                At::Holes { bodies, .. } if !bodies.contains(&body.id) => continue,
                At::Holes { axes, .. } => axes.iter().try_fold(Vec::new(), |mut keys, &axis| {
                    let (start, z) = local(axis, body.transform.as_ref());
                    for key in narrowest(
                        golf_step_io::holes_on_axis(part, start, z, self.tolerance)?,
                        self.tolerance,
                    ) {
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                    Ok::<_, Problem>(keys)
                }),
                At::Unfound(_) => continue,
            };
            let keys = match found {
                Ok(keys) if keys.is_empty() => continue,
                Ok(keys) => keys,
                Err(error) => {
                    *outcome = Outcome::Failed;
                    warnings.push(format!("{}: {error}", name(source.feature)));
                    continue;
                }
            };
            if *outcome != Outcome::Failed {
                *outcome = Outcome::Placed;
            }
            match record(part, source, keys, self.tolerance) {
                Ok(()) => {}
                Err(error) => {
                    *outcome = Outcome::Failed;
                    warnings.push(format!(
                        "{}: {error}; a face note keeps what the file says",
                        name(source.feature)
                    ));
                }
            }
        }
        warnings
    }

    /// A warning for each thread that lies on no part built.
    pub(crate) fn unplaced(&self) -> Vec<String> {
        self.sources
            .iter()
            .zip(&self.outcomes)
            .filter(|(_, outcome)| **outcome == Outcome::Unplaced)
            .map(|(source, _)| match &source.at {
                At::Unfound(why) => {
                    format!("{}: {why}", name(source.feature))
                }
                _ => format!(
                    "{}: no face of a part read lies under the thread, so it is left out",
                    name(source.feature)
                ),
            })
            .collect()
    }
}

/// Records `source` on the faces `keys` of `part` that carry no thread: a thread note where it
/// has a spec, a face note otherwise. A face note also keeps what the file says where the thread
/// cannot be recorded.
fn record(
    part: &mut Part,
    source: &Source<'_>,
    keys: Vec<FaceKey>,
    tolerance: f64,
) -> Result<(), Problem> {
    let threaded = part
        .threads()
        .flat_map(|(_, thread)| thread.faces.iter().copied())
        .collect::<HashSet<_>>();
    let keys = keys
        .into_iter()
        .filter(|key| !threaded.contains(key))
        .collect::<Vec<_>>();
    if keys.is_empty() {
        return Ok(());
    }
    let failed = match source.spec {
        Some(spec) => {
            let thread = FoundThread {
                faces: keys.clone(),
                spec,
                depth: source.depth,
            };
            match golf_step_io::add_threads(part, &[thread], tolerance)?.remove(0) {
                Ok(_) => return Ok(()),
                Err(error) => Some(error),
            }
        }
        None => None,
    };
    note(part, &source.text, &keys)?;
    failed.map_or(Ok(()), Err)
}

/// Adds a callout face note of `text` on `keys`, unless one with that text is on all of them.
fn note(part: &mut Part, text: &str, keys: &[FaceKey]) -> Result<(), OperationError> {
    if part
        .face_notes()
        .any(|(_, note)| note.text == text && keys.iter().all(|key| note.faces.contains(key)))
    {
        return Ok(());
    }
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let refs = keys
            .iter()
            .map(|&key| batch.face(key))
            .collect::<Result<Vec<_>, _>>()?;
        let note = FaceNote {
            faces: Vec::new(),
            kind: FaceNoteKind::Callout,
            text: text.to_owned(),
        };
        batch.add_face_note(note, &refs, Vec::new())?;
        batch.materialize().map(|_| ())
    })?;
    Ok(())
}

// Native evaluations and model.features are not part of the v11 wire format.
// Only resolved selections and literal dimensions are sufficient to place a note.
#[derive(Deserialize)]
pub struct Feature {
    pub id: String,
    name: Option<String>,
    component: Option<String>,
    suppressed: Option<Dimension<bool>>,
    definition: Definition,
}
#[derive(Deserialize)]
struct Definition {
    operation: Operation,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Operation {
    Thread {
        value: Box<Thread>,
    },
    Hole {
        value: Box<Hole>,
    },
    Unresolved {
        value: Family,
    },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
struct Family {
    family: String,
}
#[derive(Deserialize)]
struct Thread {
    face: Selection,
    spec: ThreadSpec,
}
#[derive(Deserialize)]
struct Selection {
    picks: Picks,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Picks {
    Named {
        #[serde(deserialize_with = "rows")]
        value: Vec<Pick>,
    },
    Rule {
        value: Rule,
    },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
struct Rule {
    #[serde(default, deserialize_with = "rows")]
    resolved: Vec<Pick>,
}
#[derive(Deserialize)]
struct Pick {
    #[serde(default, deserialize_with = "rows")]
    resolved: Vec<Entity>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Entity {
    Body {
        value: String,
    },
    Face {
        value: String,
    },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Targets {
    All,
    Selected { picks: Picks },
}
#[derive(Deserialize)]
struct Hole {
    targets: Option<Targets>,
    positions: Positions,
    direction: Option<Resolved>,
    thread: Option<ThreadSpec>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Positions {
    Placed {
        #[serde(deserialize_with = "rows")]
        value: Vec<Resolved>,
    },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
struct Resolved {
    resolved: Option<Xyz>,
}
#[derive(Deserialize)]
struct ThreadSpec {
    standard: Option<Standard>,
    major_diameter: Option<Dimension<f64>>,
    pitch: Option<Dimension<f64>>,
    hand: Option<String>,
    length: Option<Length>,
    modeled: Option<Dimension<bool>>,
}
#[derive(Deserialize)]
struct Standard {
    standard: String,
    size: Option<Dimension<String>>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Length {
    Full,
    Blind {
        value: Dimension<f64>,
    },
    #[serde(other)]
    Other,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Dimension<T> {
    Literal {
        value: T,
    },
    #[serde(other)]
    Other,
}
fn literal<T>(d: &Option<Dimension<T>>) -> Option<&T> {
    match d {
        Some(Dimension::Literal { value }) => Some(value),
        _ => None,
    }
}

fn selection(picks: &Picks, body: bool) -> Option<HashSet<String>> {
    let members = match picks {
        Picks::Named { value } => value,
        Picks::Rule { value } => &value.resolved,
        Picks::Other => return None,
    };
    let mut ids = HashSet::new();
    for pick in members {
        if pick.resolved.is_empty() {
            return None;
        }
        for entity in &pick.resolved {
            let value = match entity {
                Entity::Face { value } if !body => value,
                Entity::Body { value } if body => value,
                _ => return None,
            };
            ids.insert(value.clone());
        }
    }
    (!ids.is_empty()).then_some(ids)
}
// A bore axis is expressed in its component's coordinates. Two unrelated parts
// may have identical local coordinates, so resolve ownership before matching axes.
fn axes(hole: &Hole, feature: &Feature, ir: &CadIr) -> Option<At> {
    let component = match &feature.component {
        Some(id) => Some(
            &ir.model
                .product_definitions
                .iter()
                .find(|d| d.id == *id)?
                .bodies,
        ),
        None => None,
    };
    let bodies = match &hole.targets {
        Some(Targets::Selected { picks }) => {
            let ids = selection(picks, true)?;
            if ids.iter().any(|id| {
                component.is_some_and(|owned| !owned.contains(id))
                    || !ir.geometry.bodies.iter().any(|b| b.id == *id)
            }) {
                return None;
            }
            ids
        }
        _ => {
            let id = match component {
                Some(ids) if ids.len() == 1 => &ids[0],
                None if ir.geometry.bodies.len() == 1 => &ir.geometry.bodies[0].id,
                _ => return None,
            };
            HashSet::from([id.clone()])
        }
    };
    let Positions::Placed { value } = &hole.positions else {
        return None;
    };
    let z = crate::part::unit(hole.direction.as_ref()?.resolved?).ok()?;
    let axes = value
        .iter()
        .map(|p| Some((crate::part::point(p.resolved?), z)))
        .collect::<Option<Vec<_>>>()?;
    (!axes.is_empty()).then_some(At::Holes { axes, bodies })
}

fn source<'a>(feature: &'a Feature, ir: &CadIr) -> Option<Source<'a>> {
    if literal(&feature.suppressed) == Some(&true) {
        return None;
    }
    let missing = |why: String| Source {
        feature,
        at: At::Unfound(why),
        spec: None,
        depth: None,
        text: String::new(),
    };
    let (at, t) = match &feature.definition.operation {
        Operation::Unresolved { value } if matches!(value.family.as_str(), "thread" | "hole") => {
            return Some(missing(format!("unresolved {}", value.family)));
        }
        Operation::Thread { value } => (
            selection(&value.face.picks, false).map(At::Faces),
            &value.spec,
        ),
        Operation::Hole { value } => (axes(value, feature, ir), value.thread.as_ref()?),
        _ => return None,
    };
    if literal(&t.modeled) == Some(&true) {
        return None;
    }
    if (feature.suppressed.is_some() && literal(&feature.suppressed).is_none())
        || (t.modeled.is_some() && literal(&t.modeled).is_none())
    {
        return Some(missing("unresolved thread state".into()));
    }
    let standard = t.standard.as_ref().map(|s| s.standard.as_str());
    let size = t
        .standard
        .as_ref()
        .and_then(|s| literal(&s.size))
        .map(String::as_str);
    let major = literal(&t.major_diameter).copied();
    let pitch = literal(&t.pitch).copied();
    let mut spec = named(standard, size).or_else(|| listed(major?, pitch?));
    if t.hand.as_deref() == Some("left") {
        spec = spec.map(|s| s.left_handed())
    }
    let depth = match &t.length {
        None | Some(Length::Full) => None,
        Some(Length::Blind {
            value: Dimension::Literal { value },
        }) if *value > 0. => Some(*value),
        _ => {
            spec = None;
            None
        }
    };
    let mut text = [standard, size]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        text = feature.name.clone().unwrap_or_else(|| "Thread".into())
    }
    if let Some(d) = major {
        text.push_str(&format!(" Ø{} mm", number(d)))
    }
    if let Some(p) = pitch {
        text.push_str(&format!(" pitch {} mm", number(p)))
    }
    Some(Source {
        feature,
        at: at.unwrap_or_else(|| {
            At::Unfound("missing resolved faces, hole axis or unambiguous target bodies".into())
        }),
        spec,
        depth,
        text,
    })
}

/// The faces among `holes` of the least radius, within `tolerance`: a tapped hole's drilled bore,
/// narrower than a counterbore at its entry. The file's sizes do not choose them, as some formats
/// give a hole's sizes in the units of the document's display.
fn narrowest(holes: Vec<(FaceKey, f64)>, tolerance: f64) -> Vec<FaceKey> {
    let least = holes.iter().map(|&(_, r)| r).fold(f64::INFINITY, f64::min);
    holes
        .into_iter()
        .filter(|&(_, r)| r <= least + tolerance)
        .map(|(key, _)| key)
        .collect()
}

/// The thread a designation names, read from the feature's designation, or from its standard and
/// designation together.
fn named(standard: Option<&str>, designation: Option<&str>) -> Option<Spec> {
    if let Some(spec) = designation.and_then(|d| Spec::named(d).ok()) {
        return Some(spec);
    }
    let text = [designation, standard]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    Designation::find_in(&text).first().copied().map(Spec::from)
}

/// The listed parallel thread of a major diameter and pitch, in millimetres, each within
/// [`SIZE_ROUNDING`] of its own; `None` where no thread, or threads of different sizes, match.
fn listed(major: f64, pitch: f64) -> Option<Spec> {
    let matches = PARALLEL_SERIES
        .into_iter()
        .flat_map(Designation::listed)
        .map(Spec::from)
        .filter(|spec| {
            (spec.basic_diameters(Side::External).major - major).abs() <= SIZE_ROUNDING
                && (spec.pitch() - pitch).abs() <= SIZE_ROUNDING
        })
        .collect::<Vec<_>>();
    let first = *matches.first()?;
    let size = |spec: &Spec| (spec.basic_diameters(Side::External).major, spec.pitch());
    // Series that list one size twice, such as UNC and UN, name the first.
    matches
        .iter()
        .all(|spec| size(spec) == size(&first))
        .then_some(first)
}

/// `axis`, in model coordinates, in the coordinates of a body placed by `transform`.
fn local(
    (point, direction): (Point3, Vector3),
    transform: Option<&Transform>,
) -> (Point3, Vector3) {
    let Some(transform) = transform else {
        return (point, direction);
    };
    let rows = *transform;
    let column = |j: usize| Vector3::new(rows[0][j], rows[1][j], rows[2][j]);
    let from = point - Point3::new(rows[0][3], rows[1][3], rows[2][3]);
    // The placement is rigid, so its inverse rotation is its transpose.
    let back = |v: Vector3| Vector3::new(column(0).dot(v), column(1).dot(v), column(2).dot(v));
    (Point3::ZERO + back(from), back(direction))
}

/// The feature's name, or its id where it has none.
fn name(feature: &Feature) -> String {
    feature
        .name
        .as_ref()
        .map_or_else(|| feature.id.clone(), |n| format!("{} ({n})", feature.id))
}

/// A length as the file gives it, with no trailing zeros.
fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed_name(major: f64, pitch: f64) -> Option<String> {
        listed(major, pitch)
            .and_then(|spec| spec.designation())
            .map(|d| d.to_string())
    }

    #[test]
    fn a_major_diameter_and_pitch_within_a_hundredth_name_the_listed_thread() {
        assert_eq!(listed_name(6.35, 25.4 / 20.).as_deref(), Some("1/4-20 UNC"));
        assert_eq!(
            listed_name(6. + 0.9 * SIZE_ROUNDING, 0.75 - 0.9 * SIZE_ROUNDING).as_deref(),
            Some("M6x0.75")
        );
        assert_eq!(listed_name(6. + 1.1 * SIZE_ROUNDING, 0.75), None);
        assert_eq!(listed_name(6., 0.75 + 1.1 * SIZE_ROUNDING), None);
        assert_eq!(listed_name(6., 0.9), None);
    }
}
