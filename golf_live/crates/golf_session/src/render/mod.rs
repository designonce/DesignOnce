/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What draws images of the session's parts: `golf_render`, given the session's scene as
//! [`to_screenshot`] makes it.

use std::collections::BTreeMap;

use golf::modelling_api::Colour;
use golf::modelling_api::EntityId;
use golf::modelling_api::Mesh;
use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;
use golf_live_protocol::NamedView;

pub mod feature_view;
mod parts;
pub use golf_render::RenderError;
pub use golf_render::RendererInfo;
pub use golf_render::decode_png;
pub use golf_render::encode_png;
pub use parts::Rendered;
pub use parts::RenderedView;
pub use parts::apply_feature_views;
pub use parts::merge_display;
pub use parts::render_parts;
pub use parts::render_parts_with_features;

/// How close to z a direction to look along may be, as the length of their cross product, for
/// y to be up in its image rather than z.
const ALONG_Z: f64 = 1e-6;

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub parts: Vec<ScenePart>,
    /// Whether edges behind faces are drawn, dashed and lighter or thinner than the others.
    pub show_hidden_edges: bool,
    /// What each view is framed on. Default: the parts that are not hidden.
    pub frame: Option<FrameOn>,
    /// Names the scene in the web viewer's list.
    pub label: String,
    /// The planes of a section view, each `[nx, ny, nz, d]` with a unit normal: the parts are drawn
    /// without the material below all of them.
    pub section: Vec<[f64; 4]>,
    /// Whether a section view draws the material it removes, faint.
    pub section_ghost: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FrameOn {
    /// The parts with these names, hidden or not.
    Parts(Vec<String>),
    Box {
        min: Point3,
        max: Point3,
    },
}

impl Scene {
    /// The points each view is framed on: those of the parts or the corners of the box in
    /// `frame`, or else those of the parts that are not hidden. A frame that names no part of the
    /// scene gives the same as none.
    pub fn framed_points(&self) -> Vec<Point3> {
        let visible = || {
            self.parts
                .iter()
                .filter(|p| p.style != Style::Hidden)
                .flat_map(|p| {
                    p.mesh
                        .points
                        .iter()
                        .copied()
                        .chain(
                            p.edges
                                .iter()
                                .flat_map(|(_, points)| points.iter().copied()),
                        )
                        .chain(p.markers.iter().map(|(_, position)| *position))
                })
                .collect()
        };
        match &self.frame {
            None => visible(),
            Some(FrameOn::Box { min, max }) => (0..8)
                .map(|i| {
                    let pick = |bit: u32, lo: f64, hi: f64| if i >> bit & 1 == 1 { hi } else { lo };
                    Point3::new(
                        pick(0, min.x, max.x),
                        pick(1, min.y, max.y),
                        pick(2, min.z, max.z),
                    )
                })
                .collect(),
            Some(FrameOn::Parts(names)) => {
                let points = self
                    .parts
                    .iter()
                    .filter(|p| names.contains(&p.name))
                    .flat_map(|p| {
                        p.mesh
                            .points
                            .iter()
                            .copied()
                            .chain(
                                p.edges
                                    .iter()
                                    .flat_map(|(_, points)| points.iter().copied()),
                            )
                            .chain(p.markers.iter().map(|(_, position)| *position))
                    })
                    .collect::<Vec<_>>();
                match points.is_empty() {
                    true => visible(),
                    false => points,
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ScenePart {
    pub name: String,
    pub mesh: Mesh,
    /// Each edge as points along it.
    pub edges: Vec<(EntityId, Vec<Point3>)>,
    /// The threads the part records and does not model, drawn on their faces.
    pub threads: Vec<SceneThread>,
    pub markers: Vec<(EntityId, Point3)>,
    pub colour: Colour,
    pub face_colours: BTreeMap<EntityId, Colour>,
    pub style: Style,
    /// Faces and edges drawn in the highlight colour.
    pub highlighted: Vec<EntityId>,
}

/// A thread a part records on faces and does not model, in the scene's frame, drawn on the faces
/// as if they had its ridges, their flanks lit along its helix (`golf_render::ThreadShade`).
#[derive(Clone, Debug, PartialEq)]
pub struct SceneThread {
    pub faces: Vec<EntityId>,
    /// A point on the axis, the axis the way the thread runs, and the unit direction square to it
    /// where the middle of a ridge (on a shaft) or of a groove (in a hole) crosses `phase`.
    pub origin: Point3,
    pub axis: Vector3,
    pub x: Vector3,
    pub pitch: f64,
    pub starts: u32,
    pub left_hand: bool,
    pub phase: f64,
    /// Where the thread starts and stops along the axis from `origin`.
    pub extent: [f64; 2],
    pub external: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Normal,
    /// Drawn see-through.
    Faint,
    /// Not drawn.
    Hidden,
}

/// Where to look from, and the image's size in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub direction: Direction,
    pub size: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Named(NamedView),
    /// The direction to look along.
    Vector(Vector3),
}

impl Direction {
    /// The direction to look along, and which way is up in the image. Z is up, and the front
    /// view looks along +y.
    pub fn look(self) -> (Vector3, Vector3) {
        let named = |v: NamedView| match v {
            NamedView::Front => (Vector3::Y, Vector3::Z),
            NamedView::Back => (-Vector3::Y, Vector3::Z),
            NamedView::Right => (-Vector3::X, Vector3::Z),
            NamedView::Left => (Vector3::X, Vector3::Z),
            NamedView::Top => (-Vector3::Z, Vector3::Y),
            NamedView::Bottom => (Vector3::Z, -Vector3::Y),
            NamedView::Iso => (Vector3::new(-1., 1., -1.).normalize(), Vector3::Z),
        };
        match self {
            Direction::Named(v) => named(v),
            Direction::Vector(v) => {
                let forward = v.normalize_or(Vector3::Y);
                let up = match forward.cross(Vector3::Z).length() < ALONG_Z {
                    true => Vector3::Y,
                    false => Vector3::Z,
                };
                (forward, up)
            }
        }
    }

    pub fn label(self) -> String {
        match self {
            Direction::Named(v) => v.name().to_owned(),
            Direction::Vector(v) => format!("{:?}", v.to_array()),
        }
    }
}

/// A PNG image of one view.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub png: Vec<u8>,
    pub view: View,
    /// The camera the renderer drew it with, where it says.
    pub camera: Option<golf_render::pick::PickCamera>,
}

/// What draws images: the CPU renderer, none, or another `golf_render::RenderBackend`.
#[derive(Clone, Debug)]
pub struct Renderer(golf_render::Renderer);

impl Renderer {
    pub fn new(renderer: golf_render::Renderer) -> Self {
        Self(renderer)
    }

    /// Draws on the CPU.
    pub fn cpu() -> Self {
        Self(golf_render::Renderer::cpu())
    }

    /// Always `Unavailable`.
    pub fn unavailable() -> Self {
        Self(golf_render::Renderer::unavailable())
    }

    pub fn describe(&self) -> RendererInfo {
        self.0.describe()
    }

    /// This renderer, or one that gives empty images where this is [`Renderer::unavailable`].
    pub(crate) fn or_plan(&self) -> Self {
        match self.describe().name.as_str() {
            "none" => Self(golf_render::Renderer::new(Plan)),
            _ => self.clone(),
        }
    }

    pub fn render(&self, scene: &Scene, views: &[View]) -> Result<Vec<Image>, RenderError> {
        let shots = views
            .iter()
            .map(|&v| to_screenshot_view(v))
            .collect::<Vec<_>>();
        let images = self.0.render(&to_screenshot(scene), &shots)?;
        Ok(images
            .into_iter()
            .zip(views)
            .map(|(image, &view)| Image {
                png: image.png,
                view,
                camera: image.camera,
            })
            .collect())
    }
}

/// Gives an empty image for each view, so that a request resolves without drawing.
struct Plan;

impl golf_render::RenderBackend for Plan {
    fn describe(&self) -> RendererInfo {
        RendererInfo {
            name: "none".to_owned(),
        }
    }

    fn render(
        &self,
        _: &golf_render::Scene,
        views: &[golf_render::View],
    ) -> Result<Vec<golf_render::Image>, RenderError> {
        Ok(views
            .iter()
            .map(|&view| golf_render::Image {
                png: Vec::new(),
                view,
                camera: None,
            })
            .collect())
    }
}

/// Tiles PNG images of one size in rows of `columns`, as one PNG.
pub fn sheet(images: &[Image], columns: usize) -> Result<Vec<u8>, RenderError> {
    let pngs = images
        .iter()
        .map(|image| image.png.as_slice())
        .collect::<Vec<_>>();
    golf_render::sheet_pngs(&pngs, columns)
}

/// The scene as `golf_render` takes it. Each part is a body; a body's faces are numbered in
/// the order its triangles first name them, and its edges in their order, each named by its golf
/// id.
pub fn to_screenshot(scene: &Scene) -> golf_render::Scene {
    let bodies = scene
        .parts
        .iter()
        .map(|part| {
            let face_ids: Vec<_> = part
                .mesh
                .unique_faces
                .iter()
                .map(|f| f.debug_record_key())
                .collect();
            let triangle_faces = part.mesh.triangle_face_indices.clone();
            let highlighted_faces = (0..)
                .zip(&face_ids)
                .filter(|(_, id)| part.highlighted.contains(id))
                .map(|(i, _)| i)
                .collect();
            let highlighted_edges = (0..)
                .zip(&part.edges)
                .filter(|(_, (id, _))| part.highlighted.contains(id))
                .map(|(i, _)| i)
                .collect();
            golf_render::Body {
                name: part.name.clone(),
                positions: part.mesh.points.clone(),
                triangles: part.mesh.triangles.clone(),
                triangle_faces,
                face_names: face_ids.iter().map(ToString::to_string).collect(),
                markers: part
                    .markers
                    .iter()
                    .map(|(id, position)| golf_render::PointMarker {
                        name: id.to_string(),
                        position: *position,
                    })
                    .collect(),
                edges: part
                    .edges
                    .iter()
                    .map(|(id, points)| golf_render::Edge {
                        name: id.to_string(),
                        points: points.clone(),
                        // A thread's end lines are drawn for a thread the part records.
                        cosmetic: id.kind == golf::modelling_api::EntityKind::Thread,
                    })
                    .collect(),
                colour: [part.colour.red, part.colour.green, part.colour.blue],
                face_colours: face_ids
                    .iter()
                    .map(|id| {
                        part.face_colours
                            .get(id)
                            .map(|colour| [colour.red, colour.green, colour.blue])
                    })
                    .collect(),
                style: match part.style {
                    Style::Normal => golf_render::Style::Normal,
                    Style::Faint => golf_render::Style::Faint,
                    Style::Hidden => golf_render::Style::Hidden,
                },
                highlighted_faces,
                highlighted_edges,
                threads: part
                    .threads
                    .iter()
                    .map(|thread| golf_render::ThreadShade {
                        faces: (0..)
                            .zip(&face_ids)
                            .filter(|(_, id)| thread.faces.contains(id))
                            .map(|(i, _)| i)
                            .collect(),
                        origin: thread.origin,
                        axis: thread.axis,
                        x: thread.x,
                        pitch: thread.pitch,
                        starts: thread.starts,
                        left_hand: thread.left_hand,
                        phase: thread.phase,
                        extent: thread.extent,
                        external: thread.external,
                    })
                    .collect(),
            }
        })
        .collect();
    golf_render::Scene {
        bodies,
        show_hidden_edges: scene.show_hidden_edges,
        frame: scene.frame.as_ref().map(|frame| match frame {
            FrameOn::Parts(names) => golf_render::FrameOn::Bodies(names.clone()),
            FrameOn::Box { min, max } => golf_render::FrameOn::Box {
                min: *min,
                max: *max,
            },
        }),
        section: scene
            .section
            .iter()
            .map(|&[x, y, z, distance]| golf_render::SectionPlane {
                normal: Vector3::new(x, y, z),
                distance,
            })
            .collect(),
        section_ghost: scene.section_ghost,
    }
}

/// The view as `golf_render` takes it.
pub fn to_screenshot_view(view: View) -> golf_render::View {
    let direction = match view.direction {
        Direction::Vector(v) => golf_render::Direction::Vector(v),
        Direction::Named(name) => golf_render::Direction::Named(match name {
            NamedView::Front => golf_render::NamedView::Front,
            NamedView::Back => golf_render::NamedView::Back,
            NamedView::Left => golf_render::NamedView::Left,
            NamedView::Right => golf_render::NamedView::Right,
            NamedView::Top => golf_render::NamedView::Top,
            NamedView::Bottom => golf_render::NamedView::Bottom,
            NamedView::Iso => golf_render::NamedView::Iso,
        }),
    };
    golf_render::View {
        direction,
        size: view.size,
    }
}
