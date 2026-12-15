/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_spaces::Vector3;

use crate::InvalidInput;
use crate::SurfacingError;

/// The default most stretches of the path kept, those halved included.
const DEFAULT_SPANS: usize = 32767;
/// The default most pairs of stretches compared.
const DEFAULT_PAIRS: usize = 262144;
/// The most times a stretch of the path is halved to show that the distance along the tangent from
/// a point in the discs grows along it.
const SPEED_HALVINGS: u32 = 4;
/// Rounding allowed in the distances and bounds compared, relative to them.
const ROUNDING: f64 = 128. * f64::EPSILON;

/// The most work [`validate_sweep_separation`] and [`validate_closed_sweep_separation`] do before
/// they give up with [`SeparationUnsettled`](crate::SurfacingError::SeparationUnsettled).
#[derive(Clone, Copy, Debug)]
pub struct SeparationOptions {
    /// The most stretches of the path kept, those halved included; above zero.
    pub max_spans: usize,
    /// The most pairs of stretches compared; above zero.
    pub max_pairs: usize,
}

impl Default for SeparationOptions {
    fn default() -> Self {
        Self {
            max_spans: DEFAULT_SPANS,
            max_pairs: DEFAULT_PAIRS,
        }
    }
}

/// Where a swept profile lies in its frame's x and y: the sections across the path are the points
/// of the disc of `radius` about the frame's origin that are within `bounds`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweptSection {
    /// How far the profile reaches from the frame's origin against the path's turning; finite and
    /// above zero.
    pub radius: f64,
    /// The least and the most x, then the least and the most y, of the profile's points; finite,
    /// the least no more than the most.
    pub bounds: [[f64; 2]; 2],
}

impl SweptSection {
    /// The disc of `radius` about the frame's origin.
    pub fn disc(radius: f64) -> Self {
        Self {
            radius,
            bounds: [[-radius, radius]; 2],
        }
    }
}

/// Proves that the sections across the frame's path, at each parameter of `range`, do not meet;
/// [`SeparationUnsettled`](crate::SurfacingError::SeparationUnsettled) where the limits run out
/// first, or where a disc is found to reach past the path's centre of curvature.
pub fn validate_sweep_separation(
    frame: &SweepFrame,
    range: [Umm; 2],
    section: &SweptSection,
    options: &SeparationOptions,
) -> Result<(), SurfacingError> {
    validate(frame, range, section, options, false)
}

/// [`validate_sweep_separation`] for a frame that is the same at the range's end as at its start,
/// with its path running on smoothly there: the sections at the two ends are one, and the path
/// between two stretches may run through the range's ends.
pub fn validate_closed_sweep_separation(
    frame: &SweepFrame,
    range: [Umm; 2],
    section: &SweptSection,
    options: &SeparationOptions,
) -> Result<(), SurfacingError> {
    validate(frame, range, section, options, true)
}

fn validate(
    frame: &SweepFrame,
    range: [Umm; 2],
    section: &SweptSection,
    options: &SeparationOptions,
    closed: bool,
) -> Result<(), SurfacingError> {
    let radius = section.radius;
    if !(radius.is_finite() && radius > 0.) {
        return Err(SurfacingError::Invalid(InvalidInput::SweepRadius));
    }
    if !section
        .bounds
        .iter()
        .all(|[lo, hi]| lo.is_finite() && hi.is_finite() && lo <= hi)
    {
        return Err(SurfacingError::Invalid(InvalidInput::SectionBounds));
    }
    if options.max_spans == 0 || options.max_pairs == 0 {
        return Err(SurfacingError::Invalid(InvalidInput::SeparationLimits));
    }
    if !(range[0].0.is_finite()
        && 0. <= range[0].0
        && range[0].0 < range[1].0
        && range[1].0.is_finite()
        && range[1].0 <= frame.path().geometry.span())
    {
        return Err(SurfacingError::Invalid(InvalidInput::PathRange));
    }
    let root = Span::new(frame, range, radius)?;
    let mut tree = Tree {
        frame,
        radius,
        max_spans: options.max_spans,
        spans: vec![root],
    };
    let mut pairs = vec![(0, 0)];
    for _ in 0..options.max_pairs {
        let Some((a, b)) = pairs.pop() else {
            return Ok(());
        };
        let (left, right) = (&tree.spans[a], &tree.spans[b]);
        let distance = left.centre - right.centre;
        let distance = distance.length();
        if distance > left.reach + right.reach {
            continue;
        }
        let (first, second) = match left.range[0].0 <= right.range[0].0 {
            true => (left, right),
            false => (right, left),
        };
        // The stretches of the path between the two, either way round where the path is closed.
        let between = [first.range[0], Umm(first.range[1].0.max(second.range[1].0))];
        let round = [[second.range[0], range[1]], [range[0], first.range[1]]];
        let rounding = left.rounding + right.rounding;
        if (a != b
            && (beside(left, right, radius, rounding)
                || beside(right, left, radius, rounding)
                || apart(left, right, &section.bounds, rounding)))
            || separated(frame, &[between], radius, rounding)?
            || (closed && a != b && separated(frame, &round, radius, rounding)?)
        {
            continue;
        }
        if a == b {
            let [low, high] = tree.split(a)?;
            pairs.extend([(high, high), (low, high), (low, low)]);
        } else if left.reach >= right.reach {
            let [low, high] = tree.split(a)?;
            pairs.extend([(high, b), (low, b)]);
        } else {
            let [low, high] = tree.split(b)?;
            pairs.extend([(a, high), (a, low)]);
        }
    }
    match pairs.is_empty() {
        true => Ok(()),
        false => Err(SurfacingError::SeparationUnsettled),
    }
}

/// Whether no point is in the discs at both ends of the path through `pieces`, which follow one
/// another along it.
fn separated(
    frame: &SweepFrame,
    pieces: &[[Umm; 2]],
    radius: f64,
    rounding: f64,
) -> Result<bool, SurfacingError> {
    let bounds = pieces
        .iter()
        .map(|&[from, to]| frame.bounds(from, to))
        .collect::<Option<Vec<_>>>()
        .ok_or(SurfacingError::SeparationUnsettled)?;
    let width = pieces.iter().map(|[from, to]| to.0 - from.0).sum::<f64>();
    let fold =
        |pick: fn(&golf_core::geometry::FrameBounds) -> f64,
         start: f64,
         join: fn(f64, f64) -> f64| { bounds.iter().map(pick).fold(start, join) };
    let speed = fold(|b| b.origin[0], 0., f64::max);
    let second = fold(|b| b.origin[1], 0., f64::max);
    let tangent_turn = fold(|b| b.axes[2][0], 0., f64::max);
    // If a point p lies in both endpoint discs, f(v) = (p-C(v))·T(v) vanishes twice, and
    // f' = -C'·T + (p-C)·T' < 0 throughout excludes that, including at span boundaries. With Ck
    // the end nearer v, at most half the width away, (p-C)·T' = (p-Ck)·T' + (Ck-C)·T', and
    // |p-Ck| <= radius. |Ck-C| <= speed*width/2; and where C' is along T, so C'·T' = 0, the
    // Taylor remainder of Ck-C about v bounds |(Ck-C)·T'| by second*(width/2)²/2 times |T'|. That
    // needs C'' within one piece.
    let along = speed * width / 2.;
    let across = match (pieces, frame.shift()) {
        ([_], None) => second * width * width / 8.,
        _ => f64::INFINITY,
    };
    let reach = radius + along.min(across) + rounding;
    // So -f' >= C'·T - reach |T'|, which `speed_at_reach` bounds below at each v, the speed and
    // the turning there taken together.
    let least = pieces
        .iter()
        .map(|&[from, to]| frame.speed_at_reach(from, to, reach, SPEED_HALVINGS))
        .try_fold(f64::INFINITY, |least, speed| speed.map(|s| least.min(s)))
        .ok_or(SurfacingError::SeparationUnsettled)?;
    let turning = reach * tangent_turn;
    let margin = ROUNDING * (speed + turning);
    Ok(turning.is_finite() && least > margin)
}

/// Whether every disc of `radius` across the path in `a` lies strictly on one side of every plane
/// across the path in `b`, so that no disc of one meets a disc of the other.
fn beside(a: &Span, b: &Span, radius: f64, rounding: f64) -> bool {
    // For v in a and w in b, a disc's point O(v) + X(v)p is off the plane at w by
    // (O(v)-O(w))·T(w) + X(v)p·T(w). The first term differs from the middles' by at most the
    // gap times b's turn and the two travels; the second is at most the radius times the sine of
    // the angle between T(v) and T(w), which is at most the middles' sine and the two turns.
    let gap = a.centre - b.centre;
    let side = gap.dot(b.tangent).abs() - gap.length() * b.turn - (a.travel + b.travel);
    let tilt = radius * (a.tangent.cross(b.tangent).length() + a.turn + b.turn);
    let margin = ROUNDING * (gap.length() + radius) + rounding;
    side.is_finite() && tilt.is_finite() && side > tilt + margin
}

/// Whether, along one of the axes of either stretch at its middle, the sections within `bounds` of
/// one stretch all lie strictly before those of the other.
fn apart(a: &Span, b: &Span, bounds: &[[f64; 2]; 2], rounding: f64) -> bool {
    let size = bounds.iter().flatten().map(|v| v.abs()).sum::<f64>();
    let margin = ROUNDING * ((a.centre - b.centre).length() + size) + rounding;
    [a, b]
        .iter()
        .flat_map(|s| s.taylor[1..].iter().map(|t| t.value))
        .any(|axis| {
            let [p, q] = [a, b].map(|s| s.extent(axis, b.centre, bounds));
            p[1] + margin < q[0] || q[1] + margin < p[0]
        })
}

/// A vector of the frame, such as its origin or one of its axes, about the middle of a stretch.
#[derive(Clone, Copy)]
struct Taylor {
    value: Vector3,
    /// The derivative by the path's parameter at the middle.
    slope: Vector3,
    /// An upper magnitude of the second derivative over the stretch.
    second: f64,
}

impl Taylor {
    /// The least and the most of `(vector - from)·axis` over the stretch `half` either side of the
    /// middle, for a unit `axis`.
    fn along(&self, axis: Vector3, from: Vector3, half: f64) -> [f64; 2] {
        let middle = (self.value - from).dot(axis);
        let off = half * self.slope.dot(axis).abs() + half * half / 2. * self.second;
        [middle - off, middle + off]
    }
}

struct Span {
    range: [Umm; 2],
    centre: Vector3,
    /// The path's unit tangent at the middle.
    tangent: Vector3,
    /// The most the origin moves from the middle.
    travel: f64,
    /// The most the tangent moves from the middle.
    turn: f64,
    reach: f64,
    rounding: f64,
    /// Half the stretch's width in the path's parameter.
    half: f64,
    /// The origin, then the axes x, y and the tangent.
    taylor: [Taylor; 4],
    children: Option<[usize; 2]>,
}

impl Span {
    fn new(frame: &SweepFrame, range: [Umm; 2], radius: f64) -> Result<Self, SurfacingError> {
        let [from, to] = range;
        let bounds = frame
            .bounds(from, to)
            .ok_or(SurfacingError::SeparationUnsettled)?;
        let middle = Umm(from.0 + (to.0 - from.0) / 2.);
        let at = frame
            .derivatives::<2>(middle)
            .ok_or(SurfacingError::SeparationUnsettled)?;
        let (centre, tangent) = (at.origin[0], at.axes[2][0]);
        // Where O'·T < radius |T'|, the disc reaches past the line where the planes across the
        // path just after it meet its own, so their discs meet it there.
        let (velocity, bend) = (at.origin[1], at.axes[2][1].length());
        let size = velocity.length() + radius * bounds.axes[2][0];
        if radius * bend - velocity.dot(tangent) > golf_spaces::rounding::of(size) {
            return Err(SurfacingError::SeparationUnsettled);
        }
        let travel = bounds.origin[0] * ((to.0 - from.0) / 2.);
        let turn = bounds.axes[2][0] * ((to.0 - from.0) / 2.);
        let translation = frame.path().isometry.translation();
        let scale = (centre - translation)
            .length()
            .max(golf_spaces::rounding::size_of([centre, translation]));
        let rounding = golf_spaces::rounding::of(scale + travel + radius);
        let reach = radius + travel + rounding;
        if !centre.is_finite() || !reach.is_finite() {
            return Err(SurfacingError::SeparationUnsettled);
        }
        let taylor = |[value, slope]: [Vector3; 2], second: f64| Taylor {
            value,
            slope,
            second,
        };
        let taylor = [
            taylor(at.origin, bounds.origin[1]),
            taylor(at.axes[0], bounds.axes[0][1]),
            taylor(at.axes[1], bounds.axes[1][1]),
            taylor(at.axes[2], bounds.axes[2][1]),
        ];
        Ok(Self {
            range,
            centre,
            tangent,
            travel,
            turn,
            reach,
            rounding,
            half: (to.0 - from.0) / 2.,
            taylor,
            children: None,
        })
    }

    /// The least and the most of `(p - from)·axis` over the points p of the sections within
    /// `bounds` across the stretch; infinite where the frame's bounds are.
    fn extent(&self, axis: Vector3, from: Vector3, bounds: &[[f64; 2]; 2]) -> [f64; 2] {
        let [origin, x, y, _] = self.taylor;
        let [x, y] = [x, y].map(|t| t.along(axis, Vector3::ZERO, self.half));
        let product = |[a0, a1]: [f64; 2], [b0, b1]: [f64; 2]| {
            let all = [a0 * b0, a0 * b1, a1 * b0, a1 * b1];
            match all.iter().all(|v| v.is_finite()) {
                true => [
                    all.iter().copied().fold(f64::INFINITY, f64::min),
                    all.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                ],
                false => [f64::NEG_INFINITY, f64::INFINITY],
            }
        };
        let [o0, o1] = origin.along(axis, from, self.half);
        let [x0, x1] = product(bounds[0], x);
        let [y0, y1] = product(bounds[1], y);
        [o0 + x0 + y0, o1 + x1 + y1]
    }
}

struct Tree<'a> {
    frame: &'a SweepFrame,
    radius: f64,
    max_spans: usize,
    spans: Vec<Span>,
}

impl Tree<'_> {
    fn split(&mut self, parent: usize) -> Result<[usize; 2], SurfacingError> {
        if let Some(children) = self.spans[parent].children {
            return Ok(children);
        }
        let [from, to] = self.spans[parent].range;
        let middle = Umm(from.0 + (to.0 - from.0) / 2.);
        if self.max_spans.saturating_sub(self.spans.len()) < 2
            || !(from.0 < middle.0 && middle.0 < to.0)
        {
            return Err(SurfacingError::SeparationUnsettled);
        }
        let children = [self.spans.len(), self.spans.len() + 1];
        let low = Span::new(self.frame, [from, middle], self.radius)?;
        let high = Span::new(self.frame, [middle, to], self.radius)?;
        self.spans.extend([low, high]);
        self.spans[parent].children = Some(children);
        Ok(children)
    }
}
