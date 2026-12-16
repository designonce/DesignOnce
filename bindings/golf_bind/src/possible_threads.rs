/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The plain cylinders `Part.possible_threads` finds may be threads, and what a file said about a
//! part.

use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A plain cylinder of a part that may be a thread, from `Part.possible_threads`: its faces, which
/// `Part.thread` takes, and guesses at its thread, the strongest first. Accept a `Strong` guess;
/// check a `Likely` or `Possible` one against design documents or the user first.
#[class(wraps = api::PossibleThread, list)]
impl PossibleThread {
    /// The cylinder's faces.
    fn faces(&self) -> Vec<api::Face> {
        self.faces().to_vec()
    }

    /// Outside a shaft or inside a hole.
    fn side(&self) -> api::ThreadSide {
        self.side()
    }

    /// The cylinder's axis, from one end of its faces.
    fn axis(&self) -> api::Axis {
        self.axis()
    }

    /// The cylinder's diameter, in millimetres.
    fn diameter(&self) -> f64 {
        self.diameter()
    }

    /// How far the faces reach along the axis from its origin, in millimetres.
    fn length(&self) -> f64 {
        self.length()
    }

    /// The guesses at its thread, the strongest first.
    fn guesses(&self) -> Vec<api::ThreadGuess> {
        self.guesses().to_vec()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "PossibleThread({:?} Ø{}, {} guesses)",
            self.side(),
            self.diameter(),
            self.guesses().len()
        )
    }
}

/// A guess at a possible thread's spec, with how sure it is and why.
#[class(wraps = api::ThreadGuess, list)]
impl ThreadGuess {
    /// The thread, with the class the file gave it, if any.
    fn spec(&self) -> api::ThreadSpec {
        self.spec().clone()
    }

    fn strength(&self) -> api::ThreadGuessStrength {
        self.strength()
    }

    /// The reasons for it, and against it.
    fn reasons(&self) -> Vec<api::ThreadReason> {
        self.reasons().to_vec()
    }

    /// How long the thread is, in millimetres, where a callout gives its depth; None for the
    /// cylinder's whole length.
    fn length(&self) -> Option<f64> {
        self.length()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "ThreadGuess({}, {:?})",
            self.spec().designation().unwrap_or_default(),
            self.strength()
        )
    }
}

/// How sure a thread guess is: `Strong`, the file names the thread on its faces or a mating part
/// fits it, so accept it; `Likely`, its size is one CAD programs give threads, or more than one
/// shape agrees; `Possible`, its size fits, or the file names a thread that does not fit. Check
/// `Likely` and `Possible` guesses against design documents or the user.
#[enumeration(wraps = api::ThreadGuessStrength)]
pub enum ThreadGuessStrength {
    Strong,
    Likely,
    Possible,
}

/// One reason for a thread guess: its kind and a line of text with the numbers.
#[class(wraps = api::ThreadReason, list)]
impl ThreadReason {
    fn kind(&self) -> api::ThreadReasonKind {
        self.kind()
    }

    /// The reason in one line, such as "Ø6.647 is M8's basic minor diameter".
    fn text(&self) -> String {
        self.text().to_owned()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("ThreadReason({:?}, {:?})", self.kind(), self.text())
    }
}

/// What a thread reason rests on: a `Callout` or `Name` in the file, a `MatingPart` placed with
/// it, Solid Edge's `ThreadColour`, the thread's `MinorDiameter`, `TapDrill` or `MajorDiameter`, a
/// `ChamferedEnd` about one thread depth deep, a `DrillPoint`; or against it, a `ClearanceSize`.
#[enumeration(wraps = api::ThreadReasonKind)]
pub enum ThreadReasonKind {
    Callout,
    Name,
    MatingPart,
    ThreadColour,
    MinorDiameter,
    TapDrill,
    MajorDiameter,
    ChamferedEnd,
    DrillPoint,
    ClearanceSize,
}

/// Where a part was read from: its name and the program that wrote its file.
#[class(wraps = api::PartSource)]
impl PartSource {
    /// The part's name: a file's product or solid name for a part read from one.
    fn name(&self) -> Option<String> {
        self.name().map(str::to_owned)
    }

    /// The program that wrote the file the part was read from, as the file names it.
    fn program(&self) -> Option<String> {
        self.program().map(str::to_owned)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("PartSource({:?}, {:?})", self.name(), self.program())
    }
}

/// Text the file a part was read from gave about a face, from `Face.notes`.
#[class(wraps = api::FaceNote, list)]
impl FaceNote {
    fn kind(&self) -> api::FaceNoteKind {
        self.kind()
    }

    /// The text, as the file gave it.
    fn text(&self) -> String {
        self.text().to_owned()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("FaceNote({:?}, {:?})", self.kind(), self.text())
    }
}

/// What a face note's text is: a `Callout` that points at the face, or the face's `Name`.
#[enumeration(wraps = api::FaceNoteKind)]
pub enum FaceNoteKind {
    Callout,
    Name,
}
