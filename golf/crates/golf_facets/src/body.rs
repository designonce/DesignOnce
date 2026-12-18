/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::FacetError;
use crate::triangle::Triangle;
use crate::triangle::closest_on_triangle;
use crate::triangle::meet;
use crate::triangle::solid_angle;
use crate::triangle::triangle_closest;

/// A mesh body: triangles over shared points, each anticlockwise about its outward side, with an
/// optional face id per triangle. Its box tree, open edges and issues are found when first needed,
/// and a clone makes its own tree.
#[derive(Debug)]
pub struct FacetBody {
    points: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    groups: Option<Vec<u32>>,
    /// The box of the points.
    bounds: Aabb<Vector3>,
    tree: OnceLock<Bvh<Vector3>>,
    /// The edges not used once each way, in order, each as its lower point then its higher.
    open: OnceLock<Vec<[u32; 2]>>,
    issues: OnceLock<Vec<FacetIssue>>,
}

impl Clone for FacetBody {
    fn clone(&self) -> Self {
        Self {
            points: self.points.clone(),
            triangles: self.triangles.clone(),
            groups: self.groups.clone(),
            bounds: self.bounds,
            tree: OnceLock::new(),
            open: self.open.clone(),
            issues: self.issues.clone(),
        }
    }
}

/// Something that makes a mesh body a wrong Boolean operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetIssue {
    /// An edge passes strictly through the other triangle beyond coordinate rounding.
    /// Touches are excluded, as are triangles sharing two point indices. The depth bound is
    /// 64 times `f64::EPSILON` times the larger of 1 mm and the largest absolute body coordinate.
    Crossing {
        /// The two triangles' indices, the lower first.
        triangles: [usize; 2],
    },
    /// The shell holding `triangle`, its first, lies inside `held` other shells and faces the
    /// wrong way for that: a shell inside an even number faces out. Shells are triangles joined
    /// through shared points.
    Turned {
        /// The shell's first triangle.
        triangle: usize,
        /// How many other shells the shell lies inside.
        held: usize,
    },
}

impl std::fmt::Display for FacetIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Crossing { triangles: [t, u] } => write!(f, "triangles {t} and {u} cross"),
            Self::Turned { triangle, held } => write!(
                f,
                "the shell of triangle {triangle}, inside {held} others, faces the wrong way"
            ),
        }
    }
}

/// The point of a mesh body nearest another, the triangle it is on, and how far away it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closest {
    /// The nearest point on the body.
    pub point: Point3,
    /// The index of the triangle the point is on.
    pub triangle: usize,
    /// The distance from the other point to [`point`](Self::point), in the points' unit.
    pub distance: f64,
}

impl FacetBody {
    /// The body of `triangles`, each three indices into `points`, anticlockwise about its outward
    /// side.
    ///
    /// # Errors
    ///
    /// - [`FacetError::NotFinite`] when a point has a coordinate that is infinite or NaN.
    /// - [`FacetError::Index`] when a triangle names a point past the end of `points`.
    pub fn new(points: Vec<Point3>, triangles: Vec<[u32; 3]>) -> Result<Self, FacetError> {
        if let Some(point) = points.iter().position(|p| !p.is_finite()) {
            return Err(FacetError::NotFinite { point });
        }
        for (t, tri) in triangles.iter().enumerate() {
            if let Some(&index) = tri.iter().find(|&&i| i as usize >= points.len()) {
                return Err(FacetError::Index {
                    triangle: t,
                    index,
                    points: points.len(),
                });
            }
        }
        Ok(Self {
            bounds: Aabb::around(points.iter().copied()),
            points,
            triangles,
            groups: None,
            tree: OnceLock::new(),
            open: OnceLock::new(),
            issues: OnceLock::new(),
        })
    }

    /// The body with each triangle in the face its id names: `groups` gives one id per triangle,
    /// in the triangles' order.
    ///
    /// # Errors
    ///
    /// [`FacetError::Groups`] when `groups` does not have one id per triangle.
    pub fn with_groups(mut self, groups: Vec<u32>) -> Result<Self, FacetError> {
        if groups.len() != self.triangles.len() {
            return Err(FacetError::Groups {
                groups: groups.len(),
                triangles: self.triangles.len(),
            });
        }
        self.groups = Some(groups);
        Ok(self)
    }

    /// The body's points, which its triangles index.
    pub fn points(&self) -> &[Point3] {
        &self.points
    }

    /// The body's triangles, each three indices into [`points`](Self::points).
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// The face id of each triangle, or `None` when the body has none
    /// ([`with_groups`](Self::with_groups)).
    pub fn groups(&self) -> Option<&[u32]> {
        self.groups.as_deref()
    }

    /// The corners of triangle `t`, in its order.
    ///
    /// # Panics
    ///
    /// When `t` is not the index of a triangle.
    pub fn triangle(&self, t: usize) -> [Point3; 3] {
        self.triangles[t].map(|i| self.points[i as usize])
    }

    fn tree(&self) -> &Bvh<Vector3> {
        self.tree.get_or_init(|| {
            Bvh::new(
                &(0..self.triangles.len())
                    .map(|t| Aabb::around(self.triangle(t).into_iter()))
                    .collect::<Vec<_>>(),
            )
        })
    }

    /// The edges not used once each way by two triangles, as their lower point then their higher.
    pub fn open_edges(&self) -> &[[u32; 2]] {
        self.open.get_or_init(|| {
            let mut uses: HashMap<[u32; 2], [u32; 2]> = HashMap::new();
            for t in &self.triangles {
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let way = usize::from(a > b);
                    uses.entry([a.min(b), a.max(b)]).or_default()[way] += 1;
                }
            }
            let mut open = uses
                .into_iter()
                .filter(|(_, uses)| *uses != [1, 1])
                .map(|(e, _)| e)
                .collect::<Vec<_>>();
            open.sort_unstable();
            open
        })
    }

    /// Whether the body has no [`open_edges`](Self::open_edges). An empty body is closed.
    pub fn is_closed(&self) -> bool {
        self.open_edges().is_empty()
    }

    /// The volume a closed body encloses, by the divergence theorem over its triangles, each taken
    /// about the middle of the body's box so that a body far from the origin loses no digits.
    /// [`volume_rounding`](Self::volume_rounding) bounds its rounding error.
    ///
    /// # Errors
    ///
    /// [`FacetError::NotClosed`] when the body is open.
    pub fn volume(&self) -> Result<f64, FacetError> {
        self.closed()?;
        let m = self.middle();
        Ok((0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.triangle(t).map(|p| p - m);
                a.dot(b.cross(c)) / 6.
            })
            .sum())
    }

    /// An error naming the open edges where the body is not closed.
    fn closed(&self) -> Result<(), FacetError> {
        match self.open_edges().len() {
            0 => Ok(()),
            open => Err(FacetError::NotClosed(open)),
        }
    }

    /// The middle of the body's box, or the origin for an empty body.
    fn middle(&self) -> Point3 {
        match self.points.is_empty() {
            true => Point3::ZERO,
            false => {
                let b = self.bounds();
                (b.min + b.max) / 2.
            }
        }
    }

    /// The body with each shell turned over that faces the wrong way for how many other shells
    /// hold it, where the body is closed: a shell inside an even number faces out.
    pub fn outward(self) -> Result<Self, FacetError> {
        if !self.is_closed() {
            return Ok(self);
        }
        let (shell, count) = self.shells();
        let mut turn = vec![false; count];
        for (s, _, _) in self.turned_shells(&shell, count) {
            turn[s] = true;
        }
        if !turn.contains(&true) {
            return Ok(self);
        }
        let turned = self
            .triangles
            .iter()
            .zip(&shell)
            .map(|(&[a, b, c], &s)| if turn[s] { [a, c, b] } else { [a, b, c] })
            .collect();
        let body = FacetBody::new(self.points, turned)?;
        match self.groups {
            Some(groups) => body.with_groups(groups),
            None => Ok(body),
        }
    }

    /// The triangles of each solid of a closed body: a shell that faces out, with the shells that
    /// face in that it is the nearest to hold. Solids are in the order of their first triangles; a
    /// shell enclosing no more than rounding faces out.
    ///
    /// # Errors
    ///
    /// [`FacetError::NotClosed`] when the body is open.
    pub fn solids(&self) -> Result<Vec<Vec<usize>>, FacetError> {
        self.closed()?;
        let (shell, count) = self.shells();
        let ShellVolumes {
            first,
            volumes,
            roundings,
        } = self.shell_volumes(&shell, count);
        let outer = |s: usize| volumes[s] >= -roundings[s];
        // Each shell that faces in joins the smallest outer shell around it, or stands alone where
        // none is.
        let owner = (0..count)
            .map(|s| {
                if outer(s) {
                    return s;
                }
                let p = self.points[self.triangles[first[s]][0] as usize];
                let others = |t: usize| (shell[t] != s && outer(shell[t])).then_some(shell[t]);
                let around = match self.crossings(&p, others) {
                    Some(w) => (0..count)
                        .map(|o| w.get(&o).is_some_and(|&w| w != 0))
                        .collect::<Vec<_>>(),
                    None => self
                        .solid_angles(&p, others, count)
                        .iter()
                        .map(|w| w.abs() > 0.5)
                        .collect(),
                };
                (0..count)
                    .filter(|&o| around[o])
                    .min_by(|&a, &b| volumes[a].total_cmp(&volumes[b]))
                    .unwrap_or(s)
            })
            .collect::<Vec<_>>();
        let mut number = vec![usize::MAX; count];
        let mut solids = Vec::<Vec<usize>>::new();
        for (t, &s) in shell.iter().enumerate() {
            let o = owner[s];
            if number[o] == usize::MAX {
                number[o] = solids.len();
                solids.push(Vec::new());
            }
            solids[number[o]].push(t);
        }
        Ok(solids)
    }

    /// A body of the given triangles alone, with only the points they use, in the order they
    /// first use them, and their face ids.
    ///
    /// # Panics
    ///
    /// When an index in `triangles` is not the index of a triangle.
    pub fn keep_triangles(&self, triangles: &[usize]) -> Result<Self, FacetError> {
        let mut number = HashMap::new();
        let mut points = Vec::new();
        let kept = triangles
            .iter()
            .map(|&t| {
                self.triangles[t].map(|i| {
                    *number.entry(i).or_insert_with(|| {
                        let index = points.len() as u32;
                        points.push(self.points[i as usize]);
                        index
                    })
                })
            })
            .collect();
        let body = FacetBody::new(points, kept)?;
        match &self.groups {
            Some(groups) => body.with_groups(triangles.iter().map(|&t| groups[t]).collect()),
            None => Ok(body),
        }
    }

    /// The sum of the triangles' areas, in the square of the points' unit. An open body has an area
    /// too.
    pub fn area(&self) -> f64 {
        (0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.triangle(t);
                (b - a).cross(c - a).length() / 2.
            })
            .sum()
    }

    /// The centre of the volume a closed body encloses, its triangles taken about the middle of
    /// its box. A body that encloses no more volume than the sum's rounding has none.
    ///
    /// # Errors
    ///
    /// - [`FacetError::NotClosed`] when the body is open.
    /// - [`FacetError::NoVolume`] when the body encloses no more volume than
    ///   [`volume_rounding`](Self::volume_rounding), as an empty body does.
    pub fn centre(&self) -> Result<Point3, FacetError> {
        self.closed()?;
        let m = self.middle();
        let (volume, moment) = (0..self.triangles.len()).fold((0., Vector3::ZERO), |(v, s), t| {
            let [a, b, c] = self.triangle(t).map(|p| p - m);
            let six = a.dot(b.cross(c));
            (v + six, s + (a + b + c) * six)
        });
        if self.triangles.is_empty()
            || volume.is_nan()
            || (volume / 6.).abs() <= self.volume_rounding()
        {
            return Err(FacetError::NoVolume);
        }
        Ok(m + moment / (4. * volume))
    }

    /// How far from its exact value rounding may take the body's volume.
    pub fn volume_rounding(&self) -> f64 {
        // Each term is taken about the box's middle and is a sixth of at most the cube of its half
        // diagonal.
        let reach = self.size() / 2.;
        golf_spaces::rounding::over(self.triangles.len(), reach.powi(3) / 6.)
    }

    /// The box of the body's points, whether triangles use them or not.
    pub fn bounds(&self) -> Aabb<Vector3> {
        self.bounds
    }

    /// The diagonal of the box of the body's points, or 0 for a body without points.
    pub fn size(&self) -> f64 {
        match self.points.is_empty() {
            true => 0.,
            false => (self.bounds.max - self.bounds.min).length(),
        }
    }

    /// The point of the body nearest `p`, or `None` when the body has no triangles.
    pub fn closest(&self, p: &Point3) -> Option<Closest> {
        let distance_squared =
            |t: usize| (closest_on_triangle(p, &self.triangle(t)) - p).length_squared();
        let t = self.tree().nearest_by(p, distance_squared)?;
        let point = closest_on_triangle(p, &self.triangle(t));
        Some(Closest {
            point,
            triangle: t,
            distance: (point - p).length(),
        })
    }

    /// How many times the body winds about `p`: for a closed body, by counting where a ray from
    /// `p` crosses its triangles through the box tree, each crossing out counting one and each in
    /// minus one; for an open body, or where every ray meets a triangle at an edge or along its
    /// plane, the generalised winding number from the solid angles of all its triangles. NaN
    /// where `p` is not finite.
    pub fn winding(&self, p: &Point3) -> f64 {
        if !p.is_finite() {
            return f64::NAN;
        }
        let all = |_| Some(0);
        if self.is_closed()
            && let Some(w) = self.crossings(p, all)
        {
            return w.get(&0).copied().unwrap_or(0) as f64;
        }
        self.solid_angles(p, all, 1)[0]
    }

    /// The signed counts of the triangles a ray from `p` crosses, summed by `group` for the groups
    /// the ray meets, along the first direction whose ray meets none of them at an edge or along
    /// its plane. A triangle whose group is `None` is left out.
    fn crossings(
        &self,
        p: &Point3,
        group: impl Fn(usize) -> Option<usize>,
    ) -> Option<HashMap<usize, i64>> {
        let near = GRAZING * self.size().max(f64::MIN_POSITIVE);
        let mut met = Vec::new();
        'directions: for direction in RAYS {
            let d = Vector3::from(direction).normalize();
            met.clear();
            self.tree().visit(|b| ray_meets(b, p, &d), |t| met.push(t));
            let mut windings = HashMap::new();
            for &t in &met {
                let Some(g) = group(t) else {
                    continue;
                };
                match crossing(p, &d, &self.triangle(t), near) {
                    Crossing::Miss => {}
                    Crossing::Through(sign) => *windings.entry(g).or_default() += sign,
                    Crossing::Unclear => continue 'directions,
                }
            }
            return Some(windings);
        }
        None
    }

    /// How many triangles a ray crosses, or None if it touches an edge or lies in a face.
    pub fn ray_crossings(&self, point: &Point3, direction: &Vector3) -> Option<usize> {
        let near = GRAZING * self.size().max(f64::MIN_POSITIVE);
        let mut count = Some(0);
        self.tree().visit(
            |b| ray_meets(b, point, direction),
            |t| {
                count = match crossing(point, direction, &self.triangle(t), near) {
                    Crossing::Miss => count,
                    Crossing::Through(_) => count.map(|n| n + 1),
                    Crossing::Unclear => None,
                };
            },
        );
        count
    }

    /// The generalised winding numbers about `p` of the triangles in each of `groups` groups, a
    /// triangle's group given by `group`.
    fn solid_angles(
        &self,
        p: &Point3,
        group: impl Fn(usize) -> Option<usize>,
        groups: usize,
    ) -> Vec<f64> {
        (0..self.triangles.len()).fold(vec![0.; groups], |mut windings, t| {
            if let Some(g) = group(t) {
                windings[g] += solid_angle(p, &self.triangle(t)) / (4. * core::f64::consts::PI);
            }
            windings
        })
    }

    /// Each triangle's edge-connected shell, numbered by first triangle, and the shell count.
    pub fn shells(&self) -> (Vec<usize>, usize) {
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        let mut parent = (0..self.triangles.len()).collect::<Vec<_>>();
        let mut adjacent = HashMap::new();
        for (i, &[a, b, c]) in self.triangles.iter().enumerate() {
            for (a, b) in [(a, b), (b, c), (c, a)] {
                if let Some(j) = adjacent.insert([a.min(b), a.max(b)], i) {
                    let r = root(&mut parent, i);
                    let s = root(&mut parent, j);
                    parent[s] = r;
                }
            }
        }
        let mut number = vec![usize::MAX; self.triangles.len()];
        let mut count = 0;
        let shell = (0..self.triangles.len())
            .map(|t| {
                let r = root(&mut parent, t);
                if number[r] == usize::MAX {
                    number[r] = count;
                    count += 1;
                }
                number[r]
            })
            .collect();
        (shell, count)
    }

    /// Each shell of a closed body that faces the wrong way for how many other shells hold it,
    /// with its first triangle and that count, given each triangle's shell and how many there are.
    /// A shell inside an even number faces out; one enclosing no more than rounding faces neither
    /// way.
    fn turned_shells(&self, shell: &[usize], count: usize) -> Vec<(usize, usize, usize)> {
        let ShellVolumes {
            first,
            volumes,
            roundings,
        } = self.shell_volumes(shell, count);
        (0..count)
            .filter_map(|s| {
                let held = match count {
                    1 => 0,
                    _ => {
                        let p = self.points[self.triangles[first[s]][0] as usize];
                        let others = |t: usize| (shell[t] != s).then_some(shell[t]);
                        match self.crossings(&p, others) {
                            Some(w) => w.values().filter(|&&w| w != 0).count(),
                            None => self
                                .solid_angles(&p, others, count)
                                .iter()
                                .filter(|w| w.abs() > 0.5)
                                .count(),
                        }
                    }
                };
                let wrong = match held % 2 {
                    0 => volumes[s] < -roundings[s],
                    _ => volumes[s] > roundings[s],
                };
                wrong.then_some((s, first[s], held))
            })
            .collect()
    }

    /// Each shell's first triangle, the volume it encloses and that volume's rounding, given each
    /// triangle's shell and how many there are. A shell's triangles are taken about the first
    /// corner of its first triangle, so that each term is of the shell's own size.
    fn shell_volumes(&self, shell: &[usize], count: usize) -> ShellVolumes {
        let mut found = ShellVolumes {
            first: vec![usize::MAX; count],
            volumes: vec![0.; count],
            roundings: vec![0.; count],
        };
        let mut about = vec![Point3::ZERO; count];
        let mut terms = vec![0; count];
        let mut reach = vec![0_f64; count];
        for (t, &s) in shell.iter().enumerate() {
            let triangle = self.triangle(t);
            if found.first[s] == usize::MAX {
                found.first[s] = t;
                about[s] = triangle[0];
            }
            let [a, b, c] = triangle.map(|p| p - about[s]);
            found.volumes[s] += a.dot(b.cross(c)) / 6.;
            terms[s] += 1;
            reach[s] = [a, b, c]
                .map(Vector3::length)
                .into_iter()
                .fold(reach[s], f64::max);
        }
        // Each term is a sixth of at most the cube of the reach of the shell's points from the
        // corner it is taken about.
        found.roundings = terms
            .into_iter()
            .zip(reach)
            .map(|(terms, reach)| golf_spaces::rounding::over(terms, reach.powi(3) / 6.))
            .collect();
        found
    }

    /// The first shell of a closed body of more than one shell that faces the wrong way for its
    /// nesting. A body of one shell is inside out where its volume is below zero.
    pub(crate) fn turned_shell(&self) -> Option<FacetIssue> {
        let (shell, count) = self.shells();
        if count < 2 {
            return None;
        }
        let (_, triangle, held) = *self.turned_shells(&shell, count).first()?;
        Some(FacetIssue::Turned { triangle, held })
    }

    /// What makes the body a wrong Boolean operand apart from being open: the triangles that
    /// cross, in order, or where none do and the body is closed, the shells that face the wrong
    /// way. Found once, when first asked.
    pub fn issues(&self) -> &[FacetIssue] {
        self.issues.get_or_init(|| self.find_issues())
    }

    pub(crate) fn coordinate_rounding_depth(&self) -> f64 {
        /// Rounding allowance for plane depths computed from body coordinates, in machine epsilons.
        const COORDINATE_ROUNDING_ULPS: f64 = 64.;
        let size = self
            .points
            .iter()
            .map(|p| p.abs().max_element())
            .fold(1., f64::max);
        COORDINATE_ROUNDING_ULPS * f64::EPSILON * size
    }

    fn find_issues(&self) -> Vec<FacetIssue> {
        let boxes = (0..self.triangles.len())
            .map(|t| Aabb::around(self.triangle(t).into_iter()))
            .collect::<Vec<_>>();
        let near = self.coordinate_rounding_depth();
        let mut crossing = Vec::new();
        self.tree().pairs(&boxes, |t, u| {
            if t >= u {
                return;
            }
            let (a, b) = (self.triangles[t], self.triangles[u]);
            let mut shared = (0..3)
                .flat_map(|i| (0..3).map(move |j| (i, j)))
                .filter(|&(i, j)| a[i] == b[j]);
            let shared = match (shared.next(), shared.next()) {
                (None, _) => None,
                (Some(one), None) => Some(one),
                (Some(_), Some(_)) => return,
            };
            if meet(&self.triangle(t), &self.triangle(u), shared, near) {
                crossing.push([t, u]);
            }
        });
        crossing.sort_unstable();
        if !crossing.is_empty() || !self.is_closed() {
            return crossing
                .into_iter()
                .map(|triangles| FacetIssue::Crossing { triangles })
                .collect();
        }
        let (shell, count) = self.shells();
        self.turned_shells(&shell, count)
            .into_iter()
            .map(|(_, triangle, held)| FacetIssue::Turned { triangle, held })
            .collect()
    }

    /// Whether `p` is inside a closed body.
    pub fn contains(&self, p: &Point3) -> bool {
        self.winding(p) > 0.5
    }

    /// The distance between the bodies' triangles: zero where they touch or cross, and infinite
    /// where either has none.
    pub fn distance(&self, other: &FacetBody) -> f64 {
        self.nearest(other).map_or(f64::INFINITY, |n| n.distance)
    }

    /// The nearest triangles of the two bodies, this body's first, and their nearest points: a
    /// point where they cross if any do. `None` where either has no triangles.
    pub fn nearest(&self, other: &FacetBody) -> Option<Near> {
        let best = Cell::new(None::<Near>);
        let reach = || best.get().map_or(f64::INFINITY, |n| n.distance);
        for t in 0..self.triangles.len() {
            let mine = self.triangle(t);
            let around = Aabb::around(mine.into_iter());
            let touching = other.tree().find(
                |b| box_gap(&around, b) < reach(),
                |u| {
                    let near = Near::of([t, u], triangle_closest(&mine, &other.triangle(u)));
                    if near.distance < reach() {
                        best.set(Some(near));
                    }
                    near.distance == 0.
                },
            );
            if touching.is_some() {
                break;
            }
        }
        best.get()
    }

    /// Each pair of triangles, one of this body and one of `other`, within `within` of each other,
    /// in order of this body's triangle and then the other's.
    pub fn near(&self, other: &FacetBody, within: f64) -> Vec<Near> {
        let mut found = Vec::new();
        for t in 0..self.triangles.len() {
            let mine = self.triangle(t);
            let around = Aabb::around(mine.into_iter());
            let start = found.len();
            other.tree().visit(
                |b| box_gap(&around, b) <= within,
                |u| {
                    let near = Near::of([t, u], triangle_closest(&mine, &other.triangle(u)));
                    if near.distance <= within {
                        found.push(near);
                    }
                },
            );
            found[start..].sort_unstable_by_key(|n| n.triangles[1]);
        }
        found
    }
}

/// Each shell's first triangle, the volume it encloses, and how far from its exact value rounding
/// may take that volume, by shell.
struct ShellVolumes {
    first: Vec<usize>,
    volumes: Vec<f64>,
    roundings: Vec<f64>,
}

/// A triangle of each of two bodies, their nearest points, and the distance between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near {
    /// The triangles' indices: the first in the body the method is called on, the second in the
    /// other body.
    pub triangles: [usize; 2],
    /// The nearest points of the two triangles, in the same order. They are one point where the
    /// triangles cross.
    pub points: [Point3; 2],
    /// The distance between the points, in the points' unit; zero where the triangles touch or
    /// cross.
    pub distance: f64,
}

impl Near {
    fn of(triangles: [usize; 2], points: [Point3; 2]) -> Self {
        Self {
            triangles,
            points,
            distance: (points[1] - points[0]).length(),
        }
    }
}

/// The distance between two boxes: zero where they overlap.
fn box_gap(a: &Aabb<Vector3>, b: &Aabb<Vector3>) -> f64 {
    Vector3::from_fn(|i| (a.min[i] - b.max[i]).max(b.min[i] - a.max[i]).max(0.)).length()
}

/// The directions a ray is tried along, in order. None lies along an axis or a diagonal, which
/// meshes of boxes and turned parts favour.
const RAYS: [[f64; 3]; 6] = [
    [0.577, 0.613, 0.539],
    [-0.383, 0.709, 0.593],
    [0.831, -0.261, 0.492],
    [0.197, 0.343, -0.918],
    [-0.703, -0.557, 0.441],
    [0.262, -0.864, -0.429],
];
/// How near an edge or a plane, relative to the body's size, a ray's crossing is unclear, and how
/// near triangles are to be in one plane or to touch.
const GRAZING: f64 = 1e-12;

/// Where a ray meets a triangle.
enum Crossing {
    Miss,
    /// Through its inside: 1 going out of its outward side, -1 going in.
    Through(i64),
    /// At an edge or corner, along its plane, or at the ray's start.
    Unclear,
}

/// Whether the ray from `p` along `d` meets the box.
fn ray_meets(b: &Aabb<Vector3>, p: &Point3, d: &Vector3) -> bool {
    let (mut lo, mut hi) = (0f64, f64::INFINITY);
    for k in 0..3 {
        if d[k] == 0. {
            if p[k] < b.min[k] || p[k] > b.max[k] {
                return false;
            }
            continue;
        }
        let (s, t) = ((b.min[k] - p[k]) / d[k], (b.max[k] - p[k]) / d[k]);
        lo = lo.max(s.min(t));
        hi = hi.min(s.max(t));
    }
    lo <= hi
}

/// Where the ray from `p` along unit `d` meets the triangle, `near` deciding what is unclear.
fn crossing(p: &Point3, d: &Vector3, [a, b, c]: &Triangle, near: f64) -> Crossing {
    let (e1, e2) = (b - a, c - a);
    let normal = e1.cross(e2);
    let area = normal.length();
    if area <= f64::MIN_POSITIVE {
        return Crossing::Miss;
    }
    let along = d.dot(normal) / area;
    let off = (p - a).dot(normal) / area;
    if along.abs() <= GRAZING {
        return match off.abs() <= near {
            true => Crossing::Unclear,
            false => Crossing::Miss,
        };
    }
    let t = -off / along;
    if t < -near {
        return Crossing::Miss;
    }
    if t <= near {
        return Crossing::Unclear;
    }
    // How far inside each edge the crossing is, as lengths.
    let q = p + d * t;
    let inside = [(a, b), (b, c), (c, a)].map(|(u, v)| {
        let edge = v - u;
        normal.cross(edge).dot(q - u) / (area * edge.length())
    });
    if inside.iter().any(|&x| x < -near) {
        return Crossing::Miss;
    }
    if inside.iter().any(|&x| x <= near) {
        return Crossing::Unclear;
    }
    Crossing::Through(if along > 0. { 1 } else { -1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_translated_tetrahedron_contains_its_centre_at_both_sizes() {
        let origin = Point3::new(2_f64.powi(40), 0., 0.);
        for side in [0.25, 16.] {
            let points = vec![
                origin,
                origin + Vector3::X * side,
                origin + Vector3::Y * side,
                origin + Vector3::Z * side,
            ];
            let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
            let body = FacetBody::new(points, triangles).expect("all four corners are finite");
            assert!(
                body.contains(&(origin + Vector3::splat(side / 4.))),
                "side {side}"
            );
        }
    }
}
