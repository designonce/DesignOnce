/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use js_sys::Array;
use js_sys::Function;
use js_sys::Reflect;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::ScopedClosure;
use wasm_bindgen::prelude::wasm_bindgen;

use crate::__js::assembly::Assembly;
use crate::__js::error;
use crate::api;
use crate::inspection::js_pairs;
use crate::inspection::measurement_settings;
use crate::inspection::measurement_slot_required;
use crate::js;

#[wasm_bindgen(typescript_custom_section)]
const MEASUREMENT_TYPES: &str = r#"
export type MeasuredSelection = MeasurementSelection | Face | Edge | Vertex;

export interface MeasurementInput {
    part: Part;
    location?: Location;
    occurrence_ref?: OccurrenceRef;
    bodies?: readonly Body[];
    trusted_solid?: boolean;
}

export interface MeasurementOptions {
    inputs?: readonly MeasurementInput[];
    settings?: MeasurementSettings;
    pairs?: readonly (readonly [number, number])[];
}
"#;

fn invalid(message: &str) -> JsValue {
    error(api::ModelError::new(
        api::ErrorKind::InvalidArgument,
        "measure",
        message,
    ))
}

fn optional(object: &JsValue, field: &str) -> Result<Option<JsValue>, JsValue> {
    let value = Reflect::get(object, &field.into())?;
    Ok((!value.is_undefined() && !value.is_null()).then_some(value))
}

fn array(value: JsValue, message: &str) -> Result<Array, JsValue> {
    value.dyn_into().map_err(|_| invalid(message))
}

// wasm-bindgen checks the class and borrows the wrapper during this callback.
macro_rules! read_class {
    ($value:expr, $class:ty, $convert:expr) => {{
        let mut found = None;
        let called = {
            let mut receive = |value: &$class| found = Some(($convert)(value));
            let callback = ScopedClosure::<dyn FnMut(&$class)>::borrow_mut_aborting(&mut receive);
            let function: &Function = JsCast::unchecked_ref(callback.as_js_value());
            function.call1(&JsValue::UNDEFINED, $value)
        };
        called.ok().and(found)
    }};
}

pub(crate) fn selections(
    values: &Array,
    input_count: usize,
) -> Result<Vec<api::MeasurementSelection>, JsValue> {
    values
        .iter()
        .map(|value| {
            if let Some(selection) = read_class!(
                &value,
                js::MeasurementSelection,
                |s: &js::MeasurementSelection| s.0.clone()
            ) {
                return Ok(selection);
            }
            let target = read_class!(&value, js::Face, |f: &js::Face| {
                api::MeasurementTarget::Face(f.0)
            })
            .or_else(|| {
                read_class!(&value, js::Edge, |e: &js::Edge| {
                    api::MeasurementTarget::Edge(e.0)
                })
            })
            .or_else(|| {
                read_class!(&value, js::Vertex, |v: &js::Vertex| {
                    api::MeasurementTarget::Vertex(v.0)
                })
            })
            .ok_or_else(|| invalid("a measurement selection needs a target"))?;
            if input_count > 1 {
                return Err(error(measurement_slot_required()));
            }
            Ok(api::MeasurementSelection {
                target,
                occurrence: Some(0),
            })
        })
        .collect()
}

pub(crate) fn entities(values: &Array) -> Result<Vec<api::EntityHandle>, JsValue> {
    values
        .iter()
        .map(|value| {
            macro_rules! read_entity {
                ($class:ident) => {
                    read_class!(&value, js::$class, |entity: &js::$class| {
                        api::EntityHandle::$class(entity.0)
                    })
                };
            }
            read_entity!(Face)
                .or_else(|| read_entity!(Edge))
                .or_else(|| read_entity!(Vertex))
                .or_else(|| read_entity!(Body))
                .or_else(|| read_entity!(Sheet))
                .or_else(|| read_entity!(Wireframe))
                .or_else(|| read_entity!(Mark))
                .or_else(|| read_entity!(Sketch))
                .or_else(|| read_entity!(Chain))
                .or_else(|| {
                    read_class!(&value, js::CosmeticThread, |thread: &js::CosmeticThread| {
                        api::EntityHandle::Thread(thread.0)
                    })
                })
                .ok_or_else(|| {
                    error(api::ModelError::new(
                        api::ErrorKind::InvalidArgument,
                        "resolve_selection",
                        "expected a tracked entity",
                    ))
                })
        })
        .collect()
}

struct Input {
    part: usize,
    location: api::Location,
    occurrence_ref: Option<api::OccurrenceRef>,
    bodies: Option<Vec<api::Body>>,
    trusted_solid: bool,
}

fn read_settings(
    settings: Option<JsValue>,
    pairs: Option<JsValue>,
) -> Result<api::MeasurementSettings, JsValue> {
    let settings = settings
        .map(|value| {
            read_class!(
                &value,
                js::MeasurementSettings,
                |s: &js::MeasurementSettings| s.0.clone()
            )
            .ok_or_else(|| invalid("settings needs a MeasurementSettings"))
        })
        .transpose()?;
    let pairs = pairs
        .map(|value| js_pairs(&array(value, "pairs needs an array of index pairs")?))
        .transpose()?;
    Ok(measurement_settings(settings.as_ref(), pairs))
}

/// Measures explicit selections and placements for one call.
#[wasm_bindgen(js_name = measure)]
pub fn js_measure(
    #[wasm_bindgen(unchecked_param_type = "readonly MeasuredSelection[]")] selections: Array,
    #[wasm_bindgen(unchecked_optional_param_type = "MeasurementOptions")] options: JsValue,
) -> Result<js::MeasurementReport, JsValue> {
    if options.is_null() || options.is_undefined() {
        return api::measure(&self::selections(&selections, 0)?, None)
            .map(Into::into)
            .map_err(error);
    }
    let inputs = optional(&options, "inputs")?
        .map(|inputs| array(inputs, "inputs needs an array of MeasurementInput"))
        .transpose()?;
    let input_count = inputs.as_ref().map_or(0, |inputs| inputs.length() as usize);
    let selected = self::selections(&selections, input_count)?;
    let settings = read_settings(
        optional(&options, "settings")?,
        optional(&options, "pairs")?,
    )?;
    let mut parts = Vec::new();
    let part_slots = js_sys::Map::new();
    let mut prepared = Vec::new();
    if let Some(inputs) = inputs {
        for input in inputs.iter() {
            let value =
                optional(&input, "part")?.ok_or_else(|| invalid("an input needs a part"))?;
            let part = match part_slots.get(&value).as_f64() {
                Some(index) => index as usize,
                None => {
                    // Each retained version is local to this call. Repeated occurrences share it.
                    let part =
                        read_class!(&value, js::Part, |p: &js::Part| p.0.borrow().snapshot())
                            .ok_or_else(|| invalid("an input needs a Part"))?;
                    let index = parts.len();
                    part_slots.set(&value, &(index as f64).into());
                    parts.push(part);
                    index
                }
            };
            let location = optional(&input, "location")?
                .map(|value| {
                    read_class!(&value, js::Location, |loc: &js::Location| loc.0)
                        .ok_or_else(|| invalid("location needs a Location"))
                })
                .transpose()?
                .unwrap_or(api::Location::IDENTITY);
            let occurrence_ref = optional(&input, "occurrence_ref")?
                .as_ref()
                .map(crate::__js::read_occurrence_ref)
                .transpose()?;
            let bodies = optional(&input, "bodies")?
                .map(|bodies| {
                    array(bodies, "bodies needs an array of Body")?
                        .iter()
                        .map(|value| {
                            read_class!(&value, js::Body, |body: &js::Body| body.0)
                                .ok_or_else(|| invalid("a body subset needs Body handles"))
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let trusted_solid = optional(&input, "trusted_solid")?
                .map(|value| {
                    value
                        .as_bool()
                        .ok_or_else(|| invalid("trusted_solid needs a boolean"))
                })
                .transpose()?
                .unwrap_or(false);
            prepared.push(Input {
                part,
                location,
                occurrence_ref,
                bodies,
                trusted_solid,
            });
        }
    }
    let inputs = prepared
        .iter()
        .map(|row| api::MeasurementInput {
            part: &parts[row.part],
            location: row.location,
            occurrence_ref: row.occurrence_ref.as_ref(),
            bodies: row.bodies.as_deref(),
            trusted_solid: row.trusted_solid,
        })
        .collect();
    api::measure(
        &selected,
        Some(&api::MeasurementOptions { inputs, settings }),
    )
    .map(Into::into)
    .map_err(error)
}

#[wasm_bindgen(js_class = Assembly)]
impl Assembly {
    /// Measures selections in the explicitly supplied part occurrences.
    pub fn measure(
        &self,
        #[wasm_bindgen(unchecked_param_type = "readonly MeasuredSelection[]")] selections: Array,
        #[wasm_bindgen(unchecked_param_type = "readonly OccurrenceRef[]")] occurrences: Array,
        #[wasm_bindgen(unchecked_optional_param_type = "MeasurementSettings")] settings: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "readonly (readonly [number, number])[]")]
        pairs: JsValue,
    ) -> Result<js::MeasurementReport, JsValue> {
        let selections = self::selections(&selections, occurrences.length() as usize)?;
        let occurrences = occurrences
            .iter()
            .map(|reference| crate::__js::read_occurrence_ref(&reference))
            .collect::<Result<Vec<_>, _>>()?;
        let optional_value =
            |value: JsValue| (!value.is_undefined() && !value.is_null()).then_some(value);
        let settings = read_settings(optional_value(settings), optional_value(pairs))?;
        self.0
            .measure(&selections, &occurrences, Some(&settings))
            .map(Into::into)
            .map_err(error)
    }
}
