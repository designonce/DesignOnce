/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What the generated JavaScript wrappers call: errors, colours and lists.

use wasm_bindgen::JsValue;

use crate::api;

pub mod assembly;
pub(crate) use assembly::occurrence_ref;
pub(crate) use assembly::read_occurrence_ref;

/// A class whose lists are taken as the list class `List`.
pub trait HasList {
    type List;
}

/// A list class: its values.
pub trait JsItems {
    type Api;
    fn items(&self) -> Vec<Self::Api>;
}

/// How several of a class are given: its list class where it has one, otherwise an array.
pub trait VecOut {
    type Api;
    type Out;
    fn wrap(items: Vec<Self::Api>) -> Self::Out;
}

/// The tolerance `value` gives: a `Tolerance`, a number of millimetres, which must be finite and
/// above zero, or the default where it is `undefined`. Any other value is an error.
pub fn tolerance(operation: &'static str, value: &JsValue) -> Result<api::Tolerance, JsValue> {
    if value.is_undefined() {
        return Ok(api::Tolerance::Default);
    }
    if let Some(mm) = value.as_f64() {
        return crate::__convert::tolerance(operation, mm).map_err(error);
    }
    // wasm-bindgen checks the class of an argument a closure borrows, and throws before the
    // closure runs where it is not a `Tolerance`; that is the only error the call can give, and it
    // is reported as an invalid argument. The closure runs during the call, so the borrow ends
    // with it.
    let mut found = None;
    let refused = {
        let mut receive = |tolerance: &crate::js::Tolerance| found = Some(tolerance.0);
        let callback = wasm_bindgen::closure::ScopedClosure::<
            dyn FnMut(&crate::js::Tolerance),
        >::borrow_mut_aborting(&mut receive);
        let function: &js_sys::Function =
            wasm_bindgen::JsCast::unchecked_ref(callback.as_js_value());
        function.call1(&JsValue::UNDEFINED, value).is_err()
    };
    match (refused, found) {
        (false, Some(tolerance)) => Ok(tolerance),
        _ => Err(error(crate::__convert::invalid(
            operation,
            "a tolerance is a number of millimetres or a Tolerance",
        ))),
    }
}

/// The thread `value` gives: a `ThreadSpec`, or a designation such as `"M6"`. Any other value is
/// an error.
pub fn thread_spec(operation: &'static str, value: &JsValue) -> Result<api::ThreadSpec, JsValue> {
    if let Some(designation) = value.as_string() {
        return api::ThreadSpec::named(&designation).map_err(error);
    }
    // As `tolerance` does: wasm-bindgen throws before the closure runs where the value is not a
    // `ThreadSpec`.
    let mut found = None;
    let refused = {
        let mut receive = |spec: &crate::js::ThreadSpec| found = Some(spec.0.clone());
        let callback = wasm_bindgen::closure::ScopedClosure::<
            dyn FnMut(&crate::js::ThreadSpec),
        >::borrow_mut_aborting(&mut receive);
        let function: &js_sys::Function =
            wasm_bindgen::JsCast::unchecked_ref(callback.as_js_value());
        function.call1(&JsValue::UNDEFINED, value).is_err()
    };
    match (refused, found) {
        (false, Some(spec)) => Ok(spec),
        _ => Err(error(crate::__convert::invalid(
            operation,
            "a thread is a ThreadSpec or a designation such as \"M6\"",
        ))),
    }
}

/// The faces `value` gives to thread: a `FaceList`, or a found `Hole`, whose narrowest cylinder
/// step gives them. Any other value is an error.
pub fn thread_faces(operation: &'static str, value: &JsValue) -> Result<Vec<api::Face>, JsValue> {
    // As `tolerance` does: wasm-bindgen throws before the closure runs where the value is not of
    // the closure's class.
    fn receive<T: wasm_bindgen::convert::RefFromWasmAbi + 'static>(
        value: &JsValue,
        mut take: impl FnMut(&T),
    ) -> bool {
        let mut receive = |item: &T| take(item);
        let callback = wasm_bindgen::closure::ScopedClosure::<dyn FnMut(&T)>::borrow_mut_aborting(
            &mut receive,
        );
        let function: &js_sys::Function =
            wasm_bindgen::JsCast::unchecked_ref(callback.as_js_value());
        function.call1(&JsValue::UNDEFINED, value).is_ok()
    }
    let mut hole = None;
    if receive(value, |h: &crate::js::Hole| hole = Some(h.0.clone()))
        && let Some(hole) = hole
    {
        let step = hole.info.thread_step(operation).map_err(error)?;
        return Ok(hole.face_handles(&step));
    }
    let mut faces = None;
    if receive(value, |list: &crate::js::FaceList| {
        faces = Some(JsItems::items(list));
    }) && let Some(faces) = faces
    {
        return Ok(faces);
    }
    Err(error(crate::__convert::invalid(
        operation,
        "the faces to thread are a FaceList or a Hole",
    )))
}

/// The error as a JavaScript `Error` named `GolfError`, with `kind`, `operation` and `entities`,
/// and for kind `Opened` also `part` and `sheets`.
pub fn error(e: api::ModelError) -> JsValue {
    let err = js_sys::Error::new(&e.to_string());
    err.set_name("GolfError");
    let entities = e
        .entities
        .into_iter()
        .map(|h| h.map_or(JsValue::NULL, entity))
        .collect::<js_sys::Array>();
    let keys = e
        .debug_record_keys
        .into_iter()
        .map(|k| JsValue::from(crate::js::VolatileRecordKey::from(k)))
        .collect::<js_sys::Array>();
    let indices = e
        .operand_indices
        .into_iter()
        .map(|i| i.map_or(JsValue::NULL, JsValue::from))
        .collect::<js_sys::Array>();
    let _ = js_sys::Reflect::set(&err, &"debug_record_keys".into(), &keys);
    let _ = js_sys::Reflect::set(&err, &"operand_indices".into(), &indices);
    // Setting properties on a new `Error` does not fail.
    let _ = js_sys::Reflect::set(&err, &"kind".into(), &format!("{:?}", e.kind).into());
    let _ = js_sys::Reflect::set(&err, &"operation".into(), &e.operation.into());
    let _ = js_sys::Reflect::set(&err, &"entities".into(), &entities);
    if let Some(opened) = e.opened {
        let (part, sheets) = api::Opened::take(opened);
        let sheets = sheets
            .into_iter()
            .map(|sheet| JsValue::from(crate::js::Sheet::from(sheet)))
            .collect::<js_sys::Array>();
        let _ = js_sys::Reflect::set(&err, &"part".into(), &crate::js::Part::from(part).into());
        let _ = js_sys::Reflect::set(&err, &"sheets".into(), &sheets);
    }
    err.into()
}

/// A colour as red, green, blue and, where one was given, opacity.
pub fn colour_array(c: api::Colour) -> Vec<f64> {
    [c.red, c.green, c.blue]
        .into_iter()
        .chain(c.alpha)
        .map(f64::from)
        .collect()
}

/// A JavaScript function given each phase's name as it starts, or nothing.
pub struct Callback(pub Option<js_sys::Function>);

impl golf_session::Events for Callback {
    fn progress(&mut self, phase: golf_live_protocol::Phase) {
        if let Some(f) = &self.0 {
            // A throw in the function does not stop the work.
            let _ = f.call1(&JsValue::NULL, &JsValue::from_str(phase.name()));
        }
    }
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(js_namespace = console, js_name = warn)]
    pub fn incomplete(message: &str);
}

pub fn entity(value: api::EntityHandle) -> JsValue {
    match value {
        api::EntityHandle::Face(v) => crate::js::Face::from(v).into(),
        api::EntityHandle::Edge(v) => crate::js::Edge::from(v).into(),
        api::EntityHandle::Vertex(v) => crate::js::Vertex::from(v).into(),
        api::EntityHandle::Body(v) => crate::js::Body::from(v).into(),
        api::EntityHandle::Sheet(v) => crate::js::Sheet::from(v).into(),
        api::EntityHandle::Wireframe(v) => crate::js::Wireframe::from(v).into(),
        api::EntityHandle::Sketch(v) => crate::js::Sketch::from(v).into(),
        api::EntityHandle::Chain(v) => crate::js::Chain::from(v).into(),
        api::EntityHandle::Mark(v) => crate::js::Mark::from(v).into(),
        api::EntityHandle::Thread(v) => crate::js::CosmeticThread::from(v).into(),
    }
}

#[wasm_bindgen::prelude::wasm_bindgen(typescript_custom_section)]
const ENTITY_TYPES: &str = r#"
export type EntityHandle = Face | Edge | Vertex | Body | Sheet | Wireframe | Sketch | Chain | Mark | CosmeticThread;
export interface GolfError extends Error {
    kind: string;
    operation: string;
    entities: (EntityHandle | null)[];
    debug_record_keys: VolatileRecordKey[];
    operand_indices: (number | null)[];
}
"#;
/// Writes `message` with `console.warn`, where the host has one.
pub fn warn(message: &str) {
    let console = js_sys::Reflect::get(&js_sys::global(), &"console".into());
    let warn = console
        .as_ref()
        .ok()
        .and_then(|console| js_sys::Reflect::get(console, &"warn".into()).ok());
    if let (Ok(console), Some(warn)) = (&console, warn)
        && let Some(warn) = wasm_bindgen::JsCast::dyn_ref::<js_sys::Function>(&warn)
    {
        // A throw in the host's `console.warn` does not stop the comparison.
        let _ = warn.call1(console, &JsValue::from_str(message));
    }
}
