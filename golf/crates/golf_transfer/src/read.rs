/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry as g;
use golf_core::part as b;
use golf_spaces::Vector3;
use itertools::Itertools;

use crate::Colour;
use crate::Error;
use crate::Id;
use crate::Model;
use crate::OwnerId;
use crate::Part;
use crate::RecordError;
use crate::Reference;
use crate::Table;
use crate::ValueError;
use crate::geometry::StoredCurveRecord;

/// The key in the rebuilt part of each record the file names by id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IdMap {
    /// The rebuilt body, sheet or wireframe of each file id.
    pub owners: HashMap<OwnerId, b::Owner>,
    /// The rebuilt vertices of each file id.
    pub vertices: HashMap<Id, Vec<b::VertexKey>>,
    /// The rebuilt edges of each file id.
    pub edges: HashMap<Id, Vec<b::EdgeKey>>,
    /// The rebuilt faces of each file id.
    pub faces: HashMap<Id, Vec<b::FaceKey>>,
    /// The rebuilt marks of each file id.
    pub marks: HashMap<Id, Vec<g::MarkKey>>,
    /// The rebuilt thread of each file id.
    pub threads: HashMap<Id, g::ThreadKey>,
    /// The rebuilt face note of each file id.
    pub face_notes: HashMap<Id, g::FaceNoteKey>,
    /// The key of each profile given to [`Part::to_part_with_slots`], in order.
    pub profiles: Vec<g::ProfileKey>,
}

/// An assembly rebuilt from a [`Model`], with the keys of what the file named.
pub struct AssemblyRead {
    /// The rebuilt assembly.
    pub assembly: b::Assembly,
    /// The key of each rebuilt part in the assembly, in the order of [`Model::parts`]. Leaves
    /// that use the same part in the file share it.
    pub parts: Vec<b::PartKey>,
    /// For each leaf, the keys of the records of the body, sheet or wireframe it places, by
    /// file id.
    pub maps: HashMap<b::LeafKey, IdMap>,
    /// The file IDs of the leaves.
    pub leaves: HashMap<crate::LeafId, b::LeafKey>,
}

pub(crate) struct ReadPart {
    pub part: Arc<b::Part>,
    pub owners: HashMap<OwnerId, b::Owner>,
    maps: HashMap<b::Owner, IdMap>,
}

impl ReadPart {
    fn new(part: Arc<b::Part>, map: IdMap) -> Result<Self, Error> {
        let mut maps: HashMap<_, _> = part.owners().map(|key| (key, IdMap::default())).collect();
        let owner = |shells: &std::collections::BTreeSet<b::ShellKey>| -> Result<b::Owner, Error> {
            let [shell] = shells
                .iter()
                .copied()
                .collect_array()
                .ok_or(Error::Records(RecordError::NoUniqueShell))?;
            part.shell_owner(shell)?
                .ok_or(Error::Records(RecordError::UnownedShell))
        };
        for (&id, &key) in &map.owners {
            maps.get_mut(&key)
                .ok_or(Error::Records(RecordError::MissingOwner))?
                .owners
                .insert(id, key);
        }
        for (id, faces) in map.faces {
            for key in faces {
                maps.get_mut(&owner(part.face_shells(key)?)?)
                    .ok_or(Error::Records(RecordError::MissingOwner))?
                    .faces
                    .entry(id)
                    .or_default()
                    .push(key);
            }
        }
        for (id, edges) in map.edges {
            for key in edges {
                maps.get_mut(&owner(part.edge_shells(key)?)?)
                    .ok_or(Error::Records(RecordError::MissingOwner))?
                    .edges
                    .entry(id)
                    .or_default()
                    .push(key);
            }
        }
        for (id, vertices) in map.vertices {
            for key in vertices {
                maps.get_mut(&owner(part.vertex_shells(key)?)?)
                    .ok_or(Error::Records(RecordError::MissingOwner))?
                    .vertices
                    .entry(id)
                    .or_default()
                    .push(key);
            }
        }
        Ok(Self {
            part,
            owners: map.owners,
            maps,
        })
    }

    /// The ids of the records of one body, sheet or wireframe.
    pub fn owner_map(&self, owner: b::Owner) -> Result<IdMap, Error> {
        self.maps
            .get(&owner)
            .cloned()
            .ok_or(Error::Records(RecordError::MissingOwner))
    }
}

impl Model {
    /// Rebuilds the model's parts and assembly tree, each part checked as
    /// [`Part::to_part`](crate::Part::to_part) checks it.
    ///
    /// # Errors
    ///
    /// The errors of [`Part::to_part`](crate::Part::to_part), and [`Error::Tree`] or
    /// [`Error::Assembly`] when the tree does not fit the parts.
    pub fn read_assembly(&self) -> Result<AssemblyRead, Error> {
        let mut assembly = b::Assembly::new();
        let mut parts = Vec::new();
        let mut rows = Vec::new();
        for row in &self.parts {
            let (part, map) = row.to_part()?;
            let part = Arc::new(part);
            parts.push(assembly.store_part(part.clone())?);
            rows.push(ReadPart::new(part, map)?);
        }
        let mut result = AssemblyRead {
            assembly,
            parts,
            maps: HashMap::new(),
            leaves: HashMap::new(),
        };
        self.assembly.install(&self.parts, &rows, &mut result)?;
        Ok(result)
    }
}

impl Colour {
    pub(crate) fn checked(self) -> Result<Self, Error> {
        if self
            .rgb
            .into_iter()
            .chain(self.alpha)
            .any(|v| !(0. ..=1.).contains(&v))
        {
            return Err(Error::Value(ValueError::Colour));
        }
        Ok(self)
    }

    /// The colour as the kernel holds it.
    ///
    /// # Errors
    ///
    /// [`ValueError::Colour`] when a channel or the opacity is outside 0
    /// to 1.
    pub fn to_kernel(self) -> Result<g::Colour, Error> {
        self.checked()?;
        Ok(g::Colour {
            red: self.rgb[0],
            green: self.rgb[1],
            blue: self.rgb[2],
            alpha: self.alpha,
        })
    }
}

pub(crate) fn get<T>(items: &[T], index: u32, table: Table) -> Result<&T, Error> {
    items.get(index as usize).ok_or(Error::Reference {
        table,
        index,
        len: items.len(),
    })
}

/// The table index a reference in a whole model names; ids are only for changes.
/// The keys `ids` name, in order, with a table's `vacancies`.
fn order<T>(ids: impl Iterator<Item = Id>, vacancies: &[u32]) -> Result<b::SlotOrder<T>, Error> {
    Ok(b::SlotOrder {
        keys: ids
            .map(|id| {
                g::Key::from_parts(id.index, id.version)
                    .ok_or(Error::Records(RecordError::TopologyKey))
            })
            .collect::<Result<_, _>>()?,
        vacancies: vacancies.to_vec(),
    })
}

pub(crate) fn at(reference: Reference) -> Result<u32, Error> {
    match reference {
        Reference::Index(i) => Ok(i),
        Reference::Id { .. } => Err(Error::Records(RecordError::IdReference)),
    }
}

impl Part {
    /// The part, published and checked, with the key of each record the file names.
    pub fn to_part(&self) -> Result<(b::Part, IdMap), Error> {
        self.restore(b::Operation::construction()?, &[])
    }

    /// Restore the topology keys a script captured when it built the part, and add `profiles`,
    /// which a file does not hold, in the same edit. [`IdMap::profiles`] has their keys in order.
    pub fn to_part_with_slots(
        &self,
        vacancies: &[Vec<u32>; 3],
        profiles: &[g::Profile],
    ) -> Result<(b::Part, IdMap), Error> {
        let layout = b::SlotLayout {
            vertices: order(self.vertices.iter().map(|v| v.id), &vacancies[0])?,
            edges: order(self.edges.iter().map(|e| e.id), &vacancies[1])?,
            faces: order(self.faces.iter().map(|f| f.id), &vacancies[2])?,
            ..b::SlotLayout::default()
        };
        self.restore(b::Operation::new(b::Part::with_slots(&layout)?)?, profiles)
    }

    /// The part with every record at the key its id names, the rest of each table's slots
    /// empty with the versions `vacancies` gives, and `profiles` added with the keys their ids
    /// name.
    ///
    /// # Errors
    ///
    /// Those of [`to_part`](Self::to_part), and [`RecordError::TopologyKey`] where an id is not a
    /// key or a record does not get the key its id names.
    pub fn to_part_with_keys(
        &self,
        vacancies: &b::VacantSlots,
        profiles: &[(Id, g::Profile)],
    ) -> Result<(b::Part, IdMap), Error> {
        let owners = |kind| {
            self.ownership
                .sheets_and_wireframes
                .iter()
                .filter(move |row| row.kind == kind)
                .map(|row| row.id)
        };
        let mut marked = self
            .marks
            .iter()
            .map(|row| Ok((at(row.face)?, row)))
            .collect::<Result<Vec<_>, Error>>()?;
        // A batch installs marks in the order of their faces.
        marked.sort_by_key(|(face, _)| *face);
        let layout = b::SlotLayout {
            vertices: order(self.vertices.iter().map(|v| v.id), &vacancies.vertices)?,
            edges: order(self.edges.iter().map(|e| e.id), &vacancies.edges)?,
            faces: order(self.faces.iter().map(|f| f.id), &vacancies.faces)?,
            bodies: order(
                self.ownership.bodies.iter().map(|body| body.id),
                &vacancies.bodies,
            )?,
            sheets: order(owners(crate::ShellOwner::Sheet), &vacancies.sheets)?,
            wireframes: order(owners(crate::ShellOwner::Wireframe), &vacancies.wireframes)?,
            marks: order(
                marked
                    .iter()
                    .flat_map(|(_, row)| row.marks.iter().map(|mark| mark.id)),
                &vacancies.marks,
            )?,
            profiles: order(profiles.iter().map(|(id, _)| *id), &vacancies.profiles)?,
            threads: order(self.threads.iter().map(|t| t.id), &vacancies.threads)?,
            face_notes: order(self.face_notes.iter().map(|n| n.id), &vacancies.face_notes)?,
        };
        let profiles = profiles
            .iter()
            .map(|(_, profile)| profile.clone())
            .collect::<Vec<_>>();
        let (part, map) =
            self.restore(b::Operation::new(b::Part::with_slots(&layout)?)?, &profiles)?;
        let kept = |id: Id, key: g::Key<()>| key.index() == id.index && key.version() == id.version;
        let same = map.owners.iter().all(|(owner, key)| {
            let id = match owner {
                OwnerId::Body(id) | OwnerId::Other(_, id) => *id,
            };
            let key = match *key {
                b::Owner::Body(key) => key.cast(),
                b::Owner::Sheet(key) => key.cast(),
                b::Owner::Wireframe(key) => key.cast(),
            };
            kept(id, key)
        }) && map
            .vertices
            .iter()
            .all(|(&id, keys)| matches!(keys.as_slice(), &[key] if kept(id, key.cast())))
            && map
                .edges
                .iter()
                .all(|(&id, keys)| matches!(keys.as_slice(), &[key] if kept(id, key.cast())))
            && map
                .faces
                .iter()
                .all(|(&id, keys)| matches!(keys.as_slice(), &[key] if kept(id, key.cast())))
            && map
                .marks
                .iter()
                .all(|(&id, keys)| matches!(keys.as_slice(), &[key] if kept(id, key.cast())))
            && map.threads.iter().all(|(&id, key)| kept(id, key.cast()))
            && map.face_notes.iter().all(|(&id, key)| kept(id, key.cast()))
            && layout.profiles.keys.iter().eq(map.profiles.iter());
        if !same {
            return Err(Error::Records(RecordError::TopologyKey));
        }
        Ok((part, map))
    }

    fn restore(
        &self,
        mut operation: b::Operation,
        profiles: &[g::Profile],
    ) -> Result<(b::Part, IdMap), Error> {
        let mut part = operation.batch()?;
        let surfaces = self
            .surfaces
            .iter()
            .map(|s| Ok(part.add_surface(Arc::new(s.surface.to_kernel()?))?))
            .collect::<Result<Vec<_>, Error>>()?;
        let curves = self
            .curves
            .iter()
            .map(|c| match &c.curve {
                StoredCurveRecord::Free { curve } => {
                    Ok(part.add_free_curve(Arc::new(curve.to_kernel()?))?)
                }
                StoredCurveRecord::OnSurface {
                    surface,
                    pcurve,
                    depth,
                    ..
                } => {
                    let surface = get(&surfaces, at(*surface)?, Table::Surfaces)?;
                    Ok(part.add_surface_curve_at_depth(
                        *surface,
                        Arc::new(pcurve.to_kernel()?),
                        *depth,
                    )?)
                }
            })
            .collect::<Result<Vec<_>, Error>>()?;
        for ids in [
            self.curves.iter().map(|c| c.id).collect::<Vec<_>>(),
            self.surfaces.iter().map(|s| s.id).collect(),
            self.vertices.iter().map(|v| v.id).collect(),
            self.edges.iter().map(|e| e.id).collect(),
            self.faces.iter().map(|f| f.id).collect(),
            self.threads.iter().map(|t| t.id).collect(),
            self.face_notes.iter().map(|n| n.id).collect(),
        ] {
            if ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len() {
                return Err(Error::Records(RecordError::RepeatedId));
            }
        }
        let ownership = &self.ownership;
        let topology = ownership.topology(self)?;
        let placements = ownership
            .bodies
            .iter()
            .map(|body| (&body.placement, 1 + body.voids.len()))
            .chain(
                ownership
                    .sheets_and_wireframes
                    .iter()
                    .map(|row| (&row.placement, 1)),
            )
            .map(|(placement, count)| {
                Ok((g::BodyPlacement::from_rigid(placement.to_kernel()?), count))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let frames = topology.frames(
            &mut part,
            placements
                .into_iter()
                .flat_map(|(at, count)| std::iter::repeat_n(at, count)),
        )?;
        let vertices = topology
            .vertices
            .iter()
            .zip(frames.vertices)
            .map(|(v, frame)| {
                part.stage_in_frame(frame)?;
                v.check_point()?;
                Ok(part.add_vertex(Vector3::from_array(v.point), v.tolerance)?)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let edges = topology
            .edges
            .iter()
            .zip(frames.edges)
            .map(|(e, frame)| {
                part.stage_in_frame(frame)?;
                let [start, end] = e.ends.map(at);
                Ok(part.add_edge(
                    *get(&curves, at(e.curve)?, Table::Curves)?,
                    e.placement.to_kernel()?,
                    (g::Umm(e.range[0]), g::Umm(e.range[1])),
                    [
                        *get(&vertices, start?, Table::Vertices)?,
                        *get(&vertices, end?, Table::Vertices)?,
                    ],
                    e.tolerance,
                )?)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let faces = topology
            .faces
            .iter()
            .zip(frames.faces)
            .map(|(f, frame)| {
                part.stage_in_frame(frame)?;
                let loops = f
                    .loops
                    .iter()
                    .map(|l| {
                        l.iter()
                            .map(|c| {
                                Ok(g::Coedge::new(
                                    *get(&edges, at(c.edge)?, Table::Edges)?,
                                    c.reversed,
                                )
                                .with_pcurve(
                                    c.pcurve
                                        .as_ref()
                                        .map(|p| p.to_kernel().map(Arc::new))
                                        .transpose()?,
                                ))
                            })
                            .collect::<Result<_, Error>>()
                    })
                    .collect::<Result<_, Error>>()?;
                let surface = get(&surfaces, at(f.surface)?, Table::Surfaces)?;
                Ok(part.add_face(
                    *surface,
                    f.placement.to_kernel()?,
                    f.same_sense,
                    loops,
                    f.tolerance,
                )?)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let mut shells = Vec::new();
        for (members, frame) in topology.shells.iter().zip(frames.shells) {
            part.stage_in_frame(frame)?;
            let contents = members.try_map(
                |&i| get(&faces, i, Table::Faces).copied(),
                |&i| get(&edges, i, Table::Edges).copied(),
                |&i| get(&vertices, i, Table::Vertices).copied(),
            )?;
            shells.push(part.add_shell_contents(contents)?);
        }
        if let Some(program) = &self.program {
            part.set_program(program.clone())?;
        }
        if let Some(name) = &self.name {
            part.set_name(name.clone())?;
        }
        part.set_colour(self.colour.map(Colour::to_kernel).transpose()?)?;
        vertices
            .iter()
            .zip(&topology.vertices)
            .try_for_each(|(&key, v)| part.set_vertex_tolerance(key, v.tolerance, v.maximum))?;
        edges
            .iter()
            .zip(&topology.edges)
            .try_for_each(|(&key, e)| part.set_edge_tolerance(key, e.tolerance, e.maximum))?;
        faces
            .iter()
            .zip(&topology.faces)
            .try_for_each(|(&key, f)| {
                part.set_face_tolerance(key, f.tolerance, f.maximum)?;
                part.set_face_colour(key, f.colour.map(Colour::to_kernel).transpose()?)?;
                Ok::<_, Error>(())
            })?;
        let by_id = topology.faces.iter().zip(&faces).fold(
            HashMap::<Id, Vec<_>>::new(),
            |mut map, (f, &key)| {
                map.entry(f.id).or_default().push(key);
                map
            },
        );
        if !self.marks.is_empty() {
            self.marks.iter().try_for_each(|row| {
                let id = get(&self.faces, at(row.face)?, Table::Faces)?.id;
                let marks = row
                    .marks
                    .iter()
                    .map(|mark| {
                        Ok(b::MarkInput::Made(
                            g::Mark::new(
                                mark.pcurve.to_kernel()?,
                                (g::Umm(mark.range[0]), g::Umm(mark.range[1])),
                                mark.tolerance,
                            )?,
                            Vec::new(),
                        ))
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                by_id
                    .get(&id)
                    .ok_or(Error::Records(RecordError::MarkOutsideShells))?
                    .iter()
                    .try_for_each(|&key| part.set_face_marks(key, marks.clone()))?;
                Ok::<_, Error>(())
            })?;
        }
        let threads = self
            .threads
            .iter()
            .map(|thread| {
                let mut faces = Vec::new();
                for &face in &thread.faces {
                    let id = get(&self.faces, at(face)?, Table::Faces)?.id;
                    faces.extend(
                        by_id
                            .get(&id)
                            .ok_or(Error::Records(RecordError::ThreadOutsideShells))?,
                    );
                }
                Ok((
                    thread.id,
                    part.add_thread(thread.to_kernel()?, &faces, Vec::new())?,
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let notes = self
            .face_notes
            .iter()
            .map(|note| {
                let mut faces = Vec::new();
                for &face in &note.faces {
                    let id = get(&self.faces, at(face)?, Table::Faces)?.id;
                    faces.extend(
                        by_id
                            .get(&id)
                            .ok_or(Error::Records(RecordError::FaceNoteOutsideShells))?,
                    );
                }
                if faces.is_empty() {
                    return Err(Error::Records(RecordError::FaceNoteOutsideShells));
                }
                Ok((
                    note.id,
                    part.add_face_note(note.to_kernel(), &faces, Vec::new())?,
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let result = part.materialize()?;
        let mut shells = shells.into_iter();
        let bodies = ownership.bodies.iter().map(|body| {
            (
                OwnerId::Body(body.id),
                std::iter::once(&body.bounding)
                    .chain(&body.voids)
                    .collect::<Vec<_>>(),
                &body.placement,
                body.colour,
            )
        });
        let others = ownership
            .sheets_and_wireframes
            .iter()
            .map(|row| (row.owner(), vec![&row.shell], &row.placement, row.colour));
        let groups = bodies
            .chain(others)
            .map(|(id, stored_shells, placement, colour)| {
                let group = stored_shells
                    .into_iter()
                    .zip(shells.by_ref())
                    .map(|(stored, shell)| {
                        let key = result.shell(shell)?;
                        if operation.part()?.shell_record(key)?.closed_by_face_uses()
                            != stored.closed
                        {
                            return Err(Error::Records(RecordError::ClosedFlag));
                        }
                        Ok(key)
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                Ok((
                    group,
                    colour.map(Colour::to_kernel).transpose()?,
                    id,
                    g::BodyPlacement::from_rigid(placement.to_kernel()?),
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let shell_frames = operation.shell_frames()?;
        let mut batch = operation.batch()?;
        let mut owner_ids = Vec::new();
        for (group, colour, id, placement) in groups {
            let (first, rest) = group
                .split_first()
                .ok_or(Error::Records(RecordError::EmptyShellGroup))?;
            let bounding = batch.shell(*first)?;
            let voids = rest
                .iter()
                .map(|&key| batch.shell(key))
                .collect::<Result<Vec<_>, _>>()?;
            let owner: b::BatchOwner = match id {
                OwnerId::Other(kind, _) => {
                    if !voids.is_empty() {
                        return Err(Error::Records(RecordError::VoidsOutsideBody));
                    }
                    match kind {
                        crate::ShellOwner::Sheet => batch.add_sheet(bounding, colour)?.into(),
                        crate::ShellOwner::Wireframe => {
                            batch.add_wireframe(bounding, colour)?.into()
                        }
                    }
                }
                OwnerId::Body(_) => batch.add_body(bounding, voids, colour)?.into(),
            };
            batch.set_owner_placement(owner, placement)?;
            owner_ids.push((id, owner));
            for key in group {
                batch.bind_frame(
                    *shell_frames
                        .get(&key)
                        .ok_or(Error::Records(RecordError::MissingShellFrame))?,
                    owner,
                )?;
            }
        }
        let profiles = profiles
            .iter()
            .map(|profile| batch.add_profile(profile.clone()))
            .collect::<Result<Vec<_>, _>>()?;
        let installed = batch.materialize()?;
        let mut issues = operation.part()?.validate();
        if !self.marks.is_empty() {
            issues.extend(operation.part()?.validate_marks());
        }
        if !issues.is_empty() {
            return Err(Error::Issues(issues));
        }
        let mut map = IdMap {
            profiles: profiles
                .into_iter()
                .map(|index| installed.profiles()[index])
                .collect(),
            ..IdMap::default()
        };
        for (id, owner) in owner_ids {
            map.owners.insert(id, installed.owner(owner)?);
        }
        for (v, key) in topology.vertices.iter().zip(vertices) {
            map.vertices
                .entry(v.id)
                .or_default()
                .push(result.vertex(key)?);
        }
        for (e, key) in topology.edges.iter().zip(edges) {
            map.edges.entry(e.id).or_default().push(result.edge(key)?);
        }
        for (f, key) in topology.faces.iter().zip(faces) {
            map.faces.entry(f.id).or_default().push(result.face(key)?);
        }
        for (id, index) in threads {
            let key = result
                .threads()
                .get(index)
                .copied()
                .ok_or(Error::Records(RecordError::ThreadOutsideShells))?;
            map.threads.insert(id, key);
        }
        let made = result.face_notes().collect::<Vec<_>>();
        for (id, index) in notes {
            let key = made
                .get(index)
                .copied()
                .ok_or(Error::Records(RecordError::FaceNoteOutsideShells))?;
            map.face_notes.insert(id, key);
        }
        let marked = operation.part()?;
        for row in &self.marks {
            let face = get(&self.faces, at(row.face)?, Table::Faces)?.id;
            for &key in map.faces.get(&face).map_or(&[][..], Vec::as_slice) {
                for (mark, &made) in row.marks.iter().zip(marked.face_mark_keys(key)) {
                    map.marks.entry(mark.id).or_default().push(made);
                }
            }
        }
        Ok((operation.commit()?.0, map))
    }
}
