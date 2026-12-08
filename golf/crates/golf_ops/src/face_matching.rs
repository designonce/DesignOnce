/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::FaceKey;
use golf_core::part::PartView;

use crate::EdgeAlong;
use crate::Mapping;
use crate::OpError;

/// How a group of faces of one part corresponds to faces of another, by the surfaces they lie on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FaceChange {
    /// One face on each side shares a surface, orientation and whole-edge counterparts.
    /// An interior point of the first lies inside the second.
    Identical,
    /// One face on each side, on one surface and facing the same way, that are not [`Identical`](Self::Identical).
    Reshaped,
    /// One face on each side, on one surface, facing opposite ways.
    Flipped,
    /// One face of the first part on the surface of several of the second.
    Split,
    /// Several faces of the first part on the surface of one of the second.
    Merged,
    /// Several faces on each side on surfaces they share.
    Regrouped,
    /// A face of the second part on no surface of the first.
    Added,
    /// A face of the first part on no surface of the second.
    Removed,
}

/// A group of faces of two parts that lie on the same surfaces, and how they correspond.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceMatch {
    /// How the faces of the first part correspond to those of the second.
    pub change: FaceChange,
    /// The faces of the first part, then of the second, each in key order.
    pub faces: [Vec<FaceKey>; 2],
}

impl Mapping {
    /// Groups faces of the parts used to fill this mapping, in the same order and placements.
    /// Shared groups precede removed faces, then added faces; each operand's keys are ordered.
    ///
    /// # Errors
    ///
    /// [`OpError::Unsupported`] when a face matched one to one has no point inside it. Other errors
    /// when a face of `parts` cannot be read, such as a part that did not fill the mapping.
    pub fn match_faces(&self, parts: [PartView<'_>; 2]) -> Result<Vec<FaceMatch>, OpError> {
        // Faces joined through the surfaces they share, each group by its first part's faces and
        // its other part's.
        let mut groups = Vec::<[BTreeSet<FaceKey>; 2]>::new();
        let mut group_of = [BTreeMap::<FaceKey, usize>::new(), BTreeMap::new()];
        for (fa, _) in parts[0].faces() {
            if group_of[0].contains_key(&fa) {
                continue;
            }
            let group = groups.len();
            groups.push(Default::default());
            let mut next = vec![(0, fa)];
            while let Some((side, f)) = next.pop() {
                if group_of[side].insert(f, group).is_some() {
                    continue;
                }
                groups[group][side].insert(f);
                for shared in self.face(side, f).unwrap_or_default() {
                    next.push((1 - side, shared.face));
                }
            }
        }
        let ids = |faces: &BTreeSet<FaceKey>| faces.iter().copied().collect::<Vec<_>>();
        let mut shared = Vec::new();
        let mut removed = Vec::new();
        for [a, b] in &groups {
            let change = match ([a.len(), b.len()], a.first(), b.first()) {
                ([_, 0], ..) => {
                    removed.extend(a.iter().map(|&f| FaceMatch {
                        change: FaceChange::Removed,
                        faces: [vec![f], Vec::new()],
                    }));
                    continue;
                }
                ([1, 1], Some(&fa), Some(&fb)) => one_to_one(self, parts, fa, fb)?,
                ([1, _], ..) => FaceChange::Split,
                ([_, 1], ..) => FaceChange::Merged,
                _ => FaceChange::Regrouped,
            };
            shared.push(FaceMatch {
                change,
                faces: [ids(a), ids(b)],
            });
        }
        let added = parts[1]
            .faces()
            .filter(|(f, _)| !group_of[1].contains_key(f))
            .map(|(f, _)| FaceMatch {
                change: FaceChange::Added,
                faces: [Vec::new(), vec![f]],
            });
        Ok(shared.into_iter().chain(removed).chain(added).collect())
    }
}

fn one_to_one(
    mapping: &Mapping,
    parts: [PartView<'_>; 2],
    fa: FaceKey,
    fb: FaceKey,
) -> Result<FaceChange, OpError> {
    let same_direction = mapping
        .face(0, fa)
        .unwrap_or_default()
        .iter()
        .find(|s| s.face == fb)
        .is_some_and(|s| s.same_direction);
    if !same_direction {
        return Ok(FaceChange::Flipped);
    }
    // Each edge of either face runs all along an edge of the other face.
    let a = parts[0].face(fa)?;
    let b = parts[1].face(fb)?;
    let edges = [a.edges()?, b.edges()?];
    let whole = |side: usize| {
        edges[side].iter().all(|&e| {
            mapping.edge(side, e).is_some_and(|m| {
                m.along.iter().any(|along| match along {
                    EdgeAlong::Whole { edge, .. } => edges[1 - side].contains(edge),
                    _ => false,
                })
            })
        })
    };
    if !(whole(0) && whole(1)) {
        return Ok(FaceChange::Reshaped);
    }
    // Faces with the same edges on a closed surface, such as the two halves of a sphere, may cover
    // the parts of it either side of those edges.
    let point = a
        .point_inside()?
        .ok_or(OpError::Unsupported("a face with no interior point"))?
        .1;
    let inside = b.foot(point)?.is_some();
    Ok(if inside {
        FaceChange::Identical
    } else {
        FaceChange::Reshaped
    })
}
