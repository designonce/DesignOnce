/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which parts touch, overlap or are near each other, and how, as `contacts` gives them.

use golf::modelling_api as api;
use golf::modelling_api::How;
use golf::modelling_api::MeshedFaces;
use golf::modelling_api::Overlap;
use golf::modelling_api::State;
use golf_live_protocol::SelectionContext;
use serde_json::Value;
use serde_json::json;

use crate::listing::Names;
use crate::run::Shown;

/// The decimals of lengths, points and volumes in a reply.
const DECIMALS: i32 = 6;
/// The most pairs of faces listed for each pair of parts, when checking more than two parts.
pub const FACE_PAIRS: usize = 8;

/// `x` to `DECIMALS` decimals, with -0 as 0.
fn round(x: f64) -> f64 {
    let scale = 10f64.powi(DECIMALS);
    (x * scale).round() / scale + 0.
}

fn point(p: api::Point3) -> Value {
    json!(p.to_array().map(round))
}

fn box_value(b: &api::BoundingBox) -> Value {
    json!({
        "min": point(b.min),
        "max": point(b.max),
        "size": point(b.size()),
    })
}

fn state(s: State) -> &'static str {
    match s {
        State::Overlap => "overlap",
        State::Touch => "touch",
        State::Gap => "gap",
        State::Unclear => "unclear",
    }
}

/// A pair of parts in the order a reply lists them: overlaps first, then those not known, those
/// that touch, and those apart.
fn rank(s: State) -> usize {
    match s {
        State::Overlap => 0,
        State::Unclear => 1,
        State::Touch => 2,
        State::Gap => 3,
    }
}

/// The meshed faces of each part that is not empty, and a warning for each part left out as it
/// could not be meshed.
pub fn meshed<'a>(shown: &[&'a Shown]) -> (Vec<(&'a Shown, MeshedFaces)>, Vec<String>) {
    let mut warnings = Vec::new();
    let meshed = shown
        .iter()
        .filter(|s| !s.is_empty())
        .filter_map(|s| {
            let faces = s.mesh().map_err(|e| e.to_string()).and_then(|m| {
                s.world_part()
                    .and_then(|part| MeshedFaces::from_world_mesh(&s.part, &part, m, None))
                    .map_err(|e| e.to_string())
            });
            match faces {
                Ok(f) => Some((*s, f)),
                Err(e) => {
                    warnings.push(format!(
                        "{} is left out, as it could not be meshed: {e}",
                        s.name
                    ));
                    None
                }
            }
        })
        .collect();
    (meshed, warnings)
}

/// A warning for each external thread that fits threads in two or more of the other parts: a
/// bolt screwed into every part it passes through.
pub fn thread_warnings(shown: &[&Shown]) -> Vec<String> {
    let threaded = shown
        .iter()
        .filter(|s| !s.part.threads().is_empty())
        .collect::<Vec<_>>();
    if threaded.len() < 3 {
        return Vec::new();
    }
    let found = threaded
        .iter()
        .map(|s| s.world_part())
        .collect::<Result<Vec<_>, _>>()
        .and_then(|parts| {
            api::threads_fitting_several_parts(&parts.iter().map(|p| &**p).collect::<Vec<_>>())
        });
    let names = threaded.iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
    match found {
        Ok(found) => found.iter().map(|f| f.message(&names)).collect(),
        Err(e) => vec![format!("the threads that fit could not be found: {e}")],
    }
}

/// Each pair of the parts that touch, overlap, or are within `within` of each other, with how: with
/// `all`, every pair of their faces, and otherwise at most [`FACE_PAIRS`]. `contexts` gives each
/// meshed part's selection context, where it is of a saved model.
pub(crate) fn survey(
    meshed: &[(&Shown, MeshedFaces)],
    contexts: &[Option<SelectionContext>],
    within: f64,
    all: bool,
    mut warnings: Vec<String>,
) -> Value {
    let mut found = meshed
        .iter()
        .enumerate()
        .flat_map(|(i, a)| (i + 1..meshed.len()).map(move |j| ((i, a), (j, &meshed[j]))))
        .filter(|((_, (_, a)), (_, (_, b)))| a.may_be_within(b, within))
        .filter_map(|((i, (sa, a)), (j, (sb, b)))| {
            let names = [sa.name.as_str(), sb.name.as_str()];
            let ids = [(sa, i), (sb, j)].map(|(shown, at)| Names {
                context: contexts.get(at).and_then(Option::as_ref),
                ..shown.names()
            });
            match api::contacts_within(a, b, within) {
                Ok(None) => None,
                Ok(Some(c)) => Some((
                    rank(c.state),
                    pair(names, ids, &c, (!all).then_some(FACE_PAIRS)),
                )),
                Err(e) => {
                    warnings.push(format!("{} and {}: {e}", names[0], names[1]));
                    None
                }
            }
        })
        .collect::<Vec<_>>();
    found.sort_by_key(|(rank, _)| *rank);
    let count = |s: State| found.iter().filter(|(r, _)| *r == rank(s)).count();
    json!({
        "within": within,
        "parts": meshed.len(),
        "counts": {
            "overlap": count(State::Overlap),
            "unclear": count(State::Unclear),
            "touch": count(State::Touch),
            "gap": count(State::Gap),
        },
        "pairs": found.into_iter().map(|(_, p)| p).collect::<Vec<_>>(),
        "warnings": warnings,
    })
}

/// A pair of parts or sets of faces as a reply gives it, with each part's selection context in
/// `selection_contexts` where either has one. With a `limit`, at most that many pairs of faces,
/// leaving out those that meet only at an edge and the nearest points of parts that touch or
/// overlap; without one, everything.
pub(crate) fn pair(
    names: [&str; 2],
    ids: [Names<'_>; 2],
    c: &api::Contacts,
    limit: Option<usize>,
) -> Value {
    let mut value = json!({
        "parts": names,
        "state": state(c.state),
        "distance": round(c.nearest.distance),
    });
    if ids.iter().any(|names| names.context.is_some()) {
        value["selection_contexts"] = json!(ids.map(|names| names.context));
    }
    if limit.is_none() || c.state == State::Gap {
        value["points"] = json!(c.nearest.points.map(point));
        set_faces(&mut value, ids, c.nearest.faces);
    }
    match &c.overlap {
        Overlap::Volume {
            volume,
            bounding_box,
        } if *volume > 0. => {
            value["overlap"] = json!({
                "volume": round(*volume),
                "bounding_box": bounding_box.as_ref().map(box_value),
            });
        }
        Overlap::Inside { inner } => value["overlap"] = json!({ "inside": names[*inner] }),
        Overlap::Failed {
            error,
            estimate: None,
        } => {
            value["overlap"] = json!({
                "error": error.to_string(),
                "golf": crate::model_error::detail(error, &ids.map(|names| names.owner)),
            });
        }
        Overlap::Failed {
            error,
            estimate: Some(e),
        } => {
            value["overlap"] = json!({
                "volume": round(e.volume),
                "estimated": true,
                "uncertainty": round(e.uncertainty),
                "bounding_box": e.bounding_box.as_ref().map(box_value),
                "error": error.to_string(),
                "golf": crate::model_error::detail(error, &ids.map(|names| names.owner)),
            });
        }
        _ => {}
    }
    let (listed, edges): (Vec<_>, Vec<_>) = c
        .faces
        .iter()
        .partition(|f| limit.is_none() || f.how != How::Edge);
    let shown = limit.unwrap_or(listed.len()).min(listed.len());
    value["contacts"] = listed[..shown]
        .iter()
        .map(|f| face_pair(f, ids, limit.is_none()))
        .collect();
    if listed.len() > shown {
        value["more_contacts"] = json!(listed.len() - shown);
    }
    if !edges.is_empty() {
        value["edge_contacts"] = json!(edges.len());
    }
    if !c.warnings.is_empty() {
        value["warnings"] = json!(c.warnings);
    }
    value
}

/// The faces' stable ids in `faces`, `null` where one has none, and their exact records in
/// `debug_records`.
fn set_faces(value: &mut Value, ids: [Names<'_>; 2], faces: [api::ModellingFace; 2]) {
    value["faces"] = json!([
        ids[0].of(faces[0].debug_record_key()),
        ids[1].of(faces[1].debug_record_key())
    ]);
    value["debug_records"] = json!(faces.map(|f| f.debug_record_key().to_string()));
}

fn face_pair(f: &api::FaceContact, ids: [Names<'_>; 2], points: bool) -> Value {
    let mut value = json!({
        "kinds": f.kinds.map(|k| format!("{k:?}")),
        "distance": round(f.distance),
    });
    set_faces(&mut value, ids, f.faces);
    if points {
        value["points"] = json!(f.points.map(point));
    }
    if !f.settled {
        value["settled"] = json!(false);
    }
    match &f.how {
        How::Coaxial { radii, gap } => {
            value["how"] = json!("coaxial");
            value["radii"] = json!(radii.map(round));
            if let Some(gap) = gap {
                value["radial_gap"] = json!(round(*gap));
            }
        }
        How::Facing { normal, gap } => {
            value["how"] = json!("facing");
            value["normal"] = point(*normal);
            value["gap"] = json!(round(*gap));
        }
        How::CylinderAlongPlane { gap } => {
            value["how"] = json!("cylinder_along_plane");
            value["gap"] = json!(round(*gap));
        }
        How::Crossing => value["how"] = json!("crossing"),
        How::Other => value["how"] = json!("other"),
        How::Edge => value["how"] = json!("edge"),
    }
    value
}

#[cfg(test)]
mod tests {
    use golf::modelling_api::BoundingBox;
    use golf::modelling_api::Distance;
    use golf::modelling_api::EntityId;
    use golf::modelling_api::ErrorKind;
    use golf::modelling_api::Estimate;
    use golf::modelling_api::ModelError;
    use golf::modelling_api::Point3;

    use super::*;

    #[test]
    fn an_overlap_estimated_from_the_meshes_gives_its_volume_uncertainty_box_and_error() {
        let part = api::Part::cuboid(1., 1., 1., None).expect("a box");
        let face = |id: &str| {
            part.debug_face_by_record_key(&id.parse::<EntityId>().expect("face id"))
                .expect("box face")
        };
        let contacts = api::Contacts {
            state: State::Overlap,
            nearest: Distance {
                distance: 0.,
                points: [Point3::new(1., 2., 3.); 2],
                faces: [face("Face(1v1)"), face("Face(2v1)")],
            },
            overlap: Overlap::Failed {
                error: ModelError::new(ErrorKind::Failed, "intersect", "the faces did not close"),
                estimate: Some(Estimate {
                    volume: 1.23456789,
                    bounding_box: Some(BoundingBox {
                        min: Point3::new(0., 0., 0.),
                        max: Point3::new(1., 2., 0.5),
                    }),
                    uncertainty: 0.0123456789,
                }),
            },
            faces: Vec::new(),
            warnings: Vec::new(),
        };
        assert_eq!(
            pair(["a", "b"], Default::default(), &contacts, Some(FACE_PAIRS)),
            json!({
                "parts": ["a", "b"],
                "state": "overlap",
                "distance": 0.0,
                "overlap": {
                    "volume": 1.234568,
                    "estimated": true,
                    "uncertainty": 0.012346,
                    "bounding_box": {
                        "min": [0.0, 0.0, 0.0],
                        "max": [1.0, 2.0, 0.5],
                        "size": [1.0, 2.0, 0.5],
                    },
                    "error": "intersect: the faces did not close",
                    "golf": {
                        "kind": "Failed",
                        "operation": "intersect",
                        "entities": [],
                        "debug_record_keys": [],
                        "operand_indices": [],
                    },
                },
                "contacts": [],
            })
        );
    }
}
