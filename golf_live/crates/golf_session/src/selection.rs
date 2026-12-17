/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Selections of a saved model's entities: from a drawn part's record to the saved definition's
//! stable id and placement, and back.

use golf::modelling_api as api;
use golf::modelling_api::EntityId;
use golf::modelling_api::EntityKind;
use golf::modelling_api::StableEntityId;
use golf_live_protocol::EntitySelection;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::OccurrenceRef;
use golf_live_protocol::SelectionContext;
use golf_live_protocol::SelectionSchema;
use serde_json::Value;
use serde_json::json;

use crate::listing;
use crate::listing::Names;
use crate::run::Shown;
use crate::session::Session;

/// The saved model a session holds: its logical name and fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactContext {
    /// The name `golf` gives the saved model, such as a configured model's name.
    pub model: String,
    pub fingerprint: String,
}

/// An entity of a drawn part that a selection names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSelection {
    /// The drawn part's name in this session.
    pub part: String,
    /// The drawn part's [`Shown::drawn_key`].
    pub drawn_key: String,
    /// The entity's record in the drawn part.
    pub entity: EntityId,
}

/// Why a selection or an entity id names no entity of a drawn part.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SelectionError {
    #[error("selections name entities of a saved model, and this session holds none")]
    NoArtifact,
    #[error("the selection is of the saved model {given:?}, not {expected:?}; give --model")]
    Model { given: String, expected: String },
    #[error(
        "the selection is of build {given} of {model:?}, which is now build {current}; \
         render and pick again, or inspect the part for its current ids"
    )]
    Stale {
        model: String,
        given: String,
        current: String,
    },
    #[error("no drawn part is the saved definition {0}")]
    Definition(String),
    #[error("no drawn placement of the saved definition {0} is at the occurrence given")]
    Placement(String),
    #[error(
        "the saved definition {definition} is drawn as each of {parts:?}; give the selection's \
         occurrence, as golf pick and inspect write it"
    )]
    Ambiguous {
        definition: String,
        parts: Vec<String>,
    },
    #[error("{0:?} is not a stable id such as Face#3@<history>")]
    Id(String),
    #[error(
        "{0:?} is a record key, which names an entity of one revision of one part only and can \
         name another entity after an edit; give its stable id such as Face#3@<history> from \
         inspect or features, or its selection from pick or inspect. To look at a record key for \
         diagnostics: golf inspect PART --debug-record-key '{0}'"
    )]
    RecordKey(String),
    #[error("{0:?} is not a record key such as Face(3v1)")]
    DebugRecordKey(String),
    #[error(transparent)]
    Resolve(#[from] api::ModelError),
    #[error("{id} is not in the drawn part {part:?}: the placement draws only some of its bodies")]
    NotDrawn { id: String, part: String },
    #[error("{part:?} is not from a saved model, so it has no saved selection")]
    Unsaved { part: String },
    #[error("the selection is of the part drawn as {selected:?}, not {asked:?}")]
    OtherPart { selected: String, asked: String },
    #[error("{0} is not a face, edge, vertex, body or thread")]
    Kind(EntityId),
    #[error("the edge {edge} has no vertex at its end {end}")]
    NoEnd { edge: EntityId, end: usize },
}

impl SelectionError {
    pub fn reply(&self) -> ErrorReply {
        let kind = match self {
            // A stable id of another history, or one that names nothing now.
            SelectionError::Resolve(e)
                if matches!(
                    e.kind,
                    api::ErrorKind::NotFound
                        | api::ErrorKind::Untracked
                        | api::ErrorKind::WrongPart
                ) =>
            {
                ErrorKind::NotFound
            }
            SelectionError::Resolve(_) => ErrorKind::Golf,
            SelectionError::Definition(_)
            | SelectionError::Placement(_)
            | SelectionError::NotDrawn { .. } => ErrorKind::NotFound,
            _ => ErrorKind::BadRequest,
        };
        let mut reply = ErrorReply::new(kind, self.to_string());
        if let SelectionError::Resolve(error) = self {
            reply.details.golf = Some(crate::model_error::detail(error, &[]));
        }
        reply
    }
}

/// The stable id `text` gives. A record key such as `Face(3v1)` is refused with how to give the
/// entity instead.
///
/// # Errors
///
/// [`SelectionError::RecordKey`] for a record key, else [`SelectionError::Id`] where `text` is not
/// a stable id.
pub fn public_entity_id(text: &str) -> Result<StableEntityId, SelectionError> {
    if text.parse::<EntityId>().is_ok() {
        return Err(SelectionError::RecordKey(text.to_owned()));
    }
    text.parse::<StableEntityId>()
        .map_err(|_| SelectionError::Id(text.to_owned()))
}

/// The record key `text` gives, for diagnostics on the part as it is now.
///
/// # Errors
///
/// [`SelectionError::DebugRecordKey`] where `text` is not a record key.
pub fn debug_record_key(text: &str) -> Result<EntityId, SelectionError> {
    text.parse::<EntityId>()
        .map_err(|_| SelectionError::DebugRecordKey(text.to_owned()))
}

pub(crate) fn reference(occurrence: &api::OccurrenceRef) -> OccurrenceRef {
    OccurrenceRef {
        root: occurrence.root.to_string(),
        path: occurrence.path.iter().map(ToString::to_string).collect(),
    }
}

impl Shown {
    /// The part whose handles name this drawn part's records: its saved definition, else itself.
    pub(crate) fn owner(&self) -> &api::Part {
        self.source
            .as_ref()
            .map_or(self.part.as_ref(), |s| s.definition.as_ref())
    }

    /// How listings name this part's entities.
    pub(crate) fn names(&self) -> Names<'_> {
        Names {
            owner: Some(self.owner()),
            context: None,
        }
    }

    /// The record of this drawn part that the stable id `id` of its owner names.
    pub(crate) fn entity(&self, id: &StableEntityId) -> Result<EntityId, SelectionError> {
        let record = self.owner().entity_by_stable_id(id)?.debug_record_key();
        match self.part.debug_entity_by_record_key(record) {
            Some(_) => Ok(record),
            None => Err(SelectionError::NotDrawn {
                id: id.to_string(),
                part: self.name.clone(),
            }),
        }
    }
}

impl Session {
    /// A session of the saved model's placed parts, with selections when `artifact` is known.
    ///
    /// # Errors
    ///
    /// Where the model's layout cannot be drawn.
    pub fn from_saved_model(
        model: &api::AssemblyModel,
        artifact: impl Into<Option<ArtifactContext>>,
    ) -> Result<Self, crate::ShowError> {
        let mut session = Session::new();
        session.parts = crate::Run::from_saved_model(model)?;
        session.artifact = artifact.into();
        Ok(session)
    }

    /// The saved model the session holds, where it holds one.
    pub fn artifact(&self) -> Option<&ArtifactContext> {
        self.artifact.as_ref()
    }

    /// Every field of a selection of an entity of the drawn part `part` but its id: the saved
    /// model, its build, the saved definition and the part's placement.
    ///
    /// # Errors
    ///
    /// Where the session holds no saved model or the part is not drawn from it.
    pub fn selection_context(&self, part: &str) -> Result<SelectionContext, SelectionError> {
        let shown = self.shown(part)?;
        self.context_of(shown)
    }

    pub(crate) fn context_of(&self, shown: &Shown) -> Result<SelectionContext, SelectionError> {
        let artifact = self.artifact.as_ref().ok_or(SelectionError::NoArtifact)?;
        let source = shown
            .source
            .as_ref()
            .ok_or_else(|| SelectionError::Unsaved {
                part: shown.name.clone(),
            })?;
        Ok(SelectionContext {
            schema: SelectionSchema::V1,
            model: artifact.model.clone(),
            fingerprint: artifact.fingerprint.clone(),
            definition: source.definition.part().key().to_string(),
            occurrence: (!source.standalone).then(|| reference(&source.occurrence)),
            assembly_occurrence: source.assembly_occurrence.as_ref().map(reference),
        })
    }

    /// The selection of `entity`, a record of the drawn part `part`, as its saved definition's
    /// stable id and the part's placement.
    ///
    /// # Errors
    ///
    /// Those of [`selection_context`](Self::selection_context), and where the definition does
    /// not have the entity.
    pub fn selection_for(
        &self,
        part: &str,
        entity: EntityId,
    ) -> Result<EntitySelection, SelectionError> {
        let shown = self.shown(part)?;
        let context = self.context_of(shown)?;
        let id = shown.names().of(entity).ok_or_else(|| {
            SelectionError::Resolve(api::ModelError::new(
                api::ErrorKind::NotFound,
                "selection",
                format!("the saved definition has no {entity}"),
            ))
        })?;
        Ok(context.select(id))
    }

    /// `{"part", "selection", "entity"}`: the selection of `entity`, a face, edge or vertex record of
    /// the drawn part `part`, with its measurements in world millimetres as `inspect` gives them.
    ///
    /// # Errors
    ///
    /// Those of [`selection_for`](Self::selection_for), and where the part does not have the
    /// entity.
    pub fn pick_result(&self, part: &str, entity: EntityId) -> Result<Value, SelectionError> {
        let selection = self.selection_for(part, entity)?;
        let shown = self.shown(part)?;
        let names = shown.names();
        let measured = match entity.kind {
            EntityKind::Face => {
                let face = shown.part.debug_face_by_record_key(&entity)?;
                let threads = shown
                    .part
                    .threads()
                    .iter()
                    .filter(|t| {
                        t.faces(&shown.part)
                            .is_ok_and(|faces| faces.iter().any(|f| f.debug_record_key() == entity))
                    })
                    .map(api::ModellingThread::debug_record_key)
                    .collect::<Vec<_>>();
                listing::face(&shown.part, shown.location, names, &threads, &face)
            }
            EntityKind::Edge => listing::edge(
                &shown.part,
                shown.location,
                names,
                &shown.part.debug_edge_by_record_key(&entity)?,
            ),
            EntityKind::Vertex => listing::vertex(
                &shown.part,
                shown.location,
                names,
                &shown.part.debug_vertex_by_record_key(&entity)?,
            ),
            _ => return Err(SelectionError::Kind(entity)),
        };
        let mut measured = measured;
        if let Some(object) = measured.as_object_mut() {
            object.remove("debug_record");
            object.remove("debug_face_records");
        }
        Ok(json!({"part": part, "selection": selection, "entity": measured}))
    }

    /// The vertex at end `end`, 0 or 1, of the edge `edge` of the drawn part `part`.
    ///
    /// # Errors
    ///
    /// Where the part or edge is not drawn, or a closed edge has no vertex there.
    pub fn vertex_at_end(
        &self,
        part: &str,
        edge: EntityId,
        end: usize,
    ) -> Result<EntityId, SelectionError> {
        let shown = self.shown(part)?;
        let vertices = shown
            .part
            .debug_edge_by_record_key(&edge)?
            .vertices(&shown.part)?;
        vertices
            .debug_record_keys()
            .get(end)
            .copied()
            .ok_or(SelectionError::NoEnd { edge, end })
    }

    /// The drawn part and record a selection names. The selection must be of the saved model and
    /// build the session holds. Without an occurrence, the definition must be drawn once.
    ///
    /// # Errors
    ///
    /// A [`SelectionError`] saying which part of the selection does not match.
    pub fn resolve_selection(
        &self,
        selection: &EntitySelection,
    ) -> Result<ResolvedSelection, SelectionError> {
        let artifact = self.artifact.as_ref().ok_or(SelectionError::NoArtifact)?;
        if selection.model != artifact.model {
            return Err(SelectionError::Model {
                given: selection.model.clone(),
                expected: artifact.model.clone(),
            });
        }
        if selection.fingerprint != artifact.fingerprint {
            return Err(SelectionError::Stale {
                model: artifact.model.clone(),
                given: selection.fingerprint.clone(),
                current: artifact.fingerprint.clone(),
            });
        }
        let of_definition = self
            .parts
            .shown
            .iter()
            .filter(|shown| {
                shown.source.as_ref().is_some_and(|source| {
                    source.definition.part().key().to_string() == selection.definition
                })
            })
            .collect::<Vec<_>>();
        if of_definition.is_empty() {
            return Err(SelectionError::Definition(selection.definition.clone()));
        }
        let placed = of_definition
            .into_iter()
            .filter(|shown| {
                let Some(source) = &shown.source else {
                    return false;
                };
                selection
                    .occurrence
                    .as_ref()
                    .is_none_or(|o| *o == reference(&source.occurrence))
                    && selection.assembly_occurrence.as_ref().is_none_or(|o| {
                        source.assembly_occurrence.as_ref().map(reference).as_ref() == Some(o)
                    })
            })
            .collect::<Vec<_>>();
        let shown = match placed.as_slice() {
            [] => return Err(SelectionError::Placement(selection.definition.clone())),
            [one] => *one,
            many => {
                return Err(SelectionError::Ambiguous {
                    definition: selection.definition.clone(),
                    parts: many.iter().map(|s| s.name.clone()).collect(),
                });
            }
        };
        let id = public_entity_id(&selection.id)?;
        Ok(ResolvedSelection {
            part: shown.name.clone(),
            drawn_key: shown.drawn_key(),
            entity: shown.entity(&id)?,
        })
    }

    fn shown(&self, part: &str) -> Result<&Shown, SelectionError> {
        self.parts
            .shown
            .iter()
            .find(|s| s.name == part)
            .ok_or_else(|| {
                SelectionError::Resolve(api::ModelError::new(
                    api::ErrorKind::NotFound,
                    "selection",
                    format!("no part named {part:?}"),
                ))
            })
    }
}
