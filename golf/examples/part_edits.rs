/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::error::Error;
use std::hint::black_box;

use golf::geometry::Ellipse;
use golf::geometry::SpaceCurve;
use golf::geometry::Umm;
use golf::ops;
use golf::ops::BooleanOp;
use golf::part::Operation;
use golf::part::OperationError;
use golf::part::Part;
use golf::spaces::Isometry3;
use golf::spaces::Vector3;
use golf::transfer;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn warm(part: &Part) -> Result<()> {
    for (face, _) in part.faces() {
        black_box(part.face(face)?.domain()?);
    }
    Ok(())
}

fn edge_edits(case: &str) -> Result<()> {
    let mut construction = Operation::construction()?;
    let mut batch = construction.batch()?;
    for i in 0..268 {
        let ring = Ellipse::full(3., 2.)?;
        let period = ring.period();
        let at = Isometry3::from_translation(Vector3::X * (10 * i) as f64);
        let curve = SpaceCurve::free(ring.into(), golf::spaces::Rigid::new(at)?);
        let vertex = batch.add_vertex(curve.point(Umm(0.)), 1e-7)?;
        let edge = batch.add_placed_edge(&curve, (Umm(0.), Umm(period)), [vertex; 2], 1e-7)?;
        let wire = batch.add_shell_contents(golf::part::ShellContents::Wire(vec![edge]))?;
        batch.add_wireframe(wire, None)?;
    }
    batch.materialize()?;
    let mut part = construction.commit()?.0;
    let initial = (case == "edges-start")
        .then(|| part.snapshot())
        .transpose()?;
    for i in 0..256 {
        let snapshot = (case == "edges-each")
            .then(|| part.snapshot())
            .transpose()?;
        part.edit(|op| {
            let key = op.part()?.edges().next().ok_or(OperationError::Removed)?.0;
            let mut batch = op.batch()?;
            let edge = batch.edge(key)?;
            batch.set_edge_tolerance(edge, 1e-6 + f64::from(i) * 1e-9, false)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })?;
        black_box(&snapshot);
    }
    black_box(&initial);
    assert_eq!(part.edges().count(), 268);
    Ok(())
}

// Each box uses the first box's curves and surfaces in its own placement.
fn box_array() -> Result<Part> {
    let (cube, _) = ops::cuboid(10., 10., 10.)?;
    let (template, warnings) = transfer::Part::from_part(&cube, &transfer::Options::default())?;
    assert!(warnings.is_empty());
    let mut array = transfer::Part {
        curves: template.curves.clone(),
        surfaces: template.surfaces.clone(),
        vertices: Vec::new(),
        edges: Vec::new(),
        faces: Vec::new(),
        colour: None,
        name: None,
        ownership: transfer::Ownership {
            bodies: Vec::new(),
            ..template.ownership.clone()
        },
        marks: Vec::new(),
        threads: Vec::new(),
        face_notes: Vec::new(),
        program: None,
    };
    fn shift(reference: &mut transfer::Reference, by: u32) {
        let transfer::Reference::Index(index) = reference else {
            unreachable!("whole models refer to entities by table index")
        };
        *index += by;
    }
    for i in 0..512 {
        let x = f64::from(i) * 20.;
        let mut instance = template.clone();
        for v in &mut instance.vertices {
            v.id.index += 8 * i;
            v.point[0] += x;
        }
        for e in &mut instance.edges {
            e.id.index += 12 * i;
            e.placement.translation[0] += x;
            e.ends.iter_mut().for_each(|v| shift(v, 8 * i));
        }
        for f in &mut instance.faces {
            f.id.index += 6 * i;
            f.placement.translation[0] += x;
            for coedge in f.loops.iter_mut().flatten() {
                shift(&mut coedge.edge, 12 * i);
            }
        }
        for body in &mut instance.ownership.bodies {
            body.id.index += i;
            body.first_key.index += i;
            body.bounding.id.index += i;
            if let transfer::Members::Faces(faces) = &mut body.bounding.contents {
                faces.iter_mut().for_each(|f| f.index += 6 * i);
            }
        }
        array.vertices.extend(instance.vertices);
        array.edges.extend(instance.edges);
        array.faces.extend(instance.faces);
        array.ownership.bodies.extend(instance.ownership.bodies);
    }
    let (part, _) = array.to_part()?;
    assert_eq!(part.faces().count(), 3072);
    Ok(part)
}

fn pin(x: f64, y: f64) -> Result<Part> {
    let (mut pin, _) = ops::cylinder(1., 20.)?;
    pin.edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(x, y, -5.))))?;
    Ok(pin)
}

fn main() -> Result<()> {
    let case = std::env::args().nth(1).ok_or("missing case")?;
    if matches!(case.as_str(), "edges-alone" | "edges-start" | "edges-each") {
        return edge_edits(&case);
    }
    let source = match case.as_str() {
        "rims" => ops::cylinder(6., 10.)?.0,
        name if name.starts_with("large-") => box_array()?,
        _ => ops::cuboid(40., 30., 10.)?.0,
    };
    let mut part = source.with_empty_cache_for_test();
    if !case.ends_with("-cold") || case.starts_with("cut-") {
        warm(&part)?;
    }
    match case.as_str() {
        "move" => {
            part.edit(|op| op.move_by(&Isometry3::from_translation(Vector3::X)))?;
        }
        "failed-read" => {
            let key = part.key();
            let failure = part.edit(|op| {
                op.move_by(&Isometry3::from_translation(Vector3::X))?;
                Err::<(), _>(OperationError::Removed)
            });
            assert!(matches!(failure, Err(OperationError::Removed)));
            assert_eq!(key, part.key());
            warm(&part)?;
        }
        "cut-one-warm" | "cut-three-warm" | "cut-one-cold" | "cut-three-cold" => {
            let count = if case.starts_with("cut-one") { 1 } else { 3 };
            let tools = (0..count)
                .map(|i| pin(5. + f64::from(i) * 10., 5.).map(|p| p.with_empty_cache_for_test()))
                .collect::<Result<Vec<_>>>()?;
            if case.ends_with("-warm") {
                tools.iter().try_for_each(warm)?;
            }
            let refs = tools.iter().collect::<Vec<_>>();
            ops::boolean_all(&mut part, &refs, BooleanOp::Cut)?;
            assert_eq!(part.faces().count(), 6 + refs.len());
        }
        "rims" => {
            let rims = part
                .edges()
                .filter(|(_, e)| e.ends()[0] == e.ends()[1])
                .map(|(k, _)| k)
                .collect::<Vec<_>>();
            assert_eq!(rims.len(), 2);
            ops::fillet(&mut part, &rims, 0.5)?;
            assert_eq!(part.faces().count(), 5);
        }
        "shell" => {
            let top = part.faces().nth(5).ok_or("missing top face")?.0;
            ops::shell(&mut part, 1., &[top])?;
            assert_eq!(part.faces().count(), 11);
        }
        "large-cut-cold" | "large-cut-warm" => {
            let tool = pin(5., 5.)?.with_empty_cache_for_test();
            ops::boolean(&mut part, &tool, BooleanOp::Cut)?;
            assert_eq!(part.faces().count(), 3073);
        }
        "large-fillet-cold" | "large-fillet-warm" => {
            let edge = part.edges().next().ok_or("missing box edge")?.0;
            ops::fillet(&mut part, &[edge], 0.25)?;
            assert_eq!(part.faces().count(), 3073);
        }
        _ => return Err("unknown case".into()),
    }
    Ok(())
}
