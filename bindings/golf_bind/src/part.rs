/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Colour;
use golf::modelling_api::Point3;
use golf::modelling_api::ShapeList;
use golf::modelling_api::ThreadSpec;
use golf::modelling_api::Tolerance;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// The faces `thread` and `cut_thread` take, which the bindings also give as a found `Hole`.
type ThreadFaces = Vec<api::Face>;

/// Curve-to-curve matching where `match_curves`, and matching by length otherwise.
fn loft_matching(match_curves: bool) -> api::LoftMatching {
    match match_curves {
        true => api::LoftMatching::Curves,
        false => api::LoftMatching::Length,
    }
}

/// Ruled from each section to the next where `ruled`, and smooth through them otherwise.
fn loft_path(ruled: bool) -> api::LoftPath {
    match ruled {
        true => api::LoftPath::Ruled,
        false => api::LoftPath::Smooth,
    }
}

#[cfg(feature = "js")]
impl JsPart {
    fn with_tool<T>(
        &self,
        other: &Self,
        operation: &'static str,
        edit: impl FnOnce(&mut api::Part, &api::Part) -> api::Result<T>,
    ) -> api::Result<T> {
        let busy = || api::ModelError::new(api::ErrorKind::Failed, operation, "part is in use");
        let tool = other.0.try_borrow().map_err(|_| busy())?;
        if std::ptr::eq(self, other) {
            let snapshot = tool.snapshot();
            drop(tool);
            edit(
                &mut *self.0.try_borrow_mut().map_err(|_| busy())?,
                &snapshot,
            )
        } else {
            edit(&mut *self.0.try_borrow_mut().map_err(|_| busy())?, &tool)
        }
    }
}

// The host keeps a frozen state while it draws. Script-facing containers expose only forks.
#[cfg(feature = "js")]
#[wasm_bindgen::prelude::wasm_bindgen(js_class = Part)]
impl JsPart {
    /// Read a key from this very snapshot's display scope.
    #[wasm_bindgen(skip_typescript, js_name = __hostEntity)]
    pub fn display_entity(
        &self,
        text: &str,
    ) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
        let id = crate::__convert::entity_id("display_entity", text).map_err(crate::__js::error)?;
        self.0
            .borrow()
            .debug_entity_by_record_key(id)
            .map(crate::__js::entity)
            .ok_or_else(|| wasm_bindgen::JsValue::from_str("missing display entity"))
    }

    #[wasm_bindgen(skip_typescript, js_name = __hostSnapshot)]
    pub fn snapshot(&self) -> JsPart {
        self.0.borrow().snapshot().into()
    }

    /// Owner-local definitions for Cinema of each body, sheet and wireframe of the part's product,
    /// and their placements in this part. A definition holds the owner's handle on a fork of the
    /// part where every owner has an identity placement. It also holds a snapshot of that fork, and
    /// the ids of the owner's faces, edges and vertices.
    #[wasm_bindgen(skip_typescript, js_name = __hostBodies)]
    pub fn display_bodies(
        &self,
        retained: &js_sys::Map,
    ) -> Result<js_sys::Array, wasm_bindgen::JsValue> {
        use wasm_bindgen::JsValue;
        fn failed(e: impl std::fmt::Display) -> JsValue {
            JsValue::from_str(&e.to_string())
        }
        let part = self.0.borrow();
        let source = part.part();
        let rows = js_sys::Array::new();
        let mut local_geometry = None;
        for owner in source.product_owners().map_err(failed)? {
            use std::fmt::Write;
            let (kind, stable) = owner_name(source, owner).map_err(failed)?;
            let mut revision = format!(
                "{kind}/{stable}/{:?}/{:?}/{:?}",
                source.name(),
                source.colour(),
                source.owner_colour(owner).map_err(failed)?
            );
            let shells = source.owner_shells(owner).map_err(failed)?;
            for &shell in &shells {
                write!(revision, "/{shell:?}").expect("write to string");
                let shell = source.shell_record(shell).map_err(failed)?;
                for face in shell.face_keys() {
                    if let Some(colour) = source.own_face_colour(face) {
                        write!(revision, "/{face:?}={colour:?}").expect("write to string");
                    }
                }
            }
            let revision = JsValue::from_str(&revision);
            let row = js_sys::Object::new();
            if !retained.has(&revision) {
                let (local, changes) = match local_geometry.as_mut() {
                    Some(local) => local,
                    None => local_geometry.insert(display_part(source)?),
                };
                let key = changes
                    .owner(owner)
                    .map_err(failed)?
                    .ok_or_else(|| JsValue::from_str("missing display body"))?;
                let handle = display_owner(&local.0.borrow(), key).map_err(crate::__js::error)?;
                js_sys::Reflect::set(&row, &"owner".into(), &handle)?;
                let members = source.owner_members(owner).map_err(failed)?;
                let scope = display_scope(&members)?;
                js_sys::Reflect::set(&row, &"scope".into(), &scope)?;
                js_sys::Reflect::set(&row, &"part".into(), &local.snapshot().into())?;
            }
            let placement = source.owner_placement(owner).map_err(failed)?;
            let threads = display_threads(source, owner, placement.rigid())?;
            js_sys::Reflect::set(&row, &"threads".into(), &threads)?;
            let pose: crate::placement::JsLocation = api::Location::from_pose(*placement.raw())
                .map_err(crate::__js::error)?
                .into();
            let key = match kind {
                "body" => stable,
                _ => format!("{kind}:{stable}"),
            };
            js_sys::Reflect::set(&row, &"revision".into(), &revision)?;
            js_sys::Reflect::set(&row, &"key".into(), &key.into())?;
            js_sys::Reflect::set(&row, &"location".into(), &pose.into())?;
            rows.push(&row);
        }
        Ok(rows)
    }
}

/// The owner's kind, and its first key through revisions as `<index>v<version>`.
#[cfg(feature = "js")]
fn owner_name(
    source: &golf::part::Part,
    owner: golf::part::Owner,
) -> Result<(&'static str, String), golf::part::OperationError> {
    let text = |index: u32, version: u32| format!("{index}v{version}");
    Ok(match owner {
        golf::part::Owner::Body(key) => {
            let first = source.body(key)?.first_key.unwrap_or(key);
            ("body", text(first.index(), first.version()))
        }
        golf::part::Owner::Sheet(key) => {
            let first = source.sheet(key)?.first_key.unwrap_or(key);
            ("sheet", text(first.index(), first.version()))
        }
        golf::part::Owner::Wireframe(key) => {
            let first = source.wireframe(key)?.first_key.unwrap_or(key);
            ("wireframe", text(first.index(), first.version()))
        }
    })
}

#[cfg(feature = "js")]
fn display_part(
    source: &golf::part::Part,
) -> Result<(JsPart, golf::part::ChangeMap), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsValue;
    let (mut local, _) = source
        .fork()
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let (_, changes) = local
        .edit(|op| {
            let mut batch = op.batch()?;
            for owner in source.owners() {
                let owner = batch.owner(owner)?;
                batch.set_owner_placement(owner, golf::geometry::BodyPlacement::identity())?;
            }
            batch.materialize()
        })
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let local: JsPart = api::Part::from_part(local)
        .map_err(crate::__js::error)?
        .into();
    Ok((local, changes))
}

/// The handle of `part`'s owner `key`, as its JS class.
#[cfg(feature = "js")]
fn display_owner(part: &api::Part, key: golf::part::Owner) -> api::Result<wasm_bindgen::JsValue> {
    use crate::topology::JsBody;
    use crate::topology::JsSheet;
    use crate::topology::JsWireframe;
    Ok(match key {
        golf::part::Owner::Body(key) => {
            JsBody::from(part.debug_body_by_record_key(&key.into())?).into()
        }
        golf::part::Owner::Sheet(key) => {
            JsSheet::from(part.debug_sheet_by_record_key(&key.into())?).into()
        }
        golf::part::Owner::Wireframe(key) => {
            JsWireframe::from(part.debug_wireframe_by_record_key(&key.into())?).into()
        }
    })
}

/// The threads on `owner`'s faces as Cinema's transfer reader takes them, in the owner's frame:
/// `placement` takes it to the part's.
#[cfg(feature = "js")]
fn display_threads(
    source: &golf::part::Part,
    owner: golf::part::Owner,
    placement: golf::spaces::Rigid<golf::geometry::Isometry<3>>,
) -> Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue> {
    use golf::transfer::Reference;
    use golf::transfer::geometry::Transform;
    use wasm_bindgen::JsValue;
    fn failed(e: impl std::fmt::Display) -> JsValue {
        JsValue::from_str(&e.to_string())
    }
    let faces = source.owner_members(owner).map_err(failed)?.faces;
    let to_owner = placement.inverse().map_err(failed)?;
    let rows = source
        .threads()
        .filter(|(_, thread)| {
            !thread.faces.is_empty() && thread.faces.iter().all(|face| faces.contains(face))
        })
        .map(|(key, thread)| {
            let row = golf::transfer::Thread::from_kernel(source, key, |face| {
                Ok(Reference::Id { id: face.into() })
            })
            .map_err(failed)?;
            Ok(serde_json::json!({
                "id": row.id,
                "faces": row
                    .faces
                    .iter()
                    .map(|face| match face {
                        Reference::Id { id } => serde_json::json!({ "id": id }),
                        Reference::Index(index) => serde_json::json!(index),
                    })
                    .collect::<Vec<_>>(),
                "designation": row.designation,
                "side": row.side,
                "hand": row.hand,
                "starts": row.starts,
                "pitch": row.pitch,
                "frame": Transform::from_kernel(to_owner.compose(thread.frame).map_err(failed)?),
                "radius": row.radius,
                "phase": row.phase,
                "extent": row.extent,
                "major": row.major,
                "minor": row.minor,
            }))
        })
        .collect::<Result<Vec<_>, JsValue>>()?;
    js_sys::JSON::parse(&serde_json::Value::Array(rows).to_string())
}

#[cfg(feature = "js")]
fn display_scope(members: &golf::part::Members) -> Result<js_sys::Object, wasm_bindgen::JsValue> {
    use golf::modelling_api::EntityId;
    use wasm_bindgen::JsValue;
    let scope = js_sys::Object::new();
    let faces = members.faces.iter().copied().map(EntityId::from);
    let edges = members.edges.iter().copied().map(EntityId::from);
    let vertices = members.vertices.iter().copied().map(EntityId::from);
    let lists: [(&str, Vec<EntityId>); 3] = [
        ("faces", faces.collect()),
        ("edges", edges.collect()),
        ("vertices", vertices.collect()),
    ];
    for (name, keys) in lists {
        let ids: js_sys::Array = keys
            .into_iter()
            .map(|id| JsValue::from_str(&id.to_string()))
            .collect();
        js_sys::Reflect::set(&scope, &name.into(), &ids)?;
    }
    Ok(scope)
}

/// A solid with its name and the record of the operation that produced it.
#[class(wraps = api::Part, list, snapshot)]
impl Part {
    /// Resolve handles on this definition in order. Expand splits and omit deleted or duplicate entities.
    fn resolve(&self, handles: Vec<api::EntityHandle>) -> api::Result<Vec<api::EntityHandle>> {
        self.resolve(&handles)
    }
    /// Measures selections in the part's own coordinates, using its product.
    fn measure(
        &self,
        selections: Vec<api::MeasurementSelection>,
        settings: Option<&api::MeasurementSettings>,
        pairs: Option<crate::inspection::MeasurementPairs>,
    ) -> api::Result<api::MeasurementReport> {
        if selections
            .iter()
            .any(|selection| selection.occurrence.is_some_and(|slot| slot != 0))
        {
            return Err(crate::__convert::invalid(
                "measure",
                "Part.measure has only input slot 0",
            ));
        }
        let targets = selections
            .into_iter()
            .map(|selection| selection.target)
            .collect::<Vec<_>>();
        let settings = crate::inspection::measurement_settings(settings, pairs);
        self.measure(&targets, Some(&settings))
    }

    /// A part with nothing in it, to add sketches and bodies to.
    fn empty() -> api::Result<api::Part> {
        api::Part::empty()
    }

    /// A box of the given sizes along x, y and z, centred on the origin.
    fn cuboid(
        length: f64,
        width: f64,
        height: f64,
        at: Option<&api::Location>,
    ) -> api::Result<api::Part> {
        api::Part::cuboid(length, width, height, at)
    }

    /// A cylinder along z, centred on the origin.
    fn cylinder(radius: f64, height: f64, at: Option<&api::Location>) -> api::Result<api::Part> {
        api::Part::cylinder(radius, height, at)
    }

    /// A cone along z, centred on the origin.
    fn cone(
        bottom_radius: f64,
        top_radius: f64,
        height: f64,
        at: Option<&api::Location>,
    ) -> api::Result<api::Part> {
        api::Part::cone(bottom_radius, top_radius, height, at)
    }

    fn sphere(radius: f64, at: Option<&api::Location>) -> api::Result<api::Part> {
        api::Part::sphere(radius, at)
    }

    /// A torus about z.
    fn torus(
        major_radius: f64,
        minor_radius: f64,
        at: Option<&api::Location>,
    ) -> api::Result<api::Part> {
        api::Part::torus(major_radius, minor_radius, at)
    }

    /// The solid joining the sketches, one region each, in order. Their outlines are matched at
    /// equal shares of their lengths, or, where `match_curves`, curve to curve, so that lines are
    /// ruled to lines and arcs to arcs: then every sketch needs as many curves. Through more than
    /// two sketches the sides follow a smooth spline, or where `ruled` are ruled from each sketch
    /// to the next, with edges at the sketches between.
    ///
    /// The sketches are the part's; the solid is added to it, and they stay.
    #[bind(edit)]
    fn loft(
        &mut self,
        sections: Vec<api::Sketch>,
        #[bind(default = false)] match_curves: bool,
        #[bind(default = false)] ruled: bool,
    ) -> api::Result<api::Made> {
        let geometry = section_geometry(self, &sections)?;
        let made = api::Part::loft_with(&geometry, loft_matching(match_curves), loft_path(ruled))?;
        self.add_made("loft", &ids(&sections), &made)
    }

    /// The solid through closed loops of paths in space, in order, matched and joined as `loft`
    /// matches and joins sketches. A section's paths may close several loops, the largest the
    /// outer one and the rest holes; sections of one open run each give an uncapped sheet. Where
    /// `capped`, each end is closed by a plane where its paths lie in one, and otherwise by an
    /// exact NURBS surface: the ruled surface between two paths,
    /// or a Coons patch of one path's quarters, of three paths, or of more with the paths between
    /// the four sharpest corners as its sides; a cap whose surface may fold is refused. Without
    /// caps the sides are one sheet.
    fn skin(
        sections: Vec<api::PathLoop>,
        #[bind(default = false)] match_curves: bool,
        #[bind(default = false)] ruled: bool,
        #[bind(default = true)] capped: bool,
    ) -> api::Result<api::Part> {
        api::Part::skin(
            &sections,
            loft_matching(match_curves),
            loft_path(ruled),
            capped,
        )
    }

    /// The side faces of `loft` without its caps, as one sheet added to the part.
    #[bind(edit)]
    fn loft_open(
        &mut self,
        sections: Vec<api::Sketch>,
        #[bind(default = false)] match_curves: bool,
    ) -> api::Result<api::Made> {
        let geometry = section_geometry(self, &sections)?;
        let made = api::Part::loft_open(&geometry, loft_matching(match_curves))?;
        self.add_made("loft_open", &ids(&sections), &made)
    }

    /// The sheet through the part's chains in order, matched end to end, added to the part; each
    /// chain after the first runs the way that puts its ends nearer the one before's.
    #[bind(edit)]
    fn loft_open_chains(
        &mut self,
        sections: Vec<api::Chain>,
        #[bind(default = false)] match_curves: bool,
    ) -> api::Result<api::Made> {
        let geometry = sections
            .iter()
            .map(|c| c.chain(self))
            .collect::<api::Result<Vec<_>>>()?;
        let made = api::Part::loft_open_chains(&geometry, loft_matching(match_curves))?;
        let inputs = sections
            .iter()
            .map(api::Chain::debug_record_key)
            .collect::<Vec<_>>();
        self.add_made("loft_open_chains", &inputs, &made)
    }

    /// The sketches the part keeps, in the order they were added.
    fn sketches(&self) -> api::Result<Vec<api::Sketch>> {
        self.sketches()
    }

    /// The chains the part keeps, in the order they were added.
    fn chains(&self) -> api::Result<Vec<api::Chain>> {
        self.chains()
    }

    /// Removes `body`, a body of the part, with its faces, edges and vertices.
    #[bind(edit)]
    fn remove_body(&mut self, body: &api::Body) -> api::Result<api::Changes> {
        body.remove(self)
    }

    /// Removes `sketch`, a sketch of the part.
    #[bind(edit)]
    fn remove_sketch(&mut self, sketch: &api::Sketch) -> api::Result<api::Changes> {
        sketch.remove(self)
    }

    /// Removes `chain`, a chain of the part.
    #[bind(edit)]
    fn remove_chain(&mut self, chain: &api::Chain) -> api::Result<api::Changes> {
        chain.remove(self)
    }

    /// The part's version: its build, part and version numbers as 48, 16 and 16 hex digits
    /// joined by dots. Record sources name their part by it.
    fn revision_id(&self) -> String {
        self.part().key().to_string()
    }

    /// The part's history, which its edits keep and a fork or load leaves: the first two fields
    /// of `revision_id`.
    fn part_stream(&self) -> String {
        self.part().key().stream().to_string()
    }

    fn name(&self) -> Option<String> {
        self.name().map(str::to_owned)
    }

    /// Where the part was read from: its name and the program that wrote its file.
    fn source(&self) -> api::PartSource {
        self.source()
    }

    /// Shortens the record of what each entity identity became, so that resolving a handle reads
    /// one step however many edits it went through. Every handle resolves as before, and the
    /// part's version and ids do not change.
    fn flatten_tracking(&mut self) {
        self.flatten_tracking();
    }

    #[bind(edit)]
    fn set_name(&mut self, name: String) -> api::Result<()> {
        self.set_name(name)
    }

    /// Chooses the bodies, sheets and wireframes that make up the part: what placing the whole
    /// part, exporting it, measuring it and checking it for overlap use. The others stay in the
    /// part for modelling. Owners a later edit makes join only when chosen again. Give each
    /// list, empty where none of that kind is wanted; three empty lists make the product empty.
    /// `set_automatic_product` undoes the choice.
    #[bind(edit)]
    fn set_product(
        &mut self,
        bodies: Vec<api::Body>,
        sheets: Vec<api::Sheet>,
        wireframes: Vec<api::Wireframe>,
    ) -> api::Result<()> {
        self.set_product(&bodies, &sheets, &wireframes)
    }

    /// Makes the part's product automatic: all its bodies where it has any, otherwise all its
    /// sheets, otherwise all its wireframes, as the part is at each read.
    #[bind(edit)]
    fn set_automatic_product(&mut self) -> api::Result<()> {
        self.set_automatic_product()
    }

    /// A read-only copy of the part holding only what `bodies` became in it, with the automatic
    /// product: what a placement of those bodies places. No bodies give an empty copy.
    fn with_only_bodies(&self, bodies: Vec<api::Body>) -> api::Result<api::Part> {
        self.with_only_bodies(&bodies)
    }

    /// Whether the part's product is the automatic choice rather than lists given to
    /// `set_product`.
    fn product_is_automatic(&self) -> bool {
        self.product_is_automatic()
    }

    /// The bodies of the part's product now, in key order.
    fn product_bodies(&self) -> api::Result<Vec<api::Body>> {
        self.product_bodies()
    }

    /// The sheets of the part's product now, in key order.
    fn product_sheets(&self) -> api::Result<Vec<api::Sheet>> {
        self.product_sheets()
    }

    /// The wireframes of the part's product now, in key order.
    fn product_wireframes(&self) -> api::Result<Vec<api::Wireframe>> {
        self.product_wireframes()
    }

    fn volume(&self) -> api::Result<f64> {
        self.volume()
    }

    fn area(&self) -> api::Result<f64> {
        self.area()
    }

    /// The centre of mass.
    fn centre(&self) -> api::Result<Point3> {
        self.centre()
    }

    /// Whether every face's integrals agreed before halving ran out or stopped lowering their
    /// errors.
    fn converged(&self) -> api::Result<bool> {
        self.converged()
    }

    fn bounding_box(&self) -> api::Result<api::BoundingBox> {
        self.bounding_box()
    }

    /// The nearest points of the two parts, the faces they are on and the distance between them,
    /// measured on the faces.
    fn distance_to(&self, other: &api::Part) -> api::Result<api::Distance> {
        self.distance_to(other)
    }

    /// Each face of this part and of `other`, in the same place, sorted by how it is in the other:
    /// faces on one surface, within `tolerance` mm or their own tolerances, are the same. Groups of
    /// faces come first, then this part's faces alone, then `other`'s. The tolerance is a number of
    /// millimetres above zero or a `Tolerance`; by default it is golf's base tolerance, or more for
    /// a very large model.
    fn match_faces(
        &self,
        other: &api::Part,
        #[bind(default = api::Tolerance::Default)] tolerance: Tolerance,
    ) -> api::Result<Vec<api::FaceMatch>> {
        self.match_faces(other, tolerance)
    }

    /// Which faces, edges and vertices of this part and `other` cover the same geometry. By default
    /// it fits a rigid transform moving `other` onto this part; a `transform`, such as
    /// `Location.IDENTITY`, is used instead of fitting. The tolerance is a number of millimetres
    /// above zero or a `Tolerance`. It compares each part's product, or every owner where
    /// `all_owners`. The error is `Alignment` where no transform fits. An ambiguous fit warns once.
    /// Automatic fitting uses vertices and analytic curves and surfaces. Set `include_freeform`
    /// to use freeform geometry for fitting too. Both modes compare all geometry at the chosen pose.
    fn compare_entities(
        &self,
        other: &api::Part,
        transform: Option<&api::Location>,
        #[bind(default = api::Tolerance::Default)] tolerance: Tolerance,
        #[bind(default = false)] all_owners: bool,
        #[bind(default = false)] include_freeform: bool,
    ) -> api::Result<api::EntityMatches> {
        let options = api::CompareOptions {
            transform: transform.cloned(),
            tolerance,
            all_owners,
            include_freeform,
        };
        let matches = self.compare_entities(other, options)?;
        crate::__convert::warn_ambiguous(&matches)?;
        Ok(matches)
    }

    /// What is wrong with the part: none for a valid part.
    fn validate(&self) -> Vec<api::Issue> {
        self.validate()
    }

    fn is_valid(&self) -> bool {
        self.is_valid()
    }

    /// How many solids the part is: its shells that face out, each with any voids inside it.
    fn num_solids(&self) -> usize {
        self.num_solids()
    }

    /// Each solid as a part of its own, with the voids inside it, keeping the part's ids and name.
    fn solids(&self) -> api::Result<Vec<api::Part>> {
        self.solids()
    }

    /// The bodies of this part in ascending body-key order.
    fn bodies(&self) -> Vec<api::Body> {
        self.bodies()
    }

    fn debug_body_by_record_key(&self, id: &api::VolatileRecordKey) -> api::Result<api::Body> {
        self.debug_body_by_record_key(id)
    }

    /// How many sheets the part holds: connected face shells, open or closed, with no inside.
    fn num_sheets(&self) -> usize {
        self.num_sheets()
    }

    /// The sheets of this part in ascending key order.
    fn sheets(&self) -> Vec<api::Sheet> {
        self.sheets()
    }

    fn debug_sheet_by_record_key(&self, id: &api::VolatileRecordKey) -> api::Result<api::Sheet> {
        self.debug_sheet_by_record_key(id)
    }

    /// How many wireframes the part holds: wires and lone points.
    fn num_wireframes(&self) -> usize {
        self.num_wireframes()
    }

    /// The wireframes of this part in ascending key order.
    fn wireframes(&self) -> Vec<api::Wireframe> {
        self.wireframes()
    }

    fn debug_wireframe_by_record_key(
        &self,
        id: &api::VolatileRecordKey,
    ) -> api::Result<api::Wireframe> {
        self.debug_wireframe_by_record_key(id)
    }

    fn num_faces(&self) -> usize {
        self.num_faces()
    }

    fn faces(&self) -> ShapeList<api::Face> {
        self.faces()
    }

    /// Analyze this part's holes, thin walls and other recognized features.
    /// Positive finite `chord` (mm) and `angle` (degrees) control mesh preparation.
    /// Disable occlusion to skip visibility meshing. Hole entry and exit checks still run.
    #[bind(warning = __out.incomplete())]
    fn features(
        &self,
        #[bind(default = 0.1)] chord: f64,
        #[bind(default = 15.0)] angle: f64,
        #[bind(default = true)] occlusion: bool,
    ) -> api::Result<api::Features> {
        api::Features::build(self, chord, angle, occlusion)
    }

    fn num_edges(&self) -> usize {
        self.num_edges()
    }

    fn edges(&self) -> ShapeList<api::Edge> {
        self.edges()
    }

    fn num_vertices(&self) -> usize {
        self.num_vertices()
    }

    fn vertices(&self) -> ShapeList<api::Vertex> {
        self.vertices()
    }

    /// The face that `id`, a face's `stable_id()`, names in this part: one this part's history
    /// gave out, or the history it was loaded from. Edits since then resolve as `resolve` does.
    /// A fork needs `resolve` on a handle instead.
    fn face_by_id(&self, id: String) -> api::Result<api::Face> {
        self.face_by_stable_id(&stable_id("face_by_id", &id)?)
    }

    /// The edge that `id`, an edge's `stable_id()`, names in this part, as `face_by_id` finds a
    /// face.
    fn edge_by_id(&self, id: String) -> api::Result<api::Edge> {
        self.edge_by_stable_id(&stable_id("edge_by_id", &id)?)
    }

    /// The vertex that `id`, a vertex's `stable_id()`, names in this part, as `face_by_id` finds
    /// a face.
    fn vertex_by_id(&self, id: String) -> api::Result<api::Vertex> {
        self.vertex_by_stable_id(&stable_id("vertex_by_id", &id)?)
    }

    /// Look up a volatile face record in this exact revision, such as `"Face(3v1)"`.
    fn debug_face_by_record_key(&self, id: &api::VolatileRecordKey) -> api::Result<api::Face> {
        self.debug_face_by_record_key(id)
    }

    fn debug_edge_by_record_key(&self, id: &api::VolatileRecordKey) -> api::Result<api::Edge> {
        self.debug_edge_by_record_key(id)
    }

    fn debug_vertex_by_record_key(&self, id: &api::VolatileRecordKey) -> api::Result<api::Vertex> {
        self.debug_vertex_by_record_key(id)
    }

    /// The accepted operation's made, changed and removed record keys and qualified sources, for
    /// inspecting this revision and its input. None where no operation report is attached. Use
    /// `Changes` or the operation's result to follow entities across edits.
    fn debug_record(&self) -> Option<api::Record> {
        self.debug_record()
    }

    fn colour(&self) -> Option<Colour> {
        self.colour()
    }

    /// Sets or clears the part's colour.
    #[bind(edit)]
    fn set_colour(&mut self, colour: Option<Colour>) -> api::Result<()> {
        self.set_colour(colour)
    }

    /// Sets or clears the face's own colour. The record lists the face under its unchanged id.
    #[bind(edit)]
    fn set_face_colour(&mut self, face: &api::Face, colour: Option<Colour>) -> api::Result<()> {
        self.set_face_colour(face, colour)
    }

    /// Every mark of the part, grouped by face. A mark is a curve on a face that bounds
    /// nothing; operations carry marks along with their faces.
    fn marks(&self) -> Vec<api::Mark> {
        self.marks()
    }

    /// Adds the parts of the curves of `chain`, a chain of the part, that lie inside `face` to it
    /// as marks, and returns
    /// them. The curves must lie on the face's surface. A curve is split where it crosses the
    /// face's loops or its other marks, which are split there too; parts outside the face or along
    /// its edges or other marks are left out. A chain with no part inside the face raises
    /// `InvalidArgumentError`.
    #[bind(edit)]
    fn add_mark(&mut self, face: &api::Face, chain: &api::Chain) -> api::Result<Vec<api::Mark>> {
        let chain = chain.chain(self)?;
        self.add_mark(face, &chain)
    }

    /// The same as `add_mark`, with the closed curves of `sketch`, a sketch of the part, such as a
    /// circle drawn on a face.
    #[bind(edit)]
    fn add_mark_sketch(
        &mut self,
        face: &api::Face,
        sketch: &api::Sketch,
    ) -> api::Result<Vec<api::Mark>> {
        let sketch = sketch.sketch(self)?;
        self.add_mark_sketch(face, &sketch)
    }

    /// Returns an independently editable part from the current version.
    fn fork(&self) -> api::Result<api::Part> {
        self.fork()
    }

    #[bind(edit)]
    fn move_by(&mut self, location: &api::Location) -> api::Result<()> {
        self.move_by(location)
    }

    /// Moved so that its box is placed against the origin as asked, along x, y and z.
    #[bind(edit)]
    fn align(
        &mut self,
        x: Option<api::Align>,
        y: Option<api::Align>,
        z: Option<api::Align>,
    ) -> api::Result<()> {
        self.align([x, y, z])
    }

    /// A copy at each location.
    fn placed_at(&self, locations: Vec<api::Location>) -> api::Result<Vec<api::Part>> {
        self.placed_at(&locations)
    }

    #[bind(edit)]
    fn fuse(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.fuse(other)
    }

    #[bind(edit)]
    fn cut(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.cut(other)
    }

    #[bind(edit)]
    fn intersect(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.intersect(other)
    }

    #[bind(edit)]
    fn exclusive_or(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.exclusive_or(other)
    }

    /// A new part of this part less `other`, what they share, and `other` less this part, each a
    /// solid of its own, with the pairs of their faces that lie on each other. Neither input
    /// changes. Where `other` holds only sheets, the pieces are this part's solids cut by them, as
    /// `split_by` cuts them, and `sheets()` the parts of the sheets outside this part; what
    /// `split_by` refuses raises `UnsupportedError`. Sheets in this part raise `UnsupportedError`.
    fn pieces(&self, other: &api::Part) -> api::Result<api::Pieces> {
        self.pieces(other)
    }

    /// A new part of this part with the faces, edges and vertices swept `distance` along
    /// `direction` beside it: each face a solid, each edge a sheet and each vertex a wireframe
    /// line. Each face's solid is a piece of its own, split where it overlaps another's or this
    /// part's, as `pieces` splits two parts; a face of a sheet becomes what it sweeps. A face moved
    /// along its plane sweeps a sheet in it, and an edge moved along its line a longer line. An
    /// edge of a face swept, and a vertex of a face or edge swept, add nothing. Faces must be
    /// planar, and their edges and the edges swept lines, arcs of circles or ellipses, or splines.
    /// This part does not change.
    fn extrude_entities(
        &self,
        faces: Vec<api::Face>,
        edges: Vec<api::Edge>,
        vertices: Vec<api::Vertex>,
        direction: Vector3,
        distance: f64,
    ) -> api::Result<api::Pieces> {
        self.extrude_entities(&faces, &edges, &vertices, direction, distance)
    }

    /// The same as `extrude_entities`, with each turned `angle` degrees about `axis`, anticlockwise
    /// looking against it: all the way round for 360 or more. A vertex sweeps an arc, or stays a
    /// point on the axis. A face turned about its normal sweeps a sheet in its plane, and an edge
    /// skew to the axis part of a hyperboloid. An arc across an axis through its centre, turned
    /// more than 180 degrees, is refused as unsupported.
    fn revolve_entities(
        &self,
        faces: Vec<api::Face>,
        edges: Vec<api::Edge>,
        vertices: Vec<api::Vertex>,
        axis: &api::Axis,
        angle: f64,
    ) -> api::Result<api::Pieces> {
        self.revolve_entities(&faces, &edges, &vertices, axis, angle)
    }

    /// The part's faces that `op` with `tool` keeps, cut where `tool`'s faces cross them, as
    /// sheets in place of its solids, without `tool`'s faces. Returns the sheets; none where `op`
    /// keeps no face of the part, which leaves it empty. No part of a face of `tool` is kept, where
    /// `op` joins it with one of the part's faces too.
    #[bind(edit)]
    fn cookie_cut(&mut self, tool: &api::Part, op: api::Combine) -> api::Result<api::CookieCut> {
        self.cookie_cut(tool, op)
    }

    /// The area inside either part's sheets, as sheets in their plane. Every face of both parts'
    /// sheets must lie in one plane. The part's solids are kept as they are.
    #[bind(edit)]
    fn fuse_sheets(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.fuse_sheets(other)
    }

    /// The area inside this part's sheets and outside `other`'s, in one plane.
    #[bind(edit)]
    fn cut_sheets(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.cut_sheets(other)
    }

    /// The area inside both parts' sheets, in one plane.
    #[bind(edit)]
    fn intersect_sheets(&mut self, other: &api::Part) -> api::Result<api::BooleanEdit> {
        self.intersect_sheets(other)
    }

    /// Boolean-fuses material into a new independent Part; invalid or open geometry can fail.
    /// To group parts without fusing, use `Assembly.place` for each part. One part gives a fork.
    fn union(parts: Vec<&api::Part>) -> api::Result<api::Part> {
        api::Part::union(&parts)
    }

    /// A new part of the sheets that every face of the parts sews into, edges and vertices within
    /// `tolerance` of each other made one. An edge on one face is first split at each vertex
    /// within `tolerance` of a point inside it. Each set of joined faces is one sheet, facing one
    /// way, and a closed sheet faces out. The tolerance is a number of millimetres above zero or a
    /// `Tolerance`; by default golf picks it.
    fn sew(
        parts: Vec<&api::Part>,
        #[bind(default = api::Tolerance::Default)] tolerance: Tolerance,
    ) -> api::Result<api::Part> {
        api::Part::sew(&parts, tolerance)
    }

    /// The same as `sew`, where two vertices join only if one of them is in `vertices`, and two
    /// edges only if one of them is in `edges`; a vertex or edge that joins a listed one is listed
    /// from then on. Only an edge in `edges` is split at a vertex on it. Listing every vertex and
    /// edge of the parts is `sew`. Each vertex and edge must
    /// be of one of the parts.
    fn sew_limited(
        parts: Vec<&api::Part>,
        tolerance: Tolerance,
        vertices: Vec<api::Vertex>,
        edges: Vec<api::Edge>,
    ) -> api::Result<api::Part> {
        api::Part::sew_limited(&parts, tolerance, &vertices, &edges)
    }

    /// The same as `sew`, splitting edges at vertices as it does, with each sheet made a solid.
    /// Where a sheet is open, the error is `Opened`, holding the result with its open sheets.
    fn sew_solid(
        parts: Vec<&api::Part>,
        #[bind(default = api::Tolerance::Default)] tolerance: Tolerance,
    ) -> api::Result<api::Part> {
        api::Part::sew_solid(&parts, tolerance)
    }

    /// Cuts the tools from a fork of the first part.
    fn difference(first: &api::Part, tools: Vec<&api::Part>) -> api::Result<api::Part> {
        api::Part::difference(first, &tools)
    }

    /// Intersects two parts in an independent stream.
    fn intersection(first: &api::Part, second: &api::Part) -> api::Result<api::Part> {
        api::Part::intersection(first, second)
    }

    /// An independent difference at the supplied placements, without editing either input.
    fn difference_at(
        &self,
        location: &api::Location,
        other: &api::Part,
        other_location: &api::Location,
    ) -> api::Result<api::Part> {
        self.difference_at(location, other, other_location)
    }

    /// An independent intersection at the supplied placements, without editing either input.
    fn intersection_at(
        &self,
        location: &api::Location,
        other: &api::Part,
        other_location: &api::Location,
    ) -> api::Result<api::Part> {
        self.intersection_at(location, other, other_location)
    }

    #[bind(edit)]
    fn fuse_all(&mut self, others: Vec<&api::Part>) -> api::Result<api::BooleanEdit> {
        self.fuse_all(others)
    }

    #[bind(edit)]
    fn cut_all(&mut self, others: Vec<&api::Part>) -> api::Result<api::BooleanEdit> {
        self.cut_all(others)
    }

    /// The edges rounded to `radius`, convex or concave. Supported: lines between planes, at
    /// vertices of three edges whose faces are planes; whole circles between a plane and a cylinder
    /// or cone about the circle's axis; and chains of lines and arcs that meet tangentially on a
    /// plane, as round an extruded rounded rectangle; and other edges between faces of any kind
    /// (ellipses, splines, where two cylinders meet), alone or in chains through vertices where the
    /// faces beside them meet smoothly, corners of two or three of them, ends at vertices of more
    /// faces or where a face runs on smoothly, convex and concave edges meeting at a vertex (the
    /// concave ones first), and edges of sheets; seams are left as they are. Not supported: a
    /// radius larger than a chain's arc's, which would reach past its axis; one equal to it closes
    /// the corner with a sphere. A whole circle's fillet must not reach its axis. Raises
    /// `UnsupportedError` for those; try `fillet_cut` then.
    #[bind(edit)]
    fn fillet(&mut self, edges: Vec<api::Edge>, radius: f64) -> api::Result<api::EdgeTreatment> {
        self.fillet(&edges, radius)
    }

    /// Each edge rounded by a radius that changes linearly from `start_radius` at the edge's
    /// start, the first of `Edge.ends`, to `end_radius` at its end. Equal radii round the edges as
    /// `fillet` does; with different radii each edge must be at vertices no other edge shares, and
    /// be a line between two planes ending at vertices of three planes, or an arc in a plane beside a
    /// cylinder or cone about its axis, ending on planes square to it.
    #[bind(edit)]
    fn fillet_varying(
        &mut self,
        edges: Vec<api::Edge>,
        start_radius: f64,
        end_radius: f64,
    ) -> api::Result<api::EdgeTreatment> {
        self.fillet_varying(&edges, start_radius, end_radius)
    }

    /// Each edge rounded by a radius that follows a B-spline law along it: `radii` are the law's
    /// control values over the clamped `knots`, of degree 1 to 3, whose first knot is at the
    /// edge's start, the first of `Edge.ends`, and last at its end, in proportion to length
    /// between. Equal radii round the edges as `fillet` does; otherwise each edge must be a line
    /// between two planes, ending at vertices of three planes no other edge shares, or be in a chain
    /// of lines and arcs on a plane that meet tangentially, each beside a plane or a cylinder or cone
    /// about the arc's axis, whose open ends are on planes square to it. Along a chain each section
    /// square to an edge is the arc of the law's radius there. Where two edges' radii differ at the
    /// vertex they share, a plane face between their two sections joins them.
    #[bind(edit)]
    fn fillet_law(
        &mut self,
        edges: Vec<api::Edge>,
        knots: Vec<f64>,
        radii: Vec<f64>,
    ) -> api::Result<api::EdgeTreatment> {
        self.fillet_law(&edges, &knots, &radii)
    }

    /// Each edge bevelled back along each face by a distance that follows a B-spline law along it,
    /// with `knots` and control `distances` taken as `fillet_law` takes its radii. Equal distances
    /// bevel the edges as `chamfer` does; otherwise each edge must be a line between two planes
    /// whose end faces are square to it, ending at vertices of three planes no other edge shares, or
    /// be in a chain that `fillet_law` takes, each section square to an edge the line between the
    /// points its distances back.
    #[bind(edit)]
    fn chamfer_law(
        &mut self,
        edges: Vec<api::Edge>,
        knots: Vec<f64>,
        distances: Vec<f64>,
    ) -> api::Result<api::EdgeTreatment> {
        self.chamfer_law(&edges, &knots, &distances)
    }

    /// A new part holding, as sheets, the fillet of `radius` between face `a` of `first` and face
    /// `b` of `second`: the face a ball makes while it is on the given sides of the faces and
    /// touches both inside their bounds. `Flat` gives the straight section between the ball's
    /// contacts. `arc` picks the arc of a circular section: `Mirror` reflects the ball's arc about
    /// the line between the contacts, giving a groove, and `Complement` takes the longer arc. The
    /// faces are not changed.
    #[allow(
        clippy::too_many_arguments,
        reason = "the keyword arguments of fillet_between are flat"
    )]
    fn fillet_between(
        first: &api::Part,
        a: &api::Face,
        second: &api::Part,
        b: &api::Face,
        radius: f64,
        #[bind(default = api::FilletSide::Front)] side_a: api::FilletSide,
        #[bind(default = api::FilletSide::Front)] side_b: api::FilletSide,
        #[bind(default = api::FilletSection::Circle)] section: api::FilletSection,
        #[bind(default = api::FilletArc::Short)] arc: api::FilletArc,
    ) -> api::Result<api::Part> {
        api::Part::fillet_between(first, a, second, b, radius, [side_a, side_b], section, arc)
    }

    /// The edges rounded to `radius` by cutting or adding Boolean tools; `fillet` blends faces and
    /// never retries this strategy. Supported: lines and arcs, convex ones alone or in chains that
    /// meet at sharp corners, and concave ones that meet no other chosen edge. Not supported: more
    /// than two blends at a vertex, concave blends meeting at a vertex, and convex and concave
    /// edges in one call.
    #[bind(edit)]
    fn fillet_cut(
        &mut self,
        edges: Vec<api::Edge>,
        radius: f64,
    ) -> api::Result<api::EdgeTreatment> {
        self.fillet_cut(&edges, radius)
    }

    /// The edges bevelled `distance` back along each face: lines between planes and chains of
    /// lines and arcs on a plane. Use `chamfer_offsets` for other pairs of faces and sheets.
    #[bind(edit)]
    fn chamfer(&mut self, edges: Vec<api::Edge>, distance: f64) -> api::Result<api::EdgeTreatment> {
        self.chamfer(&edges, distance)
    }

    /// The edges bevelled back `first` along `reference` and `second` along each edge's other
    /// face, which must bound `reference`.
    #[bind(edit)]
    fn chamfer_two_distances(
        &mut self,
        edges: Vec<api::Edge>,
        first: f64,
        second: f64,
        reference: &api::Face,
    ) -> api::Result<api::EdgeTreatment> {
        self.chamfer_two_distances(&edges, first, second, Some(reference))
    }

    /// The edges bevelled by a face `first` from `reference` and `second` from each edge's other
    /// face, measured along each face's normal, on edges between faces of any kind that `fillet`
    /// rounds. Two different distances need a reference face each edge bounds.
    #[bind(edit)]
    fn chamfer_offsets(
        &mut self,
        edges: Vec<api::Edge>,
        first: f64,
        second: f64,
        reference: Option<&api::Face>,
    ) -> api::Result<api::EdgeTreatment> {
        self.chamfer_offsets(&edges, first, second, reference)
    }

    /// Every face moved out by `distance`, in where it is negative, the edges it opens rounded.
    /// Supported: faces that are planes, cylinders, cones, spheres, tori or turned arcs, with edges
    /// that are lines and circles, at vertices of three faces, or of more where the moved faces
    /// still meet in one point and the move rounds no edge there. Not supported: other edges, loft
    /// and sweep faces, and other vertices of more than three faces. Each sheet moves `distance`
    /// along its normals and stays a sheet, as `thicken` moves it.
    #[bind(edit)]
    fn offset(&mut self, distance: f64) -> api::Result<api::Changes> {
        self.offset(distance)
    }

    /// Every face moved out by `distance`, in where it is negative, with each edge and corner where
    /// the moved faces, extended, meet, so that a box stays a box. Supported faces and edges are as
    /// for `offset`; a corner of more than three faces is supported where its moved faces still
    /// meet in one point. Refused: a face moved to nothing or past a neighbour, and a sheet crease
    /// whose faces move apart.
    #[bind(edit)]
    fn offset_sharp(&mut self, distance: f64) -> api::Result<api::Changes> {
        self.offset_sharp(distance)
    }

    /// Each sheet replaced by a solid between it and its faces moved `distance` along their
    /// normals, against them where negative. Solids stay as they are. At a crease the moved faces
    /// are rounded where they move apart and trimmed where they move into each other. Supported:
    /// boundary edges that are lines or circles on planes, cylinders or cones, or any edges on
    /// planes, and creases that are lines or circles. Not supported: a corner where a crease that
    /// opens meets one that closes. A part with no sheets is refused.
    #[bind(edit)]
    fn thicken(&mut self, distance: f64) -> api::Result<api::Changes> {
        self.thicken(distance)
    }

    /// Hollowed to walls `thickness` thick, open at the faces given. It moves faces as `offset`
    /// does, with the same limits, and an opening may not be tangent to a wall.
    /// With openings, only their solid owners are shelled. Without openings, every solid is
    /// shelled. Sheets stay unchanged. Any failure rolls back the entire edit.
    #[bind(edit)]
    fn shell(&mut self, thickness: f64, openings: Vec<api::Face>) -> api::Result<api::Changes> {
        self.shell(thickness, &openings)
    }

    /// Walled outside its faces by walls `thickness` thick, open at the faces given, so that the
    /// solid becomes the cavity. The wall is the part's outward offset, with the edges it opens
    /// rounded. As for `offset`, the faces must be planes, cylinders, cones, spheres, tori or
    /// turned arcs, with edges that are lines and circles, at vertices of three faces, or of more
    /// where the moved faces still meet in one point and the wall rounds no edge there.
    /// Selection, sheets and rollback are as for `shell`.
    #[bind(edit)]
    fn shell_outward(
        &mut self,
        thickness: f64,
        openings: Vec<api::Face>,
    ) -> api::Result<api::Changes> {
        self.shell_outward(thickness, &openings)
    }

    /// Walled outside its faces by walls `thickness` thick, open at the faces given, so that the
    /// solid becomes the cavity. The wall's outside is the part's `offset_sharp`, with its limits:
    /// its edges and corners stay sharp. Selection, sheets and rollback are as for `shell`.
    #[bind(edit)]
    fn shell_outward_sharp(
        &mut self,
        thickness: f64,
        openings: Vec<api::Face>,
    ) -> api::Result<api::Changes> {
        self.shell_outward_sharp(thickness, &openings)
    }

    /// The same shape with faces on one surface, and edges along one curve, joined, and seams
    /// taken out, as an imported part often needs before other operations accept it.
    #[bind(edit)]
    fn heal(&mut self) -> api::Result<api::Changes> {
        self.heal()
    }

    /// The part without the feature `faces` make: the faces beside each opening are extended only
    /// when needed so they meet and close over where `faces` were. Handles holes, bosses, pockets,
    /// slots breaking out across edges or corners, fillets, chamfers, fillet rings, and split or
    /// seamed neighbouring faces. A neighbour keeps its area, except it may lose a cut-off region
    /// bounded only by its edges against the removed faces and its own new or lengthened edges.
    /// This happens, for example, at the end caps of a concave fillet. That cut-off region may also
    /// include the shortened end of a kept edge between two neighbours where a third neighbour
    /// crosses strictly inside it. One of those two neighbours must grow across the cut-off span, and the shortened edge
    /// cannot be removed whole or joined or extended at its other end. No kept vertex, inner loop,
    /// or mark may lie inside the lost region, and the face must stay one non-empty piece.
    /// Coincident neighbours that join into one region merge under the lowest face key, while
    /// those remaining in separate regions stay separate faces with their own handles and marks. A torus or sphere corner patch may also be removed with another fillet
    /// while an adjacent cylindrical fillet keeps running. Raises `UnsupportedError` (naming the
    /// offending faces in the error message and `entities`) when a surface cannot be extended, an
    /// opening does not close, a face would shrink outside those rules, neighbours meet
    /// tangentially (or a partial fillet chain is removed outside that corner-patch case), the
    /// closure is ambiguous, the closure search reaches its limit, a grown face would cross
    /// another face, coincident neighbours have opposite sense, a seam cannot be removed, or an
    /// intersection trace fails.
    #[bind(edit)]
    fn remove_faces(&mut self, faces: Vec<api::Face>) -> api::Result<api::Changes> {
        self.remove_faces(&faces)
    }

    /// The part with `face` split along the curves of `sketch` where they are inside it, keeping
    /// every piece; a sheet stays one sheet and a solid stays closed. The curves must lie on the
    /// face's surface; their parts outside the face or along its edges are left out. A curve, or
    /// the part of one, that does not reach the face's edges at both ends becomes a mark: a curve
    /// on the face that bounds nothing. Returns the marks made, so a split that cut nothing off is
    /// seen.
    #[bind(edit)]
    fn split_face(
        &mut self,
        face: &api::Face,
        sketch: &api::Sketch,
    ) -> api::Result<api::Imprinted> {
        let sketch = sketch.sketch(self)?;
        self.split_face(face, &sketch)
    }

    /// The part with its faces cut where `other`'s faces cross them, and along `other`'s edges
    /// that lie on them, keeping every piece; its volume does not change, nor does `other`. Returns
    /// the new edges and the pieces of the faces cut, to select from. `heal` joins the pieces again.
    /// Either part may hold sheets. A wire in either part raises `UnsupportedError`. A cut that
    /// ends inside a face, such as along a sheet's edge, becomes a mark there.
    #[bind(edit)]
    fn imprint(&mut self, other: &api::Part) -> api::Result<api::Imprinted> {
        self.imprint(other)
    }

    /// The part with each face split where the placed sketch's curves, projected along the normal
    /// of the sketch's plane either way, land on it first, keeping every piece; a sheet stays one
    /// sheet and a solid stays closed. A projection that lands on no face raises
    /// `InvalidArgumentError`; one that ends inside a face becomes a mark there.
    #[bind(edit)]
    fn project(&mut self, sketch: &api::Sketch) -> api::Result<api::Imprinted> {
        let sketch = sketch.sketch(self)?;
        self.project(&sketch)
    }

    /// The faces turned by `angle` degrees about where they meet the neutral plane. Planes turn,
    /// cylinders along the plane's normal become cones, and faces extruded along it from splines
    /// lean in along the spline's offsets; the faces next to them must meet them in lines and
    /// circles, or, beside an extruded face, in its offset sections and the curves up its sides.
    #[bind(edit)]
    fn draft(
        &mut self,
        faces: Vec<api::Face>,
        neutral: &api::Plane,
        angle: f64,
    ) -> api::Result<api::Changes> {
        self.draft(&faces, neutral, angle)
    }

    #[bind(edit)]
    fn mirror_by(&mut self, plane: &api::Plane) -> api::Result<()> {
        self.mirror_by(plane)
    }

    /// A new part, this one scaled by `factor` about the origin. Planes, cylinders, cones,
    /// spheres, tori and NURBS surfaces scale; a part with other surfaces, such as lofts, sweeps
    /// and extruded or turned splines, raises `UnsupportedError`.
    fn scaled(&self, factor: f64) -> api::Result<api::Part> {
        self.scaled(factor)
    }

    /// The part's solids cut by the plane, keeping the side asked for; `Keep.Both` keeps each side
    /// as a solid of its own in the one part. Sheets and wires stay as they are.
    #[bind(edit)]
    fn split(&mut self, plane: &api::Plane, keep: api::Keep) -> api::Result<api::Split> {
        self.split(plane, keep)
    }

    /// The part's solids cut by `tool`'s sheets, keeping the side asked for, `Keep.Above` being
    /// the side the sheets' faces point to; `Keep.Both` keeps each side as solids of their own.
    /// Sheets that stop inside a solid, only touch it or lie along one of its faces, and solids or
    /// wires in `tool`, and a tool that cuts no solid, raise `UnsupportedError`. With `Keep.Above`
    /// or `Keep.Below`, so does a solid between two sheets that face the same way, which is on both
    /// sides of the tool; `Keep.Both` takes it. A solid the sheets do not cut takes the side of the
    /// tool face whose surface, extended past the face's edges, is nearest it. Sheets and wires in
    /// the part stay as they are.
    #[bind(edit)]
    fn split_by(&mut self, tool: &api::Part, keep: api::Keep) -> api::Result<api::Split> {
        self.split_by(tool, keep)
    }

    /// Drills along each location's -z. Give `depth` in millimetres to the end of the cylinder
    /// or omit it to drill through. With a depth, `tip_angle` adds a point of that included
    /// angle in degrees. Use `bore_faces(i)` and `entry_rim(i)` to thread hole i.
    #[bind(edit)]
    fn hole(
        &mut self,
        locations: Vec<api::Location>,
        radius: f64,
        depth: Option<f64>,
        tip_angle: Option<f64>,
    ) -> api::Result<api::Drilled> {
        self.hole(&locations, radius, api::HoleOptions { depth, tip_angle })
    }

    /// Records the thread `spec`, a `ThreadSpec` or a designation such as `"M6"`, on the cylinder
    /// the faces make, outside a shaft or inside a hole, as the faces' material is, and returns
    /// one group with its annotation. `faces` may be a `Hole` that `features()` found, which threads its narrowest cylinder
    /// step. The faces stay plain cylinders; `model_threads` cuts the groove. The faces' diameter
    /// must be the thread's. `length` is how far it goes, by default to the other end;
    /// `start_finish` and `far_finish` how it ends, by default on through a chamfer or a fillet
    /// into the air at an open end, onto the point at a pointed end, and `ThreadEnd.RunOut`
    /// elsewhere, with `ThreadEnd.Chamfer`
    /// cutting its chamfer now; `through` a point the middle of a ridge passes through; `start` an
    /// edge round the end of the cylinder the thread starts from, by default its lowest end along
    /// its axis. A custom groove raises `InvalidArgumentError`: cut it with `cut_thread`. A taper
    /// thread (`R`, `Rc`, NPT) goes on a cone of its taper, 1 in 16 on the diameter, whose
    /// diameter at the gauge plane (the gauge length from an external thread's small end, at an
    /// internal thread's wide end) is the thread's crest diameter within a turn of the taper;
    /// its record's axis points to the cone's wide end.
    #[bind(edit)]
    #[allow(clippy::too_many_arguments)]
    fn thread(
        &mut self,
        faces: ThreadFaces,
        spec: ThreadSpec,
        length: Option<f64>,
        start_finish: Option<api::ThreadEnd>,
        far_finish: Option<api::ThreadEnd>,
        through: Option<Point3>,
        start: Option<&api::Edge>,
    ) -> api::Result<api::ThreadEdit> {
        let options = api::ThreadOptions {
            start: start.copied(),
            length,
            ends: [start_finish, far_finish],
            through,
        };
        self.thread_with(&faces, spec, &options)
    }

    /// Cuts the groove of `spec`, a custom groove from `ThreadSpec.custom`, into the cylinder the
    /// faces make, or with `ThreadSpec.with_taper` into a cone of its angle, with the options
    /// `thread` takes. A standard thread raises
    /// `InvalidArgumentError`: record it with `thread`, then cut it with `model_threads`. A groove
    /// that cuts through a wall is refused and the part is unchanged.
    /// The returned `ThreadEdit` has one group for the groove and its chamfer faces.
    #[bind(edit)]
    #[allow(clippy::too_many_arguments)]
    fn cut_thread(
        &mut self,
        faces: ThreadFaces,
        spec: ThreadSpec,
        length: Option<f64>,
        start_finish: Option<api::ThreadEnd>,
        far_finish: Option<api::ThreadEnd>,
        through: Option<Point3>,
        start: Option<&api::Edge>,
    ) -> api::Result<api::ThreadEdit> {
        let options = api::ThreadOptions {
            start: start.copied(),
            length,
            ends: [start_finish, far_finish],
            through,
        };
        self.cut_thread(&faces, spec, &options)
    }

    /// A hole of the thread's minor diameter at each location, along its -z, `depth` deep or
    /// through the part, with the thread recorded from the location for `thread_depth` or all of
    /// it; returns one group per location in input order. `entry` is how the thread ends at the
    /// location: `ThreadEnd.Chamfer` chamfers the hole's mouth now. The middle of the groove
    /// crosses the location's xy plane along its +x, where `threaded_rod` puts the middle of its
    /// ridge. With a depth, `tip_angle` adds a drill point beyond it, as in `hole`. A taper thread
    /// raises `UnsupportedError`: cut a conical hole and record the thread with `thread`.
    #[bind(edit)]
    fn tapped_hole(
        &mut self,
        locations: Vec<api::Location>,
        spec: ThreadSpec,
        depth: Option<f64>,
        thread_depth: Option<f64>,
        entry: Option<api::ThreadEnd>,
        tip_angle: Option<f64>,
    ) -> api::Result<api::ThreadEdit> {
        self.tapped_hole(
            &locations,
            spec,
            api::HoleOptions { depth, tip_angle },
            thread_depth,
            entry,
        )
    }

    /// A rod of the thread's major diameter with the thread recorded all along: along z, its
    /// middle at the origin as `cylinder` places it, the middle of a ridge crossing the xy plane
    /// along +x. `ends` is how the thread ends at both ends: `ThreadEnd.Chamfer` chamfers them
    /// now. `threads()` gives the recorded thread. A taper thread's rod is a cone of its taper, its
    /// small end at the bottom and its gauge plane the gauge length up.
    fn threaded_rod(
        spec: ThreadSpec,
        length: f64,
        at: Option<&api::Location>,
        ends: Option<api::ThreadEnd>,
    ) -> api::Result<api::Part> {
        api::Part::threaded_rod(spec, length, at, ends)
    }

    /// Opens each of `threads`, internal threads of this part, to a clearance hole for its bolt,
    /// in one edit: every cylinder on its axis narrower than the hole, from end to end of the run
    /// of such cylinders, is bored out, and the thread's record is removed and listed in
    /// `Changes.dropped_threads()`. The hole is the standard's for `fit` (ISO 273 for metric
    /// threads, or JIS B 1001 class 4 for `ExtraCoarse`; ASME B18.2.8 for unified ones), or
    /// `diameter` where given, which must be larger than the thread's major diameter and is for
    /// threads of one size. External threads raise `InvalidArgumentError`, as do sizes the
    /// standard does not list. The returned `ThreadEdit` has one group per input thread with
    /// the new `clearance_faces()`.
    #[bind(edit)]
    fn bore_clearance(
        &mut self,
        threads: Vec<api::CosmeticThread>,
        #[bind(default = api::ClearanceFit::Medium)] fit: api::ClearanceFit,
        diameter: Option<f64>,
    ) -> api::Result<api::ThreadEdit> {
        let size = match diameter {
            Some(diameter) => api::ClearanceSize::Diameter(diameter),
            None => api::ClearanceSize::Fit(fit),
        };
        self.bore_clearance(&threads, size)
    }

    /// The threads the part records on plain cylinders, in record order.
    fn threads(&self) -> Vec<api::CosmeticThread> {
        self.threads()
    }

    /// The plain cylinders that may be threads, the strongest guess first: most programs write a
    /// thread to a STEP file as a plain cylinder at its minor diameter, tap drill or major
    /// diameter. Each has guesses at its thread with the reasons for each, from its size, the
    /// shapes at its ends, and the callouts, names, colours and program the file gave. Cylinders
    /// with a thread, recorded or modelled, are left out. Accept a `Strong` guess with
    /// `thread(t.faces(), g.spec())` without asking; check `Likely` and `Possible` guesses against
    /// design documents or the user first. An accepted thread is not listed again.
    fn possible_threads(&self) -> api::Result<Vec<api::PossibleThread>> {
        self.possible_threads()
    }

    /// Cuts the grooves of `threads`, or of every recorded thread where None or empty, and
    /// removes their records, in one edit: each on the cylinder as it is now, ending as it was
    /// recorded. A groove that cuts through a wall raises `InvalidArgumentError`
    /// naming its thread, and the part is unchanged. The returned `ThreadEdit` groups the flanks,
    /// major and minor faces and run-out by input thread.
    #[bind(edit)]
    fn model_threads(
        &mut self,
        threads: Option<Vec<api::CosmeticThread>>,
    ) -> api::Result<api::ThreadEdit> {
        self.model_threads(&threads.unwrap_or_default())
    }

    /// A copy of the part with every recorded thread's groove cut, as `model_threads` cuts them.
    /// The part keeps the copy, so asking again cuts nothing.
    fn with_threads_modelled(&self) -> api::Result<api::Part> {
        self.with_threads_modelled()
    }

    /// A hole with a counterbore of `bore_radius`, `bore_depth` deep, at each location.
    #[bind(edit)]
    fn counter_bore_hole(
        &mut self,
        locations: Vec<api::Location>,
        radius: f64,
        bore_radius: f64,
        bore_depth: f64,
        depth: Option<f64>,
        tip_angle: Option<f64>,
    ) -> api::Result<api::Drilled> {
        self.counter_bore_hole(
            &locations,
            radius,
            bore_radius,
            bore_depth,
            api::HoleOptions { depth, tip_angle },
        )
    }

    /// A hole with a countersink of `sink_radius`, its sides `angle` degrees apart, at each
    /// location.
    #[bind(edit)]
    fn counter_sink_hole(
        &mut self,
        locations: Vec<api::Location>,
        radius: f64,
        sink_radius: f64,
        depth: Option<f64>,
        #[bind(default = 90.0)] angle: f64,
        tip_angle: Option<f64>,
    ) -> api::Result<api::Drilled> {
        self.counter_sink_hole(
            &locations,
            radius,
            sink_radius,
            api::HoleOptions { depth, tip_angle },
            angle,
        )
    }

    /// Triangles within `chord` of the faces, each side turning by at most `angle` degrees. A face
    /// that cannot be meshed has no triangles, and `issues` lists it. Recorded threads are not in
    /// the mesh: their cylinders are plain; mesh `with_threads_modelled()` for the grooves.
    fn mesh(&self, chord: f64, angle: f64) -> api::Result<api::Mesh> {
        self.mesh(chord, angle)
    }

    /// `mesh` where the mesh is a closed surface, with points that are one in single precision
    /// joined so that it is closed in an STL or GLB file too; otherwise an error naming its issues'
    /// faces and edges.
    fn closed_mesh(&self, chord: f64, angle: f64) -> api::Result<api::Mesh> {
        self.closed_mesh(chord, angle)
    }

    /// Where `other` differs from this part: what is removed (in this part, not `other`), added
    /// (in `other`, not this part) and common to both. `method="auto"` takes the exact Booleans
    /// where their results pass the kernel's checks and their volumes add up, and otherwise the
    /// Booleans of the parts' meshes; `"exact"` or `"mesh"` takes just one. `chord` defaults to a
    /// thousandth of the larger part's box diagonal, from 0.001 to 0.25.
    fn diff(
        &self,
        other: &api::Part,
        chord: Option<f64>,
        #[bind(default = 15.0)] angle: f64,
        method: Option<String>,
    ) -> api::Result<api::Diff> {
        self.diff(other, &crate::results::diff_options(chord, angle, method)?)
    }

    /// The intersection where kernel checks pass, otherwise the meshes' intersection, as a `Clash`.
    /// Default chord is 3e-5 of the larger box diagonal, clamped to 0.001–0.05 mm.
    fn overlap(&self, other: &api::Part, chord: Option<f64>) -> api::Result<api::Clash> {
        self.overlap(other, chord)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let name = self
            .name()
            .map(|name| format!("name={name:?}, "))
            .unwrap_or_default();
        format!(
            "Part({name}faces={}, edges={})",
            self.faces().len(),
            self.edges().len()
        )
    }
}

/// Which side of a face the ball of `Part.fillet_between` is on: `Front` is the side the face's
/// outward normal points to.
#[enumeration(wraps = api::FilletSide)]
pub enum FilletSide {
    Front,
    Back,
}

/// The cross section of `Part.fillet_between`: an arc of the ball, or the straight line between
/// its two contacts.
#[enumeration(wraps = api::FilletSection)]
pub enum FilletSection {
    Circle,
    Flat,
}

/// How far apart, in millimetres, an operation may take two points to be one. A method that takes
/// a tolerance also takes a number of millimetres, which must be finite and above zero.
#[class(wraps = api::Tolerance)]
impl Tolerance {
    /// golf chooses: its base tolerance, or the rounding of the model's size where that is larger.
    #[bind(constant)]
    fn DEFAULT() -> api::Tolerance {
        api::Tolerance::Default
    }

    /// `tolerance` millimetres, finite and above zero.
    fn given(tolerance: f64) -> api::Result<api::Tolerance> {
        crate::__convert::tolerance("Tolerance.given", tolerance)
    }
}

/// The arc of a circular section of `Part.fillet_between`, between the ball's two contacts: the
/// ball's shorter arc; that arc mirrored about the line between the contacts, a groove of the same
/// radius; the ball's longer arc; or the mirrored circle's longer arc.
#[enumeration(wraps = api::FilletArc)]
pub enum FilletArc {
    Short,
    Mirror,
    Complement,
    MirrorComplement,
}

/// Which Boolean `Part.cookie_cut` keeps the part's faces of.
#[enumeration(wraps = api::Combine)]
pub enum Combine {
    Fuse,
    Cut,
    Intersect,
}

/// Which side of a plane `Part.split` keeps.
#[enumeration(wraps = api::Keep)]
pub enum Keep {
    Above,
    Below,
    Both,
}

/// The geometry of `sections`, sketches of `part`.
fn section_geometry(
    part: &api::Part,
    sections: &[api::Sketch],
) -> api::Result<Vec<api::SketchGeometry>> {
    sections.iter().map(|s| s.sketch(part)).collect()
}

fn ids(sections: &[api::Sketch]) -> Vec<api::EntityId> {
    sections.iter().map(api::Sketch::debug_record_key).collect()
}

/// The stable id `text` writes, as `stable_id()` gives it.
fn stable_id(operation: &'static str, text: &str) -> api::Result<api::StableEntityId> {
    text.parse()
        .map_err(|error: api::ParseStableEntityIdError| {
            api::ModelError::new(
                api::ErrorKind::InvalidArgument,
                operation,
                error.to_string(),
            )
        })
}
