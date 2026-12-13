/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The records part of the contract in CONTRACT.md.

mod common;

use std::sync::Arc;

use common::edit_fork;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_spaces::Isometry3;

/// A box's faces by their place in key order, as the contract gives it: y = 0, x = its width,
/// y = its depth, x = 0, the bottom, the top.
const BOX_Y0: usize = 0;
const BOX_X: usize = 1;
const BOX_X0: usize = 3;
const BOX_BOTTOM: usize = 4;
const BOX_TOP: usize = 5;

/// The face at place `i` in `part`'s key order.
fn face(part: &Part, i: usize) -> FaceKey {
    part.faces().nth(i).expect("the part has the face").0
}

fn moved(b: Part, x: f64, y: f64, z: f64) -> Part {
    common::placed(&b, &Isometry3::translation(x, y, z))
}

fn cube(size: f64) -> Part {
    golf_ops::cuboid(size, size, size)
        .expect("the box is valid")
        .0
}

/// The operands the record's face sources name, with how many faces come from each.
fn face_operands(record: &OperationRecord) -> Vec<(golf_core::part::PartKey, usize)> {
    let mut counts = std::collections::BTreeMap::new();
    for (x, s) in &record.sources {
        if matches!(x, Entity::Face(_)) && matches!(s.key, Entity::Face(_)) {
            *counts.entry(s.part).or_insert(0) += 1;
        }
    }
    counts.into_iter().collect()
}

#[test]
fn sources_name_their_operand_where_both_have_the_same_keys() {
    // Independent movements produce matching record keys in different part streams.
    let mut fused = moved(cube(10.), 1., 1., 1.);
    let a = fused.snapshot().expect("complete part snapshot");
    let b = moved(cube(10.), 6., 6., 6.);
    assert_eq!(
        a.faces().map(|(f, _)| f).collect::<Vec<_>>(),
        b.faces().map(|(f, _)| f).collect::<Vec<_>>()
    );
    let record = golf_ops::boolean(&mut fused, &b, BooleanOp::Fuse).expect("the boxes fuse");
    // The target's three faces away from the other box stay as they are, with no source; its
    // three cut faces receive new keys; the other box's six faces are new.
    let unchanged = fused.faces().filter(|(f, _)| a.face(*f).is_ok()).count();
    assert_eq!(unchanged, 3);
    assert_eq!(face_operands(&record), vec![(a.key(), 3), (b.key(), 6)]);
    assert_eq!(
        record
            .changed
            .iter()
            .filter(|e| matches!(e, Entity::Face(_)))
            .count(),
        3
    );
    // Each face comes from a face of its source operand on its own surface.
    for (x, s) in &record.sources {
        let (Entity::Face(made), Entity::Face(from)) = (*x, s.key) else {
            continue;
        };
        let operand = if s.part == a.key() {
            &a
        } else {
            assert_eq!(s.part, b.key());
            &b
        };
        let ours = fused
            .face(made)
            .expect("the face exists")
            .surface()
            .expect("placed face");
        let theirs = operand
            .face(from)
            .expect("the source exists")
            .surface()
            .expect("placed face");
        let (_, inside) = fused
            .face(made)
            .expect("the face exists")
            .point_inside()
            .expect("placed face")
            .expect("the face has a point inside");
        let local = theirs.isometry.inverse_transform_point(inside.raw());
        assert!(local.z.abs() <= 1e-9, "{x:?} is not on {s:?}");
        assert!(ours.same_geometry(&theirs) || s.part == b.key());
    }
}

#[test]
fn several_tools_in_groups_are_traced_to_each_tool() {
    // Two crossing bars, which go in separate passes, through a plate.
    let mut plate = moved(
        golf_ops::cuboid(40., 40., 2.).expect("valid").0,
        -20.,
        -20.,
        0.,
    );
    let bar = |w: f64, h: f64| {
        moved(
            golf_ops::cuboid(w, h, 10.).expect("valid").0,
            -w / 2.,
            -h / 2.,
            -4.,
        )
    };
    let tools = [bar(30., 2.), bar(2., 30.)];
    let before = plate.key();
    let record = golf_ops::boolean_all(&mut plate, &[&tools[0], &tools[1]], BooleanOp::Cut)
        .expect("the bars cut the plate");
    let operands = face_operands(&record)
        .into_iter()
        .map(|(o, _)| o)
        .collect::<Vec<_>>();
    assert_eq!(operands, vec![before, tools[0].key(), tools[1].key()]);
}

#[test]
fn an_offset_s_faces_are_traced_through_its_rounding_to_the_part() {
    let (_, record) =
        edit_fork(&cube(10.), |target| golf_ops::offset(target, 1.)).expect("the box offsets");
    // The six moved faces come from the six faces, the twelve edges' cylinders from the edges and
    // the eight corners' spheres from the vertices.
    let kinds = |pick: fn(&Entity) -> bool| {
        record
            .sources
            .iter()
            .filter(|(x, s)| matches!(x, Entity::Face(_)) && pick(&s.key) && s.part == record.input)
            .count()
    };
    assert_eq!(
        [
            kinds(|e| matches!(e, Entity::Face(_))),
            kinds(|e| matches!(e, Entity::Edge(_))),
            kinds(|e| matches!(e, Entity::Vertex(_))),
        ],
        [6, 12, 8]
    );
}

#[test]
fn a_sweep_of_one_piece_records_everything_it_made() {
    let p = |x: f64, y: f64| golf_spaces::Point2::new(x, y);
    let c = [p(-1., -1.), p(1., -1.), p(1., 1.), p(-1., 1.)];
    let mut square = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    square.polygon(&c);
    let region = golf_sketch::regions(&golf_sketch::wires(&square, 1e-9).expect("valid"))
        .pop()
        .expect("a region");
    let path = [golf_surfacing::PathSegment::Line {
        from: golf_spaces::Point3::ZERO,
        to: golf_spaces::Point3::new(0., 0., 5.),
    }];
    let (part, record) =
        golf_ops::sweep(&region, &Isometry3::IDENTITY, &path).expect("the square sweeps");
    let all = part.vertices().count()
        + part.edges().count()
        + part.faces().count()
        + part.curves().count()
        + part.surfaces().count();
    assert_eq!(
        record.made.len(),
        all + part.shells().count() + part.bodies().count()
    );
}

#[test]
fn a_warm_cut_keeps_an_untouched_domain_and_matches_the_cold_cuts_sources() {
    let original = cube(10.);
    let mut target = original
        .fork()
        .expect("independent cut")
        .0
        .with_empty_cache_for_test();
    let tool = moved(cube(4.), 8., 8., 8.).with_empty_cache_for_test();
    let cold_tool = tool
        .snapshot()
        .expect("complete part snapshot")
        .with_empty_cache_for_test();
    let side = face(&target, BOX_X0);
    let domain = target.face(side).expect("side").domain().expect("domain");
    let before = target.key();
    let (record, _) = target
        .edit(|operation| {
            golf_ops::apply_booleans(operation, &[&tool], BooleanOp::Cut)?;
            operation.report().map_err(golf_ops::OpError::from)
        })
        .expect("warm cut");
    let mut cold = original.with_empty_cache_for_test();
    let reference = golf_ops::boolean(&mut cold, &cold_tool, BooleanOp::Cut).expect("cold cut");
    assert_same_report(&record, &reference);
    assert_eq!(record.input, before);
    assert_eq!(record.output, target.key());
    assert!(
        record
            .sources
            .iter()
            .any(|(_, source)| source.part == tool.key())
    );
    assert_eq!(
        target.mass_properties().expect("warm volume").volume,
        cold.mass_properties().expect("cold volume").volume
    );
    assert!(Arc::ptr_eq(
        &domain,
        &target
            .face(side)
            .expect("untouched side")
            .domain()
            .expect("retained domain")
    ));
}

#[test]
fn two_runs_give_the_same_part_and_record() {
    let runs = |f: &dyn Fn() -> (Part, OperationRecord)| {
        let (a, ra) = f();
        let (b, rb) = f();
        assert_same_report(&ra, &rb);
        let volume = |x: &Part| x.mass_properties().expect("domains").volume;
        assert_eq!(volume(&a), volume(&b));
        let keys = |x: &Part| {
            (
                x.faces().map(|(f, _)| f).collect::<Vec<_>>(),
                x.edges().map(|(e, _)| e).collect::<Vec<_>>(),
            )
        };
        assert_eq!(keys(&a), keys(&b));
    };
    let box_ = cube(10.);
    let other = moved(cube(10.), 5., 5., 5.);
    runs(&|| {
        edit_fork(&box_, |target| {
            golf_ops::boolean(target, &other, BooleanOp::Cut)
        })
        .expect("cuts")
    });
    let edges = box_.edges().map(|(e, _)| e).collect::<Vec<_>>();
    runs(&|| edit_fork(&box_, |target| golf_ops::fillet(target, &edges, 1.)).expect("rounds"));
    runs(&|| edit_fork(&box_, |target| golf_ops::chamfer(target, &edges, 1.)).expect("bevels"));
    runs(&|| edit_fork(&box_, |target| golf_ops::offset(target, 1.)).expect("offsets"));
    let top = face(&box_, BOX_TOP);
    runs(&|| edit_fork(&box_, |target| golf_ops::shell(target, 1., &[top])).expect("shells"));
    let sides = box_
        .faces()
        .map(|(f, _)| f)
        .filter(|&f| f != top)
        .take(2)
        .collect::<Vec<_>>();
    let neutral = golf_surfacing::Through {
        point: golf_spaces::Point3::ZERO,
        direction: golf_spaces::Vector3::Z,
    };
    runs(&|| {
        edit_fork(&box_, |target| {
            golf_ops::draft(target, &sides, &neutral, 0.05)
        })
        .expect("drafts")
    });
    let tools = [moved(cube(2.), 1., 1., 9.), moved(cube(2.), 6., 6., 9.)];
    runs(&|| {
        edit_fork(&box_, |target| {
            golf_ops::boolean_all(target, &[&tools[0], &tools[1]], BooleanOp::Fuse)
        })
        .expect("fuses")
    });
    let square = || {
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.polygon(
            &[(1., 0.), (2., 0.), (2., 1.), (1., 1.)].map(|(x, y)| golf_spaces::Point2::new(x, y)),
        );
        golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
            .pop()
            .expect("a region")
    };
    let axis = golf_ops::Axis {
        origin: golf_spaces::Point2::ZERO,
        direction: golf_spaces::Vector2::new(0., 1.),
    };
    runs(&|| golf_ops::revolve(&square(), &Isometry3::IDENTITY, axis, 1.).expect("revolves"));
    runs(&|| {
        golf_ops::loft(
            &[
                (&square(), Isometry3::IDENTITY),
                (&square(), Isometry3::translation(0., 0., 3.)),
            ],
            golf_ops::LoftMatching::Length,
        )
        .expect("lofts")
    });
    let path = [golf_surfacing::PathSegment::Line {
        from: golf_spaces::Point3::new(1.5, 0.5, 0.),
        to: golf_spaces::Point3::new(1.5, 0.5, 4.),
    }];
    runs(&|| golf_ops::sweep(&square(), &Isometry3::IDENTITY, &path).expect("sweeps"));
}

#[test]
fn a_boolean_keeps_what_it_does_not_cut_with_its_keys() {
    // A box with one edge split at a vertex only its two halves use, far from the hole cut later.
    let mut part = cube(10.);
    let far = part
        .edges()
        .find(|(_, e)| {
            let [a, b] = e
                .ends()
                .map(|v| part.vertex(v).expect("exists").point_local());
            a.z == 10. && b.z == 10. && a.y == 10. && b.y == 10.
        })
        .expect("the box has an edge along its top at y = 10")
        .0;
    {
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        operation
            .split_edge(far, golf_core::geometry::Umm(5.))
            .expect("the split lies inside the edge");
        part = operation.commit().expect("the split accepts").0;
    }
    let top = face(&part, BOX_TOP);
    let side = face(&part, BOX_X0);
    let stream = part.key().stream();
    let edges = part.edges().count();
    let hole = moved(golf_ops::cylinder(1., 20.).expect("valid").0, 7., 3., -5.);
    let record = golf_ops::boolean(&mut part, &hole, BooleanOp::Cut).expect("the hole is cut");
    assert_eq!(part.key().stream(), stream);
    assert_eq!(part.face_record(side).map(|_| ()), Ok(()));
    assert_eq!(record.revisions.face(side), Ok(Some(side)));
    // The top and bottom are cut and receive mapped keys; the split edge is not joined again.
    assert!(
        record.changed.contains(&Entity::Face(
            record
                .revisions
                .face(top)
                .expect("the map is valid")
                .expect("the top remains")
        ))
    );
    assert_eq!(part.edges().count(), edges + 2);
}

#[test]
fn a_fillet_and_a_draft_keep_the_faces_they_do_not_reach() {
    // A box's upright edge at x = y = 10 rounded: the faces at x = 0 and y = 0 do not touch it.
    let mut part = cube(10.);
    let upright = part
        .edges()
        .find(|(_, e)| {
            let [a, b] = e
                .ends()
                .map(|v| part.vertex(v).expect("exists").point_local());
            a.x == 10. && b.x == 10. && a.y == 10. && b.y == 10.
        })
        .expect("the upright edge")
        .0;
    let far = [BOX_X0, BOX_Y0].map(|i| face(&part, i));
    let stream = part.key().stream();
    golf_ops::fillet(&mut part, &[upright], 1.).expect("the edge rounds");
    assert_eq!(part.key().stream(), stream);
    for f in far {
        assert_eq!(part.face_record(f).map(|_| ()), Ok(()));
        assert!(part.face(f).is_ok());
    }
    // The side at x = 0 drafted about the bottom: the side at x = 10 and the bottom keep theirs.
    let mut part = cube(10.);
    let side = face(&part, BOX_X0);
    let kept = [BOX_X, BOX_BOTTOM].map(|i| face(&part, i));
    let stream = part.key().stream();
    let neutral = golf_surfacing::Through {
        point: golf_spaces::Point3::ZERO,
        direction: golf_spaces::Vector3::Z,
    };
    golf_ops::draft(&mut part, &[side], &neutral, 0.1).expect("the side drafts");
    assert_eq!(part.key().stream(), stream);
    for f in kept {
        assert_eq!(part.face_record(f).map(|_| ()), Ok(()));
        assert!(part.face(f).is_ok());
    }
}

#[test]
fn building_cutting_shelling_and_measuring_mesh_nothing() {
    let (block, _) = golf_ops::cuboid(10., 10., 10.).expect("the box is valid");
    let (pin, _) = golf_ops::cylinder(2., 20.).expect("the cylinder is valid");
    let pin = common::placed(&pin, &Isometry3::translation(5., 5., -5.));
    let mut drilled = block
        .fork()
        .expect("the drilled variant forks before editing")
        .0;
    golf_ops::boolean(&mut drilled, &pin, BooleanOp::Cut).expect("the box cuts");
    let mut hollow = block
        .fork()
        .expect("the hollow variant forks before editing")
        .0;
    let top = face(&hollow, BOX_TOP);
    golf_ops::shell(&mut hollow, 1., &[top]).expect("the box hollows");
    for part in [&block, &drilled, &hollow] {
        part.mass_properties().expect("every face has a domain");
        assert!(part.faces().all(|(f, _)| {
            !part.holds(golf_core::part::Level::FaceMesh, f)
                && !part.holds(golf_core::part::Level::EdgePoints, f)
        }));
    }
}

#[test]
fn a_boolean_of_a_part_with_two_vertices_at_one_point_is_the_same_every_time() {
    // Two boxes touching at a corner: the part has a vertex of its own for each, at one point.
    let touching = edit_fork(&cube(10.), |target| {
        golf_ops::boolean(target, &moved(cube(10.), 10., 10., 10.), BooleanOp::Fuse)
    })
    .expect("fuses")
    .0;
    assert_eq!(touching.vertices().count(), 16);
    // Each run makes its own hash maps, which order their entries differently.
    for op in [BooleanOp::Cut, BooleanOp::Fuse, BooleanOp::Common] {
        let tool = moved(cube(10.), 5., 5., 5.);
        let run = || edit_fork(&touching, |target| golf_ops::boolean(target, &tool, op));
        let first = run();
        for _ in 0..40 {
            let again = run();
            match (&first, &again) {
                (Ok((a, ra)), Ok((b, rb))) => {
                    assert_same_report(ra, rb);
                    let keys = |x: &Part| {
                        (
                            x.faces().map(|(f, _)| f).collect::<Vec<_>>(),
                            x.edges().map(|(e, _)| e).collect::<Vec<_>>(),
                            x.vertices().map(|(v, _)| v).collect::<Vec<_>>(),
                        )
                    };
                    assert_eq!(keys(a), keys(b));
                }
                (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
                _ => panic!("a run succeeded and another failed"),
            }
        }
    }
}

fn assert_same_report(a: &OperationRecord, b: &OperationRecord) {
    assert_eq!(a.made, b.made);
    assert_eq!(a.changed, b.changed);
    assert_eq!(a.removed, b.removed);
    let sources = |report: &OperationRecord| {
        report
            .sources
            .iter()
            .map(|&(entity, source)| {
                (
                    entity,
                    (source.part != report.input).then_some(source.part),
                    source.key,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sources(a), sources(b));
    let tolerances = |report: &OperationRecord| {
        report
            .tolerances
            .iter()
            .map(|event| (event.target.key, event.from, event.to, event.reason))
            .collect::<Vec<_>>()
    };
    assert_eq!(tolerances(a), tolerances(b));
}

#[test]
fn drafting_planes_and_curved_faces_has_no_sources_for_unchanged_edges() {
    let neutral = golf_surfacing::Through {
        point: golf_spaces::Point3::ZERO,
        direction: golf_spaces::Vector3::Z,
    };
    for curved in [false, true] {
        let block = cube(10.);
        let side = face(&block, BOX_X0);
        let bottom_edge = block
            .edges()
            .find(|(_, edge)| {
                edge.ends().iter().all(|&vertex| {
                    block
                        .vertex(vertex)
                        .expect("the endpoint exists")
                        .point_local()
                        .z
                        == 0.
                })
            })
            .expect("the box has bottom edges")
            .0;
        let part = if curved {
            let bore = moved(
                golf_ops::cylinder(1., 20.).expect("the bore constructs").0,
                7.,
                7.,
                -5.,
            );
            edit_fork(&block, |target| {
                golf_ops::boolean(target, &bore, BooleanOp::Cut)
            })
            .expect("the bore cuts through")
            .0
        } else {
            block
        };
        part.face(side)
            .expect("the bore leaves the distant side unchanged");
        let (drafted, record) = edit_fork(&part, |target| {
            golf_ops::draft(target, &[side], &neutral, 0.1)
        })
        .expect("the side drafts");
        drafted
            .edge(bottom_edge)
            .expect("the neutral plane keeps the bottom edge");
        let unchanged = part
            .edges()
            .filter(|(key, _)| drafted.edge(*key).is_ok())
            .map(|(key, _)| Entity::Edge(key))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            record
                .sources
                .iter()
                .filter(|(target, _)| unchanged.contains(target))
                .copied()
                .collect::<Vec<_>>(),
            vec![]
        );
    }
}
