/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::ChordLeaf;
use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Isometry;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Revolution as Turned;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::geometry::meet::Ranged;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;

type VertexKey = BatchRef<golf_core::geometry::Vertex>;
type EdgeKey = BatchRef<golf_core::geometry::Edge>;
type FaceKey = BatchRef<golf_core::geometry::Face>;
type Coedge = golf_core::geometry::Coedge<EdgeKey>;

use crate::OpError;
use crate::cap;
use crate::cap::Caps;
use crate::cap::EndFaces;
use crate::check::Empty;
use crate::check::checked;
use crate::orient;

/// How near the axis, relative to the profile's size, rounding may leave a point that is on it.
const ON_AXIS: f64 = 1e-12;
/// Maximum adaptive leaf halvings when bounding a profile curve's signed distance from the axis.
const MAX_REVOLVE_HALVINGS: usize = 16;
/// Residual dense sub-samples on a tiny unresolved leaf that hits the halving budget.
const RESIDUAL_REVOLVE_SAMPLES: usize = 16;

/// Witness and conservative bounds for signed distance `(p - axis.origin) · normal` along a curve.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DistanceRange {
    pub(crate) witness_min: f64,
    pub(crate) witness_max: f64,
    pub(crate) bound_min: f64,
    pub(crate) bound_max: f64,
    pub(crate) proven: bool,
}

/// Signed distance `(p - axis.origin) · normal` witnesses and bounds over `pcurve.domain()`.
pub(crate) fn signed_distance_range(
    pcurve: &Pcurve,
    axis: &Axis,
    normal: Vector2,
    near: f64,
) -> DistanceRange {
    let (dom_lo, dom_hi) = pcurve.domain();
    let (lo, hi) = (dom_lo.0.min(dom_hi.0), dom_lo.0.max(dom_hi.0));
    let dist = |p: Point2| (p - axis.origin).dot(normal);
    let d0 = dist(pcurve.point(Umm(lo)).0);
    let d1 = dist(pcurve.point(Umm(hi)).0);
    match pcurve.curve() {
        Curve::Line(_) => {
            let (mn, mx) = (d0.min(d1), d0.max(d1));
            DistanceRange {
                witness_min: mn,
                witness_max: mx,
                bound_min: mn,
                bound_max: mx,
                proven: true,
            }
        }
        Curve::Circle(circle) => {
            let iso = pcurve.isometry();
            let centre = iso * Point2::ZERO;
            let dc = dist(centre);
            let r = circle.radius();
            let x_dir = iso.rotation() * Vector2::X;
            let y_dir = iso.rotation() * Vector2::Y;
            let theta_max = real::atan2(y_dir.dot(normal), x_dir.dot(normal));
            let origin = pcurve.origin();
            let sign = circle.arc().signum();
            let a0 = sign * (lo - origin) / r;
            let a1 = sign * (hi - origin) / r;
            let (a_lo, a_hi) = (a0.min(a1), a0.max(a1));
            let in_arc = |theta: f64| -> bool {
                let k = ((a_lo - theta) / TAU).ceil();
                let cand = theta + k * TAU;
                cand <= a_hi
            };
            let mut mn = d0.min(d1);
            let mut mx = d0.max(d1);
            if in_arc(theta_max) {
                mx = mx.max(dc + r);
                mn = mn.min(dc + r);
            }
            if in_arc(theta_max + PI) {
                mn = mn.min(dc - r);
                mx = mx.max(dc - r);
            }
            DistanceRange {
                witness_min: mn,
                witness_max: mx,
                bound_min: mn,
                bound_max: mx,
                proven: true,
            }
        }
        _ => {
            let mut witness_min = d0.min(d1);
            let mut witness_max = d0.max(d1);
            let ranged = Ranged::new(pcurve, (lo, hi));
            let Some(leaves) = ranged.proven_leaves() else {
                let leaves = ranged.leaves();
                let mut est_min = witness_min;
                let mut est_max = witness_max;
                for leaf in leaves {
                    for p in [
                        leaf.ends[0],
                        leaf.ends[1],
                        pcurve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5)).0,
                    ] {
                        let d = dist(p);
                        witness_min = witness_min.min(d);
                        witness_max = witness_max.max(d);
                    }
                    let e_min = dist(leaf.ends[0]).min(dist(leaf.ends[1])) - leaf.bounds.sag;
                    let e_max = dist(leaf.ends[0]).max(dist(leaf.ends[1])) + leaf.bounds.sag;
                    est_min = est_min.min(e_min);
                    est_max = est_max.max(e_max);
                }
                for k in 1..RESIDUAL_REVOLVE_SAMPLES {
                    let u = lo + (hi - lo) * k as f64 / RESIDUAL_REVOLVE_SAMPLES as f64;
                    let d = dist(pcurve.point(Umm(u)).0);
                    witness_min = witness_min.min(d);
                    witness_max = witness_max.max(d);
                }
                return DistanceRange {
                    witness_min,
                    witness_max,
                    bound_min: est_min.min(witness_min),
                    bound_max: est_max.max(witness_max),
                    proven: false,
                };
            };

            let mut stack: Vec<(ChordLeaf<Vector2>, usize)> =
                leaves.iter().rev().map(|&l| (l, 0)).collect();
            for leaf in leaves {
                let da = dist(leaf.ends[0]);
                let db = dist(leaf.ends[1]);
                witness_min = witness_min.min(da).min(db);
                witness_max = witness_max.max(da).max(db);
            }
            let mut bound_min = f64::INFINITY;
            let mut bound_max = f64::NEG_INFINITY;
            while let Some((leaf, depth)) = stack.pop() {
                let da = dist(leaf.ends[0]);
                let db = dist(leaf.ends[1]);
                witness_min = witness_min.min(da).min(db);
                witness_max = witness_max.max(da).max(db);
                let l_min = da.min(db) - leaf.bounds.sag;
                let l_max = da.max(db) + leaf.bounds.sag;

                if witness_min < -near && witness_max > near {
                    bound_min = bound_min.min(l_min).min(witness_min);
                    bound_max = bound_max.max(l_max).max(witness_max);
                    break;
                }
                let ambiguous_neg = l_min < -near && witness_min >= -near;
                let ambiguous_pos = l_max > near && witness_max <= near;
                if (ambiguous_neg || ambiguous_pos)
                    && depth < MAX_REVOLVE_HALVINGS
                    && let Some(children) =
                        golf_core::geometry::meet::proven_children(pcurve, leaf.domain)
                {
                    for child in children.into_iter().rev() {
                        stack.push((child, depth + 1));
                    }
                    continue;
                }
                if ambiguous_neg || ambiguous_pos {
                    // Budget hit with conservative bound still extending past `±near`: densely
                    // probe the narrow residual leaf and keep conservative bounds honest so an
                    // unresolved excursion is never silently accepted as tangent.
                    let (a, b) = leaf.domain;
                    for k in 1..RESIDUAL_REVOLVE_SAMPLES {
                        let u = a + (b - a) * k as f64 / RESIDUAL_REVOLVE_SAMPLES as f64;
                        let d = dist(pcurve.point(Umm(u)).0);
                        witness_min = witness_min.min(d);
                        witness_max = witness_max.max(d);
                    }
                }
                bound_min = bound_min.min(l_min);
                bound_max = bound_max.max(l_max);
            }
            DistanceRange {
                witness_min,
                witness_max,
                bound_min: bound_min.min(witness_min),
                bound_max: bound_max.max(witness_max),
                proven: true,
            }
        }
    }
}

/// A line in a sketch's plane.
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    /// A point on the line, in the sketch's coordinates, in millimetres.
    pub origin: Point2,
    /// The line's direction, in the sketch's coordinates.
    pub direction: Vector2,
}

/// Refuses a region with no curves or with a loop that is not closed, and a chain that is closed,
/// has no curves or meets itself.
pub(crate) fn check_profile(profile: Profile<'_>) -> Result<(), OpError> {
    match profile {
        Profile::Region(region) if region.outer.curves.is_empty() => {
            Err(OpError::Invalid("a region with no curves"))
        }
        Profile::Region(_)
            if profile
                .wires()
                .iter()
                .any(|w| !w.closed || w.curves.is_empty()) =>
        {
            Err(OpError::Invalid(
                "profile loops must be closed and have curves",
            ))
        }
        Profile::Region(_) => Ok(()),
        Profile::Chain(chain) => crate::extrude::profile::check_chain(chain),
    }
}

/// A profile's place about an axis in its plane, which it lies on one side of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AxisFrame {
    pub(crate) plane: golf_spaces::Rigid<Isometry<3>>,
    /// z along the axis, x across it towards the profile, in the sketch's plane.
    pub(crate) frame: golf_spaces::Rigid<Isometry<3>>,
    pub(crate) axis: Axis,
    /// The axis's unit direction, in the sketch's coordinates.
    pub(crate) direction: Vector2,
    /// The unit direction across the axis towards the profile, in the sketch's coordinates.
    pub(crate) across: Vector2,
    /// How near the axis a point is taken to be on it.
    pub(crate) near: f64,
    /// Proven bounds on the profile's distance from the axis, towards `across`.
    pub(crate) distance: [f64; 2],
}

/// A profile point's distance from the axis and height along it.
pub(crate) type Meridian = (f64, f64);

impl AxisFrame {
    /// The frame of `wires`, on the plane `plane` places, about `axis`.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] where the axis has no direction or the wires lie on both sides of
    /// it, and [`OpError::Geometry`] where the frame cannot be made.
    pub(crate) fn new(
        wires: &[&Wire],
        plane: golf_spaces::Rigid<Isometry<3>>,
        axis: Axis,
    ) -> Result<Self, OpError> {
        let direction = axis
            .direction
            .try_normalize_over(f64::MIN_POSITIVE)
            .ok_or(OpError::Invalid("an axis needs a direction"))?;
        let normal = Vector2::new(direction.y, -direction.x);
        let size = wires
            .iter()
            .flat_map(|w| &w.curves)
            .map(|c| {
                let (lo, hi) = c.pcurve.domain();
                let ends_max = [lo, hi]
                    .into_iter()
                    .map(|u| (c.pcurve.point(u).0 - axis.origin).length())
                    .fold(0., f64::max);
                let ranged = Ranged::new(&c.pcurve, (lo.0, hi.0));
                let aabb_max = ranged.aabb().map_or(0., |b| {
                    [
                        Point2::new(b.min.x, b.min.y),
                        Point2::new(b.min.x, b.max.y),
                        Point2::new(b.max.x, b.min.y),
                        Point2::new(b.max.x, b.max.y),
                    ]
                    .into_iter()
                    .map(|p| (p - axis.origin).length())
                    .fold(0., f64::max)
                });
                ends_max.max(aabb_max)
            })
            .fold(0., f64::max);
        // A point within the tolerance of the vertices made there, or of rounding, is on the axis.
        let near = BASE_TOLERANCE.max(ON_AXIS * size);
        // The side of the axis the region is on, from proven distance ranges along all its curves.
        let mut witness_min = f64::INFINITY;
        let mut witness_max = f64::NEG_INFINITY;
        let mut bound_min = f64::INFINITY;
        let mut bound_max = f64::NEG_INFINITY;
        for c in wires.iter().flat_map(|w| &w.curves) {
            let r = signed_distance_range(&c.pcurve, &axis, normal, near);
            witness_min = witness_min.min(r.witness_min);
            witness_max = witness_max.max(r.witness_max);
            bound_min = bound_min.min(r.bound_min);
            bound_max = bound_max.max(r.bound_max);
            if witness_min < -near && witness_max > near {
                return Err(OpError::Invalid("a region on both sides of the axis"));
            }
        }
        let sign = if witness_min.abs() > witness_max.abs() {
            -1.
        } else if witness_max.abs() > witness_min.abs() {
            1.
        } else if bound_min < -near && bound_max <= near {
            -1.
        } else {
            1.
        };
        let (opposite_bound, distance) = match sign > 0. {
            true => (bound_min, [bound_min, bound_max]),
            false => (-bound_max, [-bound_max, -bound_min]),
        };
        if opposite_bound < -near {
            return Err(OpError::Invalid("a region on both sides of the axis"));
        }
        let across = normal * sign;
        let to_3d = |v: Vector2| plane.rotation() * Vector3::new(v.x, v.y, 0.);
        let origin = plane * Point3::new(axis.origin.x, axis.origin.y, 0.);
        let frame =
            golf_spaces::Rigid::new(isometry_from_axes(origin, to_3d(direction), to_3d(across))?)?;
        Ok(Self {
            plane,
            frame,
            axis,
            direction,
            across,
            near,
            distance,
        })
    }

    pub(crate) fn meridian(&self, p: Point2) -> Meridian {
        let d = p - self.axis.origin;
        (d.dot(self.across), d.dot(self.direction))
    }

    /// The frame raised to height `h` along the axis.
    pub(crate) fn at_height(&self, h: f64) -> Result<golf_spaces::Rigid<Isometry<3>>, OpError> {
        Ok(self
            .frame
            .translated(self.frame.transform_vector(Vector3::Z * h))?)
    }

    /// The turn about the axis by `angle`.
    pub(crate) fn turned(&self, angle: f64) -> Result<golf_spaces::Rigid<Isometry<3>>, OpError> {
        let axis = (self.frame.rotation() * Vector3::Z).normalize();
        let rotation = real::rotation3(axis, angle);
        let o = self.frame.translation();
        Ok(golf_spaces::Rigid::new(Isometry3::from_parts(
            o - rotation * o,
            rotation,
        ))?)
    }

    pub(crate) fn point(&self, p: Point2) -> Point3 {
        self.plane * Point3::new(p.x, p.y, 0.)
    }

    /// The profile curve as an edge, placed by `placed` after the sketch's plane: a curve of its
    /// own, with the same `u`, so that the faces it sweeps can fit their pcurves to it.
    pub(crate) fn meridian_edge(
        &self,
        edit: &mut Batch<'_>,
        placed: golf_spaces::Rigid<Isometry<3>>,
        c: &WireCurve,
        ends: [VertexKey; 2],
    ) -> Result<EdgeKey, OpError> {
        let curve = c.pcurve.curve().in_xy_plane()?;
        let isometry = c.pcurve.isometry();
        let turn = real::angle2(isometry.rotation());
        let shift = isometry.translation();
        let lifted = Isometry3::from_parts(
            Vector3::new(shift.x, shift.y, 0.),
            real::rotation3(Vector3::Z, turn),
        );
        let curve = SpaceCurve::free(
            curve,
            placed
                .compose(self.plane)?
                .compose(golf_spaces::Rigid::new(lifted)?)?,
        );
        Ok(edit.add_placed_edge(
            &curve,
            (Umm(0.), Umm(c.pcurve.span())),
            ends,
            BASE_TOLERANCE,
        )?)
    }

    /// 1 where the axis's direction is anticlockwise from `across` in the sketch's plane, else -1:
    /// then a profile in the plane of distance from the axis and height along it is a mirror image.
    pub(crate) fn height_sign(&self) -> f64 {
        let turn = self.across.x * self.direction.y - self.across.y * self.direction.x;
        turn.signum()
    }

    /// The frame a [`Turned`] surface is placed by: [`Self::frame`], turned over about `across`
    /// where [`Self::height_sign`] is negative, so that the profile in it is not a mirror image.
    pub(crate) fn turned_frame(&self) -> Result<golf_spaces::Rigid<Isometry<3>>, OpError> {
        if self.height_sign() > 0. {
            return Ok(self.frame);
        }
        let over = Isometry3::from_parts(Vector3::ZERO, real::rotation3(Vector3::X, PI));
        Ok(self.frame.compose(golf_spaces::Rigid::new(over)?)?)
    }

    /// The placement of the profile curve in the xz plane of [`Self::turned_frame`].
    pub(crate) fn profile_placement(
        &self,
        c: &WireCurve,
    ) -> Result<golf_spaces::Rigid<Isometry<2>>, OpError> {
        let isometry = c.pcurve.isometry();
        let (rho, h) = self.meridian(isometry * Point2::ZERO);
        let turn = real::angle2(isometry.rotation()) - real::atan2(self.across.y, self.across.x);
        Ok(golf_spaces::Rigid::new(
            golf_spaces::Isometry2::from_parts(
                Vector2::new(rho, self.height_sign() * h),
                golf_spaces::Rotation2::from_angle(turn),
            ),
        )?)
    }
}

/// The part `region`, on the plane `plane` places, sweeps turning about `axis` by `angle` radians,
/// anticlockwise about the axis's direction: all the way round for `TAU` or more. The region must
/// lie on one side of the axis. Every face has its pcurves from construction.
///
/// # Errors
///
/// [`OpError::Invalid`] when `angle` is not positive and finite, `axis` has no direction, or the
/// region is on both sides of the axis. The same when the region has a loop that is not closed or
/// has no curves. [`OpError::Unsupported`] when a curve's tangent jumps, or a torus would cross its
/// axis. [`OpError::Geometry`] when `plane` is not a rigid transform.
/// [`OpError::EmptyResult`] when the result has no faces. [`OpError::InvalidResult`],
/// [`OpError::InsideOut`], [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result
/// is not valid; the first three come in [`OpError::Context`]. [`OpError::Opened`] when the result
/// would leave a body open. Other errors when the faces cannot be built.
pub fn revolve(
    region: &Region,
    plane: &Isometry<3>,
    axis: Axis,
    angle: f64,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = build_revolve(
        region.into(),
        golf_spaces::Rigid::new(*plane)?,
        axis,
        angle,
        Caps::On,
    )?;
    checked(operation, Empty::Refused)
}

/// The faces of [`revolve`] that a region's or a chain's curves sweep, without the region at the
/// start and end of the turn: a part of sheets, one for each set of faces that join. All the way
/// round, a region's sheets are closed. Refuses what [`revolve`] refuses, and a chain that is
/// closed or meets itself.
///
/// # Errors
///
/// [`OpError::Invalid`] when `angle` is not positive and finite, `axis` has no direction, or the
/// profile is on both sides of the axis. The same when a region has a loop that is not closed or
/// has no curves. The same when a chain is closed, has no curves or meets itself.
/// [`OpError::Unsupported`] when a curve's tangent jumps, or a torus would cross its axis.
/// [`OpError::Geometry`] when `plane` is not a rigid transform. [`OpError::EmptyResult`] when the
/// result has no faces. [`OpError::InvalidResult`], [`OpError::InsideOut`],
/// [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result is not valid; the first
/// three come in [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// Other errors when the faces cannot be built.
pub fn revolve_open(
    profile: Profile<'_>,
    plane: &Isometry<3>,
    axis: Axis,
    angle: f64,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = build_revolve(
        profile,
        golf_spaces::Rigid::new(*plane)?,
        axis,
        angle,
        Caps::Off,
    )?;
    crate::sheets::opened(operation)
}

/// The operation that makes the revolution, and its caps where `caps` is on and the turn is not
/// whole. A chain is never capped.
pub(crate) fn build_revolve(
    profile: Profile<'_>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    axis: Axis,
    angle: f64,
    caps: Caps,
) -> Result<(Operation, EndFaces), OpError> {
    if !angle.is_finite() || angle <= 0. {
        return Err(OpError::Invalid("a revolution needs a positive angle"));
    }
    check_profile(profile)?;
    let axes = AxisFrame::new(&profile.wires(), plane, axis)?;
    let mut operation = Operation::construction()?;
    let ends = cap::build_ends(&mut operation, |edit| {
        let mut r = Revolution {
            edit,
            axes,
            angle: angle.min(TAU),
            whole: angle >= TAU,
            caps,
        };
        match profile {
            Profile::Region(region) => r.region(region),
            Profile::Chain(chain) => {
                let mut faces = Vec::new();
                r.wire(chain, &mut faces)?;
                cap::chain_body(r.edit, faces)
            }
        }
    })?;
    Ok((operation, ends))
}

struct Revolution<'e, 'b> {
    edit: &'e mut Batch<'b>,
    axes: AxisFrame,
    angle: f64,
    whole: bool,
    caps: Caps,
}

/// The pcurves of the edges round one side face of a revolution.
struct SidePcurves {
    /// The profile curve where the sweep starts.
    first: Pcurve,
    /// The profile curve where the sweep ends.
    last: Pcurve,
    /// The arcs swept by the profile curve's start and end.
    arcs: [Result<Pcurve, OpError>; 2],
}

impl Revolution<'_, '_> {
    /// The faces a region sweeps, and its caps where they are on and the turn is not whole, which
    /// are returned.
    fn region(&mut self, region: &Region) -> Result<[Vec<FaceKey>; 2], OpError> {
        let start_cap = orient::plane(self.axes.plane);
        let end_cap = orient::plane(self.axes.turned(self.angle)?.compose(self.axes.plane)?);
        let mut faces = Vec::new();
        let (mut start_loops, mut end_loops) = (Vec::new(), Vec::new());
        let mut voids = Vec::new();
        for (index, wire) in std::iter::once(&region.outer)
            .chain(&region.holes)
            .enumerate()
        {
            if self.whole && index > 0 {
                let mut inner = Vec::new();
                self.wire(wire, &mut inner)?;
                voids.push(self.edit.add_shell(inner)?);
                continue;
            }
            let (s, e) = self.wire(wire, &mut faces)?;
            start_loops.push(s);
            end_loops.push(e);
        }
        let mut ends = [Vec::new(), Vec::new()];
        if !self.whole && self.caps == Caps::On {
            // Turning anticlockwise about the axis, the sweep leaves the start cap backwards and
            // the end cap forwards; the region's loops run anticlockwise about the plane's normal.
            let normal = self.axes.plane.rotation() * Vector3::Z;
            let turning = self.axes.frame.rotation() * Vector3::Y;
            let end_normal = self.axes.turned(self.angle)?.rotation() * normal;
            let end_turning = self.axes.turned(self.angle)?.rotation() * turning;
            for (end, (loops, surface, out, n)) in ends.iter_mut().zip([
                (start_loops, start_cap, -turning, normal),
                (end_loops, end_cap, end_turning, end_normal),
            ]) {
                let up = out.dot(n) > 0.;
                let loops = match up {
                    true => loops,
                    false => loops.into_iter().map(orient::reversed).collect(),
                };
                let face = self
                    .edit
                    .add_placed_face(&surface, up, loops, BASE_TOLERANCE)?;
                faces.push(face);
                end.push(face);
            }
        }
        let bounding = self.edit.add_shell(faces)?;
        self.edit.add_body(bounding, voids, None)?;
        Ok(ends)
    }

    fn wire(
        &mut self,
        wire: &Wire,
        faces: &mut Vec<FaceKey>,
    ) -> Result<(Vec<Coedge>, Vec<Coedge>), OpError> {
        let curves = &wire.curves;
        let corners = cap::corner_points(wire);
        let count = corners.len();
        // A closed wire of one curve.
        let single = wire.closed && curves.len() == 1;
        // Each corner's vertex holds the gap the sketch's join left there.
        let tolerances = cap::corner_tolerances(wire);
        let end = self.axes.turned(self.angle)?;
        let axial = curves
            .iter()
            .enumerate()
            .map(|(j, c)| {
                let range = signed_distance_range(
                    &c.pcurve,
                    &self.axes.axis,
                    self.axes.across,
                    self.axes.near,
                );
                [corners[j], corners[(j + 1) % count]]
                    .iter()
                    .all(|&p| self.axes.meridian(p).0.abs() <= self.axes.near)
                    && range.proven
                    && range.bound_min.abs().max(range.bound_max.abs()) <= self.axes.near
            })
            .collect::<Vec<_>>();
        // A curve on the axis sweeps no face, and bounds only the caps.
        let skipped = axial
            .iter()
            .map(|&on_axis| on_axis && (self.whole || self.caps == Caps::Off))
            .collect::<Vec<_>>();
        // The curves that start and end at corner `k`.
        let touching = |k: usize| {
            let before = match (k, wire.closed) {
                (0, true) => Some(curves.len() - 1),
                (0, false) => None,
                _ => Some(k - 1),
            };
            before.into_iter().chain((k < curves.len()).then_some(k))
        };
        // Each corner's vertex where the sweep starts and where it ends, the same on the axis, and
        // the arc or circle it sweeps off the axis. A corner that only skipped curves touch has
        // none.
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        let mut arcs = Vec::new();
        for (k, (&p, &tolerance)) in corners.iter().zip(&tolerances).enumerate() {
            let (rho, h) = self.axes.meridian(p);
            let on_axis = rho.abs() <= self.axes.near;
            if (self.whole && (on_axis || single)) || touching(k).all(|j| skipped[j]) {
                starts.push(None);
                ends.push(None);
                arcs.push(None);
                continue;
            }
            let a = self.edit.add_vertex(self.axes.point(p), tolerance)?;
            let b = match on_axis || self.whole {
                true => a,
                false => self.edit.add_vertex(end * self.axes.point(p), tolerance)?,
            };
            starts.push(Some(a));
            ends.push(Some(b));
            // A wire of one closed curve sweeps a face bounded by that curve alone: an arc at its
            // corner would be a seam.
            arcs.push(match on_axis || single {
                true => None,
                false => {
                    let circle = Circle::new(rho, rho * self.angle)?;
                    let curve = SpaceCurve::free(Curve::Circle(circle), self.axes.at_height(h)?);
                    Some(self.edit.add_placed_edge(
                        &curve,
                        (Umm(0.), Umm(rho * self.angle)),
                        [a, b],
                        BASE_TOLERANCE,
                    )?)
                }
            });
        }
        let (mut start_loop, mut end_loop) = (Vec::new(), Vec::new());
        for (j, c) in curves.iter().enumerate() {
            let (s, t) = (j, (j + 1) % count);
            let (cs, ce) = match c.reversed {
                false => (s, t),
                true => (t, s),
            };
            let on_axis = axial[j];
            if skipped[j] {
                continue;
            }
            let pair = |keys: &[Option<VertexKey>]| match (keys[cs], keys[ce]) {
                (Some(a), Some(b)) => [a, b],
                _ => unreachable!(
                    "in a partial revolution a corner has no vertex only where every curve at it \
                     is skipped, and this curve is not"
                ),
            };
            // The profile curve where the sweep starts and ends; one edge where it is on the axis.
            let meridians = match self.whole {
                true => None,
                false => {
                    let identity = golf_spaces::Rigid::IDENTITY;
                    let first = self
                        .axes
                        .meridian_edge(self.edit, identity, c, pair(&starts))?;
                    let last = match on_axis {
                        true => first,
                        false => self.axes.meridian_edge(self.edit, end, c, pair(&ends))?,
                    };
                    // On both caps the profile curve is the sketch's own.
                    let known = Some(Arc::new(c.pcurve.clone()));
                    start_loop.push(Coedge::new(first, c.reversed).with_pcurve(known.clone()));
                    end_loop.push(Coedge::new(last, c.reversed).with_pcurve(known));
                    Some((first, last))
                }
            };
            if on_axis {
                continue;
            }
            faces.push(self.face(c, meridians, [arcs[s], arcs[t]], single)?);
        }
        Ok((start_loop, end_loop))
    }

    /// The surface a profile curve sweeps.
    fn surface(&self, c: &WireCurve) -> Result<Surface, OpError> {
        let span = c.pcurve.span();
        let (a, b) = (
            self.axes.meridian(c.pcurve.point(Umm(0.)).0),
            self.axes.meridian(c.pcurve.point(Umm(span)).0),
        );
        Ok(match c.pcurve.curve() {
            Curve::Line(_) if (a.1 - b.1).abs() <= self.axes.near => Surface::Plane(Plane),
            Curve::Line(_) if (a.0 - b.0).abs() <= self.axes.near => {
                Surface::Cylinder(Cylinder::new(a.0)?)
            }
            Curve::Line(_) => {
                // Placed at the height of the end further from the axis: see `height`.
                let rho = a.0.max(b.0);
                let half_angle = real::atan((b.0 - a.0) / (b.1 - a.1));
                Surface::Cone(Cone::new(rho, half_angle)?)
            }
            Curve::Circle(circle) => {
                let centre = self.axes.meridian(c.pcurve.isometry() * Point2::ZERO);
                match centre.0.abs() <= self.axes.near {
                    true => Surface::Sphere(Sphere::new(circle.radius())?),
                    false if centre.0 > circle.radius() => {
                        Surface::Torus(Torus::new(centre.0, circle.radius())?)
                    }
                    false => return Err(OpError::Unsupported("a torus crossing its axis")),
                }
            }
            // A profile whose tangent jumps would turn into a face with a crease.
            profile
                if profile
                    .derivative_breaks()
                    .iter()
                    .any(|&(_, continuity)| continuity < 1) =>
            {
                return Err(OpError::Unsupported("revolving curves whose tangent jumps"));
            }
            profile => Surface::Revolution(Box::new(Turned::from_placed(
                profile.clone(),
                self.axes.profile_placement(c)?,
            )?)),
        })
    }

    /// The height the surface of a profile curve is placed at.
    fn height(&self, c: &WireCurve) -> f64 {
        let span = c.pcurve.span();
        let (a, b) = (
            self.axes.meridian(c.pcurve.point(Umm(0.)).0),
            self.axes.meridian(c.pcurve.point(Umm(span)).0),
        );
        match c.pcurve.curve() {
            Curve::Circle(_) => self.axes.meridian(c.pcurve.isometry() * Point2::ZERO).1,
            Curve::Line(_) if (a.1 - b.1).abs() <= self.axes.near => a.1,
            Curve::Line(_) if (a.0 - b.0).abs() <= self.axes.near => 0.,
            _ => match a.0 >= b.0 {
                true => a.1,
                false => b.1,
            },
        }
    }

    /// The pcurves on the surface `geometry` that profile curve `c` sweeps: of the profile curve
    /// where the sweep starts and ends, and of the arcs swept by the curve's start and end. An end
    /// on the axis sweeps no arc, and its pcurve is an error.
    fn pcurves(&self, c: &WireCurve, geometry: &Surface) -> Result<SidePcurves, OpError> {
        let span = c.pcurve.span();
        let ends = [0., span].map(|t| self.axes.meridian(c.pcurve.point(Umm(t)).0));
        // `u` per radian turned, and `v` at each end of the profile curve.
        let (scale, v) = match (geometry, c.pcurve.curve()) {
            (Surface::Plane(_), _) => (None, [0.; 2]),
            (Surface::Sphere(_) | Surface::Torus(_), Curve::Circle(circle)) => {
                let r = circle.radius();
                let centre = self.axes.meridian(c.pcurve.isometry() * Point2::ZERO);
                let start = real::atan2(ends[0].1 - centre.1, ends[0].0 - centre.0);
                // The way the profile runs round its centre, seen with the distance from the axis
                // across and the height up.
                let tangent = c.pcurve.tangent(Umm(0.));
                let (across, up) = (
                    tangent.dot(self.axes.across),
                    tangent.dot(self.axes.direction),
                );
                let way = ((ends[0].0 - centre.0) * up - (ends[0].1 - centre.1) * across).signum();
                let scale = match geometry {
                    Surface::Torus(t) => t.major_radius(),
                    _ => r,
                };
                (Some(scale), [r * start, r * start + way * span])
            }
            (Surface::Cylinder(cylinder), _) => (
                Some(cylinder.radius()),
                ends.map(|(_, h)| h - self.height(c)),
            ),
            (Surface::Cone(cone), _) => {
                (Some(cone.u_scale()), ends.map(|(_, h)| h - self.height(c)))
            }
            // `v` is the profile's `u`; `u` runs backwards where the frame is turned over.
            (Surface::Revolution(turned), _) => {
                (Some(self.axes.height_sign() * turned.u_scale()), [0., span])
            }
            _ => unreachable!(
                "`surface` makes only planes, cylinders, cones, spheres, tori and revolutions"
            ),
        };
        let meridian = |turn: f64| {
            let [a, b] = match scale {
                None => {
                    let (sin, cos) = real::sin_cos(turn);
                    ends.map(|(rho, _)| Point2::new(rho * cos, rho * sin))
                }
                Some(k) => v.map(|v| Point2::new(k * turn, v)),
            };
            golf_surfacing::linear_pcurve((0., span), a, b)
        };
        let arcs = [0, 1].map(|i| {
            let rho = ends[i].0;
            let length = rho * self.angle;
            match scale {
                None => Ok(Pcurve::new(
                    Curve::Circle(Circle::new(rho, length)?),
                    golf_spaces::Rigid::IDENTITY,
                )),
                Some(k) => Ok(golf_surfacing::linear_pcurve(
                    (0., length),
                    Point2::new(0., v[i]),
                    Point2::new(k * self.angle, v[i]),
                )?),
            }
        });
        Ok(SidePcurves {
            first: meridian(0.)?,
            last: meridian(self.angle)?,
            arcs,
        })
    }

    /// The face a profile curve sweeps: bounded by the arcs its ends sweep and, unless the sweep
    /// goes all the way round, the curve where the sweep starts and ends.
    fn face(
        &mut self,
        c: &WireCurve,
        meridians: Option<(EdgeKey, EdgeKey)>,
        [arc_start, arc_end]: [Option<EdgeKey>; 2],
        closed: bool,
    ) -> Result<FaceKey, OpError> {
        let geometry = self.surface(c)?;
        let SidePcurves {
            first: first_pcurve,
            last: last_pcurve,
            arcs: [a, b],
        } = self.pcurves(c, &geometry)?;
        let placement = match geometry {
            Surface::Revolution(_) => self.axes.turned_frame()?,
            _ => self.axes.at_height(self.height(c))?,
        };
        let surface = Arc::new(Placed::new(geometry, placement));
        let coedge = |edge, reversed, pcurve: Pcurve| {
            Coedge::new(edge, reversed).with_pcurve(Some(Arc::new(pcurve)))
        };
        // The arcs at the profile curve's start and end, in the wire's order.
        let (arc_start_pcurve, arc_end_pcurve) = match c.reversed {
            false => (a, b),
            true => (b, a),
        };
        // Round the face: along the starting curve with the wire, round the arc at the wire's end,
        // back along the ending curve, back round the arc at its start. That runs about the
        // outward normal where turning goes the way of the plane's normal.
        let mut boundary = Vec::new();
        if let Some((first, _)) = meridians {
            boundary.push(coedge(first, c.reversed, first_pcurve));
        }
        if let Some(arc) = arc_end {
            boundary.push(coedge(arc, false, arc_end_pcurve?));
        }
        if let Some((_, last)) = meridians {
            boundary.push(coedge(last, !c.reversed, last_pcurve));
        }
        if let Some(arc) = arc_start {
            boundary.push(coedge(arc, true, arc_start_pcurve?));
        }
        // A closed profile curve bounds its face in a loop of its own at each end of the sweep.
        let mut loops = match (meridians, closed) {
            (Some(_), false) => vec![boundary],
            _ => boundary.into_iter().map(|c| vec![c]).collect(),
        };
        let normal = self.axes.plane.rotation() * Vector3::Z;
        let turning = self.axes.frame.rotation() * Vector3::Y;
        if turning.dot(normal) < 0. {
            loops = loops.into_iter().map(orient::reversed).collect();
        }
        let (middle, out) = orient::out_of_profile(self.axes.plane, c);
        let same = orient::same_sense(&surface, self.axes.point(middle), out)?;
        Ok(self
            .edit
            .add_placed_face(&surface, same, loops, BASE_TOLERANCE)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis_at_x(x0: f64) -> Axis {
        Axis {
            origin: Point2::new(x0, 0.),
            direction: Vector2::Y,
        }
    }

    #[test]
    fn signed_distance_range_handles_translated_axis_and_large_circle_arc() {
        const NEAR: f64 = 1e-6;
        // Axis is x = 2, direction +Y -> normal = (1, 0).
        let axis = axis_at_x(2.);
        let normal = Vector2::new(axis.direction.y, -axis.direction.x);

        // 270 deg circular arc of radius 1 centered at (2.6, 0) from +45 deg to +315 deg:
        // both endpoints sit at x = 2.6 + cos(45 deg) > 2 while the arc crosses x = 2 at 180 deg
        // (x = 1.6 -> signed distance -0.4).
        const EXTREMA_ROUNDING: f64 = 1e-12;
        let r = 1.0;
        let sweep = 1.5 * PI * r;
        let arc = Circle::new(r, sweep).expect("270 deg arc");
        let iso = golf_spaces::Rigid::new(golf_spaces::Isometry2::from_parts(
            Vector2::new(2.6, 0.),
            golf_spaces::Rotation2::from_angle(PI / 4.),
        ))
        .expect("rigid");
        let pcurve = Pcurve::new(Curve::Circle(arc), iso);
        let range = signed_distance_range(&pcurve, &axis, normal, NEAR);
        let expected_min = -0.4;
        let expected_max = 0.6 + core::f64::consts::FRAC_1_SQRT_2;
        assert!(range.proven);
        assert!(
            (range.witness_min - expected_min).abs() <= EXTREMA_ROUNDING
                && (range.witness_max - expected_max).abs() <= EXTREMA_ROUNDING,
            "expected [{expected_min}, {expected_max}], got {range:?}"
        );

        // Full 270 deg arc in a revolved Region must be rejected as crossing the axis!
        let p0 = pcurve.point(Umm(0.)).0;
        let p1 = pcurve.point(Umm(sweep)).0;
        let (seg, seg_iso) = golf_core::geometry::Line::between(&p1, &p0).expect("closing segment");
        let closing = Pcurve::new(
            Curve::Line(seg),
            golf_spaces::Rigid::new(seg_iso).expect("rigid"),
        );
        let region = Region {
            outer: Wire {
                curves: vec![
                    WireCurve {
                        pcurve,
                        reversed: false,
                    },
                    WireCurve {
                        pcurve: closing,
                        reversed: false,
                    },
                ],
                closed: true,
            },
            holes: Vec::new(),
        };
        let err = revolve(&region, &Isometry3::IDENTITY, axis, PI);
        assert!(
            err.is_err(),
            "revolving a >180 deg arc crossing the translated axis must be rejected"
        );
    }

    #[test]
    fn signed_distance_range_distinguishes_tangent_graze_from_narrow_excursion_and_off_axis() {
        const NEAR: f64 = 1e-4;
        let axis = axis_at_x(0.);
        let normal = Vector2::new(1., 0.);

        // 1. Quadratic NURBS tangent to the axis x = 0 at u = 0.5 (x >= 0 everywhere, minimum 0):
        // proven conservative bound stays >= -NEAR (tangent dome succeeds!).
        let quad_knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("knots");
        let tangent_nurbs = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                quad_knots.clone(),
                vec![
                    Point2::new(1., 0.),
                    Point2::new(-1., 0.5),
                    Point2::new(1., 1.),
                ],
                None,
            )
            .expect("parabola touching x=0"),
        )
        .expect("valid nurbs");
        let tangent_pc = Pcurve::new(Curve::Nurbs(tangent_nurbs), golf_spaces::Rigid::IDENTITY);
        let t_range = signed_distance_range(&tangent_pc, &axis, normal, NEAR);
        assert!(t_range.proven);
        assert!(
            t_range.bound_min >= -NEAR,
            "tangent parabola must have proven bound_min >= -NEAR, got {t_range:?}"
        );
        assert!(t_range.witness_max > NEAR);

        // 2. Narrow excursion dipping to x = -2 * NEAR at u = 0.25 (away from ends and midpoint):
        // must be caught as witness_min < -NEAR (rejected, distinct from in-tolerance graze!).
        let dip_knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.25, 0.5, 1., 1.], 1, false)
                .expect("knots");
        let dip_nurbs = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                dip_knots,
                vec![
                    Point2::new(1., 0.),
                    Point2::new(-2. * NEAR, 0.25),
                    Point2::new(1., 0.5),
                    Point2::new(1., 1.),
                ],
                None,
            )
            .expect("dip nurbs"),
        )
        .expect("valid nurbs");
        let dip_pc = Pcurve::new(Curve::Nurbs(dip_nurbs), golf_spaces::Rigid::IDENTITY);
        let d_range = signed_distance_range(&dip_pc, &axis, normal, NEAR);
        assert!(
            d_range.witness_min < -NEAR && d_range.witness_max > NEAR,
            "narrow excursion past -NEAR must be detected: {d_range:?}"
        );

        // 3. Barely off-axis curve: endpoints and midpoint on x = 0, but rises to x = 2 * NEAR at
        // u = 0.25 -> must NOT be classified as `on_axis` (bound_max > NEAR).
        let off_knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.25, 0.5, 1., 1.], 1, false)
                .expect("knots");
        let off_nurbs = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                off_knots,
                vec![
                    Point2::new(0., 0.),
                    Point2::new(2. * NEAR, 0.25),
                    Point2::new(0., 0.5),
                    Point2::new(0., 1.),
                ],
                None,
            )
            .expect("off-axis nurbs"),
        )
        .expect("valid nurbs");
        let off_pc = Pcurve::new(Curve::Nurbs(off_nurbs), golf_spaces::Rigid::IDENTITY);
        let o_range = signed_distance_range(&off_pc, &axis, normal, NEAR);
        assert!(
            o_range.bound_min.abs().max(o_range.bound_max.abs()) > NEAR,
            "barely off-axis curve must not be classified as on_axis: {o_range:?}"
        );
    }
}
