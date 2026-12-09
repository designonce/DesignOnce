/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::sync::Arc;

use golf_ops::MatchStatus;
use golf_ops::MatchWork;
use golf_ops::OpError;
use golf_ops::PartComparison;
use golf_ops::PartMatcher;
use golf_ops::PartReuse;
use golf_spaces::Isometry3;

use crate::GeometryOptions;
use crate::GeometryWork;

pub(crate) type ComparisonResult = Result<Arc<PartComparison>, OpError>;
pub(crate) type ComparisonCache = BTreeMap<(usize, usize, usize), ComparisonResult>;

pub(crate) struct GroupComparisons<'a, 'part> {
    prepared: &'a [PartMatcher<'part>],
    definitions: &'a [Vec<usize>; 2],
    maps: &'a [Vec<Arc<PartReuse>>; 2],
    options: GeometryOptions,
    cache: &'a mut ComparisonCache,
    computed: BTreeMap<(usize, usize), Option<ComparisonResult>>,
}

impl<'a, 'part> GroupComparisons<'a, 'part> {
    pub fn new(
        prepared: &'a [PartMatcher<'part>],
        definitions: &'a [Vec<usize>; 2],
        maps: &'a [Vec<Arc<PartReuse>>; 2],
        options: GeometryOptions,
        cache: &'a mut ComparisonCache,
    ) -> Self {
        Self {
            prepared,
            definitions,
            maps,
            options,
            cache,
            computed: BTreeMap::new(),
        }
    }

    pub fn get(&mut self, a: usize, b: usize, work: &mut GeometryWork) -> Option<ComparisonResult> {
        let ai = self.definitions[0][a];
        let bi = self.definitions[1][b];
        if let Some(comparison) = self.computed.get(&(ai, bi)) {
            return comparison.clone();
        }
        let charged = work.classifications + work.error_classification_reservations;
        if work.part_pairs == self.options.max_part_pairs
            || charged == self.options.max_classifications
        {
            work.pairs_limited |= work.part_pairs == self.options.max_part_pairs;
            work.classifications_limited |= charged == self.options.max_classifications;
            self.computed.insert((ai, bi), None);
            return None;
        }
        let mut options = self.options.pair;
        options.max_verifications = options
            .max_verifications
            .min(self.options.max_classifications - charged);
        let key = (ai, bi, options.max_verifications);
        let comparison = match self.cache.get(&key) {
            Some(comparison) => {
                work.cache_hits += 1;
                comparison.clone()
            }
            None => {
                let comparison = if ai == bi && options.max_verifications > 0 {
                    self.prepared[ai]
                        .classify_at(
                            &self.prepared[bi],
                            Isometry3::IDENTITY,
                            options.position_slack,
                        )
                        .map(|alignment| {
                            let supported = alignment.coverage.iter().all(|coverage| {
                                coverage.edges.matched > 0
                                    || coverage.partial_edges > 0
                                    || coverage.faces.matched > 0
                            });
                            PartComparison {
                                parts: [self.maps[0][a].parts()[0], self.maps[1][b].parts()[0]],
                                status: if supported {
                                    MatchStatus::Ambiguous
                                } else {
                                    MatchStatus::InsufficientEvidence
                                },
                                alignments: if supported {
                                    vec![alignment]
                                } else {
                                    Vec::new()
                                },
                                preparation: [
                                    self.prepared[ai].preparation().clone(),
                                    self.prepared[bi].preparation().clone(),
                                ],
                                work: MatchWork {
                                    verified: 1,
                                    ..Default::default()
                                },
                            }
                        })
                } else {
                    self.prepared[ai].compare(&self.prepared[bi], options)
                }
                .map(Arc::new);
                self.cache.insert(key, comparison.clone());
                comparison
            }
        };
        work.part_pairs += 1;
        match &comparison {
            Ok(comparison) => {
                work.classifications += comparison.work.verified;
                if ai == bi {
                    work.structural_classifications += comparison.work.verified;
                }
            }
            Err(_) => work.error_classification_reservations += options.max_verifications,
        }
        self.computed.insert((ai, bi), Some(comparison.clone()));
        Some(comparison)
    }
}
