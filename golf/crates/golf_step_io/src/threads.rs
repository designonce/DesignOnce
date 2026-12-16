/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Threads a file gives, read into thread notes on the faces of the parts read: golf's own
//! attribute on a thread's faces, AP242 hole and thread callouts, and CATIA's thread cylinders.

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::geometry::Surface;
use golf_core::part::FaceKey;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_core::part::ThreadBound;
use golf_core::part::ThreadEnd;
use golf_core::part::ThreadNote;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_step::Entity;
use golf_step::Id;
use golf_step::StepData;
use golf_step::Value;
use golf_threads::Hand;
use golf_threads::Side;
use golf_threads::Spec;

use crate::error::Problem;
use crate::error::ReadWarning;
use crate::error::problem;
use crate::geometry::Geometry;
use crate::units::length_unit;
use crate::units::representation_units;

/// The name of the property golf writes for each thread, and of its item that holds the thread's
/// designation.
pub(crate) const THREAD: &str = "thread";

/// How far a thread's size in a file may be from the size a standard lists, in millimetres: CAD
/// programs write sizes to a hundredth of a millimetre. A callout's nominal diameter must be its
/// designation's within it, and a thread cylinder's diameter is rounded to it before its metric
/// size is looked up.
pub const SIZE_ROUNDING: f64 = 0.01;

/// The start of the name CATIA gives the curve set that shows a thread.
const THREAD_CYLINDER: &str = "Thread Cylinder";

/// Whether `entity` is the curve set golf writes at the ends of a thread's band, which the
/// reader leaves out: the thread is read from its attribute.
pub(crate) fn band_circles(entity: &Entity) -> bool {
    entity
        .record("GEOMETRIC_CURVE_SET")
        .is_some_and(|r| r.string(0).ok() == Some(THREAD))
}

/// A thread the file gives, before it is placed on the faces of a part read.
pub(crate) struct Source {
    /// The instance a warning about it names.
    pub id: Id,
    kind: Kind,
}

enum Kind {
    /// golf's own attribute: the whole note, on the faces it names.
    Note { faces: Vec<Id>, note: ThreadNote },
    /// A designation on faces, from a callout or an attribute that gives no more: one thread for
    /// each cylinder among them, from its open end, `depth` millimetres long or the cylinder's
    /// whole length.
    Callout {
        faces: Vec<Id>,
        spec: Spec,
        depth: Option<f64>,
    },
    /// CATIA's thread cylinder: from `start` on its axis, along unit `z` for `depth`
    /// millimetres, with its nominal `radius`, matched to a coaxial hole of the representations
    /// `near`, or of any where that is empty.
    Cylinder {
        start: Point3,
        z: Vector3,
        x: Vector3,
        radius: f64,
        depth: f64,
        spec: Spec,
        near: HashSet<Id>,
    },
}

/// Text an annotation or callout gives about a shape aspect.
pub(crate) struct CalloutText {
    /// The items the aspect identifies, faces among them.
    pub items: Vec<Id>,
    pub text: String,
}

/// Every thread the file gives, with a warning for each that names a thread golf cannot read, and
/// every text the file's annotations and callouts give about shape aspects.
pub(crate) fn sources(
    data: &StepData,
    max_length: f64,
) -> (Vec<Source>, Vec<CalloutText>, Vec<ReadWarning>) {
    let index = Index::new(data);
    let texts = index.callout_texts();
    let mut sources = Vec::new();
    let mut warnings = Vec::new();
    let mut push = |id: Id, kind: Result<Option<Kind>, Problem>| match kind {
        Ok(Some(kind)) => sources.push(Source { id, kind }),
        Ok(None) => {}
        Err(error) => warnings.push(problem(id, error)),
    };
    for definition in data.all("PROPERTY_DEFINITION") {
        push(definition.id, index.attribute(definition, max_length));
    }
    let mut cylinder_specs = HashMap::new();
    for size in data.all("DIMENSIONAL_SIZE") {
        push(size.id, index.callout(size, &mut cylinder_specs));
    }
    for set in data.all("GEOMETRIC_CURVE_SET") {
        push(set.id, index.cylinder(set, &cylinder_specs, max_length));
    }
    (sources, texts, warnings)
}

/// The links between instances that thread sources follow, from the instance linked to.
struct Index<'a> {
    data: &'a StepData,
    /// The representations of each property definition, shape definition or dimension.
    representations: HashMap<Id, Vec<Id>>,
    /// The property definitions of each shape aspect or other definition.
    properties: HashMap<Id, Vec<Id>>,
    /// The representation items each shape aspect identifies.
    usages: HashMap<Id, Vec<Id>>,
    /// The aspects each composite aspect relates to its members.
    members: HashMap<Id, Vec<Id>>,
    /// The presentations of each annotated definition.
    callouts: HashMap<Id, Vec<Id>>,
    /// The validation texts of each annotation or definition.
    texts: HashMap<Id, Vec<&'a str>>,
    /// The thickness of each shape aspect a hole callout sizes, in millimetres.
    depths: HashMap<Id, f64>,
}

impl<'a> Index<'a> {
    fn new(data: &'a StepData) -> Self {
        let pairs = |names: &[&str], from: usize, to: usize| {
            let mut map: HashMap<Id, Vec<Id>> = HashMap::new();
            for name in names {
                for entity in data.all(name) {
                    if let Some(record) = entity.record(name)
                        && let (Ok(a), Ok(b)) = (record.reference(from), record.reference(to))
                    {
                        map.entry(a).or_default().push(b);
                    }
                }
            }
            map
        };
        let mut index = Index {
            data,
            representations: pairs(
                &[
                    "PROPERTY_DEFINITION_REPRESENTATION",
                    "SHAPE_DEFINITION_REPRESENTATION",
                    "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION",
                ],
                0,
                1,
            ),
            properties: HashMap::new(),
            usages: pairs(
                &[
                    "GEOMETRIC_ITEM_SPECIFIC_USAGE",
                    "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
                ],
                2,
                4,
            ),
            members: pairs(
                &[
                    "SHAPE_ASPECT_RELATIONSHIP",
                    "FEATURE_COMPONENT_RELATIONSHIP",
                ],
                2,
                3,
            ),
            callouts: pairs(
                &[
                    "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
                    "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER",
                ],
                2,
                4,
            ),
            texts: HashMap::new(),
            depths: HashMap::new(),
        };
        for definition in data.all("PROPERTY_DEFINITION") {
            let Some(record) = definition.record("PROPERTY_DEFINITION") else {
                continue;
            };
            let Ok(of) = record.reference(2) else {
                continue;
            };
            index.properties.entry(of).or_default().push(definition.id);
            if record.string(0).ok() != Some("pmi validation property") {
                continue;
            }
            // A presentation's text is a property of the presentation within its model.
            let of = data
                .get(of)
                .and_then(|e| e.record("CHARACTERIZED_ITEM_WITHIN_REPRESENTATION"))
                .and_then(|r| r.reference(2).ok())
                .unwrap_or(of);
            let texts = index
                .items_of(definition.id)
                .filter_map(|item| data.get(item)?.record("DESCRIPTIVE_REPRESENTATION_ITEM"))
                .filter(|r| r.string(0).ok() == Some("equivalent unicode string"))
                .filter_map(|r| r.string(1).ok())
                .collect::<Vec<_>>();
            index.texts.entry(of).or_default().extend(texts);
        }
        for size in data.all("DIMENSIONAL_SIZE") {
            if let Some(record) = size.record("DIMENSIONAL_SIZE")
                && record.string(1).ok() == Some("thickness")
                && let Ok(aspect) = record.reference(0)
                && let Some(depth) = index.size(size.id)
            {
                index.depths.insert(aspect, depth);
            }
        }
        index
    }

    /// The items of every representation of `definition`.
    fn items_of(&self, definition: Id) -> impl Iterator<Item = Id> + '_ {
        self.representations
            .get(&definition)
            .into_iter()
            .flatten()
            .flat_map(|&representation| self.items(representation))
    }

    /// The items of representation `representation`.
    fn items(&self, representation: Id) -> Vec<Id> {
        self.data
            .get(representation)
            .and_then(|e| e.records.iter().find_map(|r| r.references(1).ok()))
            .unwrap_or_default()
    }

    /// The value of dimension `dimension`, in millimetres: its item named `nominal value`, or
    /// else its first length.
    fn size(&self, dimension: Id) -> Option<f64> {
        let items = self.items_of(dimension).collect::<Vec<_>>();
        let named = items.iter().copied().find(|&item| {
            self.data
                .get(item)
                .and_then(|e| e.record("REPRESENTATION_ITEM"))
                .and_then(|r| r.string(0).ok())
                == Some("nominal value")
        });
        named
            .into_iter()
            .chain(items)
            .find_map(|item| length(self.data, self.data.get(item)?))
    }

    /// The items `aspect` identifies, with those of the aspects it groups.
    fn aspect_items(&self, aspect: Id) -> Vec<Id> {
        let mut seen = HashSet::new();
        let mut stack = vec![aspect];
        let mut items = Vec::new();
        while let Some(aspect) = stack.pop() {
            if !seen.insert(aspect) {
                continue;
            }
            items.extend(self.usages.get(&aspect).into_iter().flatten());
            stack.extend(self.members.get(&aspect).into_iter().flatten());
        }
        items
    }

    /// Each text of an annotated definition, or of its presentations, with the items of the shape
    /// aspect it is about: the definition itself, or the aspect a size measures.
    fn callout_texts(&self) -> Vec<CalloutText> {
        let definitions = self
            .texts
            .keys()
            .chain(self.callouts.keys())
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        for definition in definitions {
            let aspect = self
                .data
                .get(definition)
                .and_then(|e| e.record("DIMENSIONAL_SIZE"))
                .and_then(|r| r.reference(0).ok())
                .unwrap_or(definition);
            let items = self.aspect_items(aspect);
            if items.is_empty() {
                continue;
            }
            let presentations = self.callouts.get(&definition).into_iter().flatten();
            for text in std::iter::once(&definition)
                .chain(presentations)
                .flat_map(|annotated| self.texts.get(annotated).into_iter().flatten())
            {
                if seen.insert((aspect, *text)) {
                    found.push(CalloutText {
                        items: items.clone(),
                        text: (*text).to_owned(),
                    });
                }
            }
        }
        found
    }

    /// golf's attribute `definition`, a property named [`THREAD`] of a shape aspect: the note it
    /// holds, or where it gives only a designation, the thread that names. `None` for any other
    /// property.
    fn attribute(&self, definition: &Entity, max_length: f64) -> Result<Option<Kind>, Problem> {
        let Some(record) = definition.record("PROPERTY_DEFINITION") else {
            return Ok(None);
        };
        let (Ok(THREAD), Ok(aspect)) = (record.string(0), record.reference(2)) else {
            return Ok(None);
        };
        let Some(&representation) = self
            .representations
            .get(&definition.id)
            .and_then(|r| r.first())
        else {
            return Ok(None);
        };
        let items = self
            .items(representation)
            .into_iter()
            .filter_map(|item| {
                let entity = self.data.get(item)?;
                let name = entity.records.iter().find_map(|r| r.string(0).ok())?;
                Some((name, entity))
            })
            .collect::<HashMap<_, _>>();
        let text = |name: &'static str| {
            items
                .get(name)
                .and_then(|e| e.record("DESCRIPTIVE_REPRESENTATION_ITEM"))
                .and_then(|r| r.string(1).ok())
        };
        let Some(designation) = text(THREAD) else {
            return Ok(None);
        };
        // The aspect's faces, as its shape or as the items it identifies.
        let faces = self
            .properties
            .get(&aspect)
            .into_iter()
            .flatten()
            .filter(|&&property| property != definition.id)
            .flat_map(|&property| self.items_of(property))
            .chain(self.aspect_items(aspect))
            .collect::<Vec<_>>();
        let measure = |name: &'static str| items.get(name).and_then(|e| length(self.data, e));
        let Some(&frame) = items.get("thread frame") else {
            return Ok(Some(Kind::Callout {
                faces,
                spec: Spec::named(designation)?,
                depth: measure("thread length"),
            }));
        };
        let needed = |value: Option<f64>, name: &'static str| {
            value.ok_or_else(|| Problem::ThreadItem(name.to_owned()))
        };
        let words =
            |name: &'static str| text(name).ok_or_else(|| Problem::ThreadItem(name.to_owned()));
        let hand = match words("thread hand")? {
            "right" => Hand::Right,
            "left" => Hand::Left,
            _ => return Err(Problem::ThreadItem("thread hand".to_owned())),
        };
        let starts = items
            .get("thread starts")
            .and_then(|e| e.record("VALUE_REPRESENTATION_ITEM"))
            .and_then(|r| r.param(1).ok()?.as_real())
            .filter(|starts| {
                starts.fract() == 0. && *starts >= 1. && *starts <= f64::from(u32::MAX)
            })
            .ok_or_else(|| Problem::ThreadItem("thread starts".to_owned()))?;
        let spec = match words("thread size")? {
            "listed" => Spec::named(designation)?,
            "iso metric form" => {
                let spec = Spec::iso_form(
                    needed(
                        measure("thread nominal diameter"),
                        "thread nominal diameter",
                    )?,
                    needed(measure("thread pitch"), "thread pitch")?,
                )?
                .with_starts(starts as u32)?;
                let spec = match hand {
                    Hand::Right => spec,
                    Hand::Left => spec.left_handed(),
                };
                match text("thread class") {
                    Some(class) => spec.with_class(class)?,
                    None => spec,
                }
            }
            _ => return Err(Problem::ThreadItem("thread size".to_owned())),
        };
        let spec = match measure("thread allowance") {
            Some(allowance) => spec.with_allowance(allowance)?,
            None => spec,
        };
        let side = match words("thread side")? {
            "external" => Side::External,
            "internal" => Side::Internal,
            _ => return Err(Problem::ThreadItem("thread side".to_owned())),
        };
        let geometry = Geometry {
            data: self.data,
            units: representation_units(self.data, representation),
            tolerance: golf_core::part::BASE_TOLERANCE,
            max_length,
            search_limit: golf_core::geometry::SEARCH_LIMIT,
        };
        let axes = geometry.axes(frame.id).map_err(|warning| warning.problem)?;
        let frame =
            Rigid::new(axes.isometry()?).map_err(golf_core::geometry::GeometryError::from)?;
        let bound = |name: &'static str, kind: &'static str| -> Result<ThreadBound, Problem> {
            let at = needed(measure(name), name)?;
            match text(kind) {
                Some("fixed") => Ok(ThreadBound::At(at)),
                Some("cylinder end") => Ok(ThreadBound::End(at)),
                _ => Err(Problem::ThreadItem(kind.to_owned())),
            }
        };
        let end = |name: &'static str| match text(name) {
            None => Ok(None),
            Some("through") => Ok(Some(ThreadEnd::Through)),
            Some("run out") => Ok(Some(ThreadEnd::RunOut)),
            Some("chamfer") => Ok(Some(ThreadEnd::Chamfer)),
            Some(_) => Err(Problem::ThreadItem(name.to_owned())),
        };
        Ok(Some(Kind::Note {
            faces,
            note: ThreadNote {
                faces: Vec::new(),
                spec,
                side,
                frame,
                radius: needed(measure("thread radius"), "thread radius")?,
                band: [
                    bound("thread start", "thread start bound")?,
                    bound("thread stop", "thread stop bound")?,
                ],
                ends: [end("thread start end")?, end("thread stop end")?],
                phase: needed(measure("thread phase"), "thread phase")?,
            },
        }))
    }

    /// The thread of `size`, an AP242 diameter dimension, where its validation text names one.
    /// Thread cylinders it sizes take its spec in `cylinder_specs`.
    fn callout(
        &self,
        size: &Entity,
        cylinder_specs: &mut HashMap<Id, Spec>,
    ) -> Result<Option<Kind>, Problem> {
        let Some(record) = size.record("DIMENSIONAL_SIZE") else {
            return Ok(None);
        };
        let (Ok(aspect), Ok("diameter")) = (record.reference(0), record.string(1)) else {
            return Ok(None);
        };
        let annotated = [size.id, aspect]
            .into_iter()
            .flat_map(|definition| {
                std::iter::once(definition).chain(
                    self.callouts
                        .get(&definition)
                        .into_iter()
                        .flatten()
                        .copied(),
                )
            })
            .collect::<Vec<_>>();
        let mut texts = annotated
            .iter()
            .flat_map(|annotated| self.texts.get(annotated).into_iter().flatten());
        let Some(spec) = texts.find_map(|text| designation_in(text)) else {
            return Ok(None);
        };
        if let Some(nominal) = self.size(size.id) {
            let major = spec.basic_diameters(Side::External).major;
            if (major - nominal).abs() > SIZE_ROUNDING {
                return Err(Problem::ThreadNominal {
                    designation: spec.callout(),
                    nominal,
                });
            }
        }
        let (sets, faces): (Vec<_>, Vec<_>) =
            self.aspect_items(aspect).into_iter().partition(|&item| {
                self.data
                    .get(item)
                    .and_then(|e| e.record("GEOMETRIC_CURVE_SET"))
                    .and_then(|r| r.string(0).ok())
                    .is_some_and(|name| name.starts_with(THREAD_CYLINDER))
            });
        for set in sets {
            cylinder_specs.insert(set, spec);
        }
        Ok((!faces.is_empty()).then(|| Kind::Callout {
            faces,
            spec,
            depth: self.depths.get(&aspect).copied(),
        }))
    }

    /// CATIA's thread cylinder `set`: a circle at the thread's start with its nominal radius, and
    /// a line along its axis as long as it is deep. Its spec is the callout's that sizes it, or
    /// else the coarse metric thread of its diameter.
    fn cylinder(
        &self,
        set: &Entity,
        cylinder_specs: &HashMap<Id, Spec>,
        max_length: f64,
    ) -> Result<Option<Kind>, Problem> {
        let Some(record) = set.record("GEOMETRIC_CURVE_SET") else {
            return Ok(None);
        };
        if !record
            .string(0)
            .is_ok_and(|name| name.starts_with(THREAD_CYLINDER))
        {
            return Ok(None);
        }
        let representations = self
            .data
            .entities()
            .filter(|e| {
                e.records.iter().any(|r| {
                    r.name.ends_with("REPRESENTATION")
                        && r.references(1).is_ok_and(|items| items.contains(&set.id))
                })
            })
            .map(|e| e.id)
            .collect::<Vec<_>>();
        let units = representations
            .first()
            .map_or_else(Default::default, |&r| representation_units(self.data, r));
        let geometry = Geometry {
            data: self.data,
            units,
            tolerance: golf_core::part::BASE_TOLERANCE,
            max_length,
            search_limit: golf_core::geometry::SEARCH_LIMIT,
        };
        let read = |warning: ReadWarning| warning.problem;
        let mut circle = None;
        let mut line = None;
        for element in record.references(1)? {
            let entity = self.data.entity(element)?;
            let (basis, trims) = match entity.record("TRIMMED_CURVE") {
                Some(trimmed) => (
                    self.data.entity(trimmed.reference(1)?)?,
                    Some([2, 3].map(|i| parameter(trimmed.param(i).ok()))),
                ),
                None => (entity, None),
            };
            if let Some(found) = basis.record("CIRCLE") {
                let axes = geometry.axes(found.reference(1)?).map_err(read)?;
                circle = Some((axes, found.real(2)? * units.length));
            } else if let Some(found) = basis.record("LINE")
                && let Some([Some(from), Some(to)]) = trims
            {
                let origin = geometry.point3(found.reference(1)?).map_err(read)?;
                let along = geometry.vector(found.reference(2)?).map_err(read)?;
                line = Some((origin + along * from, origin + along * to));
            }
        }
        let (Some((axes, radius)), Some((a, b))) = (circle, line) else {
            return Err(Problem::ThreadItem("circle and line".to_owned()));
        };
        let depth_of = |p: Point3| (p - axes.origin).dot(axes.z);
        let (near, far) = match depth_of(a).abs() <= depth_of(b).abs() {
            true => (a, b),
            false => (b, a),
        };
        let z = (far - near)
            .try_normalize_over(rounding::of(rounding::size_of([near, far])))
            .ok_or(Problem::LineDirection)?;
        let start = axes.origin + z * (near - axes.origin).dot(z);
        let spec = match cylinder_specs.get(&set.id) {
            Some(&spec) => spec,
            None => Spec::metric_coarse((2. * radius / SIZE_ROUNDING).round() * SIZE_ROUNDING)?,
        };
        Ok(Some(Kind::Cylinder {
            start,
            z,
            x: axes.x,
            radius,
            depth: (far - start).dot(z),
            spec,
            near: self.joined(&representations),
        }))
    }

    /// `representations` and every representation joined to them without a transformation.
    fn joined(&self, representations: &[Id]) -> HashSet<Id> {
        let mut joined: HashMap<Id, Vec<Id>> = HashMap::new();
        let mut relationships = self.data.all("REPRESENTATION_RELATIONSHIP");
        relationships.extend(self.data.all("SHAPE_REPRESENTATION_RELATIONSHIP"));
        relationships.extend(
            self.data
                .all("CONSTRUCTIVE_GEOMETRY_REPRESENTATION_RELATIONSHIP"),
        );
        for relationship in relationships {
            if relationship.is("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") {
                continue;
            }
            if let Some((a, b)) = relationship
                .records
                .iter()
                .find_map(|r| Some((r.reference(2).ok()?, r.reference(3).ok()?)))
            {
                joined.entry(a).or_default().push(b);
                joined.entry(b).or_default().push(a);
            }
        }
        let mut seen = HashSet::new();
        let mut stack = representations.to_vec();
        while let Some(representation) = stack.pop() {
            if seen.insert(representation) {
                stack.extend(joined.get(&representation).into_iter().flatten());
            }
        }
        seen
    }
}

/// A trim given as a parameter value.
fn parameter(trim: Option<&Value>) -> Option<f64> {
    trim?.as_list()?.iter().find_map(|value| match value {
        Value::Typed(name, value) if name == "PARAMETER_VALUE" => value.as_real(),
        _ => None,
    })
}

/// A length measure item's value, in millimetres: a `MEASURE_REPRESENTATION_ITEM`, or a complex
/// instance whose `MEASURE_WITH_UNIT` holds it.
fn length(data: &StepData, item: &Entity) -> Option<f64> {
    let (value, unit) = match item.simple() {
        Some(record) if record.name == "MEASURE_REPRESENTATION_ITEM" => {
            (record.real(1).ok()?, record.reference(2).ok()?)
        }
        _ => {
            let record = item.record("MEASURE_WITH_UNIT")?;
            (record.real(0).ok()?, record.reference(1).ok()?)
        }
    };
    Some(value * length_unit(data, unit)?)
}

/// The first thread designation in `text`, a callout's, as
/// [`Designation::find_in`](golf_threads::Designation::find_in) finds them.
fn designation_in(text: &str) -> Option<Spec> {
    golf_threads::Designation::find_in(text)
        .first()
        .map(|&designation| Spec::from(designation))
}

/// The cylinder a face of a part lies on, in the part's frame.
struct Bore {
    key: FaceKey,
    axis: golf_core::geometry::Axis,
    x: Vector3,
    radius: f64,
    side: Side,
    tolerance: f64,
}

impl Bore {
    /// The cylinder of face `key`; `None` for a face on another surface.
    fn of(part: &Part, key: FaceKey) -> Result<Option<Self>, Problem> {
        let face = part.face(key).map_err(OperationError::from)?;
        let surface = face.surface().map_err(OperationError::from)?;
        let Surface::Cylinder(cylinder) = surface.as_geometry() else {
            return Ok(None);
        };
        let rotation = surface.isometry.rotation();
        Ok(Some(Bore {
            key,
            axis: golf_core::geometry::Axis::new(
                surface.isometry * Point3::ZERO,
                rotation * Vector3::Z,
            )?,
            x: rotation * Vector3::X,
            radius: cylinder.radius(),
            side: match face.same_sense() {
                true => Side::External,
                false => Side::Internal,
            },
            tolerance: face.tolerance(),
        }))
    }

    /// Whether `other` lies on the same cylinder, within `tolerance` and the faces' own.
    fn same_cylinder(&self, other: &Bore, tolerance: f64) -> bool {
        let tolerance = tolerance.max(self.tolerance).max(other.tolerance);
        let along = other.axis.direction() * (self.radius + other.radius);
        self.side == other.side
            && (self.radius - other.radius).abs() <= tolerance
            && self.axis.distance_to(other.axis.origin()) <= tolerance
            && self.axis.distance_to(other.axis.origin() + along) <= tolerance
    }
}

/// Adds to `part` the notes of the `sources` that lie on its faces, read from the file's faces
/// `faces` in the representation `representation`, with `tolerance` the file's. Gives the indices
/// of the sources that lie on its faces, placed or not, and a warning for each that names its
/// faces and cannot be placed on them.
pub(crate) fn place(
    part: &mut Part,
    sources: &[Source],
    faces: &HashMap<Id, FaceKey>,
    representation: Option<Id>,
    tolerance: f64,
) -> Result<(Vec<usize>, Vec<ReadWarning>), Problem> {
    let mut notes = Vec::new();
    let mut placed = Vec::new();
    let mut warnings = Vec::new();
    let bores = bores(part)?;
    for (i, source) in sources.iter().enumerate() {
        let found = match &source.kind {
            Kind::Note { faces: ids, note } => {
                let keys = ids
                    .iter()
                    .filter_map(|id| faces.get(id).copied())
                    .collect::<Vec<_>>();
                match keys.is_empty() {
                    true => continue,
                    false => Ok(vec![ThreadNote {
                        faces: keys,
                        ..note.clone()
                    }]),
                }
            }
            Kind::Callout {
                faces: ids,
                spec,
                depth,
            } => {
                let keys = ids
                    .iter()
                    .filter_map(|id| faces.get(id).copied())
                    .collect::<HashSet<_>>();
                if keys.is_empty() {
                    continue;
                }
                let holes = bores.iter().filter(|bore| keys.contains(&bore.key));
                callout_notes(part, holes, *spec, *depth, tolerance)
            }
            Kind::Cylinder {
                start,
                z,
                x,
                radius,
                depth,
                spec,
                near,
            } => {
                if !near.is_empty() && representation.is_none_or(|r| !near.contains(&r)) {
                    continue;
                }
                let holes = holes_along(&bores, *start, |_| *z * *depth, *radius, tolerance);
                let Some(&first) = holes.first() else {
                    continue;
                };
                let keys = holes.iter().map(|bore| bore.key).collect();
                cylinder_note(
                    part,
                    first,
                    keys,
                    (*start, *z, *x),
                    *depth,
                    *spec,
                    tolerance,
                )
                .map(|note| vec![note])
            }
        };
        match found {
            Ok(found) if found.is_empty() => {}
            Ok(found) => {
                placed.push(i);
                notes.extend(found);
            }
            Err(error) => {
                placed.push(i);
                warnings.push(problem(source.id, error));
            }
        }
    }
    record(part, notes)?;
    Ok((placed, warnings))
}

/// Adds `notes` to `part` in one edit.
fn record(part: &mut Part, notes: Vec<ThreadNote>) -> Result<(), OperationError> {
    if notes.is_empty() {
        return Ok(());
    }
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        for note in notes {
            let faces = note
                .faces
                .iter()
                .map(|&key| batch.face(key))
                .collect::<Result<Vec<_>, _>>()?;
            batch.add_thread(note, &faces, Vec::new())?;
        }
        batch.materialize().map(|_| ())
    })?;
    Ok(())
}

/// The bores among `bores` inside holes no wider than `radius` whose axes pass through `start`
/// and `start` moved by `along` the bore, within `tolerance` and each bore's own.
fn holes_along(
    bores: &[Bore],
    start: Point3,
    along: impl Fn(&Bore) -> Vector3,
    radius: f64,
    tolerance: f64,
) -> Vec<&Bore> {
    bores
        .iter()
        .filter(|bore| {
            let tolerance = tolerance.max(bore.tolerance);
            bore.side == Side::Internal
                && bore.radius <= radius + tolerance
                && bore.axis.distance_to(start) <= tolerance
                && bore.axis.distance_to(start + along(bore)) <= tolerance
        })
        .collect()
}

/// A thread another reader found on some faces of a part, which [`add_threads`] records.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundThread {
    /// The faces the thread lies on, each a face of the part.
    pub faces: Vec<FaceKey>,
    /// The thread.
    pub spec: Spec,
    /// How far the thread runs from its cylinder's open end, in millimetres; `None` for the
    /// cylinder's whole length.
    pub depth: Option<f64>,
}

/// Records each of `threads` on `part` as [`read`](crate::read) records the thread a hole callout
/// names: a thread note on each cylinder among its faces, from the cylinder's open end.
/// `tolerance` is the file's, in millimetres. Gives, for each thread, the number of notes recorded,
/// or the problem that left it out: [`Problem::ThreadSide`] where the spec's class is for the
/// other side, [`Problem::ThreadMisfit`] where the spec does not fit a cylinder's diameter, and
/// [`Problem::ThreadNotPlaced`] where no face is on a cylinder.
///
/// # Errors
///
/// [`Problem::Operation`] and [`Problem::Face`] where the part's faces cannot be read or the notes
/// cannot be added.
pub fn add_threads(
    part: &mut Part,
    threads: &[FoundThread],
    tolerance: f64,
) -> Result<Vec<Result<usize, Problem>>, Problem> {
    let bores = bores(part)?;
    let mut notes = Vec::new();
    let found = threads
        .iter()
        .map(|thread| {
            let holes = bores.iter().filter(|bore| thread.faces.contains(&bore.key));
            let made = callout_notes(part, holes, thread.spec, thread.depth, tolerance)?;
            if made.is_empty() {
                return Err(Problem::ThreadNotPlaced);
            }
            let count = made.len();
            notes.extend(made);
            Ok(count)
        })
        .collect();
    record(part, notes)?;
    Ok(found)
}

/// The faces of `part` inside holes whose axis is the line through `start` along unit `z`, within
/// `tolerance` millimetres and each face's own, with the radius of each: the cylinders
/// [`read`](crate::read) places a CATIA thread cylinder on.
///
/// # Errors
///
/// [`Problem::Operation`] and [`Problem::Geometry`] where the part's faces cannot be read.
pub fn holes_on_axis(
    part: &Part,
    start: Point3,
    z: Vector3,
    tolerance: f64,
) -> Result<Vec<(FaceKey, f64)>, Problem> {
    let bores = bores(part)?;
    Ok(holes_along(
        &bores,
        start,
        |bore| z * bore.radius,
        f64::INFINITY,
        tolerance,
    )
    .into_iter()
    .map(|bore| (bore.key, bore.radius))
    .collect())
}

/// The cylinders of `part`'s faces.
fn bores(part: &Part) -> Result<Vec<Bore>, Problem> {
    Ok(part
        .faces()
        .map(|(key, _)| Bore::of(part, key))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect())
}

/// One note for each cylinder among `holes`, from its open end along its axis for `depth`
/// millimetres, or its whole length where it is no longer than that or `depth` is `None`.
fn callout_notes<'b>(
    part: &Part,
    holes: impl Iterator<Item = &'b Bore>,
    spec: Spec,
    depth: Option<f64>,
    tolerance: f64,
) -> Result<Vec<ThreadNote>, Problem> {
    let mut groups: Vec<Vec<&Bore>> = Vec::new();
    for bore in holes {
        match groups
            .iter_mut()
            .find(|group| group[0].same_cylinder(bore, tolerance))
        {
            Some(group) => group.push(bore),
            None => groups.push(vec![bore]),
        }
    }
    groups
        .into_iter()
        .map(|group| {
            let first = group[0];
            if spec.side().is_some_and(|side| side != first.side) {
                return Err(Problem::ThreadSide);
            }
            check_fit(&spec, first, tolerance)?;
            let keys = group.iter().map(|bore| bore.key).collect::<Vec<_>>();
            let axis = golf_core::geometry::typed::Axis::from_raw(first.axis);
            let Some((low, high)) = part.faces_extent_along_axis(keys.iter().copied(), &axis)?
            else {
                return Err(Problem::ThreadNotPlaced);
            };
            let direction = first.axis.direction();
            let from_low = open_at(part, first, &keys, low, -direction, tolerance)?
                || !open_at(part, first, &keys, high, direction, tolerance)?;
            let (at, z) = match from_low {
                true => (low, direction),
                false => (high, -direction),
            };
            let start = first.axis.origin() + direction * at;
            let length = high - low;
            let stop = match depth {
                Some(depth) if depth < length - tolerance.max(first.tolerance) => {
                    ThreadBound::At(depth)
                }
                _ => ThreadBound::End(length),
            };
            Ok(ThreadNote {
                faces: keys,
                spec,
                side: first.side,
                frame: frame(start, z, first.x)?,
                radius: first.radius,
                band: [ThreadBound::End(0.), stop],
                ends: [None; 2],
                phase: 0.,
            })
        })
        .collect()
}

/// Whether the cylinder `bore`'s `faces` are open at the end `at` along its axis: whether a face
/// beside them past that end faces away from them along `outward`, beyond the rounding of its
/// normal.
fn open_at(
    part: &Part,
    bore: &Bore,
    faces: &[FaceKey],
    at: f64,
    outward: Vector3,
    tolerance: f64,
) -> Result<bool, Problem> {
    let tolerance = tolerance.max(bore.tolerance);
    let direction = bore.axis.direction();
    let mut beside = HashSet::new();
    for &key in faces {
        let face = part.face(key).map_err(OperationError::from)?;
        beside.extend(face.neighbors().map_err(OperationError::from)?);
    }
    for key in beside.into_iter().filter(|key| !faces.contains(key)) {
        let face = part.face(key).map_err(OperationError::from)?;
        let Some((uv, point)) = face
            .point_inside()
            .map_err(golf_core::geometry::FaceError::from)?
        else {
            continue;
        };
        let along = (point.raw() - bore.axis.origin()).dot(direction) - at;
        if along * outward.dot(direction) < -tolerance {
            continue;
        }
        // A face along the axis, its normal across it, faces neither way. Both vectors are unit
        // vectors, so their product has the rounding of a sum of three terms of at most 1.
        if let Some(normal) = face.normal(uv).map_err(OperationError::from)?
            && rounding::sign(normal.raw().dot(outward), rounding::over(3, 1.))
                == rounding::Sign::Positive
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The note of a CATIA thread cylinder on the hole faces `holes`, of which `first` is one: from
/// `start` along unit `z`, with `x` towards its phase, for `depth` millimetres.
fn cylinder_note(
    part: &Part,
    first: &Bore,
    holes: Vec<FaceKey>,
    (start, z, x): (Point3, Vector3, Vector3),
    depth: f64,
    spec: Spec,
    tolerance: f64,
) -> Result<ThreadNote, Problem> {
    if spec.side().is_some_and(|side| side != first.side) {
        return Err(Problem::ThreadSide);
    }
    check_fit(&spec, first, tolerance)?;
    let tolerance = tolerance.max(first.tolerance);
    let axis =
        golf_core::geometry::typed::Axis::from_raw(golf_core::geometry::Axis::new(start, z)?);
    let reach = part.faces_extent_along_axis(holes.iter().copied(), &axis)?;
    let bound =
        |at: f64, end: Option<f64>| match end.is_some_and(|end| (at - end).abs() <= tolerance) {
            true => ThreadBound::End(at),
            false => ThreadBound::At(at),
        };
    Ok(ThreadNote {
        faces: holes,
        spec,
        side: first.side,
        frame: frame(start, z, x)?,
        radius: first.radius,
        band: [
            bound(0., reach.map(|(low, _)| low)),
            bound(depth, reach.map(|(_, high)| high)),
        ],
        ends: [None; 2],
        phase: 0.,
    })
}

/// Refuses `spec` on the cylinder of `bore` where its diameter is outside the diameters a file
/// may show the thread on ([`Spec::recorded_diameters`]) by more than
/// [`golf_threads::diameter_allowance`] of `tolerance`, the file's, and the face's own.
fn check_fit(spec: &Spec, bore: &Bore, tolerance: f64) -> Result<(), Problem> {
    let diameter = 2. * bore.radius;
    let allowance = golf_threads::diameter_allowance(diameter, tolerance.max(bore.tolerance));
    let [low, high] = spec.recorded_diameters(bore.side);
    match diameter < low - allowance || diameter > high + allowance {
        true => Err(Problem::ThreadMisfit {
            designation: spec.callout(),
            side: bore.side,
            diameter,
            diameters: [low, high],
        }),
        false => Ok(()),
    }
}

/// The frame at `origin` with unit `z`, and x the part of `x` square to it.
fn frame(
    origin: Point3,
    z: Vector3,
    x: Vector3,
) -> Result<Rigid<golf_core::geometry::Isometry<3>>, golf_core::geometry::GeometryError> {
    let isometry = golf_core::geometry::isometry_from_axes(origin, z, x - z * x.dot(z))?;
    Ok(Rigid::new(isometry)?)
}
