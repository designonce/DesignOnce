/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The plain cylinders of a part that may be threads, with guesses at their specs and the reasons
//! for each, from their sizes, the shapes at their ends, and what the file they were read from
//! says about them.

use std::collections::HashSet;

use golf_spaces::real;
use golf_threads::ClearanceFit;
use golf_threads::Designation;
use golf_threads::Series;
use golf_threads::Spec;
use golf_threads::diameter_allowance;

use crate::Axis;
use crate::Location;
use crate::ModellingFace;
use crate::Part;
use crate::Result;
use crate::SurfaceKind;
use crate::ThreadSide;
use crate::ThreadSpec;
use crate::sketch::JOIN;
use crate::threads::Bore;
use crate::threads::mm;

const OP: &str = "possible_threads";

/// How far round its axis a cylinder must turn, in degrees, to be a thread's: a thread's cylinder
/// goes all the way round but for what a cross hole or a slot cuts from it, where a fillet or a
/// slot's end turns at most half way.
const MOST_OF_A_TURN: f64 = 270.;

/// The shallowest and deepest a chamfer at a thread's end may be across the axis, in thread depths
/// (half the difference of the basic major and minor diameters): CAD programs and drawings
/// chamfer a thread's end to about its depth.
const CHAMFER_DEPTHS: [f64; 2] = [0.5, 2.];

/// The angles across a drill's point, in degrees: 118° for a twist drill, and 120°, which some
/// programs model.
const DRILL_POINT_ANGLES: [f64; 2] = [118., 120.];

/// ISO 261's first choice diameters, in millimetres: the bolts most made, whose clearance holes
/// count against a tapped hole.
const FIRST_CHOICE_SIZES: &[f64] = &[
    1., 1.2, 1.6, 2., 2.5, 3., 4., 5., 6., 8., 10., 12., 16., 20., 24., 30., 36., 42., 48., 56.,
    64.,
];

/// The colour Solid Edge gives a thread's face, in red, green and blue.
const SOLID_EDGE_THREAD_COLOUR: [f32; 3] = [0.1875, 0.75, 0.58125];

/// How far a colour's channels may be from [`SOLID_EDGE_THREAD_COLOUR`]'s: half a step of an
/// 8-bit channel, which writers round colours to.
const COLOUR_ROUNDING: f32 = 0.5 / 255.;

/// The programs that model a tapped hole at its tap drill's diameter, as the lower case words in
/// the program a file names.
const TAP_DRILL_PROGRAMS: &[&str] = &["solidworks", "freecad", "creo", "pro/engineer"];

/// How sure a [`ThreadGuess`] is, from the strongest. Sorting puts the strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ThreadGuessStrength {
    /// The file names the thread on these faces, or a part placed in the hole or over the shaft
    /// is threaded to fit: accept it.
    Strong,
    /// The diameter is one CAD programs give a thread's cylinder and seldom a plain one, or more
    /// than one shape agrees: check it.
    Likely,
    /// The diameter fits, or the file names a thread that does not fit: check it.
    Possible,
}

/// What a [`ThreadReason`] rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadReasonKind {
    /// A callout or other annotation in the file on these faces names the thread.
    Callout,
    /// The faces' or the part's name names the thread.
    Name,
    /// A part placed coaxially in the hole, or a hole placed over the shaft, has the mating size.
    MatingPart,
    /// The faces have the colour Solid Edge gives threads.
    ThreadColour,
    /// The diameter is the thread's basic minor diameter, where several programs model a tapped
    /// hole.
    MinorDiameter,
    /// The diameter is the thread's tap drill.
    TapDrill,
    /// The diameter is within the thread's major diameters.
    MajorDiameter,
    /// An end is chamfered at 45° about one thread depth deep.
    ChamferedEnd,
    /// The hole ends in a drill's point.
    DrillPoint,
    /// The diameter is a clearance hole's, which counts against a tapped hole.
    ClearanceSize,
}

/// One reason for a [`ThreadGuess`]: its kind and a line of text that gives the numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadReason {
    kind: ThreadReasonKind,
    text: String,
}

impl ThreadReason {
    fn new(kind: ThreadReasonKind, text: String) -> Self {
        Self { kind, text }
    }

    /// What the reason rests on.
    pub fn kind(&self) -> ThreadReasonKind {
        self.kind
    }

    /// The reason in one line, such as "Ø6.647 is M8's basic minor diameter".
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// A guess at the thread of a [`PossibleThread`].
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadGuess {
    spec: ThreadSpec,
    strength: ThreadGuessStrength,
    reasons: Vec<ThreadReason>,
    length: Option<f64>,
}

impl ThreadGuess {
    /// The thread, with the class the file gave it, if any.
    pub fn spec(&self) -> &ThreadSpec {
        &self.spec
    }

    /// How sure the guess is.
    pub fn strength(&self) -> ThreadGuessStrength {
        self.strength
    }

    /// The reasons for it, and against it.
    pub fn reasons(&self) -> &[ThreadReason] {
        &self.reasons
    }

    /// How long the thread is, in millimetres, where a callout gives its depth; `None` for the
    /// cylinder's whole length.
    pub fn length(&self) -> Option<f64> {
        self.length
    }
}

/// A plain cylinder of a part that may be a thread, from [`Part::possible_threads`].
#[derive(Clone, Debug, PartialEq)]
pub struct PossibleThread {
    faces: Vec<ModellingFace>,
    side: ThreadSide,
    axis: Axis,
    diameter: f64,
    length: f64,
    guesses: Vec<ThreadGuess>,
}

impl PossibleThread {
    /// The cylinder's faces, which [`Part::thread`] takes.
    pub fn faces(&self) -> &[ModellingFace] {
        &self.faces
    }

    /// Outside a shaft or inside a hole.
    pub fn side(&self) -> ThreadSide {
        self.side
    }

    /// The cylinder's axis, from one end of its faces.
    pub fn axis(&self) -> Axis {
        self.axis
    }

    /// The cylinder's diameter, in millimetres.
    pub fn diameter(&self) -> f64 {
        self.diameter
    }

    /// How far the faces reach along the axis from its origin, in millimetres.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// The guesses at its thread, the strongest first.
    pub fn guesses(&self) -> &[ThreadGuess] {
        &self.guesses
    }

    fn strongest(&self) -> ThreadGuessStrength {
        self.guesses
            .first()
            .map_or(ThreadGuessStrength::Possible, |g| g.strength)
    }
}

/// Where a part was read from, from [`Part::source`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartSource {
    name: Option<String>,
    program: Option<String>,
}

impl PartSource {
    /// The part's name: a file's product or solid name for a part read from one.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The program that wrote the file the part was read from, as the file names it.
    pub fn program(&self) -> Option<&str> {
        self.program.as_deref()
    }
}

/// What a [`FaceNote`]'s text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceNoteKind {
    /// A callout or other annotation that points at the face.
    Callout,
    /// The name the file gave the face.
    Name,
}

/// Text the file a part was read from gave about a face, from [`ModellingFace::notes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceNote {
    kind: FaceNoteKind,
    text: String,
}

impl FaceNote {
    /// What the text is.
    pub fn kind(&self) -> FaceNoteKind {
        self.kind
    }

    /// The text, as the file gave it.
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl ModellingFace {
    /// The text the file the part was read from gave about the face: callouts that point at it
    /// and are not read as a thread, and its name. Edits keep the notes of the faces they keep
    /// and split.
    ///
    /// # Errors
    ///
    /// [`WrongPart`](crate::ErrorKind::WrongPart) and [`NotFound`](crate::ErrorKind::NotFound)
    /// where the face is not `part`'s.
    pub fn notes(&self, part: &Part) -> Result<Vec<FaceNote>> {
        let key = self.key_at(part, "notes")?;
        Ok(part
            .part()
            .face_notes()
            .filter(|(_, note)| note.faces.contains(&key))
            .map(|(_, note)| FaceNote {
                kind: match note.kind {
                    golf_core::part::FaceNoteKind::Callout => FaceNoteKind::Callout,
                    golf_core::part::FaceNoteKind::Name => FaceNoteKind::Name,
                },
                text: note.text.clone(),
            })
            .collect())
    }
}

impl Part {
    /// Where the part was read from: its name and the program that wrote its file.
    pub fn source(&self) -> PartSource {
        PartSource {
            name: self.name().map(str::to_owned),
            program: self.part().program().map(str::to_owned),
        }
    }

    /// The part's plain cylinders that may be threads, each with its guesses at the thread and
    /// the reasons for each, the strongest first. Most programs write a thread to a STEP file as a
    /// plain cylinder at its minor diameter, its tap drill or its major diameter; a guess rests on
    /// that size, the shapes at the cylinder's ends, and the callouts, names, colours and program
    /// the file gave ([`ModellingFace::notes`], [`source`](Self::source)). Cylinders that carry a
    /// thread, recorded or modelled, are left out, and so are those no guess fits.
    /// [`thread`](Self::thread) records a guess.
    ///
    /// # Errors
    ///
    /// [`Failed`](crate::ErrorKind::Failed) where the part's faces cannot be read.
    pub fn possible_threads(&self) -> Result<Vec<PossibleThread>> {
        let cylinders = cylinders(self, |_| true)?;
        let mates = vec![Vec::new(); cylinders.len()];
        possible(self, &cylinders, &mates)
    }
}

/// [`Part::possible_threads`] of each part, placed at its location, with the evidence of mating
/// parts: a shaft of one part coaxial with a hole of another, along a shared length, whose
/// diameters both fit one thread. One list for each part, in its own coordinates.
///
/// # Errors
///
/// The errors of [`Part::possible_threads`].
pub fn possible_threads_placed(
    parts: &[(&Part, Location, Option<&[crate::ModellingBody]>)],
) -> Result<Vec<Vec<PossibleThread>>> {
    let cylinders = parts
        .iter()
        .map(|&(part, _, bodies)| {
            use golf_core::part::Owner;
            let owners = match bodies {
                None => part.product_owners(OP)?,
                Some(bodies) => {
                    let mut owners = Vec::new();
                    for body in bodies {
                        owners.extend(
                            body.resolve(part)?
                                .iter()
                                .map(|body| Owner::Body(body.key())),
                        );
                    }
                    owners
                }
            };
            let mut shells = Vec::new();
            for owner in owners {
                shells.extend(
                    part.part()
                        .owner_shells(owner)
                        .map_err(|e| crate::topology::failed(OP, e))?,
                );
            }
            if shells.is_empty() {
                return Ok(Vec::new());
            }
            let members = part
                .part()
                .shell_members(shells)
                .map_err(|e| crate::topology::failed(OP, e))?;
            cylinders(part, |face| members.faces.contains(&face.selected_key()))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut mates = cylinders
        .iter()
        .map(|c| vec![Vec::new(); c.len()])
        .collect::<Vec<_>>();
    for (a, (part_a, at_a, _)) in parts.iter().enumerate() {
        for (b, (part_b, at_b, _)) in parts.iter().enumerate() {
            if a == b {
                continue;
            }
            for (i, hole) in cylinders[a].iter().enumerate() {
                if hole.bore.side != ThreadSide::Internal {
                    continue;
                }
                for (j, shaft) in cylinders[b].iter().enumerate() {
                    if shaft.bore.side != ThreadSide::External
                        || !placed_coaxial(hole, at_a, shaft, at_b)
                    {
                        continue;
                    }
                    for spec in fitting_both(hole, shaft) {
                        let text = |of: &str, other: &str, d: f64, name: Option<&str>| {
                            format!(
                                "a coaxial Ø{} {of} of {} {} it",
                                mm(d),
                                name.map_or_else(
                                    || "another part".to_owned(),
                                    |n| format!("'{n}'")
                                ),
                                other,
                            )
                        };
                        mates[a][i].push((
                            spec,
                            text("shaft", "sits in", shaft.diameter(), part_b.name()),
                        ));
                        mates[b][j].push((
                            spec,
                            text("hole", "goes over", hole.diameter(), part_a.name()),
                        ));
                    }
                }
            }
        }
    }
    parts
        .iter()
        .zip(&cylinders)
        .zip(&mates)
        .map(|(((part, _, _), cylinders), mates)| possible(part, cylinders, mates))
        .collect()
}

/// A plain cylinder that could take a thread.
struct Cylinder {
    faces: Vec<ModellingFace>,
    bore: Bore,
    /// The largest tolerance of its faces.
    tolerance: f64,
}

impl Cylinder {
    fn diameter(&self) -> f64 {
        2. * self.bore.radius
    }

    /// How far two diameters may differ and be the same printed size: the faces' tolerance and
    /// the rounding of a printed diameter.
    fn same_size(&self) -> f64 {
        diameter_allowance(self.diameter(), self.tolerance)
    }
}

/// The part's plain cylinders that go most of the way round, carry no thread, and make one
/// cylinder each that [`Part::thread`] takes, in the order of their first faces.
fn cylinders(part: &Part, included: impl Fn(&ModellingFace) -> bool) -> Result<Vec<Cylinder>> {
    let kernel = part.part();
    let mut threaded = kernel
        .threads()
        .flat_map(|(_, note)| note.faces.iter().copied())
        .collect::<HashSet<_>>();
    let (modelled, _) = golf_features::modelled_threads(kernel);
    threaded.extend(modelled.iter().flat_map(golf_features::Thread::faces));
    let mut free = Vec::new();
    for face in part.faces().iter().filter(|face| included(face)) {
        if face.kind(part)? == SurfaceKind::Cylinder && !threaded.contains(&face.key_at(part, OP)?)
        {
            free.push(*face);
        }
    }
    let mut taken = vec![false; free.len()];
    let mut found = Vec::new();
    for first in 0..free.len() {
        if taken[first] {
            continue;
        }
        let radius = free[first].radius(part)?.unwrap_or(0.);
        let mut group = Vec::new();
        for other in first..free.len() {
            if taken[other]
                || free[other]
                    .radius(part)?
                    .is_none_or(|r| (r - radius).abs() > JOIN)
                || !free[first].is_coaxial(part, &free[other], None)?
            {
                continue;
            }
            taken[other] = true;
            group.push(free[other]);
        }
        for piece in part.cylinder_pieces(&group)? {
            let mut turn = 0.;
            let mut tolerance: f64 = 0.;
            for face in &piece {
                turn += face.angular_range(part)?.unwrap_or(0.);
                tolerance = tolerance.max(
                    kernel
                        .face(face.key_at(part, OP)?)
                        .map_err(|e| crate::topology::failed(OP, e))?
                        .tolerance(),
                );
            }
            if turn < MOST_OF_A_TURN {
                continue;
            }
            let bore = match part.bore(OP, &piece) {
                Ok(bore) => bore,
                Err(error) if error.kind == crate::ErrorKind::InvalidArgument => continue,
                Err(error) => return Err(error),
            };
            found.push(Cylinder {
                faces: piece,
                bore,
                tolerance,
            });
        }
    }
    Ok(found)
}

/// Whether the hole of one placed part and the shaft of another lie on one axis, within the larger
/// of their tolerances, and share some of their length.
fn placed_coaxial(
    hole: &Cylinder,
    at_hole: &Location,
    shaft: &Cylinder,
    at_shaft: &Location,
) -> bool {
    let tolerance = hole.tolerance.max(shaft.tolerance).max(JOIN);
    let ends = |c: &Cylinder, at: &Location| {
        c.bore
            .extent
            .map(|t| at.point(c.bore.axis.origin() + c.bore.axis.direction() * t))
    };
    let [h0, h1] = ends(hole, at_hole);
    let [s0, s1] = ends(shaft, at_shaft);
    let Ok(axis) = Axis::new(h0, h1 - h0) else {
        return false;
    };
    if axis.distance_to(s0) > tolerance || axis.distance_to(s1) > tolerance {
        return false;
    }
    let along = |p: crate::Point3| (p - h0).dot(axis.direction());
    let (lo, hi) = (along(s0).min(along(s1)), along(s0).max(along(s1)));
    hi.min(along(h1)) - lo.max(0.) > tolerance
}

/// The listed metric and unified threads, without classes, whose sizes fit both a hole and a
/// shaft.
fn fitting_both(hole: &Cylinder, shaft: &Cylinder) -> Vec<Designation> {
    sized()
        .filter(|&d| fits(&Spec::from(d), hole) && fits(&Spec::from(d), shaft))
        .collect()
}

/// The listed threads a cylinder's size alone may guess: metric and unified.
fn sized() -> impl Iterator<Item = Designation> {
    Designation::listed(Series::Metric)
        .into_iter()
        .chain(Designation::listed(Series::Unified))
}

/// Whether [`Part::thread`] takes `spec` on the cylinder.
fn fits(spec: &Spec, cylinder: &Cylinder) -> bool {
    let d = cylinder.diameter();
    if spec
        .designation()
        .and_then(|d| d.side())
        .is_some_and(|s| s != cylinder.bore.side)
    {
        return false;
    }
    let allowance = cylinder.same_size();
    spec.cosmetic_diameters(cylinder.bore.side)
        .is_some_and(|range| {
            range.min.is_some_and(|min| d >= min - allowance)
                && range.max.is_some_and(|max| d <= max + allowance)
        })
}

/// A guess being made: its reasons, and what they add up to.
struct Draft {
    designation: Designation,
    spec: Spec,
    reasons: Vec<ThreadReason>,
    length: Option<f64>,
    /// The strongest the file or a mating part makes it.
    named: Option<ThreadGuessStrength>,
    /// The strongest its size makes it.
    sized: Option<ThreadGuessStrength>,
    /// Whether its size is the thread's tap drill.
    tap_drill: bool,
}

impl Draft {
    fn new(designation: Designation, spec: Spec) -> Self {
        Self {
            designation,
            spec,
            reasons: Vec::new(),
            length: None,
            named: None,
            sized: None,
            tap_drill: false,
        }
    }
}

/// The drafts of one cylinder, at most one for each thread without its class.
#[derive(Default)]
struct Drafts(Vec<Draft>);

impl Drafts {
    fn of(&mut self, designation: Designation) -> &mut Draft {
        let plain = designation.without_class();
        match self
            .0
            .iter()
            .position(|d| d.designation.without_class() == plain)
        {
            Some(i) => &mut self.0[i],
            None => {
                self.0
                    .push(Draft::new(designation, Spec::from(designation)));
                self.0.last_mut().expect("just pushed")
            }
        }
    }
}

/// The strongest of two strengths.
fn stronger(a: Option<ThreadGuessStrength>, b: ThreadGuessStrength) -> Option<ThreadGuessStrength> {
    Some(a.map_or(b, |a| a.min(b)))
}

/// The guesses of each cylinder with mating evidence `mates`, as possible threads, the strongest
/// first.
fn possible(
    part: &Part,
    cylinders: &[Cylinder],
    mates: &[Vec<(Designation, String)>],
) -> Result<Vec<PossibleThread>> {
    let source = part.source();
    let tap_drill_program = source.program().is_some_and(|program| {
        let program = program.to_lowercase();
        TAP_DRILL_PROGRAMS.iter().any(|p| program.contains(p))
    });
    let mut found = Vec::new();
    for (cylinder, mates) in cylinders.iter().zip(mates) {
        let guesses = guesses(part, cylinder, &source, tap_drill_program, mates)?;
        if guesses.is_empty() {
            continue;
        }
        let bore = &cylinder.bore;
        let direction = bore.axis.direction();
        found.push(PossibleThread {
            faces: cylinder.faces.clone(),
            side: bore.side,
            axis: Axis::new(bore.axis.origin() + direction * bore.extent[0], direction)
                .map_err(crate::ModelError::geometry)?,
            diameter: cylinder.diameter(),
            length: bore.extent[1] - bore.extent[0],
            guesses,
        });
    }
    // Stable: cylinders of one strength keep the order of their first faces.
    found.sort_by_key(PossibleThread::strongest);
    Ok(found)
}

/// The guesses at one cylinder's thread, the strongest first.
fn guesses(
    part: &Part,
    cylinder: &Cylinder,
    source: &PartSource,
    tap_drill_program: bool,
    mates: &[(Designation, String)],
) -> Result<Vec<ThreadGuess>> {
    use ThreadGuessStrength::Likely;
    use ThreadGuessStrength::Possible;
    use ThreadGuessStrength::Strong;
    use ThreadReasonKind as Kind;
    let d = cylinder.diameter();
    let side = cylinder.bore.side;
    let same = cylinder.same_size();
    let mut drafts = Drafts::default();

    // Its size.
    for designation in sized() {
        let spec = Spec::from(designation);
        if !fits(&spec, cylinder) {
            continue;
        }
        let basic = spec.basic_diameters(side);
        match side {
            ThreadSide::Internal => {
                if (d - basic.minor).abs() <= same {
                    let draft = drafts.of(designation);
                    draft.sized = stronger(draft.sized, Likely);
                    draft.reasons.push(ThreadReason::new(
                        Kind::MinorDiameter,
                        format!(
                            "Ø{} is {designation}'s basic minor diameter (Inventor, Solid Edge and CATIA model tapped holes there)",
                            mm(d)
                        ),
                    ));
                }
                if let Some(drill) = spec.tap_drill()
                    && (d - drill).abs() <= same
                {
                    let draft = drafts.of(designation);
                    draft.tap_drill = true;
                    draft.sized = stronger(
                        draft.sized,
                        if tap_drill_program { Likely } else { Possible },
                    );
                    draft.reasons.push(ThreadReason::new(
                        Kind::TapDrill,
                        format!(
                            "Ø{} is the tap drill for {designation} (SolidWorks, FreeCAD and Creo model tapped holes there){}",
                            mm(d),
                            match (tap_drill_program, source.program()) {
                                (true, Some(program)) => format!("; the file is from {program}"),
                                _ => String::new(),
                            }
                        ),
                    ));
                }
            }
            ThreadSide::External => {
                let draft = drafts.of(designation);
                draft.sized = stronger(draft.sized, Possible);
                let text = match (d - basic.major).abs() <= same {
                    true => format!("Ø{} is {designation}'s major diameter", mm(d)),
                    false => format!(
                        "Ø{} is within {designation}'s major diameters, {} to {}",
                        mm(d),
                        mm(spec
                            .cosmetic_diameters(side)
                            .and_then(|r| r.min)
                            .unwrap_or(basic.major)),
                        mm(basic.major)
                    ),
                };
                draft
                    .reasons
                    .push(ThreadReason::new(Kind::MajorDiameter, text));
            }
        }
    }

    // What the file says.
    let mut notes = Vec::new();
    for face in &cylinder.faces {
        for note in face.notes(part)? {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
    }
    for note in &notes {
        let found = Designation::find_in(&note.text);
        let (kind, what) = match note.kind {
            FaceNoteKind::Callout => (Kind::Callout, "callout"),
            FaceNoteKind::Name => (Kind::Name, "face named"),
        };
        // A name names a thread when it names one alone; a callout names each it holds.
        let alone = note.kind == FaceNoteKind::Callout || found.len() == 1;
        for &designation in &found {
            let spec = Spec::from(designation);
            let draft = drafts.of(designation);
            if alone && fits(&spec, cylinder) {
                draft.named = stronger(draft.named, Strong);
                draft.spec = spec;
                draft.designation = designation;
                draft.reasons.push(ThreadReason::new(
                    kind,
                    format!("{what} '{}' on this face", note.text),
                ));
                if note.kind == FaceNoteKind::Callout {
                    draft.length = draft.length.or_else(|| depth_in(&note.text));
                }
            } else {
                draft.named = stronger(draft.named, Possible);
                let why = match alone {
                    true => format!("Ø{} does not fit it", mm(d)),
                    false => "the name names more than one thread".to_owned(),
                };
                draft.reasons.push(ThreadReason::new(
                    kind,
                    format!("{what} '{}' names {designation}, but {why}", note.text),
                ));
            }
        }
    }
    if let Some(name) = source.name()
        && let [designation] = Designation::find_in(name)[..]
    {
        let spec = Spec::from(designation);
        if fits(&spec, cylinder) {
            let draft = drafts.of(designation);
            draft.named = stronger(draft.named, Strong);
            draft.reasons.push(ThreadReason::new(
                Kind::Name,
                format!("the part is named '{name}'"),
            ));
        }
    }
    for (designation, text) in mates {
        let draft = drafts.of(*designation);
        draft.named = stronger(draft.named, Strong);
        draft
            .reasons
            .push(ThreadReason::new(Kind::MatingPart, text.clone()));
    }

    // Its colour and the shapes at its ends.
    if thread_coloured(part, cylinder)? {
        for draft in &mut drafts.0 {
            if fits(&draft.spec, cylinder) {
                draft.sized = stronger(draft.sized, Likely);
                draft.reasons.push(ThreadReason::new(
                    Kind::ThreadColour,
                    "the face has Solid Edge's thread colour".to_owned(),
                ));
            }
        }
    }
    let drill_point = match side {
        ThreadSide::Internal => drill_point(part, cylinder)?,
        ThreadSide::External => None,
    };
    for draft in &mut drafts.0 {
        if draft.sized.is_none() {
            continue;
        }
        if let Some(text) = chamfered_end(part, cylinder, &draft.spec)? {
            draft.sized = stronger(draft.sized, Likely);
            draft
                .reasons
                .push(ThreadReason::new(Kind::ChamferedEnd, text));
        }
        if draft.tap_drill
            && let Some(text) = &drill_point
        {
            draft.sized = stronger(draft.sized, Likely);
            draft
                .reasons
                .push(ThreadReason::new(Kind::DrillPoint, text.clone()));
        }
    }

    // A clearance hole's size counts against a guess its size alone makes.
    if side == ThreadSide::Internal
        && let Some(text) = clearance(cylinder)
    {
        // A guess its size makes possible goes; one it makes likely becomes possible.
        drafts
            .0
            .retain(|draft| draft.named.is_some() || draft.sized == Some(Likely));
        for draft in &mut drafts.0 {
            draft.sized = draft.sized.map(|_| Possible);
            draft
                .reasons
                .push(ThreadReason::new(Kind::ClearanceSize, text.clone()));
        }
    }

    let mut guesses = drafts
        .0
        .into_iter()
        .filter_map(|draft| {
            let strength = match (draft.named, draft.sized) {
                (Some(a), Some(b)) => a.min(b),
                (a, b) => a.or(b)?,
            };
            let order = (
                strength,
                !draft.spec.is_coarse(),
                draft.designation.series() != Series::Metric,
            );
            Some((
                order,
                ThreadGuess {
                    spec: ThreadSpec::standard_spec(draft.spec),
                    strength,
                    reasons: draft.reasons,
                    length: draft.length,
                },
            ))
        })
        .collect::<Vec<_>>();
    // Stable: guesses of one order keep the listed order.
    guesses.sort_by_key(|(order, _)| *order);
    Ok(guesses.into_iter().map(|(_, guess)| guess).collect())
}

/// The depth a callout's text gives after `↧` or before `DEEP`, in millimetres.
fn depth_in(text: &str) -> Option<f64> {
    let number = |s: &str| -> Option<f64> {
        let digits = s
            .trim_start()
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .next()?;
        digits
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite() && *v > 0.)
    };
    if let Some((_, after)) = text.split_once('↧') {
        return number(after);
    }
    let upper = text.to_uppercase();
    let at = upper.find("DEEP")?;
    let before = upper[..at].trim_end();
    let start = before
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map_or(0, |i| i + 1);
    number(&before[start..])
}

/// Whether every face of the cylinder has Solid Edge's thread colour.
fn thread_coloured(part: &Part, cylinder: &Cylinder) -> Result<bool> {
    for face in &cylinder.faces {
        let Some(colour) = face.colour(part)? else {
            return Ok(false);
        };
        let [r, g, b] = SOLID_EDGE_THREAD_COLOUR;
        if (colour.red - r).abs() > COLOUR_ROUNDING
            || (colour.green - g).abs() > COLOUR_ROUNDING
            || (colour.blue - b).abs() > COLOUR_ROUNDING
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The least and greatest distances of a face's vertices from the cylinder's axis, and the face's
/// extent along it, of a cone at one of the cylinder's ends coaxial with it.
fn end_cones(part: &Part, cylinder: &Cylinder) -> Result<Vec<(usize, [f64; 2], f64)>> {
    let axis = &cylinder.bore.axis;
    let mut cones = Vec::new();
    for (end, bore_end) in cylinder.bore.ends.iter().enumerate() {
        for face in &bore_end.beyond {
            if face.kind(part)? != SurfaceKind::Cone
                || !face.is_coaxial(part, &cylinder.faces[0], None)?
            {
                continue;
            }
            let mut radii = [f64::INFINITY, f64::NEG_INFINITY];
            for vertex in face.vertices(part)?.iter() {
                let r = axis.distance_to(vertex.point(part)?);
                radii = [radii[0].min(r), radii[1].max(r)];
            }
            let (a, b) = face.extent_along(part, axis)?;
            cones.push((end, radii, b - a));
        }
    }
    Ok(cones)
}

/// The text of a 45° chamfer at an end of the cylinder, open to the air, about one thread depth of
/// `spec` deep across the axis.
fn chamfered_end(part: &Part, cylinder: &Cylinder, spec: &Spec) -> Result<Option<String>> {
    let r = cylinder.bore.radius;
    let same = cylinder.same_size();
    let basic = spec.basic_diameters(cylinder.bore.side);
    let thread_depth = (basic.major - basic.minor) / 2.;
    for (_, [low, high], along) in end_cones(part, cylinder)? {
        // A chamfer leaves a shaft narrower and a hole wider.
        let across = match cylinder.bore.side {
            ThreadSide::External if high <= r + same => r - low,
            ThreadSide::Internal if low >= r - same => high - r,
            _ => continue,
        };
        if (across - along).abs() <= 2. * same
            && across >= CHAMFER_DEPTHS[0] * thread_depth - same
            && across <= CHAMFER_DEPTHS[1] * thread_depth + same
        {
            return Ok(Some(format!(
                "an end is chamfered at 45°, {} deep, about one thread depth ({})",
                mm(across),
                mm(thread_depth)
            )));
        }
    }
    Ok(None)
}

/// The text of a drill's point that closes the hole at an end.
fn drill_point(part: &Part, cylinder: &Cylinder) -> Result<Option<String>> {
    let r = cylinder.bore.radius;
    let same = cylinder.same_size();
    // A point of angle a across reaches r / tan(a / 2) along the axis.
    let reach = |angle: f64| r / real::tan(angle.to_radians() / 2.);
    let [shortest, longest] = [reach(DRILL_POINT_ANGLES[1]), reach(DRILL_POINT_ANGLES[0])];
    for (_, [_, high], along) in end_cones(part, cylinder)? {
        if high <= r + same && along >= shortest - same && along <= longest + same {
            let angle = 2. * real::atan(r / along).to_degrees();
            return Ok(Some(format!(
                "the hole is blind, with a {angle:.0}° drill point"
            )));
        }
    }
    Ok(None)
}

/// The text of the clearance hole the cylinder's diameter is, if any: ISO 273's for bolts of
/// ISO 261's first choice sizes, whose rarer sizes' holes are often tap drills (Ø5, M6's, is
/// M4.5's medium hole); and ASME B18.2.8's for every unified size it lists, as it marks none
/// preferred, but for a hole at a listed thread's tap drill (`#1`'s normal hole is `#4-40`'s,
/// and a 25/64 drill both 3/8's close hole and `7/16-20`'s tap drill).
fn clearance(cylinder: &Cylinder) -> Option<String> {
    let d = cylinder.diameter();
    let same = cylinder.same_size();
    // A table's printed value stands for every diameter it rounds.
    let fit_of = |spec: &Spec, printed: f64| {
        FITS.into_iter()
            .find(|&(fit, _)| {
                spec.clearance_hole(fit)
                    .is_ok_and(|hole| (d - hole).abs() <= same + printed)
            })
            .map(|(_, names)| names)
    };
    let metric = FIRST_CHOICE_SIZES
        .iter()
        .filter_map(|&size| Spec::metric_coarse(size).ok())
        .find_map(|spec| {
            fit_of(&spec, 0.).map(|[name, _]| {
                format!(
                    "Ø{} is the ISO 273 {name} clearance hole for {}",
                    mm(d),
                    spec.callout()
                )
            })
        });
    metric.or_else(|| {
        let tap_drill = sized().any(|designation| {
            Spec::from(designation)
                .tap_drill()
                .is_some_and(|drill| (d - drill).abs() <= same)
        });
        if tap_drill {
            return None;
        }
        unified_bolts().find_map(|spec| {
            fit_of(&spec, B18_2_8_ROUNDING).map(|[_, name]| {
                format!(
                    "Ø{} is the ASME B18.2.8 {name} clearance hole for {}",
                    mm(d),
                    spec.callout()
                )
            })
        })
    })
}

/// How far a hole may be from an ASME B18.2.8 hole and be it, in millimetres: the table prints
/// inches to three decimals, so a value stands for the drills within half a thousandth of an inch
/// of it, such as 9/32 (0.28125) for 0.281. ISO 273's values are the metric drills themselves.
const B18_2_8_ROUNDING: f64 = 0.0005 * 25.4;

/// The clearance hole fits with their names in ISO 273 and in ASME B18.2.8. JIS B 1001's class 4
/// ([`ClearanceFit::ExtraCoarse`]) is left out: it is for cast-in holes, not drilled ones, and
/// some of its first choice sizes' holes are listed threads' tap drills (M6's 7.8 is M9's, M12's
/// 15 M16x1's).
const FITS: [(ClearanceFit, [&str; 2]); 3] = [
    (ClearanceFit::Fine, ["fine", "close"]),
    (ClearanceFit::Medium, ["medium", "normal"]),
    (ClearanceFit::Coarse, ["coarse", "loose"]),
];

/// One unified thread of each listed size, its coarsest pitch.
fn unified_bolts() -> impl Iterator<Item = Spec> {
    let mut last = None;
    Designation::listed(Series::Unified)
        .into_iter()
        .map(Spec::from)
        .filter(move |spec| {
            let major = spec.basic_diameters(ThreadSide::External).major;
            let first = last != Some(major);
            last = Some(major);
            first
        })
}
