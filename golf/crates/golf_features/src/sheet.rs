/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;

use golf_bvh::Aabb;
use golf_core::geometry::Axis;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_spaces::Vector3;
use itertools::Itertools;

use crate::AXIS_TOLERANCE;
use crate::FeatureError;
use crate::Groups;
use crate::Hints;
use crate::OffsetNormals;
use crate::OffsetPair;
use crate::SEPARATION_TOLERANCE;
use crate::Skipped;
use crate::components::components;

/// How far two segments of one fold line may differ in radius, in mm, and in angle, in radians.
pub const SAME_FOLD: f64 = 1e-4;

/// The largest sine of the angle between the normals of two planes of one flange.
const COPLANAR: f64 = 1e-3;

/// What a part must be to be read as sheet metal with confidence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetOptions {
    /// The least share of the part's area the stock's faces cover.
    pub min_coverage: f64,
    /// The largest thickness, as a share of the longest side of the part's box.
    pub max_thickness_ratio: f64,
    /// The share of the thickness, from the inside of a bend, at which the sheet keeps its length
    /// when it is bent.
    pub k_factor: f64,
    /// How near, in mm, two parts of the flat blank may come; `None` for the thickness.
    pub flat_clearance: Option<f64>,
}

impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            min_coverage: 0.75,
            max_thickness_ratio: 0.25,
            k_factor: 0.4468,
            flat_clearance: None,
        }
    }
}

/// How far the stock is trusted as the sheet a part is folded from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StockConfidence {
    /// The stock covers enough of the part and is thin enough.
    Confident,
    /// The stock's faces cover `covered` of the part's area, less than `required`.
    LowCoverage {
        /// The share of the part's area the stock's faces cover.
        covered: f64,
        /// The least share, [`SheetOptions::min_coverage`].
        required: f64,
    },
    /// The thickness is more than `limit`.
    NotThin {
        /// The stock's thickness, in mm.
        thickness: f64,
        /// The largest thickness, in mm, from [`SheetOptions::max_thickness_ratio`].
        limit: f64,
    },
}

/// The sheet a part is folded from: its thickness and its two sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Stock {
    /// The distance between the two sides, in mm.
    pub thickness: f64,
    /// Each in key order, with no face on both.
    pub sides: [Vec<FaceKey>; 2],
    /// How far the stock is trusted.
    pub confidence: StockConfidence,
}

/// One stretch of a fold line, between cutouts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendSegment {
    /// The concave cylinder on the inside of the fold, or the concave edge of a sharp fold.
    pub inner: Entity,
    /// The convex cylinder across the sheet from `inner`, or the convex edge of a sharp fold.
    pub outer: Entity,
}

/// One fold of the sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Bend {
    /// Each stretch of the fold line, in the order they were found.
    pub segments: Vec<BendSegment>,
    /// The first segment's axis, or line for a sharp fold.
    pub axis: Axis,
    /// The inside radius, in mm: 0 for a sharp fold.
    pub radius: f64,
    /// The angle the fold turns through, in radians.
    pub angle: f64,
    /// The length of the fold line, in mm, summed over its segments.
    pub length: f64,
}

/// A flat stretch of the sheet between bends.
#[derive(Clone, Debug, PartialEq)]
pub struct Flange {
    /// Planes of each side, each in key order: `sides[k]` are on the stock's `sides[k]`.
    pub sides: [Vec<FaceKey>; 2],
    /// The outward normal of `sides[0]`.
    pub normal: Vector3,
    /// The places in [`SheetMetal::bends`] of the bends it runs into, ascending.
    pub bends: Vec<usize>,
}

/// A part read as a sheet folded along bends between flat flanges.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetMetal {
    /// `None` where no faces pair back to back.
    pub stock: Option<Stock>,
    /// Bends of cylinders in the order of their first pairs, then sharp folds in key order of
    /// their first inner edges.
    pub bends: Vec<Bend>,
    /// In key order of their first faces.
    pub flanges: Vec<Flange>,
    /// The faces and edges that could not be judged, and the faces of the stock in no flange or
    /// bend.
    pub skipped: Vec<Skipped>,
}

impl SheetMetal {
    /// `part` read as sheet metal, from its hints and groups. Without stock, it has no bends or
    /// flanges.
    pub fn build(part: &Part, hints: &Hints, groups: &Groups, options: &SheetOptions) -> Self {
        let mut skipped = Vec::new();
        let Some(mut stock) = stock(part, groups, options, &mut skipped) else {
            return Self {
                stock: None,
                bends: Vec::new(),
                flanges: Vec::new(),
                skipped,
            };
        };
        stock.sides = sided(&stock, hints, &mut skipped);
        let side_of = (0..2)
            .flat_map(|k| stock.sides[k].iter().map(move |&f| (f, k)))
            .collect::<BTreeMap<_, _>>();
        let across = hints
            .offset_pairs
            .iter()
            .filter(|p| {
                p.normals == OffsetNormals::BackToBack
                    && (p.separation - stock.thickness).abs() <= SEPARATION_TOLERANCE
                    && matches!(
                        p.faces.map(|f| side_of.get(&f)),
                        [Some(a), Some(b)] if a != b
                    )
            })
            .collect::<Vec<_>>();
        let mut found = across
            .iter()
            .filter_map(|p| match rolled(part, p) {
                Ok(segment) => segment,
                Err(error) => {
                    skipped.push(error);
                    None
                }
            })
            .collect::<Vec<_>>();
        let edges = edges_of(part, stock.sides.iter().flatten().copied(), &mut skipped);
        found.extend(sharp(
            part,
            hints,
            &stock,
            &side_of,
            &across,
            &edges,
            &mut skipped,
        ));
        let bends = merged(found);
        let flanges = flanges(part, &stock, &side_of, &across, &bends, &mut skipped);
        let placed = flanges
            .iter()
            .flat_map(|f| f.sides.iter().flatten())
            .copied()
            .map(Entity::Face)
            .chain(
                bends
                    .iter()
                    .flat_map(|b| &b.segments)
                    .flat_map(|s| [s.inner, s.outer]),
            )
            .collect::<Vec<_>>();
        skipped.extend(
            stock
                .sides
                .iter()
                .flatten()
                .map(|&f| Entity::Face(f))
                .filter(|e| !placed.contains(e) && !skipped.iter().any(|s| s.entity == *e))
                .map(|entity| Skipped {
                    entity,
                    error: FeatureError::Unplaced,
                })
                .collect::<Vec<_>>(),
        );
        Self {
            stock: Some(stock),
            bends,
            flanges,
            skipped,
        }
    }

    /// Whether the part is read as sheet metal with confidence: it has stock, and the stock is
    /// [`Confident`](StockConfidence::Confident).
    pub fn is_sheet_metal(&self) -> bool {
        self.stock
            .as_ref()
            .is_some_and(|s| s.confidence == StockConfidence::Confident)
    }
}

/// The stock's faces on two sides again: faces joined by a smooth or a concave edge on one side, and
/// faces of a back-to-back pair of the thickness on opposite sides. Faces are walked from each face
/// not yet reached, in key order, which keeps the side the stock gave it; a face its links would
/// put on both sides keeps the first, and is in `skipped`.
fn sided(stock: &Stock, hints: &Hints, skipped: &mut Vec<Skipped>) -> [Vec<FaceKey>; 2] {
    let given = (0..2)
        .flat_map(|k| stock.sides[k].iter().map(move |&f| (f, k)))
        .collect::<BTreeMap<_, _>>();
    let mut links = BTreeMap::<FaceKey, Vec<(FaceKey, bool)>>::new();
    let mut link = |a: FaceKey, b: FaceKey, same: bool| {
        links.entry(a).or_default().push((b, same));
        links.entry(b).or_default().push((a, same));
    };
    for join in hints.joins.values() {
        let [a, b] = join.faces;
        if given.contains_key(&a)
            && given.contains_key(&b)
            && (join.dihedral.is_smooth() || join.dihedral.is_concave())
        {
            link(a, b, true);
        }
    }
    for pair in &hints.offset_pairs {
        let [a, b] = pair.faces;
        if pair.normals == OffsetNormals::BackToBack
            && (pair.separation - stock.thickness).abs() <= SEPARATION_TOLERANCE
            && given.contains_key(&a)
            && given.contains_key(&b)
        {
            link(a, b, false);
        }
    }
    let mut side = BTreeMap::new();
    for (&start, &k) in &given {
        if side.contains_key(&start) {
            continue;
        }
        side.insert(start, k);
        let mut queue = VecDeque::from([start]);
        while let Some(face) = queue.pop_front() {
            let here = side[&face];
            for &(next, same) in links.get(&face).into_iter().flatten() {
                let there = if same { here } else { 1 - here };
                match side.get(&next) {
                    None => {
                        side.insert(next, there);
                        queue.push_back(next);
                    }
                    Some(&found) if found != there => {
                        let entity = Entity::Face(next);
                        if !skipped.iter().any(|s| s.entity == entity) {
                            skipped.push(Skipped {
                                entity,
                                error: FeatureError::BothSides,
                            });
                        }
                    }
                    Some(_) => {}
                }
            }
        }
    }
    [0, 1].map(|k| {
        side.iter()
            .filter(|&(_, &s)| s == k)
            .map(|(&f, _)| f)
            .collect()
    })
}

/// The back-to-back offset group of the most area, with how far it is trusted; `None` where there
/// is no back-to-back group, or the part has no box.
fn stock(
    part: &Part,
    groups: &Groups,
    options: &SheetOptions,
    skipped: &mut Vec<Skipped>,
) -> Option<Stock> {
    let (area_of, failed): (BTreeMap<_, _>, Vec<_>) = part
        .faces()
        .map(|(key, _)| {
            part.face(key)
                .map_err(golf_core::geometry::DomainError::from)
                .and_then(|query| query.area())
                .map(|area| (key, area))
                .map_err(|error| Skipped {
                    entity: Entity::Face(key),
                    error: error.into(),
                })
        })
        .partition_result();
    skipped.extend(failed);
    let total = area_of.values().sum::<f64>();
    let area_over = |sides: &[Vec<FaceKey>; 2]| {
        sides
            .iter()
            .flatten()
            .filter_map(|f| area_of.get(f))
            .sum::<f64>()
    };
    let (group, area) = groups
        .offset_groups
        .iter()
        .filter(|g| g.normals == OffsetNormals::BackToBack)
        .map(|g| (g, area_over(&g.sides)))
        .fold(None, |best: Option<(_, f64)>, (g, area)| match best {
            Some((_, most)) if most >= area => best,
            _ => Some((g, area)),
        })?;
    let size = part.bounds().ok()??;
    let size = size.max - size.min;
    let longest = size.x.max(size.y).max(size.z);
    let limit = longest * options.max_thickness_ratio;
    let covered = match total > 0. {
        true => area / total,
        false => 0.,
    };
    let confidence = if covered < options.min_coverage {
        StockConfidence::LowCoverage {
            covered,
            required: options.min_coverage,
        }
    } else if group.separation > limit {
        StockConfidence::NotThin {
            thickness: group.separation,
            limit,
        }
    } else {
        StockConfidence::Confident
    };
    Some(Stock {
        thickness: group.separation,
        sides: group.sides.clone(),
        confidence,
    })
}

/// A segment of a fold, with the box round its faces or edges.
struct Found {
    segment: BendSegment,
    axis: Axis,
    radius: f64,
    angle: f64,
    length: f64,
    bounds: Aabb<Vector3>,
}

/// The fold of a pair of cylinders across the sheet; `None` for a pair of planes.
fn rolled(part: &Part, pair: &OffsetPair) -> Result<Option<Found>, Skipped> {
    let cylinders = pair
        .faces
        .iter()
        .map(|&key| {
            let face = part
                .face_record(key)
                .map_err(|e| Skipped::from((key, e.into())))?;
            let Surface::Cylinder(c) = face.surface_local().geometry.as_ref() else {
                return Ok(None);
            };
            Ok(Some((key, face, c.radius())))
        })
        .collect::<Result<Option<Vec<_>>, Skipped>>()?;
    let Some(mut cylinders) = cylinders else {
        return Ok(None);
    };
    cylinders.sort_by(|a, b| a.2.total_cmp(&b.2));
    let [(inner, _, radius), (outer, _, _)] = cylinders[..] else {
        return Ok(None);
    };
    let fail = |key: FaceKey, error: FeatureError| Skipped {
        entity: Entity::Face(key),
        error,
    };
    let query = part.face(inner).map_err(|e| fail(inner, e.into()))?;
    let Some(Turned::Axis(axis)) = query
        .surface()
        .map_err(|e| fail(inner, e.into()))?
        .turned_about()
    else {
        return Ok(None);
    };
    let Some((lo, hi)) = query.parameter_box().map_err(|e| fail(inner, e.into()))? else {
        return Ok(None);
    };
    let bounds = query
        .bounds()
        .map(golf_core::geometry::typed::Bounds::raw)
        .map_err(|e| fail(inner, e.into()))?
        .union(
            &part
                .face(outer)
                .map_err(|e| fail(outer, e.into()))?
                .bounds()
                .map(golf_core::geometry::typed::Bounds::raw)
                .map_err(|e| fail(outer, e.into()))?,
        );
    Ok(Some(Found {
        segment: BendSegment {
            inner: Entity::Face(inner),
            outer: Entity::Face(outer),
        },
        axis,
        radius,
        angle: (hi.x - lo.x) / radius,
        length: hi.y - lo.y,
        bounds,
    }))
}

/// Each face's edges with the face across each.
fn edges_of(
    part: &Part,
    faces: impl IntoIterator<Item = FaceKey>,
    skipped: &mut Vec<Skipped>,
) -> BTreeMap<FaceKey, Vec<(EdgeKey, FaceKey)>> {
    let mut found = BTreeMap::new();
    for face in faces {
        match part.face(face).and_then(|view| view.neighbors_by_edge()) {
            Ok(next) => {
                found.insert(face, next);
            }
            Err(error) => skipped.push(Skipped {
                entity: Entity::Face(face),
                error: error.into(),
            }),
        }
    }
    found
}

/// The sharp folds: concave edges between two planes of one side, each with the convex edge or
/// the cylinder of the sheet's thickness across the sheet from it, in key order of the edges.
fn sharp(
    part: &Part,
    hints: &Hints,
    stock: &Stock,
    side_of: &BTreeMap<FaceKey, usize>,
    across: &[&OffsetPair],
    edges: &BTreeMap<FaceKey, Vec<(EdgeKey, FaceKey)>>,
    skipped: &mut Vec<Skipped>,
) -> Vec<Found> {
    let partners = |face: FaceKey| {
        across
            .iter()
            .filter_map(move |p| match p.faces {
                [a, b] if a == face => Some(b),
                [a, b] if b == face => Some(a),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
    };
    let plane = |face: FaceKey| {
        part.face(face)
            .is_ok_and(|f| matches!(f.surface_local().geometry.as_ref(), Surface::Plane(_)))
    };
    let mut found = Vec::new();
    for (&edge, join) in &hints.joins {
        let [f, g] = join.faces;
        let same_side = matches!((side_of.get(&f), side_of.get(&g)), (Some(a), Some(b)) if a == b);
        if !(same_side && join.dihedral.is_concave() && plane(f) && plane(g)) {
            continue;
        }
        let mut fail = |error: FeatureError| {
            skipped.push(Skipped {
                entity: Entity::Edge(edge),
                error,
            })
        };
        let (length, [start, end]) = match part
            .edge(edge)
            .and_then(|v| Ok((v.length(), v.end_points()?)))
        {
            Ok((length, points)) => (length, points.map(|p| p.raw())),
            Err(error) => {
                fail(error.into());
                continue;
            }
        };
        let axis = match Axis::new(start, end - start) {
            Ok(axis) => axis,
            Err(error) => {
                fail(error.into());
                continue;
            }
        };
        // How far a stretch of the fold line through `points` runs alongside this edge.
        let alongside = |points: &[Vector3]| {
            let (lo, hi) = points
                .iter()
                .map(|&p| axis.position_of(p))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                    (lo.min(t), hi.max(t))
                });
            hi.min((end - start).length()) - lo.max(0.)
        };
        let (pf, pg) = (partners(f), partners(g));
        let outer = pf
            .iter()
            .filter_map(|f2| edges.get(f2))
            .flatten()
            .filter(|&&(e2, g2)| {
                pg.contains(&g2) && hints.joins.get(&e2).is_some_and(|j| j.dihedral.is_convex())
            })
            .filter_map(|&(e2, _)| {
                let points = part.edge(e2).ok()?.end_points().ok()?.map(|p| p.raw());
                Some((Entity::Edge(e2), alongside(&points)))
            })
            .chain(
                rounds_between(part, stock, &pf, &pg, edges)
                    .map(|(c, bounds)| (Entity::Face(c), alongside(&corners(&bounds)))),
            )
            .filter(|&(_, overlap)| overlap > 0.)
            .fold(
                None,
                |best: Option<(Entity, f64)>, (e, overlap)| match best {
                    Some((_, most)) if most >= overlap => best,
                    _ => Some((e, overlap)),
                },
            );
        let Some((outer, _)) = outer else {
            fail(FeatureError::NoOuterFold);
            continue;
        };
        let (least, most) = join.dihedral.range();
        found.push(Found {
            segment: BendSegment {
                inner: Entity::Edge(edge),
                outer,
            },
            axis,
            radius: 0.,
            angle: PI - (least + most) / 2.,
            length,
            bounds: Aabb::around([start, end].into_iter()),
        });
    }
    found
}

/// The cylinders whose radii are within [`SEPARATION_TOLERANCE`] of the thickness, next to a face
/// of `pf` and a face of `pg`, in key order, with their boxes.
fn rounds_between(
    part: &Part,
    stock: &Stock,
    pf: &BTreeSet<FaceKey>,
    pg: &BTreeSet<FaceKey>,
    edges: &BTreeMap<FaceKey, Vec<(EdgeKey, FaceKey)>>,
) -> impl Iterator<Item = (FaceKey, Aabb<Vector3>)> {
    let next = |faces: &BTreeSet<FaceKey>| {
        faces
            .iter()
            .filter_map(|f| edges.get(f))
            .flatten()
            .map(|&(_, n)| n)
            .collect::<BTreeSet<_>>()
    };
    next(pf)
        .intersection(&next(pg))
        .filter_map(|&c| {
            let face = part.face(c).ok()?;
            let Surface::Cylinder(cylinder) = face.surface_local().geometry.as_ref() else {
                return None;
            };
            ((cylinder.radius() - stock.thickness).abs() <= SEPARATION_TOLERANCE).then_some((
                c,
                part.face(c)
                    .ok()?
                    .bounds()
                    .map(golf_core::geometry::typed::Bounds::raw)
                    .ok()?,
            ))
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// The eight corners of the box.
fn corners(bounds: &Aabb<Vector3>) -> [Vector3; 8] {
    core::array::from_fn(|k| {
        let pick = |bit: usize, axis: usize| match k >> bit & 1 {
            0 => bounds.min[axis],
            _ => bounds.max[axis],
        };
        Vector3::new(pick(0, 0), pick(1, 1), pick(2, 2))
    })
}

/// The segments gathered into bends where they lie on one fold line: about axes within
/// [`AXIS_TOLERANCE`] of each other, with radii and angles within [`SAME_FOLD`].
fn merged(found: Vec<Found>) -> Vec<Bend> {
    let mut bends: Vec<(Bend, Aabb<Vector3>)> = Vec::new();
    for f in found {
        let same = bends.iter_mut().find(|(bend, bounds)| {
            (bend.radius - f.radius).abs() <= SAME_FOLD
                && (bend.angle - f.angle).abs() <= SAME_FOLD
                && bend
                    .axis
                    .coaxial(&f.axis, &bounds.union(&f.bounds), AXIS_TOLERANCE)
        });
        match same {
            Some((bend, bounds)) => {
                bend.segments.push(f.segment);
                bend.length += f.length;
                *bounds = bounds.union(&f.bounds);
            }
            None => bends.push((
                Bend {
                    segments: vec![f.segment],
                    axis: f.axis,
                    radius: f.radius,
                    angle: f.angle,
                    length: f.length,
                },
                f.bounds,
            )),
        }
    }
    bends.into_iter().map(|(bend, _)| bend).collect()
}

/// The planes of the stock's first side in groups that are coplanar and next to each other, or
/// coplanar and running into one bend, each with the faces across the sheet from them.
fn flanges(
    part: &Part,
    stock: &Stock,
    side_of: &BTreeMap<FaceKey, usize>,
    across: &[&OffsetPair],
    bends: &[Bend],
    skipped: &mut Vec<Skipped>,
) -> Vec<Flange> {
    let mut frames = BTreeMap::new();
    for &key in &stock.sides[0] {
        let frame = part
            .face(key)
            .map_err(|e| (key, e.into()))
            .and_then(|query| {
                query
                    .plane_frame()
                    .map(|frame| frame.map(golf_core::geometry::typed::PlaneFrame::raw))
                    .map_err(|e| (key, e.into()))
            });
        match frame {
            Ok(Some(frame)) => {
                frames.insert(key, (frame.origin, frame.z_dir));
            }
            Ok(None) => {}
            Err(error) => skipped.push(error.into()),
        }
    }
    let coplanar = |a: FaceKey, b: FaceKey| {
        let ((oa, na), (ob, nb)) = (frames[&a], frames[&b]);
        na.dot(nb) > 0.
            && na.cross(nb).length() <= COPLANAR
            && (ob - oa).dot(na).abs() <= SEPARATION_TOLERANCE
    };
    let segment_faces = bends
        .iter()
        .flat_map(|b| &b.segments)
        .flat_map(|s| [s.inner, s.outer])
        .filter_map(|e| match e {
            Entity::Face(f) => Some(f),
            _ => None,
        });
    let neighbors = crate::neighbors_of(part, frames.keys().copied().chain(segment_faces), skipped);
    let touching = |faces: &BTreeSet<FaceKey>| {
        bends
            .iter()
            .positions(|bend| {
                bend.segments
                    .iter()
                    .flat_map(|s| [s.inner, s.outer])
                    .any(|e| match e {
                        Entity::Face(c) => neighbors
                            .get(&c)
                            .is_some_and(|n| n.iter().any(|f| faces.contains(f))),
                        Entity::Edge(edge) => part
                            .edge_faces(edge)
                            .is_ok_and(|neighbors| neighbors.iter().any(|f| faces.contains(f))),
                        _ => false,
                    })
            })
            .collect::<Vec<_>>()
    };
    let planes = &frames;
    let links = frames
        .keys()
        .flat_map(|&a| {
            neighbors
                .get(&a)
                .into_iter()
                .flatten()
                .filter(move |&&b| planes.contains_key(&b) && a < b)
                .map(move |&b| (a, b))
        })
        .filter(|&(a, b)| coplanar(a, b))
        .collect::<Vec<_>>();
    let patches = components(frames.keys().copied(), links);
    let reached = patches
        .iter()
        .map(|p| touching(&p.iter().copied().collect()))
        .collect::<Vec<_>>();
    let joins = (0..patches.len())
        .array_combinations()
        .filter(|&[i, j]| {
            coplanar(patches[i][0], patches[j][0])
                && reached[i].iter().any(|b| reached[j].contains(b))
        })
        .map(|[i, j]| (i, j));
    components(0..patches.len(), joins)
        .into_iter()
        .map(|group| {
            let first = group
                .iter()
                .flat_map(|&i| &patches[i])
                .copied()
                .sorted()
                .collect::<Vec<_>>();
            let set = first.iter().copied().collect::<BTreeSet<_>>();
            let second = across
                .iter()
                .filter_map(|p| match p.faces {
                    [a, b] if set.contains(&a) => Some(b),
                    [a, b] if set.contains(&b) => Some(a),
                    _ => None,
                })
                .filter(|f| side_of.get(f) == Some(&1))
                .sorted()
                .dedup()
                .collect::<Vec<_>>();
            let both = set.iter().chain(&second).copied().collect::<BTreeSet<_>>();
            Flange {
                normal: frames[&first[0]].1,
                bends: touching(&both),
                sides: [first, second],
            }
        })
        .collect()
}
