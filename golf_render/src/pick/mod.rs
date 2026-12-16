/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Finds what a pixel of a rendered image shows, from the scene the image was drawn from and the
//! camera it was drawn with, with no window or GPU.
//!
//! A [`Picker`] replays one tile of an image: the scene's bodies as its section view draws them,
//! seen through a [`PickCamera`], the projection and view matrices the renderer used. It applies
//! the CPU renderer's rules for which faces are drawn, which cover a pixel, which are faint and
//! where section caps hide what is behind them, so that a pick names what the image shows there.
//!
//! Pixels are counted from 0 at the top left of the tile, and a pixel's point is its centre,
//! `(x + 0.5, y + 0.5)`. Hits name entities by index into the scene: the body by its index in
//! [`Scene::bodies`], a face by its index in the body's `face_names`, an edge by its index in the
//! body's `edges` (a piece of an edge a section cuts names the whole edge) and an isolated vertex
//! by its index in the body's `markers`. Names are never used. Points on hits are on the meshes
//! the scene holds, in millimetres in the scene's frame: near the model's surfaces, not on them.

use std::collections::BTreeMap;
use std::collections::HashMap;

use glam::DMat4;
use glam::DVec4;

use crate::Body;
use crate::DVec3;
use crate::OrthoCamera;
use crate::Scene;
use crate::Style;
use crate::View;
use crate::cpu::EDGE_ON;
use crate::cpu::cover;
use crate::cpu::edge_depth_bias;
use crate::cpu::turn;
use crate::section;
use crate::section::SectionPlane;
use crate::section::Shown;

mod request;
pub use request::*;

/// The side of the square cells triangles are sorted into by where they fall in the tile, in
/// pixels.
const CELL: f64 = 16.;
/// Two crossings of one face of a body, on the same side, closer than this along the camera, in
/// millimetres, are one: where a ray meets the edge two triangles share.
pub(crate) const SAME_CROSSING: f64 = 1e-6;
/// The most samples an area query may take in one tile.
pub const MAX_REGION_SAMPLES: usize = 1 << 22;
/// Points closer than this to the camera's plane in clip space, as `w`, are behind a perspective
/// camera.
const BEHIND: f64 = 1e-12;
/// The depth precision of a 24-bit depth buffer, as a fraction of the range from near to far.
const DEPTH_STEP: f64 = 1. / (1 << 24) as f64;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PickError {
    #[error("the camera's matrices are not finite or cannot be inverted")]
    Camera,
    #[error("the tile has no pixels")]
    EmptyTile,
    #[error("pixel {x}, {y} is outside the tile of {width} by {height} pixels")]
    Outside {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    #[error("the area covers {samples} samples, more than the {MAX_REGION_SAMPLES} allowed")]
    TooLarge { samples: usize },
    #[error(
        "the area's bounds are not finite, or its radius is negative, or it is empty or reaches outside the image"
    )]
    Region,
    #[error("pixel {x}, {y} is outside the image")]
    OutsideImage { x: u32, y: u32 },
    #[error("the image's pixels are not 8-bit RGBA of its size")]
    Pixels,
    #[error("a tolerance must be from 0 to {MAX_TOLERANCE} pixels")]
    Tolerance,
    #[error("{queries} queries are more than the {MAX_QUERIES} one pick may run")]
    TooManyQueries { queries: usize },
    #[error("writing a confirming PNG image failed")]
    Encode,
}

/// The camera a tile of an image was drawn with: three.js's `matrixWorldInverse` and
/// `projectionMatrix`, as their sixteen elements column by column. The projection takes points
/// to OpenGL's clip space; what is outside -1 to 1 in each direction after the divide by `w` is
/// not drawn.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PickCamera {
    /// From the scene's frame to the camera's, which looks along its -z with +y up.
    pub view: [f64; 16],
    /// From the camera's frame to clip space.
    pub projection: [f64; 16],
}

impl PickCamera {
    /// `camera`, looking from its `target`, keeping what is from `near` to `far` millimetres along
    /// its `forward` from there.
    pub fn from_ortho(camera: &OrthoCamera, near: f64, far: f64) -> Self {
        let (r, u, f, t) = (camera.right, camera.up, camera.forward, camera.target);
        let view = DMat4::from_cols(
            DVec4::new(r.x, u.x, -f.x, 0.),
            DVec4::new(r.y, u.y, -f.y, 0.),
            DVec4::new(r.z, u.z, -f.z, 0.),
            DVec4::new(-r.dot(t), -u.dot(t), f.dot(t), 1.),
        );
        let half = [
            f64::from(camera.size.0) / (2. * camera.scale),
            f64::from(camera.size.1) / (2. * camera.scale),
        ];
        // Three.js's orthographic projection, centred: OpenGL's clip space from -1 to 1.
        let projection = DMat4::from_cols(
            DVec4::new(1. / half[0], 0., 0., 0.),
            DVec4::new(0., 1. / half[1], 0., 0.),
            DVec4::new(0., 0., -2. / (far - near), 0.),
            DVec4::new(0., 0., -(far + near) / (far - near), 1.),
        );
        Self {
            view: view.to_cols_array(),
            projection: projection.to_cols_array(),
        }
    }

    /// The camera the CPU renderer draws `view` of `scene` with: [`OrthoCamera::new`], keeping
    /// every point of every body, hidden ones too, with as much again to spare before and after.
    pub fn cpu(scene: &Scene, view: View) -> Self {
        let camera = OrthoCamera::new(scene, view);
        let eye = camera.target.dot(camera.forward);
        let (lo, hi) = scene
            .bodies
            .iter()
            .flat_map(Body::points)
            .map(|p| p.dot(camera.forward) - eye)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                (lo.min(d), hi.max(d))
            });
        let (lo, hi) = match lo <= hi {
            true => (lo, hi),
            false => (-1., 1.),
        };
        let spare = (hi - lo).max(1.);
        Self::from_ortho(&camera, lo - spare, hi + spare)
    }

    fn matrices(&self) -> Result<(DMat4, DMat4), PickError> {
        let view = DMat4::from_cols_array(&self.view);
        let projection = DMat4::from_cols_array(&self.projection);
        let finite = view.is_finite() && projection.is_finite();
        let clip = projection * view;
        let invertible = clip.determinant().abs() > 0. && clip.inverse().is_finite();
        match finite && invertible {
            true => Ok((view, projection)),
            false => Err(PickError::Camera),
        }
    }
}

/// A tile of an image: where it is, in pixels from the top left of the image, and the camera it
/// was drawn with.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Tile {
    /// Left, top, width and height.
    pub rect: [u32; 4],
    pub camera: PickCamera,
}

impl Tile {
    /// The pixel of the tile at the image's pixel `x`, `y`, when the tile holds it. The tile holds
    /// the pixels from its left and top up to, not including, its right and bottom.
    pub fn local(&self, [x, y]: [u32; 2]) -> Option<[u32; 2]> {
        let [left, top, width, height] = self.rect.map(u64::from);
        let (x, y) = (u64::from(x), u64::from(y));
        (x >= left && x < left + width && y >= top && y < top + height)
            .then(|| [(x - left) as u32, (y - top) as u32])
    }
}

/// The first of `tiles` holding the image's pixel `x`, `y`, and the pixel in it. `None` where no
/// tile holds it, such as in the padding between tiles.
pub fn tile_at(tiles: &[Tile], pixel: [u32; 2]) -> Option<(usize, [u32; 2])> {
    tiles
        .iter()
        .enumerate()
        .find_map(|(i, tile)| tile.local(pixel).map(|local| (i, local)))
}

/// How far behind the faces drawn at a pixel an edge is still drawn.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum EdgeBias {
    /// The same distance everywhere, in millimetres, as the CPU renderer's
    /// [`edge_depth_bias`].
    Mm(f64),
    /// As Cinema JS offsets its lines: by the world depth `pixels` pixels span, and at least
    /// `depth_steps` steps of a 24-bit depth buffer.
    Cinema { pixels: f64, depth_steps: f64 },
}

/// How a renderer drew what a picker replays, beyond its scene and camera.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Recipe {
    pub edge_bias: EdgeBias,
    /// Where in a pixel an area query looks, from 0 to 1 across and down it. Point queries look at
    /// the pixel's centre only.
    pub samples: Vec<[f64; 2]>,
    /// Which faces a section view draws from both sides. `None`: as the CPU renderer does, those
    /// of the bodies it keeps solid. `Some`: as Cinema JS does, those of each body of the scene,
    /// in order, flagged as cut, faint or not.
    pub cut: Option<Vec<bool>>,
    /// Which triangles a section view caps. `None`: as the CPU renderer does, all of each body
    /// it keeps solid that encloses a volume. `Some`: as Cinema JS does, for each body of the
    /// scene in order, the ranges of its triangles that each make one solid it caps on its own.
    /// Faint and hidden bodies are never capped.
    pub cap_ranges: Option<Vec<Vec<std::ops::Range<usize>>>>,
}

impl Recipe {
    /// The CPU renderer's, for `view` of `scene`: one sample, at the centre of each pixel.
    pub fn cpu(scene: &Scene, view: View) -> Self {
        Self {
            edge_bias: EdgeBias::Mm(edge_depth_bias(scene, &OrthoCamera::new(scene, view))),
            samples: vec![[0.5, 0.5]],
            cut: None,
            cap_ranges: None,
        }
    }

    /// Cinema JS's: lines two pixels nearer, with at least four depth steps, the four samples of a
    /// WebGL target with 4x multisampling, in the standard pattern, and in a section view, the
    /// bodies flagged in `cut`, one flag for each body of the scene, drawn from both sides, and
    /// capped where `cap_ranges` says.
    pub fn cinema(cut: Vec<bool>, cap_ranges: Vec<Vec<std::ops::Range<usize>>>) -> Self {
        Self {
            edge_bias: EdgeBias::Cinema {
                pixels: 2.,
                depth_steps: 4.,
            },
            samples: vec![
                [0.375, 0.125],
                [0.875, 0.375],
                [0.125, 0.625],
                [0.625, 0.875],
            ],
            cut: Some(cut),
            cap_ranges: Some(cap_ranges),
        }
    }
}

/// An isolated vertex, or where an edge starts or ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub enum Vertex {
    /// By index into the body's `markers`.
    Marker(u32),
    /// By index into the body's `edges`; `end` 0 is the edge's first point, 1 its last.
    EdgeEnd { edge: u32, end: u8 },
}

/// What a hit names, by indices into the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub enum Entity {
    Face { body: usize, face: u32 },
    Edge { body: usize, edge: u32 },
    Vertex { body: usize, vertex: Vertex },
}

/// What kind of entity a query looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Face,
    Edge,
    Vertex,
}

/// Where a ray through a pixel crosses a face.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct FaceHit {
    pub body: usize,
    pub face: u32,
    /// The point on the body's mesh, in millimetres in the scene's frame.
    pub point: DVec3,
    /// How far the point is in front of the camera, along it, in millimetres.
    pub depth: f64,
    /// Whether the face is drawn see-through.
    pub faint: bool,
    /// Whether the ray enters the body here, crossing the face from its outside, rather than
    /// leaving it.
    pub front: bool,
    /// Whether an opaque face or a section cap nearer the camera hides the point.
    pub occluded: bool,
}

impl FaceHit {
    pub fn entity(&self) -> Entity {
        Entity::Face {
            body: self.body,
            face: self.face,
        }
    }
}

/// The edge or vertex nearest a pixel.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct NearHit {
    pub entity: Entity,
    /// The point of the entity nearest the pixel's centre in the image, on the scene's polyline,
    /// in millimetres in the scene's frame.
    pub point: DVec3,
    pub depth: f64,
    /// How far the point is from the pixel's centre in the image, in pixels.
    pub distance: f64,
}

/// An area of a tile, in pixels from its top left. Areas may reach outside the tile; only the part
/// in it is looked at.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Region {
    /// The points no further than `radius` from `centre`.
    Circle { centre: [f64; 2], radius: f64 },
    /// The points from `min` up to, not including, `max`, in x and in y.
    Box { min: [f64; 2], max: [f64; 2] },
}

impl Region {
    fn middle(&self) -> [f64; 2] {
        match *self {
            Region::Circle { centre, .. } => centre,
            Region::Box { min, max } => [(min[0] + max[0]) / 2., (min[1] + max[1]) / 2.],
        }
    }

    pub(crate) fn contains(&self, [x, y]: [f64; 2]) -> bool {
        match *self {
            Region::Circle { centre, radius } => (x - centre[0]).hypot(y - centre[1]) <= radius,
            Region::Box { min, max } => x >= min[0] && x < max[0] && y >= min[1] && y < max[1],
        }
    }

    /// The pixels the area may touch, clamped to a tile of `size`: from the first up to, not
    /// including, the last, in x and y.
    pub(crate) fn pixels(&self, (w, h): (u32, u32)) -> Result<[[u32; 2]; 2], PickError> {
        let (min, max) = match *self {
            Region::Circle { centre, radius } => {
                if radius.is_nan() || radius < 0. {
                    return Err(PickError::Region);
                }
                (
                    [centre[0] - radius, centre[1] - radius],
                    [centre[0] + radius, centre[1] + radius],
                )
            }
            Region::Box { min, max } => (min, max),
        };
        if !min.iter().chain(&max).all(|c| c.is_finite()) {
            return Err(PickError::Region);
        }
        let clamp = |v: f64, n: u32| v.clamp(0., f64::from(n)) as u32;
        // A box holds no point on its right and bottom; a circle holds those on its edge.
        let end = |v: f64| match self {
            Region::Box { .. } => v.ceil(),
            Region::Circle { .. } => v.floor() + 1.,
        };
        Ok([
            [clamp(min[0].floor(), w), clamp(end(max[0]), w)],
            [clamp(min[1].floor(), h), clamp(end(max[1]), h)],
        ])
    }
}

/// How much of an area an entity shows in: the samples of the area where it is drawn, or for an
/// edge or vertex, where a point of it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Coverage {
    pub entity: Entity,
    pub samples: u32,
    /// The entity's drawn point in the area nearest the area's middle in the image, in
    /// millimetres in the scene's frame: for a face, where the ray through that sample crosses it.
    pub point: Option<DVec3>,
    /// Whether the face is drawn see-through at that point.
    pub faint: bool,
}

/// A triangle of a body as the tile shows it: its corners in pixels and `1 / w`.
type Corners = [[f64; 3]; 3];

/// Triangles sorted into square cells of the tile by the pixels they may cover.
struct Cells {
    columns: usize,
    rows: usize,
    /// Each cell's triangles, as the index of their body and of the triangle in it.
    cells: Vec<Vec<(u32, u32)>>,
}

impl Cells {
    fn new((w, h): (u32, u32)) -> Self {
        let columns = (f64::from(w) / CELL).ceil().max(1.) as usize;
        let rows = (f64::from(h) / CELL).ceil().max(1.) as usize;
        Self {
            columns,
            rows,
            cells: vec![Vec::new(); columns * rows],
        }
    }

    fn add(&mut self, corners: &Corners, item: (u32, u32)) {
        let lo = |k: usize| corners.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
        let hi = |k: usize| {
            corners
                .iter()
                .map(|c| c[k])
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let range = |lo: f64, hi: f64, n: usize| {
            let first = (lo / CELL).floor().max(0.);
            let last = (hi / CELL).floor().min(n as f64 - 1.);
            (first <= last).then_some(first as usize..=last as usize)
        };
        let (Some(xs), Some(ys)) = (
            range(lo(0), hi(0), self.columns),
            range(lo(1), hi(1), self.rows),
        ) else {
            return;
        };
        for y in ys {
            for x in xs.clone() {
                self.cells[y * self.columns + x].push(item);
            }
        }
    }

    fn at(&self, [x, y]: [f64; 2]) -> &[(u32, u32)] {
        let (cx, cy) = ((x / CELL).floor(), (y / CELL).floor());
        if cx < 0. || cy < 0. || cx >= self.columns as f64 || cy >= self.rows as f64 {
            return &[];
        }
        &self.cells[cy as usize * self.columns + cx as usize]
    }
}

/// A body, or a part of one, whose section caps hide what is behind them: its body, and the body's
/// points before the section cuts it, as the tile shows them, by index into the picker's
/// `cap_corners`. Its triangles are in the picker's `cap_cells`.
struct Capped {
    source: usize,
    corners: usize,
}

/// Where a ray crosses a triangle that covers its sample.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Crossing {
    shown: usize,
    triangle: u32,
    face: u32,
    point: DVec3,
    depth: f64,
    front: bool,
}

/// What is drawn nearest at a sample, of the opaque faces and section caps.
#[derive(Clone, Copy, Debug)]
enum Solid {
    Face(Crossing),
    Cap { depth: f64 },
}

impl Solid {
    fn depth(&self) -> f64 {
        match self {
            Solid::Face(crossing) => crossing.depth,
            Solid::Cap { depth } => *depth,
        }
    }
}

/// The faint faces drawn at a sample nearer than the nearest solid one, nearest first, and that
/// solid one.
struct Seen {
    faint: Vec<Crossing>,
    solid: Option<Solid>,
}

/// One tile of an image, replayed for picking.
pub struct Picker<'a> {
    scene: &'a Scene,
    shown: Vec<Shown<'a>>,
    size: (u32, u32),
    view: DMat4,
    projection: DMat4,
    clip: DMat4,
    inverse: DMat4,
    recipe: Recipe,
    /// Each shown body's points as the tile shows them, `None` behind a perspective camera.
    corners: Vec<Vec<Option<[f64; 3]>>>,
    cells: Cells,
    capped: Vec<Capped>,
    cap_corners: Vec<Vec<Option<[f64; 3]>>>,
    /// The capped bodies' triangles, as the index in `capped` and of the triangle in the body.
    cap_cells: Cells,
}

impl<'a> Picker<'a> {
    /// A tile of `size` pixels showing `scene` through `camera`, drawn as `recipe` says.
    pub fn new(
        scene: &'a Scene,
        camera: &PickCamera,
        size: (u32, u32),
        recipe: Recipe,
    ) -> Result<Self, PickError> {
        if size.0 == 0 || size.1 == 0 {
            return Err(PickError::EmptyTile);
        }
        let (view, projection) = camera.matrices()?;
        let clip = projection * view;
        let mut picker = Self {
            scene,
            shown: section::shown(scene),
            size,
            view,
            projection,
            clip,
            inverse: clip.inverse(),
            recipe,
            corners: Vec::new(),
            cells: Cells::new(size),
            capped: Vec::new(),
            cap_corners: Vec::new(),
            cap_cells: Cells::new((1, 1)),
        };
        picker.corners = picker
            .shown
            .iter()
            .map(|shown| {
                shown
                    .body
                    .positions
                    .iter()
                    .map(|&p| picker.project(p))
                    .collect()
            })
            .collect();
        for (i, corners) in picker.corners.iter().enumerate() {
            for (t, triangle) in (0..).zip(&picker.shown[i].body.triangles) {
                if let Some(corners) = triangle_corners(corners, triangle) {
                    picker.cells.add(&corners, (i as u32, t));
                }
            }
        }
        if !scene.section.is_empty() {
            picker.cap_cells = Cells::new(size);
            // Each capped body, with the ranges of its triangles capped on their own.
            let capped = (0..)
                .zip(&scene.bodies)
                .filter(|(_, b)| b.style == Style::Normal)
                .filter_map(|(source, body)| {
                    let ranges = match &picker.recipe.cap_ranges {
                        None => match section::closed(body) {
                            true => std::iter::once(0..body.triangles.len()).collect(),
                            false => Vec::new(),
                        },
                        Some(ranges) => ranges.get(source).cloned().unwrap_or_default(),
                    };
                    (!ranges.is_empty()).then_some((source, body, ranges))
                })
                .collect::<Vec<_>>();
            for (source, body, ranges) in capped {
                let corners = body
                    .positions
                    .iter()
                    .map(|&p| picker.project(p))
                    .collect::<Vec<_>>();
                for range in ranges {
                    let index = picker.capped.len() as u32;
                    let end = range.end.min(body.triangles.len());
                    for t in range.start.min(end)..end {
                        if let Some(c) = triangle_corners(&corners, &body.triangles[t]) {
                            picker.cap_cells.add(&c, (index, t as u32));
                        }
                    }
                    picker.capped.push(Capped {
                        source,
                        corners: picker.cap_corners.len(),
                    });
                }
                picker.cap_corners.push(corners);
            }
        }
        Ok(picker)
    }

    /// The tile's width and height in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The point in pixels and `1 / w` the tile shows `p` at, or `None` behind the camera.
    fn project(&self, p: DVec3) -> Option<[f64; 3]> {
        let c = self.clip * p.extend(1.);
        if c.w <= BEHIND {
            return None;
        }
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        Some([
            (c.x / c.w + 1.) / 2. * w,
            (1. - c.y / c.w) / 2. * h,
            1. / c.w,
        ])
    }

    /// The pixel coordinates the tile shows `p` at, or `None` behind the camera.
    pub fn pixel_of(&self, p: DVec3) -> Option<[f64; 2]> {
        self.project(p).map(|[x, y, _]| [x, y])
    }

    /// How far `p` is in front of the camera, along it, in millimetres.
    fn depth(&self, p: DVec3) -> f64 {
        -(self.view * p.extend(1.)).z
    }

    /// Whether `p` is between the camera's near and far planes.
    fn kept(&self, p: DVec3) -> bool {
        let c = self.clip * p.extend(1.);
        c.w > BEHIND && (-c.w..=c.w).contains(&c.z)
    }

    /// The points where the ray through `sample` meets the near and far planes.
    fn ray(&self, [x, y]: [f64; 2]) -> (DVec3, DVec3) {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let (nx, ny) = (2. * x / w - 1., 1. - 2. * y / h);
        let at = |z: f64| {
            let p = self.inverse * DVec4::new(nx, ny, z, 1.);
            p.truncate() / p.w
        };
        (at(-1.), at(1.))
    }

    fn check(&self, [x, y]: [u32; 2]) -> Result<[f64; 2], PickError> {
        match x < self.size.0 && y < self.size.1 {
            true => Ok([f64::from(x) + 0.5, f64::from(y) + 0.5]),
            false => Err(PickError::Outside {
                x,
                y,
                width: self.size.0,
                height: self.size.1,
            }),
        }
    }

    /// Where the ray through `sample` crosses each triangle of the shown bodies that covers it
    /// between the near and far planes, whether drawn or not.
    fn crossings(&self, sample: [f64; 2]) -> Vec<Crossing> {
        self.cells
            .at(sample)
            .iter()
            .filter_map(|&(shown, triangle)| {
                let body = &self.shown[shown as usize].body;
                let indices = body.triangles[triangle as usize];
                let corners = triangle_corners(&self.corners[shown as usize], &indices)?;
                let point = cross(&body.positions, indices, &corners, sample)?;
                self.kept(point).then(|| Crossing {
                    shown: shown as usize,
                    triangle,
                    face: body.triangle_faces[triangle as usize],
                    point,
                    depth: self.depth(point),
                    front: turn(corners[0], corners[1], corners[2]) < 0.,
                })
            })
            .collect()
    }

    /// Whether the renderer draws `crossing`, and whether it draws it see-through: faint bodies'
    /// faces are, but for the highlighted ones. Faces turned away from the camera are drawn only
    /// on bodies a section view opens, as [`Recipe::cut`] says, and the highlighted faces of faint
    /// bodies.
    fn drawn(&self, crossing: &Crossing) -> Option<bool> {
        let shown = &self.shown[crossing.shown];
        let body = &shown.body;
        let highlighted = body.highlighted_faces.contains(&crossing.face);
        let faint = body.style == Style::Faint;
        let both_sides = match &self.recipe.cut {
            Some(cut) if !self.scene.section.is_empty() => {
                !shown.ghost && cut.get(shown.source).copied().unwrap_or(false)
            }
            _ => shown.both_sides,
        };
        let culled = !crossing.front && !both_sides && !(highlighted && faint);
        (!culled).then_some(faint && !highlighted)
    }

    /// The nearest section cap at `sample`, with its depth, when one is drawn there.
    fn cap(&self, sample: [f64; 2]) -> Option<f64> {
        let (near, far) = self.ray(sample);
        let along = (far - near).normalize_or_zero();
        let planes = &self.scene.section;
        let mut nearest: Option<f64> = None;
        // The capped bodies with triangles at the sample, each with those triangles.
        let mut bodies = BTreeMap::<u32, Vec<u32>>::new();
        for &(index, triangle) in self.cap_cells.at(sample) {
            bodies.entry(index).or_default().push(triangle);
        }
        for (index, triangles) in bodies {
            let capped = &self.capped[index as usize];
            let body = &self.scene.bodies[capped.source];
            for (k, plane) in planes.iter().enumerate() {
                if plane.normal.dot(along).abs() < EDGE_ON {
                    continue;
                }
                let (hn, hf) = (plane.height(near), plane.height(far));
                let t = hn / (hn - hf);
                if !(0. ..=1.).contains(&t) {
                    continue;
                }
                let point = near.lerp(far, t);
                let depth = self.depth(point);
                if nearest.is_some_and(|d| d <= depth) || !self.below_others(planes, k, point) {
                    continue;
                }
                // Faces facing away from the camera, less those facing it, behind the plane: one
                // where the plane is inside the body, as the renderer's stencil counts them.
                let winding = triangles
                    .iter()
                    .filter_map(|&triangle| {
                        let indices = body.triangles[triangle as usize];
                        let corners =
                            triangle_corners(&self.cap_corners[capped.corners], &indices)?;
                        let crossing = cross(&body.positions, indices, &corners, sample)?;
                        (self.depth(crossing) > depth).then(|| {
                            match turn(corners[0], corners[1], corners[2]) > 0. {
                                true => 1,
                                false => -1,
                            }
                        })
                    })
                    .sum::<i32>();
                if winding > 0 {
                    nearest = Some(depth);
                }
            }
        }
        nearest
    }

    fn below_others(&self, planes: &[SectionPlane], k: usize, point: DVec3) -> bool {
        planes
            .iter()
            .enumerate()
            .all(|(j, other)| j == k || other.height(point) < 0.)
    }

    /// What is drawn at `sample`: the nearest solid face or cap, and the faint faces nearer.
    fn seen(&self, sample: [f64; 2]) -> Seen {
        let mut solid: Option<Crossing> = None;
        let mut faint = Vec::new();
        for crossing in self.crossings(sample) {
            match self.drawn(&crossing) {
                None => {}
                Some(true) => faint.push(crossing),
                // Of solid faces at one depth, the renderer keeps the first it draws.
                Some(false) => {
                    let first = |c: &Crossing| (c.depth, c.shown, c.triangle);
                    if solid.is_none_or(|s| first(&crossing) < first(&s)) {
                        solid = Some(crossing);
                    }
                }
            }
        }
        let mut solid = solid.map(Solid::Face);
        if let Some(depth) = self.cap(sample)
            && solid.is_none_or(|s| depth < s.depth())
        {
            solid = Some(Solid::Cap { depth });
        }
        let limit = solid.map_or(f64::INFINITY, |s| s.depth());
        faint.retain(|c| c.depth < limit);
        faint.sort_by(|a, b| {
            a.depth
                .total_cmp(&b.depth)
                .then((a.shown, a.triangle).cmp(&(b.shown, b.triangle)))
        });
        Seen { faint, solid }
    }

    /// The faces drawn at `sample`, as an area query counts them: the faint ones in front of the
    /// nearest solid face, nearest first, then that face; none of the material a section view
    /// removes.
    pub(crate) fn contributors(&self, sample: [f64; 2]) -> impl Iterator<Item = Entity> + '_ {
        let seen = self.seen(sample);
        let solid = match seen.solid {
            Some(Solid::Face(c)) => Some(c),
            _ => None,
        };
        seen.faint
            .into_iter()
            .chain(solid)
            .filter(|c| !self.shown[c.shown].ghost)
            .map(|c| self.hit(&c, false, false).entity())
    }

    /// The depth of the nearest solid face or section cap drawn at `sample`.
    fn solid_depth(&self, sample: [f64; 2]) -> f64 {
        self.seen(sample).solid.map_or(f64::INFINITY, |s| s.depth())
    }

    fn hit(&self, crossing: &Crossing, faint: bool, occluded: bool) -> FaceHit {
        FaceHit {
            body: self.shown[crossing.shown].source,
            face: crossing.face,
            point: crossing.point,
            depth: crossing.depth,
            faint,
            front: crossing.front,
            occluded,
        }
    }

    /// The face drawn nearest at the pixel's centre, faint ones included. `None` where the pixel
    /// shows the background or a section cap. The material a section view removes and draws
    /// faint is never picked.
    pub fn face_at(&self, pixel: [u32; 2]) -> Result<Option<FaceHit>, PickError> {
        let sample = self.check(pixel)?;
        let seen = self.seen(sample);
        let faint = seen
            .faint
            .iter()
            .find(|c| !self.shown[c.shown].ghost)
            .map(|c| self.hit(c, true, false));
        Ok(faint.or(match seen.solid {
            Some(Solid::Face(c)) => Some(self.hit(&c, false, false)),
            _ => None,
        }))
    }

    /// Every face the ray through the pixel's centre crosses between the near and far planes,
    /// nearest first, from either side, hidden or not, with each crossing once. Section caps and
    /// the material a section view removes are left out.
    pub fn through(&self, pixel: [u32; 2]) -> Result<Vec<FaceHit>, PickError> {
        let sample = self.check(pixel)?;
        let limit = self.solid_depth(sample);
        let mut crossings = self
            .crossings(sample)
            .into_iter()
            .filter(|c| !self.shown[c.shown].ghost)
            .collect::<Vec<_>>();
        crossings.sort_by(|a, b| {
            a.depth.total_cmp(&b.depth).then(
                (self.shown[a.shown].source, a.face, a.triangle).cmp(&(
                    self.shown[b.shown].source,
                    b.face,
                    b.triangle,
                )),
            )
        });
        let mut hits: Vec<FaceHit> = Vec::new();
        for c in &crossings {
            let hit = self.hit(c, self.drawn(c) == Some(true), c.depth > limit);
            let repeat = hits
                .iter()
                .rev()
                .take_while(|h| h.depth >= hit.depth - SAME_CROSSING)
                .any(|h| h.body == hit.body && h.face == hit.face && h.front == hit.front);
            if !repeat {
                hits.push(hit);
            }
        }
        Ok(hits)
    }

    /// How far behind the solid faces an edge's point `p` is still drawn, in millimetres.
    fn bias(&self, p: DVec3) -> f64 {
        match self.recipe.edge_bias {
            EdgeBias::Mm(mm) => mm,
            EdgeBias::Cinema {
                pixels,
                depth_steps,
            } => {
                let p11 = self.projection.y_axis.y;
                let h = f64::from(self.size.1);
                let perspective = self.projection.w_axis.w == 0.;
                let span = match perspective {
                    true => pixels * 2. * self.depth(p) / (p11 * h),
                    false => pixels * 2. / (p11 * h),
                };
                // From near to far: -2 / P[2][2] for an orthographic camera.
                let range = match perspective {
                    true => 0.,
                    false => (-2. / self.projection.z_axis.z).abs(),
                };
                span.max(depth_steps * range * DEPTH_STEP)
            }
        }
    }

    /// Whether `p`, a point of an edge or vertex at `pixel`, is drawn there: no more than the bias
    /// behind the nearest solid face or cap.
    fn line_seen(&self, p: DVec3, at: [f64; 2], depths: &mut HashMap<[i64; 2], f64>) -> bool {
        let pixel = [at[0].floor(), at[1].floor()];
        if pixel[0] < 0.
            || pixel[1] < 0.
            || pixel[0] >= f64::from(self.size.0)
            || pixel[1] >= f64::from(self.size.1)
            || !self.kept(p)
        {
            return false;
        }
        let solid = *depths
            .entry([pixel[0] as i64, pixel[1] as i64])
            .or_insert_with(|| self.solid_depth([pixel[0] + 0.5, pixel[1] + 0.5]));
        self.depth(p) <= solid + self.bias(p)
    }

    /// The edges that can be picked: those of the shown bodies but the faint material a section
    /// view removes, and but lines drawn for what is not modelled.
    fn edges(&self) -> impl Iterator<Item = (usize, u32, &[DVec3])> + '_ {
        self.shown
            .iter()
            .filter(|shown| !shown.ghost)
            .flat_map(|shown| {
                shown
                    .body
                    .edges
                    .iter()
                    .zip(&shown.edge_sources)
                    .filter(|(edge, _)| !edge.cosmetic)
                    .map(|(edge, &source)| (shown.source, source, edge.points.as_slice()))
            })
    }

    /// Calls `visit` with points along `points`, as the renderer steps along it, each with the
    /// pixel coordinates it is drawn at: at least one per pixel along each segment, and the point
    /// of each segment nearest `towards`, when given.
    fn walk(
        &self,
        points: &[DVec3],
        towards: Option<[f64; 2]>,
        mut visit: impl FnMut(DVec3, [f64; 2]),
    ) {
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (Some(pa), Some(pb)) = (self.project(a), self.project(b)) else {
                continue;
            };
            // A point of the segment as a fraction of it in the image, and in the scene.
            let at = |s: f64| {
                let t = s * pb[2] / ((1. - s) * pa[2] + s * pb[2]);
                let p = a.lerp(b, t);
                (
                    p,
                    [pa[0] + (pb[0] - pa[0]) * s, pa[1] + (pb[1] - pa[1]) * s],
                )
            };
            let steps = (pb[0] - pa[0])
                .abs()
                .max((pb[1] - pa[1]).abs())
                .ceil()
                .clamp(1., 1e5);
            for k in 0..=steps as usize {
                let (p, q) = at(k as f64 / steps);
                visit(p, q);
            }
            if let Some(c) = towards {
                let d = [pb[0] - pa[0], pb[1] - pa[1]];
                let length = d[0] * d[0] + d[1] * d[1];
                if length > 0. {
                    let s = ((c[0] - pa[0]) * d[0] + (c[1] - pa[1]) * d[1]) / length;
                    let (p, q) = at(s.clamp(0., 1.));
                    visit(p, q);
                }
            }
        }
    }

    /// The points of vertices that can be picked: isolated vertices and the ends of edges, of the
    /// bodies drawn, where the section view keeps them.
    fn vertices(&self) -> Vec<(Entity, DVec3)> {
        let kept = |p: DVec3| section::keeps(&self.scene.section, p);
        let mut found = Vec::new();
        for (source, body) in (0..).zip(&self.scene.bodies) {
            if body.style == Style::Hidden {
                continue;
            }
            for (i, marker) in (0..).zip(&body.markers) {
                found.push((
                    Entity::Vertex {
                        body: source,
                        vertex: Vertex::Marker(i),
                    },
                    marker.position,
                ));
            }
            for (i, edge) in (0..).zip(&body.edges).filter(|(_, e)| !e.cosmetic) {
                let (Some(&first), Some(&last)) = (edge.points.first(), edge.points.last()) else {
                    continue;
                };
                let ends = match first == last {
                    true => vec![(0, first)],
                    false => vec![(0, first), (1, last)],
                };
                for (end, p) in ends {
                    found.push((
                        Entity::Vertex {
                            body: source,
                            vertex: Vertex::EdgeEnd { edge: i, end },
                        },
                        p,
                    ));
                }
            }
        }
        found.retain(|&(_, p)| kept(p));
        found
    }

    /// The edge drawn nearest the pixel's centre, no further than `tolerance` pixels from it:
    /// nearest in the image, then nearest the camera, then first by its body and index.
    pub fn edge_near(&self, pixel: [u32; 2], tolerance: f64) -> Result<Option<NearHit>, PickError> {
        let centre = self.check(pixel)?;
        let mut depths = HashMap::new();
        let mut best: Option<NearHit> = None;
        for (body, edge, points) in self.edges() {
            self.walk(points, Some(centre), |p, at| {
                let distance = (at[0] - centre[0]).hypot(at[1] - centre[1]);
                if distance > tolerance || !self.line_seen(p, at, &mut depths) {
                    return;
                }
                let hit = NearHit {
                    entity: Entity::Edge { body, edge },
                    point: p,
                    depth: self.depth(p),
                    distance,
                };
                if best.is_none_or(|b| nearer(&hit, &b)) {
                    best = Some(hit);
                }
            });
        }
        Ok(best)
    }

    /// The vertex drawn nearest the pixel's centre, no further than `tolerance` pixels from it,
    /// chosen as [`Picker::edge_near`] chooses.
    pub fn vertex_near(
        &self,
        pixel: [u32; 2],
        tolerance: f64,
    ) -> Result<Option<NearHit>, PickError> {
        let centre = self.check(pixel)?;
        let mut depths = HashMap::new();
        let mut best: Option<NearHit> = None;
        for (entity, p) in self.vertices() {
            let Some(at) = self.pixel_of(p) else {
                continue;
            };
            let distance = (at[0] - centre[0]).hypot(at[1] - centre[1]);
            if distance > tolerance || !self.line_seen(p, at, &mut depths) {
                continue;
            }
            let hit = NearHit {
                entity,
                point: p,
                depth: self.depth(p),
                distance,
            };
            if best.is_none_or(|b| nearer(&hit, &b)) {
                best = Some(hit);
            }
        }
        Ok(best)
    }

    /// Each entity of `kind` drawn in the part of `region` in the tile, however little shows,
    /// with how much: most first, then by entity. A face counts at each of the recipe's samples
    /// in the area where it is drawn, see-through or not: at a sample, the nearest solid face and
    /// the faint faces in front of it. An edge or vertex counts at each of its points drawn in the
    /// area.
    pub fn region(&self, region: Region, kind: Kind) -> Result<Vec<Coverage>, PickError> {
        let [[x0, x1], [y0, y1]] = region.pixels(self.size)?;
        let pixels = (x1.saturating_sub(x0) as usize) * (y1.saturating_sub(y0) as usize);
        let samples = pixels.saturating_mul(self.recipe.samples.len().max(1));
        if samples > MAX_REGION_SAMPLES {
            return Err(PickError::TooLarge { samples });
        }
        // Each entity's samples, and its drawn point nearest the middle with how far it is.
        let mut counts = HashMap::<Entity, (u32, Option<(f64, DVec3, bool)>)>::new();
        let middle = region.middle();
        let mut count = |entity: Entity, p: DVec3, at: [f64; 2], faint: bool| {
            let entry = counts.entry(entity).or_default();
            entry.0 += 1;
            let d = (at[0] - middle[0]).hypot(at[1] - middle[1]);
            if entry.1.is_none_or(|(best, ..)| d < best) {
                entry.1 = Some((d, p, faint));
            }
        };
        let mut depths = HashMap::new();
        match kind {
            Kind::Face => {
                for y in y0..y1 {
                    for x in x0..x1 {
                        for offset in &self.recipe.samples {
                            let sample = [f64::from(x) + offset[0], f64::from(y) + offset[1]];
                            if !region.contains(sample) {
                                continue;
                            }
                            let seen = self.seen(sample);
                            let solid = match seen.solid {
                                Some(Solid::Face(c)) => Some(c),
                                _ => None,
                            };
                            let layers = seen.faint.iter().map(|c| (c, true));
                            for (c, faint) in layers.chain(solid.iter().map(|c| (c, false))) {
                                if !self.shown[c.shown].ghost {
                                    count(
                                        self.hit(c, faint, false).entity(),
                                        c.point,
                                        sample,
                                        faint,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            Kind::Edge => {
                for (body, edge, points) in self.edges() {
                    self.walk(points, None, |p, at| {
                        if region.contains(at) && self.line_seen(p, at, &mut depths) {
                            count(Entity::Edge { body, edge }, p, at, false);
                        }
                    });
                }
            }
            Kind::Vertex => {
                for (entity, p) in self.vertices() {
                    if let Some(at) = self.pixel_of(p)
                        && region.contains(at)
                        && self.line_seen(p, at, &mut depths)
                    {
                        count(entity, p, at, false);
                    }
                }
            }
        }
        let mut found = counts
            .into_iter()
            .map(|(entity, (samples, point))| Coverage {
                entity,
                samples,
                point: point.map(|(_, p, _)| p),
                faint: point.is_some_and(|(.., faint)| faint),
            })
            .collect::<Vec<_>>();
        found.sort_by(|a, b| b.samples.cmp(&a.samples).then(a.entity.cmp(&b.entity)));
        Ok(found)
    }

    /// The face drawn at each sample of each pixel of the tile, as [`Picker::face_at`] finds it
    /// at the pixel's centre, row by row from the top: what an overlay of the original image
    /// colours.
    pub fn face_mask(&self) -> Vec<Option<(usize, u32)>> {
        let (w, h) = self.size;
        (0..h)
            .flat_map(|y| (0..w).map(move |x| [x, y]))
            .map(|pixel| {
                self.face_at(pixel)
                    .ok()
                    .flatten()
                    .map(|hit| (hit.body, hit.face))
            })
            .collect()
    }
}

/// Whether `a` is a better pick than `b`: nearer the pixel in the image, then the camera, then
/// first by entity.
fn nearer(a: &NearHit, b: &NearHit) -> bool {
    a.distance
        .total_cmp(&b.distance)
        .then(a.depth.total_cmp(&b.depth))
        .then(a.entity.cmp(&b.entity))
        .is_lt()
}

fn triangle_corners(corners: &[Option<[f64; 3]>], triangle: &[u32; 3]) -> Option<Corners> {
    let [a, b, c] = triangle.map(|i| corners[i as usize]);
    Some([a?, b?, c?])
}

/// The point of the triangle `indices` of `positions`, shown at `corners`, where the ray through
/// `sample` crosses it, when it covers the sample as the renderer fills pixels. The weights of the
/// corners are corrected for perspective with each corner's `1 / w`.
fn cross(
    positions: &[DVec3],
    indices: [u32; 3],
    corners: &Corners,
    sample: [f64; 2],
) -> Option<DVec3> {
    let weights = cover(sample, *corners)?;
    let corrected = [0, 1, 2].map(|k| weights[k] * corners[k][2]);
    let sum = corrected.iter().sum::<f64>();
    if sum <= 0. {
        return None;
    }
    let [a, b, c] = indices.map(|i| positions[i as usize]);
    Some((a * corrected[0] + b * corrected[1] + c * corrected[2]) / sum)
}
