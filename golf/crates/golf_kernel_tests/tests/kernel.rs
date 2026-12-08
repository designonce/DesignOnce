/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The workflow in README.md, on small files of the corpus.

use golf_kernel_tests::check;

/// How much a face's area may change when the file is written and read again, relative to the
/// area, where no tolerance changes: the writer then gives the same geometry, so only the area's
/// integration and rounding.
const ROUND_TRIP_AREA: f64 = 1e-9;

#[test]
fn small_files_import_validate_mesh_closed_and_survive_a_round_trip() {
    // Each file with its numbers of parts, faces and edges.
    for (file, counts) in [
        (golf_test_data::CONE, (1, 2, 2)),
        (golf_test_data::CRYSTAL_BALL, (1, 7, 15)),
        (golf_test_data::TORUS_POCKET, (1, 31, 68)),
        (golf_test_data::S_12_24_UNC_2B, (1, 58, 168)),
        // A cylinder patch whose one loop runs more than half a period from where it starts.
        (golf_test_data::TORUS_OUTER, (1, 2, 1)),
        (golf_test_data::TORUS_HOLES, (1, 3, 4)),
    ] {
        let result = check(&file.bytes());
        let label = file.label;
        assert_eq!(result.first_problem, None, "{label}");
        assert_eq!(
            (result.parts, result.faces, result.edges),
            counts,
            "{label}"
        );
        assert_eq!(
            (
                result.warnings,
                result.issues,
                result.unpaired,
                result.domain_failures
            ),
            (0, 0, 0, 0),
            "{label}"
        );
        assert_eq!(
            (result.meshed, result.closed),
            (result.parts, result.parts),
            "{label}"
        );
        assert!(result.round_trip, "{label}");
        assert_eq!(
            (
                result.tolerances_changed,
                result.areas_over,
                result.unconverged
            ),
            (0, 0, 0),
            "{label}"
        );
        assert!(
            result.area_change <= ROUND_TRIP_AREA,
            "{label}: the area changed by {}",
            result.area_change
        );
    }
}
