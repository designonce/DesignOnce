/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! One binding per feature in the active configuration.

mod extrude;
mod finish;
mod geometry;
mod hole;
mod pattern;
mod profile;
mod revolve;
mod walls;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt::Write as _;

use geometry::Face;
use geometry::Vector;
use golf_xt::XtFile;
use golf_xt_extract::Extracted;

use crate::Certainty;
use crate::FeatureTree;
use crate::HoleWizard;
use crate::KeywordFeature;
use crate::KeywordList;
use crate::ParameterKind;
use crate::Record;
use crate::tree;

/// A rough operation sequence for a part, with lengths in millimetres and angles in degrees.
#[derive(Default, Debug)]
pub struct OperationListing {
    /// A key followed by one binding per line. Values carry their source or a TODO.
    pub text: String,
    /// Counts by operation name. Each binding contributes one feature.
    pub counts: BTreeMap<&'static str, OperationCounts>,
}

/// Coverage and independent checks for one kind of operation.
#[derive(Default, Debug)]
pub struct OperationCounts {
    /// Features in the listing.
    pub emitted: usize,
    /// Features with no TODO on this binding. Inputs can have their own TODOs.
    pub complete: usize,
    /// Decoded values that the feature's surviving faces also give.
    pub compared: usize,
    /// Matches at the displayed precision, or geometrically equivalent axes and planes.
    pub agreed: usize,
}

/// The operations of the active configuration, or the first available configuration.
/// Missing XT geometry leaves the decoded arguments intact.
pub fn operation_listing(extracted: &Extracted) -> OperationListing {
    let keywords = crate::keyword_list(extracted);
    let active = extracted.active_configuration().map(|c| c.id);
    let tree = active
        .and_then(|id| tree::read_tree_of(extracted, keywords.as_ref(), id))
        .or_else(|| {
            tree::read_trees(extracted, keywords.as_ref(), active, &mut Vec::new())
                .into_iter()
                .next()
        });
    let Some(tree) = tree else {
        return OperationListing::default();
    };
    // A missing or unreadable partition still leaves the feature tree.
    let file = extracted
        .main_stream()
        .and_then(|s| s.data.as_deref())
        .and_then(|data| XtFile::parse_partial(data).ok());
    let faces = file.as_ref().map(geometry::by_feature).unwrap_or_default();
    list(
        &tree,
        keywords.as_ref(),
        &faces,
        file.is_some(),
        extracted.document_version,
    )
}

impl OperationListing {
    fn add_key(&mut self) {
        if self.counts.is_empty() {
            return;
        }
        let has = |kind: &str| self.counts.contains_key(kind);
        let mut key = String::from(
            "# Lengths in mm, angles in degrees. 3D points and directions use model coordinates.\n",
        );
        if has("sketch") {
            key.push_str(
                "# Sketch (u, v) = origin + u*x + v*y. Positive arc sweep turns from x toward y.\n\
                 # Only profile defines contours. Keep construction and open_lines separate.\n\
                 # trimmed_or_changed shows the final faces projected into the sketch.\n",
            );
        }
        if has("extrude") || has("cut") || has("extrusion") {
            key.push_str(
                "# Extrusions start on the sketch plane plus any start_offset along start_side.\n\
                 # +n follows the sketch normal. Measure depth along dir and depth2 opposite dir.\n\
                 # mid_plane divides the total depth equally about the start plane.\n\
                 # flip_side=true swaps the cut region. Draft angles start from the travel axis.\n\
                 # draft_outward=true widens the profile from the start plane along travel.\n\
                 # limit_travel reaches the target. extent is the surviving span along travel.\n",
            );
        }
        if has("revolve") || has("revolve_cut") {
            key.push_str(
                "# Revolve from the sketch about axis. mid_plane splits the angle equally.\n\
                 # For two_sided, angle and angle2 start at the sketch and turn opposite ways.\n",
            );
        }
        if has("fillet") || has("chamfer") {
            key.push_str(
                "# Save regions() and Boolean results. Select edge_groups before the edit.\n\
                 # shared(part, A, B, count=k) selects edges with one face in part.resolve(A)\n\
                 # and the other in part.resolve(B). k counts distinct support pairs.\n\
                 # For extra matches, check support_surfaces. Apply the groups together.\n",
            );
        }
        if has("chamfer") {
            key.push_str(
                "# Measure chamfer distance from the edge along the reference face and angle from\n\
                 # that face. distance2 runs along the other face. Equal legs use either face.\n\
                 # For unequal legs, reference_sides follows support_pairs in order.\n",
            );
        }
        if has("hole") {
            key.push_str(
                "# For holes, measure from each entry (at) along dir. Only the extra tip\n\
                 # depth starts at the cylinder end. extent is the greatest surviving bore depth.\n\
                 # Use the full drill profile. Tip and countersink angles are included angles.\n\
                 # A 180° tip is flat. Thread each cut separately. Bores can share an axis.\n",
            );
        }
        if has("mirror") {
            key.push_str(
                "# Feature mirrors keep the seeds. Reflect each tool across plane in seed order.\n\
                 # Reuse the drill section, depth and thread at the reflected entries.\n",
            );
        }
        if has("linear_pattern") || has("circular_pattern") {
            key.push_str(
                "# Pattern counts include the seed. Pitch and step separate adjacent instances.\n\
                 # Positive rotation follows the right hand about axis. reverse flips direction.\n",
            );
        }
        if has("draft") {
            key.push_str(
                "# The neutral plane stays fixed. Use signed_angle in Golf. Along pull_dir,\n\
                 # a positive angle leans into the material and a negative angle leans out.\n",
            );
        }
        key.push_str(
            "# F numbers identify final XT faces. Use Golf handles for edits. Surface axes\n\
             # and normals describe geometry. before_normal points out of the material.\n\
             # face_colour sets default RGB (0 to 1). face_colours gives exceptions.\n",
        );
        self.text.insert_str(0, &key);
    }
}

fn number(value: f64) -> String {
    decimal(value, 6)
}

fn decimal(value: f64, places: usize) -> String {
    let s = format!("{value:.places$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn mm(metres: f64) -> String {
    number(metres * 1000.)
}

fn vector(v: Vector, format: fn(f64) -> String) -> String {
    format!("({})", v.map(format).join(", "))
}

#[derive(Default)]
struct Binding {
    args: Vec<String>,
    incomplete: bool,
    compared: usize,
    agreed: usize,
}

impl Binding {
    fn todo(&mut self, key: &str) {
        self.incomplete = true;
        self.args.push(format!("{key}=TODO"));
    }

    /// A decoded value, which the listing leaves unmarked.
    fn decoded(&mut self, key: &str, value: Option<String>) {
        self.mark(key, value, None);
    }

    fn value(&mut self, key: &str, value: Option<String>, source: &str) {
        self.mark(key, value, Some(source));
    }

    fn mark(&mut self, key: &str, value: Option<String>, mark: Option<&str>) {
        match (value, mark) {
            (Some(value), Some(mark)) => self.args.push(format!("{key}={value} [{mark}]")),
            (Some(value), None) => self.args.push(format!("{key}={value}")),
            (None, _) => self.todo(key),
        }
    }

    fn checked(&mut self, key: &str, decoded: Option<String>, observed: Option<String>) {
        match (decoded, observed) {
            (Some(value), Some(face)) => {
                self.compared += 1;
                if value == face {
                    self.agreed += 1;
                    self.decoded(key, Some(value));
                } else {
                    self.value(key, Some(value), &format!("faces suggest {face}"));
                }
            }
            (Some(value), None) => self.decoded(key, Some(value)),
            (None, face) => self.value(key, face, "inferred from faces"),
        }
    }

    fn length(&mut self, key: &str, decoded: Option<f64>, observed: Option<f64>) {
        self.checked(key, decoded.map(mm), observed.map(mm));
    }

    fn angle(&mut self, key: &str, decoded: Option<f64>, observed: Option<f64>) {
        let degrees = |v: f64| number(v.to_degrees());
        self.checked(key, decoded.map(degrees), observed.map(degrees));
    }

    fn inputs(
        &mut self,
        kind: &str,
        f: &Feature<'_>,
        body: Option<String>,
        names: &BTreeMap<usize, String>,
    ) {
        if body.is_some()
            || matches!(
                kind,
                "cut"
                    | "revolve_cut"
                    | "fillet"
                    | "chamfer"
                    | "hole"
                    | "shell"
                    | "mirror"
                    | "linear_pattern"
                    | "circular_pattern"
            )
        {
            self.value("after", body, "inferred from order");
        }
        if !f.profiles.is_empty()
            || matches!(
                kind,
                "extrude" | "cut" | "extrusion" | "revolve" | "revolve_cut"
            )
        {
            let source = (f.record.profile_source == Some(Certainty::Guess)
                && f.profiles == f.record.profile)
                .then_some("inferred from order");
            let refs = f
                .profiles
                .iter()
                .map(|i| names.get(i).cloned())
                .collect::<Option<Vec<String>>>();
            self.mark(
                "sketch",
                refs.filter(|v| !v.is_empty()).map(|v| {
                    if v.len() == 1 {
                        v.join("")
                    } else {
                        format!("[{}]", v.join(", "))
                    }
                }),
                source,
            );
        }
    }

    // XT colours belong to the surviving faces. Where only some of
    // them differ, identify the exceptions by their support geometry.
    fn colours(&mut self, faces: &[Face<'_>]) {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for face in faces {
            if let Some(rgb) = face.colour {
                groups.entry(vector(rgb, number)).or_default().push(face);
            }
        }
        let Some((common, group)) = groups.iter().max_by_key(|(_, group)| group.len()) else {
            return;
        };
        let all = groups.values().map(Vec::len).sum::<usize>() == faces.len();
        let default = all.then_some(common);
        if let Some(rgb) = default {
            self.decoded("face_colour", Some(rgb.clone()));
        }
        if group.len() == faces.len() {
            return;
        }
        let mut overrides = Vec::new();
        for (rgb, members) in &groups {
            if Some(rgb) == default {
                continue;
            }
            for face in members {
                let location = face
                    .surface
                    .map(|s| {
                        let axis = geometry::Axis::surface(s)
                            .map(|a| format!(", {}", a.text()))
                            .unwrap_or_default();
                        format!(", {}{axis}", s.type_name().to_ascii_lowercase())
                    })
                    .unwrap_or_default();
                overrides.push(format!("F{}({rgb}{location})", face.node));
            }
        }
        self.decoded("face_colours", Some(format!("[{}]", overrides.join(", "))));
    }

    fn partial(&mut self, kind: &str, f: &Feature<'_>) {
        match kind {
            "scale" => {
                self.decoded("factor", uniform_scale(&f.bytes()).map(number));
                self.todo("centre");
                self.todo("bodies");
            }
            "other" => {
                self.decoded(
                    "class",
                    f.record.class_name.as_ref().map(|s| format!("{s:?}")),
                );
                self.todo("parameters");
            }
            "import" => self.todo("body"),
            _ => {
                let dimensions = f
                    .children
                    .iter()
                    .filter_map(|r| {
                        let p = r.parameter.as_ref()?;
                        let value = match p.kind {
                            ParameterKind::Length => format!("{} mm", mm(p.value)),
                            ParameterKind::Angle => {
                                format!("{} deg", number(p.value.to_degrees()))
                            }
                            _ => return None,
                        };
                        Some(format!("{:?}={value}", r.name))
                    })
                    .collect::<Vec<_>>();
                if !dimensions.is_empty() {
                    self.decoded("dimensions", Some(format!("[{}]", dimensions.join(", "))));
                }
                self.todo("parameters");
            }
        }
    }

    fn finish(self, listing: &mut OperationListing, name: &str, kind: &'static str, r: &Record) {
        let counts = listing.counts.entry(kind).or_default();
        counts.emitted += 1;
        counts.complete += usize::from(!self.incomplete);
        counts.compared += self.compared;
        counts.agreed += self.agreed;
        let _ = writeln!(
            listing.text,
            "{name} = {kind}({})  # {:?}",
            self.args.join(", "),
            r.name
        );
    }
}

struct Feature<'a> {
    version: Option<u32>,
    profiles: Vec<usize>,
    record: &'a Record,
    hole: Option<&'a HoleWizard>,
    children: &'a [Record],
    keyword: Option<&'a KeywordFeature>,
    faces: &'a [Face<'a>],
}

impl Feature<'_> {
    fn bytes(&self) -> Vec<u8> {
        std::iter::once(self.record)
            .chain(self.children)
            .flat_map(|r| r.raw.iter().copied())
            .collect()
    }

    fn dimension(&self, name: &str, kind: ParameterKind) -> Option<f64> {
        self.children.iter().rev().find_map(|r| {
            let p = r.parameter.as_ref()?;
            (r.name == name && p.value > 0. && (p.kind == kind || p.kind == ParameterKind::Unknown))
                .then_some(p.value)
        })
    }

    fn length(&self, name: &str) -> Option<f64> {
        self.dimension(name, ParameterKind::Length)
    }

    fn angle(&self, name: &str) -> Option<f64> {
        self.dimension(name, ParameterKind::Angle)
    }

    fn kind(&self, keywords: Option<&KeywordList>) -> Option<&'static str> {
        let class = self.record.class_name.as_deref().unwrap_or_default();
        let element = self.keyword.map(|k| k.element.as_str());
        if tree::is_sketch(self.record, keywords) {
            return Some("sketch");
        }
        match class {
            "moOriginProfileFeature_c" => None,
            "moExtrusion_c" | "moBoss_c" | "moBossThin_c" | "moExtruThin_c" => Some("extrude"),
            "moCut_c" | "moCutThin_c" => Some("cut"),
            _ if element == Some("Cut") => Some("cut"),
            "moICE_c" => Some(extrude::kind(self)),
            _ if element == Some("Extrusion") => Some(extrude::kind(self)),
            "moRevolution_c" | "moRevolutionThin_c" => Some("revolve"),
            "moRevCut_c" | "moRevCutThin_c" => Some("revolve_cut"),
            "Fillet_c" | "VarFillet_c" => Some("fillet"),
            "Chamfer_c" => Some("chamfer"),
            "moHoleWzd_c" => Some("hole"),
            _ if element == Some("HoleWizard") => Some("hole"),
            "moCirPattern_c" => Some("circular_pattern"),
            "moLPattern_c" => Some("linear_pattern"),
            "moMirrorPattern_c" | "moMirrorSolid_c" => Some("mirror"),
            _ if self
                .faces
                .iter()
                .any(|face| matches!(face.id.kind, 56 | 59)) =>
            {
                Some("mirror")
            }
            _ if self
                .keyword
                .and_then(|k| k.feature_type.as_deref())
                .is_some_and(|t| {
                    matches!(
                        t,
                        "Mirror"
                            | "Lustro"
                            | "Espelhar"
                            | "Aynalama"
                            | "Simetría"
                            | "Зеркальное отражение"
                    )
                }) =>
            {
                Some("mirror")
            }
            "moShell_c" => Some("shell"),
            "moScale_c" => Some("scale"),
            "moSweep_c" => Some("sweep"),
            "moSweepCut_c" => Some("sweep_cut"),
            "moBlend_c" => Some("loft"),
            "moBlendCut_c" => Some("loft_cut"),
            "moDraft_c" => Some("draft"),
            "moBaseBody_c" | "moMBimport_c" => Some("import"),
            "moNetBlend_c" => Some("boundary"),
            "moOffsetRefSurface_c" => Some("offset_surface"),
            "moThicken_c" => Some("thicken"),
            "moExtruRefSurface_c" => Some("extruded_surface"),
            "moCombineBodies_c" => Some("combine"),
            "moMoveCopyBody_c" => Some("move_copy"),
            _ if !self.faces.is_empty() => Some("other"),
            _ => None,
        }
    }
}

fn collect_features<'a>(
    tree: &'a FeatureTree,
    keywords: Option<&'a KeywordList>,
    faces: &'a BTreeMap<i32, Vec<Face<'a>>>,
    version: Option<u32>,
) -> BTreeMap<usize, (&'static str, Feature<'a>)> {
    let stream = tree.feature_stream();
    let holes = tree
        .hole_wizards
        .iter()
        .map(|h| (h.record, h))
        .collect::<BTreeMap<_, _>>();
    tree.records
        .iter()
        .enumerate()
        .filter_map(|(index, r)| {
            let id = r.id?;
            if r.stream != stream {
                return None;
            }
            let tail = &tree.records[index + 1..];
            let mut profiles = r.profile.clone();
            let keyword = r.keyword.and_then(|i| keywords?.features.get(i));
            let child = tail.first().filter(|s| {
                tree::consumes_sketch(r, keywords)
                    && s.id.is_some()
                    && s.stream == stream
                    && s.offset == r.end
                    && tree::inline_input(r, version)
            });
            let sketch = child.is_some_and(|s| tree::is_sketch(s, keywords));
            let thread =
                child.is_some_and(|s| s.class_name.as_deref() == Some("moCosmeticThread_c"));
            if sketch {
                // A sweep can reference an earlier sketch in the first slot
                // and introduce a second one in the next slot.
                if !r.profile_from_inputs {
                    profiles.clear();
                }
                profiles.push(index + 1);
            }
            let hole = holes.get(&index).copied();
            let len = if let Some(h) = hole {
                let n = tail
                    .iter()
                    .take_while(|s| s.stream == stream && s.offset < h.offset)
                    .count();
                profiles = (index + 1..=index + n)
                    .filter(|&i| {
                        let s = &tree.records[i];
                        s.id.is_some() && tree::is_sketch(s, keywords)
                    })
                    .collect();
                n
            } else if sketch || thread {
                1 + tail[1..]
                    .iter()
                    .take_while(|c| c.owner == Some(index + 1))
                    .count()
            } else {
                tail.iter().take_while(|c| c.owner == Some(index)).count()
            };
            let feature = Feature {
                version,
                profiles,
                record: r,
                hole,
                children: &tail[..len],
                keyword,
                faces: faces.get(&id).map_or(&[][..], Vec::as_slice),
            };
            Some((index, (feature.kind(keywords)?, feature)))
        })
        .collect()
}

fn list(
    tree: &FeatureTree,
    keywords: Option<&KeywordList>,
    faces: &BTreeMap<i32, Vec<Face<'_>>>,
    has_xt: bool,
    version: Option<u32>,
) -> OperationListing {
    let features = collect_features(tree, keywords, faces, version);
    // A Hole Wizard feature writes its sketch children inside its own record.
    // Only sketches can move forward. Body operations stay in stream order.
    let mut consumers = BTreeMap::new();
    for (kind, f) in features.values() {
        if matches!(*kind, "extrude" | "cut" | "extrusion" | "hole")
            && let Some(&i) = f.profiles.first()
        {
            consumers.entry(i).or_insert((*kind, f));
            if f.hole.is_some()
                && let [_, section] = f.profiles.as_slice()
            {
                consumers.entry(*section).or_insert(("section", f));
            }
        }
    }
    let mut seen = BTreeSet::new();
    let order = features
        .iter()
        .flat_map(|(&i, (_, f))| {
            f.profiles
                .iter()
                .copied()
                .filter(|p| features.get(p).is_some_and(|(k, _)| *k == "sketch"))
                .chain(std::iter::once(i))
        })
        .filter(|i| seen.insert(*i));
    let mut listing = OperationListing::default();
    let mut names = BTreeMap::new();
    let mut prior = BTreeMap::new();
    let mut targets = extrude::Targets::default();
    let mut copies = pattern::Sources::default();
    let mut profiles = BTreeMap::new();
    let mut body = None;
    let mut sketches = 0;
    let mut bodies = 0;
    for i in order {
        let (kind, f) = &features[&i];
        let mut op = Binding::default();
        let r = f.record;
        let name = if *kind == "sketch" {
            sketches += 1;
            let consumer = consumers.get(&i).copied();
            let walls = match consumer {
                Some(("extrude" | "cut" | "extrusion", owner)) if owner.profiles.len() == 1 => {
                    Some(owner.faces)
                }
                _ => None,
            };
            profiles.insert(i, profile::sketch(&mut op, f, consumer, walls));
            let name = format!("sk{sketches}");
            names.insert(i, name.clone());
            name
        } else {
            bodies += 1;
            let name = format!("b{bodies}");
            op.inputs(kind, f, body.take(), &names);
            let profile = f.profiles.first().and_then(|p| profiles.get(p));
            let mut drill = None;
            match *kind {
                "extrusion" | "extrude" | "cut" => {
                    extrude::parameters(&mut op, f, kind, profile.and_then(|p| p.frame), &targets)
                }
                "revolve" | "revolve_cut" => revolve::parameters(&mut op, f),
                "fillet" | "chamfer" => finish::parameters(&mut op, f, *kind == "fillet", &prior),
                "mirror" | "linear_pattern" | "circular_pattern" => {
                    copies.parameters(&mut op, f, kind, &name)
                }
                "hole" => {
                    let section = match f.profiles.as_slice() {
                        [_, section] => names.get(section).map(String::as_str),
                        _ => None,
                    };
                    drill = hole::parameters(
                        &mut op,
                        f,
                        profile,
                        &tree.cosmetic_threads,
                        section,
                        &prior,
                    );
                }
                "draft" => finish::draft(&mut op, f, &prior),
                "shell" => copies.shell(&mut op, f),
                _ => op.partial(kind, f),
            }
            op.decoded(
                "faces",
                has_xt.then(|| {
                    format!(
                        "[{}]",
                        f.faces
                            .iter()
                            .map(|face| format!("F{}", face.node))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }),
            );
            op.colours(f.faces);
            targets.remember(f.faces, &name);
            copies.remember(f, bodies, kind, drill);
            // A cut or copy can inherit an earlier cap. The original
            // operation still selects it after Golf resolves the edits.
            for face in f.faces {
                prior
                    .entry(face.node)
                    .or_insert_with(|| finish::Support::new(&name, kind, face, &copies));
            }
            body = Some(name.clone());
            name
        };
        op.finish(&mut listing, &name, kind, r);
    }
    listing.add_key();
    listing
}

// Uniform scaling stores a flag followed by one factor on each axis.
fn uniform_scale(bytes: &[u8]) -> Option<f64> {
    let mut factors = bytes.windows(32).filter_map(|b| {
        if b[..8] != [0, 0, 0, 0, 1, 0, 0, 0] {
            return None;
        }
        let [x, y, z] = geometry::read_vector(b, 8)?;
        (x > 0. && x == y && x == z).then_some(x)
    });
    let x = factors.next()?;
    factors.next().is_none().then_some(x)
}
