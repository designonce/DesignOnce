/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Replay the saved view in native PNG pixels. No worker or browser is involved.

mod replay;

use std::fs::File;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::ensure;
use golf_render::Scene;
use golf_render::pick;
use golf_session::ArtifactContext;
use golf_session::Session;
use serde_json::Value;
use serde_json::json;

use crate::model_artifacts;
use crate::pick_png;
use crate::render::pick_meta::EdgeDepthBias;
use crate::render::pick_meta::Mesh;
use crate::render::pick_meta::PickMetadata;
use crate::render::pick_meta::RendererName;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Kind {
    Face,
    Edge,
    Vertex,
}

fn pixels<const N: usize>(arg: &str) -> Result<[u32; N], String> {
    let values = arg
        .split(',')
        .map(|s| s.trim().parse::<u32>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Expected non-negative pixel coordinates".to_owned())?;
    values
        .try_into()
        .map_err(|_| format!("Expected {N} comma-separated integers"))
}

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// Original PNG from golf render.
    image: PathBuf,
    /// Zero-based native pixel from the top left. Repeat for several points.
    #[arg(long, value_name="X,Y", value_parser=pixels::<2>, required_unless_present="region")]
    at: Vec<[u32; 2]>,
    /// Visible entities in the half-open rectangle [X0,X1) by [Y0,Y1).
    #[arg(long="box",value_name="X0,Y0,X1,Y1",value_parser=pixels::<4>,conflicts_with_all=["at","radius","all","tolerance"])]
    region: Option<[u32; 4]>,
    /// Collect visible entities within this many pixels of each point.
    #[arg(long,conflicts_with_all=["all","tolerance"])]
    radius: Option<f64>,
    /// Snap to the nearest visible entity. Defaults to 6 pixels for edges and vertices.
    #[arg(long, conflicts_with = "all")]
    tolerance: Option<f64>,
    /// Return all face crossings front to back, including occluded ones.
    #[arg(long)]
    all: bool,
    #[arg(long, value_enum, default_value = "face")]
    kind: Kind,
    /// Return hits and previews without recording a Live activity or sending a page update.
    #[arg(long)]
    pub(crate) no_record: bool,
    /// Directory for confirmation images. Defaults to the input's directory.
    #[arg(long)]
    out: Option<PathBuf>,
}

impl Args {
    fn check(&self, [width, height]: [u32; 2]) -> anyhow::Result<()> {
        ensure!(
            self.at.len() <= 256,
            "At most 256 points per pick. Split the --at arguments into batches or use --box"
        );
        ensure!(
            !self.all || self.kind == Kind::Face,
            "--all applies to faces only"
        );
        for &[x, y] in &self.at {
            ensure!(
                x < width && y < height,
                "Point {x},{y} is outside the {width}x{height} image"
            );
        }
        if let Some([x, y, r, b]) = self.region {
            ensure!(
                x < r && r <= width && y < b && b <= height,
                "Expected a non-empty box within the {width}x{height} image"
            );
        }
        if let Some(r) = self.radius {
            ensure!(
                r.is_finite() && r > 0. && r <= f64::from(width.max(height)) * 2.,
                "Invalid --radius for this image"
            );
        }
        if let Some(t) = self.tolerance {
            ensure!(
                t.is_finite() && t >= 0. && t <= f64::from(width.max(height)) * 2.,
                "Invalid --tolerance for this image"
            );
        }
        Ok(())
    }
}

pub(crate) fn run(root: &Path, args: &Args) -> anyhow::Result<Value> {
    let image = root.join(&args.image);
    let mut png = Vec::new();
    ensure!(
        image.is_file(),
        "Expected an existing PNG file at {}",
        image.display()
    );
    let file = File::open(&image).with_context(|| format!("Cannot open {}", image.display()))?;
    ensure!(file.metadata()?.is_file(), "Expected a regular PNG file");
    file.take(pick_png::MAX_FILE as u64 + 1)
        .read_to_end(&mut png)?;
    let meta = pick_png::extract(&png)?;
    args.check(meta.size)?;
    let (_, _, rgba) = golf_render::decode_png(&png)?;
    drop(png);
    let (model, saved) = model_artifacts::pick::find(root, &meta.model_hash, &meta.fingerprint)?;
    let session = Session::from_saved_model(
        &saved.group,
        ArtifactContext {
            model: model.clone(),
            fingerprint: meta.fingerprint.clone(),
        },
    )?;
    let replay::Replay { scene, caps } = replay::scene(&session, &meta, args.kind == Kind::Vertex)?;
    let queries = args.queries();
    let image = pick::PickImage {
        scene: &scene,
        size: (meta.size[0], meta.size[1]),
        tiles: tiles(&meta, &scene, &caps)?,
        rgba: &rgba,
    };
    let picked = pick::pick(&image, &queries, &pick::Options::default())?;
    let mut groups = Vec::new();
    for group in picked.groups {
        let mut hits = Vec::new();

        for hit in group.hits {
            let mut details = describe(&session, &scene, hit.entity)?;

            let [r, g, b] = hit.colour;
            details["colour"] = json!(format!("#{r:02x}{g:02x}{b:02x}"));
            details["tile"] = json!(hit.tile);
            details["point_mm"] = json!(hit.point.map(|p| p.to_array()));
            details["depth_mm"] = json!(hit.depth);
            details["distance_px"] = json!(hit.distance);
            details["samples"] = json!(hit.samples);
            details["faint"] = json!(hit.faint);
            details["occluded"] = json!(hit.occluded);
            details["front"] = json!(hit.front);
            details["through_tile"] = json!(hit.through_tile);
            hits.push(details);
        }
        groups.push(json!({"query":group.query,"at":args.at.get(group.query),"box":args.region,"hits":hits}));
    }
    let out = args.out.as_ref().map_or_else(
        || root.join(&args.image).parent().unwrap_or(root).to_owned(),
        |dir| root.join(dir),
    );
    std::fs::create_dir_all(&out)?;
    let preview = write_image(&out, "pick-", &picked.overview)?;
    let through = picked
        .through
        .map(|png| write_image(&out, "through-", &png))
        .transpose()?;
    let mut result = json!({
        "model":model,"historical":model.starts_with("snapshot:"),"fingerprint":meta.fingerprint,
        "size":meta.size,"groups":groups,"preview":preview,
        "through":through,"through_tiles":picked.through_tiles,"omitted_through_tiles":picked.omitted_through_tiles,
    });
    if args.no_record {
        return Ok(result);
    }
    // Leave room for the sequence, timestamp and truncation counts added by Live.
    let mut activity = json!({"kind":"pick","model":model,"fingerprint":meta.fingerprint,"size":meta.size,
      "radius":args.radius,"all":args.all});
    let mut remaining = 15800usize.saturating_sub(serde_json::to_vec(&activity)?.len());
    let mut tiles = Vec::new();
    for tile in &meta.tiles {
        let entry = json!({"rect":tile.rect,"camera":tile.camera});
        let Some(left) = remaining.checked_sub(serde_json::to_vec(&entry)?.len() + 1) else {
            break;
        };
        remaining = left;
        tiles.push(entry);
    }
    activity["omitted_tiles"] = json!(meta.tiles.len() - tiles.len());
    activity["tiles"] = Value::Array(tiles);
    let mut summaries = Vec::new();
    let mut omitted = 0;
    for group in &groups {
        let mut summary = json!({"at":group["at"],"box":group["box"],"hits":[]});
        let Some(left) = remaining.checked_sub(serde_json::to_vec(&summary)?.len() + 1) else {
            break;
        };
        remaining = left;
        let mut hits = Vec::new();
        for hit in group["hits"].as_array().into_iter().flatten() {
            let detail = json!({"selection":hit["selection"],"point":hit["point_mm"],"colour":hit["colour"],"tile":hit["tile"],"occluded":hit["occluded"]});
            if let Some(left) = remaining.checked_sub(serde_json::to_vec(&detail)?.len() + 1) {
                remaining = left;
                hits.push(detail);
            } else {
                omitted += 1;
            }
        }
        summary["hits"] = Value::Array(hits);
        summaries.push(summary);
    }
    activity["omitted_groups"] = json!(groups.len() - summaries.len());
    activity["groups"] = Value::Array(summaries);
    activity["omitted"] = json!(omitted);
    if let Err(error) = crate::live::headless::exploration(root, activity) {
        result["live_warning"] = json!(error.to_string());
    }
    Ok(result)
}

// Exclusive creation also preserves a source PNG called pick.png and concurrent picks.
fn write_image(dir: &Path, prefix: &str, bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let mut file = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(".png")
        .tempfile_in(dir)?;
    file.write_all(bytes)?;
    let (_, path) = file.keep()?;
    Ok(path)
}

impl Args {
    fn queries(&self) -> Vec<pick::Query> {
        let kind = match self.kind {
            Kind::Face => pick::Kind::Face,
            Kind::Edge => pick::Kind::Edge,
            Kind::Vertex => pick::Kind::Vertex,
        };
        if let Some([x, y, r, b]) = self.region {
            return vec![pick::Query::Box {
                min: [x, y],
                max: [r, b],
                kind,
            }];
        }
        self.at
            .iter()
            .map(|&at| {
                if self.all {
                    pick::Query::Through { at }
                } else if let Some(radius) = self.radius {
                    pick::Query::Circle { at, radius, kind }
                } else {
                    pick::Query::Point {
                        at,
                        kind,
                        tolerance: self.tolerance,
                    }
                }
            })
            .collect()
    }
}

fn tiles(
    meta: &PickMetadata,
    scene: &Scene,
    caps: &[Vec<std::ops::Range<usize>>],
) -> anyhow::Result<Vec<(pick::Tile, pick::Recipe)>> {
    let renderer = &meta.renderer;
    meta.tiles
        .iter()
        .map(|tile| {
            let view = tile.camera.view;
            let camera = pick::PickCamera {
                view,
                projection: tile.camera.projection_matrix,
            };
            let recipe = match (
                renderer.name,
                renderer.mesh,
                renderer.samples,
                &renderer.edge_depth_bias,
            ) {
                (
                    RendererName::GolfRender,
                    Mesh::Session,
                    1,
                    EdgeDepthBias::SceneDepth { fraction, min_mm },
                ) if *fraction == 1e-3 && *min_mm == 1e-6 => {
                    let depths = scene
                        .bodies
                        .iter()
                        .flat_map(|body| &body.positions)
                        .map(|p| -(view[2] * p.x + view[6] * p.y + view[10] * p.z));
                    let (lo, hi) = depths.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), d| {
                        (a.min(d), b.max(d))
                    });
                    pick::Recipe {
                        cut: None,
                        cap_ranges: None,
                        edge_bias: pick::EdgeBias::Mm(((hi - lo) * fraction).max(*min_mm)),
                        samples: vec![[0.5, 0.5]],
                    }
                }
                (
                    RendererName::CinemaJs,
                    Mesh::Transfer,
                    samples,
                    EdgeDepthBias::Screen {
                        pixels,
                        depth_steps,
                    },
                ) if *pixels == 2. && *depth_steps == 4. => {
                    let mut recipe = pick::Recipe::cinema(
                        meta.parts.iter().map(|part| part.cut).collect(),
                        caps.to_vec(),
                    );
                    recipe.samples = match samples {
                        1 => vec![[0.5, 0.5]],
                        2 => vec![[0.25, 0.25], [0.75, 0.75]],
                        4 => recipe.samples,
                        _ => anyhow::bail!("Unsupported Cinema sample count {samples}"),
                    };
                    recipe
                }
                _ => anyhow::bail!("Unsupported picking recipe. Run golf render again."),
            };
            Ok((
                pick::Tile {
                    rect: tile.rect,
                    camera,
                },
                recipe,
            ))
        })
        .collect()
}

fn describe(session: &Session, scene: &Scene, entity: pick::Entity) -> anyhow::Result<Value> {
    let (body, id) = match entity {
        pick::Entity::Face { body, face } => {
            (body, scene.bodies[body].face_names[face as usize].parse()?)
        }
        pick::Entity::Edge { body, edge } => {
            (body, scene.bodies[body].edges[edge as usize].name.parse()?)
        }
        pick::Entity::Vertex { body, vertex } => {
            let part = &scene.bodies[body];
            let id = match vertex {
                pick::Vertex::Marker(i) => part.markers[i as usize].name.parse()?,
                pick::Vertex::EdgeEnd { .. } => anyhow::bail!("Expected a saved vertex"),
            };
            (body, id)
        }
    };
    Ok(session.pick_result(&scene.bodies[body].name, id)?)
}
