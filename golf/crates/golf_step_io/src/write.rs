/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Assemblies to STEP (AP214, `AUTOMOTIVE_DESIGN`): a product for
//! each part and each node with children, components placed by their nodes, each entry's part as
//! a boundary representation, and colours.

use core::fmt::Write;
use std::collections::BTreeMap;
use std::collections::HashMap;

use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Isometry;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::Assembly;
use golf_core::part::Body;
use golf_core::part::Child;
use golf_core::part::Colour;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::NodeKey;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_core::part::PartKey;
use golf_core::part::PlacedBody;
use golf_core::part::ShellContents;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_step::real;
use golf_step::string;
use golf_step::write_real;

use crate::shells;

mod threads;

const SCHEMA: &str = "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }";

/// The fewest spans a surface written as an approximation starts with, and the most.
const FIRST_SPANS: usize = 8;
const MOST_SPANS: usize = 1 << 16;
/// Points fitted in each span of a surface written as an approximation.
const POINTS_PER_SPAN: usize = 6;
/// The share of its record's tolerance a curve or surface written as an approximation may be from
/// the record's geometry.
const FIT_SHARE: f64 = 0.1;
/// Where between two fitted points a surface's fit is checked, as shares of the step.
const CHECKED: [f64; 3] = [0.25, 0.5, 0.75];

/// How to write a file.
#[derive(Clone, Debug)]
pub struct WriteOptions {
    /// The file's name in its header; `golf` by default.
    pub name: String,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            name: "golf".into(),
        }
    }
}

/// The error from [`write`](fn@crate::write), [`write_reported`] and [`write_products`] when an
/// assembly or part can't be written.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// A coordinate, length or other real that is not finite.
    #[error("a value is not finite")]
    NotFinite,
    /// Something STEP has no form for.
    #[error("{0} has no form in STEP")]
    Unsupported(Unsupported),
    /// An entry or record the assembly or a part refers to and does not have.
    #[error("{0} that is referred to is missing")]
    Missing(Missing),
    /// A node or placed body of the assembly could not be read: any
    /// [`AssemblyError`](golf_core::part::AssemblyError).
    #[error(transparent)]
    Assembly(#[from] golf_core::part::AssemblyError),
    /// A record of a part could not be read: any
    /// [`OperationError`](golf_core::part::OperationError).
    #[error(transparent)]
    Part(#[from] golf_core::part::OperationError),
    /// The owners that make up a part could not be found: any
    /// [`TrackingError`](golf_core::part::TrackingError).
    #[error(transparent)]
    Tracking(#[from] golf_core::part::TrackingError),
    /// A placement could not be combined, or a curve or surface could not be converted: any
    /// [`GeometryError`].
    #[error(transparent)]
    Geometry(#[from] GeometryError),
    /// A curve or surface STEP has no kind for could not be fitted as a B-spline within a tenth of
    /// its record's tolerance.
    #[error("a curve or surface could not be fitted within its share of its record's tolerance")]
    Fit,
    /// A surface could not be fitted as a B-spline: any
    /// [`SurfacingError`](golf_surfacing::SurfacingError).
    #[error(transparent)]
    Surfacing(#[from] golf_surfacing::SurfacingError),
    /// A thread's faces could not be measured along its axis: any
    /// [`FaceError`](golf_core::geometry::FaceError).
    #[error(transparent)]
    Face(#[from] golf_core::geometry::FaceError),
}

/// What [`WriteError::Unsupported`] found that STEP has no form for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unsupported {
    /// An assembly that uses itself, directly or through its components.
    #[error("a cyclic assembly")]
    CyclicAssembly,
    /// A body made of wires.
    #[error("a wire body")]
    WireBody,
    /// A body made of points.
    #[error("a point body")]
    PointBody,
    /// A body whose shells are not closed.
    #[error("an open body")]
    OpenBody,
    /// A body with both mesh faces and faces on other surfaces.
    #[error("a body mixing mesh and analytic faces")]
    MixedMeshBody,
    /// A body of mesh faces with voids.
    #[error("a mesh body with voids")]
    MeshBodyWithVoids,
    /// A body of mesh faces whose shell is not closed.
    #[error("an open mesh body")]
    OpenMeshBody,
    /// A sheet of mesh faces.
    #[error("a sheet of mesh faces")]
    MeshSheet,
    /// A wireframe whose shell holds faces.
    #[error("a wireframe of faces")]
    FaceWireframe,
    /// A mesh face in a shell with faces on other surfaces.
    #[error("a mesh face beside other faces")]
    MeshFaceBesideOthers,
    /// A NURBS surface whose knots are not clamped.
    #[error("a NURBS surface with unclamped knots")]
    UnclampedNurbsSurface,
}

/// What [`WriteError::Missing`] found missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Missing {
    /// A [`ProductDefinition`] that `root` or a [`ProductUse::definition`] names by an index that
    /// is not in the list.
    #[error("a product definition")]
    ProductDefinition,
    /// A part a placed body of the assembly names.
    #[error("a part")]
    Part,
    /// The shape item of a part already written.
    #[error("a shape item")]
    ShapeItem,
    /// A shell of a body.
    #[error("a shell")]
    Shell,
    /// The outer shell of a body.
    #[error("a bounding shell")]
    BoundingShell,
    /// A face of a shell.
    #[error("a face")]
    Face,
    /// An edge of a face.
    #[error("an edge")]
    Edge,
    /// A vertex of an edge.
    #[error("a vertex")]
    Vertex,
}

impl From<golf_core::geometry::AccessError> for WriteError {
    fn from(error: golf_core::geometry::AccessError) -> Self {
        Self::Part(error.into())
    }
}

type Result<T> = core::result::Result<T, WriteError>;

/// What writing a file approximated.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WriteReport {
    /// Curves and surfaces STEP has no kind for, written as B-splines fitted to them.
    pub approximated: usize,
    /// The furthest any of them was found from what it approximates, at the middle and the
    /// quarters of every step between fitted points.
    pub largest_error: f64,
    /// Group nodes whose own colour cannot be written as a STEP occurrence style.
    pub unwritten_colours: usize,
}

/// Writes the assembly as a STEP file (AP214). The same assembly always gives the same text.
///
/// Each assembly node is a product, and each placed body a product of its own, written once
/// however often it is placed. An assembly of one body with no placement, name or colour of its
/// own is written as that body's product alone.
///
/// # Errors
///
/// Any [`WriteError`]: most often [`WriteError::Unsupported`] for a body STEP has no form for, or
/// [`WriteError::Fit`] when a curve or surface can't be approximated.
pub fn write(assembly: &Assembly, options: &WriteOptions) -> Result<String> {
    write_reported(assembly, options).map(|(text, _)| text)
}

/// Writes the assembly as a STEP file, as [`write`](fn@crate::write) does, with what was
/// approximated to write it: each curve or surface STEP has no kind for is fitted within a tenth
/// of its edge's or face's tolerance.
///
/// # Errors
///
/// As for [`write`](fn@crate::write).
pub fn write_reported(
    assembly: &Assembly,
    options: &WriteOptions,
) -> Result<(String, WriteReport)> {
    let mut data = Data::start(options);
    File::new(&mut data, assembly)?.body_root()?;
    Ok(data.finish())
}

/// One product for [`write_products`] to write.
pub enum ProductDefinition<'a> {
    /// A part, written as one product with the bodies, sheets and wireframes of its
    /// [`Product`](golf_core::part::Product), named by the part's name or `PART`. A part whose
    /// product is empty is not written, nor are its uses.
    Part(&'a Part),
    /// Some owners of a part, written as one product named as [`Part`](Self::Part) is. No owners
    /// write nothing, as an empty product does.
    Owners {
        /// The part.
        part: &'a Part,
        /// The owners written.
        owners: Vec<golf_core::part::Owner>,
    },
    /// An assembly of other products.
    Assembly {
        /// The product's name.
        name: &'a str,
        /// Its components.
        uses: Vec<ProductUse>,
    },
}

/// One component of a [`ProductDefinition::Assembly`].
pub struct ProductUse {
    /// The index of the component's [`ProductDefinition`] in the list given to
    /// [`write_products`].
    pub definition: usize,
    /// The name of this use of the component.
    pub name: String,
    /// The component's placement in the assembly, in millimetres.
    pub placement: Rigid<Isometry<3>>,
    /// The colour of this use of the component, if any.
    pub colour: Option<Colour>,
}

/// Writes the product `definitions[root]` and every product it uses as a STEP file, with what was
/// approximated to write it. Each definition is written once, however often it is used.
///
/// # Errors
///
/// - [`WriteError::Missing`] when `root` or a [`ProductUse::definition`] is not an index of
///   `definitions`.
/// - [`WriteError::Unsupported`] for an assembly that uses itself, or a body STEP has no form
///   for.
/// - Any other [`WriteError`], as for [`write`](fn@crate::write).
pub fn write_products(
    definitions: &[ProductDefinition<'_>],
    root: usize,
    options: &WriteOptions,
) -> Result<(String, WriteReport)> {
    let mut data = Data::start(options);
    let assembly = Assembly::new();
    let mut file = File::new(&mut data, &assembly)?;
    // `Some(None)` is a definition written as nothing: a part with an empty product.
    let mut products: Vec<Option<Option<Product>>> = vec![None; definitions.len()];
    let mut visiting = vec![false; definitions.len()];
    let mut stack = vec![(root, false)];
    while let Some((index, finish)) = stack.pop() {
        let definition = definitions
            .get(index)
            .ok_or(WriteError::Missing(Missing::ProductDefinition))?;
        if products[index].is_some() {
            continue;
        }
        let made = match definition {
            ProductDefinition::Part(part) => file.owners_product(part, part.product_owners()?)?,
            ProductDefinition::Owners { part, owners } => {
                file.owners_product(part, owners.clone())?
            }
            ProductDefinition::Assembly { name, uses } if finish => {
                let definition = file.product(name)?;
                let components: Vec<_> = uses
                    .iter()
                    .filter_map(|row| {
                        products
                            .get(row.definition)
                            .copied()
                            .flatten()
                            .ok_or(WriteError::Missing(Missing::ProductDefinition))
                            .map(|made| {
                                made.map(|product| {
                                    (product, row.name.to_owned(), row.placement, row.colour)
                                })
                            })
                            .transpose()
                    })
                    .collect::<Result<_>>()?;
                let mut seen = std::collections::HashSet::new();
                let fallback_items = components
                    .iter()
                    .filter(|(_, _, _, colour)| colour.is_none())
                    .flat_map(|(product, _, _, _)| file.fallback_items.get(&product.representation))
                    .flatten()
                    .copied()
                    .filter(|item| seen.insert(*item))
                    .collect();
                let representation = file.assembly_representation(&definition, components)?;
                file.fallback_items.insert(representation, fallback_items);
                file.shape_definition(definition, representation);
                Some(Product {
                    definition,
                    representation,
                })
            }
            ProductDefinition::Assembly { uses, .. } => {
                if visiting[index] {
                    return Err(WriteError::Unsupported(Unsupported::CyclicAssembly));
                }
                visiting[index] = true;
                stack.push((index, true));
                stack.extend(uses.iter().rev().map(|row| (row.definition, false)));
                continue;
            }
        };
        products[index] = Some(made);
    }
    Ok(data.finish())
}

/// The smallest of the part's records' tolerances, and at least the base tolerance: STEP gives one
/// uncertainty to each representation.
fn uncertainty(part: &Part, members: impl IntoIterator<Item = FaceKey>) -> Result<f64> {
    let mut smallest = f64::INFINITY;
    for key in members {
        let face = part
            .face_record(key)
            .map_err(|_| WriteError::Missing(Missing::Face))?;
        smallest = smallest.min(face.tolerance());
        for key in face.edges_uncached() {
            let edge = part
                .edge_record(key)
                .map_err(|_| WriteError::Missing(Missing::Edge))?;
            smallest = smallest.min(edge.tolerance());
            for key in edge.ends() {
                let vertex = part
                    .vertex(key)
                    .map_err(|_| WriteError::Missing(Missing::Vertex))?;
                smallest = smallest.min(vertex.tolerance());
            }
        }
    }
    Ok(if smallest.is_finite() {
        smallest.max(golf_core::part::BASE_TOLERANCE)
    } else {
        golf_core::part::BASE_TOLERANCE
    })
}

/// An entity's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Ref(u64);

/// Faces written with a colour of their own, to style.
type StyledFaces = Vec<(Ref, Colour)>;

impl core::fmt::Display for Ref {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The data section, as text, with entities numbered in the order they are added.
#[derive(Default)]
struct Data {
    text: String,
    last: u64,
    report: WriteReport,
}

impl Data {
    fn start(options: &WriteOptions) -> Self {
        let mut data = Data::default();
        let out = &mut data.text;
        out.push_str("ISO-10303-21;\nHEADER;\n");
        out.push_str("FILE_DESCRIPTION(('golf model'),'2;1');\n");
        let _ = writeln!(
            out,
            "FILE_NAME({},'',(''),(''),'golf_step_io','golf','');",
            string(&options.name)
        );
        let _ = writeln!(out, "FILE_SCHEMA(({}));", string(SCHEMA));
        out.push_str("ENDSEC;\nDATA;\n");
        data
    }

    fn finish(mut self) -> (String, WriteReport) {
        self.text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        (self.text, self.report)
    }

    /// Notes a curve or surface written within `error` of what it approximates.
    fn approximated(&mut self, error: f64) {
        self.report.approximated += 1;
        self.report.largest_error = self.report.largest_error.max(error);
    }

    fn add(&mut self, entity: core::fmt::Arguments<'_>) -> Ref {
        self.last += 1;
        let _ = writeln!(self.text, "#{}={entity};", self.last);
        Ref(self.last)
    }

    /// An entity of `reals` between `before` and `after`, written straight into the text.
    fn add_reals(&mut self, before: &str, reals: &[f64], after: &str) -> Result<Ref> {
        let start = self.text.len();
        self.last += 1;
        let _ = write!(self.text, "#{}={before}", self.last);
        if write_reals(&mut self.text, reals).is_none() {
            self.text.truncate(start);
            self.last -= 1;
            return Err(WriteError::NotFinite);
        }
        self.text.push_str(after);
        self.text.push_str(";\n");
        Ok(Ref(self.last))
    }
}

/// Appends `reals`, separated by commas, or appends nothing and gives `None` where one is not
/// finite.
fn write_reals(out: &mut String, reals: &[f64]) -> Option<()> {
    let start = out.len();
    for (i, &x) in reals.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if write_real(out, x).is_none() {
            out.truncate(start);
            return None;
        }
    }
    Some(())
}

/// Items written as a Part 21 list.
struct List<'a, T>(&'a [T]);

impl<T: core::fmt::Display> core::fmt::Display for List<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("(")?;
        for (i, item) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            write!(f, "{item}")?;
        }
        f.write_str(")")
    }
}

fn finite(x: f64) -> Result<String> {
    real(x).ok_or(WriteError::NotFinite)
}

fn boolean(b: bool) -> &'static str {
    if b { ".T." } else { ".F." }
}

fn point(data: &mut Data, p: &Point3) -> Result<Ref> {
    data.add_reals("CARTESIAN_POINT('',(", &[p.x, p.y, p.z], "))")
}

fn direction(data: &mut Data, d: &Vector3) -> Result<Ref> {
    let d = d
        .try_normalize_over(f64::MIN_POSITIVE)
        .ok_or(WriteError::NotFinite)?;
    data.add_reals("DIRECTION('',(", &[d.x, d.y, d.z], "))")
}

fn axis3(data: &mut Data, origin: &Point3, z: &Vector3, x: &Vector3) -> Result<Ref> {
    let (o, z, x) = (
        point(data, origin)?,
        direction(data, z)?,
        direction(data, x)?,
    );
    Ok(data.add(format_args!("AXIS2_PLACEMENT_3D('',{o},{z},{x})")))
}

/// The axes an isometry places a standard frame on, with z turned over where `flip`.
fn placed_axes(data: &mut Data, isometry: &Rigid<Isometry<3>>, flip: bool) -> Result<Ref> {
    let origin = isometry * Point3::ZERO;
    let z = isometry.rotation() * Vector3::Z * if flip { -1. } else { 1. };
    let x = isometry.rotation() * Vector3::X;
    axis3(data, &origin, &z, &x)
}

/// The entities of a product, as its components and representation refer to them.
#[derive(Clone, Copy)]
struct Product {
    definition: Ref,
    representation: Ref,
}

struct File<'a> {
    data: &'a mut Data,
    assembly: &'a Assembly,
    product_context: Ref,
    definition_context: Ref,
    /// The units every context assigns: length, angle and solid angle.
    units: [Ref; 3],
    /// The context of each uncertainty written, by its bits.
    contexts: BTreeMap<u64, Ref>,
    /// The world placement, the first item of every representation.
    origin: Ref,
    bodies: HashMap<(PartKey, Owner), Product>,
    styles: HashMap<([u32; 3], Option<u32>), (Ref, Ref)>,
    shape_items: HashMap<Ref, Ref>,
    product_items: HashMap<Ref, Vec<Ref>>,
    /// Representation items with no body, part or nearer use colour.
    fallback_items: HashMap<Ref, Vec<Ref>>,
    occurrences: usize,
    /// The thread notes of each representation of a part's owner, written with the shape of the
    /// product that holds it.
    notes: HashMap<Ref, Vec<threads::Note>>,
    /// The general property every thread's attribute is an instance of, once written.
    thread_property: Option<Ref>,
}

impl<'a> File<'a> {
    fn new(data: &'a mut Data, assembly: &'a Assembly) -> Result<Self> {
        let application = data.add(format_args!(
            "APPLICATION_CONTEXT('core data for automotive mechanical design processes')"
        ));
        data.add(format_args!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,\
             {application})"
        ));
        let product_context = data.add(format_args!(
            "PRODUCT_CONTEXT('',{application},'mechanical')"
        ));
        let definition_context = data.add(format_args!(
            "PRODUCT_DEFINITION_CONTEXT('part definition',{application},'design')"
        ));
        let length = data.add(format_args!(
            "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )"
        ));
        let angle = data.add(format_args!(
            "( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )"
        ));
        let solid_angle = data.add(format_args!(
            "( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )"
        ));
        let origin = axis3(data, &Point3::ZERO, &Vector3::Z, &Vector3::X)?;
        let mut file = File {
            data,
            assembly,
            product_context,
            definition_context,
            units: [length, angle, solid_angle],
            contexts: BTreeMap::new(),
            origin,
            bodies: HashMap::new(),
            styles: HashMap::new(),
            shape_items: HashMap::new(),
            product_items: HashMap::new(),
            fallback_items: HashMap::new(),
            occurrences: 0,
            notes: HashMap::new(),
            thread_property: None,
        };
        // The base tolerance's context, for assemblies and presentation, is written first.
        file.context(golf_core::part::BASE_TOLERANCE)?;
        Ok(file)
    }

    /// The representation context with this length uncertainty, written once.
    fn context(&mut self, uncertainty: f64) -> Result<Ref> {
        if let Some(&context) = self.contexts.get(&uncertainty.to_bits()) {
            return Ok(context);
        }
        let [length, angle, solid_angle] = self.units;
        let measure = self.data.add(format_args!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),{length},\
             'distance_accuracy_value','confusion accuracy')",
            finite(uncertainty)?
        ));
        let context = self.data.add(format_args!(
            "( GEOMETRIC_REPRESENTATION_CONTEXT(3) \
             GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({measure})) \
             GLOBAL_UNIT_ASSIGNED_CONTEXT(({length},{angle},{solid_angle})) \
             REPRESENTATION_CONTEXT('Context #{}','3D Context with UNIT and UNCERTAINTY') )",
            self.contexts.len() + 1
        ));
        self.contexts.insert(uncertainty.to_bits(), context);
        Ok(context)
    }

    fn body_root(&mut self) -> Result<()> {
        let root = self.assembly.assembly_node(self.assembly.root_key())?;
        if root.placement.rigid() == Rigid::IDENTITY {
            if root.name.is_empty()
                && root.colour.is_none()
                && let [Child::Leaf(id)] = root.children()
            {
                let leaf = self.assembly.placed_body(*id)?;
                let part = self
                    .assembly
                    .part(leaf.part)
                    .ok_or(WriteError::Missing(Missing::Part))?;
                if leaf.colour.is_none()
                    && leaf.placement.rigid() == Rigid::IDENTITY
                    && part.owner_placement(leaf.owner)?.rigid() == Rigid::IDENTITY
                    && (leaf.name.is_empty() || Some(leaf.name.as_str()) == part.name())
                {
                    self.body_product(leaf)?;
                    return Ok(());
                }
            }
            self.body_node(self.assembly.root_key())?;
        } else {
            let definition = self.product("ASSEMBLY")?;
            let product = self.body_node(self.assembly.root_key())?;
            let representation = self.assembly_representation(
                &definition,
                vec![(product, root.name.clone(), root.placement.rigid(), None)],
            )?;
            self.shape_definition(definition, representation);
        }
        Ok(())
    }

    fn body_node(&mut self, key: NodeKey) -> Result<Product> {
        let node = self.assembly.assembly_node(key)?;
        self.data.report.unwritten_colours += usize::from(node.colour.is_some());
        let definition = self.product(if node.name.is_empty() {
            "ASSEMBLY"
        } else {
            &node.name
        })?;
        let mut uses = Vec::with_capacity(node.children().len());
        for child in node.children() {
            uses.push(match *child {
                Child::Node(id) => {
                    let child = self.assembly.assembly_node(id)?;
                    (
                        self.body_node(id)?,
                        child.name.clone(),
                        child.placement.rigid(),
                        None,
                    )
                }
                Child::Leaf(id) => {
                    let leaf = self.assembly.placed_body(id)?;
                    let part = self
                        .assembly
                        .part(leaf.part)
                        .ok_or(WriteError::Missing(Missing::Part))?;
                    let placement = part.owner_placement(leaf.owner)?;
                    (
                        self.body_product(leaf)?,
                        leaf.name.clone(),
                        leaf.placement
                            .rigid()
                            .compose(placement.rigid())
                            .map_err(GeometryError::from)?,
                        leaf.colour,
                    )
                }
            });
        }
        let representation = self.assembly_representation(&definition, uses)?;
        self.shape_definition(definition, representation);
        Ok(Product {
            definition,
            representation,
        })
    }

    fn body_product(&mut self, leaf: &PlacedBody) -> Result<Product> {
        let pair = (leaf.part, leaf.owner);
        if let Some(&product) = self.bodies.get(&pair) {
            return Ok(product);
        }
        let part = self
            .assembly
            .part(leaf.part)
            .ok_or(WriteError::Missing(Missing::Part))?;
        let (name, representation) = self.owner_representation(part, leaf.owner)?;
        let definition =
            self.product(part.name().filter(|name| !name.is_empty()).unwrap_or(name))?;
        let shape = self.shape_definition(definition, representation);
        self.write_notes(shape, &[representation]);
        let product = Product {
            definition,
            representation,
        };
        self.bodies.insert(pair, product);
        Ok(product)
    }

    fn owner_representation(&mut self, part: &Part, owner: Owner) -> Result<(&'static str, Ref)> {
        Ok(match owner {
            Owner::Body(key) => {
                let body = part.body(key)?;
                (
                    "SOLID",
                    self.body_representation(part, body, body.colour.or(part.colour()))?,
                )
            }
            Owner::Sheet(key) => {
                let sheet = part.sheet(key)?;
                let colour = sheet.colour.or(part.colour());
                (
                    "SHEET",
                    self.sheet_representation(part, sheet.shell, colour)?,
                )
            }
            Owner::Wireframe(key) => {
                let wireframe = part.wireframe(key)?;
                let colour = wireframe.colour.or(part.colour());
                (
                    "WIREFRAME",
                    self.wireframe_representation(part, wireframe.shell, colour)?,
                )
            }
        })
    }

    /// The product of `owners` of `part`, or `None` where there are none.
    fn owners_product(
        &mut self,
        part: &Part,
        owners: Vec<golf_core::part::Owner>,
    ) -> Result<Option<Product>> {
        if owners.is_empty() {
            return Ok(None);
        }
        let definition = self.product(part.name().unwrap_or("PART"))?;
        let mut items = vec![self.origin];
        let mut style_items = Vec::new();
        let mut fallback_items = Vec::new();
        let mut owner_representations = Vec::new();
        for owner in owners {
            let (_, representation) = self.owner_representation(part, owner)?;
            owner_representations.push(representation);
            let at = part.owner_placement(owner)?.rigid();
            let item = if at == Rigid::IDENTITY {
                *self
                    .shape_items
                    .get(&representation)
                    .ok_or(WriteError::Missing(Missing::ShapeItem))?
            } else {
                let map = self.data.add(format_args!(
                    "REPRESENTATION_MAP({},{representation})",
                    self.origin
                ));
                let place = placed_axes(self.data, &at, false)?;
                self.data.add(format_args!("MAPPED_ITEM('',{map},{place})"))
            };
            items.push(item);
            style_items.push(item);
            if part.colour().is_none() && part.owner_colour(owner)?.is_none() {
                fallback_items.push(item);
            }
        }
        let context = self.context(golf_core::part::BASE_TOLERANCE)?;
        let representation = self.data.add(format_args!(
            "SHAPE_REPRESENTATION('',{},{context})",
            List(&items)
        ));
        self.product_items.insert(representation, style_items);
        self.fallback_items.insert(representation, fallback_items);
        let shape = self.shape_definition(definition, representation);
        self.write_notes(shape, &owner_representations);
        Ok(Some(Product {
            definition,
            representation,
        }))
    }

    /// The product entities, returning its product definition.
    fn product(&mut self, name: &str) -> Result<Ref> {
        let name = string(name);
        let product = self.data.add(format_args!(
            "PRODUCT({name},{name},'',({}))",
            self.product_context
        ));
        self.data.add(format_args!(
            "PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,({product}))"
        ));
        let formation = self.data.add(format_args!(
            "PRODUCT_DEFINITION_FORMATION('','',{product})"
        ));
        Ok(self.data.add(format_args!(
            "PRODUCT_DEFINITION('design','',{formation},{})",
            self.definition_context
        )))
    }

    /// The product definition shape of `definition`, represented by `representation`.
    fn shape_definition(&mut self, definition: Ref, representation: Ref) -> Ref {
        let shape = self
            .data
            .add(format_args!("PRODUCT_DEFINITION_SHAPE('','',{definition})"));
        self.data.add(format_args!(
            "SHAPE_DEFINITION_REPRESENTATION({shape},{representation})"
        ));
        shape
    }

    /// A representation placing each component, with each linked to `parent` as a component.
    fn assembly_representation(
        &mut self,
        parent: &Ref,
        components: Vec<(Product, String, Rigid<Isometry<3>>, Option<Colour>)>,
    ) -> Result<Ref> {
        let placements = components
            .iter()
            .map(|(_, _, placement, _)| placed_axes(self.data, placement, false))
            .collect::<Result<Vec<_>>>()?;
        let context = self.context(golf_core::part::BASE_TOLERANCE)?;
        let representation = self.data.add(format_args!(
            "SHAPE_REPRESENTATION('',{},{context})",
            List(
                &[self.origin]
                    .into_iter()
                    .chain(placements.iter().copied())
                    .collect::<Vec<_>>()
            ),
        ));
        for ((child, name, _, colour), placement) in components.into_iter().zip(placements) {
            self.occurrences += 1;
            let occurrence = self.data.add(format_args!(
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE({},{},'',{parent},{},$)",
                string(&self.occurrences.to_string()),
                string(&name),
                child.definition
            ));
            let definition = self.data.add(format_args!(
                "PRODUCT_DEFINITION_SHAPE('Placement','Placement of an item',{occurrence})"
            ));
            let transformation = self.data.add(format_args!(
                "ITEM_DEFINED_TRANSFORMATION('','',{},{placement})",
                self.origin
            ));
            let relationship = self.data.add(format_args!(
                "( REPRESENTATION_RELATIONSHIP('','',{},{representation}) \
                 REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION({transformation}) \
                 SHAPE_REPRESENTATION_RELATIONSHIP() )",
                child.representation
            ));
            if let Some(colour) = colour {
                let items = self
                    .product_items
                    .get(&child.representation)
                    .or_else(|| self.fallback_items.get(&child.representation))
                    .cloned()
                    .unwrap_or_else(|| {
                        self.shape_items
                            .get(&child.representation)
                            .copied()
                            .into_iter()
                            .collect()
                    });
                let context_rep = self.data.add(format_args!(
                    "SHAPE_REPRESENTATION('',({placement}),{context})"
                ));
                self.data.add(format_args!(
                    "SHAPE_DEFINITION_REPRESENTATION({definition},{context_rep})"
                ));
                let (_, usage) = self.style(colour)?;
                let style = self.data.add(format_args!(
                    "PRESENTATION_STYLE_BY_CONTEXT(({usage}),{context_rep})"
                ));
                for item in items {
                    let styled = self
                        .data
                        .add(format_args!("STYLED_ITEM('',({style}),{item})"));
                    self.present_style(styled, context);
                }
            }
            self.data.add(format_args!(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION({relationship},{definition})"
            ));
        }
        Ok(representation)
    }

    fn body_representation(
        &mut self,
        part: &Part,
        body: &Body,
        colour: Option<Colour>,
    ) -> Result<Ref> {
        let mut shells = Vec::new();
        let mut mesh = 0;
        let mut analytic = 0;
        for key in body.shells() {
            let shell = part
                .shell_record(key)
                .map_err(|_| WriteError::Missing(Missing::Shell))?;
            match shell.contents() {
                ShellContents::Wire(_) => {
                    return Err(WriteError::Unsupported(Unsupported::WireBody));
                }
                ShellContents::Point(_) => {
                    return Err(WriteError::Unsupported(Unsupported::PointBody));
                }
                ShellContents::Faces(faces) => {
                    for face in faces {
                        if matches!(face.surface_local().as_geometry(), Surface::Mesh(_)) {
                            mesh += 1;
                        } else {
                            analytic += 1;
                        }
                    }
                }
            }
            shells.push(shell.face_keys().collect::<Vec<_>>());
        }
        let (outer, voids) = shells
            .split_first()
            .ok_or(WriteError::Missing(Missing::BoundingShell))?;
        if mesh > 0 {
            if analytic > 0 {
                return Err(WriteError::Unsupported(Unsupported::MixedMeshBody));
            }
            if !voids.is_empty() {
                return Err(WriteError::Unsupported(Unsupported::MeshBodyWithVoids));
            }
            if !shells::is_closed(part, outer) {
                return Err(WriteError::Unsupported(Unsupported::OpenMeshBody));
            }
            let (item, representation, faces) = self.faceted(part, outer)?;
            self.shape_items.insert(representation, item);
            self.coloured(item, colour)?;
            for (face, own) in faces {
                self.coloured(face, Some(own))?;
            }
            return Ok(representation);
        }
        if !shells.iter().all(|faces| shells::is_closed(part, faces)) {
            return Err(WriteError::Unsupported(Unsupported::OpenBody));
        }
        self.analytic(
            part,
            &shells,
            Some(vec![(outer.clone(), voids.to_vec())]),
            colour,
        )
    }

    /// A sheet's shell as a surface model of one open or closed shell.
    fn sheet_representation(
        &mut self,
        part: &Part,
        shell: golf_core::part::ShellKey,
        colour: Option<Colour>,
    ) -> Result<Ref> {
        let record = part
            .shell_record(shell)
            .map_err(|_| WriteError::Missing(Missing::Shell))?;
        if record
            .face_records()
            .any(|face| matches!(face.surface_local().as_geometry(), Surface::Mesh(_)))
        {
            return Err(WriteError::Unsupported(Unsupported::MeshSheet));
        }
        self.analytic(part, &[record.face_keys().collect()], None, colour)
    }

    /// A wireframe's wire as an edge-based wireframe model, and its point as a vertex shell.
    fn wireframe_representation(
        &mut self,
        part: &Part,
        shell: golf_core::part::ShellKey,
        colour: Option<Colour>,
    ) -> Result<Ref> {
        let record = part
            .shell_record(shell)
            .map_err(|_| WriteError::Missing(Missing::Shell))?;
        let mut brep = Brep {
            data: self.data,
            part,
            vertices: HashMap::new(),
            edges: HashMap::new(),
            coloured: Vec::new(),
            written: HashMap::new(),
        };
        let (item, kind, members) = match record.contents() {
            ShellContents::Wire(edges) => {
                let written = edges
                    .iter()
                    .map(|edge| brep.edge(edge.key))
                    .collect::<Result<Vec<_>>>()?;
                let set = brep
                    .data
                    .add(format_args!("CONNECTED_EDGE_SET('',{})", List(&written)));
                (
                    brep.data
                        .add(format_args!("EDGE_BASED_WIREFRAME_MODEL('',({set}))")),
                    "EDGE_BASED_WIREFRAME_SHAPE_REPRESENTATION",
                    edges.iter().map(|edge| edge.key).collect::<Vec<_>>(),
                )
            }
            ShellContents::Point(vertex) => {
                let written = brep.vertex(vertex.key)?;
                let vertex_loop = brep.data.add(format_args!("VERTEX_LOOP('',{written})"));
                let vertex_shell = brep
                    .data
                    .add(format_args!("VERTEX_SHELL('',{vertex_loop})"));
                (
                    brep.data.add(format_args!(
                        "SHELL_BASED_WIREFRAME_MODEL('',({vertex_shell}))"
                    )),
                    "SHELL_BASED_WIREFRAME_SHAPE_REPRESENTATION",
                    Vec::new(),
                )
            }
            ShellContents::Faces(_) => {
                return Err(WriteError::Unsupported(Unsupported::FaceWireframe));
            }
        };
        let tolerance = members
            .iter()
            .map(|&edge| part.edge_record(edge).map(|e| e.tolerance()))
            .collect::<core::result::Result<Vec<_>, _>>()?
            .into_iter()
            .fold(golf_core::part::BASE_TOLERANCE, f64::max);
        let context = self.context(tolerance)?;
        let representation = self.data.add(format_args!(
            "{kind}('',({},{item}),{context})",
            self.origin
        ));
        self.shape_items.insert(representation, item);
        self.coloured(item, colour)?;
        Ok(representation)
    }

    /// Solids, one for each of `groups`, or where `groups` is `None`, a surface model of
    /// `shells`, each written closed where it is.
    fn analytic(
        &mut self,
        part: &Part,
        shells: &[Vec<FaceKey>],
        groups: Option<Vec<shells::FaceSolid>>,
        colour: Option<Colour>,
    ) -> Result<Ref> {
        let mut brep = Brep {
            data: self.data,
            part,
            vertices: HashMap::new(),
            edges: HashMap::new(),
            coloured: Vec::new(),
            written: HashMap::new(),
        };
        let (items, kind) = match groups {
            Some(groups) => {
                let mut items = Vec::new();
                for (outer, voids) in groups {
                    let outer = brep.shell(&outer, true, false)?;
                    let voids = voids
                        .iter()
                        .map(|faces| {
                            // The shell faces away from the void; `.F.` turns it to face into it.
                            let shell = brep.shell(faces, true, true)?;
                            Ok(brep
                                .data
                                .add(format_args!("ORIENTED_CLOSED_SHELL('',*,{shell},.F.)")))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    items.push(match voids.is_empty() {
                        true => brep
                            .data
                            .add(format_args!("MANIFOLD_SOLID_BREP('',{outer})")),
                        false => brep
                            .data
                            .add(format_args!("BREP_WITH_VOIDS('',{outer},{})", List(&voids))),
                    });
                }
                (items, "ADVANCED_BREP_SHAPE_REPRESENTATION")
            }
            None => {
                let written = shells
                    .iter()
                    .map(|faces| brep.shell(faces, shells::is_closed(part, faces), false))
                    .collect::<Result<Vec<_>>>()?;
                (
                    vec![brep.data.add(format_args!(
                        "SHELL_BASED_SURFACE_MODEL('',{})",
                        List(&written)
                    ))],
                    "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
                )
            }
        };
        let faces = std::mem::take(&mut brep.coloured);
        let written = std::mem::take(&mut brep.written);
        let context = self.context(uncertainty(part, shells.iter().flatten().copied())?)?;
        let representation = self.data.add(format_args!(
            "{kind}('',{},{context})",
            List(
                &[self.origin]
                    .into_iter()
                    .chain(items.iter().copied())
                    .collect::<Vec<_>>()
            ),
        ));
        if let [item] = items.as_slice() {
            self.shape_items.insert(representation, *item);
        }
        for &item in &items {
            self.coloured(item, colour)?;
        }
        for (face, own) in faces {
            self.coloured(face, Some(own))?;
        }
        let circles = self.thread_notes(part, &written, context, representation)?;
        self.marks(
            part,
            shells.iter().flatten().copied(),
            &circles,
            representation,
        )?;
        Ok(representation)
    }

    /// The marks of `faces`, a `GEOMETRIC_CURVE_SET` for each face that has any, and one of the
    /// `circles` at each thread's band ends, in a wireframe representation joined to
    /// `representation`, in its coordinates.
    fn marks(
        &mut self,
        part: &Part,
        faces: impl IntoIterator<Item = FaceKey>,
        circles: &[threads::Circles],
        representation: Ref,
    ) -> Result<()> {
        let mut sets = Vec::new();
        let mut uncertainty = golf_core::part::BASE_TOLERANCE;
        for face in faces {
            if part.face_mark_keys(face).is_empty() {
                continue;
            }
            let record = part.face_record(face)?;
            let surface = record.owned_surface_local();
            let curves = part
                .face_marks(face)
                .map(|(_, mark)| {
                    let tolerance = mark.tolerance.max(record.tolerance());
                    uncertainty = uncertainty.max(tolerance);
                    let curve = mark.curve_on(surface.clone())?;
                    mark_curve(self.data, &curve, mark.range(), tolerance)
                })
                .collect::<Result<Vec<_>>>()?;
            sets.push(
                self.data
                    .add(format_args!("GEOMETRIC_CURVE_SET('',{})", List(&curves))),
            );
        }
        for ends in circles {
            let curves = ends
                .iter()
                .map(|(frame, radius)| {
                    let axes = placed_axes(self.data, frame, false)?;
                    Ok(self
                        .data
                        .add(format_args!("CIRCLE('',{axes},{})", finite(*radius)?)))
                })
                .collect::<Result<Vec<_>>>()?;
            sets.push(self.data.add(format_args!(
                "GEOMETRIC_CURVE_SET({},{})",
                string(crate::threads::THREAD),
                List(&curves)
            )));
        }
        if sets.is_empty() {
            return Ok(());
        }
        let context = self.context(uncertainty)?;
        let items = [self.origin].into_iter().chain(sets).collect::<Vec<_>>();
        let wireframe = self.data.add(format_args!(
            "GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION('',{},{context})",
            List(&items)
        ));
        self.data.add(format_args!(
            "SHAPE_REPRESENTATION_RELATIONSHIP('','',{representation},{wireframe})"
        ));
        Ok(())
    }

    fn present_style(&mut self, styled: Ref, context: Ref) {
        self.data.add(format_args!(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({styled}),{context})"
        ));
    }

    /// The item's colour, where it has one.
    fn coloured(&mut self, item: Ref, colour: Option<Colour>) -> Result<()> {
        if let Some(colour) = colour {
            let (style, _) = self.style(colour)?;
            let styled = self
                .data
                .add(format_args!("STYLED_ITEM('color',({style}),{item})"));
            let context = self.context(golf_core::part::BASE_TOLERANCE)?;
            self.present_style(styled, context);
        }
        Ok(())
    }

    /// A part made of mesh faces as a faceted solid: each triangle a face bounded by a polygon on
    /// its plane, anticlockwise about its outward side, named for its mesh face; and the
    /// solid, to colour.
    fn faceted(&mut self, part: &Part, members: &[FaceKey]) -> Result<(Ref, Ref, StyledFaces)> {
        let mut points: HashMap<[u64; 3], Ref> = HashMap::new();
        let mut faces = Vec::new();
        let mut coloured = Vec::new();
        // Each triangle's face is named for its mesh face, so that the reader puts them back.
        for (n, &key) in members.iter().enumerate() {
            let face = part
                .face_record(key)
                .map_err(|_| WriteError::Missing(Missing::Face))?;
            let Surface::Mesh(patch) = face.surface_local().geometry.as_ref() else {
                continue;
            };
            let isometry = face.surface_local().isometry;
            for &[a, b, c] in patch.facets().triangles() {
                let corners = [a, b, c].map(|i| isometry * patch.facets().points()[i as usize]);
                let corners = match face.same_sense() {
                    true => corners,
                    false => [corners[0], corners[2], corners[1]],
                };
                let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
                let x = corners[1] - corners[0];
                // A triangle of no area bounds nothing and has no plane.
                if normal.length() <= f64::MIN_POSITIVE || x.length() <= f64::MIN_POSITIVE {
                    continue;
                }
                let refs = corners
                    .iter()
                    .map(|p| {
                        let key = p.to_array().map(f64::to_bits);
                        match points.get(&key) {
                            Some(&r) => Ok(r),
                            None => {
                                let r = point(self.data, p)?;
                                points.insert(key, r);
                                Ok(r)
                            }
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                let polygon = self.data.add(format_args!("POLY_LOOP('',{})", List(&refs)));
                let bound = self
                    .data
                    .add(format_args!("FACE_OUTER_BOUND('',{polygon},.T.)"));
                let (z, x) = (direction(self.data, &normal)?, direction(self.data, &x)?);
                let axes = self
                    .data
                    .add(format_args!("AXIS2_PLACEMENT_3D('',{},{z},{x})", refs[0]));
                let plane = self.data.add(format_args!("PLANE('',{axes})"));
                let written = self.data.add(format_args!(
                    "FACE_SURFACE('face {n}',({bound}),{plane},.T.)"
                ));
                if let Some(own) = part.own_face_colour(key) {
                    coloured.push((written, own));
                }
                faces.push(written);
            }
        }
        let shell = self
            .data
            .add(format_args!("CLOSED_SHELL('',{})", List(&faces)));
        let item = self.data.add(format_args!("FACETED_BREP('',{shell})"));
        let context = self.context(uncertainty(part, members.iter().copied())?)?;
        let representation = self.data.add(format_args!(
            "FACETED_BREP_SHAPE_REPRESENTATION('',({},{item}),{context})",
            self.origin
        ));
        Ok((item, representation, coloured))
    }

    /// A surface and curve style in `colour`, written once per colour.
    fn style(&mut self, colour: Colour) -> Result<(Ref, Ref)> {
        let alpha = colour.alpha.map(f32::to_bits);
        let key = (
            [colour.red, colour.green, colour.blue].map(f32::to_bits),
            alpha,
        );
        if let Some(&style) = self.styles.get(&key) {
            return Ok(style);
        }
        let [r, g, b] = [colour.red, colour.green, colour.blue].map(f64::from);
        let rgb = self.data.add(format_args!(
            "COLOUR_RGB('',{},{},{})",
            finite(r)?,
            finite(g)?,
            finite(b)?
        ));
        let fill = self
            .data
            .add(format_args!("FILL_AREA_STYLE_COLOUR('',{rgb})"));
        let area = self.data.add(format_args!("FILL_AREA_STYLE('',({fill}))"));
        let surface_fill = self
            .data
            .add(format_args!("SURFACE_STYLE_FILL_AREA({area})"));
        let mut side_styles = vec![surface_fill];
        // An opacity given is written, even a whole one, so that it reads back as given.
        if let Some(a) = colour.alpha.map(f64::from) {
            let transparency = self.data.add(format_args!(
                "SURFACE_STYLE_TRANSPARENT({})",
                finite(1. - a)?
            ));
            side_styles.push(self.data.add(format_args!(
                "SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,{rgb},({transparency}))"
            )));
        }
        let side = self.data.add(format_args!(
            "SURFACE_SIDE_STYLE('',{})",
            List(&side_styles)
        ));
        let usage = self
            .data
            .add(format_args!("SURFACE_STYLE_USAGE(.BOTH.,{side})"));
        let style = self
            .data
            .add(format_args!("PRESENTATION_STYLE_ASSIGNMENT(({usage}))"));
        self.styles.insert(key, (style, usage));
        Ok((style, usage))
    }
}

/// Writes one part's topology. Vertices and edges shared by faces are written once.
struct Brep<'a, 'b> {
    data: &'a mut Data,
    part: &'b Part,
    vertices: HashMap<VertexKey, Ref>,
    edges: HashMap<EdgeKey, Ref>,
    coloured: StyledFaces,
    /// Each face written, as its `ADVANCED_FACE`.
    written: HashMap<FaceKey, Ref>,
}

impl Brep<'_, '_> {
    /// The faces as a shell, each turned over where `flip` is set.
    fn shell(&mut self, faces: &[FaceKey], closed: bool, flip: bool) -> Result<Ref> {
        let written = faces
            .iter()
            .map(|&f| self.face(f, flip))
            .collect::<Result<Vec<_>>>()?;
        let kind = match closed {
            true => "CLOSED_SHELL",
            false => "OPEN_SHELL",
        };
        Ok(self.data.add(format_args!("{kind}('',{})", List(&written))))
    }

    fn face(&mut self, f: FaceKey, flip: bool) -> Result<Ref> {
        let Ok(face) = self.part.face(f) else {
            return Err(WriteError::Missing(Missing::Face));
        };
        let surface = surface(self.data, face.surface_local(), face.tolerance())?;
        let is_plane = matches!(face.surface_local().as_geometry(), Surface::Plane(_));
        let mut bounds = Vec::new();
        for (i, l) in face.loops().iter().enumerate() {
            let oriented = l
                .iter()
                .map(|c| {
                    let edge = self.edge(c.edge_key())?;
                    Ok(self.data.add(format_args!(
                        "ORIENTED_EDGE('',*,*,{edge},{})",
                        boolean(!c.reversed)
                    )))
                })
                .collect::<Result<Vec<_>>>()?;
            let edge_loop = self
                .data
                .add(format_args!("EDGE_LOOP('',{})", List(&oriented)));
            let kind = match i == 0 && face.loops().len() > 1 && is_plane {
                true => "FACE_OUTER_BOUND",
                false => "FACE_BOUND",
            };
            bounds.push(
                self.data
                    .add(format_args!("{kind}('',{edge_loop},{})", boolean(!flip))),
            );
        }
        let written = self.data.add(format_args!(
            "ADVANCED_FACE('',{},{surface},{})",
            List(&bounds),
            boolean(face.same_sense() != flip)
        ));
        if let Some(own) = self.part.own_face_colour(f) {
            self.coloured.push((written, own));
        }
        self.written.insert(f, written);
        Ok(written)
    }

    fn vertex(&mut self, v: VertexKey) -> Result<Ref> {
        if let Some(&written) = self.vertices.get(&v) {
            return Ok(written);
        }
        let p = self
            .part
            .vertex(v)
            .map_err(|_| WriteError::Missing(Missing::Vertex))?
            .point_local();
        let p = point(self.data, &p)?;
        let written = self.data.add(format_args!("VERTEX_POINT('',{p})"));
        self.vertices.insert(v, written);
        Ok(written)
    }

    fn edge(&mut self, e: EdgeKey) -> Result<Ref> {
        if let Some(&written) = self.edges.get(&e) {
            return Ok(written);
        }
        let rec = self
            .part
            .edge_record(e)
            .map_err(|_| WriteError::Missing(Missing::Edge))?;
        let [a, b] = rec.ends();
        let (start, end) = (self.vertex(a)?, self.vertex(b)?);
        let curve = space_curve(self.data, rec.curve_local(), rec.range(), rec.tolerance())?;
        let written = self
            .data
            .add(format_args!("EDGE_CURVE('',{start},{end},{curve},.T.)"));
        self.edges.insert(e, written);
        Ok(written)
    }
}

/// An edge's curve: exactly where STEP has its kind, else a cubic B-spline within [`FIT_SHARE`] of
/// the edge's tolerance over its range.
fn space_curve(
    data: &mut Data,
    curve: golf_core::geometry::SpaceCurveRef<'_>,
    range: (Umm, Umm),
    tolerance: f64,
) -> Result<Ref> {
    if let Some((own, isometry)) = curve.as_free()
        && let Some(written) = exact_curve(data, &own, &isometry)?
    {
        return Ok(written);
    }
    approximated_curve(data, |u| curve.point(Umm(u)), range, tolerance)
}

/// A mark's curve over `range`: a `TRIMMED_CURVE` of its line, circle or ellipse where its ends are
/// further apart than `tolerance`, else a cubic B-spline as [`approximated_curve`] gives.
fn mark_curve(
    data: &mut Data,
    curve: &golf_core::geometry::SpaceCurve,
    range: (Umm, Umm),
    tolerance: f64,
) -> Result<Ref> {
    let (start, end) = (curve.point(range.0), curve.point(range.1));
    if (end - start).length() > tolerance
        && let Some((own, isometry)) = curve.as_free()
        && matches!(*own, Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_))
        && let Some(basis) = exact_curve(data, &own, &isometry)?
    {
        let (start, end) = (point(data, &start)?, point(data, &end)?);
        return Ok(data.add(format_args!(
            "TRIMMED_CURVE('',{basis},({start}),({end}),.T.,.CARTESIAN.)"
        )));
    }
    approximated_curve(data, |u| curve.point(Umm(u)), range, tolerance)
}

/// `curve` placed by `isometry`, where STEP has its kind: a line, a circle, an ellipse, or a NURBS
/// whose knots are clamped.
fn exact_curve(
    data: &mut Data,
    curve: &Curve,
    isometry: &Rigid<Isometry<3>>,
) -> Result<Option<Ref>> {
    match curve {
        Curve::Line(_) => {
            let origin = point(data, &(isometry * Point3::ZERO))?;
            let along = direction(data, &(isometry.rotation() * Vector3::X))?;
            let vector = data.add(format_args!("VECTOR('',{along},1.)"));
            Ok(Some(data.add(format_args!("LINE('',{origin},{vector})"))))
        }
        Curve::Circle(c) => {
            let axes = placed_axes(data, isometry, c.arc() < 0.)?;
            Ok(Some(data.add(format_args!(
                "CIRCLE('',{axes},{})",
                finite(c.radius())?
            ))))
        }
        Curve::Ellipse(e) => {
            let axes = placed_axes(data, isometry, e.arc() < 0.)?;
            Ok(Some(data.add(format_args!(
                "ELLIPSE('',{axes},{},{})",
                finite(e.x_radius())?,
                finite(e.y_radius())?
            ))))
        }
        Curve::Nurbs(n) => b_spline_curve(data, n.spline(), isometry),
        _ => Ok(None),
    }
}

/// `curve` over `range` as a cubic B-spline within [`FIT_SHARE`] of its record's `tolerance`,
/// counted as approximated.
fn approximated_curve(
    data: &mut Data,
    curve: impl Fn(f64) -> Point3,
    range: (Umm, Umm),
    tolerance: f64,
) -> Result<Ref> {
    let fit = NurbsCurve::approximate(|u: Umm| curve(u.0), range, FIT_SHARE * tolerance).map_err(
        |e| match e {
            GeometryError::Approximation(_) => WriteError::Fit,
            GeometryError::NotFinite => WriteError::NotFinite,
            e => e.into(),
        },
    )?;
    data.approximated(fit.error);
    let placement = Rigid::new(fit.isometry).map_err(GeometryError::from)?;
    b_spline_curve(data, fit.curve.spline(), &placement)?.ok_or(WriteError::Fit)
}

/// The knots of a clamped knot vector as STEP gives them: distinct values and how often each
/// repeats.
fn multiplicities(knots: &[f64]) -> (Vec<usize>, Vec<f64>) {
    let mut counts: Vec<usize> = Vec::new();
    let mut values: Vec<f64> = Vec::new();
    for &k in knots {
        match values.last() {
            Some(&last) if last == k => {
                if let Some(c) = counts.last_mut() {
                    *c += 1;
                }
            }
            _ => {
                values.push(k);
                counts.push(1);
            }
        }
    }
    (counts, values)
}

fn reals(values: &[f64]) -> Result<String> {
    let mut out = String::from("(");
    write_reals(&mut out, values).ok_or(WriteError::NotFinite)?;
    out.push(')');
    Ok(out)
}

/// A B-spline curve placed by `isometry`, or `None` where its knots are not clamped, as STEP
/// needs them.
fn b_spline_curve(
    data: &mut Data,
    curve: &golf_core::nurbs::Spline<Vector3>,
    isometry: &Rigid<Isometry<3>>,
) -> Result<Option<Ref>> {
    let knots = curve.knots().knots();
    let homogeneous = curve.homogeneous();
    let degree = curve.degree();
    if knots.len() != homogeneous.len() + degree + 1 {
        return Ok(None);
    }
    let points = homogeneous
        .iter()
        .map(|h| point(data, &(isometry * h.point())))
        .collect::<Result<Vec<_>>>()?;
    let (counts, values) = multiplicities(knots);
    let counts = List(&counts);
    let values = reals(&values)?;
    let points = List(&points);
    Ok(Some(match curve.is_rational() {
        false => data.add(format_args!(
            "B_SPLINE_CURVE_WITH_KNOTS('',{degree},{points},.UNSPECIFIED.,.F.,.F.,{counts},\
             {values},.UNSPECIFIED.)"
        )),
        true => {
            let weights = reals(&homogeneous.iter().map(|h| h.weight).collect::<Vec<_>>())?;
            data.add(format_args!(
                "( BOUNDED_CURVE() B_SPLINE_CURVE({degree},{points},.UNSPECIFIED.,.F.,.F.) \
                 B_SPLINE_CURVE_WITH_KNOTS({counts},{values},.UNSPECIFIED.) CURVE() \
                 GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE({weights}) \
                 REPRESENTATION_ITEM('') )"
            ))
        }
    }))
}

fn surface<'a>(
    data: &mut Data,
    placed: impl Into<golf_core::geometry::PlacedOwnerRef<'a, Surface>>,
    tolerance: f64,
) -> Result<Ref> {
    let placed = placed.into();
    let isometry = &placed.isometry;
    match placed.as_geometry() {
        Surface::Plane(_) => {
            let axes = placed_axes(data, isometry, false)?;
            Ok(data.add(format_args!("PLANE('',{axes})")))
        }
        Surface::Cylinder(c) => {
            let axes = placed_axes(data, isometry, false)?;
            Ok(data.add(format_args!(
                "CYLINDRICAL_SURFACE('',{axes},{})",
                finite(c.radius())?
            )))
        }
        Surface::Cone(c) => {
            // STEP's half angle is positive: a cone narrowing up its axis is written about the
            // axis turned over, which keeps its normal.
            let angle = c.half_angle();
            let axes = placed_axes(data, isometry, angle < 0.)?;
            Ok(data.add(format_args!(
                "CONICAL_SURFACE('',{axes},{},{})",
                finite(c.radius())?,
                finite(angle.abs())?
            )))
        }
        Surface::Sphere(s) => {
            let axes = placed_axes(data, isometry, false)?;
            Ok(data.add(format_args!(
                "SPHERICAL_SURFACE('',{axes},{})",
                finite(s.radius())?
            )))
        }
        Surface::Torus(t) => {
            let axes = placed_axes(data, isometry, false)?;
            Ok(data.add(format_args!(
                "TOROIDAL_SURFACE('',{axes},{},{})",
                finite(t.major_radius())?,
                finite(t.minor_radius())?
            )))
        }
        Surface::Nurbs(n) => {
            let closed = [n.spline().u_knots(), n.spline().v_knots()].map(|k| k.is_closed());
            b_spline_surface(data, n.spline(), isometry, closed)
        }
        Surface::Revolution(r) => {
            // The profile is the surface at u = 0, in the xz plane: its distance from the axis
            // along x and its height along z.
            let d = r.placed().rotation() * Vector2::X;
            let (x, y) = (Vector3::new(d.x, 0., d.y), Vector3::new(-d.y, 0., d.x));
            let shift = r.placed().translation();
            let in_xz = Isometry3::from_parts(
                Vector3::new(shift.x, 0., shift.y),
                Rotation3::from_mat3(&Matrix3::from_cols(x, y, x.cross(y))),
            );
            let exact = match r.profile().in_xy_plane() {
                Ok(profile) => exact_curve(
                    data,
                    &profile,
                    &isometry
                        .compose(Rigid::new(in_xz).map_err(GeometryError::from)?)
                        .map_err(GeometryError::from)?,
                )?,
                Err(_) => None,
            };
            let curve = match exact {
                Some(curve) => curve,
                None => {
                    let profile = |v: f64| isometry * placed.geometry.point(UVmm::new(0., v));
                    let span = r.profile().span();
                    approximated_curve(data, profile, (Umm(0.), Umm(span)), tolerance)?
                }
            };
            let origin = point(data, &(isometry * Point3::ZERO))?;
            let axis = direction(data, &(isometry.rotation() * Vector3::Z))?;
            let placement = data.add(format_args!("AXIS1_PLACEMENT('',{origin},{axis})"));
            Ok(data.add(format_args!(
                "SURFACE_OF_REVOLUTION('',{curve},{placement})"
            )))
        }
        Surface::Loft(l) => {
            let (nurbs, error) = loft_nurbs(l, FIT_SHARE * tolerance)?;
            data.approximated(error);
            b_spline_surface(data, &nurbs, isometry, [false; 2])
        }
        Surface::Extrusion(e) => {
            // The swept curve is the surface at v = 0.
            let exact = match e.profile() {
                Some((profile, at)) => exact_curve(
                    data,
                    &profile,
                    &isometry
                        .compose(Rigid::new(at).map_err(GeometryError::from)?)
                        .map_err(GeometryError::from)?,
                )?,
                None => None,
            };
            let curve = match exact {
                Some(curve) => curve,
                None => {
                    let section = |u: f64| isometry * placed.geometry.point(UVmm::new(u, 0.));
                    let span = e.section().span();
                    approximated_curve(data, section, (Umm(0.), Umm(span)), tolerance)?
                }
            };
            let along = direction(data, &(isometry.rotation() * Vector3::Z))?;
            let vector = data.add(format_args!("VECTOR('',{along},1.)"));
            Ok(data.add(format_args!(
                "SURFACE_OF_LINEAR_EXTRUSION('',{curve},{vector})"
            )))
        }
        Surface::Mesh(_) => Err(WriteError::Unsupported(Unsupported::MeshFaceBesideOthers)),
        Surface::Sweep(s) => {
            fitted_surface(data, placed.geometry, s.rectangle(), isometry, tolerance)
        }
        Surface::Helicoid(s) => {
            fitted_surface(data, placed.geometry, s.rectangle(), isometry, tolerance)
        }
        Surface::Offset(s) if covers_base(s) => {
            let base = Placed::new(s.base().as_ref().clone(), *isometry);
            let basis = surface(data, &base, tolerance)?;
            Ok(data.add(format_args!(
                "OFFSET_SURFACE('',{basis},{},.U.)",
                finite(s.distance())?
            )))
        }
        Surface::Offset(s) => {
            fitted_surface(data, placed.geometry, s.rectangle(), isometry, tolerance)
        }
    }
}

/// Whether an offset's rectangle is the whole of its base, as `OFFSET_SURFACE` takes it: a
/// NURBS's domain, or a period of each of a torus's parameters.
fn covers_base(offset: &golf_core::geometry::Offset) -> bool {
    let [lo, hi] = offset.rectangle();
    match offset.base().as_ref() {
        Surface::Nurbs(n) => {
            let (min, max) = n.spline().domain();
            lo.0 == min && hi.0 == max
        }
        Surface::Torus(t) => t.periods().iter().enumerate().all(|(axis, period)| {
            period.is_some_and(|period| {
                golf_spaces::rounding::is_whole_period(lo.0[axis], hi.0[axis], period)
            })
        }),
        _ => false,
    }
}

/// The loft as a B-spline surface, and the furthest it can be from the loft: each section fitted on
/// the same breaks, doubled until every one is within `tolerance` over the most the loft's
/// spline in `v` multiplies a section's error by, and in `v` a line between two sections or the
/// loft's own spline.
fn loft_nurbs(
    loft: &golf_core::geometry::Loft,
    tolerance: f64,
) -> Result<(golf_core::nurbs::SplineSurface, f64)> {
    // Each control point in `v` is a sum of the sections times weights, so a section's error
    // reaches the surface times the largest sum of the weights' sizes.
    let gain = match loft.v_spline() {
        None => 1.,
        Some(spline) => spline
            .inverse
            .row_iter()
            .map(|row| row.iter().map(|w| w.abs()).sum::<f64>())
            .fold(1., f64::max),
    };
    let tolerance = tolerance / gain;
    let length = loft.length();
    let mut spans = FIRST_SPANS;
    let (u_knots, rows, worst) = loop {
        let count = spans * POINTS_PER_SPAN;
        let part = |k: usize, of: usize| match k == of {
            true => length,
            false => length * k as f64 / of as f64,
        };
        let breaks = (0..=spans).map(|k| part(k, spans)).collect::<Vec<_>>();
        let mut worst = 0f64;
        let mut rows = Vec::new();
        let mut knots = None;
        for &v in loft.v() {
            let at = |u: f64| loft.point(UVmm::new(u, v));
            let points = (0..=count)
                .map(|k| (part(k, count), at(part(k, count))))
                .collect::<Vec<_>>();
            let (fitted, isometry) = NurbsCurve::fit_and_standardised(&breaks, &points)?;
            for k in 0..count {
                for f in CHECKED {
                    let u = part(k, count) + (part(k + 1, count) - part(k, count)) * f;
                    worst = worst.max((isometry * fitted.point(Umm(u)) - at(u)).length());
                }
            }
            knots = Some(fitted.spline().knots().clone());
            rows.push(
                fitted
                    .spline()
                    .control_points()
                    .map(|p| isometry * p)
                    .collect::<Vec<_>>(),
            );
        }
        if worst <= tolerance {
            break (knots.ok_or(WriteError::Fit)?, rows, worst);
        }
        if spans >= MOST_SPANS {
            return Err(WriteError::Fit);
        }
        spans *= 2;
    };
    let v = loft.v();
    let (v_knots, columns) = match loft.v_spline() {
        None => (
            golf_core::nurbs::KnotVector::new(vec![v[0], v[0], v[1], v[1]], 1, false)
                .map_err(|_| WriteError::Fit)?,
            rows,
        ),
        Some(spline) => {
            let n = rows.len();
            let control = (0..n)
                .map(|k| {
                    (0..rows[0].len())
                        .map(|i| {
                            (0..n)
                                .map(|j| rows[j][i] * spline.inverse[(k, j)])
                                .sum::<Vector3>()
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            (spline.knots.clone(), control)
        }
    };
    // u-major: every v for each u.
    let net = (0..columns[0].len())
        .flat_map(|i| columns.iter().map(move |row| row[i]))
        .collect::<Vec<_>>();
    let surface = golf_core::nurbs::SplineSurface::new(u_knots, v_knots, net, None)
        .map_err(|_| WriteError::Fit)?;
    Ok((surface, worst * gain))
}

/// A sweep or an offset over `range` as a B-spline fitted within [`FIT_SHARE`] of `tolerance`,
/// counted as approximated. It is written closed along a parameter whose range is a period of the
/// surface where the first and last rows of its control points are within that share of each other.
fn fitted_surface(
    data: &mut Data,
    surface: &Surface,
    range: [UVmm; 2],
    isometry: &Rigid<Isometry<3>>,
    tolerance: f64,
) -> Result<Ref> {
    let share = FIT_SHARE * tolerance;
    let options = golf_surfacing::SurfaceFitOptions {
        tolerance: share,
        ..Default::default()
    };
    let (fitted, error) = golf_surfacing::fit_surface(surface, range, &options)?;
    data.approximated(error);
    let (lo, hi) = fitted.domain();
    let (nu, nv) = fitted.counts();
    let net = fitted.homogeneous();
    let closed = std::array::from_fn(|axis| {
        surface.periods()[axis].is_some_and(|period| {
            let whole = golf_spaces::rounding::is_whole_period(lo[axis], hi[axis], period);
            let count = if axis == 0 { nv } else { nu };
            whole
                && (0..count).all(|i| {
                    // The control points at the two ends of row or column `i`.
                    let (a, b) = match axis {
                        0 => (i, (nu - 1) * nv + i),
                        _ => (i * nv, i * nv + nv - 1),
                    };
                    (net[a].point() - net[b].point()).length() <= share
                })
        })
    });
    b_spline_surface(data, &fitted, isometry, closed)
}

/// `surface` placed by `isometry`, written closed along each parameter where `closed` says.
fn b_spline_surface(
    data: &mut Data,
    surface: &golf_core::nurbs::SplineSurface,
    isometry: &Rigid<Isometry<3>>,
    closed: [bool; 2],
) -> Result<Ref> {
    let [u_closed, v_closed] = closed.map(boolean);
    let (u_count, v_count) = surface.counts();
    let homogeneous = surface.homogeneous();
    let (u_knots, v_knots) = (surface.u_knots(), surface.v_knots());
    let (p, q) = (u_knots.degree(), v_knots.degree());
    if u_knots.knots().len() != u_count + p + 1 || v_knots.knots().len() != v_count + q + 1 {
        return Err(WriteError::Unsupported(Unsupported::UnclampedNurbsSurface));
    }
    let mut rows = Vec::with_capacity(u_count);
    for i in 0..u_count {
        let row = (0..v_count)
            .map(|j| point(data, &(isometry * homogeneous[i * v_count + j].point())))
            .collect::<Result<Vec<_>>>()?;
        rows.push(row);
    }
    let rows = rows.iter().map(|row| List(row)).collect::<Vec<_>>();
    let rows = List(&rows);
    let (uc, uv) = multiplicities(u_knots.knots());
    let (vc, vv) = multiplicities(v_knots.knots());
    let knots = format!(
        "{},{},{},{}",
        List(&uc),
        List(&vc),
        reals(&uv)?,
        reals(&vv)?
    );
    Ok(match surface.is_rational() {
        false => data.add(format_args!(
            "B_SPLINE_SURFACE_WITH_KNOTS('',{p},{q},{rows},.UNSPECIFIED.,{u_closed},{v_closed},.F.,\
             {knots},.UNSPECIFIED.)"
        )),
        true => {
            let weights = (0..u_count)
                .map(|i| {
                    reals(
                        &(0..v_count)
                            .map(|j| homogeneous[i * v_count + j].weight)
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Result<Vec<_>>>()?
                .join(",");
            data.add(format_args!(
                "( BOUNDED_SURFACE() B_SPLINE_SURFACE({p},{q},{rows},.UNSPECIFIED.,{u_closed},\
                 {v_closed},.F.) \
                 B_SPLINE_SURFACE_WITH_KNOTS({knots},.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() \
                 RATIONAL_B_SPLINE_SURFACE(({weights})) REPRESENTATION_ITEM('') SURFACE() )"
            ))
        }
    })
}
