/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf::modelling_api as api;
use golf_live_protocol::Display;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::IMAGE_SIZES;
use golf_live_protocol::MAX_PIXELS;
use golf_live_protocol::MAX_VIEWS;
use golf_live_protocol::Render;
use serde_json::Value;

use crate::Events;
use crate::Shown;
use crate::render::Direction;
use crate::render::FrameOn;
use crate::render::Renderer;
use crate::render::RendererInfo;
use crate::render::Style;
use crate::render::View;
use crate::render::feature_view::FeatureView;
use crate::render::feature_view::combine_feature_views;
use crate::section::MAX_SECTION_PLANES;
use crate::section::Section;
use crate::session::images::SceneError;
use crate::session::images::highlight_owners;
use crate::session::images::scene as build_scene;

/// The added right and up components of the angled section view.
const SECTION_VIEW_OFFSET: f64 = 0.5;
/// Distance from a feature centre to another plane before it cannot be exposed, in millimetres.
const FEATURE_PLANE_CLEARANCE: f64 = 1e-6;

#[derive(Clone)]
pub struct Rendered {
    pub views: Vec<RenderedView>,
    /// The tiled image, when requested. `views` still contains the per-view images.
    pub sheet: Option<Vec<u8>>,
    pub renderer: RendererInfo,
    pub warnings: Vec<String>,
    pub resolved: Render,
    highlights_by_part: BTreeMap<String, Vec<String>>,
    /// The parts drawn that the section view cuts.
    pub cut: Vec<String>,
    /// The scene's parts in its order, which a pick's body indices follow.
    pub scene_parts: Vec<ScenePart>,
    /// Each drawn placement of a saved model by name, so a page draws it by its occurrence and
    /// not by a name its owners may share.
    pub occurrences: BTreeMap<String, golf_live_protocol::OccurrenceRef>,
    /// How many bodies, sheets and wireframes each placement in `occurrences` draws: a page
    /// draws one instance for each.
    pub owner_counts: BTreeMap<String, usize>,
}

#[derive(Clone)]
pub struct RenderedView {
    pub label: String,
    pub png: Vec<u8>,
    /// The camera the renderer drew the view with, where it says.
    pub camera: Option<golf_render::pick::PickCamera>,
}

type DrawHighlights = BTreeMap<String, Vec<String>>;

/// A part of a render's scene: its name, the opaque key of its placement ([`Shown::drawn_key`])
/// and how it was drawn.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ScenePart {
    pub name: String,
    pub key: String,
    pub style: &'static str,
    /// Stable ids for the CLI once the renderer has consumed the draw records.
    pub highlight: Vec<Option<String>>,
}

/// Request views replace the display view when `Some`; section and frame replace it when non-empty,
/// frame_box when `Some`. Both boolean display options are true when either source says true.
/// Request and shown part styles are combined, but only request highlights require unique owners.
pub fn render_parts(
    shown: &[Shown],
    display: &Display,
    params: &Render,
    renderer: &Renderer,
    events: &mut dyn Events,
) -> Result<Rendered, ErrorReply> {
    render_parts_with_features(shown, display, params, &BTreeMap::new(), renderer, events)
}

pub fn merge_display(params: &Render, display: &Display) -> Render {
    let mut merged = params.clone();
    if merged.views.is_none() {
        merged.views = display.view.clone().map(|view| vec![view]);
    }
    if merged.section.is_empty() {
        merged.section.clone_from(&display.section);
    }
    if merged.frame.is_empty() && merged.frame_box.is_none() {
        merged.frame.clone_from(&display.frame);
        merged.frame_box = display.frame_box;
    }
    merged.section_ghost |= display.section_ghost;
    merged.show_hidden_edges |= display.show_hidden_edges;
    merged
}

fn section_views(normal: api::Vector3) -> Vec<golf_live_protocol::View> {
    let (forward, up) = Direction::Vector(normal).look();
    let right = forward.cross(up).normalize();
    vec![
        golf_live_protocol::View::Direction(normal.to_array()),
        golf_live_protocol::View::Direction(
            (normal + right * SECTION_VIEW_OFFSET + up * SECTION_VIEW_OFFSET)
                .normalize()
                .to_array(),
        ),
    ]
}

pub fn apply_feature_views(
    effective: &mut Render,
    highlights: &mut BTreeMap<String, Vec<String>>,
    views: &[FeatureView],
) -> Result<(), ErrorReply> {
    if effective.section.len() + views.len() > MAX_SECTION_PLANES {
        return Err(ErrorReply::new(
            ErrorKind::BadRequest,
            "a section view can have at most three planes including explicit planes",
        ));
    }
    let combined = combine_feature_views(views)
        .map_err(|error| ErrorReply::new(ErrorKind::BadRequest, error.to_string()))?
        .ok_or_else(|| ErrorReply::new(ErrorKind::BadRequest, "no feature views"))?;
    // The renderer keeps the union of the planes' kept sides. Another feature's plane
    // must not keep the centre of a requested feature on its own.
    if views.iter().enumerate().any(|(index, view)| {
        let centre: [f64; 3] =
            std::array::from_fn(|axis| (view.frame_box[axis] + view.frame_box[axis + 3]) / 2.);
        views.iter().enumerate().any(|(other, candidate)| {
            other != index
                && candidate.plane[..3]
                    .iter()
                    .zip(centre)
                    .map(|(n, c)| n * c)
                    .sum::<f64>()
                    > candidate.plane[3] + FEATURE_PLANE_CLEARANCE
        })
    }) {
        return Err(ErrorReply::new(
            ErrorKind::BadRequest,
            "feature planes keep another requested feature whole; render the features separately",
        ));
    }
    let normal = combined.planes[0];
    effective.section.extend(combined.planes);
    if effective.views.is_none() {
        effective.views = Some(if normal[..3] == combined.view {
            section_views(api::Vector3::from_array(combined.view))
        } else {
            let along = normal[..3]
                .iter()
                .zip(combined.view)
                .map(|(n, v)| n * v)
                .sum::<f64>();
            let opposite_side = std::array::from_fn(|i| 2. * along * normal[i] - combined.view[i]);
            vec![
                golf_live_protocol::View::Direction(combined.view),
                golf_live_protocol::View::Direction(opposite_side),
            ]
        });
    }
    if effective.frame.is_empty() && effective.frame_box.is_none() {
        effective.frame_box = Some(combined.frame_box);
    }
    for faces in highlights.values_mut() {
        let mut unique = Vec::new();
        faces.retain(|face| {
            if unique.contains(face) {
                false
            } else {
                unique.push(face.clone());
                true
            }
        });
    }
    Ok(())
}

pub fn render_parts_with_features(
    shown: &[Shown],
    display: &Display,
    params: &Render,
    feature_highlights: &BTreeMap<String, Vec<String>>,
    renderer: &Renderer,
    events: &mut dyn Events,
) -> Result<Rendered, ErrorReply> {
    let mut merged = merge_display(params, display);
    let params = &merged;
    if !params.size.iter().all(|size| IMAGE_SIZES.contains(size)) {
        return Err(ErrorReply::new(
            ErrorKind::BadRequest,
            format!(
                "an image of {} by {} pixels; each side is from {} to {}",
                params.size[0],
                params.size[1],
                IMAGE_SIZES.start(),
                IMAGE_SIZES.end()
            ),
        ));
    }
    let section = Section::parse(&params.section)
        .map_err(|error| ErrorReply::new(ErrorKind::BadRequest, error.to_string()))?;
    let asked = match (&params.views, section.normal()) {
        (None, Some(n)) => section_views(n),
        _ => params.views(),
    };
    let pixels = asked.len() as u64 * u64::from(params.size[0]) * u64::from(params.size[1]);
    if asked.is_empty() || asked.len() > MAX_VIEWS || pixels > MAX_PIXELS {
        return Err(ErrorReply::new(
            ErrorKind::BadRequest,
            format!(
                "{} views of {} by {} pixels; give from 1 to {MAX_VIEWS} views, of at most \
                 {MAX_PIXELS} pixels together",
                asked.len(),
                params.size[0],
                params.size[1]
            ),
        ));
    }
    if let Some(direction) = asked.iter().find_map(|view| match view {
        golf_live_protocol::View::Direction(direction)
            if api::Vector3::from_array(*direction)
                .length()
                .partial_cmp(&0.)
                != Some(std::cmp::Ordering::Greater) =>
        {
            Some(direction)
        }
        _ => None,
    }) {
        return Err(ErrorReply::new(
            ErrorKind::BadRequest,
            format!("the view {direction:?} has no direction to look along"),
        ));
    }

    let (faint, hidden) = match (drawn(&params.faint, shown), drawn(&params.hidden, shown)) {
        (Ok(faint), Ok(hidden)) => (faint, hidden),
        (Err(error), _) | (_, Err(error)) => return Err(error),
    };
    let opaque = drawn(&params.opaque, shown)?;
    let mut styles = shown
        .iter()
        .filter(|part| part.style.faint)
        .map(|part| (part.name.clone(), Style::Faint))
        .chain(faint.into_iter().map(|name| (name, Style::Faint)))
        .chain(
            shown
                .iter()
                .filter(|part| part.style.hidden)
                .map(|part| (part.name.clone(), Style::Hidden)),
        )
        .chain(hidden.into_iter().map(|name| (name, Style::Hidden)))
        .collect::<BTreeMap<_, _>>();
    let frame = match (&params.frame[..], params.frame_box) {
        ([], None) => None,
        (names, None) => Some(FrameOn::Parts(drawn(names, shown)?)),
        ([], Some([x0, y0, z0, x1, y1, z1])) => {
            if ![x0, y0, z0, x1, y1, z1]
                .iter()
                .all(|value| value.is_finite())
            {
                return Err(ErrorReply::new(
                    ErrorKind::BadRequest,
                    "frame_box has a number that is not finite",
                ));
            }
            Some(FrameOn::Box {
                min: api::Point3::new(x0.min(x1), y0.min(y1), z0.min(z1)),
                max: api::Point3::new(x0.max(x1), y0.max(y1), z0.max(z1)),
            })
        }
        _ => {
            return Err(ErrorReply::new(
                ErrorKind::BadRequest,
                "give frame or frame_box, not both",
            ));
        }
    };

    let owners = highlight_owners(shown, &params.highlight).map_err(scene_error)?;
    let shown = shown
        .iter()
        .enumerate()
        .map(|(i, original)| {
            let mut part = original.clone();
            part.style.highlight.extend(
                owners
                    .iter()
                    .filter(|(owner, _)| *owner == i)
                    .map(|(_, id)| *id),
            );
            if let Some(faces) = feature_highlights.get(&part.name) {
                for face in faces {
                    let id = face.parse::<api::EntityId>().map_err(|error| {
                        ErrorReply::new(ErrorKind::BadRequest, error.to_string())
                    })?;
                    if part.part.debug_face_by_record_key(&id).is_err() {
                        return Err(ErrorReply::new(
                            ErrorKind::NotFound,
                            format!("{face} is not a face of {:?}; rerun features", part.name),
                        ));
                    }
                    part.style.highlight.push(id);
                }
            }
            Ok(part)
        })
        .collect::<Result<Vec<_>, ErrorReply>>()?;
    // A part with highlighted faces is drawn faint, so faces inside it show; the renderer draws the
    // highlighted faces solid on both sides. `opaque` keeps a part solid, and so does a section
    // view that clips it, as the section already shows its inside.
    for part in &shown {
        if part
            .style
            .highlight
            .iter()
            .any(|id| id.kind == api::EntityKind::Face)
            && !part.style.opaque
            && !opaque.contains(&part.name)
            && !part.mesh().is_ok_and(|mesh| section.clips(&mesh.points))
        {
            styles.entry(part.name.clone()).or_insert(Style::Faint);
        }
    }
    events.progress(golf_live_protocol::Phase::Mesh);
    let (mut scene, warnings) =
        build_scene(&shown, &styles, &[], params.show_hidden_edges).map_err(scene_error)?;
    scene.section = section.planes().to_vec();
    scene.section_ghost = params.section_ghost;
    scene.label = scene_label(params, &scene, asked.first());
    // The parts the section view cuts, so a page draws them as this render does.
    let cut = scene
        .parts
        .iter()
        .filter(|drawn| drawn.style != Style::Hidden)
        .filter_map(|drawn| shown.iter().find(|part| part.name == drawn.name))
        .filter(|part| part.mesh().is_ok_and(|mesh| section.clips(&mesh.points)))
        .map(|part| part.name.clone())
        .collect();
    let views = asked
        .iter()
        .map(|view| View {
            direction: match view {
                golf_live_protocol::View::Named(named) => Direction::Named(*named),
                golf_live_protocol::View::Direction(direction) => {
                    Direction::Vector(api::Vector3::from_array(*direction))
                }
            },
            size: (params.size[0], params.size[1]),
        })
        .collect::<Vec<_>>();
    let (scene_parts, highlights_by_part) = scene_parts(&scene, &shown);
    events.progress(golf_live_protocol::Phase::Render);
    let images = renderer
        .render(&crate::render::Scene { frame, ..scene }, &views)
        .map_err(|error| ErrorReply::new(ErrorKind::Render, error.to_string()))?;
    // The renderer `none` gives empty images, which make no sheet.
    let drawn = images.iter().all(|image| !image.png.is_empty());
    let sheet = (params.sheet && drawn)
        .then(|| crate::render::sheet(&images, columns(images.len())))
        .transpose()
        .map_err(|error| ErrorReply::new(ErrorKind::Render, error.to_string()))?;
    let views = images
        .into_iter()
        .map(|image| RenderedView {
            label: image.view.direction.label(),
            png: image.png,
            camera: image.camera,
        })
        .collect();

    for (name, style) in &styles {
        let names = match style {
            Style::Faint => &mut merged.faint,
            Style::Hidden => &mut merged.hidden,
            Style::Normal => continue,
        };
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    for part in &shown {
        if part.style.opaque && !merged.opaque.contains(&part.name) {
            merged.opaque.push(part.name.clone());
        }
    }
    merged.section = section.planes().to_vec();
    merged.views = Some(asked);
    merged.parts = Some(shown.iter().map(|part| part.name.clone()).collect());
    Ok(Rendered {
        views,
        sheet,
        renderer: renderer.describe(),
        warnings,
        resolved: merged,
        highlights_by_part,
        cut,
        scene_parts,
        occurrences: shown
            .iter()
            .filter_map(|part| {
                let source = part.source.as_ref()?;
                Some((
                    part.name.clone(),
                    crate::selection::reference(&source.occurrence),
                ))
            })
            .collect(),
        owner_counts: shown
            .iter()
            .filter(|part| part.source.is_some())
            .map(|part| {
                let owners =
                    part.part.bodies().len() + part.part.num_sheets() + part.part.num_wireframes();
                (part.name.clone(), owners)
            })
            .collect(),
    })
}

/// Each part of `scene`, in its order, with the key of the part of `shown` it draws.
fn scene_parts(scene: &crate::render::Scene, shown: &[Shown]) -> (Vec<ScenePart>, DrawHighlights) {
    let mut records = BTreeMap::new();
    let parts = scene
        .parts
        .iter()
        .map(|part| {
            let source = shown.iter().find(|s| s.name == part.name);
            // A face with no triangles is drawn by its edges. Keep both those edges and the
            // requested face in the same order for the private renderer and the CLI.
            let mut seen = std::collections::HashSet::new();
            let asked = source.map_or(&[][..], |s| &s.style.highlight[..]);
            let ids: Vec<_> = part
                .highlighted
                .iter()
                .chain(asked)
                .copied()
                .filter(|id| seen.insert(*id))
                .collect();
            records.insert(
                part.name.clone(),
                ids.iter().map(ToString::to_string).collect(),
            );
            ScenePart {
                name: part.name.clone(),
                key: source.map(Shown::drawn_key).unwrap_or_default(),
                highlight: source.map(Shown::names).unwrap_or_default().list(ids),
                style: match part.style {
                    Style::Normal => "normal",
                    Style::Faint => "faint",
                    Style::Hidden => "hidden",
                },
            }
        })
        .collect();
    (parts, records)
}

impl Rendered {
    /// The effective request, with stable highlights grouped by drawn part.
    pub fn resolved_render(&self) -> Value {
        let mut result = self.draw_request();
        result["highlight"] = Value::Object(
            self.scene_parts
                .iter()
                .map(|part| (part.name.clone(), serde_json::json!(part.highlight)))
                .collect(),
        );
        result
    }

    /// The renderer needs the exact records of this mesh.
    pub(crate) fn draw_request(&self) -> Value {
        serde_json::json!({
            "parts": self.resolved.parts,
            "version": self.resolved.version,
            "views": self.resolved.views,
            "section": self.resolved.section,
            "highlight": self.highlights_by_part,
            "cut": self.cut,
            "frame": self.resolved.frame,
            "frame_box": self.resolved.frame_box,
            "section_ghost": self.resolved.section_ghost,
            "faint": self.resolved.faint,
            "hidden": self.resolved.hidden,
            "opaque": self.resolved.opaque,
            "show_hidden_edges": self.resolved.show_hidden_edges,
            "size": self.resolved.size,
            "sheet": self.resolved.sheet,
            "occurrences": self.occurrences,
            "owner_counts": self.owner_counts,
        })
    }

    /// Where each image's views are and the cameras that drew them, as golf-live records them
    /// for `golf pick`: `{recipe, samples, tiles}`, with one list of tiles for each image the
    /// reply names (the sheet, else each view). `None` where the renderer gave no cameras.
    pub fn capture(&self) -> Option<Value> {
        let cameras = self
            .views
            .iter()
            .map(|view| view.camera)
            .collect::<Option<Vec<_>>>()?;
        let [width, height] = self.resolved.size;
        let tiles = cameras
            .iter()
            .enumerate()
            .map(|(index, camera)| {
                let (x, y) = match self.sheet.is_some() {
                    true => {
                        let across = columns(cameras.len());
                        (
                            (index % across) as u32 * width,
                            (index / across) as u32 * height,
                        )
                    }
                    false => (0, 0),
                };
                serde_json::json!({"rect": [x, y, width, height], "camera": tile_camera(camera)})
            })
            .collect::<Vec<_>>();
        let tiles = match self.sheet.is_some() {
            true => vec![tiles],
            false => tiles.into_iter().map(|tile| vec![tile]).collect(),
        };
        Some(serde_json::json!({"recipe": PICK_RECIPE, "samples": 1, "tiles": tiles}))
    }

    pub fn sheet_png(&self) -> Result<Vec<u8>, golf_render::RenderError> {
        match &self.sheet {
            Some(sheet) => Ok(sheet.clone()),
            None => {
                let pngs = self
                    .views
                    .iter()
                    .map(|view| view.png.as_slice())
                    .collect::<Vec<_>>();
                golf_render::sheet_pngs(&pngs, columns(pngs.len()))
            }
        }
    }
}

/// The name of a render in the web viewer's list: its version, the parts drawn and its first
/// view.
fn scene_label(
    params: &Render,
    scene: &crate::render::Scene,
    view: Option<&golf_live_protocol::View>,
) -> String {
    let parts = scene
        .parts
        .iter()
        .filter(|part| part.style != Style::Hidden)
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let view = view.map(|view| match view {
        golf_live_protocol::View::Named(named) => Direction::Named(*named),
        golf_live_protocol::View::Direction(direction) => {
            Direction::Vector(api::Vector3::from_array(*direction))
        }
    });
    [
        params
            .version
            .as_ref()
            .and_then(Value::as_u64)
            .map(|version| format!("version {version}")),
        Some(parts),
        view.map(Direction::label),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn drawn(names: &[String], shown: &[Shown]) -> Result<Vec<String>, ErrorReply> {
    let names = names
        .iter()
        .map(|name| {
            let found = shown
                .iter()
                .filter(|part| {
                    part.name == *name
                        || part.region.as_ref().is_some_and(|region| {
                            region.diff == *name
                                || format!("{}/{}", region.diff, region.role.name()) == *name
                        })
                })
                .map(|part| part.name.clone())
                .collect::<Vec<_>>();
            (name, found)
        })
        .collect::<Vec<_>>();
    let unknown = names
        .iter()
        .filter(|(_, found)| found.is_empty())
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(ErrorReply::new(
            ErrorKind::NotFound,
            format!("no parts named {unknown:?} are drawn"),
        ));
    }
    Ok(names.into_iter().flat_map(|(_, found)| found).collect())
}

/// The renderer recipe golf_render's images are drawn with, as golf-live's `render::pick_meta`
/// records it: the same number as Cinema JS's `RENDER_RECIPE`.
const PICK_RECIPE: u32 = 1;

/// A golf_render camera as a pick record's camera: orthographic, with the depth range its
/// projection keeps.
fn tile_camera(camera: &golf_render::pick::PickCamera) -> Value {
    // An OpenGL orthographic projection has -2 / (far - near) and -(far + near) / (far - near) in
    // its third row.
    let (scale, offset) = (camera.projection[10], camera.projection[14]);
    serde_json::json!({
        "projection": "orthographic",
        "view": camera.view,
        "projection_matrix": camera.projection,
        "near": (offset + 1.) / scale,
        "far": (offset - 1.) / scale,
    })
}

fn columns(number: usize) -> usize {
    (number as f64).sqrt().ceil() as usize
}

fn scene_error(error: SceneError) -> ErrorReply {
    match error {
        error @ SceneError::Render(_) => ErrorReply::new(ErrorKind::Render, error.to_string()),
        error @ SceneError::Missing(_) => ErrorReply::new(ErrorKind::NotFound, error.to_string()),
        error => ErrorReply::new(ErrorKind::BadRequest, error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ScenePart;
    use crate::run::DEFAULT_COLOUR;

    fn part(name: &str, style: Style) -> ScenePart {
        ScenePart {
            markers: Vec::new(),
            name: name.to_owned(),
            mesh: api::Mesh {
                points: Vec::new(),
                triangles: Vec::new(),
                unique_faces: Vec::new(),
                triangle_face_indices: Vec::new(),
                deviation: None,
                open_edges: Vec::new(),
                issues: Vec::new(),
            },
            edges: Vec::new(),
            threads: Vec::new(),
            colour: DEFAULT_COLOUR,
            face_colours: std::collections::BTreeMap::new(),
            style,
            highlighted: Vec::new(),
        }
    }

    #[test]
    fn a_section_clipping_a_part_keeps_its_highlighted_faces_on_a_solid_part() {
        let mut run = crate::Run::new();
        run.show(
            &api::Part::cuboid(10., 10., 10., None).expect("cuboid"),
            crate::ShowOptions {
                name: Some("box".into()),
                ..Default::default()
            },
        )
        .expect("show box");
        let face = run.shown()[0].part.faces()[0]
            .stable_entity_id()
            .to_string();
        let draw = |section: Vec<[f64; 4]>| {
            let params = Render {
                section,
                highlight: vec![face.clone()],
                views: Some(vec![golf_live_protocol::View::Named(
                    golf_live_protocol::NamedView::Iso,
                )]),
                size: [64, 48],
                ..Render::default()
            };
            render_parts(
                run.shown(),
                &Display::default(),
                &params,
                &Renderer::cpu(),
                &mut crate::NoEvents,
            )
            .expect("renders")
        };
        let faint = draw(Vec::new());
        // A plane past the box clips nothing, so the box is drawn faint as without a section.
        assert_eq!(
            draw(vec![[0., 0., 1., -100.]]).views[0].png,
            faint.views[0].png
        );
        assert_ne!(
            draw(vec![[0., 0., 1., 0.]]).views[0].png,
            faint.views[0].png
        );
        // No mesh vertex lies inside the slab, but the part crosses it.
        let slab = draw(vec![[1., 0., 0., 2.], [-1., 0., 0., 2.]]);
        assert!(!slab.resolved.faint.contains(&"box".to_owned()));
        let outside = draw(vec![[1., 0., 0., 20.], [-1., 0., 0., -10.]]);
        assert!(outside.resolved.faint.contains(&"box".to_owned()));
    }

    #[test]
    fn incompatible_feature_planes_require_separate_renders() {
        let views = [0., 10.].map(|z| FeatureView {
            plane: [0., 0., -1., -z],
            view: [0., 0., -1.],
            highlight: vec![],
            frame_box: [-2., -2., z - 2., 2., 2., z + 2.],
        });
        let mut render = Render::default();
        let error = apply_feature_views(&mut render, &mut BTreeMap::new(), &views)
            .expect_err("lower bore is kept whole by the upper plane");
        assert_eq!(error.kind, ErrorKind::BadRequest);
        assert!(error.message.contains("separately"));
    }

    #[test]
    fn scene_label_names_the_version_visible_parts_and_first_view() {
        let params = Render {
            version: Some(Value::from(7)),
            views: Some(vec![golf_live_protocol::View::Named(
                golf_live_protocol::NamedView::Front,
            )]),
            ..Render::default()
        };
        let scene = crate::render::Scene {
            parts: vec![
                part("box", Style::Normal),
                part("bracket", Style::Normal),
                part("hidden", Style::Hidden),
            ],
            ..crate::render::Scene::default()
        };
        let asked = params.views();

        assert_eq!(
            scene_label(&params, &scene, asked.first()),
            "version 7 · box, bracket · front"
        );
    }
}
