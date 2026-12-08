/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The round of the edge where a canal face that records its balls meets a plane it ends on: the
//! pipe of the radius about the curve where the canal of the balls moved in by the radius meets
//! the plane moved in by it, which is where the round's ball has its centre.
//!
//! The pipe is the sweep of a circle along that curve in a frame whose x is the plane's normal,
//! the same all along it: the curve lies in a plane square to it, so the circle is square to the
//! curve everywhere and the sweep is the pipe exactly. The curve is [`Canal::plane_cut`]'s fit,
//! within a solver's share of the tolerance, proven.

use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::HermiteFrame;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_surfacing::Canal;
use golf_surfacing::Radius;
use golf_surfacing::radius_at;

use super::NewFace;
use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Run;
use crate::orient;
use crate::planar::flat;
use crate::planar::run;

/// The share of the tolerance the fit of the round's contact with the canal may take.
const FIT_SHARE: f64 = 0.25;

/// The most steps a crossing, or the ball a point of the curve is on, is solved in.
const SOLVE_STEPS: usize = 60;

/// Why a round of a canal's end is refused where a solve does not settle.
const UNSOLVED: OpError =
    OpError::Unsupported("a round of a law fillet's end whose ball could not be placed");

/// The round of an edge between a recorded canal face and a plane.
pub(super) struct PipeBlend {
    /// The canal face, then the plane.
    pub faces: [FaceKey; 2],
    surface: Arc<Placed<Surface>>,
    same: bool,
    /// The face's outward normal halfway along the curve.
    out: Vector3,
    /// Where the round meets the plane, then where it meets the canal, each from the curve's start
    /// to its end.
    contacts: [Run; 2],
    /// The round's section at the curve's start and at its end, each from the plane to the canal.
    ends: [Run; 2],
    /// The edge's vertex at the curve's start and at its end.
    vertices: [VertexKey; 2],
}

/// Whether `e` is between a face whose surface records a canal and a plane.
pub(super) fn is_canal_end(part: &Part, e: EdgeKey) -> bool {
    canal_and_plane(part, e).is_ok_and(|faces| faces.is_some())
}

/// The canal face and the plane face at `e`, in that order, where it is between such faces.
fn canal_and_plane(part: &Part, e: EdgeKey) -> Result<Option<[FaceKey; 2]>, OpError> {
    let [f, g] = part.edge(e)?.two_faces()?;
    let canal = |face: FaceKey| -> Result<bool, OpError> {
        Ok(matches!(
            part.face_record(face)?.surface_local().as_geometry(),
            Surface::Nurbs(n) if n.canal().is_some() && !n.chords()
        ))
    };
    for [a, b] in [[f, g], [g, f]] {
        if canal(a)? && flat(part, b).is_some() {
            return Ok(Some([a, b]));
        }
    }
    Ok(None)
}

impl PipeBlend {
    /// The round of radius `radius` of edge `e` between a recorded canal face and a plane, each
    /// of whose vertices is on one more face, a plane the canal touches. Refuses an edge that is
    /// not convex, a radius past the canal's least, and a curve where the round's ball has its
    /// centre that runs past the canal's surface, that crosses from one piece of its radius to
    /// the next, or that bends tighter than the radius.
    pub fn new(part: &Part, e: EdgeKey, radius: f64) -> Result<Self, OpError> {
        let faces @ [canal_face, plane_face] =
            canal_and_plane(part, e)?.ok_or(OpError::Invalid("a round of no canal's end"))?;
        if part.edge(e)?.sharp_at_middle(PARALLEL)? != Some(true) {
            return Err(OpError::Unsupported(
                "rounding a law fillet's end where it meets a face in a hollow",
            ));
        }
        let record = part.face_record(canal_face)?;
        let placed = record.surface_local();
        let Surface::Nurbs(nurbs) = placed.as_geometry() else {
            return Err(OpError::Invalid("a round of no canal's end"));
        };
        let record_of = nurbs
            .canal()
            .ok_or(OpError::Invalid("a round of no canal's end"))?;
        let isometry = placed.isometry;
        let (canal, pieces) = Canal::from_record(record_of)?;
        let plane = flat(part, plane_face).ok_or(OpError::Invalid("a round of no plane"))?;
        let normal = plane
            .normal
            .try_normalize()
            .ok_or(OpError::Invalid("a plane with no normal"))?;
        // The canal of the round's centres: the balls' centres, each radius smaller by `radius`
        // where the face looks away from the centres, and larger where it looks towards them.
        let face = part.face(canal_face)?;
        let (_, p) = face
            .point_inside_local()
            .ok_or(OpError::Invalid("a canal face with no point inside it"))?;
        let out = isometry.inverse_transform_vector(face.surface_normal_at_local(p)?);
        let p = isometry.inverse_transform_point(p);
        let refs = pieces
            .iter()
            .map(|(a, b, r)| (*a, *b, r))
            .collect::<Vec<_>>();
        let s = (p - canal.centre(0., 0.)).dot(canal.along());
        let r = radius_at(&refs, s)?.at(s);
        let by = match (p - canal.centre(s, r)).dot(out) > 0. {
            true => -radius,
            false => radius,
        };
        let moved = pieces
            .iter()
            .map(|(a, b, r)| (*a, *b, r.grown(by)))
            .collect::<Vec<_>>();
        if !moved.iter().all(|(a, b, r)| r.is_positive(*a, *b)) {
            return Err(OpError::Unsupported(
                "rounding a law fillet's end by more than its least radius",
            ));
        }
        let inner = canal.grown(by);
        let inner_refs = moved
            .iter()
            .map(|(a, b, r)| (*a, *b, r))
            .collect::<Vec<_>>();
        let local_normal = isometry.inverse_transform_vector(normal);
        let local_point = isometry.inverse_transform_point(plane.point - normal * radius);
        // The contact each vertex is on, from the plane the canal touches there.
        let ends = part.edge_record(e)?.ends();
        let mut vertices = [None; 2];
        let mut guesses = [0.; 2];
        for v in ends {
            let third = part
                .vertex_query(v)?
                .incident_faces()?
                .into_iter()
                .filter(|f| !faces.contains(f))
                .collect::<Vec<_>>();
            let side = match third.as_slice() {
                [f] => flat(part, *f),
                _ => None,
            }
            .ok_or(OpError::Unsupported(
                "rounding a law fillet's end at a vertex not on one plane it touches",
            ))?;
            let m = isometry.inverse_transform_vector(side.normal);
            let [a, b] = canal.contacts().map(|c| c.dot(m).abs());
            let i = usize::from(b > a);
            if vertices[i].is_some() {
                return Err(OpError::Unsupported(
                    "rounding a law fillet's end whose vertices are on one contact",
                ));
            }
            vertices[i] = Some(v);
            let at = isometry.inverse_transform_point(part.vertex(v)?.point_local());
            guesses[i] = (at - canal.centre(0., 0.)).dot(canal.along());
        }
        let [Some(first), Some(second)] = vertices else {
            return Err(OpError::Invalid("an edge without two vertices"));
        };
        let size = rounding::size_of([p, local_point]) + r.abs() + radius;
        let crossings = [0, 1].map(|i| {
            crossing(
                &inner,
                i,
                &inner_refs,
                local_point,
                local_normal,
                guesses[i],
                size,
            )
        });
        let crossings = [crossings[0].clone()?, crossings[1].clone()?];
        let need = rounding::stop(BASE_TOLERANCE, size);
        let cut = inner.plane_cut(&inner_refs, local_point, local_normal, crossings, need)?;
        let (low, high) = (pieces[0].0, pieces[pieces.len() - 1].1);
        if cut.low < low || cut.high > high {
            return Err(OpError::Unsupported(
                "rounding a law fillet's end whose round runs past its canal's surface",
            ));
        }
        // The curve in the part's frame, its `u` from zero.
        let spine = placed_curve(&cut.curve, isometry)?;
        let span = spine.domain().1 - spine.domain().0;
        if spine.domain().0 != 0. {
            return Err(OpError::Invalid(
                "a round's curve that does not start at zero",
            ));
        }
        let surface = Arc::new(pipe_about(&spine, -normal, radius)?);
        // The round meets the plane along the curve moved out along its normal.
        let moved_points = spine
            .control_points()
            .map(|q| q + normal * radius)
            .collect::<Vec<_>>();
        let on_plane = golf_core::nurbs::NurbsCurve::new(spine.knots().clone(), moved_points, None)
            .map_err(golf_core::geometry::GeometryError::from)?;
        let on_plane = Run {
            curve: Arc::new(SpaceCurve::free(
                Curve::Nurbs(NurbsCurve::new(on_plane)?),
                Rigid::IDENTITY,
            )),
            from: 0.,
            to: span,
            pcurve: None,
        };
        // The round meets the canal where the canal's normal through the curve's point meets it:
        // the point of the ball through the curve's point whose characteristic circle it is on,
        // moved back by `by` from the centre, then turned into the pipe's circle there.
        let touch = |u: f64| -> Result<(Point3, f64, Vector3), OpError> {
            let q = cut.curve.point(u);
            let guess = crossings[0] + (crossings[1] - crossings[0]) * u / span;
            let s = ball_of(&inner, &inner_refs, q, guess, size)?;
            let centre = inner.centre(s, radius_at(&inner_refs, s)?.at(s));
            let dir = (q - centre)
                .try_normalize()
                .ok_or(OpError::Invalid("a round's curve through a ball's centre"))?;
            // Onto the pipe's circle at `u`, square to the curve: the curve is a fit of the cut,
            // so the canal's normal is square to it only to the fit's error.
            let [_, d] = cut.curve.derivatives::<2>(u);
            let tangent = d
                .try_normalize()
                .ok_or(OpError::Invalid("a round's curve that stops"))?;
            let off = dir * -by;
            let across = (off - tangent * off.dot(tangent))
                .try_normalize()
                .ok_or(OpError::Invalid("a round's curve along the canal's normal"))?;
            let k = q + across * radius;
            // The ball whose characteristic circle's plane holds the point turned.
            let s = ball_of(&canal, &refs, k, s, size)?;
            Ok((k, s, isometry.rotation() * (dir * -by.signum())))
        };
        // Fitted on the curve's own `u`, with the balls' `s`, and proven on the canal and on the
        // pipe; joined where the curve's curvature may jump.
        let fit = golf_surfacing::fit_on_balls(
            &joins(&cut.curve),
            |u| touch(u).map(|(k, s, _)| (k, s)),
            |range, x, s| -> Result<f64, OpError> {
                let on_canal = canal.segment_error(&refs, x, s, size)?;
                let on_pipe = golf_surfacing::tube_error(&cut.curve, range, x, radius, size)?;
                Ok(on_canal.max(on_pipe))
            },
            BASE_TOLERANCE * FIT_SHARE,
        )?;
        let on_canal = Run {
            curve: Arc::new(SpaceCurve::free(
                Curve::Nurbs(NurbsCurve::new(placed_curve(&fit.curve, isometry)?)?),
                Rigid::IDENTITY,
            )),
            from: 0.,
            to: span,
            pcurve: None,
        };
        // The sections at the curve's ends: circles square to it about its ends.
        let mut sections = Vec::with_capacity(2);
        let mut middle_out = Vector3::ZERO;
        for (end, u) in [(0, 0.), (1, span)] {
            let centre = spine.point(u);
            let from = centre + normal * radius;
            let contact = canal.contacts()[end];
            let to = centre - isometry.rotation() * (contact * by);
            let half = ((from - centre) + (to - centre))
                .try_normalize()
                .ok_or(OpError::Invalid("a round whose faces fold back"))?;
            let near = centre + half * radius;
            // Through the section's ends exactly, and its middle, within the curve's fit of the
            // circle square to it.
            let (circle, iso) = Circle::through(&from, &near, &to)?;
            sections.push(run(Curve::Circle(circle), iso)?);
            middle_out += half;
        }
        let [start, finish] = <[Run; 2]>::try_from(sections)
            .map_err(|_| OpError::Invalid("a round without its two ends"))?;
        // A point of the face halfway along the curve and across it, where its normal points out.
        let (_, _, across) = touch(span / 2.)?;
        let middle = spine.point(span / 2.);
        let out = (normal + across)
            .try_normalize()
            .unwrap_or(middle_out.normalize());
        let same = orient::same_sense(&surface, middle + out * radius, out)?;
        Ok(Self {
            faces,
            surface,
            same,
            out,
            contacts: [on_plane, on_canal],
            ends: [start, finish],
            vertices: [first, second],
        })
    }

    /// The end of the curve at vertex `v`.
    fn end_of(&self, v: VertexKey) -> Option<usize> {
        self.vertices.iter().position(|w| *w == v)
    }

    /// Where the round meets the plane (`on_canal` false) or the canal at vertex `v`.
    pub fn corner(&self, v: VertexKey, on_canal: bool) -> Option<Point3> {
        let end = self.end_of(v)?;
        let section = &self.ends[end];
        Some(match on_canal {
            false => section.start(),
            true => section.end(),
        })
    }

    /// Where the round meets `face`, from `from` to the other end.
    pub fn contact(&self, face: FaceKey, from: Point3) -> Run {
        let run = &self.contacts[usize::from(face == self.faces[0])];
        match (run.start() - from).length() <= (run.end() - from).length() {
            true => run.clone(),
            false => run.reversed(),
        }
    }

    /// The round's section at vertex `v`, from `from` to the other end.
    pub fn section(&self, v: VertexKey, from: Point3) -> Result<Run, OpError> {
        let end = self.end_of(v).ok_or(OpError::Invalid(
            "a round's section at a vertex not its own",
        ))?;
        let run = &self.ends[end];
        Ok(
            match (run.start() - from).length() <= (run.end() - from).length() {
                true => run.clone(),
                false => run.reversed(),
            },
        )
    }

    /// The round's face: along the plane, across at the curve's end, back along the canal and
    /// across at its start, the way round its normal turns.
    pub fn face(&self) -> NewFace {
        let [on_plane, on_canal] = &self.contacts;
        let [start, finish] = &self.ends;
        let forward = vec![
            on_plane.clone(),
            finish.clone(),
            on_canal.reversed(),
            start.reversed(),
        ];
        // The loop turns about the face's outward normal where the canal is to the left of the
        // plane's contact as it runs.
        let (a, b) = (on_plane.middle(), on_canal.middle());
        let ahead = on_plane
            .curve
            .tangent(Umm((on_plane.from + on_plane.to) / 2.));
        let loops = match self.out.cross(ahead).dot(b - a) > 0. {
            true => vec![forward],
            false => vec![forward.iter().rev().map(Run::reversed).collect()],
        };
        NewFace {
            surface: self.surface.clone(),
            same: self.same,
            loops,
        }
    }
}

/// The ends of `curve`'s domain and its knots repeated three times or more inside it, where its
/// curvature may jump.
fn joins(curve: &golf_core::nurbs::NurbsCurve) -> Vec<f64> {
    let (start, end) = curve.domain();
    let knots = curve.knots().knots();
    let mut nodes = vec![start];
    nodes.extend(
        knots
            .chunk_by(|a, b| a == b)
            .filter(|run| run.len() >= 3 && start < run[0] && run[0] < end)
            .map(|run| run[0]),
    );
    nodes.push(end);
    nodes
}

/// `curve`, in the frame `isometry` places, in the part's frame.
fn placed_curve(
    curve: &golf_core::nurbs::NurbsCurve,
    isometry: Rigid<golf_core::geometry::Isometry<3>>,
) -> Result<golf_core::nurbs::NurbsCurve, OpError> {
    let points = curve
        .control_points()
        .map(|q| isometry * q)
        .collect::<Vec<_>>();
    golf_core::nurbs::NurbsCurve::new(curve.knots().clone(), points, None)
        .map_err(|e| golf_core::geometry::GeometryError::from(e).into())
}

/// The pipe of `radius` about `spine`, a curve in the part's frame whose `u` starts at zero, lying
/// in a plane square to `x`: the sweep of a whole circle along it in the frame whose x is `x` all
/// along it, its `u` the circle's length from `x`. Refuses a curve whose curvature jumps, or that
/// bends tighter than `radius`.
pub(crate) fn pipe_about(
    spine: &golf_core::nurbs::NurbsCurve,
    x: Vector3,
    radius: f64,
) -> Result<Placed<Surface>, OpError> {
    let (start, end) = spine.domain();
    if start != 0. {
        return Err(OpError::Invalid(
            "a pipe's curve that does not start at zero",
        ));
    }
    let path = Placed::new(
        Curve::Nurbs(NurbsCurve::new(spine.clone())?),
        Rigid::IDENTITY,
    );
    let mut samples = spine.knots().knots().to_vec();
    samples.dedup();
    let samples = samples.into_iter().map(|u| (Umm(u), x)).collect::<Vec<_>>();
    let frame = HermiteFrame::new(path, &samples).map_err(|e| match e {
        golf_core::geometry::GeometryError::FrameSamples => OpError::Unsupported(
            "a round of a law fillet's end along a curve whose curvature jumps, where it crosses \
             pieces of its law",
        ),
        e => e.into(),
    })?;
    let profile = Pcurve::new(
        Curve::Circle(Circle::new(radius, TAU * radius)?),
        Rigid::IDENTITY,
    );
    let sweep = Sweep::new(
        profile,
        Arc::new(SweepFrame::interpolated(frame)),
        [Umm(0.), Umm(end)],
    )
    .map_err(|e| match e {
        golf_core::geometry::GeometryError::SweepRegularity => OpError::Unsupported(
            "a round of a law fillet's end by a radius not below its curve's radius of curvature",
        ),
        e => e.into(),
    })?;
    Ok(Placed::new(Surface::from(sweep), Rigid::IDENTITY))
}

/// `curve` from `from` to `to`, a curve on the recorded canal face `face`, moved by `distance`
/// along the face's normal: a cubic on the curve's own `u` less `from`, its distance from the
/// moved canal proven within a quarter of the tolerance. Each point moves along the direction from
/// the centre of the ball whose characteristic circle's plane holds it, and stays on that ball's
/// characteristic circle grown by the move. Refuses a move inward past the canal's least radius.
pub(crate) fn moved_on_canal(
    part: &Part,
    face: FaceKey,
    curve: &SpaceCurve,
    (from, to): (f64, f64),
    distance: f64,
) -> Result<Run, OpError> {
    let record = part.face_record(face)?;
    let placed = record.surface_local();
    let Surface::Nurbs(nurbs) = placed.as_geometry() else {
        return Err(OpError::Invalid("moving along a canal that is not one"));
    };
    let (canal, pieces) = Canal::from_record(
        nurbs
            .canal()
            .ok_or(OpError::Invalid("moving along a canal that is not one"))?,
    )?;
    let refs = pieces
        .iter()
        .map(|(a, b, r)| (*a, *b, r))
        .collect::<Vec<_>>();
    let isometry = placed.isometry;
    let view = part.face(face)?;
    let (_, p) = view
        .point_inside_local()
        .ok_or(OpError::Invalid("a canal face with no point inside it"))?;
    let out = isometry.inverse_transform_vector(view.surface_normal_at_local(p)?);
    let p = isometry.inverse_transform_point(p);
    let s = (p - canal.centre(0., 0.)).dot(canal.along());
    let away = (p - canal.centre(s, radius_at(&refs, s)?.at(s))).dot(out) > 0.;
    let by = if away { distance } else { -distance };
    let grown = pieces
        .iter()
        .map(|(a, b, r)| (*a, *b, r.grown(by)))
        .collect::<Vec<_>>();
    if !grown.iter().all(|(a, b, r)| r.is_positive(*a, *b)) {
        return Err(OpError::Unsupported(
            "moving a law fillet's canal in by more than its least radius",
        ));
    }
    let grown_refs = grown
        .iter()
        .map(|(a, b, r)| (*a, *b, r))
        .collect::<Vec<_>>();
    let moved_canal = canal.grown(by);
    let (low, high) = (from.min(to), from.max(to));
    let local = |u: f64| isometry.inverse_transform_point(curve.point(Umm(u)));
    let size = rounding::size_of([local(low), local(high)]) + by.abs();
    let moved = |u: f64| -> Result<(Point3, f64), OpError> {
        let x = local(low + u);
        let guess = (x - canal.centre(0., 0.)).dot(canal.along());
        let s = ball_of(&canal, &refs, x, guess, size)?;
        let centre = canal.centre(s, radius_at(&refs, s)?.at(s));
        let dir = (x - centre)
            .try_normalize()
            .ok_or(OpError::Invalid("a point at a ball's centre"))?;
        Ok((x + dir * by, s))
    };
    let span = high - low;
    let fit = golf_surfacing::fit_on_balls(
        &[0., span],
        moved,
        |_, x, s| -> Result<f64, OpError> {
            Ok(moved_canal.segment_error(&grown_refs, x, s, size)?)
        },
        BASE_TOLERANCE * FIT_SHARE,
    )?;
    let made = Run {
        curve: Arc::new(SpaceCurve::free(
            Curve::Nurbs(NurbsCurve::new(placed_curve(&fit.curve, isometry)?)?),
            Rigid::IDENTITY,
        )),
        from: 0.,
        to: span,
        pcurve: None,
    };
    Ok(match to < from {
        true => made.reversed(),
        false => made,
    })
}

/// The `s` where contact `i` of `canal`, of the radius `pieces`, crosses the plane through `point`
/// with unit `normal`, found from `guess`.
fn crossing(
    canal: &Canal,
    i: usize,
    pieces: &[(f64, f64, &Radius)],
    point: Point3,
    normal: Vector3,
    guess: f64,
    size: f64,
) -> Result<f64, OpError> {
    let stop = rounding::stop(rounding::of(size), size);
    let origin = canal.contact(i, 0., 0.);
    let along = canal.contact(i, 1., 0.) - origin;
    let out = canal.contact(i, 0., 1.) - origin;
    let mut s = guess;
    for _ in 0..SOLVE_STEPS {
        let r = radius_at(pieces, s)?;
        let p = canal.contact(i, s, r.at(s));
        let rate = (along + out * r.slope(s)).dot(normal);
        if rounding::sign(rate, rounding::of(1.)) == rounding::Sign::Zero {
            return Err(OpError::Unsupported(
                "rounding a law fillet's end whose contact runs along the face it ends on",
            ));
        }
        let step = (p - point).dot(normal) / rate;
        s -= step;
        if !s.is_finite() {
            break;
        }
        if step.abs() <= stop {
            return Ok(s);
        }
    }
    Err(UNSOLVED)
}

/// The `s` of the ball of `canal`, of the radius `pieces`, whose characteristic circle's plane
/// holds `x`: where `(x - c(s)) · c'(s) + r(s) r'(s)` is zero, found from `guess` by secant steps.
fn ball_of(
    canal: &Canal,
    pieces: &[(f64, f64, &Radius)],
    x: Point3,
    guess: f64,
    size: f64,
) -> Result<f64, OpError> {
    let w = canal.centre(0., 1.) - canal.centre(0., 0.);
    let off = |s: f64| -> Result<f64, OpError> {
        let r = radius_at(pieces, s)?;
        let (value, slope) = (r.at(s), r.slope(s));
        Ok((x - canal.centre(s, value)).dot(canal.along() + w * slope) + value * slope)
    };
    let stop = rounding::stop(rounding::of(size), size);
    let (mut s0, mut g0) = (guess, off(guess)?);
    let mut s1 = guess + g0.signum() * stop.max(rounding::of(size)) * 1e3;
    let mut g1 = off(s1)?;
    for _ in 0..SOLVE_STEPS {
        if (s1 - s0).abs() <= stop || g1 == 0. {
            return Ok(s1);
        }
        if g1 == g0 {
            break;
        }
        let s2 = s1 - g1 * (s1 - s0) / (g1 - g0);
        (s0, g0) = (s1, g1);
        s1 = s2;
        g1 = off(s1)?;
    }
    Err(UNSOLVED)
}
