/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The vertex graph of a sketch's curves, and the open chains and loops it splits into.
//!
//! Half-edge `2c` runs curve `c` forwards and `2c + 1` runs it backwards, so `h ^ 1` is the same
//! curve the other way.

use core::f64::consts::TAU;

use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_core::geometry::edge_graph::EdgeGraph;
use golf_core::geometry::edge_graph::end_vertices;
use golf_spaces::real;

use crate::SketchError;
use crate::Wire;
use crate::WireCurve;

/// Directions leaving a vertex this many radians apart or fewer are ordered by how they turn.
const SAME_DIRECTION: f64 = 1e-9;
/// The share of a curve's span over which the turn of its direction at an end is measured.
const TURN_STEP: f64 = 1e-6;

/// How a sketch's curves split: chains that lead to a free end, and loops. Each is a list of
/// half-edges, each leading to where the next starts.
pub(crate) struct Split {
    pub chains: Vec<Vec<usize>>,
    pub loops: Vec<Vec<usize>>,
}

/// The curves split into chains and loops, joining ends within `tolerance`. A loop passes through
/// each vertex once, and loops that meet at a vertex touch there without crossing.
pub(crate) fn split(curves: &[Pcurve], tolerance: f64) -> Result<Split, SketchError> {
    // Where each half-edge leaves from.
    let ends = curves
        .iter()
        .flat_map(|c| [0., c.span()].map(|u| c.point(Umm(u)).0))
        .collect::<Vec<_>>();
    let vertex = end_vertices(&ends, tolerance);
    let count = vertex.iter().max().map_or(0, |v| v + 1);
    let mut leaving = vec![Vec::new(); count];
    for (h, &v) in vertex.iter().enumerate() {
        leaving[v].push(h);
    }
    let pruned = pruned(&vertex, &leaving);
    let edges = (0..curves.len()).map(|c| (c, [vertex[2 * c], vertex[2 * c + 1]]));
    let chains = EdgeGraph::new(edges)
        .chains_among(|c| pruned[c])
        .into_iter()
        .map(|run| {
            run.edges
                .iter()
                .map(|&(c, backwards)| 2 * c + usize::from(backwards))
                .collect()
        })
        .collect();
    // The curves left split into loops only where an even number of their ends meet at each
    // vertex. `slot` is each half-edge's place among those leaving its vertex.
    let mut slot = vec![0; ends.len()];
    for out in &mut leaving {
        out.retain(|h| !pruned[h / 2]);
        if out.len() % 2 == 1 {
            return Err(SketchError::Branch(ends[out[0]]));
        }
        if out.len() > 2 {
            sort_around(out, curves);
        }
        for (k, &h) in out.iter().enumerate() {
            slot[h] = k;
        }
    }
    // The half-edge after `h` with the same face on its left: the next clockwise from `h`'s way
    // back.
    let next = |h: usize| {
        let out = &leaving[vertex[h ^ 1]];
        out[(slot[h ^ 1] + out.len() - 1) % out.len()]
    };
    // Each half-edge's cycle, tracing every face of the curves with the face on its left.
    let mut cycle_of = vec![usize::MAX; ends.len()];
    let mut cycles: Vec<Vec<usize>> = Vec::new();
    for h in 0..ends.len() {
        if pruned[h / 2] || cycle_of[h] != usize::MAX {
            continue;
        }
        let mut cycle = Vec::new();
        let mut at = h;
        while cycle_of[at] == usize::MAX {
            cycle_of[at] = cycles.len();
            cycle.push(at);
            at = next(at);
        }
        cycles.push(cycle);
    }
    // A cycle runs anticlockwise round the area on its left, and the cycle round the outside of
    // joined curves clockwise.
    let clockwise = |cycle: &[usize]| {
        let wire = Wire {
            curves: cycle
                .iter()
                .map(|&h| WireCurve {
                    pcurve: curves[h / 2].clone(),
                    reversed: h % 2 == 1,
                })
                .collect(),
            closed: true,
        };
        wire.inside(0.)
            .is_some_and(|(_, anticlockwise)| !anticlockwise)
    };
    let material = material(&cycles, &cycle_of, clockwise)?;
    let mut seen = vec![None; count];
    let loops = cycles
        .iter()
        .zip(material)
        .filter(|(_, m)| *m)
        .flat_map(|(cycle, _)| simple(cycle, &vertex, &mut seen))
        .collect();
    Ok(Split { chains, loops })
}

/// Whether each curve leads, through others, to an end no other curve meets.
fn pruned(vertex: &[usize], leaving: &[Vec<usize>]) -> Vec<bool> {
    let mut degree = leaving.iter().map(Vec::len).collect::<Vec<_>>();
    let mut pruned = vec![false; vertex.len() / 2];
    let mut free = (0..leaving.len())
        .filter(|&v| degree[v] == 1)
        .collect::<Vec<_>>();
    while let Some(v) = free.pop() {
        let Some(&h) = leaving[v].iter().find(|&&h| !pruned[h / 2]) else {
            continue;
        };
        pruned[h / 2] = true;
        for end in [vertex[h], vertex[h ^ 1]] {
            degree[end] -= 1;
            if degree[end] == 1 {
                free.push(end);
            }
        }
    }
    pruned
}

/// The half-edges leaving one vertex, sorted anticlockwise by their direction there, and those
/// leaving the same way by how far they turn anticlockwise.
fn sort_around(out: &mut [usize], curves: &[Pcurve]) {
    let direction = |h: usize, s: f64| {
        let c = &curves[h / 2];
        match h % 2 {
            0 => c.tangent(Umm(s)),
            _ => -c.tangent(Umm(c.span() - s)),
        }
        .normalize()
    };
    let key = |h: usize| {
        let d = direction(h, 0.);
        let step = TURN_STEP * curves[h / 2].span();
        let angle = real::atan2(d.y, d.x).rem_euclid(TAU) + 0.;
        (angle, d.perp_dot(direction(h, step)) / step)
    };
    let mut keyed = out.iter().map(|&h| (key(h), h)).collect::<Vec<_>>();
    keyed.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    let mut start = 0;
    while start < keyed.len() {
        let mut end = start + 1;
        while end < keyed.len() && keyed[end].0.0 - keyed[end - 1].0.0 <= SAME_DIRECTION {
            end += 1;
        }
        keyed[start..end].sort_by(|a, b| a.0.1.total_cmp(&b.0.1));
        start = end;
    }
    for (slot, (_, h)) in out.iter_mut().zip(keyed) {
        *slot = h;
    }
}

/// Which cycles bound the areas the curves enclose. The two sides of a curve are in different
/// cycles, one of each kind, and of each set of joined curves the cycle round the outside, the one
/// that runs clockwise, is not one of them.
fn material(
    cycles: &[Vec<usize>],
    cycle_of: &[usize],
    clockwise: impl Fn(&[usize]) -> bool,
) -> Result<Vec<bool>, SketchError> {
    let mut kind: Vec<Option<bool>> = vec![None; cycles.len()];
    let mut material = vec![false; cycles.len()];
    for first in 0..cycles.len() {
        if kind[first].is_some() {
            continue;
        }
        kind[first] = Some(false);
        let mut joined = vec![first];
        let mut k = 0;
        while k < joined.len() {
            let at = joined[k];
            let own = kind[at] == Some(true);
            for &h in &cycles[at] {
                let other = cycle_of[h ^ 1];
                match kind[other] {
                    None => {
                        kind[other] = Some(!own);
                        joined.push(other);
                    }
                    Some(theirs) if theirs == own => return Err(SketchError::Crossing),
                    Some(_) => {}
                }
            }
            k += 1;
        }
        let outside = joined
            .iter()
            .copied()
            .find(|&c| clockwise(&cycles[c]))
            .unwrap_or(first);
        for &c in &joined {
            material[c] = kind[c] != kind[outside];
        }
    }
    Ok(material)
}

/// The cycle split into loops that pass through each vertex once, where it comes back to a vertex
/// it passed through. `seen` is `None` for every vertex before and after.
fn simple(cycle: &[usize], vertex: &[usize], seen: &mut [Option<usize>]) -> Vec<Vec<usize>> {
    let mut loops = Vec::new();
    let mut path: Vec<usize> = Vec::new();
    for &h in cycle {
        let v = vertex[h];
        if let Some(k) = seen[v] {
            let tail = path.split_off(k);
            for &t in &tail {
                seen[vertex[t]] = None;
            }
            loops.push(tail);
        }
        seen[v] = Some(path.len());
        path.push(h);
    }
    for &h in &path {
        seen[vertex[h]] = None;
    }
    loops.push(path);
    loops
}
