/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api as api;
use golf::modelling_api::Part;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::GolfErrorDetail;

use crate::run::Shown;

/// The reply for a golf error on drawn parts: `operands` are the parts in the order of the
/// operation's operands. Stable IDs are those of each part's saved definition, else of the drawn
/// part.
pub(crate) fn reply(error: &api::ModelError, operands: &[&Shown]) -> ErrorReply {
    let owners = operands
        .iter()
        .map(|shown| Some(shown.owner()))
        .collect::<Vec<_>>();
    with_owners(error, &owners)
}

pub(crate) fn with_owners(error: &api::ModelError, owners: &[Option<&Part>]) -> ErrorReply {
    let kind = match error.kind {
        api::ErrorKind::NotFound => ErrorKind::NotFound,
        _ => ErrorKind::Golf,
    };
    let mut reply = ErrorReply::new(kind, error.to_string());
    reply.details.golf = Some(detail(error, owners));
    reply
}

/// The error's entities, with the stable ID of each in the owner of its operand, in the order of
/// `owners`. A slot is `null` where the error proves no history, where its operand has no owner or
/// lacks the record, or where its operand is unknown and there is more than one.
/// With no owners, use the stable ID of each supplied handle directly.
pub(crate) fn detail(error: &api::ModelError, owners: &[Option<&Part>]) -> GolfErrorDetail {
    let operand_indices = (0..error.debug_record_keys.len())
        .map(|slot| error.operand_indices.get(slot).copied().flatten())
        .collect::<Vec<_>>();
    let entities = error
        .debug_record_keys
        .iter()
        .zip(&operand_indices)
        .enumerate()
        .map(|(slot, (&key, operand))| {
            let supplied = error.entities.get(slot).copied().flatten()?;
            if owners.is_empty() {
                return Some(supplied.stable_entity_id().to_string());
            }
            let owner = match (operand, owners) {
                (Some(index), _) => owners.get(*index)?,
                (None, [only]) => only,
                (None, _) => return None,
            };
            let handle = owner.as_ref()?.debug_entity_by_record_key(key)?;
            Some(handle.stable_entity_id().to_string())
        })
        .collect();
    GolfErrorDetail {
        kind: format!("{:?}", error.kind),
        operation: error.operation.to_owned(),
        entities,
        debug_record_keys: error
            .debug_record_keys
            .iter()
            .map(ToString::to_string)
            .collect(),
        operand_indices,
    }
}

#[cfg(test)]
mod tests {
    use golf::modelling_api::EntityId;
    use golf::modelling_api::ModelError;
    use serde_json::json;

    use super::*;

    #[test]
    fn each_slot_keeps_its_place_and_takes_the_stable_id_of_its_operands_owner() {
        let part = Part::cuboid(1., 1., 1., None).expect("a box");
        let key = |text: &str| text.parse::<EntityId>().expect("record key");
        let face = |text: &str| part.debug_face_by_record_key(&key(text)).expect("box face");
        let mut error = ModelError::new(api::ErrorKind::Failed, "intersect", "no result");
        let keys = [
            "Face(1v1)",
            "Face(2v1)",
            "Face(1v1)",
            "Face(3v1)",
            "Face(2v1)",
        ];
        error.debug_record_keys = keys.map(key).to_vec();
        error.entities = vec![
            Some(face("Face(1v1)").into()),
            Some(face("Face(2v1)").into()),
            Some(face("Face(1v1)").into()),
            None,
            Some(face("Face(2v1)").into()),
        ];
        error.operand_indices = [Some(1), Some(0), Some(1), Some(1), None].into();
        let stable = |text: &str| {
            part.debug_entity_by_record_key(key(text))
                .expect("handle")
                .stable_entity_id()
                .to_string()
        };
        let both = serde_json::to_value(detail(&error, &[None, Some(&part)])).expect("JSON");
        assert_eq!(
            both,
            json!({
                "kind": "Failed",
                "operation": "intersect",
                "entities": [stable("Face(1v1)"), null, stable("Face(1v1)"), null, null],
                "debug_record_keys": keys,
                "operand_indices": [1, 0, 1, 1, null],
            })
        );
        let one = detail(&error, &[Some(&part)]);
        assert_eq!(
            one.entities,
            [
                None,
                Some(stable("Face(2v1)")),
                None,
                None,
                Some(stable("Face(2v1)"))
            ]
        );
    }
}
