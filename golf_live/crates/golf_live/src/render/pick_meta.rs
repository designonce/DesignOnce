/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What a `golf render` PNG records so that `golf pick` can find the face or edge under a pixel
//! after the renderer has gone: the saved model it shows, which renderer drew it with which mesh,
//! what each drawn part looked like, the section view, and each tile's rectangle and camera.
//!
//! The record holds no paths, no part names and no other text from the user: parts are named by
//! opaque ids, and the request by a digest. Picks treat a PNG as untrusted, so
//! [`PickMetadata::check`] checks every number before anything else reads it.
//!
//! Coordinates: a tile's `rect` is `[x, y, width, height]` in the PNG's pixels, from its top left.
//! A pixel `(px, py)` of the tile has its centre at `(px + 0.5, py + 0.5)`; with `u` and `v` its
//! offset in the tile, it is at normalized device coordinates `(2u / width - 1, 1 - 2v / height)`.
//! The camera's `view` takes world millimetres to camera space and its `projection` camera space to
//! OpenGL clip space, both as 16 numbers in column-major order as three.js stores them
//! (`matrixWorldInverse` and `projectionMatrix`). Depth from `near` to `far` maps to NDC z from -1
//! to 1; what lies outside was clipped.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use sha2::Digest;

/// The record's `schema`.
pub(crate) const SCHEMA: &str = "golf.render-pick";
/// The record's `version`. A pick refuses any other.
pub(crate) const VERSION: u32 = 1;
/// The renderer recipe this golf replays: the meshes, culling, depth and edge rules each renderer
/// drew with. A change to either renderer that moves what a pixel shows gives a new recipe.
pub(crate) const RECIPE: u32 = 1;
/// The most tiles one image has: `viewer.capture` takes at most 64 views.
pub(crate) const MAX_TILES: usize = 64;
/// The most parts a record lists.
pub(crate) const MAX_PARTS: usize = 100_000;
/// The most section planes, as `golf render` takes.
pub(crate) const MAX_SECTION_PLANES: usize = 3;
/// The most highlight ids one part lists.
pub(crate) const MAX_HIGHLIGHTS: usize = 10_000;
/// The longest opaque id or highlight id.
const MAX_ID: usize = 128;
/// The widest or tallest image or tile, in pixels.
pub(crate) const MAX_SIDE: u32 = 16_384;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PickMetadata {
    /// [`SCHEMA`].
    pub schema: String,
    /// [`VERSION`].
    pub version: u32,
    /// The saved model's fingerprint, lowercase hex.
    pub fingerprint: String,
    /// The SHA-256 of the model's logical name, lowercase hex (`pick_png::model_hash`).
    pub model_hash: String,
    pub renderer: Renderer,
    /// The whole image's width and height in pixels.
    pub size: [u32; 2],
    pub request: Request,
    /// Each part the render drew, hid or made faint, in the session scene's order: the body index
    /// of a hit is an index into this list.
    pub parts: Vec<Part>,
    /// The image's tiles: one for a single view, one for each view of a sheet.
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum RendererName {
    /// Cinema JS in a browser: a live page, golf live open's headless page or a one-off browser.
    CinemaJs,
    /// golf_render on the CPU.
    #[serde(rename = "golf_render")]
    GolfRender,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Mesh {
    /// The public transfer's tessellation, which Cinema JS draws (0.1 mm and 15 degrees).
    Transfer,
    /// The session's own meshes and edge samples, which golf_render draws.
    Session,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Renderer {
    pub name: RendererName,
    /// [`RECIPE`].
    pub recipe: u32,
    pub mesh: Mesh,
    /// Coverage samples per pixel: 4 for Cinema JS's multisampled target, 1 for golf_render,
    /// which samples each pixel's centre.
    pub samples: u32,
    /// How far behind a surface an edge is still drawn.
    pub edge_depth_bias: EdgeDepthBias,
}

/// How far behind the surface in front of it an edge still shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub(crate) enum EdgeDepthBias {
    /// golf_render's: `fraction` of the depth of the scene's bodies along the view, hidden ones
    /// too, and at least `min_mm` millimetres (`golf_render::edge_depth_bias`).
    SceneDepth { fraction: f64, min_mm: f64 },
    /// Cinema JS's: `pixels` device pixels of world depth at the edge, and at least `depth_steps`
    /// steps of a 24-bit depth buffer across the camera's depth range
    /// (`cinema_js/src/render/edges.ts`, `edgeDepthOffset`).
    Screen { pixels: f64, depth_steps: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    /// The SHA-256 of the resolved render request as golf wrote it (`resolved_render`),
    /// lowercase hex, so a replay can tell that it rebuilt the same request.
    pub digest: String,
    /// The section view's planes `[nx, ny, nz, d]`, each keeping `n·p >= d`.
    pub section: Vec<[f64; 4]>,
    /// Whether what the section view cuts away is drawn faint.
    pub section_ghost: bool,
    /// Whether the edges behind faces are drawn.
    pub show_hidden_edges: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Style {
    Normal,
    Faint,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Part {
    /// The part's opaque placement id in the saved model.
    pub id: String,
    pub style: Style,
    /// Whether the section view cuts it.
    pub cut: bool,
    /// The face and edge ids drawn highlighted, as the saved revision names them: a faint part's
    /// highlighted faces are drawn solid on both sides.
    pub highlight: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum View {
    /// A named view, such as `iso`.
    Named(String),
    /// The direction looked along.
    Direction([f64; 3]),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tile {
    /// `[x, y, width, height]` in the PNG's pixels.
    pub rect: [u32; 4],
    pub view: View,
    pub camera: Camera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Projection {
    Orthographic,
    Perspective,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Camera {
    pub projection: Projection,
    /// World millimetres to camera space, column-major.
    pub view: [f64; 16],
    /// Camera space to clip space, column-major, with the depth range fitted.
    #[serde(alias = "projectionMatrix")]
    pub projection_matrix: [f64; 16],
    /// The depth range in millimetres from the camera.
    pub near: f64,
    pub far: f64,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub(crate) enum MetadataError {
    #[error("the image's pick record is {0}, not {SCHEMA}")]
    Schema(String),
    #[error(
        "the image's pick record has version {0}; this golf reads version {VERSION}. Run golf \
         render again."
    )]
    Version(u32),
    #[error(
        "the image was drawn with renderer recipe {0}; this golf replays recipe {RECIPE}. Run \
         golf render again."
    )]
    Recipe(u32),
    #[error("the image's pick record is not valid: {0}")]
    Invalid(String),
    #[error(
        "this page's Cinema JS does not say which placement it drew each part of, so golf pick \
         could not trust its images"
    )]
    NoOwners,
}

fn invalid(what: impl Into<String>) -> MetadataError {
    MetadataError::Invalid(what.into())
}

fn is_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An opaque id or saved entity id: short, and only letters, digits and `()_-.:/v`.
fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_ID
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"()_-.:/".contains(&b))
}

impl PickMetadata {
    /// Checks the record against an image of `width` by `height` pixels: its schema, version and
    /// recipe, every count against its limit, every number finite, and every tile inside the
    /// image, apart from the others and with a camera that can be inverted.
    pub(crate) fn check(&self, width: u32, height: u32) -> Result<(), MetadataError> {
        if self.schema != SCHEMA {
            return Err(MetadataError::Schema(self.schema.clone()));
        }
        if self.version != VERSION {
            return Err(MetadataError::Version(self.version));
        }
        if self.renderer.recipe != RECIPE {
            return Err(MetadataError::Recipe(self.renderer.recipe));
        }
        if !is_hex(&self.model_hash) {
            return Err(invalid("model_hash is not a SHA-256"));
        }
        if self.fingerprint.is_empty()
            || self.fingerprint.len() > MAX_ID
            || !self.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid("fingerprint is not hex"));
        }
        if !is_hex(&self.request.digest) {
            return Err(invalid("request.digest is not a SHA-256"));
        }
        if self.size != [width, height] {
            return Err(invalid(format!(
                "it is for an image of {}x{} pixels, and the image is {width}x{height}",
                self.size[0], self.size[1]
            )));
        }
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err(invalid("the image's size is out of range"));
        }
        let samples = self.renderer.samples;
        if !(1..=64).contains(&samples) {
            return Err(invalid("renderer.samples is out of range"));
        }
        match self.renderer.edge_depth_bias {
            EdgeDepthBias::SceneDepth { fraction, min_mm }
                if fraction.is_finite() && fraction >= 0. && min_mm.is_finite() && min_mm >= 0. => {
            }
            EdgeDepthBias::Screen {
                pixels,
                depth_steps,
            } if pixels.is_finite()
                && pixels >= 0.
                && depth_steps.is_finite()
                && depth_steps >= 0. => {}
            _ => return Err(invalid("renderer.edge_depth_bias is not a distance")),
        }
        if self.request.section.len() > MAX_SECTION_PLANES {
            return Err(invalid("more section planes than golf render takes"));
        }
        for plane in &self.request.section {
            let normal = plane[0].hypot(plane[1]).hypot(plane[2]);
            if !plane.iter().all(|v| v.is_finite()) || normal <= 0. {
                return Err(invalid("a section plane has no normal"));
            }
        }
        if self.parts.len() > MAX_PARTS {
            return Err(invalid("too many parts"));
        }
        for part in &self.parts {
            if !is_id(&part.id) {
                return Err(invalid("a part id is not an opaque id"));
            }
            if part.highlight.len() > MAX_HIGHLIGHTS || !part.highlight.iter().all(|id| is_id(id)) {
                return Err(invalid("a part's highlight ids are not entity ids"));
            }
        }
        if self.tiles.is_empty() || self.tiles.len() > MAX_TILES {
            return Err(invalid(format!("it needs 1 to {MAX_TILES} tiles")));
        }
        for (index, tile) in self.tiles.iter().enumerate() {
            tile.check(width, height)
                .map_err(|why| invalid(format!("tile {index}: {why}")))?;
            if self.tiles[..index]
                .iter()
                .any(|other| overlap(&other.rect, &tile.rect))
            {
                return Err(invalid(format!("tile {index} overlaps another")));
            }
        }
        Ok(())
    }

    /// The tile that pixel `(x, y)` is in, and its index; `None` in padding between tiles.
    #[cfg(test)]
    pub(crate) fn tile_at(&self, x: u32, y: u32) -> Option<(usize, &Tile)> {
        self.tiles.iter().enumerate().find(|(_, tile)| {
            let [left, top, w, h] = tile.rect;
            (left..left + w).contains(&x) && (top..top + h).contains(&y)
        })
    }
}

fn overlap(a: &[u32; 4], b: &[u32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

impl Tile {
    fn check(&self, width: u32, height: u32) -> Result<(), String> {
        let [x, y, w, h] = self.rect;
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|r| r > width)
            || y.checked_add(h).is_none_or(|b| b > height)
        {
            return Err("its rectangle is not inside the image".to_owned());
        }
        match &self.view {
            View::Named(name)
                if ["front", "back", "left", "right", "top", "bottom", "iso"]
                    .contains(&name.as_str()) => {}
            View::Direction(direction)
                if direction.iter().all(|v| v.is_finite())
                    && direction.iter().any(|v| *v != 0.) => {}
            _ => return Err("its view is not a named view or a direction".to_owned()),
        }
        self.camera.check()
    }
}

impl Camera {
    fn check(&self) -> Result<(), String> {
        let numbers = self
            .view
            .iter()
            .chain(&self.projection_matrix)
            .chain([&self.near, &self.far]);
        if !numbers.into_iter().all(|v| v.is_finite()) {
            return Err("its camera has a number that is not finite".to_owned());
        }
        if self.near >= self.far {
            return Err("its camera's depth range is empty".to_owned());
        }
        if self.projection == Projection::Perspective && self.near <= 0. {
            return Err("its perspective camera's near plane is not in front of it".to_owned());
        }
        // The last row of a perspective projection is (0, 0, -1, 0), of an orthographic one
        // (0, 0, 0, 1); column-major, the row is elements 3, 7, 11 and 15.
        let last = [
            self.projection_matrix[3],
            self.projection_matrix[7],
            self.projection_matrix[11],
            self.projection_matrix[15],
        ];
        let expected = match self.projection {
            Projection::Orthographic => [0., 0., 0., 1.],
            Projection::Perspective => [0., 0., -1., 0.],
        };
        if last.iter().zip(expected).any(|(a, b)| (a - b).abs() > 1e-9) {
            return Err("its projection does not match its kind".to_owned());
        }
        if determinant(&self.view).abs() < 1e-9 || determinant(&self.projection_matrix) == 0. {
            return Err("its camera cannot be inverted".to_owned());
        }
        Ok(())
    }
}

/// The determinant of a 4×4 matrix.
fn determinant(m: &[f64; 16]) -> f64 {
    let at = |row: usize, column: usize| m[column * 4 + row];
    let minor = |skip_row: usize, skip_column: usize| {
        let rows = (0..4).filter(|r| *r != skip_row).collect::<Vec<_>>();
        let columns = (0..4).filter(|c| *c != skip_column).collect::<Vec<_>>();
        let a = |i: usize, j: usize| at(rows[i], columns[j]);
        a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1))
            - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
            + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0))
    };
    (0..4)
        .map(|column| {
            let sign = if column % 2 == 0 { 1. } else { -1. };
            sign * at(0, column) * minor(0, column)
        })
        .sum()
}

/// What a renderer gives with its images: the recipe it drew with, its samples per pixel and, for
/// each image in order, where its tiles are and the cameras that drew them. Cinema JS pages send it
/// with their captures; golf_render's worker reply carries it as `capture`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Drawn {
    pub recipe: u32,
    pub samples: u32,
    pub tiles: Vec<Vec<DrawnTile>>,
    /// The placement each instance a Cinema JS page drew belongs to, by the request's part name:
    /// one for each instance, so a placement of several bodies is listed once for each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owners: Vec<Owner>,
}

/// A drawn instance's part, as the render request names it, and its placement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Owner {
    pub part: String,
    /// `None` where the model's transfer gives no placement ids.
    pub occurrence: Option<golf_live_protocol::OccurrenceRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DrawnTile {
    pub rect: [u32; 4],
    pub camera: Camera,
}

/// Cinema JS's edge depth rule (`cinema_js/src/render/edges.ts`).
const CINEMA_EDGE_BIAS: EdgeDepthBias = EdgeDepthBias::Screen {
    pixels: 2.,
    depth_steps: 4.,
};
/// golf_render's edge depth rule (`golf_render::edge_depth_bias`).
const CPU_EDGE_BIAS: EdgeDepthBias = EdgeDepthBias::SceneDepth {
    fraction: 1e-3,
    min_mm: 1e-6,
};

/// The width and height a PNG's header gives.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    (png.starts_with(b"\x89PNG\r\n\x1a\n") && png.get(12..16) == Some(b"IHDR"))
        .then(|| Some((number(16)?, number(20)?)))
        .flatten()
}

/// The columns and rows of a sheet of `views` tiles, as both renderers lay it out: about the
/// square root of the number of views across, left to right then down.
pub(crate) fn sheet_grid(views: usize) -> (u32, u32) {
    let across = (views as f64).sqrt().ceil().max(1.) as usize;
    (across as u32, views.div_ceil(across) as u32)
}

/// The width and height of each image of a resolved render request: the size asked for, or for
/// a sheet that size times its grid.
fn image_size(resolved: &Value) -> Result<(u32, u32), MetadataError> {
    let size = resolved["size"]
        .as_array()
        .and_then(|size| Some((size.first()?.as_u64()?, size.get(1)?.as_u64()?)))
        .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)))
        .ok_or_else(|| invalid("the render has no size"))?;
    let views = resolved["views"].as_array().map_or(0, Vec::len);
    if resolved["sheet"] != true {
        return Ok(size);
    }
    let (across, down) = sheet_grid(views);
    match (size.0.checked_mul(across), size.1.checked_mul(down)) {
        (Some(width), Some(height)) => Ok((width, height)),
        _ => Err(invalid("the sheet is too large")),
    }
}

/// Refuses a render, as its resolved request plans it, whose images `golf pick` could not read:
/// checked before anything draws them.
pub(crate) fn check_size(resolved: &Value) -> anyhow::Result<()> {
    let (width, height) = image_size(resolved)?;
    crate::pick_png::check_pixels(width, height)
}

/// Checks that a page drew each part of the render as the session drew it: each instance the
/// page drew belongs to its part's placement (`resolved_render.occurrences`), and each part drawn
/// has as many instances as its placement has bodies, sheets and wireframes
/// (`resolved_render.owner_counts`). A render whose request gives neither is not checked; a page
/// that lists no instances for one that does is an older Cinema JS.
fn check_owners(result: &Value, drawn: &Drawn) -> Result<(), MetadataError> {
    let resolved = &result["resolved_render"];
    let placements = resolved["occurrences"]
        .as_object()
        .filter(|placements| !placements.is_empty());
    let counts = resolved["owner_counts"]
        .as_object()
        .filter(|counts| !counts.is_empty());
    if placements.is_none() && counts.is_none() {
        return Ok(());
    }
    let drawn_parts = result["scene_parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["style"] != "hidden")
        .filter_map(|part| part["name"].as_str())
        .collect::<Vec<_>>();
    // A render whose drawn parts have no instances, all hidden or empty, lists none.
    let expects_owners =
        drawn_parts
            .iter()
            .any(|part| match counts.and_then(|counts| counts.get(*part)) {
                Some(count) => count.as_u64() != Some(0),
                None => placements.is_some_and(|p| p.contains_key(*part)),
            });
    if drawn.owners.is_empty() && expects_owners {
        return Err(MetadataError::NoOwners);
    }
    if let Some(placements) = placements {
        for owner in &drawn.owners {
            let Some(expected) = placements.get(&owner.part) else {
                continue;
            };
            let expected =
                serde_json::from_value::<golf_live_protocol::OccurrenceRef>(expected.clone())
                    .map_err(|e| {
                        invalid(format!("the render's placement of {:?}: {e}", owner.part))
                    })?;
            if owner.occurrence.as_ref() != Some(&expected) {
                return Err(invalid(format!(
                    "the page drew {:?} at another placement than the render's",
                    owner.part
                )));
            }
        }
    }
    if let Some(owner) = drawn
        .owners
        .iter()
        .find(|owner| !drawn_parts.contains(&owner.part.as_str()))
    {
        return Err(invalid(format!(
            "the page drew {:?}, which the render does not draw",
            owner.part
        )));
    }
    let mut instances = std::collections::BTreeMap::<&str, u64>::new();
    for owner in &drawn.owners {
        *instances.entry(owner.part.as_str()).or_default() += 1;
    }
    for part in drawn_parts {
        let found = instances.get(part).copied().unwrap_or(0);
        let expected = match counts.and_then(|counts| counts.get(part)) {
            Some(count) => Some(
                count
                    .as_u64()
                    .ok_or_else(|| invalid(format!("the render's count of {part:?}")))?,
            ),
            None => None,
        };
        let wrong = match expected {
            Some(expected) => found != expected,
            None => found == 0 && placements.is_some_and(|p| p.contains_key(part)),
        };
        if wrong {
            return Err(invalid(format!(
                "the page drew {found} instances of {part:?}; the render drew {}",
                expected.map_or("some".to_owned(), |n| n.to_string())
            )));
        }
    }
    Ok(())
}

/// The SHA-256 of a resolved render request as JSON, lowercase hex.
pub(crate) fn request_digest(resolved: &Value) -> String {
    format!(
        "{:x}",
        sha2::Sha256::digest(resolved.to_string().as_bytes())
    )
}

/// The pick records of a render's images, `pngs`, drawn by `renderer` as `drawn` says.
///
/// `result` is the worker's reply to the render: its `model_fingerprint`, its `resolved_render`
/// and its `scene_parts`, each drawn part's `name`, opaque `key` and `style` in the scene's order.
/// Part names are read here to match parts to the request and never go into a record. Each record
/// is checked against its image.
pub(crate) fn records(
    result: &Value,
    model_hash: &str,
    renderer: RendererName,
    drawn: &Drawn,
    pngs: &[Vec<u8>],
) -> Result<Vec<PickMetadata>, MetadataError> {
    if drawn.recipe != RECIPE {
        return Err(MetadataError::Recipe(drawn.recipe));
    }
    let fingerprint = result["model_fingerprint"]
        .as_str()
        .ok_or_else(|| invalid("the render has no model fingerprint"))?;
    let resolved = &result["resolved_render"];
    let views = resolved["views"]
        .as_array()
        .ok_or_else(|| invalid("the render names no views"))?
        .iter()
        .map(|view| serde_json::from_value::<View>(view.clone()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| invalid(format!("a view: {e}")))?;
    let sheet = resolved["sheet"] == true;
    let expected_size = image_size(resolved)?;
    let tile_size = image_size(&serde_json::json!({"size": resolved["size"]}))?;
    let expected_images = if sheet { 1 } else { views.len() };
    if pngs.len() != expected_images || drawn.tiles.len() != expected_images {
        return Err(invalid(format!(
            "{} images and {} tile lists came for a render of {expected_images} images",
            pngs.len(),
            drawn.tiles.len()
        )));
    }
    let names = |key: &str| -> Vec<&str> {
        resolved[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let cut = names("cut");
    if renderer == RendererName::CinemaJs {
        check_owners(result, drawn)?;
    }
    let parts = result["scene_parts"]
        .as_array()
        .ok_or_else(|| invalid("the render lists no scene parts"))?
        .iter()
        .map(|part| {
            let name = part["name"]
                .as_str()
                .ok_or_else(|| invalid("a scene part has no name"))?;
            let id = part["key"]
                .as_str()
                .ok_or_else(|| invalid("a scene part has no key"))?;
            let style = serde_json::from_value(part["style"].clone())
                .map_err(|e| invalid(format!("a scene part's style: {e}")))?;
            let highlight = resolved["highlight"][name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            Ok(Part {
                id: id.to_owned(),
                style,
                cut: cut.contains(&name),
                highlight,
            })
        })
        .collect::<Result<Vec<_>, MetadataError>>()?;
    let section: Vec<[f64; 4]> = resolved["section"]
        .as_array()
        .map(|planes| serde_json::from_value(Value::Array(planes.clone())))
        .transpose()
        .map_err(|e| invalid(format!("the section view: {e}")))?
        .unwrap_or_default();
    let request = Request {
        digest: request_digest(resolved),
        section,
        section_ghost: resolved["section_ghost"] == true,
        show_hidden_edges: resolved["show_hidden_edges"] == true,
    };
    let (mesh, samples, edge_depth_bias) = match renderer {
        RendererName::CinemaJs => (Mesh::Transfer, drawn.samples, CINEMA_EDGE_BIAS),
        RendererName::GolfRender => (Mesh::Session, 1, CPU_EDGE_BIAS),
    };
    pngs.iter()
        .zip(&drawn.tiles)
        .enumerate()
        .map(|(index, (png, tiles))| {
            let (width, height) =
                png_size(png).ok_or_else(|| invalid(format!("image {index} is not a PNG")))?;
            if (width, height) != expected_size {
                return Err(invalid(format!(
                    "image {index} is {width}x{height} pixels; the render asked for {}x{}",
                    expected_size.0, expected_size.1
                )));
            }
            if let Some(tile) = tiles
                .iter()
                .find(|tile| tile.rect[2..] != [tile_size.0, tile_size.1])
            {
                return Err(invalid(format!(
                    "image {index} has a tile of {}x{} pixels; the render asked for {}x{}",
                    tile.rect[2], tile.rect[3], tile_size.0, tile_size.1
                )));
            }
            let image_views = if sheet {
                &views[..]
            } else {
                &views[index..=index]
            };
            if tiles.len() != image_views.len() {
                return Err(invalid(format!(
                    "image {index} has {} tiles for {} views",
                    tiles.len(),
                    image_views.len()
                )));
            }
            let record = PickMetadata {
                schema: SCHEMA.to_owned(),
                version: VERSION,
                fingerprint: fingerprint.to_owned(),
                model_hash: model_hash.to_owned(),
                renderer: Renderer {
                    name: renderer,
                    recipe: RECIPE,
                    mesh,
                    samples,
                    edge_depth_bias: edge_depth_bias.clone(),
                },
                size: [width, height],
                request: request.clone(),
                parts: parts.clone(),
                tiles: tiles
                    .iter()
                    .zip(image_views)
                    .map(|(tile, view)| Tile {
                        rect: tile.rect,
                        view: view.clone(),
                        camera: tile.camera.clone(),
                    })
                    .collect(),
            };
            record.check(width, height)?;
            Ok(record)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// An orthographic camera looking down -z at the origin, keeping depths 1 to 100.
    fn camera() -> Value {
        let (near, far) = (1., 100.);
        json!({
            "projection": "orthographic",
            "view": [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., -50., 1.],
            "projectionMatrix": [0.1, 0., 0., 0., 0., 0.1, 0., 0., 0., 0., -2. / (far - near), 0.,
                0., 0., -(far + near) / (far - near), 1.],
            "near": near,
            "far": far,
        })
    }

    /// A PNG header of `width` by `height`: what [`records`] reads of an image.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png
    }

    fn result(sheet: bool) -> Value {
        json!({
            "model_fingerprint": "0123abcd",
            "resolved_render": {
                "views": ["top", [1., 0., 0.]],
                "sheet": sheet,
                "size": [40, 30],
                "cut": ["spacer"],
                "faint": ["plate"],
                "highlight": {"spacer": ["Face(3v1)"]},
                "section": [[0., 0., 1., 2.]],
                "section_ghost": true,
                "show_hidden_edges": false,
            },
            "scene_parts": [
                {"name": "plate", "key": "00112233445566778899aabbccddeeff", "style": "faint"},
                {"name": "spacer", "key": "ffeeddccbbaa99887766554433221100", "style": "normal"},
            ],
        })
    }

    fn drawn(tiles: Value) -> Drawn {
        serde_json::from_value(json!({"recipe": RECIPE, "samples": 4, "tiles": tiles}))
            .expect("a page's capture")
    }

    const HASH: &str = "a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5";

    #[test]
    fn a_sheet_records_each_view_s_tile_and_camera_with_no_part_names() {
        let tiles = json!([[{"rect": [0, 0, 40, 30], "camera": camera()},
            {"rect": [40, 0, 40, 30], "camera": camera()}]]);
        let records = records(
            &result(true),
            HASH,
            RendererName::CinemaJs,
            &drawn(tiles),
            &[png(80, 30)],
        )
        .expect("one record");
        let [record] = &records[..] else {
            panic!("one record for the sheet: {records:?}")
        };
        assert_eq!(record.size, [80, 30]);
        assert_eq!(
            record
                .tiles
                .iter()
                .map(|t| (t.rect, &t.view))
                .collect::<Vec<_>>(),
            [
                ([0, 0, 40, 30], &View::Named("top".to_owned())),
                ([40, 0, 40, 30], &View::Direction([1., 0., 0.]))
            ]
        );
        assert_eq!(record.renderer.mesh, Mesh::Transfer);
        assert_eq!(record.renderer.samples, 4);
        assert_eq!(record.renderer.edge_depth_bias, CINEMA_EDGE_BIAS);
        assert_eq!(
            record.parts,
            [
                Part {
                    id: "00112233445566778899aabbccddeeff".to_owned(),
                    style: Style::Faint,
                    cut: false,
                    highlight: vec![],
                },
                Part {
                    id: "ffeeddccbbaa99887766554433221100".to_owned(),
                    style: Style::Normal,
                    cut: true,
                    highlight: vec!["Face(3v1)".to_owned()],
                }
            ]
        );
        assert_eq!(record.request.section, [[0., 0., 1., 2.]]);
        assert!(record.request.section_ghost);
        assert_eq!(
            record.request.digest,
            request_digest(&result(true)["resolved_render"])
        );
        let text = serde_json::to_string(record).expect("JSON");
        assert!(
            !text.contains("plate") && !text.contains("spacer"),
            "{text}"
        );
        // The record reads back as written.
        let back: PickMetadata = serde_json::from_str(&text).expect("the record");
        assert_eq!(&back, record);
        assert_eq!(back.tile_at(39, 29).map(|(i, _)| i), Some(0));
        assert_eq!(back.tile_at(40, 0).map(|(i, _)| i), Some(1));
        assert_eq!(back.tile_at(80, 0), None);
    }

    #[test]
    fn separate_views_get_one_record_each_and_golf_render_s_rules() {
        let tiles = json!([[{"rect": [0, 0, 40, 30], "camera": camera()}],
            [{"rect": [0, 0, 40, 30], "camera": camera()}]]);
        let records = records(
            &result(false),
            HASH,
            RendererName::GolfRender,
            &drawn(tiles),
            &[png(40, 30), png(40, 30)],
        )
        .expect("two records");
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].tiles[0].view, View::Direction([1., 0., 0.]));
        assert_eq!(records[0].renderer.mesh, Mesh::Session);
        assert_eq!(records[0].renderer.samples, 1);
        assert_eq!(records[0].renderer.edge_depth_bias, CPU_EDGE_BIAS);
    }

    #[test]
    fn a_capture_that_does_not_match_the_render_is_refused() {
        let one = json!([[{"rect": [0, 0, 40, 30], "camera": camera()}]]);
        let refused = |result: &Value, tiles: Value, pngs: &[Vec<u8>]| {
            records(result, HASH, RendererName::CinemaJs, &drawn(tiles), pngs).expect_err("refused")
        };
        // Two views, one image.
        assert!(matches!(
            refused(&result(false), one.clone(), &[png(40, 30)]),
            MetadataError::Invalid(_)
        ));
        // A sheet of two views with one tile.
        assert!(matches!(
            refused(&result(true), one.clone(), &[png(80, 30)]),
            MetadataError::Invalid(_)
        ));
        // A tile outside its image.
        let outside = json!([[{"rect": [0, 0, 40, 30], "camera": camera()},
            {"rect": [41, 0, 40, 30], "camera": camera()}]]);
        assert!(matches!(
            refused(&result(true), outside, &[png(80, 30)]),
            MetadataError::Invalid(_)
        ));
        // Another recipe.
        let mut other = drawn(json!([[{"rect": [0, 0, 80, 30], "camera": camera()}]]));
        other.recipe = RECIPE + 1;
        assert_eq!(
            records(
                &result(true),
                HASH,
                RendererName::CinemaJs,
                &other,
                &[png(80, 30)]
            ),
            Err(MetadataError::Recipe(RECIPE + 1))
        );
    }

    #[test]
    fn a_render_whose_sheet_is_larger_than_a_pick_reads_is_refused_before_it_draws() {
        let request = |views: usize, sheet: bool| json!({"views": vec!["iso"; views], "sheet": sheet, "size": [3840, 2160]});
        // Four 3840×2160 tiles make a 7680×4320 sheet, above the limit; three leave a padded cell
        // in the same grid.
        for views in [3, 4] {
            let error = check_size(&request(views, true)).expect_err("too large");
            assert!(error.to_string().contains("7680x4320"), "{error}");
        }
        check_size(&request(2, true)).expect("7680×2160 is small enough");
        check_size(&request(4, false)).expect("each view is its own image");
        assert_eq!(sheet_grid(3), (2, 2));
        assert_eq!(sheet_grid(5), (3, 2));
    }

    #[test]
    fn images_and_tiles_of_another_size_than_the_render_asked_for_are_refused() {
        let tiles = json!([[{"rect": [0, 0, 40, 30], "camera": camera()}],
            [{"rect": [0, 0, 40, 30], "camera": camera()}]]);
        let error = records(
            &result(false),
            HASH,
            RendererName::CinemaJs,
            &drawn(tiles),
            &[png(40, 30), png(80, 60)],
        )
        .expect_err("the second image is twice the size");
        assert!(
            error.to_string().contains("image 1 is 80x60 pixels"),
            "{error}"
        );
        let small = json!([[{"rect": [0, 0, 40, 30], "camera": camera()},
            {"rect": [40, 0, 20, 30], "camera": camera()}]]);
        let error = records(
            &result(true),
            HASH,
            RendererName::CinemaJs,
            &drawn(small),
            &[png(80, 30)],
        )
        .expect_err("a tile is half the size");
        assert!(
            error.to_string().contains("a tile of 20x30 pixels"),
            "{error}"
        );
    }

    #[test]
    fn a_page_must_draw_each_part_at_the_placement_the_render_drew() {
        let mut result = result(true);
        let first = json!({"root": "r", "path": ["a"]});
        let second = json!({"root": "r", "path": ["b"]});
        result["resolved_render"]["occurrences"] = json!({"plate": first, "spacer": second});
        let tiles = json!([[{"rect": [0, 0, 40, 30], "camera": camera()},
            {"rect": [40, 0, 40, 30], "camera": camera()}]]);
        let with = |owners: Value| {
            let mut drawn = drawn(tiles.clone());
            drawn.owners = serde_json::from_value(owners).expect("owners");
            records(
                &result,
                HASH,
                RendererName::CinemaJs,
                &drawn,
                &[png(80, 30)],
            )
        };
        // Two bodies of the plate's placement, and the spacer.
        with(
            json!([{"part": "plate", "occurrence": first}, {"part": "plate", "occurrence": first},
            {"part": "spacer", "occurrence": second}]),
        )
        .expect("each part at its placement");
        assert!(matches!(
            with(json!([{"part": "plate", "occurrence": second},
                {"part": "spacer", "occurrence": second}])),
            Err(MetadataError::Invalid(_))
        ));
        assert!(matches!(
            with(json!([{"part": "plate", "occurrence": first}])),
            Err(MetadataError::Invalid(_))
        ));
        assert_eq!(with(json!([])), Err(MetadataError::NoOwners));
        // With counts, the plate's placement has two bodies: one instance of it is too few.
        result["resolved_render"]["owner_counts"] = json!({"plate": 2, "spacer": 1});
        let with = |owners: Value| {
            let mut drawn = drawn(tiles.clone());
            drawn.owners = serde_json::from_value(owners).expect("owners");
            records(
                &result,
                HASH,
                RendererName::CinemaJs,
                &drawn,
                &[png(80, 30)],
            )
        };
        with(
            json!([{"part": "plate", "occurrence": first}, {"part": "plate", "occurrence": first},
            {"part": "spacer", "occurrence": second}]),
        )
        .expect("as many instances as bodies");
        assert!(matches!(
            with(json!([{"part": "plate", "occurrence": first},
                {"part": "spacer", "occurrence": second}])),
            Err(MetadataError::Invalid(_))
        ));
        // A placement the transfer has no id for does not match one the render has.
        assert!(matches!(
            with(
                json!([{"part": "plate", "occurrence": null}, {"part": "plate", "occurrence": first},
                {"part": "spacer", "occurrence": second}])
            ),
            Err(MetadataError::Invalid(_))
        ));
        // A part the render hides is not drawn.
        assert!(matches!(
            with(
                json!([{"part": "plate", "occurrence": first}, {"part": "plate", "occurrence": first},
                {"part": "spacer", "occurrence": second}, {"part": "other", "occurrence": null}])
            ),
            Err(MetadataError::Invalid(_))
        ));
        // A render whose drawn parts have no instances lists none.
        let mut empty = result.clone();
        empty["resolved_render"]["owner_counts"] = json!({"plate": 0, "spacer": 0});
        empty["resolved_render"]["occurrences"] = json!({});
        records(
            &empty,
            HASH,
            RendererName::CinemaJs,
            &drawn(tiles.clone()),
            &[png(80, 30)],
        )
        .expect("nothing to draw");
        // golf_render draws from the session's own scene: nothing to check.
        records(
            &result,
            HASH,
            RendererName::GolfRender,
            &drawn(tiles.clone()),
            &[png(80, 30)],
        )
        .expect("golf_render's images");
    }

    fn record() -> PickMetadata {
        let tiles = json!([[{"rect": [0, 0, 40, 30], "camera": camera()},
            {"rect": [40, 0, 40, 30], "camera": camera()}]]);
        records(
            &result(true),
            HASH,
            RendererName::CinemaJs,
            &drawn(tiles),
            &[png(80, 30)],
        )
        .expect("a record")
        .remove(0)
    }

    #[test]
    fn check_refuses_what_a_pick_cannot_trust() {
        assert_eq!(record().check(80, 30), Ok(()));
        assert!(matches!(
            record().check(81, 30),
            Err(MetadataError::Invalid(_))
        ));
        let refused = |change: &dyn Fn(&mut PickMetadata)| {
            let mut record = record();
            change(&mut record);
            record.check(80, 30).expect_err("refused")
        };
        assert_eq!(refused(&|r| r.version = 2), MetadataError::Version(2));
        assert_eq!(
            refused(&|r| r.schema = "other".to_owned()),
            MetadataError::Schema("other".to_owned())
        );
        assert_eq!(
            refused(&|r| r.renderer.recipe = 9),
            MetadataError::Recipe(9)
        );
        let invalid: [&dyn Fn(&mut PickMetadata); 10] = [
            &|r| r.model_hash = "name".to_owned(),
            &|r| r.fingerprint = "not hex".to_owned(),
            &|r| r.parts[0].id = "a name with spaces".to_owned(),
            &|r| r.tiles[1].rect = [30, 0, 40, 30],
            &|r| r.tiles[0].camera.near = f64::NAN,
            &|r| r.tiles[0].camera.view = [0.; 16],
            &|r| r.tiles[0].camera.projection = Projection::Perspective,
            &|r| r.tiles[0].view = View::Named("sideways".to_owned()),
            &|r| r.request.section = vec![[0., 0., 0., 1.]],
            &|r| r.tiles.clear(),
        ];
        for change in invalid {
            assert!(matches!(refused(change), MetadataError::Invalid(_)));
        }
    }

    #[test]
    fn unknown_fields_are_refused() {
        let mut value = serde_json::to_value(record()).expect("JSON");
        value["path"] = json!("/home/someone/model");
        assert!(serde_json::from_value::<PickMetadata>(value).is_err());
    }
}
