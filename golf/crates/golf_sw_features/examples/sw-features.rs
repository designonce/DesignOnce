/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Prints the feature tree of SolidWorks parts.
//!
//! ```text
//! sw-features [--json | --summary | --operations | --operation-summary] [--files LIST] FILE...
//! ```
//!
//! The default output is each file's tree. `--json` gives the full document.
//! `--summary` gives one line of checks per file. `--operations` lists the
//! operations of one configuration per file. `--operation-summary` totals
//! those features and checks by type. `--files` reads one path per line.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;

use golf_sw_features::Document;
use golf_sw_features::FeatureTree;
use golf_sw_features::OperationCounts;
use golf_sw_features::StreamName;
use golf_sw_features::StreamRead;
use golf_sw_features::check;
use golf_sw_features::operation_listing;
use golf_sw_features::read;
use golf_sw_features::to_json;

#[derive(PartialEq)]
enum Mode {
    Tree,
    Json,
    Summary,
    Operations,
    OperationSummary,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut mode = Mode::Tree;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--operations") => mode = Mode::Operations,
            Some("--operation-summary") => mode = Mode::OperationSummary,
            Some("--json") => mode = Mode::Json,
            Some("--summary") => mode = Mode::Summary,
            Some("--files") => {
                let list = args.next().ok_or("--files needs a path")?;
                files.extend(
                    std::fs::read_to_string(list)?
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .map(PathBuf::from),
                );
            }
            _ => files.push(PathBuf::from(arg)),
        }
    }
    if files.is_empty() {
        return Err(concat!(
            "usage: sw-features [--json | --summary | --operations | --operation-summary] ",
            "[--files LIST] [FILE...]"
        )
        .into());
    }
    let operations = matches!(mode, Mode::Operations | Mode::OperationSummary);
    let mut failed = false;
    let mut counts = BTreeMap::<_, OperationCounts>::new();
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if operations => {
                failed = true;
                eprintln!("{}: {e}", path.display());
                continue;
            }
            Err(e) => {
                println!("{}\terror={e}", path.display());
                continue;
            }
        };
        if operations {
            let extracted = match golf_xt_extract::extract(&bytes) {
                Ok(e) => e,
                Err(e) => {
                    failed = true;
                    eprintln!("{}: {e}", path.display());
                    continue;
                }
            };
            let listing = operation_listing(&extracted);
            if listing.counts.is_empty() {
                eprintln!("{}: no operations found", path.display());
            }
            if mode == Mode::Operations {
                if files.len() > 1 {
                    println!("# {path:?}");
                }
                print!("{}", listing.text);
            } else {
                for (kind, c) in listing.counts {
                    let total = counts.entry(kind).or_default();
                    total.emitted += c.emitted;
                    total.complete += c.complete;
                    total.compared += c.compared;
                    total.agreed += c.agreed;
                }
            }
            continue;
        }
        let doc = match read(&bytes) {
            Ok(d) => d,
            Err(e) => {
                println!("{}\terror={e}", path.display());
                continue;
            }
        };
        match mode {
            Mode::Operations | Mode::OperationSummary => unreachable!("handled above"),
            Mode::Json => println!("{}", to_json(&doc)),
            Mode::Summary => println!("{}\t{}", path.display(), summary(&doc)),
            Mode::Tree => print_tree(path, &doc),
        }
    }
    if mode == Mode::OperationSummary {
        println!("operation\temitted\tcomplete\tagreed\tcompared");
        let mut ranked = counts.into_iter().collect::<Vec<_>>();
        ranked.sort_by_key(|(_, c)| std::cmp::Reverse(c.emitted));
        for (name, c) in ranked {
            println!(
                "{name}\t{}\t{}\t{}\t{}",
                c.emitted, c.complete, c.agreed, c.compared
            );
        }
    }
    if failed {
        return Err("could not read one or more input files".into());
    }
    Ok(())
}

/// How far the exact reader read a stream: `end`, the class it stopped at (`?` for none), or `-`
/// when it did not read it.
fn stream_read(read: Option<&StreamRead>) -> String {
    match read {
        None => "-".to_string(),
        Some(r) if r.to_end => "end".to_string(),
        Some(r) => r.stopped_class.clone().unwrap_or_else(|| "?".to_string()),
    }
}

fn summary(doc: &Document) -> String {
    let c = check(doc);
    let tree = doc.trees.iter().find(|t| t.active).or(doc.trees.first());
    let mut s = String::new();
    let opt = |v: Option<u32>| v.map_or("-".to_string(), |v| v.to_string());
    let _ = write!(
        s,
        "release={}\tcfg_read={}\trf_read={}\tkw_features={}\tkw_found={}\ttree_features={}\ttree_joined={}\trecords={}\tnamed={}\tnew_tag={}\tconflicts={}\tcount_confirmed={}\tpinned={}\tdims={}\tdims_matched={}\tdims_anywhere={}\tunit={}\tsketches={}\tsketches_decoded={}\tpoints={}\tlines={}\tlines_checked={}\tlines_on_edges={}\tarcs={}\tarcs_checked={}\tarcs_on_circles={}\tfr_parts={}\tfr_known={}\tprofiles_checked={}\tprofiles_consistent={}\tprofiles={}\tprofiles_inputs={}\tprofiles_inputs_checked={}\tprofiles_inputs_consistent={}\tfaces={}\tfaces_face_id={}\tfaces_known={}\tfaces_in_refs={}\trf_bytes={}\trf_structured={}\thole_wizards={}\thole_wizards_read={}\ttapped={}\ttap_drills_checked={}\ttap_drills_matched={}\tthread_depths_checked={}\tthread_depths_matched={}\tcosmetic_threads={}\tcosmetic_threads_read={}\tstandalone_threads={}\tthread_ends_checked={}\tthread_ends_matched={}\tthread_lengths_checked={}\tthread_lengths_matched={}\tthread_diameters_checked={}\tthread_diameters_matched={}\tcomponents={}\tcomponents_rigid={}\tcomponents_suppressed={}\tdims_by_class=",
        opt(c.release),
        stream_read(tree.and_then(|t| t.archive.configuration_read.as_ref())),
        stream_read(tree.and_then(|t| t.archive.features_read.as_ref())),
        c.keyword_features,
        c.keyword_features_found,
        c.tree_features,
        c.tree_features_joined,
        c.records,
        c.records_class_named,
        c.records_class_new_tag,
        c.class_type_conflicts,
        c.count_confirmed
            .map_or("-", |b| if b { "yes" } else { "no" }),
        c.pinned_tags,
        c.dimensions,
        c.dimensions_matched,
        c.dimensions_matched_anywhere,
        c.length_unit.unwrap_or("-"),
        c.sketches,
        c.sketches_decoded,
        c.sketch_points,
        c.sketch_lines,
        c.sketch_lines_checked,
        c.sketch_lines_on_edges,
        c.sketch_arcs,
        c.sketch_arcs_checked,
        c.sketch_arcs_on_circles,
        c.face_ref_parts,
        c.face_ref_parts_known_feature,
        c.profiles_checked,
        c.profiles_consistent,
        c.profiles,
        c.profiles_from_inputs,
        c.profiles_from_inputs_checked,
        c.profiles_from_inputs_consistent,
        c.partition_faces,
        c.faces_with_face_id,
        c.faces_face_id_known_feature,
        c.faces_face_id_in_face_refs,
        c.features_bytes,
        c.features_bytes_structured,
        c.hole_wizard_features,
        c.hole_wizards_read,
        c.tapped_holes,
        c.tap_drills_checked,
        c.tap_drills_matched,
        c.thread_depths_checked,
        c.thread_depths_matched,
        c.cosmetic_thread_features,
        c.cosmetic_threads_read,
        c.standalone_threads,
        c.cosmetic_thread_ends_checked,
        c.cosmetic_thread_ends_matched,
        c.cosmetic_thread_lengths_checked,
        c.cosmetic_thread_lengths_matched,
        c.cosmetic_thread_diameters_checked,
        c.cosmetic_thread_diameters_matched,
        c.components,
        c.components_rigid,
        c.components_suppressed,
    );
    let classes: Vec<String> = c
        .dimensions_by_class
        .iter()
        .map(|(k, (t, m))| format!("{k}:{t}/{m}"))
        .collect();
    s.push_str(&classes.join(","));
    s
}

fn print_tree(path: &std::path::Path, doc: &Document) {
    println!(
        "{}: document version {}, release {}",
        path.display(),
        doc.document_version
            .map_or("?".to_string(), |v| v.to_string()),
        doc.release.map_or("?".to_string(), |v| v.to_string())
    );
    doc.trees.iter().for_each(|t| print_one(doc, t));
    if let Some(a) = &doc.assembly {
        println!(
            "assembly, configuration {}: {} components",
            a.configuration.as_deref().unwrap_or("?"),
            a.components.len()
        );
        for c in &a.components {
            let depth =
                std::iter::successors(c.parent, |p| a.components.get(*p).and_then(|x| x.parent))
                    .count();
            let t = c.transform.map_or(String::new(), |t| {
                format!(" at ({:.6}, {:.6}, {:.6})", t[12], t[13], t[14])
            });
            println!(
                "  {}{} [{}] {}{}{}",
                "  ".repeat(depth),
                c.instance,
                c.configuration_name.as_deref().unwrap_or(""),
                c.path.rsplit(['\\', '/']).next().unwrap_or(&c.path),
                t,
                if c.suppressed { " suppressed" } else { "" }
            );
        }
    }
    for issue in &doc.issues {
        println!(
            "  issue: {} {}",
            issue.section.as_deref().unwrap_or(""),
            issue.message
        );
    }
}

fn print_one(doc: &Document, t: &FeatureTree) {
    let a = &t.archive;
    println!(
        "configuration {}{}: {} records; map count {} (ResolvedFeatures starts at {}, {}); {} new-class, {} old-class, {} pinned tags",
        t.configuration,
        if t.active { " (active)" } else { "" },
        t.records.len(),
        a.configuration_count,
        a.features_first_index
            .map_or("-".to_string(), |v| v.to_string()),
        match a.count_confirmed {
            Some(true) => "count confirmed",
            Some(false) => "count NOT confirmed",
            None => "no check",
        },
        a.new_class_tags,
        a.old_class_tags,
        a.pinned_tags
    );
    for (i, r) in t.records.iter().enumerate() {
        if r.stream != StreamName::ResolvedFeatures {
            continue;
        }
        let kw = r
            .keyword
            .and_then(|k| doc.keywords.as_ref()?.features.get(k))
            .map(|f| {
                format!(
                    " [{} {}]",
                    f.element,
                    f.feature_type.as_deref().unwrap_or("")
                )
            })
            .unwrap_or_default();
        let class = r.class_name.as_deref().unwrap_or("?");
        if let Some(id) = r.id {
            println!("{i:5} {id:6} {:<32} {class}{kw}", r.name);
        } else if let Some(p) = &r.parameter {
            println!(
                "{i:5}        {:<30} {class} = {}",
                format!("  {}", r.name),
                p.value
            );
        } else {
            continue;
        }
        if let Some(s) = &r.sketch {
            println!(
                "               sketch: {} points, {} lines, {} arcs, {} other",
                s.points.len(),
                s.lines.len(),
                s.arcs.len(),
                s.other_entities.len()
            );
            for l in &s.lines {
                let (Some(p), Some(q)) = (s.points.get(l.start), s.points.get(l.end)) else {
                    continue;
                };
                println!(
                    "                 line {} ({:.6}, {:.6}) - ({:.6}, {:.6}){}",
                    l.id,
                    p.x,
                    p.y,
                    q.x,
                    q.y,
                    if l.construction { " construction" } else { "" }
                );
            }
        }
        if let Some(c) = t.cosmetic_threads.iter().find(|c| c.record == i) {
            println!(
                "               thread: {:?} | {} | radius {} | depth {} | {} | {} | {} | {}",
                c.end,
                if c.internal { "internal" } else { "external" },
                c.radius,
                c.thread_depth,
                c.standard,
                c.kind,
                c.size,
                c.description
            );
        }
        if let Some(h) = t.hole_wizards.iter().find(|h| h.record == i) {
            println!(
                "               hole: {} | {} | {} | thread {} | type {} family {} | values {:?}",
                h.standard, h.fastener, h.size, h.thread, h.hole_type, h.family, h.values
            );
        }
        if !r.profile.is_empty() {
            let names: Vec<&str> = r
                .profile
                .iter()
                .filter_map(|&p| t.records.get(p))
                .map(|p| p.name.as_str())
                .collect();
            println!("               profile: {}", names.join(", "));
        }
        for f in &r.face_refs {
            let parts: Vec<String> = f
                .parts
                .iter()
                .map(|p| format!("{}:{}", p.feature_id, p.entity))
                .collect();
            println!(
                "               face {} {}",
                f.class.as_deref().unwrap_or("?"),
                parts.join(" ")
            );
        }
    }
}
