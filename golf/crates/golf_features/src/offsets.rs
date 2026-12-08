/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::Curvature;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceDomain;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::geometry::inspection::RetainedGeometry as Geometry;
use golf_core::geometry::inspection::SearchBudget;
use golf_core::geometry::inspection::distance;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use itertools::Itertools;

use crate::AXIS_TOLERANCE;
use crate::FeatureError;
use crate::Skipped;
use crate::neighbors_of;

/// How far apart, in mm, two faces must be to be an offset pair, and how far the least distance
/// between them may be from that separation.
pub const OFFSET_TOLERANCE: f64 = 0.1;

/// How far apart, in mm, the separations of the pairs of one offset group may be.
pub const SEPARATION_TOLERANCE: f64 = 1e-3;

/// The largest sine of the angle between the normals of two planes that count as parallel.
const PARALLEL: f64 = 1e-3;

/// The agreement the least distance between two faces is found to.
const DISTANCE_AGREEMENT: f64 = 1e-3;

/// How many steps the search for the least distance between two faces may take.
const DISTANCE_BUDGET: usize = 2_000;

/// Which way the outward normals of two offset faces point, each against the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OffsetNormals {
    /// One faces the other and the other faces away.
    Same,
    /// Each faces the other.
    Facing,
    /// Each faces away from the other.
    BackToBack,
}

/// Two parallel planes, or two cylinders about one axis, a constant distance apart where they
/// overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetPair {
    /// The lower key first.
    pub faces: [FaceKey; 2],
    /// The distance between the planes, or between the cylinders' radii, in mm.
    pub separation: f64,
    /// Which way the faces' outward normals point.
    pub normals: OffsetNormals,
}

/// Offset pairs of one separation and facing joined through shared or neighbouring faces, each
/// face on one side.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetGroup {
    /// Each in key order, with no face on both.
    pub sides: [Vec<FaceKey>; 2],
    /// The first pair's separation, in mm.
    pub separation: f64,
    /// Which way the pairs' outward normals point.
    pub normals: OffsetNormals,
}

/// A plane or cylinder face that may be in an offset pair.
struct Candidate<'a> {
    key: FaceKey,
    shape: Offset,
    bounds: Aabb<Vector3>,
    target: Geometry<'a>,
}

enum Offset {
    /// A plane's origin and outward normal.
    Plane(Point3, Vector3),
    /// A cylinder's axis and radius, and whether it is convex.
    Cylinder(Axis, f64, bool),
}

/// The offset pairs of `part`: pairs of planes first, then of cylinders, each in key order.
pub(crate) fn offset_pairs(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<OffsetPair> {
    let mut candidates = Vec::new();
    for (key, _) in part.faces() {
        match candidate(part, key) {
            Ok(Some(found)) => candidates.push(found),
            Ok(None) => {}
            Err(error) => skipped.push(Skipped {
                entity: Entity::Face(key),
                error,
            }),
        }
    }
    let (planes, cylinders): (Vec<_>, Vec<_>) = candidates
        .iter()
        .partition(|c| matches!(c.shape, Offset::Plane(..)));
    [planes, cylinders]
        .iter()
        .flat_map(|list| {
            list.iter()
                .array_combinations()
                .filter_map(|[a, b]| pair(a, b))
        })
        .collect()
}

/// The face as a candidate for offset pairs; `None` for a face that is not a plane or a cylinder
/// that bends one way, and for a mesh face.
fn candidate(part: &Part, key: FaceKey) -> Result<Option<Candidate<'_>>, FeatureError> {
    let query = part.face(key)?;
    let surface = query.surface()?;
    let shape = match surface.as_geometry() {
        Surface::Plane(_) => query
            .plane_frame()
            .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))?
            .map(|frame| Offset::Plane(frame.origin, frame.z_dir)),
        Surface::Cylinder(c) => match (surface.turned_about(), query.curvature()?) {
            (Some(Turned::Axis(axis)), Some(Curvature::Convex)) => {
                Some(Offset::Cylinder(axis, c.radius(), true))
            }
            (Some(Turned::Axis(axis)), Some(Curvature::Concave)) => {
                Some(Offset::Cylinder(axis, c.radius(), false))
            }
            _ => None,
        },
        _ => None,
    };
    let Some(shape) = shape else {
        return Ok(None);
    };
    let domain = query.domain()?;
    let FaceDomain::Parametric(d) = domain.as_ref() else {
        return Ok(None);
    };
    Ok(Some(Candidate {
        key,
        shape,
        bounds: query
            .bounds()
            .map(golf_core::geometry::typed::Bounds::raw)?,
        target: Geometry::Face {
            surface,
            domain: d.domain.clone(),
            placement: Rigid::IDENTITY,
        },
    }))
}

/// The two faces as an offset pair, where they are one.
fn pair(a: &Candidate, b: &Candidate) -> Option<OffsetPair> {
    let separation = match (&a.shape, &b.shape) {
        (Offset::Plane(oa, na), Offset::Plane(_, nb)) => {
            if na.cross(*nb).length() > PARALLEL {
                return None;
            }
            match &b.shape {
                Offset::Plane(ob, _) => (*ob - *oa).dot(*na).abs(),
                Offset::Cylinder(..) => return None,
            }
        }
        (Offset::Cylinder(xa, ra, _), Offset::Cylinder(xb, rb, _)) => {
            if !xa.coaxial(xb, &a.bounds.union(&b.bounds), AXIS_TOLERANCE) {
                return None;
            }
            (ra - rb).abs()
        }
        _ => return None,
    };
    let (pa, pb) = overlap(a, b, separation)?;
    let normals = match (&a.shape, &b.shape) {
        (Offset::Plane(_, na), Offset::Plane(_, nb)) => {
            let along = pb - pa;
            match (na.dot(along) > 0., nb.dot(along) < 0.) {
                (true, true) => OffsetNormals::Facing,
                (false, false) => OffsetNormals::BackToBack,
                _ => OffsetNormals::Same,
            }
        }
        (Offset::Cylinder(_, ra, ca), Offset::Cylinder(_, rb, cb)) => {
            let inner_convex = if ra < rb { *ca } else { *cb };
            match (ca == cb, inner_convex) {
                (true, _) => OffsetNormals::Same,
                (false, true) => OffsetNormals::Facing,
                (false, false) => OffsetNormals::BackToBack,
            }
        }
        _ => return None,
    };
    Some(OffsetPair {
        faces: [a.key, b.key],
        separation,
        normals,
    })
}

/// The nearest points of two faces `separation` apart. They are an offset pair where that is more
/// than [`OFFSET_TOLERANCE`], and the faces come within it of each other across that separation.
fn overlap(a: &Candidate, b: &Candidate, separation: f64) -> Option<(Point3, Point3)> {
    if separation <= OFFSET_TOLERANCE {
        return None;
    }
    let reach = separation + OFFSET_TOLERANCE;
    let near = (0..3).all(|k| {
        a.bounds.min[k] - reach <= b.bounds.max[k] && b.bounds.min[k] <= a.bounds.max[k] + reach
    });
    if !near {
        return None;
    }
    let mut budget = SearchBudget::new(DISTANCE_BUDGET);
    // A search that runs out of steps gives a distance between two points of the faces, too long if
    // anything, so it never accepts faces further apart than the tolerance.
    let found = distance(
        a.target.borrowed(),
        b.target.borrowed(),
        false,
        DISTANCE_AGREEMENT,
        &mut budget,
    )?;
    let across = (found.distance.powi(2) - separation.powi(2)).max(0.).sqrt();
    ((found.distance - separation).abs() <= OFFSET_TOLERANCE && across <= OFFSET_TOLERANCE)
        .then_some((found.sites[0].point, found.sites[1].point))
}

/// The offset groups of `pairs`, in order of facing and separation, then of their first pairs.
pub(crate) fn offset_groups(
    part: &Part,
    pairs: &[OffsetPair],
    skipped: &mut Vec<Skipped>,
) -> Vec<OffsetGroup> {
    let neighbors = neighbors_of(part, pairs.iter().flat_map(|p| p.faces), skipped);
    let mut order = (0..pairs.len()).collect::<Vec<_>>();
    order.sort_by(|&i, &j| {
        let (p, q) = (&pairs[i], &pairs[j]);
        p.normals
            .cmp(&q.normals)
            .then(p.separation.total_cmp(&q.separation))
            .then(i.cmp(&j))
    });
    let mut buckets: Vec<Vec<usize>> = Vec::new();
    for i in order {
        match buckets.last_mut() {
            Some(bucket)
                if pairs[bucket[0]].normals == pairs[i].normals
                    && pairs[i].separation - pairs[bucket[0]].separation
                        <= SEPARATION_TOLERANCE =>
            {
                bucket.push(i);
            }
            _ => buckets.push(vec![i]),
        }
    }
    let near = |f: FaceKey, g: FaceKey| f == g || neighbors.get(&f).is_some_and(|n| n.contains(&g));
    let mut groups = Vec::new();
    for mut bucket in buckets {
        bucket.sort();
        let mut placed = BTreeSet::new();
        for &seed in &bucket {
            if !placed.insert(seed) {
                continue;
            }
            let mut sides = [BTreeSet::new(), BTreeSet::new()];
            let mut reached = vec![(seed, pairs[seed].faces)];
            let mut at = 0;
            while let Some(&(_, [first, second])) = reached.get(at) {
                at += 1;
                if !sides[1].contains(&first) {
                    sides[0].insert(first);
                }
                if !sides[0].contains(&second) {
                    sides[1].insert(second);
                }
                for &q in &bucket {
                    if placed.contains(&q) {
                        continue;
                    }
                    let [a, b] = pairs[q].faces;
                    let oriented = if near(first, a) || near(second, b) {
                        Some([a, b])
                    } else if near(first, b) || near(second, a) {
                        Some([b, a])
                    } else {
                        None
                    };
                    if let Some(faces) = oriented {
                        placed.insert(q);
                        reached.push((q, faces));
                    }
                }
            }
            groups.push(OffsetGroup {
                sides: sides.map(|side| side.into_iter().collect()),
                separation: pairs[seed].separation,
                normals: pairs[seed].normals,
            });
        }
    }
    groups
}
