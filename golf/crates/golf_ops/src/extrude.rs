/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

pub(crate) mod profile;
pub(crate) mod rounded;

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Extrusion as Swept;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::OpError;
use crate::cap;
use crate::cap::Cap;
use crate::cap::Caps;
use crate::cap::Coedge;
use crate::cap::EdgeKey;
use crate::cap::EndFaces;
use crate::check::Empty;
use crate::check::checked;
use crate::orient;

/// The pcurve along the straight line from `a` to `b` in a surface's parameters, its `u` the
/// distance from `a`.
pub(crate) fn line_pcurve(a: Point2, b: Point2) -> Result<Pcurve, OpError> {
    let (line, isometry) = Line::between(&a, &b)?;
    Ok(Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).map_err(golf_core::geometry::GeometryError::from)?,
    ))
}

/// The side a sketch curve sweeps: its surface, and which way the curve's `u` runs along the
/// surface's `u` (+1 or -1). The surface's `v` runs along the plane's normal from the sketch.
pub(crate) fn side_surface(
    plane: golf_spaces::Rigid<Isometry<3>>,
    pcurve: &Pcurve,
) -> Result<(Arc<Placed<Surface>>, f64), OpError> {
    let n = plane.rotation() * Vector3::Z;
    let isometry = pcurve.isometry();
    match pcurve.curve() {
        Curve::Line(_) => {
            let start = isometry * Point2::ZERO;
            let along = isometry.rotation() * golf_spaces::Vector2::X;
            let a = plane * Point3::new(start.x, start.y, 0.);
            let t = plane.rotation() * Vector3::new(along.x, along.y, 0.);
            let (surface, isometry) = Plane::about(a, t.cross(n), t)?;
            Ok((
                Arc::new(Placed::new(
                    Surface::Plane(surface),
                    golf_spaces::Rigid::new(isometry)?,
                )),
                1.,
            ))
        }
        Curve::Circle(circle) => {
            let centre = isometry * Point2::ZERO;
            let turn = real::angle2(isometry.rotation());
            let origin = plane * Point3::new(centre.x, centre.y, 0.);
            let rotation = plane.rotation() * real::rotation3(Vector3::Z, turn);
            let isometry = Isometry3::from_parts(origin, rotation);
            let surface = Surface::Cylinder(Cylinder::new(circle.radius())?);
            Ok((
                Arc::new(Placed::new(surface, golf_spaces::Rigid::new(isometry)?)),
                circle.arc().signum(),
            ))
        }
        _ => {
            let surface = Swept::regular(pcurve.clone()).map_err(|e| match e {
                GeometryError::UnsupportedCurve => OpError::Unsupported(
                    "extruding curves other than lines, arcs, ellipses and NURBS whose tangent \
                     does not jump",
                ),
                e => e.into(),
            })?;
            Ok((Arc::new(Placed::new(surface.into(), plane)), 1.))
        }
    }
}

/// The part swept by `region`, on the plane `plane` places, along the plane's normal for
/// `distance`, backwards where it is negative. Every face's pcurves are known from construction.
/// Consecutive curves of a loop on one line, or on one circle, sweep one side face.
///
/// # Errors
///
/// [`OpError::Geometry`] when `plane` is not a rigid transform. [`OpError::Invalid`] when
/// `distance` is zero or not finite, a loop is open or has no curves, loops cross or touch, or a
/// hole is outside the outer loop or inside another. [`OpError::Unsupported`] for a curve that is
/// not a line, arc, ellipse or NURBS curve whose tangent does not jump. [`OpError::Context`]
/// holding the issue, or [`OpError::NotPositive`], when the result fails its check. Other errors
/// when the result cannot be built.
pub fn extrude(
    region: &Region,
    plane: &Isometry<3>,
    distance: f64,
) -> Result<(Part, OperationRecord), OpError> {
    extrude_ends(region, plane, distance).map(|(part, record, _)| (part, record))
}

/// [`extrude`], with its end faces: those on `plane`, where it starts, then those `distance` along
/// its normal, where it ends.
///
/// # Errors
///
/// As [`extrude`].
pub fn extrude_ends(
    region: &Region,
    plane: &Isometry<3>,
    distance: f64,
) -> Result<(Part, OperationRecord, EndFaces), OpError> {
    let (operation, ends) = build_extrude(
        region.into(),
        golf_spaces::Rigid::new(*plane)?,
        distance,
        true,
        Caps::On,
    )?;
    let (part, record) = checked(operation, Empty::Refused)?;
    Ok((part, record, ends))
}

/// The sides of [`extrude`] without its caps: a part of sheets, one for the sides of each of a
/// region's loops, or one for the sides of a chain. Refuses what [`extrude`] refuses, and a chain
/// that is closed or meets itself.
///
/// # Errors
///
/// [`OpError::Geometry`] when `plane` is not a rigid transform. [`OpError::Invalid`] when
/// `distance` is zero or not finite, a loop is open or has no curves, loops cross or touch, or a
/// hole is outside the outer loop or inside another. [`OpError::Unsupported`] for a curve that is
/// not a line, arc, ellipse or NURBS curve whose tangent does not jump. [`OpError::Invalid`] also
/// when a chain is closed, has no curves or meets itself. [`OpError::Context`] holding the issue
/// when the result fails its check. Other errors when the result cannot be built.
pub fn extrude_open(
    profile: Profile<'_>,
    plane: &Isometry<3>,
    distance: f64,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = build_extrude(
        profile,
        golf_spaces::Rigid::new(*plane)?,
        distance,
        true,
        Caps::Off,
    )?;
    crate::sheets::opened(operation)
}

/// [`extrude`], with one side face for every curve of the profile, also where consecutive curves
/// are on one line or one circle.
///
/// # Errors
///
/// [`OpError::Geometry`] when `plane` is not a rigid transform. [`OpError::Invalid`] when
/// `distance` is zero or not finite, a loop is open or has no curves, loops cross or touch, or a
/// hole is outside the outer loop or inside another. [`OpError::Unsupported`] for a curve that is
/// not a line, arc, ellipse or NURBS curve whose tangent does not jump. [`OpError::Context`]
/// holding the issue, or [`OpError::NotPositive`], when the result fails its check. Other errors
/// when the result cannot be built.
pub fn extrude_as_drawn(
    region: &Region,
    plane: &Isometry<3>,
    distance: f64,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = build_extrude(
        region.into(),
        golf_spaces::Rigid::new(*plane)?,
        distance,
        false,
        Caps::On,
    )?;
    checked(operation, Empty::Refused)
}

/// The operation that makes the extrusion, and its caps where `caps` is on. A chain is never
/// capped.
pub(crate) fn build_extrude(
    profile: Profile<'_>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    distance: f64,
    join_curves: bool,
    caps: Caps,
) -> Result<(Operation, EndFaces), OpError> {
    if !distance.is_finite() || distance == 0. {
        return Err(OpError::Invalid("an extrusion needs a non-zero distance"));
    }
    match profile {
        Profile::Region(region) => profile::check(region)?,
        Profile::Chain(chain) => profile::check_chain(chain)?,
    }
    let mut operation = Operation::construction()?;
    let ends = cap::build_ends(&mut operation, |edit| {
        let mut extrusion = Extrusion::new(edit, plane, distance)?;
        match (profile, join_curves) {
            (Profile::Region(region), true) => extrusion.region(&profile::merged(region), caps),
            (Profile::Region(region), false) => extrusion.region(region, caps),
            (Profile::Chain(chain), join) => {
                let merged = join.then(|| profile::merged_wire(chain));
                let mut faces = Vec::new();
                extrusion.wire(merged.as_ref().unwrap_or(chain), &mut faces)?;
                cap::chain_body(extrusion.edit, faces)
            }
        }
    })?;
    Ok((operation, ends))
}

struct Extrusion<'e, 'b> {
    edit: &'e mut Batch<'b>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    distance: f64,
    /// The plane's normal, and the sweep.
    normal: Vector3,
    sweep: Vector3,
    bottom: Cap,
    top: Cap,
}

impl<'e, 'b> Extrusion<'e, 'b> {
    fn new(
        edit: &'e mut Batch<'b>,
        plane: golf_spaces::Rigid<Isometry<3>>,
        distance: f64,
    ) -> Result<Self, OpError> {
        let normal = plane.rotation() * Vector3::Z;
        let sweep = normal * distance;
        let top = plane.translated(sweep)?;
        let bottom = Cap::new(edit, plane)?;
        let top = Cap::new(edit, top)?;
        Ok(Self {
            edit,
            plane,
            distance,
            normal,
            sweep,
            bottom,
            top,
        })
    }

    /// Where point `p` of the region is, at the bottom, or at the top where `up`.
    fn place(
        plane: golf_spaces::Rigid<Isometry<3>>,
        sweep: Vector3,
        p: Point2,
        up: bool,
    ) -> Point3 {
        let base = plane * Point3::new(p.x, p.y, 0.);
        match up {
            true => base + sweep,
            false => base,
        }
    }

    /// The faces a region sweeps, and where `caps` is on its caps, which are returned.
    fn region(
        &mut self,
        region: &Region,
        caps: Caps,
    ) -> Result<[Vec<BatchRef<golf_core::geometry::Face>>; 2], OpError> {
        let mut faces = Vec::new();
        let (mut bottoms, mut tops) = (Vec::new(), Vec::new());
        for wire in std::iter::once(&region.outer).chain(&region.holes) {
            let (bottom, top) = self.wire(wire, &mut faces)?;
            bottoms.push(bottom);
            tops.push(top);
        }
        // A cap's normal points out of the solid: against the sweep at the bottom, along it at the
        // top.
        let ends = match caps {
            Caps::On => {
                let up = self.sweep.dot(self.normal) > 0.;
                [
                    vec![self.bottom.face(self.edit, bottoms, !up)?],
                    vec![self.top.face(self.edit, tops, up)?],
                ]
            }
            Caps::Off => [Vec::new(), Vec::new()],
        };
        faces.extend(ends.iter().flatten().copied());
        let bounding = self.edit.add_shell(faces)?;
        self.edit.add_body(bounding, Vec::new(), None)?;
        Ok(ends)
    }

    /// The edges and side faces of one wire, and the loops of its edges on the two caps, in the
    /// wire's direction.
    fn wire(
        &mut self,
        wire: &Wire,
        faces: &mut Vec<BatchRef<golf_core::geometry::Face>>,
    ) -> Result<(Vec<Coedge>, Vec<Coedge>), OpError> {
        let curves = &wire.curves;
        // The wire's corners at the bottom and the top, and the edge between them; a closed wire
        // of one curve has a corner but no edge up it.
        let points = cap::corner_points(wire);
        let corners = points.len();
        let tolerances = cap::corner_tolerances(wire);
        let (plane, sweep) = (self.plane, self.sweep);
        let at = |p: Point2, up: bool| Self::place(plane, sweep, p, up);
        let bottom = cap::corners(self.edit, wire, &tolerances, |p| at(p, false))?;
        let top = cap::corners(self.edit, wire, &tolerances, |p| at(p, true))?;
        let height = self.distance.abs();
        let uprights = match (corners, wire.closed) {
            (1, true) => vec![None],
            _ => (0..corners)
                .map(|j| {
                    let start = points[j];
                    let (line, isometry) = Line::between(&at(start, false), &at(start, true))?;
                    let curve = Arc::new(SpaceCurve::free(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry)?,
                    ));
                    let range = (Umm(0.), Umm(height));
                    // The upright lies on the side before its corner only to within the gap there.
                    Ok(Some(self.edit.add_placed_edge(
                        &curve,
                        range,
                        [bottom[j], top[j]],
                        tolerances[j],
                    )?))
                })
                .collect::<Result<Vec<_>, OpError>>()?,
        };
        let (mut bottom_loop, mut top_loop) = (Vec::new(), Vec::new());
        for (j, c) in curves.iter().enumerate() {
            let (s, t) = (j, (j + 1) % corners);
            let span = c.pcurve.span();
            let low = self
                .bottom
                .edge(self.edit, c, cap::curve_ends(&bottom, j, c))?;
            let high = self.top.edge(self.edit, c, cap::curve_ends(&top, j, c))?;
            bottom_loop.push(Coedge::new(low, c.reversed));
            top_loop.push(Coedge::new(high, c.reversed));
            let tolerance = tolerances[s].max(tolerances[t]);
            let face = self.side(c, span, low, high, [uprights[s], uprights[t]], tolerance)?;
            faces.push(face);
        }
        Ok((bottom_loop, top_loop))
    }

    /// The face a wire curve sweeps, bounded by its edges at the bottom and top and the uprights
    /// at the wire's start and end, with their pcurves on its surface, and `tolerance`.
    fn side(
        &mut self,
        c: &WireCurve,
        span: f64,
        low: EdgeKey,
        high: EdgeKey,
        [up_start, up_end]: [Option<EdgeKey>; 2],
        tolerance: f64,
    ) -> Result<BatchRef<golf_core::geometry::Face>, OpError> {
        let (surface, sign) = side_surface(self.plane, &c.pcurve)?;
        let d = self.distance;
        let end = sign * span;
        let coedge = |edge, reversed, pcurve| {
            Coedge::new(edge, reversed).with_pcurve(Some(Arc::new(pcurve)))
        };
        // Where the wire's start and end are along the surface's u.
        let (u_start, u_end) = match c.reversed {
            false => (0., end),
            true => (end, 0.),
        };
        let p = |u: f64, v: f64| Point2::new(u, v);
        let along_low = coedge(low, c.reversed, line_pcurve(p(0., 0.), p(end, 0.))?);
        let along_high = coedge(high, !c.reversed, line_pcurve(p(0., d), p(end, d))?);
        // Round the face: along the bottom with the wire, up at its end, back along the top, down
        // at its start. That runs about the outward normal where the sweep is along the plane's
        // normal, and the other way otherwise.
        let mut loops = match (up_start, up_end) {
            (Some(a), Some(b)) => vec![vec![
                along_low,
                coedge(b, false, line_pcurve(p(u_end, 0.), p(u_end, d))?),
                along_high,
                coedge(a, true, line_pcurve(p(u_start, 0.), p(u_start, d))?),
            ]],
            _ => vec![vec![along_low], vec![along_high]],
        };
        if d < 0. {
            loops = loops.into_iter().map(orient::reversed).collect();
        }
        let (middle, out) = orient::out_of_profile(self.plane, c);
        let at = Self::place(self.plane, self.sweep, middle, false) + self.sweep / 2.;
        let same = orient::same_sense(&surface, at, out)?;
        Ok(self
            .edit
            .add_placed_face(&surface, same, loops, tolerance)?)
    }
}
