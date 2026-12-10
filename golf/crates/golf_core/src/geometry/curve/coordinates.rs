/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::marker::PhantomData;

use golf_spaces::Coords;

use super::Map;
use crate::geometry::CurveHierarchy;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::geometry::kept_hierarchy::KeptHierarchy;

/// The most Newton steps a projection takes.
const MAX_STEPS: usize = 32;

/// A curve whose each coordinate is a map of `u`, so that each can be exact, or fitted, apart from
/// the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Coordinates<V: Coords> {
    /// One for each coordinate, all of one span.
    maps: Vec<Map>,
    of: PhantomData<fn() -> V>,
    hierarchy: KeptHierarchy<CurveHierarchy<V>>,
}

impl<V: Coords> Coordinates<V> {
    /// The curve with one map for each coordinate of `V`, in order. Maps that are not one for
    /// each coordinate, or not all of one positive span, are [`GeometryError::Length`].
    pub fn new(maps: Vec<Map>) -> Result<Self, GeometryError> {
        let span = maps.first().map_or(0., Map::span);
        if !(maps.len() == V::DIM && span > 0. && maps.iter().all(|m| m.span() == span)) {
            return Err(GeometryError::Length(span));
        }
        Ok(Self {
            maps,
            of: PhantomData,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// The curve scaled by `by` about its origin, at the same `u`.
    pub(in crate::geometry) fn scaled(&self, by: f64) -> Result<Self, GeometryError> {
        Self::new(
            self.maps
                .iter()
                .map(|m| m.scaled(by))
                .collect::<Result<_, _>>()?,
        )
    }

    /// The maps, one for each coordinate, in order.
    pub fn maps(&self) -> &[Map] {
        &self.maps
    }

    /// The curve's hierarchy, with bounds estimated from samples, built the first time it is asked
    /// for and shared by its clones.
    pub fn hierarchy(&self) -> &CurveHierarchy<V> {
        let span = self.span();
        self.hierarchy.estimated(
            |u| self.point(Umm(u)),
            |u| self.tangent(Umm(u)),
            span,
            || self.interior_breaks(0., span),
        )
    }

    pub(in crate::geometry) fn interior_breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        let mut breaks: Vec<f64> = self
            .maps
            .iter()
            .flat_map(|map| map.hierarchy_breaks(lo, hi))
            .collect();
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        breaks
    }

    pub(in crate::geometry) fn second_most(&self, (lo, hi): (f64, f64)) -> Option<f64> {
        let mut sq_sum = 0.0_f64;
        for map in &self.maps {
            let bound = map.nurbs_second_most(lo, hi)?;
            sq_sum += bound * bound;
        }
        Some(sq_sum.sqrt())
    }

    /// The span of `u`, shared by every map: the curve runs from zero to it.
    pub fn span(&self) -> f64 {
        self.maps[0].span()
    }

    /// The point at `u`.
    pub fn point(&self, u: Umm) -> V {
        V::from_fn(|i| self.maps[i].at(u.0))
    }

    /// The derivative of the point by `u`, at `u`.
    pub fn tangent(&self, u: Umm) -> V {
        V::from_fn(|i| self.maps[i].rate(u.0))
    }

    /// A parameter where the curve is nearest `p`: by Gauss-Newton steps from the hint and from
    /// `seed`, taking the nearer.
    pub(super) fn project(&self, p: &V, hint: Option<Umm>, seed: f64) -> Umm {
        let span = self.span();
        let distance = |u: f64| (self.point(Umm(u)) - *p).length();
        let refine = |mut u: f64| {
            for _ in 0..MAX_STEPS {
                let (r, t) = (self.point(Umm(u)) - *p, self.tangent(Umm(u)));
                let step = r.dot(t) / t.length_squared();
                if !step.is_finite() {
                    break;
                }
                u = (u - step).clamp(0., span);
                if step.abs() <= 1e-15 * (1. + u.abs()) {
                    break;
                }
            }
            u
        };
        let found = [Some(seed), hint.map(|h| h.0)]
            .into_iter()
            .flatten()
            .map(refine)
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
            .unwrap_or(seed);
        Umm(found)
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;

    /// `x = u` and `y = u²`, each a cubic map, which fits them exactly.
    fn parabola() -> Coordinates<Vector2> {
        let breaks = [0., 2.];
        let line = (0..=8)
            .map(|i| i as f64 / 4.)
            .map(|u| (u, u))
            .collect::<Vec<_>>();
        let square = (0..=8)
            .map(|i| i as f64 / 4.)
            .map(|u| (u, u * u))
            .collect::<Vec<_>>();
        Coordinates::new(vec![
            Map::fit(&breaks, &line).expect("enough points"),
            Map::fit(&breaks, &square).expect("enough points"),
        ])
        .expect("the maps span the same")
    }

    #[test]
    fn each_coordinate_is_its_map() {
        const EXPECTED: Point2 = Point2::new(1.5, 2.25);
        assert_eq!(parabola().point(Umm(1.5)), EXPECTED);
    }

    #[test]
    fn a_requested_foot_on_the_parabola_accounts_for_curvature() {
        let curve = crate::geometry::Curve::Coordinates(parabola());
        let foot = curve.point(Umm(1.));
        let need = 1e-8;
        for p in [foot, foot + Vector2::new(2., -1.)] {
            let found = curve
                .project_for(
                    &p,
                    Some(Umm(1.2)),
                    crate::geometry::ProjectionRequest::Foot(need),
                )
                .expect("unique minimum");
            assert!(curve.point(found).distance(foot) <= need);
        }
    }

    #[test]
    fn a_point_on_it_projects_to_its_own_u() {
        const EXPECTED: Umm = Umm(1.5);
        let curve = parabola();
        assert_eq!(curve.project(&curve.point(Umm(1.5)), None, 1.), EXPECTED);
    }
}
