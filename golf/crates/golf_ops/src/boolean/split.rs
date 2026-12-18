/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part's faces cut along curves given on them, with every region of each kept.

use std::collections::BTreeMap;
use std::sync::Arc;

use golf_core::geometry::CoedgeKind;
use golf_core::geometry::Domain;
use golf_core::geometry::DomainCoedge;
use golf_core::geometry::DomainCovertex;
use golf_core::geometry::DomainLoop;
use golf_core::geometry::EdgeId;
use golf_core::geometry::Location;
use golf_core::geometry::LoopKind;
use golf_core::geometry::Pcurve;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::intersections;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::Point3;

use super::FaceId;
use super::OperandEdge;
use super::arrange;
use super::body_groups::FaceOrigin;
use super::body_groups::Groups;
use super::build;
use super::mapping::Mapping;
use super::marks::MarkSections;
use super::marks::loose_marks;
use super::sections;
use super::sections::Found;
use super::sections::Section;
use super::sections::SectionCurve;
use super::tolerances::Own;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::check::Containment;
use crate::check::Empty;
use crate::split::FaceCut;

/// Cuts each face of `cuts` along its curves in the operation's part, keeping every region, and
/// returns the edges made along the curves and the key of the part the faces are sources in.
/// Validates the result.
pub(crate) fn split_faces(
    operation: &mut Operation,
    cuts: &[FaceCut],
    tolerance: f64,
) -> Result<(Vec<EdgeKey>, golf_core::part::PartKey), OpError> {
    let part = operation.part()?;
    if part.owners().nth(1).is_some() {
        let input = part.key();
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for cut in cuts {
            groups
                .entry(crate::solids::face_owner(part, cut.face)?)
                .or_default()
                .push(cut.clone());
        }
        let mut edges = Vec::new();
        let mut cut = false;
        for (owner, group) in groups {
            let (made, found) =
                operation.with_owners(&[owner], |op| split_in_frame(op, &group, tolerance))?;
            edges.extend(made);
            cut |= found;
        }
        if !cut {
            return Err(MISSED);
        }
        edges.sort();
        return Ok((edges, input));
    }
    let input = part.key();
    let (edges, cut) = split_in_frame(operation, cuts, tolerance)?;
    if !cut {
        return Err(MISSED);
    }
    Ok((edges, input))
}

/// The edges made along the cuts in the owners' frame, and whether any cut has a part inside its
/// face: a part that bounds no region becomes a mark and makes no edge.
fn split_in_frame(
    operation: &mut Operation,
    cuts: &[FaceCut],
    tolerance: f64,
) -> Result<(Vec<EdgeKey>, bool), OpError> {
    operation.step(|operation| {
        let tolerances = Tolerances::new(tolerance.max(golf_core::part::BASE_TOLERANCE));
        // The cuts are in the faces' parameters, which expressing an owner in another frame keeps.
        let part = operation.part()?;
        let frame = part
            .owners()
            .next()
            .map(|o| part.owner_placement(o))
            .transpose()?
            .unwrap_or_else(golf_core::geometry::BodyPlacement::identity);
        if !super::in_frame(part, frame)? {
            operation.express_in_frame(frame)?;
        }
        let model = crate::read_snapshot(operation)?;
        let empty = Part::new()?;
        let operands = [&*model, &empty];
        let mut found = sections::Builder::new(
            operands.map(|part| part.view()),
            tolerances,
            Mapping::default(),
        )?
        .into_found();
        add_sections(&mut found, &model, cuts, tolerances)?;
        if found.sections.is_empty() {
            return Ok((Vec::new(), false));
        }
        for list in found.splits.values_mut() {
            list.sort_by(super::cmp_f64_first);
            list.dedup_by(|x, y| x.1 == y.1);
        }
        let marks = super::marks::add_marks(&mut found, operands, 0, tolerances)?;
        let edges = cut_all(operation, operands, &mut found, tolerances, None, &marks)?;
        // Every owner was expressed in `frame`, so one at the identity is new.
        super::place_new_owners(operation, frame, |_| true)?;
        Ok((edges, true))
    })
}

/// Cuts every face of `operands[0]`, a snapshot of the operation's part, along the sections of
/// `found` on it, keeping every region, and returns the edges made along the sections, in key
/// order. A part of a section that bounds no region, as one that ends inside its face, becomes a
/// mark of the region it lies in, as do the parts of the faces' marks in `marks` that bound none.
/// Validates the result against both operands.
pub(super) fn cut_all(
    operation: &mut Operation,
    operands: [&Part; 2],
    found: &mut Found,
    tolerances: Tolerances,
    sources: Option<&super::Copied>,
    marks: &MarkSections,
) -> Result<Vec<EdgeKey>, OpError> {
    let model = operands[0];
    let mut regions = Vec::new();
    let mut placed = Vec::new();
    let mut narrow = Vec::new();
    for (f, face) in model.faces() {
        let id = FaceId(0, f);
        let cut = found.on(id).next().is_some()
            || face
                .loops()
                .iter()
                .flatten()
                .any(|c| found.splits.contains_key(&OperandEdge(0, c.edge_key())));
        if !cut {
            // A face nothing cuts stays as it is; its region's boundary is not read.
            regions.push(arrange::Region {
                face: id,
                loops: Vec::new(),
                inside: Point3::ZERO,
                domains: Vec::new(),
                across: Vec::new(),
            });
            continue;
        }
        if is_mesh(model, f)? {
            return Err(MESH);
        }
        let epsilon = face_epsilon(model, id, found, tolerances);
        let mut loose = Vec::new();
        regions.extend(arrange::regions(
            operands,
            id,
            found,
            epsilon,
            tolerances,
            arrange::LooseParts::Imprint(&mut loose),
            &mut narrow,
        )?);
        super::marks::check_loose(found, operands, f, &loose, marks, epsilon, tolerances)?;
        placed.extend(loose_marks(found, f, &loose, marks, true)?);
        // Where a part that becomes a mark ends on the face's boundary, the result keeps a vertex.
        for &(s, from, to) in &loose {
            let section = &found.sections[s];
            let reach = tolerances.reach(Own::of(section.tolerance));
            let ends = [from, to]
                .into_iter()
                .filter_map(|u| section.point(operands.map(|part| part.view()), u))
                .map(|p| (p, reach))
                .collect::<Vec<_>>();
            found.kept_points.extend(ends);
        }
    }
    super::drop_across_narrow(operands, &mut regions, &narrow)?;
    let found = &*found;
    let kept = regions
        .iter()
        .map(|region| (region, false, false))
        .collect::<Vec<_>>();
    let origins = build::build(
        operation,
        operands,
        &kept,
        &one_group(model),
        found,
        tolerances,
        build::Assembly::Split(sources),
    )?;
    crate::marks::place_marks(operation, model, &origins.3, &marks.faces, placed)?;
    crate::check::validate_from(operation, Empty::Refused, Containment::Refused, &operands)?;
    let mut edges = origins.2.into_iter().collect::<Vec<_>>();
    edges.sort();
    Ok(edges)
}

/// Cuts every face of `operands[0]`, a snapshot of the operation's part, along the sections of
/// `found` on it, and keeps the regions that the Boolean `op` with `operands[1]`, which must be
/// closed, keeps of them, unflipped and unmerged. The marks of the faces cut are carried as
/// [`cut_all`] carries them. The result's shells may be open; the caller makes it valid.
pub(super) fn cut_kept(
    operation: &mut Operation,
    operands: [&Part; 2],
    found: &mut Found,
    tolerances: Tolerances,
    op: super::BooleanOp,
) -> Result<(), OpError> {
    let marks = super::marks::add_marks(found, operands, 0, tolerances)?;
    let found = &*found;
    let (regions, loose) = super::all_regions(operands, &[0], found, tolerances)?;
    let (mark_loose, loose) = loose
        .into_iter()
        .partition::<Vec<_>, _>(|&(s, ..)| marks.holds(s));
    if super::loose_bounds(&regions, &loose, found) {
        return Err(super::LOOSE_BOUNDS);
    }
    let sides = super::classify::classify(operands, &regions, found, tolerances)?;
    let kept = regions
        .iter()
        .zip(sides)
        .filter(|&(region, side)| golf_sketch::keeps(op.combine(), region.face.0, side).is_some())
        .map(|(region, _)| (region, false, false))
        .collect::<Vec<_>>();
    if kept.is_empty() {
        return crate::solids::retain_shells(operation, &[]);
    }
    let origins = build::build(
        operation,
        operands,
        &kept,
        &one_group(operands[0]),
        found,
        tolerances,
        build::Assembly::Split(None),
    )?;
    let placed = marks
        .faces
        .iter()
        .map(|&f| loose_marks(found, f, &mark_loose, &marks, false))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    crate::marks::place_marks(operation, operands[0], &origins.3, &marks.faces, placed)
}

/// Every face of `model`, the first operand, in one group with no target body.
fn one_group(model: &Part) -> Groups {
    Groups {
        faces: model
            .faces()
            .map(|(f, _)| {
                let origin = FaceOrigin {
                    group: 0,
                    target: None,
                    default_colour: None,
                    explicit: false,
                };
                (FaceId(0, f), origin)
            })
            .collect(),
        members: Vec::new(),
    }
}

const MISSED: OpError = OpError::Invalid("no curve has a part inside its face");

const MESH: OpError = OpError::Unsupported("splitting mesh faces");

fn is_mesh(part: &Part, face: FaceKey) -> Result<bool, OpError> {
    Ok(matches!(
        part.face(face)?.surface_local().as_geometry(),
        Surface::Mesh(_)
    ))
}

/// The distance in the parameters of face `face` of `part`, its operand, within which ends of
/// curves are one node, as the Boolean takes it.
pub(super) fn face_epsilon(
    part: &Part,
    face: FaceId,
    found: &Found,
    tolerances: Tolerances,
) -> f64 {
    let local = Own::of(tolerances.base()).looser(found.owns.face(face.0, face.1));
    let size = part
        .face(face.1)
        .ok()
        .and_then(|q| q.domain().ok()?.parametric()?.domain.interior())
        .map_or(f64::INFINITY, |i| i.shortest_coedge.min(2. * i.clearance));
    tolerances.face_epsilon(local, size)
}

/// The shares of the way along a part of a cut at which it is looked for inside its face: the
/// middle and quarters, then two shares no small fraction is near.
const INSIDE_SHARES: [f64; 5] = [0.5, 0.25, 0.75, 0.381_966, 0.618_034];

/// A cut raised onto its face's surface: the curve, its zero-origin pcurve sharing the curve's
/// `u`, and the range of the cut in that `u`.
struct Raised {
    curve: Arc<SpaceCurve>,
    pcurve: Pcurve,
    range: (f64, f64),
}

/// Adds to `found` each part of each cut inside its face as a section, and where the parts end
/// on the face's edges as splits of them.
fn add_sections(
    found: &mut Found,
    part: &Part,
    cuts: &[FaceCut],
    tolerances: Tolerances,
) -> Result<(), OpError> {
    let by_face = cuts
        .iter()
        .fold(BTreeMap::<FaceKey, Vec<&FaceCut>>::new(), |mut map, cut| {
            map.entry(cut.face).or_default().push(cut);
            map
        });
    for (face, cuts) in by_face {
        if is_mesh(part, face)? {
            return Err(MESH);
        }
        let record = part.face(face)?;
        let surface = record.owned_surface_local();
        let raised = cuts
            .iter()
            .map(|cut| raise(&surface, cut))
            .collect::<Result<Vec<_>, _>>()?;
        if raised.iter().any(crosses_itself) {
            return Err(OpError::Invalid("a curve that cuts a face crosses itself"));
        }
        let mut stops = vec![Vec::<(f64, usize)>::new(); raised.len()];
        for e in record.edges_uncached() {
            let edge = part.edge_record(e)?;
            let own = found.owns.edge(0, e);
            let reach = tolerances.reach(own);
            let (from, to) = edge.range();
            let near = Tolerances::same_parameter(to.0 - from.0);
            let ends = edge.ends();
            for (i, cut) in raised.iter().enumerate() {
                let meets = intersections(
                    &cut.curve.borrowed(),
                    cut.range,
                    &edge.curve_local(),
                    (from.0, to.0),
                    reach,
                );
                for (a, b) in meets.iter().flat_map(meeting_parameters) {
                    let vertex = |v| {
                        found
                            .vertices
                            .get(&(0, v))
                            .copied()
                            .ok_or(OpError::Invalid("an edge's end has no vertex"))
                    };
                    let point = if (b - from.0).abs() <= near {
                        vertex(ends[0])?
                    } else if (to.0 - b).abs() <= near {
                        vertex(ends[1])?
                    } else {
                        let p = edge.curve_local().point(Umm(b));
                        let id = found.points.id_within(p, own);
                        found
                            .splits
                            .entry(OperandEdge(0, e))
                            .or_default()
                            .push((b, id));
                        id
                    };
                    stops[i].push((a, point));
                }
            }
        }
        let own = Own::of(tolerances.base());
        for i in 0..raised.len() {
            for j in i + 1..raised.len() {
                let (x, y) = (&raised[i], &raised[j]);
                let meets = intersections(
                    &x.curve.borrowed(),
                    x.range,
                    &y.curve.borrowed(),
                    y.range,
                    tolerances.reach(own),
                );
                for (a, b) in meets.iter().flat_map(meeting_parameters) {
                    let id = found.points.id_within(x.curve.point(Umm(a)), own);
                    stops[i].push((a, id));
                    stops[j].push((b, id));
                }
            }
        }
        let g = sections::geometry(part.view(), face)
            .ok_or(OpError::Invalid("a face with no domain"))?;
        let periods = g.surface.geometry.periods();
        let epsilon = face_epsilon(part, FaceId(0, face), found, tolerances);
        // A point may fall on a side of the domain's window, which is no edge, so the first point
        // along the part that is not on the boundary decides.
        let inside = |cut: &Raised, (lo, hi): (f64, f64)| {
            INSIDE_SHARES
                .iter()
                .map(|share| {
                    let uv = cut.pcurve.point(Umm(lo + (hi - lo) * share));
                    g.domain
                        .locate(g.domain.in_period_window(periods, uv), epsilon)
                })
                .find(|&at| at != Location::On)
                == Some(Location::Inside)
        };
        for (cut, stops) in raised.iter().zip(stops) {
            // A cut wholly inside the face can have two free ends even with no stops.
            let closed = (cut.curve.point(Umm(cut.range.0)) - cut.curve.point(Umm(cut.range.1)))
                .length()
                <= tolerances.base();
            let sections = pieces(found, cut, stops, closed, tolerances)
                .into_iter()
                .filter(|&(range, _)| inside(cut, range))
                .map(|(range, ends)| {
                    let [start, end] = ends;
                    let closed = closed && range == cut.range && start.is_none() && end.is_none();
                    // An end inside the face is a point of its own: the part bounds no region
                    // and becomes a mark.
                    let mut end_point = |end: Option<usize>, at: f64| match end {
                        Some(id) => id,
                        None => found.points.id_within(cut.curve.point(Umm(at)), own),
                    };
                    let ends = match closed {
                        true => {
                            let id = end_point(start, range.0);
                            [id, id]
                        }
                        false => [end_point(start, range.0), end_point(end, range.1)],
                    };
                    Section {
                        curve: SectionCurve::New(cut.curve.clone()),
                        range,
                        ends,
                        closed,
                        cuts: vec![(FaceId(0, face), FaceId(0, face), cut.pcurve.clone())],
                        tolerance: tolerances.base(),
                        touching: false,
                        apart: None,
                    }
                })
                .collect::<Vec<_>>();
            found.sections.extend(sections);
        }
    }
    Ok(())
}

fn raise(
    surface: &Arc<golf_core::geometry::Placed<Surface>>,
    cut: &FaceCut,
) -> Result<Raised, OpError> {
    let origin = cut.curve.origin();
    let pcurve = (*cut.curve).clone().rebased();
    let range = (cut.range.0 - origin, cut.range.1 - origin);
    if range.0.partial_cmp(&range.1) != Some(std::cmp::Ordering::Less) {
        return Err(OpError::Invalid("a curve's range must increase"));
    }
    let curve = SpaceCurve::on_surface(surface.clone(), pcurve.clone())?;
    Ok(Raised {
        curve: Arc::new(curve),
        pcurve,
        range,
    })
}

/// Where two curves meet, on each: at a point, or at both ends of a stretch along each other.
fn meeting_parameters<V>(meet: &Meet<V>) -> impl Iterator<Item = (f64, f64)> + use<V> {
    meet.on_a().zip(meet.on_b())
}

/// Whether the cut's pcurve crosses itself in the face's parameters.
fn crosses_itself(cut: &Raised) -> bool {
    let (from, to) = cut.range;
    let coedge = DomainCoedge {
        kind: CoedgeKind::Edge {
            edge: EdgeId(0),
            reversed: false,
            range: Some((Umm(from), Umm(to))),
        },
        pcurve: cut.pcurve.clone(),
        start: DomainCovertex {
            uv: cut.pcurve.point(Umm(from)).0,
            vertex: None,
        },
    };
    Domain::new(vec![DomainLoop {
        kind: LoopKind::Outer,
        coedges: vec![coedge],
    }])
    .loops_cross()
}

/// A part of a cut: its parameter range and the points it starts and ends at.
type CutPart = ((f64, f64), [Option<usize>; 2]);

/// The cut in parts between its stops, each with the points it starts and ends at; `None` at an
/// end of the cut's range that is no stop. Where the cut is closed and has stops, its start is a
/// point both its end parts reach.
fn pieces(
    found: &mut Found,
    cut: &Raised,
    mut stops: Vec<(f64, usize)>,
    closed: bool,
    tolerances: Tolerances,
) -> Vec<CutPart> {
    let (from, to) = cut.range;
    let near = Tolerances::same_parameter(to - from);
    stops.sort_by(super::cmp_f64_first);
    let mut merged = Vec::<(f64, usize)>::new();
    for (t, id) in stops {
        match merged.last() {
            Some(&(last, other)) if t - last <= near => found.points.join(id, other),
            _ => merged.push((t.clamp(from, to), id)),
        }
    }
    let at_start = merged.first().filter(|&&(t, _)| t - from <= near);
    let at_end = merged.last().filter(|&&(t, _)| to - t <= near);
    let wrap = match (closed && !merged.is_empty(), at_start, at_end) {
        (false, ..) => None,
        (true, Some(&(_, id)), _) | (true, None, Some(&(_, id))) => Some(id),
        (true, None, None) => Some(
            found
                .points
                .id_within(cut.curve.point(Umm(from)), Own::of(tolerances.base())),
        ),
    };
    let nodes = at_start
        .is_none()
        .then_some((from, wrap))
        .into_iter()
        .chain(merged.iter().map(|&(t, id)| (t, Some(id))))
        .chain(at_end.is_none().then_some((to, wrap)))
        .collect::<Vec<_>>();
    nodes
        .windows(2)
        .filter(|w| w[1].0 - w[0].0 > near)
        .map(|w| ((w[0].0, w[1].0), [w[0].1, w[1].1]))
        .collect()
}
