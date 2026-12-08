/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Refining for how far a mesh strays from the shape it follows: the sag of each chord.

use core::cell::Cell;
use core::cell::RefCell;
use core::ops::RangeInclusive;
use std::collections::HashMap;

use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Toleranced;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::mesh::plan::Density;
use crate::mesh::plan::DensityError;
use crate::mesh::plan::Plan;
use crate::mesh::predicates::incircle;
use crate::mesh::refine::FlipRule;
use crate::mesh::refine::RefineRule;
use crate::mesh::tri_mesh::EdgeId;
use crate::mesh::tri_mesh::TriMesh;
use crate::mesh::tri_mesh::VertexId;

/// How closely a mesh must follow the shape: `golf_spaces`' tolerance, shared with the curves and
/// surfaces that plan their own points.
pub type Tolerance = golf_spaces::MeshTolerance;

/// How far over `tolerance` a chord of `length`, straying `sag` and turning `angle`, is: above 1
/// where it is over. A chord no longer than the chord tolerance is not held to the angle: across a
/// crease inside a surface no chord, however short, is.
fn excess(tolerance: &Tolerance, length: f64, sag: f64, angle: Option<f64>) -> f64 {
    let mut excess = 0f64;
    if tolerance.chord > 0. {
        excess = excess.max(sag / tolerance.chord);
    }
    let short = tolerance.chord > 0. && length <= tolerance.chord;
    if let (Some(angle), true, false) = (angle, tolerance.angle > 0., short) {
        excess = excess.max(angle / tolerance.angle);
    }
    if tolerance.max_length > 0. {
        excess = excess.max(length / tolerance.max_length);
    }
    excess
}

/// A surface, as a map from a domain's parameters to space, with what it knows of its own
/// curvature. The defaults are for surfaces that know nothing of it. Its parameters should be
/// lengths on the surface: the mesher samples chords and judges the shape of triangles in them.
pub trait SurfaceMap {
    /// The point of the surface at `uv`.
    fn point(&self, uv: Point2) -> Point3;

    /// The unit normal, or `None` where the surface has none, as at a pole.
    fn normal(&self, uv: Point2) -> Option<Vector3>;

    /// The period of each parameter, where it has one.
    fn periods(&self) -> [Option<f64>; 2] {
        [None, None]
    }

    /// Bounds on the lengths of the second derivatives `S_uu`, `S_uv` and `S_vv` over the box from
    /// `lo` to `hi`, where the surface knows them.
    fn second_bounds(&self, _lo: Point2, _hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        None
    }

    /// Whether [`Self::second_bounds`] costs many evaluations, so that the mesher keeps them over
    /// cells of the parameters rather than asking for each box.
    fn costly_bounds(&self) -> bool {
        false
    }
}

/// A curve, as a map from a parameter to space, that plans its own mesh points.
pub trait CurveMap {
    /// The point of the curve at `t`.
    fn point(&self, t: f64) -> Point3;

    /// The parameters of the points over `from..to` the tolerance needs, both ends included. By
    /// default, [`sampled_plan`].
    fn plan(&self, from: f64, to: f64, tolerance: &Tolerance) -> Toleranced<Vec<f64>> {
        sampled_plan(self, from, to, tolerance)
    }
}

/// The parameters of the points of `curve` over `from..to` the tolerance needs, both ends
/// included, from samples of the curve, as [`curve_plan`] gives them. An empty range gives its two
/// ends with no error, and a curve that is not finite on the range its two ends with an infinite
/// error.
pub fn sampled_plan<C: CurveMap + ?Sized>(
    curve: &C,
    from: f64,
    to: f64,
    tolerance: &Tolerance,
) -> Toleranced<Vec<f64>> {
    if from == to {
        return Toleranced::new(vec![from, to], Error::ZERO);
    }
    let range = (from.min(to), from.max(to));
    let mut plan = curve_plan(&Sampled(|t| curve.point(t)), range, false, tolerance)
        .unwrap_or_else(|_| {
            Toleranced::new(vec![range.0, range.1], Error::estimated(f64::INFINITY))
        });
    if to < from {
        plan.value.reverse();
    }
    plan
}

impl<M: SurfaceMap + ?Sized> SurfaceMap for &M {
    fn point(&self, uv: Point2) -> Point3 {
        (**self).point(uv)
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        (**self).normal(uv)
    }

    fn periods(&self) -> [Option<f64>; 2] {
        (**self).periods()
    }

    fn second_bounds(&self, lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        (**self).second_bounds(lo, hi)
    }

    fn costly_bounds(&self) -> bool {
        (**self).costly_bounds()
    }
}

impl<C: CurveMap + ?Sized> CurveMap for &C {
    fn point(&self, t: f64) -> Point3 {
        (**self).point(t)
    }

    fn plan(&self, from: f64, to: f64, tolerance: &Tolerance) -> Toleranced<Vec<f64>> {
        (**self).plan(from, to, tolerance)
    }
}

impl<M: SurfaceMap + ?Sized> SurfaceMap for Box<M> {
    fn point(&self, uv: Point2) -> Point3 {
        (**self).point(uv)
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        (**self).normal(uv)
    }

    fn periods(&self) -> [Option<f64>; 2] {
        (**self).periods()
    }

    fn second_bounds(&self, lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        (**self).second_bounds(lo, hi)
    }

    fn costly_bounds(&self) -> bool {
        (**self).costly_bounds()
    }
}

impl<C: CurveMap + ?Sized> CurveMap for Box<C> {
    fn point(&self, t: f64) -> Point3 {
        (**self).point(t)
    }

    fn plan(&self, from: f64, to: f64, tolerance: &Tolerance) -> Toleranced<Vec<f64>> {
        (**self).plan(from, to, tolerance)
    }
}

/// A curve given only as a function of its parameter, planned from samples.
struct Sampled<F>(F);

impl<F: Fn(f64) -> Point3> CurveMap for Sampled<F> {
    fn point(&self, t: f64) -> Point3 {
        (self.0)(t)
    }
}

/// The distance from `p` to the segment from `a` to `b`.
pub fn distance_to_segment(p: Point3, a: Point3, b: Point3) -> f64 {
    let ab = b - a;
    let length = ab.length_squared();
    let s = match length > 0. {
        true => ((p - a).dot(ab) / length).clamp(0., 1.),
        false => 0.,
    };
    (p - (a + ab * s)).length()
}

/// Parameters between sag samples along a long edge, in chord tolerances.
const SAMPLE_SPACING: f64 = 16.;

/// The smallest cell, in parameters, whose second-derivative bounds are kept.
const SMALLEST_CELL: f64 = 1e-12;

/// Second-derivative bounds kept over cells of the parameters: by the exponent of each axis's
/// power-of-two cell size and the cell's index along it.
type Cells = HashMap<[i64; 4], Option<Toleranced<[f64; 3]>>>;

/// The most sag samples along one edge.
const MAX_SAMPLES: usize = 256;

/// One chord of the surface: its middle in parameters, and how far it strays from the surface.
#[derive(Clone, Copy, Debug)]
struct Chord {
    /// Its ends, and the bits of their parameters, which fix the rest.
    ends: [VertexId; 2],
    points: [[u64; 2]; 2],
    middle: Point2,
    /// The most the surface strays from the chord, sampled along it in parameters.
    sag: f64,
    /// The most of a third of a period the edge spans along any periodic parameter.
    span: f64,
}

/// The parameters an edge between `pa` and `pb` may span along a periodic axis, as a part of the
/// period; more is split whatever its sag.
const MAX_SPAN: f64 = 1. / 3.;

fn span(domain: &crate::mesh::Domain, pa: Point2, pb: Point2) -> f64 {
    (0..2)
        .filter_map(|i| {
            domain
                .period(i)
                .map(|p| (pb[i] - pa[i]).abs() / (p * MAX_SPAN))
        })
        .fold(0., f64::max)
}

/// A point of the surface as the rule judges it: its parameters, its place in space and the
/// surface's normal there, where it has one.
#[derive(Clone, Copy, Debug)]
struct Site {
    uv: Point2,
    point: Point3,
    normal: Option<Vector3>,
}

/// What splitting an inside side would do, as [`Sag::split_effect`] predicts it: each part's most
/// excess over the tolerance, measured as [`RefineRule::priority`] measures it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::mesh) struct SplitEffect {
    /// The side's own.
    pub side: f64,
    /// The two halves of the side.
    pub halves: f64,
    /// The two triangles beside the side, and the four round the new point; `None` where the side
    /// is over the tolerance.
    pub triangles: Option<[f64; 2]>,
    /// Whether a triangle round the new point faces against the surface where neither triangle it
    /// replaces does.
    pub turns_over: bool,
}

/// The most of its excess the side, or where the side is within the tolerance the triangles beside
/// it, may keep for a split to help.
// Halving a side halves its length and the turn between its ends' normals, and quarters its sag.
const HELPS: f64 = 0.9;

impl SplitEffect {
    pub(in crate::mesh) fn helps(&self) -> bool {
        let better = match self.triangles {
            None => self.halves <= HELPS * self.side,
            Some([before, after]) => after <= HELPS * before,
        };
        better && !self.turns_over
    }
}

/// How flat a triangle in space, as twice its area against its longest side squared, is too flat to
/// have a facet normal.
const FLAT_FACET: f64 = 1e-3;

/// Splits the edges whose chords stray from the surface by more than the tolerance, at their
/// middle in parameters. Of each quad's two diagonals it first keeps the one whose flatter
/// triangle is less flat, where either diagonal has a sliver; then the one within the length limit
/// where only one is, else the one that strays less. Where both stray alike, as on a plane, or
/// both are over the tolerance, it keeps the Delaunay one. Beside a triangle with two sides along
/// constraints whose facet turns past the angle, it keeps the diagonal whose facets turn less.
/// Over all of these, it keeps a diagonal with no corner across it near its middle where the other
/// has one.
/// Constraint edges are left alone.
#[derive(Clone, Debug)]
pub struct Sag<M> {
    /// The surface the mesh lies on.
    pub map: M,
    /// How closely the mesh must follow the surface.
    pub tolerance: Tolerance,
    points: Vec<Option<Point3>>,
    /// Each vertex's surface normal, where there is one.
    normals: Vec<Option<Option<Vector3>>>,
    chords: Vec<Option<Chord>>,
    /// Bounds kept for a surface whose bounds are costly.
    cells: RefCell<Cells>,
    /// Whether every side and triangle within the tolerance was found to be so by a proven bound,
    /// rather than by samples or an estimated one.
    pub proven: Cell<bool>,
}

impl<M: SurfaceMap> Sag<M> {
    /// The rule for a mesh on `map` within `tolerance`, with nothing yet worked out.
    pub fn new(map: M, tolerance: Tolerance) -> Self {
        Self {
            map,
            tolerance,
            points: Vec::new(),
            normals: Vec::new(),
            chords: Vec::new(),
            cells: RefCell::default(),
            proven: Cell::new(true),
        }
    }

    /// Bounds on the second derivatives over the box from `lo` to `hi`: the surface's own, or for
    /// a surface whose bounds are costly, the largest over the cells covering the box. Each cell is
    /// at least as large as the box along each axis, so at most four cover it, and each is
    /// computed once.
    pub fn second_bounds(&self, lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        if !self.map.costly_bounds() {
            return self.map.second_bounds(lo, hi);
        }
        let exponent = [0, 1].map(|i| real::log2((hi[i] - lo[i]).max(SMALLEST_CELL)).ceil());
        let size = exponent.map(real::exp2);
        let first = [0, 1].map(|i| (lo[i] / size[i]).floor() as i64);
        let last = [0, 1].map(|i| (hi[i] / size[i]).floor() as i64);
        let mut cells = self.cells.borrow_mut();
        let mut found: Option<Toleranced<[f64; 3]>> = None;
        for i in first[0]..=last[0] {
            for j in first[1]..=last[1] {
                let key = [exponent[0] as i64, i, exponent[1] as i64, j];
                let cell = cells
                    .entry(key)
                    .or_insert_with(|| {
                        let at =
                            |i: i64, j: i64| Point2::new(i as f64 * size[0], j as f64 * size[1]);
                        self.map.second_bounds(at(i, j), at(i + 1, j + 1))
                    })
                    .clone()?;
                found = Some(match found {
                    None => cell,
                    Some(f) => Toleranced::new(
                        [0, 1, 2].map(|k| f.value[k].max(cell.value[k])),
                        f.error.max(cell.error),
                    ),
                });
            }
        }
        found
    }

    /// The vertex on the surface.
    pub fn point<V, E>(&mut self, mesh: &TriMesh<V, E>, v: VertexId) -> Point3 {
        if self.points.len() <= v.index() {
            self.points.resize(v.index() + 1, None);
        }
        if let Some(p) = self.points[v.index()] {
            return p;
        }
        let p = self.map.point(mesh.position(v));
        self.points[v.index()] = Some(p);
        p
    }

    fn chord<V, E>(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> Chord {
        if self.chords.len() <= e.index() {
            self.chords.resize(e.index() + 1, None);
        }
        // A flip or a split moves the ends of the edge it changes only, and may turn its sides.
        let ends = mesh.edge_ends(e);
        let [pa, pb] = mesh.edge_points(e);
        let points = [pa, pb].map(|p| [p.x.to_bits(), p.y.to_bits()]);
        if let Some(chord) = self.chords[e.index()].filter(|c| c.ends == ends && c.points == points)
        {
            return chord;
        }
        let [a, b] = ends;
        let (qa, qb) = (self.point(mesh, a), self.point(mesh, b));
        let chord = Chord {
            ends,
            points,
            middle: (pa + pb) / 2.,
            sag: self.sag(pa, pb, qa, qb),
            span: span(mesh.domain(), pa, pb),
        };
        self.chords[e.index()] = Some(chord);
        chord
    }

    /// The most the surface strays from the chord from `qa` to `qb`, sampled along the parameters
    /// from `pa` to `pb`: at a quarter, a half and three quarters, and on a long edge at least
    /// every [`SAMPLE_SPACING`] chord tolerances of parameter length, always including the middle.
    fn sag(&self, pa: Point2, pb: Point2, qa: Point3, qb: Point3) -> f64 {
        if let Some((bound, proven)) = self
            .edge_bound(pa, pb)
            .filter(|&(b, _)| b <= self.tolerance.chord)
        {
            self.proven.set(self.proven.get() && proven);
            return bound;
        }
        let length = (pb - pa).length();
        let spacing = SAMPLE_SPACING * self.tolerance.chord;
        // Even, so that the middle, where a chord of a smooth surface strays furthest, is sampled.
        let n = match spacing > 0. {
            true => ((length / spacing).ceil() as usize)
                .clamp(4, MAX_SAMPLES)
                .next_multiple_of(2),
            false => 4,
        };
        let sampled = (1..n)
            .map(|k| k as f64 / n as f64)
            .map(|s| distance_to_segment(self.map.point(pa + (pb - pa) * s), qa, qb))
            .fold(0., f64::max);
        if sampled <= self.tolerance.chord {
            self.proven.set(false);
        }
        sampled
    }

    /// Bounds on the second derivatives over the box, each raised by the bounds' own error, and
    /// whether they are proven.
    fn widest_bounds(&self, lo: Point2, hi: Point2) -> Option<([f64; 3], bool)> {
        let bounds = self.second_bounds(lo, hi)?;
        Some((
            bounds.value.map(|m| m + bounds.error.bound()),
            bounds.error.is_proven(),
        ))
    }

    /// The most the surface can stray from the chord from `pa` to `pb`, by ½·M·R² with R half the
    /// chord and M the bound on the second derivative along it, and whether that is proven.
    fn edge_bound(&self, pa: Point2, pb: Point2) -> Option<(f64, bool)> {
        let ([uu, uv, vv], proven) = self.widest_bounds(pa.min(pb), pa.max(pb))?;
        let d = pb - pa;
        let along = uu * d.x * d.x + 2. * uv * (d.x * d.y).abs() + vv * d.y * d.y;
        Some((along / 8., proven))
    }

    /// The most the surface strays from the facet of the triangle on vertices `corners`: by
    /// ½·M·R² with R the radius of the smallest circle round it in parameters where that is within
    /// the tolerance, else the larger of its distance at the centroid and the peak of the
    /// quadratic through the corners and the sides' middles. Zero for a triangle too flat in space
    /// to have a facet normal.
    fn facet_sag<V, E>(
        &mut self,
        mesh: &TriMesh<V, E>,
        corners: [VertexId; 3],
        uv: [Point2; 3],
    ) -> f64 {
        let points = corners.map(|v| self.point(mesh, v));
        self.facet_sag_at(uv, points)
    }

    /// [`Self::facet_sag`] of the triangle with corners at parameters `uv` and points `points`.
    fn facet_sag_at(&self, uv: [Point2; 3], points: [Point3; 3]) -> f64 {
        let [a, b, c] = uv;
        let sides = [(b - a).length(), (c - b).length(), (a - c).length()];
        let area = (b - a).perp_dot(c - a).abs() / 2.;
        if area > 0. {
            // Half the longest side where the triangle is not acute, else its circumradius.
            let squares = sides.map(|s| s * s);
            let longest = squares.iter().copied().fold(0., f64::max);
            let radius = match 2. * longest >= squares.iter().sum::<f64>() {
                true => longest.sqrt() / 2.,
                false => sides[0] * sides[1] * sides[2] / (4. * area),
            };
            let bound = self
                .widest_bounds(a.min(b).min(c), a.max(b).max(c))
                .map(|([uu, uv, vv], proven)| (0.5 * (uu.max(vv) + uv) * radius * radius, proven));
            if let Some((bound, proven)) = bound.filter(|&(b, _)| b <= self.tolerance.chord) {
                self.proven.set(self.proven.get() && proven);
                return bound;
            }
        }
        let [qa, qb, qc] = points;
        let (ab, ac) = (qb - qa, qc - qa);
        let flat = rounding::of_triangle(points);
        let cross = ab.cross(ac);
        let Some(normal) = cross.try_normalize_over(f64::MIN_POSITIVE) else {
            return 0.;
        };
        // A normal within rounding of zero is still sampled along, but proves nothing.
        if cross.length() <= flat {
            self.proven.set(false);
        }
        let off = |p: Point2| (self.map.point(p) - qa).dot(normal);
        let middle = |p: Point2, q: Point2| (p + q) / 2.;
        let centroid = (a + b + c) / 3.;
        let sides = [off(middle(a, b)), off(middle(b, c)), off(middle(c, a))];
        let sampled = off(centroid).abs().max(quadratic_peak(sides));
        if sampled <= self.tolerance.chord {
            self.proven.set(false);
        }
        sampled
    }

    /// The chord's sag, length and the angle its ends' normals make.
    pub fn measure<V, E>(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> (f64, f64, Option<f64>) {
        let chord = self.chord(mesh, e);
        let [a, b] = mesh.edge_ends(e);
        let length = (self.point(mesh, b) - self.point(mesh, a)).length();
        let angle = self
            .normal(mesh, a)
            .zip(self.normal(mesh, b))
            .map(|(na, nb)| na.angle(nb));
        (chord.sag, length, angle)
    }

    /// How far over the angle the surface's normal turns between the ends of the edge's chord, as
    /// [`Self::excess`] holds an inside side to it: 0 for a chord no longer than the chord
    /// tolerance.
    pub fn turn_excess<V, E>(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> f64 {
        let (_, length, angle) = self.measure(mesh, e);
        let turn_only = Tolerance {
            chord: self.tolerance.chord,
            angle: self.tolerance.angle,
            max_length: 0.,
        };
        // The sag is the chord tolerance's alone, so it adds nothing over 1.
        excess(&turn_only, length, 0., angle)
    }

    /// How far over the tolerance the edge's chord is: above 1 where it is over.
    pub fn excess<V, E>(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> f64 {
        let (sag, length, angle) = self.measure(mesh, e);
        let span = self.chord(mesh, e).span;
        excess(&self.tolerance, length, sag, angle).max(span)
    }

    /// What splitting inside side `e` at `at`, in parameters unwrapped next to its start, would do;
    /// `None` for a side with a triangle on one side only.
    pub(in crate::mesh) fn split_effect<V, E>(
        &mut self,
        mesh: &TriMesh<V, E>,
        e: EdgeId,
        at: Point2,
    ) -> Option<SplitEffect> {
        let quad = mesh.quad(e)?;
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| Site {
            uv: quad.points[i],
            point: self.point(mesh, quad.vertices[i]),
            normal: self.normal(mesh, quad.vertices[i]),
        });
        let m = Site {
            uv: at,
            point: self.map.point(at),
            normal: self.map.normal(at),
        };
        // A prediction proves nothing of the mesh.
        let proven = self.proven.get();
        let domain = mesh.domain();
        let replaced = [[a, b, c], [b, a, d]];
        let made = [[a, m, c], [m, b, c], [b, m, d], [m, a, d]];
        let side = self.side_excess(domain, a, b);
        let most = |triangles: &[[Site; 3]]| {
            triangles
                .iter()
                .map(|&t| self.facet_excess(t))
                .fold(0., f64::max)
        };
        let effect = SplitEffect {
            side,
            halves: [a, b]
                .iter()
                .map(|&s| self.side_excess(domain, m, s))
                .fold(0., f64::max),
            triangles: (side <= 1.).then(|| [most(&replaced), most(&made)]),
            turns_over: !replaced.iter().any(|&t| faces_against(t))
                && made.iter().any(|&t| faces_against(t)),
        };
        self.proven.set(proven);
        Some(effect)
    }

    /// How far over the tolerance a side between `a` and `b` is, as [`Self::excess`] finds it.
    fn side_excess(&self, domain: &crate::mesh::Domain, a: Site, b: Site) -> f64 {
        let sag = self.sag(a.uv, b.uv, a.point, b.point);
        let angle = a.normal.zip(b.normal).map(|(na, nb)| na.angle(nb));
        let length = (b.point - a.point).length();
        excess(&self.tolerance, length, sag, angle).max(span(domain, a.uv, b.uv))
    }

    /// How far over the tolerance the facet of a triangle on `corners` strays from the surface or
    /// turns from its normal.
    fn facet_excess(&self, corners: [Site; 3]) -> f64 {
        let points = corners.map(|s| s.point);
        let mut excess = 0f64;
        if self.tolerance.angle > 0. {
            let turn = self.facet_turn_at(points, corners.map(|s| s.normal));
            excess = excess.max(turn / self.tolerance.angle);
        }
        if self.tolerance.chord > 0. {
            let sag = self.facet_sag_at(corners.map(|s| s.uv), points);
            excess = excess.max(sag / self.tolerance.chord);
        }
        excess
    }

    fn normal<V, E>(&mut self, mesh: &TriMesh<V, E>, v: VertexId) -> Option<Vector3> {
        if self.normals.len() <= v.index() {
            self.normals.resize(v.index() + 1, None);
        }
        if let Some(n) = self.normals[v.index()] {
            return n;
        }
        let n = self.map.normal(mesh.position(v));
        self.normals[v.index()] = Some(n);
        n
    }

    /// The most the facet of the triangle on vertices `corners` turns from the surface's normal at
    /// a corner, in radians. Zero for a triangle too flat in space to have a facet normal, or no
    /// longer than the chord tolerance.
    fn facet_turn<V, E>(&mut self, mesh: &TriMesh<V, E>, corners: [VertexId; 3]) -> f64 {
        let points = corners.map(|v| self.point(mesh, v));
        let normals = corners.map(|v| self.normal(mesh, v));
        self.facet_turn_at(points, normals)
    }

    /// [`Self::facet_turn`] of the triangle on `points`, with the surface's `normals` there.
    fn facet_turn_at(&self, points: [Point3; 3], normals: [Option<Vector3>; 3]) -> f64 {
        let Some(facet) = self.turning_facet(points) else {
            return 0.;
        };
        normals
            .iter()
            .flatten()
            .map(|n| facet.angle(*n))
            .fold(0., f64::max)
    }

    /// The cosine of [`Self::facet_turn`]: 1 where the triangle has no facet normal to turn.
    fn facet_cos<V, E>(&mut self, mesh: &TriMesh<V, E>, corners: [VertexId; 3]) -> f64 {
        let points = corners.map(|v| self.point(mesh, v));
        let Some(facet) = self.turning_facet(points) else {
            return 1.;
        };
        corners
            .iter()
            .filter_map(|&v| self.normal(mesh, v))
            .map(|n| facet.dot(n) / (facet.length() * n.length()))
            .fold(1., f64::min)
    }

    /// Whether [`Self::facet_turn`] is over the angle tolerance, found by comparing cosines.
    fn turns_too_far<V, E>(&mut self, mesh: &TriMesh<V, E>, corners: [VertexId; 3]) -> bool {
        self.facet_cos(mesh, corners) < real::cos(self.tolerance.angle)
    }

    /// The cross product of the sides of the triangle on `points`, where it is long enough to turn
    /// from the surface: `None` for a triangle too flat in space to have a facet normal, or no
    /// longer than the chord tolerance.
    fn turning_facet(&self, points: [Point3; 3]) -> Option<Vector3> {
        let (facet, longest) = facet(points)?;
        let small = self.tolerance.chord > 0. && longest <= self.tolerance.chord.powi(2);
        (!small).then_some(facet)
    }
}

impl<V, E, M: SurfaceMap> FlipRule<V, E> for Sag<M> {
    fn should_flip(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> bool {
        let Some(quad) = mesh.quad(e) else {
            return false;
        };
        let [a, b, c, d] = quad.vertices;
        let [pa, pb, pc, pd] = quad.points;
        // Away from a triangle so flat that its edges cannot be split, whatever the sags, and never
        // to a flatter one: in a face narrower than a millionth of its triangles' length, both
        // diagonals' triangles can be that flat.
        let now = flatness(pa, pb, pc).min(flatness(pb, pa, pd));
        let then = flatness(pc, pa, pd).min(flatness(pd, pb, pc));
        if now.min(then) <= SLIVER {
            return then > now;
        }
        // Away from a diagonal whose split at its middle would put a point next to a corner across
        // it, whatever the sags.
        let now_near = corner_near_middle(pa, pb, pc) || corner_near_middle(pa, pb, pd);
        let then_near = corner_near_middle(pc, pd, pa) || corner_near_middle(pc, pd, pb);
        if now_near != then_near {
            return now_near;
        }
        // Away from a triangle with two sides along constraints whose facet turns past the angle,
        // as one on three points of a curve round the surface, towards the diagonal whose facets
        // turn less. Both diagonals' triangles are asked, so that each diagonal gives the same
        // answer.
        if self.tolerance.angle > 0. {
            let (left, right) = mesh.edge_triangles(e);
            let along = [Some(left), right]
                .into_iter()
                .flatten()
                .flat_map(|t| mesh.triangle_edges(t))
                .filter(|&s| s != e && mesh.is_constraint(s))
                .map(|s| mesh.edge_ends(s))
                .collect::<Vec<_>>();
            let constraint =
                |p: VertexId, q: VertexId| along.contains(&[p, q]) || along.contains(&[q, p]);
            let turned = |rule: &mut Self, [p, q, r]: [VertexId; 3]| {
                let sides = [(p, q), (q, r), (r, p)];
                sides.iter().filter(|&&(x, y)| constraint(x, y)).count() == 2
                    && rule.turns_too_far(mesh, [p, q, r])
            };
            let (now, then) = ([[a, b, c], [b, a, d]], [[c, a, d], [d, b, c]]);
            if [now, then].concat().into_iter().any(|t| turned(self, t)) {
                let least = |rule: &mut Self, t: [[VertexId; 3]; 2]| {
                    rule.facet_cos(mesh, t[0]).min(rule.facet_cos(mesh, t[1]))
                };
                return least(self, then) > least(self, now);
            }
        }
        // Towards the diagonal whose facets follow the surface's normal within the angle.
        if self.tolerance.angle > 0. {
            let over = |rule: &mut Self, t: [[VertexId; 3]; 2]| {
                rule.turns_too_far(mesh, t[0]) || rule.turns_too_far(mesh, t[1])
            };
            let now = over(self, [[a, b, c], [b, a, d]]);
            let then = over(self, [[c, a, d], [d, b, c]]);
            if now != then {
                return now;
            }
        }
        let current = self.chord(mesh, e);
        let (qa, qb) = (self.point(mesh, a), self.point(mesh, b));
        let (qc, qd) = (self.point(mesh, c), self.point(mesh, d));
        let other_span = span(mesh.domain(), pc, pd);
        let other = self.sag(pc, pd, qc, qd);
        let chord = self.tolerance.chord;
        let max_length = self.tolerance.max_length;
        let too_long = |p: Point3, q: Point3| max_length > 0. && (q - p).length() > max_length;
        let (current_long, other_long) = (too_long(qa, qb), too_long(qc, qd));
        let over =
            |sag: f64, span: f64, long: bool| span > 1. || long || (chord > 0. && sag > chord);
        // Both diagonals are over the tolerance and will be split: keep the Delaunay one.
        let both_over =
            over(current.sag, current.span, current_long) && over(other, other_span, other_long);
        if !both_over && (current.span > 1. || other_span > 1.) {
            return other_span <= 1.;
        }
        // Towards the diagonal within the length, even where it strays more: keeping the longer
        // one leaves it to be split, and each split's new sides are kept long the same way.
        if !both_over && current_long != other_long {
            return current_long;
        }
        let current = current.sag;
        let alike = match chord > 0. {
            true => 1e-6 * chord,
            false => 1e-12 * (qc - qd).length(),
        };
        match both_over || (other - current).abs() <= alike {
            true => incircle(pa, pb, pc, pd) > 0.,
            false => other < current,
        }
    }
}

/// Whether the facet of a triangle on `corners`, run as the parameters run, faces against the
/// surface's normal at a corner.
fn faces_against(corners: [Site; 3]) -> bool {
    facet_against(
        corners.map(|s| s.point),
        corners.iter().filter_map(|s| s.normal),
    )
}

/// Whether the facet of the triangle on `points`, run as its corners run, faces against any of
/// `normals`. A triangle too flat in space faces neither way.
pub(in crate::mesh) fn facet_against(
    points: [Point3; 3],
    normals: impl IntoIterator<Item = Vector3>,
) -> bool {
    facet(points).is_some_and(|(facet, _)| normals.into_iter().any(|n| facet.dot(n) < 0.))
}

/// The cross product of the sides of the triangle on `points`, and its longest side squared;
/// `None` for a triangle too flat in space to have a facet normal.
fn facet(points: [Point3; 3]) -> Option<(Vector3, f64)> {
    let [a, b, c] = points;
    let facet = (b - a).cross(c - a);
    let longest = [(a, b), (b, c), (c, a)]
        .iter()
        .map(|(p, q)| (q - p).length_squared())
        .fold(0., f64::max);
    (facet.length() > FLAT_FACET * longest).then_some((facet, longest))
}

/// The most of `|q|` over a triangle, for the quadratic `q` that is zero at its corners and takes
/// the values `sides` at the middles of its sides from the first corner to the second, the second
/// to the third and the third to the first.
pub(in crate::mesh) fn quadratic_peak(sides: [f64; 3]) -> f64 {
    let [ab, bc, ca] = sides;
    // With barycentric x at the first corner and y at the second,
    // q = 4 (ab x y + bc y (1 - x - y) + ca x (1 - x - y)).
    let q = |x: f64, y: f64| 4. * (ab * x * y + bc * y * (1. - x - y) + ca * x * (1. - x - y));
    let along = ab - bc - ca;
    let det = 4. * ca * bc - along * along;
    let edges = sides.iter().map(|m| m.abs()).fold(0., f64::max);
    if det == 0. || !det.is_finite() {
        return edges;
    }
    // Where q's gradient is zero: -2 ca x + along y = -ca, along x - 2 bc y = -bc.
    let x = (2. * ca * bc + along * bc) / det;
    let y = (2. * ca * bc + along * ca) / det;
    match x >= 0. && y >= 0. && x + y <= 1. {
        true => edges.max(q(x, y).abs()),
        false => edges,
    }
}

/// Where along a side, as a share of its length from either end, a corner's foot is near the
/// side's middle.
const MIDDLE: RangeInclusive<f64> = 0.25..=0.75;

/// The most a corner near a side's middle is from the side, as a share of its length.
const NEAR_MIDDLE: f64 = 0.05;

/// Whether corner `c` is near the middle of side `ab`, in parameters.
fn corner_near_middle(a: Point2, b: Point2, c: Point2) -> bool {
    let side = b - a;
    let length_squared = side.length_squared();
    if length_squared == 0. {
        return false;
    }
    let along = (c - a).dot(side) / length_squared;
    let off = side.perp_dot(c - a).abs() / length_squared;
    MIDDLE.contains(&along) && off <= NEAR_MIDDLE
}

/// The [`flatness`] at or below which a triangle is a sliver, a corner all but on the opposite
/// side. Flipping to one would put a diagonal through a vertex.
const SLIVER: f64 = 1e-6;

/// Twice a triangle's area in parameters against its longest side squared; 0 for one with no
/// length.
fn flatness(a: Point2, b: Point2, c: Point2) -> f64 {
    let longest = [(a, b), (b, c), (c, a)]
        .iter()
        .map(|(p, q)| (q - p).length_squared())
        .fold(0., f64::max);
    match longest > 0. {
        true => (b - a).perp_dot(c - a).abs() / longest,
        false => 0.,
    }
}

impl<V: Default, E, M: SurfaceMap> RefineRule<V, E> for Sag<M> {
    /// A constraint edge is rated by its sag and by the facets beside it. Its length and the turn
    /// along it are the caller's.
    fn priority(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> Option<f64> {
        let mut excess = match mesh.is_constraint(e) {
            true if self.tolerance.chord > 0. => self.chord(mesh, e).sag / self.tolerance.chord,
            true => 0.,
            false => self.excess(mesh, e),
        };
        // A facet straying from the surface by more than the chord, or turning from its normal by
        // more than the angle, is split along its longest side in space; a constraint side is the
        // caller's to split.
        if self.tolerance.angle > 0. || self.tolerance.chord > 0. {
            let (left, right) = mesh.edge_triangles(e);
            for t in [Some(left), right].into_iter().flatten() {
                let corners = mesh.triangle(t);
                let points = corners.map(|v| self.point(mesh, v));
                let lengths = [0, 1, 2].map(|i| (points[(i + 1) % 3] - points[i]).length_squared());
                let longest = mesh
                    .triangle_edges(t)
                    .into_iter()
                    .zip(lengths)
                    .max_by(|&(x, a), &(y, b)| a.total_cmp(&b).then(y.cmp(&x)));
                if longest.map(|(s, _)| s) != Some(e) {
                    continue;
                }
                if self.tolerance.angle > 0. {
                    excess = excess.max(self.facet_turn(mesh, corners) / self.tolerance.angle);
                }
                if self.tolerance.chord > 0. {
                    let uv = mesh.triangle_points(t);
                    excess = excess.max(self.facet_sag(mesh, corners, uv) / self.tolerance.chord);
                }
            }
        }
        (excess > 1.).then_some(excess)
    }

    fn split_point(&mut self, mesh: &TriMesh<V, E>, e: EdgeId) -> (Point2, V) {
        let chord = self.chord(mesh, e);
        (chord.middle, V::default())
    }

    fn helps(&mut self, mesh: &TriMesh<V, E>, e: EdgeId, at: Point2) -> bool {
        self.split_effect(mesh, e, at)
            .is_none_or(|effect| effect.helps())
    }
}

/// How many times [`curve_plan`] splits the chords that still stray too far.
const PLAN_ROUNDS: usize = 6;

/// Where along a chord, as parts of its parameter range, [`curve_plan`] samples how far the curve
/// strays from it.
const PLAN_SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];

/// The samples of a curve over `range` the tolerance needs, with an estimated error: the most a
/// chord strays at its samples, or the chord tolerance where that is larger. On a `closed` curve
/// the range is the whole of it, with at least three chords. Fails for a range that does not
/// increase, or a curve that is not finite on it.
pub fn curve_plan<C: CurveMap>(
    curve: &C,
    range: (f64, f64),
    closed: bool,
    tolerance: &Tolerance,
) -> Result<Toleranced<Vec<f64>>, DensityError> {
    let density = curve_density(curve, range, tolerance)?;
    let mut params = Plan::new(density, closed).params().to_vec();
    let strays = |a: f64, b: f64| {
        let (pa, pb) = (curve.point(a), curve.point(b));
        PLAN_SAMPLES
            .iter()
            .map(|s| distance_to_segment(curve.point(a + (b - a) * s), pa, pb))
            .fold(0., f64::max)
    };
    let over = |sag: f64| tolerance.chord > 0. && sag > tolerance.chord;
    let mut sags = params
        .windows(2)
        .map(|w| strays(w[0], w[1]))
        .collect::<Vec<_>>();
    for _ in 0..PLAN_ROUNDS {
        if !sags.iter().any(|&sag| over(sag)) {
            break;
        }
        let mut split = Vec::with_capacity(2 * params.len());
        let mut split_sags = Vec::with_capacity(2 * sags.len());
        split.push(params[0]);
        for (w, &sag) in params.windows(2).zip(&sags) {
            match over(sag) {
                true => {
                    let middle = (w[0] + w[1]) / 2.;
                    split.extend([middle, w[1]]);
                    split_sags.extend([strays(w[0], middle), strays(middle, w[1])]);
                }
                false => {
                    split.push(w[1]);
                    split_sags.push(sag);
                }
            }
        }
        (params, sags) = (split, split_sags);
    }
    let worst = sags.into_iter().fold(tolerance.chord, f64::max);
    Ok(Toleranced::new(params, Error::estimated(worst)))
}

/// Chords wanted per unit of parameter along the curve, from its curvature in pieces small enough
/// that it barely turns across each.
fn curve_density<C: CurveMap>(
    curve: &C,
    (from, to): (f64, f64),
    tolerance: &Tolerance,
) -> Result<Density, DensityError> {
    if from.partial_cmp(&to) != Some(core::cmp::Ordering::Less) {
        return Err(DensityError::Malformed);
    }
    const START: usize = 16;
    const MAX_DEPTH: usize = 12;
    // A piece turning less than this, by its sag, is taken as an arc of one curvature.
    const TURN: f64 = 0.05;
    let mut breaks = vec![from];
    let mut per_unit = Vec::new();
    let mut stack = (0..START)
        .rev()
        .map(|i| {
            let a = from + (to - from) * i as f64 / START as f64;
            let b = from + (to - from) * (i + 1) as f64 / START as f64;
            (a, b, 0)
        })
        .collect::<Vec<_>>();
    while let Some((a, b, depth)) = stack.pop() {
        let (pa, pb) = (curve.point(a), curve.point(b));
        let pm = curve.point((a + b) / 2.);
        let length = (pa - pm).length() + (pm - pb).length();
        let sag = distance_to_segment(pm, pa, pb);
        let turn = match length > 0. {
            true => 8. * sag / length,
            false => 0.,
        };
        if turn > TURN && depth < MAX_DEPTH {
            let m = (a + b) / 2.;
            stack.push((m, b, depth + 1));
            stack.push((a, m, depth + 1));
            continue;
        }
        let curvature = match length > 0. {
            true => 8. * sag / (length * length),
            false => 0.,
        };
        // The longest chord the tolerance allows here.
        let mut allowed = f64::INFINITY;
        if curvature > 0. {
            if tolerance.chord > 0. {
                allowed = allowed.min((8. * tolerance.chord / curvature).sqrt());
            }
            if tolerance.angle > 0. {
                allowed = allowed.min(tolerance.angle / curvature);
            }
        }
        if tolerance.max_length > 0. {
            allowed = allowed.min(tolerance.max_length);
        }
        let chords = match allowed.is_finite() && allowed > 0. {
            true => length / allowed,
            false => 0.,
        };
        breaks.push(b);
        per_unit.push(chords / (b - a));
    }
    Density::new(breaks, per_unit)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector2;

    use super::*;

    /// z = x²: a chord from x = -1 to 1 strays 1 from the surface, at its middle.
    struct Parabola;

    impl SurfaceMap for Parabola {
        fn point(&self, uv: Point2) -> Point3 {
            Point3::new(uv.x, uv.y, uv.x * uv.x)
        }

        fn normal(&self, _uv: Point2) -> Option<Vector3> {
            None
        }
    }

    /// A bump one high at the middle of the unit parameter triangle, whose sides are straight and
    /// at z = 0, far along x.
    struct Bump;

    impl SurfaceMap for Bump {
        fn point(&self, uv: Point2) -> Point3 {
            let bump = 27. * uv.x * uv.y * (1. - uv.x - uv.y);
            Point3::new(2_f64.powi(40) + uv.x, uv.y, bump)
        }

        fn normal(&self, _uv: Point2) -> Option<Vector3> {
            None
        }
    }

    #[test]
    fn a_facet_far_from_the_origin_is_sampled_for_its_sag_unproven() {
        let uv = [Point2::ZERO, Point2::X, Point2::Y];
        let sag = Sag::new(Bump, Tolerance::new(0.1, 0.));
        let height = sag.facet_sag_at(uv, uv.map(|p| Bump.point(p)));
        assert!((height - 1.).abs() <= ROUNDING, "{height}");
        assert!(!sag.proven.get());
    }

    /// Rounding allowed in the quadratic's peak, relative to it.
    const ROUNDING: f64 = 1e-15;

    /// A surface counting how often it is asked for its bounds, which are the box's high corner.
    struct Counted {
        costly: bool,
        asked: Cell<usize>,
    }

    impl SurfaceMap for Counted {
        fn point(&self, uv: Point2) -> Point3 {
            Point3::new(uv.x, uv.y, 0.)
        }

        fn normal(&self, _uv: Point2) -> Option<Vector3> {
            None
        }

        fn second_bounds(&self, _lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
            self.asked.set(self.asked.get() + 1);
            Some(Toleranced::new([hi.x, hi.y, 0.], Error::proven(0.)))
        }

        fn costly_bounds(&self) -> bool {
            self.costly
        }
    }

    /// A surface whose second-derivative bounds are `S_uu = 1`, with an error of `error`.
    struct Bowl {
        error: f64,
    }

    impl SurfaceMap for Bowl {
        fn point(&self, uv: Point2) -> Point3 {
            Point3::new(uv.x, uv.y, uv.x * uv.x / 2.)
        }

        fn normal(&self, _uv: Point2) -> Option<Vector3> {
            None
        }

        fn second_bounds(&self, _lo: Point2, _hi: Point2) -> Option<Toleranced<[f64; 3]>> {
            Some(Toleranced::new([1., 0., 0.], Error::proven(self.error)))
        }
    }

    /// The triangle on `corners` alone, and its vertices.
    fn triangle(corners: [Point2; 3]) -> (TriMesh<(), ()>, [VertexId; 3]) {
        let boundary = crate::mesh::Boundary {
            points: corners.iter().map(|&p| (p, ())).collect(),
            segments: vec![(); 3],
        };
        let mesh = TriMesh::from_boundaries(crate::mesh::Domain::plane(), vec![boundary])
            .expect("a triangle starts");
        let first = mesh.triangle_ids().next().expect("it has a triangle");
        let vertices = mesh.triangle(first);
        (mesh, vertices)
    }

    /// An obtuse triangle whose circumradius is 2.6 and whose longest side is 2.
    const OBTUSE: [Point2; 3] = [
        Point2::new(0., 0.),
        Point2::new(2., 0.),
        Point2::new(1., 0.2),
    ];

    #[test]
    fn an_obtuse_triangle_is_bounded_by_half_its_longest_side() {
        // By the circumradius the bound would be 3.38, over the tolerance of 1.
        let (mesh, corners) = triangle(OBTUSE);
        let mut sag = Sag::new(Bowl { error: 0. }, Tolerance::new(1., 0.));
        assert_eq!(
            (sag.facet_sag(&mesh, corners, OBTUSE), sag.proven.get()),
            (0.5, true)
        );
    }

    #[test]
    fn the_error_of_a_surface_s_bounds_is_added_to_them() {
        let (mesh, corners) = triangle(OBTUSE);
        let mut sag = Sag::new(Bowl { error: 0.5 }, Tolerance::new(1., 0.));
        // ½ · (1.5 + 0.5) · 1² for the facet, and 1.5 · 2² / 8 for its longest side.
        assert_eq!(sag.facet_sag(&mesh, corners, OBTUSE), 1.);
        assert_eq!(sag.edge_bound(OBTUSE[0], OBTUSE[1]), Some((0.75, true)));
    }

    /// The unit sphere, by longitude and latitude.
    struct Globe;

    impl SurfaceMap for Globe {
        fn point(&self, uv: Point2) -> Point3 {
            Point3::new(
                real::cos(uv.y) * real::cos(uv.x),
                real::cos(uv.y) * real::sin(uv.x),
                real::sin(uv.y),
            )
        }

        fn normal(&self, uv: Point2) -> Option<Vector3> {
            Some(self.point(uv) - Point3::ZERO)
        }
    }

    #[test]
    fn turning_too_far_by_cosines_agrees_with_the_turn() {
        let mut agree = Vec::new();
        for i in 1..=8 {
            for j in 0..8 {
                // Right triangles growing from 0.05 to 0.4 radians, at latitudes up to 1.2.
                let (size, at) = (
                    0.05 * i as f64,
                    Point2::new(0.3 * j as f64, 0.15 * j as f64),
                );
                let uv = [at, at + Vector2::new(size, 0.), at + Vector2::new(0., size)];
                let (mesh, corners) = triangle(uv);
                let mut sag = Sag::new(Globe, Tolerance::new(0.001, 0.1));
                let turn = sag.facet_turn(&mesh, corners);
                agree.push((sag.turns_too_far(&mesh, corners), turn > 0.1));
            }
        }
        assert!(agree.iter().all(|(fast, slow)| fast == slow));
        assert_eq!(agree.iter().filter(|(_, slow)| *slow).count(), 43);
    }

    #[test]
    fn a_diagonal_with_a_corner_near_its_middle_is_flipped_whatever_the_sags() {
        // The parabola is straight along y, so the long diagonal strays least; its middle is 0.02
        // from the corner beside it, a hundredth of its length.
        let p = |x: f64, y: f64| Point2::new(x, y);
        let (bottom, near, top, far) = (p(0., -1.), p(0.02, 0.), p(0., 1.), p(-0.5, 0.));
        let boundary = crate::mesh::Boundary {
            points: [bottom, near, top, far].map(|q| (q, ())).to_vec(),
            segments: vec![(); 4],
        };
        let mut mesh = TriMesh::from_boundaries(crate::mesh::Domain::plane(), vec![boundary])
            .expect("a quad starts");
        let diagonal = mesh
            .edge_ids()
            .find(|&e| !mesh.is_constraint(e))
            .expect("the quad has a diagonal");
        if mesh
            .edge_ends(diagonal)
            .map(|v| mesh.position(v))
            .contains(&near)
        {
            mesh.flip(diagonal).expect("the quad is convex");
        }
        let mut sag = Sag::new(Parabola, Tolerance::new(1., 0.));
        assert!(sag.should_flip(&mesh, diagonal));
        mesh.flip(diagonal).expect("the quad is convex");
        assert!(!sag.should_flip(&mesh, diagonal));
    }

    #[test]
    fn costly_bounds_are_kept_over_cells_at_least_as_large_as_the_box() {
        let p = |x: f64, y: f64| Point2::new(x, y);
        let boxes = [
            (p(0., 0.), p(0.3, 0.3)),
            (p(0.1, 0.1), p(0.4, 0.4)),
            (p(0.4, 0.4), p(0.6, 0.6)),
        ];
        let ask = |costly: bool| {
            let sag = Sag::new(
                Counted {
                    costly,
                    asked: Cell::new(0),
                },
                Tolerance::new(0.01, 0.),
            );
            let found = boxes
                .iter()
                .map(|&(lo, hi)| sag.second_bounds(lo, hi).map(|b| b.value))
                .collect::<Vec<_>>();
            (found, sag.map.asked.get())
        };
        // The first two boxes lie in one cell half a unit wide; the third, a fifth wide, across
        // four a quarter wide.
        assert_eq!(
            ask(true),
            (
                vec![
                    Some([0.5, 0.5, 0.]),
                    Some([0.5, 0.5, 0.]),
                    Some([0.75, 0.75, 0.])
                ],
                5
            )
        );
        assert_eq!(
            ask(false),
            (
                vec![
                    Some([0.3, 0.3, 0.]),
                    Some([0.4, 0.4, 0.]),
                    Some([0.6, 0.6, 0.])
                ],
                3
            )
        );
    }

    #[test]
    fn a_triangle_whose_sides_stray_alike_strays_four_thirds_as_far_at_its_centroid() {
        let peak = quadratic_peak([3., 3., 3.]);
        assert!((peak - 4.).abs() <= ROUNDING * 4., "{peak}");
    }

    #[test]
    fn the_peak_of_a_triangle_is_off_its_centroid_where_its_sides_stray_differently() {
        // q = 4 x y on the triangle, largest at the middle of the first side.
        assert_eq!(quadratic_peak([1., 0., 0.]), 1.);
        // Sides 3, 3 and 4 peak inside, at x = 1/4 and y = 1/2, above every side's middle.
        assert_eq!(quadratic_peak([3., 3., 4.]), 4.5);
    }

    #[test]
    fn a_chord_sampled_an_odd_number_of_times_is_still_sampled_at_its_middle() {
        // 2 / (SAMPLE_SPACING · 0.025) = 5 steps.
        let sag = Sag::new(Parabola, Tolerance::new(0.025, 0.));
        let (pa, pb) = (Point2::new(-1., 0.), Point2::new(1., 0.));
        let (qa, qb) = (Parabola.point(pa), Parabola.point(pb));
        assert_eq!(sag.sag(pa, pb, qa, qb), 1.);
    }
}
