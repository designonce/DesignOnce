/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::LoftSection;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::nurbs::Spline;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_surfacing::LoftMatching;
use golf_surfacing::LoftPath;
use golf_surfacing::Piece;
use itertools::Itertools;

type VertexKey = BatchRef<golf_core::geometry::Vertex>;
type EdgeKey = BatchRef<golf_core::geometry::Edge>;
type FaceKey = BatchRef<golf_core::geometry::Face>;
type Coedge = golf_core::geometry::Coedge<EdgeKey>;

use crate::OpError;
use crate::cap::Caps;
use crate::check::Empty;
use crate::check::checked;
use crate::extrude::line_pcurve;
use crate::orient;

/// The part through `sections`, each a region on the plane its isometry places, in order: a face
/// between each matched piece of the sections' wires, and the first and last regions as caps. The
/// regions' outer wires are matched, and their holes as [`skin`] matches them, so every region has
/// as many holes. With two sections the sides are ruled; with more, each point of a side follows
/// the spline through the sections. The wires' pieces are matched as `matching` says.
///
/// # Errors
///
/// [`OpError::Invalid`] when there are fewer than two sections, a region's loop is not closed or
/// has no curves, or the regions have different numbers of holes or holes that cannot be matched.
/// [`OpError::Unsupported`] when a curve is not a line or an arc. [`OpError::Geometry`] when an
/// isometry is not a rigid transform. [`OpError::Surfacing`] when the sections' pieces cannot be
/// matched or a side cannot be fitted.
/// [`OpError::EmptyResult`] when the result has no faces. [`OpError::InvalidResult`],
/// [`OpError::InsideOut`], [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result
/// is not valid; the first three come in [`OpError::Context`]. [`OpError::Opened`] when the result
/// would leave a body open. Other errors when the faces cannot be built.
pub fn loft(
    sections: &[(&Region, Isometry<3>)],
    matching: LoftMatching,
) -> Result<(Part, OperationRecord), OpError> {
    loft_with(sections, matching, LoftPath::Smooth)
}

/// [`loft`], running between the sections as `path` says: by [`LoftPath::Ruled`], ruled from each
/// section to the next, with edges at the sections between.
///
/// # Errors
///
/// [`OpError::Invalid`] when there are fewer than two sections, a region's loop is not closed or
/// has no curves, or the regions have different numbers of holes or holes that cannot be matched.
/// [`OpError::Unsupported`] when a curve is not a line or an arc. [`OpError::Geometry`] when an
/// isometry is not a rigid transform. [`OpError::Surfacing`] when the sections' pieces cannot be
/// matched or a side cannot be fitted.
/// [`OpError::EmptyResult`] when the result has no faces. [`OpError::InvalidResult`],
/// [`OpError::InsideOut`], [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result
/// is not valid; the first three come in [`OpError::Context`]. [`OpError::Opened`] when the result
/// would leave a body open. Other errors when the faces cannot be built.
pub fn loft_with(
    sections: &[(&Region, Isometry<3>)],
    matching: LoftMatching,
    path: LoftPath,
) -> Result<(Part, OperationRecord), OpError> {
    let sections = sections
        .iter()
        .map(|&(region, iso)| (Profile::Region(region), iso))
        .collect::<Vec<_>>();
    checked(
        build(planar(&sections)?, matching, path, Caps::On)?,
        Empty::Refused,
    )
}

/// The side faces of [`loft`] without its caps: a part of one sheet, and one more for each hole of
/// the regions. The sections are all regions
/// or all chains, and each chain's curves are matched with the next's from end to end. Refuses
/// what [`loft`] refuses, and chains that are closed or meet themselves.
///
/// # Errors
///
/// [`OpError::Invalid`] when there are fewer than two sections, or the sections mix regions and
/// chains. The same when a region's loop is not closed or has no curves, the regions have different
/// numbers of holes or holes that cannot be matched, or a chain is closed, has no curves or meets
/// itself.
/// [`OpError::Unsupported`] when a curve is not a line or an arc. [`OpError::Geometry`] when an isometry is not a rigid transform.
/// [`OpError::Surfacing`] when the sections' pieces cannot be matched or a side cannot be fitted.
/// [`OpError::EmptyResult`] when the result has no faces. [`OpError::InvalidResult`],
/// [`OpError::InsideOut`], [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result
/// is not valid; the first three come in [`OpError::Context`]. [`OpError::Opened`] when the result
/// would leave a body open. Other errors when the faces cannot be built or made into sheets.
pub fn loft_open(
    sections: &[(Profile<'_>, Isometry<3>)],
    matching: LoftMatching,
) -> Result<(Part, OperationRecord), OpError> {
    crate::sheets::opened(build(
        planar(sections)?,
        matching,
        LoftPath::Smooth,
        Caps::Off,
    )?)
}

/// The solid through `sections`, each a closed loop of curves in space, each curve over the range
/// of its `u` given, in order round the loop and either way along it. The sides run between the
/// sections as [`loft_with`]'s do, matched as `matching` says. Where `capped`, a face closes each
/// end: a plane where the end's curves lie in one within a tenth of the tolerance, and otherwise
/// the exact surface [`golf_surfacing::fill`] makes; without, the sides are one sheet.
///
/// A section's curves may close several loops: the one of largest area is the outer loop and the
/// others holes. Each hole is matched with the hole of the next section that lies nearest it, by
/// the centres of their bounding boxes' offsets from their outer loops' over the diagonals of the outer
/// loops' boxes, where
/// that hole lies nearest it in turn and no other lies as near either.
///
/// Refuses sections whose curves do not join end to end, and what [`loft_with`] and
/// [`golf_surfacing::fill`] refuse.
///
/// # Errors
///
/// [`OpError::Invalid`] when there are fewer than two sections, a section has no curves, or its
/// curves do not join end to end. The same when an open section has more than one run of curves or
/// is capped, or the sections have different numbers of loops or holes that cannot be matched.
/// [`OpError::Unsupported`] when a curve lies on a surface, or a cap that is not planar has holes
/// or curves it cannot follow.
/// [`OpError::Surfacing`] when the sections' pieces cannot be matched, or a side or cap cannot be
/// fitted. [`OpError::Geometry`] when a cap is not planar and an arc of a section cannot be made a
/// NURBS curve, or the cap's boundary curves or pcurves cannot be made or edited as NURBS curves.
/// [`OpError::EmptyResult`] when the result has no faces. [`OpError::InvalidResult`],
/// [`OpError::InsideOut`], [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result
/// is not valid; the first three come in [`OpError::Context`]. [`OpError::Opened`] when the result
/// would leave a body open. Other errors when the faces cannot be built.
pub fn skin(
    sections: &[Vec<(SpaceCurve, (Umm, Umm))>],
    matching: LoftMatching,
    path: LoftPath,
    capped: bool,
) -> Result<(Part, OperationRecord), OpError> {
    if sections.len() < 2 {
        return Err(OpError::Invalid("a skin needs two or more sections"));
    }
    let mut chains = sections
        .iter()
        .map(|s| chained(s))
        .collect::<Result<Vec<_>, _>>()?;
    let closed = chains.iter().all(|c| c.iter().all(|l| l.closed));
    if !closed && chains.iter().any(|c| c.len() > 1) {
        return Err(OpError::Invalid(
            "a skin with an open section has one run of curves in each section",
        ));
    }
    if !closed && capped {
        return Err(OpError::Invalid(
            "a skin with an open section cannot be capped",
        ));
    }
    let count = chains[0].len();
    if chains.iter().any(|c| c.len() != count) {
        return Err(OpError::Invalid(
            "a skin's sections must have as many loops",
        ));
    }
    // A hole runs against the outer loop about it in the first section, so that the solid is to
    // the left of every loop's run there; the sections after it run as it does.
    if let Some((outer, holes)) = chains[0].split_first_mut() {
        let turning = golf_surfacing::turning(outer.run.iter());
        for hole in holes {
            if golf_surfacing::turning(hole.run.iter()).dot(turning) > 0. {
                *hole = hole.reversed();
            }
        }
    }
    // A cap that is not planar runs along arcs at their NURBS curves' parameters, so they become
    // them. A cap across one closed curve that is not planar is the Coons patch of its quarters,
    // which needs a vertex at each corner, so every section of one curve is cut into quarters.
    let last = chains.len() - 1;
    let curved = |j: usize| match chains[j].as_slice() {
        [one] if one.run.len() == 1 => {
            let run = one.run.iter().collect::<Vec<_>>();
            Ok::<_, OpError>(
                plane_through(&run, golf_surfacing::turning(one.run.iter()))?.is_none(),
            )
        }
        _ => Ok(false),
    };
    if capped && count == 1 && (curved(0)? || curved(last)?) {
        for chain in chains.iter_mut().flatten() {
            chain.as_nurbs()?;
            chain.quartered();
        }
    }
    let input = Input {
        loops: matched_loops(&chains)?,
        closed,
        caps: CapSurfaces::Fill,
    };
    let caps = match capped {
        true => Caps::On,
        false => Caps::Off,
    };
    let operation = build(input, matching, path, caps)?;
    match capped {
        true => checked(operation, Empty::Refused),
        false => crate::sheets::opened(operation),
    }
}

/// One loop of a skin's section, or its one open run: its curves in space and as loft sections, in
/// order along it.
#[derive(Clone)]
struct Chain {
    curves: Vec<Arc<SpaceCurve>>,
    run: Vec<LoftSection>,
    closed: bool,
}

impl Chain {
    fn reversed(&self) -> Self {
        Self {
            curves: self.curves.iter().rev().cloned().collect(),
            run: self
                .run
                .iter()
                .rev()
                .map(|s| LoftSection {
                    range: (s.range.1, s.range.0),
                    ..s.clone()
                })
                .collect(),
            closed: self.closed,
        }
    }

    /// Arcs of circles and ellipses as NURBS curves ([`arc_as_nurbs`]).
    fn as_nurbs(&mut self) -> Result<(), OpError> {
        for (curve, section) in self.curves.iter_mut().zip(self.run.iter_mut()) {
            if matches!(section.curve, Curve::Circle(_) | Curve::Ellipse(_)) {
                *section = arc_as_nurbs(section)?;
                *curve = Arc::new(SpaceCurve::free(section.curve.clone(), section.isometry));
            }
        }
        Ok(())
    }

    /// A loop of one curve cut into quarters by its parameter.
    fn quartered(&mut self) {
        if let ([curve], [whole]) = (self.curves.as_slice(), self.run.as_slice()) {
            let (a, b) = whole.range;
            let at = |k: usize| a + (b - a) * k as f64 / 4.;
            self.run = (0..4)
                .map(|k| LoftSection {
                    range: (at(k), at(k + 1)),
                    ..whole.clone()
                })
                .collect();
            self.curves = vec![curve.clone(); 4];
        }
    }
}

/// The curves of a skin's section as loops, each closed, in the order given, each curve run the way
/// that starts it where the one before ends; the first loop the one of largest area, the outer one.
/// A section of curves that join end to end but do not close is one open run.
fn chained(section: &[(SpaceCurve, (Umm, Umm))]) -> Result<Vec<Chain>, OpError> {
    let apart = OpError::Invalid("a skin section's curves must join end to end in loops");
    let mut rest = section
        .iter()
        .map(|(curve, (a, b))| {
            let (shape, isometry) = curve
                .as_free()
                .ok_or(OpError::Unsupported("skinning curves that lie on surfaces"))?;
            Ok(LoftSection {
                curve: shape.into_owned(),
                isometry,
                range: (a.0, b.0),
            })
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    if rest.is_empty() {
        return Err(OpError::Invalid("a skin section needs curves"));
    }
    let point = |s: &LoftSection, t: f64| s.isometry * s.curve.point(Umm(t));
    let meets = |a: Point3, b: Point3| (a - b).length() <= BASE_TOLERANCE;
    let mut loops = Vec::new();
    while !rest.is_empty() {
        let mut run = vec![rest.remove(0)];
        // The first curve is turned where only its start meets the next.
        if let Some(second) = rest.first() {
            let first = &mut run[0];
            let (start, end) = (point(first, first.range.0), point(first, first.range.1));
            let ends = [point(second, second.range.0), point(second, second.range.1)];
            if !ends.iter().any(|&p| meets(p, end)) && ends.iter().any(|&p| meets(p, start)) {
                first.range = (first.range.1, first.range.0);
            }
        }
        let first_start = |run: &[LoftSection]| point(&run[0], run[0].range.0);
        loop {
            let last = &run[run.len() - 1];
            let end = point(last, last.range.1);
            if meets(end, first_start(&run)) {
                break;
            }
            let Some(mut next) = (!rest.is_empty()).then(|| rest.remove(0)) else {
                break;
            };
            if !meets(point(&next, next.range.0), end) {
                if !meets(point(&next, next.range.1), end) {
                    return Err(apart);
                }
                next.range = (next.range.1, next.range.0);
            }
            run.push(next);
        }
        let last = &run[run.len() - 1];
        let closed = meets(point(last, last.range.1), first_start(&run));
        let curves = run
            .iter()
            .map(|s| Arc::new(SpaceCurve::free(s.curve.clone(), s.isometry)))
            .collect();
        loops.push(Chain {
            curves,
            run,
            closed,
        });
    }
    if loops.len() > 1 && loops.iter().any(|l| !l.closed) {
        return Err(apart);
    }
    // The outer loop first: the one bounding the largest area.
    let area = |l: &Chain| golf_surfacing::turning(l.run.iter()).length();
    if let Some(outer) =
        (0..loops.len()).max_by(|&a, &b| area(&loops[a]).total_cmp(&area(&loops[b])))
    {
        let first = loops.remove(outer);
        loops.insert(0, first);
    }
    Ok(loops)
}

/// The sections of a loft as [`build`] takes them.
struct Input {
    /// The sections' loops, matched by [`matched_loops`]: the outer loops first, then each hole.
    loops: Vec<Loops>,
    /// Whether the sections are closed loops rather than chains.
    closed: bool,
    caps: CapSurfaces,
}

/// One loop of every section.
struct Loops {
    /// Each section's curves in space.
    curves: Vec<Vec<Arc<SpaceCurve>>>,
    /// Each section's curves as loft sections, in the same order.
    runs: Vec<Vec<LoftSection>>,
}

/// The surfaces a loft's caps lie on.
enum CapSurfaces {
    /// Each section's plane, whose normal its loop turns about.
    Planes(Vec<Arc<Placed<Surface>>>),
    /// A plane where an end's curves lie in one, otherwise [`golf_surfacing::fill`]'s surface.
    Fill,
}

/// The sections, each a profile on a plane, as [`build`] takes them. A region's outer wire and its
/// holes are its loops, matched by [`matched_loops`].
fn planar(sections: &[(Profile<'_>, Isometry<3>)]) -> Result<Input, OpError> {
    if sections.len() < 2 {
        return Err(OpError::Invalid("a loft needs two or more sections"));
    }
    // Each section's wires: a region's outer wire and then its holes, or its one chain.
    let wires = sections
        .iter()
        .map(|(profile, _)| match profile {
            Profile::Region(region) => {
                let loops = std::iter::once(&region.outer)
                    .chain(&region.holes)
                    .collect::<Vec<_>>();
                if loops.iter().any(|w| !w.closed || w.curves.is_empty()) {
                    return Err(OpError::Invalid(
                        "profile loops must be closed and have curves",
                    ));
                }
                Ok(loops)
            }
            Profile::Chain(chain) => {
                crate::extrude::profile::check_chain(chain)?;
                Ok(vec![*chain])
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let closed = wires[0][0].closed;
    if wires.iter().any(|w| w[0].closed != closed) {
        return Err(OpError::Invalid(
            "a loft's sections must be all regions or all chains",
        ));
    }
    let count = wires[0].len();
    if wires.iter().any(|w| w.len() != count) {
        return Err(OpError::Invalid("a loft's regions must have as many holes"));
    }
    let planes = sections
        .iter()
        .map(|(_, iso)| golf_spaces::Rigid::new(*iso).map(orient::plane))
        .collect::<Result<Vec<_>, _>>()?;
    // Each loop of each section: its curves on the section's plane, and as curves of their own
    // run along its wire. A region's outer wire runs anticlockwise about its plane's normal and
    // its holes clockwise, as [`build`] takes them.
    let chains = wires
        .iter()
        .zip(&planes)
        .map(|(section, plane)| {
            section
                .iter()
                .map(|wire| {
                    let mut curves = Vec::new();
                    let mut run = Vec::new();
                    for c in &wire.curves {
                        let curve =
                            Arc::new(SpaceCurve::on_surface(plane.clone(), c.pcurve.clone())?);
                        let (shape, isometry) = curve.as_free().ok_or(OpError::Unsupported(
                            "lofting curves other than lines and arcs",
                        ))?;
                        let span = c.pcurve.span();
                        run.push(LoftSection {
                            curve: shape.into_owned(),
                            isometry,
                            range: match c.reversed {
                                false => (0., span),
                                true => (span, 0.),
                            },
                        });
                        curves.push(curve);
                    }
                    Ok(Chain {
                        curves,
                        run,
                        closed: wire.closed,
                    })
                })
                .collect::<Result<Vec<_>, OpError>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Input {
        loops: matched_loops(&chains)?,
        closed,
        caps: CapSurfaces::Planes(planes),
    })
}

/// Each section's loops, its outer loop first, as loops through every section: the outer loops,
/// then each hole of the first section with the holes [`HolePlaces::matches`] pairs with it.
/// Every section has as many loops.
fn matched_loops(sections: &[Vec<Chain>]) -> Result<Vec<Loops>, OpError> {
    let count = sections.first().map_or(0, Vec::len);
    let places = sections
        .iter()
        .map(|s| HolePlaces::of(s))
        .collect::<Result<Vec<_>, _>>()?;
    // Each section's loops in the first section's order.
    let mut orders = vec![(0..count).collect_vec()];
    for pair in places.windows(2) {
        let next = pair[0].matches(&pair[1])?;
        let order = orders[orders.len() - 1].iter().map(|&k| next[k]).collect();
        orders.push(order);
    }
    Ok((0..count)
        .map(|l| {
            let (curves, runs) = sections
                .iter()
                .zip(&orders)
                .map(|(s, order)| (s[order[l]].curves.clone(), s[order[l]].run.clone()))
                .unzip();
            Loops { curves, runs }
        })
        .collect())
}

/// Where a section's holes lie.
struct HolePlaces {
    /// Each hole's box centre less the outer loop's, over the diagonal of the outer loop's box
    /// ([`golf_surfacing::Extent`]).
    offsets: Vec<Vector3>,
    /// How far each offset may be from that of the curves' own boxes, and its rounding.
    error: f64,
}

impl HolePlaces {
    /// `Invalid` when the section has holes and its outer loop has no extent or its curves have no
    /// proven bounds.
    fn of(loops: &[Chain]) -> Result<Self, OpError> {
        let Some((outer, holes)) = loops.split_first() else {
            return Ok(Self {
                offsets: Vec::new(),
                error: 0.,
            });
        };
        let unbounded = || OpError::Invalid("a lofted loop's curves need proven bounds");
        let outer = golf_surfacing::Extent::of(outer.run.iter()).ok_or_else(unbounded)?;
        let holes = holes
            .iter()
            .map(|h| golf_surfacing::Extent::of(h.run.iter()))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(unbounded)?;
        let offsets = holes
            .iter()
            .map(|h| (h.centre - outer.centre) / outer.diagonal)
            .collect_vec();
        // A coordinate of a box side is within the slack of the curves' own, so a centre is within
        // `sqrt(3)` slacks and the diagonal within twice that. The holes lie within the outer
        // loop's box, so an offset is at most half the diagonal.
        let slack = holes.iter().map(|h| h.slack).fold(0., f64::max);
        let spread = 3f64.sqrt() * (slack + 2. * outer.slack) / outer.diagonal;
        // The box's points are within half its diagonal of its centre.
        let error =
            spread + rounding::of(outer.centre.length() + outer.diagonal / 2.) / outer.diagonal;
        if !holes.is_empty() && !(error.is_finite() && offsets.iter().all(|o| o.is_finite())) {
            return Err(OpError::Invalid(
                "a lofted section with holes needs an outer loop of some extent",
            ));
        }
        Ok(Self { offsets, error })
    }

    /// For each loop of this section, its outer loop first, the loop of `next` it is matched with:
    /// each hole with the hole nearest it, where that hole is nearest it in turn.
    fn matches(&self, next: &HolePlaces) -> Result<Vec<usize>, OpError> {
        // A distance holds the rounding of both offsets, and a difference of two distances twice
        // that.
        let error = 2. * (self.error + next.error);
        let ahead = nearest(&self.offsets, &next.offsets, error)?;
        let back = nearest(&next.offsets, &self.offsets, error)?;
        if ahead.iter().enumerate().any(|(i, &j)| back[j] != i) {
            return Err(OpError::Invalid(
                "a lofted hole must lie nearest the hole of the next section that lies nearest it",
            ));
        }
        Ok(std::iter::once(0)
            .chain(ahead.iter().map(|j| j + 1))
            .collect())
    }
}

/// For each of `from`, the one of `to` nearest it, which must be nearer than any other by more than
/// `error`.
fn nearest(from: &[Vector3], to: &[Vector3], error: f64) -> Result<Vec<usize>, OpError> {
    from.iter()
        .map(|p| {
            let mut by_distance = to
                .iter()
                .map(|q| (p - q).length())
                .enumerate()
                .sorted_by(|a, b| a.1.total_cmp(&b.1));
            let Some((k, near)) = by_distance.next() else {
                return Err(OpError::Invalid("a lofted hole has no hole to join"));
            };
            match by_distance.next() {
                Some((_, next))
                    if rounding::sign(next - near, error) != rounding::Sign::Positive =>
                {
                    Err(OpError::Invalid(
                        "a lofted hole lies as near two holes of the next section",
                    ))
                }
                _ => Ok(k),
            }
        })
        .collect()
}

fn build(
    input: Input,
    matching: LoftMatching,
    path: LoftPath,
    caps: Caps,
) -> Result<Operation, OpError> {
    let groups = input
        .loops
        .iter()
        .map(|l| {
            let pieces = match input.closed {
                true => golf_surfacing::compatible(&l.runs, matching, BASE_TOLERANCE)?,
                false => golf_surfacing::compatible_open(&l.runs, matching, BASE_TOLERANCE)?,
            };
            Ok::<_, OpError>((pieces, golf_surfacing::spacing(&l.runs)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Every section's outer loop runs the way the first turns about this, and its holes the other
    // way.
    let normal = match &input.caps {
        CapSurfaces::Planes(planes) => planes[0].isometry.rotation() * Vector3::Z,
        CapSurfaces::Fill => golf_surfacing::turning(groups[0].0[0].iter().map(|p| &p.section)),
    };
    let mut operation = Operation::construction()?;
    {
        let mut edit = operation.batch()?;
        let mut shell = Vec::new();
        let mut ends = Vec::new();
        for (l, (pieces, v)) in input.loops.iter().zip(&groups) {
            let (faces, group_ends) = Lofting {
                edit: &mut edit,
                curves: &l.curves,
                closed: input.closed,
                normal,
                pieces,
                v,
            }
            .sides_and_ends(path)?;
            shell.extend(faces);
            ends.push(group_ends);
        }
        // The caps, each facing away from the section next to it.
        let (pieces, _) = &groups[0];
        let last = pieces.len() - 1;
        let centre = |j: usize| {
            let points = pieces[j].iter().map(start).collect::<Vec<_>>();
            points.iter().sum::<Vector3>() / points.len() as f64
        };
        let (before, after) = (centre(1) - centre(0), centre(last) - centre(last - 1));
        if caps == Caps::On && input.closed {
            for (j, out) in [(0, -before), (last, after)] {
                let section = groups
                    .iter()
                    .map(|(p, _)| p[j].as_slice())
                    .collect::<Vec<_>>();
                let cap = cap(&input.caps, j, &section, normal, out)?;
                let loops = ends
                    .iter()
                    .zip(cap.pcurves)
                    .map(|(group, pcurves)| {
                        let Some(end) = &group[j] else {
                            return Err(OpError::Invalid("a loft cap without its section's edges"));
                        };
                        let l = end
                            .edges
                            .iter()
                            .zip(pcurves)
                            .map(|(&(edge, against), pcurve)| {
                                Coedge::new(edge, against).with_pcurve(pcurve.map(Arc::new))
                            })
                            .collect::<Vec<_>>();
                        // Every section runs the way the first turns, about `normal`.
                        Ok(match normal.dot(out) > 0. {
                            true => l,
                            false => orient::reversed(l),
                        })
                    })
                    .collect::<Result<Vec<_>, OpError>>()?;
                shell.push(edit.add_placed_face(&cap.surface, cap.up, loops, cap.tolerance)?);
            }
        }
        let bounding = edit.add_shell(shell)?;
        edit.add_body(bounding, Vec::new(), None)?;
        edit.materialize()?;
    }
    Ok(operation)
}

/// The side faces of one loop of the sections, and its edges.
struct Lofting<'e, 'b, 'i> {
    edit: &'e mut Batch<'b>,
    /// Each section's curves in space, by a piece's `source`.
    curves: &'i [Vec<Arc<SpaceCurve>>],
    closed: bool,
    normal: Vector3,
    pieces: &'i [Vec<Piece>],
    v: &'i [f64],
}

/// A section's edges, piece by piece along its run, each with whether the run goes against it, and
/// the vertices where the pieces start, and for a chain where the last piece ends.
struct End {
    edges: Vec<(EdgeKey, bool)>,
    vertices: Vec<VertexKey>,
}

/// How far a loft face may be from a plane, cylinder or cone to be taken as it, and a skin's cap
/// from a plane, as a share of the tolerance.
const SIMPLER: f64 = 0.1;

fn start(piece: &Piece) -> Point3 {
    let s = &piece.section;
    s.isometry * s.curve.point(Umm(s.range.0))
}

fn finish(piece: &Piece) -> Point3 {
    let s = &piece.section;
    s.isometry * s.curve.point(Umm(s.range.1))
}

impl Lofting<'_, '_, '_> {
    fn end(&mut self, j: usize) -> Result<End, OpError> {
        let pieces = &self.pieces[j];
        let finish = pieces.last().filter(|_| !self.closed).map(finish);
        let mut vertices = pieces
            .iter()
            .map(start)
            .map(|p| self.edit.add_vertex(p, BASE_TOLERANCE))
            .collect::<Result<Vec<_>, _>>()?;
        // A chain that is a closed loop, in a loft of open sections, ends where it starts.
        if let Some(end) = finish {
            let closes = (end - start(&pieces[0])).length() <= BASE_TOLERANCE;
            vertices.push(match closes {
                true => vertices[0],
                false => self.edit.add_vertex(end, BASE_TOLERANCE)?,
            });
        }
        let n = vertices.len();
        let mut edges = Vec::new();
        for (k, p) in pieces.iter().enumerate() {
            let (a, b) = p.section.range;
            let against = b < a;
            let ends = match against {
                false => [vertices[k], vertices[(k + 1) % n]],
                true => [vertices[(k + 1) % n], vertices[k]],
            };
            let e = self.edit.add_placed_edge(
                &self.curves[j][p.source],
                (Umm(a.min(b)), Umm(a.max(b))),
                ends,
                BASE_TOLERANCE,
            )?;
            edges.push((e, against));
        }
        Ok(End { edges, vertices })
    }

    /// The side faces, and the edges of each section a run of them starts or ends at.
    fn sides_and_ends(
        &mut self,
        path: LoftPath,
    ) -> Result<(Vec<FaceKey>, Vec<Option<End>>), OpError> {
        let last = self.pieces.len() - 1;
        // The sections each run of side faces goes between.
        let spans = match path {
            LoftPath::Smooth => vec![(0, last)],
            LoftPath::Ruled => (0..last).map(|j| (j, j + 1)).collect(),
        };
        let mut ends = (0..=last).map(|_| None).collect::<Vec<Option<End>>>();
        for &(a, b) in &spans {
            for j in [a, b] {
                if ends[j].is_none() {
                    ends[j] = Some(self.end(j)?);
                }
            }
        }
        let mut shell = Vec::new();
        for &(a, b) in &spans {
            let (Some(low), Some(high)) = (&ends[a], &ends[b]) else {
                return Err(OpError::Invalid("a loft span without its sections' edges"));
            };
            shell.extend(self.sides(a, b, low, high)?);
        }
        Ok((shell, ends))
    }

    /// The side faces from section `a` to section `b`, through the sections between.
    fn sides(
        &mut self,
        a: usize,
        b: usize,
        low: &End,
        high: &End,
    ) -> Result<Vec<FaceKey>, OpError> {
        let last = b - a;
        let pieces_of = &self.pieces[a..=b];
        let v = &self.v[a..=b];
        let (v0, v1) = (v[0], v[last]);
        let count = pieces_of[0].len();
        let closed = self.closed;
        // The side faces' surfaces, and the edges between them, each on the face it starts.
        let pieces = (0..count)
            .map(|k| pieces_of.iter().map(|p| &p[k]).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let whole = closed && count == 1;
        let faces = golf_surfacing::loft_faces(&pieces, v, whole)?;
        let lofts = faces
            .iter()
            .map(|f| {
                Arc::new(Placed::new(
                    Surface::Loft(Box::new(f.surface.clone())),
                    golf_spaces::Rigid::IDENTITY,
                ))
            })
            .collect::<Vec<_>>();
        // A face that is a plane, cylinder or cone within a tenth of the tolerance is that surface,
        // and its tolerance holds how far the loft is from it.
        let simple = faces
            .iter()
            .map(|f| golf_surfacing::simpler(&f.surface, SIMPLER * BASE_TOLERANCE))
            .collect::<Vec<_>>();
        let surfaces = (0..count)
            .map(|k| {
                Ok::<_, OpError>(match &simple[k] {
                    Some((surface, isometry, _)) => Arc::new(Placed::new(
                        surface.clone(),
                        golf_spaces::Rigid::new(*isometry)?,
                    )),
                    None => lofts[k].clone(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        // A ruling beside a face that became a simpler surface is a line, which it is between two
        // sections; otherwise it is the loft's own isocurve, as OCCT has it.
        // Ruling `k` is where piece `k` starts, and for a chain ruling `count` where the last
        // piece ends.
        let rulings_count = match closed {
            true => count,
            false => count + 1,
        };
        let beside = |k: usize| match closed {
            true => [Some(k), Some((k + count - 1) % count)],
            false => [(k < count).then_some(k), k.checked_sub(1)],
        };
        let straight = |k: usize| {
            last == 1
                && beside(k)
                    .into_iter()
                    .flatten()
                    .any(|face| simple[face].is_some())
        };
        let at_ruling = |j: usize, k: usize| match k < count {
            true => start(&pieces_of[j][k]),
            false => finish(&pieces_of[j][count - 1]),
        };
        // A face round whole closed sections has no ruling.
        let rulings = match whole {
            true => Vec::new(),
            false => (0..rulings_count)
                .map(|k| {
                    let curve = match straight(k) {
                        true => {
                            let (p, q) = (at_ruling(0, k), at_ruling(last, k));
                            let (line, isometry) = golf_core::geometry::Line::between(&p, &q)?;
                            SpaceCurve::free(
                                golf_core::geometry::Curve::Line(line),
                                golf_spaces::Rigid::new(isometry)?,
                            )
                        }
                        false => {
                            // On the face it starts, or for a chain's last ruling the face it ends.
                            let (face, u) = match k < count {
                                true => (k, 0.),
                                false => (count - 1, faces[count - 1].surface.length()),
                            };
                            let pcurve = line_pcurve(Point2::new(u, v0), Point2::new(u, v1))?;
                            SpaceCurve::on_surface(lofts[face].clone(), pcurve)?
                        }
                    };
                    let span = curve.span();
                    Ok(self.edit.add_placed_edge(
                        &curve,
                        (Umm(0.), Umm(span)),
                        [low.vertices[k], high.vertices[k]],
                        BASE_TOLERANCE,
                    )?)
                })
                .collect::<Result<Vec<_>, OpError>>()?,
        };
        let mut shell = Vec::new();
        for k in 0..count {
            let next = (k + 1) % rulings_count;
            let length = faces[k].surface.length();
            // A loft's own pcurves hold only on the loft; on a simpler surface they are fitted.
            let on_loft = simple[k].is_none();
            let coedge = |edge, reversed, pcurve| {
                Coedge::new(edge, reversed).with_pcurve(on_loft.then(|| Arc::new(pcurve)))
            };
            let (lower, low_against) = low.edges[k];
            let (higher, high_against) = high.edges[k];
            let along_low = coedge(lower, low_against, faces[k].pcurves[0].clone());
            let along_high = coedge(higher, !high_against, faces[k].pcurves[last].clone());
            // Along the first section, up the ruling at the piece's end, back along the last
            // section, down the ruling at its start: anticlockwise in the face's parameters.
            // A straight ruling runs at its own length, not the loft's `v`, so its pcurve is fitted.
            let ruling = |at_ruling: usize, reversed, at: f64| -> Result<Coedge, OpError> {
                let edge = rulings[at_ruling];
                Ok(match straight(at_ruling) {
                    true => Coedge::new(edge, reversed),
                    false => coedge(
                        edge,
                        reversed,
                        line_pcurve(Point2::new(at, v0), Point2::new(at, v1))?,
                    ),
                })
            };
            let mut loops = match whole {
                true => vec![vec![along_low], vec![along_high]],
                false => vec![vec![
                    along_low,
                    ruling(next, false, length)?,
                    along_high,
                    ruling(k, true, 0.)?,
                ]],
            };
            // The solid is to the left of the first section's run, about `normal`.
            let p = &pieces_of[0][k].section;
            let (ta, tb) = p.range;
            let t = Umm((ta + tb) / 2.);
            let along = p.isometry.rotation() * p.curve.tangent(t) * (tb - ta).signum();
            let at = p.isometry * p.curve.point(t);
            // The loops run anticlockwise in the loft's parameters, so the loft decides whether
            // they are turned; the face's own surface decides its sense.
            let out = along.cross(self.normal);
            if !orient::same_sense(&lofts[k], at, out)? {
                loops = loops.into_iter().map(orient::reversed).collect();
            }
            let same = orient::same_sense(&surfaces[k], at, out)?;
            let tolerance = simple[k]
                .as_ref()
                .map_or(BASE_TOLERANCE, |(_, _, d)| BASE_TOLERANCE.max(d.bound()));
            shell.push(
                self.edit
                    .add_placed_face(&surfaces[k], same, loops, tolerance)?,
            );
        }
        Ok(shell)
    }
}

/// The cap across section `j`, whose loops' pieces are `section`, the outer loop's first, facing
/// `out`, for loops that run as the first turns about `normal`.
fn cap(
    caps: &CapSurfaces,
    j: usize,
    section: &[&[Piece]],
    normal: Vector3,
    out: Vector3,
) -> Result<CapFace, OpError> {
    let none = || {
        section
            .iter()
            .map(|l| vec![None; l.len()])
            .collect::<Vec<_>>()
    };
    match caps {
        CapSurfaces::Planes(planes) => {
            let plane = planes[j].clone();
            let up = (plane.isometry.rotation() * Vector3::Z).dot(out) > 0.;
            Ok(CapFace {
                surface: plane,
                up,
                tolerance: BASE_TOLERANCE,
                pcurves: none(),
            })
        }
        CapSurfaces::Fill => {
            let outer = section[0];
            let turning = golf_surfacing::turning(outer.iter().map(|p| &p.section));
            let all = section
                .iter()
                .flat_map(|l| l.iter().map(|p| &p.section))
                .collect::<Vec<_>>();
            // The cap's normal is out of the solid where the loop, which runs as the first
            // section turns about `normal`, runs anticlockwise about it.
            let outward = normal.dot(out) > 0.;
            if let Some(plane) = plane_through(&all, turning)? {
                let along = (plane.isometry.rotation * Vector3::Z).dot(normal) > 0.;
                return Ok(CapFace {
                    surface: orient::plane(golf_spaces::Rigid::new(plane.isometry)?),
                    up: along == outward,
                    tolerance: BASE_TOLERANCE.max(plane.off),
                    pcurves: none(),
                });
            }
            if section.len() > 1 {
                return Err(OpError::Unsupported("a cap with holes that is not planar"));
            }
            let pieces = outer;
            let sections = pieces.iter().map(|p| &p.section).collect::<Vec<_>>();
            let (curves, gap) = meeting(pieces)?;
            // A side starts wherever the section's curve changes: at its curves' joints.
            let n = pieces.len();
            let joints = (0..n)
                .filter(|&k| pieces[k].source != pieces[(k + n - 1) % n].source)
                .collect::<Vec<_>>();
            let fill = golf_surfacing::fill(&curves, &joints, turning)?;
            let along =
                (fill.sign == golf_core::nurbs::NormalSign::Along) == (turning.dot(normal) > 0.);
            let pcurves = fill
                .sides
                .iter()
                .zip(&sections)
                .map(|(side, s)| side_pcurve(side, s.range).map(Some))
                .collect::<Result<Vec<_>, _>>()?;
            let surface = Arc::new(Placed::new(
                Surface::Nurbs(golf_core::geometry::NurbsSurface::new(fill.surface)),
                golf_spaces::Rigid::IDENTITY,
            ));
            Ok(CapFace {
                surface,
                up: along == outward,
                tolerance: BASE_TOLERANCE.max(gap),
                pcurves: vec![pcurves],
            })
        }
    }
}

/// A cap's surface, whether its normal points out of the solid, its tolerance, and the pcurve on it
/// of each piece of each loop of its section, where it is known.
struct CapFace {
    surface: Arc<Placed<Surface>>,
    up: bool,
    tolerance: f64,
    pcurves: Vec<Vec<Option<golf_core::geometry::Pcurve>>>,
}

/// The plane a section's curves lie in, its z along the direction they turn about, and how far
/// from it they are at most.
struct Planar {
    isometry: Isometry<3>,
    off: f64,
}

/// The plane through the section's curves, which turn about `turning`, where they are within a
/// tenth of the tolerance of it: proven from the control points of each curve that is exactly a
/// NURBS curve, and from [`Curve::deviation`] of the whole curve otherwise.
fn plane_through(sections: &[&LoftSection], turning: Vector3) -> Result<Option<Planar>, OpError> {
    let Some(normal) = turning.try_normalize() else {
        return Ok(None);
    };
    let starts = sections
        .iter()
        .map(|s| s.isometry * s.curve.point(Umm(s.range.0)))
        .collect::<Vec<_>>();
    let centre = starts.iter().sum::<Vector3>() / starts.len() as f64;
    let most = SIMPLER * BASE_TOLERANCE;
    let mut off = 0f64;
    for s in sections {
        let from_plane = match placed_nurbs(s) {
            // A curve lies within the hull of its control points.
            Ok(curve) => curve
                .control_points()
                .map(|p| (p - centre).dot(normal).abs())
                .fold(0., f64::max),
            Err(_) => {
                let flat = golf_core::geometry::Flat::Plane {
                    point: s.isometry.inverse_transform_point(centre),
                    normal: s.isometry.rotation().inverse() * normal,
                };
                match s.curve.deviation(&flat, SIMPLER * most) {
                    Ok(d) => d,
                    Err(_) => return Ok(None),
                }
            }
        };
        off = off.max(from_plane);
        if off > most {
            return Ok(None);
        }
    }
    Ok(Some(Planar {
        isometry: golf_core::geometry::isometry_from_axes(
            centre,
            normal,
            orient::any_square(normal),
        )?,
        off,
    }))
}

/// The pieces as NURBS curves that meet exactly: each curve's ends moved to the vertices where the
/// pieces meet, and the most that moves a curve. Moving an end control point by `g` moves the curve
/// by at most `g` times that point's weight over the least weight.
fn meeting(pieces: &[Piece]) -> Result<(Vec<Spline<Vector3>>, f64), OpError> {
    let n = pieces.len();
    let mut gap = 0f64;
    let curves = (0..n)
        .map(|k| {
            let curve = placed_nurbs(&pieces[k].section)?;
            let ends = [start(&pieces[k]), start(&pieces[(k + 1) % n])];
            let weights = curve.homogeneous();
            let least = weights
                .iter()
                .map(|h| h.weight)
                .fold(f64::INFINITY, f64::min);
            let [first, last] = [weights[0], weights[weights.len() - 1]];
            for (h, at) in [(first, ends[0]), (last, ends[1])] {
                gap = gap.max((h.point() - at).length() * h.weight / least);
            }
            curve
                .with_end_point(golf_core::nurbs::CurveEnd::Start, ends[0])
                .and_then(|c| c.with_end_point(golf_core::nurbs::CurveEnd::End, ends[1]))
                .map_err(OpError::from)
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    Ok((curves, gap))
}

/// The exact pcurve of a piece over `range` of its edge's `u` along the side of a cap that `side`
/// gives: the line the side runs along, at the rate its map gives. The piece's curve given to
/// [`golf_surfacing::fill`] ran over its parameters at the edge's `u`, from `range.0` to `range.1`.
fn side_pcurve(
    side: &golf_surfacing::Side,
    (a, b): (f64, f64),
) -> Result<golf_core::geometry::Pcurve, OpError> {
    let (line, isometry) = golf_core::geometry::Line::between(&side.from, &side.to)?;
    let length = line.length();
    let map = &side.map;
    let (lo, hi) = map.domain();
    let u = |t: f64| a + (b - a) * (t - lo) / (hi - lo);
    let mut knots = map
        .knots()
        .knots()
        .iter()
        .map(|&t| u(t))
        .collect::<Vec<_>>();
    let mut points = map
        .homogeneous()
        .iter()
        .map(|h| golf_core::nurbs::Homogeneous::new(h.point() * length, h.weight))
        .collect::<Vec<_>>();
    if b < a {
        knots.reverse();
        points.reverse();
    }
    let map =
        Spline::from_homogeneous(golf_core::nurbs::KnotVector::new(knots, 1, false)?, points)?;
    let curve = golf_core::geometry::Mapped::new(Curve::Line(line), map)?;
    Ok(golf_core::geometry::Pcurve::at_origin(
        Curve::Mapped(curve),
        golf_spaces::Rigid::new(isometry)?,
        a.min(b),
    )?)
}

/// The section as a NURBS curve where its curve is an arc of a circle or an ellipse: the same
/// points, its `u` the NURBS curve's own parameter. A cap's pcurve on such a curve is then exact;
/// with `u` as length along an arc, it could not be rational.
fn arc_as_nurbs(s: &LoftSection) -> Result<LoftSection, OpError> {
    if !matches!(s.curve, Curve::Circle(_) | Curve::Ellipse(_)) {
        return Ok(s.clone());
    }
    let local = local_nurbs(&s.curve, s.range)?;
    let curve = golf_core::geometry::NurbsCurve::new(local)?;
    let span = curve.span();
    Ok(LoftSection {
        curve: Curve::Nurbs(curve),
        isometry: s.isometry,
        range: match s.range.0 > s.range.1 {
            true => (span, 0.),
            false => (0., span),
        },
    })
}

/// The section's curve over its range as a NURBS curve in space, run the way the range runs:
/// exact for lines, arcs of circles and ellipses, polylines and NURBS curves.
fn placed_nurbs(s: &LoftSection) -> Result<Spline<Vector3>, OpError> {
    let local = local_nurbs(&s.curve, s.range)?;
    let local = match s.range.0 > s.range.1 {
        true => local.reversed(),
        false => local,
    };
    local.mapped(|p| s.isometry * p).map_err(OpError::from)
}

/// `curve` over `range` of its `u`, low end first, as a NURBS curve in the curve's own frame:
/// exact for lines, arcs of circles and ellipses, polylines and NURBS curves.
pub(crate) fn local_nurbs(
    curve: &Curve<Vector3>,
    (a, b): (f64, f64),
) -> Result<Spline<Vector3>, OpError> {
    let (lo, hi) = (a.min(b), a.max(b));
    let local = match curve {
        Curve::Line(_) => Spline::bezier(vec![Vector3::X * lo, Vector3::X * hi])?,
        Curve::Circle(c) => {
            // `u` is length along the circle, turning towards the second axis where its arc is
            // positive.
            let (r, turn) = (c.radius(), c.arc().signum());
            Spline::arc(
                Vector3::ZERO,
                [Vector3::X * r, Vector3::Y * r],
                turn * lo / r,
                turn * hi / r,
                false,
            )?
        }
        Curve::Ellipse(e) => {
            // `θ = start ± u / scale`, and the point is `(x cos θ, y sin θ)`: an arc of a circle
            // stretched along its axes, which is exact as a NURBS curve.
            let angle = |u: f64| e.start() + e.arc().signum() * u / e.scale();
            Spline::arc(
                Vector3::ZERO,
                [Vector3::X * e.x_radius(), Vector3::Y * e.y_radius()],
                angle(lo),
                angle(hi),
                false,
            )?
        }
        Curve::Polyline(l) => {
            let corners = l.corners();
            let knots = std::iter::once(corners[0])
                .chain(corners.iter().copied())
                .chain(std::iter::once(corners[corners.len() - 1]))
                .collect();
            Spline::new(
                golf_core::nurbs::KnotVector::new(knots, 1, false)?,
                l.points().to_vec(),
                None,
            )
            .and_then(|c| c.segment(lo, hi))?
        }
        Curve::Nurbs(n) => n.spline().segment(lo, hi)?,
        _ => {
            return Err(OpError::Unsupported(
                "a cap across curves that are not planar, other than lines, arcs of circles and \
                 ellipses, polylines and NURBS curves",
            ));
        }
    };
    Ok(local)
}
