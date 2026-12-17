/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use super::Binding;
use super::Feature;
use super::geometry::Axis;
use super::geometry::Face;
use super::geometry::Vector;
use super::geometry::add;
use super::geometry::dot;
use super::geometry::parallel;
use super::geometry::read_vector;
use super::geometry::references;
use super::geometry::scale;
use super::geometry::selections;
use super::geometry::sub;
use super::mm;
use super::number;
use super::profile::Frame;
use super::vector;
use crate::archive::read_cstring;
use crate::archive::u16_at;
use crate::archive::u32_at;
use crate::check::LENGTH_MATCH;

pub(super) fn kind(f: &Feature<'_>) -> &'static str {
    match f.keyword.and_then(|k| k.feature_type.as_deref()) {
        Some(
            "Cut-Extrude"
            | "Cut-Extrude-Thin"
            | "Kes-Ekstrüzyon"
            | "Wytnij-wyciągnięcie"
            | "Вырез-Вытянуть"
            | "Cortar-Extruir"
            | "Corte-extrusão",
        ) => return "cut",
        Some(
            "Boss-Extrude"
            | "Yükseklik-Ekstrüzyon"
            | "Dodanie-wyciągnięcie"
            | "Бобышка-Вытянуть"
            | "Saliente-Extruir"
            | "Ressalto-extrusão",
        ) => return "extrude",
        _ => {}
    }
    // Named::pad actually contains a feature code. The same moICE_c
    // class writes both codes. Thin cuts have their own class.
    let r = f.record;
    let code = r
        .name_offset
        .checked_sub(r.offset)
        .and_then(|i| read_cstring(&r.raw, i))
        .and_then(|(_, end)| u16_at(&r.raw, end + 4));
    match code {
        Some(320) => "extrude",
        Some(458) => "cut",
        _ => "extrusion",
    }
}

fn tag_before(bytes: &[u8], i: usize, class: &[u8]) -> bool {
    let before = &bytes[..i];
    if before.ends_with(class) {
        return before
            .get(..i - class.len())
            .is_some_and(|b| b.ends_with(&[255, 255, 1, 0, class.len() as u8, 0]));
    }
    if i >= 6
        && u16_at(bytes, i - 6) == Some(0x7fff)
        && u32_at(bytes, i - 4).is_some_and(|t| t > 0x8000_0000)
    {
        return true;
    }
    // The high bytes of the feature header's -1.0f32 are also a plausible tag.
    !before.ends_with(&(-1_f32).to_le_bytes())
        && i >= 2
        && matches!(u16_at(bytes, i - 2), Some(0x8001..=0xfffe))
}

#[derive(Debug, PartialEq)]
struct Ends {
    single: bool,
    flip_side: bool,
    reverse: bool,
    first: u32,
    second: u32,
}

impl Ends {
    fn fields(b: &[u8]) -> Option<Self> {
        let flag = |at| match u32_at(b, at)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        if u16_at(b, 12)? != 0 {
            return None;
        }
        let ends = Self {
            single: flag(0)?,
            flip_side: flag(4)?,
            reverse: flag(8)?,
            first: u32_at(b, 14)?,
            second: u32_at(b, 18)?,
        };
        if ends.second > 9 {
            return None;
        }
        let ok = match ends.first {
            0 | 5 | 6 | 7 | 9 => match u16_at(b, 22)? {
                0xffff => b.get(24..28)? == [1, 0, 22, 0],
                0x7fff => u32_at(b, 24)? > 0x8000_0000 && b.get(28..34)? == [0; 6],
                0x8001..=0xfffe => b.get(24..30)? == [0; 6],
                _ => false,
            },
            1 | 2 | 4 => u32_at(b, 22)? == 0 && *b.get(26)? == 1,
            3 => u32_at(b, 22)? == 0 && *b.get(27)? >= 128,
            _ => false,
        };
        ok.then_some(ends)
    }

    fn read(bytes: &[u8]) -> Option<(Self, usize)> {
        // A null direction precedes the flags. Require a unique header
        // and the matching dimension or selection after the conditions.
        let mut found = bytes.windows(2).enumerate().filter_map(|(i, b)| {
            if b != [0, 0] || !tag_before(bytes, i, b"moEndSpec_c") {
                return None;
            }
            Some((Self::fields(&bytes[i + 2..])?, i + 24))
        });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    fn selected(bytes: &[u8], version: u32) -> Option<(Self, usize, Vector)> {
        // A non-null moDirectionSpec_c embeds a plane or a line. Its
        // orientation and options end just before the same flags.
        let mut found = [(true, 67), (false, 10)]
            .into_iter()
            .flat_map(|(plane, skip)| {
                references(bytes, version, plane).filter_map(move |r| {
                    let at = r.end + skip;
                    if u32_at(bytes, at - 4)? != 3 {
                        return None;
                    }
                    Some((Self::fields(bytes.get(at..)?)?, at + 22, r.axis.direction))
                })
            });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }
}

pub(super) fn condition(code: u32) -> Option<&'static str> {
    match code {
        0 => Some("blind"),
        1 => Some("through_all"),
        2 => Some("up_to_next"),
        3 => Some("up_to_vertex"),
        4 => Some("up_to_surface"),
        5 => Some("offset_from_surface"),
        6 => Some("mid_plane"),
        9 => Some("through_all_both"),
        _ => None,
    }
}

#[derive(Debug)]
struct Extent {
    low: f64,
    high: f64,
}

impl Extent {
    // Even a merged cap locates the plane. Never use its merged outline.
    fn cap_station(frame: Frame, faces: &[Face<'_>], entity: i32) -> Option<f64> {
        let mut stations = faces
            .iter()
            .filter(|f| matches!(f.id.kind, 40 | 81) && f.id.entity == entity)
            .filter_map(|f| {
                let s = f.surface?;
                if s.type_name() != "PLANE" || !parallel(s.vector("normal")?, frame.normal) {
                    return None;
                }
                Some(dot(sub(s.vector("pvec")?, frame.origin), frame.normal))
            });
        let first = stations.next()?;
        stations
            .all(|h| (h - first).abs() <= LENGTH_MATCH)
            .then_some(first)
    }

    fn measure(
        frame: Frame,
        faces: &[Face<'_>],
        start: Option<f64>,
        end: Option<f64>,
    ) -> Option<Self> {
        // Prefer both end planes when a merged wall extends beyond an end.
        if let (Some(a), Some(b)) = (start, end)
            && (a - b).abs() > LENGTH_MATCH
        {
            return Some(Self {
                low: a.min(b),
                high: a.max(b),
            });
        }
        let mut heights = faces
            .iter()
            .filter(|f| !f.shared && matches!(f.id.kind, 40 | 74 | 81 | 83))
            .flat_map(Face::points)
            .map(|p| dot(frame.normal, sub(p, frame.origin)))
            .filter(|h| h.is_finite())
            .chain(start)
            .chain(end);
        let first = heights.next()?;
        let (low, high) = heights.fold((first, first), |(lo, hi), h| (lo.min(h), hi.max(h)));
        (low.abs().max(high.abs()) > LENGTH_MATCH).then_some(Self { low, high })
    }

    fn direction(&self, start: f64) -> Option<&'static str> {
        match (
            self.low < start - LENGTH_MATCH,
            self.high > start + LENGTH_MATCH,
        ) {
            (false, true) => Some("+n"),
            (true, false) => Some("-n"),
            (true, true) => Some("both"),
            (false, false) => None,
        }
    }

    // A cut can leave the rim at its start without a planar cap. Only
    // use a unique matching end of the walls, never the known far cap.
    fn start_rim(&self, offset: f64, end: Option<f64>) -> Option<f64> {
        let is_start = |h: f64| {
            (h.abs() - offset).abs() <= LENGTH_MATCH
                && end.is_none_or(|e| (e - h).abs() > LENGTH_MATCH)
        };
        match (is_start(self.low), is_start(self.high)) {
            (true, false) => Some(self.low),
            (false, true) => Some(self.high),
            _ => None,
        }
    }

    fn depth(&self) -> f64 {
        self.high.max(0.) - self.low.min(0.)
    }
}

// On a blind boss the far cap faces along travel. On a cut it faces back
// toward the start. This still locates the start if its rim was consumed.
fn blind_start(frame: Frame, faces: &[Face<'_>], end: f64, depth: f64, cut: bool) -> Option<f64> {
    let mut signs = faces
        .iter()
        .filter(|face| matches!(face.id.kind, 40 | 81) && face.id.entity == 1)
        .filter_map(|face| {
            let plane = Axis::plane(face)?;
            if !parallel(plane.direction, frame.normal) {
                return None;
            }
            let reversed = face.sense? != face.surface?.char("sense")?;
            Some((dot(plane.direction, frame.normal) > 0.) ^ reversed ^ cut)
        });
    let positive = signs.next()?;
    signs
        .all(|s| s == positive)
        .then_some(if positive { end - depth } else { end + depth })
}

fn cap(faces: &[Face<'_>], entity: i32) -> Option<Axis> {
    faces
        .iter()
        .filter(|face| !face.shared && matches!(face.id.kind, 40 | 81) && face.id.entity == entity)
        .find_map(Axis::plane)
}

// SolidWorks stores the Parasolid node_id, not the node's position
// in the partition. Name only unique surviving faces of earlier features.
#[derive(Default)]
pub(super) struct Targets(BTreeMap<i64, Option<Target>>);

struct Target {
    node: u32,
    name: String,
    plane: Option<Axis>,
    surface: Option<String>,
}

enum SurfaceLimit<'a> {
    Face(&'a Target),
    Plane(Axis),
}

impl Targets {
    pub fn remember(&mut self, faces: &[Face<'_>], name: &str) {
        for f in faces {
            if let Some(id) = f.node_id.filter(|&id| id > 0) {
                self.0
                    .entry(id)
                    .and_modify(|v| {
                        // A shared face has one node with multiple owners.
                        // Distinct nodes with the same persistent id are ambiguous.
                        if v.as_ref().is_some_and(|t| t.node != f.node) {
                            *v = None;
                        }
                    })
                    .or_insert_with(|| {
                        Some(Target {
                            node: f.node,
                            name: format!("{name}.F{}", f.node),
                            plane: Axis::plane(f),
                            surface: f.surface_text(),
                        })
                    });
            }
        }
    }

    fn surface(&self, b: &[u8]) -> Option<SurfaceLimit<'_>> {
        if u32_at(b, 32) == Some(0) && b.get(44..47) == Some(&[1, 0, 0]) {
            let id = i64::from(u32_at(b, 40)?);
            let target = self.0.get(&id)?.as_ref()?;
            return Some(SurfaceLimit::Face(target));
        }
        let plane = Axis {
            origin: read_vector(b, 32)?,
            direction: read_vector(b, 56)?,
        };
        if (dot(plane.direction, plane.direction) - 1.).abs() > super::geometry::UNIT_PRECISION {
            return None;
        }
        Some(SurfaceLimit::Plane(plane))
    }
}

struct Limit<'a> {
    start: Option<Axis>,
    selected: Option<Vector>,
    code: u32,
    reference: Option<&'a [u8]>,
    cap: Option<Axis>,
}

impl Limit<'_> {
    fn write(self, op: &mut Binding, targets: &Targets, suffix: &str, offset: Option<f64>) {
        let key = &format!("limit{suffix}");
        if self.code == 3 {
            let point = self
                .reference
                .filter(|b| b.get(24..27) == Some(&[1, 0, 0]))
                .and_then(|b| read_vector(b, 0));
            op.decoded(key, point.map(|p| format!("vertex({})", vector(p, mm))));
            if let (Some(origin), Some(start)) = (point, self.start) {
                self.travel(
                    op,
                    suffix,
                    start,
                    Axis {
                        origin,
                        direction: start.direction,
                    },
                );
            }
            return;
        }
        let target = self.reference.and_then(|b| targets.surface(b));
        let plane = match target {
            Some(SurfaceLimit::Face(face)) => {
                op.decoded(key, Some(face.name.clone()));
                if let Some(surface) = &face.surface {
                    op.value(
                        &format!("limit_surface{suffix}"),
                        Some(surface.clone()),
                        "inferred from faces",
                    );
                }
                face.plane
            }
            Some(SurfaceLimit::Plane(plane)) => {
                op.decoded(key, Some(plane.plane_text()));
                Some(plane)
            }
            None => {
                let cap = self.cap.filter(|_| self.code == 4);
                op.value(key, cap.map(Axis::plane_text), "inferred from faces");
                cap
            }
        };
        if self.code == 4
            && let Some((p, start)) = plane.zip(self.start)
        {
            self.travel(op, suffix, start, p);
        }
        if self.code == 5 {
            let distance = plane
                .zip(self.cap)
                .filter(|(a, b)| parallel(a.direction, b.direction))
                .map(|(a, b)| dot(sub(b.origin, a.origin), a.direction));
            op.length(&format!("offset{suffix}"), offset, distance.map(f64::abs));
            op.value(
                &format!("offset_side{suffix}"),
                distance.filter(|x| x.abs() > LENGTH_MATCH).map(|d| {
                    if d > 0. {
                        "+target_n".into()
                    } else {
                        "-target_n".into()
                    }
                }),
                "inferred from faces",
            );
        }
    }

    fn travel(&self, op: &mut Binding, suffix: &str, start: Axis, target: Axis) {
        let axis = self.selected.unwrap_or(start.direction);
        let cosine = dot(target.direction, axis);
        if cosine.abs() <= super::geometry::UNIT_PRECISION {
            return;
        }
        let distance = dot(sub(target.origin, start.origin), target.direction) / cosine;
        let along = scale(axis, distance.signum());
        let signed = dot(axis, start.direction) * distance;
        let reference = if parallel(target.direction, start.direction) {
            "limit_travel"
        } else {
            // Only this ray has the stated length. The end face must follow the plane.
            "travel_at_origin_only"
        };
        op.value(
            &format!("{reference}{suffix}"),
            Some(format!(
                "travel(from={}, along={}, distance={}, signed_along_sketch_n={})",
                vector(start.origin, mm),
                vector(along, number),
                mm(distance.abs()),
                mm(signed),
            )),
            "inferred from start and limit",
        );
    }
}

// The axial component of the outward normal is the sine of the
// draft. A cut has its material on the opposite side of the wall.
pub(super) fn wall_slope(face: &Face<'_>, axis: Vector, cut: bool) -> Option<f64> {
    if face.shared || !matches!(face.id.kind, 74 | 83) {
        return None;
    }
    let s = face.surface?;
    let sine = match s.type_name() {
        "PLANE" => dot(s.vector("normal")?, axis),
        "CONE" if parallel(s.vector("axis")?, axis) => {
            -s.real("sin_half_angle")? * dot(s.vector("axis")?, axis)
        }
        _ => return None,
    };
    if sine.abs() <= super::geometry::UNIT_PRECISION || sine.abs() >= 1. {
        return None;
    }
    let reverse = (face.sense? != s.char("sense")?) ^ cut;
    Some(libm::asin(if reverse { -sine } else { sine }))
}

fn draft(
    op: &mut Binding,
    f: &Feature<'_>,
    frame: Option<Frame>,
    direction: Option<&str>,
    cut: bool,
    both: bool,
) {
    for (name, key, second) in [("D3", "draft", false), ("D4", "draft2", true)] {
        let Some(angle) = f.angle(name) else { continue };
        let slopes = frame.zip(direction).and_then(|(frame, d)| {
            let axis = if (d == "-n") ^ second {
                scale(frame.normal, -1.)
            } else {
                frame.normal
            };
            let mut slopes = f
                .faces
                .iter()
                .filter(|face| {
                    if !both && d != "both" {
                        return true;
                    }
                    face.points()
                        .any(|p| dot(sub(p, frame.origin), axis) > LENGTH_MATCH)
                })
                .filter_map(|face| wall_slope(face, axis, cut));
            let first = slopes.next()?;
            slopes
                .all(|s| (s - first).abs() <= super::geometry::UNIT_PRECISION)
                .then_some(first)
        });
        op.angle(key, Some(angle), slopes.map(f64::abs));
        op.value(
            &format!("{key}_outward"),
            slopes.map(|a| (a < 0.).to_string()),
            "inferred from faces",
        );
    }
}

pub(super) fn thin(f: &Feature<'_>) -> bool {
    f.length("D5").is_some()
        || f.record
            .class_name
            .as_ref()
            .is_some_and(|s| s.contains("Thin"))
        || f.keyword
            .and_then(|k| k.feature_type.as_deref())
            .is_some_and(|s| s.contains("Thin"))
}

pub(super) fn parameters(
    op: &mut Binding,
    f: &Feature<'_>,
    kind: &str,
    frame: Option<Frame>,
    targets: &Targets,
) {
    let bytes = f.bytes();
    let mut selected = None;
    let header = Ends::read(&bytes).or_else(|| {
        let (ends, pos, axis) = Ends::selected(&bytes, f.version?)?;
        selected = Some(axis);
        Some((ends, pos))
    });
    let ends = header.as_ref().map(|(e, _)| e);
    let cap_station = |i| frame.and_then(|p| Extent::cap_station(p, f.faces, i));
    let (cap0, cap1) = (cap_station(0), cap_station(1));
    let measured = frame.and_then(|frame| Extent::measure(frame, f.faces, cap0, cap1));
    let cut = kind == "cut";
    if kind == "extrusion" {
        op.todo("add_or_cut")
    }
    let first = ends.map(|e| e.first);
    let both = ends.is_some_and(|e| !e.single && e.first != 9);
    let direction = ends.and_then(|e| {
        if matches!(e.first, 6 | 9) {
            Some("both")
        } else if kind == "extrusion" {
            None
        } else if e.reverse ^ cut {
            Some("-n")
        } else {
            Some("+n")
        }
    });
    let depth = f
        .length("D1")
        .or_else(|| f.length("Depth"))
        .or_else(|| f.length("Height"));
    let start = f.length("D19");
    // Cap 0 is the far end of the second direction for a two-sided extrusion.
    let station = start.and_then(|offset| {
        let h = if first == Some(6) {
            (cap0? + cap1?) / 2.
        } else if both {
            if ends?.second != 0 || selected.is_some() {
                return None;
            }
            let depth = f.length("D2")?;
            cap0? + if direction? == "+n" { depth } else { -depth }
        } else if first == Some(9) {
            return None;
        } else {
            cap0.or_else(|| measured.as_ref()?.start_rim(offset, cap1))
                .or_else(|| {
                    if first != Some(0) || selected.is_some() {
                        return None;
                    }
                    blind_start(frame?, f.faces, cap1?, depth?, cut)
                })?
        };
        (h.abs() > LENGTH_MATCH).then_some(h)
    });
    let start_station = match start {
        Some(offset) => station.map(|s| offset.copysign(s)),
        None => Some(0.),
    };
    let observed = measured.as_ref().and_then(|m| {
        let Some(d) = start else {
            return m.direction(0.);
        };
        if let Some(h) = station {
            return m.direction(h);
        }
        // Without a start face, both possible sides must give the same direction.
        m.direction(d).filter(|&dir| m.direction(-d) == Some(dir))
    });
    op.decoded("end", first.and_then(condition).map(str::to_owned));
    if both {
        op.decoded(
            "end2",
            ends.and_then(|e| condition(e.second)).map(str::to_owned),
        );
    }
    if let Some(axis) = selected {
        op.decoded("reference_axis", Some(vector(axis, number)));
        op.decoded("reverse", ends.map(|e| e.reverse.to_string()));
        let dir = frame.zip(observed).and_then(|(frame, d)| {
            let cosine = dot(axis, frame.normal);
            if cosine.abs() <= super::geometry::UNIT_PRECISION || d == "both" {
                return None;
            }
            Some(vector(
                if (cosine < 0.) == (d == "-n") {
                    axis
                } else {
                    scale(axis, -1.)
                },
                number,
            ))
        });
        op.value("dir", dir, "inferred from faces");
    } else {
        op.checked(
            "dir",
            direction.map(str::to_owned),
            observed.filter(|_| !both).map(str::to_owned),
        );
    }
    if cut {
        op.decoded("flip_side", ends.map(|e| e.flip_side.to_string()))
    }
    if let Some(offset) = start {
        op.length("start_offset", Some(offset), station.map(f64::abs));
        op.value(
            "start_side",
            station.map(|s| if s > 0. { "+n".into() } else { "-n".into() }),
            "inferred from faces",
        );
    }
    let span = measured.as_ref().and_then(|m| {
        let d = if start.is_some() {
            m.high - m.low
        } else {
            m.depth()
        };
        if let Some(axis) = selected {
            let cosine = dot(axis, frame?.normal).abs();
            return (cosine > super::geometry::UNIT_PRECISION).then(|| d / cosine);
        }
        (d > LENGTH_MATCH).then_some(d)
    });
    if both {
        let side = |positive: bool| {
            measured
                .as_ref()
                .zip(start_station)
                .map(|(m, h)| if positive { m.high - h } else { h - m.low })
                .filter(|d| *d > LENGTH_MATCH)
        };
        if first == Some(0) {
            op.length("depth", depth, direction.and_then(|d| side(d == "+n")));
        }
        if ends.is_some_and(|e| e.second == 0) {
            op.length(
                "depth2",
                f.length("D2"),
                direction.and_then(|d| side(d == "-n")),
            );
        }
    } else if matches!(first, Some(0 | 6) | None) {
        op.length("depth", depth, span);
    } else if let Some(extent) = span {
        op.length("extent", None, Some(extent));
    }
    if let Some((e, pos)) = header {
        let data = &bytes[pos..];
        let mut refs = f
            .version
            .into_iter()
            .flat_map(|v| selections(data, v))
            .filter_map(|i| data.get(i..));
        let start = frame.zip(start_station).map(|(p, h)| Axis {
            origin: add(p.origin, scale(p.normal, h)),
            direction: p.normal,
        });
        if matches!(e.first, 3..=5) {
            let limit = Limit {
                start,
                selected,
                code: e.first,
                reference: refs.next(),
                cap: cap(f.faces, 1),
            };
            limit.write(op, targets, "", depth);
        }
        if both && matches!(e.second, 3..=5) {
            let limit = Limit {
                start,
                selected,
                code: e.second,
                reference: refs.next(),
                cap: cap(f.faces, 0),
            };
            limit.write(op, targets, "2", f.length("D2"));
        }
    }
    let draft_frame = frame.and_then(|mut frame| {
        if both || direction == Some("both") {
            frame.origin = add(frame.origin, scale(frame.normal, start_station?));
        }
        Some(frame)
    });
    draft(op, f, draft_frame, direction.or(observed), cut, both);
    if thin(f) {
        op.length("wall", f.length("D5").or_else(|| f.length("Width")), None);
        op.todo("wall_side");
    }
}

#[cfg(test)]
mod tests {
    use super::Ends;

    #[test]
    fn two_ends_and_both_flips_survive_a_shifted_class_map() {
        let mut bytes = 0x8234_u16.to_le_bytes().to_vec();
        bytes.extend([0; 2]);
        bytes.extend([0_u32, 1, 1].into_iter().flat_map(u32::to_le_bytes));
        bytes.extend([0; 2]);
        bytes.extend([1_u32, 2, 0, 1].into_iter().flat_map(u32::to_le_bytes));
        assert_eq!(
            Ends::read(&bytes).map(|(e, _)| e),
            Some(Ends {
                single: false,
                flip_side: true,
                reverse: true,
                first: 1,
                second: 2
            })
        );
        bytes.extend_from_within(..);
        assert_eq!(Ends::read(&bytes), None);
    }

    #[test]
    fn wide_archive_tags_delimit_through_all_both() {
        let mut bytes = 0x7fff_u16.to_le_bytes().to_vec();
        bytes.extend(0x8001_4a70_u32.to_le_bytes());
        bytes.extend([0; 16]);
        bytes.extend(9_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(0x7fff_u16.to_le_bytes());
        bytes.extend(0x8001_4a72_u32.to_le_bytes());
        bytes.extend([0; 6]);
        let (ends, at) = Ends::read(&bytes).expect("wide tags");
        assert_eq!((ends.first, ends.second, at), (9, 1, 30));
    }

    #[test]
    fn direction_is_relative_to_the_offset_start_plane() {
        let extent = super::Extent {
            low: 0.,
            high: 0.01,
        };
        assert_eq!(extent.direction(0.01), Some("-n"));
        assert_eq!(extent.direction(0.), Some("+n"));
        assert_eq!(extent.direction(0.005), Some("both"));
        let rim = super::Extent {
            low: 0.01,
            high: 0.01,
        };
        assert_eq!(rim.direction(0.01), None);
    }

    #[test]
    fn a_start_rim_must_be_distinct_from_the_far_cap() {
        let extent = super::Extent {
            low: -0.01,
            high: 0.01,
        };
        assert_eq!(extent.start_rim(0.01, None), None);
        assert_eq!(extent.start_rim(0.01, Some(0.01)), Some(-0.01));
        assert_eq!(extent.start_rim(0.02, None), None);
    }

    #[test]
    fn distance_along_an_oblique_axis_is_not_the_normal_displacement() {
        let start = super::Axis {
            origin: [0., 0., 0.007],
            direction: [0., 0., 1.],
        };
        let limit = super::Limit {
            start: Some(start),
            selected: Some([0.6, 0., 0.8]),
            code: 4,
            reference: None,
            cap: None,
        };
        let mut op = super::Binding::default();
        let mut plane = super::Axis {
            origin: [0., 0., 0.003],
            direction: [0., 0., -1.],
        };
        limit.travel(&mut op, "2", start, plane);
        assert_eq!(
            op.args,
            [concat!(
                "limit_travel2=travel(from=(0, 0, 7), along=(-0.6, 0, -0.8), ",
                "distance=5, signed_along_sketch_n=-4) [inferred from start and limit]"
            )]
        );
        plane.direction = [0.6, 0., 0.8];
        limit.travel(&mut op, "", start, plane);
        assert!(op.args[1].starts_with("travel_at_origin_only=travel("));
    }

    #[test]
    fn surface_selection_uses_the_persistent_id_and_a_unique_earlier_face() {
        let mut targets = super::Targets::default();
        targets.0.insert(
            184,
            Some(super::Target {
                node: 636,
                name: "b1.F636".into(),
                plane: None,
                surface: None,
            }),
        );
        let mut bytes = [0; 47];
        bytes[40..44].copy_from_slice(&184_u32.to_le_bytes());
        bytes[44] = 1;
        let target = targets.surface(&bytes);
        assert!(matches!(target, Some(super::SurfaceLimit::Face(t)) if t.name == "b1.F636"));
        targets.0.insert(184, None);
        assert!(targets.surface(&bytes).is_none());
    }
}
