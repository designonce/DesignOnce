/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Picks on a whole image of tiles, from a list of queries, with the images that confirm them:
//! the original image with what was picked coloured over it, and for each face a ray crosses, a
//! view from the original camera with what is in front of it faded.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;

use crate::DVec3;
use crate::Scene;
use crate::encode_png;
use crate::look::look;
use crate::pick::Crossing;
use crate::pick::Entity;
use crate::pick::FaceHit;
use crate::pick::Kind;
use crate::pick::MAX_REGION_SAMPLES;
use crate::pick::NearHit;
use crate::pick::PickError;
use crate::pick::Picker;
use crate::pick::Recipe;
use crate::pick::Region;
use crate::pick::SAME_CROSSING;
use crate::pick::Tile;
use crate::pick::tile_at;

/// How far from a pixel an edge or vertex is picked, by default, in pixels: as Cinema JS picks
/// them in CSS pixels.
pub const EDGE_TOLERANCE: f64 = 6.;
/// How many views of faces a ray crosses are made, by default, over all queries.
pub const THROUGH_TILES: usize = 12;
/// The most pixels a face query with a tolerance looks at, or an edge or vertex query may reach
/// over.
pub const MAX_TOLERANCE: f64 = 256.;
/// How much of a picked face's colour is mixed over the original image.
const TINT: f32 = 0.55;
/// Of each run of this many pixels where several picked faces count, all but the last show the
/// one counted at the fewest pixels.
const SCARCE_SHARE: usize = 3;
/// How much darker than a pick's colour its outline is.
const OUTLINE: f32 = 0.5;
/// The radius of the ring drawn round a picked point, and its width, in pixels.
const RING: f64 = 5.;
const RING_WIDTH: f64 = 1.5;
/// How much light a picked face gets from every side in the through views, so that its colour
/// stays strong.
const SELECTED_AMBIENT: f32 = 0.6;
/// How much of what is nearer than a picked face is mixed over it in its through view.
const OVER_SELECTED: f32 = 0.2;
/// How much of a picked face, and of any other face, is mixed over what is behind it in a view
/// seen through.
const XRAY_SELECTED: f32 = 0.7;
const XRAY_OTHERS: f32 = 0.15;
/// How much further out each next crossing's ring is drawn round one point.
const RING_STEP: f64 = 3.;
/// The width of a picked edge's stroke, in pixels.
const STROKE: f64 = 2.;
/// The most pixels the sheet of through views may have, gaps included: room for one view of the
/// largest image size.
pub const MAX_THROUGH_PIXELS: u64 = 1 << 24;
/// The most queries one pick may run.
pub const MAX_QUERIES: usize = 1024;
/// The height of the caption below each through view, in pixels.
const CAPTION: u32 = 14;
/// The pixels between views of a sheet of through views.
const GAP: u32 = 4;
/// Colours easy to tell apart, in sRGB, given out first.
const PALETTE: [[u8; 3]; 14] = [
    [0xe6, 0x19, 0x4b],
    [0x3c, 0xb4, 0x4b],
    [0x43, 0x63, 0xd8],
    [0xf5, 0x82, 0x31],
    [0x91, 0x1e, 0xb4],
    [0x42, 0xd4, 0xf4],
    [0xf0, 0x32, 0xe6],
    [0xbf, 0xef, 0x45],
    [0x46, 0x99, 0x90],
    [0x9a, 0x63, 0x24],
    [0x80, 0x00, 0x00],
    [0x00, 0x00, 0x75],
    [0xff, 0xe1, 0x19],
    [0x80, 0x80, 0x00],
];
/// The distance in pixels over which two picks' places in the image stop mattering to how far
/// apart their colours are chosen.
const NEARBY: f64 = 64.;
/// How many generated colours are weighed for each entity past the palette.
const CANDIDATES: usize = 16;
/// How many of the nearest entities already given colours each entity's colour is weighed
/// against.
const NEIGHBOURS: usize = 32;
/// The most crossings of one ray, and of all rays, ringed in the overview.
const RINGS_PER_RAY: usize = THROUGH_TILES;
const MAX_RINGS: usize = 256;

/// An image to pick on: the scene it was drawn from, its size, its tiles with how each was drawn,
/// and its pixels, decoded.
pub struct PickImage<'a> {
    pub scene: &'a Scene,
    pub size: (u32, u32),
    pub tiles: Vec<(Tile, Recipe)>,
    /// 8-bit RGBA, row by row from the top, as [`decode_png`](crate::decode_png) gives them.
    pub rgba: &'a [u8],
}

/// What to look for, at pixels of the whole image counted from 0 at its top left.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Query {
    /// At a pixel. A face query with no tolerance takes the face drawn at the pixel's centre;
    /// with one, the face at the nearest pixel within it that shows one. An edge or vertex query
    /// takes the nearest drawn within its tolerance, by default [`Options::edge_tolerance`].
    Point {
        at: [u32; 2],
        kind: Kind,
        tolerance: Option<f64>,
    },
    /// Each face the ray through the pixel's centre crosses, nearest first.
    Through { at: [u32; 2] },
    /// Everything of `kind` drawn within `radius` pixels of the pixel's centre.
    Circle {
        at: [u32; 2],
        radius: f64,
        kind: Kind,
    },
    /// Everything of `kind` drawn in the pixels from `min` up to, not including, `max`.
    Box {
        min: [u32; 2],
        max: [u32; 2],
        kind: Kind,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub edge_tolerance: f64,
    /// The most through views made over all queries.
    pub through_tiles: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            edge_tolerance: EDGE_TOLERANCE,
            through_tiles: THROUGH_TILES,
        }
    }
}

/// What each query found, and the images that confirm it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PickOutput {
    /// One for each query, in order.
    pub groups: Vec<Group>,
    /// A PNG of the original image's size: its pixels, with each picked face drawn there mixed
    /// with its colour and outlined, each picked edge stroked in its colour, and a ring in its
    /// colour round each picked vertex and each point a ray crosses, further out for each next
    /// crossing of one ray. A tile a ray is cast through is drawn seen through instead, every
    /// face crossed faint and the picked faces strongly in their colours.
    #[serde(skip)]
    pub overview: Vec<u8>,
    /// A PNG of the through views side by side, when any were made.
    #[serde(skip)]
    pub through: Option<Vec<u8>>,
    pub through_tiles: Vec<ThroughTile>,
    /// The faces rays cross that got no view: past [`Options::through_tiles`], or where the sheet
    /// would have more than [`MAX_THROUGH_PIXELS`].
    pub omitted_through_tiles: usize,
}

/// What one query found: nothing on a miss.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Group {
    pub query: usize,
    pub hits: Vec<Hit>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Hit {
    /// The tile of the image the hit is in.
    pub tile: usize,
    pub entity: Entity,
    /// The point on the scene's mesh or polyline, in millimetres in the scene's frame; none for
    /// what an area holds.
    pub point: Option<DVec3>,
    /// How far the point is in front of the camera, along it, in millimetres.
    pub depth: Option<f64>,
    /// How far the point is from the pixel's centre in the image, in pixels.
    pub distance: Option<f64>,
    /// How much of an area shows the entity, as [`Coverage::samples`](crate::pick::Coverage).
    pub samples: Option<u32>,
    pub faint: bool,
    /// Where a ray crosses a face, whether it enters the body there.
    pub front: Option<bool>,
    /// Whether a nearer solid face or section cap hides the point.
    pub occluded: bool,
    /// The colour the confirming images draw the entity in, in sRGB: one for each entity over the
    /// whole output.
    pub colour: [u8; 3],
    /// The index in [`PickOutput::through_tiles`] of the view of this crossing.
    pub through_tile: Option<usize>,
}

/// A view of a face a ray crosses, from the original camera, in the through sheet.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct ThroughTile {
    pub query: usize,
    /// The index of the hit in the query's group.
    pub hit: usize,
    /// Left, top, width and height in the sheet, in pixels.
    pub rect: [u32; 4],
}

/// Runs `queries` on `image`. Every query is checked before any is run.
pub fn pick(
    image: &PickImage<'_>,
    queries: &[Query],
    options: &Options,
) -> Result<PickOutput, PickError> {
    let (w, h) = image.size;
    if image.rgba.len() != w as usize * h as usize * 4 {
        return Err(PickError::Pixels);
    }
    check(image, queries, options)?;
    let mut pickers = Pickers::new(image);
    let mut groups = Vec::with_capacity(queries.len());
    for (index, query) in queries.iter().enumerate() {
        let hits = run(&mut pickers, query, options)?;
        groups.push(Group { query: index, hits });
    }
    colour(&mut pickers, &mut groups, queries)?;
    let mut rgba = image.rgba.to_vec();
    overview(&mut pickers, &groups, queries, &mut rgba)?;
    let overview = encode_png(w, h, &rgba).map_err(|_| PickError::Encode)?;
    let (through, through_tiles, omitted) =
        through_views(&mut pickers, &mut groups, queries, options)?;
    Ok(PickOutput {
        groups,
        overview,
        through,
        through_tiles,
        omitted_through_tiles: omitted,
    })
}

fn check(image: &PickImage<'_>, queries: &[Query], options: &Options) -> Result<(), PickError> {
    let (w, h) = image.size;
    let inside = |[x, y]: [u32; 2]| match x < w && y < h {
        true => Ok(()),
        false => Err(PickError::OutsideImage { x, y }),
    };
    let tolerance = |t: f64| match t.is_finite() && (0. ..=MAX_TOLERANCE).contains(&t) {
        true => Ok(()),
        false => Err(PickError::Tolerance),
    };
    tolerance(options.edge_tolerance)?;
    if queries.len() > MAX_QUERIES {
        return Err(PickError::TooManyQueries {
            queries: queries.len(),
        });
    }
    let mut samples = 0usize;
    let most = image
        .tiles
        .iter()
        .map(|(_, r)| r.samples.len())
        .max()
        .unwrap_or(1)
        .max(1);
    for query in queries {
        match *query {
            Query::Point {
                at,
                tolerance: t,
                kind,
                ..
            } => {
                inside(at)?;
                t.map_or(Ok(()), tolerance)?;
                // A face query with a tolerance may look at each pixel within it.
                if let (Kind::Face, Some(t)) = (kind, t) {
                    let side = 2 * t.floor() as usize + 1;
                    samples = samples.saturating_add(side * side);
                }
            }
            Query::Through { at } => inside(at)?,
            Query::Circle { at, radius, .. } => {
                inside(at)?;
                if !(radius.is_finite() && radius >= 0.) {
                    return Err(PickError::Region);
                }
                let side = (2. * radius + 2.).min(f64::from(w.max(h)) + 1.) as usize;
                samples = samples.saturating_add(side * side * most);
            }
            Query::Box { min, max, .. } => {
                if min[0] >= max[0] || min[1] >= max[1] || max[0] > w || max[1] > h {
                    return Err(PickError::Region);
                }
                let pixels = (max[0] - min[0]) as usize * (max[1] - min[1]) as usize;
                samples = samples.saturating_add(pixels * most);
            }
        }
    }
    match samples <= MAX_REGION_SAMPLES {
        true => Ok(()),
        false => Err(PickError::TooLarge { samples }),
    }
}

/// A picker for each tile, made when first needed.
struct Pickers<'a> {
    image: &'a PickImage<'a>,
    pickers: Vec<Option<Picker<'a>>>,
}

impl<'a> Pickers<'a> {
    fn new(image: &'a PickImage<'a>) -> Self {
        Self {
            image,
            pickers: image.tiles.iter().map(|_| None).collect(),
        }
    }

    fn get(&mut self, tile: usize) -> Result<&Picker<'a>, PickError> {
        if self.pickers[tile].is_none() {
            let (t, recipe) = &self.image.tiles[tile];
            let size = (t.rect[2], t.rect[3]);
            self.pickers[tile] = Some(Picker::new(
                self.image.scene,
                &t.camera,
                size,
                recipe.clone(),
            )?);
        }
        Ok(self.pickers[tile].as_ref().expect("made above"))
    }

    fn tiles(&self) -> Vec<Tile> {
        self.image.tiles.iter().map(|(t, _)| *t).collect()
    }
}

fn face_hit(tile: usize, hit: FaceHit, distance: Option<f64>, through: bool) -> Hit {
    Hit {
        tile,
        entity: hit.entity(),
        point: Some(hit.point),
        depth: Some(hit.depth),
        distance,
        samples: None,
        faint: hit.faint,
        front: through.then_some(hit.front),
        occluded: hit.occluded,
        colour: [0; 3],
        through_tile: None,
    }
}

fn near_hit(tile: usize, hit: NearHit) -> Hit {
    Hit {
        tile,
        entity: hit.entity,
        point: Some(hit.point),
        depth: Some(hit.depth),
        distance: Some(hit.distance),
        samples: None,
        faint: false,
        front: None,
        occluded: false,
        colour: [0; 3],
        through_tile: None,
    }
}

fn run(pickers: &mut Pickers<'_>, query: &Query, options: &Options) -> Result<Vec<Hit>, PickError> {
    let tiles = pickers.tiles();
    match *query {
        Query::Point {
            at,
            kind,
            tolerance,
        } => {
            let Some((tile, local)) = tile_at(&tiles, at) else {
                return Ok(Vec::new());
            };
            let picker = pickers.get(tile)?;
            let found = match (kind, tolerance) {
                (Kind::Face, None) => picker
                    .face_at(local)?
                    .map(|h| face_hit(tile, h, None, false)),
                (Kind::Face, Some(t)) => nearest_face(picker, local, t)?
                    .map(|(h, distance)| face_hit(tile, h, Some(distance), false)),
                (Kind::Edge, t) => picker
                    .edge_near(local, t.unwrap_or(options.edge_tolerance))?
                    .map(|h| near_hit(tile, h)),
                (Kind::Vertex, t) => picker
                    .vertex_near(local, t.unwrap_or(options.edge_tolerance))?
                    .map(|h| near_hit(tile, h)),
            };
            Ok(found.into_iter().collect())
        }
        Query::Through { at } => {
            let Some((tile, local)) = tile_at(&tiles, at) else {
                return Ok(Vec::new());
            };
            let picker = pickers.get(tile)?;
            Ok(picker
                .through(local)?
                .into_iter()
                .map(|h| face_hit(tile, h, None, true))
                .collect())
        }
        Query::Circle { at, radius, kind } => {
            let centre = [f64::from(at[0]) + 0.5, f64::from(at[1]) + 0.5];
            area(pickers, &tiles, kind, |[left, top]| Region::Circle {
                centre: [centre[0] - left, centre[1] - top],
                radius,
            })
        }
        Query::Box { min, max, kind } => area(pickers, &tiles, kind, |[left, top]| Region::Box {
            min: [f64::from(min[0]) - left, f64::from(min[1]) - top],
            max: [f64::from(max[0]) - left, f64::from(max[1]) - top],
        }),
    }
}

/// The face drawn at the pixel nearest `local`, by the distance between their centres, no further
/// than `tolerance`, then first by row and column.
fn nearest_face(
    picker: &Picker<'_>,
    local: [u32; 2],
    tolerance: f64,
) -> Result<Option<(FaceHit, f64)>, PickError> {
    let (w, h) = picker.size();
    let reach = tolerance.floor() as i64;
    let mut pixels = Vec::new();
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (x, y) = (i64::from(local[0]) + dx, i64::from(local[1]) + dy);
            let distance = (dx as f64).hypot(dy as f64);
            if x >= 0 && y >= 0 && x < i64::from(w) && y < i64::from(h) && distance <= tolerance {
                pixels.push((distance, y as u32, x as u32));
            }
        }
    }
    pixels.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    for (distance, y, x) in pixels {
        if let Some(hit) = picker.face_at([x, y])? {
            return Ok(Some((hit, distance)));
        }
    }
    Ok(None)
}

/// What each tile the area reaches holds of it, tile by tile. Tiles it does not reach are not
/// replayed.
fn area(
    pickers: &mut Pickers<'_>,
    tiles: &[Tile],
    kind: Kind,
    region: impl Fn([f64; 2]) -> Region,
) -> Result<Vec<Hit>, PickError> {
    let mut hits = Vec::new();
    for (i, tile) in tiles.iter().enumerate() {
        let local = region([f64::from(tile.rect[0]), f64::from(tile.rect[1])]);
        let [[x0, x1], [y0, y1]] = local.pixels((tile.rect[2], tile.rect[3]))?;
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let picker = pickers.get(i)?;
        for coverage in picker.region(local, kind)? {
            hits.push(Hit {
                tile: i,
                entity: coverage.entity,
                point: coverage.point,
                depth: coverage.point.map(|p| picker.depth(p)),
                distance: None,
                samples: Some(coverage.samples),
                faint: coverage.faint,
                front: None,
                occluded: false,
                colour: [0; 3],
                through_tile: None,
            });
        }
    }
    Ok(hits)
}

/// Gives each entity found one colour over all groups, chosen by [`assign`] with where in the
/// image each hit is: at its point, or for what an area holds, the middle of the area.
fn colour(
    pickers: &mut Pickers<'_>,
    groups: &mut [Group],
    queries: &[Query],
) -> Result<(), PickError> {
    let tiles = pickers.tiles();
    let mut places = Vec::new();
    for group in groups.iter() {
        let middle = match queries[group.query] {
            Query::Point { at, .. } | Query::Through { at } | Query::Circle { at, .. } => {
                [f64::from(at[0]) + 0.5, f64::from(at[1]) + 0.5]
            }
            Query::Box { min, max, .. } => [
                f64::from(min[0] + max[0]) / 2.,
                f64::from(min[1] + max[1]) / 2.,
            ],
        };
        for hit in &group.hits {
            let [left, top, ..] = tiles[hit.tile].rect.map(f64::from);
            let picker = pickers.get(hit.tile)?;
            let at = hit
                .point
                .and_then(|p| picker.pixel_of(p))
                .map_or(middle, |[x, y]| [x + left, y + top]);
            places.push((hit.entity, at));
        }
    }
    let colours = assign(&places);
    for hit in groups.iter_mut().flat_map(|g| &mut g.hits) {
        hit.colour = colours[&hit.entity];
    }
    Ok(())
}

/// One colour for each entity of `places`, each with where in the image it was found, in the
/// order they are first found. While the palette lasts, each gets the colour of it, not yet
/// given, most unlike those of the nearest entities found within twice the nearby distance of
/// where it was found on average; after that, the one most unlike them of the next few of a run of
/// generated colours, preferring those not yet given. Past the palette, colours may repeat, but
/// far apart. Each entity is weighed against a bounded number of neighbours and colours, found
/// through cells of the image, so the work grows with the number of entities, not its square.
pub fn assign(places: &[(Entity, [f64; 2])]) -> BTreeMap<Entity, [u8; 3]> {
    let mut order = Vec::<Entity>::new();
    let mut sums = HashMap::<Entity, ([f64; 2], f64)>::new();
    for (entity, at) in places {
        let sum = sums.entry(*entity).or_insert_with(|| {
            order.push(*entity);
            ([0., 0.], 0.)
        });
        sum.0 = [sum.0[0] + at[0], sum.0[1] + at[1]];
        sum.1 += 1.;
    }
    let reach = 2. * NEARBY;
    let cell = |p: [f64; 2]| [(p[0] / reach).floor() as i64, (p[1] / reach).floor() as i64];
    let mut cells = HashMap::<[i64; 2], Vec<([f64; 2], [u8; 3])>>::new();
    let mut given = BTreeMap::<Entity, [u8; 3]>::new();
    let mut used = HashSet::<[u8; 3]>::new();
    let mut past = 0;
    for entity in &order {
        let (sum, n) = sums[entity];
        let mine = [sum[0] / n, sum[1] / n];
        let candidates = match used.len() < PALETTE.len() {
            true => PALETTE
                .iter()
                .copied()
                .filter(|c| !used.contains(c))
                .collect::<Vec<_>>(),
            false => {
                let run = (past..past + CANDIDATES).map(generated).collect::<Vec<_>>();
                past += 1;
                let fresh = run
                    .iter()
                    .copied()
                    .filter(|c| !used.contains(c))
                    .collect::<Vec<_>>();
                match fresh.is_empty() {
                    true => run,
                    false => fresh,
                }
            }
        };
        let [cx, cy] = cell(mine);
        let mut near = (-1..=1)
            .flat_map(|dy| (-1..=1).map(move |dx| [cx + dx, cy + dy]))
            .filter_map(|c| cells.get(&c))
            .flatten()
            .map(|(p, c)| ((p[0] - mine[0]).hypot(p[1] - mine[1]), *c))
            .filter(|(apart, _)| *apart <= reach)
            .collect::<Vec<_>>();
        if near.len() > NEIGHBOURS {
            near.select_nth_unstable_by(NEIGHBOURS, |a, b| a.0.total_cmp(&b.0));
            near.truncate(NEIGHBOURS);
        }
        let score = |c: [u8; 3]| {
            near.iter()
                .map(|(apart, oc)| unlike(c, *oc) * (1. + apart / NEARBY))
                .fold(f64::INFINITY, f64::min)
        };
        let mut choice = candidates[0];
        let mut best = score(choice);
        for &c in &candidates[1..] {
            let s = score(c);
            if s > best {
                (best, choice) = (s, c);
            }
        }
        used.insert(choice);
        given.insert(*entity, choice);
        cells.entry(cell(mine)).or_default().push((mine, choice));
    }
    given
}

/// The `n`th of a run of colours past the palette: hues round the circle by the golden angle,
/// with lightness and saturation stepping through their own cycles, so that neighbours in the run
/// differ.
fn generated(n: usize) -> [u8; 3] {
    let hue = (n as f64 * 137.507_764) % 360.;
    let lightness = [0.45, 0.62, 0.32, 0.54, 0.38][n % 5];
    let saturation = [0.85, 0.6, 0.95, 0.7][(n / 5) % 4];
    hsl(hue, saturation, lightness)
}

fn hsl(hue: f64, saturation: f64, lightness: f64) -> [u8; 3] {
    let c = (1. - (2. * lightness - 1.).abs()) * saturation;
    let x = c * (1. - ((hue / 60.) % 2. - 1.).abs());
    let m = lightness - c / 2.;
    let (r, g, b) = match (hue / 60.) as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    [r, g, b].map(|v| ((v + m) * 255.).round().clamp(0., 255.) as u8)
}

/// How unlike two sRGB colours look: the "redmean" weighted distance, from 0 to about 765.
fn unlike(a: [u8; 3], b: [u8; 3]) -> f64 {
    let [ar, ag, ab] = a.map(f64::from);
    let [br, bg, bb] = b.map(f64::from);
    let mean = (ar + br) / 2.;
    let (dr, dg, db) = (ar - br, ag - bg, ab - bb);
    ((2. + mean / 256.) * dr * dr + 4. * dg * dg + (2. + (255. - mean) / 256.) * db * db).sqrt()
}

fn over(under: [f32; 3], over: [f32; 3], amount: f32) -> [f32; 3] {
    [0, 1, 2].map(|k| under[k] + (over[k] - under[k]) * amount)
}

fn mix(under: [u8; 3], over: [u8; 3], amount: f32) -> [u8; 3] {
    [0, 1, 2].map(|k| {
        let (u, o) = (f32::from(under[k]), f32::from(over[k]));
        (u + (o - u) * amount).round().clamp(0., 255.) as u8
    })
}

fn darker(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| (f32::from(v) * OUTLINE).round() as u8)
}

/// Colours what `groups` found over `rgba`, the whole image's pixels. Only tiles with hits are
/// replayed.
fn overview(
    pickers: &mut Pickers<'_>,
    groups: &[Group],
    queries: &[Query],
    rgba: &mut [u8],
) -> Result<(), PickError> {
    let width = pickers.image.size.0 as usize;
    let tiles = pickers.tiles();
    let mut crossings = 0;
    for (t, tile) in tiles.iter().enumerate() {
        // Each hit in the tile, with its query and its place in the query's group.
        let in_tile = groups
            .iter()
            .flat_map(|g| {
                g.hits
                    .iter()
                    .enumerate()
                    .map(move |(k, hit)| (g.query, k, hit))
            })
            .filter(|(_, _, hit)| hit.tile == t)
            .collect::<Vec<_>>();
        if in_tile.is_empty() {
            continue;
        }
        let picker = pickers.get(t)?;
        let [left, top, w, h] = tile.rect;
        let mut set = |[x, y]: [i64; 2], c: [u8; 3]| {
            if x >= 0 && y >= 0 && x < i64::from(w) && y < i64::from(h) {
                let i = ((top as usize + y as usize) * width + left as usize + x as usize) * 4;
                rgba[i..i + 3].copy_from_slice(&c);
            }
        };
        // A tile a ray is cast through is seen through, with every face picked in it coloured;
        // in the others, the picked faces are coloured where they are drawn.
        if in_tile.iter().any(|(_, _, hit)| hit.front.is_some()) {
            let picked = in_tile
                .iter()
                .filter(|(_, _, hit)| matches!(hit.entity, Entity::Face { .. }))
                .map(|(_, _, hit)| (hit.entity, hit.colour))
                .collect::<BTreeMap<_, _>>();
            let pixels = picker.xray(&picked);
            for (i, pixel) in pixels.chunks_exact(4).enumerate() {
                let (x, y) = (i % w as usize, i / w as usize);
                set([x as i64, y as i64], [pixel[0], pixel[1], pixel[2]]);
            }
        } else {
            let faces = in_tile
                .iter()
                .filter(|(_, _, hit)| !hit.occluded)
                .filter(|(_, _, hit)| matches!(hit.entity, Entity::Face { .. }))
                .map(|(_, _, hit)| (hit.entity, hit.colour))
                .collect::<BTreeMap<_, _>>();
            // The areas of the face queries with hits in the tile, in its pixels, once each.
            let regions = in_tile
                .iter()
                .map(|(query, _, _)| *query)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .filter_map(|query| local_region(&queries[query], tile))
                .collect::<Vec<_>>();
            colour_faces(picker, &faces, &regions, &mut |p, under| {
                let i =
                    ((top as usize + p[1] as usize) * width + left as usize + p[0] as usize) * 4;
                let c = under([rgba[i], rgba[i + 1], rgba[i + 2]]);
                rgba[i..i + 3].copy_from_slice(&c);
            });
        }
        let mut set = |[x, y]: [i64; 2], c: [u8; 3]| {
            if x >= 0 && y >= 0 && x < i64::from(w) && y < i64::from(h) {
                let i = ((top as usize + y as usize) * width + left as usize + x as usize) * 4;
                rgba[i..i + 3].copy_from_slice(&c);
            }
        };
        // Edges, then rings over them.
        for (_, _, hit) in &in_tile {
            if let Entity::Edge { body, edge } = hit.entity {
                for at in picker.edge_pixels(body, edge) {
                    for (dx, dy) in disc(STROKE / 2.) {
                        set(
                            [(at[0] + dx).floor() as i64, (at[1] + dy).floor() as i64],
                            hit.colour,
                        );
                    }
                }
            }
        }
        // The crossings of one ray get rings further out the further along it they are, up to a
        // number of them and of crossings in all. Every vertex gets a ring of one size.
        let mut vertices = BTreeSet::new();
        for (_, k, hit) in &in_tile {
            let radius = match hit.front {
                Some(_) if *k >= RINGS_PER_RAY || crossings >= MAX_RINGS => continue,
                Some(_) => RING + RING_STEP * *k as f64,
                None if matches!(hit.entity, Entity::Vertex { .. }) => {
                    if !vertices.insert(hit.entity) {
                        continue;
                    }
                    RING
                }
                None => continue,
            };
            let Some(at) = hit.point.and_then(|p| picker.pixel_of(p)) else {
                continue;
            };
            if hit.front.is_some() {
                crossings += 1;
            }
            ring(at, radius, hit.colour, (w, h), &mut |p, c| set(p, c));
        }
    }
    Ok(())
}

/// The area of `query` in `tile`'s pixels, when it is an area query for faces.
fn local_region(query: &Query, tile: &Tile) -> Option<Region> {
    let [left, top] = [f64::from(tile.rect[0]), f64::from(tile.rect[1])];
    match *query {
        Query::Circle {
            at,
            radius,
            kind: Kind::Face,
        } => Some(Region::Circle {
            centre: [f64::from(at[0]) + 0.5 - left, f64::from(at[1]) + 0.5 - top],
            radius,
        }),
        Query::Box {
            min,
            max,
            kind: Kind::Face,
        } => Some(Region::Box {
            min: [f64::from(min[0]) - left, f64::from(min[1]) - top],
            max: [f64::from(max[0]) - left, f64::from(max[1]) - top],
        }),
        _ => None,
    }
}

/// The new colour of a pixel from its old one.
type Tint<'a> = &'a dyn Fn([u8; 3]) -> [u8; 3];

/// Calls `paint` with each pixel of the tile where a face of `faces` is drawn, and a function
/// giving its new colour from the old: mixed with the face's colour, or on the outline of what is
/// coloured, a darker one. At a pixel in one of `regions`, every face drawn at any sample in the
/// region counts, see-through or not, as area queries count them; elsewhere the face drawn at the
/// pixel's centre counts. Where several picked faces count, the one counted at the fewest pixels
/// is coloured at most of them, so that a thin face behind a faint cover shows, and the others
/// take turns at the rest.
fn colour_faces(
    picker: &Picker<'_>,
    faces: &BTreeMap<Entity, [u8; 3]>,
    regions: &[Region],
    paint: &mut dyn FnMut([u32; 2], Tint<'_>),
) {
    let Some([[x0, x1], [y0, y1]]) = picker.window(faces.keys().filter_map(|e| match e {
        Entity::Face { body, face } => Some((*body, *face)),
        _ => None,
    })) else {
        return;
    };
    let (cw, ch) = (x1 - x0, y1 - y0);
    // The sets of picked faces counted at pixels, each once; the window holds an index into them
    // for each pixel, 0 for none.
    let mut sets = vec![Vec::<Entity>::new()];
    let mut known = HashMap::<Vec<Entity>, u32>::new();
    let mut mask = Vec::<u32>::with_capacity(cw as usize * ch as usize);
    let mut pixels = HashMap::<Entity, u64>::new();
    let mut counted = Vec::<Entity>::new();
    for y in y0..y1 {
        for x in x0..x1 {
            counted.clear();
            let mut in_region = false;
            for o in &picker.recipe.samples {
                let sample = [f64::from(x) + o[0], f64::from(y) + o[1]];
                if regions.iter().any(|r| r.contains(sample)) {
                    in_region = true;
                    for e in picker.contributors(sample) {
                        if faces.contains_key(&e) && !counted.contains(&e) {
                            counted.push(e);
                        }
                    }
                }
            }
            if !in_region {
                let centre = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                counted.extend(
                    picker
                        .contributors(centre)
                        .next()
                        .filter(|e| faces.contains_key(e)),
                );
            }
            if counted.is_empty() {
                mask.push(0);
                continue;
            }
            counted.sort();
            for e in &counted {
                *pixels.entry(*e).or_default() += 1;
            }
            let id = match known.get(counted.as_slice()) {
                Some(&id) => id,
                None => {
                    let id = sets.len() as u32;
                    sets.push(counted.clone());
                    known.insert(counted.clone(), id);
                    id
                }
            };
            mask.push(id);
        }
    }
    // Each set's faces, those counted at the fewest pixels first.
    let ranked = sets
        .iter()
        .map(|set| {
            let mut set = set.clone();
            set.sort_by_key(|e| (pixels[e], *e));
            set
        })
        .collect::<Vec<_>>();
    // How many pixels of each set have been coloured.
    let mut seen = vec![0usize; sets.len()];
    let at = |x: i64, y: i64| {
        (x >= 0 && y >= 0 && x < i64::from(cw) && y < i64::from(ch))
            .then(|| mask[(y as u32 * cw + x as u32) as usize])
    };
    for y in 0..i64::from(ch) {
        for x in 0..i64::from(cw) {
            let id = at(x, y).expect("in the window");
            if id == 0 {
                continue;
            }
            // The scarcest face takes most of the set's pixels; every few, the others take turns,
            // so that a face fully covered by another still shows.
            let set = &ranked[id as usize];
            let k = seen[id as usize];
            seen[id as usize] += 1;
            let chosen = match set.len() {
                1 => set[0],
                _ if k % SCARCE_SHARE != SCARCE_SHARE - 1 => set[0],
                n => set[1 + (k / SCARCE_SHARE) % (n - 1)],
            };
            let colour = faces[&chosen];
            let outline = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .iter()
                .any(|(dx, dy)| at(x + dx, y + dy) != Some(id));
            let pixel = [x0 + x as u32, y0 + y as u32];
            match outline {
                true => paint(pixel, &|_| darker(colour)),
                false => paint(pixel, &|under| mix(under, colour, TINT)),
            }
        }
    }
}

/// The offsets of the pixels within `radius` of a point.
fn disc(radius: f64) -> Vec<(f64, f64)> {
    let reach = radius.ceil() as i64;
    (-reach..=reach)
        .flat_map(|dy| (-reach..=reach).map(move |dx| (dx as f64, dy as f64)))
        .filter(|(dx, dy)| dx.hypot(*dy) <= radius)
        .collect()
}

/// Calls `paint` for the pixels of a ring of `radius` round `at`, in `colour` with a dark line
/// inside it, in an image of `size`: only its pixels in the image are looked at.
fn ring(
    at: [f64; 2],
    radius: f64,
    colour: [u8; 3],
    (w, h): (u32, u32),
    paint: &mut dyn FnMut([i64; 2], [u8; 3]),
) {
    let reach = radius + RING_WIDTH + 1.;
    let x0 = (at[0] - reach).floor().max(0.) as i64;
    let x1 = (at[0] + reach).ceil().min(f64::from(w)) as i64;
    let y0 = (at[1] - reach).floor().max(0.) as i64;
    let y1 = (at[1] + reach).ceil().min(f64::from(h)) as i64;
    for y in y0..y1 {
        for x in x0..x1 {
            let r = (x as f64 + 0.5 - at[0]).hypot(y as f64 + 0.5 - at[1]);
            if (r - radius).abs() <= RING_WIDTH / 2. {
                paint([x, y], colour);
            } else if (r - (radius - RING_WIDTH)).abs() <= 0.5 {
                paint([x, y], darker(colour));
            }
        }
    }
}

/// A view of each face the through queries' rays cross, nearest first, up to the cap, and how
/// many were left out.
fn through_views(
    pickers: &mut Pickers<'_>,
    groups: &mut [Group],
    queries: &[Query],
    options: &Options,
) -> Result<ThroughViews, PickError> {
    let image_tiles = pickers.tiles();
    let wanted = groups
        .iter()
        .filter(|g| matches!(queries[g.query], Query::Through { .. }))
        .flat_map(|g| (0..g.hits.len()).map(move |i| (g.query, i)))
        .collect::<Vec<_>>();
    let sizes = wanted
        .iter()
        .map(|&(query, i)| {
            let rect = image_tiles[groups[query].hits[i].tile].rect;
            (rect[2], rect[3])
        })
        .collect::<Vec<_>>();
    let mut made = wanted.len().min(options.through_tiles);
    while made > 0 && sheet_layout(&sizes[..made]).2 > MAX_THROUGH_PIXELS {
        made -= 1;
    }
    let omitted = wanted.len() - made;
    if made == 0 {
        return Ok((None, Vec::new(), omitted));
    }
    let (columns, cell, _) = sheet_layout(&sizes[..made]);
    let rows = made.div_ceil(columns);
    let width = columns as u32 * cell.0 + (columns as u32 - 1) * GAP;
    let height = rows as u32 * cell.1 + (rows as u32 - 1) * GAP;
    let mut sheet = vec![255u8; width as usize * height as usize * 4];
    let mut tiles = Vec::new();
    for (n, &(query, i)) in wanted[..made].iter().enumerate() {
        let hit = groups[query].hits[i];
        let picker = pickers.get(hit.tile)?;
        let (w, h) = picker.size();
        let pixels = picker.through_view(&hit, i);
        let (x0, y0) = (
            (n % columns) as u32 * (cell.0 + GAP),
            (n / columns) as u32 * (cell.1 + GAP),
        );
        for row in 0..h {
            let from = (row * w * 4) as usize;
            let to = (((y0 + row) * width + x0) * 4) as usize;
            sheet[to..to + (w * 4) as usize]
                .copy_from_slice(&pixels[from..from + (w * 4) as usize]);
        }
        // At the single-tile limit, keep the view and inset the depth label.
        let bottom = y0 + (h + CAPTION).min(cell.1);
        let caption_y = bottom.saturating_sub(CAPTION);
        let caption = format!("#{} {:.2}", i + 1, hit.depth.unwrap_or(f64::NAN));
        write(
            &caption,
            (x0 + 2, caption_y + 2),
            (x0 + w, bottom),
            &mut |[x, y]| {
                let k = ((y * width + x) * 4) as usize;
                sheet[k..k + 3].copy_from_slice(&look_edge());
            },
        );
        groups[query].hits[i].through_tile = Some(tiles.len());
        tiles.push(ThroughTile {
            query,
            hit: i,
            rect: [x0, y0, w, h],
        });
    }
    let png = encode_png(width, height, &sheet).map_err(|_| PickError::Encode)?;
    Ok((Some(png), tiles, omitted))
}

/// The renderers' edge colour, in sRGB.
fn look_edge() -> [u8; 3] {
    look().edge.map(linear_to_srgb)
}

/// The through sheet, its views, and how many crossings got none.
type ThroughViews = (Option<Vec<u8>>, Vec<ThroughTile>, usize);

/// Glyphs three pixels wide and five high, row by row from the top, the leftmost pixel the
/// highest bit.
const GLYPHS: [(char, [u8; 5]); 14] = [
    ('0', [7, 5, 5, 5, 7]),
    ('1', [2, 6, 2, 2, 7]),
    ('2', [7, 1, 7, 4, 7]),
    ('3', [7, 1, 7, 1, 7]),
    ('4', [5, 5, 7, 1, 1]),
    ('5', [7, 4, 7, 1, 7]),
    ('6', [7, 4, 7, 5, 7]),
    ('7', [7, 1, 1, 1, 1]),
    ('8', [7, 5, 7, 5, 7]),
    ('9', [7, 5, 7, 1, 7]),
    ('.', [0, 0, 0, 0, 2]),
    ('-', [0, 0, 7, 0, 0]),
    ('#', [5, 7, 5, 7, 5]),
    (' ', [0; 5]),
];
/// How many image pixels each glyph pixel takes, each way.
const GLYPH_SCALE: u32 = 2;

/// Calls `paint` with the pixels of `text` written from `from`, clipped short of `to`. Characters
/// with no glyph are left out.
fn write(text: &str, from: (u32, u32), to: (u32, u32), paint: &mut dyn FnMut([u32; 2])) {
    let mut x = from.0;
    for ch in text.chars() {
        let Some((_, rows)) = GLYPHS.iter().find(|(g, _)| *g == ch) else {
            continue;
        };
        for (r, bits) in (0..).zip(rows) {
            for c in 0..3 {
                if bits >> (2 - c) & 1 == 0 {
                    continue;
                }
                for dy in 0..GLYPH_SCALE {
                    for dx in 0..GLYPH_SCALE {
                        let p = [x + c * GLYPH_SCALE + dx, from.1 + r * GLYPH_SCALE + dy];
                        if p[0] < to.0 && p[1] < to.1 {
                            paint(p);
                        }
                    }
                }
            }
        }
        x += 4 * GLYPH_SCALE;
    }
}

/// How a sheet of views of `sizes` is laid out: its columns, the size of each cell, a caption
/// below each view included, and its pixels, gaps included.
fn sheet_layout(sizes: &[(u32, u32)]) -> (usize, (u32, u32), u64) {
    let n = sizes.len().max(1);
    let columns = (n as f64).sqrt().ceil() as usize;
    let rows = n.div_ceil(columns);
    if let &[(w, h)] = sizes
        && u64::from(w) * (u64::from(h) + u64::from(CAPTION)) > MAX_THROUGH_PIXELS
    {
        return (1, (w, h), u64::from(w) * u64::from(h));
    }
    let cell = sizes
        .iter()
        .fold((0, 0), |(cw, ch), &(w, h)| (cw.max(w), ch.max(h + CAPTION)));
    let width = columns as u64 * u64::from(cell.0) + (columns as u64 - 1) * u64::from(GAP);
    let height = rows as u64 * u64::from(cell.1) + (rows as u64 - 1) * u64::from(GAP);
    (columns, cell, width * height)
}

impl Picker<'_> {
    /// The pixels from the first up to, not including, the last, in x and y, that the triangles
    /// of `faces` may cover, and one more on each side; `None` when they cover none.
    fn window(&self, faces: impl Iterator<Item = (usize, u32)>) -> Option<[[u32; 2]; 2]> {
        let faces = faces.collect::<BTreeSet<_>>();
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for (shown, corners) in self.shown.iter().zip(&self.corners) {
            for (t, &face) in shown.body.triangles.iter().zip(&shown.body.triangle_faces) {
                if !faces.contains(&(shown.source, face)) {
                    continue;
                }
                for c in t.iter().filter_map(|&i| corners[i as usize]) {
                    lo = [lo[0].min(c[0]), lo[1].min(c[1])];
                    hi = [hi[0].max(c[0]), hi[1].max(c[1])];
                }
            }
        }
        let x0 = (lo[0].floor() - 1.).clamp(0., w);
        let x1 = (hi[0].ceil() + 1.).clamp(0., w);
        let y0 = (lo[1].floor() - 1.).clamp(0., h);
        let y1 = (hi[1].ceil() + 1.).clamp(0., h);
        (x0 < x1 && y0 < y1).then_some([[x0 as u32, x1 as u32], [y0 as u32, y1 as u32]])
    }

    /// The pixel coordinates of the drawn points of an edge, as [`Picker::edge_near`] finds them.
    fn edge_pixels(&self, body: usize, edge: u32) -> Vec<[f64; 2]> {
        let mut depths = std::collections::HashMap::new();
        let mut found = Vec::new();
        let lines = self
            .edges()
            .filter(|&(b, e, _)| b == body && e == edge)
            .map(|(_, _, points)| points)
            .collect::<Vec<_>>();
        for points in lines {
            self.walk(points, None, |p, at| {
                if self.line_seen(p, at, &mut depths) {
                    found.push(at);
                }
            });
        }
        found
    }

    /// The tile's view of the `index`th face a ray crosses, as 8-bit RGBA pixels, from the
    /// original camera. Where the face crosses pixels from the same side as at the hit, it is drawn
    /// in its colour, at the crossing nearest the hit's depth, with what is nearer faded over it,
    /// other crossings of the same face included: an exit view shows the face's far side, its near
    /// side faded. Elsewhere what is nearer than the hit is faded over the nearest of the rest,
    /// drawn solid from either side. A ring round the crossing, as far out as the overview's for
    /// it, marks where it is along the ray.
    fn through_view(&self, hit: &Hit, index: usize) -> Vec<u8> {
        let (w, h) = self.size;
        let depth = hit.depth.unwrap_or(f64::NEG_INFINITY);
        let cutoff = depth - SAME_CROSSING;
        let colour = hit.colour.map(srgb_to_linear);
        let side = hit.front;
        let mut pixels = self.paint(|crossings| {
            let target = crossings
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    self.entity_of(c) == hit.entity && side.is_none_or(|f| f == c.front)
                })
                .min_by(|(_, a), (_, b)| {
                    (a.depth - depth).abs().total_cmp(&(b.depth - depth).abs())
                })
                .map(|(k, _)| k);
            let faded = |rgb, from: &[Crossing], amount| {
                from.iter().fold(rgb, |rgb, c| {
                    over(rgb, self.lit(c, self.base(c), look().ambient), amount)
                })
            };
            match target {
                Some(k) => faded(
                    self.lit(&crossings[k], colour, SELECTED_AMBIENT),
                    &crossings[k + 1..],
                    OVER_SELECTED,
                ),
                None => {
                    // Farthest first: those from `first_near` on are nearer than the hit.
                    let first_near = crossings.partition_point(|c| c.depth >= cutoff);
                    let solid = first_near.checked_sub(1).map_or(look().background, |k| {
                        self.lit(&crossings[k], self.base(&crossings[k]), look().ambient)
                    });
                    faded(solid, &crossings[first_near..], look().faint_opacity)
                }
            }
        });
        if let Some(at) = hit.point.and_then(|p| self.pixel_of(p)) {
            let radius = RING + RING_STEP * index.min(RINGS_PER_RAY) as f64;
            ring(at, radius, hit.colour, (w, h), &mut |[x, y], c| {
                let i = (y as usize * w as usize + x as usize) * 4;
                pixels[i..i + 3].copy_from_slice(&c);
            });
        }
        pixels
    }

    /// The tile seen through: every face crossed at each pixel mixed over what is behind it, the
    /// faces of `picked` strongly in their colours and the others faintly.
    fn xray(&self, picked: &BTreeMap<Entity, [u8; 3]>) -> Vec<u8> {
        self.paint(|crossings| {
            crossings.iter().fold(look().background, |rgb, c| {
                match picked.get(&self.entity_of(c)) {
                    Some(colour) => over(
                        rgb,
                        self.lit(c, colour.map(srgb_to_linear), SELECTED_AMBIENT),
                        XRAY_SELECTED,
                    ),
                    None => over(rgb, self.lit(c, self.base(c), look().ambient), XRAY_OTHERS),
                }
            })
        })
    }

    /// The tile's RGBA pixels, each coloured by `colour` from every face crossed at its centre
    /// but the material a section view removes, farthest first.
    fn paint(&self, colour: impl Fn(&[Crossing]) -> [f32; 3]) -> Vec<u8> {
        let (w, h) = self.size;
        let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
        for y in 0..h {
            for x in 0..w {
                let sample = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let mut crossings = self
                    .crossings(sample)
                    .into_iter()
                    .filter(|c| !self.shown[c.shown].ghost)
                    .collect::<Vec<_>>();
                crossings.sort_by(|a, b| {
                    b.depth
                        .total_cmp(&a.depth)
                        .then((b.shown, b.triangle).cmp(&(a.shown, a.triangle)))
                });
                let [r, g, b] = colour(&crossings).map(linear_to_srgb);
                pixels.extend_from_slice(&[r, g, b, 255]);
            }
        }
        pixels
    }

    fn entity_of(&self, c: &Crossing) -> Entity {
        Entity::Face {
            body: self.shown[c.shown].source,
            face: c.face,
        }
    }

    /// The colour the renderer gives the crossed face.
    fn base(&self, c: &Crossing) -> [f32; 3] {
        self.shown[c.shown].body.face_colour(c.face)
    }

    /// `base` lit as the renderers light the crossed face, from either side, with `ambient`.
    fn lit(&self, c: &Crossing, base: [f32; 3], ambient: f32) -> [f32; 3] {
        let body = &self.shown[c.shown].body;
        let [a, b, cc] = body.triangles[c.triangle as usize].map(|i| body.positions[i as usize]);
        let normal = (b - a).cross(cc - a).normalize_or_zero();
        let facing = normal.dot(self.light()).abs() as f32;
        base.map(|v| v * (ambient + (1. - ambient) * facing))
    }

    /// The direction the renderers light faces from: above and left of the viewer.
    fn light(&self) -> DVec3 {
        let row = |k: usize| {
            DVec3::new(
                self.view.x_axis[k],
                self.view.y_axis[k],
                self.view.z_axis[k],
            )
        };
        let (right, up, back) = (row(0), row(1), row(2));
        (back + look().light_up * up - look().light_left * right).normalize_or_zero()
    }
}

/// The renderers write colours as they hold them, from 0 to 1, without conversion; these keep
/// that.
fn srgb_to_linear(v: u8) -> f32 {
    f32::from(v) / 255.
}

fn linear_to_srgb(v: f32) -> u8 {
    (v.clamp(0., 1.) * 255.).round() as u8
}

#[test]
fn a_maximum_square_keeps_one_through_view_with_an_inset_caption() {
    assert_eq!(
        sheet_layout(&[(4096, 4096)]),
        (1, (4096, 4096), MAX_THROUGH_PIXELS)
    );
    assert!(sheet_layout(&[(4096, 4097)]).2 > MAX_THROUGH_PIXELS);
    assert_eq!(sheet_layout(&[(320, 240)]).1, (320, 240 + CAPTION));
}
