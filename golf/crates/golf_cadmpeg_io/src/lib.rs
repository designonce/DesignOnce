/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reads any CAD file cadmpeg decodes into a golf assembly, building each B-rep body as a part from
//! cadmpeg's records. The cosmetic threads and threaded holes of the file's features become thread
//! notes, or face notes where the feature gives no pitch or designation golf reads.

mod part;
mod threads;

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use cadmpeg_core::CodecError;
use cadmpeg_core::decode::Companion;
use cadmpeg_core::decode::Companions;
use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::decode::View;
pub use cadmpeg_ir::CadIr;
use cadmpeg_ir::codec::DecodeFailure;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::products::ProductDefinition;
pub use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::topology::Body as IrBody;
use cadmpeg_ir::transform::Transform;
use cadmpeg_registry::DETECTION_PREFIX_LEN;
use cadmpeg_registry::InputCatalog;
use cadmpeg_registry::ResolveSourceError;
use cadmpeg_registry::ResolvedSource;
use golf_core::part::Assembly;
use golf_core::part::AssemblyError;
use golf_core::part::NodeKey;
use golf_core::part::PartKey;
use golf_core::part::PlacedBody;
use golf_core::part::Placement;
use golf_spaces::Matrix3;
use golf_spaces::Vector3;
use golf_step_io::ProductOccurrence;
use golf_step_io::ReadNames;
use golf_step_io::ReadReport;
use golf_step_io::StepRead;
pub use part::BodyPart;
pub use part::LeftOut;
pub use part::Records;

/// Deepest nesting of occurrences followed, so that a cycle of definitions ends.
const MAX_DEPTH: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("opening {path}: {source}")]
    Open {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error("detecting the format: {0}")]
    Resolve(#[from] ResolveSourceError),
    #[error("cadmpeg does not recognise {0}")]
    Unrecognised(PathBuf),
    #[error("decoding: {0}")]
    Decode(#[from] DecodeFailure),
    #[error(transparent)]
    Assembly(#[from] AssemblyError),
}

/// A file read into an assembly.
#[derive(Clone, Debug)]
pub struct CadRead {
    /// The assembly, as golf's STEP reader gives one, with no STEP warnings or names.
    pub step: StepRead,
    /// The format cadmpeg read.
    pub format: String,
    /// The faces and bodies of the file left out of the parts.
    pub left_out: Vec<LeftOut>,
    /// What cadmpeg lost decoding, the bodies and occurrences that could not be placed, and the
    /// threads that could not be recorded.
    pub warnings: Vec<String>,
}

/// Decodes the file at `path` with cadmpeg, with its features, reading the files an assembly names
/// beside it.
pub fn decode(path: &Path) -> Result<(CadIr, DecodeReport), ReadError> {
    let catalog = InputCatalog::with_builtins();
    let options = DecodeOptions {
        depth: DecodeDepth::Full,
        ..DecodeOptions::default()
    };
    let companions = Beside::new(path);
    let arena = DecodeArena::new();
    let ctx =
        DecodeContext::new(&arena, &options.policy, options.depth).with_companions(&companions);
    let mut file = File::open(path).map_err(|source| ReadError::Open {
        path: path.to_owned(),
        source,
    })?;
    let mut prefix =
        cadmpeg_container::compound::read_detection_prefix(&ctx, &mut file, DETECTION_PREFIX_LEN)?;
    let resolved =
        catalog.resolve_seekable_source(&ctx, View::over_retained(&prefix), &mut file, None)?;
    let ResolvedSource::Native { codec, .. } = resolved else {
        return Err(ReadError::Unrecognised(path.to_owned()));
    };
    ctx.complete_input(&mut file, &mut prefix)?;
    let result =
        codec.decode_with_context(&ctx, View::over_retained(&prefix), &Strictness::default());
    ctx.finish_session()?;
    let (ir, report, _) = result?.into_parts();
    Ok((ir, report))
}

/// Decodes the file at `path` with cadmpeg and builds its placed bodies as an assembly.
pub fn read_path(path: &Path) -> Result<CadRead, ReadError> {
    let (ir, report) = decode(path)?;
    let mut read = assembly(&ir)?;
    read.format = report.format().to_string();
    read.warnings.splice(
        0..0,
        report
            .losses
            .iter()
            .map(|l| format!("cadmpeg {:?} {}: {}", l.severity, l.code, l.message)),
    );
    Ok(read)
}

/// The assembly of a decoded document: each definition no occurrence places, and the definitions
/// placed in it by its visible, unsuppressed occurrences, in turn. A document with no product
/// structure gives each body where it is.
pub fn assembly(ir: &CadIr) -> Result<CadRead, ReadError> {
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
    Ok(CadRead {
        step: StepRead {
            names: ReadNames::default(),
            products: walk.products,
            assembly: walk.assembly,
            warnings: Vec::new(),
            report: walk.report,
        },
        format: String::new(),
        left_out: walk.left_out,
        warnings: walk.warnings,
    })
}

struct Walk<'ir> {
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
    fn definition(
        &mut self,
        parent: NodeKey,
        (definition, d): (u64, &'ir ProductDefinition),
        instance_name: Option<&str>,
        placement: Placement,
        depth: usize,
    ) -> Result<(), ReadError> {
        if depth > MAX_DEPTH {
            self.warnings.push(format!(
                "{}: nested deeper than {MAX_DEPTH} occurrences",
                d.id.as_str()
            ));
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
            if let Some(&body) = self.bodies.get(id.as_str())
                && let Some(item) = self.body(node, body)?
            {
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
        for id in &d.occurrences {
            let Some(&o) = self.occurrences.get(id.as_str()) else {
                continue;
            };
            if o.suppressed == Some(true) || o.visible == Some(false) {
                continue;
            }
            let Some(&prototype) = self.definitions.get(o.prototype.as_str()) else {
                continue;
            };
            let Some(placement) = placement_of(o.transform) else {
                self.warnings.push(format!(
                    "{}: its placement scales or mirrors, so it is left out",
                    o.id.as_str()
                ));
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
        let Some(placement) = placement_of(body.transform) else {
            self.warnings.push(format!(
                "{}: its placement scales or mirrors, so it is left out",
                body.id.as_str()
            ));
            return Ok(None);
        };
        let key = match self.parts.get(body.id.as_str()) {
            Some(&key) => key,
            None => {
                let built = self.records.body(body);
                self.report.faces += built.faces.len();
                self.report.faces_skipped += built.left_out.len();
                self.left_out.extend(built.left_out);
                let key = built
                    .part
                    .map(|mut part| {
                        let warnings =
                            self.threads
                                .place(&mut part, &built.faces, body.transform.as_ref());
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
    let rows = transform.rows();
    let columns = [0, 1, 2].map(|j| Vector3::new(rows[0][j], rows[1][j], rows[2][j]));
    let rotation = Matrix3::from_cols(columns[0], columns[1], columns[2]);
    if !affine.is_rigid() || rotation.determinant() <= 0. {
        return None;
    }
    Placement::from_parts(
        Vector3::new(rows[0][3], rows[1][3], rows[2][3]),
        golf_spaces::Rotation3::from_mat3(&rotation),
    )
    .ok()
}

/// The files an assembly names, read beside the file opened.
#[derive(Debug)]
struct Beside {
    input: PathBuf,
}

impl Beside {
    fn new(input: &Path) -> Self {
        Self {
            input: input.canonicalize().unwrap_or_else(|_| input.to_owned()),
        }
    }

    fn resolve(&self, anchor: Option<&str>, path: &str) -> Result<PathBuf, String> {
        let anchor = anchor.map_or(self.input.as_path(), Path::new);
        let joined = anchor.parent().unwrap_or(Path::new("")).join(path);
        joined
            .canonicalize()
            .map_err(|e| format!("{}: {e}", joined.display()))
    }
}

impl Companions for Beside {
    fn locate(&self, anchor: Option<&str>, path: &str) -> Result<String, String> {
        Ok(self.resolve(anchor, path)?.to_string_lossy().into_owned())
    }

    fn open(&self, anchor: Option<&str>, path: &str, max_bytes: u64) -> Result<Companion, String> {
        let resolved = self.resolve(anchor, path)?;
        let failed = |e: std::io::Error| format!("{}: {e}", resolved.display());
        let mut bytes = Vec::new();
        File::open(&resolved)
            .map_err(failed)?
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        if u64::try_from(bytes.len()).map_or(true, |n| n > max_bytes) {
            return Err(format!(
                "{} is longer than the {max_bytes} bytes left to read",
                resolved.display()
            ));
        }
        Ok(Companion {
            id: resolved.to_string_lossy().into_owned(),
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_named_occurrences_keep_the_prototype_and_its_body_items() {
        use cadmpeg_ir::products::Storage;
        let mut cube = cadmpeg_ir::examples::unit_cube().expect("example");
        let mut wheel = ProductDefinition::new(
            "test:model:product-definition#wheel"
                .try_into()
                .expect("wheel ID"),
            Storage::Embedded,
        );
        wheel.bodies.push(cube.geometry.bodies[0].id.clone());
        let mut frame = ProductDefinition::new(
            "test:model:product-definition#frame"
                .try_into()
                .expect("frame ID"),
            Storage::Embedded,
        );
        let mut placements = Vec::new();
        for label in ["left", "right"] {
            let id = format!("test:model:occurrence#{label}");
            let mut use_ = Occurrence::new(
                id.as_str().try_into().expect("instance ID"),
                wheel.id.clone(),
                None,
            );
            use_.name = Some(label.into());
            frame.occurrences.push(use_.id.clone());
            placements.push(use_);
        }
        cube.model.product_definitions = vec![wheel, frame];
        cube.model.occurrences = placements;
        let read = assembly(&cube).expect("assembly");
        let occurrences: HashMap<_, _> = read
            .step
            .products
            .values()
            .filter_map(|p| Some((p.instance_name.as_deref()?, p)))
            .collect();
        let left = occurrences["left"];
        let right = occurrences["right"];
        assert_eq!(left.definition, right.definition);
        assert_eq!(left.items.len(), 1);
        assert_eq!(left.items, right.items);
        assert_eq!(read.step.assembly.body_instances().len(), 2);
    }

    #[test]
    fn the_unit_cube_is_one_solid_of_six_faces() {
        let cube = cadmpeg_ir::examples::unit_cube().expect("cadmpeg's example cube is valid");
        let read = assembly(&cube).expect("the cube's assembly is valid");
        assert_eq!(read.left_out, Vec::new());
        assert_eq!(read.warnings, Vec::<String>::new());
        assert_eq!(read.step.report.faces, 6);
        let instances = read.step.assembly.body_instances();
        assert_eq!(instances.len(), 1);
        let leaf = read
            .step
            .assembly
            .placed_body(instances[0].key)
            .expect("the instance is placed");
        let part = read
            .step
            .assembly
            .part(leaf.part)
            .expect("the leaf's part is stored");
        assert_eq!(part.faces().count(), 6);
        assert_eq!(part.edges().count(), 12);
        assert_eq!(part.vertices().count(), 8);
    }
}
