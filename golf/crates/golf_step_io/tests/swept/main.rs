/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The STEP writing contract in CONTRACT.md, for sweeps, which are fitted, and offsets over their
//! whole bases, which are written exactly.

mod fixtures;

use std::sync::Arc;

use golf_core::part::Issue;
use golf_core::part::Part;
use golf_step_io::ReadOptions;
use golf_step_io::WriteOptions;

/// Area times positional tolerance bounds the scale of the volume discrepancy.
const VOLUME_MARGIN: f64 = 32.;
/// Chord tolerance for meshing the imported geometry.
const MESH_CHORD: f64 = 0.01;
/// Area and centre agreement after fitting and STEP reconstruction of the shallow offset sheets.
const OFFSET_AGREEMENT: f64 = 1e-6;

/// `closed` is how many surfaces are written closed along `u` and nowhere else.
fn round_trip(part: Arc<Part>, expected: [usize; 3], fitted: usize, closed: usize) -> Arc<Part> {
    // One face is an open sheet; more are a closed solid.
    let kinds = |part: &Part| (part.bodies().count(), part.sheets().count());
    let expected_kinds = if expected[2] == 1 { (0, 1) } else { (1, 0) };
    assert!(part.validate().is_empty());
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(kinds(&part), expected_kinds);
    let tolerance = part
        .faces()
        .map(|(_, f)| f.tolerance())
        .fold(golf_core::part::BASE_TOLERANCE, f64::max);
    let assembly = fixtures::assembly(part);
    let (text, report) = golf_step_io::write_reported(&assembly, &WriteOptions::default())
        .expect("bounded geometry exports");
    assert_eq!(text.matches("ADVANCED_FACE(").count(), expected[2]);
    assert_eq!(text.matches("EDGE_CURVE(").count(), expected[1]);
    assert_eq!(text.matches("VERTEX_POINT(").count(), expected[0]);
    assert_eq!(text.matches(".UNSPECIFIED.,.T.,.F.,.F.").count(), closed);
    assert_eq!(report.approximated, fitted);
    assert!(report.largest_error <= tolerance);
    let imported =
        golf_step_io::read(text.as_bytes(), &ReadOptions::default()).expect("exported STEP parses");
    assert_eq!(imported.warnings, vec![]);
    assert_eq!(imported.assembly.parts().count(), 1);
    let (_, part) = imported.assembly.parts().next().expect("one imported part");
    assert_eq!(
        [
            part.vertices().count(),
            part.edges().count(),
            part.faces().count()
        ],
        expected
    );
    assert!(part.validate().is_empty());
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(kinds(part), expected_kinds);
    for (face, _) in part.faces() {
        assert!(
            part.face(face).expect("known face").domain().is_ok(),
            "{face:?}"
        );
    }
    let tolerance = golf_core::mesh::Tolerance {
        chord: MESH_CHORD,
        angle: 0.,
        max_length: 0.,
    };
    let owners = part.owners().map(|owner| {
        let meshed =
            golf_core::mesh::mesh(part, owner, &tolerance, golf_core::mesh::UvSource::Pcurve)?;
        meshed.whole()?;
        Ok(meshed)
    });
    let meshed =
        golf_core::mesh::join_owners(owners, &tolerance).expect("imported geometry meshes");
    // The chord, and how far the faces' boundary points are from their surfaces, which the
    // records' tolerances hold.
    let largest = part
        .vertices()
        .map(|(_, v)| v.tolerance())
        .chain(part.edges().map(|(_, e)| e.tolerance()))
        .chain(part.faces().map(|(_, f)| f.tolerance()))
        .fold(0., f64::max);
    let deviation = meshed.deviation.expect("mesh refinement converged").bound();
    assert!(deviation <= MESH_CHORD + largest, "{deviation}");
    if expected[2] != 1 {
        assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    }
    part.clone()
}

#[test]
fn sweep_solids_export_shared_edges_and_round_trip_with_the_same_topology() {
    for (spline, turns) in [(false, 0.5), (false, -0.5), (true, 1.)] {
        for circle in [false, true] {
            let source = fixtures::sweep(spline, circle, turns).expect("admitted sweep fixture");
            let mass = source.mass_properties().expect("source mass properties");
            assert!(mass.converged);
            let tolerance = source
                .faces()
                .map(|(_, f)| f.tolerance())
                .fold(golf_core::part::BASE_TOLERANCE, f64::max);
            let imported = round_trip(
                source,
                if circle { [2, 2, 3] } else { [8, 12, 6] },
                if circle { 1 } else { 8 },
                usize::from(circle),
            );
            let actual = imported
                .mass_properties()
                .expect("imported mass properties");
            assert!(actual.converged);
            assert!((actual.volume - mass.volume).abs() <= VOLUME_MARGIN * mass.area * tolerance);
        }
    }
}

#[test]
fn signed_polynomial_and_rational_offset_sheets_round_trip() {
    for rational in [false, true] {
        for distance in [-0.2, 0.2] {
            for trimmed in [false, true] {
                let source =
                    fixtures::offset(rational, distance, trimmed).expect("regular offset sheet");
                let source_face = source.faces().next().expect("one source face").0;
                let expected = source
                    .face(source_face)
                    .expect("known face")
                    .measure_local()
                    .expect("source area");
                assert!(expected.converged);
                let imported = round_trip(source, [4, 4, 1], 4, 0);
                let imported_face = imported.faces().next().expect("one imported face").0;
                let actual = imported
                    .face(imported_face)
                    .expect("known imported face")
                    .measure_local()
                    .expect("imported area");
                assert!(actual.converged);
                assert!((actual.area - expected.area).abs() <= OFFSET_AGREEMENT);
                assert!(
                    (actual.centre().expect("imported area")
                        - expected.centre().expect("swept area"))
                    .length()
                        <= OFFSET_AGREEMENT
                );
            }
        }
    }
}

#[test]
fn closed_nurbs_offset_patches_round_trip_and_mesh() {
    /// Surface fitting and edge fitting errors integrated over the tube patch's perimeter and area.
    const AREA_AND_CENTRE_MARGIN: f64 = 1e-5;
    for rational in [false, true] {
        for distance in [-0.1, 0.1] {
            let source =
                fixtures::closed_offset(rational, distance).expect("regular closed-base patch");
            let source_face = source.faces().next().expect("one source face").0;
            let expected = source
                .face(source_face)
                .expect("known face")
                .measure_local()
                .expect("source sheet measurement");
            assert!(expected.converged);
            let imported = round_trip(source, [4, 4, 1], 4, 1);
            let imported_face = imported.faces().next().expect("one imported face").0;
            let actual = imported
                .face(imported_face)
                .expect("known face")
                .measure_local()
                .expect("imported sheet measurement");
            assert!(actual.converged);
            assert!((actual.area - expected.area).abs() <= AREA_AND_CENTRE_MARGIN);
            assert!(
                (actual.centre().expect("imported area") - expected.centre().expect("swept area"))
                    .length()
                    <= AREA_AND_CENTRE_MARGIN
            );
        }
    }
}
