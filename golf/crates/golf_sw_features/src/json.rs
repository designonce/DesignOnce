/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A JSON writer for [`Document`].

use std::fmt::Write as _;

use crate::AppearanceTarget;
use crate::AttributeValue;
use crate::Certainty;
use crate::CosmeticThread;
use crate::Document;
use crate::EntityAttributes;
use crate::FeatureTree;
use crate::HoleWizard;
use crate::KeywordList;
use crate::ParameterKind;
use crate::Record;
use crate::ThreadEnd;

/// Writes `doc` as one JSON object. Records whose class has no decoder carry
/// their bytes as `raw_hex`.
pub fn to_json(doc: &Document) -> String {
    let mut w = Writer::default();
    w.open('{');
    w.key("document_version");
    w.opt_num(doc.document_version.map(f64::from));
    w.key("release");
    w.opt_num(doc.release.map(f64::from));
    w.key("keywords");
    match &doc.keywords {
        Some(k) => keywords(&mut w, k),
        None => w.raw("null"),
    }
    w.key("trees");
    w.open('[');
    for t in &doc.trees {
        tree(&mut w, t);
    }
    w.close(']');
    w.key("partition");
    match &doc.partition {
        Some(p) => {
            w.open('{');
            w.key("stream");
            w.string(&p.stream);
            w.key("complete");
            w.raw(if p.complete { "true" } else { "false" });
            w.key("faces");
            entities(&mut w, &p.faces);
            w.key("edges");
            entities(&mut w, &p.edges);
            w.key("line_edge_lengths");
            w.open('[');
            p.line_edge_lengths.iter().for_each(|l| w.num(*l));
            w.close(']');
            w.close('}');
        }
        None => w.raw("null"),
    }
    w.key("assembly");
    match &doc.assembly {
        Some(a) => {
            w.open('{');
            w.key("configuration");
            w.opt_string(a.configuration.as_deref());
            w.key("truncated");
            w.raw(if a.truncated { "true" } else { "false" });
            w.key("components");
            w.open('[');
            for c in &a.components {
                w.open('{');
                w.key("name");
                w.string(&c.name);
                w.key("instance");
                w.string(&c.instance);
                w.key("parent");
                w.opt_num(c.parent.map(|p| p as f64));
                w.key("path");
                w.string(&c.path);
                w.key("doc_type");
                w.string(&c.doc_type);
                w.key("configuration_name");
                w.opt_string(c.configuration_name.as_deref());
                w.key("configuration_id");
                w.opt_num(c.configuration_id.map(|v| v as f64));
                for (k, v) in [
                    ("suppressed", c.suppressed),
                    ("hidden", c.hidden),
                    ("virtual", c.virtual_component),
                    ("exclude_from_bom", c.exclude_from_bom),
                ] {
                    w.key(k);
                    w.raw(if v { "true" } else { "false" });
                }
                w.key("transform");
                match &c.transform {
                    Some(t) => {
                        w.open('[');
                        t.iter().for_each(|v| w.num(*v));
                        w.close(']');
                    }
                    None => w.raw("null"),
                }
                w.close('}');
            }
            w.close(']');
            w.close('}');
        }
        None => w.raw("null"),
    }
    w.key("appearances");
    w.open('[');
    for a in &doc.appearances {
        w.open('{');
        w.key("target");
        match a.target {
            AppearanceTarget::Part => w.string("part"),
            AppearanceTarget::Body(identity) => {
                w.string("body");
                w.key("body");
                w.opt_num(identity.map(f64::from));
            }
            AppearanceTarget::Feature { feature_id, stamp } => {
                w.string("feature");
                w.key("feature_id");
                w.num(f64::from(feature_id));
                w.key("stamp");
                w.num(f64::from(stamp));
            }
            AppearanceTarget::Face => w.string("face"),
        }
        w.key("colour");
        w.open('[');
        a.colour.iter().for_each(|&c| w.num(f64::from(c)));
        w.close(']');
        w.close('}');
    }
    w.close(']');
    w.key("issues");
    w.open('[');
    for i in &doc.issues {
        w.open('{');
        w.key("section");
        w.opt_string(i.section.as_deref());
        w.key("message");
        w.string(&i.message);
        w.close('}');
    }
    w.close(']');
    w.close('}');
    w.out
}

fn stream_read(w: &mut Writer, read: &crate::StreamRead) {
    w.open('{');
    w.key("to_end");
    w.opt_bool(Some(read.to_end));
    w.key("stopped_at");
    w.num(read.stopped_at as f64);
    w.key("stopped_class");
    w.opt_string(read.stopped_class.as_deref());
    w.key("error");
    w.opt_string(read.error.as_ref().map(ToString::to_string).as_deref());
    w.key("objects");
    w.num(read.objects as f64);
    w.close('}');
}

fn keywords(w: &mut Writer, k: &KeywordList) {
    w.open('{');
    w.key("id");
    w.opt_string(k.id.as_deref());
    w.key("name");
    w.opt_string(k.name.as_deref());
    w.key("configurations");
    w.open('[');
    for c in &k.configurations {
        w.open('{');
        w.key("id");
        w.opt_num(c.id.map(|v| v as f64));
        w.key("name");
        w.string(&c.name);
        w.key("material");
        w.opt_string(c.material.as_deref());
        w.close('}');
    }
    w.close(']');
    w.key("features");
    w.open('[');
    for f in &k.features {
        w.open('{');
        w.key("element");
        w.string(&f.element);
        w.key("id");
        w.opt_num(f.id.map(|v| v as f64));
        w.key("name");
        w.string(&f.name);
        w.key("type");
        w.opt_string(f.feature_type.as_deref());
        w.key("attributes");
        w.open('{');
        for (n, v) in &f.attributes {
            w.key(n);
            w.string(v);
        }
        w.close('}');
        w.key("dimensions");
        w.open('[');
        for d in &f.dimensions {
            w.open('{');
            w.key("name");
            w.string(&d.name);
            w.key("text");
            w.string(&d.text);
            w.key("value");
            w.opt_num(d.value);
            w.close('}');
        }
        w.close(']');
        if !f.texts.is_empty() {
            w.key("texts");
            w.open('[');
            f.texts.iter().for_each(|t| w.string(t));
            w.close(']');
        }
        w.close('}');
    }
    w.close(']');
    w.close('}');
}

fn tree(w: &mut Writer, t: &FeatureTree) {
    let a = &t.archive;
    w.open('{');
    w.key("configuration");
    w.num(f64::from(t.configuration));
    w.key("active");
    w.raw(if t.active { "true" } else { "false" });
    w.key("archive");
    w.open('{');
    w.key("configuration_section");
    w.opt_string(a.configuration_section.as_deref());
    w.key("features_section");
    w.opt_string(a.features_section.as_deref());
    w.key("configuration_count");
    w.num(f64::from(a.configuration_count));
    w.key("features_first_index");
    w.opt_num(a.features_first_index.map(f64::from));
    w.key("top_level_count");
    w.opt_num(a.top_level_count.map(f64::from));
    w.key("count_confirmed");
    w.opt_bool(a.count_confirmed);
    w.key("name_class");
    w.opt_num(a.name_class.map(f64::from));
    for (k, read) in [
        ("configuration_read", &a.configuration_read),
        ("features_read", &a.features_read),
    ] {
        w.key(k);
        match read {
            Some(read) => stream_read(w, read),
            None => w.raw("null"),
        }
    }
    for (k, v) in [
        ("new_class_tags", a.new_class_tags),
        ("old_class_tags", a.old_class_tags),
        ("pinned_tags", a.pinned_tags),
        ("rejected_candidates", a.rejected_candidates),
        ("xt_blocks", a.xt_blocks),
        ("features_bytes", a.features_bytes),
        ("features_bytes_structured", a.features_bytes_structured),
    ] {
        w.key(k);
        w.num(v as f64);
    }
    w.key("classes");
    w.open('{');
    for (i, n) in &a.classes {
        w.key(&i.to_string());
        w.string(n);
    }
    w.close('}');
    w.close('}');
    w.key("records");
    w.open('[');
    for r in &t.records {
        record(w, r);
    }
    w.close(']');
    w.key("hole_wizards");
    w.open('[');
    for h in &t.hole_wizards {
        hole_wizard(w, h);
    }
    w.close(']');
    w.key("cosmetic_threads");
    w.open('[');
    for c in &t.cosmetic_threads {
        cosmetic_thread(w, c);
    }
    w.close(']');
    w.close('}');
}

fn cosmetic_thread(w: &mut Writer, c: &CosmeticThread) {
    w.open('{');
    let (end, length) = match c.end {
        ThreadEnd::Blind(length) => ("blind", Some(length)),
        ThreadEnd::Through => ("through", None),
        ThreadEnd::UpToNext => ("up_to_next", None),
    };
    for (k, v) in [
        ("record", c.record as f64),
        ("offset", c.offset as f64),
        ("thread_depth", c.thread_depth),
        ("radius", c.radius),
    ] {
        w.key(k);
        w.num(v);
    }
    w.key("end");
    w.string(end);
    w.key("length");
    match length {
        Some(length) => w.num(length),
        None => w.raw("null"),
    }
    w.key("internal");
    w.raw(if c.internal { "true" } else { "false" });
    for (k, v) in [("start", c.start), ("direction", c.direction)] {
        w.key(k);
        w.open('[');
        v.iter().for_each(|x| w.num(*x));
        w.close(']');
    }
    for (k, v) in [
        ("standard", &c.standard),
        ("kind", &c.kind),
        ("size", &c.size),
        ("description", &c.description),
    ] {
        w.key(k);
        w.string(v);
    }
    w.close('}');
}

fn hole_wizard(w: &mut Writer, h: &HoleWizard) {
    w.open('{');
    for (k, v) in [
        ("record", h.record as f64),
        ("offset", h.offset as f64),
        ("hole_type", f64::from(h.hole_type)),
        ("family", f64::from(h.family)),
        ("standard_index", f64::from(h.standard_index)),
    ] {
        w.key(k);
        w.num(v);
    }
    w.key("end_condition");
    w.opt_num(h.end_condition.map(f64::from));
    w.key("dimension_names");
    w.open('[');
    h.dimension_names.iter().for_each(|n| w.string(n));
    w.close(']');
    for (k, v) in [
        ("standard", &h.standard),
        ("fastener", &h.fastener),
        ("size", &h.size),
        ("description", &h.description),
        ("thread", &h.thread),
    ] {
        w.key(k);
        w.string(v);
    }
    w.key("values");
    w.open('[');
    h.values.iter().for_each(|v| w.num(*v));
    w.close(']');
    w.key("designation");
    w.opt_string(h.designation().as_deref());
    w.key("cosmetic_threads");
    w.open('[');
    h.cosmetic_threads.iter().for_each(|&i| w.num(i as f64));
    w.close(']');
    w.close('}');
}

fn certainty(c: Certainty) -> &'static str {
    match c {
        Certainty::Sure => "sure",
        Certainty::Likely => "likely",
        Certainty::Guess => "guess",
    }
}

fn record(w: &mut Writer, r: &Record) {
    w.open('{');
    w.key("stream");
    w.string(match r.stream {
        crate::StreamName::Configuration => "configuration",
        crate::StreamName::ResolvedFeatures => "resolved_features",
    });
    w.key("offset");
    w.num(r.offset as f64);
    w.key("end");
    w.num(r.end as f64);
    w.key("class_index");
    w.num(f64::from(r.class_index));
    w.key("object_index");
    w.num(f64::from(r.object_index));
    w.key("class");
    w.opt_string(r.class_name.as_deref());
    w.key("class_source");
    w.string(match r.class_source {
        crate::ClassSource::NewTag => "new_tag",
        crate::ClassSource::Read => "read",
        crate::ClassSource::Counted => "counted",
        crate::ClassSource::Keywords => "keywords",
        crate::ClassSource::Unknown => "unknown",
    });
    w.key("name");
    w.string(&r.name);
    w.key("id");
    w.opt_num(r.id.map(f64::from));
    w.key("flags");
    w.num(f64::from(r.flags));
    w.key("owner");
    w.opt_num(r.owner.map(|o| o as f64));
    w.key("keyword");
    w.opt_num(r.keyword.map(|o| o as f64));
    if let Some(p) = &r.parameter {
        w.key("parameter");
        w.open('{');
        w.key("kind");
        w.string(match &p.kind {
            ParameterKind::Length => "length",
            ParameterKind::Angle => "angle",
            ParameterKind::Other(n) => n,
            ParameterKind::Unknown => "unknown",
        });
        w.key("value");
        w.num(p.value);
        w.key("offset");
        w.num(p.offset as f64);
        w.key("certainty");
        w.string(certainty(p.certainty));
        w.close('}');
    }
    if let Some(s) = &r.sketch {
        w.key("sketch");
        w.open('{');
        w.key("certainty");
        w.opt_string(s.certainty.map(certainty));
        w.key("points");
        w.open('[');
        for p in &s.points {
            w.open('{');
            w.key("id");
            w.num(f64::from(p.id));
            w.key("flags");
            w.num(f64::from(p.flags));
            w.key("x");
            w.num(p.x);
            w.key("y");
            w.num(p.y);
            w.key("offset");
            w.num(p.offset as f64);
            w.close('}');
        }
        w.close(']');
        w.key("lines");
        w.open('[');
        for l in &s.lines {
            w.open('{');
            w.key("id");
            w.num(f64::from(l.id));
            w.key("start");
            w.num(l.start as f64);
            w.key("end");
            w.num(l.end as f64);
            w.key("construction");
            w.raw(if l.construction { "true" } else { "false" });
            w.key("in_profile");
            w.raw(if l.in_profile { "true" } else { "false" });
            w.key("offset");
            w.num(l.offset as f64);
            w.close('}');
        }
        w.close(']');
        w.key("arcs");
        w.open('[');
        for a in &s.arcs {
            w.open('{');
            w.key("id");
            w.num(f64::from(a.id));
            w.key("start");
            w.num(a.start as f64);
            w.key("end");
            w.num(a.end as f64);
            w.key("center");
            w.num(a.center as f64);
            w.key("sense");
            w.num(f64::from(a.sense));
            w.key("construction");
            w.raw(if a.construction { "true" } else { "false" });
            w.key("in_profile");
            w.raw(if a.in_profile { "true" } else { "false" });
            w.key("offset");
            w.num(a.offset as f64);
            w.close('}');
        }
        w.close(']');
        w.key("other_entity_offsets");
        w.open('[');
        s.other_entities.iter().for_each(|o| w.num(*o as f64));
        w.close(']');
        w.close('}');
    }
    if !r.inputs.is_empty() {
        w.key("inputs");
        w.open('[');
        r.inputs.iter().for_each(|p| w.num(f64::from(*p)));
        w.close(']');
    }
    if !r.profile.is_empty() {
        w.key("profile");
        w.open('[');
        r.profile.iter().for_each(|p| w.num(*p as f64));
        w.close(']');
        w.key("profile_certainty");
        w.opt_string(r.profile_source.map(certainty));
        w.key("profile_from_inputs");
        w.raw(if r.profile_from_inputs {
            "true"
        } else {
            "false"
        });
    }
    if !r.face_refs.is_empty() {
        w.key("face_refs");
        w.open('[');
        for f in &r.face_refs {
            w.open('{');
            w.key("offset");
            w.num(f.offset as f64);
            w.key("class");
            w.opt_string(f.class.as_deref());
            w.key("parts");
            w.open('[');
            for p in &f.parts {
                w.open('[');
                w.num(f64::from(p.feature_id));
                w.num(f64::from(p.stamp));
                w.num(f64::from(p.entity));
                w.close(']');
            }
            w.close(']');
            w.close('}');
        }
        w.close(']');
    }
    if r.parameter.is_none() && r.sketch.is_none() {
        w.key("raw_hex");
        let mut hex = String::with_capacity(r.raw.len() * 2);
        r.raw.iter().for_each(|b| {
            let _ = write!(hex, "{b:02x}");
        });
        w.string(&hex);
    }
    w.close('}');
}

fn entities(w: &mut Writer, list: &[EntityAttributes]) {
    w.open('[');
    for e in list {
        w.open('{');
        w.key("node");
        w.num(f64::from(e.node));
        w.key("node_id");
        w.opt_num(e.node_id.map(|v| v as f64));
        w.key("attributes");
        w.open('{');
        for a in &e.attributes {
            w.key(&a.name);
            w.open('[');
            for v in &a.values {
                match v {
                    AttributeValue::Null => w.raw("null"),
                    AttributeValue::Ints(i) => {
                        w.open('[');
                        i.iter().for_each(|x| w.num(f64::from(*x)));
                        w.close(']');
                    }
                    AttributeValue::Reals(r) => {
                        w.open('[');
                        r.iter().for_each(|x| w.num(*x));
                        w.close(']');
                    }
                    AttributeValue::Text(t) | AttributeValue::Other(t) => w.string(t),
                }
            }
            w.close(']');
        }
        w.close('}');
        w.close('}');
    }
    w.close(']');
}

/// Writes JSON tokens, inserting commas between values.
#[derive(Default)]
struct Writer {
    out: String,
    /// Per open container: whether a value was written in it.
    filled: Vec<bool>,
    after_key: bool,
}

impl Writer {
    fn before_value(&mut self) {
        if self.after_key {
            self.after_key = false;
            return;
        }
        if let Some(f) = self.filled.last_mut() {
            if *f {
                self.out.push(',');
            }
            *f = true;
        }
    }

    fn open(&mut self, c: char) {
        self.before_value();
        self.out.push(c);
        self.filled.push(false);
    }

    fn close(&mut self, c: char) {
        self.filled.pop();
        self.out.push(c);
    }

    fn key(&mut self, k: &str) {
        self.before_value();
        self.quoted(k);
        self.out.push(':');
        self.after_key = true;
    }

    fn raw(&mut self, s: &str) {
        self.before_value();
        self.out.push_str(s);
    }

    fn num(&mut self, v: f64) {
        if v.is_finite() {
            self.raw(&format!("{v}"));
        } else {
            self.raw("null");
        }
    }

    fn opt_num(&mut self, v: Option<f64>) {
        match v {
            Some(v) => self.num(v),
            None => self.raw("null"),
        }
    }

    fn opt_bool(&mut self, v: Option<bool>) {
        self.raw(match v {
            Some(true) => "true",
            Some(false) => "false",
            None => "null",
        });
    }

    fn string(&mut self, s: &str) {
        self.before_value();
        self.quoted(s);
    }

    fn opt_string(&mut self, s: Option<&str>) {
        match s {
            Some(s) => self.string(s),
            None => self.raw("null"),
        }
    }

    fn quoted(&mut self, s: &str) {
        self.out.push('"');
        for c in s.chars() {
            match c {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                c if (c as u32) < 0x20 => {
                    let _ = write!(self.out, "\\u{:04x}", c as u32);
                }
                c => self.out.push(c),
            }
        }
        self.out.push('"');
    }
}
