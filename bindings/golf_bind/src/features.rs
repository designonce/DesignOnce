/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api as model;
use golf::part::PartKey;
use golf::part::PartStreamKey;
use golf_bind_macro::class;

use crate::api;

/// The capture and its unchanged origin are immutable. Only a matching restore advances
/// the binding. Even a search with no findings has this identity.
#[derive(Clone, Copy)]
pub(crate) struct Source {
    pub capture: PartKey,
    pub origin: PartKey,
    pub stream: PartStreamKey,
    pub bound: bool,
}

impl Source {
    // An earlier save on the same stream may predate the feature, even when the
    // report has no handles that could tell the two revisions apart.
    pub fn includes_capture(self, part: &api::Part) -> bool {
        let part = part.part();
        let includes = |key: PartKey| {
            key.stream() == self.capture.stream() && key.version() >= self.capture.version()
        };
        includes(part.key())
            || part
                .ancestry()
                .iter()
                .rev()
                .take_while(|link| link.restored)
                .any(|link| includes(link.source))
    }

    pub fn current(self, part: &api::Part) -> bool {
        self.bound
            && self.stream == part.part().key().stream()
            && self.includes_capture(part)
            && self.origin == part.part().unchanged_origin()
    }
}

#[derive(Clone)]
pub struct Finding<T> {
    pub(crate) source: Source,
    pub(crate) info: T,
}

impl<T> Finding<T> {
    pub(crate) fn children<U: Clone>(&self, rows: &[U]) -> Vec<Finding<U>> {
        rows.iter().map(|info| self.child(info)).collect()
    }

    fn child<U: Clone>(&self, info: &U) -> Finding<U> {
        Finding {
            source: self.source,
            info: info.clone(),
        }
    }
}

impl Finding<model::FeatureDetails> {
    fn verified_regions(&self) -> api::Result<Vec<api::FeatureFaces>> {
        use api::FeatureStatus::*;
        let reason = match self.info.occlusion_status {
            Complete | Partial => return Ok(self.children(&self.info.occluded)),
            Disabled => "occlusion was disabled. Rerun part.features(occlusion=True)".to_owned(),
            Failed => format!(
                "occlusion failed. Check skipped() for details: {}",
                self.info.skipped_messages.join(", ")
            ),
        };
        Err(api::ModelError::new(
            api::ErrorKind::FeatureUnavailable,
            "occluded",
            reason,
        ))
    }

    pub(crate) fn incomplete(&self) -> Option<String> {
        matches!(
            self.info.status,
            api::FeatureStatus::Partial | api::FeatureStatus::Failed
        )
        .then(|| {
            format!(
                "Feature search {:?}. {}. Check skipped() for details.",
                self.info.status,
                self.info
                    .skipped_messages
                    .first()
                    .map_or("Unknown cause", String::as_str)
            )
        })
    }

    pub(crate) fn occlusion_warning(&self) -> Option<String> {
        (self.info.occlusion_status == api::FeatureStatus::Partial).then(|| {
            "Occlusion coverage is partial. Check skipped() before relying on the result.".into()
        })
    }

    pub fn build(part: &api::Part, chord: f64, angle: f64, occlusion: bool) -> api::Result<Self> {
        let info = part.features_with_occlusion(chord, angle, occlusion)?;
        let capture = part.part().key();
        Ok(Self {
            source: Source {
                capture,
                origin: part.part().unchanged_origin(),
                stream: capture.stream(),
                bound: true,
            },
            info,
        })
    }
}

/// Historical measurements and tracked geometry for one definition in local coordinates.
#[class(wraps = api::Features, identity_copy)]
impl Features {
    fn holes(&self) -> Vec<api::Hole> {
        self.children(&self.info.holes)
    }
    fn thin_walls(&self) -> Vec<api::ThinWall> {
        self.children(&self.info.thin_walls)
    }
    /// True only on the same definition without edits since capture.
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }
    fn status(&self) -> api::FeatureStatus {
        self.info.status
    }
    fn occlusion_status(&self) -> api::FeatureStatus {
        self.info.occlusion_status
    }
    fn occlusion_enabled(&self) -> bool {
        self.info.occlusion_status != api::FeatureStatus::Disabled
    }
    fn chord(&self) -> f64 {
        self.info.chord
    }
    fn angle(&self) -> f64 {
        self.info.angle
    }
    fn skipped(&self) -> Vec<String> {
        self.info.skipped_messages.clone()
    }
    fn threads(&self) -> Vec<api::Thread> {
        self.children(&self.info.threads)
    }
    fn pockets(&self) -> Vec<api::Pocket> {
        self.children(&self.info.pockets)
    }
    fn fillets(&self) -> Vec<api::Fillet> {
        self.children(&self.info.fillets)
    }
    fn chamfers(&self) -> Vec<api::Chamfer> {
        self.children(&self.info.chamfers)
    }
    /// Connected groups covering every fillet chain and chamfer once, together with joining corner
    /// or fillet-end patches. Pass `blend.faces()` to `part.remove_faces(...)` to try removing a
    /// group in one call; a group is a candidate selection rather than a promise that removal
    /// succeeds (S-blends with no step wall and half cylinders are expected refusals, and a group
    /// can miss a face that removal needs, which the refusal then names).
    fn blends(&self) -> Vec<api::Blend> {
        self.children(&self.info.blends)
    }
    fn sharp_corners(&self) -> Vec<api::SharpCorner> {
        self.children(&self.info.sharp_corners)
    }
    /// Verified occluded regions. Warns for partial coverage and raises if unavailable.
    #[bind(warning = self.0.occlusion_warning())]
    fn occluded(&self) -> api::Result<Vec<api::FeatureFaces>> {
        self.verified_regions()
    }
    /// Records skipped during recognition. Preparation diagnostics are reported separately.
    fn recognition_skipped(&self) -> Vec<api::FeatureSkipped> {
        self.children(&self.info.skipped)
    }
    fn preparation_skipped(&self) -> Vec<api::FeatureDiagnostic> {
        self.children(&self.info.preparation_skipped)
    }
    fn stage_failures(&self) -> Vec<api::FeatureStageFailure> {
        self.info.stage_failures.clone()
    }
}

/// A hole found in a part.
#[class(wraps = api::Hole, list, identity_copy)]
impl Hole {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }

    fn faces(&self) -> Vec<api::Face> {
        self.info.faces.to_vec()
    }

    fn axis(&self) -> api::Result<api::Axis> {
        Ok(self.info.axis)
    }

    fn entry(&self) -> api::Point3 {
        self.info.axis.origin()
    }

    fn depth(&self) -> f64 {
        self.info.depth
    }

    fn diameter(&self) -> f64 {
        self.info.diameter
    }

    fn kind(&self) -> String {
        format!("{:?}", self.info.kind)
    }

    /// Raises FeatureUnavailableError if the entry ray was inconclusive.
    fn entry_occluded(&self) -> api::Result<bool> {
        self.info.entry_occluded.ok_or_else(|| {
            api::ModelError::new(
                api::ErrorKind::FeatureUnavailable,
                "entry_occluded",
                "The entry ray was inconclusive. Check skipped() on the feature search.",
            )
        })
    }

    /// Raises FeatureUnavailableError if the exit ray was inconclusive.
    fn exit_occluded(&self) -> api::Result<bool> {
        self.info.exit_occluded.ok_or_else(|| {
            api::ModelError::new(
                api::ErrorKind::FeatureUnavailable,
                "exit_occluded",
                "The exit ray was inconclusive. Check skipped() on the feature search.",
            )
        })
    }

    fn steps(&self) -> Vec<api::HoleStep> {
        self.children(&self.info.sections)
    }

    /// The cosmetic thread that taps it, as `Features.threads()` lists it; None where none does.
    fn thread(&self) -> Option<api::Thread> {
        self.info.thread.as_ref().map(|thread| self.child(thread))
    }

    /// The possible thread on its faces, as `Part.possible_threads()` lists it, with the guesses
    /// at its thread; None where there is none, and for a hole read back from a pickle.
    fn possible_thread(&self) -> Option<api::PossibleThread> {
        self.info.possible_thread.clone()
    }
}

/// One section of a hole, in order from its entry.
#[class(wraps = api::HoleStep, identity_copy)]
impl HoleStep {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }

    fn faces(&self) -> Vec<api::Face> {
        self.info.faces.to_vec()
    }

    fn kind(&self) -> String {
        format!("{:?}", self.info.kind)
    }

    fn min_radius(&self) -> Option<f64> {
        self.info
            .min_diameter
            .or(self.info.diameter)
            .map(|d| d / 2.)
    }

    fn max_radius(&self) -> Option<f64> {
        self.info
            .max_diameter
            .or(self.info.diameter)
            .map(|d| d / 2.)
    }

    fn depth(&self) -> Option<f64> {
        self.info.depth
    }

    fn start(&self) -> f64 {
        self.info.start
    }

    fn length(&self) -> f64 {
        self.info.length
    }

    fn half_angle(&self) -> Option<f64> {
        self.info.half_angle_radians
    }

    fn tip_angle(&self) -> Option<f64> {
        self.info.tip_angle_radians
    }
}

/// Two faces separated by a thin region of material.
#[class(wraps = api::ThinWall, list, identity_copy)]
impl ThinWall {
    fn is_current(&self, part: &api::Part) -> bool {
        self.source.current(part)
    }

    fn faces(&self) -> Vec<api::Face> {
        self.info.faces.to_vec()
    }

    fn thickness(&self) -> f64 {
        self.info.thickness
    }

    fn nearest_points(&self) -> Vec<api::Point3> {
        self.info.points.to_vec()
    }
}

#[test]
fn a_partial_search_warns_and_keeps_verified_regions() -> api::Result<()> {
    let mut part = api::Part::cuboid(10., 10., 10., None)?;
    part.cut(&api::Part::cuboid(2., 2., 2., None)?)?;
    let mut found = api::Features::build(&part, 0.1, 15., true)?;
    assert!(found.occlusion_warning().is_none());
    let verified = found.verified_regions()?;
    assert_eq!(verified.len(), 1);
    found.info.occlusion_status = api::FeatureStatus::Partial;
    assert!(found.occlusion_warning().is_some());
    let partial = found.verified_regions()?;
    assert_eq!(partial.len(), 1);
    assert_eq!(partial[0].info, verified[0].info);
    Ok(())
}
