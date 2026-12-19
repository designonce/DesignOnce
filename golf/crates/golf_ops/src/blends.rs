/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fillet face recognition and smooth fillet chain joining.
//!
//! Main items: [`FilletKind`], [`FilletFace`], [`FilletChain`], [`BlendError`], [`BlendSkipped`],
//! [`fillet_shape`], [`fillet_bend`], [`shares_wide_cylinder`], [`fillet_face`],
//! [`is_fillet_end`], [`joins_fillet_chain`], [`continues_fillet_chain`] and [`fillet_chains`].

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;

use golf_core::geometry::AccessError;
use golf_core::geometry::Curvature;
use golf_core::geometry::CurveKind;
use golf_core::geometry::DomainError;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceError;
use golf_core::geometry::FaceKey;
use golf_core::geometry::RelationError;
use golf_core::geometry::SpaceCurveError;
use golf_core::geometry::Surface;
use golf_core::geometry::Turned;
use golf_core::part::Part;
use golf_spaces::ToleranceError;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

/// How far from π, in radians, the angle between two faces may be for them to meet smoothly: one
/// degree. This is a design value, not a rounding bound.
pub const SMOOTH_ANGLE: f64 = PI / 180.;

/// How far short of a whole turn, in radians, a cylinder or torus face must stop to be a fillet.
/// This is a design value, not a rounding bound.
pub const WHOLE_TURN: f64 = 1e-5;

/// The largest tube sweep, in radians, of a torus fillet that is not a whole-turn ring.
///
/// Just under half a turn, excluding full-tube and half-tube pipe elbows and bent bars. This is a
/// design value, not a rounding bound.
pub const MAX_TORUS_TUBE_SWEEP: f64 = PI - SMOOTH_ANGLE;

/// The largest angular sweep, in radians, of a cylindrical fillet face.
///
/// Half a turn plus [`SMOOTH_ANGLE`]: half cylinders stay fillets, while cylindrical walls turning
/// past half a turn do not. This is a design value, not a rounding bound.
pub const MAX_CYLINDER_SWEEP: f64 = PI + SMOOTH_ANGLE;

/// The angular tolerance, in radians, an edge's curve shape and axis are recognised with.
const EDGE_ANGLE: f64 = 1e-9;

/// The least radius, in millimetres, of a circle an edge's shape and axis are recognised as.
const EDGE_RADIUS: f64 = 1e-6;

/// How far an edge's circle radius may be from a fillet's radius, in millimetres, for the edge to
/// be one of the fillet's ends rather than a side.
const END_RADIUS: f64 = 1e-3;

/// Why a fillet face or chain query could not read or evaluate part geometry.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum BlendError {
    /// A face or edge could not be read from the part: see [`AccessError`].
    #[error(transparent)]
    Access(#[from] AccessError),
    /// A face's domain could not be built or queried: see [`DomainError`].
    #[error(transparent)]
    Domain(#[from] DomainError),
    /// An edge's curve could not be evaluated: see [`SpaceCurveError`].
    #[error(transparent)]
    SpaceCurve(#[from] SpaceCurveError),
    /// A face's surface could not be evaluated: see [`FaceError`].
    #[error(transparent)]
    Face(#[from] FaceError),
    /// How two faces meet at an edge could not be found: see [`RelationError`].
    #[error(transparent)]
    Relation(#[from] RelationError),
    /// A face's tolerance is not finite and positive: see [`ToleranceError`].
    #[error(transparent)]
    Tolerance(#[from] ToleranceError),
}

/// A face or edge whose query failed while building fillet chains.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendSkipped {
    /// The face or edge whose query failed.
    pub entity: Entity,
    /// Why the query failed.
    pub error: BlendError,
}

/// The surface a fillet is part of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilletKind {
    /// Part of a cylinder.
    Cylindrical {
        /// The cylinder's radius, in millimetres.
        radius: f64,
    },
    /// Part of a torus.
    Toroidal {
        /// The distance from the torus's axis to the centre of its tube, in millimetres.
        major_radius: f64,
        /// The tube's radius, in millimetres: the fillet's radius.
        minor_radius: f64,
        /// How far round its tube the face turns, in radians.
        tube_sweep: f64,
    },
    /// Part of a sphere.
    Spherical {
        /// The sphere's radius, in millimetres.
        radius: f64,
    },
}

impl FilletKind {
    /// The radius of the round, in millimetres: the cylinder's or sphere's, or the torus's tube.
    pub fn radius(&self) -> f64 {
        match *self {
            Self::Cylindrical { radius } | Self::Spherical { radius } => radius,
            Self::Toroidal { minor_radius, .. } => minor_radius,
        }
    }
}

/// A face recognised as a fillet, with its surface kind, angular sweep and bend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilletFace {
    /// The face.
    pub face: FaceKey,
    /// The surface the face is part of, with its radii.
    pub kind: FilletKind,
    /// How far round its axis the face turns, in radians; `None` for a sphere.
    pub sweep: Option<f64>,
    /// Whether the face bends outwards ([`Curvature::Convex`]) or inwards
    /// ([`Curvature::Concave`]).
    pub bend: Curvature,
}

/// A connected chain of fillet faces joined across smooth edges with the same bend.
#[derive(Clone, Debug, PartialEq)]
pub struct FilletChain {
    /// The faces in the chain, in key order.
    pub faces: Vec<FaceKey>,
    /// Whether the chain bends outwards ([`Curvature::Convex`]) or inwards
    /// ([`Curvature::Concave`]).
    pub bend: Curvature,
    /// The smallest radius among the chain's faces, in millimetres.
    pub min_radius: f64,
    /// The largest radius among the chain's faces, in millimetres.
    pub max_radius: f64,
}

/// The face's fillet shape and how far round its axis it turns, in radians.
///
/// Accepts sphere faces, cylinder faces turning at most [`MAX_CYLINDER_SWEEP`], and torus faces
/// short of a whole turn with tube sweep at most [`MAX_TORUS_TUBE_SWEEP`]. Also accepts full-turn
/// torus rings tangent along one circle to a coaxial cylinder or cone and along the other to a
/// perpendicular plane. Returns `Ok(None)` otherwise.
///
/// # Errors
///
/// - [`BlendError::Access`] when `key` or a neighbour is missing or unreadable in `part`.
/// - [`BlendError::Domain`] when the face's domain or angular range cannot be built.
/// - [`BlendError::SpaceCurve`] when a circular edge's axis cannot be found.
/// - [`BlendError::Face`] when a face's axis or plane frame cannot be read.
/// - [`BlendError::Relation`] when an edge's dihedral angle cannot be found.
pub fn fillet_shape(
    part: &Part,
    key: FaceKey,
) -> Result<Option<(FilletKind, Option<f64>)>, BlendError> {
    let face = part.face(key)?;
    let (kind, sweep) = match face.record().surface_local().geometry.as_ref() {
        Surface::Cylinder(c) => match face
            .angular_range()?
            .filter(|&sweep| sweep <= MAX_CYLINDER_SWEEP)
        {
            Some(sweep) => (FilletKind::Cylindrical { radius: c.radius() }, Some(sweep)),
            None => return Ok(None),
        },
        Surface::Torus(t) => match (face.angular_range()?, face.parameter_box()?) {
            (Some(sweep), Some((lo, hi))) => {
                let tube_sweep = (hi.y - lo.y) / t.minor_radius();
                let short = sweep + WHOLE_TURN <= TAU && tube_sweep <= MAX_TORUS_TUBE_SWEEP;
                let ring = sweep + WHOLE_TURN > TAU
                    && tube_sweep + WHOLE_TURN <= TAU
                    && is_full_turn_fillet_ring_located(part, &BTreeSet::from([key]))
                        .map_err(|s| s.error)?;
                if !short && !ring {
                    return Ok(None);
                }
                (
                    FilletKind::Toroidal {
                        major_radius: t.major_radius(),
                        minor_radius: t.minor_radius(),
                        tube_sweep,
                    },
                    Some(sweep),
                )
            }
            _ => return Ok(None),
        },
        Surface::Sphere(s) => (FilletKind::Spherical { radius: s.radius() }, None),
        _ => return Ok(None),
    };
    Ok(Some((kind, sweep)))
}

/// Whether `key` bends convexly or concavely; `None` when it is flat, saddle, varies or has no
/// curvature.
///
/// For a torus face that passes [`fillet_shape`], the bend comes from its sense across the tube.
/// Outward away from the tube's centre circle is [`Curvature::Convex`]; towards it is
/// [`Curvature::Concave`]. Torus faces that do not pass [`fillet_shape`] return `Ok(None)`.
///
/// # Errors
///
/// - [`BlendError::Access`] when `key` or a neighbour is missing or unreadable in `part`.
/// - [`BlendError::Domain`] when the face's domain or angular range cannot be built.
/// - [`BlendError::SpaceCurve`] when a circular edge's axis cannot be found.
/// - [`BlendError::Face`] when a face's axis or plane frame cannot be read.
/// - [`BlendError::Relation`] when an edge's dihedral angle cannot be found.
pub fn fillet_bend(part: &Part, key: FaceKey) -> Result<Option<Curvature>, BlendError> {
    let face = part.face(key)?;
    if matches!(
        face.record().surface_local().geometry.as_ref(),
        Surface::Torus(_)
    ) {
        if fillet_shape(part, key)?.is_none() {
            return Ok(None);
        }
        return Ok(Some(match face.record().same_sense() {
            true => Curvature::Convex,
            false => Curvature::Concave,
        }));
    }
    Ok(match face.curvature()? {
        Some(bend @ (Curvature::Convex | Curvature::Concave)) => Some(bend),
        _ => None,
    })
}

/// Whether `edge` is an end of fillet face `face` of `kind`, rather than a side meeting a support
/// face.
///
/// An end is a circular edge whose radius matches [`FilletKind::radius`] within the end-radius
/// tolerance. For a torus, its circle normal must also be perpendicular to the torus axis within
/// [`SMOOTH_ANGLE`].
///
/// # Errors
///
/// - [`BlendError::Access`] when `face` or `edge` is missing or unreadable in `part`.
/// - [`BlendError::SpaceCurve`] when a circular edge's axis cannot be found.
pub fn is_fillet_end(
    part: &Part,
    face: FaceKey,
    kind: FilletKind,
    edge: EdgeKey,
) -> Result<bool, BlendError> {
    let record = part.edge_record(edge)?;
    let (CurveKind::Circle, Some(radius)) = record.shape(EDGE_ANGLE, EDGE_RADIUS) else {
        return Ok(false);
    };
    if (radius - kind.radius()).abs() > END_RADIUS {
        return Ok(false);
    }
    if matches!(kind, FilletKind::Toroidal { .. }) {
        let torus_axis = part.face_record(face)?.surface_local().isometry.rotation() * Vector3::Z;
        let Some(circle_axis) = record.axis_local(EDGE_ANGLE, EDGE_RADIUS)? else {
            return Ok(false);
        };
        if circle_axis.direction().dot(torus_axis).abs() > real::sin(SMOOTH_ANGLE) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `key` is a cylinder face that shares its cylinder (same axis line and radius within the
/// faces' tolerances) with another face of `part` turning more than [`MAX_CYLINDER_SWEEP`].
///
/// Scans `part`'s faces directly rather than pre-indexing cylinders by axis; measured at 11.6 ms
/// across a 503-face part, so an axis index is deferred unless larger parts show a cost.
///
/// # Errors
///
/// - [`BlendError::Access`] when a face cannot be read from `part`.
/// - [`BlendError::Domain`] when a candidate cylinder face's bounds or angular range cannot be
///   built.
/// - [`BlendError::Face`] when a candidate cylinder face's surface cannot be placed.
pub fn shares_wide_cylinder(part: &Part, key: FaceKey) -> Result<bool, BlendError> {
    let face_a = part.face(key)?;
    let Surface::Cylinder(cyl_a) = face_a.record().surface_local().geometry.as_ref() else {
        return Ok(false);
    };
    let radius_a = cyl_a.radius();
    let tol_a = face_a.record().tolerance();
    let Some(Turned::Axis(axis_a)) = face_a.surface()?.turned_about() else {
        return Ok(false);
    };
    let bounds_a = face_a.bounds()?.raw();

    for (other_key, other_rec) in part.faces() {
        if other_key == key {
            continue;
        }
        let Surface::Cylinder(cyl_b) = other_rec.surface_local().geometry.as_ref() else {
            continue;
        };
        let radius_b = cyl_b.radius();
        let tol_b = other_rec.tolerance();
        let radius_tol = tol_a.max(tol_b).max(rounding::of(radius_a.max(radius_b)));
        if (radius_a - radius_b).abs() > radius_tol {
            continue;
        }
        let face_b = part.face(other_key)?;
        let Some(Turned::Axis(axis_b)) = face_b.surface()?.turned_about() else {
            continue;
        };
        let bounds_b = face_b.bounds()?.raw();
        let union = bounds_a.union(&bounds_b);
        let axis_tol = tol_a
            .max(tol_b)
            .max(rounding::of(rounding::size_of([union.min, union.max])));
        if !axis_a.coaxial(&axis_b, &union, axis_tol) {
            continue;
        }
        if face_b
            .angular_range()?
            .is_some_and(|sweep| sweep > MAX_CYLINDER_SWEEP)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The face as a fillet, excluding cylinder faces sharing a cylinder with a face turning more than
/// [`MAX_CYLINDER_SWEEP`] and pieces of one cylinder or torus surface that together turn a whole
/// way round.
///
/// # Errors
///
/// - [`BlendError::Access`] when a face or edge cannot be read from `part`.
/// - [`BlendError::Domain`] when a face's domain or angular range cannot be built.
/// - [`BlendError::Face`] when a face's surface cannot be placed.
/// - [`BlendError::Relation`] when an edge's dihedral angle cannot be found.
/// - [`BlendError::Tolerance`] when a face's tolerance is invalid.
pub fn fillet_face(part: &Part, key: FaceKey) -> Result<Option<FilletFace>, BlendError> {
    let Some((kind, sweep)) = fillet_shape(part, key)? else {
        return Ok(None);
    };
    let Some(bend) = fillet_bend(part, key)? else {
        return Ok(None);
    };
    if matches!(kind, FilletKind::Cylindrical { .. }) && shares_wide_cylinder(part, key)? {
        return Ok(None);
    }
    if matches!(
        kind,
        FilletKind::Cylindrical { .. } | FilletKind::Toroidal { .. }
    ) && is_split_whole_turn_located(part, key).map_err(|s| s.error)?
    {
        return Ok(None);
    }
    Ok(Some(FilletFace {
        face: key,
        kind,
        sweep,
        bend,
    }))
}

/// Whether two fillet faces `a` and `b` meeting at `edge` join into one fillet chain.
///
/// Faces join when they have the same bend, meet smoothly within [`SMOOTH_ANGLE`] at `edge`, and
/// either `edge` is an end of at least one of them or they are pieces of one surface.
///
/// # Errors
///
/// - [`BlendError::Access`] when a face or edge cannot be read from `part`.
/// - [`BlendError::Domain`] when a face's domain cannot be built.
/// - [`BlendError::SpaceCurve`] when a circular edge's axis cannot be found.
/// - [`BlendError::Relation`] when the dihedral angle at `edge` cannot be found.
/// - [`BlendError::Tolerance`] when a face's tolerance is invalid.
pub fn joins_fillet_chain(
    part: &Part,
    edge: EdgeKey,
    a: FilletFace,
    b: FilletFace,
) -> Result<bool, BlendError> {
    joins_fillet_chain_located(part, edge, a, b).map_err(|s| s.error)
}

/// Whether faces `a` and `b` meeting at `edge` are fillet faces that continue one fillet chain.
///
/// Returns `Ok(false)` when either face is not a fillet (including pieces of a split surface that
/// together turn a whole way round) or when `edge` does not join them in a chain.
///
/// # Errors
///
/// - [`BlendError::Access`] when a face or edge cannot be read from `part`.
/// - [`BlendError::Domain`] when a face's domain or angular range cannot be built.
/// - [`BlendError::SpaceCurve`] when a circular edge's axis cannot be found.
/// - [`BlendError::Relation`] when an edge's dihedral angle cannot be found.
/// - [`BlendError::Tolerance`] when a face's tolerance is invalid.
pub fn continues_fillet_chain(
    part: &Part,
    edge: EdgeKey,
    a: FaceKey,
    b: FaceKey,
) -> Result<bool, BlendError> {
    if a == b {
        return Ok(false);
    }
    let Some(fa) = fillet_face(part, a)? else {
        return Ok(false);
    };
    let Some(fb) = fillet_face(part, b)? else {
        return Ok(false);
    };
    joins_fillet_chain(part, edge, fa, fb)
}

/// Joins `faces` into [`FilletChain`]s according to [`joins_fillet_chain`].
///
/// Pieces of one cylinder or torus surface that together turn a whole way round, or exceed
/// [`MAX_TORUS_TUBE_SWEEP`] around a torus tube, are excluded first. When a query fails on a face
/// or edge, that failure is returned in the skipped list and every chain touching it is dropped;
/// independent chains are still returned. Each chain's faces are in key order, and chains are
/// ordered by their first face key.
pub fn fillet_chains(part: &Part, faces: &[FilletFace]) -> (Vec<FilletChain>, Vec<BlendSkipped>) {
    fillet_chains_with(
        part,
        faces,
        is_split_whole_turn_located,
        |part, key| {
            part.face(key)
                .and_then(|q| q.neighbors_by_edge())
                .map_err(|error| BlendSkipped {
                    entity: Entity::Face(key),
                    error: error.into(),
                })
        },
        joins_fillet_chain_located,
    )
}

fn fillet_chains_with(
    part: &Part,
    faces: &[FilletFace],
    mut check_split: impl FnMut(&Part, FaceKey) -> Result<bool, BlendSkipped>,
    mut read_neighbors: impl FnMut(&Part, FaceKey) -> Result<Vec<(EdgeKey, FaceKey)>, BlendSkipped>,
    mut check_join: impl FnMut(&Part, EdgeKey, FilletFace, FilletFace) -> Result<bool, BlendSkipped>,
) -> (Vec<FilletChain>, Vec<BlendSkipped>) {
    let mut skipped = Vec::new();
    let mut failed = BTreeMap::new();
    let mut by_key = BTreeMap::new();
    for &f in faces {
        if matches!(
            f.kind,
            FilletKind::Cylindrical { .. } | FilletKind::Toroidal { .. }
        ) {
            match check_split(part, f.face) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(skip) => {
                    push_skipped(&mut skipped, skip);
                    failed.insert(f.face, f.bend);
                    continue;
                }
            }
        }
        by_key.insert(f.face, f);
    }

    let mut neighbors = BTreeMap::new();
    for (&key, &face) in &by_key {
        match read_neighbors(part, key) {
            Ok(list) => {
                neighbors.insert(key, list);
            }
            Err(skip) => {
                push_skipped(&mut skipped, skip);
                failed.insert(key, face.bend);
            }
        }
    }

    let mut adj: BTreeMap<FaceKey, Vec<FaceKey>> = BTreeMap::new();
    let mut checked_edges = BTreeSet::new();
    let mut tainted = BTreeSet::new();
    for (&key, list) in &neighbors {
        let cur_face = by_key[&key];
        for &(edge, other) in list {
            if let Some(&other_bend) = failed.get(&other) {
                if cur_face.bend == other_bend {
                    match edge_is_smooth(part, edge) {
                        Ok(true) => {
                            tainted.insert(key);
                        }
                        Ok(false) => {}
                        Err(error) => {
                            push_skipped(
                                &mut skipped,
                                BlendSkipped {
                                    entity: Entity::Edge(edge),
                                    error,
                                },
                            );
                            tainted.insert(key);
                        }
                    }
                }
                continue;
            }
            let Some(&other_face) = by_key.get(&other) else {
                continue;
            };
            let pair = if key < other {
                (edge, key, other)
            } else {
                (edge, other, key)
            };
            if !checked_edges.insert(pair) {
                continue;
            }
            match check_join(part, edge, cur_face, other_face) {
                Ok(true) => {
                    adj.entry(key).or_default().push(other);
                    adj.entry(other).or_default().push(key);
                }
                Ok(false) => {}
                Err(skip) => {
                    push_skipped(&mut skipped, skip);
                    tainted.insert(key);
                    tainted.insert(other);
                }
            }
        }
    }

    let mut visited = BTreeSet::new();
    let mut chains = Vec::new();
    for (&start, &start_face) in &by_key {
        if failed.contains_key(&start) || !visited.insert(start) {
            continue;
        }
        let mut queue = VecDeque::from([start]);
        let mut members = Vec::new();
        let mut chain_tainted = false;
        while let Some(current) = queue.pop_front() {
            if tainted.contains(&current) {
                chain_tainted = true;
            }
            members.push(by_key[&current]);
            if let Some(next_list) = adj.get(&current) {
                for &other in next_list {
                    if visited.insert(other) {
                        queue.push_back(other);
                    }
                }
            }
        }
        if chain_tainted {
            continue;
        }
        members.sort_by_key(|f| f.face);
        let min_radius = members
            .iter()
            .map(|f| f.kind.radius())
            .min_by(f64::total_cmp)
            .unwrap_or(start_face.kind.radius());
        let max_radius = members
            .iter()
            .map(|f| f.kind.radius())
            .max_by(f64::total_cmp)
            .unwrap_or(start_face.kind.radius());
        chains.push(FilletChain {
            faces: members.iter().map(|f| f.face).collect(),
            bend: start_face.bend,
            min_radius,
            max_radius,
        });
    }
    chains.sort_by_key(|c| c.faces[0]);
    (chains, skipped)
}

fn push_skipped(skipped: &mut Vec<BlendSkipped>, skip: BlendSkipped) {
    if !skipped.contains(&skip) {
        skipped.push(skip);
    }
}

fn joins_fillet_chain_located(
    part: &Part,
    edge: EdgeKey,
    a: FilletFace,
    b: FilletFace,
) -> Result<bool, BlendSkipped> {
    if a.face == b.face || a.bend != b.bend {
        return Ok(false);
    }
    if !edge_is_smooth(part, edge).map_err(|error| BlendSkipped {
        entity: Entity::Edge(edge),
        error,
    })? {
        return Ok(false);
    }
    if is_fillet_end(part, a.face, a.kind, edge).map_err(|error| BlendSkipped {
        entity: Entity::Edge(edge),
        error,
    })? {
        return Ok(true);
    }
    if is_fillet_end(part, b.face, b.kind, edge).map_err(|error| BlendSkipped {
        entity: Entity::Edge(edge),
        error,
    })? {
        return Ok(true);
    }
    same_surface_pieces_located(part, a.face, b.face)
}

fn edge_is_smooth(part: &Part, edge: EdgeKey) -> Result<bool, BlendError> {
    match part.edge(edge)?.dihedral_range(SMOOTH_ANGLE) {
        Ok(dihedral) => Ok(dihedral.is_smooth()),
        Err(RelationError::NotTwoFaces) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn same_surface_kind(part: &Part, a: FaceKey, b: FaceKey) -> Result<bool, BlendSkipped> {
    let fa = part.face_record(a).map_err(|error| BlendSkipped {
        entity: Entity::Face(a),
        error: error.into(),
    })?;
    let fb = part.face_record(b).map_err(|error| BlendSkipped {
        entity: Entity::Face(b),
        error: error.into(),
    })?;
    Ok(matches!(
        (
            fa.surface_local().geometry.as_ref(),
            fb.surface_local().geometry.as_ref(),
        ),
        (Surface::Cylinder(_), Surface::Cylinder(_))
            | (Surface::Torus(_), Surface::Torus(_))
            | (Surface::Sphere(_), Surface::Sphere(_))
    ))
}

fn same_surface_pieces_located(part: &Part, a: FaceKey, b: FaceKey) -> Result<bool, BlendSkipped> {
    if !same_surface_kind(part, a, b)? {
        return Ok(false);
    }
    let fa = part.face(a).map_err(|error| BlendSkipped {
        entity: Entity::Face(a),
        error: error.into(),
    })?;
    let fb = part.face(b).map_err(|error| BlendSkipped {
        entity: Entity::Face(b),
        error: error.into(),
    })?;
    let (Some(ga), Some(gb)) = (
        fa.parametric_geometry_local(),
        fb.parametric_geometry_local(),
    ) else {
        return Ok(false);
    };
    let tol_a = fa.record().tolerance();
    golf_spaces::Tolerance::given(tol_a).map_err(|error| BlendSkipped {
        entity: Entity::Face(a),
        error: error.into(),
    })?;
    let tol_b = fb.record().tolerance();
    golf_spaces::Tolerance::given(tol_b).map_err(|error| BlendSkipped {
        entity: Entity::Face(b),
        error: error.into(),
    })?;
    let tol = tol_a.max(tol_b);
    golf_core::intersect::on_one_surface(ga, gb, tol).map_err(|error| BlendSkipped {
        entity: Entity::Face(a),
        error: error.into(),
    })
}

fn is_full_turn_fillet_ring_located(
    part: &Part,
    torus_faces: &BTreeSet<FaceKey>,
) -> Result<bool, BlendSkipped> {
    let Some(&first) = torus_faces.first() else {
        return Ok(false);
    };
    for &key in torus_faces {
        let query = part.face(key).map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?;
        let Surface::Torus(t) = query.record().surface_local().geometry.as_ref() else {
            return Ok(false);
        };
        let Some((lo, hi)) = query.parameter_box().map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?
        else {
            return Ok(false);
        };
        if (hi.y - lo.y) / t.minor_radius() + WHOLE_TURN > TAU {
            return Ok(false);
        }
    }
    if torus_faces.len() > 1 && combined_tube_span(part, torus_faces)? + WHOLE_TURN > TAU {
        return Ok(false);
    }
    let torus_query = part.face(first).map_err(|error| BlendSkipped {
        entity: Entity::Face(first),
        error: error.into(),
    })?;
    let Some(torus_axis) = torus_query.axis_local().map_err(|error| BlendSkipped {
        entity: Entity::Face(first),
        error: error.into(),
    })?
    else {
        return Ok(false);
    };
    let torus_bounds = torus_query.bounds_local().map_err(|error| BlendSkipped {
        entity: Entity::Face(first),
        error: error.into(),
    })?;
    let torus_tol = torus_query.record().tolerance();
    let mut has_coaxial_side = false;
    let mut has_square_plane = false;
    for &key in torus_faces {
        let list = part
            .face(key)
            .and_then(|q| q.neighbors_by_edge())
            .map_err(|error| BlendSkipped {
                entity: Entity::Face(key),
                error: error.into(),
            })?;
        for (edge, other) in list {
            if torus_faces.contains(&other) {
                continue;
            }
            let other_rec = part.face_record(other).map_err(|error| BlendSkipped {
                entity: Entity::Face(other),
                error: error.into(),
            })?;
            if !matches!(
                other_rec.surface_local().geometry.as_ref(),
                Surface::Cylinder(_) | Surface::Cone(_) | Surface::Plane(_)
            ) {
                continue;
            }
            let edge_rec = part.edge_record(edge).map_err(|error| BlendSkipped {
                entity: Entity::Edge(edge),
                error: error.into(),
            })?;
            if !matches!(
                edge_rec.shape(EDGE_ANGLE, EDGE_RADIUS),
                (CurveKind::Circle, Some(_))
            ) {
                continue;
            }
            if !edge_is_smooth(part, edge).map_err(|error| BlendSkipped {
                entity: Entity::Edge(edge),
                error,
            })? {
                continue;
            }
            let Some(circle_axis) =
                edge_rec
                    .axis_local(EDGE_ANGLE, EDGE_RADIUS)
                    .map_err(|error| BlendSkipped {
                        entity: Entity::Edge(edge),
                        error: error.into(),
                    })?
            else {
                continue;
            };
            if !circle_axis.coaxial(
                &torus_axis,
                &torus_bounds,
                edge_rec.tolerance().max(torus_tol),
            ) {
                continue;
            }
            let other_query = part.face(other).map_err(|error| BlendSkipped {
                entity: Entity::Face(other),
                error: error.into(),
            })?;
            match other_query.record().surface_local().geometry.as_ref() {
                Surface::Cylinder(_) | Surface::Cone(_) => {
                    if torus_query
                        .is_coaxial_local(&other_query)
                        .map_err(|error| BlendSkipped {
                            entity: Entity::Face(other),
                            error: error.into(),
                        })?
                    {
                        has_coaxial_side = true;
                    }
                }
                Surface::Plane(_) => {
                    if let Some(frame) =
                        other_query
                            .plane_frame_local()
                            .map_err(|error| BlendSkipped {
                                entity: Entity::Face(other),
                                error: error.into(),
                            })?
                        && frame.z_dir.cross(torus_axis.direction()).length()
                            <= real::sin(SMOOTH_ANGLE)
                    {
                        has_square_plane = true;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(has_coaxial_side && has_square_plane)
}

fn is_split_whole_turn_located(part: &Part, start: FaceKey) -> Result<bool, BlendSkipped> {
    let start_is_torus = matches!(
        part.face_record(start)
            .map_err(|error| BlendSkipped {
                entity: Entity::Face(start),
                error: error.into(),
            })?
            .surface_local()
            .geometry
            .as_ref(),
        Surface::Torus(_)
    );
    let mut visited = BTreeSet::from([start]);
    let mut queue = VecDeque::from([start]);
    while let Some(current) = queue.pop_front() {
        let list = part
            .face(current)
            .and_then(|q| q.neighbors_by_edge())
            .map_err(|error| BlendSkipped {
                entity: Entity::Face(current),
                error: error.into(),
            })?;
        for (edge, other) in list {
            if visited.contains(&other) {
                continue;
            }
            if !same_surface_pieces_located(part, current, other)? {
                continue;
            }
            if edge_is_smooth(part, edge).map_err(|error| BlendSkipped {
                entity: Entity::Edge(edge),
                error,
            })? {
                visited.insert(other);
                queue.push_back(other);
            }
        }
    }
    if visited.len() <= 1 {
        return Ok(false);
    }
    let span = combined_angular_span(part, &visited)?;
    if span + WHOLE_TURN <= TAU {
        if start_is_torus && combined_tube_span(part, &visited)? > MAX_TORUS_TUBE_SWEEP {
            return Ok(true);
        }
        return Ok(false);
    }
    if start_is_torus {
        return Ok(!is_full_turn_fillet_ring_located(part, &visited)?);
    }
    Ok(true)
}

fn combined_angular_span(part: &Part, faces: &BTreeSet<FaceKey>) -> Result<f64, BlendSkipped> {
    let Some(&base) = faces.first() else {
        return Ok(0.);
    };
    let base_rot = part
        .face_record(base)
        .map_err(|error| BlendSkipped {
            entity: Entity::Face(base),
            error: error.into(),
        })?
        .surface_local()
        .isometry
        .rotation();
    let base_x = base_rot * Vector3::X;
    let base_y = base_rot * Vector3::Y;
    let base_z = base_rot * Vector3::Z;
    let mut intervals = Vec::new();
    for &key in faces {
        let query = part.face(key).map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?;
        let Some(sweep) = query.angular_range().map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?
        else {
            continue;
        };
        if sweep + WHOLE_TURN > TAU {
            return Ok(TAU);
        }
        let Some((lo, hi)) = query.parameter_box().map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?
        else {
            continue;
        };
        let per_radian = match query.record().surface_local().geometry.as_ref() {
            Surface::Cylinder(c) => c.radius(),
            Surface::Torus(t) => t.major_radius(),
            _ => continue,
        };
        let (theta_lo, theta_hi) = (lo.x / per_radian, hi.x / per_radian);
        let rot = query.record().surface_local().isometry.rotation();
        let f_x = rot * Vector3::X;
        let f_z = rot * Vector3::Z;
        let offset = real::atan2(f_x.dot(base_y), f_x.dot(base_x));
        let (a, b) = match f_z.dot(base_z) >= 0. {
            true => (offset + theta_lo, offset + theta_hi),
            false => (offset - theta_hi, offset - theta_lo),
        };
        push_wrapped_interval(&mut intervals, a, b);
    }
    Ok(union_angle_span(intervals))
}

fn combined_tube_span(part: &Part, faces: &BTreeSet<FaceKey>) -> Result<f64, BlendSkipped> {
    let Some(&base) = faces.first() else {
        return Ok(0.);
    };
    let base_z = part
        .face_record(base)
        .map_err(|error| BlendSkipped {
            entity: Entity::Face(base),
            error: error.into(),
        })?
        .surface_local()
        .isometry
        .rotation()
        * Vector3::Z;
    let mut intervals = Vec::new();
    for &key in faces {
        let query = part.face(key).map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?;
        let Surface::Torus(t) = query.record().surface_local().geometry.as_ref() else {
            continue;
        };
        let Some((lo, hi)) = query.parameter_box().map_err(|error| BlendSkipped {
            entity: Entity::Face(key),
            error: error.into(),
        })?
        else {
            continue;
        };
        let (phi_lo, phi_hi) = (lo.y / t.minor_radius(), hi.y / t.minor_radius());
        let f_z = query.record().surface_local().isometry.rotation() * Vector3::Z;
        let (a, b) = match f_z.dot(base_z) >= 0. {
            true => (phi_lo, phi_hi),
            false => (-phi_hi, -phi_lo),
        };
        push_wrapped_interval(&mut intervals, a, b);
    }
    Ok(union_angle_span(intervals))
}

fn push_wrapped_interval(intervals: &mut Vec<(f64, f64)>, a: f64, b: f64) {
    let len = b - a;
    if len <= 0. {
        return;
    }
    if len + WHOLE_TURN > TAU {
        intervals.push((0., TAU));
        return;
    }
    let start = a.rem_euclid(TAU);
    if start + len <= TAU {
        intervals.push((start, start + len));
    } else {
        intervals.push((start, TAU));
        intervals.push((0., start + len - TAU));
    }
}

fn union_angle_span(mut intervals: Vec<(f64, f64)>) -> f64 {
    intervals.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (total, last) =
        intervals
            .into_iter()
            .fold(
                (0., None::<(f64, f64)>),
                |(total, current), (lo, hi)| match current {
                    Some((c_lo, c_hi)) if lo <= c_hi => (total, Some((c_lo, c_hi.max(hi)))),
                    Some((c_lo, c_hi)) => (total + (c_hi - c_lo), Some((lo, hi))),
                    None => (total, Some((lo, hi))),
                },
            );
    let total = total + last.map_or(0., |(lo, hi)| hi - lo);
    total.min(TAU)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::*;

    /// Coordinate tolerance, in mm, for locating test vertices and edges.
    const TEST_COORD_TOL: f64 = 1e-6;

    /// Tolerance, in mm, for comparing closed-form radii in tests.
    const TEST_RADIUS_TOL: f64 = 1e-9;

    /// Wire closure tolerance, in mm, for building test sketches.
    const TEST_SKETCH_TOL: f64 = 1e-9;

    fn move_part(part: &mut Part, by: Vector3) {
        part.edit(|op| op.move_by(&Isometry3::from_translation(by)))
            .expect("move part");
    }

    #[test]
    fn box_with_three_filleted_edges_at_a_corner_is_one_chain() {
        let (mut part, _) = crate::cuboid(10., 10., 10.).expect("cuboid");
        let corner = part
            .vertices()
            .find(|(_, v)| (v.point_local() - Point3::new(10., 10., 10.)).length() < TEST_COORD_TOL)
            .map(|(k, _)| k)
            .expect("top corner");
        let edges = part
            .vertex_edges(corner)
            .expect("corner edges")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(edges.len(), 3);
        crate::fillet(&mut part, &edges, 1.5).expect("corner fillet");

        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check face"))
            .collect::<Vec<_>>();
        assert_eq!(faces.len(), 4);
        assert!(faces.iter().all(|f| f.bend == Curvature::Convex));

        let (chains, skipped) = fillet_chains(&part, &faces);
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].faces.len(), 4);
        assert_eq!(chains[0].bend, Curvature::Convex);
        assert!((chains[0].min_radius - 1.5).abs() < TEST_RADIUS_TOL);
        assert!((chains[0].max_radius - 1.5).abs() < TEST_RADIUS_TOL);

        let sphere = faces
            .iter()
            .find(|f| matches!(f.kind, FilletKind::Spherical { .. }))
            .expect("corner sphere")
            .face;
        let sphere_neighbors = part
            .face(sphere)
            .expect("sphere")
            .neighbors_by_edge()
            .expect("neighbors");
        assert_eq!(sphere_neighbors.len(), 3);
        for (edge, other) in sphere_neighbors {
            assert!(
                continues_fillet_chain(&part, edge, sphere, other).expect("continues"),
                "sphere should continue chain into {other:?}"
            );
        }
    }

    #[test]
    fn split_bore_is_not_a_fillet() {
        let (mut part, _) = crate::cuboid(20., 20., 10.).expect("cuboid");
        let (mut hole, _) = crate::cylinder(3., 20.).expect("cylinder");
        move_part(&mut hole, Vector3::new(10., 10., -5.));
        crate::boolean(&mut part, &hole, crate::BooleanOp::Cut).expect("bore");
        let (mut cutter, _) = crate::cuboid(10., 20., 10.).expect("cutter");
        move_part(&mut cutter, Vector3::new(10., 0., 0.));
        crate::imprint(&mut part, &cutter).expect("imprint");

        let cylinders = part
            .faces()
            .filter(|(_, f)| matches!(f.surface_local().geometry.as_ref(), Surface::Cylinder(_)))
            .map(|(k, _)| k)
            .collect::<Vec<_>>();
        assert_eq!(cylinders.len(), 2);
        for c in &cylinders {
            assert_eq!(fillet_face(&part, *c).expect("check"), None);
        }
        for (edge, other) in part
            .face(cylinders[0])
            .expect("half 0")
            .neighbors_by_edge()
            .expect("neighbors")
        {
            if other == cylinders[1] {
                assert!(!continues_fillet_chain(&part, edge, cylinders[0], other).expect("check"));
            }
        }
    }

    #[test]
    fn split_fillet_is_still_a_fillet_and_joins_into_one_chain() {
        let (mut part, _) = crate::cuboid(10., 10., 10.).expect("cuboid");
        let edge = part
            .edges()
            .find(|(_, e)| {
                let p = e.point_at_share_local(0.5);
                (p.x - 10.).abs() < TEST_COORD_TOL && (p.z - 10.).abs() < TEST_COORD_TOL
            })
            .map(|(k, _)| k)
            .expect("top edge");
        crate::fillet(&mut part, &[edge], 1.5).expect("fillet");
        let (mut cutter, _) = crate::cuboid(10., 5., 10.).expect("cutter");
        move_part(&mut cutter, Vector3::new(0., 5., 0.));
        crate::imprint(&mut part, &cutter).expect("imprint");

        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        assert_eq!(faces.len(), 2);
        let (chains, skipped) = fillet_chains(&part, &faces);
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].faces.len(), 2);
    }

    #[test]
    fn hole_entry_round_is_a_convex_full_turn_fillet_ring() {
        let (mut part, _) = crate::cuboid(20., 20., 10.).expect("cuboid");
        let (mut hole, _) = crate::cylinder(3., 20.).expect("cylinder");
        move_part(&mut hole, Vector3::new(10., 10., -5.));
        crate::boolean(&mut part, &hole, crate::BooleanOp::Cut).expect("bore");
        let top_rim = part
            .edges()
            .find(|(_, e)| {
                (e.point_at_share_local(0.5).z - 10.).abs() < TEST_COORD_TOL
                    && e.shape(EDGE_ANGLE, EDGE_RADIUS).0 == CurveKind::Circle
            })
            .map(|(k, _)| k)
            .expect("top rim");
        crate::fillet(&mut part, &[top_rim], 1.).expect("entry fillet");

        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].bend, Curvature::Convex);
        assert!(matches!(
            faces[0].kind,
            FilletKind::Toroidal { minor_radius, .. } if (minor_radius - 1.).abs() < TEST_RADIUS_TOL
        ));
    }

    #[test]
    fn boss_base_round_is_a_concave_full_turn_fillet_ring() {
        let (mut part, _) = crate::cuboid(20., 20., 5.).expect("cuboid");
        let (mut boss, _) = crate::cylinder(3., 6.).expect("cylinder");
        move_part(&mut boss, Vector3::new(10., 10., 5.));
        crate::boolean(&mut part, &boss, crate::BooleanOp::Fuse).expect("boss");
        let base_rim = part
            .edges()
            .find(|(_, e)| {
                (e.point_at_share_local(0.5).z - 5.).abs() < TEST_COORD_TOL
                    && e.shape(EDGE_ANGLE, EDGE_RADIUS).0 == CurveKind::Circle
            })
            .map(|(k, _)| k)
            .expect("base rim");
        crate::fillet(&mut part, &[base_rim], 1.).expect("base fillet");

        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].bend, Curvature::Concave);
        assert!(matches!(
            faces[0].kind,
            FilletKind::Toroidal { minor_radius, .. } if (minor_radius - 1.).abs() < TEST_RADIUS_TOL
        ));
    }

    #[test]
    fn standalone_torus_is_not_a_fillet() {
        let (part, _) = crate::torus(5., 1.).expect("torus");
        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        assert!(faces.is_empty());
    }

    #[test]
    fn rounded_split_bore_reports_only_the_ring() {
        let (mut part, _) = crate::cuboid(20., 20., 10.).expect("cuboid");
        let (mut hole, _) = crate::cylinder(3., 20.).expect("cylinder");
        move_part(&mut hole, Vector3::new(10., 10., -5.));
        crate::boolean(&mut part, &hole, crate::BooleanOp::Cut).expect("bore");
        let top_rim = part
            .edges()
            .find(|(_, e)| {
                (e.point_at_share_local(0.5).z - 10.).abs() < TEST_COORD_TOL
                    && e.shape(EDGE_ANGLE, EDGE_RADIUS).0 == CurveKind::Circle
            })
            .map(|(k, _)| k)
            .expect("top rim");
        crate::fillet(&mut part, &[top_rim], 1.).expect("entry fillet");
        let (mut cutter, _) = crate::cuboid(10., 20., 10.).expect("cutter");
        move_part(&mut cutter, Vector3::new(10., 0., 0.));
        crate::imprint(&mut part, &cutter).expect("imprint");

        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        let (chains, skipped) = fillet_chains(&part, &faces);
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].bend, Curvature::Convex);
        assert!((chains[0].min_radius - 1.).abs() < TEST_RADIUS_TOL);
        assert!((chains[0].max_radius - 1.).abs() < TEST_RADIUS_TOL);
        assert!(chains[0].faces.iter().all(|&f| matches!(
            part.face_record(f).expect("face").surface_local().geometry.as_ref(),
            Surface::Torus(_)
        )));
    }

    fn revolved_tube(major_radius: f64, minor_radius: f64, angle: f64) -> Part {
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.circle(golf_spaces::Point2::new(major_radius, 0.), minor_radius);
        let region =
            golf_sketch::regions(&golf_sketch::wires(&sketch, TEST_SKETCH_TOL).expect("wires"))
                .pop()
                .expect("circle region");
        let upright =
            golf_core::geometry::isometry_from_axes(Vector3::ZERO, -Vector3::Y, Vector3::X)
                .expect("upright frame");
        let axis = crate::Axis {
            origin: golf_spaces::Point2::ZERO,
            direction: golf_spaces::Vector2::Y,
        };
        crate::revolve(&region, &upright, axis, angle)
            .expect("revolved tube")
            .0
    }

    #[test]
    fn pipe_elbow_one_face_and_split_in_two_and_bent_bar_report_no_fillet() {
        // 90-degree pipe elbow (one torus face, full tube sweep = TAU).
        let elbow = revolved_tube(6., 2., core::f64::consts::FRAC_PI_2);
        let tori = elbow
            .faces()
            .filter(|(_, f)| matches!(f.surface_local().geometry.as_ref(), Surface::Torus(_)))
            .map(|(k, _)| k)
            .collect::<Vec<_>>();
        assert_eq!(tori.len(), 1);
        assert_eq!(fillet_shape(&elbow, tori[0]).expect("shape"), None);
        assert_eq!(fillet_bend(&elbow, tori[0]).expect("bend"), None);
        assert_eq!(fillet_face(&elbow, tori[0]).expect("face"), None);

        // Pipe elbow split along z = 0 into two half-tubes (tube sweep = PI each).
        let mut split_elbow = elbow;
        let (mut splitter, _) = crate::cuboid(20., 20., 10.).expect("splitter");
        move_part(&mut splitter, Vector3::new(-10., -10., 0.));
        crate::imprint(&mut split_elbow, &splitter).expect("imprint elbow");
        let split_tori = split_elbow
            .faces()
            .filter(|(_, f)| matches!(f.surface_local().geometry.as_ref(), Surface::Torus(_)))
            .map(|(k, _)| k)
            .collect::<Vec<_>>();
        assert_eq!(split_tori.len(), 2);
        for key in split_tori {
            assert_eq!(fillet_shape(&split_elbow, key).expect("shape"), None);
            assert_eq!(fillet_bend(&split_elbow, key).expect("bend"), None);
            assert_eq!(fillet_face(&split_elbow, key).expect("face"), None);
        }

        // 180-degree bent round bar.
        let bent_bar = revolved_tube(6., 1.5, PI);
        for (key, _) in bent_bar.faces() {
            assert_eq!(fillet_face(&bent_bar, key).expect("face"), None);
        }
    }

    #[test]
    fn three_split_torus_pieces_exceeding_tube_sweep_limit_report_no_fillet() {
        // Three 70-degree circular arcs around (6, 0) of radius 2 (total 210 degrees > half turn),
        // revolved 90 degrees about Y so each torus piece passes fillet_shape alone but their
        // combined tube sweep excludes all three.
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        let centre = golf_spaces::Point2::new(6., 0.);
        let step = 70.0_f64.to_radians();
        let start_angle = -105.0_f64.to_radians();
        let pt = |a: f64| centre + golf_spaces::Vector2::new(2. * real::cos(a), 2. * real::sin(a));
        for k in 0..3 {
            let a0 = start_angle + k as f64 * step;
            sketch.arc(centre, pt(a0), step).expect("70-degree arc");
        }
        sketch.segment(pt(start_angle + 3. * step), centre);
        sketch.segment(centre, pt(start_angle));
        let region =
            golf_sketch::regions(&golf_sketch::wires(&sketch, TEST_SKETCH_TOL).expect("wires"))
                .pop()
                .expect("sector region");
        let upright =
            golf_core::geometry::isometry_from_axes(Vector3::ZERO, -Vector3::Y, Vector3::X)
                .expect("upright frame");
        let axis = crate::Axis {
            origin: golf_spaces::Point2::ZERO,
            direction: golf_spaces::Vector2::Y,
        };
        let (part, _) =
            crate::revolve(&region, &upright, axis, core::f64::consts::FRAC_PI_2).expect("revolve");
        let tori = part
            .faces()
            .filter(|(_, f)| matches!(f.surface_local().geometry.as_ref(), Surface::Torus(_)))
            .map(|(k, _)| k)
            .collect::<Vec<_>>();
        assert_eq!(tori.len(), 3);
        let mut raw_faces = Vec::new();
        for &key in &tori {
            let (kind, sweep) = fillet_shape(&part, key)
                .expect("shape")
                .expect("each 70-degree piece passes fillet_shape alone");
            let bend = fillet_bend(&part, key).expect("bend").expect("bend");
            assert_eq!(fillet_face(&part, key).expect("combined check"), None);
            raw_faces.push(FilletFace {
                face: key,
                kind,
                sweep,
                bend,
            });
        }
        let (chains, skipped) = fillet_chains(&part, &raw_faces);
        assert!(skipped.is_empty(), "{skipped:?}");
        assert!(
            chains.is_empty(),
            "combined 210-degree tube must not be a fillet: {chains:?}"
        );
    }

    #[test]
    fn failing_face_in_fillet_chains_is_skipped_without_dropping_valid_chain() {
        let (mut part, _) = crate::cuboid(10., 10., 10.).expect("cuboid");
        let edge = part
            .edges()
            .find(|(_, e)| {
                let p = e.point_at_share_local(0.5);
                (p.x - 10.).abs() < TEST_COORD_TOL && (p.z - 10.).abs() < TEST_COORD_TOL
            })
            .map(|(k, _)| k)
            .expect("top edge");
        crate::fillet(&mut part, &[edge], 1.5).expect("fillet");
        let mut faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        assert_eq!(faces.len(), 1);
        let valid = faces[0].face;
        let (mut edited, _) = part.fork().expect("fork");
        let other_edge = edited
            .edges()
            .find(|(_, e)| {
                let p = e.point_at_share_local(0.5);
                p.x.abs() < TEST_COORD_TOL && (p.z - 10.).abs() < TEST_COORD_TOL
            })
            .map(|(k, _)| k)
            .expect("opposite top edge");
        crate::fillet(&mut edited, &[other_edge], 1.5).expect("second fillet");
        let missing = edited
            .faces()
            .find(|(k, _)| part.face_record(*k).is_err())
            .map(|(k, _)| k)
            .expect("face absent from original part");
        faces.push(FilletFace {
            face: missing,
            kind: FilletKind::Cylindrical { radius: 1.5 },
            sweep: Some(core::f64::consts::FRAC_PI_2),
            bend: Curvature::Convex,
        });

        let (chains, skipped) = fillet_chains(&part, &faces);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].faces, vec![valid]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].entity, Entity::Face(missing));
    }

    #[test]
    fn failure_inside_a_fillet_chain_drops_whole_chain_and_keeps_independent_chains() {
        // Build a 3-piece chain A-F-B on the +X top edge plus an independent fillet D on the -X
        // top edge. Failing F drops A, F and B (never reporting A or B alone), while keeping D.
        let (mut part, _) = crate::cuboid(10., 12., 10.).expect("cuboid");
        let top_x_edges = part
            .edges()
            .filter(|(_, e)| {
                let p = e.point_at_share_local(0.5);
                (p.z - 10.).abs() < TEST_COORD_TOL
                    && ((p.x - 10.).abs() < TEST_COORD_TOL || p.x.abs() < TEST_COORD_TOL)
            })
            .map(|(k, _)| k)
            .collect::<Vec<_>>();
        assert_eq!(top_x_edges.len(), 2);
        crate::fillet(&mut part, &top_x_edges, 1.5).expect("two fillets");
        for y in [4., 8.] {
            let (mut cutter, _) = crate::cuboid(5., 4., 10.).expect("cutter");
            move_part(&mut cutter, Vector3::new(5., y, 0.));
            crate::imprint(&mut part, &cutter).expect("imprint +X fillet");
        }
        let faces = part
            .faces()
            .filter_map(|(k, _)| fillet_face(&part, k).expect("check"))
            .collect::<Vec<_>>();
        let (base_chains, base_skipped) = fillet_chains(&part, &faces);
        assert!(base_skipped.is_empty());
        assert_eq!(base_chains.len(), 2);
        let chain_afb = base_chains
            .iter()
            .find(|c| c.faces.len() == 3)
            .expect("3-piece chain A-F-B");
        let indep = base_chains
            .iter()
            .find(|c| c.faces.len() == 1)
            .expect("independent chain D")
            .faces[0];
        let middle = chain_afb
            .faces
            .iter()
            .copied()
            .find(|&f| {
                part.face(f)
                    .expect("face")
                    .neighbors_by_edge()
                    .expect("neighbors")
                    .iter()
                    .filter(|(_, other)| chain_afb.faces.contains(other))
                    .count()
                    == 2
            })
            .expect("middle face F");
        let edge_af = part
            .face(middle)
            .expect("F")
            .neighbors_by_edge()
            .expect("neighbors")
            .into_iter()
            .find(|(_, other)| chain_afb.faces.contains(other))
            .expect("edge A-F")
            .0;

        let synthetic_err = || BlendError::Relation(RelationError::NotTwoFaces);

        // 1. Failure in neighbors_by_edge on middle face F drops A, F and B; keeps D.
        let (chains, skipped) = fillet_chains_with(
            &part,
            &faces,
            is_split_whole_turn_located,
            |p, k| {
                if k == middle {
                    return Err(BlendSkipped {
                        entity: Entity::Face(middle),
                        error: synthetic_err(),
                    });
                }
                p.face(k)
                    .and_then(|q| q.neighbors_by_edge())
                    .map_err(|error| BlendSkipped {
                        entity: Entity::Face(k),
                        error: error.into(),
                    })
            },
            joins_fillet_chain_located,
        );
        assert_eq!(
            chains.len(),
            1,
            "only independent chain D should survive: {chains:?}"
        );
        assert_eq!(chains[0].faces, vec![indep]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].entity, Entity::Face(middle));

        // 2. Failure in is_split_whole_turn_located on middle face F drops A, F and B; keeps D.
        let (chains, skipped) = fillet_chains_with(
            &part,
            &faces,
            |p, k| {
                if k == middle {
                    return Err(BlendSkipped {
                        entity: Entity::Face(middle),
                        error: synthetic_err(),
                    });
                }
                is_split_whole_turn_located(p, k)
            },
            |p, k| {
                p.face(k)
                    .and_then(|q| q.neighbors_by_edge())
                    .map_err(|error| BlendSkipped {
                        entity: Entity::Face(k),
                        error: error.into(),
                    })
            },
            joins_fillet_chain_located,
        );
        assert_eq!(
            chains.len(),
            1,
            "only independent chain D should survive: {chains:?}"
        );
        assert_eq!(chains[0].faces, vec![indep]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].entity, Entity::Face(middle));

        // 3. Failure in joins_fillet_chain_located on edge A-F drops A, F and B; keeps D.
        let (chains, skipped) = fillet_chains_with(
            &part,
            &faces,
            is_split_whole_turn_located,
            |p, k| {
                p.face(k)
                    .and_then(|q| q.neighbors_by_edge())
                    .map_err(|error| BlendSkipped {
                        entity: Entity::Face(k),
                        error: error.into(),
                    })
            },
            |p, e, a, b| {
                if e == edge_af {
                    return Err(BlendSkipped {
                        entity: Entity::Edge(edge_af),
                        error: synthetic_err(),
                    });
                }
                joins_fillet_chain_located(p, e, a, b)
            },
        );
        assert_eq!(
            chains.len(),
            1,
            "only independent chain D should survive: {chains:?}"
        );
        assert_eq!(chains[0].faces, vec![indep]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].entity, Entity::Edge(edge_af));
    }

    #[test]
    fn keyhole_chamber_and_coaxial_short_arc_are_not_fillets_while_aligned_half_cylinders_stay() {
        use golf_spaces::Isometry3;
        use golf_spaces::Point2;

        // Build a plate with a keyhole chamber (r = 6 centred at (20, 20)) opened on two sides:
        // a slot along +X (width 6) and a narrower notch on the opposite side offset in +Y, leaving
        // one wide cylindrical arc (> 190 deg) and one short arc (< 60 deg) on the exact same
        // r = 6 cylinder.
        let mut plate = crate::cuboid(40., 40., 10.).expect("plate").0;
        let mut chamber = crate::cylinder(6., 20.).expect("chamber").0;
        chamber
            .edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(20., 20., -5.))))
            .expect("move chamber");
        crate::boolean(&mut plate, &chamber, crate::BooleanOp::Cut).expect("cut chamber");
        let mut slot = crate::cuboid(16., 6., 20.).expect("slot").0;
        slot.edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(20., 17., -5.))))
            .expect("move slot");
        crate::boolean(&mut plate, &slot, crate::BooleanOp::Cut).expect("cut slot");
        let mut notch = crate::cuboid(4., 12., 20.).expect("notch").0;
        notch
            .edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(16., 20., -5.))))
            .expect("move notch");
        crate::boolean(&mut plate, &notch, crate::BooleanOp::Cut).expect("cut notch");

        let cyls: Vec<(FaceKey, f64)> = plate
            .faces()
            .filter_map(|(k, rec)| {
                let Surface::Cylinder(c) = rec.surface_local().geometry.as_ref() else {
                    return None;
                };
                if (c.radius() - 6.).abs() > 1e-3 {
                    return None;
                }
                let sweep = plate
                    .face(k)
                    .expect("face")
                    .angular_range()
                    .expect("range")?;
                Some((k, sweep))
            })
            .collect();
        assert_eq!(
            cyls.len(),
            2,
            "keyhole splits cylinder into two arcs: {cyls:?}"
        );
        let wide = cyls
            .iter()
            .find(|(_, s)| *s > MAX_CYLINDER_SWEEP)
            .expect("one arc turns past half a turn");
        let short = cyls
            .iter()
            .find(|(_, s)| *s < PI / 2.)
            .expect("one arc is short on the same cylinder");

        assert_eq!(fillet_shape(&plate, wide.0).expect("wide shape"), None);
        assert_eq!(fillet_face(&plate, wide.0).expect("wide face"), None);
        assert!(
            fillet_shape(&plate, short.0)
                .expect("short shape")
                .is_some(),
            "short arc alone has cylinder fillet shape"
        );
        assert!(
            shares_wide_cylinder(&plate, short.0).expect("shares wide"),
            "short arc shares cylinder with wide chamber arc"
        );
        assert_eq!(
            fillet_face(&plate, short.0).expect("short face"),
            None,
            "short coaxial arc of keyhole chamber is not a fillet"
        );

        // Two aligned half cylinders (180 deg each) on the same axis separated along Z stay
        // fillets and do not reject each other.
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.segment(Point2::new(0., 0.), Point2::new(10., 0.));
        sketch
            .arc(Point2::new(10., 3.), Point2::new(10., 0.), PI)
            .expect("half circle");
        sketch.segment(Point2::new(10., 6.), Point2::new(0., 6.));
        sketch.segment(Point2::new(0., 6.), Point2::new(0., 0.));
        let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("wires"))
            .into_iter()
            .next()
            .expect("region");
        let (mut bar, _) = crate::extrude(&region, &Isometry3::IDENTITY, 12.).expect("bar");
        let mut mid_cut = crate::cuboid(10., 10., 4.).expect("mid cut").0;
        mid_cut
            .edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(8., -2., 4.))))
            .expect("move mid cut");
        crate::boolean(&mut bar, &mid_cut, crate::BooleanOp::Cut).expect("cut middle");

        let halves: Vec<FaceKey> = bar
            .faces()
            .filter_map(|(k, rec)| {
                matches!(rec.surface_local().geometry.as_ref(), Surface::Cylinder(_)).then_some(k)
            })
            .collect();
        assert_eq!(halves.len(), 2, "two aligned half-cylinder faces");
        for key in halves {
            assert!(
                !shares_wide_cylinder(&bar, key).expect("aligned half check"),
                "aligned half cylinders must not reject each other"
            );
            assert!(
                fillet_face(&bar, key).expect("half fillet").is_some(),
                "half cylinder stays a fillet"
            );
        }
    }
}
