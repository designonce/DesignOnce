/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use super::MatchIssue;
use super::MatchIssueKind;
use super::MatchOptions;
use super::PartComparison;
use super::descriptors::Description;
use super::descriptors::Index;
use super::frames;
use super::frames::Proposal;
use super::prepare::Family;
use super::prepare::Prepared;
use super::prepare::PreparedEdge;

pub(super) fn eligible(a: &PreparedEdge, b: &PreparedEdge, options: MatchOptions) -> bool {
    a.family.is_some()
        && a.family == b.family
        && a.full(options) == b.full(options)
        && Description::new(a, options).matches(&Description::new(b, options), options)
}

pub(super) fn pairs<'a>(
    prepared: [&'a Prepared<'_>; 2],
    options: MatchOptions,
) -> impl Iterator<Item = [usize; 2]> + 'a {
    let [source, target] = prepared;
    let descriptions = target
        .edges
        .iter()
        .map(|e| Description::new(e, options))
        .collect::<Vec<_>>();
    let grouped = target.edges.iter().enumerate().fold(
        BTreeMap::<(Family, bool), Vec<usize>>::new(),
        |mut groups, (i, e)| {
            if let Some(family) = e.family {
                groups.entry((family, e.full(options))).or_default().push(i);
            }
            groups
        },
    );
    let groups = grouped
        .into_iter()
        .map(|(key, indices)| (key, Index::new(indices, &descriptions)))
        .collect::<BTreeMap<_, _>>();
    let mut tasks = source
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let key = (a.family?, a.full(options));
            let index = groups.get(&key)?;
            let count = index.count(Description::new(a, options).query(options), &descriptions);
            (count != 0).then_some((i, key, count))
        })
        .collect::<Vec<_>>();
    tasks.sort_by_key(|&(i, _, count)| (count, source.edges[i].key));
    tasks.into_iter().flat_map(move |(i, key, _)| {
        let description = Description::new(&source.edges[i], options);
        let mut targets = groups
            .get(&key)
            .map(|g| g.matching(description.query(options), &descriptions))
            .unwrap_or_default();
        targets.retain(|&j| description.matches(&descriptions[j], options));
        let discrepancy = |j: usize| {
            source.edges[i].signature[3..super::descriptors::DISTANCES]
                .iter()
                .zip(&target.edges[j].signature[3..super::descriptors::DISTANCES])
                .map(|(a, b)| (a - b).abs())
                .sum::<f64>()
        };
        targets.sort_by(|&a, &b| {
            (source.edges[i].hint != target.edges[a].hint)
                .cmp(&(source.edges[i].hint != target.edges[b].hint))
                .then_with(|| discrepancy(a).total_cmp(&discrepancy(b)))
                .then(target.edges[a].key.cmp(&target.edges[b].key))
        });
        targets.into_iter().map(move |j| [i, j])
    })
}

pub(super) fn propose(
    prepared: [&Prepared<'_>; 2],
    options: MatchOptions,
    result: &mut PartComparison,
) -> (Vec<Proposal>, Vec<[usize; 2]>) {
    let [source, target] = prepared;
    let mut proposals = Vec::new();
    let mut candidates = pairs(prepared, options);
    let pairs = candidates
        .by_ref()
        .take(options.max_pairs)
        .collect::<Vec<_>>();
    result.work.pairs_limited = candidates.next().is_some();
    for &[i, j] in &pairs {
        if result.work.proposals == options.max_proposals {
            result.work.proposals_limited = true;
            return (proposals, pairs);
        }
        result.work.pairs += 1;
        if !eligible(&source.edges[i], &target.edges[j], options) {
            continue;
        }
        let found = frames::proposals(prepared, [i, j], options, &mut result.work);
        if found.is_empty() && !result.work.frames_limited {
            result.preparation[0].issue(MatchIssue {
                kind: MatchIssueKind::NoFrame,
                edge: Some(source.edges[i].key),
                face: None,
                detail: None,
            });
        }
        for p in found {
            if result.work.proposals == options.max_proposals {
                result.work.proposals_limited = true;
                return (proposals, pairs);
            }
            proposals.push(p);
            result.work.proposals += 1;
        }
    }
    (proposals, pairs)
}

pub(super) fn circle_proposals(
    prepared: [&Prepared<'_>; 2],
    pairs: &[[usize; 2]],
    options: MatchOptions,
    result: &mut PartComparison,
) -> Vec<Proposal> {
    let mut proposals = Vec::new();
    for &pair in pairs {
        if result.work.frames_limited || result.work.proposals_limited {
            break;
        }
        let a = &prepared[0].edges[pair[0]];
        let b = &prepared[1].edges[pair[1]];
        if a.family != Some(Family::Circle) || !a.full(options) || !eligible(a, b, options) {
            continue;
        }
        let mut found = Vec::new();
        frames::circle_constraints(prepared, pair, options, &mut result.work, &mut found, pairs);
        result.work.proposals += found.len();
        proposals.extend(found);
    }
    proposals
}
