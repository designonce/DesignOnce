/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;

use golf::modelling_api::Clash;
use golf::modelling_api::Colour;
use golf::modelling_api::Diff;
use golf::modelling_api::EntityId;
use golf::modelling_api::EntityKind;
use golf::modelling_api::Group;
use golf::modelling_api::Member;
use golf::modelling_api::Mesh;
use golf::modelling_api::ModelError;
use golf::modelling_api::OccurrenceRef;
use golf::modelling_api::Part;
use golf_live_protocol::Display;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use serde::Serialize;

use crate::Section;

/// Why `show` refused a part.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShowError {
    #[error("this part was already shown, as {0:?}")]
    ShownTwice(String),
    #[error("a part, diff or clash named {0:?} was already shown")]
    NameTaken(String),
    #[error("a part's name needs a letter or digit: {0:?}")]
    BadName(String),
    #[error("{0:?} would be written to the same file as the part {1:?}; give it another name")]
    SameFile(String, String),
    #[error("\"assembly\" names the file of all the parts together; give the part another name")]
    Assembly,
    #[error("a diff, clash or part named {0:?} was already shown")]
    DiffNameTaken(String),
    #[error("a diff's name may not have a \"/\" in it: {0:?}")]
    DiffNameSlash(String),
    #[error("{id} is not a face or edge of {part:?}")]
    NoSuchId { part: String, id: String },
    #[error("{0:?} cannot be both faint and hidden")]
    FaintAndHidden(String),
    #[error("vertices cannot be highlighted: {0}")]
    VertexHighlight(String),
    #[error("invalid display: {0}")]
    BadDisplay(String),
    #[error("the diff has no regions to show")]
    EmptyDiff,
    #[error("a clash, diff, part or group named {0:?} was already shown")]
    ClashNameTaken(String),
    #[error("a diff or clash named {0:?} was already shown; give the group another name")]
    GroupNameTaken(String),
    #[error("{region} could not be made a part: {message}")]
    Region { region: String, message: String },
}

/// A name as a file's: anything but letters, digits, `-`, `_` and `.` replaced by `_`.
pub(crate) fn file_name(name: &str) -> String {
    name.chars()
        .map(|c| match c.is_ascii_alphanumeric() || "-_.".contains(c) {
            true => c,
            false => '_',
        })
        .collect()
}

/// The colour a part is drawn and written in where neither `show` nor the part gives one.
pub const DEFAULT_COLOUR: Colour = Colour {
    red: 0.62,
    green: 0.68,
    blue: 0.75,
    alpha: None,
};

/// Which side of a diff a region is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// In the first part and not the second.
    Removed,
    /// In the second part and not the first.
    Added,
    /// In both.
    Common,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Removed, Role::Added, Role::Common];

    pub fn name(self) -> &'static str {
        match self {
            Role::Removed => "removed",
            Role::Added => "added",
            Role::Common => "common",
        }
    }

    /// Red for removed, green for added, and the colour of a part without one for common.
    pub fn colour(self) -> Colour {
        match self {
            Role::Removed => Colour {
                red: 0.86,
                green: 0.16,
                blue: 0.14,
                alpha: None,
            },
            Role::Added => Colour {
                red: 0.18,
                green: 0.72,
                blue: 0.26,
                alpha: None,
            },
            Role::Common => DEFAULT_COLOUR,
        }
    }

    fn regions(self, diff: &Diff) -> &[golf::modelling_api::DiffRegion] {
        match self {
            Role::Removed => &diff.removed,
            Role::Added => &diff.added,
            Role::Common => &diff.common,
        }
    }
}

/// The diff a shown part is a region of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegionOf {
    /// The name the diff was shown with.
    pub diff: String,
    pub role: Role,
    /// Its place in the diff's list of regions of its role, largest first.
    pub index: usize,
}

/// A diff a script showed. Its regions are shown parts named `<name>/<role>[<index>]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShownDiff {
    pub name: String,
    /// `exact` or `mesh`.
    pub method: &'static str,
    pub fallback: Option<String>,
    pub same: bool,
    pub summary: String,
    pub added: f64,
    pub removed: f64,
    pub common: f64,
    pub net: f64,
    pub chord: f64,
    pub deviation: Option<f64>,
    pub ignored: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ShowOptions {
    pub name: Option<String>,
    pub colour: Option<Colour>,
    pub group: Option<String>,
    pub solids: Option<usize>,
    pub sheets: Option<usize>,
    pub style: ShowStyle,
}

#[derive(Clone, Debug, Default)]
pub struct ShowStyle {
    pub faint: bool,
    pub hidden: bool,
    pub highlight: Vec<EntityId>,
    /// Drawn solid though some of its faces are highlighted (`render::parts`).
    pub opaque: bool,
}

/// A clash a script showed. Its regions are shown parts named `<name>[<index>]`, in a group of
/// its name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShownClash {
    pub name: String,
    /// `exact` or `mesh`.
    pub method: &'static str,
    pub volume: f64,
    pub uncertainty: f64,
    /// The names of its regions' parts, in order.
    pub parts: Vec<String>,
    /// Where a thread of one part fits a thread of the other: not a clash, and not shown.
    pub thread_fits: Vec<ShownThreadFit>,
}

/// A thread fit of a shown clash.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShownThreadFit {
    /// The stable IDs of the two thread handles, in operand order.
    pub threads: [String; 2],
    /// What the threads' plain cylinders enclose together, in cubic millimetres.
    pub volume: f64,
}

/// The saved definition a part of a saved model was drawn from, and where it is placed.
#[derive(Clone, Debug)]
pub struct Source {
    /// The saved part definition with every owner, before choosing its product or bodies. The
    /// drawn part keeps its record keys.
    pub definition: Arc<Part>,
    /// The placement from the saved model's display root.
    pub occurrence: OccurrenceRef,
    /// The same placement from the root of the assembly the model returned, where the display
    /// root places one.
    pub assembly_occurrence: Option<OccurrenceRef>,
    /// Whether the display root places the definition directly and nothing else places it: a
    /// selection then names no placement.
    pub standalone: bool,
}

/// A part a script showed: an output of its run.
#[derive(Clone, Debug)]
pub struct Shown {
    pub location: golf::modelling_api::Location,
    /// Display-root index followed by child indices within that root.
    pub occurrence_path: Option<Vec<usize>>,
    pub part: Arc<Part>,
    pub name: String,
    /// The occurrence colour, without the part definition's colour.
    pub colour: Option<Colour>,
    /// The nearest ancestor colour, used only where the part has no colour of its own.
    pub ancestor_colour: Option<Colour>,
    /// The groups it is in, the outermost first: `show`'s group, then those of a shown group.
    pub groups: Vec<String>,
    /// Occurrence paths distinguish imported groups; `None` combines ordinary shows by name.
    pub(crate) group_path: Option<Vec<usize>>,
    /// How many solids and sheets the script said the part has, checked by the validation report.
    pub expected: crate::report::Expected,
    /// Where the part is a region of a shown diff, which one.
    pub region: Option<RegionOf>,
    pub style: ShowStyle,
    /// The part's mesh at the run's chord, made once.
    pub(crate) mesh: Arc<OnceLock<Result<Mesh, ModelError>>>,
    pub(crate) bounds: OnceLock<crate::measure::WorldBounds>,
    /// Where the part is a placement of a saved model, its definition and placement.
    pub source: Option<Source>,
}

impl Shown {
    /// An opaque key for the drawn part, without its name: 32 hex digits of a SHA-256 of the
    /// placement's occurrence ids for a part of a saved model, else of the drawn revision's key.
    pub fn drawn_key(&self) -> String {
        use sha2::Digest;
        let text = match &self.source {
            Some(source) => std::iter::once(source.occurrence.root)
                .chain(source.occurrence.path.iter().copied())
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join("/"),
            None => self.part.part().key().to_string(),
        };
        let digest = sha2::Sha256::digest(text.as_bytes());
        digest[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub fn file_name(&self) -> String {
        file_name(&self.name)
    }

    pub fn group(&self) -> Option<&str> {
        self.groups.first().map(String::as_str)
    }

    /// The display colour from the occurrence, part, or nearest ancestor, in that order.
    pub fn colour(&self) -> Option<Colour> {
        self.colour
            .or_else(|| self.part.colour())
            .or(self.ancestor_colour)
    }
}

/// A placement met walking a saved layout.
struct Placed {
    /// Display-root index followed by child indices.
    path: Vec<usize>,
    /// The occurrence ids from the display root's placement down.
    ids: Vec<golf::transfer::OccurrenceId>,
    /// The returned assembly's root id and how many of `ids` lead to it.
    returned: Option<(golf::transfer::OccurrenceId, usize)>,
}

/// `base`, else `base_2` and so on: the first that `free` accepts.
fn free_name(base: &str, free: impl Fn(&str) -> bool) -> String {
    let mut i = 1;
    loop {
        let name = match i {
            1 => base.to_owned(),
            i => format!("{base}_{i}"),
        };
        if free(&name) {
            return name;
        }
        i += 1;
    }
}

/// The parts one run of a script showed, in order. Nothing a run does changes the session.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub(crate) transfer_occurrences: golf::modelling_api::GroupTransferOccurrences,
    pub(crate) shown: Vec<Shown>,
    pub(crate) diffs: Vec<ShownDiff>,
    display: Display,
    saved_occurrences: bool,
    pub(crate) clashes: Vec<ShownClash>,
    /// The suffix `free_name` tries first for each base name, past those it has given out.
    next_suffix: HashMap<String, usize>,
}

impl Run {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads each saved assembly occurrence, including repeated references to a shared part.
    pub fn from_saved_group(group: &Group) -> Result<Self, ShowError> {
        let mut run = Self {
            saved_occurrences: true,
            ..Self::default()
        };
        run.show_group(group, None, None)?;
        run.saved_occurrences = false;
        Ok(run)
    }

    pub fn from_saved_model(model: &golf::modelling_api::AssemblyModel) -> Result<Self, ShowError> {
        use golf::modelling_api::Location;
        use golf::transfer::Definition;
        let bad = |e: golf::transfer::Error| ShowError::BadDisplay(e.to_string());
        model.layout.validate(model.parts.len()).map_err(bad)?;
        let mut run = Self {
            saved_occurrences: true,
            ..Self::default()
        };
        // How many placements in the layout place each part.
        let placements = model
            .layout
            .roots
            .iter()
            .chain(model.layout.assemblies.iter().flat_map(|a| &a.children))
            .fold(vec![0_usize; model.parts.len()], |mut counts, row| {
                if let Definition::Part(index) = row.target {
                    counts[index] += 1;
                }
                counts
            });
        // One copy for each part and choice of bodies, shared by the placements that make it.
        let mut chosen = std::collections::HashMap::new();
        let mut stack: Vec<_> = model
            .layout
            .roots
            .iter()
            .enumerate()
            .rev()
            .map(|(i, row)| {
                let placed = Placed {
                    path: vec![i],
                    ids: vec![row.occurrence_id],
                    returned: None,
                };
                (row, placed, Vec::<String>::new(), Location::IDENTITY, None)
            })
            .collect();
        while let Some((row, placed, groups, parent, inherited)) = stack.pop() {
            let local = Location::from_pose(*row.location.to_kernel().map_err(bad)?.raw())
                .map_err(|e| ShowError::BadDisplay(e.to_string()))?;
            let location = (parent * local).map_err(|e| ShowError::BadDisplay(e.to_string()))?;
            let colour = row.colour.map(|c| c.to_kernel()).transpose().map_err(bad)?;
            match row.target {
                Definition::Assembly(index) => {
                    let node = &model.layout.assemblies[index];
                    let mut groups = groups;
                    groups.push(row.name.as_ref().unwrap_or(&node.name).clone());
                    // A display root's placement of an assembly places the assembly the model
                    // returned; its own placements start below it.
                    let returned = placed
                        .returned
                        .or((placed.ids.len() == 1).then_some((node.occurrence_id, 1)));
                    stack.extend(node.children.iter().enumerate().rev().map(|(i, child)| {
                        let mut child_path = placed.path.clone();
                        child_path.push(i);
                        let mut ids = placed.ids.clone();
                        ids.push(child.occurrence_id);
                        (
                            child,
                            Placed {
                                path: child_path,
                                ids,
                                returned,
                            },
                            groups.clone(),
                            location,
                            colour.or(inherited),
                        )
                    }));
                }
                Definition::Part(index) => {
                    let Placed {
                        path,
                        ids,
                        returned,
                    } = placed;
                    let source = Source {
                        definition: Arc::clone(&model.parts[index]),
                        occurrence: OccurrenceRef {
                            root: model.layout.occurrence_id,
                            path: ids.clone(),
                        },
                        assembly_occurrence: returned.map(|(root, skip)| OccurrenceRef {
                            root,
                            path: ids[skip..].to_vec(),
                        }),
                        standalone: ids.len() == 1 && placements[index] == 1,
                    };
                    let part = match &row.bodies {
                        None => model.parts[index].clone(),
                        Some(bodies) => match chosen.get(&(index, bodies)) {
                            Some(part) => Arc::clone(part),
                            None => {
                                let failed = |e: golf::modelling_api::ModelError| {
                                    ShowError::BadDisplay(e.to_string())
                                };
                                let handles = bodies
                                    .iter()
                                    .map(|&body| {
                                        golf::modelling_api::ModellingBody::from_chosen(body)
                                    })
                                    .collect::<Result<Vec<_>, _>>()
                                    .map_err(failed)?;
                                let part = Arc::new(
                                    model.parts[index]
                                        .with_only_bodies(&handles)
                                        .map_err(failed)?,
                                );
                                chosen.insert((index, bodies), Arc::clone(&part));
                                part
                            }
                        },
                    };
                    let options = ShowOptions {
                        name: row.name.clone(),
                        colour,
                        ..Default::default()
                    };
                    let group_path = path[..path.len() - 1].to_vec();
                    run.push(part, options, groups, Some(group_path), None)?;
                    if let Some(shown) = run.shown.last_mut() {
                        shown.location = location;
                        shown.ancestor_colour = inherited;
                        shown.occurrence_path = Some(path);
                        shown.source = Some(source);
                    }
                }
            }
        }
        run.saved_occurrences = false;
        Ok(run)
    }

    /// Marks a part as an output. Without a name it takes the part's own name, else `part`, with
    /// `_2`, `_3` and so on added where an earlier part has it. A part shown twice, or a name given
    /// that an earlier part has, is an error.
    pub fn show(&mut self, part: &Part, options: ShowOptions) -> Result<(), ShowError> {
        if let Some(group) = &options.group
            && (self.diffs.iter().any(|d| &d.name == group)
                || self.clashes.iter().any(|c| &c.name == group))
        {
            return Err(ShowError::GroupNameTaken(group.clone()));
        }
        let groups = options.group.clone().into_iter().collect();
        self.push(Arc::new(part.snapshot()), options, groups, None, None)
    }

    /// Shows the group's parts in their nesting under `name`, or its own name.
    /// On error, no members remain shown.
    pub fn show_group(
        &mut self,
        group: &Group,
        name: Option<String>,
        colour: Option<Colour>,
    ) -> Result<(), ShowError> {
        let before = self.shown.len();
        let top = name.unwrap_or_else(|| group.name.clone());
        if self.diffs.iter().any(|d| d.name == top) || self.clashes.iter().any(|c| c.name == top) {
            return Err(ShowError::GroupNameTaken(top));
        }
        let suffixes = self.next_suffix.clone();
        let shown = self.push_members(group, vec![top], vec![before], colour);
        if shown.is_err() {
            self.shown.truncate(before);
            self.next_suffix = suffixes;
        }
        shown
    }

    fn push_members(
        &mut self,
        group: &Group,
        path: Vec<String>,
        occurrence: Vec<usize>,
        colour: Option<Colour>,
    ) -> Result<(), ShowError> {
        group
            .members
            .iter()
            .enumerate()
            .try_for_each(|(index, member)| match member {
                Member::Shown {
                    part,
                    name,
                    colour: leaf_colour,
                } => self.push(
                    part.clone(),
                    ShowOptions {
                        name: Some(name.clone()),
                        colour: colour.or(*leaf_colour),
                        ..Default::default()
                    },
                    path.clone(),
                    Some(occurrence.clone()),
                    None,
                ),
                Member::Part(part) => self.push(
                    part.clone(),
                    ShowOptions {
                        colour,
                        ..ShowOptions::default()
                    },
                    path.clone(),
                    Some(occurrence.clone()),
                    None,
                ),
                Member::Group(inner) => {
                    let mut inner_path = path.clone();
                    inner_path.push(inner.name.clone());
                    let mut inner_occurrence = occurrence.clone();
                    inner_occurrence.push(index);
                    self.push_members(inner, inner_path, inner_occurrence, colour)
                }
            })
    }

    fn push(
        &mut self,
        part: Arc<Part>,
        options: ShowOptions,
        groups: Vec<String>,
        group_path: Option<Vec<usize>>,
        region: Option<RegionOf>,
    ) -> Result<(), ShowError> {
        let ShowOptions {
            name,
            colour,
            group: _,
            solids,
            sheets,
            style,
        } = options;
        if !self.saved_occurrences
            && let Some(earlier) = self
                .shown
                .iter()
                .find(|s| s.part.part().same_model(part.part()))
        {
            return Err(ShowError::ShownTwice(earlier.name.clone()));
        }
        // What is shown is the part's product: its other owners are not drawn, measured or checked.
        let part = match part.product_part() {
            Ok(view) if std::ptr::eq(view, part.as_ref()) => part,
            Ok(view) => Arc::new(view.snapshot()),
            Err(error) => return Err(ShowError::BadDisplay(error.to_string())),
        };
        let (name, next_suffix) = match name {
            Some(base) if self.saved_occurrences => {
                let base = if base.chars().any(char::is_alphanumeric) {
                    base
                } else {
                    "part".to_owned()
                };
                let (name, suffix) = self.free_name(&base);
                (name, Some((base, suffix)))
            }
            Some(name) => (name, None),
            None => {
                let base = part.name().filter(|n| !n.is_empty()).unwrap_or("part");
                let (name, suffix) = self.free_name(base);
                (name, Some((base.to_owned(), suffix)))
            }
        };
        if !name.chars().any(|c| c.is_alphanumeric()) {
            return Err(ShowError::BadName(name));
        }
        self.name_free(&name)?;
        if style.faint && style.hidden {
            return Err(ShowError::FaintAndHidden(name));
        }
        for id in &style.highlight {
            if id.kind == EntityKind::Vertex {
                return Err(ShowError::VertexHighlight(id.to_string()));
            }
            if !match id.kind {
                EntityKind::Face => part.debug_face_by_record_key(id).is_ok(),
                EntityKind::Edge => part.debug_edge_by_record_key(id).is_ok(),
                _ => false,
            } {
                return Err(ShowError::NoSuchId {
                    part: name,
                    id: id.to_string(),
                });
            }
        }
        if let Some((base, suffix)) = next_suffix {
            self.next_suffix.insert(base, suffix);
        }
        self.transfer_occurrences = Default::default();
        self.shown.push(Shown {
            location: golf::modelling_api::Location::IDENTITY,
            occurrence_path: None,
            part,
            name,
            colour,
            ancestor_colour: None,
            groups,
            group_path,
            expected: crate::report::Expected { solids, sheets },
            region,
            style,
            mesh: Arc::default(),
            bounds: OnceLock::new(),
            source: None,
        });
        Ok(())
    }

    /// Whether a new part may be named `name`: no earlier part or diff has the name, no part has its
    /// file, and its file is not the assembly's.
    fn name_free(&self, name: &str) -> Result<(), ShowError> {
        if self.shown.iter().any(|s| s.name == name)
            || self.diffs.iter().any(|d| d.name == name)
            || self.clashes.iter().any(|c| c.name == name)
        {
            return Err(ShowError::NameTaken(name.to_owned()));
        }
        // A file system may not tell the case of names apart.
        let file = file_name(name);
        if file.eq_ignore_ascii_case("assembly") {
            return Err(ShowError::Assembly);
        }
        match self
            .shown
            .iter()
            .find(|s| s.file_name().eq_ignore_ascii_case(&file))
        {
            Some(other) => Err(ShowError::SameFile(name.to_owned(), other.name.clone())),
            None => Ok(()),
        }
    }

    /// An available name and the next suffix to try for `base`.
    fn free_name(&self, base: &str) -> (String, usize) {
        let mut suffix = self.next_suffix.get(base).copied().unwrap_or(1);
        let mut name = match suffix {
            1 => base.to_owned(),
            n => format!("{base}_{n}"),
        };
        while self.name_free(&name).is_err() {
            suffix += 1;
            name = format!("{base}_{suffix}");
        }
        (name, suffix + 1)
    }

    /// Marks each region of a diff as an output, named `<name>/removed[0]` and so on, in its role's
    /// colour and in a group of `name`. Without a name it is `diff`, `diff_2` and so on. Either
    /// every region is shown or, with an error, none.
    pub fn show_diff(&mut self, diff: &Diff, name: Option<String>) -> Result<(), ShowError> {
        let name = name.unwrap_or_else(|| self.free_diff_name());
        if !name.chars().any(|c| c.is_alphanumeric()) {
            return Err(ShowError::BadName(name));
        }
        if name.contains('/') {
            return Err(ShowError::DiffNameSlash(name));
        }
        if self.diffs.iter().any(|d| d.name == name)
            || self.clashes.iter().any(|c| c.name == name)
            || self.shown.iter().any(|s| s.name == name)
        {
            return Err(ShowError::DiffNameTaken(name));
        }
        if Role::ALL.iter().all(|r| r.regions(diff).is_empty()) {
            return Err(ShowError::EmptyDiff);
        }
        let before = self.shown.len();
        let shown = Role::ALL.into_iter().try_for_each(|role| {
            role.regions(diff)
                .iter()
                .enumerate()
                .try_for_each(|(index, region)| {
                    let region_name = format!("{name}/{}[{index}]", role.name());
                    let part = region.part().map_err(|e| ShowError::Region {
                        region: region_name.clone(),
                        message: e.to_string(),
                    })?;
                    self.push(
                        Arc::new(part.snapshot()),
                        ShowOptions {
                            name: Some(region_name),
                            colour: Some(role.colour()),
                            group: Some(name.clone()),
                            ..ShowOptions::default()
                        },
                        vec![name.clone()],
                        None,
                        Some(RegionOf {
                            diff: name.clone(),
                            role,
                            index,
                        }),
                    )
                })
        });
        if let Err(e) = shown {
            self.shown.truncate(before);
            return Err(e);
        }
        let totals = diff.totals();
        self.diffs.push(ShownDiff {
            name,
            method: diff.method.name(),
            fallback: diff.fallback.clone(),
            same: diff.is_same(),
            summary: diff.summary(),
            added: totals.added,
            removed: totals.removed,
            common: totals.common,
            net: totals.net,
            chord: diff.chord,
            deviation: diff.deviation,
            ignored: diff.ignored,
        });
        Ok(())
    }

    fn free_diff_name(&self) -> String {
        free_name("diff", |name| {
            self.diffs.iter().all(|d| d.name != name)
                && self.clashes.iter().all(|c| c.name != name)
                && self.shown.iter().all(|s| s.name != name)
        })
    }

    pub fn set_display(&mut self, display: Display) -> Result<(), ShowError> {
        Section::parse(&display.section).map_err(|e| ShowError::BadDisplay(e.to_string()))?;
        if display
            .frame_box
            .is_some_and(|b| !b.iter().all(|v| v.is_finite()))
        {
            return Err(ShowError::BadDisplay(
                "frame_box has a number that is not finite".into(),
            ));
        }
        if !display.frame.is_empty() && display.frame_box.is_some() {
            return Err(ShowError::BadDisplay(
                "give frame or frame_box, not both".into(),
            ));
        }
        self.display = display;
        Ok(())
    }

    pub fn display(&self) -> &Display {
        &self.display
    }

    pub fn diffs(&self) -> &[ShownDiff] {
        &self.diffs
    }

    /// Shows clash regions as `<name>[0]` and so on, grouped under `name`, defaulting to `clash`,
    /// `clash_2`, and so on. Shows every region or none on error; lists empty clashes without parts.
    /// Lists thread fits without showing them.
    pub fn show_clash(
        &mut self,
        clash: &Clash,
        name: Option<String>,
        colour: Option<Colour>,
    ) -> Result<(), ShowError> {
        let name = name.unwrap_or_else(|| {
            free_name("clash", |name| {
                self.clashes.iter().all(|c| c.name != name)
                    && self.diffs.iter().all(|d| d.name != name)
                    && self
                        .shown
                        .iter()
                        .all(|s| s.name != name && s.group() != Some(name))
            })
        });
        if !name.chars().any(|c| c.is_alphanumeric()) {
            return Err(ShowError::BadName(name));
        }
        if self.clashes.iter().any(|c| c.name == name)
            || self.diffs.iter().any(|d| d.name == name)
            || self
                .shown
                .iter()
                .any(|s| s.name == name || s.group() == Some(name.as_str()))
        {
            return Err(ShowError::ClashNameTaken(name));
        }
        let before = self.shown.len();
        let shown = clash
            .regions
            .iter()
            .enumerate()
            .try_for_each(|(index, region)| {
                let region_name = format!("{name}[{index}]");
                let part = region.part().map_err(|e| ShowError::Region {
                    region: region_name.clone(),
                    message: e.to_string(),
                })?;
                self.push(
                    Arc::new(part.snapshot()),
                    ShowOptions {
                        name: Some(region_name),
                        colour,
                        ..ShowOptions::default()
                    },
                    vec![name.clone()],
                    None,
                    None,
                )
            });
        if let Err(e) = shown {
            self.shown.truncate(before);
            return Err(e);
        }
        let parts = self.shown[before..]
            .iter()
            .map(|s| s.name.clone())
            .collect();
        self.clashes.push(ShownClash {
            name,
            method: clash.method.name(),
            volume: clash.volume,
            uncertainty: clash.uncertainty,
            parts,
            thread_fits: clash
                .thread_fits
                .iter()
                .map(|fit| ShownThreadFit {
                    threads: fit
                        .threads
                        .map(|thread| thread.stable_entity_id().to_string()),
                    volume: fit.volume,
                })
                .collect(),
        });
        Ok(())
    }

    pub fn clashes(&self) -> &[ShownClash] {
        &self.clashes
    }

    /// The parts a name stands for: a part's own name, a diff's name for all its regions, or
    /// `<diff>/<role>` for its regions of that role. `None` where it names none of these.
    pub fn resolve(&self, name: &str) -> Option<Vec<&Shown>> {
        if let Some(part) = self.shown.iter().find(|s| s.name == name) {
            return Some(vec![part]);
        }
        let (diff, role) = match name.rsplit_once('/') {
            Some((diff, role)) => match Role::ALL.into_iter().find(|r| r.name() == role) {
                Some(role) => (diff, Some(role)),
                None => (name, None),
            },
            None => (name, None),
        };
        if self.diffs.iter().all(|d| d.name != diff) {
            return None;
        }
        Some(
            self.shown
                .iter()
                .filter(|s| {
                    s.region
                        .as_ref()
                        .is_some_and(|r| r.diff == diff && role.is_none_or(|role| r.role == role))
                })
                .collect(),
        )
    }

    pub fn names(&self) -> Vec<String> {
        self.shown.iter().map(|s| s.name.clone()).collect()
    }

    pub fn shown(&self) -> &[Shown] {
        &self.shown
    }

    /// Resolves part and diff names in order, without repeating parts selected more than once.
    pub fn chosen(&self, names: Option<&[String]>) -> Result<Vec<&Shown>, ErrorReply> {
        if self.is_empty() {
            return Err(ErrorReply::new(
                ErrorKind::NoVersion,
                "the session has no parts yet; run a script first",
            ));
        }
        match names {
            None => Ok(self.shown.iter().collect()),
            Some(names) => {
                let mut chosen = Vec::<&Shown>::new();
                for name in names {
                    let found = self.resolve(name).ok_or_else(|| {
                        ErrorReply::new(
                            ErrorKind::NotFound,
                            format!(
                                "no part or diff named {name:?}; the parts are {:?}",
                                self.names()
                            ),
                        )
                    })?;
                    if found.is_empty() {
                        return Err(ErrorReply::new(
                            ErrorKind::NotFound,
                            format!("no parts named {:?} are drawn", [name]),
                        ));
                    }
                    for shown in found {
                        if chosen.iter().all(|c| c.name != shown.name) {
                            chosen.push(shown);
                        }
                    }
                }
                Ok(chosen)
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}
