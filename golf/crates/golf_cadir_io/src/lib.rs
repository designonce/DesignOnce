/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Import the current boundary representation of a self-contained CADIR v11 document.

mod part;
mod threads;
mod validate;
mod wire;

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::AssemblyError;
use golf_core::part::NodeKey;
use golf_core::part::PartKey;
use golf_core::part::PlacedBody;
use golf_core::part::Placement;
use golf_spaces::Coords;
use golf_spaces::Matrix3;
use golf_spaces::Vector3;
use golf_step_io::ProductOccurrence;
use golf_step_io::ReadNames;
use golf_step_io::ReadReport;
use golf_step_io::StepRead;
use part::LeftOut;
use part::Records;

use crate::wire::*;
/// Deepest nesting of occurrences followed, so that a cycle of definitions ends.
const MAX_DEPTH: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("opening {path}: {source}")]
    Open {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid CADIR JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid CADIR: {0}")]
    Invalid(String),
    #[error("CADIR input exceeds the 256 MiB limit")]
    TooLarge,
    #[error(transparent)]
    Assembly(#[from] AssemblyError),
}

/// A file read into an assembly.
#[derive(Clone, Debug)]
pub struct CadRead {
    /// The assembly, as golf's STEP reader gives one, with no STEP warnings or names.
    pub step: StepRead,
    /// Whether any visible geometry or placements were omitted.
    pub incomplete: bool,
    /// Geometry omissions and annotations that could not be placed.
    pub warnings: Vec<String>,
}

/// Maximum JSON size. File reads stop at one byte beyond this limit.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

/// Read one artifact without consulting neighbouring files.
pub fn read_path(path: &Path) -> Result<CadRead, ReadError> {
    let mut data = Vec::new();
    File::open(path)
        .and_then(|file| file.take((MAX_BYTES + 1) as u64).read_to_end(&mut data))
        .map_err(|source| ReadError::Open {
            path: path.to_owned(),
            source,
        })?;
    read(&data)
}

/// Read a CADIR v11 document in canonical units.
pub fn read(data: &[u8]) -> Result<CadRead, ReadError> {
    if data.len() > MAX_BYTES {
        return Err(ReadError::TooLarge);
    }
    // Older versions can fail on unrelated fields before validation.
    // Only rescan for the version on a failed typed read.
    let ir: CadIr = serde_json::from_slice(data).map_err(|error| {
        #[derive(serde::Deserialize)]
        struct Header {
            ir_version: String,
        }
        if let Ok(header) = serde_json::from_slice::<Header>(data)
            && header.ir_version != "11"
        {
            return ReadError::Invalid(format!("expected version 11, got {}", header.ir_version));
        }
        ReadError::Json(error)
    })?;
    validate::document(&ir).map_err(ReadError::Invalid)?;
    assembly(&ir)
}

/// The assembly of a decoded document: each definition no occurrence places, and the definitions
/// placed in it by its visible, unsuppressed occurrences, in turn. A document with no product
/// structure gives each body where it is.
fn assembly(ir: &CadIr) -> Result<CadRead, ReadError> {
    let placed: HashSet<&str> = ir
        .model
        .occurrences
        .iter()
        .map(|o| o.prototype.as_str())
        .collect();
    let records = Records::new(ir);
    let mut walk = Walk {
        threads: threads::Threads::new(ir, records.tolerance()),
        records,
        remaining: 100_000,
        definitions: ir
            .model
            .product_definitions
            .iter()
            .zip(0u64..)
            .map(|(d, index)| (d.id.as_str(), (index, d)))
            .collect(),
        occurrences: ir
            .model
            .occurrences
            .iter()
            .map(|o| (o.id.as_str(), o))
            .collect(),
        bodies: ir
            .geometry
            .bodies
            .iter()
            .map(|b| (b.id.as_str(), b))
            .collect(),
        parts: HashMap::new(),
        products: HashMap::new(),
        assembly: Assembly::new(),
        report: ReadReport::default(),
        left_out: Vec::new(),
        warnings: Vec::new(),
    };
    let root = walk.assembly.root_key();
    match ir.model.product_definitions.is_empty() {
        true => ir
            .geometry
            .bodies
            .iter()
            .try_for_each(|body| walk.body(root, body).map(|_| ()))?,
        false => ir
            .model
            .product_definitions
            .iter()
            .zip(0u64..)
            .filter(|(d, _)| !placed.contains(d.id.as_str()))
            .try_for_each(|(d, index)| {
                walk.definition(root, (index, d), None, Placement::identity(), 0)
            })?,
    }
    walk.warnings.extend(walk.threads.unplaced());
    let mut reported = HashSet::new();
    walk.warnings.extend(
        walk.left_out
            .iter()
            .filter(|e| reported.insert((&e.id, &e.why)))
            .map(|e| format!("left out {e}")),
    );
    if walk.report.faces == 0 {
        return Err(ReadError::Invalid(format!(
            "no usable visible solids. {}",
            walk.left_out
                .first()
                .map(ToString::to_string)
                .unwrap_or_default()
        )));
    }
    Ok(CadRead {
        step: StepRead {
            names: ReadNames::default(),
            products: walk.products,
            assembly: walk.assembly,
            warnings: Vec::new(),
            report: walk.report,
        },
        incomplete: !walk.left_out.is_empty(),
        warnings: walk.warnings,
    })
}

struct Walk<'ir> {
    remaining: usize,
    records: Records<'ir>,
    threads: threads::Threads<'ir>,
    definitions: HashMap<&'ir str, (u64, &'ir ProductDefinition)>,
    products: HashMap<NodeKey, ProductOccurrence>,
    occurrences: HashMap<&'ir str, &'ir Occurrence>,
    bodies: HashMap<&'ir str, &'ir IrBody>,
    /// Each body's part, made once however often it is placed, or `None` where none could be.
    parts: HashMap<&'ir str, Option<PartKey>>,
    assembly: Assembly,
    report: ReadReport,
    left_out: Vec<LeftOut>,
    warnings: Vec<String>,
}

impl<'ir> Walk<'ir> {
    fn charge(&mut self) -> Result<(), ReadError> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| ReadError::Invalid("assembly expansion exceeds 100000 items".into()))?;
        Ok(())
    }

    fn definition(
        &mut self,
        parent: NodeKey,
        (definition, d): (u64, &'ir ProductDefinition),
        instance_name: Option<&str>,
        placement: Placement,
        depth: usize,
    ) -> Result<(), ReadError> {
        self.charge()?;
        if depth > MAX_DEPTH {
            return Err(ReadError::Invalid(format!(
                "{}: assembly exceeds {MAX_DEPTH} levels",
                d.id
            )));
        }
        if d.bodies.is_empty() && d.occurrences.is_empty() {
            if d.storage
                .as_ref()
                .is_some_and(|s| matches!(s.kind.as_str(), "file" | "embedded"))
            {
                return Ok(());
            }
            self.left_out.push(LeftOut {
                id: d.id.clone(),
                why: "empty product or missing external geometry".into(),
            });
            return Ok(());
        }
        let name = d
            .label
            .as_deref()
            .or(d.source_name.as_deref())
            .unwrap_or(d.id.as_str());
        let node = self
            .assembly
            .add_node(parent, name.to_owned(), placement, None)?;
        let mut items = Vec::new();
        for id in &d.bodies {
            let Some(&body) = self.bodies.get(id.as_str()) else {
                self.charge()?;
                self.left_out.push(LeftOut {
                    id: id.clone(),
                    why: format!("missing body of {}", d.id),
                });
                continue;
            };
            if let Some(item) = self.body(node, body)? {
                items.push(item);
            }
        }
        self.products.insert(
            node,
            ProductOccurrence {
                definition,
                name: name.to_owned(),
                instance_name: instance_name.map(str::to_owned),
                colour: None,
                items,
            },
        );
        let changed = d
            .instance_bodies
            .iter()
            .filter_map(|entry| match &entry.occurrence.first()?.occurrence {
                StepRef::Occurrence(id) => Some(id.as_str()),
                StepRef::Native(_) => None,
            })
            .collect::<HashSet<_>>();
        for id in &d.occurrences {
            self.charge()?;
            let Some(&o) = self.occurrences.get(id.as_str()) else {
                self.left_out.push(LeftOut {
                    id: id.clone(),
                    why: format!("missing occurrence of {}", d.id),
                });
                continue;
            };
            if o.suppressed == Some(true) || o.visible == Some(false) {
                continue;
            }
            if !o.overrides.is_empty() || changed.contains(id.as_str()) {
                self.left_out.push(LeftOut {
                    id: id.clone(),
                    why: "instance-specific geometry or overrides".into(),
                });
                continue;
            }
            let Some(&prototype) = self.definitions.get(o.prototype.as_str()) else {
                self.left_out.push(LeftOut {
                    id: id.clone(),
                    why: format!("unknown prototype {}", o.prototype),
                });
                continue;
            };
            let Some(placement) = placement_of(o.transform) else {
                self.left_out.push(LeftOut {
                    id: id.clone(),
                    why: "placement scales or mirrors".into(),
                });
                continue;
            };
            self.definition(node, prototype, o.name.as_deref(), placement, depth + 1)?;
        }
        Ok(())
    }

    fn body(
        &mut self,
        parent: NodeKey,
        body: &'ir IrBody,
    ) -> Result<Option<(PartKey, Placement)>, ReadError> {
        self.charge()?;
        if body.visible == Some(false) {
            return Ok(None);
        }
        let Some(placement) = placement_of(body.transform) else {
            self.left_out.push(LeftOut {
                id: body.id.clone(),
                why: "placement scales or mirrors".into(),
            });
            return Ok(None);
        };
        let key = match self.parts.get(body.id.as_str()) {
            Some(&key) => key,
            None => {
                let built = self.records.body(body);
                self.report.faces += built.faces.len();
                if built.part.is_none() {
                    self.report.faces_skipped += self.records.face_count(body);
                }
                self.left_out.extend(built.left_out);
                let key = built
                    .part
                    .map(|mut part| {
                        self.report.edges += part.edges().count();
                        let warnings = self.threads.place(&mut part, &built.faces, body);
                        self.warnings.extend(warnings);
                        self.assembly.store_part(Arc::new(part))
                    })
                    .transpose()?;
                self.parts.insert(body.id.as_str(), key);
                key
            }
        };
        let Some(key) = key else {
            return Ok(None);
        };
        let part = self
            .assembly
            .part(key)
            .ok_or(AssemblyError::Part(key))?
            .clone();
        let name = body.name.clone().unwrap_or_default();
        for owner in part.owners() {
            self.assembly.place_body(
                parent,
                PlacedBody {
                    part: key,
                    owner,
                    name: name.clone(),
                    colour: None,
                    placement,
                },
            )?;
        }
        Ok(Some((key, placement)))
    }
}

/// `transform` as a placement, or `None` where it scales or mirrors.
fn placement_of(transform: Option<Transform>) -> Option<Placement> {
    let Some(transform) = transform else {
        return Some(Placement::identity());
    };
    let affine = part::Affine::new(&transform);
    let rows = transform;
    let columns = [0, 1, 2].map(|j| Vector3::new(rows[0][j], rows[1][j], rows[2][j]));
    if !affine.is_rigid() {
        return None;
    }
    // Remove decimal rounding before constructing a unit rotation.
    let x = columns[0].try_normalize_over(0.)?;
    let z = x.cross(columns[1]).try_normalize_over(0.)?;
    let rotation = Matrix3::from_cols(x, z.cross(x), z);
    Placement::from_parts(
        Vector3::new(rows[0][3], rows[1][3], rows[2][3]),
        golf_spaces::Rotation3::from_mat3(&rotation),
    )
    .ok()
}
