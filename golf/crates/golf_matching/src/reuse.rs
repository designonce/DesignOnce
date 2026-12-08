/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use golf_ops::PartMatcher;
use golf_ops::PartReuse;
use serde::Serialize;

use crate::EntityKind;
use crate::EntityRef;
use crate::GeometryOptions;
use crate::RigidTransform;
use crate::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputSide {
    Old,
    New,
}

#[derive(Clone, Debug, Serialize)]
pub struct GeometryMember {
    pub definition: EntityRef,
    pub side: InputSide,
    pub representative_to_member: RigidTransform,
}

#[derive(Clone, Debug, Serialize)]
pub struct GeometryGroup {
    pub representative: EntityRef,
    pub representative_side: InputSide,
    pub members: Vec<GeometryMember>,
}

pub(crate) struct PreparedGroups<'a> {
    pub prepared: Vec<PartMatcher<'a>>,
    pub definitions: [Vec<usize>; 2],
    pub maps: [Vec<Arc<PartReuse>>; 2],
    pub groups: Vec<GeometryGroup>,
    pub checks: usize,
    pub limited: bool,
}

impl<'a> PreparedGroups<'a> {
    pub fn new(
        old: &'a Snapshot,
        new: &'a Snapshot,
        options: GeometryOptions,
    ) -> Result<Self, golf_ops::OpError> {
        let mut result = Self {
            prepared: Vec::new(),
            definitions: [Vec::new(), Vec::new()],
            maps: [Vec::new(), Vec::new()],
            groups: Vec::new(),
            checks: 0,
            limited: false,
        };
        let mut pointers = HashMap::new();
        let mut buckets = BTreeMap::<u64, Vec<usize>>::new();
        for (side, snapshot) in [old, new].into_iter().enumerate() {
            let input_side = if side == 0 {
                InputSide::Old
            } else {
                InputSide::New
            };
            for (ordinal, definition) in snapshot.definitions().enumerate() {
                let reference = EntityRef {
                    snapshot: snapshot.manifest().id.clone(),
                    kind: EntityKind::Definition,
                    ordinal,
                };
                let pointer = Arc::as_ptr(&definition.part);
                let (group, reuse) = if let Some((group, reuse)) = pointers.get(&pointer) {
                    (*group, Arc::clone(reuse))
                } else {
                    let matcher = PartMatcher::new(&definition.part);
                    let signature = matcher.reuse_signature(options.pair)?;
                    let mut confirmed = None;
                    for &group in buckets.get(&signature).into_iter().flatten() {
                        if result.checks == options.max_reuse_checks {
                            result.limited = true;
                            break;
                        }
                        result.checks += 1;
                        if let Some(reuse) =
                            result.prepared[group].exact_reuse(&matcher, options.pair)?
                        {
                            confirmed = Some((group, Arc::new(reuse)));
                            break;
                        }
                    }
                    let (group, reuse) = match confirmed {
                        Some(pair) => pair,
                        None => {
                            let group = result.prepared.len();
                            let reuse = Arc::new(PartReuse::identity(&definition.part));
                            result.prepared.push(matcher);
                            result.groups.push(GeometryGroup {
                                representative: reference.clone(),
                                representative_side: input_side,
                                members: Vec::new(),
                            });
                            buckets.entry(signature).or_default().push(group);
                            (group, reuse)
                        }
                    };
                    pointers.insert(pointer, (group, reuse.clone()));
                    (group, reuse)
                };
                result.definitions[side].push(group);
                result.groups[group].members.push(GeometryMember {
                    definition: reference,
                    side: input_side,
                    representative_to_member: reuse.representative_to_member().into(),
                });
                result.maps[side].push(reuse);
            }
        }
        Ok(result)
    }
}
