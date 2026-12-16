/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Offsets, shells and drafts of parts, by moving their faces' surfaces.

use core::f64::consts::FRAC_PI_2;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::CanalRecord;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Extrusion;
use golf_core::geometry::GeometryError;
use golf_core::geometry::HermiteFrame;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::OffsetParameters;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::offset_extrusion;
use golf_core::geometry::offset_surface;
use golf_core::part::EdgeKey;
use golf_core::part::FaceDomain;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_surfacing::Canal;
use golf_surfacing::Through;
use itertools::Itertools;

use crate::BooleanOp;
use crate::OpError;
use crate::PARALLEL;
use crate::check::Empty;
use crate::check::validate;
use crate::orient;
use crate::planar::Flat;
use crate::planar::flat;
use crate::replane::replane;
use crate::resurface::Move;
use crate::resurface::NewFace;
use crate::resurface::resurface;

fn flat_or_unsupported(part: &Part, f: FaceKey) -> Result<Flat, OpError> {
    flat(part, f).ok_or(OpError::Unsupported("moving a face that is not a plane"))
}

/// Whether every face is a plane and every edge a line, which the planes' own code moves.
fn of_planes(part: &Part) -> bool {
    part.faces().all(|(f, _)| flat(part, f).is_some())
        && part.edges().all(|(e, _)| crate::planar::is_line(part, e))
}

/// Face `f`'s surface moved out along its outward normal by `distance`, in where negative.
fn offset_face(part: &Part, f: FaceKey, distance: f64) -> Result<NewFace, OpError> {
    let moved = moved_surface(part, f, distance)?;
    Ok(NewFace {
        surface: Arc::new(moved.surface),
        same: moved.same,
        moves: Move::Offset(distance),
    })
}

/// A face's surface moved along the face's normal, in its owner's frame.
pub(crate) struct MovedSurface {
    pub surface: Placed<Surface>,
    /// From the face's parameters to the moved surface's.
    pub parameters: OffsetParameters,
    /// Whether the moved face's normal is the moved surface's.
    pub same: bool,
}

/// Face `f`'s surface moved out along its outward normal by `distance`, in where negative.
pub(crate) fn moved_surface(
    part: &Part,
    f: FaceKey,
    distance: f64,
) -> Result<MovedSurface, OpError> {
    let rec = part.face(f)?;
    let s = rec.surface_local();
    if let Surface::Nurbs(nurbs) = s.as_geometry()
        && let Some(record) = nurbs.canal()
        && !nurbs.chords()
    {
        let (uv, p) = rec
            .point_inside_local()
            .ok_or(OpError::Invalid("moving a face with no point inside it"))?;
        let n = rec.surface_normal_at_local(p)?;
        let moved = moved_canal(
            record,
            uv,
            s.isometry.inverse_transform_point(p),
            s.isometry.inverse_transform_vector(n),
            distance,
        )?;
        let surface = Placed::new(moved, s.isometry);
        let same = orient::same_sense(&surface, p + n * distance, n)?;
        return Ok(MovedSurface {
            surface,
            parameters: OffsetParameters::IDENTITY,
            same,
        });
    }
    let domain = rec.domain()?;
    let FaceDomain::Parametric(d) = domain.as_ref() else {
        return Err(OpError::Unsupported("moving a face of triangles"));
    };
    let (lo, hi) = d
        .domain
        .parameter_box()
        .ok_or(OpError::Invalid("a face with no loops"))?;
    let along = if rec.same_sense() {
        distance
    } else {
        -distance
    };
    let range = [UVmm(lo), UVmm(hi)];
    let not_moved = |e| OpError::FaceNotMoved(f, e).in_part(part.key());
    let found = match s.as_geometry() {
        Surface::Extrusion(extrusion) if along != 0. => EXTRUSION_REACHES
            .iter()
            .map(|reach| {
                offset_extrusion(
                    extrusion,
                    along,
                    range,
                    [*reach, EXTRUSION_REACHES[0]].map(|r| r * along.abs()),
                )
            })
            .find_or_last(Result::is_ok)
            .unwrap_or(Err(GeometryError::UnsupportedOffset))
            .map_err(not_moved)?,
        _ => {
            let found = offset_surface(s.geometry.clone(), along, range, &OffsetOptions::default())
                .map_err(not_moved)?;
            // A cylinder, sphere or torus moved past its axis or centre is turned inside out.
            if found.parameters.translation() != Vector2::ZERO {
                return Err(OpError::Invalid("an offset past a face's axis or centre"));
            }
            found
        }
    };
    let surface = found.surface.moved(s.isometry)?;
    let (_, p) = rec
        .point_inside_local()
        .ok_or(OpError::Invalid("moving a face with no point inside it"))?;
    let n = rec.surface_normal_at_local(p)?;
    let same = orient::same_sense(&surface, p + n * distance, n)?;
    Ok(MovedSurface {
        surface,
        parameters: found.parameters,
        same,
    })
}

/// How far, as multiples of the distance, a moved extrusion is carried on past the ends of its
/// open NURBS section, tried in turn until the moved surface is regular, so that the faces at its
/// ends, moved, meet it. It is carried on past its face along its axis by the first.
const EXTRUSION_REACHES: [f64; 3] = [4., 1., 0.];

/// How far, as multiples of the distance, a moved canal's surface runs on past its ends, tried in
/// turn until its radius stays positive there.
const CANAL_REACHES: [f64; 2] = [2., 1.];

/// The surface of a canal face moved out along its outward `normal` by `distance`: the canal of
/// the same balls' centres with each radius larger by `distance` where `normal`, at the face's
/// `point` of parameters `uv`, points away from the centres, and smaller where it points towards
/// them, in the same parameters, running on past its ends by up to [`CANAL_REACHES`] times the
/// distance. `point` and `normal` are in the surface's frame. Refuses a move that would not leave
/// every radius positive.
fn moved_canal(
    record: &CanalRecord,
    uv: UVmm,
    point: Point3,
    normal: Vector3,
    distance: f64,
) -> Result<Surface, OpError> {
    let (canal, pieces) = Canal::from_record(record)?;
    let s = uv.0.x;
    let (_, _, radius) = pieces
        .iter()
        .find(|(a, b, _)| *a <= s && s <= *b)
        .or(pieces.first())
        .ok_or(OpError::Invalid("a canal of no pieces"))?;
    let by = match (point - canal.centre(s, radius.at(s))).dot(normal) > 0. {
        true => distance,
        false => -distance,
    };
    let grown = pieces
        .iter()
        .map(|(a, b, r)| (*a, *b, r.grown(by)))
        .collect::<Vec<_>>();
    if !grown.iter().all(|(a, b, r)| r.is_positive(*a, *b)) {
        return Err(OpError::Invalid(
            "an offset that would leave a law fillet's radius not positive",
        ));
    }
    // The faces at the canal's ends may move out along its line, so its surface runs on past
    // its ends as far as its radius stays positive.
    let last = grown.len() - 1;
    let grown = CANAL_REACHES
        .iter()
        .map(|reach| {
            let mut longer = grown.clone();
            longer[0].0 -= reach * distance.abs();
            longer[last].1 += reach * distance.abs();
            longer
        })
        .find(|longer| {
            [&longer[0], &longer[last]]
                .iter()
                .all(|(a, b, r)| r.is_positive(*a, *b))
        })
        .unwrap_or(grown);
    let canal = canal.grown(by);
    let refs = grown
        .iter()
        .map(|(a, b, r)| (*a, *b, r))
        .collect::<Vec<_>>();
    let surface = NurbsSurface::with_canal(canal.surface(&refs)?, canal.record(&refs))?;
    Ok(Surface::Nurbs(surface))
}

/// Face `f` turned by the draft: a plane about where it meets the neutral plane, a cylinder along
/// the neutral plane's direction into a cone, and an extrusion along it into a sweep of a leaning
/// line.
fn draft_face(
    part: &Part,
    f: FaceKey,
    neutral: &Through,
    up: Vector3,
    angle: f64,
) -> Result<NewFace, OpError> {
    let rec = part.face(f)?;
    let s = rec.surface_local();
    let (uv, p) = rec
        .point_inside_local()
        .ok_or(OpError::Invalid("drafting a face with no point inside it"))?;
    let n = rec.surface_normal_at_local(p)?;
    let moves = Move::Draft {
        origin: neutral.point,
        up,
        tan: real::tan(angle),
    };
    let surface = match s.as_geometry() {
        Surface::Plane(_) => {
            let plane = drafted_plane(part, f, neutral, up, angle)?;
            let x = s.isometry.rotation() * Vector3::X;
            let (geometry, isometry) = Plane::about(plane.point, plane.normal, x)?;
            Placed::new(Surface::Plane(geometry), golf_spaces::Rigid::new(isometry)?)
        }
        Surface::Cylinder(c) => {
            let axis = s.isometry.rotation() * Vector3::Z;
            if axis.cross(up).length() > PARALLEL {
                return Err(OpError::Unsupported(
                    "drafting a cylinder whose axis is not along the neutral plane's direction",
                ));
            }
            let origin = s.isometry * golf_spaces::Point3::ZERO;
            let centre = origin + up * (neutral.point - origin).dot(up);
            // Narrowing going up where the face looks away from the axis, widening where it looks
            // towards it.
            let away = (p - centre).dot(n) > 0.;
            let half = if away { -angle } else { angle };
            let (cone, isometry) = Cone::about(
                centre,
                up,
                s.isometry.rotation() * Vector3::X,
                c.radius(),
                half,
            )?;
            Placed::new(Surface::Cone(cone), golf_spaces::Rigid::new(isometry)?)
        }
        Surface::Extrusion(extrusion) => {
            let tan = real::tan(angle);
            let sweep =
                drafted_extrusion(part, f, extrusion, s.isometry, neutral, up, tan, (uv, n))?;
            Placed::new(Surface::from(sweep), Rigid::IDENTITY)
        }
        _ => {
            return Err(OpError::Unsupported(
                "drafting a face that is not a plane, a cylinder or an extrusion",
            ));
        }
    };
    let moved = moves.point(part, f, p)?;
    let same = orient::same_sense(&surface, moved, n)?;
    Ok(NewFace {
        surface: Arc::new(surface),
        same,
        moves,
    })
}

/// How far a drafted extrusion's section is carried on past each end, as multiples of the most the
/// draft moves the face across its axis, and its leaning line past the face's heights, as shares
/// of them, tried in turn until the sweep is proven regular, so that turned faces at its ends meet
/// it.
const DRAFT_REACHES: [[f64; 2]; 3] = [[4., 0.25], [1., 0.25], [0., 0.]];

/// The most samples of the frame along a drafted extrusion's section, halving the steps where the
/// frame between them is not proven.
const MOST_FRAME_SAMPLES: usize = 256;

/// Extrusion face `f`, placed by `isometry`, turned by the draft: in the frame whose x is `up` all
/// along the section where the extrusion meets the neutral plane, the line through the section
/// leaning in by `tan` per unit of height above it. The section is carried on past its ends, and
/// the line past the face's heights, by [`DRAFT_REACHES`]. Refuses an extrusion whose axis is not
/// along `up`. `uv` and `n` are a point's parameters inside the face and its outward normal
/// there.
#[expect(
    clippy::too_many_arguments,
    reason = "the face, its surface and the draft"
)]
fn drafted_extrusion(
    part: &Part,
    f: FaceKey,
    extrusion: &Extrusion,
    isometry: Rigid<Isometry<3>>,
    neutral: &Through,
    up: Vector3,
    tan: f64,
    (uv, n): (UVmm, Vector3),
) -> Result<Sweep, OpError> {
    let axis = isometry.rotation() * Vector3::Z;
    if axis.cross(up).length() > PARALLEL {
        return Err(OpError::Unsupported(
            "drafting an extrusion whose axis is not along the neutral plane's direction",
        ));
    }
    let rec = part.face(f)?;
    let domain = rec.domain()?;
    let FaceDomain::Parametric(d) = domain.as_ref() else {
        return Err(OpError::Unsupported("drafting a face of triangles"));
    };
    let (lo, hi) = d
        .domain
        .parameter_box()
        .ok_or(OpError::Invalid("a face with no loops"))?;
    // A sweep's path has ends, so it cannot go all the way round a closed section.
    if let Some(period) = extrusion.periods()[0]
        && rounding::is_whole_period(lo.x, hi.x, period)
    {
        return Err(OpError::Unsupported(
            "drafting an extrusion face all the way round its closed section",
        ));
    }
    // Heights above the neutral plane, along `up`, of the face's lowest and highest `v`.
    let neutral_v = isometry.inverse_transform_point(neutral.point).z;
    let rising = axis.dot(up).signum();
    let [a, b] = [lo.y, hi.y].map(|v| (v - neutral_v) * rising);
    let [low, high] = [a.min(b), a.max(b)];
    // The frame's y is the section's tangent × `up`, along the face's outward normal or against
    // it, and the face's points move in.
    let tangent = isometry.rotation() * extrusion.derivatives(uv)[0];
    let lean = match tangent.cross(up).dot(n) > 0. {
        true => -tan,
        false => tan,
    };
    DRAFT_REACHES
        .iter()
        .map(|&[along, past]| {
            let margin = past * (high - low);
            let heights = [low - margin, high + margin];
            let carry = along * tan.abs() * heights[0].abs().max(heights[1].abs());
            let section = match extrusion.section() {
                Curve::Nurbs(section) if carry > 0. && !section.spline().knots().is_closed() => {
                    // Carried on in its end spans, with no knot at its old ends, the section's
                    // curvature does not jump there.
                    let longer = section.spline().extended(carry, carry)?;
                    Curve::Nurbs(NurbsCurve::new(longer)?)
                }
                section => section.clone(),
            };
            let longer = Extrusion::from_placed(section, extrusion.placed())?;
            let (curve, profile) = longer.profile().ok_or(OpError::Unsupported(
                "drafting an extrusion whose section cannot be moved into space",
            ))?;
            let raised = Rigid::new(profile)?.translated(Vector3::Z * neutral_v)?;
            let path = Placed::new(curve, isometry.compose(raised)?);
            let span = path.geometry.span();
            let frame = upright_frame(path, up)?;
            let [from, to] = heights;
            let (line, at) =
                Line::between(&Point2::new(from, lean * from), &Point2::new(to, lean * to))?;
            let line = Pcurve::new(Curve::Line(line), Rigid::new(at)?);
            Ok(Sweep::new(line, Arc::new(frame), [Umm(0.), Umm(span)])?)
        })
        .find_or_last(Result::is_ok)
        .unwrap_or(Err(OpError::Invalid("a draft with no reaches")))
}

/// The frame along `path` whose x is `up` all along it, through samples at the path's knots and
/// halfway between two samples where the frame between them is not proven.
fn upright_frame(path: Placed<Curve<Vector3>>, up: Vector3) -> Result<SweepFrame, OpError> {
    let span = path.geometry.span();
    let inside = match path.as_geometry() {
        Curve::Nurbs(n) => n
            .spline()
            .knots()
            .knots()
            .iter()
            .copied()
            .filter(|&u| 0. < u && u < span)
            .dedup()
            .collect_vec(),
        _ => Vec::new(),
    };
    let mut at = std::iter::once(0.)
        .chain(inside)
        .chain(std::iter::once(span))
        .collect_vec();
    while at.len() <= MOST_FRAME_SAMPLES {
        let samples = at.iter().map(|&u| (Umm(u), up)).collect_vec();
        match HermiteFrame::new(path.clone(), &samples) {
            Ok(frame) => return Ok(SweepFrame::interpolated(frame)),
            Err(GeometryError::FrameInterval { from, to }) => {
                at.insert(at.partition_point(|&u| u <= from), (from + to) / 2.);
            }
            Err(GeometryError::FrameSamples) => {
                return Err(OpError::Unsupported(
                    "drafting an extrusion whose section's curvature jumps",
                ));
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(OpError::Unsupported(
        "drafting an extrusion whose section turns too sharply to follow",
    ))
}

/// `part` with every face of its solids moved out by `distance`, or in where it is negative. The
/// edges the move opens between faces, convex ones going out and concave ones going in, are
/// rounded about where they were, and a corner whose edges all open becomes part of a sphere about
/// where it was. Each sheet moves along its faces' normals and stays a sheet, as
/// [`crate::thicken`] moves it.
///
/// # Errors
///
/// [`OpError::Invalid`] when `distance` is zero or not finite, the part has no body or sheet, moved
/// faces pass each other, or a face moves past its axis or centre. The same when a move leaves a
/// law fillet's radius not positive. [`OpError::Unsupported`] when a face is a mesh of triangles,
/// or moved faces meet along a curve that is not a line, a circle or the moved section of an
/// extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface cannot be
/// moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when an opened edge cannot be rounded or a record cannot be read.
pub fn offset(target: &mut Part, distance: f64) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_offset(operation, distance))
}

/// Moves every face of the part out by `distance`, in millimetres, as [`offset`] does, in the
/// caller's operation.
///
/// # Errors
///
/// [`OpError::Invalid`] when `distance` is zero or not finite, the part has no body or sheet, moved
/// faces pass each other, or a face moves past its axis or centre. The same when a move leaves a
/// law fillet's radius not positive. [`OpError::Unsupported`] when a face is a mesh of triangles,
/// or moved faces meet along a curve that is not a line, a circle or the moved section of an
/// extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface cannot be
/// moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when an opened edge cannot be rounded or a record cannot be read.
pub fn apply_offset(operation: &mut Operation, distance: f64) -> Result<(), OpError> {
    apply_offset_with(operation, distance, Opened::Rounded)
}

/// `part` with every face of its solids moved out by `distance`, or in where it is negative, and
/// each edge and vertex where its moved faces, extended, meet. A face the move shrinks to nothing
/// or past a neighbour, and a vertex whose moved faces do not meet in one point, are refused. Each
/// sheet moves as [`offset`] moves it, but a crease whose faces move apart is refused.
///
/// # Errors
///
/// [`OpError::Invalid`] when `distance` is zero or not finite, the part has no body or sheet, moved
/// faces pass each other, or a face moves past its axis or centre. The same when a move leaves a
/// law fillet's radius not positive. [`OpError::Unsupported`] when a face is a mesh of triangles,
/// or moved faces meet along a curve that is not a line, a circle or the moved section of an
/// extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface cannot be
/// moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::Invalid`] or [`OpError::Unsupported`] when the moved faces at a vertex do not meet in
/// one point. [`OpError::Unsupported`] when a sheet's faces move apart at a crease. Other errors
/// when a record cannot be read.
pub fn offset_sharp(target: &mut Part, distance: f64) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_offset_sharp(operation, distance))
}

/// Moves every face of the part out by `distance`, in millimetres, as [`offset_sharp`] does, in
/// the caller's operation.
///
/// # Errors
///
/// [`OpError::Invalid`] when `distance` is zero or not finite, the part has no body or sheet, moved
/// faces pass each other, or a face moves past its axis or centre. The same when a move leaves a
/// law fillet's radius not positive. [`OpError::Unsupported`] when a face is a mesh of triangles,
/// or moved faces meet along a curve that is not a line, a circle or the moved section of an
/// extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface cannot be
/// moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::Invalid`] or [`OpError::Unsupported`] when the moved faces at a vertex do not meet in
/// one point. [`OpError::Unsupported`] when a sheet's faces move apart at a crease. Other errors
/// when a record cannot be read.
pub fn apply_offset_sharp(operation: &mut Operation, distance: f64) -> Result<(), OpError> {
    apply_offset_with(operation, distance, Opened::Sharp)
}

/// What an offset or shell makes of an edge whose two faces move apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Opened {
    /// Rounded about where the edge was.
    Rounded,
    /// Where the two moved faces, extended, meet.
    Sharp,
}

fn apply_offset_with(
    operation: &mut Operation,
    distance: f64,
    opened: Opened,
) -> Result<(), OpError> {
    if !distance.is_finite() || distance == 0. {
        return Err(OpError::Invalid("an offset needs a non-zero distance"));
    }
    let part = operation.part()?;
    if part.bodies().next().is_none() && part.sheets().next().is_none() {
        return Err(OpError::Invalid("an offset needs a body or sheet"));
    }
    operation.step(|operation| {
        crate::sheets::apply_offset_sheets(operation, distance, opened)?;
        crate::solids::each_owner(operation, crate::solids::Owners::Bodies, |op| {
            apply_offset_local(op, distance, opened)
        })
    })
}

fn apply_offset_local(
    operation: &mut Operation,
    distance: f64,
    opened: Opened,
) -> Result<(), OpError> {
    operation.step(|operation| {
        crate::seams::remove_seams(operation)?;
        let part = operation.part()?;
        let planes_only = of_planes(part);
        let mut opening = Vec::new();
        if opened == Opened::Rounded {
            for (key, _) in part.edges() {
                let edge = part.edge(key)?;
                let convex = if planes_only {
                    Some(edge.convex_between_planes()?)
                } else {
                    edge.sharp_at_middle(PARALLEL)?
                };
                if convex == Some(distance > 0.) {
                    opening.push(key);
                }
            }
        }
        let moved = if planes_only {
            let planes = part
                .faces()
                .map(|(f, _)| {
                    let p = flat_or_unsupported(part, f)?;
                    Ok((
                        f,
                        Flat {
                            point: p.point + p.normal * distance,
                            normal: p.normal,
                        },
                    ))
                })
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            replane(operation, &planes)?
        } else {
            let faces = part
                .faces()
                .map(|(f, _)| Ok((f, offset_face(part, f, distance)?)))
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            resurface(operation, &faces)?
        };
        if !opening.is_empty() {
            opening.iter_mut().for_each(|edge| *edge = moved[edge]);
            crate::fillet::round_edges(operation, &opening, distance.abs())?;
        }
        validate(operation, Empty::Allowed)
    })
}

/// Which side of a solid's faces a shell's wall is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellSide {
    /// The wall is inside the faces, and the solid less its wall is the cavity.
    Inside,
    /// The wall is outside the faces, and the solid is the cavity.
    Outside,
}

impl ShellSide {
    /// Of the target and its unchanged copy, the one whose faces move: the copy that is cut away
    /// for an inside wall, the target that is kept for an outside wall.
    fn moving<'a>(self, target: &'a mut Operation, copy: &'a mut Operation) -> &'a mut Operation {
        match self {
            Self::Inside => copy,
            Self::Outside => target,
        }
    }
}

/// Hollows the selected planar solids to walls of the given thickness, leaving the named faces
/// open. Each opening selects its solid owner. An empty list selects every solid. Sheets keep
/// their geometry, and a failure rolls back the whole edit.
///
/// # Errors
///
/// [`OpError::Invalid`] when `thickness` is not positive and finite, or an opening is not a face of
/// the part. The same when moved faces pass each other or a face's axis or centre.
/// [`OpError::Unsupported`] when an opening is tangent to a wall, or a face is a mesh of triangles.
/// The same when moved faces meet along a curve that is not a line, a circle or the moved section
/// of an extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface
/// cannot be moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`]
/// or [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::EmptyResult`] when the result has no faces. Other errors when an opened edge cannot
/// be rounded, the copy cannot be cut from the target, or a record cannot be read.
pub fn shell(
    target: &mut Part,
    thickness: f64,
    openings: &[FaceKey],
) -> Result<OperationRecord, OpError> {
    shell_on(
        target,
        ShellSide::Inside,
        thickness,
        openings,
        Opened::Rounded,
    )
}

/// Gives the selected solids walls of the given thickness outside their faces, leaving the named
/// faces open, so that each solid becomes the cavity. Openings, selection, sheets and failures
/// are as for [`shell`].
///
/// # Errors
///
/// [`OpError::Invalid`] when `thickness` is not positive and finite, or an opening is not a face of
/// the part. The same when moved faces pass each other or a face's axis or centre.
/// [`OpError::Unsupported`] when an opening is tangent to a wall, or a face is a mesh of triangles.
/// The same when moved faces meet along a curve that is not a line, a circle or the moved section
/// of an extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface
/// cannot be moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`]
/// or [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::EmptyResult`] when the result has no faces. Other errors when an opened edge cannot
/// be rounded, the copy cannot be cut from the target, or a record cannot be read.
pub fn shell_outward(
    target: &mut Part,
    thickness: f64,
    openings: &[FaceKey],
) -> Result<OperationRecord, OpError> {
    shell_on(
        target,
        ShellSide::Outside,
        thickness,
        openings,
        Opened::Rounded,
    )
}

/// Gives the selected solids walls of the given thickness outside their faces, leaving the named
/// faces open, so that each solid becomes the cavity. The wall's outside is as [`offset_sharp`]
/// makes it, with its limits. Openings, selection, sheets and failures are as for [`shell`].
///
/// # Errors
///
/// [`OpError::Invalid`] when `thickness` is not positive and finite, or an opening is not a face of
/// the part. The same when moved faces pass each other or a face's axis or centre.
/// [`OpError::Unsupported`] when an opening is tangent to a wall, or a face is a mesh of triangles.
/// The same when moved faces meet along a curve that is not a line, a circle or the moved section
/// of an extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface
/// cannot be moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`]
/// or [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::Invalid`] or [`OpError::Unsupported`] when the moved faces at a vertex do not meet in
/// one point. [`OpError::EmptyResult`] when the result has no faces. Other errors when the copy
/// cannot be cut from the target or a record cannot be read.
pub fn shell_outward_sharp(
    target: &mut Part,
    thickness: f64,
    openings: &[FaceKey],
) -> Result<OperationRecord, OpError> {
    shell_on(
        target,
        ShellSide::Outside,
        thickness,
        openings,
        Opened::Sharp,
    )
}

fn shell_on(
    target: &mut Part,
    side: ShellSide,
    thickness: f64,
    openings: &[FaceKey],
    opened: Opened,
) -> Result<OperationRecord, OpError> {
    // One of the target and this copy moves its faces; the copy is then cut from the target.
    let (copy, _) = target.fork()?;
    target.edit_with_report(|operation| {
        build_shell_with(operation, copy, side, thickness, openings, opened)
    })
}

/// The shell of the operation's selected solids with its wall on `side`. `copy` is a fork of the
/// operation's part.
///
/// # Errors
///
/// [`OpError::Invalid`] when `thickness` is not positive and finite, or an opening is not a face of
/// the part. The same when moved faces pass each other or a face's axis or centre.
/// [`OpError::Unsupported`] when an opening is tangent to a wall, or a face is a mesh of triangles.
/// The same when moved faces meet along a curve that is not a line, a circle or the moved section
/// of an extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface
/// cannot be moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`]
/// or [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::EmptyResult`] when the result has no faces. Other errors when an opened edge cannot
/// be rounded, the copy cannot be cut from the target, or a record cannot be read.
pub fn build_shell(
    operation: &mut Operation,
    copy: Part,
    side: ShellSide,
    thickness: f64,
    openings: &[FaceKey],
) -> Result<(), OpError> {
    build_shell_with(operation, copy, side, thickness, openings, Opened::Rounded)
}

/// [`shell_outward_sharp`] of the operation's selected solids. `copy` is a fork of the
/// operation's part.
///
/// # Errors
///
/// [`OpError::Invalid`] when `thickness` is not positive and finite, or an opening is not a face of
/// the part. The same when moved faces pass each other or a face's axis or centre.
/// [`OpError::Unsupported`] when an opening is tangent to a wall, or a face is a mesh of triangles.
/// The same when moved faces meet along a curve that is not a line, a circle or the moved section
/// of an extrusion. [`OpError::FaceNotMoved`], in [`OpError::Context`], when a face's surface
/// cannot be moved. [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`]
/// or [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::Invalid`] or [`OpError::Unsupported`] when the moved faces at a vertex do not meet in
/// one point. [`OpError::EmptyResult`] when the result has no faces. Other errors when the copy
/// cannot be cut from the target or a record cannot be read.
pub fn build_shell_outward_sharp(
    operation: &mut Operation,
    copy: Part,
    thickness: f64,
    openings: &[FaceKey],
) -> Result<(), OpError> {
    build_shell_with(
        operation,
        copy,
        ShellSide::Outside,
        thickness,
        openings,
        Opened::Sharp,
    )
}

fn build_shell_with(
    operation: &mut Operation,
    copy: Part,
    side: ShellSide,
    thickness: f64,
    openings: &[FaceKey],
    opened: Opened,
) -> Result<(), OpError> {
    if !(thickness.is_finite() && thickness > 0.) {
        return Err(OpError::Invalid("a shell needs a positive thickness"));
    }
    let part = operation.part()?;
    let mut selected = std::collections::BTreeMap::<_, Vec<_>>::new();
    for &face in openings {
        if part.face_record(face).is_err() {
            return Err(OpError::Invalid(
                "an opening that is not a face of the part",
            ));
        }
        // An opening in a sheet is passed over, as the sheet is.
        if let golf_core::part::Owner::Body(body) = crate::solids::face_owner(part, face)? {
            selected.entry(body).or_default().push(face);
        }
    }
    let mut groups = Vec::new();
    for (key, body) in part.bodies() {
        if (openings.is_empty() || selected.contains_key(&key))
            && part.shell_record(body.bounding)?.closed_by_face_uses()
        {
            groups.push((key, selected.remove(&key).unwrap_or_default()));
        }
    }
    if groups.is_empty() {
        return Ok(());
    }
    if part.owners().nth(1).is_none() {
        return shell_local(operation, copy, side, thickness, openings, opened);
    }
    operation.step(|op| {
        for (key, openings) in groups {
            let (copy, _) = copy.fork_bodies(&[key])?;
            op.with_bodies(&[key], |op| {
                shell_local(op, copy, side, thickness, &openings, opened)
            })?;
        }
        Ok(())
    })
}

/// The target less `copy`, after the faces of one of them (chosen by `side`) move by `thickness`
/// towards `side` and the edges that move opens are made as `opened` says.
fn shell_local(
    operation: &mut Operation,
    copy: Part,
    side: ShellSide,
    thickness: f64,
    openings: &[FaceKey],
    opened: Opened,
) -> Result<(), OpError> {
    let copy_input = copy.key();
    let mut copy_operation = Operation::new(copy)?;
    // The copy's records name the entities of the target as it was given.
    let given = operation.snapshot()?;
    // Both copies lose their seams alike, so their keys stay one another's.
    let changes = crate::seams::remove_seams(operation)?;
    crate::seams::remove_seams(&mut copy_operation)?;
    let openings = openings
        .iter()
        .map(|&f| {
            changes
                .face(f)?
                .ok_or(golf_core::part::OperationError::Removed)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let openings = openings.as_slice();
    let part = operation.part()?;
    let planes_only = of_planes(part);
    let outward = side == ShellSide::Outside;
    let wall = match side {
        ShellSide::Inside => -thickness,
        ShellSide::Outside => thickness,
    };
    // Whether moving the faces by `wall` opens a gap between the two faces at `e`.
    let opens = |e: EdgeKey| -> Result<bool, OpError> {
        let edge = part.edge(e)?;
        Ok(match planes_only {
            true => edge.convex_between_planes()? == outward,
            false => edge.sharp_at_middle(PARALLEL)? == Some(outward),
        })
    };
    // An opening tangent to a wall would leave the wall's moved face never meeting it.
    if !planes_only {
        for &f in openings {
            for e in part.face(f)?.edges()?.iter().copied() {
                let wall = part.edge_faces(e)?.iter().any(|g| !openings.contains(g));
                if wall && part.edge(e)?.sharp_at_middle(PARALLEL)?.is_none() {
                    return Err(OpError::Unsupported(
                        "a shell open at a face tangent to a wall",
                    ));
                }
            }
        }
    }
    // An opening moves the other way to the walls where no edge it has with a wall opens.
    let against = |f: FaceKey| -> Result<bool, OpError> {
        for e in part.face(f)?.edges()?.iter().copied() {
            let wall = part.edge_faces(e)?.iter().any(|g| !openings.contains(g));
            if wall && opens(e)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let by = |f: FaceKey| -> Result<f64, OpError> {
        Ok(match openings.contains(&f) {
            true if against(f)? => -wall,
            true => 0.,
            false => wall,
        })
    };
    let mut rounded = Vec::new();
    for (e, _) in part.edges() {
        let at_opening = part.edge_faces(e)?.iter().any(|f| openings.contains(f));
        if opened == Opened::Rounded && !at_opening && opens(e)? {
            rounded.push(e);
        }
    }
    let moved = match planes_only {
        true => {
            let planes = part
                .faces()
                .map(|(f, _)| {
                    let p = flat_or_unsupported(part, f)?;
                    Ok((
                        f,
                        Flat {
                            point: p.point + p.normal * by(f)?,
                            normal: p.normal,
                        },
                    ))
                })
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            replane(side.moving(operation, &mut copy_operation), &planes)?
        }
        false => {
            let faces = part
                .faces()
                .map(|(f, _)| Ok((f, offset_face(part, f, by(f)?)?)))
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            resurface(side.moving(operation, &mut copy_operation), &faces)?
        }
    };
    if !rounded.is_empty() {
        rounded.iter_mut().for_each(|edge| *edge = moved[edge]);
        crate::fillet::round_edges(
            side.moving(operation, &mut copy_operation),
            &rounded,
            thickness,
        )?;
    }
    validate(side.moving(operation, &mut copy_operation), Empty::Refused)?;
    let (copy, made) = copy_operation.commit_report()?;
    let sources = crate::entities(&copy)
        .into_iter()
        .map(|entity| {
            let mut origins = made
                .sources
                .iter()
                .filter(|(target, _)| *target == entity)
                .map(|(_, source)| {
                    if source.part != copy_input {
                        return Err(OpError::Invalid("a shell's copy has an unrelated source"));
                    }
                    given.source(source.key).map_err(OpError::from)
                })
                .collect::<Result<Vec<_>, _>>()?;
            if origins.is_empty() && !made.made.contains(&entity) {
                origins.push(given.source(entity)?);
            }
            Ok((entity, origins))
        })
        .collect::<Result<crate::boolean::Copied, OpError>>()?;
    crate::boolean::apply_boolean(
        operation,
        &copy,
        BooleanOp::Cut,
        crate::Mapping::new(),
        Some(&sources),
        crate::boolean::ToolThreads::Plain,
    )?;
    validate(operation, Empty::Refused)
}

/// `part` with `faces` turned by `angle` radians about where they meet the neutral plane, so that a
/// positive angle leans them in along the plane's direction. A plane stays a plane, a cylinder
/// whose axis is along the plane's direction becomes a cone about that axis, with the cylinder's
/// radius where it meets the neutral plane, and an extrusion along that direction becomes the sweep
/// of a line leaning in by the angle along its section where it meets the neutral plane.
///
/// # Errors
///
/// [`OpError::Invalid`] when `angle` is not finite or is a quarter turn or more either way, or
/// `neutral` has no direction. The same when a face is parallel to the neutral plane, or turned
/// faces pass each other. [`OpError::Unsupported`] when a face is on a sheet or is not a plane, a
/// cylinder or an extrusion. The same when a face is a cylinder or extrusion whose axis is not along
/// the neutral plane's direction, an extrusion whose section's curvature jumps, or an extrusion face all the way round its closed section. [`OpError::Operation`] when a face is not of the part. [`OpError::EmptyResult`] when
/// the result has no faces. [`OpError::InvalidResult`], [`OpError::InsideOut`],
/// [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result is not valid; the first
/// three come in [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// Other errors when the turned faces cannot be joined.
pub fn draft(
    target: &mut Part,
    faces: &[FaceKey],
    neutral: &Through,
    angle: f64,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_draft(operation, faces, neutral, angle))
}

/// Turns `faces` by `angle` radians about where they meet `neutral`, as [`draft`] does, in the
/// caller's operation: a plane stays a plane, a cylinder becomes a cone, and an extrusion becomes
/// the sweep of a leaning line.
///
/// # Errors
///
/// [`OpError::Invalid`] when `angle` is not finite or is a quarter turn or more either way, or
/// `neutral` has no direction. The same when a face is parallel to the neutral plane, or turned
/// faces pass each other. [`OpError::Unsupported`] when a face is on a sheet or is not a plane, a
/// cylinder or an extrusion. The same when a face is a cylinder or extrusion whose axis is not along
/// the neutral plane's direction, an extrusion whose section's curvature jumps, or an extrusion face all the way round its closed section. [`OpError::Operation`] when a face is not of the part. [`OpError::EmptyResult`] when
/// the result has no faces. [`OpError::InvalidResult`], [`OpError::InsideOut`],
/// [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result is not valid; the first
/// three come in [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// Other errors when the turned faces cannot be joined.
pub fn apply_draft(
    operation: &mut Operation,
    faces: &[FaceKey],
    neutral: &Through,
    angle: f64,
) -> Result<(), OpError> {
    crate::solids::selected(operation, faces, crate::solids::face_owner, |op, keys| {
        apply_draft_local(op, keys, neutral, angle)
    })
}

fn apply_draft_local(
    operation: &mut Operation,
    faces: &[FaceKey],
    neutral: &Through,
    angle: f64,
) -> Result<(), OpError> {
    operation.step(|operation| {
        let changes = crate::seams::remove_seams(operation)?;
        let faces = faces
            .iter()
            .map(|&f| {
                changes
                    .face(f)?
                    .ok_or(golf_core::part::OperationError::Removed)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let faces = faces.as_slice();
        let part = operation.part()?;
        if !(angle.is_finite() && angle.abs() < FRAC_PI_2) {
            return Err(OpError::Invalid(
                "a draft needs an angle between a quarter turn either way",
            ));
        }
        let local_plane = |face| -> Result<Through, OpError> {
            let at = part
                .body_placement(golf_core::part::Entity::Face(face))?
                .rigid()
                .inverse()?;
            let direction = at
                .transform_vector(neutral.direction)
                .try_normalize_over(f64::MIN_POSITIVE)
                .ok_or(OpError::Invalid("a neutral plane needs a direction"))?;
            Ok(Through {
                point: at * neutral.point,
                direction,
            })
        };
        if !of_planes(part) {
            let moved = faces
                .iter()
                .map(|&f| {
                    let plane = local_plane(f)?;
                    Ok((f, draft_face(part, f, &plane, plane.direction, angle)?))
                })
                .collect::<Result<HashMap<_, _>, OpError>>()?;
            resurface(operation, &moved)?;
        } else {
            let mut planes = HashMap::new();
            for &f in faces {
                let plane = local_plane(f)?;
                planes.insert(f, drafted_plane(part, f, &plane, plane.direction, angle)?);
            }
            replane(operation, &planes)?;
        }
        validate(operation, Empty::Refused)
    })
}

/// Plane face `f`'s plane turned by `angle` about where it meets the neutral plane.
fn drafted_plane(
    part: &Part,
    f: FaceKey,
    neutral: &Through,
    up: Vector3,
    angle: f64,
) -> Result<Flat, OpError> {
    let p = flat_or_unsupported(part, f)?;
    let hinge = p
        .normal
        .cross(up)
        .try_normalize_over(PARALLEL)
        .ok_or(OpError::Invalid(
            "drafting a face parallel to the neutral plane",
        ))?;
    // A point on both planes: the face's point moved along the face to the neutral plane.
    let across = hinge.cross(p.normal);
    let rate = across.dot(up);
    let point = p.point + across * ((neutral.point - p.point).dot(up) / rate);
    let normal = real::rotation3(hinge, angle) * p.normal;
    Ok(Flat { point, normal })
}
