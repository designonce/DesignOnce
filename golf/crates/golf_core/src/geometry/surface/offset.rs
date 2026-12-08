/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Surface;
use super::SurfaceBounds;
use super::cells::CellSurface;
use super::hierarchy::KeptSurfaceHierarchy;
use super::hierarchy::LeafData;
use super::hierarchy::OFFSET_LIMITS;
use super::hierarchy::SurfaceHierarchy;
use super::hierarchy::bounded_leaf;
use super::offset_bounds::Bounded;
use super::search;
use crate::geometry::Depth;
use crate::geometry::GeometryError;
use crate::geometry::ProjectError;
use crate::geometry::UVmm;

/// Rounding allowed in the bounds and in proving a patch regular, relative to them.
pub(super) const ROUNDING: f64 = 256. * f64::EPSILON;
/// How many times the bound on the coefficients of a derivative of a basis bounds those of a
/// rational basis: twice, for differentiating its denominator.
const RATIONAL_DERIVATIVE: f64 = 2.;
/// How many times `ew / minimum` bounds the change of the unit normal by an error `ew` in
/// `S_u × S_v`: twice for each of the two factors in `n nᵀ`, and once for the reciprocal length.
const NORMAL_ERROR: f64 = 5.;
/// The most patches halved while proving the offset regular.
const MAX_PATCHES: usize = 16384;

/// Choices for making an [`Offset`]. The default allows 16384 patches and
/// [`OffsetBases::TorusAndSmoothNurbs`].
#[derive(Clone, Copy, Debug)]
pub struct OffsetOptions {
    /// The most patches the rectangle is cut into while proving the offset regular; past it the
    /// offset is [`OffsetPatchLimit`](GeometryError::OffsetPatchLimit).
    pub max_patches: usize,
    /// Which surfaces may be moved.
    pub bases: OffsetBases,
}

impl Default for OffsetOptions {
    fn default() -> Self {
        Self {
            max_patches: MAX_PATCHES,
            bases: OffsetBases::TorusAndSmoothNurbs,
        }
    }
}

/// Which surfaces [`Offset::new`] and [`crate::geometry::offset_surface`] move with an [`Offset`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OffsetBases {
    /// Tori, and NURBS whose second derivatives are continuous inside the rectangle.
    #[default]
    TorusAndSmoothNurbs,
    /// Also NURBS whose first derivatives are continuous inside the rectangle; extrusions,
    /// revolutions, lofts and sweeps of curves with derivatives, whose tangents do not jump; and
    /// offsets, by their bases moved by the sum of the distances.
    Every,
}

impl OffsetBases {
    /// The minimum offset support and snapped interval along one NURBS axis.
    pub fn spline_axis(
        knots: &crate::nurbs::KnotVector,
        interval: [f64; 2],
    ) -> Result<(Self, [f64; 2]), GeometryError> {
        let (start, end) = knots.domain();
        let targets = knots.breakpoints().collect::<Vec<_>>();
        let [lo, hi] = rounding::snap_range(
            interval[0],
            interval[1],
            &targets,
            rounding::range_size(start, end),
        )
        .filter(|[lo, hi]| start <= *lo && *hi <= end)
        .ok_or(GeometryError::SurfaceDomain)?;
        let mut bases = Self::TorusAndSmoothNurbs;
        for run in knots.knots().chunk_by(|a, b| a == b) {
            if lo < run[0] && run[0] < hi {
                match knots.degree().saturating_sub(run.len()) {
                    0 => return Err(GeometryError::OffsetContinuity),
                    1 => bases = Self::Every,
                    _ => {}
                }
            }
        }
        Ok((bases, [lo, hi]))
    }
}

#[derive(Clone, Debug)]
struct CertifiedPatch {
    range: [UVmm; 2],
    bounds: SurfaceBounds,
}

/// A surface moved by `distance` along its normal, `S_u × S_v` normalised, over a rectangle of its
/// parameters, outside which they are clamped. Its `S_u × S_v` is proven not to vanish; whether it
/// meets itself is not checked.
#[derive(Clone, Debug)]
pub struct Offset {
    base: Arc<Surface>,
    distance: f64,
    range: [UVmm; 2],
    patches: Arc<[CertifiedPatch]>,
    required_patches: usize,
    breaks: [Vec<f64>; 2],
    /// The base's period along each parameter the rectangle spans one of.
    periods: [Option<f64>; 2],
    hierarchy: KeptSurfaceHierarchy,
}

impl Offset {
    /// The offset of a base [`OffsetOptions::bases`] takes, other than an offset, over the
    /// rectangle, which is inside its domain.
    /// [`UnsupportedOffset`](GeometryError::UnsupportedOffset) for other bases, and
    /// [`OffsetContinuity`](GeometryError::OffsetContinuity) where the derivatives they need may
    /// jump inside the rectangle.
    pub fn new(
        base: Arc<Surface>,
        distance: f64,
        range: [UVmm; 2],
        options: &OffsetOptions,
    ) -> Result<Self, GeometryError> {
        check_offset(distance, range)?;
        let every = options.bases == OffsetBases::Every;
        let nurbs = match base.as_ref() {
            Surface::Torus(_) => return Self::torus(base, distance, range, options),
            Surface::Nurbs(nurbs) => nurbs,
            Surface::Extrusion(_)
            | Surface::Revolution(_)
            | Surface::Loft(_)
            | Surface::Sweep(_)
                if every =>
            {
                return Self::bounded(base, distance, range, options);
            }
            _ => return Err(GeometryError::UnsupportedOffset),
        };
        let nurbs = nurbs.nurbs();
        let [mut lo, mut hi] = range;
        let mut breaks = [Vec::new(), Vec::new()];
        let axes = [nurbs.u_knots(), nurbs.v_knots()];
        for (axis, knots) in axes.into_iter().enumerate() {
            let (bases, interval) = OffsetBases::spline_axis(knots, [lo.0[axis], hi.0[axis]])?;
            if bases == OffsetBases::Every && !every {
                return Err(GeometryError::OffsetContinuity);
            }
            [lo.0[axis], hi.0[axis]] = interval;
            breaks[axis].extend(
                knots
                    .breakpoints()
                    .filter(|&t| lo.0[axis] < t && t < hi.0[axis]),
            );
        }
        let range = [lo, hi];
        let mut pending = nurbs
            .bezier_patches()
            .into_iter()
            .filter(|p| p.u.0 < hi.u() && lo.u() < p.u.1 && p.v.0 < hi.v() && lo.v() < p.v.1)
            .map(|mut p| {
                for axis in 0..2 {
                    if [p.u, p.v][axis].0 < lo.0[axis] {
                        let [_, right] = p.split(axis, lo.0[axis])?;
                        p = right;
                    }
                    if [p.u, p.v][axis].1 > hi.0[axis] {
                        let [left, _] = p.split(axis, hi.0[axis])?;
                        p = left;
                    }
                }
                Some(p)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(GeometryError::OffsetRegularity)?;
        if pending.is_empty() || pending.len() > options.max_patches {
            return Err(GeometryError::OffsetRegularity);
        }
        let hull = nurbs.control_box();
        let size = hull.min.abs().max(hull.max.abs()).length();
        let (least, most) = nurbs
            .homogeneous()
            .iter()
            .fold((f64::INFINITY, 0_f64), |(lo, hi), h| {
                (lo.min(h.weight), hi.max(h.weight))
            });
        let weight_ratio = most / least;
        // Each axis accumulates one row of basis terms. The factor covers each term's
        // basis evaluation as well as its contribution to the two nested sums.
        let terms = axes
            .map(|knots| knots.degree() + 1)
            .into_iter()
            .sum::<usize>();
        let point_error = ROUNDING * terms as f64 * size * weight_ratio;
        let mut patches = Vec::new();
        let mut senses = Senses::default();
        let mut examined = 0;
        while let Some(patch) = pending.pop() {
            if examined >= options.max_patches {
                return Err(GeometryError::OffsetRegularity);
            }
            examined += 1;
            let bounds = patch
                .derivative_bounds::<4>()
                .ok_or(GeometryError::OffsetRegularity)?;
            let range = [
                UVmm::new(patch.u.0, patch.v.0),
                UVmm::new(patch.u.1, patch.v.1),
            ];
            let centre = UVmm(range[0].0 + (range[1].0 - range[0].0) / 2.);
            let at = base
                .partial_derivatives::<4>(centre)
                .ok_or(GeometryError::UnsupportedOffset)?;
            // Rational differentiation also differentiates the denominator. Each division by its
            // least weight can amplify an error.
            let rational = match least == most {
                true => 1.,
                false => RATIONAL_DERIVATIVE * weight_ratio,
            };
            let [[u, uu], [v, vv]] = std::array::from_fn(|axis| {
                let [first, second] = basis_derivative_sums(axes[axis], centre.0[axis]);
                [first * rational, second * rational * rational]
            });
            let first_error = [point_error * u, point_error * v];
            let second_error = [point_error * uu, point_error * u * v, point_error * vv];
            let axis = match certify(bounds, &at, range, distance, first_error, second_error) {
                Certification::Regular(bounds) => {
                    senses.see(normal_turn(&at, distance))?;
                    patches.push(CertifiedPatch { range, bounds });
                    continue;
                }
                Certification::Split(axis) => axis,
            };
            let [left, right] = patch
                .split(axis, centre.0[axis])
                .ok_or(GeometryError::OffsetRegularity)?;
            pending.extend([right, left]);
        }
        Ok(Self {
            base,
            distance,
            range,
            required_patches: examined,
            patches: patches.into(),
            breaks,
            periods: [None; 2],
            hierarchy: KeptSurfaceHierarchy::default(),
        })
    }

    /// The offset of an extrusion, revolution, loft or sweep, proven regular over boxes of the
    /// rectangle, split at the base's breaks, from the bounds [`Bounded`] gives.
    fn bounded(
        base: Arc<Surface>,
        distance: f64,
        range: [UVmm; 2],
        options: &OffsetOptions,
    ) -> Result<Self, GeometryError> {
        let bounded = Bounded::new(&base)?;
        let [min, max] = bounded.domain();
        let [lo, hi] = range;
        if lo.u() < min.x || lo.v() < min.y || hi.u() > max.x || hi.v() > max.y {
            return Err(GeometryError::SurfaceDomain);
        }
        let breaks = bounded.breaks(range)?;
        let mut pending = pieces(range, &breaks);
        // A base whose `S_u × S_v` vanishes at a corner of a piece, to rounding of the piece's
        // bounds, such as a profile turned from a point on the axis.
        for piece in &pending {
            let Some(bounds) = bounded.bounds(*piece) else {
                continue;
            };
            let scale = bounds.derivatives[1][0] * bounds.derivatives[0][1];
            for corner in 0..4 {
                let uv = UVmm::new(piece[corner & 1].u(), piece[corner >> 1].v());
                let Some(at) = base_derivatives::<2>(&base, uv) else {
                    continue;
                };
                let jacobian = at[1][0].cross(at[0][1]).length();
                if rounding::sign(jacobian, ROUNDING * scale) == rounding::Sign::Zero {
                    return Err(GeometryError::OffsetBaseIrregular);
                }
            }
        }
        let mut patches = Vec::new();
        let mut senses = Senses::default();
        let mut folded = false;
        // Each split adds a box, so at most `max_patches` boxes are split or kept.
        while let Some(range) = pending.pop() {
            if patches.len() + pending.len() >= options.max_patches {
                return Err(match folded {
                    true => GeometryError::OffsetRegularity,
                    false => GeometryError::OffsetPatchLimit(options.max_patches),
                });
            }
            let bounds = bounded
                .bounds(range)
                .ok_or(GeometryError::OffsetRegularity)?;
            let half = (range[1].0 - range[0].0) / 2.;
            let centre = UVmm(range[0].0 + half);
            let at =
                base_derivatives::<4>(&base, centre).ok_or(GeometryError::UnsupportedOffset)?;
            let turn = normal_turn(&at, distance);
            folded |= match turn {
                NormalTurn::Base => return Err(GeometryError::OffsetBaseIrregular),
                NormalTurn::Turned(TurnedOver::One | TurnedOver::Both) => true,
                NormalTurn::Turned(TurnedOver::Neither) | NormalTurn::Unknown => false,
            };
            // Each first and second derivative is within the next ones' bounds over the half
            // widths of its value at the centre, which is tighter than its own bound in a small
            // box.
            let mut derivatives = bounds.derivatives;
            let [eu, ev] = bounds.first_error;
            let [euu, euv, evv] = bounds.second_error;
            for (i, j, error) in [
                (2, 0, euu),
                (1, 1, euv),
                (0, 2, evv),
                (1, 0, eu),
                (0, 1, ev),
            ] {
                let local = at[i][j].length()
                    + error
                    + derivatives[i + 1][j] * half.x
                    + derivatives[i][j + 1] * half.y;
                derivatives[i][j] = derivatives[i][j].min(local * (1. + ROUNDING));
            }
            let axis = match certify(
                derivatives,
                &at,
                range,
                distance,
                bounds.first_error,
                bounds.second_error,
            ) {
                Certification::Regular(bounds) => {
                    senses.see(turn)?;
                    patches.push(CertifiedPatch { range, bounds });
                    continue;
                }
                Certification::Split(axis) => axis,
            };
            let middle = centre.0[axis];
            if !(range[0].0[axis] < middle && middle < range[1].0[axis]) {
                return Err(GeometryError::OffsetRegularity);
            }
            let (mut left, mut right) = (range, range);
            left[1].0[axis] = middle;
            right[0].0[axis] = middle;
            pending.extend([right, left]);
        }
        let periods = std::array::from_fn(|axis| {
            base.periods()[axis].filter(|p| rounding::is_whole_period(lo.0[axis], hi.0[axis], *p))
        });
        Ok(Self {
            base,
            distance,
            range,
            required_patches: patches.len(),
            patches: patches.into(),
            breaks,
            periods,
            hierarchy: KeptSurfaceHierarchy::default(),
        })
    }

    fn torus(
        base: Arc<Surface>,
        distance: f64,
        range: [UVmm; 2],
        options: &OffsetOptions,
    ) -> Result<Self, GeometryError> {
        let Surface::Torus(t) = base.as_ref() else {
            return Err(GeometryError::UnsupportedOffset);
        };
        if options.max_patches == 0 {
            return Err(GeometryError::OffsetRegularity);
        }
        for corner in 0..4 {
            let uv = UVmm::new(range[corner & 1].u(), range[corner >> 1].v());
            let at = base
                .partial_derivatives::<4>(uv)
                .ok_or(GeometryError::Coefficient)?;
            if at.iter().flatten().any(|d| !d.is_finite())
                || evaluate::<3, 4>(&at, distance).is_none()
            {
                return Err(GeometryError::Coefficient);
            }
        }
        let (big, small) = (t.major_radius(), t.minor_radius());
        let signed = small + distance;
        let angles = [range[0].v() / small, range[1].v() / small];
        let cos = cosine_range(angles).ok_or(GeometryError::Coefficient)?;
        let base_rounding = ROUNDING * (big + small);
        let minimum_base_rho = big + small * cos[0] - base_rounding;
        if !(minimum_base_rho.is_finite() && minimum_base_rho > 0.) {
            return Err(GeometryError::OffsetRegularity);
        }
        let rho = cos.map(|c| big + signed * c);
        let minimum_rho = if rho[0].is_sign_negative() == rho[1].is_sign_negative() {
            rho[0].abs().min(rho[1].abs())
        } else {
            0.
        };
        let radial_rounding = ROUNDING * (big + signed.abs());
        let tube_rounding = ROUNDING * (small + distance.abs());
        let minimum_rho = minimum_rho - radial_rounding;
        let minimum_tube = signed.abs() - tube_rounding;
        if !(minimum_rho > 0. && minimum_tube > 0.) {
            return Err(GeometryError::OffsetRegularity);
        }
        let maximum_rho = rho[0].abs().max(rho[1].abs()) + radial_rounding;
        let maximum_tube = signed.abs() + tube_rounding;
        let first = [maximum_rho / big, maximum_tube / small].map(|b| b * (1. + ROUNDING));
        let second = [
            maximum_rho / big / big,
            maximum_tube / big / small,
            maximum_tube / small / small,
        ]
        .map(|b| b * (1. + ROUNDING));
        let minimum_jacobian =
            (minimum_rho / big) * (minimum_tube / small) - ROUNDING * first[0] * first[1];
        if !(minimum_jacobian.is_finite()
            && minimum_jacobian > 0.
            && first.iter().chain(&second).all(|d| d.is_finite()))
        {
            return Err(GeometryError::OffsetRegularity);
        }
        let patch = CertifiedPatch {
            range,
            bounds: SurfaceBounds {
                first,
                second,
                minimum_jacobian,
            },
        };
        Ok(Self {
            base,
            distance,
            range,
            required_patches: 1,
            patches: vec![patch].into(),
            breaks: [Vec::new(), Vec::new()],
            periods: [None; 2],
            hierarchy: KeptSurfaceHierarchy::default(),
        })
    }

    /// The smallest patch budget that can reproduce this regularity proof.
    pub fn required_patches(&self) -> usize {
        self.required_patches
    }

    /// The surface that is moved.
    pub fn base(&self) -> &Arc<Surface> {
        &self.base
    }

    /// The distance the base is moved along its normal, in millimetres; negative to move it against
    /// the normal.
    pub fn distance(&self) -> f64 {
        self.distance
    }

    /// The lowest and highest parameters of the rectangle the offset covers.
    pub fn rectangle(&self) -> [UVmm; 2] {
        self.range
    }

    /// `1` where the offset's `S_u × S_v` points the way its base's does, and `-1` where it points
    /// the other way, which is the same all over the rectangle.
    pub fn normal_sense(&self) -> Result<f64, GeometryError> {
        Ok(self.turned_over()?.normal_sense())
    }

    /// Along how many of its base's principal directions the offset is past the radius of
    /// curvature, which is the same all over the rectangle.
    pub fn turned_over(&self) -> Result<TurnedOver, GeometryError> {
        let [lo, hi] = self.range;
        let centre = UVmm(lo.0 + (hi.0 - lo.0) / 2.);
        let base = base_derivatives::<2>(&self.base, centre).ok_or(GeometryError::Coefficient)?;
        let moved = self
            .partial_derivatives::<2>(centre)
            .ok_or(GeometryError::Coefficient)?;
        TurnedOver::of([base[1][0], base[0][1]], [moved[1][0], moved[0][1]])
            .ok_or(GeometryError::OffsetRegularity)
    }

    /// `uv` taken round into the rectangle along a parameter with a period, and clamped to it
    /// along one without.
    fn inside(&self, uv: UVmm) -> UVmm {
        let [lo, hi] = self.range;
        let [u, v] = [0, 1].map(|axis| {
            let (lo, hi, at) = (lo.0[axis], hi.0[axis], uv.0[axis]);
            match self.periods[axis] {
                Some(period) if !(lo..=hi).contains(&at) => lo + (at - lo).rem_euclid(period),
                _ => at.clamp(lo, hi),
            }
        });
        UVmm::new(u, v)
    }

    /// The base's period along each parameter the rectangle spans exactly one of, for an
    /// extrusion, revolution, loft or sweep; none for other bases.
    pub fn periods(&self) -> [Option<f64>; 2] {
        self.periods
    }

    /// The values of `u`, then of `v`, inside the rectangle where the offset's derivatives may
    /// jump, in order.
    pub fn derivative_breaks(&self) -> [Vec<f64>; 2] {
        self.breaks.clone()
    }

    /// The point and its mixed derivatives by `u` and `v` up to order `COUNT - 1` together, those
    /// of higher order zero, from the right at a knot inside the rectangle and from inside at its
    /// ends; `None` for `COUNT` above 3.
    pub fn partial_derivatives<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        let uv = self.inside(uv);
        match COUNT {
            0 => Some([[Vector3::ZERO; COUNT]; COUNT]),
            1 => self.evaluate::<COUNT, 2>(uv),
            2 => self.evaluate::<COUNT, 3>(uv),
            3 => self.evaluate::<COUNT, 4>(uv),
            _ => None,
        }
    }

    fn evaluate<const COUNT: usize, const BASE: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        let at = match self.base.as_ref() {
            Surface::Nurbs(base) => base.nurbs().derivatives_from_left::<BASE>(
                uv.0,
                [uv.u() == self.range[1].u(), uv.v() == self.range[1].v()],
            ),
            base => base_derivatives::<BASE>(base, uv)?,
        };
        evaluate(&at, self.distance)
    }

    /// The point at `uv`; NaN where the base has no derivatives there.
    pub fn point(&self, uv: UVmm) -> Point3 {
        self.point_and_derivatives(uv).0
    }

    /// The derivatives of the point by `u` and by `v` at `uv`; NaN where the base has no
    /// derivatives there.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`; NaN where the base has no
    /// derivatives there.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        match self.partial_derivatives::<2>(uv) {
            Some(d) => (d[0][0], [d[1][0], d[0][1]]),
            None => (Point3::splat(f64::NAN), [Vector3::splat(f64::NAN); 2]),
        }
    }

    /// Proven bounds over the box from `lo` to `hi`, clamped to the rectangle.
    pub fn derivative_bounds(&self, lo: UVmm, hi: UVmm) -> Option<SurfaceBounds> {
        // A box past the rectangle along a period goes round onto all of it there.
        let round = [0, 1].map(|axis| {
            let [from, to] = [lo.0[axis].min(hi.0[axis]), lo.0[axis].max(hi.0[axis])];
            self.periods[axis].is_some()
                && (from < self.range[0].0[axis] || to > self.range[1].0[axis])
        });
        let [a, b] = [lo, hi].map(|uv| self.inside(uv));
        let (mut lo, mut hi) = (UVmm(a.0.min(b.0)), UVmm(a.0.max(b.0)));
        for axis in (0..2).filter(|&axis| round[axis]) {
            lo.0[axis] = self.range[0].0[axis];
            hi.0[axis] = self.range[1].0[axis];
        }
        let empty = SurfaceBounds {
            first: [0.; 2],
            second: [0.; 3],
            minimum_jacobian: f64::INFINITY,
        };
        let result = self
            .patches
            .iter()
            .filter(|p| {
                p.range[0].u() <= hi.u()
                    && lo.u() <= p.range[1].u()
                    && p.range[0].v() <= hi.v()
                    && lo.v() <= p.range[1].v()
            })
            .fold(empty, |most, patch| SurfaceBounds {
                first: std::array::from_fn(|i| most.first[i].max(patch.bounds.first[i])),
                second: std::array::from_fn(|i| most.second[i].max(patch.bounds.second[i])),
                minimum_jacobian: most.minimum_jacobian.min(patch.bounds.minimum_jacobian),
            });
        result.minimum_jacobian.is_finite().then_some(result)
    }

    /// The surface's hierarchy: its certified patches, each cut to [`OFFSET_LIMITS`] with its
    /// proven bounds and keeping them, built the first time it is asked for and shared by its
    /// clones.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.hierarchy.get_or_init(|| {
            let point = |uv: Point2| self.point(UVmm(uv));
            let derivatives = |uv: Point2| self.derivatives(UVmm(uv));
            let mut cut = Vec::new();
            if Bounded::new(&self.base).is_ok() {
                // Many small certified boxes: each leaf takes the union of the bounds of those it
                // meets, from the pieces between the breaks, halved only as the limits need.
                // The certified boxes cover the rectangle, so every box in it meets one; the
                // bounds over a larger box hold over a smaller one inside it.
                let whole = self.derivative_bounds(self.range[0], self.range[1]);
                for [lo, hi] in pieces(self.range, &self.breaks)
                    .into_iter()
                    .map(|p| p.map(|uv| uv.0))
                {
                    let Some(bounds) = self.derivative_bounds(UVmm(lo), UVmm(hi)).or(whole) else {
                        continue;
                    };
                    let leaf = bounded_leaf(&point, &derivatives, lo, hi, Some(&bounds));
                    crate::nurbs::cut_to_limits(
                        (bounds, leaf),
                        |outer, leaf, axis| {
                            crate::nurbs::halved(leaf.lo, leaf.hi, axis).map(|(lo, hi)| {
                                let bounds =
                                    self.derivative_bounds(UVmm(lo), UVmm(hi)).unwrap_or(*outer);
                                let leaf =
                                    bounded_leaf(&point, &derivatives, lo, hi, Some(&bounds));
                                (bounds, leaf)
                            })
                        },
                        &OFFSET_LIMITS,
                        &mut cut,
                    );
                }
            } else {
                for patch in self.patches.iter() {
                    let [lo, hi] = patch.range.map(|uv| uv.0);
                    let leaf = bounded_leaf(&point, &derivatives, lo, hi, Some(&patch.bounds));
                    crate::nurbs::cut_to_limits(
                        (patch.bounds, leaf),
                        |bounds, leaf, axis| {
                            crate::nurbs::halved(leaf.lo, leaf.hi, axis).map(|(lo, hi)| {
                                (
                                    *bounds,
                                    bounded_leaf(&point, &derivatives, lo, hi, Some(bounds)),
                                )
                            })
                        },
                        &OFFSET_LIMITS,
                        &mut cut,
                    );
                }
            }
            let (bounds, leaves): (Vec<_>, Vec<_>) = cut.into_iter().unzip();
            SurfaceHierarchy::boxed(leaves, true, LeafData::Bounds(bounds))
        })
    }

    /// The nearest point inside the rectangle ([`search::project_cells`]).
    pub(super) fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        search::project_cells(self, self.hierarchy(), p, hint)
    }

    /// The point Newton steps from `hint` settle on ([`search::refine_cells`]).
    pub(super) fn refine_from(&self, p: &Point3, hint: UVmm) -> Result<UVmm, ProjectError> {
        search::refine_cells(self, self.hierarchy(), p, hint)
    }
}

/// `range` cut at `breaks` along each parameter, which are inside it and in order.
fn pieces([lo, hi]: [UVmm; 2], breaks: &[Vec<f64>; 2]) -> Vec<[UVmm; 2]> {
    let edges = |axis: usize| {
        std::iter::once(lo.0[axis])
            .chain(breaks[axis].iter().copied())
            .chain(std::iter::once(hi.0[axis]))
            .collect::<Vec<_>>()
    };
    let (us, vs) = (edges(0), edges(1));
    us.windows(2)
        .flat_map(|u| {
            vs.windows(2)
                .map(|v| [UVmm::new(u[0], v[0]), UVmm::new(u[1], v[1])])
        })
        .collect()
}

/// The base's point and its mixed derivatives up to order `COUNT - 1`, up to the third for the
/// lofts and sweeps [`Surface::partial_derivatives`] gives fewer of.
fn base_derivatives<const COUNT: usize>(
    base: &Surface,
    uv: UVmm,
) -> Option<[[Vector3; COUNT]; COUNT]> {
    match base {
        Surface::Loft(l) => l.partial_derivatives(uv),
        Surface::Sweep(s) => s.derivatives_to_third(uv),
        base => base.partial_derivatives(uv),
    }
}

fn evaluate<const COUNT: usize, const BASE: usize>(
    at: &[[Vector3; BASE]; BASE],
    distance: f64,
) -> Option<[[Vector3; COUNT]; COUNT]> {
    let w = at[1][0].cross(at[0][1]);
    let length = w.length();
    if !(length.is_finite() && length > 0.) {
        return None;
    }
    let n = w / length;
    let mut out = [[Vector3::ZERO; COUNT]; COUNT];
    out[0][0] = at[0][0] + distance * n;
    if COUNT > 1 {
        let w_u = at[2][0].cross(at[0][1]) + at[1][0].cross(at[1][1]);
        let w_v = at[1][1].cross(at[0][1]) + at[1][0].cross(at[0][2]);
        let r_u = n.dot(w_u);
        let r_v = n.dot(w_v);
        let n_u = (w_u - n * r_u) / length;
        let n_v = (w_v - n * r_v) / length;
        out[1][0] = at[1][0] + distance * n_u;
        out[0][1] = at[0][1] + distance * n_v;
        if COUNT > 2 {
            let w_uu =
                at[3][0].cross(at[0][1]) + 2. * at[2][0].cross(at[1][1]) + at[1][0].cross(at[2][1]);
            let w_uv =
                at[2][1].cross(at[0][1]) + at[2][0].cross(at[0][2]) + at[1][0].cross(at[1][2]);
            let w_vv =
                at[1][2].cross(at[0][1]) + 2. * at[1][1].cross(at[0][2]) + at[1][0].cross(at[0][3]);
            let second = |w_ij: Vector3, n_i: Vector3, n_j: Vector3, w_j: Vector3, r_i, r_j| {
                (w_ij - n_i * r_j - n_j * r_i - n * (n_i.dot(w_j) + n.dot(w_ij))) / length
            };
            out[2][0] = at[2][0] + distance * second(w_uu, n_u, n_u, w_u, r_u, r_u);
            out[1][1] = at[1][1] + distance * second(w_uv, n_u, n_v, w_v, r_u, r_v);
            out[0][2] = at[0][2] + distance * second(w_vv, n_v, n_v, w_v, r_v, r_v);
        }
    }
    out.iter().flatten().all(|d| d.is_finite()).then_some(out)
}

enum Certification {
    Regular(SurfaceBounds),
    Split(usize),
}

/// [`Coefficient`](GeometryError::Coefficient) for a distance that is not finite;
/// [`SurfaceDomain`](GeometryError::SurfaceDomain) for a range that is not finite or is empty along
/// either parameter.
pub(super) fn check_offset(distance: f64, [lo, hi]: [UVmm; 2]) -> Result<(), GeometryError> {
    if !distance.is_finite() {
        return Err(GeometryError::Coefficient);
    }
    if !lo.0.is_finite()
        || !hi.0.is_finite()
        || lo.u() >= hi.u()
        || lo.v() >= hi.v()
        || !(hi.0 - lo.0).is_finite()
    {
        return Err(GeometryError::SurfaceDomain);
    }
    Ok(())
}

/// The least and greatest cosine over the angles from `from` to `to`, widened by their rounding.
pub(super) fn cosine_range([from, to]: [f64; 2]) -> Option<[f64; 2]> {
    use std::f64::consts::PI;
    use std::f64::consts::TAU;
    if !(from.is_finite() && to.is_finite() && from <= to) {
        return None;
    }
    let angle_rounding = rounding::of(rounding::range_size(from, to));
    let (lo, hi) = (from - angle_rounding, to + angle_rounding);
    if hi - lo >= TAU {
        return Some([-1., 1.]);
    }
    let cosine_rounding = ROUNDING * (1. + from.abs().max(to.abs()));
    let mut minimum =
        golf_spaces::real::cos(from).min(golf_spaces::real::cos(to)) - cosine_rounding;
    let mut maximum =
        golf_spaces::real::cos(from).max(golf_spaces::real::cos(to)) + cosine_rounding;
    if ((lo - PI) / TAU).ceil() <= ((hi - PI) / TAU).floor() {
        minimum = -1.;
    }
    if (lo / TAU).ceil() <= (hi / TAU).floor() {
        maximum = 1.;
    }
    Some([minimum.max(-1.), maximum.min(1.)])
}

/// Cosine and sine over a closed interval in radians.
pub(in crate::geometry) fn trig_ranges(lo: f64, hi: f64) -> Option<([f64; 2], [f64; 2])> {
    use std::f64::consts::FRAC_PI_2;
    Some((
        cosine_range([lo, hi])?,
        cosine_range([lo - FRAC_PI_2, hi - FRAC_PI_2])?,
    ))
}

/// Bounds on the sums of the sizes of the first and second derivatives of the basis functions of
/// `knots` at `t`, from the knot differences the derivatives divide by.
pub(super) fn basis_derivative_sums(knots: &crate::nurbs::KnotVector, t: f64) -> [f64; 2] {
    let (p, k, ts) = (knots.degree(), knots.span(t), knots.knots());
    // Differentiating a basis function of degree `q` takes the difference of two of degree
    // `q - 1`, each over the knots that function runs across, which hold the span.
    let order = |q: usize| {
        let least = (k + 1 - q..=k)
            .map(|j| ts[j + q] - ts[j])
            .fold(f64::INFINITY, f64::min);
        2. * q as f64 / least
    };
    let first = order(p);
    let second = match p {
        0 | 1 => 0.,
        _ => first * order(p - 1),
    };
    [first, second]
}

/// Along how many of a surface's principal directions an offset of it is past the radius of
/// curvature. Past one, the offset's normal is the base's reversed; past both, it is the base's
/// and the surface is turned inside out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnedOver {
    /// The offset is past neither radius of curvature.
    Neither,
    /// The offset is past one radius of curvature, so its normal is the base's reversed.
    One,
    /// The offset is past both radii of curvature.
    Both,
}

impl TurnedOver {
    /// `1` where the offset's normal points the way its base's does, and `-1` where it points the
    /// other way.
    pub fn normal_sense(self) -> f64 {
        match self {
            TurnedOver::One => -1.,
            TurnedOver::Neither | TurnedOver::Both => 1.,
        }
    }

    /// How a parallel surface's tangents `[o_u, o_v]` turn over against those of the surface it
    /// is moved from, `[s_u, s_v]`, at the same parameters, where that surface is regular; `None`
    /// where rounding hides it.
    pub fn of([su, sv]: [Vector3; 2], [ou, ov]: [Vector3; 2]) -> Option<TurnedOver> {
        // The moved tangents are `A` applied to the others, with `A` self-adjoint in their metric
        // and eigenvalues `1 - d κ`, one for each principal curvature. Its determinant has the sign
        // of `(s_u × s_v) · (o_u × o_v)`; where that is positive, `A` is definite and
        // `s_u · o_u = <s_u, A s_u>` and `s_v · o_v` both have the sign of its eigenvalues.
        let base = su.cross(sv);
        match rounding::sign(
            base.dot(ou.cross(ov)),
            ROUNDING * base.length() * ou.length() * ov.length(),
        ) {
            rounding::Sign::Negative => return Some(TurnedOver::One),
            rounding::Sign::Zero | rounding::Sign::Unknown => return None,
            rounding::Sign::Positive => {}
        }
        let signs = [(su, ou), (sv, ov)]
            .map(|(s, o)| rounding::sign(s.dot(o), ROUNDING * s.length() * o.length()));
        let definite = signs
            .into_iter()
            .filter(|s| matches!(s, rounding::Sign::Positive | rounding::Sign::Negative))
            .collect::<Vec<_>>();
        match definite.as_slice() {
            [rounding::Sign::Positive] | [rounding::Sign::Positive, rounding::Sign::Positive] => {
                Some(TurnedOver::Neither)
            }
            [rounding::Sign::Negative] | [rounding::Sign::Negative, rounding::Sign::Negative] => {
                Some(TurnedOver::Both)
            }
            _ => None,
        }
    }
}

/// How the offset turns over against its base at a point, from the base's derivatives there.
enum NormalTurn {
    /// The base's `S_u × S_v` vanishes, to rounding.
    Base,
    Turned(TurnedOver),
    /// Rounding hides how.
    Unknown,
}

/// How the offset was seen to turn over against its base, over boxes proven regular. Inside a
/// piece between breaks it cannot change, but across a break it can.
#[derive(Default)]
struct Senses {
    seen: Option<TurnedOver>,
}

impl Senses {
    /// [`OffsetRegularity`](GeometryError::OffsetRegularity) once two ways are seen: the offset
    /// folds where two pieces meet.
    fn see(&mut self, turn: NormalTurn) -> Result<(), GeometryError> {
        let NormalTurn::Turned(turned) = turn else {
            return Ok(());
        };
        match self.seen.replace(turned) {
            Some(seen) if seen != turned => Err(GeometryError::OffsetRegularity),
            _ => Ok(()),
        }
    }
}

fn normal_turn(at: &[[Vector3; 4]; 4], distance: f64) -> NormalTurn {
    let base = at[1][0].cross(at[0][1]);
    let base_size = at[1][0].length() * at[0][1].length();
    if rounding::sign(base.length(), ROUNDING * base_size) == rounding::Sign::Zero {
        return NormalTurn::Base;
    }
    let Some(o) = evaluate::<2, 4>(at, distance) else {
        return NormalTurn::Unknown;
    };
    match TurnedOver::of([at[1][0], at[0][1]], [o[1][0], o[0][1]]) {
        Some(turned) => NormalTurn::Turned(turned),
        None => NormalTurn::Unknown,
    }
}

fn certify(
    b: [[f64; 4]; 4],
    at: &[[Vector3; 4]; 4],
    range: [UVmm; 2],
    distance: f64,
    [eu, ev]: [f64; 2],
    [euu, euv, evv]: [f64; 3],
) -> Certification {
    let half = (range[1].0 - range[0].0) / 2.;
    let w_u = b[2][0] * b[0][1] + b[1][0] * b[1][1];
    let w_v = b[1][1] * b[0][1] + b[1][0] * b[0][2];
    let cross_error =
        |a: f64, ea: f64, b: f64, eb: f64| ea * b + a * eb + ea * eb + ROUNDING * a * b;
    let (bu, bv) = (b[1][0], b[0][1]);
    let ew = cross_error(bu, eu, bv, ev);
    let minimum = at[1][0].cross(at[0][1]).length() - w_u * half.x - w_v * half.y - ew;
    if !(minimum.is_finite() && minimum > 0.) {
        return Certification::Split(usize::from(w_v * half.y > w_u * half.x));
    }
    let w_uu = b[3][0] * b[0][1] + 2. * b[2][0] * b[1][1] + b[1][0] * b[2][1];
    let w_uv = b[2][1] * b[0][1] + b[2][0] * b[0][2] + b[1][0] * b[1][2];
    let w_vv = b[1][2] * b[0][1] + 2. * b[1][1] * b[0][2] + b[1][0] * b[0][3];
    let [n_u, n_v] = [w_u / minimum, w_v / minimum];
    // Differentiating w/|w| twice bounds |n_ij| by |w_ij|/|w| + 3|w_i||w_j|/|w|².
    let normal_second = [
        w_uu / minimum + 3. * n_u * n_u,
        w_uv / minimum + 3. * n_u * n_v,
        w_vv / minimum + 3. * n_v * n_v,
    ];
    let d = distance.abs();
    let first = [b[1][0] + d * n_u, b[0][1] + d * n_v].map(|b| b * (1. + ROUNDING));
    let second = [
        b[2][0] + d * normal_second[0],
        b[1][1] + d * normal_second[1],
        b[0][2] + d * normal_second[2],
    ]
    .map(|b| b * (1. + ROUNDING));
    let variation = [
        half.x * (second[0] * first[1] + first[0] * second[1]),
        half.y * (second[1] * first[1] + first[0] * second[2]),
    ];
    let split = Certification::Split(usize::from(variation[1] > variation[0]));
    let Some(o) = evaluate::<3, 4>(at, distance) else {
        return split;
    };
    let ew_u = cross_error(b[2][0], euu, bv, ev) + cross_error(bu, eu, b[1][1], euv);
    let ew_v = cross_error(b[1][1], euv, bv, ev) + cross_error(bu, eu, b[0][2], evv);
    // n_i = (I - n nᵀ) w_i / |w|. Normalization changes n by at most 2 ew / minimum.
    // The two factors in n nᵀ and the reciprocal length give the factor five.
    let offset_error = |base_error, ew_i, n_i| {
        base_error + d * (ew_i / minimum + n_i * (NORMAL_ERROR * ew / minimum + ROUNDING))
    };
    let eou = offset_error(eu, ew_u, n_u) + ROUNDING * first[0];
    let eov = offset_error(ev, ew_v, n_v) + ROUNDING * first[1];
    let minimum_jacobian = o[1][0].cross(o[0][1]).length()
        - variation[0]
        - variation[1]
        - cross_error(first[0], eou, first[1], eov);
    if minimum_jacobian.is_finite()
        && minimum_jacobian > 0.
        && first.iter().chain(&second).all(|b| b.is_finite())
    {
        Certification::Regular(SurfaceBounds {
            first,
            second,
            minimum_jacobian,
        })
    } else {
        split
    }
}

impl CellSurface for Offset {
    fn rectangle(&self) -> [UVmm; 2] {
        self.range
    }

    fn closed_u(&self) -> bool {
        self.periods[0].is_some()
    }

    fn point(&self, uv: UVmm) -> Point3 {
        Offset::point(self, uv)
    }

    fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        Offset::derivatives(self, uv)
    }

    fn second_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2], [Vector3; 3]) {
        match self.partial_derivatives::<3>(uv) {
            Some(d) => (d[0][0], [d[1][0], d[0][1]], [d[2][0], d[1][1], d[0][2]]),
            None => (
                Point3::splat(f64::NAN),
                [Vector3::splat(f64::NAN); 2],
                [Vector3::splat(f64::NAN); 3],
            ),
        }
    }

    fn proven_second_bounds(&self) -> Option<[f64; 3]> {
        self.derivative_bounds(self.range[0], self.range[1])
            .map(|b| b.second)
    }
}

impl Depth for Offset {
    fn depth(&self) -> u8 {
        self.base.depth().saturating_add(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Boxes turned over a different number of ways fold along a break between them, whichever
    /// two ways they are.
    #[test]
    fn senses_refuse_any_two_ways_of_turning_over() {
        for (first, second) in [
            (TurnedOver::Neither, TurnedOver::One),
            (TurnedOver::One, TurnedOver::Both),
            (TurnedOver::Both, TurnedOver::Neither),
        ] {
            let mut senses = Senses::default();
            assert_eq!(senses.see(NormalTurn::Turned(first)), Ok(()));
            assert_eq!(senses.see(NormalTurn::Unknown), Ok(()));
            assert_eq!(senses.see(NormalTurn::Turned(first)), Ok(()));
            assert_eq!(
                senses.see(NormalTurn::Turned(second)),
                Err(GeometryError::OffsetRegularity),
                "{first:?} {second:?}"
            );
        }
    }

    #[test]
    fn an_offset_snaps_to_one_knot_and_keeps_a_nonempty_domain() {
        let net = crate::nurbs::NurbsSurface::new(
            crate::nurbs::KnotVector::new(vec![0., 0., 1., 2. - 1e-12, 2., 2.], 1, false)
                .expect("three linear spans"),
            crate::nurbs::KnotVector::bezier(1).expect("linear knots"),
            [0., 1., 2. - 1e-12, 2.]
                .into_iter()
                .flat_map(|x| [Point3::new(x, 0., 0.), Point3::new(x, 1., 0.)])
                .collect(),
            None,
        )
        .expect("planar net");
        let base = Arc::new(Surface::from(crate::geometry::NurbsSurface::new(net)));
        let range = |a, b| [UVmm::new(a, 0.), UVmm::new(b, 1.)];
        let options = OffsetOptions::default();
        let offset = |a, b| Offset::new(base.clone(), 0.1, range(a, b), &options);
        assert_eq!(
            offset(-1e-12, 1. + 1e-12)
                .expect("both ends snap")
                .rectangle(),
            range(0., 1.)
        );
        assert!(matches!(
            offset(-3e-12, 1.),
            Err(GeometryError::SurfaceDomain)
        ));
        assert!(matches!(
            offset(-1e-12, 0.),
            Err(GeometryError::SurfaceDomain)
        ));
        assert!(matches!(
            offset(0., 1. + 3e-12),
            Err(GeometryError::OffsetContinuity)
        ));
        assert!(matches!(offset(1., 2.), Err(GeometryError::SurfaceDomain)));
        let reduced = crate::geometry::offset_surface(base, 0.1, range(0., 1. + 1e-12), &options)
            .expect("range ends at the knot");
        assert_eq!(reduced.domain, range(0., 1.));
    }

    #[test]
    fn a_smooth_net_with_a_short_knot_span_has_an_offset() {
        // A flat bicubic whose `v` runs along y, with a span 1e-7 wide among spans of 0.5 that its
        // derivatives run smoothly across.
        let u = crate::nurbs::KnotVector::bezier(3).expect("cubic knots");
        let v = crate::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 0.5, 0.5 + 1e-7, 1., 1., 1., 1.],
            3,
            false,
        )
        .expect("clamped knots");
        let ys = (0..6)
            .map(|j| v.knots()[j + 1..=j + 3].iter().sum::<f64>() / 3.)
            .collect::<Vec<_>>();
        let points = (0..4)
            .flat_map(|i| ys.iter().map(move |&y| Point3::new(i as f64 / 3., y, 0.)))
            .collect();
        let net = crate::nurbs::NurbsSurface::new(u, v, points, None).expect("a flat net");
        let offset = Offset::new(
            Arc::new(Surface::from(crate::geometry::NurbsSurface::new(net))),
            0.1,
            [UVmm::new(0., 0.), UVmm::new(1., 1.)],
            &OffsetOptions::default(),
        );
        assert!(offset.is_ok(), "{:?}", offset.err());
    }

    #[test]
    fn translated_patches_need_resolvable_tangents_to_certify_an_offset() {
        let offset = |width, distance| {
            let origin = Point3::splat(1e12);
            let knots = crate::nurbs::KnotVector::bezier(1).expect("linear knots");
            let net = crate::nurbs::NurbsSurface::new(
                knots.clone(),
                knots,
                [Point3::ZERO, Point3::Y, Point3::X, Point3::X + Point3::Y]
                    .map(|p| origin + p * width)
                    .to_vec(),
                None,
            )
            .expect("square patch");
            Offset::new(
                Arc::new(Surface::from(crate::geometry::NurbsSurface::new(net))),
                distance,
                [UVmm::new(0., 0.), UVmm::new(1., 1.)],
                &OffsetOptions {
                    max_patches: 1,
                    ..OffsetOptions::default()
                },
            )
        };
        assert!(offset(100., 0.1).is_ok());
        for (width, distance) in [(1., 0.1), (100., 4000.)] {
            assert!(matches!(
                offset(width, distance),
                Err(GeometryError::OffsetRegularity)
            ));
        }
    }

    #[test]
    fn cosine_extrema_include_angle_rounding_after_many_periods() {
        let peak = std::f64::consts::TAU * 2e11;
        let near = peak + 1.;
        let far = peak + 2.;
        assert_eq!(cosine_range([near, near]).expect("finite angle")[1], 1.);
        assert!(cosine_range([far, far]).expect("finite angle")[1] < 1.);
    }
}
