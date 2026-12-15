/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A fillet between two faces that need not share an edge: the face a ball of one radius makes
//! while it touches both faces inside their bounds, returned as a sheet.

use std::borrow::Cow;
use std::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Ellipse;
use golf_core::geometry::FaceGeometry;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::OffsetBases;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::TurnedOver;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::intersect::Meeting;
use golf_core::intersect::OffsetFace;
use golf_core::intersect::OffsetFaceError;
use golf_core::intersect::Segment;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_surfacing::FrameOptions;

use super::section::Turned;
use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::check::Empty;
use crate::orient;

/// Which side of a face the ball is on: the side the face's normal points to, or the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The side the face's normal points to.
    Front,
    /// The side away from the face's normal.
    Back,
}

/// The fillet's cross section: an arc of the ball, or the straight line between its two contacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// An arc of the ball, chosen by [`SectionArc`].
    Circle,
    /// The straight line between the ball's two contacts: a chamfer.
    Flat,
}

/// Which arc of a circular section the fillet takes, between the ball's two contacts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionArc {
    /// The shorter arc of the ball's circle: a round tangent to both faces.
    #[default]
    Short,
    /// The shorter arc reflected about the line between the contacts: a groove of the same
    /// radius about the ball's centre reflected, crossing the faces at the contacts.
    Mirror,
    /// The longer arc of the ball's circle.
    Complement,
    /// The longer arc of the reflected circle.
    MirrorComplement,
}

impl SectionArc {
    fn mirror(self) -> bool {
        matches!(self, Self::Mirror | Self::MirrorComplement)
    }

    fn complement(self) -> bool {
        matches!(self, Self::Complement | Self::MirrorComplement)
    }
}

/// The shape of the fillet [`fillet_between`] makes between two faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilletBetween {
    /// The radius of the ball, in millimetres.
    pub radius: f64,
    /// The side of the first face, then of the second.
    pub sides: [Side; 2],
    /// The fillet's cross section.
    pub section: Section,
    /// Anything but [`SectionArc::Short`] is taken only with [`Section::Circle`].
    pub arc: SectionArc,
}

/// Why a fillet is refused where its two faces are tangent.
pub(super) const TANGENT: &str = "the faces are tangent where the ball touches them";
/// Why a fillet is refused where a face moved by its radius is turned over or folds.
pub(super) const CURVATURE: &str = "a fillet's ball is too large for a face's curvature";
/// Why a fillet is refused where the faces moved by its radius do not meet.
pub(super) const UNREACHED: &str = "no ball of this radius touches both faces";

/// Points along each piece of spine, past its start, at which the contacts are checked: enough to
/// see a contact leave a line, circle or ellipse, or a fit, by more than the tolerance between them
/// only where it turns within a sixteenth of the piece.
const SPINE_CHECKS: usize = 16;
/// The most boxes of a face's parameters its offset is proven regular over: a tube's offset needs
/// boxes a fraction of its radius across, so the default of [`OffsetOptions`] is too few.
const OFFSET_PATCHES: usize = 1 << 18;

/// A new part holding the fillet between face `a` of `first` and face `b` of `second`, each in its
/// part's frame (the same part twice is allowed): one sheet for each piece of the curve the ball's
/// centre runs along. The ball touches both faces inside their bounds. The fillet's normal agrees
/// with face `a`'s where they touch, reflected about the line between the contacts for a mirrored
/// arc. The input faces are not changed.
///
/// # Errors
///
/// [`OpError::Invalid`] when `radius` is not positive and finite, a flat section has another arc,
/// no ball of the radius touches both faces, the faces are tangent where it touches, or the ball is
/// too large for a face's curvature. [`OpError::Unsupported`] for a face of triangles, trim curves
/// that cannot be moved, or a spine that cannot be traced. [`OpError::Context`] holding the issue
/// when the result fails its check. Other errors when the result cannot be built.
pub fn fillet_between(
    first: &Part,
    a: FaceKey,
    second: &Part,
    b: FaceKey,
    options: &FilletBetween,
) -> Result<(Part, OperationRecord), OpError> {
    let r = options.radius;
    if !(r.is_finite() && r > 0.) {
        return Err(OpError::Invalid("a fillet needs a positive radius"));
    }
    if options.section == Section::Flat && options.arc != SectionArc::Short {
        return Err(OpError::Invalid(
            "a flat fillet has no mirrored or longer arc",
        ));
    }
    let distances = options.sides.map(|side| match side {
        Side::Front => r,
        Side::Back => -r,
    });
    let faces = [Face::of(first, a)?, Face::of(second, b)?];
    let tolerance = faces
        .iter()
        .map(|f| f.tolerance)
        .fold(BASE_TOLERANCE, f64::max);
    let mut operation = Operation::construction()?;
    for piece in spine(&faces, distances, tolerance)? {
        sheet(
            &mut operation,
            &piece,
            r,
            options.section,
            options.arc,
            tolerance,
        )?;
    }
    crate::check::checked(operation, Empty::Refused)
}

/// A face of a part, in the part's frame.
pub(super) struct Face<'a> {
    pub geometry: FaceGeometry<'a>,
    pub same_sense: bool,
    plane_normal: Option<Vector3>,
    tolerance: f64,
}

impl<'a> Face<'a> {
    pub fn of(part: &'a Part, key: FaceKey) -> Result<Self, OpError> {
        let query = part.face(key)?;
        let geometry = query
            .parametric_geometry()?
            .ok_or(OpError::Unsupported("a fillet on a face of triangles"))?;
        let same_sense = query.record().same_sense();
        let plane_normal = match geometry.surface.as_geometry() {
            Surface::Plane(_) => geometry
                .surface
                .outward_normal(UVmm::new(0., 0.), same_sense),
            _ => None,
        };
        Ok(Self {
            geometry,
            same_sense,
            plane_normal,
            tolerance: query.record().tolerance(),
        })
    }

    /// The face moved `distance` along its own normal: its surface's, reversed where the face is
    /// not `same_sense`. Every surface kind [`golf_core::intersect::offset_face`] moves with
    /// [`OffsetBases::Every`] is taken.
    fn moved(&self, distance: f64) -> Result<OffsetFace, OpError> {
        let along = match self.same_sense {
            true => distance,
            false => -distance,
        };
        let too_large = OpError::Invalid(CURVATURE);
        let options = OffsetOptions {
            max_patches: OFFSET_PATCHES,
            bases: OffsetBases::Every,
        };
        const UNPROVEN: &str =
            "a face moved by a fillet's radius was not proven regular within the boxes allowed";
        const UNDECIDED: &str =
            "a fillet on a face where whether its moved face is turned over cannot be decided";
        const IRREGULAR: &str =
            "a fillet on a face whose parameters do not run across each other everywhere";
        let moved = golf_core::intersect::offset_face(&self.geometry, along, &options).map_err(
            |e| match e {
                OffsetFaceError::Unsupported(GeometryError::OffsetRegularity)
                | OffsetFaceError::Reversed => too_large.clone(),
                OffsetFaceError::Unsupported(GeometryError::OffsetPatchLimit(_)) => {
                    OpError::Invalid(UNPROVEN)
                }
                OffsetFaceError::Unsupported(GeometryError::OffsetBaseIrregular) => {
                    OpError::Invalid(IRREGULAR)
                }
                OffsetFaceError::Unsupported(_) => OpError::Unsupported(
                    "a fillet on a surface that cannot be moved along its normal",
                ),
                OffsetFaceError::TrimCurve(_) => {
                    OpError::Unsupported("a fillet on a face whose trim curves cannot be moved")
                }
                OffsetFaceError::NoBox => OpError::Invalid("a fillet on a face with no loops"),
                OffsetFaceError::Placement(e) => e.into(),
            },
        )?;
        // Moved past a radius of curvature, along one principal direction or both, a surface is
        // turned over against the surface it was moved from. The moved surface of an offset
        // is its own base's, so it is compared with the face's surface directly.
        let turned_over = match self.geometry.surface.as_geometry() {
            Surface::Offset(_) => {
                let uv = self
                    .geometry
                    .domain
                    .interior_point()
                    .ok_or(OpError::Invalid("a fillet on a face with no loops"))?;
                let (_, face) = self.geometry.surface.point_and_derivatives(uv);
                let at = moved
                    .parameters
                    .apply(uv)
                    .ok_or(OpError::Unsupported(UNDECIDED))?;
                let (_, [mu, mv]) = moved.surface.point_and_derivatives(at);
                let scale = moved.parameters.scale();
                TurnedOver::of(face, [mu * scale.x, mv * scale.y])
                    .ok_or(OpError::Unsupported(UNDECIDED))?
            }
            _ => moved.turned_over,
        };
        match turned_over {
            TurnedOver::Neither => Ok(moved),
            TurnedOver::One | TurnedOver::Both => Err(too_large),
        }
    }

    pub fn normal(&self, uv: UVmm) -> Result<Vector3, OpError> {
        self.plane_normal
            .or_else(|| self.geometry.surface.outward_normal(uv, self.same_sense))
            .ok_or(OpError::Unsupported(
                "a fillet touching a face where it has no normal",
            ))
    }

    pub fn normal_at(&self, point: Point3) -> Result<Vector3, OpError> {
        match self.plane_normal {
            Some(normal) => Ok(normal),
            None => self.normal(self.geometry.surface.project(&point, None)?),
        }
    }
}

/// Points along each coedge of a face whose parameters give the box of its parameters, and each
/// way across that box at which its speeds are found.
const BOX_SAMPLES: usize = 8;
/// How far short of a point its surface comes to a carried-on face stops, as a share of the step
/// it is carried on by. A design value, not rounding.
const APEX_SHARE: f64 = 1. / 16.;

/// Face `key` of `part` carried on by about `reach` past its box of parameters each way along
/// each parameter, as a sheet of one face on the face's surface, in the part's frame, with the
/// face's sense and tolerance. It stops short of a point the surface comes to, unless the face
/// reaches it, and goes round a period at most; a NURBS surface, or an extrusion of a NURBS
/// section, is carried on along its end spans' polynomials, and another surface stops where its
/// parameters end. Gives the sheet and whether it stopped short of `reach` there.
pub(super) fn extended(part: &Part, key: FaceKey, reach: f64) -> Result<(Part, bool), OpError> {
    let query = part.face(key)?;
    let tolerance = query.record().tolerance();
    let same_sense = query.record().same_sense();
    let geometry = query
        .parametric_geometry()?
        .ok_or(OpError::Unsupported("a fillet on a face of triangles"))?;
    let uvs = geometry
        .domain
        .loops()
        .iter()
        .flat_map(|l| &l.coedges)
        .flat_map(|c| {
            let (from, to) = c.ends();
            (0..=BOX_SAMPLES).map(move |k| {
                let u = from.0 + (to.0 - from.0) * k as f64 / BOX_SAMPLES as f64;
                c.pcurve.point(Umm(u)).0
            })
        })
        .collect::<Vec<_>>();
    let no_loops = OpError::Invalid("a fillet on a face with no loops");
    let lo = uvs
        .iter()
        .copied()
        .reduce(Point2::min)
        .ok_or(no_loops.clone())?;
    let hi = uvs.iter().copied().reduce(Point2::max).ok_or(no_loops)?;
    let mut surface = geometry.surface.retained();
    let middle = (lo + hi) / 2.;
    let periods = surface.geometry.periods();
    let singular = surface.geometry.singularities(tolerance);
    // The slowest speed along each parameter over the box, leaving out points where it is zero,
    // as at a pole, so that the step covers the reach from anywhere on the box's sides. Samples
    // suffice: the step only sets how far the face is carried on. Where it falls short, the
    // round's ends are not found and the longer reach is tried, then the round is refused; every
    // curve on the carried-on face is checked on its own, so no result rests on the step.
    let size = rounding::size_of([surface.point(UVmm(middle))]);
    let slowest = (0..=BOX_SAMPLES)
        .flat_map(|i| (0..=BOX_SAMPLES).map(move |j| (i, j)))
        .map(|(i, j)| {
            let at = |k: usize, axis: usize| {
                lo[axis] + (hi[axis] - lo[axis]) * k as f64 / BOX_SAMPLES as f64
            };
            let (_, speeds) = surface.point_and_derivatives(UVmm(Point2::new(at(i, 0), at(j, 1))));
            speeds.map(|d| d.length())
        })
        .fold([f64::INFINITY; 2], |least, speeds| {
            std::array::from_fn(|axis| match speeds[axis] > rounding::of(size) {
                true => least[axis].min(speeds[axis]),
                false => least[axis],
            })
        });
    let steps = slowest.map(|speed| reach / speed);
    let mut ranges = [0, 1].map(|axis| [lo[axis] - steps[axis], hi[axis] + steps[axis]]);
    if ranges.iter().flatten().any(|x| !x.is_finite()) {
        return Err(OpError::Unsupported(
            "a fillet on a face whose surface does not move along a parameter",
        ));
    }
    for axis in 0..2 {
        let range = &mut ranges[axis];
        if let Some(period) = periods[axis] {
            if range[1] - range[0] > period {
                *range = [middle[axis] - period / 2., middle[axis] + period / 2.];
            }
            continue;
        }
        // Short of a point the surface comes to, where its normal is lost, unless the face
        // reaches it.
        let gap = steps[axis] * APEX_SHARE;
        if let Some(s) = singular[axis][0] {
            range[0] = range[0].max((s + gap).min(lo[axis]));
        }
        if let Some(s) = singular[axis][1] {
            range[1] = range[1].min((s - gap).max(hi[axis]));
        }
    }
    let mut short = false;
    // Across a crease the surface has no offset, so the face is carried on up to the creases
    // beside it. A crease within rounding of the face's side is taken as that side.
    let creases = surface.geometry.crease_lines();
    for axis in 0..2 {
        let range = &mut ranges[axis];
        let size = rounding::range_size(range[0], range[1]);
        let (from, to) = (lo[axis], hi[axis]);
        let [start, end] = *range;
        let lines = creases[axis].iter().flat_map(|&c| match periods[axis] {
            Some(period) => {
                let first = ((start - c) / period).floor() as i64;
                let last = ((end - c) / period).ceil() as i64;
                (first..=last)
                    .map(|k| c + k as f64 * period)
                    .collect::<Vec<_>>()
            }
            None => vec![c],
        });
        for line in lines {
            if line <= from || rounding::params_equal(line, from, size) {
                let clipped = range[0].max(line.min(from));
                short |= clipped != range[0];
                range[0] = clipped;
            } else if line >= to || rounding::params_equal(line, to, size) {
                let clipped = range[1].min(line.max(to));
                short |= clipped != range[1];
                range[1] = clipped;
            }
        }
    }
    if let Some([low, high]) = surface.geometry.clamped_rectangle() {
        let over = [0, 1].map(|axis| match periods[axis] {
            Some(_) => (0., 0.),
            None => (
                (low.0[axis] - ranges[axis][0]).max(0.),
                (ranges[axis][1] - high.0[axis]).max(0.),
            ),
        });
        // A NURBS patch carries on along its polynomials, and an extrusion of a NURBS section as
        // the NURBS surface it is over the heights reached, which keeps its parameters; where a
        // weight falls to zero before the reach, it is clipped to its patch as other surfaces are.
        let past = over.iter().any(|&(a, b)| a > 0. || b > 0.);
        let nurbs = match surface.as_geometry() {
            Surface::Nurbs(n) if past => Some(Cow::Borrowed(n.spline())),
            Surface::Extrusion(e) if past => e.nurbs(ranges[1])?.map(Cow::Owned),
            _ => None,
        };
        let carried = match nurbs.map(|n| n.extended_smoothly(over[0], over[1])) {
            Some(Ok(nurbs)) => Some(nurbs),
            Some(Err(GeometryError::Weight { .. })) | None => None,
            Some(Err(error)) => return Err(error.into()),
        };
        match carried {
            Some(nurbs) => {
                surface = Placed::new(
                    Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs)),
                    surface.isometry,
                );
            }
            None => {
                for (axis, range) in ranges.iter_mut().enumerate() {
                    if periods[axis].is_some() {
                        continue;
                    }
                    let clipped = [range[0].max(low.0[axis]), range[1].min(high.0[axis])];
                    short |= clipped != *range;
                    *range = clipped;
                }
            }
        }
    }
    let [[u0, u1], [v0, v1]] = ranges;
    let (sheet, _) = crate::face_on_domain(surface, same_sense, [u0, v0, u1, v1], tolerance)?;
    Ok((sheet, short))
}

/// A piece of the curve a ball touching two faces has its centre on, with where it touches each.
pub(super) struct Spine<'a> {
    pub segment: Segment,
    /// On the first face's surface, then the second's, each sharing the segment's `u`.
    pub contacts: [Pcurve; 2],
    faces: [&'a Face<'a>; 2],
    /// How far the ball's centre is from each face along its outward normal.
    pub distances: [f64; 2],
    /// Each face moved to the ball's centre, where the spine was traced between them.
    pub moved: Option<[Arc<OffsetFace>; 2]>,
}

impl Spine<'_> {
    pub fn face(&self, i: usize) -> &Face<'_> {
        self.faces[i]
    }

    pub fn span(&self) -> f64 {
        self.segment.curve.span()
    }

    /// Where the ball centred at the spine's `u` touches face `i`, and the face's normal there; on
    /// a closed spine, `u` goes round.
    pub fn contact(&self, i: usize, u: f64) -> Result<(Point3, Vector3), OpError> {
        let uv = self.contacts[i].point(Umm(self.round(u)));
        let face = self.faces[i];
        Ok((face.geometry.surface.point(uv), face.normal(uv)?))
    }

    /// Where the ball centred at the spine's `u` touches the first face, and the direction the
    /// fillet's normal agrees with there: the face's normal, reflected about the line between the
    /// contacts where `mirror`.
    fn reference(&self, u: f64, mirror: bool) -> Result<(Point3, Vector3), OpError> {
        let (pa, na) = self.contact(0, u)?;
        if !mirror {
            return Ok((pa, na));
        }
        let (pb, _) = self.contact(1, u)?;
        let chord = (pb - pa)
            .try_normalize_over(rounding::of(1.))
            .ok_or(OpError::Invalid(TANGENT))?;
        Ok((pa, chord * (2. * na.dot(chord)) - na))
    }

    /// The spine's `u` at the start, each of [`SPINE_CHECKS`] steps along, and the end.
    fn checks(&self) -> impl Iterator<Item = f64> {
        let span = self.span();
        (0..=SPINE_CHECKS).map(move |k| span * k as f64 / SPINE_CHECKS as f64)
    }

    /// The size of the coordinates of a pipe's contacts with face `i` and its circle at the
    /// spine's `u`: with both faces' contacts for a mirrored pipe, whose circles are placed by
    /// both.
    fn size_at(&self, u: f64, i: usize, mirror: bool, r: f64) -> Result<f64, OpError> {
        let mut points = vec![self.segment.point(u), self.contact(i, u)?.0];
        if mirror {
            points.push(self.contact(1 - i, u)?.0);
        }
        Ok(rounding::size_of(points) + r)
    }

    /// The unit direction square to both faces' normals where the ball centred at the spine's `u`
    /// touches them, the way the spine runs: the way the ball's centre moves there.
    pub fn heading(&self, u: f64) -> Result<Vector3, OpError> {
        let (_, na) = self.contact(0, u)?;
        let (_, nb) = self.contact(1, u)?;
        let along = self.segment.isometry.rotation() * self.segment.curve.tangent(Umm(u));
        let heading = na
            .cross(nb)
            .try_normalize_over(rounding::of(1.))
            .ok_or(OpError::Invalid(TANGENT))?;
        Ok(match heading.dot(along) < 0. {
            true => -heading,
            false => heading,
        })
    }

    /// The spine's point at `u`; on a closed spine, `u` goes round.
    pub fn point(&self, u: f64) -> Point3 {
        self.segment.point(self.round(u))
    }

    /// The spine's unit direction at `u`; on a closed spine, `u` goes round.
    pub fn tangent(&self, u: f64) -> Vector3 {
        let along = self.segment.curve.tangent(Umm(self.round(u)));
        (self.segment.isometry.rotation() * along).normalize_or_zero()
    }

    /// Where the ball centred at the spine's `u` touches face `i`, in the face's parameters, which
    /// on a closed spine run on past its range by the turns `u` makes.
    pub fn contact_uv(&self, i: usize, u: f64) -> Point2 {
        let span = self.span();
        let at = self.contacts[i].point(Umm(self.round(u))).0;
        if self.round(u) == u {
            return at;
        }
        let turn = self.contacts[i].point(Umm(span)).0 - self.contacts[i].point(Umm(0.)).0;
        at + turn * (u / span).floor()
    }

    /// `u` brought into the spine's range on a closed spine, where it is outside it; otherwise
    /// as it is.
    pub fn round(&self, u: f64) -> f64 {
        let span = self.span();
        match self.segment.closed && !(0. ..=span).contains(&u) {
            true => u.rem_euclid(span),
            false => u,
        }
    }

    /// The spine's `u` placed on it: wrapped round a closed spine, and kept to the ends of an open
    /// one.
    fn place(&self, u: f64) -> f64 {
        let span = self.span();
        match self.segment.closed {
            true => u.rem_euclid(span),
            false => u.clamp(0., span),
        }
    }

    fn refuse_tangent(&self) -> Result<(), OpError> {
        self.checks().try_for_each(|u| {
            let (_, na) = self.contact(0, u)?;
            let (_, nb) = self.contact(1, u)?;
            match na.cross(nb).length() > PARALLEL {
                true => Ok(()),
                false => Err(OpError::Invalid(TANGENT)),
            }
        })
    }

    /// Where the ball centred at the spine's `u` touches face `i`: the foot of its centre on the
    /// face's surface, found from the traced contact.
    pub fn foot(&self, i: usize, u: f64) -> Result<Point3, OpError> {
        let surface = &self.faces[i].geometry.surface;
        let hint = self.contacts[i].point(Umm(self.round(u)));
        Ok(surface.point(surface.project(&self.point(u), Some(hint))?))
    }

    /// Whether each face, by its kind, keeps its section across the straight spine of unit
    /// direction `t` and `length` the same all along it: a plane, a cylinder whose axis runs
    /// along the spine, or a cone with a ruling along it, each to an angle at which the spine
    /// strays from it by at most `tolerance`.
    fn along_line(&self, t: Vector3, length: f64, tolerance: f64) -> bool {
        let angle = tolerance / length;
        self.faces.iter().all(|face| {
            let placed = &face.geometry.surface;
            let axis = placed.isometry.rotation() * Vector3::Z;
            match placed.geometry.as_ref() {
                Surface::Plane(_) => axis.dot(t).abs() <= angle,
                Surface::Cylinder(_) => axis.cross(t).length() <= angle,
                Surface::Cone(cone) => {
                    let (_, cos) = real::sin_cos(cone.half_angle());
                    (axis.dot(t).abs() - cos.abs()).abs() <= angle
                }
                _ => false,
            }
        })
    }

    /// Whether each face, by its kind, is turned about the axis through `centre` along `axis` of
    /// the circular spine of radius `big`: a plane square to it, or a cylinder, cone, sphere,
    /// torus or surface of revolution about it, each within `tolerance` over the spine.
    fn about_axis(&self, centre: Point3, axis: Vector3, big: f64, tolerance: f64) -> bool {
        let angle = tolerance / big;
        let off_axis = |p: Point3| {
            let e = p - centre;
            (e - axis * e.dot(axis)).length()
        };
        self.faces.iter().all(|face| {
            let placed = &face.geometry.surface;
            let own = placed.isometry.rotation() * Vector3::Z;
            let origin = placed.isometry * Point3::ZERO;
            let coaxial = own.cross(axis).length() <= angle && off_axis(origin) <= tolerance;
            match placed.geometry.as_ref() {
                Surface::Plane(_) => own.cross(axis).length() <= angle,
                Surface::Sphere(_) => off_axis(origin) <= tolerance,
                Surface::Cylinder(_)
                | Surface::Cone(_)
                | Surface::Torus(_)
                | Surface::Revolution(_) => coaxial,
                _ => false,
            }
        })
    }

    /// Whether every contact is within `tolerance` of `expected` (face, `u`) at the checks.
    fn follows(
        &self,
        expected: impl Fn(usize, f64) -> Point3,
        tolerance: f64,
    ) -> Result<bool, OpError> {
        self.checks().try_fold(true, |all, u| {
            (0..2).try_fold(all, |all, i| {
                let (p, _) = self.contact(i, u)?;
                Ok(all && (p - expected(i, u)).length() <= tolerance)
            })
        })
    }
}

/// The pieces of the curve along which a ball's centre is `distances[i]` along face `i`'s normal
/// from it, its foot inside the face, with where the ball touches each face.
pub(super) fn spine<'a>(
    faces: &'a [Face<'a>; 2],
    distances: [f64; 2],
    tolerance: f64,
) -> Result<Vec<Spine<'a>>, OpError> {
    let moved = [faces[0].moved(distances[0])?, faces[1].moved(distances[1])?];
    fn geometry(m: &OffsetFace) -> FaceGeometry<'_> {
        FaceGeometry {
            surface: m.surface.borrowed(),
            domain: (&m.domain).into(),
            bounds: None,
            leaves: None,
            parts: None,
        }
    }
    let one = OpError::Invalid("the two faces moved by the radius are one surface");
    let untraced = OpError::Unsupported("a fillet whose spine could not be traced");
    let segments = match golf_core::intersect::face_face(
        geometry(&moved[0]),
        geometry(&moved[1]),
        tolerance,
    ) {
        Ok(Meeting::Coincident) => return Err(one),
        Ok(Meeting::Segments(segments)) => segments,
        Err(_) => return Err(untraced),
    };
    if segments.is_empty() {
        return Err(OpError::Invalid(UNREACHED));
    }
    if segments.iter().any(|s| s.apart.is_some()) {
        return Err(one);
    }
    if segments.iter().any(|s| s.touching) {
        return Err(OpError::Invalid(TANGENT));
    }
    if segments.iter().any(|s| !s.complete) {
        return Err(untraced);
    }
    let back = moved.each_ref().map(|m| m.parameters.inverted());
    let moved = moved.map(Arc::new);
    segments
        .into_iter()
        .map(|segment| {
            let unmapped = |_| OpError::Unsupported("a fillet whose contacts cannot be mapped");
            let contacts = [
                back[0].pcurve(&segment.pcurves[0]).map_err(unmapped)?,
                back[1].pcurve(&segment.pcurves[1]).map_err(unmapped)?,
            ];
            let spine = Spine {
                segment,
                contacts,
                faces: [&faces[0], &faces[1]],
                distances,
                moved: Some(moved.clone()),
            };
            spine.refuse_tangent()?;
            Ok(spine)
        })
        .collect()
}

/// The fillet's surface and the part of it the fillet covers.
pub(super) struct Fillet {
    pub surface: Placed<Surface>,
    pub bounds: Bounds,
}

pub(super) enum Bounds {
    /// `[u0, v0, u1, v1]` of the surface's parameters.
    Rectangle([f64; 4]),
    /// On a plane about the spine's axis: between circles of the two radii about it, the smaller
    /// first, from the surface's `u` axis turning `angle` about its normal.
    Annulus { radii: [f64; 2], angle: f64 },
}

/// One sheet holding the fillet along `spine`.
fn sheet(
    operation: &mut Operation,
    spine: &Spine<'_>,
    r: f64,
    section: Section,
    arc: SectionArc,
    tolerance: f64,
) -> Result<(), OpError> {
    let rigid = match &spine.segment.curve {
        Curve::Line(_) => straight(spine, r, section, arc, tolerance)?,
        Curve::Circle(circle) => turned(spine, circle, r, section, arc, tolerance)?,
        _ => None,
    };
    let Some(fillet) = rigid else {
        return swept(operation, spine, r, section, arc, tolerance);
    };
    let (at, normal) = spine.reference(spine.span() / 2., arc.mirror())?;
    let same_sense = orient::same_sense(&fillet.surface, at, normal)?;
    match fillet.bounds {
        Bounds::Rectangle(rectangle) => crate::sheets::trimmed::add_face_on_domain(
            operation,
            fillet.surface,
            same_sense,
            rectangle,
            tolerance,
        ),
        Bounds::Annulus { radii, angle } => crate::sheets::trimmed::add_face_on_surface(
            operation,
            fillet.surface,
            same_sense,
            &annulus(radii, angle, same_sense)?,
            tolerance,
        ),
    }
}

/// The fillet along `spine` as a pipe about it (`Circle`), or the ruled loft between its contacts
/// (`Flat`), added to the operation's part as a sheet.
fn swept(
    operation: &mut Operation,
    spine: &Spine<'_>,
    r: f64,
    section: Section,
    arc: SectionArc,
    tolerance: f64,
) -> Result<(), OpError> {
    match section {
        Section::Circle => pipe(operation, spine, r, arc, tolerance),
        Section::Flat => {
            let strip = super::general::strip(spine, [0., spine.span()], tolerance)?;
            let (at, normal) = spine.contact(0, spine.span() / 2.)?;
            let same_sense = orient::same_sense(&strip.surface, at, normal)?;
            let tolerance = strip
                .contacts
                .iter()
                .map(|c| c.error)
                .fold(tolerance, f64::max);
            crate::sheets::trimmed::add_face_on_domain(
                operation,
                strip.surface,
                same_sense,
                strip.rectangle,
                tolerance,
            )
        }
    }
}

/// The fillet along a straight spine: a cylinder about it or about its reflection, or the plane
/// through both contacts; `None` where a face is not of a kind that keeps its section along the
/// spine.
pub(super) fn straight(
    spine: &Spine<'_>,
    r: f64,
    section: Section,
    arc: SectionArc,
    tolerance: f64,
) -> Result<Option<Fillet>, OpError> {
    let start = spine.segment.point(0.);
    let along = spine.segment.point(spine.span()) - start;
    let length = along.length();
    let t = along / length;
    if !spine.along_line(t, length, tolerance) {
        return Ok(None);
    }
    let contacts = [spine.foot(0, 0.)?, spine.foot(1, 0.)?];
    debug_assert!(spine.follows(
        |i, u| contacts[i] + (spine.segment.point(u) - start),
        tolerance,
    )?);
    let [ea, eb] = contacts.map(|p| {
        let e = p - start;
        e - t * e.dot(t)
    });
    match section {
        Section::Circle => {
            // The reflected centre is `ea + eb` from the spine, and the contacts are `-eb` and
            // `-ea` from it.
            let (start, ea, eb) = match arc.mirror() {
                true => (start + (ea + eb), -eb, -ea),
                false => (start, ea, eb),
            };
            let cross = ea.cross(eb);
            let short = real::atan2(cross.length(), ea.dot(eb));
            let (forward, turn) = match arc.complement() {
                true => (cross.dot(t) < 0., TAU - short),
                false => (cross.dot(t) >= 0., short),
            };
            let axis = match forward {
                true => t,
                false => -t,
            };
            let (cylinder, isometry) = Cylinder::about(start, axis, ea, r)?;
            let [v0, v1] = match forward {
                true => [0., length],
                false => [-length, 0.],
            };
            Ok(Some(Fillet {
                surface: Placed::new(Surface::Cylinder(cylinder), Rigid::new(isometry)?),
                bounds: Bounds::Rectangle([0., v0, turn * r, v1]),
            }))
        }
        Section::Flat => {
            let w = eb - ea;
            let (plane, isometry) = Plane::about(start + ea, t.cross(w), t)?;
            Ok(Some(Fillet {
                surface: Placed::new(Surface::Plane(plane), Rigid::new(isometry)?),
                bounds: Bounds::Rectangle([0., 0., length, w.length()]),
            }))
        }
    }
}

/// The fillet along a circular spine, turned about its axis: a torus, or the arc turned where the
/// ball reaches past the axis; a cone, plane or cylinder through both contacts. `None` where a
/// face is not of a kind turned about the axis.
pub(super) fn turned(
    spine: &Spine<'_>,
    circle: &Circle,
    r: f64,
    section: Section,
    arc: SectionArc,
    tolerance: f64,
) -> Result<Option<Fillet>, OpError> {
    let isometry = spine.segment.isometry;
    let centre = isometry * Point3::ZERO;
    let axis = isometry.rotation() * Vector3::Z * circle.arc().signum();
    let radial = (spine.segment.point(0.) - centre).normalize();
    let side = axis.cross(radial);
    let big = circle.radius();
    let angle = match spine.segment.closed {
        true => TAU,
        false => spine.span() / big,
    };
    let half = |p: Point3| {
        let e = p - centre;
        Vector2::new(e.dot(radial), e.dot(axis))
    };
    if !spine.about_axis(centre, axis, big, tolerance) {
        return Ok(None);
    }
    let meets = [half(spine.foot(0, 0.)?), half(spine.foot(1, 0.)?)];
    debug_assert!(spine.follows(
        |i, u| {
            let (sin, cos) = real::sin_cos(u / big);
            centre + (radial * cos + side * sin) * meets[i].x + axis * meets[i].y
        },
        tolerance,
    )?);
    let frame = Turned {
        centre,
        axis,
        radial,
    };
    // `u` of a surface about the axis from `radial`, `scale` per radian, over the spine.
    let along = |scale: f64| [0., angle * scale];
    match section {
        Section::Circle => {
            let ball = match arc.mirror() {
                true => meets[0] + (meets[1] - Vector2::new(big, 0.)),
                false => Vector2::new(big, 0.),
            };
            let bisector = ((meets[0] - ball) + (meets[1] - ball)).normalize();
            let middle = match arc.complement() {
                true => ball - bisector * r,
                false => ball + bisector * r,
            };
            let surface = frame.round_surface(ball, r, meets, middle)?;
            let ([u0, u1], [v0, v1]) = match surface.as_geometry() {
                Surface::Torus(_) => {
                    let [va, vb] = meets.map(|m| real::atan2(m.y - ball.y, m.x - ball.x));
                    let short = wrapped(vb - va);
                    let turn = match arc.complement() {
                        true => short - TAU * short.signum(),
                        false => short,
                    };
                    let [lo, hi] = match turn >= 0. {
                        true => [va, va + turn],
                        false => [va + turn, va],
                    };
                    (along(ball.x), [lo * r, hi * r])
                }
                Surface::Revolution(turned) => {
                    (along(turned.u_scale()), [0., turned.profile().span()])
                }
                _ => {
                    return Err(OpError::Unsupported(
                        "a fillet whose ball is centred on its spine's axis",
                    ));
                }
            };
            Ok(Some(Fillet {
                surface,
                bounds: Bounds::Rectangle([u0, v0, u1, v1]),
            }))
        }
        Section::Flat => {
            let surface = frame.simplest_bevel_surface(meets)?;
            let rise = (meets[1].y - meets[0].y).abs();
            // A cone or cylinder whose axis runs against the spine's turns the other way.
            let turning = |scale: f64| match meets[1].y > meets[0].y {
                true => along(scale),
                false => [-angle * scale, 0.],
            };
            let bounds = match surface.as_geometry() {
                Surface::Plane(_) => Bounds::Annulus {
                    radii: [meets[0].x.min(meets[1].x), meets[0].x.max(meets[1].x)],
                    angle,
                },
                Surface::Cone(cone) => {
                    let [u0, u1] = turning(cone.u_scale());
                    Bounds::Rectangle([u0, 0., u1, rise])
                }
                Surface::Cylinder(cylinder) => {
                    let [u0, u1] = turning(cylinder.radius());
                    Bounds::Rectangle([u0, 0., u1, rise])
                }
                _ => {
                    return Err(OpError::Unsupported(
                        "a flat fillet whose contacts are not about one axis",
                    ));
                }
            };
            Ok(Some(Fillet { surface, bounds }))
        }
    }
}

/// The loops, in a plane's parameters, of the part between circles of `radii` about the origin
/// from the `u` axis turning `angle`; the whole ring for a whole turn. They run with the part on
/// their left where `anticlockwise`, and the other way otherwise.
fn annulus(
    [inner, outer]: [f64; 2],
    angle: f64,
    anticlockwise: bool,
) -> Result<Vec<Vec<Arc<Pcurve>>>, OpError> {
    let arc = |radius: f64, from: f64, turn: f64| -> Result<Arc<Pcurve>, OpError> {
        Ok(Arc::new(Pcurve::new(
            Curve::Circle(Circle::new(radius, radius * turn)?),
            Rigid::new(Isometry2::new(Vector2::ZERO, from))?,
        )))
    };
    let at = |radius: f64, theta: f64| {
        let (sin, cos) = real::sin_cos(theta);
        Point2::new(radius * cos, radius * sin)
    };
    let line = |from: Point2, to: Point2| -> Result<Arc<Pcurve>, OpError> {
        let (line, placement) = Line::between(&from, &to)?;
        Ok(Arc::new(Pcurve::new(
            Curve::Line(line),
            Rigid::new(placement)?,
        )))
    };
    let whole = angle == TAU;
    let loops = match (whole, anticlockwise) {
        (true, true) => vec![vec![arc(outer, 0., TAU)?], vec![arc(inner, 0., -TAU)?]],
        (true, false) => vec![vec![arc(outer, 0., -TAU)?], vec![arc(inner, 0., TAU)?]],
        (false, true) => vec![vec![
            arc(outer, 0., angle)?,
            line(at(outer, angle), at(inner, angle))?,
            arc(inner, angle, -angle)?,
            line(at(inner, 0.), at(outer, 0.))?,
        ]],
        (false, false) => vec![vec![
            arc(outer, angle, -angle)?,
            line(at(outer, 0.), at(inner, 0.))?,
            arc(inner, 0., angle)?,
            line(at(inner, angle), at(outer, angle))?,
        ]],
    };
    Ok(loops)
}

/// The share of the tolerance each fit a contact goes through may take: of a spine, a contact
/// curve, a contact's pcurve, and the placing of a contact in the plane of a pipe's circle.
pub(super) const FIT_SHARE: f64 = 0.25;
/// Steps along each piece of a pipe at which its contacts' angles about the spine are found, and
/// how far its contacts are from the faces' is checked.
const ANGLE_STEPS: usize = 8 * SPINE_CHECKS;
/// The most a contact may turn about the spine in one of [`ANGLE_STEPS`]: a quarter turn, well
/// short of the half turn at which the way round is lost.
const MOST_TURN: f64 = TAU / 4.;
/// The most secant steps that place a contact in the plane of a pipe's circle.
const SECANT_STEPS: usize = 16;
/// Why a pipe is refused where its radius is not below its spine's radius of curvature.
const TOO_LARGE: &str = "a fillet whose radius is not below its spine's radius of curvature";
/// Why a mirrored pipe is refused where its circles reach past its spine's radius of curvature.
const MIRRORED_TOO_LARGE: &str =
    "a mirrored fillet whose circles reach past its spine's radius of curvature";
/// Why a mirrored pipe is refused where its circles' centres have no proven bound within their
/// share of the tolerance.
const UNPROVEN_OFFSET: &str =
    "a mirrored fillet whose circles' centres could not be bounded within its tolerance";
/// The most parts the range of a mirrored pipe's offset is split into to prove its bound.
const OFFSET_PROOF_PIECES: usize = 1 << 18;
/// The most parts one part of that range is split into at once.
const OFFSET_SPLIT: usize = 16;
/// Why a pipe is refused where its contacts are further from the faces' than its fits allow.
pub(super) const UNPLACED: &str = "a fillet whose contacts could not be placed on its pipe";

/// A curve the ball touches a face along, its `u` a linear function of the spine's.
pub(super) struct Contact {
    pub curve: Placed<Curve<Vector3>>,
    /// The curve's `u` where the spine's is zero and where it is the spine's span, the larger.
    pub range: (f64, f64),
    /// How far the curve may be from where the ball touches the face.
    pub error: f64,
}

impl Contact {
    /// The curve's `u` where the spine's is `u` of `span`.
    pub fn at(&self, u: f64, span: f64) -> f64 {
        self.range.0 + (self.range.1 - self.range.0) * u / span
    }
}

/// The ruled surface between the two contact curves, the straight section of a fillet.
pub(super) struct Strip {
    /// Its `u` is the spine's less where the strip starts along it; its `v` runs from the first
    /// face's contact at 0 to the second's.
    pub surface: Placed<Surface>,
    /// `[u0, v0, u1, v1]` of the surface's parameters, which the strip covers.
    pub rectangle: [f64; 4],
    /// Each contact, its `u` a linear function of the strip's, and how far it may be from its
    /// face and from where the ball touches the face.
    pub contacts: [Contact; 2],
    /// Each contact's pcurve on its face, sharing the contact's `u`, where one is known.
    pub pcurves: [Option<Pcurve>; 2],
}

/// A piece of the pipe about a spine, or of its reflection: a whole circle swept from `from` to
/// `to` of the spine's `u`, the sweep's `v` being the spine's `u` less `from`, in the planes square
/// to the sweep's path.
struct Pipe {
    surface: Arc<Placed<Surface>>,
    frame: Arc<SweepFrame>,
    from: f64,
    to: f64,
    /// How far the sweep's path may be from the spine.
    error: f64,
    /// Whether each circle is the ball's in its plane reflected about the line between the
    /// contacts there, about a centre off the path by the frame's offset.
    mirror: bool,
    /// A proven bound on how far the offset is from the centre, in each circle's plane, of the
    /// ball at the spine's same `u` reflected about the line between its contacts.
    shift: f64,
}

/// Where the ball touches a face in the plane of a pipe's circle.
struct Touch {
    point: Point3,
    /// The contact's angle about the circle's centre from the frame's x.
    angle: f64,
    /// How far along the spine the ball whose contact this is has its centre from the circle's.
    along: f64,
}

impl Pipe {
    fn length(&self) -> f64 {
        self.to - self.from
    }

    /// The frame's origin, x and y where the spine's `u` is `from` plus `v`.
    fn axes(&self, v: f64) -> Result<[Vector3; 3], OpError> {
        axes(&self.frame, v)
    }

    fn touch(&self, spine: &Spine<'_>, i: usize, v: f64, stop: f64) -> Result<Touch, OpError> {
        touch(&self.frame, self.from, spine, i, v, stop)
    }

    /// The pcurve on the pipe of where the ball touches face `i`, its `u` being `v`, and its first
    /// parameter `r` times the contact's angle from the frame's x, within half a turn of `near`
    /// at the start, or where `long` more than half a turn the other way; with the furthest its
    /// points are from the contacts at [`ANGLE_STEPS`] along it. `UNPLACED` where a contact is
    /// further from its point than the spine, the path and the fits allow.
    fn contact(
        &self,
        spine: &Spine<'_>,
        i: usize,
        r: f64,
        (near, long): (f64, bool),
        tolerance: f64,
    ) -> Result<(Pcurve, f64), OpError> {
        let size = spine.size_at(self.from, i, self.mirror, r)?;
        let share = tolerance * FIT_SHARE;
        let stop = rounding::stop(share, size);
        let step = self.length() / ANGLE_STEPS as f64;
        let touches_of = |i: usize| {
            (0..=ANGLE_STEPS)
                .map(|k| self.touch(spine, i, step * k as f64, stop))
                .collect::<Result<Vec<_>, _>>()
        };
        let touches = touches_of(i)?;
        // A mirrored circle's distance from a contact is the plain circle's from the other.
        let others = match self.mirror {
            true => touches_of(1 - i)?,
            false => Vec::new(),
        };
        let turns = touches
            .iter()
            .enumerate()
            .try_fold(Vec::new(), |mut turns, (k, t)| {
                let last = turns.last().copied().unwrap_or(near);
                let turn = wrapped(t.angle - last);
                // Near half a turn, the step could have gone either way round.
                if k > 0 && turn.abs() > MOST_TURN {
                    return Err(OpError::Unsupported(
                        "a fillet whose contacts turn too fast about its spine",
                    ));
                }
                turns.push(last + turn);
                Ok::<_, OpError>(turns)
            })?;
        let turns = match (long, turns.first()) {
            (true, Some(&first)) => {
                let shift = -TAU * (first - near).signum();
                turns.iter().map(|t| t + shift).collect()
            }
            _ => turns,
        };
        let point = |v: Umm| {
            let nearest = turns[((v.0 / step).round().max(0.) as usize).min(ANGLE_STEPS)];
            let theta = self
                .touch(spine, i, v.0, stop)
                .map_or(f64::NAN, |t| nearest + wrapped(t.angle - nearest));
            Vector2::new(r * theta, v.0)
        };
        let fit = NurbsCurve::approximate(point, (Umm(0.), Umm(self.length())), share)?;
        let pcurve = Pcurve::new(Curve::Nurbs(fit.curve), Rigid::new(fit.isometry)?);
        let contact = spine.segment.error.bound();
        touches
            .iter()
            .enumerate()
            .try_fold(0., |most: f64, (k, t)| {
                let on = self.surface.point(pcurve.point(Umm(step * k as f64)));
                let gap = (on - t.point).length();
                // A contact is within the spine's error of its ball, twice (in the plane and
                // across it); that ball is `along` along the spine from the circle's centre, plus
                // the path's error, which puts the contact `along² / r` off the circle to second
                // order. The pcurve's fit and the placing in the plane add `share` and `stop`.
                // The second-order term is taken only within a share of the tolerance. A mirrored
                // circle is the plain one reflected about the line between the contacts in its
                // plane, so a contact is as far from it as the other contact is from the plain
                // one, with that contact's placing and the offset's fit.
                // The offset is fitted to the reflected centre of the ball at the circle's `u`,
                // which is `drift` from that of the contacts placed in its plane.
                let (lag, mirrored) = match others.get(k) {
                    Some(other) => {
                        let drift = self.drift(spine, step * k as f64, [t.point, other.point])?;
                        (other.along * other.along / r, stop + self.shift + drift)
                    }
                    None => (t.along * t.along / r, 0.),
                };
                let allowed =
                    2. * contact + self.error + share + stop + lag + mirrored + rounding::of(size);
                // Refused also where a gap is not a number.
                match gap <= allowed && lag <= share {
                    true => Ok(most.max(gap)),
                    false => Err(OpError::Unsupported(UNPLACED)),
                }
            })
            .map(|gap| (pcurve, gap))
    }

    /// How far the centre a mirrored pipe's offset is fitted to at `v` is from the sum of
    /// `placed`, the contacts placed in the circle's plane there, less the plain frame's origin.
    /// Zero for a pipe that is not mirrored.
    fn drift(&self, spine: &Spine<'_>, v: f64, placed: [Point3; 2]) -> Result<f64, OpError> {
        let Some((plain, _)) = self.frame.shift() else {
            return Ok(0.);
        };
        let reflected = Reflected {
            spine,
            frame: plain,
            from: self.from,
        };
        let (moved, [o, x, y]) = reflected.moved(v)?;
        let fitted = x * moved.dot(x) + y * moved.dot(y);
        Ok((fitted - ((placed[0] - o) + (placed[1] - o))).length())
    }

    /// The arc of the pipe's circle at `v` from the first parameter `along[0]` to `along[1]`, and
    /// its length.
    fn arc(&self, v: f64, along: [f64; 2], r: f64) -> Result<(Arc<SpaceCurve>, f64), OpError> {
        let [o, x, y] = self.axes(v)?;
        let [from, to] = along.map(|a| a / r);
        let (sin, cos) = real::sin_cos(from);
        let isometry = isometry_from_axes(o, x.cross(y) * (to - from).signum(), x * cos + y * sin)?;
        let length = r * (to - from).abs();
        let curve = SpaceCurve::free(
            Curve::Circle(Circle::new(r, length)?),
            Rigid::new(isometry)?,
        );
        Ok((Arc::new(curve), length))
    }
}

/// The origin, x and y of `frame` at `v`.
fn axes(frame: &SweepFrame, v: f64) -> Result<[Vector3; 3], OpError> {
    let at = frame
        .derivatives::<1>(Umm(v))
        .ok_or(GeometryError::UndefinedFrame)?;
    Ok([at.origin[0], at.axes[0][0], at.axes[1][0]])
}

/// Where the ball touches face `i` in the plane of `frame` at `v`, to `stop` from it: the contact
/// of the ball centred nearest the spine's `u` of `from + v` whose contact is in that plane. Past
/// an open spine's end, the contact at the end. `UNPLACED` where the steps do not reach `stop`.
fn touch(
    frame: &SweepFrame,
    from: f64,
    spine: &Spine<'_>,
    i: usize,
    v: f64,
    stop: f64,
) -> Result<Touch, OpError> {
    let [o, x, y] = axes(frame, v)?;
    let z = x.cross(y);
    // The steps keep `u` as it is, so that they do not jump at a closed spine's seam.
    let off = |u: f64| -> Result<(f64, f64, Point3), OpError> {
        let q = spine.contact(i, spine.place(u))?.0;
        Ok((u, (q - o).dot(z), q))
    };
    let start = from + v;
    let mut before = off(start)?;
    // The contact's `u` runs at about the spine's speed, which is about one.
    let mut now = off(before.0 - before.1)?;
    for _ in 0..SECANT_STEPS {
        if now.1.abs() <= stop || now.1 == before.1 {
            break;
        }
        let next = now.0 - now.1 * (now.0 - before.0) / (now.1 - before.1);
        before = now;
        now = off(next)?;
    }
    let (u, off, point) = match now.1.abs() <= before.1.abs() {
        true => now,
        false => before,
    };
    let at_end = !spine.segment.closed && spine.place(u) != u;
    // Refused also where the distance is not a number.
    if !(off.abs() <= stop || at_end) {
        return Err(OpError::Unsupported(UNPLACED));
    }
    let d = point - o;
    let centre = |u: f64| spine.segment.point(spine.place(u));
    Ok(Touch {
        point,
        angle: real::atan2(d.dot(y), d.dot(x)),
        along: (centre(u) - centre(start)).length(),
    })
}

/// `angle` less the whole turns that bring it nearest zero.
fn wrapped(angle: f64) -> f64 {
    angle - TAU * (angle / TAU).round()
}

/// The fillet along a spine whose contacts do not move with it as a line's or a circle's do: the
/// pipe about the spine, or for a mirrored arc about the reflected centres, a whole circle of
/// radius `r` swept along it, between the contacts the shorter or the longer way. A closed spine
/// is cut half way into two faces.
fn pipe(
    operation: &mut Operation,
    spine: &Spine<'_>,
    r: f64,
    arc: SectionArc,
    tolerance: f64,
) -> Result<(), OpError> {
    let mirror = arc.mirror();
    let span = spine.span();
    let ranges = match spine.segment.closed {
        true => vec![[0., span / 2.], [span / 2., span]],
        false => vec![[0., span]],
    };
    let options = FrameOptions {
        profile_radius: r,
        tolerance: tolerance * FIT_SHARE,
        ..FrameOptions::default()
    };
    let too_large = OpError::Unsupported(match mirror {
        true => MIRRORED_TOO_LARGE,
        false => TOO_LARGE,
    });
    let mut x = spine.contact(0, 0.)?.0 - spine.segment.point(0.);
    let mut pipes = Vec::with_capacity(ranges.len());
    for [from, to] in ranges {
        let ends = [spine.heading(from)?, spine.heading(to)?];
        let (path, error) = path(spine, [from, to], ends, tolerance)?;
        let plain = golf_surfacing::rotation_minimizing_frame(path, x, &options)?;
        let (frame, shift) = match mirror {
            true => reflected(spine, plain, [from, to], tolerance)?,
            false => (plain, 0.),
        };
        let frame = Arc::new(frame);
        let profile = Pcurve::new(Curve::Circle(Circle::new(r, TAU * r)?), Rigid::IDENTITY);
        let sweep =
            Sweep::new(profile, frame.clone(), [Umm(0.), Umm(to - from)]).map_err(|e| match e {
                GeometryError::SweepRegularity => too_large.clone(),
                e => e.into(),
            })?;
        let pipe = Pipe {
            surface: Arc::new(Placed::new(Surface::from(sweep), Rigid::IDENTITY)),
            frame,
            from,
            to,
            error,
            mirror,
            shift,
        };
        x = pipe.axes(pipe.length())?[1];
        pipes.push(pipe);
    }
    let placed = pipes
        .iter()
        .map(|p| {
            let (a, gap_a) = p.contact(spine, 0, r, (0., false), tolerance)?;
            let near = a.point(Umm(0.)).u() / r;
            let (b, gap_b) = p.contact(spine, 1, r, (near, arc.complement()), tolerance)?;
            Ok(([a, b], gap_a.max(gap_b)))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let gap = placed.iter().map(|(_, gap)| *gap).fold(0., f64::max);
    let pcurves = placed
        .into_iter()
        .map(|(pcurves, _)| pcurves)
        .collect::<Vec<_>>();
    // How far apart a closed spine's contacts are on the pipe where its last piece ends and its
    // first starts, which one arc joins. Both ends' circles are square to the spine's heading
    // there, so the same contacts are placed on them, each within its pcurve's fit and its
    // placing. A mirrored circle there is about the sum of the contacts of the ball at the seam
    // less its plain centre, which its offset's fit passes through at its ends, the same at both.
    let closing = match (spine.segment.closed, pipes.first(), pipes.last()) {
        (true, Some(first), Some(last)) => {
            let size = rounding::size_of([first.axes(0.)?[0]]) + r;
            let share = tolerance * FIT_SHARE;
            let stop = rounding::stop(share, size);
            let allowed = 2. * share + 2. * stop + rounding::of(size);
            let closing = (0..2)
                .map(|i| {
                    let start = first.surface.point(pcurves[0][i].point(Umm(0.)));
                    let end = last
                        .surface
                        .point(pcurves[pipes.len() - 1][i].point(Umm(last.length())));
                    (end - start).length()
                })
                .fold(0., f64::max);
            // Refused also where the distance is not a number.
            match closing <= allowed {
                true => closing,
                false => return Err(OpError::Unsupported(UNPLACED)),
            }
        }
        _ => 0.,
    };
    let tolerance = tolerance.max(gap).max(closing);
    let first = |k: usize, v: f64| pcurves[k].each_ref().map(|p| p.point(Umm(v)).u());
    // The arc across the pipe at the start of each piece, and at the end of the last where the
    // spine is open; a closed spine's last piece ends at the first's start.
    let mut arcs = pipes
        .iter()
        .enumerate()
        .map(|(k, p)| p.arc(0., first(k, 0.), r))
        .collect::<Result<Vec<_>, OpError>>()?;
    if !spine.segment.closed
        && let Some(last) = pipes.last()
    {
        arcs.push(last.arc(last.length(), first(pipes.len() - 1, last.length()), r)?);
    }
    let (at, normal) = spine.reference(span / 2., mirror)?;
    let middle = pipes
        .iter()
        .zip(&pcurves)
        .find(|(p, _)| p.from <= span / 2. && span / 2. <= p.to)
        .map_or(at, |(p, [a, _])| {
            p.surface.point(a.point(Umm(span / 2. - p.from)))
        });
    let same_sense = orient::same_sense(&pipes[0].surface, middle, normal)?;
    {
        let mut batch = operation.batch()?;
        let mut assembler = Assembler::with_merge(&mut batch, tolerance, tolerance);
        let mut faces = Vec::with_capacity(pipes.len());
        for (k, (p, [a, b])) in pipes.iter().zip(&pcurves).enumerate() {
            let length = p.length();
            let [start, end] = [&arcs[k], &arcs[(k + 1) % arcs.len()]];
            let [ua, ub] = first(k, 0.);
            let way = (ub - ua).signum();
            let on = |pcurve: &Pcurve| -> Result<Arc<SpaceCurve>, OpError> {
                Ok(Arc::new(SpaceCurve::on_surface(
                    p.surface.clone(),
                    pcurve.clone(),
                )?))
            };
            // The arc's pcurve: along the first parameter from the first contact at `v`.
            let across = |v: f64, arc_length: f64| -> Result<Arc<Pcurve>, OpError> {
                let from = Point2::new(a.point(Umm(v)).u(), v);
                let (line, placement) =
                    Line::between(&from, &(from + Vector2::new(way * arc_length, 0.)))?;
                Ok(Arc::new(Pcurve::new(
                    Curve::Line(line),
                    Rigid::new(placement)?,
                )))
            };
            let runs = [
                Run {
                    curve: on(a)?,
                    from: 0.,
                    to: length,
                    pcurve: Some(Arc::new(a.clone())),
                    source: None,
                },
                Run {
                    curve: end.0.clone(),
                    from: 0.,
                    to: end.1,
                    pcurve: Some(across(length, end.1)?),
                    source: None,
                },
                Run {
                    curve: on(b)?,
                    from: length,
                    to: 0.,
                    pcurve: Some(Arc::new(b.clone())),
                    source: None,
                },
                Run {
                    curve: start.0.clone(),
                    from: start.1,
                    to: 0.,
                    pcurve: Some(across(0., start.1)?),
                    source: None,
                },
            ];
            // The loop runs anticlockwise in the parameters where the first contact's is the
            // larger, which has the face on its left where its normal is the surface's.
            let runs = match (way < 0.) == same_sense {
                true => runs.to_vec(),
                false => runs.iter().rev().map(Run::reversed).collect(),
            };
            let coedges = runs
                .iter()
                .map(|run| assembler.coedge(run))
                .collect::<Result<Vec<_>, _>>()?;
            faces.push(assembler.edit.add_placed_face(
                &p.surface,
                same_sense,
                vec![coedges],
                tolerance,
            )?);
        }
        let shell = assembler.edit.add_shell(faces)?;
        assembler.edit.add_sheet(shell, None)?;
        batch.materialize()?;
    }
    Ok(())
}

/// The spine from `from` to `to` of its `u`, with `u` from zero there, as a path whose curvature
/// changes continuously, and how far it may be from the spine: the spine's own curve where it has
/// that, and otherwise a fit within a share of `tolerance`. A spline path is turned at each end to
/// the unit direction `ends` gives there.
pub(super) fn path(
    spine: &Spine<'_>,
    [from, to]: [f64; 2],
    ends: [Vector3; 2],
    tolerance: f64,
) -> Result<(Placed<Curve<Vector3>>, f64), OpError> {
    let segment = &spine.segment;
    let smooth = |curve: &Curve<Vector3>| {
        curve
            .derivative_breaks()
            .iter()
            .all(|&(_, continuity)| continuity >= 2)
    };
    let share = tolerance * FIT_SHARE;
    let (curve, isometry, error) = match piece(&segment.curve, from, to)? {
        Some(curve) if smooth(&curve) => (curve, segment.isometry, 0.),
        _ => {
            let fit = NurbsCurve::approximate(
                |u| segment.point(from + u.0),
                (Umm(0.), Umm(to - from)),
                share,
            )?;
            let curve = Curve::Nurbs(fit.curve);
            if !smooth(&curve) {
                return Err(OpError::Unsupported(
                    "a fillet whose spine is not smooth enough to sweep",
                ));
            }
            (curve, Rigid::new(fit.isometry)?, share)
        }
    };
    let Curve::Nurbs(nurbs) = &curve else {
        return Ok((Placed::new(curve, isometry), error));
    };
    let back = isometry.rotation().inverse();
    match headed(nurbs, ends.map(|end| back * end), share)? {
        Some((headed, moved)) => Ok((Placed::new(Curve::Nurbs(headed), isometry), error + moved)),
        None => Ok((Placed::new(curve, isometry), error)),
    }
}

/// `plain`, the frame of the pipe about the spine from `from` to `to` of its `u`, shifted so that
/// each of its circles is reflected about the line between the contacts in its plane: its origin
/// moved, in the frame's plane, to the sum of where the ball centred at the spine's same `u`
/// touches each face less the origin; with a proven bound, within a share of `tolerance`, on how
/// far the shifted origin is from that. `UNPROVEN_OFFSET` where no such bound is found.
fn reflected(
    spine: &Spine<'_>,
    plain: SweepFrame,
    [from, to]: [f64; 2],
    tolerance: f64,
) -> Result<(SweepFrame, f64), OpError> {
    let share = tolerance * FIT_SHARE;
    let length = to - from;
    let reflected = Reflected {
        spine,
        frame: &plain,
        from,
    };
    let fit = NurbsCurve::approximate(
        |v| reflected.target(v.0).unwrap_or(Vector2::splat(f64::NAN)),
        (Umm(0.), Umm(length)),
        share,
    )
    .map_err(|e| match e {
        GeometryError::NotFinite => OpError::Unsupported(UNPROVEN_OFFSET),
        e => e.into(),
    })?;
    let offset = Pcurve::new(Curve::Nurbs(fit.curve), Rigid::new(fit.isometry)?);
    let error = reflected.fit_error(&offset, length, share)?;
    Ok((SweepFrame::shifted(plain, offset)?, error))
}

/// The centres a mirrored pipe's frame is shifted to, from the plain frame of the pipe about the
/// spine from `from` of its `u`.
struct Reflected<'a, 'b> {
    spine: &'a Spine<'b>,
    frame: &'a SweepFrame,
    from: f64,
}

impl Reflected<'_, '_> {
    /// The contacts of the ball centred at the spine's `u` of `from` plus `v`, summed, less twice
    /// the frame's origin at `v`; with the origin and axes there.
    fn moved(&self, v: f64) -> Result<(Vector3, [Vector3; 3]), OpError> {
        let [o, x, y] = axes(self.frame, v)?;
        let [a, b] = [0, 1].map(|i| self.spine.contact(i, self.from + v));
        Ok(((a?.0 - o) + (b?.0 - o), [o, x, y]))
    }

    /// [`Self::moved`] in the frame's x and y at `v`: the centre of the ball's circle there,
    /// reflected about the line between its contacts, from the frame's origin.
    fn target(&self, v: f64) -> Result<Vector2, OpError> {
        let (moved, [_, x, y]) = self.moved(v)?;
        Ok(Vector2::new(moved.dot(x), moved.dot(y)))
    }

    /// A proven bound on how far `offset`, over `v` from 0 to `length`, is from
    /// [`Self::target`]. Over each part where `offset`, the frame and the contacts' pcurves have
    /// continuous second derivatives, the gap is at most the larger gap at the part's ends plus
    /// its width squared over 8 times a bound on the gap's second derivative; each part is halved
    /// until that meets `need`, or into [`OFFSET_PROOF_PIECES`] parts. `UNPROVEN_OFFSET` where
    /// the bound is past `need`, or a face, a pcurve or the frame has no proven bounds.
    fn fit_error(&self, offset: &Pcurve, length: f64, need: f64) -> Result<f64, OpError> {
        let unproven = OpError::Unsupported(UNPROVEN_OFFSET);
        let Curve::Nurbs(curve) = offset.curve() else {
            return Err(unproven);
        };
        let offset_spans = curve
            .spline()
            .bezier_segments()
            .iter()
            .map(|s| {
                let [_, _, second] = s.derivative_bounds::<3>()?;
                Some((s.domain, second))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(unproven.clone())?;
        let (Some(first), Some(second)) = (
            contact_spans(&self.spine.contacts[0]),
            contact_spans(&self.spine.contacts[1]),
        ) else {
            return Err(unproven);
        };
        let contact_spans = [first, second];
        let mut breaks = offset_spans
            .iter()
            .map(|((_, end), _)| *end)
            .chain(self.frame.derivative_breaks().into_iter().map(|u| u.0))
            .chain(
                contact_spans
                    .iter()
                    .flatten()
                    .map(|((_, end), _)| end - self.from),
            )
            .filter(|&v| 0. < v && v < length)
            .chain([0., length])
            .collect::<Vec<_>>();
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        let mut parts = breaks.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>();
        let mut count = parts.len();
        let mut most = 0_f64;
        while let Some((a, b)) = parts.pop() {
            let (bound, [gap, bend]) =
                self.part_error(offset, (a, b), &offset_spans, &contact_spans)?;
            if bound <= need {
                most = most.max(bound);
                continue;
            }
            // Split into parts narrow enough for this part's bend to meet `need` past its gaps,
            // at least two, and at most `OFFSET_SPLIT`, as a wide part's bend is larger than its
            // parts'.
            let h = b - a;
            let wanted = (h / (8. * (need - gap) / bend).sqrt()).ceil();
            let pieces = match wanted.is_finite() && wanted >= 2. {
                true => (wanted as usize).min(OFFSET_SPLIT),
                false => 2,
            };
            // Refused also where the bound is not a number.
            if !(count + pieces <= OFFSET_PROOF_PIECES && bound.is_finite() && gap < need) {
                return Err(unproven);
            }
            let step = h / pieces as f64;
            parts.extend((0..pieces).map(|k| {
                let end = match k + 1 == pieces {
                    true => b,
                    false => a + step * (k + 1) as f64,
                };
                (a + step * k as f64, end)
            }));
            count += pieces - 1;
        }
        Ok(most)
    }

    /// The bound [`Self::fit_error`] takes over the part from `a` to `b`, from bounds on the
    /// offset's second derivative over each of its spans and on each contact pcurve's first and
    /// second over each of its own; infinite where the frame or a face has none there.
    ///
    /// The target is `(x · m, y · m)` with `m = A + B - 2 o`, so its second derivative is at most
    /// `|(x'', y'')| |m| + 2 |(x', y')| |m'| + |m''|`. Each first derivative there, of the frame
    /// and of `m`, and the frame's second, is at most its value at `a` plus the part's width times
    /// a bound on the next derivative over the part. Each contact `S(p)` has `|S''|` at most
    /// `(|S_uu| + 2 |S_uv| + |S_vv|) |p'|² + (|S_u| + |S_v|) |p''|`, over the box of parameters the
    /// pcurve may reach from its point at `a`.
    fn part_error(
        &self,
        offset: &Pcurve,
        (a, b): (f64, f64),
        offset_spans: &[((f64, f64), f64)],
        contact_spans: &[SpanBounds; 2],
    ) -> Result<(f64, [f64; 2]), OpError> {
        let unbounded = (f64::INFINITY, [f64::INFINITY; 2]);
        let h = b - a;
        let meets = |(s0, s1): (f64, f64), (a, b): (f64, f64)| s0 <= b && a <= s1;
        let offset_bend = offset_spans
            .iter()
            .filter(|(span, _)| meets(*span, (a, b)))
            .fold(0_f64, |most, (_, second)| most.max(*second));
        let (Some(bounds), Some(at)) = (
            self.frame.bounds(Umm(a), Umm(b)),
            self.frame.derivatives::<3>(Umm(a)),
        ) else {
            return Ok(unbounded);
        };
        // A derivative over the part is at most its value at `a`, with its rounding, plus the
        // part's width times the bound on the next.
        let over =
            |value: Vector3, next: f64| value.length() + rounding::of(value.length()) + h * next;
        let range = (self.from + a, self.from + b);
        let mut m1 = -(at.origin[1] * 2.);
        let mut m1_size = m1.length();
        let mut m2 = 2. * over(at.origin[2], bounds.origin[2]);
        for (i, spans) in contact_spans.iter().enumerate() {
            let [p1, p2] = spans
                .iter()
                .filter(|(span, _)| meets(*span, range))
                .fold([0_f64; 2], |[f, s], (_, [g, t])| [f.max(*g), s.max(*t)]);
            let pcurve = &self.spine.contacts[i];
            let centre = pcurve.point(Umm(range.0));
            let placed = &self.spine.face(i).geometry.surface;
            let surface = placed.geometry.as_ref();
            let Some([su, sv, suu, suv, svv]) = surface_bounds(surface, centre, p1 * h) else {
                return Ok(unbounded);
            };
            let Some([_, p]) = pcurve.derivatives::<2>(Umm(range.0)) else {
                return Ok(unbounded);
            };
            let [du, dv] = surface.derivatives(centre);
            let along = placed.isometry.rotation() * (du * p.x + dv * p.y);
            m1 += along;
            m1_size += along.length();
            m2 += (suu + 2. * suv + svv) * p1 * p1 + (su + sv) * p2;
        }
        let m1 = m1.length() + rounding::of(m1_size) + h * m2;
        let gap = |v: f64| -> Result<(f64, Vector3, f64), OpError> {
            let (moved, [o, ..]) = self.moved(v)?;
            let target = self.target(v)?;
            let size = rounding::size_of([o, o + moved]);
            Ok(((offset.point(Umm(v)).0 - target).length(), moved, size))
        };
        let (gap_a, moved, size_a) = gap(a)?;
        let (gap_b, _, size_b) = gap(b)?;
        let m0 = moved.length() + h * m1;
        let [x, y] = [0, 1].map(|k| {
            [
                over(at.axes[k][1], bounds.axes[k][1]),
                over(at.axes[k][2], bounds.axes[k][2]),
            ]
        });
        let target_bend = real::hypot(x[1], y[1]) * m0 + 2. * real::hypot(x[0], y[0]) * m1 + m2;
        let gap = gap_a.max(gap_b) + rounding::of(size_a.max(size_b));
        let bend = offset_bend + target_bend;
        Ok((gap + h * h / 8. * bend, [gap, bend]))
    }
}

/// Ranges of a curve's `u`, each with bounds on its first and second derivatives there.
type SpanBounds = Vec<((f64, f64), [f64; 2])>;

/// Bounds on the first and second derivatives of `pcurve` over each Bézier piece of a spline, or
/// over every `u` of a line, circle, ellipse or sinusoid. `None` for other kinds and where a piece
/// has none.
fn contact_spans(pcurve: &Pcurve) -> Option<SpanBounds> {
    let origin = pcurve.origin();
    match pcurve.curve() {
        Curve::Nurbs(c) => c
            .spline()
            .bezier_segments()
            .iter()
            .map(|s| {
                let [_, first, second] = s.derivative_bounds::<3>()?;
                Some(((s.domain.0 + origin, s.domain.1 + origin), [first, second]))
            })
            .collect(),
        curve => {
            // `d u + a cos ωu + b sin ωu`, whose derivatives are `d` and `ω` times waves no longer
            // than the sum of `a` and `b`, and `ω²` times a wave.
            let wave = curve.sinusoid()?;
            let first =
                wave.d().length() + wave.omega().abs() * (wave.a().length() + wave.b().length());
            let second = wave.second_most();
            Some(vec![(
                (f64::NEG_INFINITY, f64::INFINITY),
                [first + rounding::of(first), second + rounding::of(second)],
            )])
        }
    }
}

/// Proven bounds on `|S_u|`, `|S_v|`, `|S_uu|`, `|S_uv|` and `|S_vv|` of `surface` over the box of
/// its parameters within `reach` of `centre` each way: [`Surface::box_derivative_bounds`] where it
/// has them, and otherwise its proven second bounds, with its first derivatives at `centre` plus
/// how far those let them change across the box. `None` where neither is proven.
fn surface_bounds(surface: &Surface, centre: UVmm, reach: f64) -> Option<[f64; 5]> {
    let near = Vector2::splat(reach);
    let (lo, hi) = (UVmm(centre.0 - near), UVmm(centre.0 + near));
    if let Some(bounds) = surface.box_derivative_bounds(lo, hi) {
        return Some(bounds);
    }
    let second = surface.second_bounds(lo, hi);
    if !second.error.is_proven() {
        return None;
    }
    let [suu, suv, svv] = second.value.map(|b| b + second.error.bound());
    let [su, sv] = surface.derivatives(centre).map(|d| d.length());
    let bounds = [
        su + reach * (suu + suv) + rounding::of(su),
        sv + reach * (suv + svv) + rounding::of(sv),
        suu,
        suv,
        svv,
    ];
    bounds.iter().all(|b| b.is_finite()).then_some(bounds)
}

/// `curve` with its derivative at each end turned to the unit direction `ends` gives there, its
/// length kept, moving no point of it more than `most`; with how far it moves a point at most.
/// `None` where it is rational, not clamped at both ends, or has fewer than four control points.
fn headed(
    curve: &NurbsCurve<Vector3>,
    ends: [Vector3; 2],
    most: f64,
) -> Result<Option<(NurbsCurve<Vector3>, f64)>, OpError> {
    let clamped = |ends: &[f64]| ends.iter().all(|&k| k == ends[0]);
    let mut nurbs = curve.spline().clone();
    let degree = nurbs.degree();
    let knots = nurbs.knots().knots();
    if nurbs.is_rational()
        || nurbs.knots().is_closed()
        || nurbs.control_points().len() < 4
        || !clamped(&knots[..=degree])
        || !clamped(&knots[knots.len() - 1 - degree..])
    {
        return Ok(None);
    }
    // A clamped spline's derivative at an end runs along its first or last leg of control points,
    // which turning moves by its length times the turn. The leg is the end span's length over the
    // degree times the speed, so a knot inserted that share of the span from the end shortens it
    // until turning it moves it by `most / 2`.
    let move_of = |nurbs: &golf_core::nurbs::Spline<Vector3>, end: usize| {
        let points = nurbs.control_points().collect::<Vec<_>>();
        let [tip, next] = match end {
            0 => [points[0], points[1]],
            _ => [points[points.len() - 1], points[points.len() - 2]],
        };
        let leg = next - tip;
        let way = match end {
            0 => ends[0],
            _ => -ends[1],
        };
        (
            tip + way * leg.length(),
            (tip + way * leg.length() - next).length(),
        )
    };
    for end in 0..2 {
        let moved = move_of(&nurbs, end).1;
        if moved > most / 2. {
            let knots = nurbs.knots().knots();
            let at = match end {
                0 => knots[degree] + (knots[degree + 1] - knots[degree]) * most / 2. / moved,
                _ => {
                    let last = knots.len() - 1 - degree;
                    knots[last] - (knots[last] - knots[last - 1]) * most / 2. / moved
                }
            };
            nurbs = nurbs.insert_knot(at, 1)?;
        }
    }
    let ([first, last], [moved_first, moved_last]) = {
        let (first, moved_first) = move_of(&nurbs, 0);
        let (last, moved_last) = move_of(&nurbs, 1);
        ([first, last], [moved_first, moved_last])
    };
    let mut points = nurbs.control_points().collect::<Vec<_>>();
    let count = points.len();
    points[1] = first;
    points[count - 2] = last;
    let headed = golf_core::nurbs::Spline::new(nurbs.knots().clone(), points, None)?;
    // Each point of the curve is a weighted mean of its control points, with weights at most one.
    Ok(Some((NurbsCurve::new(headed)?, moved_first + moved_last)))
}

/// The part of `curve` from `from` to `to` of its `u`, with `u` from zero there, where it can be
/// cut there exactly.
fn piece(curve: &Curve<Vector3>, from: f64, to: f64) -> Result<Option<Curve<Vector3>>, OpError> {
    if from == 0. && to == curve.span() {
        return Ok(Some(curve.clone()));
    }
    Ok(match curve {
        Curve::Ellipse(e) => {
            let way = e.arc().signum();
            Some(Curve::Ellipse(Ellipse::new(
                e.x_radius(),
                e.y_radius(),
                e.start() + way * from / e.scale(),
                way * (to - from),
            )?))
        }
        Curve::Nurbs(n) => Some(Curve::Nurbs(NurbsCurve::new(
            n.spline()
                .segment(from, to)
                .and_then(|s| s.reparameterized(0., to - from))?,
        )?)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_3;

    use golf_spaces::Error;
    use golf_spaces::Isometry3;

    use super::*;

    #[test]
    fn planar_face_normals_match_the_surface_at_each_parameter() {
        let part = crate::cuboid(2., 3., 4.).expect("a valid box").0;
        for (key, _) in part.faces() {
            let face = Face::of(&part, key).expect("a planar face");
            for uv in [UVmm::new(0., 0.), UVmm::new(-2., 3.), UVmm::new(1e6, -1e6)] {
                assert_eq!(
                    Some(face.normal(uv).expect("a plane has a normal")),
                    face.geometry.surface.outward_normal(uv, face.same_sense),
                );
                let point = face.geometry.surface.point(uv);
                assert_eq!(
                    face.normal_at(point).expect("a plane has a normal"),
                    face.normal(uv).expect("a plane has a normal"),
                );
            }
        }
    }

    const R: f64 = 0.5;
    const LENGTH: f64 = 4.;
    /// Where the line spine starts.
    const START: Point3 = Point3::new(0., 0., R);

    /// The angle about the spine of the second contact at the spine's `u`, from -z towards -x.
    fn turn(u: f64) -> f64 {
        FRAC_PI_3 * (1. + u / LENGTH)
    }

    /// Where a ball of radius `R` on the spine at `u` touches the second face.
    fn second(u: f64) -> Point3 {
        let (sin, cos) = real::sin_cos(turn(u));
        START + Vector3::Y * u - (Vector3::Z * cos + Vector3::X * sin) * R
    }

    fn sheet_of(surface: Surface, isometry: Isometry3, rectangle: [f64; 4]) -> Part {
        let surface = Placed::new(surface, Rigid::new(isometry).expect("a finite placement"));
        crate::face_on_domain(surface, true, rectangle, BASE_TOLERANCE)
            .expect("a rectangle of the surface")
            .0
    }

    /// A pcurve through `point` at each `u` from 0 to [`LENGTH`].
    fn pcurve(point: impl Fn(f64) -> Vector2) -> Pcurve {
        let fit = NurbsCurve::approximate(|u| point(u.0), (Umm(0.), Umm(LENGTH)), BASE_TOLERANCE)
            .expect("a fit of a line in the parameters");
        Pcurve::new(
            Curve::Nurbs(fit.curve),
            Rigid::new(fit.isometry).expect("a finite placement"),
        )
    }

    /// A line spine along y, `R` above the floor z = 0, which the ball touches below it, and `R`
    /// from the axis of the pipe about the spine, which it touches round a helix turning a sixth
    /// of a turn: the second contact turns about the spine as the ball moves along it.
    fn turning(section: Section) -> Part {
        lifted(section, 0., Error::ZERO)
            .expect("a fillet whose contact turns")
            .0
    }

    /// The fillet of [`turning`] with the spine moved `lift` up from where the ball touches the
    /// faces, said to be within `error` of its contacts.
    fn lifted(
        section: Section,
        lift: f64,
        error: Error,
    ) -> Result<(Part, OperationRecord), OpError> {
        let (plane, flat) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
        let floor = sheet_of(Surface::Plane(plane), flat, [-5., -1., 5., 5.]);
        let (cylinder, round) =
            Cylinder::about(START, Vector3::Y, -Vector3::Z, R).expect("a cylinder");
        let pipe = sheet_of(Surface::Cylinder(cylinder), round, [0., -1., 3. * R, 5.]);
        let key = |part: &Part| part.faces().next().expect("one face").0;
        let faces = [
            Face::of(&floor, key(&floor)).expect("a face of the floor"),
            Face::of(&pipe, key(&pipe)).expect("a face of the pipe"),
        ];
        let contacts = [
            pcurve(|u| Vector2::new(0., u)),
            pcurve(|u| Vector2::new(R * turn(u), u)),
        ];
        let start = START + Vector3::Z * lift;
        let (line, isometry) =
            Line::between(&start, &(start + Vector3::Y * LENGTH)).expect("a line");
        let spine = Spine {
            segment: Segment {
                curve: Curve::Line(line),
                isometry: Rigid::new(isometry).expect("a finite placement"),
                pcurves: contacts.clone(),
                closed: false,
                error,
                curve_error: Error::ZERO,
                complete: true,
                touching: false,
                apart: None,
            },
            contacts,
            faces: [&faces[0], &faces[1]],
            distances: [R; 2],
            moved: None,
        };
        // The contact on the pipe is given turning about the spine, which a cylinder's own
        // contact does not, so the swept fillet is made directly.
        let mut operation = Operation::construction()?;
        swept(
            &mut operation,
            &spine,
            R,
            section,
            SectionArc::Short,
            BASE_TOLERANCE,
        )?;
        crate::check::checked(operation, Empty::Refused)
    }

    /// A face beside the seam of an extrusion, whose closed section turns sharply there, is carried
    /// on up to the seam and no further, so that it can still be moved along its normal.
    #[test]
    fn a_carried_on_face_stops_at_a_crease_of_its_surface() {
        let knots = golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 1., 2., 3., 3., 3., 3.],
            3,
            true,
        )
        .expect("a closed clamped knot vector");
        let points = [
            (0., -3.),
            (-3., 0.),
            (-3., 3.),
            (2., 3.),
            (3., 0.),
            (0., -3.),
        ]
        .map(|(x, y)| Vector2::new(x, y))
        .to_vec();
        let section = golf_core::nurbs::Spline::new(knots, points, None).expect("a closed section");
        let section = NurbsCurve::new(section).expect("a section");
        let wall = golf_core::geometry::Extrusion::new(Curve::Nurbs(section), Isometry2::IDENTITY)
            .expect("an extrusion");
        let face = sheet_of(
            Surface::Extrusion(Box::new(wall)),
            Isometry3::IDENTITY,
            [0.25, 0., 1.25, 1.],
        );
        let key = |part: &Part| part.faces().next().expect("one face").0;
        let (sheet, short) = extended(&face, key(&face), 1.).expect("the face carried on");
        assert!(short);
        let side = Face::of(&sheet, key(&sheet)).expect("a face of the sheet");
        let (lo, _) = side
            .geometry
            .domain
            .parameter_box()
            .expect("a face with loops");
        assert_eq!(lo.x.rem_euclid(3.), 0.);
        side.moved(-0.1)
            .expect("the carried-on face moved along its normal");
    }

    /// How far a carried-on surface may be from the surface it carries on, over that surface's
    /// parameters: the rounding of its control points carried on and of the two evaluations.
    const CARRIED: f64 = 1e-11;

    /// A face of an extrusion whose open section ends at the face's sides is carried on past both
    /// ends along the section's end spans, as a NURBS surface with the extrusion's parameters.
    #[test]
    fn a_face_of_an_open_section_extruded_is_carried_on_past_its_ends() {
        let arch = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::bezier(3).expect("a cubic"),
            [(0., 0.), (3., 8.), (7., 8.), (10., 0.)]
                .map(|(x, y)| Vector2::new(x, y))
                .to_vec(),
            None,
        )
        .expect("an arch");
        let (section, placed) = NurbsCurve::standardised(arch).expect("the arch has length");
        let section = Curve::Nurbs(section);
        let span = section.span();
        let wall = Surface::Extrusion(Box::new(
            golf_core::geometry::Extrusion::new(section, placed).expect("an extrusion"),
        ));
        let face = sheet_of(wall.clone(), Isometry3::IDENTITY, [0., 0., span, 1.]);
        let key = |part: &Part| part.faces().next().expect("one face").0;
        let (sheet, short) = extended(&face, key(&face), 1.).expect("the face carried on");
        assert!(!short);
        let side = Face::of(&sheet, key(&sheet)).expect("a face of the sheet");
        let carried = side.geometry.surface.as_geometry();
        assert!(matches!(carried, Surface::Nurbs(_)));
        let (lo, hi) = side
            .geometry
            .domain
            .parameter_box()
            .expect("a face with loops");
        assert!(lo.x < 0. && hi.x > span, "{lo:?} to {hi:?}");
        for k in 0..=8 {
            for v in [0., 0.5, 1.] {
                let uv = UVmm::new(span * f64::from(k) / 8., v);
                let gap = (carried.point(uv) - wall.point(uv)).length();
                assert!(gap <= CARRIED, "{uv:?}: {gap}");
            }
        }
    }

    /// A pipe whose contacts are further from the faces' than its spine's error and its fits allow
    /// is refused; the same pipe about a spine said to be that far from its contacts is not, and
    /// its face's tolerance covers the distance.
    #[test]
    fn a_pipe_is_refused_where_its_contacts_are_further_than_its_spine_allows() {
        let lift = 10. * BASE_TOLERANCE;
        assert_eq!(
            lifted(Section::Circle, lift, Error::ZERO).err(),
            Some(OpError::Unsupported(UNPLACED))
        );
        let (fillet, _) = lifted(Section::Circle, lift, Error::proven(lift))
            .expect("the spine's error allows the contacts' distance");
        assert_eq!(fillet.validate(), Vec::new());
        let (_, rec) = fillet.faces().next().expect("one face");
        assert!(rec.tolerance() >= lift, "{}", rec.tolerance());
    }

    /// The radius of [`round_spine`].
    const ROUND: f64 = 2.;

    /// A closed spine round a circle of radius [`ROUND`] about z, `R` above the floor z = 0,
    /// which the ball touches below it; and the floor.
    fn round_spine<'a>(floor: &'a Face<'a>) -> Spine<'a> {
        let circle = Circle::new(ROUND, TAU * ROUND).expect("a circle");
        let contact = Pcurve::new(Curve::Circle(circle), Rigid::IDENTITY);
        Spine {
            segment: Segment {
                curve: Curve::Circle(circle),
                isometry: Rigid::new(Isometry3::translation(0., 0., R)).expect("a placement"),
                pcurves: [contact.clone(), contact.clone()],
                closed: true,
                error: Error::ZERO,
                curve_error: Error::ZERO,
                complete: true,
                touching: false,
                apart: None,
            },
            contacts: [contact.clone(), contact],
            faces: [floor, floor],
            distances: [R; 2],
            moved: None,
        }
    }

    /// The pipe of radius `R` about a quarter of [`round_spine`]'s circle that starts `behind`
    /// round it before the spine's seam.
    fn pipe_behind(behind: f64) -> Pipe {
        let span = TAU * ROUND;
        let placement =
            Isometry3::translation(0., 0., R) * Isometry3::rotation(-Vector3::Z * behind);
        let path = Placed::new(
            Curve::Circle(Circle::new(ROUND, span / 4.).expect("an arc")),
            Rigid::new(placement).expect("a placement"),
        );
        let options = FrameOptions {
            profile_radius: R,
            tolerance: BASE_TOLERANCE * FIT_SHARE,
            ..FrameOptions::default()
        };
        let frame = Arc::new(
            golf_surfacing::rotation_minimizing_frame(path, -Vector3::Z, &options)
                .expect("a frame round the arc"),
        );
        let profile = Pcurve::new(
            Curve::Circle(Circle::new(R, TAU * R).expect("a circle")),
            Rigid::IDENTITY,
        );
        let sweep = Sweep::new(profile, frame.clone(), [Umm(0.), Umm(span / 4.)])
            .expect("a pipe narrower than the arc's radius");
        Pipe {
            surface: Arc::new(Placed::new(Surface::from(sweep), Rigid::IDENTITY)),
            frame,
            from: 0.,
            to: span / 4.,
            error: 0.,
            mirror: false,
            shift: 0.,
        }
    }

    fn floor_sheet() -> Part {
        let (plane, flat) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
        sheet_of(Surface::Plane(plane), flat, [-5., -5., 5., 5.])
    }

    /// The circle at the pipe's start is before the closed spine's seam, up to 1.3 rad, so the
    /// contact in its plane is across the seam from the spine's `u` there, and more than one step
    /// away: it is placed where the ball below the circle's centre touches the floor. Asked to
    /// place it exactly, the steps do not reach that, and it is refused.
    #[test]
    fn a_contact_across_a_closed_spines_seam_is_placed_there() {
        let floor = floor_sheet();
        let face = Face::of(&floor, floor.faces().next().expect("one face").0)
            .expect("a face of the floor");
        let spine = round_spine(&face);
        let stop = rounding::stop(BASE_TOLERANCE * FIT_SHARE, ROUND + R);
        let bound = stop + rounding::of(ROUND);
        for behind in [0.01, 0.1, 1., 1.3] {
            let touch = pipe_behind(behind)
                .touch(&spine, 0, 0., stop)
                .expect("the contact is placed across the seam");
            let (sin, cos) = real::sin_cos(behind);
            let expected = Point3::new(ROUND * cos, -ROUND * sin, 0.);
            assert!(
                (touch.point - expected).length() <= bound,
                "{behind}: {:?}",
                touch.point
            );
            let chord = 2. * ROUND * real::sin_cos(behind / 2.).0;
            assert!(
                (touch.along - chord).abs() <= bound,
                "{behind}: {}",
                touch.along
            );
        }
        assert_eq!(
            pipe_behind(0.1).touch(&spine, 0, 0., 0.).err(),
            Some(OpError::Unsupported(UNPLACED))
        );
    }

    /// A pipe whose path runs behind its spine has its contacts on it, each placed under its
    /// circle's centre, but their balls are further along the spine than the bound allows.
    #[test]
    fn a_pipe_is_refused_where_its_contacts_balls_are_far_along_the_spine() {
        let floor = floor_sheet();
        let face = Face::of(&floor, floor.faces().next().expect("one face").0)
            .expect("a face of the floor");
        let spine = round_spine(&face);
        let behind = R / ROUND;
        assert_eq!(
            pipe_behind(behind)
                .contact(&spine, 0, R, (0., false), BASE_TOLERANCE)
                .err(),
            Some(OpError::Unsupported(UNPLACED))
        );
    }

    /// The points of each edge of `part` at its ends and steps along it.
    fn edges(part: &Part) -> Vec<Vec<Point3>> {
        part.edges()
            .map(|(_, rec)| {
                let (from, to) = rec.range();
                (0..=SPINE_CHECKS)
                    .map(|k| {
                        let u = from.0 + (to.0 - from.0) * k as f64 / SPINE_CHECKS as f64;
                        rec.curve_local().point(Umm(u))
                    })
                    .collect()
            })
            .collect()
    }

    /// Whether every point of an edge in `edges` is within `bound` of where the ball touches the
    /// floor or the pipe, in turn.
    fn contacts(edges: &[Vec<Point3>], bound: f64) -> [bool; 2] {
        let near = |expected: &dyn Fn(f64) -> Point3| {
            edges
                .iter()
                .any(|points| points.iter().all(|p| (p - expected(p.y)).length() <= bound))
        };
        [near(&|y| Point3::new(0., y, 0.)), near(&second)]
    }

    /// The floor z = 0 and, above it, the side facing +x of the cylinder of radius 1 about the line
    /// along y 1.2 up: a ball of radius `R` on the floor outside the cylinder has its centre `R` up
    /// and 1.5 from the axis, and touches the floor below it and the cylinder towards the axis.
    #[test]
    fn a_flat_section_along_a_traced_spine_is_the_strip_between_its_contacts() {
        let (plane, flat) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
        let floor = sheet_of(Surface::Plane(plane), flat, [-5., -1., 5., 5.]);
        let axis = Point3::new(0., 0., 1.2);
        let (cylinder, round) =
            Cylinder::about(axis, Vector3::Y, Vector3::X, 1.).expect("a cylinder");
        let side = core::f64::consts::FRAC_PI_2;
        let wall = sheet_of(Surface::Cylinder(cylinder), round, [-side, -1., side, 5.]);
        let key = |part: &Part| part.faces().next().expect("one face").0;
        let faces = [
            Face::of(&floor, key(&floor)).expect("a face of the floor"),
            Face::of(&wall, key(&wall)).expect("a face of the wall"),
        ];
        let spines = spine(&faces, [R; 2], BASE_TOLERANCE).expect("the spine is traced");
        let [spine] = spines.as_slice() else {
            panic!("one piece of spine, not {}", spines.len());
        };
        let mut operation = Operation::construction().expect("an operation");
        swept(
            &mut operation,
            spine,
            R,
            Section::Flat,
            SectionArc::Short,
            BASE_TOLERANCE,
        )
        .expect("the strip between the contacts");
        let (strip, _) =
            crate::check::checked(operation, Empty::Refused).expect("the strip is valid");
        assert_eq!(strip.validate(), Vec::new());
        let (_, rec) = strip.faces().next().expect("one face");
        assert!(matches!(
            rec.surface_local().geometry.as_ref(),
            Surface::Loft(_)
        ));
        // The centre is at x = √(1.5² - 0.7²): the floor's contact is below it, the wall's 1 from
        // the axis towards it.
        let centre = Point3::new((1.5_f64 * 1.5 - 0.7 * 0.7).sqrt(), 0., R);
        let on_wall = axis + (centre - axis) / 1.5;
        let expected = [Point3::new(centre.x, 0., 0.), on_wall];
        let edges = edges(&strip);
        assert_eq!(edges.len(), 4);
        let bound = rec.tolerance();
        let found = expected.map(|q| {
            edges.iter().any(|points| {
                points
                    .iter()
                    .all(|p| (p - (q + Vector3::Y * p.y)).length() <= bound)
            })
        });
        assert_eq!(found, [true, true]);
    }

    /// The contact's triangular bump lies near the middle of the spine.
    const BUMP: f64 = LENGTH * 0.53;
    const BUMP_HALF_WIDTH: f64 = LENGTH / 1000.;

    /// The frame of the mirrored pipe of radius `R` along the spine `R` above the floor z = 0
    /// and `R` from the wall x = `R`, from y = 0 to [`LENGTH`], and how far its origin may be from
    /// the reflected centres; the first contact's pcurve on the floor goes `bump` across along x
    /// and back about [`BUMP`]. The reflected centre is `(R + x, y, 0)`, x where the first contact
    /// is, as the floor's contact is below the ball's centre and the wall's level with it.
    fn bumped_offset(bump: f64) -> Result<(SweepFrame, f64), OpError> {
        let (plane, flat) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
        let floor = sheet_of(Surface::Plane(plane), flat, [-5., -1., 5., 5.]);
        let (plane, upright) =
            Plane::about(Point3::new(R, 0., 0.), Vector3::X, Vector3::Z).expect("a plane");
        let wall = sheet_of(Surface::Plane(plane), upright, [-5., -5., 5., 5.]);
        let key = |part: &Part| part.faces().next().expect("one face").0;
        let faces = [
            Face::of(&floor, key(&floor)).expect("a face of the floor"),
            Face::of(&wall, key(&wall)).expect("a face of the wall"),
        ];
        let corners = [
            0.,
            BUMP - BUMP_HALF_WIDTH,
            BUMP,
            BUMP + BUMP_HALF_WIDTH,
            LENGTH,
        ];
        let knots = golf_core::nurbs::KnotVector::new(
            [0.].into_iter().chain(corners).chain([LENGTH]).collect(),
            1,
            false,
        )
        .expect("knots of a polyline");
        let points = corners
            .iter()
            .map(|&u| match u == BUMP {
                true => Vector2::new(bump, u),
                false => Vector2::new(0., u),
            })
            .collect();
        let on_floor = Pcurve::new(
            Curve::Nurbs(
                NurbsCurve::new(
                    golf_core::nurbs::Spline::new(knots, points, None).expect("a polyline"),
                )
                .expect("a curve of the polyline"),
            ),
            Rigid::IDENTITY,
        );
        let on_wall = pcurve(|u| {
            faces[1]
                .geometry
                .surface
                .project(&Point3::new(R, u, R), None)
                .expect("a point projected onto the wall")
                .0
        });
        let contacts = [on_floor, on_wall];
        let (line, isometry) =
            Line::between(&START, &(START + Vector3::Y * LENGTH)).expect("a line");
        let spine = Spine {
            segment: Segment {
                curve: Curve::Line(line),
                isometry: Rigid::new(isometry).expect("a finite placement"),
                pcurves: contacts.clone(),
                closed: false,
                error: Error::ZERO,
                curve_error: Error::ZERO,
                complete: true,
                touching: false,
                apart: None,
            },
            contacts,
            faces: [&faces[0], &faces[1]],
            distances: [R; 2],
            moved: None,
        };
        let ends = [spine.heading(0.)?, spine.heading(LENGTH)?];
        let (path, _) = path(&spine, [0., LENGTH], ends, BASE_TOLERANCE)?;
        let options = FrameOptions {
            profile_radius: R,
            tolerance: BASE_TOLERANCE * FIT_SHARE,
            ..FrameOptions::default()
        };
        let plain = golf_surfacing::rotation_minimizing_frame(path, -Vector3::Z, &options)?;
        if bump == 0. {
            return reflected(&spine, plain, [0., LENGTH], BASE_TOLERANCE);
        }
        let reflected = Reflected {
            spine: &spine,
            frame: &plain,
            from: 0.,
        };
        // Deliberately give the proof a straight offset that omits the contact's bump.
        let start = reflected.target(0.)?;
        let offset = pcurve(|_| start);
        let error = reflected.fit_error(&offset, LENGTH, BASE_TOLERANCE * FIT_SHARE)?;
        Ok((SweepFrame::shifted(plain, offset)?, error))
    }

    /// The mirrored pipe of a straight spine between two planes is the cylinder about the
    /// reflected centre line, `(R, y, 0)`: its frame's origin is within the bound it is given of
    /// that at every point checked, and the bound is within the fit's share of the tolerance.
    #[test]
    fn a_mirrored_pipes_offset_is_within_its_proven_bound_of_the_reflected_centres() {
        let (frame, bound) = bumped_offset(0.).expect("a mirrored pipe between two planes");
        assert!(bound <= BASE_TOLERANCE * FIT_SHARE, "{bound}");
        let allowed = bound + rounding::of(LENGTH + R);
        let checks = 1 << 12;
        for k in 0..=checks {
            let v = LENGTH * k as f64 / checks as f64;
            let origin = axes(&frame, v).expect("the frame's origin")[0];
            let gap = (origin - Vector3::new(R, v, 0.)).length();
            assert!(gap <= allowed, "{v}: {gap}");
        }
    }

    /// The proof refuses a straight offset that omits a contact's narrow bump.
    #[test]
    fn a_mirrored_pipes_straight_offset_cannot_omit_a_contacts_bump() {
        assert_eq!(
            bumped_offset(100. * BASE_TOLERANCE).err(),
            Some(OpError::Unsupported(UNPROVEN_OFFSET))
        );
    }

    #[test]
    fn a_contact_turning_about_a_line_spine_gives_a_pipe_between_the_contacts() {
        let fillet = turning(Section::Circle);
        assert_eq!(fillet.validate(), Vec::new());
        let (_, rec) = fillet.faces().next().expect("one face");
        assert!(matches!(
            rec.surface_local().geometry.as_ref(),
            Surface::Sweep(_)
        ));
        let edges = edges(&fillet);
        assert_eq!(edges.len(), 4);
        // Every edge is on the pipe of radius `R` about the spine, which is in closed form.
        let bound = rounding::of(LENGTH);
        for p in edges.iter().flatten() {
            let off = p - START;
            assert!(
                ((off - Vector3::Y * off.y).length() - R).abs() <= bound,
                "{p:?}"
            );
        }
        assert_eq!(contacts(&edges, BASE_TOLERANCE), [true, true]);
    }
}
