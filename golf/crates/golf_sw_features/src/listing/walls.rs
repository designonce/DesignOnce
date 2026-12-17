/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Match a sketch curve to the face swept from its entity id. A later
//! trim can shorten a line or split one wall into several patches.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use super::Binding;
use super::geometry::Face;
use super::geometry::UNIT_PRECISION;
use super::geometry::Vector;
use super::geometry::add;
use super::geometry::cross;
use super::geometry::dot;
use super::geometry::length;
use super::geometry::parallel;
use super::geometry::scale;
use super::geometry::sub;
use super::mm;
use super::profile::Frame;
use crate::Sketch;
use crate::SketchPoint;
use crate::check::LENGTH_MATCH;

fn point(frame: Frame, p: Vector) -> String {
    let v = sub(p, frame.origin);
    format!("({}, {})", mm(dot(v, frame.x)), mm(dot(v, frame.y)))
}

enum Support {
    Plane(Vector, Vector),
    Axis(Vector, Vector),
}

impl Support {
    fn matches(&self, point: Vector, other: Option<Vector>) -> bool {
        match (self, other) {
            (Self::Plane(origin, n), Some(q)) => [point, q]
                .iter()
                .all(|&p| dot(sub(p, *origin), *n).abs() <= LENGTH_MATCH),
            (Self::Axis(origin, n), None) => length(cross(sub(point, *origin), *n)) <= LENGTH_MATCH,
            _ => false,
        }
    }
}

enum Section {
    Line(String, String),
    Circle { center: String, full: bool },
}

struct Wall {
    support: Support,
    value: f64,
    section: Section,
    node: u32,
}

impl Wall {
    fn text(&self) -> String {
        match &self.section {
            Section::Line(a, b) => format!("line({a}, {b})"),
            Section::Circle { center, full } => {
                let kind = if *full { "circle" } else { "circular_wall" };
                format!("{kind}({center}, r={})", mm(self.value))
            }
        }
    }
}

// A missing sketch can still have a closed section. Accept only
// whole circles and simple line loops, with no repeated segments.
fn closed<'a>(sections: impl Iterator<Item = &'a Section>) -> bool {
    let mut segments = BTreeSet::new();
    let mut degree = BTreeMap::new();
    let mut any = false;
    for section in sections {
        any = true;
        match section {
            Section::Circle { full, .. } if !full => return false,
            Section::Circle { .. } => {}
            Section::Line(a, b) => {
                if a == b || !segments.insert((a.min(b), a.max(b))) {
                    return false;
                }
                *degree.entry(a).or_insert(0) += 1;
                *degree.entry(b).or_insert(0) += 1;
            }
        }
    }
    any && degree.values().all(|&d| d == 2)
}

fn project(frame: Frame, face: &Face<'_>) -> Option<Wall> {
    let s = face.surface?;
    let node = face.node;
    match s.type_name() {
        "CYLINDER" if parallel(s.vector("axis")?, frame.normal) => {
            let value = s.real("radius")?;
            let center = point(frame, s.vector("pvec")?);
            // A cylindrical wall alone does not establish a full circle.
            let full = face.fins.iter().any(|fin| {
                let Some(c) = fin.target("edge").and_then(|e| e.target("curve")) else {
                    return false;
                };
                c.type_name() == "CIRCLE"
                    && c.vector("normal")
                        .is_some_and(|n| parallel(n, frame.normal))
                    && c.real("radius")
                        .is_some_and(|r| (r - value).abs() <= LENGTH_MATCH)
                    && fin
                        .target("other")
                        .is_some_and(|other| fin.pointer("vertex") == other.pointer("vertex"))
            });
            Some(Wall {
                support: Support::Axis(s.vector("pvec")?, frame.normal),
                value,
                section: Section::Circle { center, full },
                node,
            })
        }
        "PLANE" => {
            let n = s.vector("normal")?;
            if dot(n, frame.normal).abs() > UNIT_PRECISION {
                return None;
            }
            let tangent = cross(n, frame.normal);
            let mut points = face.points().map(|p| (dot(p, tangent), p));
            let first = points.next()?;
            let ((lo, a), (hi, b)) = points.fold((first, first), |(min, max), p| {
                (
                    if p.0 < min.0 { p } else { min },
                    if p.0 > max.0 { p } else { max },
                )
            });
            let value = hi - lo;
            if value <= LENGTH_MATCH {
                return None;
            }
            let section = Section::Line(point(frame, a), point(frame, b));
            Some(Wall {
                support: Support::Plane(a, n),
                value,
                section,
                node,
            })
        }
        _ => None,
    }
}

pub(super) fn check(op: &mut Binding, frame: Frame, sketch: Option<&Sketch>, faces: &[Face<'_>]) {
    let mut walls = BTreeMap::new();
    let mut missing = false;
    for face in faces.iter().filter(|f| matches!(f.id.kind, 74 | 83)) {
        let Some(wall) = (!face.shared).then(|| project(frame, face)).flatten() else {
            missing = true;
            continue;
        };
        walls
            .entry(face.id.entity)
            .or_insert_with(Vec::new)
            .push(wall);
    }
    if sketch.is_none() {
        let pieces = || walls.values().flatten();
        if !missing
            && walls.values().all(|patches| patches.len() == 1)
            && closed(pieces().map(|w| &w.section))
        {
            let profile = pieces().map(Wall::text).collect::<Vec<_>>().join(", ");
            let ids = pieces()
                .map(|w| format!("F{}", w.node))
                .collect::<Vec<_>>()
                .join(", ");
            op.value(
                "profile",
                Some(format!("[{profile}]")),
                &format!("inferred from faces {ids}"),
            );
            return;
        }
        op.todo("profile");
    }
    let mut differences = Vec::new();
    let mut check = |id, point: Vector, other: Option<Vector>, value: f64| {
        // Old 74 identities can number the contour in a different order.
        // Require geometric support, without using the value being tested.
        let key = {
            let mut candidates = walls
                .iter()
                .filter(|(_, patches)| patches.iter().all(|w| w.support.matches(point, other)))
                .map(|(&i, _)| i);
            let Some(first) = candidates.next() else {
                return;
            };
            if first == id || candidates.clone().next().is_none() {
                first
            } else if candidates.any(|i| i == id) {
                id
            } else {
                return;
            }
        };
        let Some(patches) = walls.remove(&key) else {
            return;
        };
        let Some(wall) = patches.iter().max_by(|a, b| a.value.total_cmp(&b.value)) else {
            return;
        };
        op.compared += 1;
        if mm(wall.value) == mm(value) {
            op.agreed += 1;
        } else {
            differences.push(format!("F{}={}", wall.node, wall.text()));
        }
    };
    if let Some(s) = sketch {
        let model =
            |p: &SketchPoint| add(frame.origin, add(scale(frame.x, p.x), scale(frame.y, p.y)));
        let distance = |a: usize, b: usize| {
            let (p, q) = (s.points.get(a)?, s.points.get(b)?);
            Some((model(p), model(q), libm::hypot(p.x - q.x, p.y - q.y)))
        };
        for l in &s.lines {
            if l.in_profile
                && !l.construction
                && let Some((p, q, d)) = distance(l.start, l.end)
            {
                check(l.id, p, Some(q), d);
            }
        }
        for a in &s.arcs {
            if a.in_profile
                && !a.construction
                && let Some((_, c, d)) = distance(a.start, a.center)
            {
                check(a.id, c, None, d);
            }
        }
    }
    if !differences.is_empty() {
        op.value(
            "trimmed_or_changed",
            Some(format!("[{}]", differences.join(", "))),
            "inferred from faces",
        );
    }
    if op.incomplete && !walls.is_empty() {
        let pieces = walls
            .into_values()
            .flatten()
            .map(|w| format!("F{}={}", w.node, w.text()))
            .collect::<Vec<_>>();
        op.value(
            "surviving_sections",
            Some(format!("[{}]", pieces.join(", "))),
            "inferred from faces",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::Section;
    use super::closed;

    #[test]
    fn a_surviving_wall_chain_must_close_without_retracing_an_edge() {
        let line = |a: &str, b: &str| Section::Line(a.into(), b.into());
        let triangle = [line("a", "b"), line("c", "b"), line("a", "c")];
        assert!(closed(triangle.iter()));
        assert!(!closed(triangle[..2].iter()));
        assert!(!closed([line("a", "b"), line("b", "a")].iter()));
        assert!(!closed(
            [Section::Circle {
                center: "p".into(),
                full: false
            }]
            .iter()
        ));
    }
}
