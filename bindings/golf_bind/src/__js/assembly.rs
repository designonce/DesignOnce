/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf::transfer::Definition;
use golf::transfer::PlacementRecord;
use js_sys::Array;
use js_sys::Object;
use js_sys::Reflect;
use wasm_bindgen::prelude::*;

use crate::api;
use crate::js;
use crate::js::TransferImport;

#[wasm_bindgen(typescript_custom_section)]
const OCCURRENCE_TYPES: &str = r#"
export interface OccurrenceRef {
    readonly root: string;
    readonly path: readonly string[];
}
export interface TransferEntity {
    readonly file_id: string;
    readonly entity: Face | Edge | Vertex | Body | Sheet | Wireframe | Mark | Sketch | Chain | CosmeticThread;
}
"#;

pub(crate) fn occurrence_ref(reference: &api::OccurrenceRef) -> JsValue {
    let value = Object::new();
    let path: Array = reference
        .path
        .iter()
        .map(|id| JsValue::from(id.to_string()))
        .collect();
    let _ = Reflect::set(&value, &"root".into(), &reference.root.to_string().into());
    let _ = Reflect::set(&value, &"path".into(), &Object::freeze(&path));
    Object::freeze(&value).into()
}

pub(crate) fn read_occurrence_ref(value: &JsValue) -> Result<api::OccurrenceRef, JsValue> {
    let fail = || {
        crate::__js::error(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            "resolve_occurrence",
            "invalid occurrence reference",
        ))
    };
    let id = |value: JsValue| {
        value
            .as_string()
            .and_then(|s| s.parse().ok())
            .ok_or_else(fail)
    };
    let root = id(Reflect::get(value, &"root".into())?)?;
    let path = Reflect::get(value, &"path".into())?;
    if !Array::is_array(&path) {
        return Err(fail());
    }
    let path = Array::from(&path);
    if path.length() == 0 || path.length() as usize > golf::transfer::AssemblyLayout::MAX_DEPTH {
        return Err(fail());
    }
    Ok(api::OccurrenceRef {
        root,
        path: path.iter().map(id).collect::<Result<_, _>>()?,
    })
}

/// Compares portable references by their root and ordered placement identities.
#[wasm_bindgen]
pub fn same_occurrence(
    #[wasm_bindgen(unchecked_param_type = "OccurrenceRef")] left: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "OccurrenceRef")] right: &JsValue,
) -> Result<bool, JsValue> {
    Ok(read_occurrence_ref(left)? == read_occurrence_ref(right)?)
}

/// An assembly imported from a transfer file, with shared definitions and selected bodies.
#[wasm_bindgen]
pub struct Assembly(pub(crate) api::AssemblyModel);

/// Reads a transferable assembly without baking occurrence transforms into its definitions.
#[wasm_bindgen]
pub fn import_assembly(bytes: &[u8]) -> Result<Assembly, JsValue> {
    api::AssemblyTransferImport::read(bytes)
        .map(|result| Assembly(result.model))
        .map_err(crate::__js::error)
}

/// Joins an encoded split model index and its part files into whole model transfer bytes.
#[wasm_bindgen]
pub fn join_transfer(
    index: &[u8],
    #[wasm_bindgen(
        unchecked_param_type = "ReadonlyMap<string, Uint8Array> | Record<string, Uint8Array>"
    )]
    parts: &JsValue,
) -> Result<Vec<u8>, JsValue> {
    let io_error = |error: golf::transfer::Error| {
        crate::__js::error(api::ModelError::new(
            api::ErrorKind::Io,
            "join_transfer",
            error.to_string(),
        ))
    };
    let invalid = |message: &str| {
        crate::__js::error(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            "join_transfer",
            message,
        ))
    };
    let file = golf::transfer::File::from_bytes(index).map_err(io_error)?;
    let golf::transfer::File::Index { index } = file else {
        return Err(invalid("expected a split model index transfer"));
    };
    let map = parts.dyn_ref::<js_sys::Map>();
    let is_record = map.is_none()
        && parts.is_object()
        && !parts.is_null()
        && !Array::is_array(parts)
        && !parts.is_instance_of::<js_sys::Uint8Array>();
    if map.is_none() && !is_record {
        return Err(invalid(
            "parts must be a Map or plain object mapping SHA-256 hex to Uint8Array",
        ));
    }
    let mut lookup_error: Option<JsValue> = None;
    let joined = golf::transfer::join(&index, |sha| {
        let key = JsValue::from_str(sha);
        let value = if let Some(map) = map {
            if !map.has(&key) {
                return None;
            }
            map.get(&key)
        } else {
            let obj = parts.unchecked_ref::<Object>();
            if Object::get_own_property_descriptor(obj, &key).is_undefined() {
                return None;
            }
            match Reflect::get(parts, &key) {
                Ok(value) => value,
                Err(err) => {
                    lookup_error = Some(err);
                    return None;
                }
            }
        };
        match value.dyn_into::<js_sys::Uint8Array>() {
            Ok(bytes) => Some(bytes.to_vec()),
            Err(_) => {
                lookup_error = Some(invalid("part value must be a Uint8Array"));
                None
            }
        }
    });
    if let Some(err) = lookup_error {
        return Err(err);
    }
    let model = joined.map_err(io_error)?;
    golf::transfer::File::Model {
        model: Box::new(model),
    }
    .to_bytes()
    .map_err(io_error)
}

/// The thread candidates of a placement, in its definition's coordinates.
#[wasm_bindgen]
pub struct PlacedThreadReport {
    reference: api::OccurrenceRef,
    threads: Vec<api::PossibleThread>,
}

#[wasm_bindgen]
impl PlacedThreadReport {
    #[wasm_bindgen(unchecked_return_type = "OccurrenceRef")]
    pub fn occurrence_ref(&self) -> JsValue {
        occurrence_ref(&self.reference)
    }

    pub fn threads(&self) -> crate::possible_threads::JsPossibleThreadList {
        crate::possible_threads::JsPossibleThreadList(self.threads.clone())
    }
}

/// A part at one placement. The part and its transform are available separately.
#[wasm_bindgen]
pub struct PlacedPart {
    part: Arc<api::Part>,
    definition: usize,
    location: api::Location,
    bodies: Option<Vec<api::Body>>,
    reference: api::OccurrenceRef,
}

#[wasm_bindgen]
impl Assembly {
    /// Traverses all part placements, in assembly order, including empty placements.
    pub fn iter_placed_parts(&self) -> Result<Vec<PlacedPart>, JsValue> {
        let mut placed = Vec::new();
        let mut stack: Vec<(&PlacementRecord, Vec<_>, api::Location)> = self
            .0
            .layout
            .roots
            .iter()
            .rev()
            .map(|row| (row, Vec::new(), api::Location::IDENTITY))
            .collect();
        while let Some((row, mut path, parent)) = stack.pop() {
            path.push(row.occurrence_id);
            let local = row.location.to_kernel().map_err(|error| {
                crate::__js::error(api::ModelError::new(
                    api::ErrorKind::InvalidArgument,
                    "iter_placed_parts",
                    error.to_string(),
                ))
            })?;
            let local = api::Location::from_pose(*local.raw()).map_err(crate::__js::error)?;
            let location = (parent * local).map_err(crate::__js::error)?;
            match row.target {
                Definition::Assembly(index) => {
                    stack.extend(
                        self.0.layout.assemblies[index]
                            .children
                            .iter()
                            .rev()
                            .map(|child| (child, path.clone(), location)),
                    );
                }
                Definition::Part(index) => placed.push(self.placed(
                    index,
                    location,
                    row.bodies.as_deref(),
                    api::OccurrenceRef {
                        root: self.0.layout.occurrence_id,
                        path,
                    },
                )?),
            }
        }
        Ok(placed)
    }

    /// One report per placement in `iter_placed_parts` order. Only placed bodies contribute
    /// candidates or mating evidence. Each report gives its occurrence and the possible threads
    /// in the definition's coordinates.
    pub fn possible_threads(&self) -> Result<Vec<PlacedThreadReport>, JsValue> {
        let placed = self.iter_placed_parts()?;
        let parts = placed
            .iter()
            .map(|p| (p.part.as_ref(), p.location, p.bodies.as_deref()))
            .collect::<Vec<_>>();
        let found = api::possible_threads_placed(&parts).map_err(crate::__js::error)?;
        Ok(found
            .into_iter()
            .zip(placed)
            .map(|(threads, item)| PlacedThreadReport {
                reference: item.reference,
                threads,
            })
            .collect())
    }

    /// Resolves an occurrence against this assembly.
    pub fn resolve_occurrence(
        &self,
        #[wasm_bindgen(unchecked_param_type = "OccurrenceRef")] reference: &JsValue,
    ) -> Result<PlacedPart, JsValue> {
        let reference = read_occurrence_ref(reference)?;
        let (definition, location, chosen) = self
            .0
            .resolve_occurrence(&reference)
            .map_err(crate::__js::error)?;
        self.placed(definition, location, chosen, reference)
    }

    /// Selects an authored subassembly as the root, using its path of child indices.
    pub fn subassembly_at(&self, path: &[u32]) -> Result<Assembly, JsValue> {
        let fail = || {
            crate::__js::error(api::ModelError::new(
                api::ErrorKind::InvalidArgument,
                "subassembly_at",
                "path does not select an assembly",
            ))
        };
        let mut layout = self.0.layout.clone();
        for &index in path {
            let row = layout.roots.get(index as usize).ok_or_else(fail)?;
            let Definition::Assembly(index) = row.target else {
                return Err(fail());
            };
            let root = &layout.assemblies[index];
            layout.roots = root.children.clone();
            layout.name = root.name.clone();
            layout.occurrence_id = root.occurrence_id;
        }
        Ok(Assembly(api::AssemblyModel {
            parts: self.0.parts.clone(),
            layout,
        }))
    }
}

impl Assembly {
    fn placed(
        &self,
        definition: usize,
        location: api::Location,
        chosen: Option<&[golf::transfer::ChosenBody]>,
        reference: api::OccurrenceRef,
    ) -> Result<PlacedPart, JsValue> {
        let part = &self.0.parts[definition];
        let bodies = chosen
            .map(|chosen| {
                chosen
                    .iter()
                    .map(|&body| api::Body::from_chosen_in(body, part))
                    .collect::<api::Result<Vec<_>>>()
            })
            .transpose()
            .map_err(crate::__js::error)?;
        Ok(PlacedPart {
            part: part.clone(),
            definition,
            location,
            bodies,
            reference,
        })
    }
}

#[wasm_bindgen]
impl PlacedPart {
    /// The index of the definition in this assembly.
    pub fn definition_index(&self) -> usize {
        self.definition
    }

    /// The part definition in its own coordinates.
    pub fn part(&self) -> js::Part {
        self.part.snapshot().into()
    }

    /// The transform from the part definition's coordinates to the assembly's coordinates.
    pub fn location(&self) -> js::Location {
        self.location.into()
    }

    /// The selected bodies, or undefined where the placement uses the part's product.
    pub fn bodies(&self) -> Option<Vec<js::Body>> {
        self.bodies
            .as_ref()
            .map(|bodies| bodies.iter().copied().map(Into::into).collect())
    }

    /// The assembly root and durable placement path.
    #[wasm_bindgen(unchecked_return_type = "OccurrenceRef")]
    pub fn occurrence_ref(&self) -> JsValue {
        occurrence_ref(&self.reference)
    }
}

#[wasm_bindgen]
impl TransferImport {
    /// Returns the literal IDs and handles of all corresponding records, including one-to-many rows.
    #[wasm_bindgen(unchecked_return_type = "TransferEntity[]")]
    pub fn entity_rows(&self, part: usize) -> Result<Array, JsValue> {
        Ok(self
            .0
            .entity_rows(part)
            .map_err(crate::__js::error)?
            .iter()
            .map(|row| {
                let value = Object::new();
                let _ = Reflect::set(&value, &"file_id".into(), &row.file_id.clone().into());
                let _ = Reflect::set(&value, &"entity".into(), &crate::__js::entity(row.entity));
                JsValue::from(value)
            })
            .collect())
    }
}

/// Imports STEP or STL into a view without flattening shared definitions.
#[wasm_bindgen(skip_typescript, js_name = __hostImportView)]
pub fn import_view(
    bytes: &[u8],
    stl_name: Option<String>,
    chord: f64,
    angle: f64,
) -> Result<Vec<u8>, JsValue> {
    api::import_view(bytes, stl_name.as_deref(), chord, angle).map_err(crate::__js::error)
}
