/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The faces, edges and vertices of a part with their ids and sizes, the ends of each face's marks
//! and the threads it records on its faces, or a summary of them.

use std::collections::BTreeMap;

use golf::modelling_api::Axis;
use golf::modelling_api::EntityId;
use golf::modelling_api::EntityKind;
use golf::modelling_api::Location;
use golf::modelling_api::ModellingEdge;
use golf::modelling_api::ModellingFace;
use golf::modelling_api::ModellingThread;
use golf::modelling_api::ModellingVertex;
use golf::modelling_api::Part;
use golf::modelling_api::SurfaceKind;
use golf_live_protocol::SelectionContext;
use serde_json::Value;
use serde_json::json;

/// How a listing names a drawn part's entities: by their stable ids in the part that owns the
/// drawn part's records, its saved definition or the part itself.
#[derive(Clone, Copy, Default)]
pub(crate) struct Names<'a> {
    /// `None` names nothing: every stable id is `null`.
    pub owner: Option<&'a Part>,
    /// With it, each entity listed by itself has its selection.
    pub context: Option<&'a SelectionContext>,
}

impl Names<'_> {
    /// The entity's stable id, or `None` where its record is not in the owner.
    pub fn of(&self, id: EntityId) -> Option<String> {
        self.owner
            .and_then(|owner| owner.debug_entity_by_record_key(id))
            .map(|handle| handle.stable_entity_id().to_string())
    }

    /// Each entity's stable id, `null` where its record is not in the owner, in order.
    pub fn list(&self, list: impl IntoIterator<Item = EntityId>) -> Vec<Option<String>> {
        list.into_iter().map(|id| self.of(id)).collect()
    }

    /// `value` with the entity's stable `id`, its exact `debug_record` and, with a context, its
    /// `selection`.
    fn with_id(&self, id: EntityId, mut value: Value) -> Value {
        let name = self.of(id);
        value["debug_record"] = json!(id.to_string());
        if let (Some(context), Some(name)) = (self.context, &name) {
            value["selection"] = json!(context.select(name.clone()));
        }
        value["id"] = json!(name);
        value
    }
}

/// The threads recorded on each face, by face.
fn threads_by_face(part: &Part) -> BTreeMap<EntityId, Vec<EntityId>> {
    part.threads()
        .iter()
        .flat_map(|thread| {
            thread
                .faces(part)
                .unwrap_or_default()
                .into_iter()
                .map(|face| (face.debug_record_key(), thread.debug_record_key()))
        })
        .fold(BTreeMap::new(), |mut map, (face, thread)| {
            map.entry(face).or_insert_with(Vec::new).push(thread);
            map
        })
}

/// Measurements of one entity, each `null` where it failed, with why in `errors`.
#[derive(Default)]
struct Measured(Vec<String>);

impl Measured {
    fn keep<T: Into<Value>>(&mut self, r: golf::modelling_api::Result<T>) -> Value {
        match r {
            Ok(v) => v.into(),
            Err(e) => {
                self.0.push(e.to_string());
                Value::Null
            }
        }
    }

    /// The entity's value, with `errors` where a measurement failed.
    fn with_errors(self, mut value: Value) -> Value {
        if !self.0.is_empty() {
            value["errors"] = json!(self.0);
        }
        value
    }
}

fn axis(at: Location, a: Axis) -> Value {
    json!({"origin": at.point(a.origin()).to_array(), "direction": at.vector(a.direction()).to_array()})
}

/// A face's kind, area, centre, plane normal, radius, axis and edges in world millimetres, with the
/// ends of its marks and the threads recorded on it.
pub(crate) fn face(
    part: &Part,
    at: Location,
    names: Names,
    threads: &[EntityId],
    f: &ModellingFace,
) -> Value {
    let mut m = Measured::default();
    let kind = f.kind(part);
    let flat = kind.as_ref().is_ok_and(|k| *k == SurfaceKind::Plane);
    let mut value = json!({
        "kind": m.keep(kind.map(|k| format!("{k:?}"))),
        "area": m.keep(f.area(part)),
        "centre": m.keep(f.centre(part).map(|c| json!(at.point(c).to_array()))),
        "normal": match flat {
            true => m.keep(f.normal(part).map(|n| json!(at.vector(n).to_array()))),
            false => Value::Null,
        },
        "radius": m.keep(f.radius(part)),
        "axis": m.keep(f.axis(part).map(|a| a.map(|axis_value| axis(at, axis_value)))),
        "edges": m.keep(f.edges(part).map(|e| names.list(e.debug_record_keys()))),
    });
    if !threads.is_empty() {
        value["threads"] = json!(names.list(threads.iter().copied()));
    }
    let marks = m.keep(f.marks(part).and_then(|marks| {
        marks
            .iter()
            .map(|mark| Ok(json!(mark.ends(part)?.map(|p| at.point(p).to_array()))))
            .collect::<golf::modelling_api::Result<Vec<_>>>()
    }));
    if marks.as_array().is_none_or(|marks| !marks.is_empty()) {
        value["marks"] = marks;
    }
    m.with_errors(names.with_id(f.debug_record_key(), value))
}

/// An edge's kind, length, ends, radius, axis and faces in world millimetres.
pub(crate) fn edge(part: &Part, at: Location, names: Names, e: &ModellingEdge) -> Value {
    let mut m = Measured::default();
    let value = json!({
        "kind": m.keep(e.kind(part).map(|k| format!("{k:?}"))),
        "length": m.keep(e.length(part)),
        "ends": m.keep(e.ends(part).map(|[a, b]| json!([at.point(a).to_array(), at.point(b).to_array()]))),
        "radius": m.keep(e.radius(part)),
        "axis": m.keep(e.axis(part).map(|a| a.map(|axis_value| axis(at, axis_value)))),
        "faces": m.keep(e.faces(part).map(|f| names.list(f.debug_record_keys()))),
    });
    let mut value = names.with_id(e.debug_record_key(), value);
    // Pages draw faces by record.
    let records = e.faces(part).map(|faces| {
        json!(
            faces
                .debug_record_keys()
                .into_iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
        )
    });
    value["debug_face_records"] = m.keep(records);
    m.with_errors(value)
}

/// A vertex's point in world millimetres.
pub(crate) fn vertex(part: &Part, at: Location, names: Names, v: &ModellingVertex) -> Value {
    let mut m = Measured::default();
    let value = json!({
        "point": m.keep(v.point(part).map(|p| json!(at.point(p).to_array()))),
    });
    m.with_errors(names.with_id(v.debug_record_key(), value))
}

/// A cosmetic thread: its spec, side, cylinder faces, axis in world millimetres, and where along
/// the axis it runs. Its lines in images are not edges.
pub(crate) fn thread(part: &Part, at: Location, names: Names, t: &ModellingThread) -> Value {
    let mut m = Measured::default();
    let spec = t.spec(part);
    let value = json!({
        "spec": m.keep(spec.as_ref().map(|s| json!(s.designation())).map_err(Clone::clone)),
        "pitch": m.keep(spec.as_ref().map(|s| s.pitch()).map_err(Clone::clone)),
        "side": m.keep(t.side(part).map(|side| format!("{side:?}").to_lowercase())),
        "faces": m.keep(t.faces(part).map(|f| names.list(f.iter().map(ModellingFace::debug_record_key)))),
        "axis": m.keep(t.axis(part).map(|a| axis(at, a))),
        "band": m.keep(t.band(part).map(|band| json!(band))),
        "length": m.keep(t.length(part)),
    });
    m.with_errors(names.with_id(t.debug_record_key(), value))
}

/// Why the entities asked for could not be listed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ListingError {
    #[error(transparent)]
    Missing(#[from] golf::modelling_api::ModelError),
    #[error("{0} is a shell; inspect lists faces, edges and vertices")]
    Shell(EntityId),
    #[error("{0} is geometry; inspect lists faces, edges and vertices")]
    Geometry(EntityId),
    #[error("{0} is a sheet or wireframe; inspect lists bodies, faces, edges and vertices")]
    Owner(EntityId),
    #[error("{0} is a mark; inspect lists each mark with its face")]
    Mark(EntityId),
    #[error("{0} is a sketch or chain; inspect lists bodies, faces, edges and vertices")]
    Profile(EntityId),
    #[error("the part has no thread {0}")]
    NoThread(EntityId),
    #[error("{0} is a face note; inspect lists bodies, faces, edges, vertices and threads")]
    FaceNote(EntityId),
}

/// Every body, face, edge, vertex and thread, or only those with the ids given, named as `names`
/// names them. An id the part does not have is an error naming it.
pub(crate) fn listing(
    part: &Part,
    at: Location,
    names: Names,
    only: Option<&[EntityId]>,
) -> Result<Value, ListingError> {
    let threads = threads_by_face(part);
    let on = |face: &ModellingFace| {
        threads
            .get(&face.debug_record_key())
            .map_or(&[][..], Vec::as_slice)
    };
    let Some(only) = only else {
        let names = Names {
            context: None,
            ..names
        };
        let mut value = json!({
            "bodies": part.bodies().iter().map(|b| names.with_id(b.debug_record_key(), json!({}))).collect::<Vec<_>>(),
            "faces": part.faces().iter().map(|f| face(part, at, names, on(f), f)).collect::<Vec<_>>(),
            "edges": part.edges().iter().map(|e| edge(part, at, names, e)).collect::<Vec<_>>(),
            "vertices": part.vertices().iter().map(|v| vertex(part, at, names, v)).collect::<Vec<_>>(),
        });
        let listed = part.threads();
        if !listed.is_empty() {
            value["threads"] = listed.iter().map(|t| thread(part, at, names, t)).collect();
        }
        return Ok(value);
    };
    let mut out = BTreeMap::<&str, Vec<Value>>::new();
    for &id in only {
        match id.kind {
            EntityKind::Body => out.entry("bodies").or_default().push(names.with_id(
                part.debug_body_by_record_key(&id)?.debug_record_key(),
                json!({}),
            )),
            EntityKind::Face => {
                let f = part.debug_face_by_record_key(&id)?;
                out.entry("faces")
                    .or_default()
                    .push(face(part, at, names, on(&f), &f))
            }
            EntityKind::Edge => out.entry("edges").or_default().push(edge(
                part,
                at,
                names,
                &part.debug_edge_by_record_key(&id)?,
            )),
            EntityKind::Vertex => out.entry("vertices").or_default().push(vertex(
                part,
                at,
                names,
                &part.debug_vertex_by_record_key(&id)?,
            )),
            EntityKind::Thread => {
                let t = part
                    .threads()
                    .into_iter()
                    .find(|t| t.debug_record_key() == id)
                    .ok_or(ListingError::NoThread(id))?;
                out.entry("threads")
                    .or_default()
                    .push(thread(part, at, names, &t))
            }
            EntityKind::Shell => return Err(ListingError::Shell(id)),
            EntityKind::Curve | EntityKind::Surface => return Err(ListingError::Geometry(id)),
            EntityKind::Sheet | EntityKind::Wireframe => return Err(ListingError::Owner(id)),
            EntityKind::Mark => return Err(ListingError::Mark(id)),
            EntityKind::Sketch | EntityKind::Chain => return Err(ListingError::Profile(id)),
            EntityKind::FaceNote => return Err(ListingError::FaceNote(id)),
        }
    }
    Ok(json!(out))
}

/// How many faces of each surface kind and edges of each curve kind the part has.
pub fn summary(part: &Part) -> Value {
    let count = |kinds: Vec<String>| {
        kinds
            .into_iter()
            .fold(BTreeMap::<String, usize>::new(), |mut m, k| {
                *m.entry(k).or_default() += 1;
                m
            })
    };
    let faces = count(
        part.faces()
            .iter()
            .map(|f| {
                f.kind(part)
                    .map(|k| format!("{k:?}"))
                    .unwrap_or_else(|_| "Unknown".into())
            })
            .collect(),
    );
    let edges = count(
        part.edges()
            .iter()
            .map(|e| {
                e.kind(part)
                    .map(|k| format!("{k:?}"))
                    .unwrap_or_else(|_| "Unknown".into())
            })
            .collect(),
    );
    json!({
        "solids": part.num_solids(),
        "sheets": part.num_sheets(),
        "wireframes": part.num_wireframes(),
        "faces": faces,
        "edges": edges,
        "vertices": part.vertices().len(),
        "threads": part.threads().len(),
    })
}
