/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashSet;

use golf_slotmap::Key;
use golf_slotmap::SecondaryMap;
use golf_slotmap::SlotMap;

mod kind {
    pub enum Face {}
}

type FaceKey = Key<kind::Face>;

#[test]
fn keys_start_at_index_one_version_one_and_are_written_as_index_v_version() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let a = map.insert('a');
    let b = map.insert('b');
    assert_eq!((a.index(), a.version()), (1, 1));
    assert_eq!((b.index(), b.version()), (2, 1));
    assert_eq!(a.to_string(), "1v1");
    assert_eq!(format!("{a:?}"), "FaceKey(1v1)");
    assert_eq!(FaceKey::null().to_string(), "null");
    assert_eq!(FaceKey::default(), FaceKey::null());
}

#[test]
fn a_removed_key_finds_nothing_and_its_slot_is_reused_with_a_new_odd_version() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let a = map.insert('a');
    let b = map.insert('b');
    assert_eq!(map.remove(a), Some('a'));
    assert_eq!(map.remove(a), None);
    assert_eq!(map.get(a), None);
    let c = map.insert('c');
    assert_eq!((c.index(), c.version()), (1, 3));
    assert_eq!(map.get(a), None);
    assert_eq!(map[c], 'c');
    assert_eq!(map.len(), 2);
    assert_eq!(map.iter().collect::<Vec<_>>(), vec![(c, &'c'), (b, &'b')]);
}

#[test]
fn the_most_recently_emptied_slot_is_used_first() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let keys = (0..3).map(|n| map.insert(n)).collect::<Vec<_>>();
    let _ = map.remove(keys[0]);
    let _ = map.remove(keys[2]);
    assert_eq!(map.insert(3).index(), 3);
    assert_eq!(map.insert(4).index(), 1);
    assert_eq!(map.insert(5).index(), 4);
}

#[test]
fn after_clear_no_earlier_key_finds_a_value_or_is_given_again() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let earlier = (0..3).map(|n| map.insert(n)).collect::<HashSet<_>>();
    map.clear();
    assert!(map.is_empty());
    assert!(earlier.iter().all(|&key| map.get(key).is_none()));
    let later = (0..3).map(|n| map.insert(n)).collect::<HashSet<_>>();
    assert!(earlier.is_disjoint(&later));
}

#[test]
fn retain_removes_the_values_it_rejects() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let keys = (0..4).map(|n| map.insert(n)).collect::<Vec<_>>();
    map.retain(|_, value| *value % 2 == 0);
    assert_eq!(map.values().copied().collect::<Vec<_>>(), vec![0, 2]);
    assert_eq!(map.get(keys[1]), None);
}

#[test]
fn a_mapped_map_keeps_the_keys_and_gives_the_same_keys_to_later_insertions() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let removed = map.insert(1);
    let kept = map.insert(2);
    let _ = map.remove(removed);
    let mut mapped = map.map(|_, value| value.to_string());
    assert_eq!(mapped.get(removed), None);
    assert_eq!(mapped.get(kept).map(String::as_str), Some("2"));
    assert_eq!(mapped.len(), 1);
    assert_eq!(map.insert(3), mapped.insert("3".to_owned()));
    assert_eq!(map.insert(4), mapped.insert("4".to_owned()));
}

#[test]
fn a_failed_map_returns_the_first_error() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let _ = map.insert(1);
    let failing = map.insert(2);
    let _ = map.insert(3);
    let mapped = map.try_map(|key, value| if *value == 1 { Ok(*value) } else { Err(key) });
    assert_eq!(mapped.map(|map| map.len()), Err(failing));
}

#[test]
fn a_clone_changes_independently() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let key = map.insert(1);
    let mut copy = map.clone();
    copy[key] = 2;
    let _ = map.remove(key);
    assert_eq!(copy.get(key), Some(&2));
    assert_eq!(map.get(key), None);
}

#[test]
fn bits_give_back_the_key_and_a_zero_version_gives_none() {
    let mut map = SlotMap::<kind::Face, _>::new();
    let _ = map.insert(());
    let key = map.insert(());
    assert_eq!(key.to_bits(), (1 << 32) | 2);
    assert_eq!(FaceKey::from_bits(key.to_bits()), Some(key));
    assert_eq!(FaceKey::from_bits(2), None);
    assert_eq!(FaceKey::from_parts(2, 1), Some(key));
    assert_eq!(map.get(FaceKey::null()), None);
    let mut secondary = SecondaryMap::<kind::Face, u8>::new();
    assert_eq!(secondary.insert(FaceKey::null(), 1), None);
    assert_eq!(secondary.get(FaceKey::null()), None);
    let last_index = FaceKey::from_parts(u32::MAX, 3).expect("the version is nonzero");
    assert_eq!(secondary.insert(last_index, 1), None);
    assert_eq!(secondary.get(last_index), None);
    assert!(secondary.is_empty());
}

#[test]
fn keys_are_ordered_by_index_then_version() {
    let keys = [(2, 1), (1, 3), (1, 1)].map(|(index, version)| {
        FaceKey::from_parts(index, version).expect("the versions are not zero")
    });
    let mut sorted = keys;
    sorted.sort();
    assert_eq!(sorted, [keys[2], keys[1], keys[0]]);
}

#[test]
fn a_secondary_map_finds_a_value_only_by_the_key_it_was_stored_under() {
    let mut keys = SlotMap::<kind::Face, ()>::new();
    let old = keys.insert(());
    let _ = keys.remove(old);
    let new = keys.insert(());
    assert_eq!(old.index(), new.index());

    let mut map = SecondaryMap::new();
    assert_eq!(map.insert(old, 'o'), None);
    assert_eq!(map.get(new), None);
    assert_eq!(map.insert(new, 'n'), None);
    assert_eq!(map.get(old), None);
    assert_eq!(map.get(new), Some(&'n'));
    assert_eq!(map.len(), 1);
    assert_eq!(map.insert(old, 'o'), None);
    assert!(map.entry(old).is_none());
    assert_eq!(map.get(new), Some(&'n'));
    assert!(map.entry(FaceKey::null()).is_none());
    assert_eq!(map.insert(new, 'm'), Some('n'));
    assert_eq!(map.remove(old), None);
    assert_eq!(map.remove(new), Some('m'));
    assert!(map.is_empty());
}

#[test]
fn a_secondary_entry_keeps_a_current_value_and_replaces_an_older_one() {
    let mut keys = SlotMap::<kind::Face, ()>::new();
    let old = keys.insert(());
    let _ = keys.remove(old);
    let new = keys.insert(());
    let other = keys.insert(());

    let mut map = SecondaryMap::<kind::Face, Vec<u32>>::new();
    map.entry(old)
        .expect("the slot is empty")
        .or_default()
        .push(1);
    map.entry(new)
        .expect("the key is newer")
        .or_default()
        .push(2);
    map.entry(new)
        .expect("the key is current")
        .or_default()
        .push(3);
    *map.entry(other)
        .expect("the slot is empty")
        .or_insert(vec![4]) = vec![5];
    assert_eq!(
        map.iter().collect::<Vec<_>>(),
        vec![(new, &vec![2, 3]), (other, &vec![5])]
    );
    assert_eq!(map.len(), 2);
}

#[test]
fn secondary_generations_do_not_wrap_and_eviction_leaves_no_watermark() {
    let first = FaceKey::from_parts(1, 1).expect("the first generation is nonzero");
    let last = FaceKey::from_parts(1, u32::MAX).expect("the final generation is nonzero");
    let mut map = SecondaryMap::new();
    assert_eq!(map.insert(first, 'a'), None);
    assert_eq!(map.insert(last, 'z'), None);
    assert_eq!(map.get(first), None);
    assert_eq!(map.get(last), Some(&'z'));
    assert_eq!(map.insert(first, 'b'), None);
    assert!(map.entry(first).is_none());
    assert_eq!(map.get(last), Some(&'z'));
    assert_eq!(map.len(), 1);

    assert_eq!(map.remove(last), Some('z'));
    assert_eq!(map.insert(first, 'c'), None);
    assert_eq!(map.get(first), Some(&'c'));
    assert_eq!(map.len(), 1);
}

fn hash_of(value: &impl std::hash::Hash) -> u64 {
    use std::hash::BuildHasher;
    std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default().hash_one(value)
}

#[test]
fn maps_with_equal_values_under_the_same_keys_are_equal_and_hash_equally() {
    let mut a = SlotMap::<kind::Face, _>::new();
    let keys = (0..3).map(|n| a.insert(n)).collect::<Vec<_>>();
    let mut b = a.clone();
    let _ = (a.remove(keys[1]), a.remove(keys[2]));
    let _ = (b.remove(keys[2]), b.remove(keys[1]));
    assert_eq!(a, b);
    assert_eq!(hash_of(&a), hash_of(&b));
    assert_ne!(a.clone().insert(9), b.clone().insert(9));
    b[keys[0]] = 7;
    assert_ne!(a, b);

    let mut keys = SlotMap::<kind::Face, ()>::new();
    let (k, l) = (keys.insert(()), keys.insert(()));
    let x = [(k, 1), (l, 2)].into_iter().collect::<SecondaryMap<_, _>>();
    let y = [(l, 2), (k, 1)].into_iter().collect::<SecondaryMap<_, _>>();
    assert_eq!(x, y);
    assert_eq!(hash_of(&x), hash_of(&y));
    assert_ne!(x, [(k, 1)].into_iter().collect::<SecondaryMap<_, _>>());
}

#[test]
fn replacing_a_secondary_entry_returns_the_displaced_generation_without_dropping_it() {
    let old = FaceKey::from_parts(1, 1).expect("the original generation is nonzero");
    let new = FaceKey::from_parts(1, u32::MAX).expect("the final generation is nonzero");
    let held = std::sync::Arc::new(vec![1, 2, 3]);
    let weak = std::sync::Arc::downgrade(&held);
    let mut map = SecondaryMap::new();
    assert!(
        map.entry(old)
            .expect("an empty slot accepts")
            .replace(held)
            .is_none()
    );
    let displaced = map
        .entry(new)
        .expect("the newer generation accepts")
        .replace(std::sync::Arc::new(vec![4]));
    assert_eq!(map.len(), 1);
    assert_eq!(map.get(old), None);
    assert_eq!(map.get(new).map(|value| &**value), Some(&vec![4]));
    assert!(map.entry(old).is_none());
    assert!(weak.upgrade().is_some());
    drop(displaced);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        map.entry(new)
            .expect("equal generation accepts")
            .replace(std::sync::Arc::new(vec![5]))
            .as_deref(),
        Some(&vec![4])
    );
    assert_eq!(map.len(), 1);
}

#[test]
fn restoring_keys_preserves_sparse_slots_and_reused_generations() {
    let mut original = SlotMap::<kind::Face, _>::new();
    let first = original.insert(1);
    let removed = original.insert(2);
    let old = original.insert(3);
    original.remove(old);
    let edited = original.insert(4);
    original.remove(removed);
    let mut restored =
        SlotMap::<kind::Face, _>::with_key_order(&[edited, first], &original.vacant_versions())
            .expect("valid slot layout");
    assert_eq!(restored.insert(4), edited);
    assert_eq!(restored.insert(1), first);
    assert_eq!(restored.get(old), None);
    assert_eq!(restored.get(removed), None);
    assert_eq!(restored.insert(5), original.insert(5));
    assert!(SlotMap::<kind::Face, ()>::with_key_order(&[first, first], &[]).is_none());
    assert!(SlotMap::<kind::Face, ()>::with_key_order(&[edited], &[]).is_none());
}
