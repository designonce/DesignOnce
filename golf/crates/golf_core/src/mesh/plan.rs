/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where to sample a 1D parameter range, from how many segments each part of it wants.

/// Segments wanted per unit of parameter, constant between consecutive breaks.
#[derive(Clone, Debug, PartialEq)]
pub struct Density {
    breaks: Vec<f64>,
    per_unit: Vec<f64>,
    /// The integral of the density from the first break to each break.
    cumulative: Vec<f64>,
}

/// Why a [`Density`] could not be made.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum DensityError {
    /// There are fewer than two breaks, the breaks do not increase, there is not one value fewer
    /// than breaks, or a value is negative or not finite.
    #[error("a density needs increasing breaks, one value fewer than breaks, none negative")]
    Malformed,
}

impl Density {
    /// The density `per_unit[i]` from `breaks[i]` to `breaks[i + 1]`.
    ///
    /// # Errors
    ///
    /// [`DensityError::Malformed`] where the breaks and values are not as it describes.
    pub fn new(breaks: Vec<f64>, per_unit: Vec<f64>) -> Result<Self, DensityError> {
        let increasing = breaks.windows(2).all(|w| w[0] < w[1]);
        let finite = per_unit.iter().all(|d| d.is_finite() && *d >= 0.);
        if breaks.len() < 2 || per_unit.len() + 1 != breaks.len() || !increasing || !finite {
            return Err(DensityError::Malformed);
        }
        let mut cumulative = vec![0.];
        for (w, d) in breaks.windows(2).zip(&per_unit) {
            let last = cumulative[cumulative.len() - 1];
            cumulative.push(last + (w[1] - w[0]) * d);
        }
        Ok(Self {
            breaks,
            per_unit,
            cumulative,
        })
    }

    /// The density `per_unit` from `from` to `to`.
    ///
    /// # Errors
    ///
    /// [`DensityError::Malformed`] where `from` is not below `to`, or `per_unit` is negative or
    /// not finite.
    pub fn uniform(from: f64, to: f64, per_unit: f64) -> Result<Self, DensityError> {
        Self::new(vec![from, to], vec![per_unit])
    }

    /// The first and last breaks.
    pub fn range(&self) -> (f64, f64) {
        (self.breaks[0], self.breaks[self.breaks.len() - 1])
    }

    /// The segments wanted over the whole range.
    pub fn total(&self) -> f64 {
        self.cumulative[self.cumulative.len() - 1]
    }

    /// Where the integral reaches `fraction` of the total. Evenly in the parameter where the
    /// total is zero.
    fn at_fraction(&self, fraction: f64) -> f64 {
        let (from, to) = self.range();
        let total = self.total();
        if total <= 0. {
            return from + (to - from) * fraction;
        }
        let target = fraction * total;
        let k = self
            .cumulative
            .partition_point(|&c| c < target)
            .clamp(1, self.breaks.len() - 1);
        let d = self.per_unit[k - 1];
        match d > 0. {
            true => {
                (self.breaks[k - 1] + (target - self.cumulative[k - 1]) / d).min(self.breaks[k])
            }
            false => self.breaks[k - 1],
        }
    }
}

/// Samples of a parameter range, evenly spaced in a [`Density`]'s integral.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    params: Vec<f64>,
}

impl Plan {
    /// The fewest segments over which the density integrates to at most one each, and at least
    /// three on a closed range.
    pub fn new(density: Density, closed: bool) -> Self {
        // Rounding can leave a whole number of segments slightly above itself.
        let wanted = (density.total() - 1e-9).ceil().max(1.) as usize;
        let segments = if closed { wanted.max(3) } else { wanted };
        let (from, to) = density.range();
        let params = (0..=segments)
            .map(|i| match i {
                0 => from,
                i if i == segments => to,
                i => density.at_fraction(i as f64 / segments as f64),
            })
            .collect();
        Self { params }
    }

    /// The samples, from the start of the range to its end.
    pub fn params(&self) -> &[f64] {
        &self.params
    }

    /// The sample halfway between samples `i` and `j`, or `None` where they are neighbours.
    pub fn between(&self, i: usize, j: usize) -> Option<usize> {
        let (lo, hi) = (i.min(j), i.max(j));
        (hi - lo >= 2).then_some((lo + hi) / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_density_spaces_evenly() {
        let plan = Plan::new(Density::uniform(0., 10., 0.4).expect("valid"), false);
        assert_eq!(plan.params(), &[0., 2.5, 5., 7.5, 10.]);
    }

    #[test]
    fn a_closed_range_gets_three_segments() {
        let plan = Plan::new(Density::uniform(0., 6., 0.).expect("valid"), true);
        assert_eq!(plan.params(), &[0., 2., 4., 6.]);
    }

    #[test]
    fn denser_parts_get_more_samples() {
        let density = Density::new(vec![0., 1., 4.], vec![2., 0.]).expect("valid");
        let plan = Plan::new(density, false);
        assert_eq!(plan.params(), &[0., 0.5, 4.]);
    }

    #[test]
    fn between_neighbours_is_nothing() {
        let plan = Plan::new(Density::uniform(0., 8., 1.).expect("valid"), false);
        assert_eq!(plan.between(2, 3), None);
        assert_eq!(plan.between(2, 6), Some(4));
        assert_eq!(plan.between(6, 3), Some(4));
    }
}
