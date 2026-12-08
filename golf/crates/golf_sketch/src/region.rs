/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::Location;
use golf_core::geometry::Umm;

use crate::Wire;

/// An area of a sketch: an outer wire running anticlockwise and the holes in it, each running
/// clockwise.
#[derive(Clone, Debug)]
pub struct Region {
    /// The boundary, closed and running anticlockwise.
    pub outer: Wire,
    /// The holes, each closed and running clockwise.
    pub holes: Vec<Wire>,
}

impl Region {
    /// The outer wire's area less its holes'.
    pub fn area(&self) -> f64 {
        self.outer.signed_area() + self.holes.iter().map(Wire::signed_area).sum::<f64>()
    }
}

/// What a builder sweeps: a region, or a chain, an open wire whose curves bound no area.
#[derive(Clone, Copy, Debug)]
pub enum Profile<'a> {
    /// A region, with its holes.
    Region(&'a Region),
    /// An open wire.
    Chain(&'a Wire),
}

impl Profile<'_> {
    /// The region's outer wire and holes, or the chain.
    pub fn wires(&self) -> Vec<&Wire> {
        match self {
            Self::Region(region) => std::iter::once(&region.outer)
                .chain(&region.holes)
                .collect(),
            Self::Chain(chain) => vec![chain],
        }
    }
}

impl<'a> From<&'a Region> for Profile<'a> {
    fn from(region: &'a Region) -> Self {
        Self::Region(region)
    }
}

impl<'a> From<&'a Wire> for Profile<'a> {
    fn from(chain: &'a Wire) -> Self {
        Self::Chain(chain)
    }
}

/// The regions the closed wires bound. A wire inside an even number of others bounds a region
/// from outside; one inside an odd number is a hole in the innermost wire around it. Open wires,
/// and wires that enclose no point, bound nothing. Regions are ordered as their outer wires are
/// given.
pub fn regions(wires: &[Wire]) -> Vec<Region> {
    let (closed, anticlockwise): (Vec<_>, Vec<_>) = wires
        .iter()
        .filter(|w| w.closed && !w.curves.is_empty())
        .filter_map(|w| Some((w, w.inside(0.)?.1)))
        .unzip();
    let domains = closed.iter().map(|w| w.domain()).collect::<Vec<_>>();
    // A point of each wire away from its ends, where no other wire passes.
    let points = closed
        .iter()
        .map(|w| {
            let first = &w.curves[0].pcurve;
            first.point(Umm(first.span() / 2.))
        })
        .collect::<Vec<_>>();
    // The wires around each wire: each has the wire's point inside it, and the wire has not its
    // point.
    let inside = |i: usize, j: usize| domains[j].locate(points[i], 0.) == Location::Inside;
    let surrounding = (0..closed.len())
        .map(|i| {
            (0..closed.len())
                .filter(|&j| j != i && inside(i, j) && !inside(j, i))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let anticlockwise = |i: usize| match anticlockwise[i] {
        true => closed[i].clone(),
        false => closed[i].reversed(),
    };
    let mut regions = Vec::new();
    let mut index = vec![None; closed.len()];
    for (i, around) in surrounding.iter().enumerate() {
        if around.len() % 2 == 0 {
            index[i] = Some(regions.len());
            regions.push(Region {
                outer: anticlockwise(i),
                holes: Vec::new(),
            });
        }
    }
    for (i, around) in surrounding.iter().enumerate() {
        if around.len() % 2 == 1 {
            let innermost = around.iter().copied().max_by_key(|&j| surrounding[j].len());
            if let Some(region) = innermost.and_then(|j| index[j]) {
                regions[region].holes.push(anticlockwise(i).reversed());
            }
        }
    }
    regions
}
