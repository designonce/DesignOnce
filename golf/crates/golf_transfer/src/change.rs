/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::part as b;

use crate::ChangeError;
use crate::Error;
use crate::FaceMark;
use crate::FaceMarks;
use crate::Id;
use crate::Model;
use crate::Options;
use crate::Part;
use crate::PartChange;
use crate::Record;
use crate::RecordSource;
use crate::Reference;
use crate::Removed;
use crate::Table;
use crate::geometry::StoredCurveRecord;

impl PartChange {
    /// The change from `before` to `after`, a later edit of the same part: the records of `before`
    /// that `after` does not have, and the records of `after` that `before` does not have. Also
    /// gives what could not be written, such as a face that did not mesh.
    ///
    /// Faces and edges of `after` get a mesh at [`Options::meshes`] only where the change has new
    /// faces, edges or marks.
    ///
    /// # Errors
    ///
    /// [`ChangeError::NoSuccessorHistory`] when `after` is
    /// not a later version of `before` with a known history of bodies, and the errors of
    /// [`Part::from_part`].
    pub fn between(
        before: &b::Part,
        after: &b::Part,
        options: &Options,
    ) -> Result<(Self, Vec<String>), Error> {
        Self::between_recorded(before, after, options, None)
    }

    /// The change from `before` to `after`, as [`between`](Self::between) gives it. Where
    /// `record` is the record of the one edit from `before` to `after`, the bodies, sheets and
    /// wireframes are matched by it in place of `after`'s history.
    ///
    /// # Errors
    ///
    /// Those of [`between`](Self::between).
    pub fn between_recorded(
        before: &b::Part,
        after: &b::Part,
        options: &Options,
        record: Option<&b::OperationRecord>,
    ) -> Result<(Self, Vec<String>), Error> {
        let no_meshes = Options::default();
        let (old, _) = Part::from_part(before, &no_meshes)?;
        let changed_geometry = after
            .faces()
            .any(|(key, _)| before.face_record(key).is_err())
            || after
                .edges()
                .any(|(key, _)| before.edge_record(key).is_err())
            || !before.marks().eq(after.marks());
        let (new, warnings) = Part::from_part(
            after,
            if changed_geometry {
                options
            } else {
                &no_meshes
            },
        )?;
        let direct = record.filter(|r| {
            r.output == after.key()
                && (r.input == before.key() || Some(r.input) == before.unedited_origin())
        });
        let (successors, steps) = if let Some(record) = direct {
            let mut successors = before
                .owners()
                .map(|old| {
                    Ok((
                        old,
                        record
                            .revisions
                            .owner(old)?
                            .into_iter()
                            .collect::<std::collections::BTreeSet<_>>(),
                    ))
                })
                .collect::<Result<b::Successors, Error>>()?;
            for (entity, source) in &record.sources {
                if let (Some(target), Some(input)) = (entity.owner(), source.key.owner())
                    && source.part == record.input
                    && let Some(owners) = successors.get_mut(&input)
                {
                    owners.insert(target);
                }
            }
            (successors, Vec::new())
        } else {
            after
                .successor_history_since(before)
                .ok_or(Error::Change(ChangeError::NoSuccessorHistory))?
        };
        let old_ids = old.ids();
        let new_ids = new.ids();
        let removed = Removed {
            curves: gone(&old_ids.curves, &new_ids.curves),
            surfaces: gone(&old_ids.surfaces, &new_ids.surfaces),
            vertices: gone(&old_ids.vertices, &new_ids.vertices),
            edges: gone(&old_ids.edges, &new_ids.edges),
            faces: gone(&old_ids.faces, &new_ids.faces),
            threads: gone(&old_ids.threads, &new_ids.threads),
            face_notes: gone(&old_ids.face_notes, &new_ids.face_notes),
        };
        let mut added = new.by_id()?;
        let kept = |table: &[Id], old: &[Id]| {
            let old = old.iter().collect::<HashSet<_>>();
            table.iter().map(|id| !old.contains(id)).collect::<Vec<_>>()
        };
        added.retain(
            &kept(&new_ids.curves, &old_ids.curves),
            &kept(&new_ids.surfaces, &old_ids.surfaces),
            &kept(&new_ids.vertices, &old_ids.vertices),
            &kept(&new_ids.edges, &old_ids.edges),
            &kept(&new_ids.faces, &old_ids.faces),
        );
        added.marks = changed_marks(&old, &new, &old_ids.faces, &new_ids.faces)?;
        let old_threads = old
            .by_id()?
            .threads
            .into_iter()
            .map(|thread| (thread.id, thread))
            .collect::<HashMap<_, _>>();
        added
            .threads
            .retain(|thread| old_threads.get(&thread.id) != Some(thread));
        let old_notes = old
            .by_id()?
            .face_notes
            .into_iter()
            .map(|note| (note.id, note))
            .collect::<HashMap<_, _>>();
        added
            .face_notes
            .retain(|note| old_notes.get(&note.id) != Some(note));
        let old_colours: HashMap<_, _> = old
            .faces
            .iter()
            .map(|face| (face.id, face.colour))
            .collect();
        let face_colours = new
            .faces
            .iter()
            .filter_map(|face| {
                (*old_colours.get(&face.id)? != face.colour).then_some((face.id, face.colour))
            })
            .collect();
        // An intermediate operation snapshot can have records awaiting tracking at commit.
        // Native replay still works. A saved view requires the committed target.
        let mut identity = crate::DefinitionIds::from_part(after, &new).ok();
        if let Some(row) = &mut identity {
            row.sort_by_record(&new);
        }
        let rename = (old.name != new.name).then_some(crate::Rename {
            old: old.name,
            new: new.name,
        });
        added.name = None;
        let versions = crate::PartVersions {
            source: before.key().into(),
            origin: before.unedited_origin().map(Into::into),
            target: after.key().into(),
            steps: (if steps.is_empty() {
                vec![successors]
            } else {
                steps
            })
            .into_iter()
            .map(|rule| {
                let created = rule
                    .values()
                    .flatten()
                    .filter(|id| !rule.contains_key(id))
                    .copied()
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .map(crate::OwnerId::from)
                    .collect();
                crate::SuccessorStep {
                    created,
                    successors: rule
                        .into_iter()
                        .map(|(old, next)| {
                            (
                                old.into(),
                                next.into_iter().map(crate::OwnerId::from).collect(),
                            )
                        })
                        .collect(),
                }
            })
            .collect(),
        };
        versions.terminal(&old.ownership, &added.ownership)?;
        Ok((
            Self {
                removed,
                face_colours,
                rename,
                versions,
                identity,
                added: added.to_indices()?,
            },
            warnings,
        ))
    }
}

/// A row for each face of `new` whose marks differ from those it has in `old`, by id, with its
/// marks in `new`; a row with no marks clears them.
fn changed_marks(
    old: &Part,
    new: &Part,
    old_faces: &[Id],
    new_faces: &[Id],
) -> Result<Vec<FaceMarks>, Error> {
    fn by_face<'a>(part: &'a Part, faces: &[Id]) -> Result<HashMap<Id, &'a Vec<FaceMark>>, Error> {
        part.marks
            .iter()
            .map(|row| {
                let index = crate::read::at(row.face)?;
                let id = crate::read::get(faces, index, Table::Faces)?;
                Ok((*id, &row.marks))
            })
            .collect()
    }
    let unlined = |marks: Option<&&Vec<FaceMark>>| {
        marks
            .into_iter()
            .flat_map(|marks| marks.iter())
            .map(|mark| FaceMark {
                line: None,
                ..mark.clone()
            })
            .collect::<Vec<_>>()
    };
    let (before, after) = (by_face(old, old_faces)?, by_face(new, new_faces)?);
    Ok(new_faces
        .iter()
        .filter(|id| unlined(before.get(id)) != unlined(after.get(id)))
        .map(|&id| FaceMarks {
            face: Reference::Id { id },
            marks: after
                .get(&id)
                .map_or_else(Vec::new, |marks| (*marks).clone()),
        })
        .collect())
}

impl Record {
    /// The record of a kernel edit, with each entity as id text such as `Face(3v1)`.
    pub fn from_kernel(record: &b::OperationRecord) -> Self {
        Self {
            body_operands: (!record.body_sources.is_empty()).then(|| {
                record.body_operands(|result, part, from| RecordSource {
                    entity: entity_text(&b::Entity::Body(result)),
                    part: part.into(),
                    from: entity_text(&b::Entity::Body(from)),
                })
            }),
            made: record.made.iter().map(entity_text).collect(),
            changed: record.changed.iter().map(entity_text).collect(),
            removed: record.removed.iter().map(entity_text).collect(),
            sources: record
                .sources
                .iter()
                .map(|(entity, source)| RecordSource {
                    entity: entity_text(entity),
                    part: source.part.into(),
                    from: entity_text(&source.key),
                })
                .collect(),
        }
    }
}

fn entity_text(entity: &b::Entity) -> String {
    match *entity {
        b::Entity::Vertex(key) => Id::from(key).text("Vertex"),
        b::Entity::Edge(key) => Id::from(key).text("Edge"),
        b::Entity::Face(key) => Id::from(key).text("Face"),
        b::Entity::Body(key) => Id::from(key).text("Body"),
        b::Entity::Shell(key) => Id::from(key).text("Shell"),
        b::Entity::Curve(key) => Id::from(key).text("Curve"),
        b::Entity::Surface(key) => Id::from(key).text("Surface"),
        b::Entity::Sheet(key) => Id::from(key).text("Sheet"),
        b::Entity::Wireframe(key) => Id::from(key).text("Wireframe"),
        b::Entity::Mark(key) => Id::from(key).text("Mark"),
        b::Entity::Profile(key) => Id::from(key).text("Profile"),
        b::Entity::Thread(key) => Id::from(key).text("Thread"),
        b::Entity::FaceNote(key) => Id::from(key).text("FaceNote"),
    }
}

fn gone(old: &[Id], new: &[Id]) -> Vec<Id> {
    let new = new.iter().collect::<HashSet<_>>();
    old.iter().filter(|id| !new.contains(id)).copied().collect()
}

impl PartChange {
    /// Whether the product of `after` is what the product of `before` became through the
    /// change's successor steps.
    fn keeps_product(
        &self,
        before: &crate::Ownership,
        after: &crate::Ownership,
    ) -> Result<bool, Error> {
        let terminal: HashMap<_, _> = self.versions.terminal(before, after)?.into_iter().collect();
        let followed: std::collections::BTreeSet<_> = before
            .product_owners()
            .into_iter()
            .flat_map(|(id, _)| terminal.get(&id).into_iter().flatten().copied())
            .collect();
        let product: std::collections::BTreeSet<_> = after
            .product_owners()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        Ok(followed == product)
    }
}

impl Model {
    /// Applies a change to the model's parts or its assembly tree, and returns each leaf the change
    /// replaced, with the leaves that replace it. The model's mesh warnings follow the change, and
    /// its display options follow renamed leaves.
    ///
    /// # Errors
    ///
    /// [`Error::Change`] when the change does not fit the model, such as a part change from a
    /// version the model does not have, or a change with both part and assembly changes, and
    /// [`Error::Tree`] or [`Error::Records`] when the changed model breaks a rule of the format.
    pub fn apply(
        &mut self,
        change: &crate::Change,
    ) -> Result<Vec<(crate::LeafId, Vec<crate::LeafId>)>, Error> {
        if self.identities.is_some() && !change.parts.is_empty() {
            return self.apply_view(change);
        }
        let old_mesh_warnings: HashSet<_> = if self.warnings.is_empty() {
            HashSet::new()
        } else {
            self.mesh_warnings().into_iter().collect()
        };
        if let Some(edits) = &change.occurrences {
            if !change.parts.is_empty() {
                return Err(Error::Change(ChangeError::Mixed));
            }
            let (parts, assembly) = edits.apply(self)?;
            // The slot table has a row for each part, in the part order. `apply` has checked the
            // source part ids and made the new table in target part id order.
            let keep_slots = edits.source_parts == edits.target_parts
                && (edits.authoring.is_some() || self.assembly == assembly);
            let mut staged = Self {
                parts,
                assembly,
                layout: edits
                    .authoring
                    .as_ref()
                    .map(|[_, target]| target.layout.clone()),
                script_uses: edits
                    .authoring
                    .as_ref()
                    .map(|[_, target]| target.uses.clone()),
                ..Self::default()
            };
            if self.identities.is_some() && edits.source_parts != edits.target_parts {
                return Err(Error::Change(ChangeError::RefreshRequired));
            }
            staged.identities.clone_from(&self.identities);
            staged.validate_layout()?;
            if keep_slots {
                staged.script_slots = self.script_slots.take();
            }
            staged.display = self.display.take();
            staged.warnings = std::mem::take(&mut self.warnings);
            *self = staged;
            self.update_warnings(&old_mesh_warnings);
            return Ok(edits
                .steps
                .iter()
                .flat_map(|s| s.successors.clone())
                .collect());
        }
        let mut replacements = Vec::new();
        let mut assembly = self.assembly.clone();
        let mut script_uses = self.script_uses.clone();
        let mut parts = HashMap::<usize, Part>::new();
        for c in &change.parts {
            let find = |id| {
                (0..self.parts.len()).find(|index| {
                    parts
                        .get(index)
                        .unwrap_or(&self.parts[*index])
                        .ownership
                        .part
                        == id
                })
            };
            if c.versions.source.is_file_local() {
                return Err(Error::Change(ChangeError::WrongBase));
            }
            let index = find(c.versions.source)
                .or_else(|| c.versions.origin.and_then(find))
                .ok_or(Error::Change(ChangeError::WrongBase))?;
            let part = parts.get(&index).unwrap_or(&self.parts[index]);
            // Whether the tree as the earlier steps left it places this version body by body.
            let placed = script_uses.is_none()
                && assembly
                    .leaves
                    .iter()
                    .any(|leaf| leaf.part == part.ownership.part);
            replacements.extend(assembly.advance(c, &part.ownership)?);
            let updated = part.changed(c)?;
            if placed && !c.keeps_product(&part.ownership, &updated.ownership)? {
                return Err(Error::Change(ChangeError::RefreshRequired));
            }
            if let Some(uses) = &mut script_uses {
                assembly.script_members(uses, c, &part.ownership, &updated)?;
            }
            parts.insert(index, updated);
        }
        if self.layout.is_some() {
            let mut versions = HashSet::new();
            if self.parts.iter().enumerate().any(|(i, original)| {
                !versions.insert(parts.get(&i).unwrap_or(original).ownership.part)
            }) {
                return Err(Error::Change(ChangeError::MergedDefinitions));
            }
        }
        let next = assembly.names()?;
        let renamed = self
            .assembly
            .names()?
            .into_iter()
            .filter_map(|(id, old)| Some((old, next.get(&id)?.clone())))
            .collect::<HashMap<_, _>>();
        if let Some(display) = &mut self.display {
            for name in display
                .parts
                .iter_mut()
                .map(|entry| &mut entry.name)
                .chain(&mut display.frame)
            {
                if let Some(next) = renamed.get(name) {
                    name.clone_from(next);
                }
            }
        }
        // A change describes occupied records, not the free slots of its resulting part.
        if !parts.is_empty() || self.assembly != assembly {
            self.script_slots = None;
        }
        for (index, part) in parts {
            self.parts[index] = part;
        }
        let mut seen = HashSet::new();
        self.parts.retain(|p| seen.insert(p.ownership.part));
        self.assembly = assembly;
        self.script_uses = script_uses;
        self.update_warnings(&old_mesh_warnings);
        Ok(replacements)
    }
    fn update_warnings(&mut self, old: &HashSet<String>) {
        self.warnings.retain(|message| !old.contains(message));
        self.warnings.extend(self.mesh_warnings());
    }
}

/// The ids of each table, in order.
#[derive(Default)]
struct Ids {
    curves: Vec<Id>,
    surfaces: Vec<Id>,
    vertices: Vec<Id>,
    edges: Vec<Id>,
    faces: Vec<Id>,
    threads: Vec<Id>,
    face_notes: Vec<Id>,
}

impl Part {
    fn ids(&self) -> Ids {
        Ids {
            curves: self.curves.iter().map(|c| c.id).collect(),
            surfaces: self.surfaces.iter().map(|s| s.id).collect(),
            vertices: self.vertices.iter().map(|v| v.id).collect(),
            edges: self.edges.iter().map(|e| e.id).collect(),
            faces: self.faces.iter().map(|f| f.id).collect(),
            threads: self.threads.iter().map(|t| t.id).collect(),
            face_notes: self.face_notes.iter().map(|n| n.id).collect(),
        }
    }

    /// The part with `change` applied: its removed records gone and its added records last.
    pub(crate) fn changed(&self, change: &PartChange) -> Result<Self, Error> {
        let versions = &change.versions;
        let own = self.ownership.part;
        if !(own == versions.source || Some(own) == versions.origin)
            || change.added.ownership.part != versions.target
        {
            return Err(Error::Change(ChangeError::PartVersion));
        }
        let mut part = self.by_id()?;
        let removed = &change.removed;
        let out = |ids: &[Id], removed: &[Id]| -> Result<Vec<bool>, Error> {
            let mut remaining = removed.iter().copied().collect::<HashSet<_>>();
            if remaining.len() != removed.len() {
                return Err(Error::Change(ChangeError::RepeatedRemoved));
            }
            let keep = ids.iter().map(|id| !remaining.remove(id)).collect();
            if !remaining.is_empty() {
                return Err(Error::Change(ChangeError::RemovedMissing));
            }
            Ok(keep)
        };
        let ids = part.ids();
        part.retain(
            &out(&ids.curves, &removed.curves)?,
            &out(&ids.surfaces, &removed.surfaces)?,
            &out(&ids.vertices, &removed.vertices)?,
            &out(&ids.edges, &removed.edges)?,
            &out(&ids.faces, &removed.faces)?,
        );
        let added = change.added.by_id()?;
        part.curves.extend(added.curves);
        part.surfaces.extend(added.surfaces);
        part.vertices.extend(added.vertices);
        part.edges.extend(added.edges);
        part.faces.extend(added.faces);
        part.ownership.clone_from(&change.added.ownership);
        part.curves.sort_by_key(|row| row.id);
        part.surfaces.sort_by_key(|row| row.id);
        part.vertices.sort_by_key(|row| row.id);
        part.edges.sort_by_key(|row| row.id);
        part.faces.sort_by_key(|row| row.id);
        part.colour = change.added.colour;
        part.program.clone_from(&change.added.program);
        if let Some(rename) = &change.rename {
            part.name.clone_from(&rename.new);
        }
        let faces = part
            .faces
            .iter()
            .map(|face| face.id)
            .collect::<HashSet<_>>();
        let id = |row: &FaceMarks| match row.face {
            Reference::Id { id } => Ok(id),
            Reference::Index(_) => Err(Error::Change(ChangeError::MarkByIndex)),
        };
        let mut marks = part
            .marks
            .iter()
            .map(|row| Ok((id(row)?, row.marks.clone())))
            .filter(|row| row.as_ref().map_or(true, |(id, _)| faces.contains(id)))
            .collect::<Result<std::collections::BTreeMap<_, _>, Error>>()?;
        added.marks.iter().try_for_each(|row| {
            let face = id(row)?;
            if !faces.contains(&face) {
                return Err(Error::Change(ChangeError::MarksMissingFace));
            }
            marks.insert(face, row.marks.clone());
            Ok(())
        })?;
        part.marks = marks
            .into_iter()
            .filter(|(_, marks)| !marks.is_empty())
            .map(|(id, marks)| FaceMarks {
                face: Reference::Id { id },
                marks,
            })
            .collect();
        let keep = out(&ids.threads, &removed.threads)?;
        let mut threads = part
            .threads
            .iter()
            .zip(keep)
            .filter(|(_, keep)| *keep)
            .map(|(thread, _)| (thread.id, thread.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        threads.extend(
            added
                .threads
                .iter()
                .map(|thread| (thread.id, thread.clone())),
        );
        part.threads = threads.into_values().collect();
        let refers = |face: &Reference| match face {
            Reference::Id { id } => faces.contains(id),
            Reference::Index(_) => false,
        };
        if !part
            .threads
            .iter()
            .all(|thread| thread.faces.iter().all(refers))
        {
            return Err(Error::Change(ChangeError::ThreadsMissingFace));
        }
        let keep = out(&ids.face_notes, &removed.face_notes)?;
        let mut notes = part
            .face_notes
            .iter()
            .zip(keep)
            .filter(|(_, keep)| *keep)
            .map(|(note, _)| (note.id, note.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        notes.extend(added.face_notes.iter().map(|note| (note.id, note.clone())));
        part.face_notes = notes.into_values().collect();
        if !part
            .face_notes
            .iter()
            .all(|note| note.faces.iter().all(refers))
        {
            return Err(Error::Change(ChangeError::FaceNotesMissingFace));
        }
        let mut colours: HashMap<_, _> = change.face_colours.iter().copied().collect();
        for face in &mut part.faces {
            if let Some(colour) = colours.remove(&face.id) {
                face.colour = colour;
            }
        }
        if !colours.is_empty() {
            return Err(Error::Change(ChangeError::ColourMissingFace));
        }
        let result = part.to_indices()?;
        result.to_part()?;
        Ok(result)
    }

    fn retain(
        &mut self,
        curves: &[bool],
        surfaces: &[bool],
        vertices: &[bool],
        edges: &[bool],
        faces: &[bool],
    ) {
        fn keep<T>(items: &mut Vec<T>, keep: &[bool]) {
            let mut i = 0;
            items.retain(|_| {
                i += 1;
                keep[i - 1]
            });
        }
        keep(&mut self.curves, curves);
        keep(&mut self.surfaces, surfaces);
        keep(&mut self.vertices, vertices);
        keep(&mut self.edges, edges);
        keep(&mut self.faces, faces);
    }

    /// The part with every reference given by id.
    fn by_id(&self) -> Result<Self, Error> {
        let ids = self.ids();
        let id = |ids: &[Id], table: Table, r: Reference| match r {
            Reference::Index(i) => {
                ids.get(i as usize)
                    .map(|&id| Reference::Id { id })
                    .ok_or(Error::Reference {
                        table,
                        index: i,
                        len: ids.len(),
                    })
            }
            Reference::Id { .. } => Ok(r),
        };
        self.mapped(
            |r| id(&ids.curves, Table::Curves, r),
            |r| id(&ids.surfaces, Table::Surfaces, r),
            |r| id(&ids.vertices, Table::Vertices, r),
            |r| id(&ids.edges, Table::Edges, r),
            |r| id(&ids.faces, Table::Faces, r),
        )
    }

    /// The part with every reference to a record of its own tables given by index; references to
    /// other records keep their ids.
    fn to_indices(&self) -> Result<Self, Error> {
        let ids = self.ids();
        let positions = |table: &[Id]| -> Result<HashMap<Id, u32>, Error> {
            table
                .iter()
                .enumerate()
                .map(|(i, &id)| Ok((id, u32::try_from(i)?)))
                .collect()
        };
        let (c, s, v, e, f) = (
            positions(&ids.curves)?,
            positions(&ids.surfaces)?,
            positions(&ids.vertices)?,
            positions(&ids.edges)?,
            positions(&ids.faces)?,
        );
        let index = |table: &HashMap<Id, u32>, r: Reference| match r {
            Reference::Id { id } => Ok(table.get(&id).map_or(r, |&i| Reference::Index(i))),
            Reference::Index(_) => Ok(r),
        };
        self.mapped(
            |r| index(&c, r),
            |r| index(&s, r),
            |r| index(&v, r),
            |r| index(&e, r),
            |r| index(&f, r),
        )
    }

    /// The part with each reference replaced, by the kind of record it names.
    fn mapped(
        &self,
        curve: impl Fn(Reference) -> Result<Reference, Error>,
        surface: impl Fn(Reference) -> Result<Reference, Error>,
        vertex: impl Fn(Reference) -> Result<Reference, Error>,
        edge: impl Fn(Reference) -> Result<Reference, Error>,
        face: impl Fn(Reference) -> Result<Reference, Error>,
    ) -> Result<Self, Error> {
        let mut part = self.clone();
        part.curves.iter_mut().try_for_each(|c| {
            if let StoredCurveRecord::OnSurface { surface: s, .. } = &mut c.curve {
                *s = surface(*s)?;
            }
            Ok::<_, Error>(())
        })?;
        part.edges.iter_mut().try_for_each(|e| {
            e.curve = curve(e.curve)?;
            e.ends = [vertex(e.ends[0])?, vertex(e.ends[1])?];
            Ok::<_, Error>(())
        })?;
        part.faces.iter_mut().try_for_each(|f| {
            f.surface = surface(f.surface)?;
            f.loops.iter_mut().flatten().try_for_each(|c| {
                c.edge = edge(c.edge)?;
                Ok::<_, Error>(())
            })
        })?;
        part.marks.iter_mut().try_for_each(|row| {
            row.face = face(row.face)?;
            Ok::<_, Error>(())
        })?;
        part.threads
            .iter_mut()
            .flat_map(|thread| &mut thread.faces)
            .chain(part.face_notes.iter_mut().flat_map(|note| &mut note.faces))
            .try_for_each(|row| {
                *row = face(*row)?;
                Ok::<_, Error>(())
            })?;
        Ok(part)
    }
}
