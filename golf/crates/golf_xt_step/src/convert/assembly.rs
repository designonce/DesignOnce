/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! XT assemblies as STEP product structure, as golf's own writer writes it.
//!
//! Each ASSEMBLY that places a written body, directly or through other assemblies, is one product
//! whose `SHAPE_REPRESENTATION` holds the world placement and one `AXIS2_PLACEMENT_3D` for each
//! of its instances. Each INSTANCE is a `NEXT_ASSEMBLY_USAGE_OCCURRENCE` from the assembly's
//! product definition to its part's, with a `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` whose
//! `ITEM_DEFINED_TRANSFORMATION` takes the world placement of the part's representation to the
//! instance's placement. A part used by several instances is written once.

use std::collections::BTreeSet;
use std::collections::HashMap;

use golf_xt::model::AssemblyId;
use golf_xt::model::BodyId;
use golf_xt::model::Part;
use golf_xt::model::Transform;
use golf_xt::model::Vec3;

use super::Converter;
use crate::report::Report;
use crate::writer::Placement;
use crate::writer::Product;

/// The deepest nesting of assemblies followed; an instance below it is not placed.
const MAX_DEPTH: usize = 64;

/// How far a TRANSFORM's rotation may be from orthonormal, entry by entry, and its scale from 1,
/// for it to be written as a placement.
pub(crate) const RIGID_TOLERANCE: f64 = 1e-9;

/// `flag` bits of a TRANSFORM that a placement cannot hold: scaling, reflection, general affine.
const NOT_RIGID_FLAGS: i64 = 4 | 8 | 16;

/// What the walk over the instance graph has written and where it is.
struct Walk {
    bodies: HashMap<BodyId, Product>,
    /// Each assembly visited, `None` when it places nothing written.
    assemblies: HashMap<AssemblyId, Option<Product>>,
    /// The assemblies being written, outermost first.
    path: Vec<AssemblyId>,
}

impl Converter<'_, '_, '_> {
    /// Writes the stream's assemblies over the bodies already written. The roots are the
    /// assemblies among the stream's parts that no instance places, then any other assembly
    /// among its parts that is still unwritten, as in a cycle of instances.
    pub(super) fn assemblies(&mut self, report: &mut Report) {
        let model = self.model;
        if model.assemblies().next().is_none() {
            return;
        }
        let bodies = report
            .bodies
            .iter()
            .filter(|b| b.stream == self.stream)
            .map(|b| {
                let product = Product {
                    definition: b.product_definition,
                    representation: b.representation,
                };
                (b.body, product)
            })
            .collect();
        let placed: BTreeSet<AssemblyId> = model
            .instances()
            .filter_map(|i| match i.part {
                Some(Part::Assembly(a)) => Some(a),
                _ => None,
            })
            .collect();
        let parts: Vec<AssemblyId> = model
            .parts()
            .iter()
            .filter_map(|&p| match p {
                Part::Assembly(a) => Some(a),
                Part::Body(_) => None,
            })
            .collect();
        let roots = parts
            .iter()
            .filter(|a| !placed.contains(a))
            .chain(parts.iter().filter(|a| placed.contains(a)));
        let mut walk = Walk {
            bodies,
            assemblies: HashMap::new(),
            path: Vec::new(),
        };
        for &root in roots {
            self.assembly(root, &mut walk, report);
        }
    }

    /// Writes an assembly and the assemblies below it, once each; `None` when it places nothing
    /// written.
    fn assembly(
        &mut self,
        id: AssemblyId,
        walk: &mut Walk,
        report: &mut Report,
    ) -> Option<Product> {
        if let Some(&done) = walk.assemblies.get(&id) {
            return done;
        }
        let model = self.model;
        let assembly = model.assembly(id)?;
        walk.path.push(id);
        let mut children = Vec::new();
        for &i in &assembly.instances {
            let Some(instance) = model.instance(i) else {
                report.instances_not_placed += 1;
                continue;
            };
            let child = match instance.part {
                None => {
                    report.instances_not_placed += 1;
                    continue;
                }
                // A body that was not written is counted in `bodies_skipped`.
                Some(Part::Body(b)) => match walk.bodies.get(&b) {
                    Some(&product) => product,
                    None => continue,
                },
                Some(Part::Assembly(a)) => {
                    if walk.path.contains(&a) || walk.path.len() >= MAX_DEPTH {
                        report.instances_not_placed += 1;
                        continue;
                    }
                    match self.assembly(a, walk, report) {
                        Some(product) => product,
                        None => continue,
                    }
                }
            };
            let placement = match instance.transform {
                None => {
                    report.instances_placed += 1;
                    Placement::IDENTITY
                }
                Some(t) => match model.transform(t) {
                    Some(t) if rigid(t) => {
                        report.instances_placed += 1;
                        let m = &t.rotation;
                        Placement {
                            origin: t.translation,
                            axis: [m[0][2], m[1][2], m[2][2]],
                            reference: [m[0][0], m[1][0], m[2][0]],
                        }
                    }
                    Some(_) => {
                        report.instances_not_rigid += 1;
                        Placement::IDENTITY
                    }
                    None => {
                        report.instances_not_placed += 1;
                        Placement::IDENTITY
                    }
                },
            };
            children.push((child, placement));
        }
        walk.path.pop();
        let product = if children.is_empty() {
            None
        } else {
            let precision = assembly
                .res_linear
                .filter(|p| p.is_finite() && *p > 0.0)
                .unwrap_or(model.precision());
            report.assemblies_written += 1;
            let name = format!("assembly {}", report.assemblies_written);
            Some(self.writer.assembly(&name, precision, &children))
        };
        walk.assemblies.insert(id, product);
        product
    }
}

/// Whether a TRANSFORM is a rotation and a translation: no scaling, reflection, general affine
/// or perspective flag, scale 1, no perspective, and a finite orthonormal rotation with
/// determinant +1.
fn rigid(t: &Transform) -> bool {
    if t.flag.is_some_and(|f| f & NOT_RIGID_FLAGS != 0) {
        return false;
    }
    if (t.scale - 1.0)
        .abs()
        .partial_cmp(&RIGID_TOLERANCE)
        .is_none_or(|ordering| ordering.is_gt())
    {
        return false;
    }
    if t.perspective.is_some_and(|p| p.iter().any(|&x| x != 0.0)) {
        return false;
    }
    if !t.translation.iter().all(|x| x.is_finite()) {
        return false;
    }
    let m = &t.rotation;
    let column = |j: usize| -> Vec3 { [m[0][j], m[1][j], m[2][j]] };
    let dot = |a: Vec3, b: Vec3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let orthonormal = (0..3).all(|i| {
        (0..3).all(|j| {
            let expected = if i == j { 1.0 } else { 0.0 };
            (dot(column(i), column(j)) - expected).abs() <= RIGID_TOLERANCE
        })
    });
    let (x, y, z) = (column(0), column(1), column(2));
    let cross = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    orthonormal && dot(cross, z) > 0.0
}
