/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_bvh::Bvh;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceDomain;
use golf_core::geometry::FaceKey;
use golf_core::geometry::inspection::Geometry;
use golf_core::geometry::inspection::SearchBudget;
use golf_core::geometry::inspection::distance;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use rayon::prelude::*;

use crate::Skipped;
use crate::Thread;

/// The greatest thickness, in mm, of a thin wall.
pub const THIN_WALL: f64 = 2.;

/// The least thickness, in mm, of a thin wall: faces nearer than this meet.
const MEETING: f64 = 1e-2;

/// The largest cosine of the angle between the two faces' outward normals at their nearest points:
/// they turn more than 120 degrees from each other.
const OPPOSED: f64 = -0.5;

/// The agreement the least distance between two faces is found to.
const DISTANCE_AGREEMENT: f64 = 1e-3;

/// How many steps the search for the least distance between two faces may take.
const DISTANCE_BUDGET: usize = 2500;

/// Two faces with the part's material between them, nearer each other than [`THIN_WALL`].
#[derive(Clone, Debug, PartialEq)]
pub struct ThinWall {
    /// The lower key first.
    pub faces: [FaceKey; 2],
    /// The distance between the nearest points found on the faces, in mm.
    pub thickness: f64,
    /// The nearest points found, in the order of `faces`.
    pub points: [Point3; 2],
}

/// The thin walls of `part`, in key order of their faces. Two faces of one thread are none: its
/// flanks are as near each other as its pitch.
pub(crate) fn thin_walls(
    part: &Part,
    threads: &[Thread],
    skipped: &mut Vec<Skipped>,
) -> Vec<ThinWall> {
    let mut faces = Vec::new();
    for (key, _) in part.faces() {
        let found = part
            .face(key)
            .map_err(golf_core::geometry::DomainError::from)
            .and_then(|query| Ok((query.bounds()?.raw(), query.domain()?, query)));
        match found {
            Ok((bounds, domain, face)) => {
                if let FaceDomain::Parametric(domain) = domain.as_ref() {
                    faces.push((key, face, bounds, domain.domain.clone()));
                }
            }
            Err(error) => skipped.push(Skipped {
                entity: Entity::Face(key),
                error: error.into(),
            }),
        }
    }
    let tree = Bvh::new(
        &faces
            .iter()
            .map(|f| f.2.grown(THIN_WALL))
            .collect::<Vec<_>>(),
    );
    let thread_of = |face: FaceKey| threads.iter().position(|t| t.faces().any(|f| f == face));
    // Faces that share a vertex meet there, so are none.
    let at = part.faces().fold(
        BTreeMap::<_, BTreeSet<_>>::new(),
        |mut at, (face, record)| {
            for vertex in record
                .loops()
                .iter()
                .flatten()
                .flat_map(|coedge| coedge.edge.ends())
            {
                at.entry(vertex).or_default().insert(face);
            }
            at
        },
    );
    let mut touching = BTreeSet::new();
    for faces in at.values() {
        for &a in faces {
            touching.extend(faces.iter().filter(|&&b| a < b).map(|&b| (a, b)));
        }
    }
    let mut pairs = BTreeSet::new();
    for (i, f) in faces.iter().enumerate() {
        tree.overlapping(&f.2, |j| {
            if i < j {
                pairs.insert((i, j));
            }
        });
    }
    let pairs = pairs
        .into_iter()
        .filter(|&(i, j)| {
            let (a, b) = (faces[i].0, faces[j].0);
            let one_thread = thread_of(a).is_some_and(|t| Some(t) == thread_of(b));
            !one_thread && !touching.contains(&(a.min(b), a.max(b)))
        })
        .collect::<Vec<_>>();
    pairs
        .par_iter()
        .filter_map(|&(i, j)| {
            let (ka, fa, _, da) = &faces[i];
            let (kb, fb, _, db) = &faces[j];
            let mut budget = SearchBudget::new(DISTANCE_BUDGET);
            let found = distance(
                Geometry::Face {
                    surface: fa.surface().ok()?,
                    domain: da.as_ref(),
                    placement: Rigid::IDENTITY,
                },
                Geometry::Face {
                    surface: fb.surface().ok()?,
                    domain: db.as_ref(),
                    placement: Rigid::IDENTITY,
                },
                false,
                DISTANCE_AGREEMENT,
                &mut budget,
            )?;
            if !(MEETING < found.distance && found.distance < THIN_WALL) {
                return None;
            }
            let [pa, pb] = [found.sites[0].point, found.sites[1].point];
            let na = fa
                .surface_normal_at(golf_spaces::typed::Point::from_raw(pa))
                .ok()?
                .raw();
            let nb = fb
                .surface_normal_at(golf_spaces::typed::Point::from_raw(pb))
                .ok()?
                .raw();
            // Each face's outward normal points away from the other face: the material is between.
            let between = na.dot(pa - pb) > 0. && nb.dot(pb - pa) > 0.;
            (na.dot(nb) < OPPOSED && between).then_some(ThinWall {
                faces: [*ka, *kb],
                thickness: found.distance,
                points: [pa, pb],
            })
        })
        .collect()
}
