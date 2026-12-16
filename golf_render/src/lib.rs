/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Images of a golf model's scene on request, with no window or GPU.
//!
//! A [`Scene`] holds bodies as meshes with their edges, colours and styles. A [`Renderer`] draws
//! one PNG image per [`View`], framed with [`OrthoCamera`]. [`Renderer::cpu`] draws on the CPU;
//! [`RenderBackend`] lets another renderer take its place.

mod cpu;
pub mod look;
pub mod pick;
pub mod section;

use std::ops::RangeInclusive;
use std::sync::Arc;

pub use cpu::Cpu;
pub use cpu::edge_depth_bias;
pub use glam::DVec3;
pub use section::SectionPlane;
use serde::Serialize;

/// The widths and heights an image may have, in pixels.
pub const IMAGE_SIZES: RangeInclusive<u32> = 16..=4096;

/// How close to z a direction to look along may be, as the length of their cross product, for
/// y to be up in its image rather than z.
const ALONG_Z: f64 = 1e-6;
/// How much of the image's shorter side is left empty round the parts, on each side.
const MARGIN: f64 = 0.05;
/// The smallest width and height of the framed parts, in millimetres, so a flat part has a scale.
const SMALLEST_SPAN: f64 = 1e-9;

pub trait RenderBackend: Send + Sync {
    fn describe(&self) -> RendererInfo;
    /// One image per view, in order.
    fn render(&self, scene: &Scene, views: &[View]) -> Result<Vec<Image>, RenderError>;
}

/// Which renderer draws: `golf_render` for [`Renderer::cpu`], `none` for
/// [`Renderer::unavailable`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RendererInfo {
    pub name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no renderer is available: this session was started without one")]
    Unavailable,
    #[error("an image of {width} by {height} pixels is outside the sizes a view may have")]
    Size { width: u32, height: u32 },
    #[error("writing a PNG image: {0}")]
    Encode(#[from] png::EncodingError),
    #[error("reading a view's PNG image: {0}")]
    Decode(#[from] png::DecodingError),
    #[error("a view is not 8-bit RGBA")]
    NotRgba,
    #[error("there are no views to tile")]
    NoViews,
    #[error("the views differ in size")]
    MixedSizes,
    #[error("the renderer failed: {0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub bodies: Vec<Body>,
    /// Whether edges behind faces are drawn, dashed and lighter than the others.
    pub show_hidden_edges: bool,
    /// What each view is framed on. Default: the bodies that are not hidden.
    pub frame: Option<FrameOn>,
    /// The planes of a section view. The bodies are drawn without the material
    /// below all of them, and closed bodies get a cap where a plane clips them.
    pub section: Vec<SectionPlane>,
    /// Whether a section view draws the material it removes, faint and without caps.
    pub section_ghost: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FrameOn {
    /// The bodies with these names, hidden or not.
    Bodies(Vec<String>),
    Box {
        min: DVec3,
        max: DVec3,
    },
}

/// One body: a mesh whose triangles each belong to a face, and the body's edges.
#[derive(Clone, Debug)]
pub struct Body {
    pub name: String,
    pub positions: Vec<DVec3>,
    pub triangles: Vec<[u32; 3]>,
    /// The face of each triangle, an index into `face_names`.
    pub triangle_faces: Vec<u32>,
    /// The name of each face, such as golf's `Face(12v4)`.
    pub face_names: Vec<String>,
    pub edges: Vec<Edge>,
    /// The isolated vertices with their source names.
    pub markers: Vec<PointMarker>,
    /// Linear sRGB, 0 to 1.
    pub colour: [f32; 3],
    /// A colour for each face. An empty list or `None` uses `colour`.
    pub face_colours: Vec<Option<[f32; 3]>>,
    pub style: Style,
    /// Faces drawn in the highlight colour, by index.
    pub highlighted_faces: Vec<u32>,
    /// Edges drawn in the highlight colour, by index into `edges`.
    pub highlighted_edges: Vec<u32>,
    /// The threads the body records on its faces and does not model.
    pub threads: Vec<ThreadShade>,
}

impl Body {
    fn points(&self) -> impl Iterator<Item = DVec3> + '_ {
        self.positions
            .iter()
            .copied()
            .chain(self.edges.iter().flat_map(|e| e.points.iter().copied()))
            .chain(self.markers.iter().map(|m| m.position))
    }

    fn face_colour(&self, face: u32) -> [f32; 3] {
        self.face_colours
            .get(face as usize)
            .copied()
            .flatten()
            .unwrap_or(self.colour)
    }
}

/// A thread that a body records on faces and does not model, drawn on them as CAD programs draw
/// one: the faces are lit as if they had the thread's ridges, their flanks along a helix with the
/// thread's pitch, hand and starts.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadShade {
    /// The faces the thread is on, by index into the body's `face_names`.
    pub faces: Vec<u32>,
    /// A point on the thread's axis, in scene coordinates.
    pub origin: DVec3,
    /// The unit direction of the axis, the way the thread runs.
    pub axis: DVec3,
    /// A unit direction square to `axis`, on whose side the middle of a ridge (a shaft's thread)
    /// or of a groove (a hole's) crosses `phase`.
    pub x: DVec3,
    /// The distance between neighbouring ridges along the axis, in millimetres.
    pub pitch: f64,
    pub starts: u32,
    pub left_hand: bool,
    /// Where along the axis from `origin` the middle of the ridge or groove crosses `x`'s side.
    pub phase: f64,
    /// Where the thread starts and stops along the axis from `origin`; outside it the faces are
    /// drawn plain.
    pub extent: [f64; 2],
    /// On a shaft, where `x` crosses a ridge, rather than in a hole, where it crosses a groove.
    pub external: bool,
}

/// The angle between an ISO thread's flank and the plane square to its axis.
const FLANK: f64 = std::f64::consts::FRAC_PI_6;
/// Half the width of an ISO thread's flat at its major diameter, in pitches: the flat is an eighth
/// of a pitch.
const MAJOR_FLAT: f64 = 1. / 16.;
/// Half the width of an ISO thread's flat at its minor diameter, in pitches: the flat is a quarter
/// of a pitch.
const MINOR_FLAT: f64 = 1. / 8.;
/// The pixels a pitch spans below which a thread's flanks are not drawn, as they would alias.
const FADE_FROM: f64 = 2.;
/// The pixels a pitch spans past [`FADE_FROM`] at which its flanks are drawn at their full angle.
const FADE_OVER: f64 = 4.;

impl ThreadShade {
    /// How far `point` is from the middle of the nearest ridge, in pitches along the thread's
    /// helix, from -0.5 to 0.5, or `None` outside the thread's extent. A ridge is the thread's
    /// material: on a shaft it stands out of the face, in a hole into it.
    pub fn ridge_offset(&self, point: DVec3) -> Option<f64> {
        let from = point - self.origin;
        let along = from.dot(self.axis);
        if along < self.extent[0] || along > self.extent[1] {
            return None;
        }
        let ridges = (along - self.phase) / self.pitch - self.turned(from)
            + if self.external { 0. } else { 0.5 };
        Some(ridges - ridges.round())
    }

    /// How far round the axis from `x` `from` is, in turns, times the starts, and negated for a
    /// left-hand thread: a ridge is that many pitches further along.
    fn turned(&self, from: DVec3) -> f64 {
        let y = self.axis.cross(self.x);
        let turns = from.dot(y).atan2(from.dot(self.x)) / std::f64::consts::TAU;
        let starts = f64::from(self.starts);
        if self.left_hand {
            -turns * starts
        } else {
            turns * starts
        }
    }

    /// How much of the flank angle [`normal`](Self::normal) tilts by where a millimetre spans
    /// `scale` pixels, from 0 to 1: less as a pitch nears a few pixels.
    pub fn fade(&self, scale: f64) -> f64 {
        ((self.pitch * scale - FADE_FROM) / FADE_OVER).clamp(0., 1.)
    }

    /// `normal`, the face's at `point`, tilted as an ISO thread's ridges would tilt it: by the
    /// flank angle on each flank, towards the side the flank faces along the helix, and not at all
    /// on the flat crest and root. `fade`, from 0 to 1, scales the tilt. Outside the extent,
    /// `normal` is kept.
    pub fn normal(&self, point: DVec3, normal: DVec3, fade: f64) -> DVec3 {
        let Some(offset) = self.ridge_offset(point) else {
            return normal;
        };
        // The shaft's crest is at the major diameter, the hole's at the minor.
        let (crest, root) = match self.external {
            true => (MAJOR_FLAT, MINOR_FLAT),
            false => (MINOR_FLAT, MAJOR_FLAT),
        };
        if offset.abs() <= crest || offset.abs() >= 0.5 - root {
            return normal;
        }
        // The way along the face that the offset grows fastest: along the axis, and back round
        // it by the helix. The angle round the axis grows fastest along axis × radial / |radial|².
        let from = point - self.origin;
        let radial = from - from.dot(self.axis) * self.axis;
        let round = self.axis.cross(radial) / radial.length_squared();
        let starts = f64::from(self.starts) * if self.left_hand { -1. } else { 1. };
        let up = self.axis / self.pitch - starts / std::f64::consts::TAU * round;
        let up = (up - up.dot(normal) * normal).normalize_or_zero();
        let angle = FLANK * fade;
        (angle.cos() * normal + angle.sin() * offset.signum() * up).normalize_or_zero()
    }
}

/// An isolated source vertex in scene coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct PointMarker {
    pub name: String,
    pub position: DVec3,
}

/// An edge as points along it.
#[derive(Clone, Debug)]
pub struct Edge {
    /// Such as golf's `Edge(3v1)`.
    pub name: String,
    pub points: Vec<DVec3>,
    /// Whether the line is drawn for something the model records and does not model, such as the
    /// end of a thread, rather than for an edge of its topology. Picks leave it out.
    pub cosmetic: bool,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedView {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Named(NamedView),
    /// The direction to look along.
    Vector(DVec3),
}

impl Direction {
    /// The direction to look along, and which way is up in the image. Z is up, and the front
    /// view looks along +y.
    pub fn look(self) -> (DVec3, DVec3) {
        let named = |v: NamedView| match v {
            NamedView::Front => (DVec3::Y, DVec3::Z),
            NamedView::Back => (-DVec3::Y, DVec3::Z),
            NamedView::Right => (-DVec3::X, DVec3::Z),
            NamedView::Left => (DVec3::X, DVec3::Z),
            NamedView::Top => (-DVec3::Z, DVec3::Y),
            NamedView::Bottom => (DVec3::Z, -DVec3::Y),
            NamedView::Iso => (DVec3::new(-1., 1., -1.).normalize(), DVec3::Z),
        };
        match self {
            Direction::Named(v) => named(v),
            Direction::Vector(v) => {
                let forward = v.normalize_or(DVec3::Y);
                let up = match forward.cross(DVec3::Z).length() < ALONG_Z {
                    true => DVec3::Y,
                    false => DVec3::Z,
                };
                (forward, up)
            }
        }
    }
}

impl Scene {
    /// The points each view is framed on: those of the bodies or the corners of the box in
    /// `frame`, or else those of the bodies that are not hidden. A frame that names no body of the
    /// scene gives the same as none.
    pub fn framed_points(&self) -> Vec<DVec3> {
        let visible = || {
            self.bodies
                .iter()
                .filter(|b| b.style != Style::Hidden)
                .flat_map(Body::points)
                .collect()
        };
        match &self.frame {
            None => visible(),
            Some(FrameOn::Box { min, max }) => (0..8)
                .map(|i| {
                    let pick = |bit: u32, lo: f64, hi: f64| if i >> bit & 1 == 1 { hi } else { lo };
                    DVec3::new(
                        pick(0, min.x, max.x),
                        pick(1, min.y, max.y),
                        pick(2, min.z, max.z),
                    )
                })
                .collect(),
            Some(FrameOn::Bodies(names)) => {
                let points = self
                    .bodies
                    .iter()
                    .filter(|b| names.contains(&b.name))
                    .flat_map(Body::points)
                    .collect::<Vec<_>>();
                match points.is_empty() {
                    true => visible(),
                    false => points,
                }
            }
        }
    }
}

/// The orthographic camera of a view of a scene, framed on [`Scene::framed_points`] with a margin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrthoCamera {
    /// The direction to look along.
    pub forward: DVec3,
    /// Up in the image, square to `forward`.
    pub up: DVec3,
    /// Right in the image.
    pub right: DVec3,
    /// The point at the middle of the image, on the plane through the origin square to `forward`.
    pub target: DVec3,
    /// Pixels per millimetre.
    pub scale: f64,
    pub size: (u32, u32),
}

impl OrthoCamera {
    pub fn new(scene: &Scene, view: View) -> Self {
        let (forward, up) = view.direction.look();
        let right = forward.cross(up).normalize();
        let up = right.cross(forward);
        let (mut lo, mut hi) = scene
            .framed_points()
            .into_iter()
            .map(|p| [p.dot(right), p.dot(up)])
            .fold(
                ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
                |(lo, hi), q| {
                    (
                        [lo[0].min(q[0]), lo[1].min(q[1])],
                        [hi[0].max(q[0]), hi[1].max(q[1])],
                    )
                },
            );
        if lo[0] > hi[0] {
            (lo, hi) = ([-1., -1.], [1., 1.]);
        }
        let (w, h) = (f64::from(view.size.0), f64::from(view.size.1));
        let usable = 1. - 2. * MARGIN;
        let span = [
            (hi[0] - lo[0]).max(SMALLEST_SPAN),
            (hi[1] - lo[1]).max(SMALLEST_SPAN),
        ];
        let centre = [(lo[0] + hi[0]) / 2., (lo[1] + hi[1]) / 2.];
        Self {
            forward,
            up,
            right,
            target: centre[0] * right + centre[1] * up,
            scale: (w * usable / span[0]).min(h * usable / span[1]),
            size: view.size,
        }
    }

    /// Looking along `forward` at `target`, with `up` towards the top of an image of `size`
    /// pixels that shows `height` millimetres from top to bottom.
    pub fn looking_at(
        target: DVec3,
        forward: DVec3,
        up: DVec3,
        height: f64,
        size: (u32, u32),
    ) -> Self {
        let forward = forward.normalize_or(DVec3::Y);
        let right = forward.cross(up).normalize_or(DVec3::X);
        let up = right.cross(forward);
        Self {
            forward,
            up,
            right,
            target: target - target.dot(forward) * forward,
            scale: f64::from(size.1) / height,
            size,
        }
    }

    /// The height the image shows, in millimetres.
    pub fn height(&self) -> f64 {
        f64::from(self.size.1) / self.scale
    }

    /// Pixel x and y, y down from the top, and depth, larger further away.
    pub fn project(&self, p: DVec3) -> [f64; 3] {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let q = p - self.target;
        [
            w / 2. + q.dot(self.right) * self.scale,
            h / 2. - q.dot(self.up) * self.scale,
            p.dot(self.forward),
        ]
    }

    /// The point at depth 0 that [`OrthoCamera::project`] takes to pixel x and y.
    pub fn unproject(&self, x: f64, y: f64) -> DVec3 {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        self.target + (x - w / 2.) / self.scale * self.right - (y - h / 2.) / self.scale * self.up
    }
}

/// A PNG image of one view.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub png: Vec<u8>,
    pub view: View,
    /// The camera the image was drawn with, where the renderer says: a pick replays it to find
    /// what a pixel shows.
    pub camera: Option<pick::PickCamera>,
}

/// One class around whichever backend draws.
#[derive(Clone)]
pub struct Renderer(Arc<dyn RenderBackend>);

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Renderer").field(&self.describe()).finish()
    }
}

impl Renderer {
    pub fn new(backend: impl RenderBackend + 'static) -> Self {
        Self(Arc::new(backend))
    }

    /// Draws on the CPU.
    pub fn cpu() -> Self {
        Self::new(Cpu)
    }

    /// Always `Unavailable`.
    pub fn unavailable() -> Self {
        Self::new(Unavailable)
    }

    pub fn describe(&self) -> RendererInfo {
        self.0.describe()
    }

    pub fn render(&self, scene: &Scene, views: &[View]) -> Result<Vec<Image>, RenderError> {
        for view in views {
            let (width, height) = view.size;
            if !IMAGE_SIZES.contains(&width) || !IMAGE_SIZES.contains(&height) {
                return Err(RenderError::Size { width, height });
            }
        }
        self.0.render(scene, views)
    }
}

struct Unavailable;

impl RenderBackend for Unavailable {
    fn describe(&self) -> RendererInfo {
        RendererInfo {
            name: "none".to_owned(),
        }
    }

    fn render(&self, _: &Scene, _: &[View]) -> Result<Vec<Image>, RenderError> {
        Err(RenderError::Unavailable)
    }
}

/// Decodes PNG images of one size and tiles them in rows of `columns`, as one PNG.
pub fn sheet(images: &[Image], columns: usize) -> Result<Vec<u8>, RenderError> {
    let pngs = images
        .iter()
        .map(|image| image.png.as_slice())
        .collect::<Vec<_>>();
    sheet_pngs(&pngs, columns)
}

/// Tiles borrowed PNG bytes without keeping all decoded tiles in memory.
pub fn sheet_pngs(images: &[&[u8]], columns: usize) -> Result<Vec<u8>, RenderError> {
    if images.is_empty() {
        return Err(RenderError::NoViews);
    }
    let columns = columns.clamp(1, images.len());
    let rows = images.len().div_ceil(columns);
    let mut size = None;
    let mut pixels = Vec::new();
    for (i, png) in images.iter().enumerate() {
        let (w, h, tile) = decode_png(png)?;
        if size.is_some_and(|previous| previous != (w, h)) {
            return Err(RenderError::MixedSizes);
        }
        let (width, height) = (w as usize * columns, h as usize * rows);
        if size.is_none() {
            pixels = vec![255u8; width * height * 4];
            size = Some((w, h));
        }
        let (x0, y0) = ((i % columns) * w as usize, (i / columns) * h as usize);
        for row in 0..h as usize {
            let from = row * w as usize * 4;
            let to = ((y0 + row) * width + x0) * 4;
            pixels[to..to + w as usize * 4].copy_from_slice(&tile[from..from + w as usize * 4]);
        }
    }
    let (w, h) = size.ok_or(RenderError::NoViews)?;
    encode_png(w * columns as u32, h * rows as u32, &pixels)
}

/// The width, height and 8-bit RGBA pixels of a PNG image.
pub fn decode_png(png: &[u8]) -> Result<(u32, u32, Vec<u8>), RenderError> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels)?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(RenderError::NotRgba);
    }
    pixels.truncate(info.buffer_size());
    Ok((info.width, info.height, pixels))
}

/// 8-bit RGBA pixels, row by row from the top, as a PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a tilted normal's part may be from its closed form: the rounding of a few
    /// operations on unit vectors.
    const ROUNDING: f64 = 1e-12;

    /// An M-style thread of pitch 1 along z through the origin, from z = -5 to 5.
    fn thread(starts: u32, left_hand: bool, external: bool) -> ThreadShade {
        ThreadShade {
            faces: vec![0],
            origin: DVec3::ZERO,
            axis: DVec3::Z,
            x: DVec3::X,
            pitch: 1.,
            starts,
            left_hand,
            phase: 0.,
            extent: [-5., 5.],
            external,
        }
    }

    #[test]
    fn a_point_is_placed_on_the_ridges_along_the_threads_helix() {
        // On +x the ridge is at the phase, half a pitch from the groove.
        let right = thread(1, false, true);
        assert_eq!(right.ridge_offset(DVec3::new(3., 0., 0.)), Some(0.));
        assert_eq!(right.ridge_offset(DVec3::new(3., 0., 2.25)), Some(0.25));
        // A quarter turn on, a right-hand ridge has advanced a quarter of the lead, a left-hand
        // one gone back as far, and a two-start one, of twice the lead, half a pitch.
        let quarter = |z| DVec3::new(0., 3., z);
        assert_eq!(right.ridge_offset(quarter(0.25)), Some(0.));
        assert_eq!(thread(1, true, true).ridge_offset(quarter(-0.25)), Some(0.));
        assert_eq!(thread(2, false, true).ridge_offset(quarter(0.5)), Some(0.));
        // In a hole, +x crosses a groove.
        assert_eq!(
            thread(1, false, false).ridge_offset(DVec3::new(2.5, 0., 0.5)),
            Some(0.)
        );
        assert_eq!(right.ridge_offset(DVec3::new(3., 0., 5.5)), None);
    }

    #[test]
    fn a_flank_tilts_the_normal_by_the_flank_angle_and_a_crest_or_root_does_not() {
        let right = thread(1, false, true);
        let at = |z| DVec3::new(3., 0., z);
        // The crest is an eighth of a pitch wide, the root a quarter.
        for z in [0., 0.06, 0.38, 0.5] {
            assert_eq!(right.normal(at(z), DVec3::X, 1.), DVec3::X, "at z = {z}");
        }
        let flank = |thread: &ThreadShade, z| thread.normal(at(z), DVec3::X, 1.);
        let up = flank(&right, 0.25);
        let down = flank(&right, -0.25);
        assert!((up.x - FLANK.cos()).abs() <= ROUNDING, "{up}");
        assert!((down.x - FLANK.cos()).abs() <= ROUNDING, "{down}");
        // The flank past the ridge faces on along the axis, and back round it by the helix.
        assert!(
            up.z > 0. && up.y < 0. && down.z < 0. && down.y > 0.,
            "{up} {down}"
        );
        let left = flank(&thread(1, true, true), 0.25);
        assert!(left.z > 0. && left.y > 0., "{left}");
        assert_eq!(right.normal(at(0.25), DVec3::X, 0.), DVec3::X);
    }

    #[test]
    fn the_flanks_fade_in_as_a_pitch_spans_from_two_to_six_pixels() {
        let right = thread(1, false, true);
        let fades = [1., 2., 4., 6., 8.].map(|scale| right.fade(scale));
        assert_eq!(fades, [0., 0., 0.5, 1., 1.]);
    }
}
