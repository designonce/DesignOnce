/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::Colour;
use golf_core::part::Part;
use golf_core::part::PartKey;
use golf_core::part::ShellKind;
use golf_spaces::Rigid;
use golf_step::Entity;
use golf_step::Id;
use golf_step::StepData;
use rayon::prelude::*;

use crate::error::At;
use crate::error::InstanceKind;
use crate::error::Problem;
use crate::error::Read;
use crate::error::ReadError;
use crate::error::ReadWarning;
use crate::error::problem;
use crate::error::unsupported;
use crate::geometry::Geometry;
use crate::shape::BodyBuilder;
use crate::structure::Structure;
use crate::structure::structure;
use crate::style::colors;
use crate::units::Units;
use crate::units::representation_uncertainty;
use crate::units::representation_units;

/// How deep product structure may nest before it is taken to be a cycle.
const MAX_DEPTH: usize = 64;

/// How to read a file, and the limits that stop a file with absurd sizes from taking hours.
#[derive(Clone, Copy, Debug)]
pub struct ReadOptions {
    /// The tolerance of a representation that gives no uncertainty, in millimetres. It is raised
    /// to [`BASE_TOLERANCE`](golf_core::part::BASE_TOLERANCE) and lowered to [`MAX_TOLERANCE`],
    /// as a stated uncertainty is. Where `None` or NaN, it is a billionth of the diagonal of the
    /// box around the file's `CARTESIAN_POINT`s, and at least `BASE_TOLERANCE`.
    pub default_tolerance: Option<f64>,
    /// The largest length, radius or coordinate read, in millimetres after the file's units are
    /// applied; [`MAX_LENGTH`] by default. Geometry with a larger one is left out with a
    /// [`Problem::TooLarge`](crate::Problem::TooLarge) warning naming its instance. Points past
    /// it are also left out of the box that gives the default tolerance.
    pub max_length: f64,
    /// The most parts of a surface one search for a nearest point examines, when edges are
    /// measured against their faces and when thin faces are collapsed;
    /// [`SEARCH_LIMIT`](golf_core::geometry::SEARCH_LIMIT) by default. A solid whose search needs
    /// more is left out with a
    /// [`ProjectError::SearchLimit`](golf_core::geometry::ProjectError::SearchLimit) warning.
    pub search_limit: usize,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            default_tolerance: None,
            max_length: MAX_LENGTH,
            search_limit: golf_core::geometry::SEARCH_LIMIT,
        }
    }
}

/// The largest length, radius or coordinate a file is read with by default, in millimetres: 10
/// km. Real parts are far smaller, while a file with a radius of billions of millimetres can take
/// hours to read.
pub const MAX_LENGTH: f64 = 1e7;

/// The share of the size of a file's points taken as the tolerance of a representation that
/// gives none: a millionth of a millimetre for a part a metre across.
const DEFAULT_SHARE: f64 = 1e-9;

/// The largest tolerance a representation's uncertainty or
/// [`ReadOptions::default_tolerance`] gives a part, in millimetres.
pub const MAX_TOLERANCE: f64 = 1e-3;

/// The tolerance a part's records are made at where the file's is larger, in millimetres; each is
/// raised from it by what is measured or moved.
pub const PRECISE_TOLERANCE: f64 = 1e-6;

/// The tolerance of a representation whose lengths are `length` millimetres that gives none:
/// [`DEFAULT_SHARE`] of the diagonal of the box round the file's `CARTESIAN_POINT`s, and at least
/// the base tolerance. A point with a coordinate past `max_length` millimetres is passed over.
fn default_tolerance(data: &StepData, length: f64, max_length: f64) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for entity in data.all("CARTESIAN_POINT") {
        let Some(xyz) = entity.simple().and_then(|r| r.reals(1).ok()) else {
            continue;
        };
        if !xyz
            .iter()
            .take(3)
            .all(|&x| (x * length).abs() <= max_length)
        {
            continue;
        }
        for (k, &x) in xyz.iter().take(3).enumerate() {
            lo[k] = lo[k].min(x);
            hi[k] = hi[k].max(x);
        }
    }
    let d = (0..3)
        .map(|k| (hi[k] - lo[k]).max(0.))
        .map(|d| if d.is_finite() { d * d } else { 0. })
        .sum::<f64>();
    (DEFAULT_SHARE * d.sqrt() * length).max(golf_core::part::BASE_TOLERANCE)
}

/// What reading did, over every part. Counts are of records; gaps and widths are in millimetres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadReport {
    /// Faces read.
    pub faces: usize,
    /// Faces left out, each with a warning.
    pub faces_skipped: usize,
    /// Warnings for validated cavity orientation repairs that lost no geometry.
    pub voids_reversed: usize,
    /// Edges read.
    pub edges: usize,
    /// NURBS edges found to be lines, circular arcs, elliptical arcs or helices.
    pub recognised: usize,
    /// Faces on NURBS surfaces, or surfaces swept or revolved, found to be planes, cylinders,
    /// cones, spheres, tori or surfaces of revolution.
    pub surfaces_recognised: usize,
    /// Edges whose curve ends further from their vertices than their tolerance, which take the gap
    /// as their tolerance.
    pub tolerances_raised: usize,
    /// The largest such gap, in millimetres.
    pub largest_gap: f64,
    /// Edges found further from a face they bound than their tolerance, at samples along them,
    /// which take the furthest found as their tolerance.
    pub tolerances_raised_to_faces: usize,
    /// The furthest any such edge was found from its face, in millimetres.
    pub largest_face_gap: f64,
    /// The furthest any NURBS curve or surface recognised as a simpler one was found from it, in
    /// millimetres.
    pub largest_recognised: f64,
    /// Parts whose representation gives an uncertainty above [`MAX_TOLERANCE`], which are read
    /// at [`MAX_TOLERANCE`].
    pub tolerances_capped: usize,
    /// The largest uncertainty any part's representation gives, in millimetres.
    pub largest_stated_tolerance: f64,
    /// Edges whose vertices are no further apart than their part's tolerance, which are read with
    /// their vertices and faces at a tenth of that distance where that is less than they are made
    /// at; a strip's edges count as the strip.
    pub edges_lowered: usize,
    /// Faces no wider than their representation's uncertainty, collapsed to one of their sides,
    /// each with a warning.
    pub slivers_collapsed: usize,
    /// The widest such face, in millimetres.
    pub widest_sliver: f64,
    /// Faces no wider than their representation's uncertainty that are kept, as collapsing them
    /// would not join the faces beside them within it, each with a warning.
    pub slivers_kept: usize,
}

impl ReadReport {
    fn add(&mut self, other: &ReadReport) {
        self.faces += other.faces;
        self.faces_skipped += other.faces_skipped;
        self.voids_reversed += other.voids_reversed;
        self.edges += other.edges;
        self.recognised += other.recognised;
        self.surfaces_recognised += other.surfaces_recognised;
        self.tolerances_raised += other.tolerances_raised;
        self.largest_gap = self.largest_gap.max(other.largest_gap);
        self.tolerances_raised_to_faces += other.tolerances_raised_to_faces;
        self.largest_face_gap = self.largest_face_gap.max(other.largest_face_gap);
        self.largest_recognised = self.largest_recognised.max(other.largest_recognised);
        self.tolerances_capped += other.tolerances_capped;
        self.largest_stated_tolerance = self
            .largest_stated_tolerance
            .max(other.largest_stated_tolerance);
        self.edges_lowered += other.edges_lowered;
        self.slivers_collapsed += other.slivers_collapsed;
        self.widest_sliver = self.widest_sliver.max(other.widest_sliver);
        self.slivers_kept += other.slivers_kept;
    }
}

/// A file's contents: its product structure as an assembly of entries, each a part at level 0, and
/// everything that was left out.
#[derive(Clone, Debug)]
pub struct StepRead {
    /// The product each assembly node was made for, by the node's key.
    pub products: HashMap<golf_core::part::NodeKey, ProductOccurrence>,
    /// Where each name in [`assembly`](Self::assembly) came from.
    pub names: ReadNames,
    /// The parts and their placements, with a node for each product occurrence.
    pub assembly: Assembly,
    /// Everything left out or read less accurately, with the parser's skipped instances first.
    pub warnings: Vec<ReadWarning>,
    /// What reading did, over every part.
    pub report: ReadReport,
}

/// One placed occurrence of a STEP product, as an assembly node.
#[derive(Clone, Debug)]
pub struct ProductOccurrence {
    /// The id of the product's `PRODUCT_DEFINITION`.
    pub definition: u64,
    /// The product's name.
    pub name: String,
    /// The name its component usage gives this occurrence, where it gives one that is not empty.
    pub instance_name: Option<String>,
    /// The colour the file gives this occurrence's usage, if any.
    pub colour: Option<Colour>,
    /// Each representation item with its placement in the product definition.
    pub items: Vec<(PartKey, golf_core::part::Placement)>,
}

/// Where the reader found a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameSource {
    /// The file names this item itself: its product, its component usage or its solid.
    Explicit,
    /// The file names the product that holds the item, and the item takes that name.
    Inherited,
    /// The file gives no name, so the reader made one, such as `body`, or left it empty.
    Generated,
}

/// Where each name in a [`StepRead`]'s assembly came from.
#[derive(Clone, Debug, Default)]
pub struct ReadNames {
    /// Each part in the assembly, with where its name came from.
    pub definitions: Vec<(golf_core::part::PartKey, NameSource)>,
    /// Each node and placed body, by its path of child indices from the root (empty for the root),
    /// in depth-first order, with where its name came from.
    pub nodes: Vec<(Vec<usize>, NameSource)>,
}

/// Reads a STEP file into an assembly of parts, each a solid or surface model of the file.
///
/// # Errors
///
/// - [`ReadError::Parse`] when the text is not a STEP physical file.
/// - [`ReadError::Assembly`] when the product structure can't be built.
pub fn read(bytes: &[u8], options: &ReadOptions) -> Result<StepRead, ReadError> {
    let data = StepData::parse(bytes)?;
    read_data(&data, options)
}

/// Reads parsed STEP data into an assembly, as [`read`] does. The data's
/// [`issues`](golf_step::StepData::issues) become [`Problem::Parse`] warnings.
///
/// # Errors
///
/// [`ReadError::Assembly`] when the product structure can't be built.
pub fn read_data(data: &StepData, options: &ReadOptions) -> Result<StepRead, ReadError> {
    let structure = structure(data).map_err(golf_core::part::AssemblyError::from)?;
    // Every solid the products hold, or every solid where there are no products, read in
    // parallel.
    let mut solids = structure
        .products
        .values()
        .flat_map(|p| p.solids.iter().map(|&(solid, rep, _)| (solid, Some(rep))))
        .chain(
            structure
                .orphans
                .iter()
                .map(|&(solid, rep, _)| (solid, rep)),
        )
        .collect::<Vec<_>>();
    solids.sort();
    solids.dedup_by_key(|(solid, _)| *solid);
    let colors = colors(data);
    let defaults = solids
        .iter()
        .map(|&(_, rep)| rep.map_or_else(Units::default, |rep| representation_units(data, rep)))
        .map(|units| units.length.to_bits())
        .collect::<HashSet<_>>()
        .into_iter()
        .map(|bits| {
            let tolerance = default_tolerance(data, f64::from_bits(bits), options.max_length);
            (bits, tolerance)
        })
        .collect::<HashMap<_, _>>();
    let (threads, texts, thread_warnings) = crate::threads::sources(data, options.max_length);
    let notes = crate::notes::FileNotes::new(data, threads, texts);
    let loaded: HashMap<Id, Loaded> = solids
        .par_iter()
        .map(|&(solid, rep)| {
            (
                solid,
                load_part(data, &colors, options, &defaults, &notes, solid, rep),
            )
        })
        .collect();
    let placed = loaded
        .values()
        .flat_map(|loaded| &loaded.threads)
        .copied()
        .collect::<HashSet<_>>();
    let mut reader = Reader {
        data,
        loaded,
        entries: HashMap::new(),
        products: HashMap::new(),
        name_sources: HashMap::new(),
        leaf_origins: HashMap::new(),
        assembly: Assembly::new(),
        warnings: data
            .issues
            .iter()
            .map(|i| ReadWarning {
                id: i.id,
                problem: Problem::Parse {
                    line: i.line,
                    message: i.message.clone(),
                },
            })
            .chain(structure.warnings.iter().cloned())
            .collect(),
        report: ReadReport::default(),
    };
    reader.place_bodies(&structure, &colors)?;
    // Solids of products that were never placed, as components whose placement is missing.
    let mut unplaced = reader.loaded.keys().copied().collect::<Vec<_>>();
    unplaced.sort();
    reader.warnings.extend(
        unplaced
            .into_iter()
            .map(|solid| problem(solid, Problem::NotPlaced)),
    );
    reader.warnings.extend(thread_warnings);
    reader.warnings.extend(
        notes
            .threads
            .iter()
            .enumerate()
            .filter(|(i, _)| !placed.contains(i))
            .map(|(_, source)| problem(source.id, Problem::ThreadNotPlaced)),
    );
    let mut names = ReadNames {
        definitions: reader
            .assembly
            .parts()
            .map(|(key, _)| (key, reader.name_sources[&key]))
            .collect(),
        nodes: Vec::new(),
    };
    let mut stack = vec![(
        golf_core::part::Child::Node(reader.assembly.root_key()),
        Vec::new(),
    )];
    while let Some((child, path)) = stack.pop() {
        let origin = match child {
            golf_core::part::Child::Node(key) => {
                let node = reader.assembly.assembly_node(key)?;
                for (index, &child) in node.children().iter().enumerate().rev() {
                    let mut path = path.clone();
                    path.push(index);
                    stack.push((child, path));
                }
                if node.name.is_empty() || (path.is_empty() && structure.roots.len() != 1) {
                    NameSource::Generated
                } else {
                    NameSource::Explicit
                }
            }
            golf_core::part::Child::Leaf(key) => reader.leaf_origins[&key],
        };
        names.nodes.push((path, origin));
    }
    Ok(StepRead {
        names,
        assembly: reader.assembly,
        products: reader.products,
        warnings: reader.warnings,
        report: reader.report,
    })
}

struct Reader<'a> {
    products: HashMap<golf_core::part::NodeKey, ProductOccurrence>,
    data: &'a StepData,
    /// Each solid, read before the assembly is built.
    loaded: HashMap<Id, Loaded>,
    /// Each solid placed, as its entry, or `None` if it couldn't be read.
    entries: HashMap<Id, Option<PartKey>>,
    name_sources: HashMap<PartKey, NameSource>,
    leaf_origins: HashMap<golf_core::part::LeafKey, NameSource>,
    assembly: Assembly,
    warnings: Vec<ReadWarning>,
    report: ReadReport,
}

impl Reader<'_> {
    fn place_bodies(
        &mut self,
        structure: &Structure,
        colours: &HashMap<Id, Colour>,
    ) -> Result<(), golf_core::part::AssemblyError> {
        let root = self.assembly.root_key();
        let mut pending = Vec::new();
        let identity = golf_spaces::typed::Isometry::identity();
        for &id in structure.roots.iter().rev() {
            pending.push((root, id, Rigid::IDENTITY, None, 0));
        }
        while let Some((parent, id, placement, usage, depth)) = pending.pop() {
            if depth > MAX_DEPTH {
                self.warnings.push(problem(id, Problem::AssemblyDepth));
                continue;
            }
            let product = &structure.products[&id];
            let single = product.children.is_empty() && product.solids.len() == 1;
            let usage_name = usage
                .and_then(|usage| self.data.get(usage))
                .and_then(|entity| {
                    entity
                        .records
                        .iter()
                        .find_map(|record| record.string(1).ok())
                })
                .filter(|name| !name.is_empty());
            let name = usage_name.unwrap_or(&product.name);
            let colour = usage.and_then(|usage| colours.get(&usage).copied());
            let node_colour = if single { None } else { colour };
            let node =
                if usage.is_none() && structure.roots.len() == 1 && structure.orphans.is_empty() {
                    self.assembly.set_node_metadata(
                        parent,
                        product.name.clone(),
                        golf_core::part::Placement::from_rigid(placement),
                        node_colour,
                    )?;
                    parent
                } else {
                    self.assembly.add_node(
                        parent,
                        if single {
                            product.name.clone()
                        } else {
                            name.to_owned()
                        },
                        golf_core::part::Placement::from_rigid(placement),
                        node_colour,
                    )?
                };
            let mut items = Vec::new();
            for &(solid, _, at) in &product.solids {
                let at = golf_core::part::Placement::from_rigid(at);
                if let Some(key) = self.place_solid(
                    node,
                    solid,
                    at,
                    &product.name,
                    (name, usage_name.is_some() && single),
                    if single { colour } else { None },
                )? {
                    items.push((key, at));
                }
            }
            self.products.insert(
                node,
                ProductOccurrence {
                    definition: id.0,
                    name: product.name.clone(),
                    instance_name: usage_name.map(str::to_owned),
                    colour,
                    items,
                },
            );
            for &(usage, child, placement) in product.children.iter().rev() {
                pending.push((node, child, placement, Some(usage), depth + 1));
            }
        }
        for &(solid, _, at) in &structure.orphans {
            self.place_solid(
                root,
                solid,
                golf_core::part::Placement::from_rigid(at),
                "",
                ("", false),
                None,
            )?;
        }
        if structure.roots.len() > 1 {
            self.assembly
                .set_node_metadata(root, "step".to_owned(), identity, None)?;
        }
        Ok(())
    }

    fn place_solid(
        &mut self,
        parent: golf_core::part::NodeKey,
        solid: Id,
        placement: golf_spaces::typed::Isometry<golf_spaces::Part, golf_spaces::World, 3>,
        definition_name: &str,
        (name, explicit): (&str, bool),
        colour: Option<Colour>,
    ) -> Result<Option<PartKey>, golf_core::part::AssemblyError> {
        let Some(entry_key) = self.entry(solid, definition_name)? else {
            return Ok(None);
        };
        let part = self
            .assembly
            .part(entry_key)
            .ok_or(golf_core::part::AssemblyError::Part(entry_key))?
            .clone();
        let origin = if explicit {
            NameSource::Explicit
        } else if name.is_empty() {
            self.name_sources[&entry_key]
        } else {
            NameSource::Inherited
        };
        let name = if name.is_empty() {
            part.name().unwrap_or("")
        } else {
            name
        }
        .to_owned();
        for owner in part.owners() {
            let key = self.assembly.place_body(
                parent,
                golf_core::part::PlacedBody {
                    part: part.key(),
                    owner,
                    placement,
                    name: name.clone(),
                    colour,
                },
            )?;
            self.leaf_origins.insert(key, origin);
        }
        Ok(Some(entry_key))
    }

    /// The entry for a solid, added on first use.
    fn entry(
        &mut self,
        solid: Id,
        name: &str,
    ) -> Result<Option<PartKey>, golf_core::part::AssemblyError> {
        if let Some(&entry) = self.entries.get(&solid) {
            return Ok(entry);
        }
        // Every solid placed is one of those loaded.
        let Some(loaded) = self.loaded.remove(&solid) else {
            return Ok(None);
        };
        self.warnings.extend(loaded.warnings);
        self.report.add(&loaded.report);
        let added = loaded.part.and_then(|mut part| {
            let (name, origin) = if !name.is_empty() {
                (name.to_string(), NameSource::Inherited)
            } else {
                match self
                    .data
                    .get(solid)
                    .and_then(|e| e.simple().or_else(|| e.record("REPRESENTATION_ITEM")))
                    .and_then(|r| r.string(0).ok().map(str::to_string))
                    .filter(|name| !name.is_empty())
                {
                    Some(name) => (name, NameSource::Explicit),
                    None => ("body".to_string(), NameSource::Generated),
                }
            };
            part.edit(|operation| {
                let mut batch = operation.batch()?;
                batch.set_name(name.clone())?;
                batch.materialize()?;
                Ok::<_, golf_core::part::OperationError>(())
            })
            .at(solid)?;
            Ok((part, origin))
        });
        let entry = match added {
            Ok((part, origin)) => {
                let key = self.assembly.store_part(Arc::new(part))?;
                self.name_sources.insert(key, origin);
                Some(key)
            }
            Err(warning) => {
                self.warnings.push(warning);
                None
            }
        };
        self.entries.insert(solid, entry);
        Ok(entry)
    }
}

/// Splits each sheet whose faces do not all join through edges or vertices they share into one
/// sheet for each set of faces that do.
fn split_sheets(part: &mut Part) -> Result<(), golf_core::part::OperationError> {
    let mut pieces = Vec::new();
    for (key, sheet) in part.sheets() {
        let faces = part.shell(sheet.shell)?.face_keys().collect::<Vec<_>>();
        let joined = part.joined_faces(&faces)?;
        if joined.len() > 1 {
            pieces.push((key, sheet.shell, sheet.colour, joined));
        }
    }
    if pieces.is_empty() {
        return Ok(());
    }
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        for (key, shell, colour, joined) in pieces {
            let sheet = batch.sheet(key)?;
            batch.remove_owner(sheet.into())?;
            let shell = batch.shell(shell)?;
            batch.remove_shell(shell)?;
            for faces in joined {
                let faces = faces
                    .into_iter()
                    .map(|face| batch.face(face))
                    .collect::<Result<Vec<_>, _>>()?;
                let shell = batch.add_shell(faces)?;
                batch.add_sheet(shell, colour)?;
            }
        }
        batch.materialize().map(|_| ())
    })?;
    Ok(())
}

/// A solid read into a part.
struct Loaded {
    /// The part, with its colours and threads, or why it couldn't be read.
    part: Result<Part, ReadWarning>,
    warnings: Vec<ReadWarning>,
    report: ReadReport,
    /// The indices of the threads placed on the part's faces.
    threads: Vec<usize>,
}

/// A solid's shells, given simply or as a complex instance, each with its kind: a solid's outer
/// shell first, then its voids; a surface model's shells are outer.
fn solid_shells(entity: &Entity) -> Read<Vec<(Id, ShellKind)>> {
    let id = entity.id;
    let outer = |shells: Vec<Id>| {
        shells
            .into_iter()
            .map(|s| (s, ShellKind::Outer))
            .collect::<Vec<_>>()
    };
    let with_voids = |outer: Id, voids: Vec<Id>| {
        std::iter::once((outer, ShellKind::Outer))
            .chain(voids.into_iter().map(|s| (s, ShellKind::Void)))
            .collect::<Vec<_>>()
    };
    if let Some(record) = entity.simple() {
        return match record.name.as_str() {
            "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => Ok(outer(vec![record.reference(1).at(id)?])),
            "BREP_WITH_VOIDS" => Ok(with_voids(
                record.reference(1).at(id)?,
                record.references(2).at(id)?,
            )),
            "SHELL_BASED_SURFACE_MODEL" => Ok(outer(record.references(1).at(id)?)),
            other => Err(unsupported(id, InstanceKind::Solid, other.to_string())),
        };
    }
    // A complex instance holds each part's own parameters in that part's record.
    if let Some(record) = entity.record("SHELL_BASED_SURFACE_MODEL") {
        return Ok(outer(record.references(0).at(id)?));
    }
    let Some(record) = entity.record("MANIFOLD_SOLID_BREP") else {
        return Err(unsupported(id, InstanceKind::Solid, entity.name()));
    };
    let voids = match entity.record("BREP_WITH_VOIDS") {
        Some(voids) => voids.references(0).at(id)?,
        None => Vec::new(),
    };
    Ok(with_voids(record.reference(0).at(id)?, voids))
}

fn load_part(
    data: &StepData,
    colors: &HashMap<Id, Colour>,
    options: &ReadOptions,
    defaults: &HashMap<u64, f64>,
    notes: &crate::notes::FileNotes,
    solid: Id,
    rep: Option<Id>,
) -> Loaded {
    let units = rep.map_or_else(Units::default, |rep| representation_units(data, rep));
    let stated = rep.and_then(|rep| representation_uncertainty(data, rep));
    let tolerance = stated
        .or(options.default_tolerance.filter(|t| !t.is_nan()))
        .map(|t| t.clamp(golf_core::part::BASE_TOLERANCE, MAX_TOLERANCE))
        .unwrap_or_else(|| match defaults.get(&units.length.to_bits()) {
            Some(&tolerance) => tolerance,
            None => default_tolerance(data, units.length, options.max_length),
        });
    let geometry = Geometry {
        data,
        units,
        tolerance,
        max_length: options.max_length,
        search_limit: options.search_limit,
    };
    let read =
        |reverse: &HashSet<Id>| read_solid(geometry, colors, stated, solid, notes, rep, reverse);
    let original = read(&HashSet::new());
    let Ok(part) = &original.part else {
        return original;
    };
    if part.shells().count() < 2 || original.report.faces_skipped != 0 {
        return original;
    }
    let Ok(entity) = data.entity(solid) else {
        return original;
    };
    if entity.record("BREP_WITH_VOIDS").is_none() {
        return original;
    }
    let Ok(shells) = solid_shells(entity) else {
        return original;
    };
    // Some writers reverse both the faces and the ORIENTED_CLOSED_SHELL. The builder
    // adds shells in file order. Only use that correspondence for a complete solid.
    if part.bodies().count() != 1 || part.shells().count() != shells.len() {
        return original;
    }
    let reversed: Vec<_> = shells
        .iter()
        .zip(part.shells())
        .filter_map(|(&(id, kind), (key, _))| {
            (kind == ShellKind::Void && matches!(part.shell_faces_out(key), Ok(Some(true))))
                .then_some(id)
        })
        .collect();
    if reversed.is_empty() {
        return original;
    }
    // Rebuild from the same records so loops, coedges and face normals turn together.
    let mut repaired = read(&reversed.iter().copied().collect());
    if repaired.report.faces != original.report.faces
        || repaired.report.faces_skipped != 0
        || !repaired.part.as_ref().is_ok_and(|p| {
            p.bodies().count() == 1 && p.shells().count() == shells.len() && p.validate().is_empty()
        })
    {
        return original;
    }
    repaired.report.voids_reversed = reversed.len();
    repaired.warnings.extend(
        reversed
            .into_iter()
            .map(|id| problem(id, Problem::ReversedVoid)),
    );
    repaired
}

fn read_solid(
    geometry: Geometry<'_>,
    colors: &HashMap<Id, Colour>,
    stated: Option<f64>,
    solid: Id,
    notes: &crate::notes::FileNotes,
    rep: Option<Id>,
    reverse: &HashSet<Id>,
) -> Loaded {
    let data = geometry.data;
    let tolerance = geometry.tolerance;
    let mut warnings = Vec::new();
    let mut report = ReadReport::default();
    let mut placed = Vec::new();
    let part = (|| {
        let entity = data.entity(solid).at(solid)?;
        let shells = solid_shells(entity)?;
        if entity.is("FACETED_BREP")
            && let [(shell, _)] = shells[..]
            && crate::faceted::poly_loops(&geometry, shell)?
        {
            let part = crate::faceted::faceted_body(&geometry, shell, colors)?;
            let colour = [solid, shell].iter().find_map(|id| colors.get(id)).copied();
            let mut operation = golf_core::part::Operation::new(part).at(solid)?;
            let mut batch = operation.batch().at(solid)?;
            batch.set_colour(colour).at(solid)?;
            batch.materialize().at(solid)?;
            return Ok(operation.commit().at(solid)?.0);
        }
        let made = tolerance.clamp(golf_core::part::BASE_TOLERANCE, PRECISE_TOLERANCE);
        let mut operation = golf_core::part::Operation::construction().at(solid)?;
        let batch = operation.batch().at(solid)?;
        let mut builder =
            BodyBuilder::new(batch, geometry, colors, stated.unwrap_or(tolerance), made);
        builder.add_shells(&shells, reverse).at(solid)?;
        let mut color_of = vec![solid];
        color_of.extend(shells.iter().map(|&(s, _)| s));
        let read_faces = std::mem::take(&mut builder.faces);
        let (result, built, built_report) = builder.finish(&color_of);
        warnings.extend(built);
        report = built_report;
        let result = result.at(solid)?;
        let mut faces = read_faces
            .into_iter()
            .map(|(id, face)| Ok((id, result.face(face)?)))
            .collect::<Result<HashMap<_, _>, golf_core::part::OperationError>>()
            .at(solid)?;
        operation.remove_unused().at(solid)?;
        report.edges = operation.part().at(solid)?.edges().count();
        let part = operation.part().at(solid)?;
        let groups = if entity.record("SHELL_BASED_SURFACE_MODEL").is_some()
            || entity.is("SHELL_BASED_SURFACE_MODEL")
        {
            let (closed, open): (Vec<_>, Vec<_>) =
                part.shells().partition(|(_, s)| s.closed_by_face_uses());
            let mut groups = golf_core::geometry::grouped_shells(
                part.view(),
                closed.into_iter().map(|(k, _)| k),
                golf_core::part::BASE_TOLERANCE,
            )
            .map_err(golf_core::part::OperationError::from)
            .at(solid)?;
            groups.extend(open.into_iter().map(|(k, _)| vec![k]));
            groups
        } else {
            vec![part.shells().map(|(k, _)| k).collect()]
        };
        let closed = part
            .shells()
            .filter(|(_, s)| s.closed_by_face_uses())
            .map(|(k, _)| k)
            .collect::<std::collections::BTreeSet<_>>();
        let frames = operation.shell_frames().at(solid)?;
        let mut batch = operation.batch().at(solid)?;
        let frame = |shell| {
            frames
                .get(&shell)
                .copied()
                .ok_or(golf_core::part::OperationError::ForeignFrame)
                .at(solid)
        };
        for group in groups {
            if group.iter().all(|shell| closed.contains(shell))
                && let Some((&outer, voids)) = group.split_first()
            {
                let outer = batch.shell(outer).at(solid)?;
                let voids = voids
                    .iter()
                    .map(|&k| batch.shell(k))
                    .collect::<Result<_, _>>()
                    .at(solid)?;
                let body = batch.add_body(outer, voids, None).at(solid)?;
                for shell in group {
                    batch.bind_frame(frame(shell)?, body).at(solid)?;
                }
            } else {
                // A group with an open shell has no inside: each of its shells is a sheet.
                for shell in group {
                    let reference = batch.shell(shell).at(solid)?;
                    let sheet = batch.add_sheet(reference, None).at(solid)?;
                    batch.bind_frame(frame(shell)?, sheet).at(solid)?;
                }
            }
        }
        batch.materialize().at(solid)?;
        let mut part = operation.commit().at(solid)?.0;
        split_sheets(&mut part).at(solid)?;
        #[cfg(test)]
        let before_repair = crate::trim_repair::tests::CAPTURE
            .with(|capture| capture.get())
            .then(|| {
                (
                    part.fork().expect("capture unrepaired import").0,
                    faces.clone(),
                    report.clone(),
                )
            });
        crate::trim_repair::repair(&mut part, &mut faces, &mut warnings);
        #[cfg(test)]
        if let Some((before, old_faces, report)) = before_repair {
            crate::trim_repair::tests::SNAPSHOT.with(|snapshot| {
                *snapshot.borrow_mut() = Some((
                    before,
                    old_faces,
                    report,
                    part.fork().expect("capture repaired import").0,
                    faces.clone(),
                ));
            });
        }
        if !notes.threads.is_empty() {
            let file_tolerance = stated.unwrap_or(tolerance);
            match crate::threads::place(&mut part, &notes.threads, &faces, rep, file_tolerance) {
                Ok((found, unplaced)) => {
                    placed = found;
                    warnings.extend(unplaced);
                }
                Err(error) => warnings.push(problem(solid, error)),
            }
        }
        crate::notes::place(data, &mut part, notes, &faces).at(solid)?;
        Ok(part)
    })();
    if let Some(stated) = stated {
        report.largest_stated_tolerance = stated;
        report.tolerances_capped = usize::from(stated > MAX_TOLERANCE);
    }
    Loaded {
        part,
        warnings,
        report,
        threads: placed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default tolerance of a file whose points are `points`, read in millimetres.
    fn tolerance_of(points: &str) -> f64 {
        let file = format!("ISO-10303-21;HEADER;ENDSEC;DATA;{points}ENDSEC;END-ISO-10303-21;");
        let data = StepData::parse(file.as_bytes()).expect("the test file parses");
        default_tolerance(&data, 1., MAX_LENGTH)
    }

    #[test]
    fn a_point_past_the_largest_length_does_not_change_the_default_tolerance() {
        const POINTS: &str =
            "#1=CARTESIAN_POINT('',(0.,0.,0.));#2=CARTESIAN_POINT('',(3000.,4000.,0.));";
        let without = tolerance_of(POINTS);
        assert_eq!(without, DEFAULT_SHARE * 5000.);
        let with = tolerance_of(&format!("{POINTS}#3=CARTESIAN_POINT('',(1.E20,0.,0.));"));
        assert_eq!(with, without);
    }
}
