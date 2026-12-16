/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Products and their shapes into an assembly.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;

use golf_spaces::Isometry3;
use golf_spaces::PlacementError;
use golf_spaces::Rigid;
use golf_spaces::rounding;
use golf_step::Id;
use golf_step::StepData;

use crate::error::Problem;
use crate::error::ReadWarning;
use crate::error::problem;
use crate::geometry::Geometry;
use crate::units::representation_units;

type PlacedSolid = (Id, Option<Id>, Rigid<Isometry3>);

/// How deep mapped items may nest.
const MAX_MAPPED: usize = 16;

/// Items that hold a part's shape.
pub(crate) const SOLIDS: [&str; 4] = [
    "MANIFOLD_SOLID_BREP",
    "BREP_WITH_VOIDS",
    "SHELL_BASED_SURFACE_MODEL",
    "FACETED_BREP",
];

/// Items of a shape representation that hold no shape of their own.
const PLACEMENTS: [&str; 3] = [
    "AXIS2_PLACEMENT_3D",
    "AXIS2_PLACEMENT_2D",
    "AXIS1_PLACEMENT",
];

/// A product definition: its name, its own shapes, and its components.
#[derive(Debug, Default)]
pub(crate) struct Product {
    pub name: String,
    /// Solid items, each with the representation it's in and its placement in the product.
    pub solids: Vec<(Id, Id, Rigid<Isometry3>)>,
    /// Components: their product definition, and its placement in this one.
    pub children: Vec<(Id, Id, Rigid<Isometry3>)>,
}

/// The product structure: every product definition by id, and the roots
/// (those no other uses).
pub(crate) struct Structure {
    pub products: BTreeMap<Id, Product>,
    pub roots: Vec<Id>,
    /// For a file without products, every solid, with the representation it is in where it is in
    /// one and its placement, once for each place it is placed.
    pub orphans: Vec<PlacedSolid>,
    /// Components that could not be placed, mapped items that could not be followed, and solids
    /// no product reaches: each left out.
    pub warnings: Vec<ReadWarning>,
}

pub(crate) fn structure(data: &StepData) -> Result<Structure, PlacementError> {
    let mut products: BTreeMap<Id, Product> = BTreeMap::new();
    for pd in data.all("PRODUCT_DEFINITION") {
        products.insert(
            pd.id,
            Product {
                name: product_name(data, pd.id).unwrap_or_default(),
                ..Product::default()
            },
        );
    }

    // Each product's shape representations, and those joined to them without
    // a transformation (the same coordinates).
    let mut warnings = Vec::new();
    let mut unread = BTreeSet::new();
    let mut shape_of: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    let mut rep_owner: HashMap<Id, Id> = HashMap::new();
    for sdr in data.all("SHAPE_DEFINITION_REPRESENTATION") {
        let Some(record) = sdr
            .record("SHAPE_DEFINITION_REPRESENTATION")
            .or_else(|| sdr.record("PROPERTY_DEFINITION_REPRESENTATION"))
        else {
            continue;
        };
        let (Ok(pds), Ok(rep)) = (record.reference(0), record.reference(1)) else {
            continue;
        };
        let Some(pd) = data
            .get(pds)
            .and_then(|e| e.records.iter().find_map(|r| r.reference(2).ok()))
        else {
            continue;
        };
        if products.contains_key(&pd) {
            shape_of.entry(pd).or_default().push(rep);
            rep_owner.insert(rep, pd);
        }
    }
    let mut joined: HashMap<Id, Vec<Id>> = HashMap::new();
    let mut relationships = data.all("REPRESENTATION_RELATIONSHIP");
    relationships.extend(data.all("SHAPE_REPRESENTATION_RELATIONSHIP"));
    relationships.sort_by_key(|e| e.id);
    relationships.dedup_by_key(|e| e.id);
    for srr in relationships {
        if srr.is("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") {
            continue;
        }
        let Some(record) = srr
            .record("REPRESENTATION_RELATIONSHIP")
            .or_else(|| srr.record("SHAPE_REPRESENTATION_RELATIONSHIP"))
        else {
            continue;
        };
        if let (Ok(a), Ok(b)) = (record.reference(2), record.reference(3)) {
            joined.entry(a).or_default().push(b);
            joined.entry(b).or_default().push(a);
        }
    }
    for (pd, reps) in &shape_of {
        let mut seen: BTreeSet<Id> = BTreeSet::new();
        let mut stack = reps.clone();
        while let Some(rep) = stack.pop() {
            if !seen.insert(rep) {
                continue;
            }
            stack.extend(joined.get(&rep).into_iter().flatten().copied());
            let mut found = Vec::new();
            solids_in(
                data,
                rep,
                Rigid::IDENTITY,
                0,
                &mut found,
                &mut warnings,
                &mut unread,
            )?;
            if let Some(product) = products.get_mut(pd) {
                product.solids.extend(found);
            }
        }
    }
    if !products.is_empty() {
        let reached = products
            .values()
            .flat_map(|p| p.solids.iter().map(|s| s.0))
            .collect::<BTreeSet<_>>();
        let mut solids = SOLIDS
            .iter()
            .flat_map(|s| data.all(s))
            .map(|e| e.id)
            .collect::<Vec<_>>();
        solids.sort();
        solids.dedup();
        for solid in solids.into_iter().filter(|s| !reached.contains(s)) {
            warnings.push(problem(solid, Problem::Unreached));
        }
    }

    // Each usage's parent and child.
    let usage_names = [
        "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
        "QUANTIFIED_ASSEMBLY_COMPONENT_USAGE",
    ];
    let mut usages: BTreeMap<Id, (Id, Id)> = BTreeMap::new();
    for name in usage_names {
        for nauo in data.all(name) {
            let Some(record) = nauo
                .record(name)
                .or_else(|| nauo.record("PRODUCT_DEFINITION_USAGE"))
            else {
                continue;
            };
            if let (Ok(parent), Ok(child)) = (record.reference(3), record.reference(4))
                && products.contains_key(&parent)
                && products.contains_key(&child)
            {
                usages.insert(nauo.id, (parent, child));
            }
        }
    }
    for usage in cycles(products.keys().copied(), &usages) {
        warnings.push(problem(usage, Problem::Cycle));
        usages.remove(&usage);
    }
    // Components, placed through their context-dependent shape
    // representations: `None` where the placement could not be read.
    let mut placements: HashMap<Id, Option<Rigid<Isometry3>>> = HashMap::new();
    for cdsr in data.all("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
        let Some(record) = cdsr.record("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") else {
            continue;
        };
        let (Ok(relation), Ok(pds)) = (record.reference(0), record.reference(1)) else {
            continue;
        };
        let Some(usage) = data
            .get(pds)
            .and_then(|e| e.records.iter().find_map(|r| r.reference(2).ok()))
        else {
            continue;
        };
        if let Some(&(parent, child)) = usages.get(&usage) {
            let placement =
                relation_placement(data, relation, child, parent, &rep_owner).transpose()?;
            // A placement read is kept over one that could not be.
            let kept = placements.entry(usage).or_insert(placement);
            *kept = kept.or(placement);
        }
    }
    let mut used = BTreeSet::new();
    for (&usage, &(parent, child)) in &usages {
        // A component used is not a root, whether or not it could be placed.
        used.insert(child);
        let placement = match placements.get(&usage) {
            Some(&Some(placement)) => placement,
            Some(None) => {
                warnings.push(problem(usage, Problem::UnreadPlacement));
                continue;
            }
            None => {
                warnings.push(problem(usage, Problem::Unplaced));
                continue;
            }
        };
        if let Some(product) = products.get_mut(&parent) {
            product.children.push((usage, child, placement));
        }
    }
    let roots = products
        .keys()
        .copied()
        .filter(|id| !used.contains(id))
        .collect();
    let orphans = match products.is_empty() {
        true => orphans(data, &mut warnings, &mut unread)?,
        false => Vec::new(),
    };
    warnings.extend(unread_kinds(data, &unread));
    Ok(Structure {
        products,
        roots,
        orphans,
        warnings,
    })
}

/// Every solid of a file without products, with the representation it is in and its placement: as
/// each representation that no mapped item places holds it, itself or through its mapped items,
/// and otherwise once where it is, in the first representation by id holding it.
fn orphans(
    data: &StepData,
    warnings: &mut Vec<ReadWarning>,
    unread: &mut BTreeSet<Id>,
) -> Result<Vec<PlacedSolid>, PlacementError> {
    let mut representations = data
        .entities()
        .filter(|e| e.records.iter().any(|r| r.name.ends_with("REPRESENTATION")))
        .map(|e| e.id)
        .collect::<Vec<_>>();
    representations.sort();
    let mapped = data
        .all("REPRESENTATION_MAP")
        .iter()
        .filter_map(|e| e.record("REPRESENTATION_MAP")?.reference(1).ok())
        .collect::<BTreeSet<_>>();
    let mut found = Vec::new();
    for &rep in representations.iter().filter(|r| !mapped.contains(r)) {
        solids_in(data, rep, Rigid::IDENTITY, 0, &mut found, warnings, unread)?;
    }
    // A solid two representations hold at one place is there once.
    let mut placed: HashMap<Id, Vec<Rigid<Isometry3>>> = HashMap::new();
    found.retain(|&(solid, _, at)| {
        let places = placed.entry(solid).or_default();
        if places.iter().any(|p| {
            let size = rounding::size_of([p.translation(), at.translation()]);
            p.translation().distance(at.translation()) <= rounding::of(size)
                && golf_spaces::rotation_distance(p.rotation(), at.rotation()) <= rounding::of(1.)
        }) {
            return false;
        }
        places.push(at);
        true
    });
    let reached = found.iter().map(|s| s.0).collect::<BTreeSet<_>>();
    let mut rep_of = HashMap::new();
    for &rep in &representations {
        for item in items(data, rep) {
            rep_of.entry(item).or_insert(rep);
        }
    }
    let mut solids = SOLIDS
        .iter()
        .flat_map(|s| data.all(s))
        .map(|e| e.id)
        .collect::<Vec<_>>();
    solids.sort();
    solids.dedup();
    Ok(found
        .into_iter()
        .map(|(solid, rep, at)| (solid, Some(rep), at))
        .chain(
            solids
                .into_iter()
                .filter(|s| !reached.contains(s))
                .map(|solid| (solid, rep_of.get(&solid).copied(), Rigid::IDENTITY)),
        )
        .collect())
}

/// The usages that make a product a component of itself: found walking from the products no usage
/// names, then from the rest, each in id order, as the usages that lead back to a product still
/// being walked.
fn cycles(products: impl Iterator<Item = Id>, usages: &BTreeMap<Id, (Id, Id)>) -> BTreeSet<Id> {
    let components = usages.iter().fold(
        BTreeMap::<Id, Vec<(Id, Id)>>::new(),
        |mut map, (&usage, &(parent, child))| {
            map.entry(parent).or_default().push((usage, child));
            map
        },
    );
    let named = usages
        .values()
        .map(|&(_, child)| child)
        .collect::<BTreeSet<_>>();
    let (roots, rest): (Vec<_>, Vec<_>) = products.partition(|p| !named.contains(p));
    // Each product reached, and whether it is still being walked.
    let mut walking: HashMap<Id, bool> = HashMap::new();
    let mut found = BTreeSet::new();
    for start in roots.into_iter().chain(rest) {
        if walking.contains_key(&start) {
            continue;
        }
        walking.insert(start, true);
        // Each product being walked, and how many of its components have been.
        let mut stack = vec![(start, 0)];
        while let Some(top) = stack.last_mut() {
            let (product, next) = *top;
            top.1 += 1;
            match components.get(&product).and_then(|c| c.get(next)) {
                Some(&(usage, child)) => match walking.get(&child) {
                    Some(true) => {
                        found.insert(usage);
                    }
                    Some(false) => {}
                    None => {
                        walking.insert(child, true);
                        stack.push((child, 0));
                    }
                },
                None => {
                    walking.insert(product, false);
                    stack.pop();
                }
            }
        }
    }
    found
}

/// The solids among `rep`'s items, each placed by `at`, and those its mapped items place. The
/// other items of a shape representation, but placements, go in `unread`.
fn solids_in(
    data: &StepData,
    rep: Id,
    at: Rigid<Isometry3>,
    depth: usize,
    found: &mut Vec<(Id, Id, Rigid<Isometry3>)>,
    warnings: &mut Vec<ReadWarning>,
    unread: &mut BTreeSet<Id>,
) -> Result<(), PlacementError> {
    if depth > MAX_MAPPED {
        warnings.push(problem(rep, Problem::MappedDepth));
        return Ok(());
    }
    let shape = data.get(rep).is_some_and(|e| {
        e.records
            .iter()
            .any(|r| r.name.contains("SHAPE_REPRESENTATION"))
    });
    for item in items(data, rep) {
        let Some(entity) = data.get(item) else {
            continue;
        };
        if SOLIDS.iter().any(|s| entity.is(s)) {
            found.push((item, rep, at));
        } else if entity.is("MAPPED_ITEM") {
            match mapped(data, item, rep).transpose()? {
                Some((source, placement)) => {
                    solids_in(
                        data,
                        source,
                        at.compose(placement)?,
                        depth + 1,
                        found,
                        warnings,
                        unread,
                    )?;
                }
                None => warnings.push(problem(item, Problem::Mapping)),
            }
        } else if shape
            && !PLACEMENTS.iter().any(|p| entity.is(p))
            && !crate::threads::band_circles(entity)
        {
            unread.insert(item);
        }
    }
    Ok(())
}

/// A warning for each kind of item in `unread`, counting them and naming the first.
fn unread_kinds(data: &StepData, unread: &BTreeSet<Id>) -> Vec<ReadWarning> {
    let kinds = unread.iter().fold(
        BTreeMap::<String, (Id, usize)>::new(),
        |mut kinds, &item| {
            let name = data.get(item).map(|e| e.name()).unwrap_or_default();
            kinds.entry(name).or_insert((item, 0)).1 += 1;
            kinds
        },
    );
    kinds
        .into_iter()
        .map(|(name, (first, count))| problem(first, Problem::Unread { name, count }))
        .collect()
}

/// The representation a mapped item places, and its placement in `rep`, the representation
/// holding the item: its map's origin moved onto its target.
fn mapped(
    data: &StepData,
    item: Id,
    rep: Id,
) -> Option<Result<(Id, Rigid<Isometry3>), PlacementError>> {
    let record = data.get(item)?.record("MAPPED_ITEM")?;
    let (map, target) = (record.reference(1).ok()?, record.reference(2).ok()?);
    let map = data.get(map)?.record("REPRESENTATION_MAP")?;
    let (origin, source) = (map.reference(0).ok()?, map.reference(1).ok()?);
    let target = frame(data, target, rep)?;
    Some(
        frame(data, origin, source)?
            .inverse()
            .and_then(|inv| target.compose(inv))
            .map(|placement| (source, placement)),
    )
}

/// The placement axes `item` give, in representation `rep`'s units.
fn frame(data: &StepData, item: Id, rep: Id) -> Option<Rigid<Isometry3>> {
    let geometry = Geometry {
        data,
        units: representation_units(data, rep),
        tolerance: 0.,
        // Placements only move parts, so their sizes are not limited.
        max_length: f64::INFINITY,
        search_limit: golf_core::geometry::SEARCH_LIMIT,
    };
    Rigid::new(geometry.axes(item).ok()?.isometry().ok()?).ok()
}

/// A representation's items.
fn items(data: &StepData, representation: Id) -> Vec<Id> {
    data.get(representation)
        .and_then(|e| e.records.iter().find_map(|r| r.references(1).ok()))
        .unwrap_or_default()
}

/// A product definition's product's name.
fn product_name(data: &StepData, pd: Id) -> Option<String> {
    let formation = data
        .get(pd)?
        .records
        .iter()
        .find_map(|r| r.reference(2).ok())?;
    let product = data
        .get(formation)?
        .records
        .iter()
        .find_map(|r| r.reference(2).ok())?;
    let record = data.get(product)?.record("PRODUCT")?;
    let name = record
        .string(1)
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| record.string(0).ok())?;
    Some(name.to_string())
}

/// The placement of a component in its parent, from the representation relationship placing its
/// shape: its origin item moved onto the parent's. The relationship's first representation is
/// the child's, as AP214 has it, unless the products owning them say it is the parent's. A
/// relationship with no transformation keeps the same coordinates.
fn relation_placement(
    data: &StepData,
    relation: Id,
    child: Id,
    parent: Id,
    owner: &HashMap<Id, Id>,
) -> Option<Result<Rigid<Isometry3>, PlacementError>> {
    let entity = data.get(relation)?;
    let rr = entity.record("REPRESENTATION_RELATIONSHIP")?;
    let (rep_1, rep_2) = (rr.reference(2).ok()?, rr.reference(3).ok()?);
    let Some(with) = entity.record("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") else {
        return Some(Ok(Rigid::IDENTITY));
    };
    let transformation = with.reference(0).ok()?;
    let t = data
        .get(transformation)?
        .record("ITEM_DEFINED_TRANSFORMATION")?;
    let (item_1, item_2) = (t.reference(2).ok()?, t.reference(3).ok()?);
    let reversed = owner.get(&rep_2) == Some(&child) || owner.get(&rep_1) == Some(&parent);
    let (child, parent) = match reversed {
        false => (frame(data, item_1, rep_1)?, frame(data, item_2, rep_2)?),
        true => (frame(data, item_2, rep_2)?, frame(data, item_1, rep_1)?),
    };
    Some(child.inverse().and_then(|inv| parent.compose(inv)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cycle_below_a_root_is_broken_at_the_usage_that_leads_back() {
        // #1 uses #2, which uses #3, which uses #2 again; #4 and #5 use each other.
        let usages = BTreeMap::from([
            (Id(10), (Id(1), Id(2))),
            (Id(11), (Id(2), Id(3))),
            (Id(12), (Id(3), Id(2))),
            (Id(13), (Id(4), Id(5))),
            (Id(14), (Id(5), Id(4))),
        ]);
        let products = (1..=5).map(Id);
        assert_eq!(cycles(products, &usages), BTreeSet::from([Id(12), Id(14)]));
    }

    #[test]
    fn mapped_solids_compare_with_retained_placements_at_large_coordinates() {
        let data = StepData::parse(
            b"ISO-10303-21;HEADER;ENDSEC;DATA;
            #1=MANIFOLD_SOLID_BREP('',#99);
            #2=SHAPE_REPRESENTATION('',(#1),#99);
            #3=CARTESIAN_POINT('',(0.,0.,0.));
            #4=AXIS2_PLACEMENT_3D('',#3,$,$);
            #5=REPRESENTATION_MAP(#4,#2);
            #6=CARTESIAN_POINT('',(1000000000.,0.,0.));
            #7=CARTESIAN_POINT('',(1000000000.00075,0.,0.));
            #8=CARTESIAN_POINT('',(1000000000.0015,0.,0.));
            #9=AXIS2_PLACEMENT_3D('',#6,$,$);
            #10=AXIS2_PLACEMENT_3D('',#7,$,$);
            #11=AXIS2_PLACEMENT_3D('',#8,$,$);
            #12=MAPPED_ITEM('',#5,#9);
            #13=MAPPED_ITEM('',#5,#10);
            #14=MAPPED_ITEM('',#5,#11);
            #15=SHAPE_REPRESENTATION('',(#12,#13,#14),#99);
            ENDSEC;END-ISO-10303-21;",
        )
        .expect("valid STEP");
        let mut warnings = Vec::new();
        let placed =
            orphans(&data, &mut warnings, &mut BTreeSet::new()).expect("valid mapped placements");
        assert!(warnings.is_empty());
        let xs: Vec<_> = placed.iter().map(|(_, _, at)| at.translation().x).collect();
        assert_eq!(xs, [1e9, 1e9 + 0.0015]);
    }
}
