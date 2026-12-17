/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A single Hole Wizard block can describe many drill positions.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use super::Binding;
use super::Feature;
use super::extrude::condition;
use super::finish::Support;
use super::geometry::Axis;
use super::geometry::Face;
use super::geometry::Vector;
use super::geometry::dot;
use super::geometry::parallel;
use super::geometry::scale;
use super::geometry::sub;
use super::mm;
use super::number;
use super::profile::Profile;
use super::vector;
use crate::ThreadLength;
use crate::check::LENGTH_MATCH;

fn positions(points: impl Iterator<Item = Vector>) -> Option<String> {
    let points = points.map(|p| vector(p, mm)).collect::<BTreeSet<_>>();
    (!points.is_empty()).then(|| format!("[{}]", points.into_iter().collect::<Vec<_>>().join(", ")))
}

struct Bore {
    axis: Axis,
    diameter: f64,
    depth: Option<f64>,
    exit: Option<(u32, Axis)>,
}

impl Bore {
    fn read(face: &Face<'_>) -> Option<Self> {
        let s = face.surface?;
        if s.type_name() != "CYLINDER" {
            return None;
        }
        let axis = Axis::surface(s)?;
        // The cylinder's base is in the entry plane, even for the
        // smaller bore below a counterbore. Its axis points outwards.
        let depth = face
            .points()
            .map(|p| dot(sub(axis.origin, p), axis.direction))
            .filter(|&h| h > LENGTH_MATCH)
            .max_by(f64::total_cmp);
        // Only an adjacent plane at the far rim can establish a
        // planar stop. A counterbore also has a plane at the near rim.
        let exit = depth.and_then(|d| {
            face.fins.iter().find_map(|fin| {
                let face = fin.target("other")?.target("loop")?.target("face")?;
                let plane = face.target("surface")?;
                if plane.type_name() != "PLANE" {
                    return None;
                }
                let origin = plane.vector("pvec")?;
                let direction = plane.vector("normal")?;
                let h = dot(sub(axis.origin, origin), axis.direction);
                (parallel(direction, axis.direction) && (h - d).abs() <= LENGTH_MATCH)
                    .then_some((face.index(), Axis { origin, direction }))
            })
        });
        Some(Self {
            axis,
            exit,
            diameter: 2. * s.real("radius")?,
            depth,
        })
    }
}

fn cone(face: &Face<'_>) -> Option<(f64, f64)> {
    let s = face.surface?;
    if s.type_name() != "CONE" {
        return None;
    }
    let angle = libm::atan2(
        s.real("sin_half_angle")?.abs(),
        s.real("cos_half_angle")?.abs(),
    );
    Some((2. * s.real("radius")?, angle * 2.))
}

pub(super) struct Drill {
    at: Vec<Vector>,
    dir: Vector,
}

impl Drill {
    pub fn reflected(&self, plane: Axis) -> Option<String> {
        let reflect = |v, delta| sub(v, scale(plane.direction, 2. * dot(delta, plane.direction)));
        let at = positions(self.at.iter().map(|&p| reflect(p, sub(p, plane.origin))))?;
        let dir = vector(reflect(self.dir, self.dir), number);
        Some(format!("at={at}, dir={dir}"))
    }
}

pub(super) fn parameters(
    op: &mut Binding,
    f: &Feature<'_>,
    profile: Option<&Profile>,
    threads: &[crate::CosmeticThread],
    section: Option<&str>,
    prior: &BTreeMap<u32, Support<'_>>,
) -> Option<Drill> {
    let hole = f.hole;
    let faces = || {
        f.faces
            .iter()
            .filter(|face| !face.shared && face.id.kind == 49)
    };
    let mut bores = faces().filter_map(Bore::read).collect::<Vec<_>>();
    bores.sort_by(|a, b| a.diameter.total_cmp(&b.diameter));
    let drill = bores.first();
    let small = bores
        .iter()
        .take_while(|b| drill.is_some_and(|d| b.diameter - d.diameter < LENGTH_MATCH));
    let at = positions(small.clone().map(|b| b.axis.origin));
    op.checked(
        "at",
        profile.and_then(|p| positions(p.positions.iter().copied())),
        at,
    );
    let dir = drill.map(|b| b.axis.direction).filter(|&d| {
        small
            .clone()
            .all(|b| dot(b.axis.direction, d) > 1. - super::geometry::UNIT_PRECISION)
    });
    op.value(
        "dir",
        dir.map(|d| vector(d.map(|v| -v), number)),
        "inferred from faces",
    );
    let placement = dir.map(|out| Drill {
        at: profile.filter(|p| !p.positions.is_empty()).map_or_else(
            || small.clone().map(|b| b.axis.origin).collect(),
            |p| p.positions.clone(),
        ),
        dir: scale(out, -1.),
    });
    let end = hole.and_then(|h| h.end_condition);
    op.decoded("end", end.and_then(condition).map(str::to_owned));
    let diameter = hole.and_then(|h| f.length(&h.dimension_names[0]).or_else(|| h.tap_drill()));
    op.length("diameter", diameter, drill.map(|d| d.diameter));
    let radius = diameter
        .or_else(|| drill.map(|d| d.diameter))
        .map(|d| d / 2.);
    if let Some(r) = radius {
        op.value("radius", Some(mm(r)), "inferred from diameter");
    }
    let depth = hole.and_then(|h| f.length(&h.dimension_names[1]));
    let extent = small.clone().filter_map(|d| d.depth).max_by(f64::total_cmp);
    if matches!(end, None | Some(0)) {
        op.length("depth_to_cylinder_end", depth, extent);
    } else if let Some(extent) = extent {
        op.length("extent", None, Some(extent));
    }
    if end == Some(4) {
        let limit = drill.and_then(|d| d.exit).map(|(_, p)| p).filter(|p| {
            small.clone().all(|b| {
                b.exit.is_some_and(|(_, q)| {
                    parallel(p.direction, q.direction)
                        && dot(sub(p.origin, q.origin), p.direction).abs() <= LENGTH_MATCH
                })
            })
        });
        if let (Some(plane), Some(drill)) = (limit, &placement) {
            let exits = small
                .clone()
                .filter_map(|b| b.exit)
                .map(|(node, _)| match prior.get(&node) {
                    Some(owner) => format!("{}.F{node}", owner.name),
                    None => format!("F{node}"),
                })
                .collect::<BTreeSet<_>>();
            op.value(
                "exit_faces",
                Some(format!(
                    "[{}]",
                    exits.into_iter().collect::<Vec<_>>().join(", ")
                )),
                "inferred from exit rims",
            );
            let distances = drill
                .at
                .iter()
                .map(|&p| {
                    let travel = dot(sub(plane.origin, p), plane.direction)
                        / dot(drill.dir, plane.direction);
                    format!("{} -> {}", vector(p, mm), mm(travel))
                })
                .collect::<BTreeSet<_>>();
            op.value(
                "travel_from_entry_along_dir",
                Some(format!(
                    "[{}]",
                    distances.into_iter().collect::<Vec<_>>().join(", ")
                )),
                "inferred from exit plane",
            );
        }
        op.value(
            "limit",
            limit.map(Axis::plane_text),
            "inferred from exit rims",
        );
    } else if matches!(end, Some(3 | 5)) {
        op.todo("limit")
    }
    let Some(h) = hole else {
        op.todo("spec");
        return placement;
    };
    if let Some(section) = section
        && end == Some(0)
    {
        op.value(
            "cut_tool",
            Some(format!(
                "revolve({section}.profile, axis=radius_zero, origin=each_at, positive_depth=dir)"
            )),
            "inferred from Hole Wizard",
        );
    }
    if !h.is_simple() {
        op.decoded(
            "spec",
            Some(format!(
                "{:?}",
                format!("{} {} {}", h.standard, h.fastener, h.size)
            )),
        );
    }
    if h.family == 3 {
        op.value(
            "thread_on",
            Some("cylindrical_wall(of=each_cut.tool_faces(), start=entry_rim, along=dir)".into()),
            "inferred from Hole Wizard",
        );
        op.decoded("thread", h.designation().map(|s| format!("{s:?}")));
        op.decoded(
            "thread_depth",
            h.modelled_thread_length(threads).map(|l| match l {
                ThreadLength::Blind(d) => mm(d),
                ThreadLength::Through => "through".into(),
            }),
        );
    }
    if h.family == 1 {
        let second = bores
            .last()
            .filter(|b| drill.is_some_and(|d| b.diameter - d.diameter > LENGTH_MATCH));
        let bore = f
            .length("C'Bore Dia.")
            .or_else(|| f.length("Diamètre du chambrage"));
        let measured = second.map(|b| b.diameter);
        op.length("counterbore_diameter", bore, measured);
        if let Some(d) = bore.or(measured) {
            op.value(
                "bore_radius",
                Some(mm(d / 2.)),
                "inferred from counterbore_diameter",
            );
        }
        op.length(
            "counterbore_depth",
            f.length("C'Bore Depth")
                .or_else(|| f.length("Profondeur du chambrage")),
            second.and_then(|b| b.depth),
        );
    }
    let sink = f.length("Near C'Sink Dia.");
    let cones = || faces().filter_map(|face| Some((face.id.entity, cone(face)?)));
    if h.family == 2 || sink.is_some() {
        let entry = cones().min_by_key(|c| c.0).map(|(_, c)| c);
        op.length("countersink_diameter", sink, entry.map(|c| c.0));
        op.angle(
            "countersink_angle",
            f.angle("Near C'Sink Angle"),
            entry.map(|c| c.1),
        );
    }
    let decoded = f
        .angle("Drill Angle")
        .or_else(|| f.angle("Angle de pointe"));
    // A counterbore can include several conical steps. Only
    // the drill point has an apex, a vertex with no edge.
    let point = faces().find_map(|face| {
        let (_, angle) = cone(face)?;
        face.fins
            .iter()
            .any(|fin| fin.pointer("vertex").is_some() && fin.pointer("edge").is_none())
            .then_some(angle)
    });
    if let Some(angle) = decoded.or(point) {
        op.angle("tip_included_angle", decoded, point);
        if end == Some(0)
            && angle > 0.
            && angle < std::f64::consts::PI
            && let Some(r) = radius
        {
            let tip = r / libm::tan(angle / 2.);
            op.value(
                "tip_depth_beyond_cylinder",
                Some(mm(tip)),
                "inferred from radius and tip_included_angle",
            );
            if let Some(d) = depth.or(extent) {
                op.value(
                    "depth_to_point",
                    Some(mm(d + tip)),
                    "inferred from cylinder depth and tip depth",
                );
            }
        }
    }
    for (name, key) in [("Far", "far"), ("Mid", "mid")] {
        if let Some(d) = f.length(&format!("{name} C'Sink Dia.")) {
            op.length(&format!("{key}_countersink_diameter"), Some(d), None);
            op.angle(
                &format!("{key}_angle"),
                f.angle(&format!("{name} C'Sink Angle")),
                None,
            );
        }
    }
    if !matches!(h.family, 0..=3 | 5) || f.length("Diamètre du fraisage milieu").is_some() {
        op.todo("details")
    }
    placement
}
