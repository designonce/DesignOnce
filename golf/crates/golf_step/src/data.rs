/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use crate::error::DecodeError;
use crate::error::ParseError;
use crate::error::ParseIssue;
use crate::parse::parse;
use crate::value::Entity;
use crate::value::Id;
use crate::value::Record;

/// A parsed STEP file: its header records and its entity instances by id.
#[derive(Clone, Debug, Default)]
pub struct StepData {
    /// `FILE_DESCRIPTION`, `FILE_NAME`, `FILE_SCHEMA` and any others.
    pub header: Vec<Record>,
    pub(crate) entities: HashMap<Id, Entity>,
    /// Instances and header records that were skipped, in file order.
    pub issues: Vec<ParseIssue>,
}

impl StepData {
    /// Parses a file. Its text is read as UTF-8 where it is, and as Latin-1
    /// where it isn't, so no instance is lost to an encoding.
    ///
    /// An instance or header record that can't be parsed is skipped and
    /// listed in [`issues`](Self::issues).
    ///
    /// # Errors
    ///
    /// - [`ParseError::NotPart21`] when the file does not start with
    ///   `ISO-10303-21;`.
    /// - [`ParseError::Syntax`] when its sections are not in Part 21's form.
    pub fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        parse(bytes)
    }

    /// Adds an instance, replacing any with its id.
    pub fn insert(&mut self, entity: Entity) {
        self.entities.insert(entity.id, entity);
    }

    /// The largest id in use, or 0.
    pub fn last_id(&self) -> Id {
        self.entities.keys().copied().max().unwrap_or(Id(0))
    }

    /// The instance `#id`.
    pub fn get(&self, id: Id) -> Option<&Entity> {
        self.entities.get(&id)
    }

    /// The instance `#id`, or [`DecodeError::Missing`] if there's none.
    pub fn entity(&self, id: Id) -> Result<&Entity, DecodeError> {
        self.get(id).ok_or(DecodeError::Missing { id })
    }

    /// The record named `name` of instance `#id`.
    ///
    /// # Errors
    ///
    /// - [`DecodeError::Missing`] when there is no instance `#id`.
    /// - [`DecodeError::WrongEntity`] when it has no record named `name`.
    pub fn record(&self, id: Id, name: &str) -> Result<&Record, DecodeError> {
        self.entity(id)?.expect(name)
    }

    /// Every instance, in no particular order.
    pub fn entities(&self) -> impl ExactSizeIterator<Item = &Entity> {
        self.entities.values()
    }

    /// Every instance that is, or has a part, named `name`, by increasing id.
    pub fn all(&self, name: &str) -> Vec<&Entity> {
        let mut found: Vec<&Entity> = self.entities.values().filter(|e| e.is(name)).collect();
        found.sort_by_key(|e| e.id);
        found
    }

    /// The number of instances.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Whether there are no instances.
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The schema names from the header's `FILE_SCHEMA`, e.g.
    /// `AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF`, or none when the header has no
    /// `FILE_SCHEMA`.
    ///
    /// # Errors
    ///
    /// [`DecodeError::MissingParameter`] or [`DecodeError::WrongValue`] when `FILE_SCHEMA`'s first
    /// parameter is not a list of strings.
    pub fn schemas(&self) -> Result<Vec<&str>, DecodeError> {
        self.header
            .iter()
            .find(|r| r.name == "FILE_SCHEMA")
            .map_or(Ok(Vec::new()), |r| r.strings(0))
    }
}
