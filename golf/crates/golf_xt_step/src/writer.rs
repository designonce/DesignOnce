/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! STEP instances numbered in the order written, with the header, units, contexts and product
//! chain golf's own writer uses.

use golf_step::Entity;
use golf_step::Id;
use golf_step::Record;
use golf_step::StepData;
use golf_step::Value;
use golf_xt::model::Vec3;

/// XT lengths are metres; the STEP output is millimetres.
pub(crate) const MM_PER_M: f64 = 1000.0;

pub(crate) fn rec(name: &str, params: Vec<Value>) -> Record {
    Record {
        name: name.to_owned(),
        params,
    }
}

pub(crate) fn s(text: &str) -> Value {
    Value::String(text.to_owned())
}

pub(crate) fn real(x: f64) -> Value {
    Value::Real(x)
}

pub(crate) fn r(id: Id) -> Value {
    Value::Ref(id)
}

pub(crate) fn refs(ids: &[Id]) -> Value {
    Value::List(ids.iter().map(|&id| Value::Ref(id)).collect())
}

pub(crate) fn logical(b: bool) -> Value {
    Value::Enum(if b { "T" } else { "F" }.to_owned())
}

pub(crate) fn enumeration(name: &str) -> Value {
    Value::Enum(name.to_owned())
}

pub(crate) fn reals(xs: impl IntoIterator<Item = f64>) -> Value {
    Value::List(xs.into_iter().map(Value::Real).collect())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Product {
    pub(crate) definition: Id,
    pub(crate) representation: Id,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Placement {
    pub(crate) origin: Vec3,
    pub(crate) axis: Vec3,
    pub(crate) reference: Vec3,
}

impl Placement {
    pub(crate) const IDENTITY: Self = Self {
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
    };
}

pub(crate) struct Writer {
    header: Vec<Record>,
    /// Instance `#n` is at `n - 1`.
    entities: Vec<Entity>,
    mm: Id,
    rad: Id,
    sr: Id,
    product_context: Id,
    definition_context: Id,
    world: Id,
    /// Representation contexts by their uncertainty in millimetres.
    contexts: Vec<(f64, Id)>,
    /// `PRESENTATION_STYLE_ASSIGNMENT`s by their colour.
    styles: Vec<([f64; 3], Id)>,
}

impl Writer {
    pub(crate) fn new(name: &str) -> Self {
        let header = vec![
            rec(
                "FILE_DESCRIPTION",
                vec![Value::List(vec![s("golf_xt_step output")]), s("2;1")],
            ),
            rec(
                "FILE_NAME",
                vec![
                    s(name),
                    s(""),
                    Value::List(vec![s("")]),
                    Value::List(vec![s("")]),
                    s("golf_xt_step"),
                    s("golf_xt_step"),
                    s(""),
                ],
            ),
            rec(
                "FILE_SCHEMA",
                vec![Value::List(vec![s(
                    "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }",
                )])],
            ),
        ];
        let mut w = Self {
            header,
            entities: Vec::new(),
            mm: Id(0),
            rad: Id(0),
            sr: Id(0),
            product_context: Id(0),
            definition_context: Id(0),
            world: Id(0),
            contexts: Vec::new(),
            styles: Vec::new(),
        };
        let app = w.add(
            "APPLICATION_CONTEXT",
            vec![s("core data for automotive mechanical design processes")],
        );
        w.add(
            "APPLICATION_PROTOCOL_DEFINITION",
            vec![
                s("international standard"),
                s("automotive_design"),
                Value::Integer(2000),
                r(app),
            ],
        );
        w.product_context = w.add("PRODUCT_CONTEXT", vec![s(""), r(app), s("mechanical")]);
        w.definition_context = w.add(
            "PRODUCT_DEFINITION_CONTEXT",
            vec![s("part definition"), r(app), s("design")],
        );
        w.mm = w.add_complex(vec![
            rec("LENGTH_UNIT", vec![]),
            rec("NAMED_UNIT", vec![Value::Derived]),
            rec("SI_UNIT", vec![enumeration("MILLI"), enumeration("METRE")]),
        ]);
        w.rad = w.add_complex(vec![
            rec("NAMED_UNIT", vec![Value::Derived]),
            rec("PLANE_ANGLE_UNIT", vec![]),
            rec("SI_UNIT", vec![Value::Null, enumeration("RADIAN")]),
        ]);
        w.sr = w.add_complex(vec![
            rec("NAMED_UNIT", vec![Value::Derived]),
            rec("SI_UNIT", vec![Value::Null, enumeration("STERADIAN")]),
            rec("SOLID_ANGLE_UNIT", vec![]),
        ]);
        w.world = w.axes([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        w
    }

    pub(crate) fn add(&mut self, name: &str, params: Vec<Value>) -> Id {
        self.add_complex(vec![rec(name, params)])
    }

    /// A complex instance: the records in the order given, which Part 21 wants alphabetical.
    pub(crate) fn add_complex(&mut self, records: Vec<Record>) -> Id {
        let id = Id(self.entities.len() as u64 + 1);
        self.entities.push(Entity { id, records });
        id
    }

    /// The number of instances written, which is the last id.
    pub(crate) fn len(&self) -> usize {
        self.entities.len()
    }

    pub(crate) fn record(&self, id: Id, name: &str) -> Option<&Record> {
        let index = usize::try_from(id.0).ok()?.checked_sub(1)?;
        self.entities.get(index)?.record(name)
    }

    /// Removes every instance after the first `len`.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.entities.truncate(len);
        self.contexts.retain(|&(_, id)| id.0 <= len as u64);
        self.styles.retain(|&(_, id)| id.0 <= len as u64);
    }

    /// A `CARTESIAN_POINT` at `p`, given in metres.
    pub(crate) fn point(&mut self, p: Vec3) -> Id {
        self.add(
            "CARTESIAN_POINT",
            vec![s(""), reals(p.map(|x| x * MM_PER_M))],
        )
    }

    pub(crate) fn direction(&mut self, d: Vec3) -> Id {
        self.add("DIRECTION", vec![s(""), reals(d)])
    }

    /// An `AXIS2_PLACEMENT_3D` at `origin`, in metres.
    pub(crate) fn axes(&mut self, origin: Vec3, axis: Vec3, reference: Vec3) -> Id {
        let o = self.point(origin);
        let z = self.direction(axis);
        let x = self.direction(reference);
        self.add("AXIS2_PLACEMENT_3D", vec![s(""), r(o), r(z), r(x)])
    }

    /// The world placement, the first item of every representation.
    pub(crate) fn world(&self) -> Id {
        self.world
    }

    /// The representation context with this uncertainty, in millimetres.
    pub(crate) fn context(&mut self, uncertainty: f64) -> Id {
        if let Some(&(_, id)) = self.contexts.iter().find(|&&(u, _)| u == uncertainty) {
            return id;
        }
        let unc = self.add(
            "UNCERTAINTY_MEASURE_WITH_UNIT",
            vec![
                Value::Typed("LENGTH_MEASURE".to_owned(), Box::new(real(uncertainty))),
                r(self.mm),
                s("distance_accuracy_value"),
                s("confusion accuracy"),
            ],
        );
        let name = format!("Context #{}", self.contexts.len() + 1);
        let (mm, rad, sr) = (self.mm, self.rad, self.sr);
        let id = self.add_complex(vec![
            rec("GEOMETRIC_REPRESENTATION_CONTEXT", vec![Value::Integer(3)]),
            rec("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", vec![refs(&[unc])]),
            rec("GLOBAL_UNIT_ASSIGNED_CONTEXT", vec![refs(&[mm, rad, sr])]),
            rec(
                "REPRESENTATION_CONTEXT",
                vec![s(&name), s("3D Context with UNIT and UNCERTAINTY")],
            ),
        ]);
        self.contexts.push((uncertainty, id));
        id
    }

    /// A `STYLED_ITEM` giving each item its surface colour, and the
    /// `MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION` that holds them in `context`.
    pub(crate) fn styled_items(&mut self, context: Id, styled: &[(Id, [f64; 3])]) {
        if styled.is_empty() {
            return;
        }
        let mut items = Vec::with_capacity(styled.len());
        for &(item, colour) in styled {
            let style = self.style(colour);
            items.push(self.add("STYLED_ITEM", vec![s("color"), refs(&[style]), r(item)]));
        }
        self.add(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
            vec![s(""), refs(&items), r(context)],
        );
    }

    /// A `PRESENTATION_STYLE_ASSIGNMENT` filling both sides of a surface with `colour`.
    fn style(&mut self, colour: [f64; 3]) -> Id {
        if let Some(&(_, id)) = self.styles.iter().find(|&&(c, _)| c == colour) {
            return id;
        }
        let rgb = self.add(
            "COLOUR_RGB",
            vec![s(""), real(colour[0]), real(colour[1]), real(colour[2])],
        );
        let fill_colour = self.add("FILL_AREA_STYLE_COLOUR", vec![s(""), r(rgb)]);
        let fill = self.add("FILL_AREA_STYLE", vec![s(""), refs(&[fill_colour])]);
        let area = self.add("SURFACE_STYLE_FILL_AREA", vec![r(fill)]);
        let side = self.add("SURFACE_SIDE_STYLE", vec![s(""), refs(&[area])]);
        let usage = self.add("SURFACE_STYLE_USAGE", vec![enumeration("BOTH"), r(side)]);
        let id = self.add("PRESENTATION_STYLE_ASSIGNMENT", vec![refs(&[usage])]);
        self.styles.push((colour, id));
        id
    }

    pub(crate) fn assembly(
        &mut self,
        name: &str,
        precision: f64,
        children: &[(Product, Placement)],
    ) -> Product {
        let context = self.context(precision * MM_PER_M);
        let world = self.world();
        let placements: Vec<Id> = children
            .iter()
            .map(|(_, placement)| self.axes(placement.origin, placement.axis, placement.reference))
            .collect();
        let mut items = vec![world];
        items.extend(&placements);
        let representation = self.add(
            "SHAPE_REPRESENTATION",
            vec![s(""), refs(&items), r(context)],
        );
        let (definition, _) = self.product(name, representation);
        for ((child, _), &placement) in children.iter().zip(&placements) {
            let usage_id = (self.len() + 1).to_string();
            let usage = self.add(
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
                vec![
                    s(&usage_id),
                    s(""),
                    s(""),
                    r(definition),
                    r(child.definition),
                    Value::Null,
                ],
            );
            let shape = self.add(
                "PRODUCT_DEFINITION_SHAPE",
                vec![s("Placement"), s("Placement of an item"), r(usage)],
            );
            let transformation = self.add(
                "ITEM_DEFINED_TRANSFORMATION",
                vec![s(""), s(""), r(world), r(placement)],
            );
            let relationship = self.add_complex(vec![
                rec(
                    "REPRESENTATION_RELATIONSHIP",
                    vec![s(""), s(""), r(child.representation), r(representation)],
                ),
                rec(
                    "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
                    vec![r(transformation)],
                ),
                rec("SHAPE_REPRESENTATION_RELATIONSHIP", vec![]),
            ]);
            self.add(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
                vec![r(relationship), r(shape)],
            );
        }
        Product {
            definition,
            representation,
        }
    }

    /// The millimetre, the unit of every length written.
    pub(crate) fn millimetre(&self) -> Id {
        self.mm
    }

    /// A product named `name` whose shape is `representation`; returns its
    /// `PRODUCT_DEFINITION` and `PRODUCT_DEFINITION_SHAPE`.
    pub(crate) fn product(&mut self, name: &str, representation: Id) -> (Id, Id) {
        let context = self.product_context;
        let product = self.add("PRODUCT", vec![s(name), s(name), s(""), refs(&[context])]);
        self.add(
            "PRODUCT_RELATED_PRODUCT_CATEGORY",
            vec![s("part"), Value::Null, refs(&[product])],
        );
        let formation = self.add(
            "PRODUCT_DEFINITION_FORMATION",
            vec![s(""), s(""), r(product)],
        );
        let definition_context = self.definition_context;
        let definition = self.add(
            "PRODUCT_DEFINITION",
            vec![s("design"), s(""), r(formation), r(definition_context)],
        );
        let shape = self.add(
            "PRODUCT_DEFINITION_SHAPE",
            vec![s(""), s(""), r(definition)],
        );
        self.add(
            "SHAPE_DEFINITION_REPRESENTATION",
            vec![r(shape), r(representation)],
        );
        (definition, shape)
    }

    pub(crate) fn finish(self) -> StepData {
        let mut data = StepData::default();
        data.header = self.header;
        self.entities.into_iter().for_each(|e| data.insert(e));
        data
    }
}
