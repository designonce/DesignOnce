/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The construction part of the contract in CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;

use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::Axis;
use golf_ops::cone;
use golf_ops::cuboid;
use golf_ops::cylinder;
use golf_ops::extrude;
use golf_ops::revolve;
use golf_ops::sphere;
use golf_ops::torus;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;

/// The mesh of each owner of `part`, where each is whole, joined in the order of the owners; else
/// the first error.
fn whole_mesh(
    part: &Part,
    tolerance: &Tolerance,
) -> Result<golf_core::mesh::PartMesh, golf_core::mesh::MeshError> {
    let owners = part.owners().map(|owner| {
        let meshed = golf_core::mesh::mesh(part, owner, tolerance, UvSource::Pcurve)?;
        meshed.whole()?;
        Ok(meshed)
    });
    golf_core::mesh::join_owners(owners, tolerance)
}

/// The mesh of the one owner of `part`, in its own frame, with its provenance, where it is whole.
fn whole_with_provenance(
    part: &Part,
    tolerance: &Tolerance,
) -> Result<(golf_core::mesh::BodyMesh, golf_core::mesh::Provenance), golf_core::mesh::MeshError> {
    let owner = part.owners().next().expect("the part has an owner");
    let (meshed, provenance) =
        golf_core::mesh::mesh_local_with_provenance(part, owner, tolerance, UvSource::Pcurve)?;
    meshed.whole().map(|()| (meshed, provenance))
}

/// How far the apex of a meshed cone may be from its closed form by rounding.
const APEX_ROUNDING: f64 = 1e-12;

const TOLERANCE: Tolerance = Tolerance {
    chord: 0.01,
    angle: 0.,
    max_length: 0.,
};

/// How near the sum of the faces' integrated areas must be to the true area, relative to it.
const AREA: f64 = 1e-9;
/// How near the volume integrated over the faces must be to the true volume, relative to it.
const INTEGRATED_VOLUME: f64 = 1e-10;
/// How near a solid's centre, integrated over its faces, must be to its closed form.
const INTEGRATED_CENTRE: f64 = 1e-9;

/// Checks a closed solid of the given volume and area: no issues, a domain for every face, the
/// faces' areas summing to `area`, the volume integrated over them `volume`, every integral
/// converged, and a closed mesh within the chord tolerance of `volume`.
fn check(part: &Part, volume: f64, area: f64) {
    let total = check_volume(part, volume);
    assert!(
        (total - area).abs() <= AREA * area,
        "the faces' area is {total}, not {area}"
    );
}

/// [`check`] without the area, which is returned.
fn check_volume(part: &Part, volume: f64) -> f64 {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let total = part
        .faces()
        .map(|(f, _)| {
            part.face(f)
                .expect("the face exists")
                .area()
                .expect("the face has a domain")
        })
        .sum::<f64>();
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(mass.converged);
    assert!(
        (mass.volume - volume).abs() <= INTEGRATED_VOLUME * volume,
        "the integrated volume is {}, not {volume}",
        mass.volume
    );
    let mesh = whole_mesh(part, &TOLERANCE).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let off = (mesh.mesh.signed_volume() - volume).abs();
    assert!(off <= TOLERANCE.chord * total, "the volume is off by {off}");
    total
}

/// A sketch in the plane's own coordinates.
fn sketch() -> Sketch {
    Sketch::new(SketchSurface::XY)
}

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

#[test]
fn a_cuboid_is_closed_with_its_volume_and_area() {
    let (part, record) = cuboid(1., 2., 3.).expect("the sizes are positive");
    check(&part, 6., 22.);
    assert_eq!(part.faces().count(), 6);
    assert_eq!(part.edges().count(), 12);
    assert_eq!(record.made.len(), 8 + 12 + 6 + 1 + 1 + 12 + 6);
}

#[test]
fn a_cylinder_has_no_seam_edge() {
    let (r, h) = (2., 3.);
    let (part, _) = cylinder(r, h).expect("the sizes are positive");
    check(&part, PI * r * r * h, 2. * PI * r * (r + h));
    assert_eq!(part.edges().count(), 2);
}

#[test]
fn cones_sphere_and_torus_are_closed_with_their_volumes_and_areas() {
    let (r, h): (f64, f64) = (2., 3.);
    let slant = r.hypot(h);
    let (part, _) = cone(r, 0., h).expect("the sizes are valid");
    check(&part, PI * r * r * h / 3., PI * r * (r + slant));
    let (part, _) = cone(0., r, h).expect("the sizes are valid");
    check(&part, PI * r * r * h / 3., PI * r * (r + slant));
    assert!(cone(0., 0., h).is_err());
    let (top, side) = (1., (r - 1_f64).hypot(h));
    let (part, _) = cone(r, top, h).expect("the sizes are valid");
    check(
        &part,
        PI * h * (r * r + r * top + top * top) / 3.,
        PI * (r * r + top * top) + PI * (r + top) * side,
    );
    let (part, _) = sphere(r).expect("the radius is positive");
    check(&part, 4. / 3. * PI * r.powi(3), 4. * PI * r * r);
    assert_eq!(part.edges().count(), 0);
    let (major, minor) = (5., 1.);
    let (part, _) = torus(major, minor).expect("the radii are valid");
    check(
        &part,
        2. * PI * PI * major * minor * minor,
        4. * PI * PI * major * minor,
    );
    assert_eq!(part.edges().count(), 0);
}

#[test]
fn a_square_with_a_round_hole_extrudes_either_way() {
    let mut entities = sketch();
    entities.polygon(&[p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.)]);
    entities.circle(p(2., 2.), 1.);
    let region = regions(&wires(&entities, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the square bounds a region");
    for distance in [2., -2.] {
        let (part, _) = extrude(&region, &Isometry3::IDENTITY, distance).expect("it extrudes");
        let area = 2. * (16. - PI) + 2. * (16. + 2. * PI);
        check(&part, 2. * (16. - PI), area);
        if distance > 0. {
            // The outer wire's sides, the hole's, then the bottom and the top.
            assert_eq!(
                in_key_order(&part),
                [
                    "plane [0, -1, 0] at 0",
                    "plane [1, 0, 0] at 4",
                    "plane [0, 1, 0] at 4",
                    "plane [-1, 0, 0] at 0",
                    "cylinder",
                    "plane [0, 0, -1] at 0",
                    "plane [0, 0, 1] at 2",
                ]
            );
        }
    }
}

/// An extrusion makes, for each wire, its corners at the bottom, then at the top, then the edges up
/// its corners, then for each curve its edge at the bottom and at the top; the caps come last.
#[test]
fn an_extrusion_makes_its_vertices_and_edges_in_wire_order() {
    let mut entities = sketch();
    entities.polygon(&[p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.)]);
    entities.circle(p(2., 2.), 1.);
    let region = regions(&wires(&entities, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the square bounds a region");
    let (part, _) = extrude(&region, &Isometry3::IDENTITY, 2.5).expect("it extrudes");
    let corners = [p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.), p(3., 2.)];
    let expected = [0, 1, 2, 3]
        .map(|i| (corners[i], 0.))
        .into_iter()
        .chain([0, 1, 2, 3].map(|i| (corners[i], 2.5)))
        .chain([(corners[4], 0.), (corners[4], 2.5)])
        .map(|(c, z)| Point3::new(c.x, c.y, z))
        .collect::<Vec<_>>();
    let vertices = part.vertices().collect::<Vec<_>>();
    assert_eq!(vertices.len(), expected.len());
    let rounding = golf_spaces::rounding::of(4.);
    for ((_, vertex), at) in vertices.iter().zip(&expected) {
        assert!(
            (vertex.point_local() - *at).length() <= rounding,
            "{:?} is not {at:?}",
            vertex.point_local()
        );
    }
    let index = |key| {
        vertices
            .iter()
            .position(|(k, _)| *k == key)
            .expect("an edge ends at a vertex of the part")
    };
    let ends = part
        .edges()
        .map(|(_, edge)| edge.ends().map(index))
        .collect::<Vec<_>>();
    assert_eq!(
        ends,
        [
            [0, 4],
            [1, 5],
            [2, 6],
            [3, 7],
            [0, 1],
            [4, 5],
            [1, 2],
            [5, 6],
            [2, 3],
            [6, 7],
            [3, 0],
            [7, 4],
            [8, 8],
            [9, 9],
        ]
    );
}

/// A square whose bottom is two segments of one line and whose top is two arcs of one circle, the
/// sides on each making one face.
#[test]
fn curves_on_one_line_or_one_circle_extrude_to_one_side() {
    let mut entities = sketch();
    entities.segment(p(0., 0.), p(1., 0.));
    entities.segment(p(1., 0.), p(3., 0.));
    entities.segment(p(3., 0.), p(3., 1.));
    entities.segment(p(3., 1.), p(0., 1.));
    entities.segment(p(0., 1.), p(0., 0.));
    let region = regions(&wires(&entities, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the lines bound a region");
    let (part, _) = extrude(&region, &Isometry3::IDENTITY, 2.).expect("it extrudes");
    check(&part, 6., 2. * 3. + 2. * 8.);
    assert_eq!(part.faces().count(), 6);

    let mut entities = sketch();
    entities
        .arc(p(0., 0.), p(1., 0.), FRAC_PI_2)
        .expect("the arc is valid");
    entities
        .arc(p(0., 0.), p(0., 1.), FRAC_PI_2)
        .expect("the arc is valid");
    entities.segment(p(-1., 0.), p(1., 0.));
    let region = regions(&wires(&entities, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the arcs bound a region");
    let (part, _) = extrude(&region, &Isometry3::IDENTITY, 2.).expect("it extrudes");
    check(&part, PI, PI + 2. * 2. + 2. * PI);
    assert_eq!(part.faces().count(), 4);
}

/// How far a pcurve placed on its face's surface may be from its edge, relative to the part's size.
const PCURVE_ON_EDGE: f64 = 1e-12;
/// How far a fitted pcurve may be from its edge, in millimetres: a tenth of the base tolerance.
const FITTED_PCURVE: f64 = 0.1 * golf_core::part::BASE_TOLERANCE;
/// How far an edge along a framed sweep's planar side, fitted on the plane, may be from where the
/// sweep's sides meet, in millimetres: a ten-thousandth of the base tolerance.
const PLANAR_SIDE_EDGE: f64 = 1e-4 * golf_core::part::BASE_TOLERANCE;

/// Checks that every coedge has a pcurve, and that each placed on its face's surface runs along its
/// edge with the edge's parameter, within `PCURVE_ON_EDGE` of `size`.
fn pcurves_on_edges(part: &Part, size: f64) {
    for (_, face) in part.faces() {
        let surface = face.surface_local();
        for coedge in face.loops().iter().flatten() {
            let pcurve = coedge.pcurve.as_ref().expect("the coedge has a pcurve");
            let edge = part.edge(coedge.edge_key()).expect("the edge exists");
            // An edge along a sweep's planar side has a fitted pcurve on the plane, which is its
            // curve, so its pcurves on either face are as near as the fit.
            let fitted = |p: &golf_core::geometry::Pcurve| {
                matches!(p.curve(), golf_core::geometry::Curve::Coordinates(_))
            };
            let on_fitted = matches!(
                edge.curve_local(),
                golf_core::geometry::SpaceCurveRef::OnSurface { pcurve, .. } if fitted(pcurve)
            );
            let allowed = match fitted(pcurve) || on_fitted {
                true => FITTED_PCURVE,
                false => PCURVE_ON_EDGE * size,
            };
            let (lo, hi) = edge.range();
            for k in 0..=8 {
                let u = golf_core::geometry::Umm(lo.0 + (hi.0 - lo.0) * k as f64 / 8.);
                let on = surface.isometry * surface.geometry.point(pcurve.point(u));
                let off = (on - edge.curve_local().point(u)).length();
                assert!(off <= allowed, "a pcurve is {off} off its edge");
            }
        }
    }
}

#[test]
fn a_revolutions_faces_have_pcurves_along_their_edges() {
    // A square, a triangle reaching the axis and a half disc on it, a quarter turn and the whole
    // way round: planes, cylinders, cones and spheres.
    let square = [p(1., 0.), p(2., 0.), p(2., 1.), p(1., 1.)];
    let triangle = [p(0., 0.), p(2., 0.), p(0., 3.)];
    let polygon = |c: &[Point2]| {
        let mut s = sketch();
        s.polygon(c);
        s
    };
    let mut half_disc = sketch();
    half_disc.segment(p(0., -1.), p(0., 1.));
    half_disc
        .arc(p(0., 0.), p(0., 1.), -PI)
        .expect("the arc turns");
    // A circle off the axis sweeps a torus.
    let mut circle = sketch();
    circle.circle(p(3., 0.), 1.);
    let axis = Axis {
        origin: p(0., 0.),
        direction: Vector2::new(0., 1.),
    };
    for entities in [polygon(&square), polygon(&triangle), half_disc, circle] {
        let region = regions(&wires(&entities, 1e-9).expect("the curves are valid"))
            .pop()
            .expect("the curves bound a region");
        for angle in [FRAC_PI_2, 2. * PI] {
            let (part, _) =
                revolve(&region, &Isometry3::IDENTITY, axis, angle).expect("it revolves");
            assert_eq!(part.validate(), Vec::<Issue>::new());
            pcurves_on_edges(&part, 4.);
        }
    }
}

#[test]
fn a_region_with_no_curves_or_across_the_axis_is_not_revolved() {
    let axis = Axis {
        origin: p(0., 0.),
        direction: Vector2::new(0., 1.),
    };
    let empty = golf_sketch::Region {
        outer: golf_sketch::Wire {
            curves: Vec::new(),
            closed: true,
        },
        holes: Vec::new(),
    };
    let mut across = sketch();
    across.polygon(&[p(-1., 0.), p(2., 0.), p(2., 1.), p(-1., 1.)]);
    let across = regions(&wires(&across, 1e-9).expect("the segments are valid"))
        .pop()
        .expect("the square bounds a region");
    for (region, refusal) in [
        (empty, "a region with no curves"),
        (across, "a region on both sides of the axis"),
    ] {
        assert_eq!(
            revolve(&region, &Isometry3::IDENTITY, axis, FRAC_PI_2).map(|_| ()),
            Err(golf_ops::OpError::Invalid(refusal))
        );
    }
}

#[test]
fn a_side_within_the_tolerance_of_the_axis_is_on_it() {
    // Under the vertices' tolerance from the axis, but far over rounding.
    let off = golf_core::part::BASE_TOLERANCE / 100.;
    let mut rectangle = sketch();
    rectangle.polygon(&[p(off, 0.), p(2., 0.), p(2., 1.), p(off, 1.)]);
    let region = regions(&wires(&rectangle, 1e-9).expect("the segments are valid"))
        .pop()
        .expect("the rectangle bounds a region");
    let axis = Axis {
        origin: p(0., 0.),
        direction: Vector2::new(0., 1.),
    };
    let (part, _) = revolve(&region, &Isometry3::IDENTITY, axis, 2. * PI).expect("it revolves");
    // A solid cylinder: its side and two discs, with no face along the axis.
    assert_eq!(part.faces().count(), 3);
    check(&part, 4. * PI, 4. * PI + 2. * 4. * PI);
}

#[test]
fn a_gap_a_sketch_join_leaves_is_its_vertices_tolerance() {
    // A power of two, so that its length is exact.
    const GAP: f64 = 1. / 1048576.;
    let mut square = sketch();
    square.segment(p(1., 0.), p(2., 0.));
    square.segment(p(2., GAP), p(2., 1.));
    square.segment(p(2., 1.), p(1., 1.));
    square.segment(p(1., 1.), p(1., 0.));
    let region = regions(&wires(&square, 1e-5).expect("the segments are valid"))
        .pop()
        .expect("the square bounds a region");
    let axis = Axis {
        origin: p(0., 0.),
        direction: Vector2::new(0., 1.),
    };
    let extruded = extrude(&region, &Isometry3::IDENTITY, 1.).expect("it extrudes");
    let revolved = revolve(&region, &Isometry3::IDENTITY, axis, FRAC_PI_2).expect("it revolves");
    for (part, _) in [extruded, revolved] {
        assert_eq!(part.validate(), Vec::<Issue>::new());
        let mut tolerances = part
            .vertices()
            .map(|(_, v)| v.tolerance())
            .collect::<Vec<_>>();
        tolerances.sort_by(f64::total_cmp);
        let base = golf_core::part::BASE_TOLERANCE;
        assert_eq!(
            tolerances,
            vec![base, base, base, base, base, base, GAP, GAP]
        );
    }
    // The edge up the corner with the gap, and the side faces either side of it.
    let (part, _) = extrude(&region, &Isometry3::IDENTITY, 1.).expect("it extrudes");
    let raised = |tolerances: Vec<f64>| tolerances.into_iter().filter(|&t| t == GAP).count();
    assert_eq!(
        raised(part.edges().map(|(_, e)| e.tolerance()).collect()),
        1
    );
    assert_eq!(
        raised(part.faces().map(|(_, f)| f.tolerance()).collect()),
        2
    );
}

#[test]
fn a_quarter_turn_of_a_square_is_closed_by_two_caps() {
    let mut square = sketch();
    square.polygon(&[p(1., 0.), p(2., 0.), p(2., 1.), p(1., 1.)]);
    let region = regions(&wires(&square, 1e-9).expect("the segments are valid"))
        .pop()
        .expect("the square bounds a region");
    let axis = Axis {
        origin: p(0., 0.),
        direction: Vector2::new(0., 1.),
    };
    let (part, _) = revolve(&region, &Isometry3::IDENTITY, axis, FRAC_PI_2).expect("it revolves");
    // Between radii 1 and 2, a quarter turn, one high.
    let volume = FRAC_PI_2 / 2. * (4. - 1.);
    let area = 2. * volume + FRAC_PI_2 * (2. + 1.) + 2.;
    check(&part, volume, area);
}

#[test]
fn each_primitive_is_made_in_its_own_frame() {
    // A box from the origin along the positive axes; a cylinder and a cone about the z axis from
    // z = 0, the cone's centre a quarter of the way up; a sphere and a torus about the origin.
    let made = [
        (cuboid(2., 4., 6.), Point3::new(1., 2., 3.)),
        (cylinder(1., 4.), Point3::new(0., 0., 2.)),
        (cone(2., 0., 8.), Point3::new(0., 0., 2.)),
        (sphere(3.), Point3::ZERO),
        (torus(5., 1.), Point3::ZERO),
    ];
    for (part, expected) in made {
        let (part, _) = part.expect("the primitive is valid");
        let centre = part
            .mass_properties()
            .expect("every face has a domain")
            .centre
            .expect("the solid has a volume");
        assert!(
            (centre - expected).length() <= INTEGRATED_CENTRE,
            "the centre is {centre:?}, not {expected:?}"
        );
    }
}

#[test]
fn profiles_of_curves_the_construction_does_not_take_are_unsupported() {
    let mut outline = sketch();
    outline.add(golf_sketch::Entity::Polyline(vec![
        p(1., 0.),
        p(2., 0.),
        p(2., 1.),
        p(1., 1.),
        p(1., 0.),
    ]));
    let region = regions(&wires(&outline, 1e-9).expect("the polyline is valid"))
        .pop()
        .expect("the polyline bounds a region");
    assert_eq!(
        extrude(&region, &Isometry3::IDENTITY, 1.).map(|_| ()),
        Err(golf_ops::OpError::Unsupported(
            "extruding curves other than lines, arcs, ellipses and NURBS whose tangent does not \
             jump"
        ))
    );
    let axis = Axis {
        origin: p(0., 0.),
        direction: Vector2::new(0., 1.),
    };
    assert_eq!(
        revolve(&region, &Isometry3::IDENTITY, axis, FRAC_PI_2).map(|_| ()),
        Err(golf_ops::OpError::Unsupported(
            "revolving curves whose tangent jumps"
        ))
    );
}

/// Each face of `part` in key order: a plane by its outward normal and how far along it the plane
/// is from the origin, each rounded to whole numbers, and any other surface by its kind.
fn in_key_order(part: &Part) -> Vec<String> {
    part.faces()
        .map(|(_, f)| {
            let s = f.surface_local();
            match *s.as_geometry() {
                golf_core::geometry::Surface::Plane(_) => {
                    let sense = if f.same_sense() { 1. } else { -1. };
                    let normal = s.isometry.rotation() * golf_spaces::Vector3::Z * sense;
                    let along = s.isometry.translation().dot(normal);
                    let normal = normal.to_array().map(|x| x.round() as i64);
                    format!("plane {normal:?} at {}", along.round() as i64)
                }
                golf_core::geometry::Surface::Cylinder(_) => "cylinder".to_string(),
                golf_core::geometry::Surface::Cone(_) => "cone".to_string(),
                golf_core::geometry::Surface::Sphere(_) => "sphere".to_string(),
                golf_core::geometry::Surface::Torus(_) => "torus".to_string(),
                ref other => format!("{other:?}"),
            }
        })
        .collect()
}

#[test]
fn primitives_make_their_faces_in_the_order_the_contract_gives() {
    let faces = |made: Result<(Part, golf_core::part::OperationRecord), golf_ops::OpError>| {
        in_key_order(&made.expect("the primitive is valid").0)
    };
    assert_eq!(
        faces(cuboid(1., 2., 3.)),
        [
            "plane [0, -1, 0] at 0",
            "plane [1, 0, 0] at 1",
            "plane [0, 1, 0] at 2",
            "plane [-1, 0, 0] at 0",
            "plane [0, 0, -1] at 0",
            "plane [0, 0, 1] at 3",
        ]
    );
    assert_eq!(
        faces(cylinder(1., 2.)),
        ["cylinder", "plane [0, 0, -1] at 0", "plane [0, 0, 1] at 2"]
    );
    assert_eq!(
        faces(cone(2., 1., 3.)),
        ["plane [0, 0, -1] at 0", "cone", "plane [0, 0, 1] at 3"]
    );
    assert_eq!(faces(cone(2., 0., 3.)), ["plane [0, 0, -1] at 0", "cone"]);
    assert_eq!(faces(sphere(1.)), ["sphere"]);
    assert_eq!(faces(torus(3., 1.)), ["torus"]);
}

/// `part` written to STEP and read back: it writes with nothing fitted, and reads as one part.
fn round_trip(part: Part) -> Part {
    let mut assembly = golf_core::part::Assembly::new();
    let bodies = part.bodies().map(|(k, _)| k).collect::<Vec<_>>();
    let key = assembly
        .store_part(part.into())
        .expect("complete extrusion");
    for body in bodies {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner: golf_core::part::Owner::Body(body),
                    name: "extrusion".into(),
                    placement: golf_spaces::typed::Isometry::identity(),
                    colour: None,
                },
            )
            .expect("placed extrusion");
    }
    let (text, report) =
        golf_step_io::write_reported(&assembly, &Default::default()).expect("the part writes");
    assert_eq!(report.approximated, 0);
    let read = golf_step_io::read(text.as_bytes(), &Default::default()).expect("the file reads");
    assert_eq!(read.assembly.parts().count(), 1);
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.fork().expect("independent fixture").0
}

#[test]
fn a_spline_profile_extrudes_either_way_and_round_trips_without_fitting() {
    let mut sketch = sketch();
    let start = sketch.add(golf_sketch::Entity::Point(p(0., 0.)));
    let end = sketch.add(golf_sketch::Entity::Point(p(2., 0.)));
    sketch.add(golf_sketch::Entity::Line { start, end });
    sketch.add(golf_sketch::Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![p(2., 0.), p(1., 2.), p(0., 0.)])
            .expect("a quadratic"),
    ));
    let regions = regions(&wires(&sketch, 0.).expect("a closed profile"));
    assert_eq!(regions.len(), 1);
    // The arch's length, and the area of the profile under it.
    let arc_length = 5f64.sqrt() + 2f64.asinh() / 2.;
    let area = 8. / 3. + 3. * (2. + arc_length);
    for distance in [3., -3.] {
        let (part, _) = extrude(&regions[0], &Isometry3::IDENTITY, distance)
            .expect("a spline and a line extrude");
        check(&part, 4., area);
        assert_eq!((part.faces().count(), part.edges().count()), (4, 6));
        check(&round_trip(part), 4., area);
    }
}

#[test]
fn a_spline_profile_revolves_to_the_volume_pappus_gives_either_way_about_the_axis() {
    // By Pappus, the volume is the angle turned times ∫x dA over the profile, x the distance from
    // the axis.
    // Under the arch y = (3 - x)(x - 1), of area 4/3 with its centroid at x = 2.
    let mut arch = sketch();
    arch.segment(p(1., 0.), p(3., 0.));
    arch.add(golf_sketch::Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![p(3., 0.), p(2., 2.), p(1., 0.)])
            .expect("a quadratic"),
    ));
    // Under x = 2 - 2t², y = 4t - 2t², from the axis out to x = 2: ∫x dA = 44/15. Its spline ends
    // on the axis, where the turned face comes to a point.
    let mut dome = sketch();
    dome.segment(p(0., 0.), p(2., 0.));
    dome.add(golf_sketch::Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![p(2., 0.), p(2., 2.), p(0., 2.)])
            .expect("a quadratic"),
    ));
    dome.segment(p(0., 2.), p(0., 0.));
    for (sketch, moment) in [(arch, 8. / 3.), (dome, 44. / 15.)] {
        let region = regions(&wires(&sketch, 1e-9).expect("a closed profile")).remove(0);
        // Up the y axis, and down it: the profile is then a mirror image in its turned frame.
        for direction in [Vector2::new(0., 1.), Vector2::new(0., -1.)] {
            let axis = Axis {
                origin: p(0., 0.),
                direction,
            };
            for angle in [FRAC_PI_2, 2. * PI] {
                let (part, _) = revolve(&region, &Isometry3::IDENTITY, axis, angle)
                    .expect("a spline and lines revolve");
                check_volume(&part, angle * moment);
                check_volume(&round_trip(part), angle * moment);
            }
        }
    }
}

#[test]
fn extrusions_take_polynomial_rational_and_several_holes() {
    let mut polynomial = sketch();
    polynomial.circle(p(0., 0.), 3.);
    polynomial.segment(p(0., 0.), p(2., 0.));
    polynomial.add(golf_sketch::Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![p(2., 0.), p(1., 2.), p(0., 0.)])
            .expect("a quadratic"),
    ));
    let mut rational = sketch();
    rational.circle(p(0., 0.), 3.);
    // A circle of radius 1 in four rational quadratic quarters.
    for points in [
        [p(1., 0.), p(1., 1.), p(0., 1.)],
        [p(0., 1.), p(-1., 1.), p(-1., 0.)],
        [p(-1., 0.), p(-1., -1.), p(0., -1.)],
        [p(0., -1.), p(1., -1.), p(1., 0.)],
    ] {
        rational.add(golf_sketch::Entity::Spline(
            golf_core::nurbs::Spline::new(
                golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
                points.to_vec(),
                Some(vec![1., core::f64::consts::FRAC_1_SQRT_2, 1.]),
            )
            .expect("a quarter circle"),
        ));
    }
    let mut several = sketch();
    several.circle(p(0., 0.), 3.);
    several.circle(p(-1.5, 0.), 0.5);
    several.circle(p(1.5, 0.), 0.5);
    let arc_length = 5f64.sqrt() + 2f64.asinh() / 2.;
    for (sketch, holes, volume, area) in [
        (
            polynomial,
            1,
            2. * (9. * PI - 4. / 3.),
            2. * (9. * PI - 4. / 3.) + 2. * (6. * PI + 2. + arc_length),
        ),
        (rational, 1, 16. * PI, 32. * PI),
        (several, 2, 17. * PI, 33. * PI),
    ] {
        let region = regions(&wires(&sketch, 1e-9).expect("the holes' curves join")).remove(0);
        assert_eq!(region.holes.len(), holes);
        let (part, _) = extrude(&region, &Isometry3::IDENTITY, 2.).expect("the holes are apart");
        check(&part, volume, area);
        check(&round_trip(part), volume, area);
    }
}

#[test]
fn an_extrusion_refuses_a_region_that_is_not_one_before_building() {
    let wire = |sketch: Sketch| wires(&sketch, 1e-9).expect("the curves join").remove(0);
    let polygon = |points: &[Point2]| {
        let mut sketch = sketch();
        sketch.polygon(points);
        wire(sketch)
    };
    let circle = |centre, radius| {
        let mut sketch = sketch();
        sketch.circle(centre, radius);
        wire(sketch)
    };
    let outer = polygon(&[p(0., 0.), p(8., 0.), p(8., 8.), p(0., 8.)]);
    let refused = |outer: golf_sketch::Wire, holes: Vec<golf_sketch::Wire>| {
        let region = golf_sketch::Region { outer, holes };
        match extrude(&region, &Isometry3::IDENTITY, 1.) {
            Err(golf_ops::OpError::Invalid(why)) => why,
            other => panic!("the region extruded or failed otherwise: {other:?}"),
        }
    };
    let square = |x: f64, y: f64, side: f64| {
        polygon(&[
            p(x, y),
            p(x + side, y),
            p(x + side, y + side),
            p(x, y + side),
        ])
        .reversed()
    };
    assert_eq!(
        refused(outer.clone(), vec![square(10., 1., 1.)]),
        "a profile hole lies outside its outer loop"
    );
    assert_eq!(
        refused(outer.clone(), vec![square(1., 1., 6.), square(2., 2., 1.)]),
        "profile holes are nested"
    );
    let crossed = polygon(&[p(0., 0.), p(3., 2.), p(0., 2.), p(2., 0.)]);
    assert_eq!(refused(crossed, vec![]), "profile loops intersect or touch");
    // A hole touching the outer loop, and two holes that overlap.
    assert_eq!(
        refused(
            circle(p(0., 0.), 2.),
            vec![circle(p(1., 0.), 1.).reversed()]
        ),
        "profile loops intersect or touch"
    );
    assert_eq!(
        refused(
            circle(p(0., 0.), 4.),
            vec![
                circle(p(-0.5, 0.), 1.).reversed(),
                circle(p(0.5, 0.), 1.).reversed()
            ]
        ),
        "profile loops intersect or touch"
    );
    let mut open = outer.clone();
    open.closed = false;
    assert_eq!(
        refused(open, vec![]),
        "profile loops must be closed and have curves"
    );
    let mut empty = outer;
    empty.curves.clear();
    assert_eq!(
        refused(empty, vec![]),
        "profile loops must be closed and have curves"
    );
}

#[test]
fn a_framed_helix_builds_one_sweep_side_and_two_caps() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    const WIRE_RADIUS: f64 = 0.2;
    let mut sketch = sketch();
    sketch.circle(Point2::ZERO, WIRE_RADIUS);
    let region = regions(&wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("circle wire"))
        .pop()
        .expect("one profile");
    for turns in [-2., 2.] {
        let path = Sinusoid::helix(3., 2., turns).expect("regular helix");
        let length = path.span();
        let frame = std::sync::Arc::new(
            SweepFrame::analytic(
                Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
                -Vector3::X,
                FrameMode::Frenet,
            )
            .expect("analytic Frenet frame"),
        );
        let (part, record) =
            golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(length)], &Default::default())
                .expect("separated thin spring");
        assert_eq!(
            (
                part.vertices().count(),
                part.edges().count(),
                part.faces().count()
            ),
            (2, 2, 3)
        );
        assert_eq!(record.made.len(), 2 + 2 + 3 + 1 + 1 + 2 + 3);
        assert_eq!(
            part.faces()
                .filter(|(_, f)| matches!(
                    f.surface_local().geometry.as_ref(),
                    golf_core::geometry::Surface::Sweep(_)
                ))
                .count(),
            1
        );
        check(
            &part,
            PI * WIRE_RADIUS * WIRE_RADIUS * length,
            2. * PI * WIRE_RADIUS * (length + WIRE_RADIUS),
        );
        pcurves_on_edges(&part, length);
    }
}

#[test]
fn a_sweep_carries_a_profile_along_a_framed_helix_then_a_line() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_ops::SweepPiece;
    use golf_spaces::Vector3;
    use golf_surfacing::PathSegment;
    const WIRE_RADIUS: f64 = 0.2;
    const LINE: f64 = 5.;
    let mut sketch = sketch();
    sketch.circle(Point2::ZERO, WIRE_RADIUS);
    let region = regions(&wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("circle wire"))
        .pop()
        .expect("one profile");
    let path = Sinusoid::helix(3., 2., 0.75).expect("regular helix");
    let length = path.span();
    let frame = SweepFrame::analytic(
        Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
        -Vector3::X,
        FrameMode::RotationMinimizing,
    )
    .expect("analytic frame");
    let at = |u: f64| {
        let at = frame.derivatives::<1>(Umm(u)).expect("on the helix");
        (at.origin[0], at.axes[0][0], at.axes[2][0])
    };
    let ((start, x, tangent), (end, _, along)) = (at(0.), at(length));
    let plane = golf_core::geometry::isometry_from_axes(start, tangent, x).expect("square axes");
    let pieces = [
        SweepPiece::Framed {
            frame: std::sync::Arc::new(frame),
            range: [Umm(0.), Umm(length)],
            separation: Default::default(),
        },
        SweepPiece::Segment(PathSegment::Line {
            from: end,
            to: end + along * LINE,
        }),
    ];
    let (part, _) = golf_ops::sweep(&region, &plane, &pieces).expect("a helix then a line");
    // The helix's side, the line's cylinder and the two caps.
    assert_eq!(part.faces().count(), 4);
    check(
        &part,
        PI * WIRE_RADIUS * WIRE_RADIUS * (length + LINE),
        2. * PI * WIRE_RADIUS * (length + LINE + WIRE_RADIUS),
    );
    // The frame must start where the profile is.
    let moved = plane * Isometry3::translation(0., 0.1, 0.);
    assert_eq!(
        golf_ops::sweep(&region, &moved, &pieces).map(|_| ()),
        Err(golf_ops::OpError::Invalid(
            "a framed piece of a sweep must start where the profile is carried to"
        ))
    );
}

#[test]
fn a_rectangular_profile_sweeps_an_inflected_spline_with_shared_longitudinal_edges() {
    use golf_core::geometry::NurbsCurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Umm;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;
    let curve = NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., -0.5, 0.),
            Point3::new(4. / 3., 0.5, 0.),
            Point3::new(8. / 3., -0.5, 0.),
            Point3::new(4., 0.5, 0.),
        ])
        .expect("regular cubic"),
    )
    .expect("zero start parameter");
    let frame = std::sync::Arc::new(
        golf_surfacing::rotation_minimizing_frame(
            Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            &Default::default(),
        )
        .expect("regular spline frame"),
    );
    // Composite Simpson integration of the independent polynomial speed.
    const CELLS: usize = 4096;
    let speed = |t: f64| 4f64.hypot(12. * t * t - 12. * t + 3.);
    let length = (0..=CELLS)
        .map(|i| {
            let weight = if i == 0 || i == CELLS {
                1.
            } else if i % 2 == 0 {
                2.
            } else {
                4.
            };
            weight * speed(i as f64 / CELLS as f64)
        })
        .sum::<f64>()
        / (3. * CELLS as f64);
    let mut sketch = sketch();
    sketch.polygon(&[p(-0.1, -0.05), p(0.1, -0.05), p(0.1, 0.05), p(-0.1, 0.05)]);
    let mut region = regions(&wires(&sketch, 0.).expect("rectangle"))
        .pop()
        .expect("one profile");
    for reversed in [false, true] {
        if reversed {
            region.outer = region.outer.reversed();
        }
        let (part, _) = golf_ops::sweep_framed(
            &region,
            frame.clone(),
            [Umm(0.), Umm(frame.path().geometry.span())],
            &Default::default(),
        )
        .expect("separated rectangle on an inflected path");
        assert_eq!(
            (
                part.vertices().count(),
                part.edges().count(),
                part.faces().count()
            ),
            (8, 12, 6)
        );
        assert_eq!(
            part.faces()
                .filter(|(_, f)| matches!(
                    f.surface_local().geometry.as_ref(),
                    golf_core::geometry::Surface::Sweep(_)
                ))
                .count(),
            // The path lies in the XY plane and the frame's x stays along z, so the sides
            // across z stay in planes.
            2
        );
        check(&part, 0.02 * length, 0.6 * length + 0.04);
        pcurves_on_edges(&part, length);
        let frames = part
            .faces()
            .filter_map(|(_, face)| match face.surface_local().geometry.as_ref() {
                golf_core::geometry::Surface::Sweep(s) => Some(s.frame()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            frames
                .iter()
                .all(|shared| std::sync::Arc::ptr_eq(&frame, shared))
        );
    }
}

#[test]
fn framed_sweeps_refuse_crossed_loops_and_turns_that_overlap() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    let path = Sinusoid::helix(3., 0.2, 3.).expect("regular helix");
    let range = [Umm(0.), Umm(path.span())];
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::Frenet,
        )
        .expect("analytic frame"),
    );
    let mut sketch = sketch();
    sketch.circle(Point2::ZERO, 0.2);
    let mut region = regions(&wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("circle"))
        .pop()
        .expect("one profile");
    assert!(matches!(
        golf_ops::sweep_framed(&region, frame.clone(), range, &Default::default()),
        Err(golf_ops::OpError::Surfacing(
            golf_surfacing::SurfacingError::SeparationUnsettled
        ))
    ));
    let mut crossed = Sketch::new(SketchSurface::XY);
    crossed.polygon(&[p(0., 0.), p(1., 1.), p(0., 1.), p(1., 0.)]);
    // The sketch already refuses a loop that crosses itself.
    if let Ok(mut found) = wires(&crossed, golf_core::part::BASE_TOLERANCE) {
        let invalid = golf_sketch::Region {
            outer: found.pop().expect("one loop"),
            holes: Vec::new(),
        };
        assert!(matches!(
            golf_ops::sweep_framed(&invalid, frame.clone(), range, &Default::default()),
            Err(golf_ops::OpError::Invalid(_))
        ));
    }
    region.outer.closed = false;
    assert!(matches!(
        golf_ops::sweep_framed(&region, frame.clone(), range, &Default::default()),
        Err(golf_ops::OpError::Invalid(_))
    ));
    region.outer.closed = true;
    // A hole on its outer loop touches it.
    region.holes.push(region.outer.reversed());
    assert!(matches!(
        golf_ops::sweep_framed(&region, frame, range, &Default::default()),
        Err(golf_ops::OpError::Invalid(_))
    ));
}

#[test]
fn a_framed_sweep_carries_a_concave_profile_with_a_hole() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    let path = Sinusoid::helix(3., 2., 1.).expect("a regular helix");
    let span = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::Frenet,
        )
        .expect("a helix has a frame"),
    );
    // An L with a round hole in its corner.
    let mut sketch = sketch();
    sketch.polygon(&[
        p(-0.4, -0.4),
        p(0.4, -0.4),
        p(0.4, -0.2),
        p(-0.2, -0.2),
        p(-0.2, 0.4),
        p(-0.4, 0.4),
    ]);
    sketch.circle(p(-0.3, -0.3), 0.05);
    let found = regions(&wires(&sketch, 1e-9).expect("an L and a circle"));
    let region = found
        .iter()
        .find(|r| !r.holes.is_empty())
        .expect("the L with its hole");
    let (part, _) =
        golf_ops::sweep_framed(region, frame, [Umm(0.), Umm(span)], &Default::default())
            .expect("a concave profile with a hole along a helix");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // Six sides and one round the hole, then the caps, each with the hole's loop.
    let faces = part.faces().map(|(_, f)| f).collect::<Vec<_>>();
    assert_eq!(faces.len(), 6 + 1 + 2);
    assert!(faces[7..].iter().all(|cap| cap.loops().len() == 2));
}

#[test]
fn a_rectangular_frenet_sweep_preserves_roll_on_a_subrange_of_a_helix() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    let path = Sinusoid::helix(3., 2., 2.).expect("regular helix");
    let span = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::new(-1., 0., 0.5),
            FrameMode::Frenet,
        )
        .expect("nonzero initial roll"),
    );
    let mut sketch = sketch();
    sketch.polygon(&[p(-0.1, -0.05), p(0.1, -0.05), p(0.1, 0.05), p(-0.1, 0.05)]);
    let mut region = regions(&wires(&sketch, 0.).expect("rectangle"))
        .pop()
        .expect("one profile");
    region.outer = region.outer.reversed();
    let range = [Umm(span / 4.), Umm(3. * span / 4.)];
    let (part, _) = golf_ops::sweep_framed(&region, frame.clone(), range, &Default::default())
        .expect("separated rectangular spring");
    assert_eq!(
        (
            part.vertices().count(),
            part.edges().count(),
            part.faces().count()
        ),
        (8, 12, 6)
    );
    let volume = 0.02 * span / 2.;
    let mass = part.mass_properties().expect("finite domains");
    assert!(mass.converged);
    assert!((mass.volume - volume).abs() <= INTEGRATED_VOLUME * volume);
    pcurves_on_edges(&part, span);
    for (i, at) in range.into_iter().enumerate() {
        let axes = frame.derivatives::<1>(at).expect("admitted end frame");
        let expected = axes.origin[0] - axes.axes[0][0] * 0.1 - axes.axes[1][0] * 0.05;
        let actual = part
            .vertices()
            .nth(i * 4)
            .expect("first vertex of each cap")
            .1
            .point_local();
        // A reversed wire is turned back to run anticlockwise, and still starts at the same corner.
        assert!((actual - expected).length() <= PCURVE_ON_EDGE * span);
    }
    let meshed = whole_mesh(&part, &TOLERANCE).expect("curved sweep side faces mesh");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let area = part
        .faces()
        .map(|(face, _)| {
            part.face(face)
                .expect("face")
                .area()
                .expect("finite surface domain")
        })
        .sum::<f64>();
    assert!((meshed.mesh.signed_volume() - volume).abs() <= TOLERANCE.chord * area);
}

/// The length of the path [`square_carried_by_a_frame_that_turns_fast`] runs along.
const TWISTED_LENGTH: f64 = 40.;

/// A 2 by 2 square carried along z from the origin, `TWISTED_LENGTH` long, by a frame that turns a
/// quarter turn within `0.02` of the path's middle, as a Frenet frame does where a path nearly
/// straightens.
fn square_carried_by_a_frame_that_turns_fast() -> Part {
    use golf_core::geometry::HermiteFrame;
    use golf_core::geometry::NurbsCurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;
    /// Steps of the turn, each small enough for the frame's pieces to be bounded.
    const STEPS: u32 = 9;
    /// How much of the path's parameter the frame takes to turn a quarter turn.
    const TURN: f64 = 0.02;
    let knots = golf_core::nurbs::KnotVector::new(
        [0., 0., 0., 0., 1., 1., 1., 1.]
            .map(|k| k * TWISTED_LENGTH)
            .to_vec(),
        3,
        false,
    )
    .expect("a clamped cubic knot vector");
    let points = (0..4)
        .map(|i| Point3::new(0., 0., TWISTED_LENGTH * f64::from(i) / 3.))
        .collect();
    let path = Placed::new(
        NurbsCurve::new(
            golf_core::nurbs::Spline::new(knots, points, None).expect("a straight cubic"),
        )
        .expect("zero start parameter")
        .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let x = |k: u32| {
        let (sin, cos) = golf_spaces::real::sin_cos(FRAC_PI_2 * f64::from(k) / f64::from(STEPS));
        Vector3::new(cos, sin, 0.)
    };
    let middle = TWISTED_LENGTH / 2.;
    let samples = std::iter::once((Umm(0.), x(0)))
        .chain((0..=STEPS).map(|k| (Umm(middle + TURN * f64::from(k) / f64::from(STEPS)), x(k))))
        .chain(std::iter::once((Umm(TWISTED_LENGTH), x(STEPS))))
        .collect::<Vec<_>>();
    let frame = std::sync::Arc::new(SweepFrame::interpolated(
        HermiteFrame::new(path, &samples).expect("each piece turns little"),
    ));
    let mut sketch = sketch();
    sketch.polygon(&[p(-1., -1.), p(1., -1.), p(1., 1.), p(-1., 1.)]);
    let region = regions(&wires(&sketch, 0.).expect("a square"))
        .pop()
        .expect("one profile");
    let (part, _) = golf_ops::sweep_framed(
        &region,
        frame,
        [Umm(0.), Umm(TWISTED_LENGTH)],
        &Default::default(),
    )
    .expect("the square's sections are apart");
    part
}

#[test]
fn a_square_carried_by_a_frame_that_turns_fast_meshes_within_the_chord() {
    let part = square_carried_by_a_frame_that_turns_fast();
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let tolerance = Tolerance {
        chord: 0.1,
        ..TOLERANCE
    };
    let owner = part.owners().next().expect("the part has an owner");
    let meshed =
        golf_core::mesh::mesh(&part, owner, &tolerance, UvSource::Pcurve).expect("the part meshes");
    assert_eq!(meshed.whole(), Ok(()));
    assert_eq!(meshed.over_tolerance, Vec::new());
    let deviation = meshed.deviation.expect("the mesh is bounded");
    // A side's pcurve gets its share of the chord over the surface's speed, and its error is
    // multiplied back by the speed, which rounds past the chord.
    assert!(
        !deviation.is_proven()
            && deviation.bound() <= tolerance.chord + golf_spaces::rounding::of(tolerance.chord),
        "{deviation:?}"
    );
    assert_eq!(meshed.mesh.triangles.len(), 996);
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    // The square's centre runs along the path and its sections are square to it, so the volume is
    // its area times the path's length.
    let off = (meshed.mesh.signed_volume() - 4. * TWISTED_LENGTH).abs();
    assert!(
        off <= tolerance.chord * meshed.mesh.area(),
        "the volume is off by {off}"
    );
}

#[test]
fn a_framed_sweep_makes_its_sides_in_the_wires_order_then_its_start_and_end_caps() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    let path = Sinusoid::helix(3., 2., 1.).expect("a regular helix");
    let span = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::Frenet,
        )
        .expect("a helix has a frame"),
    );
    let mut sketch = sketch();
    sketch.polygon(&[p(-0.1, -0.05), p(0.1, -0.05), p(0.1, 0.05), p(-0.1, 0.05)]);
    let region = regions(&wires(&sketch, 0.).expect("a rectangle"))
        .pop()
        .expect("one profile");
    let (part, _) = golf_ops::sweep_framed(
        &region,
        frame.clone(),
        [Umm(0.), Umm(span)],
        &Default::default(),
    )
    .expect("a thin rectangle along a helix");
    let faces = part.faces().map(|(_, f)| f).collect::<Vec<_>>();
    assert_eq!(faces.len(), 6);
    assert!(faces[..4].iter().all(|f| matches!(
        *f.surface_local().as_geometry(),
        golf_core::geometry::Surface::Sweep(_)
    )));
    // The caps are planes across the path at its start and its end.
    for (cap, at) in faces[4..].iter().zip([Umm(0.), Umm(span)]) {
        let origin = frame
            .derivatives::<1>(at)
            .expect("the frame is defined")
            .origin[0];
        assert!(matches!(
            cap.surface_local().geometry.as_ref(),
            golf_core::geometry::Surface::Plane(_)
        ));
        let local = cap.surface_local().isometry.inverse_transform_point(origin);
        assert!(local.z.abs() <= PCURVE_ON_EDGE * span);
    }
    // Each side is the sweep of the wire's curve in order.
    for (side, curve) in faces[..4].iter().zip(&region.outer.curves) {
        let golf_core::geometry::Surface::Sweep(sweep) = side.surface_local().geometry.as_ref()
        else {
            panic!("a side is a sweep");
        };
        assert_eq!(sweep.profile(), &curve.pcurve);
    }
}

#[test]
fn a_gap_a_sketch_join_leaves_in_a_framed_profile_is_in_the_tolerances_beside_it() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    // A power of two, so that its length is exact, and above the base tolerance.
    const GAP: f64 = 1. / 1048576.;
    let mut rectangle = sketch();
    rectangle.segment(p(-0.1, -0.05), p(0.1, -0.05));
    rectangle.segment(p(0.1, -0.05 + GAP), p(0.1, 0.05));
    rectangle.segment(p(0.1, 0.05), p(-0.1, 0.05));
    rectangle.segment(p(-0.1, 0.05), p(-0.1, -0.05));
    let region = regions(&wires(&rectangle, 1e-5).expect("the segments join"))
        .pop()
        .expect("the rectangle bounds a region");
    let path = Sinusoid::helix(3., 2., 1.).expect("a regular helix");
    let span = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::Frenet,
        )
        .expect("a helix has a frame"),
    );
    let (part, _) =
        golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(span)], &Default::default())
            .expect("the sketch joined the gap");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let raised = |tolerances: Vec<f64>| tolerances.into_iter().filter(|&t| t == GAP).count();
    // The corner's vertex at each end, the edge along the corner, the sides either side of it and
    // the two caps.
    assert_eq!(
        raised(part.vertices().map(|(_, v)| v.tolerance()).collect()),
        2
    );
    assert_eq!(
        raised(part.edges().map(|(_, e)| e.tolerance()).collect()),
        1
    );
    assert_eq!(
        raised(part.faces().map(|(_, f)| f.tolerance()).collect()),
        4
    );
}

#[test]
fn a_framed_sweeps_sides_that_stay_in_one_plane_are_planes() {
    use golf_core::geometry::Circle;
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Surface;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    // A quarter of a circle of radius 10 in the XY plane; the frame's x stays along z.
    let arc = Circle::new(10., 5. * PI).expect("an arc");
    let span = arc.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(arc.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            FrameMode::RotationMinimizing,
        )
        .expect("an arc has a frame"),
    );
    let mut sketch = sketch();
    sketch.polygon(&[p(-1., -2.), p(1., -2.), p(1., 2.), p(-1., 2.)]);
    let region = regions(&wires(&sketch, 0.).expect("a rectangle"))
        .pop()
        .expect("one profile");
    let (part, _) =
        golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(span)], &Default::default())
            .expect("a bent bar");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // The profile's sides along its y run across the path in the arc's plane, so they sweep
    // planes at z = ±1; the sides along its x, the frame's z, sweep cylinders; then the caps.
    let kinds = part
        .faces()
        .map(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Plane(_)))
        .collect::<Vec<_>>();
    assert_eq!(kinds, [false, true, false, true, true, true]);
    // The edges along the arc, fitted on the planes, lie on the circles of radius 8 and 12 at
    // z = ±1 where the sweep's sides meet.
    let along = part
        .edges()
        .map(|(key, _)| part.edge(key).expect("the edge exists"))
        .filter(|edge| {
            matches!(
                edge.curve_local(),
                golf_core::geometry::SpaceCurveRef::OnSurface { pcurve, .. }
                    if matches!(pcurve.curve(), golf_core::geometry::Curve::Coordinates(_))
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(along.len(), 4);
    for edge in along {
        let (lo, hi) = edge.range();
        for k in 0..=64 {
            let at = edge
                .curve_local()
                .point(Umm(lo.0 + (hi.0 - lo.0) * k as f64 / 64.));
            let radial = at.x.hypot(at.y) - 10.;
            let off = (radial.abs() - 2.).hypot(at.z.abs() - 1.);
            assert!(off <= PLANAR_SIDE_EDGE, "an edge is {off} off its side");
        }
    }
    let mesh = whole_mesh(&part, &TOLERANCE).expect("the bar meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let mass = part.mass_properties().expect("finite domains");
    assert!(
        (mass.volume - 8. * span).abs() <= INTEGRATED_VOLUME * 8. * span,
        "{}",
        mass.volume
    );
}

#[test]
fn a_framed_sweeps_side_is_a_plane_only_where_an_axis_of_its_frame_stays_the_same() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::Surface;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    // A quarter turn of a helix of radius 10 rising a picometre a turn: its sides are within the
    // tolerance of planes, but no axis of the frame stays the same, so nothing proves they are.
    let helix = Sinusoid::helix(10., 1e-9, 0.25).expect("a regular helix");
    let span = helix.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(helix.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            FrameMode::RotationMinimizing,
        )
        .expect("a helix has a frame"),
    );
    assert_eq!(frame.constant_axis(), None);
    let mut sketch = sketch();
    sketch.polygon(&[p(-1., -2.), p(1., -2.), p(1., 2.), p(-1., 2.)]);
    let region = regions(&wires(&sketch, 0.).expect("a rectangle"))
        .pop()
        .expect("one profile");
    let (part, _) =
        golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(span)], &Default::default())
            .expect("a bent bar");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let kinds = part
        .faces()
        .map(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Plane(_)))
        .collect::<Vec<_>>();
    assert_eq!(kinds, [false, false, false, false, true, true]);
}

#[test]
fn a_cone_with_an_apex_reports_its_dropped_triangles_and_a_cylinder_none() {
    let (r, h) = (2., 3.);
    let (part, _) = cone(r, 0., h).expect("the sizes are valid");
    let (meshed, provenance) = whole_with_provenance(&part, &TOLERANCE).expect("the cone meshes");
    assert!(!provenance.dropped.is_empty());
    for d in &provenance.dropped {
        let [a, b, c] = d.vertices;
        assert_eq!([a == b, b == c, c == a].iter().filter(|e| **e).count(), 1);
        let apex = if a == b || c == a { a } else { b };
        let off = (meshed.mesh.positions[apex as usize] - Point3::new(0., 0., h)).length();
        assert!(
            off <= APEX_ROUNDING,
            "a dropped triangle's point is {off} from the apex"
        );
        let [p, q, s] = d.uvs;
        let area = ((q.x - p.x) * (s.y - p.y) - (q.y - p.y) * (s.x - p.x)).abs() / 2.;
        assert!(area > 0.);
    }
    let (part, _) = cylinder(r, h).expect("the sizes are valid");
    let (_, provenance) = whole_with_provenance(&part, &TOLERANCE).expect("the cylinder meshes");
    assert!(provenance.dropped.is_empty());
}

#[test]
fn a_body_fork_maps_only_the_second_placed_box() -> Result<(), Box<dyn std::error::Error>> {
    let mut pair = cuboid(1., 2., 3.)?.0;
    let mut tool = cuboid(1., 2., 3.)?.0;
    tool.edit(|op| op.move_by(&Isometry3::translation(5., 0., 0.)))?;
    golf_ops::boolean(&mut pair, &tool, golf_ops::BooleanOp::Fuse)?;
    let key = pair.bodies().nth(1).expect("second box").0;
    let (copy, map) = golf_ops::fork_body(&pair, key)?;
    assert_eq!(copy.bodies().count(), 1);
    assert_eq!(copy.faces().count(), 6);
    assert_eq!(copy.edges().count(), 12);
    assert_eq!(copy.vertices().count(), 8);
    assert_eq!(copy.surfaces().count(), 6);
    for (body, data) in pair.bodies() {
        assert_eq!(map.body(body)?.is_some(), body == key);
        for face in pair.shell(data.bounding)?.face_keys() {
            assert_eq!(map.face(face)?.is_some(), body == key);
        }
    }
    Ok(())
}

/// A unit cube's shell as a sheet, moved to `x`.
fn cube_sheet(x: f64) -> Part {
    let mut part = cuboid(1., 1., 1.).expect("the cube is valid").0;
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

/// A unit cube with the sheet of [`cube_sheet`] beside it.
fn cube_and_sheet() -> Part {
    let mut part = cuboid(1., 1., 1.).expect("the cube is valid").0;
    let sheet = cube_sheet(3.);
    part.edit(|op| golf_ops::apply_gather(op, &[&sheet]))
        .expect("the sheet is gathered");
    part
}

fn kinds(part: &Part) -> (usize, usize, usize) {
    (
        part.bodies().count(),
        part.sheets().count(),
        part.wireframes().count(),
    )
}

#[test]
fn gathering_and_scaling_keep_a_sheet_a_sheet() -> Result<(), Box<dyn std::error::Error>> {
    let part = cube_and_sheet();
    assert_eq!(kinds(&part), (1, 1, 0));
    assert_eq!(part.validate(), []);
    let (scaled, _) = golf_ops::scaled(&part, 2.)?;
    assert_eq!(kinds(&scaled), (1, 1, 0));
    let bounds = scaled.bounds()?.expect("the part has a box");
    assert_eq!(bounds.max.x, 8.);
    Ok(())
}

#[test]
fn heal_keeps_each_kind_and_offset_rounds_a_sheets_creases()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = cube_and_sheet();
    golf_ops::heal(&mut part)?;
    assert_eq!(kinds(&part), (1, 1, 0));
    golf_ops::offset(&mut part, 0.25)?;
    assert_eq!(kinds(&part), (1, 1, 0));
    assert_eq!(part.validate(), []);
    // The closed sheet's 6 faces moved out, with its 12 creases and 8 corners rounded.
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let shell = part.owner_shells(sheet.into())?[0];
    assert_eq!(part.shell(shell)?.face_keys().count(), 6 + 12 + 8);
    Ok(())
}

#[test]
fn offset_moves_a_solid_and_a_smooth_sheet_each_as_its_own_kind()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = cuboid(1., 1., 1.)?.0;
    let plane = golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::new(Isometry3::translation(3., 0., 0.))?,
    );
    let (square, _) = golf_ops::face_on_domain(
        plane,
        true,
        [0., 0., 1., 1.],
        golf_core::part::BASE_TOLERANCE,
    )?;
    part.edit(|op| golf_ops::apply_gather(op, &[&square]))?;
    golf_ops::offset(&mut part, 0.25)?;
    assert_eq!(kinds(&part), (1, 1, 0));
    assert_eq!(part.validate(), []);
    // The square, at z = 0 facing up, moves to z = 0.25.
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let shell = part.owner_shells(sheet.into())?[0];
    let face = part.shell(shell)?.face_keys().next().expect("a face");
    let z = part
        .face_record(face)?
        .surface_local()
        .isometry
        .translation()
        .z;
    assert_eq!(z, 0.25);
    Ok(())
}

#[test]
fn a_solid_operation_refuses_a_sheets_edge_and_keeps_the_sheet_when_given_a_solids()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = cube_and_sheet();
    let shell_edge = |part: &Part, owner: golf_core::part::Owner| {
        let shell = part.owner_shells(owner).expect("the owner's shells")[0];
        part.shell(shell)
            .expect("the shell")
            .edge_keys()
            .next()
            .expect("an edge")
    };
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let (body, _) = part.bodies().next().expect("the body");
    let on_sheet = shell_edge(&part, sheet.into());
    // A fillet by Boolean tools needs a solid to cut.
    assert_eq!(
        golf_ops::fillet_cut(&mut part, &[on_sheet], 0.1),
        Err(golf_ops::OpError::Unsupported(
            "a solid operation on a sheet or wireframe"
        ))
    );
    let on_body = shell_edge(&part, body.into());
    let record = golf_ops::fillet(&mut part, &[on_body], 0.1)?;
    assert_eq!(kinds(&part), (1, 1, 0));
    assert_eq!(record.revisions.sheet(sheet)?, Some(sheet));
    let mut alone = cube_sheet(0.);
    let (sheet, _) = alone.sheets().next().expect("the sheet");
    let edge = shell_edge(&alone, sheet.into());
    assert_eq!(
        golf_ops::fillet_cut(&mut alone, &[edge], 0.1),
        Err(golf_ops::OpError::Unsupported(
            "a solid operation on a sheet or wireframe"
        ))
    );
    Ok(())
}

#[test]
fn into_sheet_turns_each_shell_of_a_body_into_a_sheet_in_place()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = cuboid(4., 4., 4.)?.0;
    let mut cavity = cuboid(1., 1., 1.)?.0;
    cavity.edit(|op| op.move_by(&Isometry3::translation(0.5, 0.5, 0.5)))?;
    golf_ops::boolean(&mut part, &cavity, golf_ops::BooleanOp::Cut)?;
    part.edit(|op| op.move_by(&Isometry3::translation(10., 0., 0.)))?;
    let (body, record) = part.bodies().next().expect("the hollow box");
    assert_eq!(record.voids.len(), 1);
    let bounds = part.bounds()?;
    let (sheets, record) = golf_ops::into_sheet(&mut part, body)?;
    assert_eq!(kinds(&part), (0, 2, 0));
    assert_eq!(part.validate(), []);
    assert_eq!(part.bounds()?, bounds);
    let faces = sheets
        .iter()
        .map(|&sheet| {
            let shell = part.sheet(sheet).expect("a made sheet").shell;
            part.shell(shell).expect("its shell").face_keys().count()
        })
        .collect::<Vec<_>>();
    assert_eq!(faces, [6, 6]);
    for sheet in sheets {
        assert!(record.made.contains(&golf_core::part::Entity::Sheet(sheet)));
    }
    assert_eq!(record.revisions.body(body)?, None);
    Ok(())
}

#[test]
fn sheets_from_faces_keep_each_set_of_faces_that_join_as_a_sheet()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = cuboid(2., 2., 2.)?.0;
    part.edit(|op| op.move_by(&Isometry3::translation(10., 0., 0.)))?;
    let faces = part.faces().map(|(face, _)| face).collect::<Vec<_>>();
    let opposite = faces[1..]
        .iter()
        .copied()
        .find(|&face| {
            part.joined_faces(&[faces[0], face])
                .is_ok_and(|sets| sets.len() == 2)
        })
        .expect("a box's face has an opposite face");
    let from = |chosen: &[golf_core::part::FaceKey]| {
        let mut copy = part.fork()?.0;
        let (sheets, _) = copy.edit(|op| golf_ops::apply_sheets_from_faces(op, chosen))?;
        let counts = sheets
            .iter()
            .map(|&sheet| {
                let shell = copy.sheet(sheet).expect("a made sheet").shell;
                copy.shell(shell).expect("its shell").face_keys().count()
            })
            .collect::<Vec<_>>();
        Ok::<_, golf_ops::OpError>((copy, counts))
    };
    let (apart, counts) = from(&[faces[0], opposite, faces[0]])?;
    assert_eq!((kinds(&apart), counts), ((0, 2, 0), vec![1, 1]));
    assert_eq!(apart.validate(), []);
    let (open, counts) = from(&faces[..5])?;
    assert_eq!((kinds(&open), counts), ((0, 1, 0), vec![5]));
    assert_eq!(open.validate(), []);
    assert_eq!(open.bounds()?, part.bounds()?);
    assert_eq!((kinds(&part), part.faces().count()), ((1, 0, 0), 6));
    assert_eq!(
        part.fork()?
            .0
            .edit(|op| golf_ops::apply_sheets_from_faces(op, &[]))
            .map(|_| ()),
        Err(golf_ops::OpError::Invalid("no faces given"))
    );
    Ok(())
}

#[test]
fn sheets_from_faces_of_two_owners_are_in_first_face_order_with_each_owner_s_placement_and_colour()
-> Result<(), Box<dyn std::error::Error>> {
    use golf_core::part::Owner;
    const RED: golf_core::part::Colour = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let mut part = cuboid(2., 2., 2.)?.0;
    let mut tool = cuboid(1., 1., 1.)?.0;
    tool.edit(|op| op.move_by(&Isometry3::translation(10., 0., 0.)))?;
    golf_ops::boolean(&mut part, &tool, golf_ops::BooleanOp::Fuse)?;
    let second = |part: &Part| part.bodies().nth(1).map(|(key, _)| Owner::Body(key));
    let owner = second(&part).expect("the fused part's second body");
    part.edit(|op| {
        let mut batch = op.batch()?;
        let reference = batch.owner(owner)?;
        batch.set_owner_colour(reference, Some(RED))?;
        batch.materialize()
    })?;
    let owner = second(&part).expect("the coloured body");
    part.edit(|op| op.move_owner_by(owner, &Isometry3::translation(0., 5., 0.)))?;
    let owners = part
        .bodies()
        .map(|(key, _)| Owner::Body(key))
        .collect::<Vec<_>>();
    assert_eq!(owners.len(), 2);
    let faces_of =
        |owner: Owner| -> Result<Vec<golf_core::part::FaceKey>, golf_core::part::OperationError> {
            part.owner_shells(owner)?
                .into_iter()
                .map(|shell| Ok(part.shell(shell)?.face_keys().collect::<Vec<_>>()))
                .collect::<Result<Vec<_>, _>>()
                .map(|faces| faces.concat())
        };
    let (first, second) = (faces_of(owners[0])?, faces_of(owners[1])?);
    let opposite = first[1..]
        .iter()
        .copied()
        .find(|&face| {
            part.joined_faces(&[first[0], face])
                .is_ok_and(|sets| sets.len() == 2)
        })
        .expect("a box's face has an opposite face");
    let chosen = [first[0], second[0], opposite];
    let mut copy = part.fork()?.0;
    let (sheets, _) = copy.edit(|op| golf_ops::apply_sheets_from_faces(op, &chosen))?;
    let found = sheets
        .iter()
        .map(|&sheet| {
            let owner = Owner::Sheet(sheet);
            let shell = copy.sheet(sheet)?.shell;
            Ok((
                copy.shell(shell)?.face_keys().collect::<Vec<_>>(),
                copy.owner_placement(owner)?,
                copy.owner_colour(owner)?,
            ))
        })
        .collect::<Result<Vec<_>, golf_core::part::OperationError>>()?;
    let expected = [(0, owners[0]), (1, owners[1]), (2, owners[0])]
        .map(|(i, owner)| {
            Ok((
                vec![chosen[i]],
                part.owner_placement(owner)?,
                part.owner_colour(owner)?,
            ))
        })
        .into_iter()
        .collect::<Result<Vec<_>, golf_core::part::OperationError>>()?;
    assert_eq!(found, expected);
    assert_ne!(expected[0].1, expected[1].1);
    assert_eq!((expected[0].2, expected[1].2), (None, Some(RED)));
    Ok(())
}

#[test]
fn removing_faces_or_healing_never_leaves_a_closed_body_open()
-> Result<(), Box<dyn std::error::Error>> {
    let cube = || cuboid(1., 1., 1.).map(|(part, _)| part);
    let mut one = cube()?;
    let face = one.faces().next().expect("a side").0;
    let mut all = cube()?;
    let faces = all.faces().map(|(face, _)| face).collect::<Vec<_>>();
    let mut healed = cube()?;
    let one_err = golf_ops::remove_faces(&mut one, &[face]).map(|_| ());
    assert!(
        matches!(
            one_err,
            Err(golf_ops::OpError::RemoveFailed {
                reason: golf_ops::RemoveReason::DoesNotClose,
                ..
            })
        ),
        "expected DoesNotClose, got {one_err:?}"
    );
    let results = [
        golf_ops::remove_faces(&mut all, &faces).map(|_| ()),
        golf_ops::heal(&mut healed).map(|_| ()),
    ];
    assert_eq!(results, [Err(golf_ops::OpError::EmptyResult), Ok(())]);
    assert_eq!(kinds(&healed), (1, 0, 0));
    Ok(())
}
