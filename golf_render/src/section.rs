/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Section views: the bodies drawn without the material below all of a scene's planes, from
//! clipped triangles and edges; no model changes.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::Body;
use crate::DVec3;
use crate::Edge;
use crate::Scene;
use crate::Style;

/// A plane of a section view. It keeps the points `p` where `normal · p ≥ distance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionPlane {
    /// Of length 1.
    pub normal: DVec3,
    pub distance: f64,
}

impl SectionPlane {
    /// How far `p` is above the plane, on its kept side; negative below it.
    pub(crate) fn height(&self, p: DVec3) -> f64 {
        self.normal.dot(p) - self.distance
    }
}

/// Whether a section view of `planes` keeps the point `p`: when there are none, or it is on the kept
/// side of any of them, as faces and edges are kept.
pub fn keeps(planes: &[SectionPlane], p: DVec3) -> bool {
    planes.is_empty() || planes.iter().any(|plane| plane.height(p) >= 0.)
}

/// Positions closer than this, in millimetres, are one when a body is checked for being closed.
pub const WELD: f64 = 1e-6;

/// A body as the views draw it.
pub struct Shown<'a> {
    pub body: Cow<'a, Body>,
    /// Whether the faces facing away from the camera are drawn too, as they are on a solid body
    /// in a section view, so its inside shows where it is opened.
    pub both_sides: bool,
    /// The index of the body in the scene's bodies that this is drawn from.
    pub source: usize,
    /// Whether this is the faint material a section view removes, drawn with `section_ghost`.
    pub ghost: bool,
    /// For each of `body`'s edges, the index of the edge of the scene's body it is a piece of.
    pub edge_sources: Vec<u32>,
}

/// The bodies that are not hidden, as the scene's section view draws them: what the planes keep of
/// each and, with `section_ghost`, what they remove, faint and with nothing highlighted.
pub fn shown(scene: &Scene) -> Vec<Shown<'_>> {
    let visible = (0..)
        .zip(&scene.bodies)
        .filter(|(_, b)| b.style != Style::Hidden);
    if scene.section.is_empty() {
        return visible
            .map(|(source, body)| Shown {
                body: Cow::Borrowed(body),
                both_sides: false,
                source,
                ghost: false,
                edge_sources: (0..).take(body.edges.len()).collect(),
            })
            .collect();
    }
    visible
        .flat_map(|(source, body)| {
            let (kept, removed) = split(body, &scene.section);
            let ghost = scene.section_ghost.then(|| Shown {
                body: Cow::Owned(Body {
                    style: Style::Faint,
                    highlighted_faces: Vec::new(),
                    highlighted_edges: Vec::new(),
                    ..removed.body
                }),
                both_sides: false,
                source,
                ghost: true,
                edge_sources: removed.edge_sources,
            });
            std::iter::once(Shown {
                both_sides: kept.body.style == Style::Normal,
                body: Cow::Owned(kept.body),
                source,
                ghost: false,
                edge_sources: kept.edge_sources,
            })
            .chain(ghost)
        })
        .collect()
}

/// Whether the body's triangles enclose a volume: each edge between two corners is run once each
/// way, with corners closer than [`WELD`] taken as one.
pub fn closed(body: &Body) -> bool {
    let key = |i: u32| {
        body.positions[i as usize]
            .to_array()
            .map(|c| (c / WELD).round() as i64)
    };
    let mut runs = HashMap::<([i64; 3], [i64; 3]), i64>::new();
    for triangle in &body.triangles {
        let [a, b, c] = triangle.map(key);
        for (from, to) in [(a, b), (b, c), (c, a)].into_iter().filter(|(f, t)| f != t) {
            *runs.entry((from, to)).or_default() += 1;
            *runs.entry((to, from)).or_default() -= 1;
        }
    }
    !body.triangles.is_empty() && runs.values().all(|&n| n == 0)
}

/// A piece of a body that a section view cuts, and for each of its edges the index of the body's
/// edge it is a piece of.
struct Piece {
    body: Body,
    edge_sources: Vec<u32>,
}

/// What the planes keep of `body` and what they remove, each with the body's faces, colours and
/// style. Triangles and edges are cut where they cross a plane; faces keep their indices.
fn split(body: &Body, planes: &[SectionPlane]) -> (Piece, Piece) {
    let mut positions = body.positions.clone();
    let mut kept = Triangles::default();
    let mut removed = Triangles::default();
    for (triangle, &face) in body.triangles.iter().zip(&body.triangle_faces) {
        let mut rest = triangle.to_vec();
        for plane in planes {
            let (above, below) = cut(&rest, plane, &mut positions);
            kept.fan(&above, face, &positions);
            rest = below;
            if rest.len() < 3 {
                break;
            }
        }
        removed.fan(&rest, face, &positions);
    }
    let mut kept_edges = Edges::default();
    let mut removed_edges = Edges::default();
    for (i, edge) in (0..).zip(&body.edges) {
        let highlighted = body.highlighted_edges.contains(&i);
        let (keep, remove) = split_edge(&edge.points, planes);
        kept_edges.add(edge, i, keep, highlighted);
        removed_edges.add(edge, i, remove, highlighted);
    }
    let (kept_markers, removed_markers) = body
        .markers
        .iter()
        .cloned()
        .partition(|marker| keeps(planes, marker.position));
    let piece = |triangles: Triangles, edges: Edges, markers| Piece {
        body: Body {
            markers,
            positions: positions.clone(),
            triangles: triangles.triangles,
            triangle_faces: triangles.faces,
            edges: edges.edges,
            highlighted_edges: edges.highlighted,
            ..body.clone()
        },
        edge_sources: edges.sources,
    };
    (
        piece(kept, kept_edges, kept_markers),
        piece(removed, removed_edges, removed_markers),
    )
}

#[derive(Default)]
struct Triangles {
    triangles: Vec<[u32; 3]>,
    faces: Vec<u32>,
}

impl Triangles {
    /// Adds a convex polygon of `face`, given by indices into `positions`, as triangles of nonzero
    /// area.
    fn fan(&mut self, polygon: &[u32], face: u32, positions: &[DVec3]) {
        for k in 1..polygon.len().saturating_sub(1) {
            let triangle = [polygon[0], polygon[k], polygon[k + 1]];
            let [a, b, c] = triangle.map(|i| positions[i as usize]);
            if (b - a).cross(c - a) != DVec3::ZERO {
                self.triangles.push(triangle);
                self.faces.push(face);
            }
        }
    }
}

#[derive(Default)]
struct Edges {
    edges: Vec<Edge>,
    highlighted: Vec<u32>,
    sources: Vec<u32>,
}

impl Edges {
    /// Adds the pieces `lines` of `edge`, the body's edge `source`.
    fn add(&mut self, edge: &Edge, source: u32, lines: Vec<Vec<DVec3>>, highlighted: bool) {
        for points in lines {
            if highlighted {
                self.highlighted.push(self.edges.len() as u32);
            }
            self.edges.push(Edge {
                name: edge.name.clone(),
                points,
                cosmetic: edge.cosmetic,
            });
            self.sources.push(source);
        }
    }
}

/// A convex polygon, as indices into `positions`, cut in two by `plane`: the part on or above it
/// and the part on or below it. A polygon in the plane is above it. New corners are added to
/// `positions`.
fn cut(polygon: &[u32], plane: &SectionPlane, positions: &mut Vec<DVec3>) -> (Vec<u32>, Vec<u32>) {
    let heights = polygon
        .iter()
        .map(|&i| plane.height(positions[i as usize]))
        .collect::<Vec<_>>();
    if heights.iter().all(|&h| h >= 0.) {
        return (polygon.to_vec(), Vec::new());
    }
    if heights.iter().all(|&h| h <= 0.) {
        return (Vec::new(), polygon.to_vec());
    }
    let (mut above, mut below) = (Vec::new(), Vec::new());
    for k in 0..polygon.len() {
        let next = (k + 1) % polygon.len();
        let (i, j, hi, hj) = (polygon[k], polygon[next], heights[k], heights[next]);
        if hi >= 0. {
            above.push(i);
        }
        if hi <= 0. {
            below.push(i);
        }
        if (hi > 0. && hj < 0.) || (hi < 0. && hj > 0.) {
            let point = positions[i as usize].lerp(positions[j as usize], hi / (hi - hj));
            let index = positions.len() as u32;
            positions.push(point);
            above.push(index);
            below.push(index);
        }
    }
    (above, below)
}

/// A polyline cut where it crosses the planes: the lines they keep and the lines they remove.
fn split_edge(points: &[DVec3], planes: &[SectionPlane]) -> (Vec<Vec<DVec3>>, Vec<Vec<DVec3>>) {
    let (mut kept, mut removed) = (Vec::new(), Vec::new());
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        // The span of the segment, from 0 at `a` to 1 at `b`, below every plane.
        let (lo, hi) = planes.iter().fold((0f64, 1f64), |(lo, hi), plane| {
            let (ha, hb) = (plane.height(a), plane.height(b));
            match (ha < 0., hb < 0.) {
                (true, true) => (lo, hi),
                (false, false) => (lo, lo),
                (true, false) => (lo, hi.min(ha / (ha - hb))),
                (false, true) => (lo.max(ha / (ha - hb)), hi),
            }
        });
        let at = |t: f64| a.lerp(b, t);
        match lo < hi {
            true => {
                add_segment(&mut kept, a, at(lo));
                add_segment(&mut removed, at(lo), at(hi));
                add_segment(&mut kept, at(hi), b);
            }
            false => add_segment(&mut kept, a, b),
        }
    }
    (kept, removed)
}

/// Adds the segment to the last line when it starts where that line ends, else as a new line.
/// A segment of no length is left out.
fn add_segment(lines: &mut Vec<Vec<DVec3>>, from: DVec3, to: DVec3) {
    if from == to {
        return;
    }
    match lines.last_mut() {
        Some(line) if line.last() == Some(&from) => line.push(to),
        _ => lines.push(vec![from, to]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(normal: [f64; 3], distance: f64) -> SectionPlane {
        SectionPlane {
            normal: DVec3::from_array(normal),
            distance,
        }
    }

    #[test]
    fn an_edge_is_cut_where_it_crosses_the_planes() {
        let line = [DVec3::new(-2., 0., 0.), DVec3::new(2., 0., 0.)];
        let (kept, removed) = split_edge(&line, &[plane([1., 0., 0.], 1.)]);
        assert_eq!(kept, vec![vec![DVec3::new(1., 0., 0.), line[1]]]);
        assert_eq!(removed, vec![vec![line[0], DVec3::new(1., 0., 0.)]]);
        // Two planes remove only what is below both: x < 1 and x > -1.
        let (kept, removed) =
            split_edge(&line, &[plane([1., 0., 0.], 1.), plane([-1., 0., 0.], 1.)]);
        assert_eq!(
            kept,
            vec![
                vec![line[0], DVec3::new(-1., 0., 0.)],
                vec![DVec3::new(1., 0., 0.), line[1]]
            ]
        );
        assert_eq!(
            removed,
            vec![vec![DVec3::new(-1., 0., 0.), DVec3::new(1., 0., 0.)]]
        );
    }

    #[test]
    fn a_triangle_is_cut_into_the_parts_above_and_below_a_plane() {
        let mut positions = vec![
            DVec3::new(0., 0., 0.),
            DVec3::new(2., 0., 0.),
            DVec3::new(0., 2., 0.),
        ];
        let (above, below) = cut(&[0, 1, 2], &plane([1., 0., 0.], 1.), &mut positions);
        assert_eq!(above, vec![3, 1, 4]);
        assert_eq!(below, vec![0, 3, 4, 2]);
        assert_eq!(positions[3], DVec3::new(1., 0., 0.));
        assert_eq!(positions[4], DVec3::new(1., 1., 0.));
        let (above, below) = cut(&[0, 1, 2], &plane([0., 0., 1.], 0.), &mut positions);
        assert_eq!((above, below), (vec![0, 1, 2], Vec::new()));
    }
}
