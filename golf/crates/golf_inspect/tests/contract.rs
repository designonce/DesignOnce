/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The inspection contract in CONTRACT.md.

use golf_core::part::Level;
use golf_inspect::*;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::real;

const DISTANCE_ROUNDING: f64 = 1e-8;
const INTEGRAL_ROUNDING: f64 = 1e-8;
const ANGULAR_ROUNDING: f64 = 1e-12;

fn selection(id: usize, occurrence: Option<usize>, target: Target) -> Selection {
    Selection {
        id,
        occurrence,
        target,
    }
}

#[test]
fn shared_part_occurrences_use_their_placements_and_return_local_witnesses() {
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let occurrences = [
        Occurrence {
            id: 10,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: true,
        },
        Occurrence {
            id: 20,
            part: &part,
            placement: Isometry3::translation(10., 0., 0.),
            trusted_solid: true,
        },
    ];
    let selections = [
        selection(1, Some(10), Target::Part),
        selection(2, Some(20), Target::Part),
    ];
    let options = Options {
        properties: false,
        ..Options::default()
    };
    let report = inspect(&occurrences, &selections, &options).expect("request is valid");
    let m = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("minimum exists");
    assert_eq!(m.unit(), "mm");
    assert!(
        (m.value.expect("minimum has value") - 9.).abs() <= DISTANCE_ROUNDING,
        "{m:?}"
    );
    for (w, o) in m.witnesses.iter().zip(occurrences) {
        assert!((o.placement * w.local - w.point).length() <= DISTANCE_ROUNDING);
    }
    assert!(
        part.faces()
            .all(|(f, _)| !part.holds(Level::EdgePoints, f) && !part.holds(Level::FaceMesh, f))
    );
}

#[test]
fn rotated_instances_measure_in_a_common_frame() {
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let vertex = part.vertices().next().expect("cube has a vertex").0;
    let global = Isometry3::from_parts(
        Point3::new(50., -30., 20.),
        Rotation3::from_rotation_z(core::f64::consts::FRAC_PI_2),
    );
    let occurrences = [
        Occurrence {
            id: 0,
            part: &part,
            placement: global,
            trusted_solid: false,
        },
        Occurrence {
            id: 1,
            part: &part,
            placement: global * Isometry3::translation(3., 4., 0.),
            trusted_solid: false,
        },
    ];
    let targets = [
        selection(0, Some(0), Target::Vertex(vertex)),
        selection(1, Some(1), Target::Vertex(vertex)),
    ];
    let r = inspect(&occurrences, &targets, &Options::default()).expect("request valid");
    let m = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("distance exists");
    assert!((m.value.expect("distance has value") - 5.).abs() <= DISTANCE_ROUNDING);
}

#[test]
fn a_failed_selection_does_not_create_an_implicit_pair() {
    let selections = [
        selection(0, None, Target::Point(Point3::ZERO)),
        selection(1, None, Target::Point(Vector3::X)),
        selection(2, Some(99), Target::Part),
    ];
    let r = inspect(&[], &selections, &Options::default()).expect("partial reports are valid");
    assert_eq!(r.items.len(), 3);
    assert_eq!(r.pairs.len(), 0);
    assert_eq!(
        r.diagnostics.iter().map(|d| d.kind).collect::<Vec<_>>(),
        vec![DiagnosticKind::MissingOccurrence]
    );
}

#[test]
fn area_totals_deduplicate_a_selected_part_face() {
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let face = part.faces().next().expect("cube has faces").0;
    let occurrences = [Occurrence {
        id: 0,
        part: &part,
        placement: Isometry3::IDENTITY,
        trusted_solid: true,
    }];
    let selections = [
        selection(0, Some(0), Target::Part),
        selection(1, Some(0), Target::Face(face)),
    ];
    let r = inspect(
        &occurrences,
        &selections,
        &Options {
            pairs: Some(Vec::new()),
            ..Options::default()
        },
    )
    .expect("request valid");
    let area = r
        .totals
        .iter()
        .find(|m| m.field == Field::Area)
        .expect("area total exists");
    assert!((area.value.expect("area value") - 6.).abs() <= INTEGRAL_ROUNDING);
    assert_eq!(area.unit(), "mm²");
    let volume = r.items[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::Volume)
        .expect("trusted cube has a volume");
    assert_eq!(volume.unit(), "mm³");
    assert_eq!(r.integrations, 6);
}

#[test]
fn an_owned_open_sheet_has_zero_signed_volume() {
    // Three outward sides of a tetrahedron leave its base open.
    let facets = golf_facets::FacetBody::new(
        vec![Point3::ZERO, Point3::X, Point3::Y, Point3::Z],
        vec![[0, 1, 3], [1, 2, 3], [2, 0, 3]],
    )
    .expect("connected open sheet");
    let part = golf_core::part::from_facets(&facets, 0.).expect("open shell body");
    assert_eq!(part.sheets().count(), 1);
    let r = inspect(
        &[Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        }],
        &[selection(0, Some(0), Target::Part)],
        &Options::default(),
    )
    .expect("sheet inspection");
    let signed = r.items[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::SignedVolume)
        .expect("unchecked volume");
    assert_eq!((signed.status, signed.value), (Status::Unchecked, Some(0.)));
}

#[test]
fn untrusted_volume_is_an_unchecked_integral() {
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let occurrences = [Occurrence {
        id: 0,
        part: &part,
        placement: Isometry3::IDENTITY,
        trusted_solid: false,
    }];
    let r = inspect(
        &occurrences,
        &[selection(0, Some(0), Target::Part)],
        &Options::default(),
    )
    .expect("request valid");
    let integral = r.items[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::SignedVolume)
        .expect("unchecked integral exists");
    assert_eq!(integral.status, Status::Unchecked);
    assert_eq!(integral.unit(), "mm³");
    assert_eq!(
        r.items[0]
            .measurements
            .iter()
            .find(|m| m.field == Field::Volume),
        None
    );
}

#[test]
fn infinite_datums_have_no_finite_maximum_and_work_is_request_wide() {
    let axis = golf_core::geometry::Axis::new(Point3::ZERO, Vector3::Z).expect("nonzero axis");
    let selections = [
        selection(0, None, Target::Axis(axis)),
        selection(1, None, Target::Point(Point3::new(3., 4., 7.))),
    ];
    let r = inspect(
        &[],
        &selections,
        &Options {
            maximum: true,
            ..Options::default()
        },
    )
    .expect("request valid");
    let maximum = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MaximumDistance)
        .expect("maximum field exists");
    assert_eq!((maximum.value, maximum.status), (None, Status::Unbounded));
    let r = inspect(
        &[],
        &selections,
        &Options {
            search_limit: 0,
            ..Options::default()
        },
    )
    .expect("request valid");
    assert_eq!(r.search_used, 0);
    assert_eq!(r.pairs[0].measurements[0].status, Status::WorkLimit);
    assert!(
        r.diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::SearchLimit && d.selection.is_none()),
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn retired_keys_have_no_properties_and_no_accidental_zero_length_total() {
    const RAISED_TOLERANCE: f64 = 1e-3;
    let (mut part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let edge = part.edges().next().expect("cube has edges").0;

    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let edge = batch.edge(edge)?;
        batch.raise_edge_tolerance(edge, RAISED_TOLERANCE, golf_core::part::Reason::Gap)?;
        batch.materialize()?;
        Ok::<_, golf_core::part::OperationError>(())
    })
    .expect("the new edge accepts");
    let targets = [Selection {
        id: 0,
        occurrence: Some(0),
        target: Target::Edge(edge),
    }];
    let r = inspect(
        &[Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        }],
        &targets,
        &Options::default(),
    )
    .expect("stale selections produce partial reports");
    assert_eq!(r.items[0].kind, None);
    assert_eq!(r.items[0].measurements, Vec::new());
    let total = r
        .totals
        .iter()
        .find(|m| m.field == Field::Length)
        .expect("incomplete total records missing contributor");
    assert_eq!(total.status, Status::Incomplete);
    assert_eq!(r.diagnostics[0].kind, DiagnosticKind::MissingEntity);
}

#[test]
fn a_face_s_properties_come_from_the_domain_its_part_keeps() {
    let (part, _) = golf_ops::cylinder(2., 3.).expect("cylinder builds");
    let wall = part
        .faces()
        .find(|(_, r)| {
            matches!(
                r.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
        })
        .expect("cylinder has wall")
        .0;
    let targets = [selection(0, Some(0), Target::Face(wall))];
    let occurrences = [Occurrence {
        id: 0,
        part: &part,
        placement: Isometry3::IDENTITY,
        trusted_solid: false,
    }];
    let options = Options {
        integrals: false,
        ..Options::default()
    };
    let r = inspect(&occurrences, &targets, &options).expect("the wall is inspected");
    assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
    assert_eq!(
        r.items[0]
            .measurements
            .iter()
            .find(|m| m.field == Field::Diameter)
            .expect("the wall has a diameter")
            .value,
        Some(4.)
    );
}

#[test]
fn part_selection_is_boundary_distance_even_for_nested_solids() {
    let (outer, _) = golf_ops::cuboid(10., 10., 10.).expect("outer cube builds");
    let (inner, _) = golf_ops::cuboid(2., 2., 2.).expect("inner cube builds");
    let occurrences = [
        Occurrence {
            id: 0,
            part: &outer,
            placement: Isometry3::IDENTITY,
            trusted_solid: true,
        },
        Occurrence {
            id: 1,
            part: &inner,
            placement: Isometry3::translation(4., 4., 4.),
            trusted_solid: true,
        },
    ];
    let r = inspect(
        &occurrences,
        &[
            selection(0, Some(0), Target::Part),
            selection(1, Some(1), Target::Part),
        ],
        &Options {
            properties: false,
            ..Options::default()
        },
    )
    .expect("nested boundary query is valid");
    let d = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("minimum exists");
    assert!(
        (d.value.expect("minimum value") - 4.).abs() <= DISTANCE_ROUNDING,
        "{d:?}"
    );
}

#[test]
fn small_gaps_are_not_rounded_away_by_the_model_size() {
    const GAP: f64 = 0.002;
    let (part, _) = golf_ops::cuboid(1000., 1., 1.).expect("large box builds");
    let occurrences = [
        Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        },
        Occurrence {
            id: 1,
            part: &part,
            placement: Isometry3::translation(1000. + GAP, 0., 0.),
            trusted_solid: false,
        },
    ];
    let r = inspect(
        &occurrences,
        &[
            selection(0, Some(0), Target::Part),
            selection(1, Some(1), Target::Part),
        ],
        &Options {
            properties: false,
            ..Options::default()
        },
    )
    .expect("request valid");
    let d = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("minimum exists");
    assert!(
        (d.value.expect("gap value") - GAP).abs() <= DISTANCE_ROUNDING,
        "{d:?}"
    );
}

#[test]
fn a_sphere_maximum_can_lie_inside_the_trim() {
    let (part, _) = golf_ops::sphere(2.).expect("sphere builds");
    let targets = [
        selection(0, Some(0), Target::Part),
        selection(1, None, Target::Point(Point3::new(3., 0., 0.))),
    ];
    let r = inspect(
        &[Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        }],
        &targets,
        &Options {
            properties: false,
            maximum: true,
            ..Options::default()
        },
    )
    .expect("request valid");
    let maximum = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MaximumDistance)
        .expect("maximum exists");
    assert!(
        (maximum.value.expect("maximum value") - 5.).abs() <= DISTANCE_ROUNDING,
        "{maximum:?}"
    );
}

#[test]
fn picked_surface_normals_report_a_local_angle_between_occurrences() {
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let face = part
        .faces()
        .find(|(_, rec)| {
            (rec.surface_local().isometry.rotation() * Vector3::Z)
                .dot(Vector3::Z)
                .abs()
                == 1.
        })
        .expect("cube has a horizontal face")
        .0;
    let selections = [
        selection(
            0,
            Some(0),
            Target::FacePoint {
                face,
                uv: golf_core::geometry::UVmm::new(0.5, 0.5),
            },
        ),
        selection(
            1,
            Some(1),
            Target::FacePoint {
                face,
                uv: golf_core::geometry::UVmm::new(0.5, 0.5),
            },
        ),
    ];
    let occurrences = [
        Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        },
        Occurrence {
            id: 1,
            part: &part,
            placement: Isometry3::from_rotation(Rotation3::from_rotation_x(
                core::f64::consts::FRAC_PI_2,
            )),
            trusted_solid: false,
        },
    ];
    let r = inspect(
        &occurrences,
        &selections,
        &Options {
            integrals: false,
            ..Options::default()
        },
    )
    .expect("picked points valid");
    let angle = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::Angle)
        .expect("picked normals define a local angle");
    assert!((angle.value.expect("angle value") - 90.).abs() <= ANGULAR_ROUNDING);
    assert_eq!(angle.unit(), "°");
    let minimum = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("point distance exists");
    assert!(
        minimum
            .witnesses
            .iter()
            .all(|w| matches!(w.parameter, Parameter::Surface(_)))
    );
}

#[test]
fn periodic_picked_points_are_returned_in_the_faces_parameter_window() {
    let (part, _) = golf_ops::cylinder(2., 3.).expect("cylinder builds");
    let wall = part
        .faces()
        .find(|(_, r)| {
            matches!(
                r.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
        })
        .expect("wall exists")
        .0;
    let (uv, point) = part
        .face(wall)
        .expect("wall exists")
        .point_inside_local()
        .expect("wall has interior");
    let shifted = uv + golf_spaces::Vector2::new(core::f64::consts::TAU * 2., 0.);
    let occurrence = [Occurrence {
        id: 0,
        part: &part,
        placement: Isometry3::IDENTITY,
        trusted_solid: false,
    }];
    let selections = [
        selection(
            0,
            Some(0),
            Target::FacePoint {
                face: wall,
                uv: shifted,
            },
        ),
        selection(1, None, Target::Point(point)),
    ];
    let r = inspect(
        &occurrence,
        &selections,
        &Options {
            integrals: false,
            ..Options::default()
        },
    )
    .expect("periodic parameters are valid");
    assert_eq!(r.diagnostics, Vec::new());
    let m = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("distance exists");
    assert!(m.value.expect("distance value").abs() <= DISTANCE_ROUNDING);
    let Parameter::Surface(returned) = m.witnesses[0].parameter else {
        panic!("picked face point has UV")
    };
    assert!((returned.0 - uv.0).length() <= DISTANCE_ROUNDING);
}

#[test]
fn volume_agreement_checks_full_aggregate_error_after_cancellation() {
    let (cylinder, _) = golf_ops::cylinder(2., 0.0001).expect("thin cylinder builds");
    let mut part = cylinder;
    part.edit(|op| {
        op.move_by(&Isometry3::translation(0., 0., 1000.))?;
        op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
    })
    .expect("the movement is rigid");
    let raw = part.mass_properties().expect("thin cylinder integrates");
    part.edit(|op| {
        let mut batch = op.batch()?;
        let point = batch.add_vertex(Point3::splat(1e6), golf_core::part::BASE_TOLERANCE)?;
        let shell = batch.add_shell_contents(golf_core::part::ShellInput::Point(point))?;
        batch.add_wireframe(shell, None)?;
        batch.materialize()?;
        Ok::<_, golf_core::part::OperationError>(())
    })
    .expect("the distant point owns a separate shell");
    assert_eq!(part.mass_properties().expect("the cylinder measures"), raw);
    assert!(
        raw.converged,
        "fixture's boundary rules agree despite cancellation"
    );
    let options = Options {
        significant_figures: 15,
        volume_increment: 1e-30,
        pairs: Some(Vec::new()),
        ..Options::default()
    };
    assert!(
        raw.volume_error > options.target(raw.volume, options.volume_increment),
        "fixture's complete estimated error exceeds the display target"
    );
    let occurrences = [
        Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: true,
        },
        Occurrence {
            id: 1,
            part: &part,
            placement: Isometry3::translation(10., 0., 0.),
            trusted_solid: true,
        },
    ];
    let report = inspect(
        &occurrences,
        &[
            selection(0, Some(0), Target::Part),
            selection(1, Some(1), Target::Part),
        ],
        &options,
    )
    .expect("request is valid");
    let volume = report.items[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::Volume)
        .expect("trusted volume exists");
    assert_eq!(volume.status, Status::Estimated);
    assert_eq!(volume.estimated_error, Some(raw.volume_error));
    let total = report
        .totals
        .iter()
        .find(|m| m.field == Field::Volume)
        .expect("aggregate volume exists");
    assert_eq!(total.status, Status::Estimated);
    assert_eq!(total.estimated_error, Some(2. * raw.volume_error));
    assert_eq!(report.integrations, part.faces().count());
}

#[test]
fn an_empty_native_face_has_no_unbounded_distance_to_an_axis() {
    let facets =
        golf_facets::FacetBody::new(Vec::new(), Vec::new()).expect("empty facets are valid");
    let surface = std::sync::Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Mesh(golf_core::geometry::MeshPatch::new(facets).into()),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation =
        golf_core::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let face = batch
        .add_placed_face(&surface, true, Vec::new(), golf_core::part::BASE_TOLERANCE)
        .expect("native face can have no triangles");
    let shell = batch.add_shell(vec![face]).expect("mesh shell");
    batch.add_body(shell, Vec::new(), None).expect("mesh body");
    let face = batch
        .materialize()
        .expect("the empty face has valid structure")
        .face(face)
        .expect("the face was installed");
    let (part, _) = operation.commit().expect("the empty face accepts");
    let axis = golf_core::geometry::Axis::new(Point3::ZERO, Vector3::Z).expect("nonzero axis");
    let selections = [
        selection(0, Some(0), Target::Face(face)),
        selection(1, None, Target::Axis(axis)),
    ];
    let report = inspect(
        &[Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        }],
        &selections,
        &Options {
            properties: false,
            maximum: true,
            ..Options::default()
        },
    )
    .expect("request is valid");
    let maximum = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MaximumDistance)
        .expect("maximum outcome exists");
    assert_eq!(maximum.status, Status::Unavailable);
    assert_eq!(maximum.value, None);
    assert_eq!(report.diagnostics[0].kind, DiagnosticKind::Empty);
}

#[test]
fn a_large_common_placement_preserves_point_distances_and_local_witnesses() {
    const LOCAL_ROUNDING: f64 = 1e-12;
    let (part, _) = golf_ops::cuboid(0.01, 0.01, 0.01).expect("small cube builds");
    let (edge, rec) = part.edges().next().expect("cube has edges");
    let vertices = rec.ends();
    let (from, to) = rec.range();
    let parameters = [0.25, 0.75].map(|t| golf_core::geometry::Umm(from.0 + (to.0 - from.0) * t));
    let face = part.faces().next().expect("cube has faces").0;
    let uv = [
        golf_core::geometry::UVmm::new(0.005, 0.005),
        golf_core::geometry::UVmm::new(0.006, 0.005),
    ];
    let axis = golf_core::geometry::Axis::Z;
    let cases = [
        (
            [
                Target::Point(Point3::ZERO),
                Target::Point(Vector3::X * 0.01),
            ],
            0.01,
        ),
        (vertices.map(Target::Vertex), 0.01),
        (parameters.map(|u| Target::EdgePoint { edge, u }), 0.005),
        (uv.map(|uv| Target::FacePoint { face, uv }), 0.001),
        ([Target::Point(Vector3::X * 0.01), Target::Axis(axis)], 0.01),
        (
            [
                Target::Point(Vector3::Z * 0.01),
                Target::Plane {
                    origin: Point3::ZERO,
                    normal: Vector3::Z,
                },
            ],
            0.01,
        ),
    ];
    let options = Options {
        properties: false,
        maximum: true,
        ..Options::default()
    };
    for (targets, expected) in cases {
        let selections = targets
            .iter()
            .enumerate()
            .map(|(id, target)| selection(id, Some(0), target.clone()))
            .collect::<Vec<_>>();
        let baseline = inspect(
            &[Occurrence {
                id: 0,
                part: &part,
                placement: Isometry3::IDENTITY,
                trusted_solid: false,
            }],
            &selections,
            &options,
        )
        .expect("local request is valid");
        for placement in [
            Isometry3::translation(1e15, 1e15, 1e15),
            Isometry3::from_parts(
                Point3::splat(1e15),
                Rotation3::from_rotation_z(core::f64::consts::FRAC_PI_4),
            ),
        ] {
            let placed = inspect(
                &[Occurrence {
                    id: 0,
                    part: &part,
                    placement,
                    trusted_solid: false,
                }],
                &selections,
                &options,
            )
            .expect("placed request is valid");
            for field in [Field::MinimumDistance, Field::MaximumDistance] {
                let local = baseline.pairs[0]
                    .measurements
                    .iter()
                    .find(|m| m.field == field)
                    .expect("distance outcome exists");
                let shifted = placed.pairs[0]
                    .measurements
                    .iter()
                    .find(|m| m.field == field)
                    .expect("distance outcome exists");
                assert_eq!(shifted.status, local.status);
                if let Some(value) = shifted.value {
                    assert!(
                        (value - expected).abs() <= LOCAL_ROUNDING,
                        "{targets:?}: {shifted:?}"
                    );
                    assert_eq!(
                        shifted
                            .witnesses
                            .iter()
                            .map(|w| w.local)
                            .collect::<Vec<_>>(),
                        local.witnesses.iter().map(|w| w.local).collect::<Vec<_>>()
                    );
                }
            }
            let expected_delta = placement.rotation
                * (baseline.pairs[0]
                    .measurements
                    .iter()
                    .find(|m| m.field == Field::MinimumDistance)
                    .expect("local minimum exists")
                    .witnesses[1]
                    .local
                    - baseline.pairs[0]
                        .measurements
                        .iter()
                        .find(|m| m.field == Field::MinimumDistance)
                        .expect("local minimum exists")
                        .witnesses[0]
                        .local);
            let delta = [Field::DeltaX, Field::DeltaY, Field::DeltaZ].map(|field| {
                placed.pairs[0]
                    .measurements
                    .iter()
                    .find(|m| m.field == field)
                    .expect("delta exists")
                    .value
                    .expect("delta is finite")
            });
            assert!((Vector3::from_array(delta) - expected_delta).length() <= LOCAL_ROUNDING);
        }
    }
}

#[test]
fn near_parallel_plane_reference_gaps_are_symmetric_and_match_their_witnesses() {
    const GAP_ROUNDING: f64 = 1e-12;
    for (height, tilt, expected) in [
        (0., 0., 0.),
        (2., 0., 2.),
        (0., 1e-7, 0.05),
        (2., 1e-7, 2.05),
    ] {
        for sign in [1., -1.] {
            let selections = [
                selection(
                    0,
                    None,
                    Target::Plane {
                        origin: Point3::ZERO,
                        normal: Vector3::Z,
                    },
                ),
                selection(
                    1,
                    None,
                    Target::Plane {
                        origin: Point3::new(1e6, 0., height),
                        normal: Vector3::new(tilt, 0., 1.) * sign,
                    },
                ),
            ];
            let options = Options {
                properties: false,
                ..Options::default()
            };
            let forward = inspect(&[], &selections, &options).expect("plane request valid");
            let reverse = inspect(
                &[],
                &[selections[1].clone(), selections[0].clone()],
                &options,
            )
            .expect("reversed request valid");
            let gap = forward.pairs[0]
                .measurements
                .iter()
                .find(|m| m.field == Field::PlaneSeparation)
                .expect("near-parallel planes have a reference gap");
            let reversed = reverse.pairs[0]
                .measurements
                .iter()
                .find(|m| m.field == Field::PlaneSeparation)
                .expect("reversed planes have a reference gap");
            assert!(
                (gap.value.expect("reference gap value") - expected).abs() <= GAP_ROUNDING,
                "{gap:?}"
            );
            assert_eq!(
                gap.value,
                Some(gap.witnesses[0].point.distance(gap.witnesses[1].point))
            );
            assert_eq!(reversed.value, gap.value);
            assert_eq!(
                reversed.witnesses,
                vec![gap.witnesses[1].clone(), gap.witnesses[0].clone()]
            );
            assert!(gap.witnesses[0].point.z.abs() <= GAP_ROUNDING);
            let normal = Vector3::new(tilt, 0., 1.).normalize();
            assert!(
                (gap.witnesses[1].point - Point3::new(1e6, 0., height))
                    .dot(normal)
                    .abs()
                    <= GAP_ROUNDING
            );
        }
    }
}

#[test]
fn different_occurrence_frames_keep_local_points_under_a_large_translation() {
    const LOCAL_ROUNDING: f64 = 1e-12;
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("cube builds");
    let point = Vector3::X * 0.01;
    let selections = [
        selection(0, Some(0), Target::Point(point)),
        selection(1, Some(1), Target::Point(point)),
    ];
    let options = Options {
        properties: false,
        maximum: true,
        ..Options::default()
    };
    let run = |offset, rotation| {
        inspect(
            &[
                Occurrence {
                    id: 0,
                    part: &part,
                    placement: Isometry3::from_parts(offset, rotation),
                    trusted_solid: false,
                },
                Occurrence {
                    id: 1,
                    part: &part,
                    placement: Isometry3::from_parts(
                        offset,
                        rotation * Rotation3::from_rotation_z(core::f64::consts::FRAC_PI_2),
                    ),
                    trusted_solid: false,
                },
            ],
            &selections,
            &options,
        )
        .expect("placed points are valid")
    };
    let local = run(Point3::ZERO, Rotation3::IDENTITY);
    for rotation in [
        Rotation3::IDENTITY,
        Rotation3::from_rotation_z(core::f64::consts::FRAC_PI_4),
    ] {
        let shifted = run(Point3::splat(1e15), rotation);
        for field in [
            Field::MinimumDistance,
            Field::MaximumDistance,
            Field::CentreDistance,
        ] {
            let baseline = local.pairs[0]
                .measurements
                .iter()
                .find(|m| m.field == field)
                .expect("local measurement exists");
            let measurement = shifted.pairs[0]
                .measurements
                .iter()
                .find(|m| m.field == field)
                .expect("shifted measurement exists");
            let expected = 2f64.sqrt() * 0.01;
            assert!((baseline.value.expect("local value") - expected).abs() <= LOCAL_ROUNDING);
            assert!((measurement.value.expect("shifted value") - expected).abs() <= LOCAL_ROUNDING);
            for witness in &measurement.witnesses {
                assert!((witness.local - point).length() <= LOCAL_ROUNDING);
            }
        }
    }
}

/// The value of the first measurement of `field`.
fn value(measurements: &[Measurement], field: Field) -> f64 {
    measurements
        .iter()
        .find(|m| m.field == field)
        .and_then(|m| m.value)
        .unwrap_or_else(|| panic!("no value of {field:?} in {measurements:?}"))
}

/// The first face of `part` whose surface `matches` accepts.
fn face_where(
    part: &golf_core::part::Part,
    matches: impl Fn(&golf_core::geometry::Surface) -> bool,
) -> golf_core::part::FaceKey {
    part.faces()
        .find(|(_, rec)| matches(rec.surface_local().geometry))
        .map(|(k, _)| k)
        .expect("the part has a face of that kind")
}

fn occurrence(id: usize, part: &golf_core::part::Part, placement: Isometry3) -> Occurrence<'_> {
    Occurrence {
        id,
        part,
        placement,
        trusted_solid: false,
    }
}

#[test]
fn relation_witnesses_are_in_part_coordinates_for_a_placed_body() {
    let (mut part, _) = golf_ops::sphere(1.).expect("unit sphere builds");
    part.edit(|op| op.move_by(&Isometry3::translation(0., 0., 5.)))
        .expect("the movement is rigid");
    let sphere = face_where(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Sphere(_))
    });
    let placement = Isometry3::translation(10., 0., 0.);
    let report = inspect(
        &[occurrence(0, &part, placement)],
        &[
            selection(0, Some(0), Target::Face(sphere)),
            selection(1, None, Target::Point(Point3::new(10., 0., 8.))),
        ],
        &Options {
            properties: false,
            ..Options::default()
        },
    )
    .expect("request valid");
    let centres = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::CentreDistance)
        .expect("a sphere and a point have a centre distance");
    assert_eq!(centres.value, Some(3.));
    let witness = &centres.witnesses[0];
    assert_eq!(witness.local, Point3::new(0., 0., 5.));
    assert_eq!(witness.point, Point3::new(10., 0., 5.));
}

#[test]
fn nearly_touching_spheres_measure_their_gap() {
    const GAP: f64 = 0.002;
    let (part, _) = golf_ops::sphere(1.).expect("unit sphere builds");
    let r = inspect(
        &[
            occurrence(0, &part, Isometry3::IDENTITY),
            occurrence(1, &part, Isometry3::translation(0., 2. + GAP, 0.)),
        ],
        &[
            selection(0, Some(0), Target::Part),
            selection(1, Some(1), Target::Part),
        ],
        &Options {
            properties: false,
            ..Options::default()
        },
    )
    .expect("request valid");
    let gap = value(&r.pairs[0].measurements, Field::MinimumDistance);
    assert!((gap - GAP).abs() <= DISTANCE_ROUNDING, "{gap}");
}

#[test]
fn parallel_cylinder_axes_under_a_common_turn_are_offset_by_their_perpendicular_gap() {
    let (small, _) = golf_ops::cylinder(1., 2.).expect("cylinder builds");
    let (large, _) = golf_ops::cylinder(2., 2.).expect("cylinder builds");
    let is_cylinder =
        |s: &golf_core::geometry::Surface| matches!(s, golf_core::geometry::Surface::Cylinder(_));
    let turn = Rotation3::from_axis_angle(Vector3::new(1., 2., 3.).normalize(), 0.7);
    let placed = |x: f64, z: f64| Isometry3::from_parts(turn * Vector3::new(x, 0., z), turn);
    let selections = [
        selection(0, Some(0), Target::Face(face_where(&small, is_cylinder))),
        selection(1, Some(1), Target::Face(face_where(&large, is_cylinder))),
    ];
    let options = Options {
        properties: false,
        ..Options::default()
    };
    let apart = inspect(
        &[
            occurrence(0, &small, placed(0., 0.)),
            occurrence(1, &large, placed(5., 0.)),
        ],
        &selections,
        &options,
    )
    .expect("request valid");
    let measurements = &apart.pairs[0].measurements;
    let separation = value(measurements, Field::AxisSeparation);
    assert!((separation - 5.).abs() <= DISTANCE_ROUNDING, "{separation}");
    assert!(measurements.iter().all(|m| m.field != Field::AxialOffset));
    let coaxial = inspect(
        &[
            occurrence(0, &small, placed(0., 0.)),
            occurrence(1, &large, placed(0., 3.)),
        ],
        &selections,
        &options,
    )
    .expect("request valid");
    let measurements = &coaxial.pairs[0].measurements;
    assert!(value(measurements, Field::AxisSeparation) <= DISTANCE_ROUNDING);
    assert!((value(measurements, Field::AxialOffset) - 3.).abs() <= DISTANCE_ROUNDING);
    assert_eq!(value(measurements, Field::RadiusDifference), -1.);
}

#[test]
fn a_circle_is_at_ninety_degrees_to_its_plane_and_level_with_its_cylinder() {
    let (part, _) = golf_ops::cylinder(1., 2.).expect("cylinder builds");
    let top = part
        .faces()
        .find(|(_, rec)| {
            matches!(
                rec.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Plane(_)
            ) && rec.surface_local().isometry.translation().z == 2.
        })
        .map(|(k, _)| k)
        .expect("the cylinder has a top");
    let rim = part
        .edges()
        .find(|(_, rec)| {
            rec.curve_local().as_free().is_some_and(|(curve, _)| {
                matches!(curve.as_ref(), golf_core::geometry::Curve::Circle(_))
            }) && rec.curve_local().point(rec.range().0).z == 2.
        })
        .map(|(k, _)| k)
        .expect("the cylinder has a top rim");
    let side = face_where(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let selections = [
        selection(0, Some(0), Target::Edge(rim)),
        selection(1, Some(0), Target::Face(top)),
        selection(2, Some(0), Target::Face(side)),
    ];
    let r = inspect(
        &[occurrence(0, &part, Isometry3::IDENTITY)],
        &selections,
        &Options {
            pairs: Some(vec![[0, 1], [0, 2]]),
            ..Options::default()
        },
    )
    .expect("request valid");
    let to_plane = value(&r.pairs[0].measurements, Field::Angle);
    let to_cylinder = value(&r.pairs[1].measurements, Field::Angle);
    assert!((to_plane - 90.).abs() <= ANGULAR_ROUNDING, "{to_plane}");
    assert!(to_cylinder.abs() <= ANGULAR_ROUNDING, "{to_cylinder}");
    let rim_turn = value(&r.items[0].measurements, Field::AngularCoverage);
    let side_turn = value(&r.items[2].measurements, Field::AngularCoverage);
    assert!((rim_turn - 360.).abs() <= ANGULAR_ROUNDING, "{rim_turn}");
    assert!((side_turn - 360.).abs() <= ANGULAR_ROUNDING, "{side_turn}");
}

#[test]
fn a_cone_face_reports_its_included_angle_in_degrees_and_its_radii() {
    let (part, _) = golf_ops::cone(1., 2., 1.).expect("cone builds");
    let side = face_where(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cone(_))
    });
    let r = inspect(
        &[occurrence(0, &part, Isometry3::IDENTITY)],
        &[selection(0, Some(0), Target::Face(side))],
        &Options::default(),
    )
    .expect("request valid");
    let measurements = &r.items[0].measurements;
    let included = value(measurements, Field::IncludedAngle);
    assert!((included - 90.).abs() <= ANGULAR_ROUNDING, "{included}");
    for (field, expected) in [
        (Field::MinimumRadius, 1.),
        (Field::MaximumRadius, 2.),
        (Field::AxialSpan, 1.),
    ] {
        let found = value(measurements, field);
        assert!(
            (found - expected).abs() <= DISTANCE_ROUNDING,
            "{field:?}: {found}"
        );
    }
}

#[test]
fn a_hole_is_an_inward_cylinder_and_a_boss_is_not() {
    let (mut block, _) = golf_ops::cuboid(4., 4., 4.).expect("block builds");
    let (boss, _) = golf_ops::cylinder(1., 6.).expect("cylinder builds");
    let mut tool = boss;
    let boss = tool.snapshot().expect("complete part snapshot");
    tool.edit(|op| op.move_by(&Isometry3::translation(2., 2., -1.)))
        .expect("the tool movement is rigid");
    golf_ops::boolean(&mut block, &tool, golf_ops::BooleanOp::Cut).expect("the hole cuts");
    let is_cylinder =
        |s: &golf_core::geometry::Surface| matches!(s, golf_core::geometry::Surface::Cylinder(_));
    let r = inspect(
        &[
            occurrence(0, &block, Isometry3::IDENTITY),
            occurrence(1, &boss, Isometry3::IDENTITY),
        ],
        &[
            selection(0, Some(0), Target::Face(face_where(&block, is_cylinder))),
            selection(1, Some(1), Target::Face(face_where(&boss, is_cylinder))),
        ],
        &Options {
            pairs: Some(Vec::new()),
            integrals: false,
            ..Options::default()
        },
    )
    .expect("request valid");
    assert_eq!(value(&r.items[0].measurements, Field::Inward), 1.);
    assert_eq!(value(&r.items[1].measurements, Field::Inward), 0.);
    assert_eq!(
        r.items[0]
            .measurements
            .iter()
            .find(|m| m.field == Field::Inward)
            .expect("hole has an inward flag")
            .unit(),
        "unitless"
    );
}

#[test]
fn a_part_selection_needs_no_entity_key() {
    let (part, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let r = inspect(
        &[occurrence(0, &part, Isometry3::IDENTITY)],
        &[selection(0, Some(0), Target::Part)],
        &Options {
            integrals: false,
            ..Options::default()
        },
    )
    .expect("request valid");
    assert_eq!(r.diagnostics, vec![]);
    assert_eq!(value(&r.items[0].measurements, Field::FaceCount), 6.);
    assert_eq!(
        r.items[0]
            .measurements
            .iter()
            .find(|m| m.field == Field::FaceCount)
            .expect("cube has a face count")
            .unit(),
        "count"
    );
}

#[test]
fn numerical_targets_are_a_tenth_of_the_significant_figure_increment() {
    const RELATIVE_ROUNDING: f64 = 1e-15;
    let options = Options::default();
    assert_eq!(options.target(123., 0.001), 0.1);
    assert_eq!(options.target(1000., 0.001), 1.);
    assert_eq!(options.target(-0.5, 0.001), 0.0001);
    assert_eq!(options.target(0., 0.001), 0.0001);
    let small = options.target(1e-9, 1e-12);
    assert!((small / 1e-12 - 1.).abs() <= RELATIVE_ROUNDING, "{small}");
}

#[test]
fn the_angular_tolerance_is_in_degrees_and_at_most_a_right_angle() {
    const TILT_DEGREES: f64 = 0.002;
    let (part, _) = golf_ops::cylinder(1., 2.).expect("cylinder builds");
    let side = face_where(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let occurrences = [
        occurrence(0, &part, Isometry3::IDENTITY),
        occurrence(
            1,
            &part,
            Isometry3::from_parts(
                Vector3::new(0., 0., 3.),
                Rotation3::from_rotation_x(TILT_DEGREES.to_radians()),
            ),
        ),
    ];
    let selections = [
        selection(0, Some(0), Target::Face(side)),
        selection(1, Some(1), Target::Face(side)),
    ];
    let offset_with = |angular_tolerance: f64| {
        inspect(
            &occurrences,
            &selections,
            &Options {
                properties: false,
                relation_tolerance: 0.01,
                angular_tolerance,
                ..Options::default()
            },
        )
        .map(|r| {
            r.pairs[0]
                .measurements
                .iter()
                .any(|m| m.field == Field::AxialOffset)
        })
    };
    assert_eq!(offset_with(Options::default().angular_tolerance), Ok(false));
    assert_eq!(offset_with(0.01), Ok(true));
    assert_eq!(offset_with(90.), Ok(true));
    assert_eq!(offset_with(91.), Err(InspectError::Options));
}

#[test]
fn a_sphere_near_a_cylinder_rim_measures_its_gap_to_the_rim() {
    const OUT: f64 = 0.3;
    const BELOW: f64 = 0.3;
    const GAP: f64 = 0.002;
    // Outside and below the rim, half way between the rim's sampled points.
    let towards = core::f64::consts::FRAC_PI_4;
    let centre = Vector3::new(
        (1. + OUT) * real::cos(towards),
        (1. + OUT) * real::sin(towards),
        -BELOW,
    );
    let (tube, _) = golf_ops::cylinder(1., 2.).expect("cylinder builds");
    let (ball, _) = golf_ops::sphere(real::hypot(OUT, BELOW) - GAP).expect("sphere builds");
    let side = face_where(&tube, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let r = inspect(
        &[
            occurrence(0, &tube, Isometry3::IDENTITY),
            occurrence(
                1,
                &ball,
                Isometry3::translation(centre.x, centre.y, centre.z),
            ),
        ],
        &[
            selection(0, Some(0), Target::Face(side)),
            selection(1, Some(1), Target::Part),
        ],
        &Options {
            properties: false,
            ..Options::default()
        },
    )
    .expect("request valid");
    let minimum = r.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("minimum exists");
    let gap = minimum.value.expect("gap value");
    assert!((gap - GAP).abs() <= DISTANCE_ROUNDING, "{gap}");
    assert!(
        matches!(minimum.witnesses[0].parameter, Parameter::Boundary { .. }),
        "{minimum:?}"
    );
}

#[test]
fn a_free_curve_is_measured_over_its_pieces_and_names_no_entity() {
    let (body, _) = golf_ops::cuboid(1., 1., 1.).expect("unit cube builds");
    let (line, line_at) =
        golf_core::geometry::Line::between(&Point3::new(2.5, 3., 0.5), &Point3::new(2.5, 2., 0.5))
            .expect("a line of length 1");
    // A half turn of radius 1 about (3, 0.5, 0.5), nearest the cube at (2, 0.5, 0.5).
    let (arc, arc_at) = golf_core::geometry::Circle::from_centre(
        &Point3::new(3., 0.5, 0.5),
        &Point3::new(3., 1.5, 0.5),
        &Vector3::new(-1., 0., 0.),
        core::f64::consts::PI,
    )
    .expect("an arc of radius 1");
    let piece = |curve, at| {
        let curve = golf_core::geometry::SpaceCurve::free(
            curve,
            golf_spaces::Rigid::new(at).expect("finite curve placement"),
        );
        let span = curve.span();
        (
            curve,
            (golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)),
        )
    };
    let free = FreeCurve {
        pieces: vec![
            piece(golf_core::geometry::Curve::Line(line), line_at),
            piece(golf_core::geometry::Curve::Circle(arc), arc_at),
        ]
        .into(),
    };
    let report = inspect(
        &[occurrence(0, &body, Isometry3::IDENTITY)],
        &[
            selection(1, None, Target::Curve(free.clone())),
            selection(2, Some(0), Target::Part),
        ],
        &Options::default(),
    )
    .expect("request is valid");
    let minimum = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .expect("minimum exists");
    assert!((minimum.value.expect("a distance") - 1.).abs() <= DISTANCE_ROUNDING);
    let on_curve = &minimum.witnesses[0];
    assert_eq!((on_curve.occurrence, on_curve.entity), (None, None));
    assert!((on_curve.point - Point3::new(2., 0.5, 0.5)).length() <= DISTANCE_ROUNDING);
    assert_eq!(
        report.items[0].endpoints,
        vec![
            Point3::new(2.5, 3., 0.5),
            free.pieces[1].0.point(free.pieces[1].1.1)
        ]
    );

    let (line, _) = &free.pieces[0];
    let outside = FreeCurve {
        pieces: vec![(
            line.clone(),
            (golf_core::geometry::Umm(0.), golf_core::geometry::Umm(2.)),
        )]
        .into(),
    };
    let report = inspect(
        &[],
        &[selection(1, None, Target::Curve(outside))],
        &Options::default(),
    )
    .expect("request is valid");
    assert_eq!(
        report
            .diagnostics
            .iter()
            .map(|d| (d.selection, d.kind))
            .collect::<Vec<_>>(),
        vec![(Some(1), DiagnosticKind::InvalidParameter)]
    );
}

#[test]
fn finite_centres_of_large_placements_use_normalized_body_weights() -> Result<(), golf_ops::OpError>
{
    let mut large = golf_ops::cuboid(2., 2., 2.)?.0;
    large.edit(|op| op.move_by(&Isometry3::translation(4e307, 0., 0.)))?;
    let centre = |part: &golf_core::part::Part| {
        let occurrence = Occurrence {
            id: 0,
            part,
            placement: Isometry3::IDENTITY,
            trusted_solid: true,
        };
        inspect(
            &[occurrence],
            &[selection(0, Some(0), Target::Part)],
            &Options {
                integrals: true,
                ..Options::default()
            },
        )
        .expect("valid inspection")
        .items[0]
            .measurements
            .iter()
            .find(|m| m.field == Field::CentreX)
            .and_then(|m| m.value)
            .expect("finite centre")
    };
    assert!((centre(&large) / 4e307 - 1.).abs() < INTEGRAL_ROUNDING);
    let mut small = golf_ops::cuboid(1., 1., 1.)?.0;
    small.edit(|op| op.move_by(&Isometry3::translation(-2e307, 0., 0.)))?;
    large.edit_with_report(|op| golf_ops::apply_gather(op, &[&small]))?;
    assert!((centre(&large) / 1e307 - 10. / 3.).abs() < INTEGRAL_ROUNDING);
    Ok(())
}

/// An edge on a tapered helix is a helix, as one of one radius is.
#[test]
fn an_edge_on_a_tapered_helix_is_a_helix() {
    let kind = |start_radius: f64, end_radius: f64| {
        let curve = golf_core::geometry::Curve::helix_tapered(start_radius, end_radius, 2., 1.5)
            .expect("a helix of positive radii");
        let span = curve.span();
        let ends = [0., span].map(|u| Point3::from(curve.point(golf_core::geometry::Umm(u))));
        let mut part = golf_core::part::Part::new().expect("an empty part");
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let a = batch.add_vertex(ends[0], golf_core::part::BASE_TOLERANCE)?;
            let b = batch.add_vertex(ends[1], golf_core::part::BASE_TOLERANCE)?;
            let placed = golf_core::geometry::SpaceCurve::Free(std::sync::Arc::new(
                golf_core::geometry::Placed::new(curve.clone(), golf_spaces::Rigid::IDENTITY),
            ));
            let edge = batch.add_placed_edge(
                &placed,
                (golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)),
                [a, b],
                golf_core::part::BASE_TOLERANCE,
            )?;
            let shell = batch.add_shell_contents(golf_core::part::ShellInput::Wire(vec![edge]))?;
            batch.add_wireframe(shell, None)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("a wire of one edge");
        let edge = part.edges().next().expect("one edge").0;
        let targets = [selection(0, Some(0), Target::Edge(edge))];
        let occurrences = [Occurrence {
            id: 0,
            part: &part,
            placement: Isometry3::IDENTITY,
            trusted_solid: false,
        }];
        inspect(&occurrences, &targets, &Options::default())
            .expect("the edge is inspected")
            .items[0]
            .kind
    };
    assert_eq!(kind(3., 3.), Some(ShapeKind::Helix));
    assert_eq!(kind(3., 2.), Some(ShapeKind::Helix));
}
