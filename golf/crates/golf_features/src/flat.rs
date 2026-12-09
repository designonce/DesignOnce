/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;
use std::collections::BTreeSet;
use std::collections::VecDeque;

use golf_bvh::Aabb;
use golf_core::geometry::Curve;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::PlaneFrame;
use golf_core::geometry::meet;
use golf_core::part::Part;
use golf_sketch::Combine;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use itertools::Itertools;

use crate::FeatureError;
use crate::SheetMetal;
use crate::SheetOptions;

/// How near, in mm, the ends of curves of the blank join, and how far outside a flange or bend a
/// point may be and still be laid flat with it.
pub const FLAT_TOLERANCE: f64 = 1e-3;

/// How many straight pieces a curve of the blank other than a line or a circle is drawn with.
pub const CURVE_PIECES: usize = 64;

/// How far below a bend's allowance, in mm, two flanges it joins may lie in the blank before they
/// clash.
const ALLOWANCE_SLACK: f64 = 0.01;

/// How far, in radians, a bend's turn from one flange's side to the other's may be from its angle.
const TURN_TOLERANCE: f64 = 1e-3;

/// A flange, a bend or the whole blank, by its place in [`SheetMetal::flanges`] or
/// [`SheetMetal::bends`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FlatPart {
    /// The flange at this place in [`SheetMetal::flanges`].
    Flange(usize),
    /// The bend at this place in [`SheetMetal::bends`].
    Bend(usize),
    /// The whole blank.
    Blank,
}

/// Something of the sheet that could not be laid flat or measured, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatSkipped {
    /// One part, or the two of a pair that could not be measured.
    pub parts: Vec<FlatPart>,
    /// Why.
    pub error: FeatureError,
}

/// Two parts of the blank that overlap or come nearer each other than they may.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatClash {
    /// The lower first.
    pub parts: [FlatPart; 2],
    /// How far apart they are, in mm; `None` where they overlap.
    pub gap: Option<f64>,
}

/// A bend of the fold tree and the flanges it joins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    /// Places in [`SheetMetal::bends`] and [`SheetMetal::flanges`].
    pub bend: usize,
    /// The flange nearer the root.
    pub parent: usize,
    /// The flange further from the root, which the bend unfolds onto the parent's plane.
    pub child: usize,
    pub(crate) unroll: Unroll,
}

/// How a bend unrolls onto its parent flange's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Unroll {
    /// A point of the bend's axis, and its direction.
    pub(crate) origin: Point3,
    pub(crate) along: Vector3,
    /// From the axis towards the parent's end of the bend, square to the axis.
    pub(crate) from: Vector3,
    /// Along the parent's plane, square to the axis, from the parent into the bend.
    pub(crate) into: Vector3,
    /// 1 where the bend turns from `from` towards `into` anticlockwise about `along`, -1 otherwise.
    sense: f64,
    pub(crate) angle: f64,
    /// The radius at which the sheet keeps its length: the inside radius and the k-factor's share of
    /// the thickness.
    pub(crate) neutral: f64,
    /// The bend's reach along its axis, and its least and greatest radius.
    pub(crate) span: (f64, f64),
    pub(crate) radii: (f64, f64),
}

impl Unroll {
    /// The point's turn round the axis from the parent's end of the bend, in radians, and its
    /// distance from the axis and along it.
    fn turn(&self, p: Point3) -> (f64, f64, f64) {
        let r = p - self.origin;
        let along = r.dot(self.along);
        let radial = r - self.along * along;
        let mut turn = real::atan2(
            self.sense * self.along.dot(self.from.cross(radial)),
            self.from.dot(radial),
        );
        if turn < -(TAU - self.angle) / 2. {
            turn += TAU;
        }
        (turn, radial.length(), along)
    }

    /// Whether the point lies in the bend, within [`FLAT_TOLERANCE`].
    fn holds(&self, p: Point3) -> bool {
        let (turn, radius, along) = self.turn(p);
        let slack = FLAT_TOLERANCE / radius.max(FLAT_TOLERANCE);
        (self.span.0 - FLAT_TOLERANCE..=self.span.1 + FLAT_TOLERANCE).contains(&along)
            && (self.radii.0 - FLAT_TOLERANCE..=self.radii.1 + FLAT_TOLERANCE).contains(&radius)
            && (-slack..=self.angle + slack).contains(&turn)
    }

    /// The point turned back to the parent's end of the bend and moved along the parent's plane by
    /// the length the neutral radius has over that turn: where it lies with the bend laid flat, in
    /// the parent's place.
    pub(crate) fn unrolled(&self, p: Point3) -> Point3 {
        let (turn, radius, _) = self.turn(p);
        let turn = if radius > FLAT_TOLERANCE {
            turn.clamp(0., self.angle)
        } else {
            0.
        };
        turned(self.origin, self.along, -self.sense * turn).transform_point(p)
            + self.into * (turn * self.neutral)
    }

    /// The child flange's motion onto the parent's plane: back through the bend's angle, then along
    /// by the bend's flat length.
    fn child(&self) -> Isometry3 {
        Isometry3::from_translation(self.into * (self.angle * self.neutral))
            * turned(self.origin, self.along, -self.sense * self.angle)
    }
}

/// The turn by `angle` about the line through `origin` along unit `along`.
fn turned(origin: Point3, along: Vector3, angle: f64) -> Isometry3 {
    let rotation = real::rotation3(along, angle);
    Isometry3::from_parts(origin - rotation * origin, rotation)
}

/// What holds a point of the part: a fold's bend, by its place in [`FlatPattern::folds`], or a
/// flange.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Fold(usize),
    Flange(usize),
}

/// Where a flange's points lie, to tell which flange a point of the part is on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slab {
    /// A point of the flange's first side and its outward normal.
    origin: Point3,
    normal: Vector3,
    bounds: Aabb<Vector3>,
    paired_bounds: Aabb<Vector3>,
}

/// A sheet laid flat: its flanges unfolded about a tree of bends onto one flange's plane.
#[derive(Clone, Debug)]
pub struct FlatPattern {
    /// The place in [`SheetMetal::flanges`] of the flange the others are laid onto.
    pub root: usize,
    /// The bends of the tree, in the order a walk from the root crosses them.
    pub folds: Vec<Fold>,
    /// Each flange's motion from where the part has it to the blank; `None` for a flange no fold
    /// reaches.
    pub placements: Vec<Option<Isometry3>>,
    /// The blank's plane: the root's first face's, its normal that of the stock's first side.
    pub plane: PlaneFrame,
    /// Each flange's area of the blank, in the plane's `x` and `y`; empty where it could not be
    /// drawn.
    pub flanges: Vec<Vec<Region>>,
    /// Each bend's area of the blank, as for flanges.
    pub bends: Vec<Vec<Region>>,
    /// The flanges' and bends' areas joined; empty where they could not be joined.
    pub blank: Vec<Region>,
    /// In order of their parts.
    pub clashes: Vec<FlatClash>,
    /// The flanges, bends and pairs that could not be laid flat or measured.
    pub skipped: Vec<FlatSkipped>,
    thickness: f64,
    slabs: Vec<Option<Slab>>,
}

impl FlatPattern {
    /// The flat pattern of `sheet`, the sheet metal found on `part`, laid onto the plane of the
    /// flange with the most bends.
    ///
    /// # Errors
    ///
    /// [`FeatureError::NoStock`] when `sheet` has no stock. [`FeatureError::NoFlatFlange`] when no
    /// flange's first face is a plane with a bounding box on each side. Other variants when a face
    /// of the root flange or the part's bounding box cannot be read.
    pub fn build(
        part: &Part,
        sheet: &SheetMetal,
        options: &SheetOptions,
    ) -> Result<Self, FeatureError> {
        let stock = sheet.stock.as_ref().ok_or(FeatureError::NoStock)?;
        let mut skipped = Vec::new();
        let slabs = sheet
            .flanges
            .iter()
            .map(|flange| slab(part, &flange.sides, stock.thickness))
            .collect::<Vec<_>>();
        let root = (0..sheet.flanges.len())
            .filter(|&i| slabs[i].is_some())
            .max_by_key(|&i| (sheet.flanges[i].bends.len(), core::cmp::Reverse(i)))
            .ok_or(FeatureError::NoFlatFlange)?;
        let plane = part
            .face(sheet.flanges[root].sides[0][0])?
            .plane_frame()?
            .map(golf_core::geometry::typed::PlaneFrame::raw)
            .ok_or(FeatureError::NoFlatFlange)?;
        let mut placements = vec![None; sheet.flanges.len()];
        placements[root] = Some(Isometry3::IDENTITY);
        let mut folds = Vec::new();
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([root]);
        while let Some(parent) = queue.pop_front() {
            for &bend in &sheet.flanges[parent].bends {
                if !seen.insert(bend) {
                    continue;
                }
                let joined = (0..sheet.flanges.len())
                    .filter(|&i| sheet.flanges[i].bends.contains(&bend))
                    .collect::<Vec<_>>();
                let fail = |error| FlatSkipped {
                    parts: vec![FlatPart::Bend(bend)],
                    error,
                };
                let [a, b] = joined[..] else {
                    skipped.push(fail(FeatureError::NotTwoFlanges {
                        count: joined.len(),
                    }));
                    continue;
                };
                let child = if a == parent { b } else { a };
                if placements[child].is_some() {
                    skipped.push(fail(FeatureError::ClosesLoop));
                    continue;
                }
                let (Some(from), Some(to)) = (slabs[parent], slabs[child]) else {
                    skipped.push(fail(FeatureError::NoFlangeFrame));
                    continue;
                };
                let unroll = match unroll(part, sheet, bend, (parent, from), to, options) {
                    Ok(unroll) => unroll,
                    Err(error) => {
                        skipped.push(fail(error));
                        continue;
                    }
                };
                let Some(at) = placements[parent] else {
                    continue;
                };
                placements[child] = Some(at * unroll.child());
                folds.push(Fold {
                    bend,
                    parent,
                    child,
                    unroll,
                });
                queue.push_back(child);
            }
        }
        skipped.extend(
            (0..sheet.flanges.len())
                .filter(|&i| placements[i].is_none())
                .map(|i| FlatSkipped {
                    parts: vec![FlatPart::Flange(i)],
                    error: FeatureError::Unreached,
                }),
        );
        let mut found = Self {
            root,
            folds,
            placements,
            plane,
            flanges: vec![Vec::new(); sheet.flanges.len()],
            bends: vec![Vec::new(); sheet.bends.len()],
            blank: Vec::new(),
            clashes: Vec::new(),
            skipped,
            thickness: stock.thickness,
            slabs,
        };
        found.draw(part, sheet, part.bounds()?);
        found.clashes = found.find_clashes(sheet, options);
        Ok(found)
    }

    /// Places a part point on the flattened sheet, preferring paired flange sides to outside
    /// corners.
    /// Returns `None` outside the bends and flange volumes, within [`FLAT_TOLERANCE`].
    pub fn place(&self, point: Point3) -> Option<Point3> {
        self.held(point).map(|(_, p)| p)
    }

    /// Where `point` lies laid flat, as [`Self::place`] gives it, with the fold whose bend holds
    /// it or the flange that does.
    pub(crate) fn held(&self, point: Point3) -> Option<(Held, Point3)> {
        if let Some(k) = self.folds.iter().position(|f| f.unroll.holds(point)) {
            let fold = &self.folds[k];
            let at = self.placements[fold.parent]?;
            return Some((
                Held::Fold(k),
                at.transform_point(fold.unroll.unrolled(point)),
            ));
        }
        [true, false].into_iter().find_map(|paired| {
            (0..self.slabs.len()).find_map(|i| {
                let (slab, at) = (self.slabs[i]?, self.placements[i]?);
                let height = slab.normal.dot(point - slab.origin);
                let bounds = if paired {
                    slab.paired_bounds
                } else {
                    slab.bounds
                };
                let within = (!paired || bounds.min.cmple(bounds.max).all())
                    && (-self.thickness - FLAT_TOLERANCE..=FLAT_TOLERANCE).contains(&height)
                    && bounds.grown(FLAT_TOLERANCE).distance_squared(&point) == 0.;
                within.then(|| (Held::Flange(i), at.transform_point(point)))
            })
        })
    }

    pub(crate) fn thickness(&self) -> f64 {
        self.thickness
    }

    /// The point of the part's frame at `p`, in the blank's plane's `x` and `y`.
    fn on_plane(&self, p: Point3) -> Point2 {
        let r = p - self.plane.origin;
        let y = self.plane.z_dir.cross(self.plane.x_dir);
        Point2::new(r.dot(self.plane.x_dir), r.dot(y))
    }

    /// Draws each flange and bend reached, and the blank.
    fn draw(&mut self, part: &Part, sheet: &SheetMetal, bounds: Option<Aabb<Vector3>>) {
        let Some(stock) = sheet.stock.as_ref() else {
            return;
        };
        let reach = bounds.map(|b| (b.max - b.min).length()).unwrap_or(0.) * 4. + 1.;
        for i in 0..sheet.flanges.len() {
            let Some(at) = self.placements[i] else {
                continue;
            };
            let map = |p: Point3| self.on_plane(at.transform_point(p));
            let drawn = sheet.flanges[i].sides[0]
                .iter()
                .map(|&face| face_regions(part, face, &map, &|_| false))
                .try_fold(Vec::new(), |all, regions| fuse(&all, &regions?))
                .and_then(|regions| {
                    // Along a sharp fold, a flange ends at the line of the fold's inside edge.
                    sheet.flanges[i]
                        .bends
                        .iter()
                        .flat_map(|&b| &sheet.bends[b].segments)
                        .filter_map(|s| match s.inner {
                            Entity::Edge(edge) => Some(edge),
                            _ => None,
                        })
                        .try_fold(regions, |regions, edge| {
                            let beyond = self.beyond_fold(part, sheet, edge, i, at, reach)?;
                            Ok(golf_sketch::combine(
                                &regions,
                                &beyond,
                                Combine::Cut,
                                FLAT_TOLERANCE,
                            )?)
                        })
                });
            match drawn {
                Ok(regions) => self.flanges[i] = regions,
                Err(error) => self.skipped.push(FlatSkipped {
                    parts: vec![FlatPart::Flange(i)],
                    error,
                }),
            }
        }
        for fold in self.folds.clone() {
            let Some(at) = self.placements[fold.parent] else {
                continue;
            };
            let bend = &sheet.bends[fold.bend];
            let drawn = bend
                .segments
                .iter()
                .map(|segment| match (segment.inner, segment.outer) {
                    (Entity::Face(inner), Entity::Face(outer)) => {
                        let face = if stock.sides[0].contains(&inner) {
                            inner
                        } else {
                            outer
                        };
                        let map =
                            |p: Point3| self.on_plane(at.transform_point(fold.unroll.unrolled(p)));
                        let across = |curve: &golf_core::geometry::SpaceCurveRef| {
                            across_bend(curve, &fold.unroll)
                        };
                        face_regions(part, face, &map, &across)
                    }
                    (Entity::Edge(inner), _) => {
                        let child = self.placements[fold.child].ok_or(FeatureError::Unreached)?;
                        let [a, b] = part.edge(inner)?.end_points()?.map(|p| p.raw());
                        let mut sketch = Sketch::new(SketchSurface::XY);
                        sketch.polygon(&[
                            self.on_plane(at.transform_point(a)),
                            self.on_plane(at.transform_point(b)),
                            self.on_plane(child.transform_point(b)),
                            self.on_plane(child.transform_point(a)),
                        ]);
                        Ok(golf_sketch::regions(&golf_sketch::wires(
                            &sketch,
                            FLAT_TOLERANCE,
                        )?))
                    }
                    _ => Ok(Vec::new()),
                })
                .try_fold(Vec::new(), |all, regions| fuse(&all, &regions?));
            match drawn {
                Ok(regions) => self.bends[fold.bend] = regions,
                Err(error) => self.skipped.push(FlatSkipped {
                    parts: vec![FlatPart::Bend(fold.bend)],
                    error,
                }),
            }
        }
        let joined = self
            .flanges
            .iter()
            .chain(&self.bends)
            .try_fold(Vec::new(), |all, regions| fuse(&all, regions));
        match joined {
            Ok(regions) => self.blank = regions,
            Err(error) => self.skipped.push(FlatSkipped {
                parts: vec![FlatPart::Blank],
                error,
            }),
        }
    }

    /// What lies beyond the line of a sharp fold's inside `edge` from flange `i`, placed by `at`,
    /// along the edge's length, as a strip `reach` deep.
    fn beyond_fold(
        &self,
        part: &Part,
        sheet: &SheetMetal,
        edge: EdgeKey,
        i: usize,
        at: Isometry3,
        reach: f64,
    ) -> Result<Vec<Region>, FeatureError> {
        let [a, b] = part
            .edge(edge)?
            .end_points()?
            .map(|p| p.raw())
            .map(|p| self.on_plane(at.transform_point(p)));
        let inside = part
            .face(sheet.flanges[i].sides[0][0])?
            .point_inside()?
            .map(|(uv, p)| (uv, p.raw()))
            .map(|(_, p)| self.on_plane(at.transform_point(p)))
            .ok_or(FeatureError::NoPointInside)?;
        let along = (b - a).normalize_or_zero();
        let mut away = golf_spaces::Vector2::new(-along.y, along.x);
        if away.dot(inside - a) > 0. {
            away = -away;
        }
        let mut sketch = Sketch::new(SketchSurface::XY);
        sketch.polygon(&[a, b, b + away * reach, a + away * reach]);
        Ok(golf_sketch::regions(&golf_sketch::wires(
            &sketch,
            FLAT_TOLERANCE,
        )?))
    }

    /// The pairs of parts of the blank that overlap or come nearer than the options' clearance.
    fn find_clashes(&mut self, sheet: &SheetMetal, options: &SheetOptions) -> Vec<FlatClash> {
        let thickness = self.thickness;
        let clearance = options.flat_clearance.unwrap_or(thickness);
        let parts = (0..self.flanges.len())
            .map(FlatPart::Flange)
            .chain((0..self.bends.len()).map(FlatPart::Bend))
            .filter(|&p| !self.regions(p).is_empty())
            .collect::<Vec<_>>();
        let ends = |part: FlatPart| match part {
            FlatPart::Bend(b) => self
                .folds
                .iter()
                .find(|f| f.bend == b)
                .map(|f| vec![f.parent, f.child])
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut found = Vec::new();
        for [a, b] in parts.iter().copied().array_combinations() {
            let limit = match (a, b) {
                (FlatPart::Flange(i), FlatPart::Flange(j)) => match self
                    .folds
                    .iter()
                    .find(|f| (f.parent, f.child) == (i, j) || (f.parent, f.child) == (j, i))
                {
                    Some(fold) => {
                        let bend = &sheet.bends[fold.bend];
                        let allowance = bend.angle * (bend.radius + options.k_factor * thickness);
                        clearance.min(allowance - ALLOWANCE_SLACK).max(0.)
                    }
                    None => clearance,
                },
                (FlatPart::Flange(i), FlatPart::Bend(_)) if ends(b).contains(&i) => continue,
                (FlatPart::Bend(_), FlatPart::Bend(_))
                    if ends(a).iter().any(|f| ends(b).contains(f)) =>
                {
                    continue;
                }
                _ => clearance,
            };
            match measure(self.regions(a), self.regions(b), limit) {
                Ok(Some(gap)) => found.push(FlatClash { parts: [a, b], gap }),
                Ok(None) => {}
                Err(error) => self.skipped.push(FlatSkipped {
                    parts: vec![a, b],
                    error,
                }),
            }
        }
        found
    }

    fn regions(&self, part: FlatPart) -> &[Region] {
        match part {
            FlatPart::Flange(i) => &self.flanges[i],
            FlatPart::Bend(b) => &self.bends[b],
            FlatPart::Blank => &self.blank,
        }
    }
}

/// `None` where `a` and `b` are at least `limit` apart; otherwise `Some` of their gap, itself
/// `None` where they overlap.
fn measure(a: &[Region], b: &[Region], limit: f64) -> Result<Option<Option<f64>>, FeatureError> {
    if !golf_sketch::combine(a, b, Combine::Intersect, FLAT_TOLERANCE)?.is_empty() {
        return Ok(Some(None));
    }
    let curves = |regions: &[Region]| {
        regions
            .iter()
            .flat_map(|r| core::iter::once(&r.outer).chain(&r.holes))
            .flat_map(|w| &w.curves)
            .map(|c| c.pcurve.clone())
            .collect::<Vec<_>>()
    };
    let (ca, cb) = (curves(a), curves(b));
    let gap = ca
        .iter()
        .cartesian_product(&cb)
        .map(|(p, q)| meet::closest(p, (0., p.span()), q, (0., q.span()), 0.).distance)
        .fold(f64::INFINITY, f64::min);
    Ok((gap < limit).then_some(Some(gap)))
}

fn fuse(a: &[Region], b: &[Region]) -> Result<Vec<Region>, FeatureError> {
    Ok(match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_vec(),
        (_, true) => a.to_vec(),
        _ => golf_sketch::combine(a, b, Combine::Fuse, FLAT_TOLERANCE)?,
    })
}

/// Whether an edge of a bend's cylinder runs along its axis or round it, so it lies straight once
/// the bend is unrolled.
fn across_bend(curve: &golf_core::geometry::SpaceCurveRef, unroll: &Unroll) -> bool {
    let free = curve.as_free();
    match free.as_ref().map(|(c, placement)| (c.as_ref(), placement)) {
        Some((Curve::Line(_), placement)) => {
            placement
                .transform_vector(Vector3::X)
                .cross(unroll.along)
                .length()
                <= TURN_TOLERANCE
        }
        Some((Curve::Circle(_), _)) => curve.turned_about().is_some_and(|axis| {
            axis.direction().cross(unroll.along).length() <= TURN_TOLERANCE
                && (axis.origin() - unroll.origin).cross(unroll.along).length() <= FLAT_TOLERANCE
        }),
        _ => false,
    }
}

/// The areas a face bounds once `map` takes its edges to the blank's plane. A line, and an edge
/// `straight` accepts, is drawn from its ends; a circle that `straight` does not accept, from its
/// ends and middle, or its centre where it closes; any other edge in [`CURVE_PIECES`] lines.
fn face_regions(
    part: &Part,
    face: FaceKey,
    map: &dyn Fn(Point3) -> Point2,
    straight: &dyn Fn(&golf_core::geometry::SpaceCurveRef) -> bool,
) -> Result<Vec<Region>, FeatureError> {
    let mut sketch = Sketch::new(SketchSurface::XY);
    let edges = part.face(face)?.edges()?;
    for &edge in edges.iter() {
        let record = part.edge(edge)?;
        let curve = record.curve()?;
        let [start, end] = record.end_points()?.map(|p| p.raw());
        let closed = (end - start).length() <= FLAT_TOLERANCE;
        let free = curve.as_free();
        match free.as_ref().map(|(c, placement)| (c.as_ref(), placement)) {
            Some((Curve::Line(_), _)) => {
                sketch.segment(map(start), map(end));
            }
            _ if straight(&curve) && !closed => {
                sketch.segment(map(start), map(end));
            }
            Some((Curve::Circle(circle), placement)) if closed => {
                sketch.circle(
                    map(placement.transform_point(Point3::ZERO)),
                    circle.radius(),
                );
            }
            Some((Curve::Circle(_), _)) => {
                sketch.arc_through(
                    map(start),
                    map(curve.point_at_share(record.range(), 0.5)),
                    map(end),
                )?;
            }
            _ => {
                for (a, b) in (0..=CURVE_PIECES)
                    .map(|k| {
                        map(curve.point_at_share(record.range(), k as f64 / CURVE_PIECES as f64))
                    })
                    .tuple_windows()
                {
                    sketch.segment(a, b);
                }
            }
        }
    }
    Ok(golf_sketch::regions(&golf_sketch::wires(
        &sketch,
        FLAT_TOLERANCE,
    )?))
}

/// The first side's plane and the paired and combined side volumes through the stock thickness.
fn slab(part: &Part, sides: &[Vec<FaceKey>; 2], thickness: f64) -> Option<Slab> {
    let frame = part
        .face(*sides[0].first()?)
        .ok()?
        .plane_frame()
        .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))
        .ok()??;
    let side_bounds = sides
        .iter()
        .map(|side| {
            side.iter()
                .map(|&key| {
                    let face = part.face(key).ok()?;
                    let frame = face
                        .plane_frame()
                        .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))
                        .ok()??;
                    let bounds = face
                        .bounds()
                        .map(golf_core::geometry::typed::Bounds::raw)
                        .ok()?;
                    let across = frame.z_dir * thickness;
                    Some(Aabb {
                        min: bounds.min.min(bounds.min - across),
                        max: bounds.max.max(bounds.max - across),
                    })
                })
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .reduce(|a, b| a.union(&b))
        })
        .collect::<Option<Vec<_>>>()?;
    let [a, b] = side_bounds.as_slice() else {
        return None;
    };
    let paired_bounds = Aabb {
        min: a.min.max(b.min),
        max: a.max.min(b.max),
    };
    let bounds = a.union(b);
    Some(Slab {
        origin: frame.origin,
        normal: frame.z_dir,
        bounds,
        paired_bounds,
    })
}

/// How bend `bend` unrolls from flange `parent`, whose slab is `from`, to the flange whose slab is
/// `to`.
fn unroll(
    part: &Part,
    sheet: &SheetMetal,
    bend: usize,
    (parent, from): (usize, Slab),
    to: Slab,
    options: &SheetOptions,
) -> Result<Unroll, FeatureError> {
    let thickness = sheet.stock.as_ref().map_or(0., |s| s.thickness);
    let b = &sheet.bends[bend];
    let (origin, along) = (b.axis.origin(), b.axis.direction());
    // From the axis towards the middle of each flange's thickness, square to its plane.
    let towards = |slab: Slab| {
        let middle = slab.origin - slab.normal * (thickness / 2.);
        if slab.normal.dot(middle - origin) > 0. {
            slab.normal
        } else {
            -slab.normal
        }
    };
    let (start, end) = (towards(from), towards(to));
    let inside = part
        .face(sheet.flanges[parent].sides[0][0])?
        .point_inside()?
        .map(|(uv, p)| (uv, p.raw()))
        .map(|(_, p)| p)
        .ok_or(FeatureError::NoPointInside)?;
    let mut into = along.cross(from.normal).normalize_or_zero();
    if into.dot(origin - inside) < 0. {
        into = -into;
    }
    let sense = if along.dot(start.cross(into)) >= 0. {
        1.
    } else {
        -1.
    };
    let turned_end = real::rotation3(along, sense * b.angle) * start;
    if (turned_end - end).length() > TURN_TOLERANCE {
        return Err(FeatureError::FoldMismatch);
    }
    let edges = b
        .segments
        .iter()
        .map(|s| match s.inner {
            Entity::Face(f) => Ok(part.face(f)?.edges()?.to_vec()),
            Entity::Edge(e) => Ok(vec![e]),
            _ => Ok(Vec::new()),
        })
        .collect::<Result<Vec<_>, FeatureError>>()?;
    let ends = edges
        .into_iter()
        .flatten()
        .map(|e| Ok(part.edge(e)?.end_points()?.map(|p| p.raw())))
        .collect::<Result<Vec<_>, FeatureError>>()?;
    let reach = ends
        .into_iter()
        .flatten()
        .map(|p| (p - origin).dot(along))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
            (lo.min(t), hi.max(t))
        });
    Ok(Unroll {
        origin,
        along,
        from: start,
        into,
        sense,
        angle: b.angle,
        neutral: b.radius + options.k_factor * thickness,
        span: reach,
        radii: (b.radius, b.radius + thickness),
    })
}
