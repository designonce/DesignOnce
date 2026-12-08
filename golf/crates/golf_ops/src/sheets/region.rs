/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A sheet of one planar face bounded by a sketch region.

use golf_core::geometry::Isometry;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Region;
use golf_spaces::Point3;

use crate::OpError;
use crate::cap;
use crate::cap::Cap;
use crate::cap::Coedge;
use crate::check::Empty;
use crate::check::checked;
use crate::extrude::profile;

/// A part of one sheet: the face of the plane `plane` places that `region` bounds, with an inner
/// loop for each hole and an edge for each curve as drawn. The face's normal is the plane's z axis.
///
/// # Errors
///
/// [`OpError::Invalid`] when a loop of `region` is open or has no curves, or loops cross or touch.
/// It is also [`OpError::Invalid`] when a hole is outside the outer loop or inside another hole.
/// The outer loop must run anticlockwise and each hole clockwise, or the error is
/// [`OpError::Invalid`] too. [`OpError::Geometry`] when `plane` is not a rigid transform. Other
/// errors when the face cannot be built.
pub fn face_from_region(
    region: &Region,
    plane: &Isometry<3>,
) -> Result<(Part, OperationRecord), OpError> {
    let plane = golf_spaces::Rigid::new(*plane)?;
    profile::check(region)?;
    let wires = std::iter::once(&region.outer)
        .chain(&region.holes)
        .collect::<Vec<_>>();
    let runs_as_drawn = wires.iter().enumerate().all(|(i, wire)| {
        wire.inside(BASE_TOLERANCE)
            .is_some_and(|(_, anticlockwise)| anticlockwise == (i == 0))
    });
    if !runs_as_drawn {
        return Err(OpError::Invalid(
            "a region's outer loop must run anticlockwise and its holes clockwise",
        ));
    }
    let mut operation = Operation::construction()?;
    {
        let mut edit = operation.batch()?;
        let cap = Cap::new(&mut edit, plane)?;
        let loops = wires
            .into_iter()
            .map(|wire| {
                let tolerances = cap::corner_tolerances(wire);
                let corners = cap::corners(&mut edit, wire, &tolerances, |p| {
                    plane * Point3::new(p.x, p.y, 0.)
                })?;
                wire.curves
                    .iter()
                    .enumerate()
                    .map(|(j, c)| {
                        let edge = cap.edge(&mut edit, c, cap::curve_ends(&corners, j, c))?;
                        Ok(Coedge::new(edge, c.reversed))
                    })
                    .collect::<Result<Vec<_>, OpError>>()
            })
            .collect::<Result<Vec<_>, OpError>>()?;
        let face = cap.face(&mut edit, loops, true)?;
        let shell = edit.add_shell(vec![face])?;
        edit.add_sheet(shell, None)?;
        edit.materialize()?;
    }
    checked(operation, Empty::Refused)
}
