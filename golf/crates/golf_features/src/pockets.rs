/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::FaceKey;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::Hole;
use crate::Regions;
use crate::Thread;

/// How far, in mm, a face's point may lie below a floor's plane without lifting the floor.
const FLOOR_PLANE: f64 = 1e-3;

/// How far, in mm, a face's point must lie from a floor's normal through the floor's point for its
/// normal to say whether it faces in.
const LATERAL: f64 = 1e-3;

/// The largest cosine between two planes' outward normals for one to close the other off.
const OPPOSING: f64 = -0.99;

/// A region sunk into the part from a plane floor.
#[derive(Clone, Debug, PartialEq)]
pub struct Pocket {
    /// Its place in the regions.
    pub region: usize,
    /// The region's plane faces that are floors, deepest first along the first floor's normal by
    /// key, then in key order.
    pub floors: Vec<FaceKey>,
    /// The deepest floor's outward normal, out of the pocket.
    pub up: Vector3,
}

/// The pockets among `regions`, in their order. A region all of whose faces are holes' or
/// threads' is none.
pub(crate) fn pockets(
    part: &Part,
    regions: &Regions,
    holes: &[Hole],
    threads: &[Thread],
) -> Vec<Pocket> {
    let claimed = holes
        .iter()
        .flat_map(Hole::faces)
        .chain(threads.iter().flat_map(Thread::faces))
        .collect::<BTreeSet<_>>();
    regions
        .regions
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.faces.iter().all(|f| claimed.contains(f)))
        .filter_map(|(i, r)| pocket(part, i, &r.faces))
        .collect()
}

/// A point inside each face, with the face's outward normal there, where they can be found.
fn points(part: &Part, faces: &[FaceKey]) -> BTreeMap<FaceKey, (Point3, Vector3)> {
    faces
        .iter()
        .filter_map(|&key| {
            let face = part.face(key).ok()?;
            let (_, p) = face.point_inside().ok()??;
            Some((key, (p.raw(), face.surface_normal_at(p).ok()?.raw())))
        })
        .collect()
}

/// The pocket of the region's faces, where a plane of it is a floor: no plane of the region faces
/// against it, every other face's point is above it, and the others' normals face in towards its
/// point on the whole.
fn pocket(part: &Part, region: usize, faces: &[FaceKey]) -> Option<Pocket> {
    let at = points(part, faces);
    let planes = faces
        .iter()
        .filter_map(|&key| {
            let frame = part
                .face(key)
                .ok()?
                .plane_frame()
                .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))
                .ok()??;
            Some((key, frame.z_dir))
        })
        .collect::<Vec<_>>();
    let floors = planes
        .iter()
        .filter(|&&(key, up)| {
            let closed = planes
                .iter()
                .any(|&(other, n)| other != key && up.dot(n) < OPPOSING);
            !closed && at.contains_key(&key) && floor(faces, key, up, &at)
        })
        .copied()
        .collect::<Vec<_>>();
    let &(_, reference) = floors.first()?;
    let depth = |key: &FaceKey| at.get(key).map_or(0., |(p, _)| p.dot(reference));
    let mut sorted = floors.clone();
    sorted.sort_by(|a, b| depth(&a.0).total_cmp(&depth(&b.0)).then(a.0.cmp(&b.0)));
    Some(Pocket {
        region,
        up: sorted[0].1,
        floors: sorted.into_iter().map(|(key, _)| key).collect(),
    })
}

fn floor(
    faces: &[FaceKey],
    key: FaceKey,
    up: Vector3,
    at: &BTreeMap<FaceKey, (Point3, Vector3)>,
) -> bool {
    let Some(&(base, _)) = at.get(&key) else {
        return false;
    };
    let others = || {
        faces
            .iter()
            .filter(|&&f| f != key)
            .filter_map(|f| at.get(f))
    };
    if !others().all(|(p, _)| (*p - base).dot(up) >= -FLOOR_PLANE) {
        return false;
    }
    let inward = others()
        .filter_map(|(p, n)| {
            let offset = base - *p;
            let lateral = offset - up * offset.dot(up);
            (lateral.length() > LATERAL).then(|| n.dot(lateral.normalize()))
        })
        .collect::<Vec<_>>();
    !inward.is_empty() && inward.iter().sum::<f64>() > 0.
}
