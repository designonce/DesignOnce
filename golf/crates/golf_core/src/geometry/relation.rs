/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;

use golf_spaces::Vector3;
use golf_spaces::real;
use itertools::Itertools;

use crate::geometry::AccessError;
use crate::geometry::EdgeHandle;
use crate::geometry::EdgeKey;
use crate::geometry::Face;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Surface;
use crate::geometry::Umm;
use crate::geometry::domain::Forms;
use crate::geometry::domain::NoForms;
use crate::geometry::domain::golden_minimum;

/// How many evenly spaced parameters inside an edge's range are sampled.
const EDGE_SAMPLES: usize = 16;

/// How many times the search about the lowest and highest sampled angle narrows its interval.
const ANGLE_NARROWINGS: usize = 64;

/// Why a relation between an edge and the faces that use it, such as its [`Dihedral`], could not
/// be found.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum RelationError {
    /// The part could not give the edge, one of its faces or their placement: see
    /// [`AccessError`].
    #[error(transparent)]
    Access(#[from] AccessError),
    /// A point on the edge could not be projected onto a face's surface: see
    /// [`ProjectError`](crate::geometry::ProjectError).
    #[error(transparent)]
    Project(#[from] crate::geometry::ProjectError),
    /// The relation needs exactly two faces, and the edge is used by a different number.
    #[error("an edge needs two faces")]
    NotTwoFaces,
    /// The edge is used by more than two faces.
    #[error("an edge used by more than two faces")]
    MoreThanTwoFaces,
    /// The relation needs planes, and one of the faces lies on another kind of surface.
    #[error("an edge next to a face that is not a plane")]
    NotPlane,
    /// A face has no normal at a point the relation needs, or at any sampled point.
    #[error("a face with no normal at a point")]
    NoNormal,
    /// A face's derivatives at a point cannot give its curvature: the second derivatives are
    /// missing or the surface's first fundamental form is ill-conditioned there.
    #[error("a face whose curvature cannot be resolved")]
    NoCurvature,
}

/// The faces that use an edge. A seam, which one face uses twice, is [`One`](Self::One).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeFaces {
    /// Two faces use the edge, each once.
    Two([crate::geometry::FaceKey; 2]),
    /// One face uses the edge: the edge is on the boundary of a sheet, or a seam of that face.
    One(crate::geometry::FaceKey),
    /// No face uses the edge, as in a wire.
    None,
}

/// Whether faces with outward normals `n_a` and `n_b` meet at a convex corner along `along`, the
/// edge's direction in the first face's loop.
pub fn convex(along: &Vector3, n_a: &Vector3, n_b: &Vector3) -> bool {
    n_a.cross(*along).dot(*n_b) < 0.
}

/// The angles between an edge's two faces along it, measured outside the material, in radians: π
/// where they are tangent, above π where the edge is convex and below it where it is concave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dihedral {
    /// Every angle is above π: the faces meet at an outside corner.
    Convex {
        /// The lowest angle, in radians.
        min: f64,
        /// The highest angle, in radians.
        max: f64,
    },
    /// Every angle is below π: the faces meet at an inside corner.
    Concave {
        /// The lowest angle, in radians.
        min: f64,
        /// The highest angle, in radians.
        max: f64,
    },
    /// Every angle within the tolerance the value was made with of π.
    Smooth,
    /// Convex along part of the edge and concave along another.
    Variable {
        /// The lowest angle, in radians, below π.
        min: f64,
        /// The highest angle, in radians, above π.
        max: f64,
    },
}

impl Dihedral {
    /// The dihedral of angles from `min` to `max`. Angles within `eps` of π count as either side,
    /// and `min` and `max` within `eps` of each other are both taken as their middle.
    pub fn from_range(min: f64, max: f64, eps: f64) -> Self {
        let (convex, concave) = (min >= PI - eps, max <= PI + eps);
        let (min, max) = match max - min <= eps {
            true => ((min + max) / 2., (min + max) / 2.),
            false => (min, max),
        };
        match (convex, concave) {
            (true, true) => Self::Smooth,
            (true, false) => Self::Convex { min, max },
            (false, true) => Self::Concave { min, max },
            (false, false) => Self::Variable { min, max },
        }
    }

    /// Whether the edge is convex along its whole length.
    pub fn is_convex(&self) -> bool {
        matches!(self, Self::Convex { .. })
    }

    /// Whether the edge is concave along its whole length.
    pub fn is_concave(&self) -> bool {
        matches!(self, Self::Concave { .. })
    }

    /// Whether any part of the edge is convex.
    pub fn any_convex(&self) -> bool {
        matches!(self, Self::Convex { .. } | Self::Variable { .. })
    }

    /// Whether any part of the edge is concave.
    pub fn any_concave(&self) -> bool {
        matches!(self, Self::Concave { .. } | Self::Variable { .. })
    }

    /// Whether the faces are tangent along the whole edge.
    pub fn is_smooth(&self) -> bool {
        matches!(self, Self::Smooth)
    }

    /// Whether the lowest and highest angle are the same, as they are where [`Self::is_smooth`]
    /// or where [`Self::from_range`] took both as their middle.
    pub fn is_constant_angle(&self) -> bool {
        let (min, max) = self.range();
        min == max
    }

    /// The lowest and highest angle; π for both where smooth.
    pub fn range(&self) -> (f64, f64) {
        match *self {
            Self::Smooth => (PI, PI),
            Self::Convex { min, max }
            | Self::Concave { min, max }
            | Self::Variable { min, max } => (min, max),
        }
    }

    /// Estimates the outside-angle range and classifies it with `eps`; changes between samples
    /// may be missed.
    /// Returns [`RelationError::NoNormal`] when no sampled point has normals.
    pub fn compute(
        edge: &EdgeHandle,
        faces: [&Face; 2],
        eps: f64,
    ) -> Result<Dihedral, RelationError> {
        let sides = Sides::new(edge, faces);
        let samples = sides.samples(|t| sides.normals(t).map(|n| n.angle()))?;
        let (step, range) = sides.spacing();
        let angle = |t: f64| sides.normals(Umm(t)).ok().map(|n| n.angle());
        let (lowest, highest) = extremes(&samples).ok_or(RelationError::NoNormal)?;
        let min = narrowed(lowest.0, step, range, angle).map_or(lowest.1, |a| a.min(lowest.1));
        let max = narrowed(highest.0, step, range, |t| angle(t).map(|a| -a))
            .map_or(highest.1, |a| (-a).max(highest.1));
        Ok(Dihedral::from_range(min, max, eps))
    }
}

/// Whether the edge is convex between its two faces, which must be planes, by the line between
/// its vertices.
pub fn convex_between_planes(edge: &EdgeHandle, faces: [&Face; 2]) -> Result<bool, RelationError> {
    let normal = |face: &Face| -> Result<Vector3, RelationError> {
        let surface = face.surface_local();
        if !matches!(surface.geometry.as_ref(), Surface::Plane(_)) {
            return Err(RelationError::NotPlane);
        }
        let n = surface.isometry.rotation() * Vector3::Z;
        Ok(if face.same_sense() { n } else { -n })
    };
    let (a, b) = (normal(faces[0])?, normal(faces[1])?);
    let [p, q] = edge.vertex_positions_local();
    let along = q - p;
    Ok(convex(
        &if reversed_in(edge.key, faces[0]) {
            -along
        } else {
            along
        },
        &a,
        &b,
    ))
}

/// The sampled range of summed normal curvatures across the edge, in 1/mm: negative bends away
/// from outward normals; positive bends towards them.
///
/// # Errors
///
/// - [`RelationError::NoCurvature`] where a face's derivatives cannot give its curvature.
/// - [`RelationError::NoNormal`] where no sample has normals.
/// - [`RelationError::Project`] where a sample cannot be projected onto a face's surface.
pub fn bend_across(edge: &EdgeHandle, faces: [&Face; 2]) -> Result<(f64, f64), RelationError> {
    Ok(bend_across_with_error(edge, faces)?.0)
}

/// The sampled range of summed curvatures and the largest absolute rounding error at any sample.
pub fn bend_across_with_error(
    edge: &EdgeHandle,
    faces: [&Face; 2],
) -> Result<((f64, f64), f64), RelationError> {
    let sides = Sides::new(edge, faces);
    let samples = sides.samples(|t| sides.bend(t))?;
    let (_, (first, first_error)) = *samples.first().ok_or(RelationError::NoNormal)?;
    Ok(samples.into_iter().fold(
        ((first, first), first_error),
        |((lo, hi), error), (_, (k, e))| ((lo.min(k), hi.max(k)), error.max(e)),
    ))
}

/// The samples with the lowest and the highest value; `None` for no samples.
fn extremes(samples: &[(f64, f64)]) -> Option<((f64, f64), (f64, f64))> {
    samples
        .iter()
        .copied()
        .minmax_by(|a, b| a.1.total_cmp(&b.1))
        .into_option()
}

/// The least `value` found by golden-section search within `step` of `centre`, inside `range`;
/// `None` where `value` has none at the end of the search.
fn narrowed(
    centre: f64,
    step: f64,
    range: (f64, f64),
    value: impl Fn(f64) -> Option<f64>,
) -> Option<f64> {
    value(golden_minimum(
        (centre - step).max(range.0),
        (centre + step).min(range.1),
        ANGLE_NARROWINGS,
        |t| value(t).unwrap_or(f64::INFINITY),
    ))
}

/// Whether the face's first use of the edge runs against it.
fn reversed_in(edge: EdgeKey, face: &Face) -> bool {
    face.coedges(edge).next().is_some_and(|c| c.reversed)
}

struct Sides<'a> {
    curve: SpaceCurveRef<'a>,
    range: (Umm, Umm),
    faces: [&'a Face; 2],
    /// -1 where the first face's loop runs against the curve, and 1 otherwise.
    along: f64,
}

impl<'a> Sides<'a> {
    fn new(edge: &'a EdgeHandle, faces: [&'a Face; 2]) -> Self {
        Self {
            curve: edge.curve_local(),
            range: edge.range(),
            along: if reversed_in(edge.key, faces[0]) {
                -1.
            } else {
                1.
            },
            faces,
        }
    }

    /// The step between the parameters [`Self::samples`] takes, and the edge's range.
    fn spacing(&self) -> (f64, (f64, f64)) {
        let (from, to) = self.range;
        ((to.0 - from.0) / EDGE_SAMPLES as f64, (from.0, to.0))
    }

    /// `value` at evenly spaced parameters inside the range, with each parameter, leaving out
    /// those where a face has no normal.
    fn samples<T>(
        &self,
        value: impl Fn(Umm) -> Result<T, RelationError>,
    ) -> Result<Vec<(f64, T)>, RelationError> {
        let (step, (from, _)) = self.spacing();
        (0..EDGE_SAMPLES)
            .map(|i| from + step * (i as f64 + 0.5))
            .filter_map(|t| match value(Umm(t)) {
                Ok(v) => Some(Ok((t, v))),
                Err(RelationError::NoNormal) => None,
                Err(e) => Some(Err(e)),
            })
            .collect()
    }

    /// The tangent at `t`, in the direction the first face uses the edge, and the two faces'
    /// outward normals there.
    fn normals(&self, t: Umm) -> Result<NormalsAt, RelationError> {
        let point = self.curve.point(t);
        let normal = |face: &Face| {
            face.surface_local()
                .outward_normal_at(point, face.same_sense())
        };
        Ok(NormalsAt {
            along: self.curve.tangent(t) * self.along,
            normals: [normal(self.faces[0])?, normal(self.faces[1])?],
        })
    }

    /// The sum of the two faces' normal curvatures at `t` across the edge.
    fn bend(&self, t: Umm) -> Result<(f64, f64), RelationError> {
        let point = self.curve.point(t);
        let tangent = self.curve.tangent(t);
        self.faces.iter().try_fold((0., 0.), |(sum, error), face| {
            let surface = face.surface_local();
            let uv = surface.project(&point, None)?;
            let unresolved = |e| match e {
                NoForms::NoSecondDerivatives | NoForms::IllConditioned => {
                    RelationError::NoCurvature
                }
                NoForms::NoNormal => RelationError::NoNormal,
            };
            let forms = Forms::at(surface.geometry, uv, face.same_sense()).map_err(unresolved)?;
            let along = surface.isometry.rotation().inverse() * tangent;
            let across = forms.normal().cross(along);
            let (k, uncertainty) = forms.along(across).map_err(unresolved)?;
            Ok::<_, RelationError>((
                sum + k,
                error + uncertainty + f64::EPSILON * (sum.abs() + k.abs()),
            ))
        })
    }
}

/// The edge's tangent at a parameter, in the direction its first face uses it, and its two faces'
/// outward normals there.
#[derive(Clone, Debug)]
pub struct NormalsAt {
    along: Vector3,
    normals: [Vector3; 2],
}

impl NormalsAt {
    /// The edge tangent in the direction its first face uses it, and both outward surface
    /// normals at `t`, ignoring face loops.
    pub fn compute(edge: &EdgeHandle, faces: [&Face; 2], t: Umm) -> Result<Self, RelationError> {
        Sides::new(edge, faces).normals(t)
    }

    /// Whether the outward normals' cross product is no longer than `parallel`, regardless of
    /// whether they point the same way.
    pub fn parallel(&self, parallel: f64) -> bool {
        let [a, b] = self.normals;
        a.cross(b).length() <= parallel
    }

    /// Whether the outward normals point the same way, with a cross product no longer than
    /// `parallel`.
    pub fn smooth(&self, parallel: f64) -> bool {
        let [a, b] = self.normals;
        a.dot(b) > 0. && self.parallel(parallel)
    }

    /// Whether the faces meet convexly, using the edge tangent in the direction its first face
    /// uses it.
    pub fn convex(&self) -> bool {
        let [a, b] = self.normals;
        convex(&self.along, &a, &b)
    }

    /// The outside angle: π plus the angle between the outward normals where [`Self::convex`],
    /// and π minus that angle otherwise.
    pub fn angle(&self) -> f64 {
        let [a, b] = self.normals;
        let turn = real::atan2(a.cross(b).length(), a.dot(b));
        match self.convex() {
            true => PI + turn,
            false => PI - turn,
        }
    }
}

impl From<crate::geometry::NormalError> for RelationError {
    fn from(error: crate::geometry::NormalError) -> Self {
        match error {
            crate::geometry::NormalError::Project(error) => Self::Project(error),
            crate::geometry::NormalError::NoNormal => Self::NoNormal,
        }
    }
}
