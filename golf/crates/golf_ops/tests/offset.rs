/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The offsets, shells and drafts part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::PI;

use common::edit_fork;
use golf_core::geometry::Curve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::mesh::Tolerance;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_surfacing::Through;

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;
/// How far a vertex, where three moved planes meet, may be from its closed form by rounding.
const VERTEX_ROUNDING: f64 = 1e-14;
/// The same, where the planes are a degree apart, which multiplies rounding by about 3,000.
const SHALLOW_VERTEX_ROUNDING: f64 = 1e-10;

fn check(part: &Part, volume: f64, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
    let mesh = common::whole_mesh(part, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

fn cube() -> Part {
    golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0
}

/// The faces at places `places` in `part`'s key order.
fn faces(part: &Part, places: impl IntoIterator<Item = usize>) -> Vec<FaceKey> {
    let all = part.faces().map(|(f, _)| f).collect::<Vec<_>>();
    places.into_iter().map(|i| all[i]).collect()
}

/// A box's faces by their place in key order, as the contract gives it: its four sides, then its
/// bottom and its top.
const BOX_SIDES: [usize; 4] = [0, 1, 2, 3];
const BOX_TOP: usize = 5;

#[test]
fn a_box_offset_out_is_rounded_by_the_distance() {
    let (out, _) =
        edit_fork(&cube(), |target| golf_ops::offset(target, 1.)).expect("the box offsets");
    // The box swept by a ball: its faces, a quarter cylinder along each edge, and a ball.
    check(&out, 1000. + 600. + 30. * PI + 4. * PI / 3., 26, 48);
}

#[test]
fn a_box_offset_in_is_a_smaller_box() {
    let (inside, _) =
        edit_fork(&cube(), |target| golf_ops::offset(target, -1.)).expect("the box offsets");
    check(&inside, 512., 6, 12);
}

#[test]
fn a_box_offset_in_by_less_than_the_merging_distance_moves_its_vertices() {
    for distance in [5e-7, 1e-7] {
        let (inside, _) = edit_fork(&cube(), |target| golf_ops::offset(target, -distance))
            .expect("the box offsets");
        let side = 10. - 2. * distance;
        check(&inside, side * side * side, 6, 12);
        for (_, v) in inside.vertices() {
            let p = v.point_local();
            for c in [p.x, p.y, p.z] {
                assert!(
                    (c - distance).abs().min((c - (10. - distance)).abs()) <= VERTEX_ROUNDING,
                    "a vertex at {p:?} is not on the moved faces"
                );
            }
        }
    }
}

#[test]
fn an_l_offset_in_is_rounded_round_its_inner_edge() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let c = [
        p(0., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(4., 10.),
        p(0., 10.),
    ];
    let mut l = Sketch::new(SketchSurface::XY);
    l.polygon(&c);
    let region = regions(&wires(&l, 1e-9).expect("the segments are valid"))
        .pop()
        .expect("the outline bounds a region");
    let (part, _) = golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.).expect("it extrudes");
    let (inside, _) =
        edit_fork(&part, |target| golf_ops::offset(target, -1.)).expect("the part offsets");
    // The outline less a band of 1, round about its inner corner, over a height of 3.
    check(&inside, 3. * (29. - PI / 4.), 9, 21);
}

#[test]
fn a_box_shelled_open_at_its_top_has_walls_of_the_thickness() {
    let part = cube();
    let top = faces(&part, [BOX_TOP]);
    let (hollow, _) =
        edit_fork(&part, |target| golf_ops::shell(target, 1., &top)).expect("the box shells");
    check(&hollow, 1000. - 8. * 8. * 9., 11, 24);
}

#[test]
fn shell_selects_solids_by_opening_and_rolls_back_all_selected_bodies() {
    for other_size in [10., 1.] {
        let mut part = cube();
        let other = common::placed(
            &golf_ops::cuboid(other_size, other_size, other_size)
                .expect("positive size")
                .0,
            &Isometry3::translation(30., 2., 7.),
        );
        part.edit(|op| golf_ops::apply_gather(op, &[&other]))
            .expect("two solids");
        let other_key = part.bodies().last().expect("second solid").0;
        let top = faces(&part, [BOX_TOP]);
        let saved = part.snapshot().expect("complete input");
        let (open, _) =
            edit_fork(&part, |target| golf_ops::shell(target, 1., &top)).expect("open one solid");
        assert!(std::ptr::eq(
            open.body(other_key).expect("untouched solid"),
            saved.body(other_key).expect("input solid")
        ));
        let result = golf_ops::shell(&mut part, 1., &[]);
        if other_size == 1. {
            assert!(result.is_err());
            assert_eq!(part.key(), saved.key());
        } else {
            result.expect("both solids hollowed");
            assert_eq!(part.bodies().count(), 2);
            assert!((part.mass_properties().expect("two hollow boxes").volume - 976.).abs() < 1e-7);
        }
    }
}

#[test]
fn a_boxs_sides_drafted_about_its_bottom_lean_in() {
    let part = cube();
    let sides = faces(&part, BOX_SIDES);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let angle = 5f64.to_radians();
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides, &neutral, angle)
    })
    .expect("the box drafts");
    let top = 10. - 20. * angle.tan();
    check(&drafted, 10. / 3. * (100. + top * top + 10. * top), 6, 12);
}

#[test]
fn an_offset_past_half_a_wall_is_refused_rather_than_turned_inside_out() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let mut frame = Sketch::new(SketchSurface::XY);
    for (lo, hi) in [(0., 10.), (1., 9.)] {
        frame.polygon(&[p(lo, lo), p(hi, lo), p(hi, hi), p(lo, hi)]);
    }
    let region = regions(&wires(&frame, 1e-9).expect("the segments are valid"))
        .into_iter()
        .find(|r| !r.holes.is_empty())
        .expect("the squares bound a frame");
    let (part, _) = golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.).expect("it extrudes");
    assert_eq!(
        edit_fork(&part, |target| golf_ops::offset(target, -0.6)).map(|_| ()),
        Err(OpError::Invalid("faces moved past each other"))
    );
}

/// The prism `corners` bound, extruded 10.
fn prism(corners: &[Point2]) -> Part {
    let mut outline = Sketch::new(SketchSurface::XY);
    outline.polygon(corners);
    let region = regions(&wires(&outline, 1e-9).expect("the segments are valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("it extrudes")
        .0
}

#[test]
fn a_step_shelled_open_at_its_lower_face_keeps_its_riser_wall_whole() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let step = prism(&[
        p(0., 0.),
        p(20., 0.),
        p(20., 5.),
        p(10., 5.),
        p(10., 10.),
        p(0., 10.),
    ]);
    // The face at y = 5, the outline's third side, which meets the riser at x = 10 along a concave
    // edge.
    let lower = faces(&step, [2]);
    let plane = step
        .face(lower[0])
        .expect("the face exists")
        .surface_local();
    assert!(
        matches!(*plane.as_geometry(), golf_core::geometry::Surface::Plane(_))
            && (plane.isometry.translation().y - 5.).abs() <= VERTEX_ROUNDING
            && ((plane.isometry.rotation() * Vector3::Z).y.abs() - 1.).abs() <= VERTEX_ROUNDING,
        "the outline's third side is the plane y = 5"
    );
    let (hollow, _) =
        edit_fork(&step, |target| golf_ops::shell(target, 1., &lower)).expect("the step shells");
    // An 8 × 8 × 8 cavity under the upper face and a 10 × 4 × 8 one under the lower.
    // Inside, the riser's wall meets a strip of the inside's opening plane under it.
    check(&hollow, 1500. - 512. - 320., 16, 40);
}

#[test]
fn a_fused_step_shelled_open_at_its_higher_face_is_rounded_inside_its_concave_edge() {
    // The lower box centred on the origin, the higher on (-5, 0, 7.5).
    let low = common::placed(
        &golf_ops::cuboid(20., 10., 10.).expect("the box is valid").0,
        &Isometry3::translation(-10., -5., -5.),
    );
    let high = common::placed(
        &golf_ops::cuboid(10., 10., 5.).expect("the box is valid").0,
        &Isometry3::translation(-10., -5., 5.),
    );
    let (step, fused) = edit_fork(&low, |target| {
        golf_ops::boolean(target, &high, golf_ops::BooleanOp::Fuse)
    })
    .expect("the boxes fuse");
    // The face the fuse made from the higher box's top.
    let high_top = Entity::Face(faces(&high, [BOX_TOP])[0]);
    let top = fused
        .sources
        .iter()
        .filter_map(|&(made, from)| match (made, from.part, from.key) {
            (Entity::Face(f), source, entity) if source == high.key() && entity == high_top => {
                Some(f)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(top.len(), 1);
    let before = step.key();
    let mut hollow = step;
    let record = golf_ops::shell(&mut hollow, 1., &top).expect("the step shells");
    // The inside's rounding is traced back to the step, the only operand.
    let operands = record
        .sources
        .iter()
        .map(|(_, s)| s.part)
        .collect::<Vec<_>>();
    assert_eq!(operands, vec![before; record.sources.len()]);
    // The cavity is the step less a band of 1, open at the top: 18 × 8 × 8 under the lower face,
    // 8 × 8 × 6 above it, and the corner under the concave edge, 1 × 8 less a quarter circle.
    let cavity = 18. * 8. * 8. + 8. * 8. * 6. + 8. * (1. - PI / 4.);
    check(&hollow, 2500. - cavity, 16, 39);
}

#[test]
fn an_l_offset_out_is_rounded_round_its_convex_edges_and_sharp_at_its_concave_one() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let l = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(4., 10.),
        p(0., 10.),
    ]);
    let (out, _) = edit_fork(&l, |target| golf_ops::offset(target, 1.)).expect("the L offsets");
    // Each cross-section is the outline offset by s, of area 64 + 40 s + (5π/4 - 1) s²: s = 1 over
    // the height of 10, and s = √(1 - t²) for t up to 1 above and below.
    let area = 64. + 40. + 5. * PI / 4. - 1.;
    let ends = 2. * (64. + 40. * PI / 4. + (5. * PI / 4. - 1.) * 2. / 3.);
    // Its 8 planes, a cylinder on each of its 17 convex edges and a sphere at each of its 10
    // corners of three; the two cylinders at each end of the concave edge meet in a mitre.
    check(&out, 10. * area + ends, 35, 67);
}

#[test]
fn an_edge_moved_to_less_than_its_own_tolerance_is_refused() {
    const EDGE_TOLERANCE: f64 = 1e-4;
    let mut slab = golf_ops::cuboid(10., 10., 1.).expect("the slab is valid").0;
    let edges = slab.edges().map(|(e, _)| e).collect::<Vec<_>>();
    slab.edit(|operation| {
        let mut batch = operation.batch()?;
        for &e in &edges {
            let edge = batch.edge(e)?;
            batch.raise_edge_tolerance(edge, EDGE_TOLERANCE, golf_core::part::Reason::Gap)?;
        }
        batch.materialize().map(|_| ())
    })
    .expect("the tolerance edit preserves structure");
    // Moved in by `d`, the slab's upright edges are 1 - 2d long.
    let inset = |length: f64| {
        edit_fork(&slab, |target| {
            golf_ops::offset(target, -(1. - length) / 2.)
        })
        .map(|_| ())
    };
    assert_eq!(
        inset(EDGE_TOLERANCE / 2.),
        Err(OpError::Invalid("faces moved past an edge between them"))
    );
    assert_eq!(inset(2. * EDGE_TOLERANCE), Ok(()));
}

#[test]
fn a_negative_draft_leans_the_sides_out_and_keeps_their_tolerances() {
    let mut part = cube();
    let mut sides = faces(&part, BOX_SIDES);
    {
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        for &f in &sides {
            let face = edit.face(f).expect("the face belongs to the part");
            edit.raise_face_tolerance(face, 1e-5, golf_core::part::Reason::Gap)
                .expect("the tolerance is a length");
        }
        edit.materialize()
            .expect("the tolerance edit preserves structure");
        let (accepted, changes) = operation.commit().expect("the edit accepts");
        part = accepted;
        sides = sides
            .into_iter()
            .map(|face| {
                changes
                    .face(face)
                    .expect("the map is valid")
                    .expect("the face remains")
            })
            .collect();
    }
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let angle = -5f64.to_radians();
    let (drafted, report) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides, &neutral, angle)
    })
    .expect("the box drafts");
    let top = 10. - 20. * angle.tan();
    check(&drafted, 10. / 3. * (100. + top * top + 10. * top), 6, 12);
    // Each moved face keeps the tolerance it had, which is more than its new plane needs.
    for &f in &sides {
        assert_eq!(
            drafted
                .face(
                    report
                        .revisions
                        .face(f)
                        .expect("the map is valid")
                        .expect("draft retains the face")
                )
                .expect("the revised face exists")
                .tolerance(),
            1e-5
        );
    }
}

#[test]
fn offsets_shells_and_drafts_refuse_what_they_cannot_do() {
    let part = cube();
    let sides = faces(&part, BOX_SIDES);
    let up = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let draft = |neutral: &Through, angle: f64| {
        edit_fork(&part, |target| {
            golf_ops::draft(target, &sides, neutral, angle)
        })
        .map(|_| ())
    };
    assert_eq!(
        draft(&up, PI / 2.),
        Err(OpError::Invalid(
            "a draft needs an angle between a quarter turn either way"
        ))
    );
    let nowhere = Through {
        point: Point3::ZERO,
        direction: Vector3::ZERO,
    };
    assert_eq!(
        draft(&nowhere, 0.1),
        Err(OpError::Invalid("a neutral plane needs a direction"))
    );
    let top = faces(&part, [BOX_TOP]);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::draft(target, &top, &up, 0.1)).map(|_| ()),
        Err(OpError::Invalid(
            "drafting a face parallel to the neutral plane"
        ))
    );
    assert_eq!(
        edit_fork(&part, |target| golf_ops::offset(target, 0.)).map(|_| ()),
        Err(OpError::Invalid("an offset needs a non-zero distance"))
    );
    assert_eq!(
        edit_fork(&part, |target| golf_ops::shell(target, -1., &top)).map(|_| ()),
        Err(OpError::Invalid("a shell needs a positive thickness"))
    );
    // The last face of a prism of eight faces, which a box of six does not have.
    let p = |x: f64, y: f64| Point2::new(x, y);
    let l = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(4., 10.),
        p(0., 10.),
    ]);
    let other = l
        .faces()
        .map(|(f, _)| f)
        .max()
        .into_iter()
        .collect::<Vec<_>>();
    assert!(part.face(other[0]).is_err());
    assert_eq!(
        edit_fork(&part, |target| golf_ops::shell(target, 1., &other)).map(|_| ()),
        Err(OpError::Invalid(
            "an opening that is not a face of the part"
        ))
    );
}

#[test]
fn an_offset_needs_a_finite_non_zero_distance_and_a_body_or_sheet() {
    let empty = Part::new().expect("an empty part");
    let solid = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    for offset in [golf_ops::offset, golf_ops::offset_sharp] {
        for (part, distance, refusal) in [
            (&empty, 1., "an offset needs a body or sheet"),
            (&empty, 0., "an offset needs a non-zero distance"),
            (&empty, f64::NAN, "an offset needs a non-zero distance"),
            (&solid, f64::NAN, "an offset needs a non-zero distance"),
            (&solid, f64::INFINITY, "an offset needs a non-zero distance"),
        ] {
            assert_eq!(
                edit_fork(part, |target| offset(target, distance)).map(|_| ()),
                Err(OpError::Invalid(refusal))
            );
        }
    }
}

fn cylinder(r: f64, h: f64) -> Part {
    golf_ops::cylinder(r, h).expect("the cylinder is valid").0
}

#[test]
fn a_cylinder_offset_out_is_a_wider_cylinder_rounded_at_its_rims() {
    let (r, h, d) = (2., 5., 1.);
    let (out, _) =
        edit_fork(&cylinder(r, h), |target| golf_ops::offset(target, d)).expect("it offsets");
    // The wider cylinder, the two discs of the ends moved out, and round each rim a quarter of a
    // disc of radius d turned about the axis, its centre 4d/3π further out than the rim.
    let rims = 2. * (PI * d * d / 4.) * 2. * PI * (r + 4. * d / (3. * PI));
    check(
        &out,
        PI * (r + d) * (r + d) * h + 2. * PI * r * r * d + rims,
        5,
        4,
    );
}

#[test]
fn a_cylinder_offset_in_is_a_smaller_cylinder() {
    let (r, h, d) = (2., 5., 0.5);
    let (inner, _) =
        edit_fork(&cylinder(r, h), |target| golf_ops::offset(target, -d)).expect("it offsets");
    check(&inner, PI * (r - d) * (r - d) * (h - 2. * d), 3, 2);
}

#[test]
fn a_cylinder_shelled_open_at_its_top_is_a_cup() {
    let (r, h, t) = (2., 5., 0.5);
    let part = cylinder(r, h);
    // The cylinder's faces in key order: its side, its bottom, its top.
    let top = faces(&part, [2]);
    let (cup, _) = edit_fork(&part, |target| golf_ops::shell(target, t, &top)).expect("it shells");
    check(
        &cup,
        PI * r * r * h - PI * (r - t) * (r - t) * (h - t),
        5,
        4,
    );
}

#[test]
fn a_cylinder_drafted_about_its_bottom_is_a_cone() {
    let (r, h, angle) = (2., 5., 0.1_f64);
    let part = cylinder(r, h);
    let side = faces(&part, [0]);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (cone, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &side, &neutral, angle)
    })
    .expect("it drafts");
    let top = r - h * angle.tan();
    check(&cone, PI * h * (r * r + r * top + top * top) / 3., 3, 2);
}

/// A cylinder of radius 7.9375 standing 4 high on the origin, its side bounded by its two circles
/// and a seam edge along x = -7.9375, half way round from where its parameters start.
const SEAMED_CYLINDER: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(-7.9375,0.,0.));
#4=CARTESIAN_POINT('',(-7.9375,0.,4.));
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#10=CYLINDRICAL_SURFACE('',#8,7.9375);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=CIRCLE('',#8,7.9375);
#14=CIRCLE('',#9,7.9375);
#15=VECTOR('',#5,1.);
#16=LINE('',#3,#15);
#20=VERTEX_POINT('',#3);
#21=VERTEX_POINT('',#4);
#30=EDGE_CURVE('',#20,#20,#13,.T.);
#31=EDGE_CURVE('',#21,#21,#14,.T.);
#32=EDGE_CURVE('',#20,#21,#16,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#50=EDGE_LOOP('',(#40,#41,#42,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#10,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#11,.F.);
#56=EDGE_LOOP('',(#45));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#12,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

/// [`SEAMED_CYLINDER`]'s one part.
fn seamed_cylinder() -> Part {
    let read = golf_step_io::read(SEAMED_CYLINDER.as_bytes(), &Default::default())
        .expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.fork().expect("independent fixture").0
}

/// [`SEAMED_CYLINDER`]'s radius and height.
const SEAMED: (f64, f64) = (7.9375, 4.);

/// `part`'s face whose point inside `pick` chooses.
fn face_where(part: &Part, pick: impl Fn(Point3) -> bool) -> FaceKey {
    part.faces()
        .find(|(f, _)| {
            part.face(*f)
                .ok()
                .and_then(|face| face.point_inside_local())
                .is_some_and(|(_, p)| pick(p))
        })
        .map(|(f, _)| f)
        .expect("the part has such a face")
}

#[test]
fn a_cylinder_with_a_seam_offsets_as_one_without() {
    let (r, h) = SEAMED;
    let d = 1.;
    let (out, _) = edit_fork(&seamed_cylinder(), |target| golf_ops::offset(target, d))
        .expect("it offsets out");
    let rims = 2. * (PI * d * d / 4.) * 2. * PI * (r + 4. * d / (3. * PI));
    check(
        &out,
        PI * (r + d) * (r + d) * h + 2. * PI * r * r * d + rims,
        5,
        4,
    );
    let d = 0.5;
    let (inner, _) = edit_fork(&seamed_cylinder(), |target| golf_ops::offset(target, -d))
        .expect("it offsets in");
    check(&inner, PI * (r - d) * (r - d) * (h - 2. * d), 3, 2);
}

#[test]
fn a_cylinder_with_a_seam_shells_and_drafts_as_one_without() {
    let (r, h) = SEAMED;
    let part = seamed_cylinder();
    let t = 0.5;
    let top = face_where(&part, |p| p.z == h);
    let (cup, _) =
        edit_fork(&part, |target| golf_ops::shell(target, t, &[top])).expect("it shells");
    check(
        &cup,
        PI * r * r * h - PI * (r - t) * (r - t) * (h - t),
        5,
        4,
    );
    let angle = 0.1_f64;
    let part = seamed_cylinder();
    let side = face_where(&part, |p| p.z > 0. && p.z < h);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (cone, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &[side], &neutral, angle)
    })
    .expect("it drafts");
    let top = r - h * angle.tan();
    check(&cone, PI * h * (r * r + r * top + top * top) / 3., 3, 2);
}

/// The part the sketch bounds, extruded `h` up from z = 0.
fn extruded(s: &Sketch, h: f64) -> Part {
    let region = regions(&wires(s, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, h)
        .expect("it extrudes")
        .0
}

/// A `w` × `d` rectangle about the origin with its corners rounded to radius `r`, extruded `h`.
fn rounded_prism(w: f64, d: f64, r: f64, h: f64) -> Part {
    let p = Point2::new;
    let (x, y) = (w / 2., d / 2.);
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(-x + r, -y), p(x - r, -y));
    s.arc(p(x - r, -y + r), p(x - r, -y), PI / 2.)
        .expect("the arc turns");
    s.segment(p(x, -y + r), p(x, y - r));
    s.arc(p(x - r, y - r), p(x, y - r), PI / 2.)
        .expect("the arc turns");
    s.segment(p(x - r, y), p(-x + r, y));
    s.arc(p(-x + r, y - r), p(-x + r, y), PI / 2.)
        .expect("the arc turns");
    s.segment(p(-x, y - r), p(-x, -y + r));
    s.arc(p(-x + r, -y + r), p(-x, -y + r), PI / 2.)
        .expect("the arc turns");
    extruded(&s, h)
}

/// A slot of two sides `length` long and half circles of radius `r`, extruded `h`.
fn slot(length: f64, r: f64, h: f64) -> Part {
    let p = Point2::new;
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(0., -r), p(length, -r));
    s.arc(p(length, 0.), p(length, -r), PI)
        .expect("the arc turns");
    s.segment(p(length, r), p(0., r));
    s.arc(p(0., 0.), p(0., r), PI).expect("the arc turns");
    extruded(&s, h)
}

/// The faces that are planes facing `direction`.
fn facing(part: &Part, direction: Vector3) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, f)| {
            let s = f.surface_local();
            matches!(*s.as_geometry(), golf_core::geometry::Surface::Plane(_)) && {
                let n = s.isometry.rotation() * Vector3::Z;
                let n = if f.same_sense() { n } else { -n };
                (n - direction).length() < 1e-9
            }
        })
        .map(|(f, _)| f)
        .collect()
}

/// What rounding a convex corner of the half plane takes away, as its first moment about the axis:
/// the corner at distance `x` from the axis, rounded to radius `r` round a centre `r` in from both
/// sides.
fn corner_moment(x: f64, r: f64) -> f64 {
    r * r * (x - r / 2.) - PI * r * r / 4. * (x - r + 4. * r / (3. * PI))
}

#[test]
fn a_rounded_prisms_sides_drafted_about_its_bottom_are_planes_and_cones() {
    let (w, d, big, h, angle) = (20., 12., 3., 5., 0.05_f64);
    let part = rounded_prism(w, d, big, h);
    let ends = [facing(&part, Vector3::Z), facing(&part, -Vector3::Z)].concat();
    let sides = part
        .faces()
        .map(|(f, _)| f)
        .filter(|f| !ends.contains(f))
        .collect::<Vec<_>>();
    assert_eq!(sides.len(), 8);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides, &neutral, angle)
    })
    .expect("it drafts");
    // At height z every side is in by z tan(angle): the section's area, integrated up.
    let k = angle.tan();
    let volume = w * d * h - (w + d) * k * h * h + 4. / 3. * k * k * h * h * h
        - (4. - PI) * (big * big * h - big * k * h * h + k * k * h * h * h / 3.);
    check(&drafted, volume, 10, 24);
}

#[test]
fn a_slot_rounded_along_its_top_and_shelled_open_below_keeps_walls_of_the_thickness() {
    // A rounding of 0.8 on the ends' radius of 2 is a torus.
    let (length, big, h, r, t) = (8., 2., 5., 0.8, 0.5);
    let mut part = slot(length, big, h);
    let top = {
        let all = part.edges().map(|(e, _)| e).collect::<Vec<_>>();
        all.into_iter()
            .filter(|&e| {
                part.edge(e)
                    .expect("the edge exists")
                    .ends()
                    .iter()
                    .all(|&v| part.vertex(v).expect("the vertex exists").point_local().z == h)
            })
            .collect::<Vec<_>>()
    };
    part = edit_fork(&part, |target| golf_ops::fillet(target, &top, r))
        .expect("the top rounds")
        .0;
    let bottom = facing(&part, -Vector3::Z);
    assert_eq!(bottom.len(), 1);
    let (shelled, _) =
        edit_fork(&part, |target| golf_ops::shell(target, t, &bottom)).expect("it shells");
    // A slot of radius `big` rounded by `r` along the top, as a prism less what the rounding takes
    // along its sides and round its ends; the inside is the same, `t` smaller everywhere.
    let rounded = |big: f64, r: f64, h: f64| {
        h * (2. * big * length + PI * big * big)
            - 2. * length * r * r * (1. - PI / 4.)
            - 2. * PI * corner_moment(big, r)
    };
    let volume = rounded(big, r, h) - rounded(big - t, r - t, h - t);
    check(&shelled, volume, 19, 40);
}

#[test]
fn a_cylinder_rounded_at_its_top_and_offset_out_moves_the_rounding_and_rounds_its_bottom() {
    let (r, h, f, d) = (3., 5., 1., 0.5);
    let mut part = cylinder(r, h);
    let rim = {
        let all = part.edges().map(|(e, _)| e).collect::<Vec<_>>();
        all.into_iter()
            .filter(|&e| {
                let [v, _] = part.edge(e).expect("the edge exists").ends();
                part.vertex(v).expect("the vertex exists").point_local().z == h
            })
            .collect::<Vec<_>>()
    };
    part = edit_fork(&part, |target| golf_ops::fillet(target, &rim, f))
        .expect("the rim rounds")
        .0;
    let (out, _) = edit_fork(&part, |target| golf_ops::offset(target, d)).expect("it offsets");
    // In the half plane: the rectangle out to r + d from -d to h + d, its top corner rounded by
    // f + d and its bottom one by d, turned about the axis.
    let x = r + d;
    let moment = (h + 2. * d) * x * x / 2. - corner_moment(x, f + d) - corner_moment(x, d);
    check(&out, 2. * PI * moment, 5, 4);
}

#[test]
fn drafting_one_side_of_a_box_with_a_boss_leaves_its_other_edges_joined() {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let boss = common::placed(
        &cylinder(2., 3.),
        &Isometry3::from_translation(Vector3::new(5., 5., 9.)),
    );
    golf_ops::boolean(&mut part, &boss, golf_ops::BooleanOp::Fuse).expect("the boss is fused");
    let side = facing(&part, Vector3::X);
    assert_eq!(side.len(), 1);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let angle = 0.1_f64;
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &side, &neutral, angle)
    })
    .expect("it drafts");
    // The boss stands 2 above the box; the side leans in by 10 tan(angle) at the top: a wedge
    // off the box.
    check(&drafted, 1000. + 4. * PI * 2. - 500. * angle.tan(), 8, 14);
}

#[test]
fn a_rounded_prism_drafted_about_its_top_widens_downwards() {
    let (w, d, big, h, angle) = (20., 12., 3., 5., 0.05_f64);
    let part = rounded_prism(w, d, big, h);
    let ends = [facing(&part, Vector3::Z), facing(&part, -Vector3::Z)].concat();
    let sides = part
        .faces()
        .map(|(f, _)| f)
        .filter(|f| !ends.contains(f))
        .collect::<Vec<_>>();
    let neutral = Through {
        point: Point3::new(0., 0., h),
        direction: Vector3::Z,
    };
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides, &neutral, angle)
    })
    .expect("it drafts");
    // At depth t below the top every side is out by t tan(angle).
    let k = angle.tan();
    let volume = w * d * h + (w + d) * k * h * h + 4. / 3. * k * k * h * h * h
        - (4. - PI) * (big * big * h + big * k * h * h + k * k * h * h * h / 3.);
    check(&drafted, volume, 10, 24);
}

/// How far a point of an edge where a plane meets a cylinder or cone, about 15 from the origin,
/// may be from either surface's closed form by rounding.
const CONIC_ROUNDING: f64 = 1e-12;
/// How many steps Simpson's rule takes to integrate a section's area up a part; its error is far
/// below [`VOLUME`].
const SIMPSON_STEPS: u32 = 1000;

/// The integral of `f` from 0 to `h`, by Simpson's rule.
fn integral(h: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = SIMPSON_STEPS;
    let step = h / f64::from(n);
    let inner = (1..n)
        .map(|i| f(step * f64::from(i)) * if i % 2 == 1 { 4. } else { 2. })
        .sum::<f64>();
    (f(0.) + inner + f(h)) * step / 3.
}

/// The area of the disk of radius `r` about the origin within `t` of the x axis.
fn strip_of_disk(t: f64, r: f64) -> f64 {
    2. * (t * (r * r - t * t).sqrt() + r * r * (t / r).asin())
}

/// The disk of radius `r` about the origin within `t` of the x axis, extruded `h`.
fn strip_prism(t: f64, r: f64, h: f64) -> Part {
    let p = Point2::new;
    let (a, turn) = ((r * r - t * t).sqrt(), 2. * (t / r).asin());
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(-a, -t), p(a, -t));
    s.arc(p(0., 0.), p(a, -t), turn).expect("the arc turns");
    s.segment(p(a, t), p(-a, t));
    s.arc(p(0., 0.), p(-a, t), turn).expect("the arc turns");
    extruded(&s, h)
}

/// How far `p` is from `surface` where it is a plane, cylinder or cone, in closed form; `None` for
/// other surfaces.
fn gap(surface: &golf_core::geometry::Placed<Surface>, p: Point3) -> Option<f64> {
    let q = surface.isometry.inverse_transform_point(p);
    let out = q.truncate().length();
    match surface.as_geometry() {
        Surface::Plane(_) => Some(q.z.abs()),
        Surface::Cylinder(c) => Some((out - c.radius()).abs()),
        Surface::Cone(c) => Some((out - (c.radius() + c.slope() * q.z)).abs()),
        _ => None,
    }
}

/// How many edges of `part` are where a plane meets a cylinder or cone along a curve other than a
/// line or circle, each checked to be on both surfaces.
fn conic_edges(part: &Part) -> usize {
    part.edges()
        .filter(|(e, rec)| {
            let curve = rec.curve_local();
            let conic = curve
                .as_free()
                .is_some_and(|(c, _)| !matches!(c.as_ref(), Curve::Line(_) | Curve::Circle(_)));
            let surfaces = part
                .edge(*e)
                .expect("the edge exists")
                .two_faces()
                .expect("the edge has two faces")
                .map(|f| {
                    part.face_record(f)
                        .expect("the face exists")
                        .owned_surface_local()
                });
            let (from, to) = rec.range();
            let points = (0..=8)
                .map(|i| curve.point(Umm(from.0 + (to.0 - from.0) * f64::from(i) / 8.)))
                .collect::<Vec<_>>();
            if !conic || surfaces.iter().any(|s| gap(s, points[0]).is_none()) {
                return false;
            }
            for p in points {
                for s in &surfaces {
                    let gap = gap(s, p).expect("a plane, cylinder or cone");
                    assert!(gap <= CONIC_ROUNDING, "{p} is {gap} from a surface");
                }
            }
            true
        })
        .count()
}

#[test]
fn a_tapered_strip_of_a_disk_meets_its_cones_along_parabolas() {
    // Each side leans in by 1 degree: a plane and a cone of one slope meet in a parabola.
    let (t, r, h, angle) = (0.5, 10., 4., 1_f64.to_radians());
    let part = strip_prism(t, r, h);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (tapered, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides(&part), &neutral, angle)
    })
    .expect("it drafts");
    let k = angle.tan();
    let volume = integral(h, |z| strip_of_disk(t - k * z, r - k * z));
    check(&tapered, volume, 6, 12);
    assert_eq!(conic_edges(&tapered), 4);
    // A rectangle with a wider round end, whose sides meet its cone at concave corners.
    let p = Point2::new;
    let a = 10. - 11_f64.sqrt();
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(a, 5.), p(-10., 5.));
    s.segment(p(-10., 5.), p(-10., -5.));
    s.segment(p(-10., -5.), p(a, -5.));
    s.arc(p(10., 0.), p(a, -5.), 2. * PI - 2. * (5_f64 / 6.).asin())
        .expect("the arc turns");
    let part = extruded(&s, h);
    let (tapered, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides(&part), &neutral, angle)
    })
    .expect("it drafts");
    assert_eq!(tapered.validate(), Vec::<Issue>::new());
    assert_eq!((tapered.faces().count(), tapered.edges().count()), (6, 12));
    assert_eq!(conic_edges(&tapered), 2);
}

#[test]
fn a_strips_sides_drafted_beside_its_round_ends_meet_them_along_ellipses() {
    // The sides lean in by 1.5 degrees going down from the top; the round ends stay.
    let (t, r, h, angle) = (0.5, 15., 4.5, 1.5_f64.to_radians());
    let part = strip_prism(t, r, h);
    let flat = [facing(&part, Vector3::Y), facing(&part, -Vector3::Y)].concat();
    assert_eq!(flat.len(), 2);
    let neutral = Through {
        point: Point3::new(0., 0., h),
        direction: -Vector3::Z,
    };
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &flat, &neutral, angle)
    })
    .expect("it drafts");
    let k = angle.tan();
    let volume = integral(h, |z| strip_of_disk(t - k * (h - z), r));
    check(&drafted, volume, 6, 12);
    assert_eq!(conic_edges(&drafted), 4);
}

#[test]
fn a_cut_disks_round_side_drafted_beside_its_flat_meets_it_along_a_hyperbola() {
    // A disk of radius 10 cut at x = 6; its round side becomes a cone, which the flat side, along
    // its axis, meets in a hyperbola.
    let (r, cut, h, angle): (f64, f64, f64, f64) = (10., 6., 5., 0.1);
    let p = Point2::new;
    let half = (r * r - cut * cut).sqrt();
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(cut, -half), p(cut, half));
    s.arc(p(0., 0.), p(cut, half), 2. * PI - 2. * (half / r).asin())
        .expect("the arc turns");
    let part = extruded(&s, h);
    let round = part
        .faces()
        .filter(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Cylinder(_)))
        .map(|(f, _)| f)
        .collect::<Vec<_>>();
    assert_eq!(round.len(), 1);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &round, &neutral, angle)
    })
    .expect("it drafts");
    let k = angle.tan();
    let volume = integral(h, |z| {
        let rho = r - k * z;
        PI * rho * rho - (rho * rho * (cut / rho).acos() - cut * (rho * rho - cut * cut).sqrt())
    });
    check(&drafted, volume, 4, 6);
    assert_eq!(conic_edges(&drafted), 2);
}

#[test]
fn a_plate_with_a_hole_offset_in_has_a_wider_hole() {
    let mut plate = golf_ops::cuboid(10., 10., 4.)
        .expect("the plate is valid")
        .0;
    let pin = common::placed(
        &cylinder(2., 8.),
        &Isometry3::from_translation(Vector3::new(5., 5., -2.)),
    );
    golf_ops::boolean(&mut plate, &pin, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    let (inner, _) =
        edit_fork(&plate, |target| golf_ops::offset(target, -0.5)).expect("it offsets");
    check(&inner, 81. * 3. - PI * 2.5 * 2.5 * 3., 7, 14);
}

#[test]
fn a_shell_is_the_same_part_every_time() {
    let part = slot(8., 2., 5.);
    let bottom = facing(&part, -Vector3::Z);
    let shelled = || {
        edit_fork(&part, |target| golf_ops::shell(target, 0.5, &bottom))
            .expect("it shells")
            .0
    };
    let points = |b: &Part| {
        b.vertices()
            .map(|(_, v)| v.point_local())
            .collect::<Vec<_>>()
    };
    assert_eq!(points(&shelled()), points(&shelled()));
}

#[test]
fn curved_offsets_shells_and_drafts_refuse_what_they_cannot_do() {
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let ball = golf_ops::sphere(2.).expect("the sphere is valid").0;
    let all = faces(&ball, [0]);
    assert_eq!(
        edit_fork(&ball, |target| golf_ops::draft(target, &all, &neutral, 0.1)).map(|_| ()),
        Err(OpError::Unsupported(
            "drafting a face that is not a plane, a cylinder or an extrusion"
        ))
    );
    assert_eq!(
        edit_fork(&cylinder(2., 5.), |target| golf_ops::offset(target, -3.)).map(|_| ()),
        Err(OpError::Invalid("an offset past a face's axis or centre"))
    );
    // Moved in by its radius, the side shrinks to its axis.
    let mut thin = cylinder(2., 5.);
    let side = thin
        .faces()
        .find(|(_, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
        })
        .map(|(f, _)| f)
        .expect("a cylinder has a side");
    assert_eq!(
        golf_ops::offset(&mut thin, -2.).map(|_| ()),
        Err(OpError::Context {
            part: thin.key(),
            source: Box::new(OpError::FaceNotMoved(
                side,
                golf_core::geometry::GeometryError::OffsetRegularity
            ))
        })
    );
    // A cylinder cut across at a slant has an ellipse for an edge.
    let mut slanted = cylinder(2., 10.);
    let cutter = common::placed(
        &golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0,
        &Isometry3::from_parts(
            Vector3::new(-5., -5., 6.),
            golf_spaces::Rotation3::from_rotation_x(0.3),
        ),
    );
    golf_ops::boolean(&mut slanted, &cutter, golf_ops::BooleanOp::Cut).expect("the top is cut");
    assert_eq!(
        edit_fork(&slanted, |target| golf_ops::offset(target, 0.5)).map(|_| ()),
        Err(OpError::Unsupported(
            "moving the faces next to an edge that is not a line or circle"
        ))
    );
    // The top of a cylinder rounded at its rim is tangent to the rounding.
    let mut rounded = cylinder(3., 5.);
    let rim = {
        let all = rounded.edges().map(|(e, _)| e).collect::<Vec<_>>();
        all.into_iter()
            .filter(|&e| {
                let [v, _] = rounded.edge(e).expect("the edge exists").ends();
                rounded
                    .vertex(v)
                    .expect("the vertex exists")
                    .point_local()
                    .z
                    == 5.
            })
            .collect::<Vec<_>>()
    };
    golf_ops::fillet(&mut rounded, &rim, 1.).expect("the rim rounds");
    let top = facing(&rounded, Vector3::Z);
    assert_eq!(
        edit_fork(&rounded, |target| golf_ops::shell(target, 0.5, &top)).map(|_| ()),
        Err(OpError::Unsupported(
            "a shell open at a face tangent to a wall"
        ))
    );
}

#[test]
fn a_hole_drafted_about_the_plates_bottom_is_a_cone_widening_upwards() {
    let (r, h, angle) = (2., 4., 0.1_f64);
    let mut plate = golf_ops::cuboid(10., 10., h).expect("the plate is valid").0;
    let pin = common::placed(
        &cylinder(r, 8.),
        &Isometry3::from_translation(Vector3::new(5., 5., -2.)),
    );
    golf_ops::boolean(&mut plate, &pin, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    let hole = plate
        .faces()
        .filter(|(_, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
        })
        .map(|(f, _)| f)
        .collect::<Vec<_>>();
    assert_eq!(hole.len(), 1);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (drafted, report) = edit_fork(&plate, |target| {
        golf_ops::draft(target, &hole, &neutral, angle)
    })
    .expect("it drafts");
    // The hole's face looks towards its axis, so it widens going up: a cone of the hole's radius
    // where the axis meets the neutral plane, its half angle the draft's.
    let s = drafted
        .face(
            report
                .revisions
                .face(hole[0])
                .expect("the map is valid")
                .expect("draft retains the hole"),
        )
        .expect("the face keeps its key")
        .surface_local();
    let golf_core::geometry::Surface::Cone(cone) = *s.as_geometry() else {
        panic!("the hole's face is not a cone but {:?}", s.geometry);
    };
    assert_eq!((cone.radius(), cone.half_angle()), (r, angle));
    assert_eq!(s.isometry * Point3::ZERO, Point3::new(5., 5., 0.));
    assert_eq!(s.isometry.rotation() * Vector3::Z, Vector3::Z);
    // The plate less a frustum of radius r at the bottom and r + h tan(angle) at the top.
    let top = r + h * angle.tan();
    check(
        &drafted,
        100. * h - PI * h * (r * r + r * top + top * top) / 3.,
        7,
        14,
    );
}

/// A `size` × `size` × `height` block with a hole of radius `r` through its middle.
fn block_with_a_hole(size: f64, height: f64, r: f64) -> Part {
    let mut block = golf_ops::cuboid(size, size, height)
        .expect("the block is valid")
        .0;
    let pin = common::placed(
        &cylinder(r, height + 4.),
        &Isometry3::from_translation(Vector3::new(size / 2., size / 2., -2.)),
    );
    golf_ops::boolean(&mut block, &pin, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    block
}

#[test]
fn curved_moves_that_take_faces_apart_or_past_each_other_are_invalid() {
    let up = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    // The cone narrows to its apex at 2 / tan(0.6), below the top at 5, so misses the top's plane.
    let part = cylinder(2., 5.);
    let side = faces(&part, [0]);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::draft(target, &side, &up, 0.6)).map(|_| ()),
        Err(OpError::Invalid("faces moved apart where they met"))
    );
    // A plate 1 thick moved in by 0.6 takes its top below its bottom.
    assert_eq!(
        edit_fork(&block_with_a_hole(10., 1., 2.), |target| golf_ops::offset(
            target, -0.6
        ))
        .map(|_| ()),
        Err(OpError::Invalid("faces moved past an edge between them"))
    );
    // The hole widened to a radius of 4 crosses the sides moved in to 2 from its axis.
    assert_eq!(
        edit_fork(&block_with_a_hole(10., 10., 2.), |target| golf_ops::offset(
            target, -2.
        ))
        .map(|_| ()),
        Err(OpError::Invalid("faces moved past each other"))
    );
}

#[test]
fn curved_moves_of_edges_and_vertices_that_cannot_be_rebuilt_are_unsupported() {
    let up = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    // One side turned about its bottom while the corners tangent to it stay: the tilted plane
    // meets each corner's cylinder along an ellipse that touches the bottom where it ends.
    let part = rounded_prism(20., 12., 3., 5.);
    let side = facing(&part, Vector3::X);
    assert_eq!(side.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::draft(target, &side, &up, 0.1)).map(|_| ()),
        Err(OpError::Unsupported(
            "a moved edge that runs along the face it should end on"
        ))
    );
    // A cylinder can only be drafted along its axis.
    let part = cylinder(2., 5.);
    let side = faces(&part, [0]);
    let across = Through {
        point: Point3::ZERO,
        direction: Vector3::X,
    };
    assert_eq!(
        edit_fork(&part, |target| golf_ops::draft(target, &side, &across, 0.1)).map(|_| ()),
        Err(OpError::Unsupported(
            "drafting a cylinder whose axis is not along the neutral plane's direction"
        ))
    );
    // Two V grooves across the top of a block, crossing at one depth, meet at a vertex of eight
    // faces, which move to meet at one point; the hole makes the block not a part made of planes.
    // The rounds the offset opens cannot meet there, and the sharp offset needs none.
    let mut grooved = golf_ops::cuboid(20., 20., 10.)
        .expect("the block is valid")
        .0;
    let groove = |turn: f64| {
        common::placed(
            &common::placed(
                &common::placed(
                    &golf_ops::cuboid(40., 4., 4.).expect("the bar is valid").0,
                    &Isometry3::from_translation(Vector3::new(-20., -2., -2.)),
                ),
                &Isometry3::from_parts(
                    Vector3::ZERO,
                    golf_spaces::Rotation3::from_rotation_z(turn)
                        * golf_spaces::Rotation3::from_rotation_x(PI / 4.),
                ),
            ),
            &Isometry3::from_translation(Vector3::new(10., 10., 10.)),
        )
    };
    let pin = common::placed(
        &cylinder(1., 30.),
        &Isometry3::from_translation(Vector3::new(3., 3., -10.)),
    );
    for tool in [groove(0.), groove(PI / 2.), pin] {
        golf_ops::boolean(&mut grooved, &tool, golf_ops::BooleanOp::Cut).expect("the cut is made");
    }
    assert_eq!(
        edit_fork(&grooved, |target| golf_ops::offset(target, -0.2)).map(|_| ()),
        Err(OpError::Unsupported(
            "blends of edges that meet at a vertex, beside faces that are not planes"
        ))
    );
    let (sharp, _) = edit_fork(&grooved, |target| golf_ops::offset_sharp(target, -0.2))
        .expect("the grooved block offsets sharp");
    // The block shrinks to 19.6 by 19.6 by 9.6 and the hole widens to a radius of 1.2. Each
    // groove's walls are at 45 degrees and its square section's half diagonal grows from 2√2 to
    // 2.2√2 about z = 10, so below the top at 9.8 it is a triangle of depth D and area D². Where
    // the grooves cross, they share a square pyramid of height D and volume 4D³/3.
    let (side, height) = (19.6, 9.6);
    let depth = 2.2 * 2_f64.sqrt() - 0.2;
    let grooves = 2. * side * depth * depth - 4. * depth.powi(3) / 3.;
    check(
        &sharp,
        side * side * height - PI * 1.2 * 1.2 * height - grooves,
        grooved.faces().count(),
        grooved.edges().count(),
    );
    // A box with its end at y = 0 cut on a slant and a groove along Y at its top edge at x = 10.
    // The groove meets the slanted end along part of an ellipse, an edge of two faces the draft
    // does not move, which ends where the drafted side at x = 10 meets them.
    let mut notched = cube();
    let slant = common::placed(
        &common::placed(
            &common::placed(
                &golf_ops::cuboid(20., 20., 30.).expect("the box is valid").0,
                &Isometry3::from_translation(Vector3::new(-10., -20., -10.)),
            ),
            &Isometry3::from_parts(Vector3::ZERO, golf_spaces::Rotation3::from_rotation_z(0.3)),
        ),
        &Isometry3::from_translation(Vector3::new(5., 2., 0.)),
    );
    let along_y = common::placed(
        &common::placed(
            &common::placed(
                &cylinder(2., 30.),
                &Isometry3::from_translation(Vector3::new(0., 0., -15.)),
            ),
            &Isometry3::from_parts(
                Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(PI / 2.),
            ),
        ),
        &Isometry3::from_translation(Vector3::new(10., 5., 10.)),
    );
    for tool in [slant, along_y] {
        golf_ops::boolean(&mut notched, &tool, golf_ops::BooleanOp::Cut).expect("the cut is made");
    }
    let side = facing(&notched, Vector3::X);
    assert_eq!(side.len(), 1);
    assert_eq!(
        edit_fork(&notched, |target| golf_ops::draft(target, &side, &up, 0.1)).map(|_| ()),
        Err(OpError::Unsupported(
            "moving the faces next to an edge that is not a line or circle"
        ))
    );
}

#[test]
fn a_pointed_cone_offset_in_is_a_smaller_pointed_cone() {
    let (r, h, d) = (4., 6., 0.5);
    let cone = golf_ops::cone(r, 0., h).expect("the cone is valid").0;
    let (inner, _) =
        edit_fork(&cone, |target| golf_ops::offset(target, -d)).expect("it offsets in");
    // The base moves up d and the side in d, which moves the apex down d / sin of the half angle.
    let half = (r / h).atan();
    let height = h - d - d / half.sin();
    let radius = height * half.tan();
    check(&inner, PI * radius * radius * height / 3., 2, 1);
    // Out, the apex would open into a point that needs rounding.
    assert!(edit_fork(&cone, |target| golf_ops::offset(target, d)).is_err());
}

#[test]
fn a_vertex_where_three_faces_meet_at_shallow_angles_is_offset_onto_all_three() {
    // The box's top, and two planes each a degree from it, which cut off the top's far corner and
    // meet the top at (6, 5, 10). Every edge there crosses the face it does not bound at about a
    // degree.
    let tilt = 1_f64.to_radians();
    let half_space = common::placed(
        &golf_ops::cuboid(40., 40., 40.).expect("the box is valid").0,
        &Isometry3::translation(-20., -20., 0.),
    );
    let cuts = [
        Isometry3::translation(0., 5., 10.)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_x(-tilt)),
        Isometry3::translation(6., 0., 10.)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_y(tilt)),
    ];
    // A hole away from the corner, so that the faces are not all planes.
    let holed = edit_fork(&cube(), |target| {
        golf_ops::boolean(
            target,
            &common::placed(
                &golf_ops::cylinder(0.5, 20.).expect("the tool is valid").0,
                &Isometry3::translation(3., 3., -5.),
            ),
            golf_ops::BooleanOp::Cut,
        )
    })
    .expect("the hole is cut")
    .0;
    let body = cuts.iter().fold(holed, |body, place| {
        edit_fork(&body, |target| {
            golf_ops::boolean(
                target,
                &common::placed(&half_space, place),
                golf_ops::BooleanOp::Cut,
            )
        })
        .expect("a corner is cut")
        .0
    });
    let (inside, _) =
        edit_fork(&body, |target| golf_ops::offset(target, -1.)).expect("the body offsets");
    assert_eq!(inside.validate(), Vec::<Issue>::new());
    // Each plane n . x = h through (6, 5, 10) moved in by 1.
    let (sine, cosine) = tilt.sin_cos();
    let normals = [
        Vector3::Z,
        Vector3::new(0., sine, cosine),
        Vector3::new(sine, 0., cosine),
    ];
    let heights = normals.map(|n| n.dot(Vector3::new(6., 5., 10.)) - 1.);
    let expected = golf_spaces::Matrix3::from_cols(normals[0], normals[1], normals[2])
        .transpose()
        .inverse()
        * Vector3::from_array(heights);
    let nearest = inside
        .vertices()
        .map(|(key, _)| {
            inside
                .vertex_query(key)
                .expect("vertex")
                .point()
                .expect("placed vertex")
                .raw()
                .distance(expected)
        })
        .fold(f64::INFINITY, f64::min);
    assert!(nearest <= SHALLOW_VERTEX_ROUNDING, "{nearest}");
}

/// The volume within `t` of a box `a` × `b` × `c`: the box with its faces moved out, its edges
/// rounded to quarter cylinders and its corners to eighths of a sphere.
fn rounded_box_volume([a, b, c]: [f64; 3], t: f64) -> f64 {
    a * b * c
        + 2. * t * (a * b + b * c + c * a)
        + PI * t * t * (a + b + c)
        + 4. / 3. * PI * t.powi(3)
}

#[test]
fn a_box_shelled_outward_is_walled_by_its_rounded_offset() {
    let t = 1.;
    let (walled, _) =
        edit_fork(&cube(), |target| golf_ops::shell_outward(target, t, &[])).expect("it shells");
    // Outside, 6 faces, 12 quarter cylinders and 8 eighths of a sphere; inside, the box as a void.
    check(&walled, rounded_box_volume([10.; 3], t) - 1000., 32, 60);
    assert_eq!(walled.bodies().count(), 1);
}

#[test]
fn a_box_shelled_outward_open_at_its_top_has_walls_up_to_its_top() {
    let (a, t) = (10., 1.);
    let part = cube();
    let top = faces(&part, [BOX_TOP]);
    let (walled, _) =
        edit_fork(&part, |target| golf_ops::shell_outward(target, t, &top)).expect("it shells");
    // The box's rounded offset below its top: the sides' cross-section up its height, and below
    // its bottom a slab, four quarter cylinders along its edges and four eighths of a sphere.
    let sides = a * (a * a + 4. * t * a + PI * t * t);
    let below = a * a * t + PI * t * t * a + 2. / 3. * PI * t.powi(3);
    // Outside, the rim, 4 sides, 4 upright quarter cylinders, the bottom, 4 quarter cylinders
    // round it and 4 eighths of a sphere; inside, 4 sides and the bottom.
    check(&walled, sides + below - a * a * a, 23, 48);
}

#[test]
fn a_cylinder_shelled_outward_is_walled_by_its_rounded_offset() {
    let (r, h, t) = (2., 5., 0.5);
    let part = cylinder(r, h);
    let (walled, _) =
        edit_fork(&part, |target| golf_ops::shell_outward(target, t, &[])).expect("it shells");
    let offset = PI * r * r * h
        + (2. * PI * r * h + 2. * PI * r * r) * t
        + PI * (h + PI * r) * t * t
        + 4. / 3. * PI * t.powi(3);
    check(&walled, offset - PI * r * r * h, 8, 6);
    // The cylinder's faces in key order: its side, its bottom, its top.
    let top = faces(&part, [2]);
    let (cup, _) =
        edit_fork(&part, |target| golf_ops::shell_outward(target, t, &top)).expect("it shells");
    // A wider cylinder up to the top, the bottom moved down, and a quarter torus round its rim.
    let rim = 2. * PI * (r + 4. * t / (3. * PI)) * (PI * t * t / 4.);
    let outside = PI * (r + t) * (r + t) * h + PI * r * r * t + rim;
    check(&cup, outside - PI * r * r * h, 6, 5);
}

/// A unit cube's shell as a sheet, moved along x by `x`.
fn cube_sheet(x: f64) -> Part {
    let mut part = golf_ops::cuboid(1., 1., 1.).expect("the cube is valid").0;
    part.edit(|op| {
        let (key, body) = op.part()?.bodies().next().expect("the cube's body");
        let bounding = body.bounding;
        let mut batch = op.batch()?;
        let body = batch.body(key)?;
        batch.remove_body(body)?;
        let shell = batch.shell(bounding)?;
        batch.add_sheet(shell, None)?;
        batch.materialize()?;
        op.move_by(&Isometry3::translation(x, 0., 0.))
    })
    .expect("the shell becomes a sheet");
    part
}

#[test]
fn an_outward_shell_walls_the_solid_and_leaves_a_sheet_alone() {
    let t = 1.;
    let mut part = cube();
    part.edit(|op| golf_ops::apply_gather(op, &[&cube_sheet(30.)]))
        .expect("the sheet is gathered");
    let (sheet, record) = part.sheets().next().expect("the sheet");
    let sheet_face = part
        .shell_record(record.shell)
        .expect("the sheet's shell")
        .face_keys()
        .next()
        .expect("a face of the sheet");
    let saved = part.snapshot().expect("complete input");
    // An opening only in a sheet selects no solid.
    golf_ops::shell_outward(&mut part, t, &[sheet_face]).expect("nothing to shell");
    assert_eq!(part.key(), saved.key());
    let record = golf_ops::shell_outward(&mut part, t, &[]).expect("the solid shells");
    assert_eq!(record.revisions.sheet(sheet), Ok(Some(sheet)));
    assert!(std::ptr::eq(
        part.sheet(sheet).expect("the sheet stays"),
        saved.sheet(sheet).expect("the input's sheet")
    ));
    assert_eq!((part.bodies().count(), part.sheets().count()), (1, 1));
    // The walled box and the unit cube's 6 faces and 12 edges; the volume is the solid's alone.
    check(&part, rounded_box_volume([10.; 3], t) - 1000., 38, 72);
}

#[test]
fn an_outward_shell_refuses_a_thickness_that_is_not_positive() {
    for t in [0., -1., f64::NAN] {
        assert_eq!(
            edit_fork(&cube(), |target| golf_ops::shell_outward(target, t, &[])).map(|_| ()),
            Err(OpError::Invalid("a shell needs a positive thickness"))
        );
    }
}

#[test]
fn an_outward_shell_open_at_a_pocket_floor_moves_the_floor_in_so_the_cavity_opens() {
    // A 10 cube with a 4 × 4 pocket 5 deep in its top, open at the pocket's floor, whose edges
    // with the pocket's walls are all concave.
    let mut part = cube();
    let pocket = common::placed(
        &golf_ops::cuboid(4., 4., 10.)
            .expect("the pocket is valid")
            .0,
        &Isometry3::translation(3., 3., 5.),
    );
    golf_ops::boolean(&mut part, &pocket, golf_ops::BooleanOp::Cut).expect("the pocket is cut");
    let floor = face_where(&part, |p| p.z == 5.);
    let t = 1.;
    let (walled, _) =
        edit_fork(&part, |target| golf_ops::shell_outward(target, t, &[floor])).expect("it shells");
    // The offset is the box's rounded offset less its pocket: 2 × 2 from the floor, moved down to
    // z = 4, up to the top, and above the top a square of side 4 - 2√(1 - h²) at height h. The cut
    // removes the cube with its pocket, less the 2 × 2 × 1 under the floor that the offset's
    // pocket takes, so nothing is left across the pocket.
    let pocket = 2. * 2. * 6. + (16. - 4. * PI + 8. / 3.);
    let cut = 920. - 2. * 2. * 1.;
    // Outside, the rounded box's 26 faces, 4 quarter cylinders round the pocket's rim and its 4
    // walls down to z = 5; inside, the cube's 6 faces, the pocket's 4 walls and the ring of its
    // floor that the wall stands on.
    check(
        &walled,
        rounded_box_volume([10.; 3], t) - pocket - cut,
        45,
        92,
    );
}

#[test]
fn an_outward_shell_whose_offset_crosses_itself_is_refused_before_the_cut() {
    // Both shapes are refused when their faces move, in `replane`: a loop of a moved face of the
    // slot runs the other way round, and the C's moved faces have loops that cross. No known shape
    // gets past `replane` to the check of the moved part before the cut.
    let p = |x: f64, y: f64| Point2::new(x, y);
    // A slot 1 wide, narrower than twice the thickness, 5 deep in a 10 square.
    let slotted = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 10.),
        p(5.5, 10.),
        p(5.5, 5.),
        p(4.5, 5.),
        p(4.5, 10.),
        p(0., 10.),
    ]);
    // A C whose cavity opens through a slot 1 wide. The slot's two walls share no edge, but
    // `replane` still refuses it, as it does the slot above.
    let c = prism(&[
        p(0., 0.),
        p(20., 0.),
        p(20., 4.5),
        p(10., 4.5),
        p(10., 2.),
        p(2., 2.),
        p(2., 8.),
        p(10., 8.),
        p(10., 5.5),
        p(20., 5.5),
        p(20., 10.),
        p(0., 10.),
    ]);
    for part in [slotted, c] {
        assert_eq!(
            edit_fork(&part, |target| golf_ops::shell_outward(target, 1., &[])).map(|_| ()),
            Err(OpError::Invalid("faces moved past each other"))
        );
    }
}

#[test]
fn a_box_offset_sharp_either_way_is_a_box_with_each_face_moved_by_the_distance() {
    for d in [1., -1.] {
        let (moved, _) = edit_fork(&cube(), |target| golf_ops::offset_sharp(target, d))
            .expect("the box offsets");
        let side = 10. + 2. * d;
        check(&moved, side * side * side, 6, 12);
        for (_, v) in moved.vertices() {
            let p = v.point_local();
            for c in [p.x, p.y, p.z] {
                assert!(
                    (c + d).abs().min((c - (10. + d)).abs()) <= VERTEX_ROUNDING,
                    "a vertex at {p:?} is not a corner of the moved box"
                );
            }
        }
    }
}

#[test]
fn an_l_offset_sharp_out_extends_its_convex_edges_and_meets_at_its_concave_one() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let l = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(4., 10.),
        p(0., 10.),
    ]);
    let (out, _) =
        edit_fork(&l, |target| golf_ops::offset_sharp(target, 1.)).expect("the L offsets");
    // The L of the square from -1 to 11 less the square from 5 to 11, from z = -1 to 11.
    check(&out, 12. * (12. * 12. - 6. * 6.), 8, 18);
}

#[test]
fn a_cylinder_offset_sharp_out_is_a_wider_and_taller_cylinder() {
    let (r, h, d) = (2., 5., 1.);
    let (out, _) =
        edit_fork(&cylinder(r, h), |target| golf_ops::offset_sharp(target, d)).expect("it offsets");
    check(&out, PI * (r + d) * (r + d) * (h + 2. * d), 3, 2);
}

#[test]
fn a_box_shelled_outward_sharp_is_walled_by_a_box_bigger_by_the_thickness() {
    let t = 1.;
    let part = cube();
    let (walled, _) = edit_fork(&part, |target| {
        golf_ops::shell_outward_sharp(target, t, &[])
    })
    .expect("it shells");
    // Outside, the box from -1 to 11; inside, the box as a void.
    check(&walled, 12. * 12. * 12. - 1000., 12, 24);
    assert_eq!(walled.bodies().count(), 1);
    let top = faces(&part, [BOX_TOP]);
    let (cup, _) = edit_fork(&part, |target| {
        golf_ops::shell_outward_sharp(target, t, &top)
    })
    .expect("it shells");
    // Outside, the box from -1 to 11 in x and y and from -1 to 10 in z: its 4 sides, its bottom
    // and the rim round the opening; inside, 4 sides and the bottom.
    check(&cup, 12. * 12. * 11. - 1000., 11, 24);
}

#[test]
fn a_cylinder_shelled_outward_sharp_open_at_its_top_is_a_cup_with_square_rims() {
    let (r, h, t) = (2., 5., 0.5);
    let part = cylinder(r, h);
    // The cylinder's faces in key order: its side, its bottom, its top.
    let top = faces(&part, [2]);
    let (cup, _) = edit_fork(&part, |target| {
        golf_ops::shell_outward_sharp(target, t, &top)
    })
    .expect("it shells");
    // A cylinder of radius r + t from -t to h, less the cylinder: outside its side, bottom and
    // rim; inside its side and bottom.
    check(
        &cup,
        PI * (r + t) * (r + t) * (h + t) - PI * r * r * h,
        5,
        4,
    );
}

/// A square pyramid on the plane y = 0 from 0 to 10 in x and z, rising 5 to an apex at `apex_x`
/// along x and 5 along z: the common part of two roofs.
fn pyramid(apex_x: f64) -> Part {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let roof = |apex: f64| prism(&[p(0., 0.), p(10., 0.), p(apex, 5.)]);
    let across = common::placed(
        &roof(5.),
        &Isometry3::from_parts(
            Vector3::new(0., 0., 10.),
            golf_spaces::Rotation3::from_rotation_y(PI / 2.),
        ),
    );
    let (part, _) = edit_fork(&roof(apex_x), |target| {
        golf_ops::boolean(target, &across, golf_ops::BooleanOp::Common)
    })
    .expect("the roofs meet");
    part
}

#[test]
fn a_square_pyramid_offset_sharp_moves_its_apex_where_its_four_faces_still_meet() {
    let part = pyramid(5.);
    check(&part, 500. / 3., 5, 8);
    // Every face touches the sphere of radius 5 / (1 + √2) about the point that far above the
    // base's centre, so each offset is the pyramid scaled about that point.
    let r = 5. / (1. + 2_f64.sqrt());
    for d in [1., -0.5] {
        let (moved, _) =
            edit_fork(&part, |target| golf_ops::offset_sharp(target, d)).expect("it offsets");
        check(&moved, 500. / 3. * ((r + d) / r).powi(3), 5, 8);
    }
}

#[test]
fn a_square_pyramid_offsets_inward_with_four_faces_meeting_at_its_apex() {
    let r = 5. / (1. + 2_f64.sqrt());
    let distance = -0.5;
    let expected = 500. / 3. * ((r + distance) / r).powi(3);
    let (moved, _) = edit_fork(&pyramid(5.), |target| golf_ops::offset(target, distance))
        .expect("the pyramid offsets inward");
    check(&moved, expected, 5, 8);
}

#[test]
fn sharp_offsets_refuse_faces_that_do_not_meet_in_one_point_or_pass_each_other() {
    // The ridge along z is nearer one side, so its faces' slopes differ: moved, that ridge and
    // the one along x are at different heights.
    let part = pyramid(3.);
    assert_eq!(part.faces().count(), 5);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::offset_sharp(target, 1.)).map(|_| ()),
        Err(OpError::Unsupported(
            "a vertex whose moved faces do not meet in one point"
        ))
    );
    // The same with a blind hole up into its base, which makes it not a part made of planes, so
    // its faces move as curved ones do.
    let mut holed = part;
    let hole = common::placed(
        &cylinder(1., 2.),
        &Isometry3::from_parts(
            Vector3::new(5., -1., 5.),
            golf_spaces::Rotation3::from_rotation_x(-PI / 2.),
        ),
    );
    golf_ops::boolean(&mut holed, &hole, golf_ops::BooleanOp::Cut).expect("the cut is made");
    assert_eq!(
        edit_fork(&holed, |target| golf_ops::offset_sharp(target, -0.5)).map(|_| ()),
        Err(OpError::Unsupported(
            "a vertex whose moved faces do not meet in one point"
        ))
    );
    // A slot 1 wide into the top of a block: its walls, moved out by 1, pass each other.
    let p = |x: f64, y: f64| Point2::new(x, y);
    let slotted = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 10.),
        p(5.5, 10.),
        p(5.5, 5.),
        p(4.5, 5.),
        p(4.5, 10.),
        p(0., 10.),
    ]);
    assert_eq!(
        edit_fork(&slotted, |target| golf_ops::offset_sharp(target, 1.)).map(|_| ()),
        Err(OpError::Invalid("faces moved past each other"))
    );
    assert_eq!(
        edit_fork(&cube(), |target| golf_ops::offset_sharp(target, -5.)).map(|_| ()),
        Err(OpError::Invalid("faces moved past each other"))
    );
    assert_eq!(
        edit_fork(&cube(), |target| golf_ops::offset_sharp(target, 0.)).map(|_| ()),
        Err(OpError::Invalid("an offset needs a non-zero distance"))
    );
    assert_eq!(
        edit_fork(&cube(), |target| golf_ops::shell_outward_sharp(
            target,
            0.,
            &[]
        ))
        .map(|_| ()),
        Err(OpError::Invalid("a shell needs a positive thickness"))
    );
}

fn region_of(s: &Sketch) -> golf_sketch::Region {
    regions(&wires(s, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region")
}

fn polygon(corners: &[(f64, f64)]) -> golf_sketch::Region {
    let mut s = Sketch::new(SketchSurface::XY);
    s.polygon(
        &corners
            .iter()
            .map(|&(x, y)| Point2::new(x, y))
            .collect::<Vec<_>>(),
    );
    region_of(&s)
}

/// The area of a section moved out by `d`: `area + perimeter d + corners d²`, integrated from the
/// bottom to the top `h` up, where a taper of `angle` moves it out by `-h tan(angle)`.
fn tapered_volume(area: f64, perimeter: f64, corners: f64, h: f64, angle: f64) -> f64 {
    let t = -angle.tan();
    area * h + perimeter * t * h * h / 2. + corners * t * t * h * h * h / 3.
}

#[test]
fn a_rectangle_tapered_out_has_a_cone_at_each_corner() {
    // 10 by 20, 10 up, its sides leaning out 5 degrees: the sections are the rectangle grown with
    // round corners, a whole circle's worth of them.
    let rectangle = polygon(&[(0., 0.), (10., 0.), (10., 20.), (0., 20.)]);
    let angle = -5_f64.to_radians();
    let (part, _) = golf_ops::extrude_tapered_rounded(&rectangle, &Isometry3::IDENTITY, 10., angle)
        .expect("the rectangle tapers out");
    check(&part, tapered_volume(200., 60., PI, 10., angle), 10, 20);
    assert_eq!(part.vertices().count(), 12);
    let cones = part
        .faces()
        .map(|(_, f)| {
            matches!(
                *f.surface_local().as_geometry(),
                golf_core::geometry::Surface::Cone(_)
            )
        })
        .collect::<Vec<_>>();
    // Each corner's cone, then the side after it; then the bottom and the top.
    assert_eq!(
        cones,
        [
            true, false, true, false, true, false, true, false, false, false
        ]
    );
    let d = 10. * 5_f64.to_radians().tan();
    let slant = 10. / 5_f64.to_radians().cos();
    let area = 200. + (200. + 60. * d + PI * d * d) + 60. * slant + PI * d * slant;
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(
        (mass.area - area).abs() <= VOLUME * area,
        "the area is {}, not {area}",
        mass.area
    );
    assert!(golf_ops::taper_opens_corners(&rectangle, angle));
    assert!(!golf_ops::taper_opens_corners(&rectangle, -angle));
}

#[test]
fn a_rectangle_tapered_in_or_down_keeps_its_corners_sharp() {
    let rectangle = polygon(&[(0., 0.), (10., 0.), (10., 20.), (0., 20.)]);
    let angle = 5_f64.to_radians();
    // Moved in by d, each corner of a quarter turn takes d² off twice over: tan(π/4) for each.
    let (part, _) = golf_ops::extrude_tapered_rounded(&rectangle, &Isometry3::IDENTITY, 10., angle)
        .expect("the rectangle tapers in");
    check(&part, tapered_volume(200., 60., 4., 10., angle), 6, 12);
    // Downwards, out: the same solid as upwards, mirrored in the region's plane.
    let (part, _) =
        golf_ops::extrude_tapered_rounded(&rectangle, &Isometry3::IDENTITY, -10., -angle)
            .expect("the rectangle tapers out downwards");
    check(&part, tapered_volume(200., 60., PI, 10., -angle), 10, 20);
}

#[test]
fn an_l_tapered_out_keeps_its_inner_corner_sharp() {
    // Five corners of a quarter turn out, filled by cones, and one a quarter turn in, where the
    // moved sides meet and take tan(π/4) d² off.
    let l = polygon(&[(0., 0.), (6., 0.), (6., 2.), (2., 2.), (2., 5.), (0., 5.)]);
    let angle = -10_f64.to_radians();
    let (part, _) = golf_ops::extrude_tapered_rounded(&l, &Isometry3::IDENTITY, 3., angle)
        .expect("the L tapers out");
    check(
        &part,
        tapered_volume(18., 22., 5. * PI / 4. - 1., 3., angle),
        6 + 5 + 2,
        6 + 11 + 11,
    );
}

#[test]
fn a_hole_shrinks_as_the_outside_grows() {
    // A 10 square with a hole of radius 2: out by d the square gains 40 d + π d², and the hole,
    // a cone narrowing upwards, gives up 4π d - π d²: the d² terms cancel.
    let mut s = Sketch::new(SketchSurface::XY);
    s.polygon(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)].map(|(x, y)| Point2::new(x, y)));
    s.circle(Point2::new(5., 5.), 2.);
    let region = region_of(&s);
    let angle = -5_f64.to_radians();
    let (part, _) = golf_ops::extrude_tapered_rounded(&region, &Isometry3::IDENTITY, 4., angle)
        .expect("the square tapers out");
    check(
        &part,
        tapered_volume(100. - 4. * PI, 40. + 4. * PI, 0., 4., angle),
        4 + 4 + 1 + 2,
        8 + 8 + 4 + 2,
    );
}

#[test]
fn a_half_disc_with_a_square_hole_tapered_in_meets_its_arc_along_conics() {
    // The half disc's two corners, between the diameter and the arc, close in; the hole's open.
    let mut s = Sketch::new(SketchSurface::XY);
    s.arc(Point2::ZERO, Point2::new(5., 0.), PI)
        .expect("a half circle");
    s.segment(Point2::new(-5., 0.), Point2::new(5., 0.));
    s.polygon(&[(-0.5, 1.5), (0.5, 1.5), (0.5, 2.5), (-0.5, 2.5)].map(|(x, y)| Point2::new(x, y)));
    let region = region_of(&s);
    let (h, angle) = (2., 5_f64.to_radians());
    let lean = angle.tan();
    let (part, _) = golf_ops::extrude_tapered_rounded(&region, &Isometry3::IDENTITY, h, angle)
        .expect("the half disc tapers in");
    // At height z, moved in by d = z tan 5°: the disc of radius 5 - d above y = d, less the hole
    // grown by d with round corners.
    let volume = simpson(h, |z| {
        let d = z * lean;
        let r = 5. - d;
        r * r * (d / r).acos() - d * (r * r - d * d).sqrt() - (1. + 4. * d + PI * d * d)
    });
    check(&part, volume, 2 + 8 + 2, 6 + 20);
    // The edges up from the half disc's corners are on the plane y = z tan 5° and on the cone of
    // radius 5 - z tan 5° about the z axis.
    let bound = golf_spaces::rounding::of(10.);
    let conics = part
        .edges()
        .filter_map(|(_, edge)| {
            let curve = edge.curve_local();
            let nurbs = matches!(
                &curve,
                golf_core::geometry::SpaceCurveRef::Free(c)
                    if matches!(*c.as_geometry(), golf_core::geometry::Curve::Nurbs(_))
            );
            nurbs.then(|| {
                let (from, to) = edge.range();
                (0..=16).for_each(|k| {
                    let p = curve.point(golf_core::geometry::Umm(
                        from.0 + (to.0 - from.0) * k as f64 / 16.,
                    ));
                    let d = p.z * lean;
                    assert!((p.y - d).abs() <= bound, "{p:?} is off the plane");
                    assert!(
                        (p.x.hypot(p.y) - (5. - d)).abs() <= bound,
                        "{p:?} is off the cone"
                    );
                });
            })
        })
        .count();
    assert_eq!(conics, 2);
}

/// The integral over `[0, h]` of `f`, smooth, by Simpson's rule at 2000 steps: its error is far
/// below the volume check's.
fn simpson(h: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 2000;
    let step = h / n as f64;
    (0..=n)
        .map(|i| {
            let weight = match i {
                0 => 1.,
                i if i == n => 1.,
                i if i % 2 == 1 => 4.,
                _ => 2.,
            };
            weight * f(i as f64 * step)
        })
        .sum::<f64>()
        * step
        / 3.
}

#[test]
fn a_lens_tapered_in_meets_where_its_two_cones_cross() {
    // The discs of radius 5 about (0, 3) and (0, -3) overlap in a lens with corners at (±4, 0).
    // Moved in by d it is the overlap of the discs of radius 5 - d, and its sides' cones cross
    // in the plane y = 0.
    let half_turn = 2. * (4_f64 / 3.).atan();
    let mut s = Sketch::new(SketchSurface::XY);
    s.arc(Point2::new(0., 3.), Point2::new(4., 0.), -half_turn)
        .expect("the lower arc");
    s.arc(Point2::new(0., -3.), Point2::new(-4., 0.), -half_turn)
        .expect("the upper arc");
    let lens = region_of(&s);
    let (h, angle) = (2., 5_f64.to_radians());
    let lean = angle.tan();
    let (part, _) = golf_ops::extrude_tapered_rounded(&lens, &Isometry3::IDENTITY, h, angle)
        .expect("the lens tapers in");
    let volume = simpson(h, |z| {
        let r = 5. - z * lean;
        2. * (r * r * (3. / r).acos() - 3. * (r * r - 9.).sqrt())
    });
    check(&part, volume, 4, 6);
    let bound = golf_spaces::rounding::of(10.);
    let conics = part
        .edges()
        .filter(|(_, edge)| {
            matches!(
                edge.curve_local(),
                golf_core::geometry::SpaceCurveRef::Free(c)
                    if matches!(*c.as_geometry(), golf_core::geometry::Curve::Nurbs(_))
            )
        })
        .map(|(_, edge)| {
            let (from, to) = edge.range();
            (0..=16).for_each(|k| {
                let p = edge.curve_local().point(golf_core::geometry::Umm(
                    from.0 + (to.0 - from.0) * k as f64 / 16.,
                ));
                assert!(p.y.abs() <= bound, "{p:?} is off the plane");
                assert!(
                    (p.x.hypot(p.y - 3.) - (5. - p.z * lean)).abs() <= bound,
                    "{p:?} is off the cone"
                );
            });
        })
        .count();
    assert_eq!(conics, 2);
}

#[test]
fn corners_that_open_as_a_shape_tapers_in_are_cones_turning_the_other_way() {
    // An L tapered in: its inner corner opens, a cone of a quarter turn clockwise, and takes
    // π d² / 4 off; the five outer corners close in and add d² each.
    let l = polygon(&[(0., 0.), (6., 0.), (6., 2.), (2., 2.), (2., 5.), (0., 5.)]);
    let angle = 5_f64.to_radians();
    let (part, _) = golf_ops::extrude_tapered_rounded(&l, &Isometry3::IDENTITY, 3., angle)
        .expect("the L tapers in");
    check(
        &part,
        tapered_volume(18., 22., 5. - PI / 4., 3., angle),
        6 + 1 + 2,
        6 + 7 + 7,
    );
    // A 10 square with a 2 square hole, tapered in: the hole's corners open, taking π d² off in
    // all, and the outer ones close in, adding 4 d².
    let mut s = Sketch::new(SketchSurface::XY);
    s.polygon(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)].map(|(x, y)| Point2::new(x, y)));
    s.polygon(&[(4., 4.), (6., 4.), (6., 6.), (4., 6.)].map(|(x, y)| Point2::new(x, y)));
    let (part, _) =
        golf_ops::extrude_tapered_rounded(&region_of(&s), &Isometry3::IDENTITY, 4., angle)
            .expect("the plate tapers in");
    check(
        &part,
        tapered_volume(96., 48., 4. - PI, 4., angle),
        4 + 8 + 2,
        12 + 20,
    );
    // No taper: the prism.
    let (part, _) = golf_ops::extrude_tapered_rounded(&l, &Isometry3::IDENTITY, 3., 0.)
        .expect("the L extrudes");
    check(&part, 18. * 3., 6 + 2, 18);
    assert!(!golf_ops::taper_opens_corners(&l, 0.));
}

#[test]
fn a_half_disc_tapered_out_fills_its_corners_with_cones() {
    let mut s = Sketch::new(SketchSurface::XY);
    s.arc(Point2::ZERO, Point2::new(5., 0.), PI)
        .expect("a half circle");
    s.segment(Point2::new(-5., 0.), Point2::new(5., 0.));
    let half = region_of(&s);
    let (part, _) =
        golf_ops::extrude_tapered_rounded(&half, &Isometry3::IDENTITY, 2., -5_f64.to_radians())
            .expect("the half disc tapers out");
    let r = 5.;
    check(
        &part,
        tapered_volume(
            PI * r * r / 2.,
            PI * r + 2. * r,
            PI,
            2.,
            -5_f64.to_radians(),
        ),
        2 + 2 + 2,
        2 + 4 + 4,
    );
}

/// A quarter disc of radius 10 about the origin, its arc a circle, or where `rational` a rational
/// quadratic NURBS curve through the same points, which golf sweeps as it would a spline.
fn quarter_disc(rational: bool) -> golf_sketch::Region {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Pcurve;
    use golf_core::nurbs::Homogeneous;
    use golf_core::nurbs::KnotVector;
    let rigid = |isometry| golf_spaces::Rigid::new(isometry).expect("a rigid placement");
    let line = |a: Point2, b: Point2| {
        let (line, isometry) =
            golf_core::geometry::Line::between(&a, &b).expect("the ends are apart");
        Pcurve::new(Curve::Line(line), rigid(isometry))
    };
    let arc = match rational {
        false => {
            let (circle, isometry) = golf_core::geometry::Circle::from_centre(
                &Point2::ZERO,
                &Point2::new(10., 0.),
                &Point2::new(0., 1.),
                5. * PI,
            )
            .expect("a quarter circle");
            Pcurve::new(Curve::Circle(circle), rigid(isometry))
        }
        true => {
            let nurbs = golf_core::nurbs::Spline::from_homogeneous(
                KnotVector::bezier(2).expect("a quadratic Bezier's knots"),
                vec![
                    Homogeneous::new(Point2::new(10., 0.), 1.),
                    Homogeneous::new(Point2::new(10., 10.), core::f64::consts::FRAC_1_SQRT_2),
                    Homogeneous::new(Point2::new(0., 10.), 1.),
                ],
            )
            .expect("a quarter circle's control points");
            let (curve, isometry) = golf_core::geometry::NurbsCurve::standardised(nurbs)
                .expect("the curve can be placed");
            Pcurve::new(Curve::Nurbs(curve), rigid(isometry))
        }
    };
    let curve = |pcurve| golf_sketch::WireCurve {
        pcurve,
        reversed: false,
    };
    golf_sketch::Region {
        outer: golf_sketch::Wire {
            curves: vec![
                curve(line(Point2::ZERO, Point2::new(10., 0.))),
                curve(arc),
                curve(line(Point2::new(0., 10.), Point2::ZERO)),
            ],
            closed: true,
        },
        holes: Vec::new(),
    }
}

#[test]
fn a_taper_sweeps_a_line_along_a_curve_as_it_turns_a_circle_into_a_cone() {
    // An arc as a NURBS curve tapers as the same arc does as a circle: in, its sides meet the
    // straight sides along curves where a circle's meet them along conics; out, cones fill the
    // corners on either side of it.
    for angle in [5_f64.to_radians(), -5_f64.to_radians()] {
        let [curve, circle] = [true, false].map(|rational| {
            let (part, _) = golf_ops::extrude_tapered_rounded(
                &quarter_disc(rational),
                &Isometry3::IDENTITY,
                4.,
                angle,
            )
            .expect("the quarter disc tapers");
            part
        });
        assert_eq!(curve.validate(), Vec::<Issue>::new());
        let sweeps = curve
            .faces()
            .filter(|(_, f)| {
                matches!(
                    *f.surface_local().as_geometry(),
                    golf_core::geometry::Surface::Sweep(_)
                )
            })
            .count();
        assert_eq!(sweeps, 1);
        assert_eq!(curve.faces().count(), circle.faces().count());
        let [found, expected] =
            [&curve, &circle].map(|p| p.mass_properties().expect("every face has a domain").volume);
        // The edges the sides meet along, and the top of the curve's side, are fitted within the
        // base tolerance of where they are, which moves each face at most that far.
        let area = circle
            .mass_properties()
            .expect("every face has a domain")
            .area;
        let bound = golf_core::part::BASE_TOLERANCE * area + VOLUME * expected;
        assert!(
            (found - expected).abs() <= bound,
            "{angle}: the volume is {found}, not {expected}"
        );
        let mesh = common::whole_mesh(&curve, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
        assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    }
}

#[test]
fn a_taper_that_closes_a_side_before_the_top_is_refused() {
    let rectangle = polygon(&[(0., 0.), (10., 0.), (10., 2.), (0., 2.)]);
    assert_eq!(
        golf_ops::extrude_tapered_rounded(
            &rectangle,
            &Isometry3::IDENTITY,
            10.,
            30_f64.to_radians()
        )
        .map(|_| ()),
        Err(OpError::Invalid(
            "a side of a rounded tapered extrusion closes before its top"
        ))
    );
}

/// A prism 5 high on the arch of the parabola from (10, 0) up to height 10 and down to (-10, 0),
/// closed by the line between them.
fn arch() -> Part {
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 30., 30., 30.], 2, false)
        .expect("quadratic knots");
    let parabola = golf_core::nurbs::Spline::new(
        knots,
        vec![
            Point2::new(10., 0.),
            Point2::new(0., 20.),
            Point2::new(-10., 0.),
        ],
        None,
    )
    .expect("a parabola");
    let mut sketch = Sketch::new(SketchSurface::XY);
    let start = sketch.add(golf_sketch::Entity::Point(Point2::new(-10., 0.)));
    let end = sketch.add(golf_sketch::Entity::Point(Point2::new(10., 0.)));
    sketch.add(golf_sketch::Entity::Line { start, end });
    sketch.add(golf_sketch::Entity::Spline(parabola));
    let region = regions(&wires(&sketch, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.)
        .expect("it extrudes")
        .0
}

#[test]
fn an_arch_offset_sharp_moves_its_spline_side_to_the_offset_of_its_extrusion() {
    let (moved, _) =
        edit_fork(&arch(), |target| golf_ops::offset_sharp(target, 1.)).expect("the arch offsets");
    assert_eq!(moved.validate(), Vec::<Issue>::new());
    assert_eq!((moved.faces().count(), moved.edges().count()), (4, 6));
    // Each corner is on the moved flat side and a moved cap, where onto places it.
    for (_, vertex) in moved.vertices() {
        let p = vertex.point_local();
        assert!((p.y + 1.).abs() <= BASE_TOLERANCE, "{p:?}");
        assert!(
            [-1., 6.].iter().any(|z| (p.z - z).abs() <= BASE_TOLERANCE),
            "{p:?}"
        );
    }
    let offsets = moved
        .faces()
        .filter_map(|(f, _)| {
            let record = moved.face_record(f).expect("a face of the part");
            match record.surface_local().as_geometry() {
                Surface::Offset(offset) => Some(offset.distance().abs()),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(offsets, vec![1.]);
}

#[test]
fn an_arch_drafted_about_its_bottom_leans_its_spline_side_in_along_the_offsets_of_its_section() {
    let part = arch();
    // The sides, whose normals are across z, not the caps, whose normals are along it.
    let sides = part
        .faces()
        .map(|(f, _)| f)
        .filter(|&f| {
            let face = part.face(f).expect("a face of the part");
            let (_, p) = face.point_inside_local().expect("a point inside");
            let normal = face.surface_normal_at_local(p).expect("a normal");
            normal.z.abs() < 0.5
        })
        .collect::<Vec<_>>();
    assert_eq!(sides.len(), 2);
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let angle = 5f64.to_radians();
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides, &neutral, angle)
    })
    .expect("the arch drafts");
    assert_eq!(drafted.validate(), Vec::<Issue>::new());
    assert_eq!((drafted.faces().count(), drafted.edges().count()), (4, 6));
    let lean = 5. * angle.tan();
    // The corners at the bottom stay; those at the top are on the flat side, leaning in by `lean`.
    let mut corners = drafted
        .vertices()
        .map(|(_, vertex)| vertex.point_local())
        .collect::<Vec<_>>();
    corners.sort_by(|a, b| a.z.total_cmp(&b.z).then(a.x.total_cmp(&b.x)));
    assert_eq!(corners.len(), 4);
    for (found, [x, y, z]) in corners.iter().zip([
        [-10., 0., 0.],
        [10., 0., 0.],
        [-10., lean, 5.],
        [10., lean, 5.],
    ]) {
        // Moved in along the flat side, the top corners keep `x` only at the bottom.
        let expected = Point3::new(if z == 0. { x } else { found.x }, y, z);
        assert!((*found - expected).length() <= BASE_TOLERANCE, "{found:?}");
    }
    // At the arch's top, where its normal is y, the top edge is `lean` below it.
    let apex = Point3::new(0., 10. - lean, 5.);
    let nearest = drafted
        .edges()
        .map(|(_, edge)| {
            let curve = edge.curve_local();
            let u = curve.project(&apex, None).expect("the apex projects");
            (curve.point(u) - apex).length()
        })
        .fold(f64::INFINITY, f64::min);
    assert!(nearest <= BASE_TOLERANCE, "{nearest}");
    let sweeps = drafted
        .faces()
        .filter(|(f, _)| {
            let record = drafted.face_record(*f).expect("a face of the part");
            matches!(record.surface_local().as_geometry(), Surface::Sweep(_))
        })
        .count();
    assert_eq!(sweeps, 1);
}

/// The faces of `part` whose normals are across z: its sides, not its caps.
fn sides(part: &Part) -> Vec<FaceKey> {
    part.faces()
        .map(|(f, _)| f)
        .filter(|&f| {
            let face = part.face(f).expect("a face of the part");
            let (_, p) = face.point_inside_local().expect("a point inside");
            let normal = face.surface_normal_at_local(p).expect("a normal");
            normal.z.abs() < 0.5
        })
        .collect()
}

/// The least distance from `p` to an edge of `part`.
fn nearest_edge(part: &Part, p: Point3) -> f64 {
    part.edges()
        .map(|(_, edge)| {
            let curve = edge.curve_local();
            let u = curve.project(&p, None).expect("the point projects");
            (curve.point(u) - p).length()
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn an_arch_drafted_out_carries_its_spline_side_on_past_its_corners_to_meet_the_flat_side() {
    let part = arch();
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let angle = -5f64.to_radians();
    let (drafted, _) = edit_fork(&part, |target| {
        golf_ops::draft(target, &sides(&part), &neutral, angle)
    })
    .expect("the arch drafts out");
    assert_eq!(drafted.validate(), Vec::<Issue>::new());
    assert_eq!((drafted.faces().count(), drafted.edges().count()), (4, 6));
    let lean = 5. * angle.abs().tan();
    // The corners at the bottom stay; those at the top are on the flat side, leaning out by
    // `lean`, past the parabola's ends.
    let mut corners = drafted
        .vertices()
        .map(|(_, vertex)| vertex.point_local())
        .collect::<Vec<_>>();
    corners.sort_by(|a, b| a.z.total_cmp(&b.z).then(a.x.total_cmp(&b.x)));
    assert_eq!(corners.len(), 4);
    for (found, [x, y, z]) in corners.iter().zip([
        [-10., 0., 0.],
        [10., 0., 0.],
        [-10., -lean, 5.],
        [10., -lean, 5.],
    ]) {
        let expected = Point3::new(if z == 0. { x } else { found.x }, y, z);
        assert!((*found - expected).length() <= BASE_TOLERANCE, "{found:?}");
        assert!(z == 0. || found.x.abs() > 10., "{found:?}");
    }
    let apex = Point3::new(0., 10. + lean, 5.);
    let nearest = nearest_edge(&drafted, apex);
    assert!(nearest <= BASE_TOLERANCE, "{nearest}");
}

#[test]
fn a_prism_on_a_closed_spline_in_two_halves_drafts_both_ways() {
    // The periodic cubic whose control points are the corners of a square 20 across, cut at two
    // of its knots: halfway between its knots, where its normal is along x or y, it is 55/6 from
    // its centre.
    let corners = [(10., 10.), (-10., 10.), (-10., -10.), (10., -10.)];
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new((-3..=7).map(f64::from).collect(), 3, true)
            .expect("periodic cubic knots"),
        (0..7)
            .map(|i| {
                let (x, y) = corners[i % 4];
                Point2::new(x, y)
            })
            .collect(),
        None,
    )
    .expect("a periodic cubic");
    let mut sketch = Sketch::new(SketchSurface::XY);
    for (from, to) in [(0., 2.), (2., 4.)] {
        let half = nurbs.segment(from, to).expect("a half of the loop");
        sketch.add(golf_sketch::Entity::Spline(half));
    }
    let region = regions(&wires(&sketch, 1e-9).expect("the halves join"))
        .pop()
        .expect("the halves bound a region");
    let part = golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.)
        .expect("it extrudes")
        .0;
    let neutral = Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    for angle in [5f64.to_radians(), -5f64.to_radians()] {
        let (drafted, _) = edit_fork(&part, |target| {
            golf_ops::draft(target, &sides(&part), &neutral, angle)
        })
        .unwrap_or_else(|e| panic!("{angle}: {e:?}"));
        assert_eq!(drafted.validate(), Vec::<Issue>::new(), "{angle}");
        assert_eq!(
            (drafted.faces().count(), drafted.edges().count()),
            (4, 6),
            "{angle}"
        );
        let reach = 55. / 6. - 5. * angle.tan();
        for p in [Point3::new(0., reach, 5.), Point3::new(-reach, 0., 5.)] {
            let nearest = nearest_edge(&drafted, p);
            assert!(
                nearest <= BASE_TOLERANCE,
                "{angle}: {p:?} is {nearest} from an edge"
            );
        }
    }
}
