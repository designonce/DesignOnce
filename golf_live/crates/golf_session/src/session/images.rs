/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the session draws: the preview, `render` requests and the scene they draw. Native only.

use std::collections::BTreeMap;

use golf::modelling_api as api;
use golf::modelling_api::CurveKind;
use golf::modelling_api::EntityId;
use golf_live_protocol as protocol;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::NamedView;
use golf_live_protocol::Phase;
use golf_live_protocol::Render;
use golf_live_protocol::SHEET_VIEWS;
use golf_live_protocol::SessionMethod;
use serde_json::Value;
use serde_json::json;

use super::Events;
use super::NoEvents;
use super::Output;
use super::OutputKind;
use super::Reply;
use super::Session;
use super::read_request;
use crate::features::FeatureLookupError;
use crate::features::parse_feature_id;
use crate::render::Renderer;
use crate::render::Scene;
use crate::render::ScenePart;
use crate::render::SceneThread;
use crate::render::Style;
use crate::render::feature_view::FeatureView;
use crate::run::DEFAULT_COLOUR;
use crate::run::Run;
use crate::run::Shown;
use crate::run::file_name;
use crate::section::MAX_SECTION_PLANES;

/// Why the parts could not be drawn.
#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error(transparent)]
    Id(#[from] crate::selection::SelectionError),
    #[error("vertices cannot be highlighted; highlight the edges or faces at them instead: {0:?}")]
    Vertices(Vec<String>),
    #[error("no drawn part has {0:?}")]
    Missing(Vec<String>),
    #[error(
        "{id} is in each of the parts {parts:?}; draw one of them with `parts`, or give the \
         selection with its occurrence, as golf pick and inspect write it"
    )]
    Ambiguous { id: String, parts: Vec<String> },
    #[error(transparent)]
    Render(#[from] crate::render::RenderError),
}

/// Each view's width and height in the preview, in pixels.
const PREVIEW_SIZE: (u32, u32) = (400, 300);

/// How many straight pieces a curved edge is drawn as.
const CURVE_PIECES: u32 = 32;

impl Session {
    /// Checks the run's parts: metrics, validation, STEP and, with `preview`, the preview. The
    /// session is unchanged; the run keeps the meshes it made.
    pub fn check_run(
        &self,
        run: &mut Run,
        renderer: &Renderer,
        preview: bool,
        events: &mut dyn Events,
    ) -> Reply {
        self.check(run, events, |run, outputs, events| match preview {
            false => json!({ "skipped": true }),
            true => {
                events.progress(Phase::Render);
                match self.preview(run, renderer) {
                    Ok((png, warnings)) => {
                        outputs.push(Output {
                            name: "preview.png".to_owned(),
                            kind: OutputKind::Png,
                            bytes: png,
                        });
                        let mut preview = json!({
                            "file": "preview.png",
                            "views": SHEET_VIEWS.map(NamedView::name),
                            "renderer": renderer.describe(),
                        });
                        if !warnings.is_empty() {
                            preview["warnings"] = json!(warnings);
                        }
                        preview
                    }
                    Err(e) => {
                        json!({ "unavailable": e.message, "renderer": renderer.describe() })
                    }
                }
            }
        })
    }

    fn preview(
        &self,
        run: &Run,
        renderer: &Renderer,
    ) -> Result<(Vec<u8>, Vec<String>), ErrorReply> {
        let params = Render {
            views: Some(SHEET_VIEWS.map(protocol::View::Named).to_vec()),
            size: [PREVIEW_SIZE.0, PREVIEW_SIZE.1],
            sheet: true,
            ..Render::default()
        };
        let rendered =
            crate::render_parts(run.shown(), run.display(), &params, renderer, &mut NoEvents)?;
        Ok((
            rendered
                .sheet
                .ok_or_else(|| ErrorReply::new(ErrorKind::Render, "preview has no sheet"))?,
            rendered.warnings,
        ))
    }

    /// Answers a request about the session's parts: `inspect`, `features`, `validate`,
    /// `contacts`, `render`, `export` or `describe`, as a JSON object with `method` and `params`.
    pub fn handle(&mut self, request: &str, renderer: &Renderer, events: &mut dyn Events) -> Reply {
        let method = match read_request(request) {
            Ok(method) => method,
            Err(reply) => return reply,
        };
        match method {
            SessionMethod::Render(p) => self.render(&p.params, renderer, events),
            SessionMethod::Describe => {
                let mut value = self.describe();
                value["renderer"] = json!(renderer.describe());
                Reply::ok(value, Vec::new())
            }
            other => self.answer(other, events),
        }
    }

    fn resolve_render(
        &mut self,
        params: &Render,
        shown: &[Shown],
    ) -> Result<(Render, BTreeMap<String, Vec<String>>), ErrorReply> {
        let mut highlights = BTreeMap::<String, Vec<String>>::new();
        if params.show_features.is_empty() {
            return Ok((params.clone(), highlights));
        }
        let mut effective = crate::render::merge_display(params, self.parts.display());
        if effective.section.len() + params.show_features.len() > MAX_SECTION_PLANES {
            return Err(ErrorReply::new(
                ErrorKind::BadRequest,
                "a section view can have at most three planes including explicit planes",
            ));
        }
        let mut feature_views = Vec::<FeatureView>::new();
        for reference in &params.show_features {
            let Some(part) = shown.iter().find(|part| part.name == reference.part) else {
                let (kind, message) = if self
                    .parts
                    .shown
                    .iter()
                    .any(|part| part.name == reference.part)
                {
                    (
                        ErrorKind::BadRequest,
                        format!(
                            "feature part {:?} is not drawn; include it in parts",
                            reference.part
                        ),
                    )
                } else {
                    (
                        ErrorKind::NotFound,
                        format!("no part named {:?}; rerun features", reference.part),
                    )
                };
                return Err(ErrorReply::new(kind, message));
            };
            if params.hidden.contains(&reference.part) || part.style.hidden {
                return Err(ErrorReply::new(
                    ErrorKind::BadRequest,
                    format!(
                        "feature part {:?} is hidden; draw it to show the feature",
                        reference.part
                    ),
                ));
            }
            // Validate the id before running an expensive analysis, including its version.
            let (_, _, version) = parse_feature_id(&reference.id)
                .map_err(|error| ErrorReply::new(ErrorKind::BadRequest, error.to_string()))?;
            let expected = self.feature_version.ok_or_else(|| {
                ErrorReply::new(
                    ErrorKind::NoVersion,
                    "no loaded version; run features first",
                )
            })?;
            if expected != version {
                return Err(ErrorReply::new(
                    ErrorKind::BadRequest,
                    format!(
                        "feature id belongs to version {version}, not version {expected}; rerun features"
                    ),
                ));
            }
            let analysis = self
                .features(&reference.part, None)
                .map_err(|error| self.feature_reply(&reference.part, &error))?;
            let feature = analysis.resolve(&reference.id).map_err(|error| {
                ErrorReply::new(
                    match error {
                        FeatureLookupError::NoSuchOrdinal(_)
                        | FeatureLookupError::UnknownPart(_) => ErrorKind::NotFound,
                        _ => ErrorKind::BadRequest,
                    },
                    error.to_string(),
                )
            })?;
            let placed = part
                .world_part()
                .map_err(|e| crate::model_error::reply(&e, &[part]))?;
            let view = crate::render::feature_view::view_for_owner(&placed, part.owner(), feature)?;
            highlights
                .entry(reference.part.clone())
                .or_default()
                .extend(view.highlight.iter().cloned());
            feature_views.push(view);
        }
        crate::render::apply_feature_views(&mut effective, &mut highlights, &feature_views)?;
        Ok((effective, highlights))
    }

    pub fn render(
        &mut self,
        params: &Render,
        renderer: &Renderer,
        events: &mut dyn Events,
    ) -> Reply {
        if let Some(version) = params
            .version
            .as_ref()
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
        {
            self.set_feature_version(version);
        }
        let chosen = match self.parts.chosen(params.parts.as_deref()) {
            Ok(chosen) => chosen,
            Err(error) => return Reply::error(error),
        };
        let mut shown = chosen.into_iter().cloned().collect::<Vec<_>>();
        if let Err(error) = place_highlights(&mut shown, &params.placed_highlights) {
            return Reply::error(error);
        }
        let (mut effective, feature_highlights) = match self.resolve_render(params, &shown) {
            Ok(resolved) => resolved,
            Err(error) => return Reply::error(error),
        };
        if effective.version.is_none() {
            effective.version = self.feature_version.map(Value::from);
        }
        // The renderer `none` draws nothing: the reply names the images a live page is to draw.
        let planned = renderer.describe().name == "none";
        let renderer = renderer.or_plan();
        let rendered = match crate::render::render_parts_with_features(
            &shown,
            self.parts.display(),
            &effective,
            &feature_highlights,
            &renderer,
            events,
        ) {
            Ok(rendered) => rendered,
            Err(error) => return Reply::error(error),
        };
        let resolved_render = rendered.draw_request();
        if planned {
            let names = match rendered.resolved.sheet {
                true => vec![json!({"file": "sheet.png", "views": rendered.views.iter().map(|view| &view.label).collect::<Vec<_>>()})],
                false => rendered
                    .views
                    .iter()
                    .enumerate()
                    .map(|(index, view)| {
                        json!({"file": format!("view_{}_{}.png", index + 1, file_name(&view.label)), "view": view.label})
                    })
                    .collect(),
            };
            return Reply::ok(
                json!({
                    "images": names,
                    "renderer": rendered.renderer,
                    "warnings": rendered.warnings,
                    "resolved_render": resolved_render,
                    "scene_parts": rendered.scene_parts,
                }),
                Vec::new(),
            );
        }
        let capture = rendered.capture();
        match rendered.sheet {
            Some(png) => Reply::ok(
                json!({
                    "images": [{
                        "file": "sheet.png",
                        "views": rendered.views.iter().map(|view| &view.label).collect::<Vec<_>>(),
                    }],
                    "renderer": rendered.renderer,
                    "warnings": rendered.warnings,
                    "resolved_render": resolved_render,
                    "scene_parts": rendered.scene_parts,
                    "capture": capture,
                }),
                vec![Output {
                    name: "sheet.png".to_owned(),
                    kind: OutputKind::Png,
                    bytes: png,
                }],
            ),
            None => {
                let names = rendered
                    .views
                    .iter()
                    .enumerate()
                    .map(|(index, view)| {
                        format!("view_{}_{}.png", index + 1, file_name(&view.label))
                    })
                    .collect::<Vec<_>>();
                Reply::ok(
                    json!({
                        "images": names.iter().zip(&rendered.views).map(|(name, view)| json!({"file": name, "view": view.label})).collect::<Vec<_>>(),
                        "renderer": rendered.renderer,
                        "warnings": rendered.warnings,
                        "resolved_render": resolved_render,
                        "scene_parts": rendered.scene_parts,
                        "capture": capture,
                    }),
                    names
                        .into_iter()
                        .zip(rendered.views)
                        .map(|(name, view)| Output {
                            name,
                            kind: OutputKind::Png,
                            bytes: view.png,
                        })
                        .collect(),
                )
            }
        }
    }
}

fn can_highlight(shown: &Shown, id: EntityId) -> bool {
    match id.kind {
        api::EntityKind::Face => shown.part.debug_face_by_record_key(&id).is_ok(),
        api::EntityKind::Edge => shown.part.debug_edge_by_record_key(&id).is_ok(),
        api::EntityKind::Thread => shown
            .part
            .part()
            .threads()
            .any(|(key, _)| EntityId::from(golf::part::Entity::Thread(key)) == id),
        _ => false,
    }
}

/// Adds each placed highlight to the drawn part whose key it names.
fn place_highlights(
    shown: &mut [Shown],
    placed: &[golf_live_protocol::PlacedHighlight],
) -> Result<(), ErrorReply> {
    placed.iter().try_for_each(|highlight| {
        let part = shown
            .iter_mut()
            .find(|part| part.drawn_key() == highlight.part)
            .ok_or_else(|| {
                ErrorReply::new(
                    ErrorKind::BadRequest,
                    "a placed highlight names a part this render does not draw; include it in parts",
                )
            })?;
        let id = highlight
            .id
            .parse::<EntityId>()
            .map_err(|error| ErrorReply::new(ErrorKind::BadRequest, error.to_string()))?;
        if !can_highlight(part, id) {
            return Err(ErrorReply::new(
                ErrorKind::NotFound,
                format!("{id} is not a face, edge or thread of {:?}", part.name),
            ));
        }
        if !part.style.highlight.contains(&id) {
            part.style.highlight.push(id);
        }
        Ok(())
    })
}

/// Each stable id of `highlight` with the one drawn part that has it and its record there. A record
/// key is refused.
pub(crate) fn highlight_owners(
    shown: &[Shown],
    highlight: &[String],
) -> Result<Vec<(usize, EntityId)>, SceneError> {
    let ids = highlight
        .iter()
        .map(|text| crate::selection::public_entity_id(text))
        .collect::<Result<Vec<_>, _>>()?;
    let vertices = ids
        .iter()
        .filter(|id| id.kind == api::EntityKind::Vertex)
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    if !vertices.is_empty() {
        return Err(SceneError::Vertices(vertices));
    }
    let owners = ids
        .iter()
        .map(|text| {
            let owners = shown
                .iter()
                .enumerate()
                .filter_map(|(i, shown)| {
                    let id = shown.entity(text).ok()?;
                    can_highlight(shown, id).then_some((i, id))
                })
                .collect::<Vec<_>>();
            (text, owners)
        })
        .collect::<Vec<_>>();
    let missing = owners
        .iter()
        .filter(|(_, owners)| owners.is_empty())
        .map(|(id, _)| id.to_string())
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(SceneError::Missing(missing));
    }
    if let Some((id, owners)) = owners.iter().find(|(_, owners)| owners.len() > 1) {
        return Err(SceneError::Ambiguous {
            id: id.to_string(),
            parts: owners.iter().map(|(i, _)| shown[*i].name.clone()).collect(),
        });
    }
    Ok(owners.into_iter().flat_map(|(_, owners)| owners).collect())
}

/// The parts drawn with `styles` and `highlight`'s faces and edges marked, a face with no triangles
/// by its edges, and a warning for each part or edge not drawn whole. An id that no drawn part has,
/// or that more than one has, is an error naming it.
pub(crate) fn scene(
    shown: &[Shown],
    styles: &BTreeMap<String, Style>,
    highlight: &[String],
    show_hidden_edges: bool,
) -> Result<(Scene, Vec<String>), SceneError> {
    let owners = highlight_owners(shown, highlight)?;
    let mut warnings = Vec::new();
    let mut parts = shown
        .iter()
        .map(|s| {
            let mut edges = s
                .part
                .edges()
                .iter()
                .filter_map(|e| match edge_points(&s.part, e) {
                    Ok(points) => Some((
                        e.debug_record_key(),
                        points
                            .into_iter()
                            .map(|p| s.location.point(p))
                            .collect::<Vec<_>>(),
                    )),
                    Err(error) => {
                        warnings.push(format!("{} is not drawn: {error}", e.debug_record_key()));
                        None
                    }
                })
                .collect::<Vec<_>>();
            let mut threads = Vec::new();
            for (key, thread) in s.part.part().threads() {
                let id = EntityId::from(golf::part::Entity::Thread(key));
                match s.part.part().thread_extent(key) {
                    Ok(extent) => {
                        edges.extend(thread_ends(thread, extent).into_iter().map(|line| {
                            (id, line.into_iter().map(|p| s.location.point(p)).collect())
                        }));
                        threads.push(scene_thread(thread, extent, &s.location));
                    }
                    Err(error) => warnings.push(format!("{id} is not drawn: {error}")),
                }
            }
            let mesh = match s.mesh() {
                Ok(mesh) => {
                    warnings.extend(left_out(&s.name, mesh));
                    mesh.clone()
                }
                Err(error) => {
                    warnings.push(format!(
                        "{} could not be meshed, so only its edges are drawn: {error}",
                        s.name
                    ));
                    edges_alone(&edges)
                }
            };
            ScenePart {
                name: s.name.clone(),
                markers: s
                    .part
                    .part()
                    .shells()
                    .filter_map(|(_, shell)| match shell.contents() {
                        golf::part::ShellContents::Point(v) => {
                            let id = v.key.into();
                            match s
                                .part
                                .debug_vertex_by_record_key(&id)
                                .and_then(|vertex| vertex.point(&s.part))
                            {
                                Ok(point) => Some((id, s.location.point(point))),
                                Err(error) => {
                                    warnings.push(format!("{} marker is not drawn: {error}", id));
                                    None
                                }
                            }
                        }
                        _ => None,
                    })
                    .collect(),
                mesh,
                edges,
                threads,
                colour: s.colour().unwrap_or(DEFAULT_COLOUR),
                face_colours: s
                    .part
                    .part()
                    .faces()
                    .filter_map(|(face, _)| {
                        s.part
                            .part()
                            .own_face_colour(face)
                            .map(|colour| (face.into(), colour))
                    })
                    .collect(),
                style: styles.get(&s.name).copied().unwrap_or(Style::Normal),
                highlighted: Vec::new(),
            }
        })
        .collect::<Vec<_>>();
    // Each wanted id as the ids drawn for it in one part: itself, or a face's edges where the
    // face has no triangles.
    let drawn_as = |i: usize, id: &EntityId| -> Option<Vec<EntityId>> {
        let p = &parts[i];
        if p.mesh
            .unique_faces
            .iter()
            .any(|f| f.debug_record_key() == *id)
            || p.edges.iter().any(|(e, _)| e == id)
        {
            return Some(vec![*id]);
        }
        let face = shown[i].part.debug_face_by_record_key(id).ok()?;
        face.edges(&shown[i].part)
            .ok()
            .map(|edges| edges.debug_record_keys())
    };
    let styled = shown
        .iter()
        .enumerate()
        .flat_map(|(i, part)| {
            part.style
                .highlight
                .iter()
                .filter_map(move |id| drawn_as(i, id).map(|ids| (i, ids)))
        })
        .collect::<Vec<_>>();
    owners
        .into_iter()
        .filter_map(|(i, id)| drawn_as(i, &id).map(|ids| (i, ids)))
        .chain(styled)
        .collect::<Vec<_>>()
        .into_iter()
        .for_each(|(i, ids)| parts[i].highlighted.extend(ids));
    Ok((
        Scene {
            parts,
            show_hidden_edges,
            ..Scene::default()
        },
        warnings,
    ))
}

/// A warning naming the faces of part `name` that `mesh` has no triangles for and the points it
/// left out, where it has any.
fn left_out(name: &str, mesh: &api::Mesh) -> Option<String> {
    let faces = mesh
        .issues
        .iter()
        .filter(|i| i.kind == api::MeshIssueKind::FaceNotMeshed)
        .flat_map(|i| i.debug_face_keys.iter().map(ToString::to_string))
        .collect::<Vec<_>>();
    let points = mesh
        .issues
        .iter()
        .filter(|i| i.kind == api::MeshIssueKind::PointNotJoined)
        .count();
    let missing = (!faces.is_empty()).then(|| {
        format!(
            "without {} face(s) that could not be meshed ({})",
            faces.len(),
            faces.join(", ")
        )
    });
    let gaps = (points > 0).then(|| format!("with gaps at {points} point(s) not joined"));
    let what = [missing, gaps].into_iter().flatten().collect::<Vec<_>>();
    (!what.is_empty()).then(|| {
        format!(
            "{name} is drawn {}; validate gives where",
            what.join(" and ")
        )
    })
}

/// A mesh of no triangles whose points are the edges', so that the part is framed in the views.
fn edges_alone(edges: &[(EntityId, Vec<api::Point3>)]) -> api::Mesh {
    api::Mesh {
        points: edges.iter().flat_map(|(_, p)| p.iter().copied()).collect(),
        triangles: Vec::new(),
        unique_faces: Vec::new(),
        triangle_face_indices: Vec::new(),
        deviation: None,
        open_edges: Vec::new(),
        issues: Vec::new(),
    }
}

/// The circles that draw the ends of `thread`, where it is from and to along its axis now
/// (`extent`), in the part's frame: at the other diameter, the minor on a shaft and the major in a
/// hole, as a drawing shows them.
fn thread_ends(thread: &golf::part::ThreadNote, extent: [f64; 2]) -> Vec<Vec<api::Point3>> {
    let diameters = thread.spec.diameters(thread.side);
    let radius = match thread.side {
        golf::threads::Side::External => diameters.minor,
        golf::threads::Side::Internal => diameters.major,
    } / 2.;
    extent
        .into_iter()
        .map(|z| {
            (0..=CURVE_PIECES)
                .map(|i| {
                    let angle = std::f64::consts::TAU * f64::from(i) / f64::from(CURVE_PIECES);
                    thread.frame * api::Point3::new(radius * angle.cos(), radius * angle.sin(), z)
                })
                .collect()
        })
        .collect()
}

/// `thread`, which is from and to `extent` along its axis now, as the scene draws it on its faces,
/// placed by `location`.
fn scene_thread(
    thread: &golf::part::ThreadNote,
    extent: [f64; 2],
    location: &api::Location,
) -> SceneThread {
    let origin = location.point(thread.frame * api::Point3::ZERO);
    SceneThread {
        faces: thread
            .faces
            .iter()
            .map(|&face| EntityId::from(face))
            .collect(),
        origin,
        axis: location.vector(thread.frame.transform_vector(api::Vector3::Z)),
        x: location.vector(thread.frame.transform_vector(api::Vector3::X)),
        pitch: thread.spec.pitch(),
        starts: thread.spec.starts(),
        left_hand: thread.spec.hand() == golf::threads::Hand::Left,
        phase: thread.phase,
        extent,
        external: thread.side == golf::threads::Side::External,
    }
}

/// Points along an edge: its ends for a line, otherwise `CURVE_PIECES` pieces.
fn edge_points(part: &api::Part, edge: &api::ModellingEdge) -> api::Result<Vec<api::Point3>> {
    let pieces = match edge.kind(part)? {
        CurveKind::Line => 1,
        _ => CURVE_PIECES,
    };
    (0..=pieces)
        .map(|i| edge.point_at(part, f64::from(i) / f64::from(pieces)))
        .collect()
}

impl Session {
    /// The immutable occurrences available for replay of a saved render.
    pub fn replay_parts(&self) -> &[Shown] {
        self.parts.shown()
    }
}

impl Shown {
    /// Repeats CPU tessellation and edge sampling for one occurrence.
    pub fn replay_body(&self) -> Result<golf_render::Body, SceneError> {
        let (scene, _) = scene(std::slice::from_ref(self), &BTreeMap::new(), &[], false)?;
        Ok(crate::render::to_screenshot(&scene).bodies.remove(0))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::OnceLock;

    use super::*;

    fn issue(kind: api::MeshIssueKind, face: &str) -> api::MeshIssue {
        api::MeshIssue {
            kind,
            message: String::new(),
            position: None,
            faces: vec![None],
            debug_face_keys: vec![face.parse().expect("a face id")],
            debug_edge_keys: vec![],
            edges: Vec::new(),
        }
    }

    #[test]
    fn a_part_drawn_without_faces_or_with_gaps_is_named_with_them() {
        let mut mesh = edges_alone(&[]);
        assert_eq!(left_out("box", &mesh), None);
        mesh.issues = vec![
            issue(api::MeshIssueKind::FaceNotMeshed, "Face(1v1)"),
            issue(api::MeshIssueKind::PointNotJoined, "Face(2v1)"),
            issue(api::MeshIssueKind::PointNotJoined, "Face(2v1)"),
            issue(api::MeshIssueKind::Side, "Face(3v1)"),
        ];
        assert_eq!(
            left_out("box", &mesh).as_deref(),
            Some(
                "box is drawn without 1 face(s) that could not be meshed (Face(1v1)) and with \
                 gaps at 2 point(s) not joined; validate gives where"
            )
        );
    }

    /// `part`, named `name`, drawn with `mesh`.
    fn shown(name: &str, part: api::Part, mesh: api::Result<api::Mesh>) -> Shown {
        Shown {
            location: api::Location::IDENTITY,
            occurrence_path: None,
            part: Arc::new(part),
            name: name.to_owned(),
            colour: None,
            ancestor_colour: None,
            groups: Vec::new(),
            group_path: None,
            expected: crate::Expected::default(),
            region: None,
            style: crate::ShowStyle::default(),
            mesh: Arc::new(OnceLock::from(mesh)),
            bounds: OnceLock::new(),
            source: None,
        }
    }

    #[test]
    fn a_part_that_could_not_be_meshed_is_drawn_as_its_edges_alone() {
        let error = api::ModelError::new(api::ErrorKind::Failed, "mesh", "no mesh");
        let part = api::Part::cuboid(1., 2., 3., None)
            .expect("a box of positive sizes")
            .snapshot();
        let shown = shown("box", part, Err(error));
        let (scene, warnings) =
            scene(&[shown], &BTreeMap::new(), &[], false).expect("the part is drawn");
        assert_eq!(
            warnings,
            vec!["box could not be meshed, so only its edges are drawn: mesh: no mesh"]
        );
        let [part] = scene.parts.as_slice() else {
            panic!("one part, not {}", scene.parts.len());
        };
        assert_eq!(part.mesh.triangles, Vec::<[u32; 3]>::new());
        let edge_points = part.edges.iter().map(|(_, p)| p.len()).sum::<usize>();
        assert_eq!(part.mesh.points.len(), edge_points);
        assert_eq!(part.edges.len(), 12);
    }

    /// A rod of radius 3 along z from -5 to 5 with an M6 thread on its cylinder, whose ends follow
    /// the cylinder's.
    fn threaded_rod() -> api::Part {
        use golf::part::ThreadBound;
        let (mut part, _) = api::Part::cylinder(3., 10., None)
            .expect("a rod")
            .into_part()
            .fork()
            .expect("an editable rod");
        let faces = part
            .faces()
            .filter(|(_, face)| {
                matches!(
                    **face.surface_local().geometry,
                    golf::geometry::Surface::Cylinder(_)
                )
            })
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        let thread = golf::part::ThreadNote {
            faces: Vec::new(),
            spec: golf::threads::Spec::named("M6").expect("M6 is listed"),
            side: golf::threads::Side::External,
            frame: golf::spaces::Rigid::IDENTITY,
            radius: 3.,
            band: [ThreadBound::End(-5.), ThreadBound::End(5.)],
            ends: [None, None],
            phase: 0.,
        };
        part.edit(|op| {
            let mut batch = op.batch()?;
            let faces = faces
                .iter()
                .map(|&face| batch.face(face))
                .collect::<Result<Vec<_>, _>>()?;
            batch.add_thread(thread, &faces, Vec::new())?;
            batch.materialize()?;
            Ok::<_, golf::part::OperationError>(())
        })
        .expect("the thread is recorded");
        api::Part::from_part(part).expect("a part")
    }

    /// How far a point of a circle drawn at a thread's end may be from it, in millimetres: the
    /// rounding of turning it by the thread's frame.
    const ON_CIRCLE: f64 = 1e-9;

    /// Each line's radius about z and its height, where all its points share them.
    fn circle(points: &[api::Point3]) -> Option<(f64, f64)> {
        let radius = |p: &api::Point3| p.x.hypot(p.y);
        let first = points.first()?;
        points
            .iter()
            .all(|p| {
                (radius(p) - radius(first)).abs() <= ON_CIRCLE && (p.z - first.z).abs() <= ON_CIRCLE
            })
            .then(|| (radius(first), first.z))
    }

    #[test]
    fn a_threaded_rod_is_drawn_with_its_thread_end_circles_and_its_faces_shaded() {
        let part = threaded_rod();
        let mesh = part.mesh(0.05, 15.);
        let shown = shown("rod", part, mesh);
        let thread = shown
            .part
            .part()
            .threads()
            .map(|(key, thread)| {
                (
                    EntityId::from(golf::part::Entity::Thread(key)),
                    thread.faces.iter().map(|&f| EntityId::from(f)).collect(),
                )
            })
            .collect::<Vec<(EntityId, Vec<EntityId>)>>();
        let [(thread, faces)] = thread.as_slice() else {
            panic!("one thread, not {}", thread.len());
        };
        let (scene, warnings) = scene(
            std::slice::from_ref(&shown),
            &BTreeMap::new(),
            &[shown
                .part
                .debug_entity_by_record_key(*thread)
                .expect("the rod has its thread")
                .stable_entity_id()
                .to_string()],
            false,
        )
        .expect("the rod is drawn");
        assert_eq!(warnings, Vec::<String>::new());
        let [rod] = scene.parts.as_slice() else {
            panic!("one part, not {}", scene.parts.len());
        };
        let lines = rod
            .edges
            .iter()
            .filter(|(id, _)| id == thread)
            .map(|(_, points)| circle(points).expect("each line is a circle about z"))
            .collect::<Vec<_>>();
        let minor = golf::threads::Spec::named("M6")
            .expect("M6 is listed")
            .diameters(golf::threads::Side::External)
            .minor
            / 2.;
        let [(start_radius, start), (stop_radius, stop)] = lines.as_slice() else {
            panic!("two circles, not {}", lines.len());
        };
        for radius in [start_radius, stop_radius] {
            assert!(
                (radius - minor).abs() <= ON_CIRCLE,
                "a circle of radius {radius}"
            );
        }
        assert_eq!([*start, *stop], [-5., 5.]);
        assert_eq!(rod.highlighted, vec![*thread]);
        assert_eq!(
            rod.threads,
            vec![SceneThread {
                faces: faces.clone(),
                origin: api::Point3::ZERO,
                axis: api::Vector3::Z,
                x: api::Vector3::X,
                pitch: 1.,
                starts: 1,
                left_hand: false,
                phase: 0.,
                extent: [-5., 5.],
                external: true,
            }]
        );
    }
}
