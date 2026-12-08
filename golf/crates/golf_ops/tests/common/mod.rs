/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::OperationError;
use golf_core::part::Part;

pub fn edit_fork<T, E: From<OperationError>>(
    source: &Part,
    edit: impl FnOnce(&mut Part) -> Result<T, E>,
) -> Result<(Part, T), E> {
    let (mut part, _) = source.fork()?;
    let report = edit(&mut part)?;
    Ok((part, report))
}

pub fn placed(source: &Part, at: &golf_spaces::Isometry3) -> Part {
    edit_fork(source, |part| part.edit(|op| op.move_by(at)))
        .expect("the fixture movement is rigid")
        .0
}

/// The ends of every mark of `part`, in the part's coordinates.
#[allow(dead_code, reason = "not every test reads marks")]
pub fn mark_ends(part: &Part) -> Vec<[golf_spaces::Point3; 2]> {
    part.marks()
        .flat_map(|(face, marks)| {
            let record = part.face_record(face).expect("a marked face");
            let placement = part
                .body_placement(golf_core::part::Entity::Face(face))
                .expect("the face is placed")
                .rigid();
            marks.iter().map(move |mark| {
                let curve = mark
                    .curve_on(record.owned_surface_local())
                    .expect("a mark raises onto its face");
                let (from, to) = mark.range();
                [placement * curve.point(from), placement * curve.point(to)]
            })
        })
        .collect()
}

/// Whether `found` holds `expected`, each pair in either order, within rounding of `size`.
#[allow(dead_code, reason = "not every test reads marks")]
pub fn same_ends(
    found: &[[golf_spaces::Point3; 2]],
    expected: &[[golf_spaces::Point3; 2]],
    size: f64,
) -> bool {
    let near = golf_spaces::rounding::of(size);
    let one = |a: &[golf_spaces::Point3; 2], b: &[golf_spaces::Point3; 2]| {
        let close = |p: golf_spaces::Point3, q: golf_spaces::Point3| (p - q).length() <= near;
        (close(a[0], b[0]) && close(a[1], b[1])) || (close(a[0], b[1]) && close(a[1], b[0]))
    };
    found.len() == expected.len() && expected.iter().all(|e| found.iter().any(|f| one(f, e)))
}
