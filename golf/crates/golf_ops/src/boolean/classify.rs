/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which side of the other part each region is on.
//!
//! - A region on a face of the other part, inside it and within the faces' tolerance of its
//!   surface, is on it, the same way round or the other.
//! - A region beside a section is inside where the direction into it points against the other
//!   face's outward normal there; beside a section that bounds where two faces are one, where it
//!   lies behind the other face's surface.
//! - Regions of one operand joined by an edge, not a section, are on the same side, as are regions
//!   of one face either side of a section along which the faces only touch.
//! - Any left are tested by counting where a ray from a point inside them, on no face of the other
//!   part, crosses the other part's faces. A region with no such point among those tried lies on
//!   the face of the other part its point touches.

use core::f64::consts::SQRT_2;
use core::f64::consts::TAU;
use std::collections::HashMap;

use golf_core::geometry::FaceWalls;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::FaceId;
use super::OperandEdge;
use super::Side;
use super::arrange::PieceKind;
use super::arrange::Region;
use super::arrange::points_inside;
use super::mapping::EdgeAlong;
use super::sections::Found;
use super::sections::SectionCurve;
use super::sections::geometry;
use super::sections::on_surface;
use super::tolerances::Own;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::assemble::join;
use crate::assemble::root;

/// The refusal of a region of one operand to be classified against the other where that holds a
/// sheet, a wire or an open body.
const AGAINST_OPEN: OpError =
    OpError::Unsupported("classifying a region against a part that is not closed");

/// Which side of the other operand each region is on. The other operand of every region must be
/// closed: its bodies' shells closed, and no sheets or wires.
pub(crate) fn classify(
    operands: [&Part; 2],
    regions: &[Region],
    found: &Found,
    tolerances: Tolerances,
) -> Result<Vec<Side>, OpError> {
    // Regions are classified only against a closed operand: a sheet has no inside or outside.
    for (o, operand) in operands.into_iter().enumerate() {
        if regions.iter().any(|r| r.face.0 != o) && !super::solids_only(operand)? {
            return Err(AGAINST_OPEN);
        }
    }
    let tolerance = tolerances.base();
    let mut sides: Vec<Option<Side>> = vec![None; regions.len()];
    // On a face of the other part.
    for (i, r) in regions.iter().enumerate() {
        for &(fa, fb, same) in &found.coincident {
            let other = match (r.face == fa, r.face == fb) {
                (true, _) => fb,
                (_, true) => fa,
                _ => continue,
            };
            let Some(g) = geometry(operands[other.0].view(), other.1) else {
                continue;
            };
            // On the other face's surface too, not only inside it where projected: the surface
            // may end before the region does, or move away from the region's.
            let reach = found
                .owns
                .faces(fa, fb)
                .looser(Own::of(tolerance))
                .bounded();
            // The point may lie on the other face's seam, its window's end, where a test without
            // the parameters' rounding finds it outside both copies. The other face's other
            // boundaries are sections, which no region's inside point lies on.
            let rounding = g
                .uv(&r.inside)
                .map_or(0., |uv| rounding::of(rounding::size_of([uv])));
            if on_surface(g.surface, &r.inside, reach) && g.contains(&r.inside, rounding) {
                sides[i] = Some(match same {
                    true => Side::OnSame,
                    false => Side::OnOpposite,
                });
            }
        }
    }
    // Beside a section.
    let mut voted = vec![false; regions.len()];
    for (i, r) in regions.iter().enumerate() {
        if sides[i].is_some() {
            continue;
        }
        let mut votes = (0, 0);
        for &(index, p, into) in &r.across {
            let section = &found.sections[index];
            // Beside where the faces are one, the region is on the side of the other face's
            // surface that it lies on.
            if section.apart.is_some() {
                let Some(&(_, other, _)) = section.cuts.iter().find(|(f, ..)| *f == r.face) else {
                    continue;
                };
                let Some(off) = off_surface(operands[other.0], other.1, &r.inside) else {
                    continue;
                };
                match off < 0. {
                    true => votes.0 += 1,
                    false => votes.1 += 1,
                }
                continue;
            }
            // Along a line where the faces only touch, the region is on the same side of the other
            // face either way across it.
            if matches!(section.curve, SectionCurve::Edge(_)) || section.touching {
                continue;
            }
            let Some(&(_, other, _)) = section.cuts.iter().find(|(f, ..)| *f == r.face) else {
                continue;
            };
            let Ok(face) = operands[other.0].face(other.1) else {
                continue;
            };
            let Ok(n) = face.surface_normal_at_local(p) else {
                continue;
            };
            let d = into.dot(n);
            if d.abs() <= 1e-9 * into.length() {
                continue;
            }
            match d < 0. {
                true => votes.0 += 1,
                false => votes.1 += 1,
            }
        }
        voted[i] = votes != (0, 0);
        sides[i] = match votes {
            (0, 0) => None,
            (_, 0) => Some(Side::Inside),
            (0, _) => Some(Side::Outside),
            _ => {
                return Err(OpError::Invalid(
                    "a region whose sections disagree about which side it is on",
                ));
            }
        };
    }
    // Joined across edges, and across lines where the faces only touch.
    let mut classes = (0..regions.len()).collect::<Vec<_>>();
    let mut by_piece: HashMap<(Across, i64), usize> = HashMap::new();
    let mut joins: Vec<(usize, usize)> = Vec::new();
    for (i, r) in regions.iter().enumerate() {
        if matches!(sides[i], Some(Side::OnSame | Side::OnOpposite)) {
            continue;
        }
        for piece in r.loops.iter().flatten() {
            let across = match piece.kind {
                // Edges a section runs along separate regions as sections do.
                PieceKind::Edge(e)
                    if !found
                        .sections
                        .iter()
                        .any(|s| matches!(s.curve, SectionCurve::Edge(x) if x == e))
                        && !parted_at(operands, found, e, (piece.from + piece.to) / 2.) =>
                {
                    Across::Edge(e)
                }
                PieceKind::Section(index) if found.sections[index].touching => {
                    Across::Touching(r.face, index)
                }
                _ => continue,
            };
            let middle = ((piece.from + piece.to) / 2. / tolerance).round() as i64;
            match by_piece.get(&(across, middle)) {
                Some(&j) => {
                    joins.push((i, j));
                    join(&mut classes, i, j);
                }
                None => {
                    by_piece.insert((across, middle), i);
                }
            }
        }
    }
    // A class whose decided regions disagree is joined where the other part only touches, which
    // no section cuts: a region in it of a face that touches the other part is decided by its
    // own ray, and says nothing of the rest.
    let mut walls: [Option<FaceWalls<'_>>; 4] = [None, None, None, None];
    // A region beside an imprinted edge of a face of the other part that its own face, or a face
    // of its own part beside it across an edge, lies on, all of whose points are within that
    // edge's reach of a face of the other part parallel to it, lies on that face: as either side
    // of a sliver between two near copies of one edge, along a surface that runs on from the other
    // face tangent to it. So does such a region beside a section, which the section's side of the
    // other part says nothing about: it lies within reach of the other part's boundary, as a
    // sliver whose end a face of the other part crosses.
    for i in 0..regions.len() {
        if sides[i].is_some() && !voted[i] {
            continue;
        }
        let r = &regions[i];
        let partners = found
            .coincident
            .iter()
            .filter_map(|&(fa, fb, _)| match (fa == r.face, fb == r.face) {
                (true, _) => Some(fb.1),
                (_, true) => Some(fa.1),
                _ => None,
            })
            .collect::<Vec<_>>();
        // The other part's faces that lie on a face of this one beside the region, across an edge
        // of its boundary: so that a region lies on the other's face where that face's region lies
        // on its own, as the sliver's two sides do.
        let beside = r
            .loops
            .iter()
            .flatten()
            .filter_map(|piece| match piece.kind {
                PieceKind::Edge(e) => Some(e),
                PieceKind::Section(_) => None,
            })
            .map(|e| {
                Ok(operands[e.0]
                    .edge_faces(e.1)?
                    .iter()
                    .copied()
                    .collect::<Vec<_>>())
            })
            .collect::<Result<Vec<_>, OpError>>()?
            .into_iter()
            .flatten()
            .filter(|&f| f != r.face.1)
            .flat_map(|f| {
                let own = FaceId(r.face.0, f);
                found.coincident.iter().filter_map(move |&(fa, fb, _)| {
                    match (fa == own, fb == own) {
                        (true, _) => Some(fb.1),
                        (_, true) => Some(fa.1),
                        _ => None,
                    }
                })
            })
            .collect::<Vec<_>>();
        let mut reach = 0.0_f64;
        for &(index, ..) in &r.across {
            let section = &found.sections[index];
            if let SectionCurve::Edge(e) = section.curve
                && e.0 != r.face.0
                && operands[e.0]
                    .edge_faces(e.1)?
                    .iter()
                    .any(|f| partners.contains(f) || beside.contains(f))
            {
                reach = reach.max(tolerances.reach(Own::of(section.tolerance)));
            }
        }
        if reach > 0. {
            // Within the looser of its own face's reach and the other face's, whichever lies on
            // which.
            let reach = reach.max(tolerances.reach(found.owns.face(r.face.0, r.face.1)));
            let face_reach = |f| tolerances.reach(found.owns.face(1 - r.face.0, f));
            let other = 1 - r.face.0;
            let wall = walls_of(&mut walls[2 + other], operands[other], NEAR)?;
            if let Some(on) = lies_on(operands, r, (reach, face_reach), &partners, wall) {
                sides[i] = Some(on);
            }
        }
    }
    let mut class_side: HashMap<usize, Side> = HashMap::new();
    let mut mixed = std::collections::HashSet::new();
    for (i, side) in sides.iter().enumerate() {
        if let Some(s @ (Side::Inside | Side::Outside)) = *side {
            let c = root(&mut classes, i);
            if *class_side.entry(c).or_insert(s) != s {
                mixed.insert(c);
            }
        }
    }
    for i in 0..regions.len() {
        if sides[i].is_none()
            && found.touching.contains(&regions[i].face)
            && mixed.contains(&root(&mut classes, i))
        {
            sides[i] = Some(by_ray(
                operands,
                &regions[i],
                &mut walls,
                (found, tolerances),
            )?);
        }
    }
    // The rest of a class whose regions disagree each take the side of the decided region
    // nearest them through the joins.
    let mut next = std::collections::VecDeque::new();
    for (i, side) in sides.iter().enumerate() {
        if matches!(side, Some(Side::Inside | Side::Outside))
            && mixed.contains(&root(&mut classes, i))
        {
            next.push_back(i);
        }
    }
    let mut neighbours = vec![Vec::new(); regions.len()];
    for &(a, b) in &joins {
        neighbours[a].push(b);
        neighbours[b].push(a);
    }
    while let Some(i) = next.pop_front() {
        for &j in &neighbours[i] {
            if sides[j].is_none() {
                sides[j] = sides[i];
                next.push_back(j);
            }
        }
    }
    for i in 0..regions.len() {
        if sides[i].is_some() {
            continue;
        }
        let c = root(&mut classes, i);
        if let Some(&s) = class_side.get(&c) {
            sides[i] = Some(s);
            continue;
        }
        let s = by_ray(operands, &regions[i], &mut walls, (found, tolerances))?;
        if matches!(s, Side::Inside | Side::Outside) {
            class_side.insert(c, s);
        }
        sides[i] = Some(s);
    }
    Ok(sides
        .into_iter()
        .map(|s| s.unwrap_or(Side::Outside))
        .collect())
}

/// Whether an edge of the other operand runs along `edge` at its parameter `t` with one of its
/// faces between `edge`'s two faces there, or leaving it along one of them, so that those faces
/// may lie on different sides of the other operand.
fn parted_at(operands: [&Part; 2], found: &Found, edge: OperandEdge, t: f64) -> bool {
    let Some(matched) = found.mapping.edge(edge.0, edge.1) else {
        return false;
    };
    let along = matched
        .along
        .iter()
        .filter(|a| match a {
            EdgeAlong::Whole { .. } => true,
            EdgeAlong::Part { own, .. } => own.0 < t && t < own.1,
        })
        .map(EdgeAlong::edge)
        .collect::<Vec<_>>();
    if along.is_empty() {
        return false;
    }
    let (part, other) = (operands[edge.0], operands[1 - edge.0]);
    let Ok(record) = part.edge_record(edge.1) else {
        return false;
    };
    let p = record.curve_local().point(Umm(t));
    let Ok(faces) = part.edge_faces(edge.1) else {
        return false;
    };
    let Some(&[(a, na), (b, _)]) = faces
        .iter()
        .map(|&f| into_face(part, f, edge.1, &p))
        .collect::<Option<Vec<_>>>()
        .as_deref()
    else {
        return false;
    };
    // Angles about the edge from `a`, turning into the material beside it.
    let angle = |w: Vector3| real::atan2(-w.dot(na), w.dot(a)).rem_euclid(TAU);
    let wedge = angle(b);
    // A face leaving the edge along `a` or `b`, tangent to it there, may bend into the material or
    // away from it: it is taken to part them, which leaves each region to its own tests.
    along.into_iter().any(|e| {
        other.edge_faces(e).is_ok_and(|faces| {
            faces.iter().any(|&f| {
                into_face(other, f, e, &p).is_some_and(|(c, _)| {
                    let turn = angle(c);
                    turn < wedge + crate::PARALLEL || turn >= TAU - crate::PARALLEL
                })
            })
        })
    })
}

/// The unit direction from `edge` into `face` across it at its point nearest `p`, with the face's
/// outward normal there; `None` where the face uses the edge twice or has no normal there.
fn into_face(part: &Part, face: FaceKey, edge: EdgeKey, p: &Point3) -> Option<(Vector3, Vector3)> {
    let record = part.face_record(face).ok()?;
    let mut coedges = record.coedges(edge);
    let reversed = coedges.next()?.reversed;
    if coedges.next().is_some() {
        return None;
    }
    let curve = part.edge_record(edge).ok()?.curve_local();
    let t = curve.project(p, None).ok()?;
    let q = curve.point(t);
    let along = curve.tangent(t) * if reversed { -1. } else { 1. };
    let normal = record.surface_normal_at_local(q).ok()?;
    let into = normal.cross(along).try_normalize_over(f64::MIN_POSITIVE)?;
    Some((into, normal))
}

/// The walls in `slot`, made of `part`'s faces at `tolerance` on first use.
fn walls_of<'a, 'b>(
    slot: &'a mut Option<FaceWalls<'b>>,
    part: &'b Part,
    tolerance: f64,
) -> Result<&'a FaceWalls<'b>, OpError> {
    Ok(match slot {
        Some(walls) => walls,
        empty => empty.insert(part.face_walls_local(tolerance)?),
    })
}

/// The side of the other part `region` is on, by a ray from a point inside it on no face of the
/// other part; where every point tried lies on one, it is on that face, the same way round where
/// their normals agree, unless the region [`runs_off`] the other part.
fn by_ray<'b>(
    operands: [&'b Part; 2],
    region: &Region,
    walls: &mut [Option<FaceWalls<'b>>; 4],
    (found, tolerances): (&Found, Tolerances),
) -> Result<Side, OpError> {
    let tolerance = tolerances.base();
    let other = 1 - region.face.0;
    let (close, wide) = walls.split_at_mut(2);
    let wall = walls_of(&mut close[other], operands[other], tolerance)?;
    let near = walls_of(&mut wide[other], operands[other], NEAR)?;
    let p = point_off(operands[region.face.0], region, wall);
    // A region whose point touches a face of the other part, tangent to it there, but which runs
    // on past reach of it, as a strip of a floor beside a rounding that leaves it tangent, is on
    // the side of the other part its point is.
    let reach =
        tolerances.reach(Own::of(tolerance).looser(found.owns.face(region.face.0, region.face.1)));
    let face_reach = |f| tolerances.reach(found.owns.face(other, f));
    if let Ok(own) = operands[region.face.0].face(region.face.1)
        && let Some(side) = on_touched(own.record(), operands[other], &wall.touching(&p), &p)
        && !runs_off(operands, region, (reach, face_reach), near)
    {
        return Ok(side);
    }
    // A point clear of the other part is judged by its ray alone. Near it, more than one point,
    // where the region has them clear of the other part, so that a ray grazing the other part's
    // faces near their edges is outvoted.
    if near.touching(&p).is_empty() {
        return Ok(match super::rays::encloses(wall, &p)? {
            true => Side::Inside,
            false => Side::Outside,
        });
    }
    let g = geometry(operands[region.face.0].view(), region.face.1);
    let mut points = vec![p];
    if let Some(g) = &g {
        let domains = match region.domains.is_empty() {
            true => vec![&*g.domain],
            false => region.domains.iter().collect(),
        };
        points.extend(
            domains
                .into_iter()
                .flat_map(points_inside)
                .take(TRIES)
                .filter_map(|uv| {
                    let local = g.surface.geometry.point(UVmm(uv));
                    let q = g.surface.isometry * local;
                    let size = rounding::size_of([local, g.surface.isometry.translation(), p, q]);
                    ((q - p).length() > rounding::of(size) && wall.touching(&q).is_empty())
                        .then_some(q)
                })
                .take(VOTES - 1),
        );
    }
    // A point near the other part is on the side of the nearest of its faces that it is on,
    // which a ray from so near may misjudge where it grazes faces that meet near tangent.
    let wide = points.iter().map(|q| near.touching(q)).collect::<Vec<_>>();
    let inside = points
        .iter()
        .zip(wide)
        .map(
            |(q, faces)| match near_side(operands[other], &faces, q, tolerance) {
                Some(inside) => Ok(inside),
                None => super::rays::encloses(wall, q),
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    let votes = inside.iter().filter(|&&x| x).count();
    Ok(
        match 2 * votes > inside.len() || (2 * votes == inside.len() && inside[0]) {
            true => Side::Inside,
            false => Side::Outside,
        },
    )
}

/// Which way round face `own` lies on the nearest of `touched`, faces of `other` that point `p` of
/// it touches, whose normal is parallel to its own there to within [`PARALLEL`]; `None` where none
/// is.
fn on_touched(
    own: &golf_core::geometry::Face,
    other: &Part,
    touched: &[golf_core::part::FaceKey],
    p: &Point3,
) -> Option<Side> {
    let a = own.surface_normal_at_local(*p).ok()?;
    touched
        .iter()
        .filter_map(|&f| {
            let b = other.face(f).ok()?.surface_normal_at_local(*p).ok()?;
            let d = distance_to(other, f, p, None)?;
            (a.dot(b).abs() >= PARALLEL * a.length() * b.length()).then_some((d, a.dot(b) > 0.))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, same)| match same {
            true => Side::OnSame,
            false => Side::OnOpposite,
        })
}

/// How near the other part a point is judged by its nearest face rather than by a ray.
const NEAR: f64 = 1e-2;

/// Whether `p` is behind the nearest of `faces`, of `part`, onto whose inside it projects: `None`
/// where it projects inside none of them, or where an edge or vertex of `part` is more than
/// `tolerance` nearer than that face, so that the face's side may not be the part's.
fn near_side(
    part: &Part,
    faces: &[golf_core::part::FaceKey],
    p: &Point3,
    tolerance: f64,
) -> Option<bool> {
    let (distance, inside) = faces
        .iter()
        .filter_map(|&f| {
            let g = geometry(part.view(), f)?;
            let uv = g
                .surface
                .project_for_or(p, None, ProjectionRequest::Foot(tolerance))
                .ok()?;
            let q = g.surface.isometry * g.surface.geometry.point(uv);
            if !g.contains(&q, tolerance) {
                return None;
            }
            let n = g
                .surface
                .outward_normal(uv, part.face_record(f).ok()?.same_sense())?;
            Some(((p - q).length(), (p - q).dot(n) < 0.))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let nearer = |d: f64| d + tolerance < distance;
    let vertex = part
        .vertices()
        .any(|(_, v)| nearer((v.point_local() - p).length()));
    let edge = || {
        part.edges().any(|(key, e)| {
            let beyond = part
                .edge(key)
                .ok()
                .and_then(|edge| edge.bounds_local().ok().flatten())
                .is_some_and(|b| {
                    let margin = match b.proven {
                        true => 0.,
                        false => ESTIMATED_SHARE * b.aabb.max.distance(b.aabb.min),
                    };
                    !nearer(b.aabb.grown(margin).distance_squared(p).sqrt())
                });
            let curve = e.curve_local();
            let range = (e.range().0.0, e.range().1.0);
            !beyond
                && curve
                    .project_for_or(p, None, ProjectionRequest::Foot(tolerance))
                    .is_ok_and(|t| {
                        let t = super::sections::in_range(t.0, range, curve.period());
                        nearer((curve.point(golf_core::geometry::Umm(t)) - p).length())
                    })
        })
    };
    let apex = || {
        part.faces().any(|(key, face)| {
            let surface = face.surface_local();
            let golf_core::geometry::Surface::Cone(cone) = *surface.as_geometry() else {
                return false;
            };
            cone.apex().is_some_and(|z| {
                let tip = surface.isometry * Point3::new(0., 0., z);
                nearer((tip - p).length())
                    && geometry(part.view(), key)
                        .and_then(|g| g.domain.parameter_box())
                        .is_some_and(|(low, high)| {
                            low.y - tolerance <= z && z <= high.y + tolerance
                        })
            })
        })
    };
    (!vertex && !edge() && !apex()).then_some(inside)
}

/// The share of an edge's size its box is grown by before a point outside it is taken to be
/// further from the edge than from the box.
const ESTIMATED_SHARE: f64 = 0.05;

/// How many points of a region a ray is cast from, at most, to find its side.
const VOTES: usize = 5;

/// Whether a point of `region` tried, inside it or along its boundary, as [`lies_on`] tries them,
/// lies further than `reach`, or a face's own where looser, from every face of the other part
/// that `walls` find near it, inside the face or within that of it.
fn runs_off<'b>(
    operands: [&'b Part; 2],
    region: &Region,
    (reach, face_reach): (f64, impl Fn(golf_core::part::FaceKey) -> f64),
    walls: &FaceWalls<'b>,
) -> bool {
    let other = 1 - region.face.0;
    tried_points(operands[region.face.0], region)
        .iter()
        .any(|p| {
            !walls
                .touching(p)
                .into_iter()
                .any(|f| distance_inside(operands[other], f, p, reach.max(face_reach(f))).is_some())
        })
}

/// The points of `region`, of a face of `part`, that [`lies_on`] and [`runs_off`] try: its point
/// inside, points inside it, and the ends and middle of each piece of its boundary, where a
/// surface that leaves the other face's tangent is furthest from it.
fn tried_points(part: &Part, region: &Region) -> Vec<Point3> {
    let Some(g) = geometry(part.view(), region.face.1) else {
        return vec![region.inside];
    };
    let domains = match region.domains.is_empty() {
        true => vec![&*g.domain],
        false => region.domains.iter().collect(),
    };
    let bounds = region.loops.iter().flatten().flat_map(|piece| {
        [piece.from, (piece.from + piece.to) / 2., piece.to].map(|t| piece.pcurve.point(Umm(t)).0)
    });
    std::iter::once(region.inside)
        .chain(
            domains
                .into_iter()
                .flat_map(points_inside)
                .take(TRIES)
                .chain(bounds)
                .map(|uv| g.surface.isometry * g.surface.geometry.point(UVmm(uv))),
        )
        .collect()
}

/// Whether every point of `region` tried, inside it and along its boundary, lies within `reach` of
/// a face of the other part, inside it, parallel to its own there, other than its `partners`, and
/// which way round: `None` where one does not.
fn lies_on<'b>(
    operands: [&'b Part; 2],
    region: &Region,
    (reach, face_reach): (f64, impl Fn(golf_core::part::FaceKey) -> f64),
    partners: &[golf_core::part::FaceKey],
    walls: &FaceWalls<'b>,
) -> Option<Side> {
    let other = 1 - region.face.0;
    geometry(operands[region.face.0].view(), region.face.1)?;
    let own = operands[region.face.0].face(region.face.1).ok()?;
    let points = tried_points(operands[region.face.0], region);
    let mut agree = None;
    for p in &points {
        let a = own.surface_normal_at_local(*p).ok()?;
        let same = walls
            .touching(p)
            .into_iter()
            .filter(|f| !partners.contains(f))
            .filter_map(|f| {
                let need = reach.max(face_reach(f));
                let d = distance_inside(operands[other], f, p, need)?;
                let b = operands[other]
                    .face(f)
                    .ok()?
                    .surface_normal_at_local(*p)
                    .ok()?;
                (a.dot(b).abs() >= PARALLEL * a.length() * b.length()).then_some((d, a.dot(b) > 0.))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, same)| same)?;
        if *agree.get_or_insert(same) != same {
            return None;
        }
    }
    agree.map(|same| match same {
        true => Side::OnSame,
        false => Side::OnOpposite,
    })
}

/// How far `p` is from its projection onto the surface of `face`, of `part`, where that is within
/// `need` and inside the face or within `need` of it along the surface: `None` elsewhere, as where
/// the face's surface runs on past the face to near `p`.
fn distance_inside(
    part: &Part,
    face: golf_core::part::FaceKey,
    p: &Point3,
    need: f64,
) -> Option<f64> {
    let g = geometry(part.view(), face)?;
    let uv = g
        .surface
        .project_for_or(p, None, ProjectionRequest::Distance(need))
        .ok()?;
    let q = g.surface.isometry * g.surface.geometry.point(uv);
    let d = (q - p).length();
    let inside = || {
        g.contains(&q, 0.)
            || parameter_slack(g.surface.geometry, uv, need).is_some_and(|w| g.contains(&q, w))
    };
    (d <= need && inside()).then_some(d)
}

/// The most the parameters of a point of `surface` within `length` of its point at `uv` can be
/// from `uv`, among those within the box the bound is taken over; `None` where no such bound is
/// proven.
fn parameter_slack(surface: &golf_core::geometry::Surface, uv: UVmm, length: f64) -> Option<f64> {
    let [least, _] = rounding::stretches(surface.derivatives(uv));
    let width = rounding::to_uv(length, least)? * SLACK_BOX;
    let lo = UVmm::new(uv.u() - width, uv.v() - width);
    let hi = UVmm::new(uv.u() + width, uv.v() + width);
    let second = surface.second_bounds(lo, hi);
    if !second.error.is_proven() {
        return None;
    }
    let [uu, uv2, vv] = second.value.map(|b| b + second.error.bound());
    // Along a unit step of the parameters the point's second derivative is at most `bend`, so a
    // step of `ρ` from `uv` moves it at least `least ρ - bend ρ² / 2`, which, rising then falling,
    // is at least `length` from the smaller root on to the box's corners where it is there.
    let bend = uu + 2. * uv2 + vv;
    let lower = least - rounding::of(least);
    let corner = width * SQRT_2;
    if lower * corner - bend * corner * corner / 2. < length {
        return None;
    }
    let root = (lower * lower - 2. * bend * length).max(0.).sqrt();
    Some(2. * length / (lower + root))
}

/// How many times the parameter slack at a point's own stretch the box its stretch is bounded over
/// reaches.
const SLACK_BOX: f64 = 2.;

/// How far `p` is from its projection onto the surface of `face`, of `part`.
fn distance_to(
    part: &Part,
    face: golf_core::part::FaceKey,
    p: &Point3,
    need: Option<f64>,
) -> Option<f64> {
    let g = geometry(part.view(), face)?;
    let uv = match need {
        Some(need) => g
            .surface
            .project_for_or(p, None, ProjectionRequest::Distance(need)),
        None => g.surface.project(p, None),
    }
    .ok()?;
    Some((g.surface.isometry * g.surface.geometry.point(uv) - p).length())
}

/// The least cosine between a region's normal and a face's for the region to lie on the face.
const PARALLEL: f64 = 0.99;

/// What joins the regions either side of a piece of their boundaries: an edge, or a section of
/// one face along a line where the faces only touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Across {
    Edge(OperandEdge),
    Touching(FaceId, usize),
}

/// A point inside `region`, of a face of `part`, that `walls` do not touch: its point inside, or
/// else the first such of [`points_inside`] its parts. Its point inside where none of the first
/// [`TRIES`] is.
fn point_off(part: &Part, region: &Region, walls: &FaceWalls<'_>) -> Point3 {
    if walls.touching(&region.inside).is_empty() {
        return region.inside;
    }
    let Some(g) = geometry(part.view(), region.face.1) else {
        return region.inside;
    };
    let domains = match region.domains.is_empty() {
        true => vec![&*g.domain],
        false => region.domains.iter().collect(),
    };
    domains
        .into_iter()
        .flat_map(points_inside)
        .take(TRIES)
        .map(|uv| g.surface.isometry * g.surface.geometry.point(UVmm(uv)))
        .find(|p| walls.touching(p).is_empty())
        .unwrap_or(region.inside)
}

/// How many points inside a region are tried for one off the other part.
const TRIES: usize = 32;

/// How far `p` is from the surface of `face` along its outward normal at its nearest point.
fn off_surface(part: &Part, face: golf_core::part::FaceKey, p: &Point3) -> Option<f64> {
    let g = geometry(part.view(), face)?;
    let uv = g.surface.project(p, None).ok()?;
    let q = g.surface.isometry * g.surface.geometry.point(uv);
    let n = part.face(face).ok()?.surface_normal_at_local(q).ok()?;
    Some((p - q).dot(n))
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector3;

    use super::super::arrange;
    use super::super::mapping::Mapping;
    use super::super::sections;
    use super::super::split::face_epsilon;
    use super::*;

    /// The regions of every face of operand `o` of `operands`, cut along their sections.
    fn regions_of(operands: [&Part; 2], o: usize, found: &Found) -> Vec<Region> {
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let mut loose = Vec::new();
        let mut narrow = Vec::new();
        let regions = operands[o]
            .faces()
            .flat_map(|(f, _)| {
                let id = FaceId(o, f);
                let epsilon = face_epsilon(operands[o], id, found, tolerances);
                arrange::regions(
                    operands,
                    id,
                    found,
                    epsilon,
                    tolerances,
                    arrange::LooseParts::Boolean(&mut loose),
                    &mut narrow,
                )
                .expect("the face is cut into regions")
            })
            .collect();
        assert!(loose.is_empty() && narrow.is_empty());
        regions
    }

    #[test]
    fn a_sheet_s_regions_are_classified_against_a_box_and_none_of_the_box_s_against_the_sheet() {
        // A 2 × 2 × 2 box, and a sheet lying on its top that runs past it on every side: the
        // sheet's edges have one face each, and the box's top edges lie on the sheet.
        let (solid, _) = crate::cuboid(2., 2., 2.).expect("the box is valid");
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.polygon(&[
            golf_spaces::Point2::new(-1., -1.),
            golf_spaces::Point2::new(3., -1.),
            golf_spaces::Point2::new(3., 3.),
            golf_spaces::Point2::new(-1., 3.),
        ]);
        let wires =
            golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("it closes");
        let region = golf_sketch::regions(&wires).remove(0);
        let (sheet, _) =
            crate::face_from_region(&region, &golf_spaces::Isometry3::translation(0., 0., 2.))
                .expect("a sheet");
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let operands = [&solid, &sheet];
        let found = sections::sections(
            operands.map(|part| part.view()),
            tolerances,
            Mapping::default(),
        )
        .expect("sections");
        // The sheet's square on the box's top lies on it; the rest of the sheet, beside the
        // box's top edges, is outside.
        let regions = regions_of(operands, 1, &found);
        let sides = classify(operands, &regions, &found, tolerances).expect("classified");
        assert!(
            matches!(
                sides[..],
                [Side::Outside, Side::OnSame | Side::OnOpposite]
                    | [Side::OnSame | Side::OnOpposite, Side::Outside]
            ),
            "{sides:?}"
        );
        let regions = regions_of(operands, 0, &found);
        assert_eq!(
            classify(operands, &regions, &found, tolerances),
            Err(AGAINST_OPEN)
        );
    }

    #[test]
    fn a_point_on_a_face_across_another_lies_on_neither_side_of_it() {
        // A face of a unit box at x = 1, facing +x, and a point of it at (1, 0.5, 1): on the
        // bottom face of a box across it, at right angles, on the face of a box beside it that
        // faces it, and on the face of a box that overlaps it that faces the same way.
        let unit = crate::cuboid(1., 1., 1.).expect("the box is valid").0;
        let point = Point3::new(1., 0.5, 1.);
        let face_at = |part: &Part, normal: Vector3| {
            part.faces()
                .map(|(f, _)| f)
                .find(|&f| {
                    part.face(f)
                        .ok()
                        .and_then(|face| face.surface_normal_at_local(point).ok())
                        .is_some_and(|n| (n - normal).length() <= 1e-9)
                })
                .expect("the face is there")
        };
        let own = unit
            .face(face_at(&unit, Vector3::X))
            .expect("the face is the box's");
        let placed = |at: [f64; 3]| {
            let mut target = crate::cuboid(1., 1., 1.).expect("the box is valid").0;
            target
                .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(at[0], at[1], at[2])))
                .expect("valid translation");
            target
        };
        let across = placed([0.5, 0., 1.]);
        let beside = placed([1., 0., 0.]);
        let inside = placed([0., 0., 0.5]);
        let side = |part: &Part, normal: Vector3| {
            on_touched(own.record(), part, &[face_at(part, normal)], &point)
        };
        assert_eq!(
            [
                side(&across, -Vector3::Z),
                side(&beside, -Vector3::X),
                side(&inside, Vector3::X),
            ],
            [None, Some(Side::OnOpposite), Some(Side::OnSame)]
        );
    }

    #[test]
    fn a_point_nearer_a_cones_apex_than_any_face_it_projects_inside_is_left_to_a_ray() {
        // A cone of base radius 0.002 and height 0.004, its apex at z = 0.004.
        let cone = crate::cone(0.002, 0., 0.004).expect("the cone is valid").0;
        let faces = cone.faces().map(|(f, _)| f).collect::<Vec<_>>();
        let side = |z: f64| near_side(&cone, &faces, &Point3::new(0., 0., z), 1e-6);
        // Above the apex, the base is the only face projected inside, but the apex is nearer.
        // Just above the base inside the cone, and just below it, the base is nearest.
        assert_eq!(
            [0.007, 0.0005, -0.0005].map(side),
            [None, Some(true), Some(false)]
        );
    }

    #[test]
    fn a_face_of_the_other_part_between_two_faces_at_an_edge_they_share_parts_them() {
        // A 2 × 2 × 2 box, and parts with an edge along its edge on the z axis: a prism whose
        // side from there to (1, 0.2) runs into the box between its faces x = 0 and y = 0, and
        // boxes beside it whose faces there lie outside it, or along one of its faces, which parts
        // them as a face that may bend between them does.
        let (solid, _) = crate::cuboid(2., 2., 2.).expect("the box is valid");
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.polygon(&[
            golf_spaces::Point2::new(0., 0.),
            golf_spaces::Point2::new(1., -1.),
            golf_spaces::Point2::new(1., 0.2),
        ]);
        let wires =
            golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("it closes");
        let region = golf_sketch::regions(&wires).remove(0);
        let (prism, _) = crate::extrude_as_drawn(&region, &golf_spaces::Isometry3::IDENTITY, 2.)
            .expect("a prism");
        // A box built where it stands, so that its own coordinates are the box's.
        let placed = |at: [f64; 3]| {
            let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
            sketch.polygon(&[
                golf_spaces::Point2::new(at[0], at[1]),
                golf_spaces::Point2::new(at[0] + 2., at[1]),
                golf_spaces::Point2::new(at[0] + 2., at[1] + 2.),
                golf_spaces::Point2::new(at[0], at[1] + 2.),
            ]);
            let wires =
                golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("it closes");
            let region = golf_sketch::regions(&wires).remove(0);
            crate::extrude_as_drawn(&region, &golf_spaces::Isometry3::IDENTITY, 2.)
                .expect("a box")
                .0
        };
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let edge = solid
            .edges()
            .find(|(_, e)| {
                e.vertex_positions_local()
                    .iter()
                    .all(|p| p.x == 0. && p.y == 0.)
            })
            .map(|(e, _)| OperandEdge(0, e))
            .expect("the box has an edge on the z axis");
        let parted = |tool: &Part| {
            let operands = [&solid, tool];
            let found = sections::sections(
                operands.map(|part| part.view()),
                tolerances,
                Mapping::default(),
            )
            .expect("sections");
            parted_at(operands, &found, edge, 1.)
        };
        assert_eq!(
            [&prism, &placed([-2., -2., 0.]), &placed([0., -2., 0.])].map(parted),
            [true, false, true]
        );
    }

    #[test]
    fn a_face_of_the_other_part_tangent_to_one_at_their_edge_and_bending_between_parts_them() {
        // A 2 × 2 × 2 box, and a prism with an edge along its edge on the z axis: its side there
        // is the arc about (0, 1) from the origin to (1, 1), tangent to the box's face y = 0 and
        // bending into the box, and its other side runs off to (-1, 1). The box's face x = 0 is
        // inside the prism by the edge and its face y = 0 outside it.
        let (solid, _) = crate::cuboid(2., 2., 2.).expect("the box is valid");
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch
            .arc(
                golf_spaces::Point2::new(0., 1.),
                golf_spaces::Point2::new(0., 0.),
                core::f64::consts::FRAC_PI_2,
            )
            .expect("an arc");
        sketch.segment(
            golf_spaces::Point2::new(1., 1.),
            golf_spaces::Point2::new(-1., 1.),
        );
        sketch.segment(
            golf_spaces::Point2::new(-1., 1.),
            golf_spaces::Point2::new(0., 0.),
        );
        let wires =
            golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("it closes");
        let region = golf_sketch::regions(&wires).remove(0);
        let (prism, _) = crate::extrude_as_drawn(&region, &golf_spaces::Isometry3::IDENTITY, 2.)
            .expect("a prism");
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let edge = solid
            .edges()
            .find(|(_, e)| {
                e.vertex_positions_local()
                    .iter()
                    .all(|p| p.x == 0. && p.y == 0.)
            })
            .map(|(e, _)| OperandEdge(0, e))
            .expect("the box has an edge on the z axis");
        let operands = [&solid, &prism];
        let found = sections::sections(
            operands.map(|part| part.view()),
            tolerances,
            Mapping::default(),
        )
        .expect("sections");
        assert!(parted_at(operands, &found, edge, 1.));
    }

    #[test]
    fn a_region_lies_only_on_a_face_it_is_inside_not_on_the_surface_beyond_it() {
        // A prism on the triangle (0, 0), (10, 0), (0, 10), 10 high, and a thin one as high
        // beside its slanted side, within a hundredth of it: the thin prism's top lies on the
        // plane of the first one's top, near it but outside it, so on no face of it.
        let extruded = |corners: &[(f64, f64)]| {
            let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
            sketch.polygon(
                &corners
                    .iter()
                    .map(|&(x, y)| golf_spaces::Point2::new(x, y))
                    .collect::<Vec<_>>(),
            );
            let wires =
                golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("it closes");
            let region = golf_sketch::regions(&wires).remove(0);
            crate::extrude_as_drawn(&region, &golf_spaces::Isometry3::IDENTITY, 10.)
                .expect("a prism")
                .0
        };
        let prism = extruded(&[(0., 0.), (10., 0.), (0., 10.)]);
        let block = extruded(&[(10.001, 0.), (10.005, 0.005), (0., 10.001)]);
        let operands = [&prism, &block];
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let found = sections::sections(
            operands.map(|part| part.view()),
            tolerances,
            Mapping::default(),
        )
        .expect("sections");
        let top = regions_of(operands, 1, &found)
            .into_iter()
            .find(|r| (r.inside.z - 10.).abs() <= golf_core::part::BASE_TOLERANCE)
            .expect("the thin prism's top is a region");
        let mut walls = None;
        let walls = walls_of(&mut walls, &prism, NEAR).expect("the prism's walls");
        let reach = tolerances.reach(Own::of(golf_core::part::BASE_TOLERANCE));
        assert_eq!(
            lies_on(operands, &top, (reach, |_| reach), &[], walls),
            None
        );
    }

    #[test]
    fn a_point_beside_a_face_where_its_parameters_move_slowly_is_on_it_within_the_need() {
        // The sheet x = (1.8 u - 0.8 u²) / 10, y = 10 v, z = 0, a quadratic NURBS over [0, 1]²,
        // trimmed to u ≤ 0.9. Its point at u = 0.95 is 0.0016 from the face along it, within a
        // need of 0.002, though its parameters are 0.05 from it.
        let net = [0., 0.09, 0.1]
            .into_iter()
            .flat_map(|x| [0., 10.].map(|y| Point3::new(x, y, 0.)))
            .collect();
        let knots = |degree: usize| {
            let ends = [vec![0.; degree + 1], vec![1.; degree + 1]].concat();
            golf_core::nurbs::KnotVector::new(ends, degree, false).expect("clamped knots")
        };
        let nurbs = golf_core::nurbs::SplineSurface::new(knots(2), knots(1), net, None)
            .expect("a quadratic by linear net");
        let sheet = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs)),
            golf_spaces::Rigid::IDENTITY,
        );
        let corners = [(0., 0.), (0.9, 0.), (0.9, 1.), (0., 1.)];
        let sides = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&(au, av), &(bu, bv))| {
                let (line, placement) = golf_core::geometry::Line::between(
                    &golf_spaces::Point2::new(au, av),
                    &golf_spaces::Point2::new(bu, bv),
                )
                .expect("distinct corners");
                std::sync::Arc::new(golf_core::geometry::Pcurve::new(
                    golf_core::geometry::Curve::Line(line),
                    golf_spaces::Rigid::new(placement).expect("a finite placement"),
                ))
            })
            .collect::<Vec<_>>();
        let (part, _) =
            crate::face_on_surface(sheet, true, &[sides], golf_core::part::BASE_TOLERANCE)
                .expect("the trimmed sheet");
        let (face, _) = part.faces().next().expect("the sheet has a face");
        let x = |u: f64| (1.8 * u - 0.8 * u * u) / 10.;
        let beside = Point3::new(x(0.95), 5., 0.);
        let on = distance_inside(&part, face, &beside, 0.002).expect("on the face within the need");
        assert!(on <= 0.002, "{on}");
        assert_eq!(distance_inside(&part, face, &beside, 0.001), None);
    }
}
