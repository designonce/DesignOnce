// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

use std::io;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RendererStage {
    pub status: String,
    pub error: Option<String>,
    pub generation: String,
    pub catalog_id: Option<String>,
    pub page: String,
    pub at: u64,
}

pub(crate) fn failure_message(reason: &str) -> String {
    format!(
        "Renderer stage failed: {reason}. Fix or restart the local stage first (`golf live status`, then `golf live open` or `golf setup diagnose`). For a repairable local stage, do not show images in place of the stage. Only if golf reports that no local renderer can run, use `golf render --cpu-fallback` and share its images."
    )
}

pub(crate) fn parse(value: &Value, generation: &str, at: u64) -> io::Result<RendererStage> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "invalid renderer stage report");
    let page = value["page"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .ok_or_else(bad)?;
    if value["action"] != "project_display"
        || generation.is_empty()
        || value["generation"].as_str() != Some(generation)
    {
        return Err(bad());
    }
    if value["renderer"].as_object().is_none_or(|renderer| {
        renderer.len() != 2 || !renderer.contains_key("status") || !renderer.contains_key("error")
    }) {
        return Err(bad());
    }
    let catalog_id = match value.get("catalog_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if !id.is_empty() && id.len() <= 256 => Some(id.clone()),
        _ => return Err(bad()),
    };
    let status = value["renderer"]["status"].as_str().ok_or_else(bad)?;
    let error = match (status, &value["renderer"]["error"]) {
        ("ready", Value::Null) => None,
        ("failed", Value::String(s))
            if !s.trim().is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control) =>
        {
            Some(s.clone())
        }
        _ => return Err(bad()),
    };
    let models = value["models"].as_object().ok_or_else(bad)?;
    if models
        .values()
        .any(|v| !v.as_str().is_some_and(crate::page::valid_sha))
    {
        return Err(bad());
    }
    Ok(RendererStage {
        status: status.to_owned(),
        error,
        generation: generation.to_owned(),
        catalog_id,
        page: page.to_owned(),
        at,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn validates_report_and_exact_failure_text() {
        let mut report = json!({"action":"project_display", "page":"stage", "generation":"fresh", "catalog_id":null,
            "models":{}, "renderer":{"status":"failed", "error":"WebGL context lost"}});
        let stage = parse(&report, "fresh", 123).expect("fresh failure report is valid");
        assert_eq!(stage.at, 123);
        assert_eq!(
            failure_message(
                stage
                    .error
                    .as_deref()
                    .expect("failure report includes an error")
            ),
            "Renderer stage failed: WebGL context lost. Fix or restart the local stage first (`golf live status`, then `golf live open` or `golf setup diagnose`). For a repairable local stage, do not show images in place of the stage. Only if golf reports that no local renderer can run, use `golf render --cpu-fallback` and share its images."
        );
        assert!(parse(&report, "old", 123).is_err());
        report["renderer"]["error"] = json!(null);
        assert!(parse(&report, "fresh", 123).is_err());
        report["renderer"]["status"] = json!("ready");
        assert!(parse(&report, "fresh", 123).is_ok());
    }
}
