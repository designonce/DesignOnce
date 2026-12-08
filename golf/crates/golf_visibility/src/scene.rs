/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part's mesh projected onto a view's plane, and what of each triangle is hidden.

use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_core::geometry::FaceKey;
use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::rounding;

use crate::Facet;
use crate::View;
use crate::convex;

/// A triangle left in more convex pieces than this is sampled instead.
const MOST_PIECES: usize = 256;

/// How many rows of points a triangle is sampled by where its pieces are too many.
const SAMPLE_ROWS: usize = 16;

/// The largest component along the direction of the face's mean unit normal at a narrow
/// triangle's corners for the triangle to be edge-on rather than facing one way.
const SQUARE: f64 = 1e-4;

/// The most rows of points an edge-on triangle is sampled by.
const MOST_BESIDE_ROWS: usize = 16;

/// Which way a triangle faces against the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    Front,
    Back,
    /// Projecting no wider than the margin, where the face is square to the direction.
    EdgeOn,
    /// With no area.
    Degenerate,
}

/// A triangle projected: its corners anticlockwise on the view plane where it faces the viewer.
struct Projected {
    corners: [Vector2; 3],
    /// The depth over the view plane of the triangle's plane, as `[a, b, c]` in `a x + b y + c`.
    plane: [f64; 3],
}

impl Projected {
    fn depth(&self, q: Vector2) -> f64 {
        self.plane[0] * q.x + self.plane[1] * q.y + self.plane[2]
    }
}

/// What of a triangle can be seen.
#[derive(Clone, Debug, Default)]
pub(crate) struct Seen {
    pub class: Option<Class>,
    /// For a triangle facing the viewer, its projected area and the part of it not hidden.
    pub area: f64,
    pub visible: f64,
    /// For a triangle edge-on, its area and the part of it seen from beside it.
    pub beside: f64,
    pub beside_seen: f64,
    pub by: BTreeSet<FaceKey>,
}

/// The mesh seen from a view.
pub(crate) struct Scene<'m> {
    view: View,
    facets: &'m [Facet],
    classes: Vec<Class>,
    projected: Vec<Option<Projected>>,
    /// The triangles facing the viewer, by their places in `facets`.
    front: Vec<usize>,
    tree: Bvh<Vector2>,
    margin: f64,
    narrow: f64,
    spacing: f64,
}

impl<'m> Scene<'m> {
    /// `margin` is how far in front of a point a triangle must be to hide it, and how far beside
    /// an edge-on triangle its points are looked at from; pieces narrower than `narrow` are left
    /// out; edge-on triangles are sampled at points about `spacing` apart.
    pub(crate) fn new(
        view: View,
        facets: &'m [Facet],
        margin: f64,
        narrow: f64,
        spacing: f64,
    ) -> Self {
        let (classes, projected): (Vec<_>, Vec<_>) =
            facets.iter().map(|f| project(&view, f, margin)).unzip();
        let front = (0..facets.len())
            .filter(|&i| classes[i] == Class::Front)
            .collect::<Vec<_>>();
        let boxes = front
            .iter()
            .filter_map(|&i| projected[i].as_ref())
            .map(|p| Aabb::around(p.corners.into_iter()))
            .collect::<Vec<_>>();
        Self {
            view,
            facets,
            classes,
            projected,
            front,
            tree: Bvh::new(&boxes),
            margin,
            narrow,
            spacing,
        }
    }

    pub(crate) fn seen(&self, i: usize) -> Seen {
        match self.classes[i] {
            Class::Front => self.front_seen(i),
            Class::EdgeOn => self.beside_seen(i),
            class => Seen {
                class: Some(class),
                ..Seen::default()
            },
        }
    }

    /// The triangles facing the viewer, but `i`, whose boxes overlap `bounds`.
    fn near(&self, bounds: &Aabb<Vector2>, i: usize) -> Vec<usize> {
        let mut near = Vec::new();
        self.tree.overlapping(bounds, |j| {
            if self.front[j] != i {
                near.push(self.front[j]);
            }
        });
        near
    }

    /// The projected area of front triangle `i` less the parts of other front triangles in front
    /// of it by more than the margin.
    fn front_seen(&self, i: usize) -> Seen {
        let Some(t) = &self.projected[i] else {
            return Seen::default();
        };
        let area = convex::area(&t.corners);
        let near = self.near(&Aabb::around(t.corners.into_iter()), i);
        let mut left = vec![t.corners.to_vec()];
        let mut by = BTreeSet::new();
        for &o in &near {
            let Some(other) = &self.projected[o] else {
                continue;
            };
            let ahead = convex::clip(&other.corners, |q| {
                other.depth(q) - t.depth(q) - self.margin
            });
            if ahead.len() < 3 {
                continue;
            }
            let mut cut = false;
            let mut kept = Vec::with_capacity(left.len());
            for piece in left {
                match convex::subtract(&piece, &ahead, self.narrow) {
                    Some(pieces) => {
                        cut = true;
                        kept.extend(pieces);
                    }
                    None => kept.push(piece),
                }
            }
            left = kept;
            if cut {
                by.insert(self.facets[o].face);
            }
            if left.is_empty() {
                break;
            }
            if left.len() > MOST_PIECES {
                return self.front_sampled(t, &near, area);
            }
        }
        Seen {
            class: Some(Class::Front),
            area,
            visible: left.iter().map(|p| convex::area(p)).sum::<f64>().min(area),
            by,
            ..Seen::default()
        }
    }

    /// [`Self::front_seen`] by the share of points of a grid over the triangle not hidden.
    fn front_sampled(&self, t: &Projected, near: &[usize], area: f64) -> Seen {
        let mut by = BTreeSet::new();
        let points = grid(SAMPLE_ROWS);
        let seen = points
            .iter()
            .filter(|&&w| {
                let q = weighted(&t.corners, w);
                let hiding = self.hiding(near, q, t.depth(q));
                let clear = hiding.is_empty();
                by.extend(hiding);
                clear
            })
            .count();
        Seen {
            class: Some(Class::Front),
            area,
            visible: area * seen as f64 / points.len() as f64,
            by,
            ..Seen::default()
        }
    }

    /// The faces of the triangles among `near` over `q` in front of `depth` by more than the
    /// margin.
    fn hiding(&self, near: &[usize], q: Vector2, depth: f64) -> Vec<FaceKey> {
        near.iter()
            .filter_map(|&o| {
                let other = self.projected[o].as_ref()?;
                let ahead =
                    convex::holds(&other.corners, q) && other.depth(q) > depth + self.margin;
                ahead.then_some(self.facets[o].face)
            })
            .collect()
    }

    /// For edge-on triangle `i`, the share of a grid of points over it from beside which, the
    /// margin off it along the face's normal projected, no front triangle is in front by the
    /// margin.
    fn beside_seen(&self, i: usize) -> Seen {
        let facet = &self.facets[i];
        let rows = ((facet.longest / self.spacing).ceil() as usize).clamp(1, MOST_BESIDE_ROWS);
        let out = [facet.surface_normal, facet.normal]
            .into_iter()
            .find_map(|n| {
                self.view
                    .project_vector(n)
                    .try_normalize_over(rounding::of(n.length()))
            })
            .unwrap_or_default();
        let corners = facet
            .points
            .map(|p| self.view.project(p) + out * self.margin);
        let depths = facet.points.map(|p| self.view.depth(p));
        let near = self.near(&Aabb::around(corners.into_iter()), i);
        let points = grid(rows);
        let mut by = BTreeSet::new();
        let seen = points
            .iter()
            .filter(|&&w| {
                let q = weighted(&corners, w);
                let depth = w[0] * depths[0] + w[1] * depths[1] + w[2] * depths[2];
                let hiding = self.hiding(&near, q, depth);
                let clear = hiding.is_empty();
                by.extend(hiding);
                clear
            })
            .count();
        Seen {
            class: Some(Class::EdgeOn),
            beside: facet.area,
            beside_seen: facet.area * seen as f64 / points.len() as f64,
            by,
            ..Seen::default()
        }
    }
}

/// The triangle's class against the view, and where it faces the viewer, its projection.
fn project(view: &View, facet: &Facet, margin: f64) -> (Class, Option<Projected>) {
    let error = golf_spaces::rounding::of_triangle(facet.points) / 2.;
    if rounding::sign(facet.area, error) != rounding::Sign::Positive {
        return (Class::Degenerate, None);
    }
    let corners = facet.points.map(|p| view.project(p));
    let [a, b, c] = corners;
    let twice = (b - a).perp_dot(c - a);
    let longest = [b - a, c - b, a - c]
        .iter()
        .map(|s| s.length())
        .fold(0., f64::max);
    let narrow = longest == 0. || twice.abs() <= margin * longest;
    if narrow && facet.surface_normal.dot(view.direction).abs() <= SQUARE {
        return (Class::EdgeOn, None);
    }
    if (narrow && twice == 0.) || facet.normal.dot(view.direction) <= 0. {
        return (Class::Back, None);
    }
    let corners = match twice > 0. {
        true => corners,
        false => [a, c, b],
    };
    // The triangle's plane, `n · p = n · corner`, solved for the depth over a point of the view
    // plane; `n` has a component along the direction as it faces the viewer.
    let n = facet.normal;
    let along = n.dot(view.direction);
    let plane = [
        -n.dot(view.x) / along,
        -n.dot(view.y) / along,
        n.dot(facet.points[0]) / along,
    ];
    (Class::Front, Some(Projected { corners, plane }))
}

/// The weights of the middles of the triangles a triangle is cut into by `rows` rows each way,
/// each of equal area.
fn grid(rows: usize) -> Vec<[f64; 3]> {
    let n = rows as f64;
    let mut out = Vec::with_capacity(rows * rows);
    for i in 0..rows {
        for j in 0..rows - i {
            let (i, j) = (i as f64, j as f64);
            out.push([i + 1. / 3., j + 1. / 3.]);
            if i + j + 1. < n {
                out.push([i + 2. / 3., j + 2. / 3.]);
            }
        }
    }
    out.into_iter()
        .map(|[i, j]| [1. - (i + j) / n, i / n, j / n])
        .collect()
}

fn weighted(corners: &[Vector2; 3], w: [f64; 3]) -> Vector2 {
    corners[0] * w[0] + corners[1] * w[1] + corners[2] * w[2]
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::*;

    fn facet(points: [Point3; 3]) -> Facet {
        let [a, b, c] = points;
        let cross = (b - a).cross(c - a);
        Facet {
            face: FaceKey::default(),
            points,
            normal: cross.normalize(),
            surface_normal: cross.normalize(),
            area: cross.length() / 2.,
            longest: [b - a, c - b, a - c]
                .iter()
                .map(|s| s.length())
                .fold(0., f64::max),
        }
    }

    #[test]
    fn a_translated_triangle_needs_area_above_its_rounding() {
        let view = View::new(Vector3::Z).expect("unit view direction");
        let a = Vector3::X * 1e6;
        for (height, expected) in [(0.5e-6, Class::Degenerate), (2e-6, Class::Front)] {
            let triangle = facet([a, a + Vector3::X, a + Vector3::Y * height]);
            assert_eq!(project(&view, &triangle, 0.).0, expected);
        }
    }

    #[test]
    fn an_unresolved_projected_normal_uses_the_facet_normal() {
        let view = View::new(Vector3::Z).expect("unit view direction");
        let p = Point3::new;
        for (tilt, visible) in [(0.5e-12, 0.), (2e-12, 0.5)] {
            let mut edge = facet([Vector3::ZERO, Vector3::Y, Vector3::Z]);
            edge.surface_normal = Vector3::new(-tilt, 0., 1.) * 1e-5;
            let blocker = facet([p(0.01, -2., 2.), p(1., -2., 2.), p(0.01, 3., 2.)]);
            let facets = [edge, blocker];
            let seen = Scene::new(view, &facets, 0.1, 0., 1.).seen(0);
            assert_eq!(seen.class, Some(Class::EdgeOn));
            assert_eq!(seen.beside_seen, visible);
        }
    }

    #[test]
    fn a_triangle_cut_into_more_pieces_than_are_kept_is_sampled() {
        // A triangle crossed by 300 slivers in front of it, each a millionth wide and between the
        // middles of the grid it is sampled at: cutting it by each leaves it in more than 256
        // pieces, so it is seen at every middle, all of it.
        let p = Point3::new;
        let mut facets = vec![facet([p(0., 0., 0.), p(10., 0., 0.), p(0., 10., 0.)])];
        facets.extend((0..300).map(|k| {
            let x = 0.0123 + k as f64 * 0.0297;
            facet([p(x, -1., 1.), p(x + 1e-6, -1., 1.), p(x, 11., 1.)])
        }));
        let view = View::new(Vector3::Z).expect("a direction");
        let seen = Scene::new(view, &facets, 1e-9, 1e-12, 1.).seen(0);
        assert_eq!(seen.class, Some(Class::Front));
        assert_eq!((seen.area, seen.visible), (50., 50.));
    }

    #[test]
    fn a_grid_of_rows_has_their_square_of_points_inside_the_triangle() {
        for rows in 1..6 {
            let points = grid(rows);
            assert_eq!(points.len(), rows * rows);
            assert!(points.iter().all(|w| w.iter().all(|&x| x > 0.)));
        }
    }
}
