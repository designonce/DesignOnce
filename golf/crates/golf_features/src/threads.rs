/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

mod helical;
mod naming;
mod screw;

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_core::part::ThreadKey;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_spaces::typed::Vector;
use golf_threads::Designation;
use golf_threads::Hand;
use golf_threads::Side;
use itertools::Itertools;

use crate::AXIS_TOLERANCE;
use crate::FeatureError;
use crate::Skipped;
use crate::components::components;
use crate::neighbors_of;

/// How far apart, in mm, the radii of the cylinders of one chain may be.
const RADIUS_TOLERANCE: f64 = 1e-5;

/// A thread of a part, found one of three ways:
///
/// - Helicoid faces about one axis with one lead, with the cylinders or cones about that axis that
///   neighbour them, as golf makes threads. NURBS faces that are helicoids with straight
///   profiles, within the tolerance of the face and its edges, count as helicoid faces, as
///   threads written to files often are. The pitch, starts, hand, taper and flank angle are read
///   from the surfaces, and the thread is named by its [`Designation`] where it is a listed one.
/// - Two chains of cylinders about one axis, of different radii, both meeting the same two NURBS
///   faces that are not helicoids within that tolerance. Nothing exact gives their pitch, so it
///   and what follows from it are `None`.
/// - A thread the part records on a plain cylinder and does not model
///   ([`ThreadKind::Cosmetic`]), read from its record.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    /// Modelled in the part's faces, or recorded on a plain cylinder.
    pub kind: ThreadKind,
    /// The thread's axis. For a thread of helicoid faces it starts at the end of the flanks where
    /// the diameters are least, and points along the thread. For one of NURBS flanks it is the
    /// larger chain's first cylinder's axis.
    pub axis: Axis,
    /// The diameter of the crests of an outside thread or the roots of an inside one, in mm, at
    /// the axis's origin.
    pub major_diameter: f64,
    /// The diameter of the roots of an outside thread or the crests of an inside one, in mm, at
    /// the axis's origin.
    pub minor_diameter: f64,
    /// The diameter at which the ridges are half a pitch wide along the axis, in mm, at the axis's
    /// origin. `None` where the flanks are not straight in a plane through the axis, or the
    /// ridges' width does not change with the diameter.
    pub pitch_diameter: Option<f64>,
    /// The faces at the major diameter, in key order.
    pub major_faces: Vec<FaceKey>,
    /// The faces at the minor diameter, in key order.
    pub minor_faces: Vec<FaceKey>,
    /// The faces between the two diameters, in key order: two for each start, more where a face
    /// is split.
    pub flanks: Vec<FaceKey>,
    /// [`Side::External`] where the outward normals of its faces point away from the axis.
    pub side: Side,
    /// Which way the thread turns as it advances.
    pub hand: Option<Hand>,
    /// The distance between neighbouring ridges along the axis, in mm.
    pub pitch: Option<f64>,
    /// The number of separate ridges that wind side by side.
    pub starts: Option<u32>,
    /// The angle between the two flanks of a ridge, in radians, where every flank is straight in
    /// a plane through the axis and they all make one angle with it.
    pub flank_angle: Option<f64>,
    /// How much the diameters grow for each mm along the axis: zero for a parallel thread.
    pub taper: f64,
    /// How far the flanks reach along the axis, in mm.
    pub length: f64,
    /// The listed thread whose form, pitch, taper and diameters agree with the thread's, with its
    /// starts and hand but no class; for a cosmetic thread, the designation it was recorded with,
    /// its class included.
    pub designation: Option<Designation>,
    /// The record of a cosmetic thread; `None` for a modelled one.
    pub record: Option<ThreadKey>,
}

/// Whether a [`Thread`] is in the part's faces or only recorded on them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ThreadKind {
    /// Its grooves are faces of the part.
    Modelled,
    /// The part records it on a plain cylinder: the cylinder is at its major diameter outside a
    /// shaft and at its minor diameter inside a hole.
    Cosmetic,
}

impl Thread {
    /// Its major faces, then its minor faces, then its flanks.
    pub fn faces(&self) -> impl Iterator<Item = FaceKey> + '_ {
        self.major_faces
            .iter()
            .chain(&self.minor_faces)
            .chain(&self.flanks)
            .copied()
    }
}

/// The threads of `part`, of every kind, in the order of their first faces.
pub(crate) fn threads(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<Thread> {
    let mut found = modelled(part, skipped);
    found.extend(cosmetic(part, skipped));
    found.sort_by_key(|thread| thread.faces().min());
    found
}

/// The threads `part` models in its faces, helicoid flanks or two chains of cylinders that share
/// other NURBS flanks, in the order of their first faces, with the faces that could not be judged.
pub fn modelled_threads(part: &Part) -> (Vec<Thread>, Vec<Skipped>) {
    let mut skipped = Vec::new();
    let mut found = modelled(part, &mut skipped);
    found.sort_by_key(|thread| thread.faces().min());
    (found, skipped)
}

/// The threads of helicoid faces, then those of chains of cylinders whose NURBS flanks are not a
/// thread's helicoids.
fn modelled(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<Thread> {
    let mut found = helical::threads(part, skipped);
    let taken = found
        .iter()
        .flat_map(|thread| thread.flanks.iter().copied())
        .collect();
    found.extend(chained(part, &taken, skipped));
    found
}

/// The threads `part` records, each with its band cut short where its faces now end sooner.
fn cosmetic(part: &Part, skipped: &mut Vec<Skipped>) -> Vec<Thread> {
    part.threads()
        .filter_map(|(record, note)| {
            let read = || -> Result<Option<Thread>, (FaceKey, FeatureError)> {
                let Some(&first) = note.faces.first() else {
                    return Ok(None);
                };
                let origin = note.frame.translation();
                let direction = note.frame.transform_vector(Vector3::Z);
                let [from, to] = part
                    .thread_extent_over(note, note.faces.iter().copied())
                    .map_err(|e| (first, e.into()))?;
                let axis = Axis::new(origin + direction * from, direction)
                    .map_err(|e| (first, e.into()))?;
                let diameters = note.spec.diameters(note.side);
                let mut faces = note.faces.clone();
                faces.sort();
                let (major_faces, minor_faces) = match note.side {
                    Side::External => (faces, Vec::new()),
                    Side::Internal => (Vec::new(), faces),
                };
                Ok(Some(Thread {
                    kind: ThreadKind::Cosmetic,
                    axis,
                    major_diameter: diameters.major,
                    minor_diameter: diameters.minor,
                    pitch_diameter: Some(diameters.pitch),
                    major_faces,
                    minor_faces,
                    flanks: Vec::new(),
                    side: note.side,
                    hand: Some(note.spec.hand()),
                    pitch: Some(note.spec.pitch()),
                    starts: Some(note.spec.starts()),
                    flank_angle: Some(note.spec.form().flank_angle().to_radians()),
                    taper: 0.,
                    length: to - from,
                    designation: note.spec.designation(),
                    record: Some(record),
                }))
            };
            read().unwrap_or_else(|skip| {
                skipped.push(skip.into());
                None
            })
        })
        .collect()
}

/// A chain of neighbouring cylinders of one radius about one axis.
struct Chain {
    faces: Vec<FaceKey>,
    axis: Axis,
    radius: f64,
    bounds: Aabb<Vector3>,
    /// The NURBS faces next to any of its cylinders.
    nurbs: BTreeSet<FaceKey>,
}

/// The threads of two chains of cylinders that share two NURBS flanks, none of them `taken`.
fn chained(part: &Part, taken: &BTreeSet<FaceKey>, skipped: &mut Vec<Skipped>) -> Vec<Thread> {
    let mut cylinders = BTreeMap::new();
    let mut nurbs = BTreeSet::new();
    for (key, _) in part.faces() {
        let surface = match part.face(key).and_then(|q| q.surface()) {
            Ok(surface) => surface,
            Err(error) => {
                skipped.push(Skipped {
                    entity: Entity::Face(key),
                    error: error.into(),
                });
                continue;
            }
        };
        match (surface.as_geometry(), surface.turned_about()) {
            (Surface::Cylinder(c), Some(Turned::Axis(axis))) => {
                match part
                    .face(key)
                    .map_err(golf_core::geometry::DomainError::from)
                    .and_then(|query| query.bounds().map(golf_core::geometry::typed::Bounds::raw))
                {
                    Ok(bounds) => {
                        cylinders.insert(key, (axis, c.radius(), bounds));
                    }
                    Err(error) => skipped.push(Skipped {
                        entity: Entity::Face(key),
                        error: error.into(),
                    }),
                }
            }
            (Surface::Nurbs(_), _) if !taken.contains(&key) => {
                nurbs.insert(key);
            }
            _ => {}
        }
    }
    let neighbors = neighbors_of(part, cylinders.keys().copied(), skipped);
    let same = |a: &FaceKey, b: &FaceKey| match (cylinders.get(a), cylinders.get(b)) {
        (Some((xa, ra, ba)), Some((xb, rb, bb))) => {
            (ra - rb).abs() <= RADIUS_TOLERANCE && xa.coaxial(xb, &ba.union(bb), AXIS_TOLERANCE)
        }
        _ => false,
    };
    let links = neighbors.iter().flat_map(|(a, found)| {
        found
            .iter()
            .filter(|b| same(a, b))
            .map(|&b| (*a, b))
            .collect::<Vec<_>>()
    });
    let chains = components(neighbors.keys().copied(), links)
        .into_iter()
        .filter_map(|faces| {
            let (axis, radius, _) = *cylinders.get(&faces[0])?;
            let bounds = faces
                .iter()
                .filter_map(|f| cylinders.get(f).map(|(_, _, b)| *b))
                .reduce(|a, b| a.union(&b))?;
            let next = faces
                .iter()
                .flat_map(|f| neighbors.get(f).into_iter().flatten())
                .filter(|f| nurbs.contains(f))
                .copied()
                .collect();
            Some(Chain {
                faces,
                axis,
                radius,
                bounds,
                nurbs: next,
            })
        })
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    for [a, b] in chains.iter().array_combinations() {
        if (a.radius - b.radius).abs() <= RADIUS_TOLERANCE
            || !a
                .axis
                .coaxial(&b.axis, &a.bounds.union(&b.bounds), AXIS_TOLERANCE)
        {
            continue;
        }
        let shared = a.nurbs.intersection(&b.nurbs).copied().collect::<Vec<_>>();
        let &[first, second] = shared.as_slice() else {
            continue;
        };
        let (major, minor) = if a.radius > b.radius { (a, b) } else { (b, a) };
        let read = side_of(part, &major.axis, major.faces.iter().copied())
            .and_then(|side| Ok(side.zip(extent_along(part, &major.axis, [first, second])?)));
        match read {
            Ok(Some((side, (from, to)))) => found.push(Thread {
                kind: ThreadKind::Modelled,
                axis: major.axis,
                major_diameter: 2. * major.radius,
                minor_diameter: 2. * minor.radius,
                pitch_diameter: None,
                major_faces: major.faces.clone(),
                minor_faces: minor.faces.clone(),
                flanks: vec![first, second],
                side,
                hand: None,
                pitch: None,
                starts: None,
                flank_angle: None,
                taper: 0.,
                length: to - from,
                designation: None,
                record: None,
            }),
            Ok(None) => {}
            Err(skip) => skipped.push(skip.into()),
        }
    }
    found
}

/// [`Side::External`] where the outward normal at a point inside the first of `faces` that is not
/// square to the radius there points away from `axis`; `None` where every face is square to it.
fn side_of(
    part: &Part,
    axis: &Axis,
    faces: impl IntoIterator<Item = FaceKey>,
) -> Result<Option<Side>, (FaceKey, FeatureError)> {
    for key in faces {
        let query = part.face(key).map_err(|e| (key, e.into()))?;
        let (uv, point) = query
            .point_inside()
            .map_err(|e| (key, e.into()))?
            .ok_or((key, FeatureError::NoPointInside))?;
        let Some(normal) = query.normal(uv).map_err(|e| (key, e.into()))? else {
            continue;
        };
        let Some(out) = (point.raw() - axis.closest_point(point.raw())).try_normalize() else {
            continue;
        };
        // Both are unit vectors: their product has the rounding of a sum of three terms of 1.
        let across = normal.raw().dot(out);
        if across.abs() > rounding::over(3, 1.) {
            return Ok(Some(match across > 0. {
                true => Side::External,
                false => Side::Internal,
            }));
        }
    }
    Ok(None)
}

/// The least and greatest distance along `axis` from its origin over `faces`; `None` where no
/// face has loops.
fn extent_along(
    part: &Part,
    axis: &Axis,
    faces: impl IntoIterator<Item = FaceKey>,
) -> Result<Option<(f64, f64)>, (FaceKey, FeatureError)> {
    let at = axis.origin().dot(axis.direction());
    faces.into_iter().try_fold(None, |range, key| {
        let found = part
            .face(key)
            .map_err(golf_core::geometry::DomainError::from)
            .and_then(|query| query.extent_along(Vector::from_raw(axis.direction())))
            .map_err(|e| (key, FeatureError::from(e)))?;
        Ok(match (range, found) {
            (Some((lo, hi)), Some((from, to))) => {
                Some((f64::min(lo, from - at), f64::max(hi, to - at)))
            }
            (None, Some((from, to))) => Some((from - at, to - at)),
            (range, None) => range,
        })
    })
}
