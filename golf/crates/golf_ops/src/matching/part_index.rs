/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use super::MatchOptions;
use super::PartMatcher;
use super::descriptors::Description;
use super::descriptors::Index;
use super::pose::PoseMatcher;
use super::prepare::Family;
use super::prepare::Prepared;
use crate::OpError;

/// Integer scale for inverse-frequency feature votes used only to rank retrieved parts.
const RARITY_SCALE: usize = 1_000_000;

/// Nominates parts sharing eligible edge descriptions; a hit does not establish part equivalence.
pub struct PartCandidateIndex {
    options: MatchOptions,
    descriptions: Vec<Description>,
    owners: Vec<Vec<usize>>,
    groups: BTreeMap<(Family, bool), Index>,
}

/// The parts of a [`PartCandidateIndex`] that share an edge description with a source part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateParts {
    /// Ordinals in the index's input sequence, in ascending order.
    pub parts: Vec<usize>,
    /// Retrieved ordinals ordered by inverse-frequency feature support, with ordinal ties.
    pub ranked: Vec<usize>,
    /// For each entry of [`parts`](Self::parts), how many of the source's distinct edge
    /// descriptions it shares.
    pub shared: Vec<usize>,
    /// The source's distinct edge descriptions that were looked up.
    pub queried: usize,
    /// Tree nodes, descriptor checks and owner postings visited.
    pub visits: usize,
    /// Whether a limit stopped the search, so a part that shares an edge may be missing.
    pub limited: bool,
}

impl PartCandidateIndex {
    /// Indexes the edges of `parts`, which are then named by their position in the sequence.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when `options` has a negative or not finite slack.
    pub fn new<'a, 'b>(
        parts: impl IntoIterator<Item = &'a PartMatcher<'b>>,
        options: MatchOptions,
    ) -> Result<Self, OpError>
    where
        'b: 'a,
    {
        Self::from_prepared(parts.into_iter().map(|p| &p.prepared), options)
    }

    /// Indexes the edges that each pose matcher reads, as [`new`](Self::new) does.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when `options` has a negative or not finite slack.
    pub fn for_poses<'a, 'b>(
        parts: impl IntoIterator<Item = &'a PoseMatcher<'b>>,
        options: MatchOptions,
    ) -> Result<Self, OpError>
    where
        'b: 'a,
    {
        Self::from_prepared(parts.into_iter().map(|p| &p.matcher.prepared), options)
    }

    fn from_prepared<'a, 'b>(
        parts: impl Iterator<Item = &'a Prepared<'b>>,
        options: MatchOptions,
    ) -> Result<Self, OpError>
    where
        'b: 'a,
    {
        options.validate()?;
        let mut descriptions = Vec::new();
        let mut owners = Vec::<BTreeSet<usize>>::new();
        let mut unique = BTreeMap::new();
        let mut groups = BTreeMap::<(Family, bool), Vec<usize>>::new();
        for (owner, part) in parts.enumerate() {
            for edge in &part.edges {
                let Some(family) = edge.family else { continue };
                let group = (family, edge.full(options));
                let description = Description::new(edge, options);
                let key = (group, description.key());
                let index = *unique.entry(key).or_insert_with(|| {
                    let index = descriptions.len();
                    descriptions.push(description);
                    owners.push(BTreeSet::new());
                    groups.entry(group).or_default().push(index);
                    index
                });
                owners[index].insert(owner);
            }
        }
        Ok(Self {
            options,
            groups: groups
                .into_iter()
                .map(|(key, indices)| (key, Index::new(indices, &descriptions)))
                .collect(),
            descriptions,
            owners: owners
                .into_iter()
                .map(|group| group.into_iter().collect())
                .collect(),
        })
    }

    /// Stops before exceeding either limit. Truncation can omit eligible parts.
    pub fn candidates(
        &self,
        source: &PartMatcher<'_>,
        max_visits: usize,
        max_parts: usize,
    ) -> CandidateParts {
        self.search(&source.prepared, max_visits, max_parts)
    }

    /// The parts sharing an edge description with the edges `source` reads, as
    /// [`candidates`](Self::candidates) finds them.
    pub fn pose_candidates(
        &self,
        source: &PoseMatcher<'_>,
        max_visits: usize,
        max_parts: usize,
    ) -> CandidateParts {
        self.search(&source.matcher.prepared, max_visits, max_parts)
    }

    fn search(&self, source: &Prepared<'_>, max_visits: usize, max_parts: usize) -> CandidateParts {
        let mut remaining = max_visits;
        let mut parts = BTreeSet::new();
        let mut queried = BTreeSet::new();
        let mut scores = BTreeMap::<usize, usize>::new();
        let mut shared = BTreeMap::<usize, usize>::new();
        let mut complete = true;
        for edge in &source.edges {
            let Some(family) = edge.family else { continue };
            let group = (family, edge.full(self.options));
            let description = Description::new(edge, self.options);
            if !queried.insert((group, description.key())) {
                continue;
            }
            let Some(index) = self.groups.get(&group) else {
                continue;
            };
            let mut feature = BTreeMap::<usize, usize>::new();
            complete = index.visit_bounded(
                description.query(self.options),
                &self.descriptions,
                &mut remaining,
                &mut |i, remaining| {
                    if !description.matches(&self.descriptions[i], self.options) {
                        return true;
                    }
                    for &owner in &self.owners[i] {
                        if *remaining == 0 || (parts.len() == max_parts && !parts.contains(&owner))
                        {
                            return false;
                        }
                        *remaining -= 1;
                        parts.insert(owner);
                        let weight = (RARITY_SCALE / self.owners[i].len()).max(1);
                        feature
                            .entry(owner)
                            .and_modify(|score| *score = (*score).max(weight))
                            .or_insert(weight);
                    }
                    true
                },
            );
            feature.into_iter().for_each(|(owner, score)| {
                let total = scores.entry(owner).or_default();
                *total = total.saturating_add(score);
                *shared.entry(owner).or_default() += 1;
            });
            if !complete {
                break;
            }
        }
        let mut ranked = parts.iter().copied().collect::<Vec<_>>();
        ranked.sort_by(|a, b| scores.get(b).cmp(&scores.get(a)).then(a.cmp(b)));
        CandidateParts {
            ranked,
            shared: parts
                .iter()
                .map(|part| shared.get(part).copied().unwrap_or_default())
                .collect(),
            parts: parts.into_iter().collect(),
            queried: queried.len(),
            visits: max_visits - remaining,
            limited: !complete,
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;

    use super::*;
    use crate::matching::candidates;
    use crate::matching::placed;

    #[test]
    fn indexed_parts_agree_with_exhaustive_eligible_edges() {
        let parts = [(2., 3., 4.), (5., 7., 11.), (2., 7., 13.)]
            .map(|(x, y, z)| crate::cuboid(x, y, z).expect("positive box").0);
        let prepared = parts.iter().map(PartMatcher::new).collect::<Vec<_>>();
        let options = MatchOptions::default();
        let index = PartCandidateIndex::new(&prepared, options).expect("valid matching options");
        for part in &parts {
            let moved = placed(part, &Isometry3::translation(37., -11., 5.));
            let source = PartMatcher::new(&moved);
            let expected = prepared
                .iter()
                .enumerate()
                .filter_map(|(i, target)| {
                    source
                        .prepared
                        .edges
                        .iter()
                        .any(|a| {
                            target
                                .prepared
                                .edges
                                .iter()
                                .any(|b| candidates::eligible(a, b, options))
                        })
                        .then_some(i)
                })
                .collect::<Vec<_>>();
            let actual = index.candidates(&source, usize::MAX, usize::MAX);
            assert_eq!(actual.parts, expected);
            assert!(!actual.limited);
        }
    }

    #[test]
    fn full_feature_support_ranks_above_one_incidental_shared_dimension() {
        let parts = [(2., 7., 13.), (2., 3., 4.), (2., 7., 11.)]
            .map(|(x, y, z)| crate::cuboid(x, y, z).expect("positive box").0);
        let prepared = parts.iter().map(PartMatcher::new).collect::<Vec<_>>();
        let index =
            PartCandidateIndex::new(&prepared, MatchOptions::default()).expect("valid index");
        let hits = index.candidates(&prepared[1], usize::MAX, usize::MAX);
        assert_eq!(hits.parts, vec![0, 1, 2]);
        assert_eq!(hits.ranked, vec![1, 0, 2]);
    }

    #[test]
    fn repeated_features_are_grouped_and_owner_expansion_is_bounded() {
        const COPIES: usize = 1000;
        let part = crate::cuboid(2., 3., 4.).expect("positive box").0;
        let prepared = PartMatcher::new(&part);
        let index = PartCandidateIndex::new(
            std::iter::repeat_n(&prepared, COPIES),
            MatchOptions::default(),
        )
        .expect("valid index");
        assert_eq!(index.descriptions.len(), 6);
        let all = index.candidates(&prepared, usize::MAX, usize::MAX);
        assert_eq!(all.parts, (0..COPIES).collect::<Vec<_>>());
        assert_eq!(all.queried, 6);
        assert_eq!(all.shared, vec![6; COPIES]);
        assert!(!all.limited);
        let zero = index.candidates(&prepared, 0, COPIES);
        assert_eq!(
            zero,
            CandidateParts {
                parts: vec![],
                ranked: vec![],
                shared: vec![],
                queried: 1,
                visits: 0,
                limited: true
            }
        );
        let bounded = index.candidates(&prepared, 5, COPIES);
        assert_eq!(
            bounded,
            CandidateParts {
                parts: vec![0, 1, 2],
                ranked: vec![0, 1, 2],
                // The first description matched these owners before the visit limit.
                shared: vec![1, 1, 1],
                queried: 1,
                visits: 5,
                limited: true
            }
        );
        let capped = index.candidates(&prepared, usize::MAX, 2);
        assert_eq!(capped.parts, vec![0, 1]);
        assert_eq!(capped.queried, 1);
        assert_eq!(capped.shared, vec![1, 1]);
        assert!(capped.limited);
    }
}
