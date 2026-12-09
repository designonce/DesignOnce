/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curves, surfaces, points and transforms, with the fields the XT Format Reference defines.
//! Parametrisations are given on each type; [`curve_eval`](crate::model::Model::curve_eval) and
//! [`surface_eval`](crate::model::Model::surface_eval) evaluate them. Positions and lengths are in
//! metres.

use crate::model::CurveId;
use crate::model::PointId;
use crate::model::Sense;
use crate::model::SurfaceId;
use crate::model::TransformId;
use crate::model::nurbs::NurbsCurve;
use crate::model::nurbs::NurbsSurface;
use crate::model::vec;
use crate::model::vec::Vec3;

/// A curve node of the file: its type's data and its sense.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    /// The curve's node index.
    pub id: CurveId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// Whether an edge on the curve runs with its parameter ([`Positive`](Sense::Positive)) or
    /// against it.
    pub sense: Sense,
    /// The curve's type and its fields.
    pub kind: CurveKind,
}

/// The type of a curve, with the fields of that type.
#[derive(Clone, Debug, PartialEq)]
pub enum CurveKind {
    /// A LINE.
    Line(Line),
    /// A CIRCLE.
    Circle(Circle),
    /// An ELLIPSE.
    Ellipse(Ellipse),
    /// A B_CURVE: a NURBS curve.
    BCurve(BCurve),
    /// An INTERSECTION of two surfaces.
    Intersection(Intersection),
    /// A TRIMMED_CURVE: part of another curve.
    Trimmed(TrimmedCurve),
    /// A PE_CURVE: foreign geometry.
    Pe(PeGeometry),
    /// An SP_CURVE: a curve in a surface's parameter plane.
    Sp(SpCurve),
    /// A curve type the model does not know, such as a POLYLINE; the node holds its data.
    Unknown {
        /// The node type code.
        type_code: u16,
        /// The node type name.
        type_name: String,
    },
}

impl CurveKind {
    /// The node type name, as `"LINE"`.
    pub fn type_name(&self) -> &str {
        match self {
            Self::Line(_) => "LINE",
            Self::Circle(_) => "CIRCLE",
            Self::Ellipse(_) => "ELLIPSE",
            Self::BCurve(_) => "B_CURVE",
            Self::Intersection(_) => "INTERSECTION",
            Self::Trimmed(_) => "TRIMMED_CURVE",
            Self::Pe(_) => "PE_CURVE",
            Self::Sp(_) => "SP_CURVE",
            Self::Unknown { type_name, .. } => type_name,
        }
    }
}

/// `R(t) = origin + t direction`.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The point at `t = 0`.
    pub origin: Vec3,
    /// A unit vector.
    pub direction: Vec3,
}

/// `R(t) = centre + radius (X cos t + Y sin t)`, with `X = x_axis` and `Y = normal x X`.
#[derive(Clone, Debug, PartialEq)]
pub struct Circle {
    /// The centre.
    pub centre: Vec3,
    /// The normal to the circle's plane.
    pub normal: Vec3,
    /// The direction from the centre to the point at `t = 0`.
    pub x_axis: Vec3,
    /// The radius, in metres.
    pub radius: f64,
}

impl Circle {
    /// `normal x x_axis`: the direction from the centre to the point at `t = pi / 2`.
    pub fn y_axis(&self) -> Vec3 {
        vec::cross(self.normal, self.x_axis)
    }
}

/// `R(t) = centre + major_radius X cos t + minor_radius Y sin t`, with `X = x_axis` and
/// `Y = normal x X`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ellipse {
    /// The centre.
    pub centre: Vec3,
    /// The normal to the ellipse's plane.
    pub normal: Vec3,
    /// The direction of the major axis, from the centre to the point at `t = 0`.
    pub x_axis: Vec3,
    /// The radius along `x_axis`, in metres.
    pub major_radius: f64,
    /// The radius along the [`y_axis`](Self::y_axis), in metres.
    pub minor_radius: f64,
}

impl Ellipse {
    /// `normal x x_axis`: the direction of the minor axis.
    pub fn y_axis(&self) -> Vec3 {
        vec::cross(self.normal, self.x_axis)
    }
}

/// A NURBS curve, in 3D, or in 2D as the parameter-space curve of an SP-curve.
#[derive(Clone, Debug, PartialEq)]
pub struct BCurve {
    /// The spline, from the node's NURBS_CURVE.
    pub nurbs: NurbsCurve,
    /// CURVE_DATA's `self_int`: 1 unchecked, 2 no self-intersections, 3 self-intersects, 4
    /// checked by an old version.
    pub self_int: Option<i64>,
    /// The helix, when CURVE_DATA's `analytic_form` is a HELIX_CU_FORM.
    pub helix: Option<HelixCurveForm>,
}

/// A HELIX_CU_FORM: the B-curve fits a helix within `tol`.
#[derive(Clone, Debug, PartialEq)]
pub struct HelixCurveForm {
    /// A point on the helix's axis.
    pub axis_point: Vec3,
    /// The direction of the helix's axis.
    pub axis_direction: Vec3,
    /// The helix point at turn position 0.
    pub point: Vec3,
    /// [`Positive`](Sense::Positive) for a right-handed helix; `None` when unset, and when the
    /// file writes another byte than `+` or `-`, which also gives a
    /// [`BadValue`](crate::model::IssueKind::BadValue) issue.
    pub hand: Option<Sense>,
    /// The helix's extent in turns from `point`.
    pub turns: Option<[f64; 2]>,
    /// The distance along the axis per turn.
    pub pitch: Option<f64>,
    /// The largest distance, in metres, between the B-curve and the helix.
    pub tol: Option<f64>,
}

/// A HELIX_SU_FORM: the B-surface fits a helical sweep within `tol`.
#[derive(Clone, Debug, PartialEq)]
pub struct HelixSurfaceForm {
    /// A point on the helix's axis.
    pub axis_point: Vec3,
    /// The direction of the helix's axis.
    pub axis_direction: Vec3,
    /// [`Positive`](Sense::Positive) for a right-handed helix; `None` when unset, and when the
    /// file writes another byte than `+` or `-`, which also gives a
    /// [`BadValue`](crate::model::IssueKind::BadValue) issue.
    pub hand: Option<Sense>,
    /// The sweep's extent in turns.
    pub turns: Option<[f64; 2]>,
    /// The distance along the axis per turn.
    pub pitch: Option<f64>,
    /// The node's `gap` field, as stored; nothing in the model uses it.
    pub gap: Option<f64>,
    /// The largest distance, in metres, between the B-surface and the helical sweep.
    pub tol: Option<f64>,
}

/// A branch of the intersection of two surfaces. Its parametrisation is set by the chart; see
/// [`crate::model::Model::curve_eval`].
#[derive(Clone, Debug, PartialEq)]
pub struct Intersection {
    /// The two surfaces; `None` where the pointer does not reach a surface.
    pub surfaces: [Option<SurfaceId>; 2],
    /// The points the curve passes through.
    pub chart: Chart,
    /// The LIMIT at the low end of the parameter, when the node has one.
    pub start: Option<Limit>,
    /// The LIMIT at the high end of the parameter, when the node has one.
    pub end: Option<Limit>,
}

/// Points along an intersection curve, in increasing parameter order.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    /// The parameter of the first point.
    pub base_parameter: f64,
    /// The rate of the parameter per unit length at the first point.
    pub base_scale: f64,
    /// The largest distance from the curve to the polyline through the points, when stored.
    pub chordal_error: Option<f64>,
    /// The largest angle between the tangents at consecutive points, when stored.
    pub angular_error: Option<f64>,
    /// The points, at least two, all finite.
    pub points: Vec<Vec3>,
}

/// A LIMIT's `type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LimitKind {
    /// `H`: a point locating a closed curve.
    Help,
    /// `T`: a singular point, then a point on the branch near it.
    Terminator,
    /// `L`: an end on an otherwise unbounded branch.
    Limit,
    /// `B`: the end of a degenerate rolling-ball blend.
    Boundary,
    /// Any other `type` character, or 0 when unset.
    Other(u8),
}

/// A LIMIT: how an intersection or a blend ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    /// The LIMIT's `type`.
    pub kind: LimitKind,
    /// The LIMIT's points; empty when unset.
    pub points: Vec<Vec3>,
    /// `term_use`, in schemas that have it: `S` to evaluate the curve between the chart and a
    /// terminator on the second surface, `F` on the first.
    pub term_use: Option<u8>,
}

/// A part of `basis` from parameter `parm_1` at `point_1` to `parm_2` at `point_2`, evaluated as
/// the basis is: its parameter is the basis parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct TrimmedCurve {
    /// The basis curve; `None` when the pointer does not reach a curve.
    pub basis: Option<CurveId>,
    /// The point at `parm_1`.
    pub point_1: Vec3,
    /// The point at `parm_2`.
    pub point_2: Vec3,
    /// The basis parameter at the start.
    pub parm_1: f64,
    /// The basis parameter at the end.
    pub parm_2: f64,
}

/// `R(t) = S(c(t))`: a 2D B-curve `c` in the parameter plane of `surface`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpCurve {
    /// The surface; `None` when the pointer does not reach a surface.
    pub surface: Option<SurfaceId>,
    /// The B_CURVE node holding the 2D curve.
    pub b_curve: Option<CurveId>,
    /// The 2D curve, whose points are `(u, v, 0)`; `None` when the B_CURVE cannot be read.
    pub nurbs: Option<NurbsCurve>,
    /// The node's `original` curve, when set.
    pub original: Option<CurveId>,
    /// The node's `tolerance_to_original`, in metres, when set.
    pub tolerance_to_original: Option<f64>,
}

/// Foreign (PE) geometry, which only the application that wrote it can evaluate.
#[derive(Clone, Debug, PartialEq)]
pub struct PeGeometry {
    /// `E` external, `I` internal.
    pub pe_type: Option<u8>,
    /// The INT_PE_DATA or EXT_PE_DATA node.
    pub data: Option<u32>,
    /// INT_PE_DATA's `geom_type`: 2 is the offset PE surface.
    pub geom_type: Option<i64>,
    /// EXT_PE_DATA's key.
    pub key: Option<String>,
    /// The values of the data's real array; empty without one.
    pub reals: Vec<f64>,
    /// The values of the data's integer array; empty without one.
    pub ints: Vec<i64>,
    /// The node's `tf` transform, when set.
    pub transform: Option<TransformId>,
    /// The geometry an internal PE type refers to.
    pub internal_geometry: Vec<u32>,
}

/// A surface node of the file: its type's data and its sense.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// The surface's node index.
    pub id: SurfaceId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// [`Negative`](Sense::Negative) reverses the natural normal, the direction of
    /// `dR/du x dR/dv`.
    pub sense: Sense,
    /// The surface's type and its fields.
    pub kind: SurfaceKind,
}

/// The type of a surface, with the fields of that type.
#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceKind {
    /// A PLANE.
    Plane(Plane),
    /// A CYLINDER.
    Cylinder(Cylinder),
    /// A CONE.
    Cone(Cone),
    /// A SPHERE.
    Sphere(Sphere),
    /// A TORUS.
    Torus(Torus),
    /// A BLENDED_EDGE: a rolling-ball or cliff-edge blend.
    BlendedEdge(BlendedEdge),
    /// A BLEND_BOUND: a construction surface at a blend's boundary.
    BlendBound(BlendBound),
    /// An OFFSET_SURF.
    Offset(OffsetSurface),
    /// A B_SURFACE: a NURBS surface.
    BSurface(Box<BSurface>),
    /// A SWEPT_SURF: a curve moved along a vector.
    Swept(SweptSurface),
    /// A SPUN_SURF: a curve turned about an axis.
    Spun(SpunSurface),
    /// A PE_SURF: foreign geometry.
    Pe(PeGeometry),
    /// A surface type the model does not know, such as a MESH; the node holds its data.
    Unknown {
        /// The node type code.
        type_code: u16,
        /// The node type name.
        type_name: String,
    },
}

impl SurfaceKind {
    /// The node type name, as `"PLANE"`.
    pub fn type_name(&self) -> &str {
        match self {
            Self::Plane(_) => "PLANE",
            Self::Cylinder(_) => "CYLINDER",
            Self::Cone(_) => "CONE",
            Self::Sphere(_) => "SPHERE",
            Self::Torus(_) => "TORUS",
            Self::BlendedEdge(_) => "BLENDED_EDGE",
            Self::BlendBound(_) => "BLEND_BOUND",
            Self::Offset(_) => "OFFSET_SURF",
            Self::BSurface(_) => "B_SURFACE",
            Self::Swept(_) => "SWEPT_SURF",
            Self::Spun(_) => "SPUN_SURF",
            Self::Pe(_) => "PE_SURF",
            Self::Unknown { type_name, .. } => type_name,
        }
    }
}

/// `R(u, v) = origin + u X + v Y`, with `X = x_axis` and `Y = normal x X`.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    /// The point at `u = v = 0`.
    pub origin: Vec3,
    /// The normal.
    pub normal: Vec3,
    /// The direction of `u`.
    pub x_axis: Vec3,
}

/// `R(u, v) = origin + radius (X cos u + Y sin u) + v axis`, with `X = x_axis` and
/// `Y = axis x X`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cylinder {
    /// The point on the axis at `v = 0`.
    pub origin: Vec3,
    /// The direction of the axis, and of `v`.
    pub axis: Vec3,
    /// The radius, in metres.
    pub radius: f64,
    /// The direction from the axis to the points at `u = 0`.
    pub x_axis: Vec3,
}

/// `R(u, v) = origin + v axis + (X cos u + Y sin u) (radius + v tan a)`, with `X = x_axis`,
/// `Y = axis x X` and `a` the half angle. Only the half with `radius + v tan a >= 0` is used.
#[derive(Clone, Debug, PartialEq)]
pub struct Cone {
    /// The point on the axis at `v = 0`.
    pub origin: Vec3,
    /// The direction of the axis.
    pub axis: Vec3,
    /// The radius at `v = 0`, in metres.
    pub radius: f64,
    /// The sine of the half angle `a`.
    pub sin_half_angle: f64,
    /// The cosine of the half angle `a`.
    pub cos_half_angle: f64,
    /// The direction from the axis to the points at `u = 0`.
    pub x_axis: Vec3,
}

/// `R(u, v) = centre + radius ((X cos u + Y sin u) cos v + axis sin v)`, with `X = x_axis` and
/// `Y = axis x X`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sphere {
    /// The centre.
    pub centre: Vec3,
    /// The radius, in metres.
    pub radius: f64,
    /// The direction from the centre to the pole at `v = pi / 2`.
    pub axis: Vec3,
    /// The direction from the centre to the point at `u = v = 0`.
    pub x_axis: Vec3,
}

/// `R(u, v) = centre + (X cos u + Y sin u) (a + b cos v) + b axis sin v`, with `a` the major
/// and `b` the minor radius, `X = x_axis` and `Y = axis x X`.
#[derive(Clone, Debug, PartialEq)]
pub struct Torus {
    /// The centre.
    pub centre: Vec3,
    /// The direction of the axis.
    pub axis: Vec3,
    /// The radius `a` of the circle through the tube's centres, in metres.
    pub major_radius: f64,
    /// The radius `b` of the tube, in metres.
    pub minor_radius: f64,
    /// The direction from the centre to the points at `u = 0`.
    pub x_axis: Vec3,
}

/// A rolling-ball blend: a ball touching both `surfaces`, its centre on `spine`. `u` is the
/// spine's parameter; `v` runs from 0 where the ball touches the first surface to 1 where it
/// touches the second (the other way when the spine's sense is negative), in proportion to the
/// angle around the ball.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendedEdge {
    /// `R` rolling ball, `E` cliff edge; `R` when unset.
    pub blend_type: u8,
    /// The two supporting surfaces; `None` where the pointer does not reach a surface.
    pub surfaces: [Option<SurfaceId>; 2],
    /// The curve the ball's centre follows, when set.
    pub spine: Option<CurveId>,
    /// The offsets applied to the supporting surfaces, along their normals with their senses.
    pub range: [f64; 2],
    /// The node's `thumb_weight` for each side, as stored; `None` when unset.
    pub thumb_weight: [Option<f64>; 2],
    /// The node's `boundary` surfaces for each side; `None` where the pointer does not reach a
    /// surface.
    pub boundary: [Option<SurfaceId>; 2],
    /// The node's `start` LIMIT, when set.
    pub start: Option<Limit>,
    /// The node's `end` LIMIT, when set.
    pub end: Option<Limit>,
}

/// A construction surface meeting supporting surface `1 - boundary` of `blend` along the blend's
/// boundary. The reference does not define its shape.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendBound {
    /// The side of the blend, 0 or 1, as stored; `None` when unset.
    pub boundary: Option<i64>,
    /// The blend surface, when set.
    pub blend: Option<SurfaceId>,
}

/// `surface` moved by `offset` along its normal, taking its sense into account, with its
/// parametrisation.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetSurface {
    /// `V` valid, `I` invalid, `U` unchecked.
    pub check: Option<u8>,
    /// The node's `true_offset`, as stored; nothing in the model uses it.
    pub true_offset: Option<bool>,
    /// The base surface, when set.
    pub surface: Option<SurfaceId>,
    /// The distance from the base surface, in metres.
    pub offset: f64,
    /// The node's `scale`, as stored; evaluation does not use it.
    pub scale: Option<f64>,
}

/// A NURBS surface with its auxiliary data.
#[derive(Clone, Debug, PartialEq)]
pub struct BSurface {
    /// The spline, from the node's NURBS_SURF.
    pub nurbs: NurbsSurface,
    /// The node's SURFACE_DATA, when set.
    pub data: Option<SurfaceData>,
}

/// SURFACE_DATA: the parameter ranges before and after Parasolid extended a B-surface, and the
/// helical form.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceData {
    /// The `u` range before extension, when set.
    pub original_u: Option<[f64; 2]>,
    /// The `v` range before extension, when set.
    pub original_v: Option<[f64; 2]>,
    /// The `u` range after extension, when set.
    pub extended_u: Option<[f64; 2]>,
    /// The `v` range after extension, when set.
    pub extended_v: Option<[f64; 2]>,
    /// `self_int`, with the codes of [`BCurve::self_int`].
    pub self_int: Option<i64>,
    /// `original_u_start`, `original_u_end`, `original_v_start`, `original_v_end`, then the four
    /// `extended_` ones: `D` degenerate, `P` periodic, `B` bounded, `C` closed, `?` unset.
    pub boundary_kinds: [Option<u8>; 8],
    /// The node's `analytic_form_type` character, as stored.
    pub analytic_form_type: Option<u8>,
    /// The helical form, when `analytic_form` is a HELIX_SU_FORM.
    pub helix: Option<HelixSurfaceForm>,
}

/// `R(u, v) = C(u) + v sweep`, with `C` the section curve.
#[derive(Clone, Debug, PartialEq)]
pub struct SweptSurface {
    /// The section curve `C`, whose parameter is `u`; `None` when unset.
    pub section: Option<CurveId>,
    /// A unit vector.
    pub sweep: Vec3,
    /// The node's `scale`, as stored; evaluation does not use it.
    pub scale: Option<f64>,
}

/// `R(u, v) = Z(u) + (C(u) - Z(u)) cos v + axis x (C(u) - Z(u)) sin v`, with `C` the profile and
/// `Z(u)` its projection on the axis through `base`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpunSurface {
    /// The profile curve `C`, whose parameter is `u`; `None` when unset.
    pub profile: Option<CurveId>,
    /// A point on the axis.
    pub base: Vec3,
    /// The direction of the axis.
    pub axis: Vec3,
    /// Where the profile meets the axis at the low end of `u`, if it does.
    pub start: Option<Vec3>,
    /// Where the profile meets the axis at the high end of `u`, if it does.
    pub end: Option<Vec3>,
    /// The profile parameter at `start`, which bounds `u`; unbounded when `None`.
    pub start_param: Option<f64>,
    /// The profile parameter at `end`, which bounds `u`; unbounded when `None`.
    pub end_param: Option<f64>,
    /// The node's `x_axis`, when set; evaluation does not use it.
    pub x_axis: Option<Vec3>,
    /// The node's `scale`, as stored; evaluation does not use it.
    pub scale: Option<f64>,
}

/// A POINT node: a position, such as a vertex's.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// The point's node index.
    pub id: PointId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// The position.
    pub position: Vec3,
}

/// `x' = (rotation x + translation) scale`.
#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    /// The transform's node index.
    pub id: TransformId,
    /// The file's `node_id` field, an identifier apart from the node index [`id`](Self::id);
    /// `None` when unset.
    pub node_id: Option<i64>,
    /// By rows.
    pub rotation: [[f64; 3]; 3],
    /// The translation, in metres before `scale`.
    pub translation: Vec3,
    /// The scale factor; 1 when unset.
    pub scale: f64,
    /// Bits: 1 translation, 2 rotation, 4 scaling, 8 reflection, 16 general affine.
    pub flag: Option<i64>,
    /// The node's `perspective_vector`, when set; [`apply`](Self::apply) does not use it.
    pub perspective: Option<Vec3>,
}

impl Transform {
    /// The image of the point `p`: `(rotation p + translation) scale`.
    pub fn apply(&self, p: Vec3) -> Vec3 {
        let r = &self.rotation;
        let rotated = [vec::dot(r[0], p), vec::dot(r[1], p), vec::dot(r[2], p)];
        vec::scale(vec::add(rotated, self.translation), self.scale)
    }

    /// The transform applied to a direction: rotation and scale, without translation.
    pub fn apply_vector(&self, d: Vec3) -> Vec3 {
        let r = &self.rotation;
        vec::scale(
            [vec::dot(r[0], d), vec::dot(r[1], d), vec::dot(r[2], d)],
            self.scale,
        )
    }
}
