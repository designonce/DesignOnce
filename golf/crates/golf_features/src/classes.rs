/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::Curvature;
use golf_core::geometry::Edge;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::Face;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::VertexKey;
use golf_core::part::Part;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;

use crate::FeatureError;
use crate::Join;
use crate::Judged;
use crate::Skipped;
use crate::components::walks;
use crate::fillets::WHOLE_TURN;
use crate::fillets::fillet_shape;

/// How far apart, in mm, the widths a chamfer's faces and edges give may be.
const WIDTH_TOLERANCE: f64 = 1e-3;

/// The largest cosine of the angle between an edge across a chamfer and the rim edges at its ends.
const ACROSS: f64 = 1e-3;

/// How many points along a line of a NURBS face are checked for lying on its chord.
const RULING_POINTS: usize = 8;

/// How far, in mm, a point of a ruling may be from its chord.
const RULING_TOLERANCE: f64 = 1e-6;

/// What a region's faces together are.
#[derive(Clone, Debug, PartialEq)]
pub enum RegionClass {
    /// Every face is a fillet face, and the faces do not bend both ways.
    Fillet {
        /// Convex or concave where any face is; `None` where none is.
        curvature: Option<Curvature>,
        /// The first face's radius, in mm.
        radius: f64,
    },
    /// The faces are a band of one width between two rims.
    Chamfer(Chamfer),
}

/// A band of planes, cones and NURBS faces straight across, of one width, between two rims.
#[derive(Clone, Debug, PartialEq)]
pub struct Chamfer {
    /// The longer rim's edges, face by face.
    pub long: Vec<EdgeKey>,
    /// The shorter rim's edges, face by face.
    pub short: Vec<EdgeKey>,
    /// How far across the band is, in mm.
    pub width: f64,
    /// In the order the rims were followed.
    pub faces: Vec<ChamferFace>,
}

/// One face of a chamfer.
#[derive(Clone, Debug, PartialEq)]
pub struct ChamferFace {
    /// The face.
    pub face: FaceKey,
    /// The least dihedral angle, in radians, along its part of the long rim; `None` where none is
    /// known.
    pub long_angle: Option<f64>,
    /// The least dihedral angle, in radians, along its part of the short rim; `None` where none is
    /// known.
    pub short_angle: Option<f64>,
    /// The least distance from the ends and middles of its long run's edges to its short run's
    /// edges, in mm; `None` where none was found.
    pub rim_distance: Option<f64>,
}

pub(crate) fn classes(
    part: &Part,
    faces: &[FaceKey],
    joins: &BTreeMap<EdgeKey, Join>,
    skipped: &mut Vec<Skipped>,
) -> Vec<RegionClass> {
    [fillet(part, faces), chamfer(part, faces, joins)]
        .into_iter()
        .filter_map(|found| match found {
            Ok(class) => class,
            Err((face, error)) => {
                let entity = Entity::Face(face);
                if !skipped
                    .iter()
                    .any(|s| s.entity == entity && s.error == error)
                {
                    skipped.push(Skipped { entity, error });
                }
                None
            }
        })
        .collect()
}

fn fillet(part: &Part, faces: &[FaceKey]) -> Judged<RegionClass> {
    let mut found = Vec::new();
    for &key in faces {
        let query = part.face(key).map_err(|e| (key, e.into()))?;
        let Some(shape) = fillet_shape(&query).map_err(|e| (key, e))? else {
            return Ok(None);
        };
        let curvature = query.curvature().map_err(|e| (key, e.into()))?;
        found.push((shape, curvature));
    }
    let bends = |bend| found.iter().any(|(_, c)| *c == Some(bend));
    let curvature = match (bends(Curvature::Convex), bends(Curvature::Concave)) {
        (true, true) => return Ok(None),
        (true, false) => Some(Curvature::Convex),
        (false, true) => Some(Curvature::Concave),
        (false, false) => None,
    };
    Ok(found.first().map(|((kind, _), _)| RegionClass::Fillet {
        curvature,
        radius: kind.radius(),
    }))
}

fn chamfer(part: &Part, faces: &[FaceKey], joins: &BTreeMap<EdgeKey, Join>) -> Judged<RegionClass> {
    let records = faces
        .iter()
        .map(|&key| Ok((key, part.face_record(key).map_err(|e| (key, e.into()))?)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut widths = Vec::new();
    for &(key, face) in &records {
        match face.surface_local().geometry.as_ref() {
            Surface::Plane(_) => {}
            Surface::Cone(c) => {
                let Some((lo, hi)) = part
                    .face(key)
                    .map_err(|e| (key, e.into()))?
                    .parameter_box()
                    .map_err(|e| (key, e.into()))?
                else {
                    return Ok(None);
                };
                widths.push((hi.y - lo.y) / real::cos(c.half_angle()));
            }
            Surface::Nurbs(_) => {
                match ruling(&part.face(key).map_err(|e| (key, e.into()))?).map_err(|e| (key, e))? {
                    Some(width) => widths.push(width),
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        }
    }
    let inside = faces.iter().copied().collect::<BTreeSet<_>>();
    let internal = |edge: &EdgeKey| joins.get(edge).is_some_and(|join| join.within(&inside));
    let Some(rims) = rims(part, &records, &internal)? else {
        return Ok(None);
    };
    for &edge in rims.edges.keys().filter(|e| internal(e)) {
        if let Some(width) = across(part, edge).map_err(|e| (faces[0], e))? {
            widths.push(width);
        }
    }
    let Some(&width) = widths.first() else {
        return Ok(None);
    };
    if widths.iter().any(|w| (w - width).abs() > WIDTH_TOLERANCE) {
        return Ok(None);
    }
    let least_angle = |run: &[EdgeKey]| {
        run.iter()
            .filter_map(|edge| joins.get(edge).map(|join| join.dihedral.range().0))
            .min_by(f64::total_cmp)
    };
    let chamfer_faces = rims
        .runs
        .iter()
        .map(|(face, long, short)| ChamferFace {
            face: *face,
            long_angle: least_angle(long),
            short_angle: least_angle(short),
            rim_distance: rim_distance(&rims.edges, long, short),
        })
        .collect();
    Ok(Some(RegionClass::Chamfer(Chamfer {
        long: rims.long,
        short: rims.short,
        width,
        faces: chamfer_faces,
    })))
}

/// The length of the straight lines across a NURBS face. Its lines of constant `u` at the ends and
/// middle of its parameter box are tried first, then those of constant `v`.
fn ruling(query: &golf_core::geometry::FaceQuery<'_>) -> Result<Option<f64>, FeatureError> {
    let face = query.record();
    let Some((lo, hi)) = query.parameter_box()? else {
        return Ok(None);
    };
    let surface = face.surface_local();
    let point = |uv: Point2| surface.point(UVmm(uv));
    let family = |across: usize| -> Option<f64> {
        let along = 1 - across;
        let lengths = [0., 0.5, 1.].map(|share| {
            let at = lo[across] + (hi[across] - lo[across]) * share;
            let on = |t: f64| {
                let mut uv = lo;
                uv[across] = at;
                uv[along] = lo[along] + (hi[along] - lo[along]) * t;
                point(uv)
            };
            let (start, end) = (on(0.), on(1.));
            let chord = end - start;
            let length = chord.length();
            let straight = (1..RULING_POINTS).all(|k| {
                let p: Point3 = on(k as f64 / RULING_POINTS as f64);
                let off = p - start;
                (off - chord * (off.dot(chord) / (length * length))).length() <= RULING_TOLERANCE
            });
            (straight && length > 0.).then_some(length)
        });
        lengths
            .into_iter()
            .collect::<Option<Vec<_>>>()?
            .first()
            .copied()
    };
    Ok(family(0).or_else(|| family(1)))
}

/// The length of an edge between two faces of a chamfer, where its ends are square to the faces'
/// other edges there. `None` otherwise, and where no other edge meets it.
fn across(part: &Part, edge: EdgeKey) -> Result<Option<f64>, FeatureError> {
    let record = part.edge_record(edge)?;
    let faces = part.edge_faces(edge)?;
    let ends = record.ends();
    let mut compared = false;
    for (k, vertex) in ends.into_iter().enumerate() {
        let tangent = record.tangent_at_share_local(k as f64)?;
        let incident = part.vertex_edges(vertex)?;
        for &face in faces {
            let edges = part.face(face)?.edges()?;
            let others = edges
                .iter()
                .copied()
                .filter(|&other| other != edge && incident.contains(&other));
            for other in others {
                let other_record = part.edge_record(other)?;
                let share = match other_record.ends() {
                    [start, _] if start == vertex => 0.,
                    _ => 1.,
                };
                if tangent
                    .dot(other_record.tangent_at_share_local(share)?)
                    .abs()
                    > ACROSS
                {
                    return Ok(None);
                }
                compared = true;
            }
        }
    }
    Ok(compared.then(|| record.length()))
}

/// The two rims of a chamfer region, each face's runs of them, and the region's edges.
struct Rims<'a> {
    long: Vec<EdgeKey>,
    short: Vec<EdgeKey>,
    runs: Vec<(FaceKey, Vec<EdgeKey>, Vec<EdgeKey>)>,
    edges: BTreeMap<EdgeKey, &'a Edge>,
}

/// The rims of a region of `records`. `None` where a face does not give two runs of its loops cut
/// at internal edges, or a face's runs do not meet the rims so far.
fn rims<'a>(
    part: &Part,
    records: &[(FaceKey, &'a Face)],
    internal: &impl Fn(&EdgeKey) -> bool,
) -> Result<Option<Rims<'a>>, (FaceKey, FeatureError)> {
    let edges = records
        .iter()
        .flat_map(|(_, face)| face.loops().iter().flatten())
        .map(|c| (c.edge.key, &*c.edge))
        .collect::<BTreeMap<EdgeKey, &Edge>>();
    let links = edges.keys().filter(|e| internal(e)).filter_map(|&e| {
        let [a, b] = part.edge_faces(e).ok()?.iter().copied().collect_array()?;
        Some((a, b))
    });
    let by_key = records.iter().copied().collect::<BTreeMap<_, _>>();
    let order = walks(records.iter().map(|(key, _)| *key), links)
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if let [(key, face)] = records[..]
        && !alone(part, key, face).map_err(|e| (key, e))?
    {
        return Ok(None);
    }
    let vertices = |run: &[EdgeKey]| {
        run.iter()
            .filter_map(|e| edges.get(e))
            .flat_map(|edge| edge.ends())
            .collect::<BTreeSet<VertexKey>>()
    };
    let (mut a, mut b): (Vec<EdgeKey>, Vec<EdgeKey>) = (Vec::new(), Vec::new());
    let mut runs = Vec::new();
    for key in order {
        let Some(face) = by_key.get(&key) else {
            continue;
        };
        let found = face
            .loops()
            .iter()
            .filter(|row| row.iter().any(|c| c.edge.length() > 0.))
            .flat_map(|row| {
                split(
                    &row.iter().map(|c| c.edge.key).collect::<Vec<_>>(),
                    internal,
                )
            })
            .collect::<Vec<_>>();
        let [first, second] = found.as_slice() else {
            return Ok(None);
        };
        if a.is_empty() {
            (a, b) = (first.clone(), second.clone());
            runs.push((key, first.clone(), second.clone()));
            continue;
        }
        let meets = |rim: &[EdgeKey], run: &[EdgeKey]| !vertices(rim).is_disjoint(&vertices(run));
        let (to_a, to_b) = if meets(&a, first) && meets(&b, second) {
            (first, second)
        } else if meets(&a, second) && meets(&b, first) {
            (second, first)
        } else {
            return Ok(None);
        };
        a.extend(to_a);
        b.extend(to_b);
        runs.push((key, to_a.clone(), to_b.clone()));
    }
    let length = |rim: &[EdgeKey]| {
        rim.iter()
            .filter_map(|e| edges.get(e))
            .map(|edge| edge.length())
            .sum::<f64>()
    };
    // An edge's length is measured from its range, as exact as its ends' coordinates, so rims as
    // long as each other to within the rounding of those are a tie, and the rim followed first is
    // the long one.
    let size = rounding::size_of(
        a.iter()
            .chain(&b)
            .filter_map(|e| edges.get(e))
            .flat_map(|edge| [0., 1.].map(|share| edge.point_at_share_local(share))),
    );
    let tie = rounding::over(a.len() + b.len(), size);
    Ok(Some(match length(&a) >= length(&b) - tie {
        true => Rims {
            long: a,
            short: b,
            runs,
            edges,
        },
        false => Rims {
            long: b,
            short: a,
            runs: runs.into_iter().map(|(f, x, y)| (f, y, x)).collect(),
            edges,
        },
    }))
}

fn alone(part: &Part, key: FaceKey, face: &Face) -> Result<bool, FeatureError> {
    Ok(match face.surface_local().geometry.as_ref() {
        Surface::Nurbs(_) => true,
        Surface::Cone(_) => part
            .face(key)?
            .angular_range()?
            .is_some_and(|sweep| sweep + WHOLE_TURN > TAU),
        _ => false,
    })
}

/// The runs of a loop's edges between internal edges, in loop order; the whole loop where none is
/// internal.
fn split(row: &[EdgeKey], internal: &impl Fn(&EdgeKey) -> bool) -> Vec<Vec<EdgeKey>> {
    let start = row.iter().position(internal).map_or(0, |k| k + 1);
    let mut runs = Vec::new();
    let mut run = Vec::new();
    for &edge in row.iter().cycle().skip(start).take(row.len()) {
        match internal(&edge) {
            true if !run.is_empty() => runs.push(std::mem::take(&mut run)),
            true => {}
            false => run.push(edge),
        }
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// The least distance from the ends and middle of each edge of `long` to the edges of `short`.
fn rim_distance(
    edges: &BTreeMap<EdgeKey, &Edge>,
    long: &[EdgeKey],
    short: &[EdgeKey],
) -> Option<f64> {
    long.iter()
        .filter_map(|e| edges.get(e))
        .flat_map(|edge| [0., 0.5, 1.].map(|share| edge.point_at_share_local(share)))
        .flat_map(|p| {
            short.iter().filter_map(|e| edges.get(e)).map(move |edge| {
                let (from, to) = edge.range();
                golf_core::geometry::meet::nearest(&edge.curve_local(), (from.0, to.0), p).distance
            })
        })
        .min_by(f64::total_cmp)
}
