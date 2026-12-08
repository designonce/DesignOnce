/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::de::Error;
use serde_json::Value;
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompareAssemblies {
    pub old: String,
    pub new: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "object"
    )]
    pub corrections: Option<Value>,
    #[serde(default)]
    pub options: AssemblyCompareOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssemblyCompareOptions {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "finite"
    )]
    pub default_tolerance: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "object"
    )]
    pub pair_options: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exhaustive_pair_limit: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_posting_visits: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_candidates: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_part_pairs: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_reuse_checks: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_geometry_groups: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_group_members: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_group_details: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_group_checks: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_classifications: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context_checks: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_occurrence_checks: Option<usize>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "finite"
    )]
    pub position_tolerance: Option<f64>,
    /// Radians, not the modelling API's degrees.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "finite"
    )]
    pub angle_tolerance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_candidate_details: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_alternatives: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_group_diagnostics: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parent_entity_details: Option<usize>,
}

fn object<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if !value.is_object() {
        return Err(D::Error::custom("expected an object"));
    }
    Ok(Some(value))
}

fn finite<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    let value = f64::deserialize(deserializer)?;
    if !value.is_finite() {
        return Err(D::Error::custom("expected a finite number"));
    }
    Ok(Some(value))
}

impl AssemblyCompareOptions {
    pub fn schema() -> Value {
        let mut properties: serde_json::Map<_, _> = [
            "exhaustive_pair_limit",
            "max_posting_visits",
            "max_candidates",
            "max_part_pairs",
            "max_reuse_checks",
            "max_geometry_groups",
            "max_group_members",
            "max_group_details",
            "max_group_checks",
            "max_classifications",
            "max_context_checks",
            "max_occurrence_checks",
            "max_candidate_details",
            "max_alternatives",
            "max_group_diagnostics",
            "max_parent_entity_details",
        ]
        .into_iter()
        .map(|name| (name.into(), json!({"type": "integer", "minimum": 0})))
        .collect();
        properties.insert("default_tolerance".into(), json!({"type": "number"}));
        properties.insert(
            "position_tolerance".into(),
            json!({"type": "number", "description": "Millimetres."}),
        );
        properties.insert(
            "angle_tolerance".into(),
            json!({"type": "number", "description": "Radians."}),
        );
        properties.insert(
            "pair_options".into(),
            json!({
                "type": "object",
                "description": "Complete per-pair MatchOptions, not a partial override.",
            }),
        );
        json!({"type": "object", "properties": properties, "additionalProperties": false})
    }
}
