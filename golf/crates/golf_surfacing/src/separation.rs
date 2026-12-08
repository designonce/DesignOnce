/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_spaces::Vector3;

use crate::SurfacingError;

/// The default most stretches of the path kept, those halved included.
const DEFAULT_SPANS: usize = 32767;
/// The default most pairs of stretches compared.
const DEFAULT_PAIRS: usize = 262144;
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

/// Proves that the discs of `radius` across the frame's path, at each parameter of `range`, do not
/// meet; [`SeparationUnsettled`](crate::SurfacingError::SeparationUnsettled) where the limits run
/// out first.
pub fn validate_sweep_separation(
    frame: &SweepFrame,
    range: [Umm; 2],
    radius: f64,
    options: &SeparationOptions,
) -> Result<(), SurfacingError> {
    validate(frame, range, radius, options, false)
}

/// [`validate_sweep_separation`] for a frame that is the same at the range's end as at its start,
/// with its path running on smoothly there: the discs at the two ends are one, and the path between
/// two stretches may run through the range's ends.
pub fn validate_closed_sweep_separation(
    frame: &SweepFrame,
    range: [Umm; 2],
    radius: f64,
    options: &SeparationOptions,
) -> Result<(), SurfacingError> {
    validate(frame, range, radius, options, true)
}

fn validate(
    frame: &SweepFrame,
    range: [Umm; 2],
    radius: f64,
    options: &SeparationOptions,
    closed: bool,
) -> Result<(), SurfacingError> {
    if !(radius.is_finite() && radius > 0.) {
        return Err(SurfacingError::Invalid(
            "a finite positive sweep radius is required",
        ));
    }
    if options.max_spans == 0 || options.max_pairs == 0 {
        return Err(SurfacingError::Invalid(
            "separation limits must be positive",
        ));
    }
    if !(range[0].0.is_finite()
        && 0. <= range[0].0
        && range[0].0 < range[1].0
        && range[1].0.is_finite()
        && range[1].0 <= frame.path().geometry.span())
    {
        return Err(SurfacingError::Invalid(
            "a finite increasing path range is required",
        ));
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
        if separated(frame, &[between], radius, rounding)?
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
    let tangent_turn = fold(|b| b.axes[2][0], 0., f64::max);
    let minimum_speed = fold(|b| b.minimum_speed, f64::INFINITY, f64::min);
    let reach = radius + speed * width + rounding;
    let turning = reach * tangent_turn;
    let margin = ROUNDING * minimum_speed.max(turning);
    // If a point p lies in both endpoint discs, f(v) = (p-C(v))·T(v) vanishes twice.
    // Here |p-C(v)| <= radius + max_speed*width throughout the intervening interval.
    // f' = -speed + (p-C)·T' < 0 excludes two roots, including at span boundaries.
    Ok(turning.is_finite() && minimum_speed > turning + margin)
}

struct Span {
    range: [Umm; 2],
    centre: Vector3,
    reach: f64,
    rounding: f64,
    children: Option<[usize; 2]>,
}

impl Span {
    fn new(frame: &SweepFrame, range: [Umm; 2], radius: f64) -> Result<Self, SurfacingError> {
        let [from, to] = range;
        let bounds = frame
            .bounds(from, to)
            .ok_or(SurfacingError::SeparationUnsettled)?;
        let middle = Umm(from.0 + (to.0 - from.0) / 2.);
        let centre = frame
            .derivatives::<1>(middle)
            .ok_or(SurfacingError::SeparationUnsettled)?
            .origin[0];
        let travel = bounds.origin[0] * ((to.0 - from.0) / 2.);
        let translation = frame.path().isometry.translation();
        let scale = (centre - translation)
            .length()
            .max(golf_spaces::rounding::size_of([centre, translation]));
        let rounding = golf_spaces::rounding::of(scale + travel + radius);
        let reach = radius + travel + rounding;
        if !centre.is_finite() || !reach.is_finite() {
            return Err(SurfacingError::SeparationUnsettled);
        }
        Ok(Self {
            range,
            centre,
            reach,
            rounding,
            children: None,
        })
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
