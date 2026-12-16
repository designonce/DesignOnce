/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Draws a scene on the CPU, looking along the view's direction without
//! perspective: triangles shaded by the angle between their normal and a light above and left of
//! the viewer, with a depth buffer, faint bodies mixed over the others, the faces of threads that
//! are not modelled lit as if they had the flanks of their ridges, and the bodies' edges drawn over
//! them.

use std::cmp::Ordering;

use crate::DVec3;
use crate::Image;
use crate::OrthoCamera;
use crate::RenderBackend;
use crate::RenderError;
use crate::RendererInfo;
use crate::Scene;
use crate::Style;
use crate::View;
use crate::encode_png;
use crate::look::lighter;
use crate::look::look;
use crate::section;
use crate::section::Shown;

#[derive(Clone, Copy, Debug, Default)]
pub struct Cpu;

impl RenderBackend for Cpu {
    fn describe(&self) -> RendererInfo {
        RendererInfo {
            name: "golf_render".to_owned(),
        }
    }

    fn render(&self, scene: &Scene, views: &[View]) -> Result<Vec<Image>, RenderError> {
        views
            .iter()
            .map(|&view| {
                let pixels = draw(scene, view);
                Ok(Image {
                    png: encode_png(view.size.0, view.size.1, &pixels)?,
                    view,
                    camera: Some(crate::pick::PickCamera::cpu(scene, view)),
                })
            })
            .collect()
    }
}

/// How far behind a surface an edge is still drawn, as a fraction of the scene's depth, and at
/// least, in millimetres.
const DEPTH_BIAS: f64 = 1e-3;
const SMALLEST_DEPTH_BIAS: f64 = 1e-6;
/// A triangle covering fewer square pixels than this is not drawn.
pub(crate) const SMALLEST_AREA: f64 = 1e-12;
/// A section plane whose normal is this close to square to the view, as their dot product, is seen
/// edge on and gets no cap.
pub(crate) const EDGE_ON: f64 = 1e-9;

/// The faces of `shown`, the scene's bodies as its section view draws them, and the caps of the
/// section view: each pixel's colour and the depth of the nearest solid face there. Highlighted
/// faces of faint bodies, and all faces of bodies a section view opens, are drawn from both sides;
/// the others from the front only.
fn faces(
    scene: &Scene,
    shown: &[Shown<'_>],
    camera: &OrthoCamera,
    background: [f32; 3],
) -> (Vec<[f32; 3]>, Vec<f64>) {
    let view = camera.size;
    let light = (-camera.forward + look().light_up * camera.up - look().light_left * camera.right)
        .normalize();
    let (w, h) = (view.0 as usize, view.1 as usize);
    let mut colour = vec![background; w * h];
    let mut depth = vec![f64::INFINITY; w * h];
    // The colour and depth of each faint face at each pixel, nearer than what is drawn there.
    let mut layers = vec![Vec::<(f64, [f32; 3])>::new(); w * h];
    let projected = shown
        .iter()
        .map(|shown| {
            let points = shown.body.positions.iter().map(|&p| camera.project(p));
            (shown, points.collect::<Vec<_>>())
        })
        .collect::<Vec<_>>();
    // Faint faces are mixed over what is behind them, so the others are drawn first.
    for see_through in [false, true] {
        if see_through {
            caps(scene, camera, &mut colour, &mut depth);
        }
        for item in shown {
            let body = &item.body;
            if (body.style == Style::Faint) != see_through {
                continue;
            }
            for marker in &body.markers {
                let [x, y, z] = camera.project(marker.position);
                let radius = 3.;
                let xs =
                    ((x - radius).floor().max(0.) as usize)..((x + radius).ceil() as usize).min(w);
                let ys =
                    ((y - radius).floor().max(0.) as usize)..((y + radius).ceil() as usize).min(h);
                for py in ys {
                    for px in xs.clone() {
                        let i = py * w + px;
                        if z < depth[i]
                            && (px as f64 + 0.5 - x).hypot(py as f64 + 0.5 - y) <= radius
                        {
                            if see_through {
                                layers[i].push((z, body.colour));
                            } else {
                                depth[i] = z;
                                colour[i] = body.colour;
                            }
                        }
                    }
                }
            }
        }
        for (shown, points) in &projected {
            let part = &shown.body;
            for (t, face) in part.triangles.iter().zip(&part.triangle_faces) {
                let highlighted = part.highlighted_faces.contains(face);
                if (part.style == Style::Faint && !highlighted) != see_through {
                    continue;
                }
                let [a, b, c] = t.map(|i| part.positions[i as usize]);
                let normal = (b - a).cross(c - a).normalize_or_zero();
                // Triangles run anticlockwise about the outside of a body. Of those facing away
                // from the camera, only the highlighted faces of a faint body and the faces of an
                // opened body are drawn.
                if normal.dot(camera.forward) >= 0.
                    && !shown.both_sides
                    && !(highlighted && part.style == Style::Faint)
                {
                    continue;
                }
                let base = match highlighted {
                    true => look().highlight,
                    false => part.face_colour(*face),
                };
                // Lit from above and left of the viewer, from either side.
                let lit = |normal: DVec3| {
                    let facing = normal.dot(light).abs() as f32;
                    base.map(|c| c * (look().ambient + (1. - look().ambient) * facing))
                };
                let rgb = lit(normal);
                // At a point of a thread's face, the normal tilts on the flanks of its ridges.
                let thread = part
                    .threads
                    .iter()
                    .find(|t| t.faces.contains(face))
                    .map(|thread| (thread, thread.fade(camera.scale)))
                    .filter(|(_, fade)| *fade > 0.);
                let rgb_at = |weights: [f64; 3]| match thread {
                    Some((thread, fade)) => {
                        let point = a * weights[0] + b * weights[1] + c * weights[2];
                        lit(thread.normal(point, normal, fade))
                    }
                    None => rgb,
                };
                let corners = t.map(|i| points[i as usize]);
                match see_through {
                    false => fill((w, h), corners, |i, d, weights| {
                        if d < depth[i] {
                            depth[i] = d;
                            colour[i] = rgb_at(weights);
                        }
                    }),
                    true => fill((w, h), corners, |i, d, weights| {
                        if d < depth[i] {
                            layers[i].push((d, rgb_at(weights)));
                        }
                    }),
                }
            }
        }
    }

    // Faint faces are mixed from the farthest to the nearest, so that the image does not depend on
    // the order of the parts.
    for (c, layer) in colour.iter_mut().zip(&mut layers) {
        layer.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
        });
        *c = layer.iter().fold(*c, |c, (_, rgb)| {
            [0, 1, 2].map(|k| c[k] + (rgb[k] - c[k]) * look().faint_opacity)
        });
    }
    (colour, depth)
}

pub(crate) fn draw(scene: &Scene, view: View) -> Vec<u8> {
    let camera = OrthoCamera::new(scene, view);
    let shown = section::shown(scene);
    let (mut colour, depth) = faces(scene, &shown, &camera, look().background);
    edges(scene, &shown, &camera, &mut colour, &depth, passes(scene));
    to_rgba(&colour)
}

/// Draws the caps of the scene's section view over `colour` and `depth`: on each plane, where it
/// is inside a closed body that is not faint and below the other planes, in the look's section
/// fill, outlined in its section edge colour.
fn caps(scene: &Scene, camera: &OrthoCamera, colour: &mut [[f32; 3]], depth: &mut [f64]) {
    let (w, h) = (camera.size.0 as usize, camera.size.1 as usize);
    let planes = &scene.section;
    let bodies = scene
        .bodies
        .iter()
        .filter(|b| b.style == Style::Normal && !planes.is_empty() && section::closed(b));
    let reach = look().section_edge_width.round().max(1.) as i64;
    for body in bodies {
        let points = body
            .positions
            .iter()
            .map(|&p| camera.project(p))
            .collect::<Vec<_>>();
        for (k, plane) in planes.iter().enumerate() {
            let along = plane.normal.dot(camera.forward);
            if along.abs() < EDGE_ON {
                continue;
            }
            // The point of the plane at each pixel's centre, and its depth.
            let on_plane = (0..w * h)
                .map(|i| {
                    let start = camera.unproject((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
                    let t = -plane.height(start) / along;
                    (start + t * camera.forward, t)
                })
                .collect::<Vec<_>>();
            // Faces facing away from the camera, less those facing it, behind the plane: one
            // where the plane is inside the body, as the stencil method counts them.
            let mut winding = vec![0i32; w * h];
            for t in &body.triangles {
                let [a, b, c] = t.map(|i| body.positions[i as usize]);
                let step = match (b - a).cross(c - a).dot(camera.forward) {
                    f if f > 0. => 1,
                    f if f < 0. => -1,
                    _ => continue,
                };
                fill((w, h), t.map(|i| points[i as usize]), |i, d, _| {
                    if d > on_plane[i].1 {
                        winding[i] += step;
                    }
                });
            }
            let others = planes
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != k)
                .map(|(_, other)| other)
                .collect::<Vec<_>>();
            let cap = winding
                .iter()
                .zip(&on_plane)
                .map(|(&n, &(p, _))| n > 0 && others.iter().all(|o| o.height(p) < 0.))
                .collect::<Vec<_>>();
            let outline = |i: usize| {
                let (x, y) = ((i % w) as i64, (i / w) as i64);
                (-reach..=reach).any(|dy| {
                    (-reach..=reach).any(|dx| {
                        let (px, py) = (x + dx, y + dy);
                        px >= 0
                            && py >= 0
                            && px < w as i64
                            && py < h as i64
                            && !cap[py as usize * w + px as usize]
                    })
                })
            };
            for i in 0..w * h {
                if !cap[i] || on_plane[i].1 >= depth[i] {
                    continue;
                }
                depth[i] = on_plane[i].1;
                colour[i] = match outline(i) {
                    true => look().section_edge,
                    false => look().section_fill,
                };
            }
        }
    }
}

/// Hidden edges first, when asked for, so that a visible line over a hidden one is drawn whole.
fn passes(scene: &Scene) -> &'static [Pass] {
    match scene.show_hidden_edges {
        true => &[Pass::Hidden, Pass::Visible],
        false => &[Pass::Visible],
    }
}

fn to_rgba(colour: &[[f32; 3]]) -> Vec<u8> {
    colour
        .iter()
        .flat_map(|rgb| {
            let [r, g, b] = rgb.map(|c| (c.clamp(0., 1.) * 255.).round() as u8);
            [r, g, b, 255]
        })
        .collect()
}

/// Draws the edges of `shown`, the scene's bodies as its section view draws them, in `passes` over
/// `colour`, against the faces' `depth`.
fn edges(
    scene: &Scene,
    shown: &[Shown<'_>],
    camera: &OrthoCamera,
    colour: &mut [[f32; 3]],
    depth: &[f64],
    passes: &[Pass],
) {
    let (w, h) = (camera.size.0 as usize, camera.size.1 as usize);
    // Lines lie on the surfaces they bound, so they are drawn where they are no further than a
    // little behind what the depth buffer holds. Those further behind are drawn dashed first, when
    // asked for, so that a visible line over a hidden one is drawn whole.
    let bias = edge_depth_bias(scene, camera);
    // Highlighted edges are drawn last, so that no edge at the same pixels hides them.
    let mut edges = shown
        .iter()
        .map(|shown| shown.body.as_ref())
        .flat_map(|part| (0..).zip(&part.edges).map(move |(i, edge)| (part, i, edge)))
        .collect::<Vec<_>>();
    edges.sort_by_key(|(part, i, _)| part.highlighted_edges.contains(i));
    for &pass in passes {
        for &(part, i, line) in &edges {
            let edge = match part.style {
                Style::Faint => lighter(look().edge, look().faint_edges),
                _ => look().edge,
            };
            let (rgb, width) = match (part.highlighted_edges.contains(&i), pass) {
                (true, Pass::Visible) => (look().highlight, look().highlight_width),
                (true, Pass::Hidden) => (look().highlight, look().edge_width),
                (false, Pass::Visible) => (edge, look().edge_width),
                (false, Pass::Hidden) => (lighter(edge, look().hidden_edges), look().edge_width),
            };
            let projected = line
                .points
                .iter()
                .map(|&p| camera.project(p))
                .collect::<Vec<_>>();
            let stroke = Stroke { rgb, width, pass };
            polyline(colour, depth, (w, h), &projected, stroke, bias);
        }
    }
}

/// How far behind the faces drawn at a pixel an edge is still drawn there, in millimetres:
/// `DEPTH_BIAS` of the depth of the scene's bodies along the camera, hidden ones too.
pub fn edge_depth_bias(scene: &Scene, camera: &OrthoCamera) -> f64 {
    let depths = scene
        .bodies
        .iter()
        .flat_map(|b| &b.positions)
        .map(|&p| p.dot(camera.forward));
    let (lo, hi) = depths.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
        (lo.min(d), hi.max(d))
    });
    ((hi - lo) * DEPTH_BIAS).max(SMALLEST_DEPTH_BIAS)
}

/// Calls `paint` with the index and depth of each pixel whose centre the triangle, given in pixels
/// and depth, covers, and the weights of the triangle's corners there. A centre on an edge two
/// triangles share is covered by one of them.
fn fill(
    (w, h): (usize, usize),
    [a, b, c]: [[f64; 3]; 3],
    mut paint: impl FnMut(usize, f64, [f64; 3]),
) {
    if turn(a, b, c).abs() < SMALLEST_AREA {
        return;
    }
    let x0 = a[0].min(b[0]).min(c[0]).floor().max(0.) as usize;
    let x1 = (a[0].max(b[0]).max(c[0]).ceil() as usize).min(w);
    let y0 = a[1].min(b[1]).min(c[1]).floor().max(0.) as usize;
    let y1 = (a[1].max(b[1]).max(c[1]).ceil() as usize).min(h);
    for y in y0..y1 {
        for x in x0..x1 {
            if let Some(weights) = cover([x as f64 + 0.5, y as f64 + 0.5], [a, b, c]) {
                let d = weights[0] * a[2] + weights[1] * b[2] + weights[2] * c[2];
                paint(y * w + x, d, weights);
            }
        }
    }
}

/// The weights of the triangle's corners, given in pixels, at the point `p` in pixels, when the
/// triangle covers it as [`fill`] covers pixel centres: of two triangles sharing an edge through
/// `p`, only one covers it. `None` for a triangle of less than [`SMALLEST_AREA`].
pub(crate) fn cover(p: [f64; 2], [a, b, c]: [[f64; 3]; 3]) -> Option<[f64; 3]> {
    let area = turn(a, b, c);
    if area.abs() < SMALLEST_AREA {
        return None;
    }
    let p = [p[0], p[1], 0.];
    // Each edge, and the corner across from it.
    let edges = [(b, c, a), (c, a, b), (a, b, c)];
    let weights = edges.map(|(u, v, _)| turn(p, u, v) / area);
    let covered = weights
        .iter()
        .zip(&edges)
        .all(|(&weight, &(u, v, across))| weight > 0. || (weight == 0. && owns(u, v, across)));
    covered.then_some(weights)
}

/// Twice the signed area of the triangle `a`, `b`, `c` in the image's x and y. Swapping `b` and `c`
/// negates it exactly.
pub(crate) fn turn(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether the triangle with corner `across` opposite the edge from `u` to `v` covers the pixel
/// centres on that edge: the one of the two triangles sharing the edge on the left of it, run from
/// its lower end in x, then y, to its higher.
fn owns(u: [f64; 3], v: [f64; 3], across: [f64; 3]) -> bool {
    let (from, to) = match (u[0], u[1]) < (v[0], v[1]) {
        true => (u, v),
        false => (v, u),
    };
    turn(from, to, across) > 0.
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Lines no more than the depth bias behind the surface drawn there.
    Visible,
    /// Lines further behind, dashed.
    Hidden,
}

#[derive(Clone, Copy)]
struct Stroke {
    rgb: [f32; 3],
    /// In pixels.
    width: i64,
    pass: Pass,
}

/// Draws a line through points given in pixels and depth, where `stroke.pass` says, with the
/// dashes of a hidden line measured from the first point.
fn polyline(
    colour: &mut [[f32; 3]],
    depth: &[f64],
    (w, h): (usize, usize),
    points: &[[f64; 3]],
    stroke: Stroke,
    bias: f64,
) {
    let mut along = 0.;
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let length = (b[0] - a[0]).hypot(b[1] - a[1]);
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil().max(1.) as usize;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            if stroke.pass == Pass::Hidden
                && (along + length * t) % (look().dash + look().gap) >= look().dash
            {
                continue;
            }
            let [x, y, d] = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
            for dy in 0..stroke.width {
                for dx in 0..stroke.width {
                    let (px, py) = (x.floor() as i64 + dx, y.floor() as i64 + dy);
                    if px < 0 || py < 0 || px >= w as i64 || py >= h as i64 {
                        continue;
                    }
                    let i = py as usize * w + px as usize;
                    let behind = d > depth[i] + bias;
                    if behind == (stroke.pass == Pass::Hidden) {
                        colour[i] = stroke.rgb;
                    }
                }
            }
        }
        along += length;
    }
}
