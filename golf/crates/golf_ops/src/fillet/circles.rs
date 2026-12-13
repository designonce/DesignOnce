/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fillets and chamfers of whole circles between a plane square to the circle's axis and a
//! cylinder or cone about that axis.
//!
//! In the half plane through the axis and the circle's vertex, each face is a line through the
//! circle's point. A fillet is the arc of the ball between where it touches the two lines, turned
//! about the axis: a torus, or a surface of revolution of the arc where the ball's centre is no
//! further from the axis than its radius. A chamfer is the line between the points the distance
//! along each face, turned about the axis: a cone. Each face takes, in place of the edge, the
//! circle where the blend meets it.

use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchEntity;
use golf_core::part::ChangeMap;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use itertools::Itertools;

use super::Kind;
use super::SAME_POINT;
use super::section::Across;
use super::section::Turned;
use super::section::refuse_reaching;
use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Assembler;
use crate::orient;

/// A whole circle to blend, with its two faces seen in the half plane through the circle's axis
/// and its vertex. A point of the half plane is its distance from the axis and its height along
/// the axis from the circle's centre.
#[derive(Clone, Copy, Debug)]
struct Ring {
    edge: EdgeKey,
    /// The plane's face, then the cylinder's or cone's.
    faces: [FaceKey; 2],
    centre: Point3,
    /// The unit direction of the side face's axis.
    axis: Vector3,
    /// The unit direction from the centre to the edge's vertex.
    radial: Vector3,
    radius: f64,
    /// The unit direction into each face from the edge.
    into: [Vector2; 2],
    /// Each face's unit outward normal.
    normals: [Vector2; 2],
    /// Whether each face's loop runs round the circle anticlockwise about `axis`.
    anticlockwise: [bool; 2],
}

/// What a blend of a ring makes, in the ring's half plane.
struct Section {
    /// Where the blend meets each face.
    meets: [Vector2; 2],
    /// A point of the blend between them.
    middle: Vector2,
    /// The direction out of the solid at `middle`.
    out: Vector2,
    surface: Placed<Surface>,
}

/// Blends `edges`, each a whole circle, of `part`.
pub(super) fn blend(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
) -> Result<ChangeMap, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let rings = edges
            .iter()
            .map(|&e| ring(part, e))
            .collect::<Result<Vec<_>, _>>()?;
        let sections = rings
            .iter()
            .map(|r| r.section(kind))
            .collect::<Result<Vec<_>, _>>()?;
        check_room(part, &rings, &sections)?;
        let mut changes = ChangeMap::identity(part);
        for (ring, section) in rings.iter().zip(sections) {
            let later = add_blend(operation, ring, section, &changes)?;
            changes.then(&later)?;
        }
        let touched = rings
            .iter()
            .flat_map(|r| r.faces)
            .map(|f| {
                changes
                    .face(f)?
                    .ok_or(golf_core::part::OperationError::Removed)
            })
            .collect::<Result<Vec<_>, _>>()?;
        super::refuse_crossing_loops(operation.part()?, touched)?;
        changes.then(operation.remove_unused()?.changes())?;
        changes.then(&crate::assemble::shells(operation)?)?;
        Ok(changes)
    })
}

/// Whether this module blends edge `e`.
pub(super) fn is_ring(part: &Part, e: EdgeKey) -> Result<bool, OpError> {
    match ring(part, e) {
        Ok(_) => Ok(true),
        Err(OpError::Unsupported(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The ring of edge `e`, or why it is not one this module blends.
fn ring(part: &Part, e: EdgeKey) -> Result<Ring, OpError> {
    let unsupported = OpError::Unsupported(
        "blending an edge that is not a line, or a whole circle between a plane and a cylinder or \
         cone about its axis",
    );
    let rec = part.edge_record(e)?;
    let [v, w] = rec.ends();
    if v != w || part.vertex_edges(v)?.iter().copied().collect_array() != Some([e]) {
        return Err(unsupported);
    }
    let [f, g] = part.edge(e)?.two_faces()?;
    let is_plane = |f: FaceKey| -> Result<bool, OpError> {
        Ok(matches!(
            part.face_record(f)?.surface_local().as_geometry(),
            Surface::Plane(_)
        ))
    };
    let faces = match (is_plane(f)?, is_plane(g)?) {
        (true, false) => [f, g],
        (false, true) => [g, f],
        _ => return Err(unsupported),
    };
    let side = part.face_record(faces[1])?.surface_local();
    if !matches!(*side.as_geometry(), Surface::Cylinder(_) | Surface::Cone(_)) {
        return Err(unsupported);
    }
    let origin = side.isometry * Point3::ZERO;
    let axis = side.isometry.rotation() * Vector3::Z;
    let plane = part.face_record(faces[0])?.surface_local();
    let normal = plane.isometry.rotation() * Vector3::Z;
    if normal.cross(axis).length() > PARALLEL {
        return Err(unsupported);
    }
    let centre = origin + axis * (plane.isometry * Point3::ZERO - origin).dot(axis);
    let point = part.vertex(v)?.point_local();
    let reach = point - centre;
    let radius = reach.length();
    let tolerance = rec.tolerance().max(BASE_TOLERANCE);
    if radius <= tolerance || reach.dot(axis).abs() > tolerance {
        return Err(unsupported);
    }
    let radial = reach / radius;
    // The edge runs round the circle: its points are the radius from the axis, in the plane.
    let (from, to) = rec.range();
    let on_circle = [0.25, 0.5, 0.75].into_iter().all(|t| {
        let q = rec.curve_local().point(Umm(from.0 + (to.0 - from.0) * t)) - centre;
        let height = q.dot(axis);
        height.abs() <= tolerance && ((q - axis * height).length() - radius).abs() <= tolerance
    });
    if !on_circle {
        return Err(unsupported);
    }
    let in_half_plane = |d: Vector3| Vector2::new(d.dot(radial), d.dot(axis)).normalize();
    let tangent = rec.curve_local().tangent(from);
    let mut into = [Vector2::ZERO; 2];
    let mut normals = [Vector2::ZERO; 2];
    let mut anticlockwise = [false; 2];
    for (k, &face) in faces.iter().enumerate() {
        let loops = part.face_record(face)?.loops();
        let coedge = loops
            .iter()
            .find(|l| l.iter().any(|c| c.edge_key() == e))
            .filter(|l| l.len() == 1)
            .map(|l| l[0].clone())
            .ok_or(unsupported.clone())?;
        let along = if coedge.reversed { -tangent } else { tangent };
        let out = part.face(face)?.surface_normal_at_local(point)?;
        into[k] = in_half_plane(out.cross(along));
        normals[k] = in_half_plane(out);
        anticlockwise[k] = along.dot(axis.cross(radial)) > 0.;
    }
    Ok(Ring {
        edge: e,
        faces,
        centre,
        axis,
        radial,
        radius,
        into,
        normals,
        anticlockwise,
    })
}

impl Ring {
    fn turned(&self) -> Turned {
        Turned {
            centre: self.centre,
            axis: self.axis,
            radial: self.radial,
        }
    }

    /// The circle's point in its half plane.
    fn point(&self) -> Vector2 {
        Vector2::new(self.radius, 0.)
    }

    /// The point of the half plane that `p` turns to about the axis.
    fn half_plane(&self, p: Point3) -> Vector2 {
        let d = p - self.centre;
        let height = d.dot(self.axis);
        Vector2::new((d - self.axis * height).length(), height)
    }

    fn section(&self, kind: Kind) -> Result<Section, OpError> {
        let across = Across {
            point: self.point(),
            into: self.into,
            normals: self.normals,
        };
        let blended = across.blend(kind.across(self.faces)?)?;
        if blended.meets.iter().any(|m| m.x <= BASE_TOLERANCE) {
            return Err(OpError::Unsupported("a blend that reaches its axis"));
        }
        let surface = match (kind, blended.centre) {
            (Kind::Round(r), Some(centre)) => {
                self.turned()
                    .round_surface(centre, r, blended.meets, blended.middle)?
            }
            (Kind::Offset(_), _) => self.turned().simplest_bevel_surface(blended.meets)?,
            _ => self.turned().bevel_surface(blended.meets)?,
        };
        Ok(Section {
            meets: blended.meets,
            middle: blended.middle,
            out: blended.out,
            surface,
        })
    }

    /// The whole circle at `p` of the half plane, anticlockwise about the axis from the radial
    /// direction.
    fn circle(&self, p: Vector2) -> Result<Arc<SpaceCurve>, OpError> {
        let isometry = isometry_from_axes(
            self.turned().in_space(Vector2::new(0., p.y)),
            self.axis,
            self.radial,
        )?;
        Ok(Arc::new(SpaceCurve::free(
            Curve::Circle(Circle::full(p.x)?),
            golf_spaces::Rigid::new(isometry)?,
        )))
    }
}

/// Refuses blends that leave a face no room: along a face from a blended circle, the next circle
/// about the same axis must be further than the blends on both reach into the face, and no point
/// of the face's other loops may be within the blend's reach.
fn check_room(part: &Part, rings: &[Ring], sections: &[Section]) -> Result<(), OpError> {
    for (ring, section) in rings.iter().zip(sections) {
        for (k, &face) in ring.faces.iter().enumerate() {
            let reach = (section.meets[k] - ring.point()).dot(ring.into[k]);
            // How far `p` is into the face from the ring, where it is on the face's line in the
            // half plane.
            let into_face = |p: Point3| {
                let apart = ring.half_plane(p) - ring.point();
                let along = apart.dot(ring.into[k]);
                (apart.perp_dot(ring.into[k]).abs() <= SAME_POINT).then_some(along)
            };
            for l in part.face_record(face)?.loops() {
                if l.iter().any(|c| c.edge_key() == ring.edge) {
                    continue;
                }
                // Another blended circle of the face, or an edge of the face that is a whole
                // circle about the same axis.
                let circle = match l.as_slice() {
                    [c] => rings
                        .iter()
                        .zip(sections)
                        .find(|(r, _)| r.edge == c.edge_key())
                        .map(|(r, s)| {
                            let j = usize::from(r.faces[1] == face);
                            (
                                r.turned().in_space(r.point()),
                                (s.meets[j] - r.point()).dot(r.into[j]),
                            )
                        })
                        .or_else(|| ring_point(part, c.edge_key(), ring).map(|p| (p, 0.))),
                    _ => None,
                };
                if let Some((at, its_reach)) = circle {
                    if let Some(along) = into_face(at)
                        && along > 0.
                        && reach + its_reach >= along
                    {
                        return Err(OpError::Invalid(
                            "a blend too large for the faces beside it",
                        ));
                    }
                    continue;
                }
                refuse_reaching(part, l, reach, into_face)?;
            }
        }
    }
    Ok(())
}

/// A point of edge `e` where it is a whole circle about `ring`'s axis.
fn ring_point(part: &Part, e: EdgeKey, ring: &Ring) -> Option<Point3> {
    let rec = part.edge_record(e).ok()?;
    let [v, w] = rec.ends();
    if v != w {
        return None;
    }
    let (from, to) = rec.range();
    let points =
        [0., 0.25, 0.5].map(|t| rec.curve_local().point(Umm(from.0 + (to.0 - from.0) * t)));
    let off_axis = |p: Point3| {
        let d = p - ring.centre;
        let h = d.dot(ring.axis);
        ((d - ring.axis * h).length(), h)
    };
    let [a, b, c] = points.map(off_axis);
    let tolerance = rec.tolerance().max(BASE_TOLERANCE);
    let same = |p: (f64, f64), q: (f64, f64)| {
        (p.0 - q.0).abs() <= tolerance && (p.1 - q.1).abs() <= tolerance
    };
    (same(a, b) && same(a, c)).then_some(points[0])
}

/// Adds the blend of `ring`: the two circles, each face's loop on its circle in place of the
/// edge, and the blend's face between them.
fn add_blend(
    operation: &mut Operation,
    ring: &Ring,
    section: Section,
    changes: &ChangeMap,
) -> Result<ChangeMap, OpError> {
    let out = ring.radial * section.out.x + ring.axis * section.out.y;
    let same = orient::same_sense(
        &section.surface,
        ring.turned().in_space(section.middle),
        out,
    )?;
    let blend = ClosedBlend {
        edge: ring.edge,
        faces: ring.faces,
        curves: [
            ring.circle(section.meets[0])?,
            ring.circle(section.meets[1])?,
        ],
        reversed: ring.anticlockwise.map(|a| !a),
        pcurves: [None, None],
        surface: section.surface,
        same,
        tolerance: BASE_TOLERANCE,
    };
    add_closed_blend(operation, &blend, changes)
}

/// The blend of a closed edge that is a loop by itself on each of its two faces.
pub(super) struct ClosedBlend {
    pub edge: EdgeKey,
    pub faces: [FaceKey; 2],
    /// The closed curve the blend meets each face along.
    pub curves: [Arc<SpaceCurve>; 2],
    /// Whether each face's loop runs its curve against the curve's direction.
    pub reversed: [bool; 2],
    /// Each curve's pcurve on the blend's surface, where it is known.
    pub pcurves: [Option<Arc<Pcurve>>; 2],
    pub surface: Placed<Surface>,
    /// Whether the blend's face has its surface's normal.
    pub same: bool,
    /// The tolerance of the blend's face and of its curves.
    pub tolerance: f64,
}

/// Adds `blend` to the part: each face's loop on its curve in place of the edge, which
/// `changes` takes to the part as it is now, and the blend's face between the two curves.
pub(super) fn add_closed_blend(
    operation: &mut Operation,
    blend: &ClosedBlend,
    changes: &ChangeMap,
) -> Result<ChangeMap, OpError> {
    let ((), result) = crate::stage(operation, |batch, part| {
        let mut a = Assembler::new(batch, blend.tolerance);
        a.adopt_part(part, |_| true)?;
        let edges = blend
            .curves
            .iter()
            .map(|curve| {
                a.coedge(&crate::assemble::Run {
                    curve: curve.clone(),
                    from: 0.,
                    to: curve.span(),
                    pcurve: None,
                    source: None,
                })
                .map(|coedge| coedge.edge)
            })
            .collect::<Result<Vec<_>, OpError>>()?;
        let edge = changes
            .edge(blend.edge)?
            .ok_or(golf_core::part::OperationError::Removed)?;
        for (k, &original) in blend.faces.iter().enumerate() {
            let face = changes
                .face(original)?
                .ok_or(golf_core::part::OperationError::Removed)?;
            let record = part.face_record(face)?;
            let loops = record
                .loops()
                .iter()
                .map(|row| {
                    if row.iter().any(|c| c.edge_key() == edge) {
                        Ok(vec![Coedge::new(edges[k], blend.reversed[k])])
                    } else {
                        row.iter()
                            .map(|c| a.edit.coedge(c).map_err(OpError::from))
                            .collect::<Result<Vec<_>, OpError>>()
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            let loops = a.exact_pcurves(record.surface_local(), loops)?;
            let reference = a.edit.face(face)?;
            a.edit.set_face_loops(reference, loops)?;
            a.edit
                .add_local_source(BatchEntity::Face(reference), Entity::Face(face))?;
        }
        let loops = (0..2)
            .map(|k| {
                vec![
                    Coedge::new(edges[k], !blend.reversed[k]).with_pcurve(blend.pcurves[k].clone()),
                ]
            })
            .collect();
        let loops = a.exact_pcurves(&blend.surface, loops)?;
        let made = a
            .edit
            .add_placed_face(&blend.surface, blend.same, loops, blend.tolerance)?;
        a.edit
            .add_local_source(BatchEntity::Face(made), Entity::Edge(edge))?;
        Ok(())
    })?;
    Ok(result.changes().clone())
}
