/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Axis;
use golf_core::geometry::Curvature;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::FaceWalls;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::CoaxialGroup;
use crate::FeatureError;
use crate::Skipped;
use crate::Thread;
use crate::neighbor_components;

/// How far apart, in mm, two radii or two positions along an axis may be to count as one.
const RADIUS_TOLERANCE: f64 = 1e-3;

/// The least turn, in radians, of the cylinder faces of one step of a bore: a part of a cylinder
/// opening onto a slot is not drilled.
const BORE_TURN: f64 = 3. * PI / 2.;

/// How many pieces each edge of a plane face is cut into, at whose ends its distances from an axis
/// are taken.
const EDGE_SAMPLES: usize = 16;

/// The shares of a bore's radius off its axis rays are cast from where one along it cannot be
/// counted, as at a cone's tip.
const OFF_AXIS: [f64; 3] = [0., 0.1, 0.2];

/// The least cosine between an axis and a plane's normal for the axis to meet the plane.
const MEETS: f64 = 1e-12;

/// The tolerance the rays along a bore's axis are cast with.
const RAY_TOLERANCE: f64 = 1e-6;

/// A drilled or bored hole: steps of a bore about one axis, from its entry to its far end.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// Through the hole's entry, pointing into it.
    pub axis: Axis,
    /// Which simple kind of hole it is, if any.
    pub kind: HoleKind,
    /// Twice the radius of its narrowest cylinder, in mm.
    pub diameter: f64,
    /// How deep it is along its axis, in mm, to where a cone tip meets the bore rather than to the
    /// tip.
    pub depth: f64,
    /// From the entry.
    pub sections: Vec<HoleSection>,
    /// Whether a ray out of the hole along its axis from its middle meets another face.
    pub entry_occluded: bool,
    /// Whether a ray along its axis from its middle into it meets a face that is not the hole's.
    pub exit_occluded: bool,
}

/// Which simple kind of hole a [`Hole`] is, from the order of its [`HoleSection`]s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleKind {
    /// A cylinder, with at most one other section at each end, neither a floor nor a tip.
    Through,
    /// A cylinder, with at most one section before it, ending at a flat floor.
    BlindFlat,
    /// A cylinder, with at most one section before it, ending at a cone tip.
    BlindCone,
    /// Any other order of sections.
    Complex,
}

/// One step of a hole along its axis.
#[derive(Clone, Debug, PartialEq)]
pub enum HoleSection {
    /// Concave cylinder faces of one radius.
    Cylinder {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm.
        length: f64,
        /// The cylinder's diameter, in mm.
        diameter: f64,
        /// The cylinder faces.
        faces: Vec<FaceKey>,
    },
    /// A concave cone that closes the hole.
    ConeTip {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm.
        length: f64,
        /// The angle, in radians, between opposite sides of the cone: twice its half angle.
        tip_angle: f64,
        /// The cone faces.
        faces: Vec<FaceKey>,
    },
    /// A concave cone from one diameter to another.
    Countersink {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm.
        length: f64,
        /// The angle, in radians, between the cone and its axis.
        half_angle: f64,
        /// The cone's diameter at its narrow end, in mm.
        min_diameter: f64,
        /// The cone's diameter at its wide end, in mm.
        max_diameter: f64,
        /// The cone faces.
        faces: Vec<FaceKey>,
    },
    /// A plane square to the axis across the hole's end.
    FlatBase {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm.
        length: f64,
        /// The base's diameter, in mm: twice the furthest its edges reach from the axis.
        diameter: f64,
        /// The plane faces.
        faces: Vec<FaceKey>,
        /// The round between the base and the cylinder before it, if there is one.
        fillet: Option<Vec<FaceKey>>,
    },
    /// A wider cylinder between two narrower ones, with the planes either side of it.
    Undercut {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm: the length of the undercut's own cylinder.
        length: f64,
        /// The diameter of the wider of the openings in the two planes, in mm.
        min_diameter: f64,
        /// The diameter of the undercut's own cylinder, in mm.
        max_diameter: f64,
        /// The faces of the plane, the cylinder and the plane.
        faces: Vec<FaceKey>,
    },
    /// A wider cylinder at the entry, ending at a plane before the hole goes on narrower.
    Counterbore {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm.
        length: f64,
        /// The wider cylinder's diameter, in mm.
        diameter: f64,
        /// The wider cylinder's faces.
        faces: Vec<FaceKey>,
        /// The round between the cylinder and the base, if there is one.
        fillet: Option<Vec<FaceKey>>,
        /// The plane faces at the counterbore's end.
        base: Vec<FaceKey>,
    },
    /// Steps that match no other section, joined where they follow one another.
    Other {
        /// Distance from the hole's entry along its axis, in mm.
        start: f64,
        /// Extent along the hole's axis, in mm.
        length: f64,
        /// The faces of the steps, in the order they were met.
        faces: Vec<FaceKey>,
    },
}

impl HoleSection {
    /// Distance from the hole's entry along its axis, in mm.
    pub fn start(&self) -> f64 {
        match self {
            Self::Cylinder { start, .. }
            | Self::ConeTip { start, .. }
            | Self::Countersink { start, .. }
            | Self::FlatBase { start, .. }
            | Self::Undercut { start, .. }
            | Self::Counterbore { start, .. }
            | Self::Other { start, .. } => *start,
        }
    }

    /// Extent along the hole's axis, in mm, including tips and countersinks.
    pub fn length(&self) -> f64 {
        match self {
            Self::Cylinder { length, .. }
            | Self::ConeTip { length, .. }
            | Self::Countersink { length, .. }
            | Self::FlatBase { length, .. }
            | Self::Undercut { length, .. }
            | Self::Counterbore { length, .. }
            | Self::Other { length, .. } => *length,
        }
    }

    /// The section's faces. For a flat base, its round's too; for a counterbore, its cylinder's,
    /// then its round's and its base's.
    pub fn faces(&self) -> Vec<FaceKey> {
        match self {
            Self::Cylinder { faces, .. }
            | Self::ConeTip { faces, .. }
            | Self::Countersink { faces, .. }
            | Self::Undercut { faces, .. }
            | Self::Other { faces, .. } => faces.clone(),
            Self::FlatBase { faces, fillet, .. } => faces
                .iter()
                .chain(fillet.iter().flatten())
                .copied()
                .collect(),
            Self::Counterbore {
                faces,
                fillet,
                base,
                ..
            } => faces
                .iter()
                .chain(fillet.iter().flatten())
                .chain(base)
                .copied()
                .collect(),
        }
    }
}

impl Hole {
    /// Every face of the hole, in key order.
    pub fn faces(&self) -> Vec<FaceKey> {
        let mut faces = self
            .sections
            .iter()
            .flat_map(HoleSection::faces)
            .collect::<Vec<_>>();
        faces.sort();
        faces.dedup();
        faces
    }
}

/// What a step of a bore is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Cylinder {
        radius: f64,
    },
    Cone {
        half_angle: f64,
        radii: (f64, f64),
    },
    /// The least and greatest distance of the face from the axis.
    Plane {
        radii: (f64, f64),
    },
    Torus,
    Other,
}

/// Faces of one shape at one place along the axis.
#[derive(Clone, Debug)]
struct Step {
    faces: Vec<FaceKey>,
    shape: Shape,
    /// Its lowest and highest position along the axis's direction.
    span: (f64, f64),
    /// How far round the axis its faces turn together, for cylinders.
    turn: f64,
}

/// The holes of `part` among its coaxial groups, in the order of the groups, then of their bores'
/// lowest points along the axis.
pub(crate) fn holes(
    part: &Part,
    coaxial: &[CoaxialGroup],
    threads: &[Thread],
    skipped: &mut Vec<Skipped>,
) -> Vec<Hole> {
    let threaded = threads
        .iter()
        .flat_map(Thread::faces)
        .collect::<BTreeSet<_>>();
    let walls = FaceWalls::from_prepared(
        part.faces().map(|(key, _)| {
            (
                key,
                part.face(key)
                    .ok()
                    .and_then(|query| query.ray_geometry().ok().flatten()),
            )
        }),
        RAY_TOLERANCE,
    );
    let mut found = Vec::new();
    for group in coaxial {
        if group.faces.iter().all(|f| threaded.contains(f)) {
            continue;
        }
        let faces = group
            .faces
            .iter()
            .filter(|f| !threaded.contains(f))
            .copied()
            .collect::<Vec<_>>();
        match bores(part, &group.axis, &faces, skipped) {
            Ok(bores) => found.extend(
                bores
                    .into_iter()
                    .filter_map(|steps| hole(&walls, &group.axis, steps)),
            ),
            Err((face, error)) => skipped.push(Skipped {
                entity: Entity::Face(face),
                error,
            }),
        }
    }
    found
}

/// The faces about `axis` that may be a bore's, not convex, cut into connected bores, each as its
/// steps in order along the axis's direction.
fn bores(
    part: &Part,
    axis: &Axis,
    faces: &[FaceKey],
    skipped: &mut Vec<Skipped>,
) -> Result<Vec<Vec<Step>>, (FaceKey, FeatureError)> {
    let direction = axis.direction();
    let mut steps = Vec::new();
    for &key in faces {
        let face = part.face_record(key).map_err(|e| (key, e.into()))?;
        let query = part.face(key).map_err(|e| (key, e.into()))?;
        let err = |e: golf_core::geometry::DomainError| (key, FeatureError::from(e));
        if query.curvature().map_err(err)? == Some(Curvature::Convex) {
            continue;
        }
        let Some(span) = query
            .extent_along(golf_spaces::typed::Vector::from_raw(direction))
            .map_err(err)?
        else {
            continue;
        };
        let shape = match face.surface_local().geometry.as_ref() {
            Surface::Cylinder(c) => Shape::Cylinder { radius: c.radius() },
            Surface::Cone(c) => match query.radial_range().map_err(err)? {
                Some(radii) => Shape::Cone {
                    half_angle: c.half_angle(),
                    radii,
                },
                None => Shape::Other,
            },
            Surface::Plane(_) => Shape::Plane {
                radii: plane_radii(part, key, axis)?,
            },
            Surface::Torus(_) => Shape::Torus,
            _ => Shape::Other,
        };
        let turn = query.angular_range().map_err(err)?.unwrap_or(0.);
        steps.push(Step {
            faces: vec![key],
            shape,
            span,
            turn,
        });
    }
    let by_face = steps
        .into_iter()
        .map(|s| (s.faces[0], s))
        .collect::<BTreeMap<_, _>>();
    let mut found = neighbor_components(part, by_face.keys().copied(), skipped)
        .into_iter()
        .map(|bore| {
            let mut parts = bore
                .iter()
                .filter_map(|f| by_face.get(f).cloned())
                .collect::<Vec<_>>();
            parts.sort_by(|a, b| middle(a.span).total_cmp(&middle(b.span)));
            merged(parts)
                .into_iter()
                .filter(|s| !matches!(s.shape, Shape::Cylinder { .. }) || s.turn >= BORE_TURN)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let lowest = |bore: &Vec<Step>| bore.iter().map(|s| s.span.0).fold(f64::INFINITY, f64::min);
    found.sort_by(|a, b| lowest(a).total_cmp(&lowest(b)));
    Ok(found)
}

fn middle((lo, hi): (f64, f64)) -> f64 {
    (lo + hi) / 2.
}

/// The steps, in order along the axis, with neighbouring faces of one shape over one span made one
/// step: a cylinder split into halves is one.
fn merged(parts: Vec<Step>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for part in parts {
        if let Some(last) = out.last_mut()
            && same_shape(&last.shape, &part.shape)
            && (last.span.0 - part.span.0).abs() <= RADIUS_TOLERANCE
            && (last.span.1 - part.span.1).abs() <= RADIUS_TOLERANCE
        {
            last.faces.extend(part.faces);
            last.faces.sort();
            last.turn += part.turn;
            continue;
        }
        out.push(part);
    }
    out
}

fn same_shape(a: &Shape, b: &Shape) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= RADIUS_TOLERANCE;
    match (a, b) {
        (Shape::Cylinder { radius: ra }, Shape::Cylinder { radius: rb }) => near(*ra, *rb),
        (
            Shape::Cone {
                half_angle: ha,
                radii: (la, ua),
            },
            Shape::Cone {
                half_angle: hb,
                radii: (lb, ub),
            },
        ) => near(*ha, *hb) && near(*la, *lb) && near(*ua, *ub),
        (Shape::Plane { radii: (la, ua) }, Shape::Plane { radii: (lb, ub) }) => {
            near(*la, *lb) && near(*ua, *ub)
        }
        (Shape::Torus, Shape::Torus) => true,
        _ => false,
    }
}

/// The least and greatest distance from `axis` of a plane face square to it: none where the axis
/// passes through the face, and otherwise the least of points along its edges; the greatest of
/// points along its edges.
fn plane_radii(
    part: &Part,
    key: FaceKey,
    axis: &Axis,
) -> Result<(f64, f64), (FaceKey, FeatureError)> {
    let err = |e: FeatureError| (key, e);
    let face = part.face(key).map_err(|e| (key, e.into()))?;
    let edges = face.neighbors_by_edge().map_err(|e| err(e.into()))?;
    let mut least = f64::INFINITY;
    let mut most: f64 = 0.;
    for (edge, _) in edges {
        let edge = part.edge(edge).map_err(|e| err(e.into()))?;
        let curve = edge.curve().map_err(|e| err(e.into()))?;
        let (lo, hi) = edge.range();
        for k in 0..=EDGE_SAMPLES {
            let u = lo.0 + (hi.0 - lo.0) * k as f64 / EDGE_SAMPLES as f64;
            let r = axis.distance_to(curve.point(Umm(u)));
            least = least.min(r);
            most = most.max(r);
        }
    }
    // Where the axis meets the face's plane.
    let crossing = face
        .plane_frame()
        .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))
        .map_err(|e| err(e.into()))?
        .and_then(|frame| {
            let along = axis.direction().dot(frame.z_dir);
            (along.abs() > MEETS).then(|| {
                let t = (frame.origin - axis.origin()).dot(frame.z_dir) / along;
                axis.origin() + axis.direction() * t
            })
        });
    if let Some(p) = crossing
        && face
            .strictly_holds(golf_spaces::typed::Point::from_raw(p))
            .map_err(|e| err(e.into()))?
    {
        least = 0.;
    }
    Ok((least, most))
}

/// The hole the steps of one bore make, where it has a cylinder.
fn hole(walls: &FaceWalls<'_>, axis: &Axis, mut steps: Vec<Step>) -> Option<Hole> {
    let radius = steps
        .iter()
        .filter_map(|s| match s.shape {
            Shape::Cylinder { radius } => Some(radius),
            _ => None,
        })
        .reduce(f64::min)?;
    let direction = axis.direction();
    let lo = steps.iter().map(|s| s.span.0).reduce(f64::min)?;
    let hi = steps.iter().map(|s| s.span.1).reduce(f64::max)?;
    let at = |t: f64| axis.origin() + direction * (t - axis.origin().dot(direction));
    let faces = steps
        .iter()
        .flat_map(|s| s.faces.iter().copied())
        .collect::<BTreeSet<_>>();
    let mid = at(middle((lo, hi)));
    let [up, down] = [direction, -direction].map(|d| cast(walls, mid, d, radius, &faces));
    // The entry is the end a ray leaves by, or whose ray meets only other faces; where the rays
    // do not decide, the wider end, as a countersink or counterbore is.
    let flip = match up == down {
        false => (up.0 && !down.0) || (up.1 && !down.1),
        true => width(&steps, radius, true) > width(&steps, radius, false) + RADIUS_TOLERANCE,
    };
    let (into, entry, exit) = match flip {
        true => (direction, down, up),
        false => {
            steps.reverse();
            (-direction, up, down)
        }
    };
    // Planes at either end that do not reach inside the narrowest cylinder are around the hole.
    let around =
        |s: &Step| matches!(s.shape, Shape::Plane { radii } if radii.0 + RADIUS_TOLERANCE > radius);
    if steps.first().is_some_and(around) {
        steps.remove(0);
    }
    if steps.last().is_some_and(around) {
        steps.pop();
    }
    let sections = sections(&steps, radius, flip);
    let kind = kind(&sections)?;
    // The depth, to where a cone tip, the last step, meets the bore.
    let tip = matches!(sections.last(), Some(HoleSection::ConeTip { .. }));
    let spans = steps[..steps.len() - usize::from(tip)]
        .iter()
        .map(|s| s.span)
        .collect::<Vec<_>>();
    let start = spans.iter().map(|s| s.0).reduce(f64::min)?;
    let end = spans.iter().map(|s| s.1).reduce(f64::max)?;
    let entry_t = match flip {
        true => start,
        false => end,
    };
    Some(Hole {
        axis: Axis::new(at(entry_t), into).ok()?,
        kind,
        diameter: 2. * radius,
        depth: end - start,
        sections,
        entry_occluded: entry.0,
        exit_occluded: exit.0 && !exit.1,
    })
}

/// How far from the axis the step at the low end of the bore, or the high, reaches, leaving out
/// planes at that end that do not reach inside its `radius`.
fn width(steps: &[Step], radius: f64, low: bool) -> f64 {
    let reach = |s: &Step| match s.shape {
        Shape::Cylinder { radius } => Some(radius),
        Shape::Cone { radii, .. } => Some(radii.1),
        Shape::Plane { radii } if radii.0 + RADIUS_TOLERANCE <= radius => Some(radii.1),
        Shape::Plane { .. } => None,
        Shape::Torus | Shape::Other => Some(0.),
    };
    match low {
        true => steps.iter().find_map(reach),
        false => steps.iter().rev().find_map(reach),
    }
    .unwrap_or(0.)
}

/// Whether a ray from `p` along `d` meets a face, and whether it meets one of `own`. Where the
/// ray along the axis touches a face, as at a cone's tip, rays a tenth and a fifth of `radius`
/// off the axis are cast instead.
fn cast(
    walls: &FaceWalls<'_>,
    p: Point3,
    d: Vector3,
    radius: f64,
    own: &BTreeSet<FaceKey>,
) -> (bool, bool) {
    let side = d.any_orthonormal_vector();
    OFF_AXIS
        .into_iter()
        .find_map(|k| walls.crossed(&(p + side * (k * radius)), &d))
        .map_or((true, false), |crossed| {
            (!crossed.is_empty(), crossed.iter().any(|f| own.contains(f)))
        })
}

/// The sections the steps of a hole make, from its entry; `radius` is its narrowest cylinder's.
fn sections(steps: &[Step], radius: f64, flip: bool) -> Vec<HoleSection> {
    let Some(first_step) = steps.first() else {
        return Vec::new();
    };
    let first = if flip {
        first_step.span.0
    } else {
        first_step.span.1
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < steps.len() {
        let step = &steps[i];
        let next = steps.get(i + 1).map(|s| s.shape);
        let after = steps.get(i + 2).map(|s| s.shape);
        let later = i + 3 < steps.len();
        let interval = |n: usize| {
            let spans = steps[i..i + n].iter().map(|s| s.span);
            let lo = spans.clone().map(|s| s.0).fold(f64::INFINITY, f64::min);
            let hi = spans.map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
            (if flip { lo - first } else { first - hi }, hi - lo)
        };
        let (start, length) = interval(1);
        let faces = |n: usize| {
            steps[i..i + n]
                .iter()
                .flat_map(|s| s.faces.iter().copied())
                .collect::<Vec<_>>()
        };
        let (section, used) = match (step.shape, next, after) {
            (Shape::Cone { half_angle, radii }, None, None) if radii.0 < radius => (
                HoleSection::ConeTip {
                    start,
                    length,
                    tip_angle: 2. * half_angle,
                    faces: faces(1),
                },
                1,
            ),
            (Shape::Cone { half_angle, radii }, _, _) => (
                HoleSection::Countersink {
                    start,
                    length,
                    half_angle,
                    min_diameter: 2. * radii.0,
                    max_diameter: 2. * radii.1,
                    faces: faces(1),
                },
                1,
            ),
            (Shape::Cylinder { radius: r }, Some(Shape::Torus), Some(Shape::Plane { radii }))
                if radii.1 < r + RADIUS_TOLERANCE && r > radius + RADIUS_TOLERANCE && later =>
            {
                (
                    HoleSection::Counterbore {
                        start,
                        length: interval(3).1,
                        diameter: 2. * r,
                        faces: faces(1),
                        fillet: Some(steps[i + 1].faces.clone()),
                        base: steps[i + 2].faces.clone(),
                    },
                    3,
                )
            }
            (Shape::Cylinder { radius: r }, Some(Shape::Plane { radii }), _)
                if radii.1 < r + RADIUS_TOLERANCE
                    && i + 2 < steps.len()
                    && r > radius + RADIUS_TOLERANCE =>
            {
                (
                    HoleSection::Counterbore {
                        start,
                        length: interval(2).1,
                        diameter: 2. * r,
                        faces: faces(1),
                        fillet: None,
                        base: steps[i + 1].faces.clone(),
                    },
                    2,
                )
            }
            (Shape::Cylinder { radius: r }, _, _) => (
                HoleSection::Cylinder {
                    start,
                    length,
                    diameter: 2. * r,
                    faces: faces(1),
                },
                1,
            ),
            (
                Shape::Plane { radii: a },
                Some(Shape::Cylinder { radius: r }),
                Some(Shape::Plane { radii: b }),
            ) if a.0 < r && b.0 < r && r > radius + RADIUS_TOLERANCE && i > 0 => (
                HoleSection::Undercut {
                    start,
                    length: steps[i + 1].span.1 - steps[i + 1].span.0,
                    min_diameter: 2. * a.0.max(b.0),
                    max_diameter: 2. * r,
                    faces: faces(3),
                },
                3,
            ),
            (Shape::Plane { radii }, _, _) => (
                HoleSection::FlatBase {
                    start,
                    length,
                    diameter: 2. * radii.1,
                    faces: faces(1),
                    fillet: None,
                },
                1,
            ),
            (Shape::Torus, Some(Shape::Plane { radii }), _) => (
                HoleSection::FlatBase {
                    start,
                    length: interval(2).1,
                    diameter: 2. * radii.1,
                    faces: steps[i + 1].faces.clone(),
                    fillet: Some(step.faces.clone()),
                },
                2,
            ),
            _ => (
                HoleSection::Other {
                    start,
                    length,
                    faces: faces(1),
                },
                1,
            ),
        };
        match (out.last_mut(), &section) {
            (
                Some(HoleSection::Other {
                    faces: kept,
                    start: kept_start,
                    length: kept_length,
                }),
                HoleSection::Other { faces, .. },
            ) => {
                kept.extend(faces.iter().copied());
                *kept_length = start + length - *kept_start;
            }
            _ => out.push(section),
        }
        i += used;
    }
    out
}

/// The hole's kind by its sections: one cylinder, with at most one section before it and one
/// after; `None` where it has no cylinder.
fn kind(sections: &[HoleSection]) -> Option<HoleKind> {
    let at = sections
        .iter()
        .position(|s| matches!(s, HoleSection::Cylinder { .. }))?;
    let simple_end = |s: &HoleSection| {
        matches!(
            s,
            HoleSection::Countersink { .. }
                | HoleSection::Counterbore { .. }
                | HoleSection::Other { .. }
        )
    };
    if at > 1 || (at == 1 && !simple_end(&sections[0])) || sections.len() > at + 2 {
        return Some(HoleKind::Complex);
    }
    Some(match sections.get(at + 1) {
        None => HoleKind::Through,
        Some(HoleSection::FlatBase { .. }) => HoleKind::BlindFlat,
        Some(HoleSection::ConeTip { .. }) => HoleKind::BlindCone,
        Some(s) if simple_end(s) => HoleKind::Through,
        Some(_) => HoleKind::Complex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half(index: u32) -> Step {
        Step {
            faces: vec![FaceKey::from_parts(index, 1).expect("a key")],
            shape: Shape::Cylinder { radius: 1. },
            span: (0., 5.),
            turn: PI,
        }
    }

    #[test]
    fn two_halves_of_one_cylinder_are_one_step_of_a_whole_turn() {
        let [step] = &merged(vec![half(1), half(2)])[..] else {
            panic!("one step");
        };
        assert_eq!(step.faces, [half(1), half(2)].map(|s| s.faces[0]).to_vec());
        assert_eq!(step.turn, 2. * PI);
    }

    #[test]
    fn cone_and_undercut_keep_their_axial_extents() {
        let cone = Step {
            shape: Shape::Cone {
                half_angle: 0.4,
                radii: (1., 2.),
            },
            span: (0., 2.),
            ..half(1)
        };
        let shaft = Step {
            span: (2., 5.),
            ..half(2)
        };
        let cone_sections = sections(&[cone, shaft], 1., true);
        assert_eq!(
            (cone_sections[0].start(), cone_sections[0].length()),
            (0., 2.)
        );
        assert_eq!(
            (cone_sections[1].start(), cone_sections[1].length()),
            (2., 3.)
        );

        let near = Step {
            span: (0., 1.),
            ..half(1)
        };
        let plane = |index, t| Step {
            shape: Shape::Plane { radii: (0.5, 2.) },
            span: (t, t),
            ..half(index)
        };
        let wide = Step {
            shape: Shape::Cylinder { radius: 2. },
            span: (1., 3.),
            ..half(3)
        };
        let far = Step {
            span: (3., 4.),
            ..half(5)
        };
        let sections = sections(&[near, plane(2, 1.), wide, plane(4, 3.), far], 1., true);
        let HoleSection::Undercut { .. } = &sections[1] else {
            panic!("one undercut: {sections:?}");
        };
        assert_eq!((sections[1].start(), sections[1].length()), (1., 2.));
    }

    #[test]
    fn cylinders_at_different_places_along_the_axis_are_two_steps() {
        let mut lower = half(2);
        lower.span = (-5., 0.);
        assert_eq!(merged(vec![lower, half(1)]).len(), 2);
    }
}
