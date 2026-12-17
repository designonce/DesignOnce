/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The text Python's `repr` and JavaScript's `toString` give for handles, lists of handles and the
//! results that hold them. Each handle is shown by its complete stable ID. The text is for people
//! to read: compare handles with `==` or `equals`, and look them up with `stable_id()`.

use crate::api;
use crate::api::StableEntityId;

/// A list of handles named `name`, such as `FaceList`, in order and with repeats. Where every
/// handle comes from one history, the history is shown once, after the numbers:
/// `FaceList([#1, #2], history=…)`. Handles of more than one kind show their kinds, and handles of
/// more than one history show their complete stable IDs. An empty list shows no history.
pub(crate) fn list(name: &str, ids: impl IntoIterator<Item = StableEntityId>) -> String {
    format!("{name}({})", items(ids))
}

/// The handles of [`list`] without the list's name: `[#1, #2], history=…`, or `[]` for none.
pub(crate) fn items(ids: impl IntoIterator<Item = StableEntityId>) -> String {
    let ids: Vec<StableEntityId> = ids.into_iter().collect();
    let Some(first) = ids.first() else {
        return "[]".to_owned();
    };
    let joined = |text: &dyn Fn(&StableEntityId) -> String| {
        ids.iter().map(text).collect::<Vec<_>>().join(", ")
    };
    if ids.iter().any(|id| id.history != first.history) {
        return format!("[{}]", joined(&|id| id.to_string()));
    }
    let numbers = if ids.iter().all(|id| id.kind == first.kind) {
        joined(&|id| format!("#{}", id.number))
    } else {
        joined(&|id| format!("{}#{}", id.kind.name(), id.number))
    };
    format!("[{numbers}], history={}", first.history)
}

pub(crate) fn distance(value: &api::Distance) -> String {
    format!(
        "Distance({}, {} to {})",
        value.distance,
        value.faces[0].stable_entity_id(),
        value.faces[1].stable_entity_id()
    )
}

pub(crate) fn thread_fit(value: &api::ThreadFit) -> String {
    let [first, second] = [0, 1].map(|i| {
        let thread = value.threads[i].stable_entity_id();
        match &value.parts[i] {
            Some(part) => format!("{part}'s {thread}"),
            None => thread.to_string(),
        }
    });
    format!(
        "ThreadFit({first} and {second}, {} regions, volume {:.6})",
        value.regions.len(),
        value.volume
    )
}

pub(crate) fn piece(value: &api::Piece) -> String {
    format!(
        "Piece(body={}, in_target={}, in_tool={})",
        value.body.stable_entity_id(),
        value.in_target,
        value.in_tool
    )
}

pub(crate) fn shared_faces(value: &api::SharedFaces) -> String {
    format!(
        "SharedFaces(a={}, b={})",
        value.a.stable_entity_id(),
        value.b.stable_entity_id()
    )
}

pub(crate) fn extruded(value: &api::Extruded) -> String {
    format!(
        "Extruded(body={}, start_faces={}, end_faces={}, walls={})",
        value.body.stable_entity_id(),
        list(
            "FaceList",
            value.start_faces.iter().map(|f| f.stable_entity_id())
        ),
        list(
            "FaceList",
            value.end_faces.iter().map(|f| f.stable_entity_id())
        ),
        list("FaceList", value.walls.iter().map(|f| f.stable_entity_id()))
    )
}

pub(crate) fn face_match(value: &api::FaceMatch) -> String {
    let list = |faces: &[api::Face]| list("FaceList", faces.iter().map(|f| f.stable_entity_id()));
    format!(
        "FaceMatch({:?}, {} -> {})",
        value.change,
        list(&value.faces[0]),
        list(&value.faces[1])
    )
}

pub(crate) fn region_face(value: &api::RegionFace) -> String {
    let list = |faces: &[api::Face]| list("FaceList", faces.iter().map(|f| f.stable_entity_id()));
    format!(
        "RegionFace({}: {}, {})",
        value.face.stable_entity_id(),
        list(&value.sources[0]),
        list(&value.sources[1])
    )
}

#[cfg(test)]
mod tests {
    use golf::modelling_api::EntityKind;
    use golf::modelling_api::Part;

    use super::*;

    fn id(history: &Part, kind: EntityKind, number: u64) -> StableEntityId {
        StableEntityId {
            history: history.part().key().stream(),
            kind,
            number,
        }
    }

    #[test]
    fn a_list_of_one_history_shows_it_once() {
        let part = Part::cuboid(1., 1., 1., None).expect("a cuboid");
        let history = part.part().key().stream();
        let ids = [3, 1, 3].map(|n| id(&part, EntityKind::Face, n));
        assert_eq!(
            list("FaceList", ids),
            format!("FaceList([#3, #1, #3], history={history})")
        );
    }

    #[test]
    fn a_list_of_several_kinds_shows_each_kind() {
        let part = Part::cuboid(1., 1., 1., None).expect("a cuboid");
        let history = part.part().key().stream();
        let ids = [
            id(&part, EntityKind::Face, 1),
            id(&part, EntityKind::Edge, 2),
        ];
        assert_eq!(items(ids), format!("[Face#1, Edge#2], history={history}"));
    }

    #[test]
    fn a_list_of_several_histories_shows_complete_ids_in_order() {
        let [a, b] = [(); 2].map(|()| Part::cuboid(1., 1., 1., None).expect("a cuboid"));
        let ids = [
            id(&b, EntityKind::Face, 2),
            id(&a, EntityKind::Face, 1),
            id(&b, EntityKind::Face, 2),
        ];
        assert_eq!(
            list("FaceList", ids),
            format!("FaceList([{}, {}, {}])", ids[0], ids[1], ids[2])
        );
    }

    #[test]
    fn an_empty_list_shows_no_history() {
        assert_eq!(list("EdgeList", []), "EdgeList([])");
    }
}
