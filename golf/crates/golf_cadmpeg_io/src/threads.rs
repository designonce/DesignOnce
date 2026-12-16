/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The threads a document's features give, recorded on the parts built from its bodies: cosmetic
//! threads and threaded holes. A thread whose spec the feature gives becomes a thread note; one
//! with a size but no pitch becomes a face note, which golf's thread guesses read.

use std::collections::HashMap;
use std::collections::HashSet;

use cadmpeg_ir::CadIr;
use cadmpeg_ir::features::CosmeticThreadExtent;
use cadmpeg_ir::features::Feature;
use cadmpeg_ir::features::FeatureDefinition;
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::features::holes::HoleConstruction;
use cadmpeg_ir::features::holes::HolePlacement;
use cadmpeg_ir::features::holes::HoleSpecification;
use cadmpeg_ir::features::holes::HoleThreadDepth;
use cadmpeg_ir::features::holes::ThreadHand;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::topology::Face as IrFace;
use cadmpeg_ir::transform::Transform;
use golf_core::part::FaceKey;
use golf_core::part::FaceNote;
use golf_core::part::FaceNoteKind;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_step_io::FoundThread;
use golf_step_io::Problem;
use golf_step_io::SIZE_ROUNDING;
use golf_threads::Designation;
use golf_threads::Series;
use golf_threads::Side;
use golf_threads::Spec;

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
    Holes(Vec<(Point3, Vector3)>),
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
        let features = &ir.model.features;
        let mut sources = features
            .iter()
            .filter(|f| f.suppressed != Some(true))
            .filter_map(|f| cosmetic(f, features).or_else(|| hole(f)))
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
        transform: Option<&Transform>,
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
                At::Holes(axes) => axes.iter().try_fold(Vec::new(), |mut keys, &axis| {
                    let (start, z) = local(axis, transform);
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
                    format!("{}: {why}, so the thread is left out", name(source.feature))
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

/// The source a cosmetic thread feature gives; `None` for another feature or a thread modelled in
/// the geometry.
fn cosmetic<'ir>(feature: &'ir Feature, features: &'ir [Feature]) -> Option<Source<'ir>> {
    let FeatureDefinition::Operation(FeatureOperation::CosmeticThread {
        face,
        standard,
        designation,
        diameter,
        pitch,
        modeled,
        extent,
    }) = feature.evaluation.definition()
    else {
        return None;
    };
    if *modeled == Some(true) {
        return None;
    }
    let standard = standard.as_ref().map(|s| s.as_str());
    let designation = designation.as_ref().map(|d| d.as_str());
    let diameter = diameter.map(|d| d.get());
    let pitch = pitch.map(|p| p.get());
    let depth = match extent {
        Some(CosmeticThreadExtent::Blind { length }) => Some(length.get()),
        Some(CosmeticThreadExtent::Through {}) | None => None,
    };
    let mut hole = None;
    let at = match face {
        FaceSelection::Faces(ids) | FaceSelection::Resolved { faces: ids, .. } => {
            At::Faces(ids.iter().map(|id| id.as_str().to_owned()).collect())
        }
        FaceSelection::Generated { faces, .. } => {
            let producer = faces
                .first()
                .and_then(|face| features.iter().find(|f| f.id == face.feature))
                .filter(|producer| faces.iter().all(|face| face.feature == producer.id));
            match producer {
                Some(producer) => {
                    hole = Some(name(producer));
                    hole_at(producer).unwrap_or_else(|| {
                        At::Unfound(format!(
                            "its face is named only as a face {} makes",
                            name(producer)
                        ))
                    })
                }
                None => {
                    At::Unfound("its face is named only as a face other features make".to_owned())
                }
            }
        }
        FaceSelection::Historical { .. } | FaceSelection::HistoricalPartial { .. } => {
            At::Unfound("its face is named only in an earlier state of the model".to_owned())
        }
        FaceSelection::Unresolved | FaceSelection::Native(_) => {
            At::Unfound("the file does not say which face it is on".to_owned())
        }
    };
    let mut text = String::from("cosmetic thread");
    for given in [standard, designation].into_iter().flatten() {
        text.push_str(&format!(" {given}"));
    }
    if let Some(d) = diameter {
        text.push_str(&format!(" Ø{}", number(d)));
    }
    if let Some(p) = pitch {
        text.push_str(&format!(" pitch {}", number(p)));
    }
    match extent {
        Some(CosmeticThreadExtent::Blind { length }) => {
            text.push_str(&format!(", length {}", number(length.get())));
        }
        Some(CosmeticThreadExtent::Through {}) => text.push_str(", through"),
        None => {}
    }
    if let Some(hole) = hole {
        text.push_str(&format!(", in {hole}"));
    }
    Some(Source {
        feature,
        at,
        spec: named(standard, designation).or_else(|| listed(diameter?, pitch?)),
        depth,
        text,
    })
}

/// The source a threaded hole feature gives; `None` for another feature, a plain hole or a thread
/// modelled in the geometry.
fn hole(feature: &Feature) -> Option<Source<'_>> {
    let FeatureDefinition::Operation(FeatureOperation::Hole { shape, .. }) =
        feature.evaluation.definition()
    else {
        return None;
    };
    let (spec, depth, mut text) = match shape.construction() {
        HoleConstruction::NativeThread {
            major_diameter,
            thread_depth,
            pitch,
            ..
        } => {
            let major = major_diameter.get();
            let pitch = pitch.map(|p| p.get());
            let mut text = format!("tapped hole Ø{}", number(major));
            if let Some(p) = pitch {
                text.push_str(&format!(" pitch {}", number(p)));
            }
            (
                pitch.and_then(|p| listed(major, p)),
                Some(thread_depth.get()),
                text,
            )
        }
        HoleConstruction::Form {
            specification: Some(specification),
            ..
        } => {
            let HoleSpecification::Threaded {
                standard,
                designation,
                class,
                modeled,
                pitch,
                major_diameter,
                hand,
                depth,
                ..
            } = specification.as_ref()
            else {
                return None;
            };
            if *modeled {
                return None;
            }
            let major = major_diameter.map(|d| d.get());
            let pitch = pitch.map(|p| p.get());
            let spec = named(Some(standard.as_str()), designation.as_deref())
                .or_else(|| listed(major?, pitch?))
                .map(|spec| {
                    let spec = class
                        .as_deref()
                        .and_then(|class| spec.with_class(class).ok())
                        .unwrap_or(spec);
                    match hand {
                        ThreadHand::Left => spec.left_handed(),
                        ThreadHand::Right => spec,
                    }
                });
            let mut text = format!("tapped hole {}", standard.as_str());
            for given in [designation.as_deref(), class.as_deref()]
                .into_iter()
                .flatten()
            {
                text.push_str(&format!(" {given}"));
            }
            if let Some(d) = major {
                text.push_str(&format!(" Ø{}", number(d)));
            }
            if let Some(p) = pitch {
                text.push_str(&format!(" pitch {}", number(p)));
            }
            let depth = match depth {
                HoleThreadDepth::Blind { depth } => Some(depth.get()),
                HoleThreadDepth::HoleDepth | HoleThreadDepth::TappedStandard => None,
            };
            (spec, depth, text)
        }
        HoleConstruction::Form {
            specification: None,
            ..
        } => return None,
    };
    if let Some(depth) = depth {
        text.push_str(&format!(", length {}", number(depth)));
    }
    let at =
        hole_at(feature).unwrap_or_else(|| At::Unfound("the hole gives no position".to_owned()));
    Some(Source {
        feature,
        at,
        spec,
        depth,
        text,
    })
}

/// The bores of a hole feature: on the axis of each of its placements. `None` for another
/// feature, or a hole with no placements.
fn hole_at(feature: &Feature) -> Option<At> {
    let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
        feature.evaluation.definition()
    else {
        return None;
    };
    let axes = placements
        .as_ref()?
        .iter()
        .filter_map(|placement| {
            let (point, direction) = match placement {
                HolePlacement::Directed {
                    position,
                    direction,
                } => (position.get(), direction.get()),
                HolePlacement::Axis { origin, axis } => (origin.get(), axis.get()),
            };
            let direction = Vector3::new(direction.x, direction.y, direction.z);
            let unit = direction.try_normalize_over(rounding::of(direction.length()))?;
            Some((Point3::new(point.x, point.y, point.z), unit))
        })
        .collect::<Vec<_>>();
    (!axes.is_empty()).then_some(At::Holes(axes))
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
    let rows = transform.rows();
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
        .clone()
        .unwrap_or_else(|| feature.id.as_str().to_owned())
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
