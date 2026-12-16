/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What a file says about a part's faces and where it came from, kept on the parts read: the
//! names it gives faces, the text its callouts give about them, and the program that wrote it.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::part::FaceKey;
use golf_core::part::FaceNote;
use golf_core::part::FaceNoteKind;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_step::Id;
use golf_step::StepData;

use crate::threads::CalloutText;

/// What the whole file says, before it is placed on the faces of each part read.
pub(crate) struct FileNotes {
    /// The threads it gives, which `crate::threads::place` places.
    pub threads: Vec<crate::threads::Source>,
    /// The text of each callout, with the items it is about.
    pub texts: Vec<CalloutText>,
    /// The program that wrote the file: its header's originating system.
    pub program: Option<String>,
}

impl FileNotes {
    pub(crate) fn new(
        data: &StepData,
        threads: Vec<crate::threads::Source>,
        texts: Vec<CalloutText>,
    ) -> Self {
        // FILE_NAME(name, time_stamp, author, organization, preprocessor_version,
        // originating_system, authorization)
        let program = data
            .header
            .iter()
            .find(|record| record.name == "FILE_NAME")
            .and_then(|record| record.string(5).ok())
            .map(str::trim)
            .filter(|program| !program.is_empty())
            .map(str::to_owned);
        Self {
            threads,
            texts,
            program,
        }
    }
}

/// Whether a face's name says nothing: empty, or the placeholder some exporters write.
fn unnamed(name: &str) -> bool {
    let name = name.trim();
    name.is_empty() || name.eq_ignore_ascii_case("NONE")
}

/// Gives `part` the file's program, a note for each name the file gives its faces (one note for
/// all faces with that name), and one for each callout text about faces of it that carry no
/// thread. `faces` gives the face read from each face instance.
pub(crate) fn place(
    data: &StepData,
    part: &mut Part,
    notes: &FileNotes,
    faces: &HashMap<Id, FaceKey>,
) -> Result<(), OperationError> {
    let mut named: BTreeMap<&str, Vec<(Id, FaceKey)>> = BTreeMap::new();
    for (&id, &key) in faces {
        if let Some(name) = data
            .get(id)
            .and_then(|e| {
                e.record("ADVANCED_FACE")
                    .or_else(|| e.record("FACE_SURFACE"))
            })
            .and_then(|r| r.string(0).ok())
            .filter(|name| !unnamed(name))
        {
            named.entry(name).or_default().push((id, key));
        }
    }
    let threaded = part
        .threads()
        .flat_map(|(_, thread)| thread.faces.iter().copied())
        .collect::<HashSet<_>>();
    let mut made = named
        .into_iter()
        .map(|(name, mut faces)| {
            faces.sort();
            (
                FaceNoteKind::Name,
                name.to_owned(),
                faces.into_iter().map(|(_, key)| key).collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    for callout in &notes.texts {
        let mut keys = callout
            .items
            .iter()
            .filter_map(|id| faces.get(id).copied())
            .collect::<Vec<_>>();
        keys.dedup();
        // A callout read as a thread says nothing more.
        if keys.is_empty() || keys.iter().all(|key| threaded.contains(key)) {
            continue;
        }
        made.push((FaceNoteKind::Callout, callout.text.clone(), keys));
    }
    if made.is_empty() && notes.program.is_none() {
        return Ok(());
    }
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        if let Some(program) = &notes.program {
            batch.set_program(program.clone())?;
        }
        for (kind, text, keys) in made {
            let refs = keys
                .iter()
                .map(|&key| batch.face(key))
                .collect::<Result<Vec<_>, _>>()?;
            let note = FaceNote {
                faces: Vec::new(),
                kind,
                text,
            };
            batch.add_face_note(note, &refs, Vec::new())?;
        }
        batch.materialize().map(|_| ())
    })?;
    Ok(())
}
