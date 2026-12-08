/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// The address ranges of the mapped files whose path contains `name`.
fn mapped_ranges(name: &str) -> Vec<(usize, usize)> {
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .lines()
        .filter(|line| line.contains(name))
        .map(|line| {
            let range = line.split(' ').next().unwrap();
            let (start, end) = range.split_once('-').unwrap();
            (
                usize::from_str_radix(start, 16).unwrap(),
                usize::from_str_radix(end, 16).unwrap(),
            )
        })
        .collect()
}

#[test]
fn the_binary_and_the_shared_library_share_one_count() {
    assert_eq!(counter::bump(), 1);
    assert_eq!(wrapper::bump_from_wrapper(), 2);
    assert_eq!(counter::bump(), 3);
}

#[test]
fn counter_is_linked_into_the_shared_library_only() {
    let ranges = mapped_ranges("wrapper");
    assert!(
        !ranges.is_empty(),
        "no shared library named wrapper is mapped"
    );
    let bump = counter::bump as fn() -> usize as usize;
    assert!(
        ranges
            .iter()
            .any(|&(start, end)| (start..end).contains(&bump)),
        "counter::bump at {bump:#x} is not in wrapper's mappings {ranges:x?}"
    );
}
