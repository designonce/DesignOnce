/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The solid a sketch sweeps turning about an axis in its plane while it advances along the axis:
//! a thread, an auger or a worm.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Helicoid;
use golf_core::geometry::Isometry;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Spiral;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::OpError;
use crate::cap;
use crate::cap::Caps;
use crate::cap::Coedge;
use crate::cap::EdgeKey;
use crate::cap::EndFaces;
use crate::cap::FaceKey;
use crate::cap::VertexKey;
use crate::check::Empty;
use crate::check::checked;
use crate::orient;
use crate::revolve::Axis;
use crate::revolve::AxisFrame;
use crate::revolve::check_profile;
use crate::revolve::signed_distance_range;

/// A surface a profile curve sweeps, and its parameters at the curve's `u` and an angle turned.
type SweptSurface<F> = (Placed<Surface>, F);

/// How a profile turns and advances along its axis in [`sweep_helical`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Helical {
    /// How far the profile advances along the axis each turn: positive turning anticlockwise
    /// about the axis's direction (right-handed), negative clockwise (left-handed).
    pub pitch: f64,
    /// How far the profile advances along the axis in all; positive.
    pub height: f64,
    /// The angle in radians, from the axis, of the line each point moves towards the axis along
    /// as it advances; negative away from it. Zero keeps every point at its distance.
    pub taper: f64,
}

/// The solid `region`, on the plane `plane` places, sweeps turning about `axis` while it advances
/// along it, as `helical` says. The region must lie on one side of the axis, off it, and be shorter
/// along it than the pitch. Each curve sweeps a face of a [`Helicoid`], and each corner a circular
/// or, tapered, a conical helix; the region at each end caps the solid.
///
/// # Errors
///
/// [`OpError::Invalid`] when the pitch is zero or not finite, the height is not positive and
/// finite, the taper is not inside a right angle either way, the axis has no direction, the region
/// is on both sides of the axis, is as long along it as the pitch or longer, or a taper would
/// bring it to the axis. The same when the region has a loop that is not closed or has no curves.
/// [`OpError::Unsupported`] when the region touches the axis, or a curve's tangent jumps.
/// [`OpError::Geometry`] when `plane` is not a rigid transform. The errors of checking the
/// result, as [`revolve`](crate::revolve) gives them.
pub fn sweep_helical(
    region: &Region,
    plane: &Isometry<3>,
    axis: Axis,
    helical: Helical,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = build(region.into(), Rigid::new(*plane)?, axis, helical, Caps::On)?;
    checked(operation, Empty::Refused)
}

/// The faces of [`sweep_helical`] that a region's or a chain's curves sweep, without the region at
/// its ends: a part of sheets, one for each set of faces that join. Refuses what [`sweep_helical`]
/// refuses, and a chain that is closed or meets itself.
///
/// # Errors
///
/// As [`sweep_helical`]; [`OpError::Invalid`] also when a chain is closed, has no curves or meets
/// itself.
pub fn sweep_helical_open(
    profile: Profile<'_>,
    plane: &Isometry<3>,
    axis: Axis,
    helical: Helical,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = build(profile, Rigid::new(*plane)?, axis, helical, Caps::Off)?;
    crate::sheets::opened(operation)
}

/// The operation that makes the helical sweep, and its caps where `caps` is on. A chain is never
/// capped.
fn build(
    profile: Profile<'_>,
    plane: Rigid<Isometry<3>>,
    axis: Axis,
    helical: Helical,
    caps: Caps,
) -> Result<(Operation, EndFaces), OpError> {
    let Helical {
        pitch,
        height,
        taper,
    } = helical;
    if !(pitch.is_finite() && pitch != 0.) {
        return Err(OpError::Invalid(
            "a helical sweep needs a finite pitch other than zero",
        ));
    }
    if !(height.is_finite() && height > 0.) {
        return Err(OpError::Invalid("a helical sweep needs a positive height"));
    }
    if !(taper.is_finite() && taper.abs() < FRAC_PI_2) {
        return Err(OpError::Invalid(
            "a helical sweep's taper must be less than a right angle either way",
        ));
    }
    check_profile(profile)?;
    let wires = profile.wires();
    let axes = AxisFrame::new(&wires, plane, axis)?;
    if axes.distance[0] <= axes.near {
        return Err(OpError::Unsupported(
            "a helical sweep of a profile that touches its axis",
        ));
    }
    // The turns stay apart where the profile is shorter along the axis than the pitch: one turn
    // moves it the pitch along the axis.
    let [low, high] = wires
        .iter()
        .flat_map(|w| &w.curves)
        .map(|c| signed_distance_range(&c.pcurve, &axes.axis, axes.direction, axes.near))
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], r| {
            [low.min(r.bound_min), high.max(r.bound_max)]
        });
    if high - low >= pitch.abs() {
        return Err(OpError::Invalid(
            "the profile is as long along the axis as the pitch: the turns would overlap",
        ));
    }
    let slope = real::tan(taper);
    if axes.distance[0] - height * slope <= axes.near {
        return Err(OpError::Invalid(
            "the taper brings the profile to the axis before the sweep's end",
        ));
    }
    let rise = pitch / TAU;
    let mut operation = Operation::construction()?;
    let ends = cap::build_ends(&mut operation, |edit| {
        let mut sweep = Sweep {
            edit,
            axes,
            rise,
            // Moving `slope` towards the axis for each unit it advances, whichever way it turns.
            drift: -rise * slope,
            turn: TAU * height / pitch,
            caps,
        };
        match profile {
            Profile::Region(region) => sweep.region(region),
            Profile::Chain(chain) => {
                let mut faces = Vec::new();
                sweep.wire(chain, &mut faces)?;
                cap::chain_body(sweep.edit, faces)
            }
        }
    })?;
    Ok((operation, ends))
}

struct Sweep<'e, 'b> {
    edit: &'e mut Batch<'b>,
    axes: AxisFrame,
    /// How far the profile advances along the axis for each radian it turns anticlockwise about
    /// the axis's direction.
    rise: f64,
    /// How far it moves away from the axis for each radian it turns anticlockwise.
    drift: f64,
    /// The angle the sweep ends at: negative where it turns clockwise.
    turn: f64,
    caps: Caps,
}

impl Sweep<'_, '_> {
    /// The motion that carries the profile's start to where it is at the angle `angle`: out from
    /// the axis by the drift, turned about the axis and moved along it.
    fn screw(&self, angle: f64) -> Result<Rigid<Isometry<3>>, OpError> {
        let (sin, cos) = real::sin_cos(angle);
        let out = self.drift * angle;
        let local = Isometry3::from_parts(
            Vector3::new(out * cos, out * sin, self.rise * angle),
            real::rotation3(Vector3::Z, angle),
        );
        let frame = self.axes.frame;
        Ok(frame
            .compose(Rigid::new(local)?)?
            .compose(frame.inverse()?)?)
    }

    /// The direction the profile moves at its start, square to the sketch's plane: the way it
    /// turns.
    fn turning(&self) -> Vector3 {
        self.axes.frame.rotation() * Vector3::Y * self.turn.signum()
    }

    /// The faces a region sweeps, and its caps where they are on, which are returned.
    fn region(&mut self, region: &Region) -> Result<[Vec<FaceKey>; 2], OpError> {
        let mut faces = Vec::new();
        let (mut start_loops, mut end_loops) = (Vec::new(), Vec::new());
        for wire in std::iter::once(&region.outer).chain(&region.holes) {
            let (s, e) = self.wire(wire, &mut faces)?;
            start_loops.push(s);
            end_loops.push(e);
        }
        let mut ends = [Vec::new(), Vec::new()];
        if self.caps == Caps::On {
            // The sweep leaves the start cap backwards and the end cap forwards; the region's
            // loops run anticlockwise about the plane's normal.
            let plane = self.axes.plane;
            let end = self.screw(self.turn)?;
            let normal = plane.rotation() * Vector3::Z;
            let turning = self.turning();
            for (side, (loops, surface, out, n)) in ends.iter_mut().zip([
                (start_loops, orient::plane(plane), -turning, normal),
                (
                    end_loops,
                    orient::plane(end.compose(plane)?),
                    end.rotation() * turning,
                    end.rotation() * normal,
                ),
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
                side.push(face);
            }
        }
        let bounding = self.edit.add_shell(faces)?;
        self.edit.add_body(bounding, Vec::new(), None)?;
        Ok(ends)
    }

    /// The faces a wire's curves sweep, and the loops of the curves where the sweep starts and
    /// ends.
    fn wire(
        &mut self,
        wire: &Wire,
        faces: &mut Vec<FaceKey>,
    ) -> Result<(Vec<Coedge>, Vec<Coedge>), OpError> {
        let curves = &wire.curves;
        let corners = cap::corner_points(wire);
        let count = corners.len();
        // A closed wire of one curve bounds its face with that curve alone at each end.
        let single = wire.closed && curves.len() == 1;
        let tolerances = cap::corner_tolerances(wire);
        let end = self.screw(self.turn)?;
        // Each corner's vertex where the sweep starts and where it ends, and the helix it follows
        // between them.
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        let mut helices = Vec::new();
        for (&p, &tolerance) in corners.iter().zip(&tolerances) {
            let a = self.edit.add_vertex(self.axes.point(p), tolerance)?;
            let b = self.edit.add_vertex(end * self.axes.point(p), tolerance)?;
            starts.push(a);
            ends.push(b);
            helices.push(match single {
                true => None,
                false => Some(self.helix_edge(p, [a, b])?),
            });
        }
        let (mut start_loop, mut end_loop) = (Vec::new(), Vec::new());
        for (j, c) in curves.iter().enumerate() {
            let (s, t) = (j, (j + 1) % count);
            let (cs, ce) = match c.reversed {
                false => (s, t),
                true => (t, s),
            };
            let first =
                self.axes
                    .meridian_edge(self.edit, Rigid::IDENTITY, c, [starts[cs], starts[ce]])?;
            let last = self
                .axes
                .meridian_edge(self.edit, end, c, [ends[cs], ends[ce]])?;
            // On both caps the profile curve is the sketch's own.
            let known = Some(Arc::new(c.pcurve.clone()));
            start_loop.push(Coedge::new(first, c.reversed).with_pcurve(known.clone()));
            end_loop.push(Coedge::new(last, c.reversed).with_pcurve(known));
            faces.push(self.face(c, (first, last), [helices[s], helices[t]], single)?);
        }
        Ok((start_loop, end_loop))
    }

    /// The helix the corner at `p` follows, from where the sweep starts to where it ends.
    fn helix_edge(
        &mut self,
        p: golf_spaces::Point2,
        ends: [VertexKey; 2],
    ) -> Result<(EdgeKey, f64), OpError> {
        let (rho, h) = self.axes.meridian(p);
        let turns = self.turn / TAU;
        let pitch = (TAU * self.rise).abs();
        let curve = match self.drift {
            0. => Curve::Sinusoid(Sinusoid::helix(rho, pitch, turns)?),
            drift => Curve::Spiral(Spiral::helix(rho, rho + drift * self.turn, pitch, turns)?),
        };
        let span = curve.span();
        let curve = SpaceCurve::free(curve, self.axes.at_height(h)?);
        let edge = self
            .edit
            .add_placed_edge(&curve, (Umm(0.), Umm(span)), ends, BASE_TOLERANCE)?;
        Ok((edge, span))
    }

    /// The surface a profile curve sweeps, and its parameters at the curve's `u` and the angle
    /// turned: a cylinder for a line along the axis, a cone for a line along a taper, and a
    /// helicoid for other curves.
    fn surface<'c>(
        &self,
        c: &'c WireCurve,
    ) -> Result<SweptSurface<impl Fn(f64, f64) -> UVmm + use<'c>>, OpError> {
        let span = c.pcurve.span();
        let axes = self.axes;
        let height = move |t: f64| axes.meridian(c.pcurve.point(Umm(t)).0);
        let (a, b) = (height(0.), height(span));
        let slope = -self.drift / self.rise;
        // A line whose points all move along it as the sweep advances keeps to a cylinder or cone
        // about the axis.
        let along = matches!(c.pcurve.curve(), Curve::Line(_))
            && ((b.0 - a.0) + (b.1 - a.1) * slope).abs() <= self.axes.near;
        let rise = self.rise;
        let (surface, scale, helicoid) = match along {
            true => {
                let surface = match slope {
                    0. => Surface::Cylinder(golf_core::geometry::Cylinder::new(a.0)?),
                    _ => Surface::Cone(golf_core::geometry::Cone::new(a.0, -real::atan(slope))?),
                };
                let scale = match &surface {
                    Surface::Cone(cone) => cone.u_scale(),
                    _ => a.0,
                };
                (
                    Placed::new(surface, self.axes.at_height(a.1)?),
                    scale,
                    false,
                )
            }
            false => {
                // In the frame the surface is placed by, angles and drift turn over with it.
                let sign = self.axes.height_sign();
                let angles = match sign * self.turn > 0. {
                    true => [0., sign * self.turn],
                    false => [sign * self.turn, 0.],
                };
                let profile =
                    Pcurve::new(c.pcurve.curve().clone(), self.axes.profile_placement(c)?);
                let helicoid = Helicoid::new(profile, rise, sign * self.drift, angles)?;
                let scale = sign * helicoid.u_scale();
                let placed = Placed::new(Surface::from(helicoid), self.axes.turned_frame()?);
                (placed, scale, true)
            }
        };
        let uv = move |t: f64, angle: f64| match helicoid {
            // `u` is the angle and `v` the profile's `u`.
            true => UVmm::new(angle * scale, t),
            // `u` is the angle and `v` the height above the curve's start.
            false => UVmm::new(angle * scale, height(t).1 - a.1 + rise * angle),
        };
        Ok((surface, uv))
    }

    /// The face a profile curve sweeps: bounded by the curve where the sweep starts and ends and,
    /// unless the curve is closed, by the helices its ends follow.
    fn face(
        &mut self,
        c: &WireCurve,
        (first, last): (EdgeKey, EdgeKey),
        [helix_start, helix_end]: [Option<(EdgeKey, f64)>; 2],
        closed: bool,
    ) -> Result<FaceKey, OpError> {
        let (surface, uv) = self.surface(c)?;
        let surface = Arc::new(surface);
        let (span, turn) = (c.pcurve.span(), self.turn);
        let line =
            |range: f64, a: UVmm, b: UVmm| golf_surfacing::linear_pcurve((0., range), a.0, b.0);
        let coedge = |edge, reversed, pcurve: Pcurve| {
            Coedge::new(edge, reversed).with_pcurve(Some(Arc::new(pcurve)))
        };
        // The curve's `u` at the corners where the wire runs from and to.
        let (wire_start, wire_end) = match c.reversed {
            false => (0., span),
            true => (span, 0.),
        };
        let helix = |t: f64, length: f64| line(length, uv(t, 0.), uv(t, turn));
        // Round the face: along the starting curve with the wire, along the helix at the wire's
        // end, back along the ending curve, back along the helix at its start. That runs about the
        // outward normal where the sweep turns the way of the plane's normal.
        let mut boundary = vec![coedge(
            first,
            c.reversed,
            line(span, uv(0., 0.), uv(span, 0.))?,
        )];
        if let Some((edge, length)) = helix_end {
            boundary.push(coedge(edge, false, helix(wire_end, length)?));
        }
        boundary.push(coedge(
            last,
            !c.reversed,
            line(span, uv(0., turn), uv(span, turn))?,
        ));
        if let Some((edge, length)) = helix_start {
            boundary.push(coedge(edge, true, helix(wire_start, length)?));
        }
        // A closed profile curve bounds its face in a loop of its own at each end of the sweep.
        let mut loops = match closed {
            false => vec![boundary],
            true => boundary.into_iter().map(|c| vec![c]).collect(),
        };
        let normal = self.axes.plane.rotation() * Vector3::Z;
        if self.turning().dot(normal) < 0. {
            loops = loops.into_iter().map(orient::reversed).collect();
        }
        // The surface's normal half way along the curve where the sweep starts, against the
        // direction out of the region there.
        let (_, out) = orient::out_of_profile(self.axes.plane, c);
        let [su, sv] = surface.as_geometry().derivatives(uv(span / 2., 0.));
        let same = (surface.isometry.rotation() * su.cross(sv)).dot(out) > 0.;
        Ok(self
            .edit
            .add_placed_face(&surface, same, loops, BASE_TOLERANCE)?)
    }
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::SurfaceKind;
    use golf_sketch::Wire;
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;

    /// A rectangle from `(4, 0)` to `(6, 1)` in the xy plane, to sweep about the y axis.
    fn rectangle() -> Region {
        let corners = [(4., 0.), (6., 0.), (6., 1.), (4., 1.)].map(|(x, y)| Point2::new(x, y));
        let curves = (0..4)
            .map(|k| {
                let (line, placed) =
                    golf_core::geometry::Line::between(&corners[k], &corners[(k + 1) % 4])
                        .expect("the corners differ");
                WireCurve {
                    pcurve: Pcurve::new(Curve::Line(line), Rigid::new(placed).expect("rigid")),
                    reversed: false,
                }
            })
            .collect();
        Region {
            outer: Wire {
                curves,
                closed: true,
            },
            holes: Vec::new(),
        }
    }

    const Y_AXIS: Axis = Axis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };

    #[test]
    fn a_rectangle_swept_helically_has_cylinder_and_helicoid_sides() {
        for pitch in [2., -2.] {
            let helical = Helical {
                pitch,
                height: 6.,
                taper: 0.,
            };
            let (part, _) = sweep_helical(&rectangle(), &Isometry3::IDENTITY, Y_AXIS, helical)
                .expect("the rectangle is off the axis and shorter than the pitch");
            let kinds = part
                .faces()
                .map(|(key, _)| {
                    part.face(key)
                        .expect("a face of the part")
                        .surface()
                        .expect("a placed surface")
                        .as_geometry()
                        .kind()
                })
                .collect::<Vec<_>>();
            let count = |kind| kinds.iter().filter(|&&k| k == kind).count();
            // The rectangle's sides along the axis sweep cylinders, and its ends helicoids.
            assert_eq!(
                [
                    SurfaceKind::Helicoid,
                    SurfaceKind::Cylinder,
                    SurfaceKind::Plane
                ]
                .map(count),
                [2, 2, 2],
                "{kinds:?} for pitch {pitch}"
            );
        }
    }

    #[test]
    fn a_profile_as_long_as_the_pitch_is_refused() {
        let helical = Helical {
            pitch: 1.,
            height: 6.,
            taper: 0.,
        };
        let made = sweep_helical(&rectangle(), &Isometry3::IDENTITY, Y_AXIS, helical);
        assert!(matches!(made, Err(OpError::Invalid(_))), "{made:?}");
    }

    #[test]
    fn a_taper_that_reaches_the_axis_is_refused() {
        // Moving 1 in for each unit up, 6 up brings the rectangle's inside, at 4, past the axis.
        let helical = Helical {
            pitch: 2.,
            height: 6.,
            taper: core::f64::consts::FRAC_PI_4,
        };
        let made = sweep_helical(&rectangle(), &Isometry3::IDENTITY, Y_AXIS, helical);
        assert!(matches!(made, Err(OpError::Invalid(_))), "{made:?}");
    }
}
