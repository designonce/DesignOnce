/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Bodies cut by sheets, keeping every side, and the parts of sheets inside bodies.

use std::collections::HashMap;

use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::part::BodyKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::OpError;
use crate::boolean::Contact;

const SOLID_TOOL: OpError =
    OpError::Unsupported("slicing with a solid: cut and intersect divide a part by a solid");

const WIRE_TOOL: OpError = OpError::Unsupported("slicing with a wire");

const NO_SHEETS: OpError = OpError::Invalid("the tool has no sheets");

const MESH: OpError = OpError::Unsupported("slicing mesh faces");

const CLOSED_SURFACE: OpError = OpError::Unsupported(
    "slicing by a whole sphere or torus: it encloses a solid, so cut and intersect divide by it",
);

const OTHER_SURFACE: OpError =
    OpError::Unsupported("slicing by a surface other than a plane, cylinder or cone");

const MISSES: OpError = OpError::Invalid("the surface does not reach the part");

const ON_SURFACE: OpError = OpError::Invalid("a body that lies on the tool's surface");

const BOTH_SIDES: OpError = OpError::Unsupported(
    "a body between sheets that face the same way, which is on both sides of the tool",
);

/// How far past the part's box the tool [`slice_by_surface`] makes reaches, as a share of the
/// box's diagonal.
const SURFACE_MARGIN: f64 = 0.5;

/// The bodies of a sliced part by which side of the tool they lie on. A body is on the side its
/// caps say: above where a cap faces against the tool face it comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sides {
    /// On the side the tool's faces point to.
    pub above: Vec<BodyKey>,
    /// On the side the tool's faces point away from.
    pub below: Vec<BodyKey>,
}

/// `target` with each body that `tool`'s sheets cut through divided into two or more bodies, each
/// closed by the part of the sheets inside it. Bodies the sheets miss, and the target's sheets and
/// wires, stay as they are.
///
/// # Errors
///
/// [`OpError::Unsupported`] when `tool` holds solids or wires, or either part has mesh faces. It is
/// also [`OpError::Unsupported`] when the sheets end inside a body, only touch it, lie along one of
/// its faces, or cut it without dividing it. [`OpError::Invalid`] when `tool` has no sheets.
/// [`OpError::Operation`] when `tool` is not committed. Other errors when a record of either part
/// cannot be read or the result is not valid.
pub fn slice(target: &mut Part, tool: &Part) -> Result<OperationRecord, OpError> {
    tool.check_committed_source()?;
    target.edit_with_report(|operation| slice_all(operation, tool, Contact::Refused))
}

/// [`slice()`] in the caller's operation, validating its result, with its bodies by side.
///
/// # Errors
///
/// [`OpError::Unsupported`] when a body's caps put it on both sides, as one between two sheets that
/// face the same way. A body with no cap is sorted by its points: [`OpError::Invalid`] when they
/// all lie on the tool's surface, and [`OpError::Project`] when one has no single nearest point on
/// a tool face. Otherwise the errors of [`slice()`].
pub fn apply_slice(operation: &mut Operation, tool: &Part) -> Result<Sides, OpError> {
    operation.step(|operation| {
        slice_all(operation, tool, Contact::Refused)?;
        sides(operation, tool)
    })
}

/// [`slice()`] in the caller's operation, validating its result, without sorting its bodies by
/// side, so it takes a body between two sheets that face the same way.
///
/// # Errors
///
/// The errors of [`slice()`].
pub fn apply_slice_unsided(operation: &mut Operation, tool: &Part) -> Result<(), OpError> {
    operation.step(|operation| slice_all(operation, tool, Contact::Refused))
}

fn slice_all(operation: &mut Operation, tool: &Part, contact: Contact) -> Result<(), OpError> {
    operation.check_source_part(tool)?;
    if tool.bodies().next().is_some() {
        return Err(SOLID_TOOL);
    }
    if tool.wireframes().next().is_some() {
        return Err(WIRE_TOOL);
    }
    if tool.sheets().next().is_none() {
        return Err(NO_SHEETS);
    }
    if crate::boolean::has_mesh_faces(operation.part()?) || crate::boolean::has_mesh_faces(tool) {
        return Err(MESH);
    }
    operation.step(|operation| {
        let bodies = operation
            .part()?
            .bodies()
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        for key in bodies {
            operation.with_bodies(&[key], |edit| {
                crate::boolean::slice_body(edit, tool, None, contact)
            })?;
        }
        Ok(())
    })
}

/// [`slice()`] by a sheet on `surface` that covers the part's box: a plane, or a cylinder or cone
/// round its whole turn over the box's height. The sheet faces the way the surface's normal does
/// where `same_sense`.
///
/// # Errors
///
/// [`OpError::Unsupported`] when `surface` is not a plane, cylinder or cone: a whole sphere or
/// torus encloses a solid. [`OpError::Invalid`] when a cone's apex leaves the sheet no height
/// across the part's box. Otherwise the errors of [`apply_slice`], but a body the sheet only
/// touches or lies along is left as it is. Other errors when the sheet cannot be built.
pub fn slice_by_surface(
    target: &mut Part,
    surface: Placed<Surface>,
    same_sense: bool,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| {
        apply_slice_by_surface(operation, surface, same_sense).map(|_| ())
    })
}

/// [`slice_by_surface`] in the caller's operation, validating its result, with its bodies by side.
/// A part with no bodies is left as it is, as is a body the surface only touches.
///
/// # Errors
///
/// The errors of [`slice_by_surface`].
pub fn apply_slice_by_surface(
    operation: &mut Operation,
    surface: Placed<Surface>,
    same_sense: bool,
) -> Result<Sides, OpError> {
    match *surface.as_geometry() {
        Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_) => {}
        Surface::Sphere(_) | Surface::Torus(_) => return Err(CLOSED_SURFACE),
        _ => return Err(OTHER_SURFACE),
    }
    let Some(corners) = body_box_corners(operation.part()?)? else {
        return Ok(Sides::default());
    };
    let domain = covering_domain(&surface, &corners)?;
    let (tool, _) =
        crate::face_on_domain(surface, same_sense, domain, golf_core::part::BASE_TOLERANCE)?;
    operation.step(|operation| {
        slice_all(operation, &tool, Contact::Allowed)?;
        sides(operation, &tool)
    })
}

/// The parts of `tool`'s sheets inside `target`'s bodies, as sheets of a new part, facing as the
/// tool does. It is empty where the sheets miss every body.
///
/// # Errors
///
/// The errors of [`slice()`], which cuts `target`'s bodies first. Other errors when a record of the
/// sliced part cannot be read or the result is not valid.
pub fn section(target: &Part, tool: &Part) -> Result<Part, OpError> {
    tool.check_committed_source()?;
    let (mut sliced, _) = target.fork()?;
    sliced.edit(|operation| {
        slice_all(operation, tool, Contact::Refused)?;
        let part = operation.part()?;
        // Of the two caps on each part of a sheet, the one facing as the tool does.
        let mut faces = caps(operation, tool)?
            .into_iter()
            .map(|(face, from)| Ok((face, faces_as_tool(part, tool, face, from)?)))
            .filter_map(|found| match found {
                Ok((face, true)) => Some(Ok(face)),
                Ok((_, false)) => None,
                Err(error) => Some(Err(error)),
            })
            .collect::<Result<Vec<_>, OpError>>()?;
        faces.sort();
        match faces.is_empty() {
            true => crate::retain_shells(operation, &[])?,
            false => drop(crate::apply_sheets_from_faces(operation, &faces)?),
        }
        // The section is a new part: its product is every sheet in it.
        let mut batch = operation.batch()?;
        batch.set_product(golf_core::part::Product::Automatic)?;
        batch.materialize()?;
        Ok::<_, OpError>(())
    })?;
    Ok(sliced)
}

/// The faces of the operation's part made from faces of `tool`, each with the tool's face.
fn caps(operation: &Operation, tool: &Part) -> Result<HashMap<FaceKey, FaceKey>, OpError> {
    let report = operation.report()?;
    let part = operation.part()?;
    Ok(report
        .sources
        .iter()
        .filter(|(_, source)| source.part == tool.key())
        .filter_map(|(made, source)| match (*made, source.key) {
            (Entity::Face(f), Entity::Face(from)) if part.face_record(f).is_ok() => Some((f, from)),
            _ => None,
        })
        .collect())
}

/// Whether `face`, made from `tool`'s face `from`, points the way that face does.
fn faces_as_tool(part: &Part, tool: &Part, face: FaceKey, from: FaceKey) -> Result<bool, OpError> {
    let (_, p) = part
        .face(face)?
        .point_inside()?
        .ok_or(OpError::Invalid("a face with no point inside"))?;
    let own = part.face(face)?.surface_normal_at(p)?.raw();
    let theirs = tool.face(from)?.surface_normal_at(p)?.raw();
    // A face made from the tool's lies on its surface, so the normals are parallel.
    Ok(own.dot(theirs) > 0.)
}

/// The operation's bodies by side of `tool`: a body with faces made from faces of the tool by
/// which way they point against the tool's; any other by the side of the nearest tool face's
/// surface its faces' points lie on. Refuses a body whose caps disagree.
fn sides(operation: &Operation, tool: &Part) -> Result<Sides, OpError> {
    let caps = caps(operation, tool)?;
    let part = operation.part()?;
    let mut sides = Sides::default();
    for (key, body) in part.bodies() {
        let mut faces = Vec::new();
        for shell in body.shells() {
            faces.extend(part.shell_record(shell)?.face_keys());
        }
        // A cap facing as the tool does closes a body behind it.
        let mut votes = [false; 2];
        for face in &faces {
            if let Some(&from) = caps.get(face) {
                votes[usize::from(!faces_as_tool(part, tool, *face, from)?)] = true;
            }
        }
        let above = match votes {
            [true, true] => return Err(BOTH_SIDES),
            [false, true] => true,
            [true, false] => false,
            [false, false] => beyond_tool(part, &faces, tool)?,
        };
        match above {
            true => sides.above.push(key),
            false => sides.below.push(key),
        }
    }
    Ok(sides)
}

/// Whether the first of `faces`' points inside that lies off every tool face's surface is on the
/// side the nearest one's normal points to.
fn beyond_tool(part: &Part, faces: &[FaceKey], tool: &Part) -> Result<bool, OpError> {
    let mut ambiguous = false;
    'samples: for &face in faces {
        let Some((_, p)) = part.face(face)?.point_inside()? else {
            continue;
        };
        let p = p.raw();
        let mut nearest: Option<(f64, f64)> = None;
        for (t, _) in tool.faces() {
            let view = tool.face(t)?;
            let surface = view.surface()?;
            let local = surface.isometry.inverse_transform_point(p);
            let uv = match surface.geometry.project(&local, None) {
                Ok(uv) => uv,
                Err(golf_core::geometry::ProjectError::Ambiguous) => {
                    ambiguous = true;
                    continue 'samples;
                }
                Err(error) => return Err(error.into()),
            };
            let foot = surface.isometry * surface.geometry.point(uv);
            let Some(normal) = view.normal(uv)? else {
                continue;
            };
            let offset = p - foot;
            let distance = offset.length();
            if nearest.is_none_or(|(d, _)| distance < d) {
                nearest = Some((distance, offset.dot(normal.raw())));
            }
        }
        let Some((_, along)) = nearest else {
            continue;
        };
        let error = rounding::of(rounding::size_of([p]));
        match rounding::sign(along, error) {
            rounding::Sign::Positive => return Ok(true),
            rounding::Sign::Negative => return Ok(false),
            rounding::Sign::Zero | rounding::Sign::Unknown => {}
        }
    }
    if ambiguous {
        return Err(golf_core::geometry::ProjectError::Ambiguous.into());
    }
    Err(ON_SURFACE)
}

/// The corners of the box round the faces of the part's bodies; `None` with no bodies.
fn body_box_corners(part: &Part) -> Result<Option<[Point3; 8]>, OpError> {
    let mut bounds: Option<(Vector3, Vector3)> = None;
    for (_, body) in part.bodies() {
        for shell in body.shells() {
            for face in part.shell_record(shell)?.face_keys() {
                let b = part.face(face)?.bounds()?.raw();
                bounds = Some(match bounds {
                    Some((lo, hi)) => (lo.min(b.min), hi.max(b.max)),
                    None => (b.min, b.max),
                });
            }
        }
    }
    Ok(bounds.map(|(lo, hi)| {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            Point3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            )
        })
    }))
}

/// The domain `[u0, v0, u1, v1]` of `surface` whose face covers the box with `corners`, reaching
/// past it by [`SURFACE_MARGIN`] of its diagonal: on a plane the box's shadow, on a cylinder or
/// cone its whole turn over the box's height, stopping at a cone's apex.
fn covering_domain(surface: &Placed<Surface>, corners: &[Point3; 8]) -> Result<[f64; 4], OpError> {
    let local = corners.map(|c| surface.isometry.inverse_transform_point(c));
    let margin = SURFACE_MARGIN * (corners[7] - corners[0]).length();
    let range = |of: fn(&Point3) -> f64| {
        local
            .iter()
            .map(of)
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
                [lo.min(x), hi.max(x)]
            })
    };
    let [z0, z1] = range(|p| p.z);
    let (z0, z1) = (z0 - margin, z1 + margin);
    match surface.as_geometry() {
        Surface::Plane(_) => {
            let [x0, x1] = range(|p| p.x);
            let [y0, y1] = range(|p| p.y);
            Ok([x0 - margin, y0 - margin, x1 + margin, y1 + margin])
        }
        geometry => {
            let period = geometry.periods()[0].ok_or(OTHER_SURFACE)?;
            let [low, high] = geometry.singularities(golf_core::part::BASE_TOLERANCE)[1];
            let v0 = low.map_or(z0, |apex| z0.max(apex));
            let v1 = high.map_or(z1, |apex| z1.min(apex));
            if v0 >= v1 {
                return Err(MISSES);
            }
            Ok([0., v0, period, v1])
        }
    }
}
