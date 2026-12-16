/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face, edge, vertex, body or thread of a saved model, named so that later commands on the same
//! saved model find it again.

use serde::Deserialize;
use serde::Serialize;

/// The format of an [`EntitySelection`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SelectionSchema {
    #[default]
    #[serde(rename = "golf.selection.v1")]
    V1,
}

/// An entity of one saved part definition and, where the definition is placed, which placement.
/// Names and display labels are not part of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitySelection {
    pub schema: SelectionSchema,
    /// The saved model's logical name, as `golf render` and `golf inspect` give it.
    pub model: String,
    /// The saved model's fingerprint; a selection refers only to that exact build.
    pub fingerprint: String,
    /// The saved revision of the part definition, as `part.revision_id()` gives it.
    pub definition: String,
    /// The entity's stable id in the definition's history, such as `Face#3@<history>`.
    pub id: String,
    /// The placement from the saved model's display root. `None` for a part shown by itself, and
    /// in an input that leaves the placement to be found.
    #[serde(default)]
    pub occurrence: Option<OccurrenceRef>,
    /// The same placement from the root of the assembly the model returned. `None` where the part
    /// is not in a returned assembly.
    #[serde(default)]
    pub assembly_occurrence: Option<OccurrenceRef>,
}

/// A placement: the root's occurrence id, then each placement's occurrence id down to the part.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceRef {
    pub root: String,
    pub path: Vec<String>,
}
