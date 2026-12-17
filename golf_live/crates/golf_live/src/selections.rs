/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Selections given on the command line as JSON, as `golf pick` and `golf inspect` write them.

use std::path::Path;

use golf_live_protocol::EntitySelection;
use golf_live_protocol::PlacedHighlight;
use serde_json::Value;

/// Why a command-line entity could not be read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ReadError {
    #[error("{text:?} is not a selection as golf pick and inspect write it: {source}")]
    Json {
        text: String,
        source: serde_json::Error,
    },
    #[error(transparent)]
    Id(#[from] golf_session::SelectionError),
}

/// The selections `text` gives, as one JSON object or a list of them; `None` where it is not JSON.
pub(crate) fn read(text: &str) -> Option<Result<Vec<EntitySelection>, ReadError>> {
    let trimmed = text.trim_start();
    let error = |source| ReadError::Json {
        text: text.to_owned(),
        source,
    };
    match trimmed.chars().next()? {
        '{' => Some(
            serde_json::from_str(trimmed)
                .map(|s| vec![s])
                .map_err(error),
        ),
        '[' => Some(serde_json::from_str(trimmed).map_err(error)),
        _ => None,
    }
}

/// The stable ids that are not JSON, and the selections the others give. A record key, alone or
/// in a list, is refused with how to give the entity instead.
pub(crate) fn split(texts: Vec<String>) -> Result<(Vec<String>, Vec<EntitySelection>), ReadError> {
    texts.into_iter().try_fold(
        (Vec::new(), Vec::new()),
        |(mut ids, mut selections), text| {
            match read(&text) {
                Some(read) => selections.extend(read?),
                None => {
                    golf_session::public_entity_id(&text)?;
                    ids.push(text);
                }
            }
            Ok((ids, selections))
        },
    )
}

/// Render arguments with each selection in `highlight` replaced by the placement and record it
/// names in the saved model, in `placed_highlights`.
pub(crate) fn place_highlights(
    root: &Path,
    model: Option<&Path>,
    mut arguments: Value,
) -> anyhow::Result<Value> {
    let texts = match arguments["highlight"].as_array() {
        Some(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>(),
        None => return Ok(arguments),
    };
    let (ids, selections) = split(texts)?;
    if selections.is_empty() {
        return Ok(arguments);
    }
    let saved = crate::model_artifacts::SavedModel::read(root, model)?;
    let session = saved.session(root)?;
    let placed = selections
        .iter()
        .map(|selection| {
            let resolved = session
                .resolve_selection(selection)
                .map_err(|error| error.reply())?;
            Ok(PlacedHighlight {
                part: resolved.drawn_key,
                id: resolved.entity.to_string(),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    arguments["highlight"] = serde_json::json!(ids);
    arguments["placed_highlights"] = serde_json::to_value(placed)?;
    arguments["selection_fingerprint"] = serde_json::json!(saved.fingerprint);
    Ok(arguments)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn selection() -> Value {
        json!({"schema": "golf.selection.v1", "model": "bracket", "fingerprint": "f",
            "definition": "d", "id": "Face#3@h", "occurrence": {"root": "r", "path": ["p"]}})
    }

    /// Stable face ids numbered `numbers`, of one part's history.
    fn stable<const N: usize>(numbers: [u32; N]) -> [String; N] {
        let id = golf::modelling_api::Part::cuboid(1., 1., 1., None)
            .expect("a box")
            .faces()[0]
            .stable_entity_id();
        numbers.map(|n| format!("Face#{n}@{}", id.history))
    }

    #[test]
    fn ids_and_json_selections_are_told_apart() {
        let [three, four] = stable([3, 4]);
        let (ids, selections) = split(vec![
            three.clone(),
            selection().to_string(),
            json!([selection(), selection()]).to_string(),
            four.clone(),
        ])
        .expect("ids and selections");
        assert_eq!(ids, [three, four]);
        assert_eq!(selections.len(), 3);
        assert_eq!(selections[0].id, "Face#3@h");
    }

    #[test]
    fn a_record_key_among_stable_ids_is_refused_with_the_diagnostic_route() {
        let [three] = stable([3]);
        let error = split(vec![three, "Face(3v1)".into()])
            .expect_err("a record key is not a public id")
            .to_string();
        assert!(
            error.contains("--debug-record-key 'Face(3v1)'") && error.contains("stable id"),
            "{error}"
        );
        assert!(matches!(
            split(vec!["Face#x".into()]),
            Err(ReadError::Id(golf_session::SelectionError::Id(_)))
        ));
    }

    #[test]
    fn a_selection_with_a_name_or_another_schema_is_refused() {
        let mut named = selection();
        named["name"] = json!("bore");
        let mut later = selection();
        later["schema"] = json!("golf.selection.v2");
        for text in [named.to_string(), later.to_string(), "{".into()] {
            assert!(split(vec![text]).is_err());
        }
    }
}
