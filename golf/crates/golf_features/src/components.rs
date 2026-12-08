/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// The groups of `nodes` that `links` connect, each in key order, the groups in the order of their
/// first nodes. A node with no link is a group of its own.
pub(crate) fn components<K: Ord + Copy>(
    nodes: impl IntoIterator<Item = K>,
    links: impl IntoIterator<Item = (K, K)>,
) -> Vec<Vec<K>> {
    walks(nodes, links)
        .into_iter()
        .map(|mut group| {
            group.sort();
            group
        })
        .collect()
}

/// The groups of `nodes` that `links` connect, in the order of their first nodes. Each group is in
/// the order a breadth-first walk from its first node reaches its nodes, neighbours in key order.
pub(crate) fn walks<K: Ord + Copy>(
    nodes: impl IntoIterator<Item = K>,
    links: impl IntoIterator<Item = (K, K)>,
) -> Vec<Vec<K>> {
    let next = links
        .into_iter()
        .fold(BTreeMap::<K, BTreeSet<K>>::new(), |mut next, (a, b)| {
            next.entry(a).or_default().insert(b);
            next.entry(b).or_default().insert(a);
            next
        });
    let nodes = nodes.into_iter().collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    nodes
        .iter()
        .filter_map(|&start| {
            if !seen.insert(start) {
                return None;
            }
            let mut group = vec![start];
            let mut at = 0;
            while let Some(&node) = group.get(at) {
                at += 1;
                for &other in next.get(&node).into_iter().flatten() {
                    if nodes.contains(&other) && seen.insert(other) {
                        group.push(other);
                    }
                }
            }
            Some(group)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_nodes_group_in_key_order_and_links_to_other_nodes_are_left_out() {
        assert_eq!(
            components([5, 1, 3, 2, 4], [(3, 1), (4, 5), (2, 9), (9, 4)]),
            vec![vec![1, 3], vec![2], vec![4, 5]]
        );
    }

    #[test]
    fn a_walk_reaches_each_node_s_neighbours_in_key_order_before_theirs() {
        assert_eq!(
            walks([1, 2, 3, 4, 5], [(1, 5), (5, 2), (1, 3), (3, 4)]),
            vec![vec![1, 3, 5, 4, 2]]
        );
    }
}
