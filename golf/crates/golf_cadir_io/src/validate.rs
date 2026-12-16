/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Document invariants that must hold before building any part.
use std::collections::HashMap;
use std::collections::HashSet;

use crate::wire::CadIr;
use crate::wire::StepRef;

pub fn document(ir: &CadIr) -> Result<(), String> {
    if ir.ir_version != "11" {
        return Err(format!("expected version 11, got {}", ir.ir_version));
    }
    if ir.fragment || !ir.scope.model {
        return Err("expected a complete model scope, fragments are unsupported".into());
    }
    let u = &ir.units;
    if u.length != "millimeter" || u.angle != "radian" || u.mass != "kilogram" || u.time != "second"
    {
        return Err("expected millimeter/radian/kilogram/second units".into());
    }
    if ir.tolerances.linear <= 0. || ir.tolerances.angular <= 0. {
        return Err("non-positive tolerance".into());
    }
    let g = &ir.geometry;
    let mut ids = HashSet::new();
    for id in g
        .bodies
        .iter()
        .map(|x| &x.id)
        .chain(g.regions.iter().map(|x| &x.id))
        .chain(g.shells.iter().map(|x| &x.id))
        .chain(g.faces.iter().map(|x| &x.id))
        .chain(g.loops.iter().map(|x| &x.id))
        .chain(g.coedges.iter().map(|x| &x.id))
        .chain(g.edges.iter().map(|x| &x.id))
        .chain(g.vertices.iter().map(|x| &x.id))
        .chain(g.points.iter().map(|x| &x.id))
        .chain(g.curves.iter().map(|x| &x.id))
        .chain(g.surfaces.iter().map(|x| &x.id))
        .chain(ir.model.product_definitions.iter().map(|x| &x.id))
        .chain(ir.model.occurrences.iter().map(|x| &x.id))
        .chain(ir.design.features.iter().map(|x| &x.id))
    {
        if id.trim().is_empty() || !ids.insert(id) {
            return Err(format!("blank or duplicate id {id}"));
        }
    }
    for t in g
        .faces
        .iter()
        .filter_map(|x| x.tolerance)
        .chain(g.edges.iter().filter_map(|x| x.tolerance))
        .chain(g.vertices.iter().filter_map(|x| x.tolerance))
    {
        if t <= 0. {
            return Err("non-positive entity tolerance".into());
        }
    }
    for c in g
        .faces
        .iter()
        .filter_map(|x| x.color)
        .chain(g.bodies.iter().filter_map(|x| x.color))
    {
        if [c.r, c.g, c.b, c.a]
            .into_iter()
            .any(|v| !(0.0..=1.0).contains(&v))
        {
            return Err("colour outside [0,1]".into());
        }
    }
    let bodies = g.bodies.iter().map(|b| &b.id).collect::<HashSet<_>>();
    let mut shells = HashMap::new();
    for region in &g.regions {
        if !bodies.contains(&region.body) {
            return Err(format!("{}: missing body {}", region.id, region.body));
        }
        for id in region.known_shells() {
            if shells.insert(id, &region.id).is_some() {
                return Err(format!("ambiguous shell {id}"));
            }
        }
    }
    for shell in &g.shells {
        if shells.get(&shell.id) != Some(&&shell.region) {
            return Err(format!("unassigned shell {}", shell.id));
        }
    }
    for face in &g.faces {
        if !shells.contains_key(&face.shell) {
            return Err(format!("{}: missing shell {}", face.id, face.shell));
        }
    }
    products(ir)
}

// Topologically remove definitions with no incoming placements. A cycle anywhere,
// including a disconnected one with no visible root, leaves a nonzero in-degree.
fn products(ir: &CadIr) -> Result<(), String> {
    let model = &ir.model;
    let occurrences = model
        .occurrences
        .iter()
        .map(|o| (&o.id, &o.prototype))
        .collect::<HashMap<_, _>>();
    let mut incoming = model
        .product_definitions
        .iter()
        .map(|d| (&d.id, 0usize))
        .collect::<HashMap<_, _>>();
    let mut owned = HashSet::new();
    let mut children = HashMap::new();
    for d in &model.product_definitions {
        let mut refs = HashSet::new();
        for id in d.bodies.iter().chain(&d.occurrences) {
            if !refs.insert(id) {
                return Err(format!("{}: repeated reference {id}", d.id));
            }
        }
        let paths = d.occurrences.iter().collect::<HashSet<_>>();
        for instance in &d.instance_bodies {
            if !matches!(instance.occurrence.first().map(|s|&s.occurrence),Some(StepRef::Occurrence(id)) if paths.contains(id))
            {
                return Err(format!("{}: unresolvable instance path", d.id));
            }
        }
        let mut next = Vec::new();
        for id in &d.occurrences {
            if !owned.insert(id) {
                return Err(format!("multiple owners of occurrence {id}"));
            }
            if let Some(&prototype) = occurrences.get(id)
                && let Some(count) = incoming.get_mut(prototype)
            {
                *count += 1;
                next.push(prototype);
            }
        }
        children.insert(&d.id, next);
    }
    if let Some(id) = occurrences.keys().find(|id| !owned.contains(*id)) {
        return Err(format!("orphan occurrence {id}"));
    }
    let mut roots = incoming
        .iter()
        .filter_map(|(&id, &count)| (count == 0).then_some(id))
        .collect::<Vec<_>>();
    while let Some(root) = roots.pop() {
        for child in &children[root] {
            if let Some(count) = incoming.get_mut(child) {
                *count -= 1;
                if *count == 0 {
                    roots.push(child)
                }
            }
        }
    }
    if let Some((id, _)) = incoming.iter().find(|(_, count)| **count > 0) {
        return Err(format!("cyclic definition {id}"));
    }
    Ok(())
}
