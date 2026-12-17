/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Checks of the decoded data against the other sources of truth in the file.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use crate::ClassSource;
use crate::Document;
use crate::FeatureTree;
use crate::ParameterKind;
use crate::Record;
use crate::ThreadEnd;

/// Displayed length units and metres-to-unit factors, in the order tried.
const LENGTH_UNITS: [(&str, f64); 5] = [
    ("mm", 1000.0),
    ("in", 1.0 / 0.0254),
    ("cm", 100.0),
    ("m", 1.0),
    ("ft", 1.0 / 0.3048),
];

/// Two sketch line and partition edge lengths agree within this, in metres:
/// both are stored as doubles of the same construction, so far below any
/// modelling resolution.
pub(crate) const LENGTH_MATCH: f64 = 1e-7;

/// Counts from one file that compare its decoded data with the file's other sources. Each
/// `x_matched` and similar field counts among the matching `x`. The tree checked is the active
/// configuration's, else the first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checks {
    /// The SolidWorks release, as [`Document::release`].
    pub release: Option<u32>,
    /// `KeyWords` entries with an id.
    pub keyword_features: usize,
    /// `KeyWords` entries whose id a tree record has.
    pub keyword_features_found: usize,
    /// Records of the feature stream with an id.
    pub tree_features: usize,
    /// Records of the feature stream joined to a `KeyWords` entry.
    pub tree_features_joined: usize,
    /// All records of the tree.
    pub records: usize,
    /// Records with a class name.
    pub records_class_named: usize,
    /// Records whose class name comes from a new-class tag ([`ClassSource::NewTag`]).
    pub records_class_new_tag: usize,
    /// Records whose counted class differs from another record's class with
    /// the same `KeyWords` element and type.
    pub class_type_conflicts: usize,
    /// [`ArchiveInfo::count_confirmed`](crate::ArchiveInfo::count_confirmed) of the tree.
    pub count_confirmed: Option<bool>,
    /// [`ArchiveInfo::pinned_tags`](crate::ArchiveInfo::pinned_tags) of the tree.
    pub pinned_tags: usize,
    /// Numeric `KeyWords` dimensions (not annotation text).
    pub dimensions: usize,
    /// Dimensions whose value a parameter of the same name has, in the record with that
    /// feature's id, as shown in [`length_unit`](Self::length_unit) or degrees.
    pub dimensions_matched: usize,
    /// Dimensions whose value a parameter of the same name has in any record.
    pub dimensions_matched_anywhere: usize,
    /// By the class of the record that owns the dimension: (total, matched).
    pub dimensions_by_class: BTreeMap<String, (usize, usize)>,
    /// The displayed length unit that matched most dimensions: `mm`, `in`, `cm`, `m` or `ft`.
    pub length_unit: Option<&'static str>,
    /// Records of a sketch class (a class whose name contains `ProfileFeature`, but not the
    /// origin's).
    pub sketches: usize,
    /// Sketches with at least one decoded point.
    pub sketches_decoded: usize,
    /// Points of all sketches.
    pub sketch_points: usize,
    /// Lines of all sketches.
    pub sketch_lines: usize,
    /// Profile lines longer than 1e-7 metres, checked against the partition's line edges when it
    /// has any.
    pub sketch_lines_checked: usize,
    /// Checked lines whose length a line edge of the partition has.
    pub sketch_lines_on_edges: usize,
    /// Arcs of the sketches.
    pub sketch_arcs: usize,
    /// Profile arcs with a radius over 1e-7 metres, checked against the partition's circles when
    /// it has any.
    pub sketch_arcs_checked: usize,
    /// Checked arcs whose radius a circle of the partition has.
    pub sketch_arcs_on_circles: usize,
    /// The [`FeatureEntity`](crate::FeatureEntity) parts of all face references.
    pub face_ref_parts: usize,
    /// Face reference parts whose feature id a record has.
    pub face_ref_parts_known_feature: usize,
    /// Features with a profile and face references naming sketch entities.
    pub profiles_checked: usize,
    /// Checked features whose face references name only entities of that profile.
    pub profiles_consistent: usize,
    /// [`profiles_checked`](Self::profiles_checked), for profiles found from the feature's input
    /// pointers.
    pub profiles_from_inputs_checked: usize,
    /// [`profiles_consistent`](Self::profiles_consistent), for profiles found from the
    /// feature's input pointers.
    pub profiles_from_inputs_consistent: usize,
    /// Features with a profile.
    pub profiles: usize,
    /// Features whose profile was found from their input pointers.
    pub profiles_from_inputs: usize,
    /// Faces of the partition with attributes, as in
    /// [`PartitionTopology::faces`](crate::PartitionTopology::faces).
    pub partition_faces: usize,
    /// Partition faces with a `FACE_ID_2001` attribute.
    pub faces_with_face_id: usize,
    /// Faces whose `FACE_ID_2001` names a feature id that a record has.
    pub faces_face_id_known_feature: usize,
    /// Faces whose (feature, stamp, entity) one of the tree's `moFR_c` names.
    pub faces_face_id_in_face_refs: usize,
    /// Bytes of the `ResolvedFeatures` stream.
    pub features_bytes: usize,
    /// [`ArchiveInfo::features_bytes_structured`](crate::ArchiveInfo::features_bytes_structured)
    /// of the tree.
    pub features_bytes_structured: usize,
    /// Records of the feature stream with an id whose class is `moHoleWzd_c` or whose `KeyWords`
    /// element is `HoleWizard`.
    pub hole_wizard_features: usize,
    /// Hole Wizard features whose data block was read ([`FeatureTree::hole_wizards`]).
    pub hole_wizards_read: usize,
    /// Read Hole Wizard features that are tapped holes.
    pub tapped_holes: usize,
    /// Tapped holes whose sketch, among their `KeyWords` `DissectableChildren`, has a dimension
    /// with the block's diameter name.
    pub tap_drills_checked: usize,
    /// Checked tapped holes whose tap drill diameter that dimension shows, in
    /// [`length_unit`](Self::length_unit).
    pub tap_drills_matched: usize,
    /// Cosmetic threads of blind tapped holes whose `KeyWords` entry has a `D1` dimension.
    pub thread_depths_checked: usize,
    /// Checked cosmetic threads whose `D1` is not 0 and shows the hole's thread depth.
    pub thread_depths_matched: usize,
    /// Records of the feature stream with an id whose class is a cosmetic thread class, whose
    /// `KeyWords` element and type are a cosmetic thread's, or whose class is unknown and whose
    /// thread data reads.
    pub cosmetic_thread_features: usize,
    /// Cosmetic thread features whose data was read ([`FeatureTree::cosmetic_threads`]).
    pub cosmetic_threads_read: usize,
    /// Read cosmetic threads outside Hole Wizard features.
    pub standalone_threads: usize,
    /// Read cosmetic threads with a `KeyWords` entry.
    pub cosmetic_thread_ends_checked: usize,
    /// Checked cosmetic threads that are blind exactly when their entry has a length dimension:
    /// one whose text has no `<MOD-DIAM>`.
    pub cosmetic_thread_ends_matched: usize,
    /// Blind read cosmetic threads whose entry has a length dimension.
    pub cosmetic_thread_lengths_checked: usize,
    /// Checked cosmetic threads whose length that dimension shows.
    pub cosmetic_thread_lengths_matched: usize,
    /// Read cosmetic threads whose entry has a diameter dimension: one whose text has
    /// `<MOD-DIAM>`.
    pub cosmetic_thread_diameters_checked: usize,
    /// Checked cosmetic threads whose diameter that dimension shows: the major diameter of a
    /// thread inside a hole, the minor diameter of one on a shaft.
    pub cosmetic_thread_diameters_matched: usize,
    /// Assembly components.
    pub components: usize,
    /// Components with a rigid transform ([`Component::is_rigid`](crate::Component::is_rigid)).
    pub components_rigid: usize,
    /// Suppressed components.
    pub components_suppressed: usize,
}

/// Rotation rows of an assembly transform are unit and orthogonal within this:
/// they are written with about 16 significant digits.
const RIGID_TOLERANCE: f64 = 1e-9;

/// The tree checks read: the active configuration's, else the first.
fn main_tree(doc: &Document) -> Option<&FeatureTree> {
    doc.trees
        .iter()
        .find(|t| t.active)
        .or_else(|| doc.trees.first())
}

/// The checks of one decoded file.
pub fn check(doc: &Document) -> Checks {
    let mut c = Checks {
        release: doc.release,
        ..Checks::default()
    };
    if let Some(a) = &doc.assembly {
        c.components = a.components.len();
        c.components_rigid = a
            .components
            .iter()
            .filter(|x| x.is_rigid(RIGID_TOLERANCE) == Some(true))
            .count();
        c.components_suppressed = a.components.iter().filter(|x| x.suppressed).count();
    }
    let Some(tree) = main_tree(doc) else {
        return c;
    };
    let stream = tree.feature_stream();
    let rf: Vec<usize> = (0..tree.records.len())
        .filter(|&i| tree.records[i].stream == stream)
        .collect();
    c.records = tree.records.len();
    c.records_class_named = tree
        .records
        .iter()
        .filter(|r| r.class_name.is_some())
        .count();
    c.records_class_new_tag = tree
        .records
        .iter()
        .filter(|r| r.class_source == ClassSource::NewTag)
        .count();
    c.tree_features = rf.iter().filter(|&&i| tree.records[i].id.is_some()).count();
    c.tree_features_joined = rf
        .iter()
        .filter(|&&i| tree.records[i].keyword.is_some())
        .count();
    c.count_confirmed = tree.archive.count_confirmed;
    c.pinned_tags = tree.archive.pinned_tags;
    c.features_bytes = tree.archive.features_bytes;
    c.features_bytes_structured = tree.archive.features_bytes_structured;
    if let Some(kw) = &doc.keywords {
        let ids: BTreeSet<i64> = tree
            .records
            .iter()
            .filter_map(|r| r.id.map(i64::from))
            .collect();
        c.keyword_features = kw.features.iter().filter(|f| f.id.is_some()).count();
        c.keyword_features_found = kw
            .features
            .iter()
            .filter(|f| f.id.is_some_and(|id| ids.contains(&id)))
            .count();
        class_conflicts(&mut c, doc, tree);
        dimensions(&mut c, doc, tree);
    }
    holes(&mut c, doc, tree);
    cosmetic_threads(&mut c, doc, tree);
    sketches(&mut c, doc, tree);
    faces(&mut c, doc, tree);
    c
}

fn class_conflicts(c: &mut Checks, doc: &Document, tree: &FeatureTree) {
    let Some(kw) = &doc.keywords else { return };
    let mut by_key: BTreeMap<(String, Option<String>), BTreeSet<&str>> = BTreeMap::new();
    for r in &tree.records {
        let (Some(k), Some(n)) = (r.keyword.and_then(|k| kw.features.get(k)), &r.class_name) else {
            continue;
        };
        by_key
            .entry((k.element.clone(), k.feature_type.clone()))
            .or_default()
            .insert(n);
    }
    c.class_type_conflicts = by_key
        .values()
        .map(|names| names.len().saturating_sub(1))
        .sum();
}

/// Does a stored value, scaled, show as the displayed `value` with `decimals`?
fn shows_as(stored: f64, factor: f64, value: f64, decimals: u32) -> bool {
    let half_step = 0.5 * 10f64.powi(-i32::try_from(decimals).unwrap_or(0));
    (stored * factor - value).abs() <= half_step * (1.0 + 1e-9)
}

/// The Hole Wizard counts, with each tapped hole's tap drill diameter and thread depth compared
/// with the `KeyWords` dimensions of its sketch and cosmetic threads.
fn holes(c: &mut Checks, doc: &Document, tree: &FeatureTree) {
    let stream = tree.feature_stream();
    let keyword = |r: &Record| {
        r.keyword
            .and_then(|k| doc.keywords.as_ref()?.features.get(k))
    };
    c.hole_wizard_features = tree
        .records
        .iter()
        .filter(|r| r.stream == stream && r.id.is_some())
        .filter(|r| {
            r.class_name.as_deref() == Some("moHoleWzd_c")
                || keyword(r).is_some_and(|k| k.element == "HoleWizard")
        })
        .count();
    c.hole_wizards_read = tree.hole_wizards.len();
    let tapped = tree.hole_wizards.iter().filter(|h| h.is_tapped());
    c.tapped_holes = tapped.clone().count();
    let factor = c
        .length_unit
        .and_then(|unit| LENGTH_UNITS.iter().find(|(u, _)| *u == unit))
        .map(|(_, factor)| *factor);
    let (Some(kw), Some(factor)) = (&doc.keywords, factor) else {
        return;
    };
    let by_id = |id: i64| kw.features.iter().find(|f| f.id == Some(id));
    for hole in tapped {
        let children = keyword(&tree.records[hole.record])
            .and_then(|k| {
                k.attributes
                    .iter()
                    .find(|(n, _)| n == "DissectableChildren")
            })
            .map(|(_, v)| {
                v.split(',')
                    .filter_map(|id| id.trim().parse().ok())
                    .collect()
            })
            .unwrap_or_else(Vec::new);
        let diameter = children
            .into_iter()
            .filter_map(by_id)
            .flat_map(|k| &k.dimensions)
            .find(|d| d.name == hole.dimension_names[0]);
        if let (Some(d), Some(value), Some(tap_drill)) =
            (diameter, diameter.and_then(|d| d.value), hole.tap_drill())
        {
            c.tap_drills_checked += 1;
            c.tap_drills_matched += usize::from(shows_as(tap_drill, factor, value, d.decimals));
        }
        let Some(crate::ThreadLength::Blind(depth)) = hole.thread_length() else {
            continue;
        };
        for d in hole
            .cosmetic_threads
            .iter()
            .filter_map(|&i| keyword(&tree.records[i]))
            .filter_map(|k| k.dimensions.iter().find(|d| d.name == "D1"))
        {
            let Some(value) = d.value else { continue };
            c.thread_depths_checked += 1;
            // A `D1` of 0 is shown with no decimals, which any depth under half a unit would show.
            c.thread_depths_matched +=
                usize::from(value != 0. && shows_as(depth, factor, value, d.decimals));
        }
    }
}

/// The cosmetic thread counts, with each thread's end, length and diameter compared with the
/// dimensions of its `KeyWords` entry.
fn cosmetic_threads(c: &mut Checks, doc: &Document, tree: &FeatureTree) {
    let named = crate::threads::cosmetic_thread_records(
        &tree.records,
        tree.feature_stream(),
        doc.keywords.as_ref(),
    );
    c.cosmetic_thread_features = (0..tree.records.len())
        .filter(|&i| named[i] || tree.cosmetic_threads.iter().any(|t| t.record == i))
        .count();
    c.cosmetic_threads_read = tree.cosmetic_threads.len();
    c.standalone_threads = tree
        .cosmetic_threads
        .iter()
        .filter(|t| {
            !tree
                .hole_wizards
                .iter()
                .any(|h| h.cosmetic_threads.contains(&t.record))
        })
        .count();
    let factor = c
        .length_unit
        .and_then(|unit| LENGTH_UNITS.iter().find(|(u, _)| *u == unit))
        .map(|(_, factor)| *factor);
    let (Some(kw), Some(factor)) = (&doc.keywords, factor) else {
        return;
    };
    for thread in &tree.cosmetic_threads {
        let Some(entry) = tree.records[thread.record]
            .keyword
            .and_then(|k| kw.features.get(k))
        else {
            continue;
        };
        let (diameters, lengths): (Vec<_>, Vec<_>) = entry
            .dimensions
            .iter()
            .partition(|d| d.text.contains("<MOD-DIAM>"));
        let blind = match thread.end {
            ThreadEnd::Blind(length) => Some(length),
            ThreadEnd::Through | ThreadEnd::UpToNext => None,
        };
        c.cosmetic_thread_ends_checked += 1;
        c.cosmetic_thread_ends_matched += usize::from(blind.is_some() == !lengths.is_empty());
        if let (Some(length), Some(d)) = (blind, lengths.first())
            && let Some(value) = d.value
        {
            c.cosmetic_thread_lengths_checked += 1;
            c.cosmetic_thread_lengths_matched +=
                usize::from(shows_as(length, factor, value, d.decimals));
        }
        if let Some(d) = diameters.first()
            && let Some(value) = d.value
        {
            let diameter = match thread.internal {
                true => thread.major_diameter(),
                false => thread.minor_diameter(),
            };
            c.cosmetic_thread_diameters_checked += 1;
            c.cosmetic_thread_diameters_matched +=
                usize::from(shows_as(diameter, factor, value, d.decimals));
        }
    }
}

fn dimensions(c: &mut Checks, doc: &Document, tree: &FeatureTree) {
    let Some(kw) = &doc.keywords else { return };
    let by_id: BTreeMap<i64, usize> = tree
        .records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.stream == tree.feature_stream())
        .filter_map(|(i, r)| r.id.map(|id| (i64::from(id), i)))
        .collect();
    // (owner record, name, value, kind)
    let params: Vec<(Option<usize>, &str, f64, &ParameterKind)> = tree
        .records
        .iter()
        .filter_map(|r| {
            r.parameter
                .as_ref()
                .map(|p| (r.owner, r.name.as_str(), p.value, &p.kind))
        })
        .collect();
    let dims: Vec<(Option<usize>, &str, f64, u32)> = kw
        .features
        .iter()
        .filter(|f| f.id.is_some())
        .flat_map(|f| {
            let owner = f.id.and_then(|id| by_id.get(&id).copied());
            f.dimensions
                .iter()
                .filter(|d| !d.name.starts_with("TXD"))
                .filter_map(move |d| d.value.map(|v| (owner, d.name.as_str(), v, d.decimals)))
        })
        .collect();
    let matches = |factor: f64,
                   owner: Option<usize>,
                   name: &str,
                   value: f64,
                   decimals: u32,
                   anywhere: bool| {
        params.iter().any(|(o, n, p, kind)| {
            let degrees = 180.0 / std::f64::consts::PI;
            let shown = match kind {
                ParameterKind::Angle => shows_as(*p, degrees, value, decimals),
                ParameterKind::Length => shows_as(*p, factor, value, decimals),
                _ => {
                    shows_as(*p, factor, value, decimals) || shows_as(*p, degrees, value, decimals)
                }
            };
            *n == name && (anywhere || (owner.is_some() && *o == owner)) && shown
        })
    };
    let best = LENGTH_UNITS
        .iter()
        .map(|&(unit, factor)| {
            let n = dims
                .iter()
                .filter(|(o, n, v, d)| matches(factor, *o, n, *v, *d, false))
                .count();
            (n, unit, factor)
        })
        .fold(
            None,
            |best: Option<(usize, &'static str, f64)>, x| match best {
                Some(b) if b.0 >= x.0 => Some(b),
                _ => Some(x),
            },
        );
    let Some((_, unit, factor)) = best else {
        return;
    };
    c.length_unit = Some(unit);
    c.dimensions = dims.len();
    for &(owner, name, value, decimals) in &dims {
        let hit = matches(factor, owner, name, value, decimals, false);
        let anywhere = hit || matches(factor, owner, name, value, decimals, true);
        c.dimensions_matched += usize::from(hit);
        c.dimensions_matched_anywhere += usize::from(anywhere);
        let class = owner
            .and_then(|o| tree.records.get(o))
            .and_then(|r| r.class_name.clone())
            .unwrap_or_else(|| "(no record)".to_string());
        let e = c.dimensions_by_class.entry(class).or_default();
        e.0 += 1;
        e.1 += usize::from(hit);
    }
}

fn sketches(c: &mut Checks, doc: &Document, tree: &FeatureTree) {
    let edges = doc
        .partition
        .as_ref()
        .map(|p| p.line_edge_lengths.as_slice())
        .unwrap_or_default();
    let radii = doc
        .partition
        .as_ref()
        .map(|p| p.circle_radii.as_slice())
        .unwrap_or_default();
    for r in &tree.records {
        if !r
            .class_name
            .as_deref()
            .is_some_and(|n| n.contains("ProfileFeature") && n != "moOriginProfileFeature_c")
        {
            continue;
        }
        c.sketches += 1;
        let Some(s) = &r.sketch else { continue };
        c.sketches_decoded += usize::from(!s.points.is_empty());
        c.sketch_points += s.points.len();
        c.sketch_lines += s.lines.len();
        c.sketch_arcs += s.arcs.len();
        if !radii.is_empty() {
            for radius in s.arc_radii().into_iter().filter(|r| *r > LENGTH_MATCH) {
                c.sketch_arcs_checked += 1;
                c.sketch_arcs_on_circles +=
                    usize::from(radii.iter().any(|e| (e - radius).abs() <= LENGTH_MATCH));
            }
        }
        if edges.is_empty() {
            continue;
        }
        for length in s.line_lengths().into_iter().filter(|l| *l > LENGTH_MATCH) {
            c.sketch_lines_checked += 1;
            c.sketch_lines_on_edges +=
                usize::from(edges.iter().any(|e| (e - length).abs() <= LENGTH_MATCH));
        }
    }
}

fn faces(c: &mut Checks, doc: &Document, tree: &FeatureTree) {
    let ids: BTreeSet<i32> = tree.records.iter().filter_map(|r| r.id).collect();
    for r in &tree.records {
        for part in r.face_refs.iter().flat_map(|f| f.parts.iter()) {
            c.face_ref_parts += 1;
            c.face_ref_parts_known_feature += usize::from(ids.contains(&part.feature_id));
        }
        let Some(id) = r.id else { continue };
        c.profiles += usize::from(!r.profile.is_empty());
        c.profiles_from_inputs += usize::from(r.profile_from_inputs);
        let profile_ids: BTreeSet<i32> = r
            .profile
            .iter()
            .filter_map(|&p| tree.records.get(p)?.sketch.as_ref())
            .flat_map(|s| {
                s.lines
                    .iter()
                    .map(|l| l.id)
                    .chain(s.points.iter().map(|p| p.id))
            })
            .collect();
        let named: Vec<i32> = r
            .face_refs
            .iter()
            .filter(|f| {
                f.class
                    .as_deref()
                    .is_some_and(|n| n.starts_with("moFromSktEnt"))
            })
            .flat_map(|f| f.parts.iter())
            .filter(|p| p.feature_id == id && p.entity > 0)
            .map(|p| p.entity)
            .collect();
        if profile_ids.is_empty() || named.is_empty() {
            continue;
        }
        let consistent = named.iter().all(|e| profile_ids.contains(e));
        c.profiles_checked += 1;
        c.profiles_consistent += usize::from(consistent);
        if r.profile_from_inputs {
            c.profiles_from_inputs_checked += 1;
            c.profiles_from_inputs_consistent += usize::from(consistent);
        }
    }
    if let Some(p) = &doc.partition {
        c.partition_faces = p.faces.len();
        let parts: BTreeSet<(i32, u32, i32)> = tree
            .records
            .iter()
            .flat_map(|r| r.face_refs.iter().flat_map(|f| f.parts.iter()))
            .map(|p| (p.feature_id, p.stamp, p.entity))
            .collect();
        for f in &p.faces {
            let Some(id) = f.face_id() else { continue };
            c.faces_with_face_id += 1;
            c.faces_face_id_known_feature += usize::from(ids.contains(&id.feature_id));
            c.faces_face_id_in_face_refs +=
                usize::from(parts.contains(&(id.feature_id, id.stamp, id.entity)));
        }
    }
}
