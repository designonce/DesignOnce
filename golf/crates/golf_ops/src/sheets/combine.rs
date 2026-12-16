/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Planar faces as sketch regions, and Booleans of sheets that lie in one plane.

use std::collections::BTreeSet;
use std::collections::HashMap;

use golf_core::geometry::Isometry;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Surface;
use golf_core::geometry::UvMap;
use golf_core::part::BatchEntity;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_core::part::SheetKey;
use golf_sketch::Combine;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation2;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use super::face_from_region;
use crate::OpError;
use crate::boolean::Placing;
use crate::boolean::copy_into;
use crate::check::Empty;
use crate::curves::Uncertainty;
use crate::curves::pcurve_over;

/// How a planar face's parameters map into a plane's coordinates.
struct InPlane {
    /// The face's surface faces away from the plane's z axis, so its v runs the other way.
    flip: bool,
    map: Rigid<Isometry2>,
}

/// `face`'s loops as a region in the coordinates of the plane `plane` places, each curve as its
/// pcurve on the face, or fitted from its edge where the face has none. The region does not depend
/// on which way the face's normal points.
///
/// # Errors
///
/// [`OpError::Invalid`] when the face is not planar, or its loops do not bound one region. It is
/// also [`OpError::Invalid`] when a point of the face is not within the face's tolerance of the
/// plane. The points checked are one inside the face, and points a quarter of the way apart along
/// each edge. [`OpError::Geometry`] when `plane` is not a rigid transform. Other errors when a
/// record of the part cannot be read or a pcurve cannot be fitted.
pub fn region_of_face(part: &Part, face: FaceKey, plane: &Isometry<3>) -> Result<Region, OpError> {
    let plane = Rigid::new(*plane)?;
    if !planar(part, face)? {
        return Err(OpError::Invalid("a face that is not planar"));
    }
    region_in(part, face, plane)?.ok_or(OpError::Invalid("a face that does not lie in the plane"))
}

fn planar(part: &Part, face: FaceKey) -> Result<bool, OpError> {
    Ok(matches!(
        part.face_record(face)?.surface_local().as_geometry(),
        Surface::Plane(_)
    ))
}

/// The plane of a planar `face` in the part's frame, its z axis the face's normal.
pub(crate) fn plane_of(part: &Part, face: FaceKey) -> Result<Rigid<Isometry3>, OpError> {
    let rec = part.face_record(face)?;
    let owner = crate::solids::face_owner(part, face)?;
    let placed = part
        .owner_placement(owner)?
        .rigid()
        .compose(rec.surface_local().isometry)?;
    match rec.same_sense() {
        true => Ok(placed),
        // A half turn about x.
        false => Ok(placed.compose(Rigid::new(Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_xyzw(1., 0., 0., 0.),
        ))?)?),
    }
}

/// The shares of the way along each of a face's pcurves at which [`region_in`] checks that the face
/// is in the plane.
const ALONG: [f64; 5] = [0., 0.25, 0.5, 0.75, 1.];

/// [`region_of_face`] of a planar face, `None` where the point inside it, or the points a quarter
/// of the way apart along each of its pcurves, are not within its tolerance of the plane.
fn region_in(
    part: &Part,
    face: FaceKey,
    plane: Rigid<Isometry3>,
) -> Result<Option<Region>, OpError> {
    let rec = part.face_record(face)?;
    let surface = rec.surface_local();
    let owner = crate::solids::face_owner(part, face)?;
    let placed = part
        .owner_placement(owner)?
        .rigid()
        .compose(surface.isometry)?;
    let to_plane = plane.inverse()?.compose(placed)?;
    let tolerance = rec.tolerance();
    // Whether the point at `uv` of the face's surface is within its tolerance of `plane`.
    let on = |u: f64, v: f64| (to_plane * Point3::new(u, v, 0.)).z.abs() <= tolerance;
    // A face tilted about a line of `plane` through all its vertices has them in it, but not the
    // point inside it, nor the points along its edges away from that line.
    if let Some((uv, _)) = part.face(face)?.point_inside()?
        && !on(uv.u(), uv.v())
    {
        return Ok(None);
    }
    let normal = to_plane.rotation() * Vector3::Z;
    let x = to_plane.rotation() * Vector3::X;
    let shift = to_plane.translation();
    let in_plane = InPlane {
        flip: normal.z < 0.,
        map: Rigid::new(Isometry2::from_parts(
            Vector2::new(shift.x, shift.y),
            Rotation2::new(golf_spaces::real::atan2(x.y, x.x)),
        ))?,
    };
    let mut wires = Vec::new();
    for l in rec.loops() {
        let mut curves = Vec::new();
        for c in l {
            let edge = part.edge_record(c.edge_key())?;
            let range = edge.range();
            let pcurve = match &c.pcurve {
                Some(p) => Pcurve::clone(p),
                None => {
                    let uncertainty = Uncertainty {
                        curve: edge.tolerance(),
                        surface: tolerance,
                    };
                    pcurve_over(
                        rec.surface_local(),
                        edge.curve_local(),
                        range,
                        tolerance,
                        uncertainty,
                    )?
                    .0
                }
            };
            let pcurve = pcurve.piece(range.0.0, range.1.0)?;
            let (from, to) = pcurve.domain();
            let off = ALONG.iter().any(|share| {
                let uv = pcurve.point(from + (to - from) * share);
                !on(uv.u(), uv.v())
            });
            if off {
                return Ok(None);
            }
            curves.push(WireCurve {
                pcurve: in_plane.pcurve(pcurve.rebased())?,
                reversed: c.reversed,
            });
        }
        wires.push(Wire {
            curves,
            closed: true,
        });
    }
    match <[Region; 1]>::try_from(golf_sketch::regions(&wires)) {
        Ok([region]) => Ok(Some(region)),
        Err(_) => Err(OpError::Invalid(
            "a face whose loops do not bound one region",
        )),
    }
}

impl InPlane {
    fn pcurve(&self, pcurve: Pcurve) -> Result<Pcurve, OpError> {
        let pcurve = match self.flip {
            true => UvMap::NegateV.pcurve(&pcurve)?,
            false => pcurve,
        };
        Ok(pcurve.with_isometry(self.map.compose(pcurve.isometry())?))
    }
}

/// Replaces `target`'s sheets with those `op` makes of them and `tool`'s, where every face of both
/// parts' sheets lies in one plane: the plane of the first face, of `target` or else of `tool`,
/// with its z axis that face's normal. Each region [`combine`](golf_sketch::combine()) gives within
/// `tolerance` is one sheet of one face, facing that way, with the colour of the target's first
/// sheet, and the face colour the target's sheet faces share. Each new face names every face of
/// both parts' sheets as its sources. Solids in either part are kept as they are and take no part.
/// The faces of each part's sheets must not overlap one another. The default tolerance is golf's
/// base tolerance, or the rounding of the parts' largest coordinate where that is larger.
///
/// # Errors
///
/// [`OpError::Unsupported`] when the sheets are not all in one plane, or a face of a sheet is not
/// planar. [`OpError::Invalid`] when neither part has a sheet, or a face's loops do not bound one
/// region. [`OpError::Tolerance`] when `tolerance` is not positive and finite.
/// [`OpError::Operation`] when `tool` is not committed. [`OpError::Sketch`] when
/// [`combine`](golf_sketch::combine()) refuses the regions. A region it gives can also be refused
/// as [`face_from_region`](crate::face_from_region) refuses it. Other errors when a record of
/// either part cannot be read or the result is not valid.
pub fn combine_sheets(
    target: &mut Part,
    tool: &Part,
    op: Combine,
    tolerance: impl golf_spaces::IntoTolerance,
) -> Result<OperationRecord, OpError> {
    let tolerance = crate::check::tolerance_for(tolerance, [&*target, tool])?;
    target.edit_with_report(|operation| apply_combine_sheets(operation, tool, op, tolerance))
}

/// [`combine_sheets`] in the caller's operation, validating its result. `tool` must be committed.
///
/// # Errors
///
/// The errors of [`combine_sheets`].
pub fn apply_combine_sheets(
    operation: &mut Operation,
    tool: &Part,
    op: Combine,
    tolerance: impl golf_spaces::IntoTolerance,
) -> Result<(), OpError> {
    tool.check_committed_source()?;
    let tolerance = crate::check::tolerance_for(tolerance, [operation.part()?, tool])?;
    let tool_sources = sheet_faces(tool)?
        .into_iter()
        .map(|f| tool.source(Entity::Face(f)))
        .collect::<Result<Vec<_>, _>>()?;
    operation.step(|operation| {
        let target = operation.part()?;
        let ours = sheet_faces(target)?;
        let theirs = sheet_faces(tool)?;
        let (first_part, first) = match (ours.first(), theirs.first()) {
            (Some(&f), _) => (target, f),
            (None, Some(&f)) => (tool, f),
            (None, None) => return Err(OpError::Invalid("no sheets to combine")),
        };
        let not_flat = OpError::Unsupported("sheets that are not all in one plane");
        if !planar(first_part, first)? {
            return Err(not_flat);
        }
        let plane = plane_of(first_part, first)?;
        let regions = |part: &Part, faces: &[FaceKey]| {
            faces
                .iter()
                .map(|&f| match planar(part, f)? {
                    true => region_in(part, f, plane)?.ok_or(not_flat.clone()),
                    false => Err(not_flat.clone()),
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let our_regions = regions(target, &ours)?;
        let made = golf_sketch::combine(&our_regions, &regions(tool, &theirs)?, op, tolerance)?;
        let overlaps = made
            .iter()
            .map(|region| {
                our_regions
                    .iter()
                    .map(|ours| overlap(region, ours, tolerance))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let sheet_of = target
            .sheets()
            .map(|(key, sheet)| Ok((key, target.shell_record(sheet.shell)?.face_keys().collect())))
            .collect::<Result<Vec<(SheetKey, Vec<FaceKey>)>, OpError>>()?
            .into_iter()
            .flat_map(|(key, faces)| faces.into_iter().map(move |face| (face, key)))
            .collect::<HashMap<_, _>>();
        // An old face whose overlap with a result could not be decided, with its sheet, and the
        // old edges and vertices, which no result names, have no known successor.
        let unknown = overlaps
            .iter()
            .flat_map(|row| row.iter().enumerate())
            .filter(|(_, overlap)| overlap.is_none())
            .flat_map(|(i, _)| {
                [Entity::Face(ours[i])]
                    .into_iter()
                    .chain(sheet_of.get(&ours[i]).map(|&sheet| Entity::Sheet(sheet)))
            })
            .collect::<BTreeSet<_>>();
        let rebuilt = target
            .sheets()
            .map(|(key, _)| target.owner_members(Owner::Sheet(key)))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flat_map(|members| {
                members
                    .edges
                    .into_iter()
                    .map(Entity::Edge)
                    .chain(members.vertices.into_iter().map(Entity::Vertex))
            })
            .collect::<BTreeSet<_>>();
        let sheets = made
            .iter()
            .map(|region| Ok(face_from_region(region, plane.raw())?.0))
            .collect::<Result<Vec<_>, OpError>>()?;
        let old = target
            .sheets()
            .map(|(key, sheet)| (key, sheet.shell))
            .collect::<Vec<_>>();
        // The new sheets take the colour of the target's first sheet, and their faces the colour
        // the target's sheet faces share, where they share one.
        let sheet_colour = target.sheets().next().and_then(|(_, sheet)| sheet.colour);
        let face_colour = match ours.split_first() {
            Some((&first, rest)) => {
                let colour = target.own_face_colour(first);
                rest.iter()
                    .all(|&f| target.own_face_colour(f) == colour)
                    .then_some(colour)
                    .flatten()
            }
            None => None,
        };
        {
            let mut batch = operation.batch()?;
            for (sheet, overlaps) in sheets.iter().zip(&overlaps) {
                // The old faces this result overlaps, and their sheets, continue into it.
                let continued = ours
                    .iter()
                    .zip(overlaps)
                    .filter(|(_, overlap)| **overlap == Some(true))
                    .map(|(&face, _)| face)
                    .collect::<Vec<_>>();
                let continued_sheets = continued
                    .iter()
                    .filter_map(|face| sheet_of.get(face).copied())
                    .collect::<BTreeSet<_>>();
                let mut origins = Vec::new();
                copy_into(
                    &mut batch,
                    sheet,
                    Placing::Rigid(Rigid::IDENTITY),
                    None,
                    &mut origins,
                    None,
                )?;
                for (entity, _) in origins {
                    match entity {
                        BatchEntity::Face(face) => {
                            batch.set_face_colour(face, face_colour)?;
                            for &f in &continued {
                                batch.add_local_continuation(entity, Entity::Face(f))?;
                            }
                            for source in &tool_sources {
                                batch.add_source(entity, source.clone())?;
                            }
                        }
                        BatchEntity::Sheet(made) => {
                            batch.set_owner_colour(made.into(), sheet_colour)?;
                            for &old in &continued_sheets {
                                batch.add_local_continuation(entity, Entity::Sheet(old))?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            for (sheet, shell) in old {
                let owner = batch.sheet(sheet)?;
                batch.remove_owner(owner.into())?;
                let shell = batch.shell(shell)?;
                batch.remove_shell(shell)?;
            }
            for &f in &ours {
                let face = batch.face(f)?;
                batch.remove_face(face)?;
            }
            batch.materialize()?;
        }
        operation.remove_unused()?;
        unknown
            .into_iter()
            .chain(rebuilt)
            .try_for_each(|entity| operation.record_unresolved(entity))?;
        crate::check::validate(operation, Empty::Allowed)
    })
}

/// Whether the regions share any area: `None` where combining them fails, so it is not known.
fn overlap(a: &Region, b: &Region, tolerance: f64) -> Option<bool> {
    golf_sketch::combine(
        std::slice::from_ref(a),
        std::slice::from_ref(b),
        Combine::Intersect,
        tolerance,
    )
    .ok()
    .map(|common| !common.is_empty())
}

/// The faces of `part`'s sheets, in the order of its sheets.
fn sheet_faces(part: &Part) -> Result<Vec<FaceKey>, OpError> {
    let mut faces = Vec::new();
    for (_, sheet) in part.sheets() {
        faces.extend(part.shell_record(sheet.shell)?.face_keys());
    }
    Ok(faces)
}
