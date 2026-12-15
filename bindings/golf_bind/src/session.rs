/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Colour;
use golf_bind_macro::class;
#[cfg(feature = "python")]
use golf_live_protocol::ErrorKind;
use golf_session::Events;

use crate::__convert::invalid;
use crate::api;

#[cfg(feature = "python")]
fn json_text(operation: &'static str, text: serde_json::Result<String>) -> api::Result<String> {
    text.map_err(|e| api::ModelError::new(api::ErrorKind::Failed, operation, e.to_string()))
}

/// The parts of the committed run of a script, and what is asked about them, in requests and
/// replies of JSON.
#[class(wraps = golf_session::Session, mutable)]
impl Session {
    #[bind(constructor)]
    fn new() -> golf_session::Session {
        golf_session::Session::new()
    }

    /// A run that collects shown parts. Nothing it does changes the session.
    fn start_run(&self) -> golf_session::Run {
        self.start_run()
    }

    /// Checks the run's parts: metrics, validation, STEP and, with `preview`, the preview. The
    /// session is unchanged. `events` is called with each phase's name as it starts.
    #[bind(python_only)]
    fn check_run(
        &self,
        run: &mut golf_session::Run,
        renderer: &golf_session::Renderer,
        #[bind(default = true)] preview: bool,
        events: &mut dyn Events,
    ) -> golf_session::Reply {
        self.check_run(run, renderer, preview, events)
    }

    /// Checks the run's parts: metrics, validation and STEP, with no preview. The session is
    /// unchanged. `events` is called with each phase's name as it starts.
    #[bind(js_only)]
    fn check_run(
        &self,
        run: &mut golf_session::Run,
        events: &mut dyn Events,
    ) -> golf_session::Reply {
        self.check_run_without_preview(run, events)
    }

    /// Makes the run's parts the session's, leaving the run empty.
    fn commit(&mut self, run: &mut golf_session::Run) -> api::Result<()> {
        self.commit(run)
            .map_err(|e| invalid("commit", e.to_string()))
    }

    /// Makes the run's parts the session's if the run has parts.
    fn restore(
        &mut self,
        run: &mut golf_session::Run,
        events: &mut dyn Events,
    ) -> golf_session::Reply {
        self.restore(run, events)
    }

    /// Answers a request, as JSON with `method` and `params`: `inspect`, `features`, `validate`,
    /// `contacts`, `render`, `export` or `describe`.
    #[bind(python_only)]
    fn handle(
        &mut self,
        request: String,
        renderer: &golf_session::Renderer,
        events: &mut dyn Events,
    ) -> golf_session::Reply {
        self.handle(&request, renderer, events)
    }

    /// Answers a request, as JSON with `method` and `params`: `inspect`, `features`, `validate`,
    /// `contacts`, `export` or `describe`. It draws no images: `render` gets a bad-request reply.
    #[bind(js_only)]
    fn handle(&mut self, request: String, events: &mut dyn Events) -> golf_session::Reply {
        self.handle_without_render(&request, events)
    }

    fn names(&self) -> Vec<String> {
        self.names()
    }

    /// A fork of the part shown as `name`: edits to it never change the session's part.
    fn fork_part(&self, name: String) -> api::Result<api::Part> {
        self.fork_part(&name).unwrap_or_else(|| {
            Err(api::ModelError::new(
                api::ErrorKind::NotFound,
                "fork_part",
                format!("the session has no part {name:?}"),
            ))
        })
    }

    /// The names of the run's parts, and their transfer file, without checking them.
    fn extras(&self, run: &golf_session::Run) -> golf_session::Reply {
        golf_session::Session::extras(run)
    }
}

/// The parts one run of a script showed.
#[class(wraps = golf_session::Run, mutable)]
impl Run {
    #[bind(constructor)]
    fn new() -> golf_session::Run {
        golf_session::Run::new()
    }

    /// Marks a part as an output, with a name, a colour, a group to put it in when written
    /// together, and the numbers of solids and sheets it should have. Without a name it takes the
    /// part's own name, else `part`, `part_2` and so on. A part shown twice, or two parts with one
    /// name, is an error.
    #[allow(
        clippy::too_many_arguments,
        reason = "Python keyword arguments of show are flat"
    )]
    fn show(
        &mut self,
        part: &api::Part,
        name: Option<String>,
        colour: Option<Colour>,
        group: Option<String>,
        solids: Option<usize>,
        #[bind(default = false)] faint: bool,
        #[bind(default = false)] hidden: bool,
        highlight: Option<Vec<api::EntityHandle>>,
        #[bind(default = false)] opaque: bool,
        sheets: Option<usize>,
    ) -> api::Result<()> {
        let highlight = highlight.unwrap_or_default();
        for handle in &highlight {
            let history = match handle {
                api::EntityHandle::Face(face) => face.history(),
                api::EntityHandle::Edge(edge) => edge.history(),
                _ => return Err(invalid("show", "highlight requires face or edge handles")),
            };
            if history != Some(part.part().key().stream()) {
                return Err(api::ModelError::new(
                    api::ErrorKind::WrongPart,
                    "show",
                    "resolve the highlight on the displayed part first",
                ));
            }
        }
        let highlight = part
            .resolve(&highlight)?
            .into_iter()
            .map(api::EntityHandle::debug_record_key)
            .collect();
        self.show(
            part,
            golf_session::ShowOptions {
                name,
                colour,
                group,
                solids,
                sheets,
                style: golf_session::ShowStyle {
                    faint,
                    hidden,
                    highlight,
                    opaque,
                },
            },
        )
        .map_err(|e| invalid("show", e.to_string()))
    }

    /// Sets the display options for this run from JSON. A later call replaces the earlier one.
    fn set_display(&mut self, display_json: String) -> api::Result<()> {
        let display = serde_json::from_str(&display_json)
            .map_err(|e| invalid("set_display", e.to_string()))?;
        self.set_display(display)
            .map_err(|e| invalid("set_display", e.to_string()))
    }

    /// Shows the group's parts in their nesting, under `name` or the group's own name.
    #[bind(js_only)]
    fn show_group(
        &mut self,
        group: &api::Group,
        name: Option<String>,
        colour: Option<Colour>,
    ) -> api::Result<()> {
        self.show_group(group, name, colour)
            .map_err(|e| invalid("show", e.to_string()))
    }

    /// Marks each region of a diff as an output, in red where removed, green where added and the
    /// usual colour where common, named `<name>/removed[0]` and so on. Without a name it is `diff`,
    /// `diff_2` and so on.
    fn show_diff(&mut self, diff: &api::Diff, name: Option<String>) -> api::Result<()> {
        self.show_diff(diff, name)
            .map_err(|e| invalid("show", e.to_string()))
    }

    /// Shows clash regions as `<name>[0]` and so on, grouped under `name`, defaulting to `clash`,
    /// `clash_2`, and so on. An empty clash shows no part.
    fn show_clash(
        &mut self,
        clash: &api::Clash,
        name: Option<String>,
        colour: Option<Colour>,
    ) -> api::Result<()> {
        self.show_clash(clash, name, colour)
            .map_err(|e| invalid("show", e.to_string()))
    }

    /// The names of the parts shown, in order.
    fn names(&self) -> Vec<String> {
        self.names()
    }

    /// Draws the shown parts from JSON. Without views, uses the display view, the section's two views,
    /// the sheet's four views, or iso.
    #[bind(python_only)]
    fn render(
        &self,
        request: String,
        renderer: &golf_session::Renderer,
    ) -> api::Result<golf_session::Rendered> {
        render_local_parts(
            self,
            request,
            renderer,
            Vec::new(),
            Vec::new(),
            "[]".to_owned(),
        )
    }

    /// Draws parts with local features. `order` is a JSON array of indices into holes followed by walls.
    #[bind(python_only)]
    fn render_with_features(
        &self,
        request: String,
        renderer: &golf_session::Renderer,
        holes: Vec<api::Hole>,
        walls: Vec<api::ThinWall>,
        order: String,
    ) -> api::Result<golf_session::Rendered> {
        render_local_parts(self, request, renderer, holes, walls, order)
    }
}

#[cfg(feature = "python")]
fn render_local_parts(
    run: &golf_session::Run,
    request: String,
    renderer: &golf_session::Renderer,
    holes: Vec<api::Hole>,
    walls: Vec<api::ThinWall>,
    order: String,
) -> api::Result<golf_session::Rendered> {
    let order: Vec<usize> =
        serde_json::from_str(&order).map_err(|error| invalid("render", error.to_string()))?;
    let mut params: golf_live_protocol::Render = serde_json::from_str(&request).map_err(|error| {
            let message = if error.to_string().contains("untagged enum View") {
                "views are front, back, left, right, top, bottom, iso, or three numbers for a direction".to_owned()
            } else {
                error.to_string()
            };
            invalid("render", message)
        })?;
    if !params.sheet
        && params.views.is_none()
        && run.display().view.is_none()
        && params.section.is_empty()
        && run.display().section.is_empty()
        && order.is_empty()
    {
        params.views = Some(vec![golf_live_protocol::View::Named(
            golf_live_protocol::NamedView::Iso,
        )]);
    }
    run.chosen(params.parts.as_deref())
        .and_then(|chosen| {
            let shown = chosen.into_iter().cloned().collect::<Vec<_>>();
            if !params.show_features.is_empty() {
                return Err(golf_live_protocol::ErrorReply::new(
                    ErrorKind::BadRequest,
                    "scripts pass feature objects, not versioned feature ids",
                ));
            }
            let mut effective = golf_session::merge_display(&params, run.display());
            let mut highlights = std::collections::BTreeMap::<String, Vec<String>>::new();
            let views = order
                .iter()
                .map(|&index| {
                    let (source, feature) = if index < holes.len() {
                        let hole = &holes[index];
                        (hole.source, golf_session::FeatureRef::LocalHole(&hole.info))
                    } else {
                        let wall = walls.get(index - holes.len()).ok_or_else(|| {
                            golf_live_protocol::ErrorReply::new(
                                ErrorKind::BadRequest,
                                "invalid feature index",
                            )
                        })?;
                        (wall.source, golf_session::FeatureRef::LocalWall(&wall.info))
                    };
                    let drawn = shown.iter().find(|item| source.current(&item.part));
                    let shown_part = drawn.ok_or_else(|| {
                        let edited = shown
                            .iter()
                            .any(|item| item.part.part().key().stream() == source.stream);
                        let message = if !source.bound {
                            "the feature is detached. Use report.resolve(part) or call features() again"
                        } else if edited {
                            "the part was edited after feature analysis. \
                             Call features() again on the edited part"
                        } else {
                            "the feature's part is not drawn. Include the original part in render()"
                        };
                        golf_live_protocol::ErrorReply::new(ErrorKind::BadRequest, message)
                    })?;
                    if params.hidden.contains(&shown_part.name) || shown_part.style.hidden {
                        return Err(golf_live_protocol::ErrorReply::new(
                            ErrorKind::BadRequest,
                            "feature's part is hidden; draw it to show the feature",
                        ));
                    }
                    let view = golf_session::view_for_feature(&shown_part.part, feature)?;
                    highlights
                        .entry(shown_part.name.clone())
                        .or_default()
                        .extend(view.highlight.iter().cloned());
                    Ok(view)
                })
                .collect::<Result<Vec<_>, golf_live_protocol::ErrorReply>>()?;
            if !views.is_empty() {
                golf_session::apply_feature_views(&mut effective, &mut highlights, &views)?;
            }
            golf_session::render_parts_with_features(
                &shown,
                run.display(),
                &effective,
                &highlights,
                renderer,
                &mut golf_session::NoEvents,
            )
        })
        .map_err(|error| match error.kind {
            ErrorKind::BadRequest | ErrorKind::NotFound => invalid("render", error.message),
            _ => api::ModelError::new(api::ErrorKind::Failed, "render", error.message),
        })
}

/// The images and information from a render request.
#[class(wraps = golf_session::Rendered, python_only)]
impl Rendered {
    fn views(&self) -> Vec<golf_session::RenderedView> {
        self.views.clone()
    }

    fn sheet(&self) -> Option<Vec<u8>> {
        self.sheet.clone()
    }

    /// Tiles the views as a PNG, or returns the sheet made during rendering.
    fn sheet_png(&self) -> api::Result<Vec<u8>> {
        self.sheet_png().map_err(|error| {
            api::ModelError::new(api::ErrorKind::Failed, "render", error.to_string())
        })
    }

    /// The renderer, warnings, view labels and resolved render request as JSON.
    fn json(&self) -> api::Result<String> {
        let info = serde_json::json!({
            "renderer": self.renderer,
            "warnings": self.warnings,
            "labels": self.views.iter().map(|view| &view.label).collect::<Vec<_>>(),
            "resolved_render": self.resolved_render(),
        });
        json_text("render", serde_json::to_string(&info))
    }
}

/// A named PNG image of one view.
#[class(wraps = golf_session::RenderedView, python_only)]
impl RenderedView {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn png(&self) -> Vec<u8> {
        self.png.clone()
    }
}

/// What draws images of the session's parts.
#[class(wraps = golf_session::Renderer, python_only)]
impl Renderer {
    /// Draws on the CPU: shaded triangles and the parts' edges, without perspective.
    fn cpu() -> golf_session::Renderer {
        golf_session::Renderer::cpu()
    }

    /// Draws nothing: every image is reported unavailable.
    fn unavailable() -> golf_session::Renderer {
        golf_session::Renderer::unavailable()
    }

    /// Which renderer this is, as JSON: `{"name": "golf_render"}`, or `{"name": "none"}` for
    /// `unavailable`.
    fn describe(&self) -> api::Result<String> {
        json_text("describe", serde_json::to_string(&self.describe()))
    }
}

/// A reply: its JSON, `{"ok": ...}` or `{"error": ...}`, and the files it made, each named in the
/// JSON.
#[class(wraps = golf_session::Reply)]
impl Reply {
    fn json(&self) -> String {
        self.json()
    }

    fn outputs(&self) -> Vec<golf_session::Output> {
        self.outputs.clone()
    }

    fn is_ok(&self) -> bool {
        self.is_ok()
    }
}

/// A file a reply made, and the name the reply's JSON gives it, such as `parts/plate.step`.
#[class(wraps = golf_session::Output)]
impl Output {
    fn name(&self) -> String {
        self.name.clone()
    }

    /// `step`, `stl`, `glb` or `png`.
    fn kind(&self) -> String {
        self.kind.name().to_owned()
    }

    fn bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }
}
