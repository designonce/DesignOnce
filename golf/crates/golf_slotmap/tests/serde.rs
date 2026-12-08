/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

#![cfg(feature = "serde")]

use golf_slotmap::Key;
use golf_slotmap::SecondaryMap;
use golf_slotmap::SlotMap;
use serde_json::json;

mod kind {
    pub enum Face {}
}

type FaceKey = Key<kind::Face>;

fn round_trip<V: serde::Serialize + serde::de::DeserializeOwned>(
    map: &SlotMap<kind::Face, V>,
) -> SlotMap<kind::Face, V> {
    let text = serde_json::to_string(map).expect("a map of strings is written as JSON");
    serde_json::from_str(&text).expect("a written map is read back")
}

#[test]
fn a_key_is_written_as_its_index_and_version() {
    let key = FaceKey::from_parts(3, 1).expect("version 1 is not zero");
    assert_eq!(
        serde_json::to_value(key).expect("a key is written as JSON"),
        json!({"index": 3, "version": 1})
    );
    assert_eq!(
        serde_json::from_value::<FaceKey>(json!({"index": 3, "version": 1}))
            .expect("a written key is read back"),
        key
    );
    assert_eq!(
        serde_json::from_value::<FaceKey>(json!({"index": 3, "version": 0}))
            .map_err(|error| error.to_string()),
        Err("invalid value: integer `0`, expected a nonzero u32".to_owned())
    );
}

#[test]
fn a_map_read_back_has_the_same_values_and_gives_the_same_later_keys() {
    let mut map = SlotMap::<kind::Face, String>::new();
    let keys = (0..4)
        .map(|n| map.insert(n.to_string()))
        .collect::<Vec<_>>();
    let _ = map.remove(keys[0]);
    let _ = map.remove(keys[2]);
    let mut read = round_trip(&map);
    assert_eq!(read, map);
    assert_eq!(read.len(), 2);
    assert_eq!(read.get(keys[0]), None);
    assert_eq!(read.get(keys[1]).map(String::as_str), Some("1"));
    (0..3).for_each(|n| assert_eq!(read.insert(n.to_string()), map.insert(n.to_string())));
}

#[test]
fn an_empty_map_reads_back_empty() {
    let map = SlotMap::<kind::Face, String>::new();
    let mut read = round_trip(&map);
    assert!(read.is_empty());
    assert_eq!(
        read.insert("a".to_owned()),
        FaceKey::from_parts(1, 1).expect("version 1")
    );
}

#[test]
fn slots_and_free_lists_a_map_does_not_make_are_refused() {
    let vacant = |version: u32, next_free: u32| json!({"Vacant": {"version": version, "next_free": next_free}});
    let occupied = |version: u32| json!({"Occupied": {"version": version, "value": "x"}});
    let read = |slots: serde_json::Value, free_head: u32| {
        serde_json::from_value::<SlotMap<kind::Face, String>>(
            json!({"slots": slots, "free_head": free_head}),
        )
        .map(|map| map.len())
        .map_err(|error| error.to_string())
    };
    let sentinel = "slot 0 is not vacant with version 0";
    let version = "slot 1 is occupied with an even version or vacant with an odd one";
    let reaches = |index: u32| {
        format!(
            "the free list reaches slot {index}, which is not a vacant slot it has not reached before"
        )
    };
    let unlisted = "a vacant slot is not on the free list";
    assert_eq!(read(json!([vacant(0, 0), occupied(1)]), 2), Ok(1));
    assert_eq!(read(json!([]), 1), Err(sentinel.to_owned()));
    assert_eq!(read(json!([occupied(1)]), 1), Err(sentinel.to_owned()));
    assert_eq!(
        read(json!([vacant(0, 0), occupied(2)]), 2),
        Err(version.to_owned())
    );
    assert_eq!(
        read(json!([vacant(0, 0), vacant(1, 2)]), 1),
        Err(version.to_owned())
    );
    assert_eq!(
        read(json!([vacant(0, 0), vacant(2, 1)]), 1),
        Err(reaches(1))
    );
    assert_eq!(read(json!([vacant(0, 0), occupied(1)]), 1), Err(reaches(1)));
    assert_eq!(read(json!([vacant(0, 0), occupied(1)]), 0), Err(reaches(0)));
    assert_eq!(
        read(json!([vacant(0, 0), vacant(2, 2)]), 2),
        Err(unlisted.to_owned())
    );
    assert_eq!(
        read(json!([vacant(0, 0), vacant(0, 0), occupied(1)]), 3),
        Ok(1)
    );
    assert_eq!(
        read(json!([vacant(0, 0), vacant(0, 2)]), 1),
        Err(reaches(1))
    );
}

#[test]
fn a_secondary_map_is_written_as_key_value_pairs_in_key_order() {
    let mut keys = SlotMap::<kind::Face, ()>::new();
    let a = keys.insert(());
    let b = keys.insert(());
    let map = [(b, 'b'), (a, 'a')]
        .into_iter()
        .collect::<SecondaryMap<_, _>>();
    let text = serde_json::to_value(&map).expect("a secondary map is written as JSON");
    assert_eq!(
        text,
        json!([[{"index": 1, "version": 1}, "a"], [{"index": 2, "version": 1}, "b"]])
    );
    let read = serde_json::from_value::<SecondaryMap<kind::Face, char>>(text)
        .expect("a written secondary map is read back");
    assert_eq!(read, map);
}
