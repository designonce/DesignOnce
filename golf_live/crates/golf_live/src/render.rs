/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `golf render`: Cinema JS draws the images, on a page the user has open, else on golf live
//! open's headless page, else in a one-off headless browser. golf_render draws them only when no
//! browser can and `--cpu-fallback` is given.

pub(crate) mod browser;

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use serde_json::Value;
use serde_json::json;

use crate::model_artifacts;
use crate::server::Outcome;
use crate::settings::RendererChoice;
use crate::settings::Settings;

/// Why the live page drew nothing, where golf-live's live process gave no reason.
pub(crate) const NO_PAGE: &str = "no live page is open";
/// Why golf live open's pages drew nothing where it does not run.
const NO_SERVER: &str = "golf live open is not running";

#[derive(Debug, thiserror::Error)]
pub(crate) enum RenderError {
    #[error(
        "no browser could draw this render with Cinema JS: {reasons}. Install Google Chrome or \
         Chromium, or set {variable} to a Chrome, Chromium or Edge executable, then render again. \
         Only where no browser can run, pass --cpu-fallback to draw with golf_render on the CPU: \
         {LACKS}.",
        variable = browser::BROWSER_VARIABLE
    )]
    NoBrowser { reasons: String },
    #[error("nothing drew this render: {0}")]
    NoRenderer(String),
    #[error("the render's images are not named")]
    Unnamed,
    #[error("{sent} images came for a render of {expected}")]
    Count { sent: usize, expected: usize },
}

/// What golf_render's images lack, beside Cinema JS's.
const LACKS: &str = "its images differ from Cinema JS's: no anti-aliasing (jagged one-pixel edges), \
                     flat shading from one light with no material lighting, no perspective \
                     camera, flat unlit section caps and none on faint parts, faint parts' back \
                     faces drawn only where highlighted, and tighter framing";

/// What golf_render's images of `request`, a resolved render, lack beside Cinema JS's.
fn lacks(request: &Value) -> String {
    let mut lacks = vec![
        "no anti-aliasing (jagged one-pixel edges)",
        "flat shading from one light with no material lighting",
        "no perspective camera",
        "tighter framing",
    ];
    let has = |name: &str| {
        request[name]
            .as_array()
            .is_some_and(|list| !list.is_empty())
    };
    if has("section") {
        lacks.push("flat unlit section caps");
        if has("faint") {
            lacks.push("no section caps on faint parts");
        }
    }
    if has("faint") {
        lacks.push("faint parts' back faces drawn only where highlighted");
    }
    format!(
        "golf_render drew these images: unlike Cinema JS, it has {}",
        lacks.join(", ")
    )
}

/// One `golf render` of a saved model into `folder`.
pub(crate) struct Render<'a> {
    pub root: &'a Path,
    pub settings: &'a Settings,
    pub model: PathBuf,
    pub folder: PathBuf,
    pub arguments: Value,
    pub cpu_fallback: bool,
    /// [`browser::BROWSER_VARIABLE`]'s value.
    pub browser: Option<std::ffi::OsString>,
}

impl Render<'_> {
    /// The worker's reply to this render with no renderer: the images' names and the resolved
    /// request, with no image drawn.
    pub(crate) fn plan(&self) -> anyhow::Result<Value> {
        self.worker(RendererChoice::None)
    }

    fn worker(&self, renderer: RendererChoice) -> anyhow::Result<Value> {
        let mut settings = self.settings.clone();
        settings.renderer.value = renderer;
        model_artifacts::render(
            self.root,
            &settings,
            self.model.clone(),
            &self.folder,
            &self.arguments,
        )
    }

    /// Writes the images of the render that `result` plans into its folder: the page's in
    /// `outcome` when a page drew them, else a one-off headless browser's where golf live open's
    /// headless page was not tried. Where no browser drew them, it is an error, unless
    /// `--cpu-fallback` was given: then golf_render draws them. `renderer.skipped` says why each
    /// renderer before the one that drew them was not used.
    pub(crate) fn finish(&self, result: &mut Value, outcome: &Outcome) -> anyhow::Result<()> {
        let targets = result["images"]
            .as_array()
            .ok_or(RenderError::Unnamed)?
            .iter()
            .map(|image| image["file"].as_str().map(|file| self.folder.join(file)))
            .collect::<Option<Vec<_>>>()
            .ok_or(RenderError::Unnamed)?;
        let page = &outcome.value["renderer"];
        let mut skipped = page["skipped"].as_array().cloned().unwrap_or_default();
        if page["name"] == "cinema-js" {
            match from_page(outcome, &targets) {
                Ok(()) => {
                    drawn(result, page.clone(), &targets);
                    return Ok(());
                }
                Err(error) => {
                    let source = page["source"].as_str().unwrap_or("live page");
                    skipped.push(json!({"renderer": source, "reason": format!("{error:#}")}));
                }
            }
        }
        if skipped.is_empty() {
            let reason = page["page_error"].as_str().unwrap_or(NO_SERVER);
            skipped.push(json!({"renderer": "live page", "reason": reason}));
        }
        // Where golf live open's headless page could not draw it, a one-off browser cannot either.
        if !skipped
            .iter()
            .any(|skip| skip["renderer"] == "headless live page")
        {
            match self.in_browser(result, targets.len()) {
                Ok((browser, drawn_by)) => {
                    write_all(&drawn_by.pngs, &targets)?;
                    let mut renderer = json!({"name": "cinema-js", "source": "headless browser",
                        "browser": browser, "skipped": skipped});
                    if let Some(gpu) = drawn_by.gpu {
                        renderer["gpu"] = json!(gpu);
                    }
                    drawn(result, renderer, &targets);
                    return Ok(());
                }
                Err(error) => skipped
                    .push(json!({"renderer": "headless browser", "reason": format!("{error:#}")})),
            }
        }
        let reasons = skipped
            .iter()
            .filter_map(|skip| {
                Some(format!(
                    "{}: {}",
                    skip["renderer"].as_str()?,
                    skip["reason"].as_str()?
                ))
            })
            .collect::<Vec<_>>()
            .join("; ");
        if !self.cpu_fallback {
            return Err(RenderError::NoBrowser { reasons }.into());
        }
        if self.settings.renderer.value == RendererChoice::None {
            return Err(RenderError::NoRenderer(format!(
                "{reasons}; the renderer setting is none, so golf_render did not draw it"
            ))
            .into());
        }
        let mut cpu = self.worker(RendererChoice::Cpu)?;
        cpu["renderer"]["skipped"] = json!(skipped);
        cpu["renderer"]["note"] = json!(lacks(&result["resolved_render"]));
        *result = cpu;
        Ok(())
    }

    /// The images of the render `result` plans, drawn by Cinema JS in a one-off headless browser,
    /// and that browser.
    fn in_browser(
        &self,
        result: &Value,
        expected: usize,
    ) -> anyhow::Result<(PathBuf, browser::Drawn)> {
        let browser = browser::find(
            self.browser.clone(),
            std::env::var_os("PATH"),
            &browser::installed(),
        )?;
        let saved = model_artifacts::SavedModel::read(self.root, Some(&self.model))?;
        anyhow::ensure!(
            result["model_fingerprint"].as_str() == Some(saved.fingerprint.as_str()),
            "The saved model changed. Run golf render again."
        );
        let transfer = model_artifacts::public_transfer(&saved.group)?;
        let drawn = browser::render(&browser, transfer, &result["resolved_render"], expected)?;
        Ok((browser, drawn))
    }
}

/// Writes the live page's images, in `outcome`, to `targets`.
fn from_page(outcome: &Outcome, targets: &[PathBuf]) -> anyhow::Result<()> {
    let pngs = outcome
        .images
        .iter()
        .map(|image| {
            std::fs::read(image)
                .with_context(|| format!("reading the live page's image {}", image.display()))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    write_all(&pngs, targets)
}

/// Gives `result` the `renderer` that drew its images, now at `targets`. The worker's warnings
/// are about the meshes it would draw, not these images.
fn drawn(result: &mut Value, renderer: Value, targets: &[PathBuf]) {
    let paths = result["images"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(targets)
        .filter_map(|(image, target)| Some((image["file"].as_str()?.to_owned(), json!(target))))
        .collect::<serde_json::Map<_, _>>();
    result["paths"] = Value::Object(paths);
    result["renderer"] = renderer;
    if let Some(result) = result.as_object_mut() {
        result.remove("warnings");
    }
}

/// Writes each of `pngs` to the file at the same place in `targets`: each goes to a temporary
/// file beside its target first, and the targets change only once every one is written.
fn write_all(pngs: &[Vec<u8>], targets: &[PathBuf]) -> anyhow::Result<()> {
    if pngs.len() != targets.len() {
        return Err(RenderError::Count {
            sent: pngs.len(),
            expected: targets.len(),
        }
        .into());
    }
    let copies = pngs
        .iter()
        .zip(targets)
        .map(|(png, target)| {
            let folder = target.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(folder)?;
            let mut copy = tempfile::NamedTempFile::new_in(folder)?;
            std::io::Write::write_all(&mut copy, png)?;
            Ok((copy, target))
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    copies
        .into_iter()
        .try_for_each(|(copy, target)| copy.persist(target).map(drop).map_err(|e| e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        folder: tempfile::TempDir,
        settings: Settings,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                folder: tempfile::tempdir().expect("a project"),
                settings: Settings::resolve(&Default::default(), &|_| None, &Default::default())
                    .expect("default settings"),
            }
        }

        fn render(&self, cpu_fallback: bool) -> Render<'_> {
            Render {
                root: self.folder.path(),
                settings: &self.settings,
                model: self.folder.path().join("build/absent"),
                folder: self.folder.path().join("build/renders/absent"),
                arguments: json!({}),
                cpu_fallback,
                browser: Some("none".into()),
            }
        }
    }

    fn plan() -> Value {
        json!({"images": [{"file": "view_1_iso.png", "view": "iso"}],
            "renderer": {"name": "none"}, "warnings": ["Face(3v1) is not drawn"],
            "resolved_render": {"views": ["iso"]}})
    }

    #[test]
    fn with_no_browser_a_render_says_why_how_to_get_one_and_what_the_flag_gives() {
        let f = Fixture::new();
        let mut result = plan();
        let error = f
            .render(false)
            .finish(
                &mut result,
                &Outcome::ok(json!({"renderer": {"name": "none"}})),
            )
            .expect_err("no browser drew it");
        assert_eq!(
            error.to_string(),
            format!(
                "no browser could draw this render with Cinema JS: live page: {NO_SERVER}; \
                 headless browser: {variable} is none. Install Google Chrome or Chromium, or set \
                 {variable} to a Chrome, Chromium or Edge executable, then render again. Only \
                 where no browser can run, pass --cpu-fallback to draw with golf_render on the \
                 CPU: {LACKS}.",
                variable = browser::BROWSER_VARIABLE
            )
        );
        assert!(!f.folder.path().join("build/renders").exists());
    }

    #[test]
    fn where_golf_live_open_tried_its_headless_page_no_one_off_browser_starts() {
        let mut f = Fixture::new();
        f.settings.renderer.value = RendererChoice::None;
        let outcome = Outcome::ok(json!({"renderer": {"name": "none", "skipped": [
            {"renderer": "live page", "reason": NO_PAGE},
            {"renderer": "headless live page", "reason": "the page crashed"}]}}));
        let error = f
            .render(true)
            .finish(&mut plan(), &outcome)
            .expect_err("golf_render is off");
        assert_eq!(
            error.to_string(),
            format!(
                "nothing drew this render: live page: {NO_PAGE}; headless live page: the page \
                 crashed; the renderer setting is none, so golf_render did not draw it"
            )
        );
    }

    #[test]
    fn the_page_images_are_used_with_or_without_the_flag() {
        for cpu_fallback in [false, true] {
            let f = Fixture::new();
            let capture = f.folder.path().join("capture.png");
            std::fs::write(&capture, b"\x89PNG\r\n\x1a\npage").expect("the page's image");
            let renderer = json!({"name": "cinema-js", "source": "headless live page",
                "gpu": "swiftshader", "skipped": [{"renderer": "live page", "reason": NO_PAGE}]});
            let outcome = Outcome {
                value: json!({"renderer": renderer}),
                images: vec![capture],
                error: false,
            };
            let mut result = plan();
            f.render(cpu_fallback)
                .finish(&mut result, &outcome)
                .expect("the page drew it");
            let target = f.folder.path().join("build/renders/absent/view_1_iso.png");
            assert_eq!(
                std::fs::read(&target).expect("the image"),
                b"\x89PNG\r\n\x1a\npage"
            );
            assert_eq!(result["renderer"], renderer);
            assert_eq!(result["paths"], json!({"view_1_iso.png": target}));
            assert_eq!(result.get("warnings"), None);
        }
    }

    #[test]
    fn with_golf_render_off_the_flag_lists_each_renderer_skipped_and_why() {
        let mut f = Fixture::new();
        // golf_render is turned off, so the error lists each renderer skipped, and why.
        f.settings.renderer.value = RendererChoice::None;
        let mut result = plan();
        let error = f
            .render(true)
            .finish(
                &mut result,
                &Outcome::ok(json!({"renderer": {"name": "none", "page_error": NO_PAGE}})),
            )
            .expect_err("nothing drew it");
        assert_eq!(
            error.to_string(),
            format!(
                "nothing drew this render: live page: {NO_PAGE}; headless browser: \
                 {} is none; the renderer setting is none, so golf_render did not draw it",
                browser::BROWSER_VARIABLE
            )
        );
    }

    #[test]
    fn page_images_that_cannot_be_read_are_skipped() {
        let mut f = Fixture::new();
        f.settings.renderer.value = RendererChoice::None;
        let missing = f.folder.path().join("missing.png");
        let outcome = Outcome {
            value: json!({"renderer": {"name": "cinema-js", "source": "live page"}}),
            images: vec![missing.clone()],
            error: false,
        };
        let error = f
            .render(true)
            .finish(&mut plan(), &outcome)
            .expect_err("golf_render is off");
        assert!(
            error.to_string().starts_with(&format!(
                "nothing drew this render: live page: reading the live page's image {}: ",
                missing.display()
            )),
            "{error}"
        );
        assert!(
            error.to_string().ends_with(&format!(
                "; headless browser: {} is none; the renderer setting is none, so golf_render did \
                 not draw it",
                browser::BROWSER_VARIABLE
            )),
            "{error}"
        );
    }

    #[test]
    fn the_note_names_what_golf_render_lacks_for_the_request() {
        let plain = lacks(&json!({"views": ["iso"]}));
        assert_eq!(
            plain,
            "golf_render drew these images: unlike Cinema JS, it has no anti-aliasing (jagged \
             one-pixel edges), flat shading from one light with no material lighting, no \
             perspective camera, tighter framing"
        );
        let cut = lacks(&json!({"section": [[0, 0, 1, 0]], "faint": ["pin"]}));
        assert_eq!(
            cut,
            format!(
                "{plain}, flat unlit section caps, no section caps on faint parts, faint parts' \
                 back faces drawn only where highlighted"
            )
        );
    }
}
