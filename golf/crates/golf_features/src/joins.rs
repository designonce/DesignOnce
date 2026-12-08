/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Dihedral;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::RelationError;
use golf_core::part::Part;
use rayon::prelude::*;

use crate::FeatureError;
use crate::Skipped;

/// How far from π, in radians, the angle between two faces may be for them to meet smoothly: one
/// degree.
pub const SMOOTH_ANGLE: f64 = PI / 180.;

/// How an edge's two faces meet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    /// The faces, in the order the part lists them for the edge.
    pub faces: [FaceKey; 2],
    /// Made with [`SMOOTH_ANGLE`].
    pub dihedral: Dihedral,
    /// For a smooth edge, the lowest and highest sum of its faces' normal curvatures across it
    /// from [`golf_core::geometry::EdgeQuery::bend_across_with_error`]. The estimated error must
    /// allow a single region decision. Other edges and unresolved bends give `None`.
    pub bend: Option<(f64, f64)>,
}

impl Join {
    /// Whether both faces are among `faces`.
    pub(crate) fn within(&self, faces: &BTreeSet<FaceKey>) -> bool {
        self.faces.iter().all(|face| faces.contains(face))
    }
}

/// Each edge of `part` between exactly two faces with how they meet, and the edges whose join
/// could not be found.
pub(crate) fn joins(part: &Part) -> (BTreeMap<EdgeKey, Join>, Vec<Skipped>) {
    let keys = part.edges().map(|(key, _)| key).collect::<Vec<_>>();
    let found = keys
        .par_iter()
        .map(|&key| {
            let view = part.edge(key)?;
            let faces = view.two_faces()?;
            let dihedral = view.dihedral_range(SMOOTH_ANGLE)?;
            let bend = match dihedral.is_smooth() {
                true => view
                    .bend_across_with_error()
                    .ok()
                    .and_then(|((lo, hi), e)| {
                        (crate::regions::joins_bend((lo - e, hi - e))
                            == crate::regions::joins_bend((lo + e, hi + e)))
                        .then_some((lo, hi))
                    }),
                false => None,
            };
            Ok(Join {
                faces,
                dihedral,
                bend,
            })
        })
        .collect::<Vec<Result<Join, FeatureError>>>();
    keys.into_iter().zip(found).fold(
        (BTreeMap::new(), Vec::new()),
        |(mut joins, mut skipped), (key, found)| {
            match found {
                Ok(join) => {
                    joins.insert(key, join);
                }
                Err(FeatureError::Relation(RelationError::NotTwoFaces)) => {}
                Err(error) => skipped.push(Skipped {
                    entity: Entity::Edge(key),
                    error,
                }),
            }
            (joins, skipped)
        },
    )
}
