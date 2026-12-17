/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The sketches and chains a part keeps, and what a part makes from them.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::part::BodyKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Owner;
use golf_core::part::Profile;
use golf_core::part::ProfileKey;
use golf_core::part::ProfileKind;
use golf_ops::BooleanOp;
use golf_ops::EndFaces;
use golf_ops::OpError;

use crate::Chain;
use crate::ChainOffset;
use crate::Corners;
use crate::EntityId;
use crate::ErrorKind;
use crate::ModelError;
use crate::ModellingBody;
use crate::ModellingChain;
use crate::ModellingFace;
use crate::ModellingSheet;
use crate::ModellingSketch;
use crate::Part;
use crate::Result;
use crate::Sketch;

/// One body an extrusion made or changed, with its faces the extrusion made, by where they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extruded {
    /// The body.
    pub body: ModellingBody,
    /// Its faces on the sketch's plane, where the extrusion starts.
    pub start_faces: Vec<ModellingFace>,
    /// Its faces where the extrusion ends, along the plane's normal for the distance given, or
    /// against it for a negative distance.
    pub end_faces: Vec<ModellingFace>,
    /// Its faces the sketch's curves swept.
    pub walls: Vec<ModellingFace>,
}

/// One extrusion edit with its per-body face selections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extrusion {
    /// The changes to the part across every region of the sketch.
    pub changes: crate::Changes,
    /// The resulting bodies with their start, end and wall faces.
    pub regions: Vec<Extruded>,
}

/// The chains and sketches [`ModellingChain::offset`] added to a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffsetChains {
    /// The changes to the part.
    pub changes: crate::Changes,
    /// The open runs, in the order of their first parts; each runs the chain's way.
    pub chains: Vec<ModellingChain>,
    /// A sketch for each closed loop, in the order of their first parts.
    pub loops: Vec<ModellingSketch>,
}

/// The bodies and sheets an edit added to a part, in key order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// The changes to the part.
    pub changes: crate::Changes,
    /// The bodies.
    pub bodies: Vec<ModellingBody>,
    /// The sheets.
    pub sheets: Vec<ModellingSheet>,
}

impl Part {
    /// Adds `sketch` to the part, which keeps it with its bodies, and returns its handle.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the part cannot be edited.
    pub fn add_sketch(&mut self, sketch: &Sketch) -> Result<ModellingSketch> {
        let key = self.add_profile("add_sketch", sketch.profile(ProfileKind::Sketch)?)?;
        ModellingSketch::new(self.part(), key)
    }

    /// Adds `chain` to the part, which keeps it with its bodies, and returns its handle.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the part cannot be edited.
    pub fn add_chain(&mut self, chain: &Chain) -> Result<ModellingChain> {
        let key = self.add_profile("add_chain", chain.sketch.profile(ProfileKind::Chain)?)?;
        ModellingChain::new(self.part(), key)
    }

    /// The sketches the part keeps, in key order.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where a sketch has no identity.
    pub fn sketches(&self) -> Result<Vec<ModellingSketch>> {
        self.profile_keys(ProfileKind::Sketch)
            .map(|key| ModellingSketch::new(self.part(), key))
            .collect()
    }

    /// The chains the part keeps, in key order.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where a chain has no identity.
    pub fn chains(&self) -> Result<Vec<ModellingChain>> {
        self.profile_keys(ProfileKind::Chain)
            .map(|key| ModellingChain::new(self.part(), key))
            .collect()
    }

    fn profile_keys(&self, kind: ProfileKind) -> impl Iterator<Item = ProfileKey> + '_ {
        self.part()
            .profiles()
            .filter(move |(_, profile)| profile.kind == kind)
            .map(|(key, _)| key)
    }

    fn add_profile(&mut self, operation: &'static str, profile: Profile) -> Result<ProfileKey> {
        self.edit_profile(operation, &[], |batch| batch.add_profile(profile))
    }

    /// Edits the part's profiles in one batch with `edit`, and returns the key of the profile at
    /// the index `edit` returns.
    fn edit_profile(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        edit: impl FnOnce(
            &mut golf_core::part::Batch<'_>,
        ) -> Result<usize, golf_core::part::OperationError>,
    ) -> Result<ProfileKey> {
        let mut key = None;
        self.edit_session(operation, inputs, |op| {
            let mut batch = op.batch()?;
            let index = edit(&mut batch)?;
            key = batch.materialize()?.profiles().get(index).copied();
            Ok(())
        })?;
        key.ok_or_else(|| ModelError::new(ErrorKind::Failed, operation, "no profile was made"))
    }

    /// Adds copies of the bodies and sheets of `made` to the part in one edit named `operation`,
    /// about `inputs`, and returns their handles. `made` does not change.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the part cannot be edited.
    pub fn add_made(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        made: &Part,
    ) -> Result<Made> {
        let mut owners = Vec::new();
        let changes = self.edit_tracked(operation, inputs, |op| {
            golf_ops::apply_gather(op, &[made.part()])?;
            owners = op
                .report()?
                .made
                .iter()
                .filter_map(|entity| entity.owner())
                .collect();
            Ok(())
        })?;
        owners.sort();
        let part = self.part();
        let mut result = Made {
            changes,
            ..Made::default()
        };
        for owner in owners {
            match owner {
                Owner::Body(key) => result.bodies.push(ModellingBody::new(part, key)?),
                Owner::Sheet(key) => result.sheets.push(ModellingSheet::new(part, key)?),
                Owner::Wireframe(_) => {}
            }
        }
        Ok(result)
    }
}

impl ModellingSketch {
    fn record<'a>(
        &self,
        part: &'a Part,
        operation: &'static str,
    ) -> Result<(ProfileKey, &'a Profile)> {
        let key = self.key_at(part, operation)?;
        let profile = part.part().profile(key).map_err(|error| {
            ModelError::new(ErrorKind::Failed, operation, error.to_string()).selection(*self)
        })?;
        Ok((key, profile))
    }

    /// The sketch's curves and plane in `part`.
    ///
    /// # Errors
    ///
    /// As [`ModellingFace`]'s methods: where the handle names no sketch of `part`, or several.
    pub fn sketch(&self, part: &Part) -> Result<Sketch> {
        Sketch::from_profile(self.record(part, "sketch")?.1)
    }

    /// Changes the sketch in `part` to what `change` makes of it, keeping its identity, and returns
    /// its handle in the edited part. Where `change` fails the part is unchanged.
    ///
    /// # Errors
    ///
    /// The error of `change`, named after `operation`, and those of [`sketch`](Self::sketch).
    pub fn edit(
        &self,
        part: &mut Part,
        operation: &'static str,
        change: impl FnOnce(&Sketch) -> Result<Sketch>,
    ) -> Result<Self> {
        let (key, profile) = self.record(part, operation)?;
        let changed = change(&Sketch::from_profile(profile)?).map_err(|e| e.during(operation))?;
        let profile = changed.profile(ProfileKind::Sketch)?;
        let key = part.edit_profile(operation, &[self.debug_record_key()], |batch| {
            batch.replace_profile(key, profile)
        })?;
        Self::new(part.part(), key)
    }

    /// A copy of the sketch, with an identity of its own, added to `part`, which holds it.
    ///
    /// # Errors
    ///
    /// Those of [`sketch`](Self::sketch).
    pub fn copy(&self, part: &mut Part) -> Result<Self> {
        let sketch = self.sketch(part)?;
        part.add_sketch(&sketch)
    }

    /// A copy of the sketch of `part`, with an identity of its own, added to `to`.
    ///
    /// # Errors
    ///
    /// Those of [`sketch`](Self::sketch).
    pub fn copy_to(&self, part: &Part, to: &mut Part) -> Result<Self> {
        to.add_sketch(&self.sketch(part)?)
    }

    /// Removes the sketch from `part`. Its handle then resolves to nothing.
    ///
    /// # Errors
    ///
    /// Those of [`sketch`](Self::sketch).
    pub fn remove(&self, part: &mut Part) -> Result<crate::Changes> {
        let (key, _) = self.record(part, "remove")?;
        part.edit_tracked("remove", &[self.debug_record_key()], |op| {
            let mut batch = op.batch()?;
            batch.remove_profile(key)?;
            batch.materialize().map(|_| ())?;
            Ok(())
        })
    }

    /// Adds to `part` the bodies and sheets of the part `build` makes from the sketch. The sketch
    /// stays in `part`.
    ///
    /// # Errors
    ///
    /// The error of `build`, named after `operation`, and those of [`sketch`](Self::sketch).
    pub fn make(
        &self,
        part: &mut Part,
        operation: &'static str,
        build: impl FnOnce(&Sketch) -> Result<Part>,
    ) -> Result<Made> {
        let made = build(&self.sketch(part)?).map_err(|e| e.during(operation))?;
        part.add_made(operation, &[self.debug_record_key()], &made)
    }

    /// Adds to `part` the solid each region of the sketch sweeps moving `distance` along its
    /// plane's normal, or against it where negative, each a body of its own. The sketch stays in
    /// `part`. Returns each body with its faces, in the order of the sketch's regions.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the sketch bounds no area or
    /// `distance` is zero, and those of [`sketch`](Self::sketch).
    pub fn extrude(&self, part: &mut Part, distance: f64) -> Result<Extrusion> {
        let operation = "extrude";
        let tools = self.tools(part, operation, distance)?;
        let mut groups = Vec::new();
        let changes = part.edit_tracked(operation, &[self.debug_record_key()], |op| {
            golf_ops::apply_gather(op, &tools.iter().map(|(t, _)| t).collect::<Vec<_>>())?;
            groups = grouped(op, &tools)?;
            Ok(())
        })?;
        Ok(Extrusion {
            changes,
            regions: extruded(part, groups)?,
        })
    }

    /// Fuses to the body `target` of `part` the solid [`extrude`](Self::extrude) would make, in one
    /// edit. Returns the bodies the edit made with their faces from the extrusion.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument), naming the regions, where a region of the
    /// sketch would make a body apart from `target`; the part is then unchanged. The errors of
    /// [`extrude`](Self::extrude) and of a fuse.
    pub fn extrude_add(
        &self,
        part: &mut Part,
        target: &ModellingBody,
        distance: f64,
    ) -> Result<Extrusion> {
        self.extrude_onto(part, target, distance, BooleanOp::Fuse, "extrude_add")
    }

    /// Cuts from the body `target` of `part` the solid [`extrude`](Self::extrude) would make, in
    /// one edit. Returns the bodies left with their faces from the extrusion: a blind pocket has
    /// its floor among the end faces, a cut through the body none.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument), naming the regions, where a region of the
    /// sketch would remove no material from `target`, as where it only touches it; the part is
    /// then unchanged. The errors of [`extrude`](Self::extrude) and of a cut.
    pub fn extrude_cut(
        &self,
        part: &mut Part,
        target: &ModellingBody,
        distance: f64,
    ) -> Result<Extrusion> {
        self.extrude_onto(part, target, distance, BooleanOp::Cut, "extrude_cut")
    }

    fn extrude_onto(
        &self,
        part: &mut Part,
        target: &ModellingBody,
        distance: f64,
        op: BooleanOp,
        operation: &'static str,
    ) -> Result<Extrusion> {
        let inputs = [self.debug_record_key(), target.debug_record_key()];
        let tools = self.tools(part, operation, distance)?;
        let key = single_body(target, part, operation)?;
        // Cut regions that leave no face but each remove material alone, which happens where one
        // takes away the whole target.
        let mut removing = BTreeSet::new();
        loop {
            let mut groups = Vec::new();
            let mut refused = Vec::new();
            let mut faceless = Vec::new();
            let result = part.edit_tracked(operation, &inputs, |edit| {
                let refs = tools.iter().map(|(t, _)| t).collect::<Vec<_>>();
                edit.with_bodies(&[key], |edit| golf_ops::apply_booleans(edit, &refs, op))?;
                groups = grouped(edit, &tools)?;
                match op {
                    BooleanOp::Fuse => refused = apart_from(edit, key, &groups)?,
                    _ => {
                        let used = groups
                            .iter()
                            .flat_map(|group| group.tools.iter().copied())
                            .collect::<BTreeSet<_>>();
                        faceless = (0..tools.len())
                            .filter(|i| !used.contains(i) && !removing.contains(i))
                            .collect();
                    }
                }
                match refused.is_empty() && faceless.is_empty() {
                    true => Ok(()),
                    false => Err(OpError::Invalid(
                        "a region of the sketch does not meet the body",
                    )),
                }
            });
            let retry = !faceless.is_empty();
            for i in faceless {
                match removes_material(part, key, &tools[i..=i], operation)? {
                    true => removing.insert(i),
                    false => {
                        refused.push(i);
                        true
                    }
                };
            }
            if !refused.is_empty() {
                let regions = refused
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let what = match op {
                    BooleanOp::Fuse => "would not touch the body",
                    _ => "would remove no material from the body",
                };
                return Err(ModelError::invalid(
                    operation,
                    format!("region {regions} of the sketch {what}; nothing was changed"),
                )
                .input_records(part, inputs));
            }
            // Where every faceless region removed material alone, the edit runs again accepting
            // them.
            if !retry {
                return Ok(Extrusion {
                    changes: result?,
                    regions: extruded(part, groups)?,
                });
            }
        }
    }

    /// The solid each region of the sketch sweeps, with its end faces.
    fn tools(
        &self,
        part: &Part,
        operation: &'static str,
        distance: f64,
    ) -> Result<Vec<(golf_core::part::Part, EndFaces)>> {
        let sketch = self.sketch(part)?;
        let plane = sketch.plane().isometry()?;
        sketch
            .regions(operation)?
            .iter()
            .map(|region| {
                golf_ops::extrude_ends(region, plane.raw(), distance)
                    .map(|(tool, _, ends)| (tool, ends))
                    .map_err(|error| {
                        ModelError::kernel(operation, error, &[self.debug_record_key()])
                    })
            })
            .collect()
    }
}

/// The one body `target` names in `part`.
fn single_body(target: &ModellingBody, part: &Part, operation: &'static str) -> Result<BodyKey> {
    crate::topology::single(
        &target.keys_at(part, operation)?,
        target.debug_record_key(),
        operation,
    )
}

/// The tools, by index, whose faces are only in bodies of the edit's result apart from the one the
/// body `target` became.
fn apart_from(
    operation: &Operation,
    target: BodyKey,
    groups: &[Group],
) -> Result<Vec<usize>, OpError> {
    let report = operation.report()?;
    let from_target = |body: BodyKey| match report.body_sources.get(&body) {
        Some(sources) => sources.targets.contains(&(report.input, target)),
        None => body == target,
    };
    let joined = groups
        .iter()
        .filter(|group| from_target(group.body))
        .flat_map(|group| group.tools.iter().copied())
        .collect::<BTreeSet<_>>();
    Ok(groups
        .iter()
        .flat_map(|group| group.tools.iter().copied())
        .filter(|tool| !joined.contains(tool))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

/// Whether cutting `tool` alone from a copy of `part` holding only the body `target` takes material
/// away: the body goes, or keeps a face of the tool.
fn removes_material(
    part: &Part,
    target: BodyKey,
    tool: &[(golf_core::part::Part, EndFaces)],
    operation: &'static str,
) -> Result<bool> {
    let mut alone = part.retaining(&[Owner::Body(target)], operation)?;
    let mut removed = false;
    alone.edit_session(operation, &[], |edit| {
        golf_ops::apply_booleans(edit, &[&tool[0].0], BooleanOp::Cut)?;
        removed = edit.part()?.bodies().next().is_none() || !grouped(edit, tool)?.is_empty();
        Ok(())
    })?;
    Ok(removed)
}

/// A body of an edited part with faces that came from the tools of an extrusion.
struct Group {
    body: BodyKey,
    /// Its start, end and wall faces.
    faces: [Vec<FaceKey>; 3],
    /// The tools its faces came from, by index.
    tools: BTreeSet<usize>,
}

/// The bodies of the part `operation` is editing that hold faces from `tools`, by where each face
/// was on its tool.
fn grouped(
    operation: &Operation,
    tools: &[(golf_core::part::Part, EndFaces)],
) -> Result<Vec<Group>, OpError> {
    let report = operation.report()?;
    let part = operation.part()?;
    let mut origins = BTreeMap::<FaceKey, (usize, usize)>::new();
    for (entity, source) in &report.sources {
        let Entity::Face(face) = *entity else {
            continue;
        };
        let tool = tools.iter().position(|(t, _)| t.key() == source.part);
        if let (Some(i), Entity::Face(from)) = (tool, source.key) {
            let ends = &tools[i].1;
            let place = match (ends[0].contains(&from), ends[1].contains(&from)) {
                (true, _) => 0,
                (_, true) => 1,
                _ => 2,
            };
            origins.insert(face, (i, place));
        }
    }
    let mut groups = Vec::new();
    for (body, _) in part.bodies() {
        let members = part.owner_members(Owner::Body(body))?;
        let mut group = Group {
            body,
            faces: Default::default(),
            tools: BTreeSet::new(),
        };
        for face in members.faces {
            if let Some(&(tool, place)) = origins.get(&face) {
                group.faces[place].push(face);
                group.tools.insert(tool);
            }
        }
        if !group.tools.is_empty() {
            groups.push(group);
        }
    }
    groups.sort_by_key(|group| group.tools.first().copied());
    Ok(groups)
}

fn extruded(part: &Part, groups: Vec<Group>) -> Result<Vec<Extruded>> {
    let at = part.part();
    let faces = |keys: &[FaceKey]| -> Result<Vec<ModellingFace>> {
        keys.iter()
            .map(|&key| ModellingFace::new(at, key))
            .collect()
    };
    groups
        .into_iter()
        .map(|group| {
            let [start, end, walls] = &group.faces;
            Ok(Extruded {
                body: ModellingBody::new(at, group.body)?,
                start_faces: faces(start)?,
                end_faces: faces(end)?,
                walls: faces(walls)?,
            })
        })
        .collect()
}

impl ModellingChain {
    fn record<'a>(
        &self,
        part: &'a Part,
        operation: &'static str,
    ) -> Result<(ProfileKey, &'a Profile)> {
        let key = self.key_at(part, operation)?;
        let profile = part.part().profile(key).map_err(|error| {
            ModelError::new(ErrorKind::Failed, operation, error.to_string()).selection(*self)
        })?;
        Ok((key, profile))
    }

    /// The chain's curves and plane in `part`.
    ///
    /// # Errors
    ///
    /// As [`ModellingFace`]'s methods: where the handle names no chain of `part`, or several.
    pub fn chain(&self, part: &Part) -> Result<Chain> {
        Ok(Chain {
            sketch: Sketch::from_profile(self.record(part, "chain")?.1)?,
        })
    }

    /// Changes the chain in `part` to what `change` makes of it, keeping its identity, and returns
    /// its handle in the edited part. Where `change` fails the part is unchanged.
    ///
    /// # Errors
    ///
    /// The error of `change`, named after `operation`, and those of [`chain`](Self::chain).
    pub fn edit(
        &self,
        part: &mut Part,
        operation: &'static str,
        change: impl FnOnce(&Chain) -> Result<Chain>,
    ) -> Result<Self> {
        let (key, _) = self.record(part, operation)?;
        let changed = change(&self.chain(part)?).map_err(|e| e.during(operation))?;
        let profile = changed.sketch.profile(ProfileKind::Chain)?;
        let key = part.edit_profile(operation, &[self.debug_record_key()], |batch| {
            batch.replace_profile(key, profile)
        })?;
        Self::new(part.part(), key)
    }

    /// A copy of the chain, with an identity of its own, added to `part`, which holds it.
    ///
    /// # Errors
    ///
    /// Those of [`chain`](Self::chain).
    pub fn copy(&self, part: &mut Part) -> Result<Self> {
        let chain = self.chain(part)?;
        part.add_chain(&chain)
    }

    /// A copy of the chain of `part`, with an identity of its own, added to `to`.
    ///
    /// # Errors
    ///
    /// Those of [`chain`](Self::chain).
    pub fn copy_to(&self, part: &Part, to: &mut Part) -> Result<Self> {
        to.add_chain(&self.chain(part)?)
    }

    /// Removes the chain from `part`. Its handle then resolves to nothing.
    ///
    /// # Errors
    ///
    /// Those of [`chain`](Self::chain).
    pub fn remove(&self, part: &mut Part) -> Result<crate::Changes> {
        let (key, _) = self.record(part, "remove")?;
        part.edit_tracked("remove", &[self.debug_record_key()], |op| {
            let mut batch = op.batch()?;
            batch.remove_profile(key)?;
            batch.materialize().map(|_| ())?;
            Ok(())
        })
    }

    /// Adds to `part` the bodies and sheets of the part `build` makes from the chain. The chain
    /// stays in `part`.
    ///
    /// # Errors
    ///
    /// The error of `build`, named after `operation`, and those of [`chain`](Self::chain).
    pub fn make(
        &self,
        part: &mut Part,
        operation: &'static str,
        build: impl FnOnce(&Chain) -> Result<Part>,
    ) -> Result<Made> {
        let made = build(&self.chain(part)?).map_err(|e| e.during(operation))?;
        part.add_made(operation, &[self.debug_record_key()], &made)
    }

    /// Adds to `part` the curves `distance` from the chain, to its left where positive, as
    /// [`Chain::offset`] finds them, or on both sides where `both`: each open run as a chain and
    /// each closed loop as a sketch. The chain stays in `part`.
    ///
    /// # Errors
    ///
    /// Those of [`Chain::offset`] and of [`chain`](Self::chain).
    pub fn offset(
        &self,
        part: &mut Part,
        distance: f64,
        corners: Corners,
        both: bool,
    ) -> Result<OffsetChains> {
        let chain = self.chain(part)?;
        let ChainOffset { chains, loops } = match both {
            true => chain.offset_both(distance, corners)?,
            false => chain.offset(distance, corners)?,
        };
        let profiles = chains
            .iter()
            .map(|chain| chain.sketch.profile(ProfileKind::Chain))
            .chain(
                loops
                    .iter()
                    .map(|sketch| sketch.profile(ProfileKind::Sketch)),
            )
            .collect::<Result<Vec<_>>>()?;
        let mut keys = Vec::new();
        let changes = part.edit_tracked("offset", &[self.debug_record_key()], |op| {
            let mut batch = op.batch()?;
            for profile in profiles {
                batch.add_profile(profile)?;
            }
            keys = batch.materialize()?.profiles().to_vec();
            Ok(())
        })?;
        let (chains, loops) = keys.split_at(chains.len());
        let chains = chains
            .iter()
            .map(|&key| ModellingChain::new(part.part(), key))
            .collect::<Result<_>>()?;
        let loops = loops
            .iter()
            .map(|&key| ModellingSketch::new(part.part(), key))
            .collect::<Result<_>>()?;
        Ok(OffsetChains {
            changes,
            chains,
            loops,
        })
    }
}
