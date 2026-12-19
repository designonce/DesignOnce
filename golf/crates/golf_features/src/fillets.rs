/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Axis;
use golf_core::geometry::Curvature;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::part::Part;
use golf_ops::blends::FilletChain;
use golf_ops::blends::FilletFace;
use golf_ops::blends::FilletKind;
use golf_ops::blends::fillet_bend;
use golf_ops::blends::fillet_shape;
use golf_ops::blends::is_fillet_end;
use golf_ops::blends::shares_wide_cylinder;
use itertools::Itertools;

use crate::FeatureError;
use crate::Hints;
use crate::Skipped;

/// A face that rounds a corner: part of a cylinder or torus that stops short of a whole turn round
/// its axis, or of a sphere, that bends one way only.
#[derive(Clone, Debug, PartialEq)]
pub struct Fillet {
    /// The face.
    pub face: FaceKey,
    /// The surface the face is part of, with its radii.
    pub kind: FilletKind,
    /// The cylinder's or torus's axis; `None` for a sphere.
    pub axis: Option<Axis>,
    /// How far round its axis the face turns, in radians; `None` for a sphere.
    pub sweep: Option<f64>,
    /// The two faces the fillet joins, in key order: its neighbours across edges that are not
    /// circles of its radius, where there are exactly two.
    pub sides: Option<[FaceKey; 2]>,
}

/// The concave and the convex fillets of `part`, in face key order.
pub(crate) fn fillets(part: &Part, skipped: &mut Vec<Skipped>) -> (Vec<Fillet>, Vec<Fillet>) {
    let (mut concave, mut convex) = (Vec::new(), Vec::new());
    for (key, _) in part.faces() {
        match fillet(part, key) {
            Ok(Some((Curvature::Concave, fillet))) => concave.push(fillet),
            Ok(Some((_, fillet))) => convex.push(fillet),
            Ok(None) => {}
            Err(error) => skipped.push(Skipped {
                entity: Entity::Face(key),
                error,
            }),
        }
    }
    (concave, convex)
}

/// The face as a fillet, with which way it bends; `None` for a face that is not one.
fn fillet(part: &Part, key: FaceKey) -> Result<Option<(Curvature, Fillet)>, FeatureError> {
    let Some((kind, sweep)) = fillet_shape(part, key)? else {
        return Ok(None);
    };
    let Some(bend) = fillet_bend(part, key)? else {
        return Ok(None);
    };
    if matches!(kind, FilletKind::Cylindrical { .. }) && shares_wide_cylinder(part, key)? {
        return Ok(None);
    }
    let query = part.face(key)?;
    let axis = match sweep {
        Some(_) => query
            .axis()
            .map(|axis| axis.map(golf_core::geometry::typed::Axis::raw))?,
        None => None,
    };
    let across = query
        .neighbors_by_edge()?
        .into_iter()
        .map(|(edge, other)| {
            let end = is_fillet_end(part, key, kind, edge)?;
            Ok((!end).then_some(other))
        })
        .collect::<Result<Vec<_>, FeatureError>>()?;
    let sides = across
        .into_iter()
        .flatten()
        .sorted()
        .dedup()
        .collect_tuple()
        .map(|(a, b)| [a, b]);
    Ok(Some((
        bend,
        Fillet {
            face: key,
            kind,
            axis,
            sweep,
            sides,
        },
    )))
}

/// Joins the fillet faces of `hints` into chains across smooth edges, excluding split pieces of
/// one surface that together turn a whole way round.
pub(crate) fn fillet_chains(
    part: &Part,
    hints: &Hints,
    skipped: &mut Vec<Skipped>,
) -> Vec<FilletChain> {
    let faces = hints
        .concave_fillets
        .iter()
        .map(|f| FilletFace {
            face: f.face,
            kind: f.kind,
            sweep: f.sweep,
            bend: Curvature::Concave,
        })
        .chain(hints.convex_fillets.iter().map(|f| FilletFace {
            face: f.face,
            kind: f.kind,
            sweep: f.sweep,
            bend: Curvature::Convex,
        }))
        .collect::<Vec<_>>();
    let (chains, blend_skipped) = golf_ops::blends::fillet_chains(part, &faces);
    for skip in blend_skipped {
        let item = Skipped {
            entity: skip.entity,
            error: skip.error.into(),
        };
        if !skipped.contains(&item) {
            skipped.push(item);
        }
    }
    chains
}
