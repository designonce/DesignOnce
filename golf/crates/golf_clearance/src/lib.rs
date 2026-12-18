/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Distances and contacts between parts, or some of their faces, placed in one frame: found on
//! their meshes, then measured on the faces themselves.
//!
//! Make a [`MeshedFaces`] of each part, with [`MeshedFaces::of_part`] or
//! [`MeshedFaces::borrowed`], and move it into place with [`MeshedFaces::moved`]. Then:
//!
//! - [`distance`] gives the nearest points of two parts, as a [`Distance`].
//! - [`contacts`] gives where and how they meet, as [`Contacts`]: a [`State`], the nearest
//!   points, their [`Overlap`], and each pair of faces within a distance, as a [`FaceContact`]
//!   with the [`How`] of its meeting.
//! - [`common_pieces`] gives the solids the two parts enclose together.
//!
//! Distances are in millimetres and volumes in cubic millimetres. What could only be measured on
//! the meshes is listed as a [`Warning`]; a failure is a [`ClearanceError`].

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod face;
mod nearest;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_core::geometry::AccessError;
use golf_core::geometry::DomainError;
use golf_core::geometry::FaceError;
use golf_core::geometry::FaceKey;
use golf_core::geometry::ShellKey;
use golf_core::geometry::SurfaceKind;
use golf_core::mesh::MeshError;
use golf_core::part::Entity;
use golf_core::part::Part;
use golf_facets::FacetBody;
use golf_facets::FacetBoolean;
use golf_facets::FacetError;
use golf_facets::FacetOp;
use golf_facets::Near;
use golf_ops::OpError;
use golf_spaces::Isometry3;
use golf_spaces::MeshTolerance;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::face::Face;
use crate::nearest::newton;
use crate::nearest::refine;

/// The chord a distance query meshes a part at, as a share of the diagonal of its box, and the
/// finest it meshes at, in millimetres.
const CHORD_SHARE: f64 = 1e-2;
const FINEST_CHORD: f64 = 1e-3;
/// Chord for an overlap estimate, as a share of the larger part box diagonal, and its limits.
const OVERLAP_CHORD_SHARE: f64 = 3e-5;
const OVERLAP_CHORD_RANGE: [f64; 2] = [1e-3, 0.05];
/// Greatest average thickness in millimetres of an intersection sheet excluded from estimates.
const SHEET: f64 = 1e-9;
/// How far the normals may turn across one triangle of such a mesh, in degrees.
const MESH_ANGLE: f64 = 15.;
/// How far a mesh with no bound is taken to be from its faces, as a share of the diagonal of its
/// points' box.
const UNKNOWN_DEVIATION: f64 = 1e-2;
/// The distance up to which faces touch, in millimetres, where their tolerances are smaller.
const TOUCH: f64 = 1e-6;
/// The least share of a triangle's area another must cover, seen along its normal, for the middle
/// of the part covered to be tried for where two faces lie across each other.
const SHARED_AREA: f64 = 1e-9;
/// The most points of a face, near another, tried to find where the two lie across each other.
const ACROSS_SAMPLES: usize = 6;
/// The least angle between two faces' normals, in radians, at which faces that meet cross rather
/// than touch.
const CROSSING_ANGLE: f64 = 1e-3;
/// How far from parallel, as the sine of the angle between them, two directions may be and count
/// as parallel.
const ANGULAR_TOLERANCE: f64 = 1e-9;

/// Why a measurement failed, and what was being measured.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ClearanceError {
    /// A face's geometry could not be read or evaluated.
    #[error("{operation}: {error}")]
    Face {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// Why.
        error: FaceError,
    },
    /// A Boolean or another operation on the meshes failed.
    #[error("{operation}: {error}")]
    Facet {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// Why.
        error: FacetError,
    },
    /// The part could not be meshed.
    #[error("{operation}: {error}")]
    Mesh {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// Why.
        error: MeshError,
    },
    /// A record of the part could not be read.
    #[error("{operation}: {error}")]
    Part {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// Why.
        error: AccessError,
    },
    /// A face's loops could not be read in its surface's parameters.
    #[error("{operation}: {error}")]
    Domain {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// Why.
        error: DomainError,
    },
    /// Something the measurement needs is not there, as a face with no point inside it.
    #[error("{operation}: {message}")]
    Failed {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// What is missing.
        message: &'static str,
    },
    /// An argument cannot be measured with: a negative or infinite distance, a placement that is
    /// not rigid, or a part with no triangles.
    #[error("{operation}: {message}")]
    Invalid {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// What is wrong with the argument.
        message: String,
    },
    /// The meshes' intersection failed, at a fine chord and again at the chord the parts were
    /// meshed at.
    #[error("{fine}; at the contacts' chord, {coarse}")]
    OverlapEstimate {
        /// The failure at the fine chord.
        fine: Box<ClearanceError>,
        /// The failure at the chord the parts were meshed at.
        coarse: Box<ClearanceError>,
    },
    /// The intersection of the parts' faces failed.
    #[error("{operation}: {error}")]
    Kernel {
        /// The measurement that failed, such as `"distance"`.
        operation: &'static str,
        /// Why.
        error: OpError,
    },
}

impl ClearanceError {
    fn face(operation: &'static str, error: FaceError) -> Self {
        Self::Face { operation, error }
    }

    fn failed(operation: &'static str, message: &'static str) -> Self {
        Self::Failed { operation, message }
    }

    fn facet(operation: &'static str) -> impl Fn(FacetError) -> Self {
        move |error| Self::Facet { operation, error }
    }

    fn invalid(operation: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid {
            operation,
            message: message.into(),
        }
    }
}

type Result<T> = core::result::Result<T, ClearanceError>;

/// What could not be measured on the faces themselves, and was measured on the meshes or left
/// out instead.
#[derive(Clone, Debug, PartialEq)]
pub enum Warning {
    /// The meshes' intersection, taken in place of the faces', failed.
    MeshOverlap(ClearanceError),
    /// Two faces that bound the overlap could not be measured, and are left out.
    Bounding {
        /// The faces, one of each part.
        faces: [FaceKey; 2],
        /// Why they could not be measured.
        error: ClearanceError,
    },
    /// The faces' nearest points could not be found on the faces, so they are the meshes'.
    Nearest {
        /// The faces, one of each part.
        faces: [FaceKey; 2],
        /// Why the nearest points were not found on them.
        error: ClearanceError,
    },
    /// How the faces meet, or whether their nearest points settled, could not be found.
    Measure {
        /// The faces, one of each part.
        faces: [FaceKey; 2],
        /// Why they could not be measured.
        error: ClearanceError,
    },
    /// The faces' nearest points did not settle, so they may be nearer than `distance`.
    Unsettled {
        /// The faces, one of each part.
        faces: [FaceKey; 2],
        /// The distance found, in millimetres.
        distance: f64,
    },
}

/// The volume error of what two meshes enclose together, from how far each face's triangles may
/// be from the face. Flat faces and mesh faces have none.
pub struct Deviations<'a> {
    sides: [&'a MeshedFaces<'a>; 2],
    known: HashMap<(usize, FaceKey), f64>,
}

impl<'a> Deviations<'a> {
    /// The deviations of the two meshes a Boolean was made of, in its operand order.
    pub fn new(sides: [&'a MeshedFaces<'a>; 2]) -> Self {
        Self {
            sides,
            known: HashMap::new(),
        }
    }

    fn face(&self, operand: usize, triangle: usize) -> Option<FaceKey> {
        let side = self.sides.get(operand)?;
        let group = side.mesh.groups()?.get(triangle)?;
        side.faces.get(*group as usize).copied()
    }

    fn deviation(&mut self, operand: usize, triangle: usize) -> f64 {
        let worst = self.sides[0].deviation.max(self.sides[1].deviation);
        let Some(face) = self.face(operand, triangle) else {
            return worst;
        };
        let side = self.sides[operand];
        *self.known.entry((operand, face)).or_insert_with(|| {
            let part = side.part();
            match part
                .validate_read()
                .and_then(|()| part.face_record(face))
                .map(|f| f.surface_local().geometry.kind())
            {
                Ok(SurfaceKind::Plane | SurfaceKind::Mesh) => 0.,
                _ => side.deviation,
            }
        })
    }

    /// Volume uncertainty of the selected triangles, using each source face's mesh deviation.
    /// Unknown sources use the larger mesh deviation.
    pub fn of(&mut self, result: &FacetBoolean, triangles: impl IntoIterator<Item = usize>) -> f64 {
        let worst = self.sides[0].deviation.max(self.sides[1].deviation);
        triangles
            .into_iter()
            .map(|t| {
                let [p, q, r] = result.body.triangle(t);
                let area = (q - p).cross(r - p).length() / 2.;
                let deviation = match result.sources[t] {
                    Some(source) => self.deviation(source.operand, source.triangle),
                    None => worst,
                };
                area * deviation
            })
            .sum()
    }
}

/// The nearest points of two parts or sets of faces, and the faces they are on.
#[derive(Clone, Debug, PartialEq)]
pub struct Distance {
    /// How far apart the points are, in millimetres.
    pub distance: f64,
    /// The nearest point of each, in the frame both are placed in.
    pub points: [Point3; 2],
    /// The face each point is on.
    pub faces: [FaceKey; 2],
}

/// Something that holds a [`Part`] that a [`MeshedFaces`] can share, such as the part itself.
pub trait PartSource: std::fmt::Debug + Send + Sync {
    /// The part.
    fn part(&self) -> &Part;
}

impl PartSource for Part {
    fn part(&self) -> &Part {
        self
    }
}

#[derive(Clone, Debug)]
enum PartRef<'a> {
    Borrowed(&'a Part),
    Shared(Arc<dyn PartSource>),
}

impl std::ops::Deref for PartRef<'_> {
    type Target = Part;

    fn deref(&self) -> &Part {
        match self {
            Self::Borrowed(part) => part,
            Self::Shared(source) => source.part(),
        }
    }
}

/// A part, or some of its faces, with its mesh, to measure from.
#[derive(Clone, Debug)]
pub struct MeshedFaces<'a> {
    part: PartRef<'a>,
    placement: golf_spaces::Rigid<Isometry3>,
    mesh: FacetBody,
    /// The face of each triangle group.
    faces: Vec<FaceKey>,
    /// How far the triangles may be from the faces.
    deviation: f64,
    whole: bool,
}

impl<'a> MeshedFaces<'a> {
    /// The faces of `part`, or those of `only`, as a mesh of the part has them: its `points`, its
    /// `triangles` and each triangle's face, and how far it may be from the faces where that is
    /// known. A face without triangles is left out.
    pub fn new(
        part: Arc<dyn PartSource>,
        points: Vec<Point3>,
        triangles: &[([u32; 3], FaceKey)],
        deviation: Option<f64>,
        only: Option<&BTreeSet<FaceKey>>,
    ) -> Result<Self> {
        Self::from_mesh(PartRef::Shared(part), points, triangles, deviation, only)
    }

    fn from_mesh(
        part: PartRef<'a>,
        points: Vec<Point3>,
        triangles: &[([u32; 3], FaceKey)],
        deviation: Option<f64>,
        only: Option<&BTreeSet<FaceKey>>,
    ) -> Result<Self> {
        let mut index = BTreeMap::new();
        let mut faces = Vec::new();
        let (kept, groups): (Vec<_>, Vec<_>) = triangles
            .iter()
            .filter(|(_, face)| only.is_none_or(|o| o.contains(face)))
            .map(|(triangle, face)| {
                let group = *index.entry(*face).or_insert_with(|| {
                    faces.push(*face);
                    faces.len() as u32 - 1
                });
                (*triangle, group)
            })
            .unzip();
        let mesh = FacetBody::new(points, kept)
            .and_then(|b| b.with_groups(groups))
            .map_err(ClearanceError::facet("distance"))?;
        let bounds = mesh.bounds();
        let deviation =
            deviation.unwrap_or_else(|| (bounds.max - bounds.min).length() * UNKNOWN_DEVIATION);
        Ok(Self {
            part,
            placement: golf_spaces::Rigid::IDENTITY,
            mesh,
            faces,
            deviation,
            whole: only.is_none(),
        })
    }

    /// The faces of `part`, or those of `only`, meshed at a chord from the size of its box.
    pub fn of_part(part: Arc<dyn PartSource>, only: Option<&BTreeSet<FaceKey>>) -> Result<Self> {
        Self::prepare(PartRef::Shared(part), only)
    }

    /// Meshes a part borrowed for the duration of a query.
    pub fn borrowed(part: &'a Part, only: Option<&BTreeSet<FaceKey>>) -> Result<Self> {
        Self::prepare(PartRef::Borrowed(part), only)
    }

    fn prepare(part: PartRef<'a>, only: Option<&BTreeSet<FaceKey>>) -> Result<Self> {
        let diagonal = faces_bounds(&part)?.map_or(0., |b| (b.max - b.min).length());
        Self::with_chord(part, (diagonal * CHORD_SHARE).max(FINEST_CHORD), only)
    }

    /// Mesh the borrowed part at a caller-specified chord.
    pub fn borrowed_with_chord(part: &'a Part, chord: f64) -> Result<Self> {
        Self::with_chord(PartRef::Borrowed(part), chord, None)
    }

    fn with_chord(part: PartRef<'a>, chord: f64, only: Option<&BTreeSet<FaceKey>>) -> Result<Self> {
        let tolerance = MeshTolerance::new(chord, MESH_ANGLE.to_radians());
        let owners = part.owners().map(|owner| {
            golf_core::mesh::mesh(&part, owner, &tolerance, golf_core::mesh::UvSource::Pcurve)
        });
        let meshed = golf_core::mesh::join_owners(owners, &tolerance).map_err(|error| {
            ClearanceError::Mesh {
                operation: "mesh",
                error,
            }
        })?;
        let triangles = meshed
            .mesh
            .triangles
            .iter()
            .map(|t| (t.vertices, t.face))
            .collect::<Vec<_>>();
        let deviation = meshed.deviation.map(|d| d.bound());
        Self::from_mesh(part, meshed.mesh.positions, &triangles, deviation, only)
    }

    /// The part the faces are of.
    pub fn part(&self) -> &Part {
        &self.part
    }

    /// The mesh, in the frame the faces are placed in, with one triangle group for each face.
    pub fn mesh(&self) -> &FacetBody {
        &self.mesh
    }

    /// The face of each triangle group in `mesh`.
    pub fn faces(&self) -> &[FaceKey] {
        &self.faces
    }

    /// What the meshes enclose together. Errs where the meshes are not closed.
    pub fn estimate_overlap(&self, other: &Self) -> Result<Estimate> {
        let bounds = self.mesh.bounds().union(&other.mesh.bounds());
        let size = (bounds.max - bounds.min).length();
        let result = match golf_facets::boolean(&self.mesh, &other.mesh, FacetOp::Common) {
            Ok(result) => result,
            Err(FacetError::NotPositive(volume)) if volume.abs() <= SHEET * size * size => {
                return Ok(Estimate {
                    volume: 0.,
                    bounds: None,
                    uncertainty: 0.,
                    pieces: Vec::new(),
                });
            }
            Err(error) => return Err(ClearanceError::facet("estimate_overlap")(error)),
        };
        let common = &result.body;
        let mut deviations = Deviations::new([self, other]);
        let volume = common
            .volume()
            .map_err(ClearanceError::facet("estimate_overlap"))?;
        // Each solid of the meshes' intersection that encloses more than its uncertainty.
        let solids = common
            .solids()
            .map_err(ClearanceError::facet("estimate_overlap"))?;
        let mut pieces = Vec::new();
        for triangles in &solids {
            let piece = common
                .keep_triangles(triangles)
                .map_err(ClearanceError::facet("estimate_overlap"))?;
            let volume = piece
                .volume()
                .map_err(ClearanceError::facet("estimate_overlap"))?;
            let area = piece.area();
            if let Some(bounds) = corners_box(&piece)
                && volume > deviations.of(&result, triangles.iter().copied())
            {
                pieces.push(Piece {
                    volume,
                    area,
                    bounds,
                    point: middle(&piece.triangle(0)),
                });
            }
        }
        sort_pieces(&mut pieces);
        Ok(Estimate {
            volume,
            bounds: corners_box(common),
            uncertainty: deviations.of(&result, 0..result.sources.len()),
            pieces,
        })
    }

    /// The faces moved by `placement`, with their mesh.
    pub fn moved(&self, placement: &Isometry3) -> Result<Self> {
        let placement = golf_spaces::Rigid::new(*placement)
            .map_err(|error| ClearanceError::invalid("moved", error.to_string()))?;
        self.moved_by(placement)
    }

    /// The faces moved by `placement`, with their mesh.
    ///
    /// # Errors
    ///
    /// [`ClearanceError::Invalid`] where the placement composed with the current one is not rigid,
    /// and [`ClearanceError::Facet`] where the moved mesh cannot be built.
    pub fn moved_by(&self, placement: golf_spaces::Rigid<Isometry3>) -> Result<Self> {
        let composed = placement
            .compose(self.placement)
            .map_err(|error| ClearanceError::invalid("moved", error.to_string()))?;
        let points = self.mesh.points().iter().map(|p| placement * *p).collect();
        let groups = self.mesh.groups().unwrap_or_default().to_vec();
        let mesh = FacetBody::new(points, self.mesh.triangles().to_vec())
            .and_then(|m| m.with_groups(groups))
            .map_err(ClearanceError::facet("moved"))?;
        Ok(Self {
            part: self.part.clone(),
            placement: composed,
            mesh,
            faces: self.faces.clone(),
            deviation: self.deviation,
            whole: self.whole,
        })
    }

    /// Whether the faces could be within `within` of the other's: whether the boxes of their
    /// meshes are, grown by how far the meshes may be from the faces.
    pub fn may_be_within(&self, other: &Self, within: f64) -> bool {
        let reach = within + self.deviation + other.deviation;
        let (a, b) = (self.mesh.bounds(), other.mesh.bounds());
        (0..3).all(|i| a.min[i] - reach <= b.max[i] && b.min[i] - reach <= a.max[i])
    }

    /// The middles of up to `ACROSS_SAMPLES` triangles of `face`, spread across it; none where it
    /// was left out.
    fn middles_of(&self, face: FaceKey) -> Vec<Point3> {
        let Some(group) = self.faces.iter().position(|&f| f == face) else {
            return Vec::new();
        };
        let triangles = self
            .mesh
            .groups()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter(|(_, g)| **g as usize == group)
            .map(|(t, _)| t)
            .collect::<Vec<_>>();
        let step = triangles.len().div_ceil(ACROSS_SAMPLES).max(1);
        triangles
            .into_iter()
            .step_by(step)
            .map(|t| middle(&self.mesh.triangle(t)))
            .collect()
    }

    /// A corner of the first triangle of each face.
    fn face_corners(&self) -> Vec<Point3> {
        let mut seen = BTreeSet::new();
        self.mesh
            .groups()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter(|(_, g)| seen.insert(**g))
            .map(|(t, _)| self.mesh.triangle(t)[0])
            .collect()
    }

    fn face_of(&self, key: FaceKey) -> Result<Face<'_>> {
        self.part()
            .face(key)
            .and_then(|view| Face::in_frame(view, self.placement))
            .map_err(|error| ClearanceError::Part {
                operation: "face",
                error,
            })
    }

    fn face(&self, triangle: usize) -> Result<Face<'_>> {
        let group = self
            .mesh
            .groups()
            .and_then(|g| g.get(triangle))
            .ok_or_else(|| {
                ClearanceError::failed("distance", "a triangle of the mesh has no face")
            })?;
        self.face_of(self.faces[*group as usize])
    }

    /// Each pair of faces, one of each, whose triangles are within `within` of each other, with
    /// those pairs of triangles, nearest first.
    fn face_pairs<'s>(
        &'s self,
        other: &'s Self,
        within: f64,
    ) -> Result<Vec<(Face<'s>, Face<'s>, Vec<Near>)>> {
        let groups = |m: &Self| m.mesh.groups().map(<[u32]>::to_vec).unwrap_or_default();
        let (mine, theirs) = (groups(self), groups(other));
        let pairs = self.mesh.near(&other.mesh, within).into_iter().fold(
            BTreeMap::<(u32, u32), Vec<Near>>::new(),
            |mut pairs, near| {
                let [t, u] = near.triangles;
                pairs.entry((mine[t], theirs[u])).or_default().push(near);
                pairs
            },
        );
        pairs
            .into_values()
            .map(|mut nears| {
                nears.sort_by(|x, y| x.distance.total_cmp(&y.distance));
                let [t, u] = nears[0].triangles;
                Ok((self.face(t)?, other.face(u)?, nears))
            })
            .collect()
    }
}

/// The box of the triangles' corners, as a mesh may keep points no triangle uses; `None` where it
/// has no triangles.
fn corners_box(mesh: &FacetBody) -> Option<Aabb<Vector3>> {
    mesh.triangles()
        .iter()
        .flatten()
        .map(|i| mesh.points()[*i as usize])
        .fold(None, |b: Option<Aabb<Vector3>>, p| {
            Some(b.map_or(Aabb { min: p, max: p }, |b| Aabb {
                min: b.min.min(p),
                max: b.max.max(p),
            }))
        })
}

/// In the order of their boxes' lowest corners, by `x`, then `y`, then `z`.
fn sort_pieces(pieces: &mut [Piece]) {
    pieces.sort_by(|p, q| {
        let (a, b) = (p.bounds.min, q.bounds.min);
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(a.z.total_cmp(&b.z))
    });
}

/// The box of the part's faces; `None` where it has none.
fn faces_bounds(part: &Part) -> Result<Option<Aabb<Vector3>>> {
    part.faces()
        .try_fold(None::<Aabb<Vector3>>, |all, (key, _)| {
            let b = part
                .face(key)
                .map_err(|error| ClearanceError::Part {
                    operation: "bounding_box",
                    error,
                })?
                .tight_bounds()
                .map_err(|error| ClearanceError::Domain {
                    operation: "bounding_box",
                    error,
                })?
                .raw();
            Ok(Some(match all {
                None => b,
                Some(a) => a.union(&b),
            }))
        })
}

/// The nearest points of `a` and `b`, found on their meshes and then moved onto their faces. Of
/// pairs of faces as near as each other, the faces whose normals lie most along the line between
/// the points.
pub fn distance(a: &MeshedFaces, b: &MeshedFaces) -> Result<Distance> {
    let nearest = a.mesh.nearest(&b.mesh).ok_or_else(|| {
        ClearanceError::invalid("distance", "a part or set of faces with no triangles")
    })?;
    // The faces' distance is within the meshes' deviations of their triangles' distance.
    let slack = a.deviation + b.deviation;
    let found = a
        .face_pairs(b, nearest.distance + 2. * slack)?
        .into_iter()
        .map(|(fa, fb, nears)| {
            let points = refine(&fa, &fb, nears[0].points)?;
            let distance = (points[1] - points[0]).length();
            let faces = [fa.key(), fb.key()];
            let d = Distance {
                distance,
                points,
                faces,
            };
            Ok((fa, fb, d))
        })
        .collect::<Result<Vec<_>>>()?;
    let least = found
        .iter()
        .map(|(_, _, d)| d.distance)
        .fold(f64::INFINITY, f64::min);
    let along = |(fa, fb, d): &(Face, Face, Distance)| {
        let Some(u) = (d.points[1] - d.points[0]).try_normalize() else {
            return 0.;
        };
        [(fa, d.points[0]), (fb, d.points[1])]
            .into_iter()
            .map(|(f, p)| f.normal_at(p).map_or(0., |n| n.dot(u).abs()))
            .sum::<f64>()
    };
    found
        .into_iter()
        .filter(|(_, _, d)| d.distance <= least + TOUCH)
        .map(|f| (along(&f), f.2))
        .fold(None::<(f64, Distance)>, |best, (score, d)| match best {
            Some((s, _)) if s >= score => best,
            _ => Some((score, d)),
        })
        .map(|(_, d)| d)
        .ok_or_else(|| {
            ClearanceError::failed(
                "distance",
                "the meshes' nearest triangles were not found again",
            )
        })
}

/// How two faces meet.
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// Cylinders on one axis, with their radii. Where one faces out of its part and the other in,
    /// `gap` is the inner one's radius taken from the outer one's: below zero where they overlap.
    Coaxial {
        /// Each cylinder's radius, in millimetres.
        radii: [f64; 2],
        /// The gap in millimetres, where one faces out and the other in.
        gap: Option<f64>,
    },
    /// Flat faces in parallel planes that face each other, with the first face's outward
    /// normal and how far the second plane is in front of the first: below zero where they
    /// overlap.
    Facing {
        /// The first face's outward unit normal.
        normal: Vector3,
        /// How far the second plane is in front of the first, in millimetres.
        gap: f64,
    },
    /// A cylinder that faces out of its part, its axis parallel to a flat face, and how far it is
    /// in front of that face: below zero where they overlap.
    CylinderAlongPlane {
        /// How far the cylinder is in front of the flat face, in millimetres.
        gap: f64,
    },
    /// Faces that cross each other inside both, at an angle.
    Crossing,
    /// Faces that lie across each other, in another way than those above.
    Other,
    /// Faces that meet or come near only at an edge of one or both, not across each other.
    Edge,
}

impl How {
    /// The gap the surfaces' shapes give, where they give one.
    pub fn gap(&self) -> Option<f64> {
        match self {
            How::Coaxial { gap, .. } => *gap,
            How::Facing { gap, .. } | How::CylinderAlongPlane { gap } => Some(*gap),
            How::Crossing | How::Other | How::Edge => None,
        }
    }
}

/// Two faces, one of each part, that touch, overlap or are near each other.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceContact {
    /// The faces, the first of the first part.
    pub faces: [FaceKey; 2],
    /// The kind of each face's surface.
    pub kinds: [SurfaceKind; 2],
    /// The nearest points of the faces.
    pub points: [Point3; 2],
    /// How far apart the points are, in millimetres.
    pub distance: f64,
    /// How the faces meet.
    pub how: How,
    /// The distance up to which the faces touch: the larger of their tolerances and a millionth
    /// of a millimetre.
    pub tolerance: f64,
    /// Whether `points` are shown to be nearest, to within `tolerance`: moving either across its
    /// face, where it is not on the face's boundary, brings them no nearer than that.
    pub settled: bool,
}

/// What the parts enclose together.
#[derive(Clone, Debug, PartialEq)]
pub enum Overlap {
    /// Nothing: their meshes do not cross and neither is inside the other.
    None,
    /// What their intersection encloses and its box; a volume of zero where they only touch.
    Volume {
        /// The volume enclosed, in cubic millimetres.
        volume: f64,
        /// The intersection's box; `None` where it is empty.
        bounds: Option<Aabb<Vector3>>,
        /// The intersection's separate solids.
        pieces: Vec<Piece>,
    },
    /// Some of the second part, `inner` 1, is inside the first, with no faces crossing, or some of
    /// the first, `inner` 0, inside the second.
    Inside {
        /// Which part is inside the other: 0 for the first, 1 for the second.
        inner: usize,
    },
    /// Their meshes cross, and the intersection failed: why, and what the meshes enclose together
    /// where a Boolean of the meshes finds it.
    Failed {
        /// Why the intersection failed.
        error: ClearanceError,
        /// What the meshes enclose together, where a Boolean of them finds it.
        estimate: Option<Estimate>,
    },
    /// Not found, as only some faces of a part were given.
    Unchecked,
}

/// What the meshes of two parts enclose together, in place of what their faces do.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    /// The volume the meshes enclose together, in cubic millimetres.
    pub volume: f64,
    /// The box of the meshes' intersection; `None` where it is empty.
    pub bounds: Option<Aabb<Vector3>>,
    /// Each intersection triangle's area times its source face's mesh deviation, zero for flat
    /// faces and mesh faces. Unknown sources use the larger mesh deviation.
    pub uncertainty: f64,
    /// The solids of the meshes' intersection that each enclose more than their own uncertainty.
    pub pieces: Vec<Piece>,
}

/// A solid of what two parts enclose together.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// Its volume, in cubic millimetres.
    pub volume: f64,
    /// The area of its boundary, in square millimetres.
    pub area: f64,
    /// Its box.
    pub bounds: Aabb<Vector3>,
    /// A point on its boundary.
    pub point: Point3,
}

/// Whether two parts overlap, touch or are apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The parts enclose some volume together.
    Overlap,
    /// They touch and enclose no volume together.
    Touch,
    /// They are apart.
    Gap,
    /// Whether they overlap is not known, as their intersection failed and their meshes'
    /// intersection does not show it, or whether they touch is not, as their nearest points did not
    /// settle.
    Unclear,
}

/// Where and how two parts, or sets of faces, meet.
#[derive(Clone, Debug, PartialEq)]
pub struct Contacts {
    /// Whether they overlap, touch or are apart.
    pub state: State,
    /// Their nearest points.
    pub nearest: Distance,
    /// What they enclose together.
    pub overlap: Overlap,
    /// The pairs of faces within the distance asked for, or whose shapes overlap, nearest first.
    pub faces: Vec<FaceContact>,
    /// What was measured on the meshes, or left out, in place of the faces.
    pub warnings: Vec<Warning>,
}

/// Where and how `a` and `b` meet: their nearest points, what they enclose together, and each
/// pair of their faces within `within` millimetres of each other.
pub fn contacts(a: &MeshedFaces, b: &MeshedFaces, within: f64) -> Result<Contacts> {
    match contacts_within(a, b, within)? {
        Some(c) => Ok(c),
        None => Ok(Contacts {
            state: State::Gap,
            nearest: distance(a, b)?,
            overlap: Overlap::None,
            faces: Vec::new(),
            warnings: Vec::new(),
        }),
    }
}

/// [`contacts`] where `a` and `b` touch, overlap or are within `within` of each other, and
/// `None` where they are further apart.
pub fn contacts_within(a: &MeshedFaces, b: &MeshedFaces, within: f64) -> Result<Option<Contacts>> {
    if !(within.is_finite() && within >= 0.) {
        return Err(ClearanceError::invalid(
            "contacts",
            format!("a distance of {within}; give one of zero or more millimetres"),
        ));
    }
    let slack = a.deviation + b.deviation;
    let near = a.face_pairs(b, within + slack + TOUCH)?;
    let paired = near
        .iter()
        .map(|(fa, fb, _)| [fa.key(), fb.key()])
        .collect::<BTreeSet<_>>();
    let mut warnings = Vec::new();
    let mut found = near
        .iter()
        .map(|(fa, fb, nears)| {
            let samples = near_samples([a, b], nears);
            face_contact([fa, fb], nears[0].points, &samples, &mut warnings)
        })
        .collect::<Vec<_>>();
    // Surfaces that cross where their meshes do not, inside the meshes' deviations, are found by
    // the faces that cross.
    let crossing = near.iter().any(|(_, _, nears)| nears[0].distance == 0.)
        || found.iter().any(|c| c.how == How::Crossing);
    let (overlap, bounding) = overlap(a, b, crossing, &mut warnings);
    if near.is_empty() && !matches!(overlap, Overlap::Inside { .. }) {
        return Ok(None);
    }
    // An intersection that encloses nothing shows that faces found to cross only touch.
    if let Overlap::Volume { volume, .. } = overlap
        && volume <= 0.
    {
        found
            .iter_mut()
            .filter(|c| c.how == How::Crossing)
            .for_each(|c| c.how = How::Other);
    }
    // Faces that bound the parts' intersection and are not near each other: kept where their
    // shapes overlap.
    for (ia, ib) in bounding[0]
        .iter()
        .flat_map(|ia| bounding[1].iter().map(move |ib| (*ia, *ib)))
        .filter(|(ia, ib)| !paired.contains(&[*ia, *ib]))
    {
        let start = a.face_of(ia).and_then(|fa| {
            let fb = b.face_of(ib)?;
            let p = fa.closest_point(fb.point_inside()?)?;
            Ok((fa, [p, fb.closest_point(p)?], fb))
        });
        let (fa, start, fb) = match start {
            Ok(found) => found,
            Err(error) => {
                warnings.push(Warning::Bounding {
                    faces: [ia, ib],
                    error,
                });
                continue;
            }
        };
        let samples = [a.middles_of(ia), b.middles_of(ib)];
        let contact = face_contact([&fa, &fb], start, &samples, &mut warnings);
        if contact.how.gap().is_some_and(|g| g < -contact.tolerance) {
            found.push(contact);
        }
    }
    let unmeasured = matches!(overlap, Overlap::Failed { .. } | Overlap::Unchecked);
    // A shape gap below zero shows an overlap too thin for the bodies' meshes and intersection to
    // find. Where they were measured, one deeper than the meshes' deviation contradicts them: the
    // face is the far side of a body too thin to reach the other, as a plate's upper face is for a
    // rod under it. Those faces lie across each other in another way.
    if !unmeasured {
        found
            .iter_mut()
            .filter(|c| c.how.gap().is_some_and(|g| -g > slack + c.tolerance))
            .for_each(|c| c.how = How::Other);
    }
    let mut faces = found
        .into_iter()
        .filter(|c| {
            c.distance <= within + c.tolerance || c.how.gap().is_some_and(|g| g < -c.tolerance)
        })
        .collect::<Vec<_>>();
    faces.sort_by(|x, y| {
        x.distance
            .total_cmp(&y.distance)
            .then(x.faces.cmp(&y.faces))
    });
    // The nearest faces: of pairs as near as each other, one that lies across each other.
    let least = faces
        .iter()
        .map(|c| c.distance)
        .fold(f64::INFINITY, f64::min);
    let mut ties = faces.iter().filter(|c| c.distance <= least + TOUCH);
    let first = ties.clone().next();
    let nearest = ties.find(|c| c.how != How::Edge).or(first);
    let tolerance = nearest.map_or(TOUCH, |c| c.tolerance);
    // Faces that cross show an overlap where the intersection did not measure it.
    let shapes_overlap = faces.iter().any(|c| {
        (unmeasured && c.how == How::Crossing) || c.how.gap().is_some_and(|g| g < -c.tolerance)
    });
    let thick = |b: &Option<Aabb<Vector3>>| {
        b.as_ref()
            .is_none_or(|b| (b.max - b.min).min_element() > tolerance)
    };
    let state = match &overlap {
        Overlap::Volume { volume, bounds, .. } if *volume > 0. && thick(bounds) => State::Overlap,
        Overlap::Failed {
            estimate: Some(e), ..
        } if e.volume > e.uncertainty && thick(&e.bounds) => State::Overlap,
        Overlap::Inside { .. } => State::Overlap,
        _ if shapes_overlap => State::Overlap,
        Overlap::Failed { .. } if nearest.is_some() => State::Unclear,
        _ if nearest.is_some_and(|c| !c.settled) => State::Unclear,
        _ if nearest.is_some_and(|c| c.distance <= tolerance) => State::Touch,
        _ if nearest.is_some() => State::Gap,
        _ => return Ok(None),
    };
    let nearest = match nearest {
        Some(c) => Distance {
            distance: c.distance,
            points: c.points,
            faces: c.faces,
        },
        None => distance(a, b)?,
    };
    Ok(Some(Contacts {
        state,
        nearest,
        overlap,
        faces,
        warnings,
    }))
}

/// How two faces meet, from points `start` near their nearest points, with points `samples` of
/// each to try for where they lie across each other. What cannot be measured on the faces is
/// measured on the meshes, with a warning.
fn face_contact(
    faces: [&Face; 2],
    start: [Point3; 2],
    samples: &[Vec<Point3>; 2],
    warnings: &mut Vec<Warning>,
) -> FaceContact {
    let [a, b] = faces;
    let keys = faces.map(Face::key);
    let points = refine(a, b, start).unwrap_or_else(|error| {
        warnings.push(Warning::Nearest { faces: keys, error });
        start
    });
    let kinds = faces.map(Face::kind);
    let distance = (points[1] - points[0]).length();
    let tolerance = faces.into_iter().map(Face::tolerance).fold(TOUCH, f64::max);
    let how = how(a, b, kinds, points, tolerance).and_then(|how| {
        let reach = how.gap().map_or(distance, f64::abs) + tolerance;
        Ok(match (across(faces, samples, reach)?, how) {
            (None, _) => How::Edge,
            (Some([p, q]), How::Other) if (q - p).length() <= tolerance => {
                let angle = a.normal_at(p)?.cross(b.normal_at(q)?).length();
                match angle > CROSSING_ANGLE {
                    true => How::Crossing,
                    false => How::Other,
                }
            }
            (Some(_), how) => how,
        })
    });
    let how = how.unwrap_or_else(|error| {
        warnings.push(Warning::Measure { faces: keys, error });
        How::Other
    });
    let settled = distance <= tolerance
        || settled(faces, points, tolerance).unwrap_or_else(|error| {
            warnings.push(Warning::Measure { faces: keys, error });
            false
        });
    if !settled {
        warnings.push(Warning::Unsettled {
            faces: keys,
            distance,
        });
    }
    FaceContact {
        faces: keys,
        kinds,
        points,
        distance,
        how,
        tolerance,
        settled,
    }
}

/// Whether moving either of `points` across its face, where it is not on the face's boundary, could
/// bring them nearer by no more than `tolerance`: as far as the line between them leans from the
/// face's normal allows.
fn settled(faces: [&Face; 2], points: [Point3; 2], tolerance: f64) -> Result<bool> {
    let line = points[1] - points[0];
    let Some(along) = line.try_normalize() else {
        return Ok(true);
    };
    faces
        .into_iter()
        .zip(points)
        .try_fold(true, |settled, (face, p)| {
            let lean = 1. - face.normal_at(p)?.dot(along).abs();
            Ok(settled && (!face.strictly_holds(p)? || line.length() * lean <= tolerance))
        })
}

/// Nearest points of the faces, near one of the points `samples` near each face, inside both faces
/// further than their tolerances from their boundaries and within `reach` of each other; `None`
/// where there are none.
fn across(
    faces: [&Face; 2],
    samples: &[Vec<Point3>; 2],
    reach: f64,
) -> Result<Option<[Point3; 2]>> {
    let settled = |side: usize, sample: Point3| -> Result<Option<[Point3; 2]>> {
        let (mine, theirs) = (faces[side], faces[1 - side]);
        let Some(on_mine) = mine.foot(sample)? else {
            return Ok(None);
        };
        let Some(on_theirs) = theirs.foot(on_mine)? else {
            return Ok(None);
        };
        let start = match side {
            0 => [on_mine, on_theirs],
            _ => [on_theirs, on_mine],
        };
        let Some(points) = newton(faces[0], faces[1], start)? else {
            return Ok(None);
        };
        let inside = (points[1] - points[0]).length() <= reach
            && faces[0].strictly_holds(points[0])?
            && faces[1].strictly_holds(points[1])?;
        Ok(inside.then_some(points))
    };
    for (side, points) in samples.iter().enumerate() {
        for &p in points {
            if let Some(points) = settled(side, p)? {
                return Ok(Some(points));
            }
        }
    }
    Ok(None)
}

/// Up to `ACROSS_SAMPLES` points of each of two faces' meshes, from pairs of their triangles
/// `nears` spread along them: where one triangle, seen along the other's normal, covers part of
/// it, the middle of that part, and otherwise the triangle's middle.
fn near_samples(of: [&MeshedFaces; 2], nears: &[Near]) -> [Vec<Point3>; 2] {
    let step = nears.len().div_ceil(ACROSS_SAMPLES).max(1);
    let spread = nears.iter().step_by(step).collect::<Vec<_>>();
    [0, 1].map(|side| {
        spread
            .iter()
            .map(|n| {
                let mine = of[side].mesh.triangle(n.triangles[side]);
                let theirs = of[1 - side].mesh.triangle(n.triangles[1 - side]);
                shared_middle(&mine, &theirs).unwrap_or_else(|| middle(&mine))
            })
            .collect()
    })
}

fn middle([p, q, r]: &[Point3; 3]) -> Point3 {
    p + ((q - p) + (r - p)) / 3.
}

/// The middle of the part of triangle `t` that triangle `u` covers, seen along `t`'s normal;
/// `None` where that part has no area.
fn shared_middle(t: &[Point3; 3], u: &[Point3; 3]) -> Option<Point3> {
    let x = (t[1] - t[0]).try_normalize()?;
    let normal = (t[1] - t[0]).cross(t[2] - t[0]).try_normalize()?;
    let y = normal.cross(x);
    let flat = |p: &Point3| {
        let d = p - t[0];
        [d.dot(x), d.dot(y)]
    };
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    // `t` is anticlockwise in its own plane; `u` is turned to match.
    let edges = t.map(|p| flat(&p));
    let mut region = u.iter().map(flat).collect::<Vec<_>>();
    if cross(region[0], region[1], region[2]) < 0. {
        region.reverse();
    }
    for i in 0..3 {
        let (a, b) = (edges[i], edges[(i + 1) % 3]);
        let side = |p: [f64; 2]| cross(a, b, p);
        let cut = |p: [f64; 2], q: [f64; 2]| {
            let s = side(p) / (side(p) - side(q));
            [p[0] + (q[0] - p[0]) * s, p[1] + (q[1] - p[1]) * s]
        };
        let corners = std::mem::take(&mut region);
        for (j, &p) in corners.iter().enumerate() {
            let q = corners[(j + 1) % corners.len()];
            match (side(p) >= 0., side(q) >= 0.) {
                (true, true) => region.push(q),
                (true, false) => region.push(cut(p, q)),
                (false, true) => region.extend([cut(p, q), q]),
                (false, false) => {}
            }
        }
        if region.is_empty() {
            return None;
        }
    }
    let (area, cx, cy) = (0..region.len()).fold((0., 0., 0.), |(area, cx, cy), j| {
        let (p, q) = (region[j], region[(j + 1) % region.len()]);
        let w = p[0] * q[1] - q[0] * p[1];
        (area + w, cx + (p[0] + q[0]) * w, cy + (p[1] + q[1]) * w)
    });
    let whole = cross(edges[0], edges[1], edges[2]);
    if area <= whole * SHARED_AREA {
        return None;
    }
    Some(t[0] + x * (cx / (3. * area)) + y * (cy / (3. * area)))
}

fn parallel(u: Vector3, v: Vector3) -> bool {
    u.cross(v).length() <= ANGULAR_TOLERANCE
}

/// How the faces meet, given their kinds, their nearest points, and the distance up to which they
/// touch.
fn how(
    a: &Face,
    b: &Face,
    kinds: [SurfaceKind; 2],
    points: [Point3; 2],
    tolerance: f64,
) -> Result<How> {
    Ok(match kinds {
        [SurfaceKind::Cylinder, SurfaceKind::Cylinder] => {
            let (Some(axis_a), Some(axis_b)) = (a.axis()?, b.axis()?) else {
                return Ok(How::Other);
            };
            let off = axis_b.origin() - axis_a.origin();
            let across = off - axis_a.direction() * off.dot(axis_a.direction());
            if !parallel(axis_a.direction(), axis_b.direction()) || across.length() > tolerance {
                return Ok(How::Other);
            }
            let (Some(ra), Some(rb)) = (a.radius(), b.radius()) else {
                return Ok(How::Other);
            };
            let gap = match (faces_out(a, points[0])?, faces_out(b, points[1])?) {
                (true, false) => Some(rb - ra),
                (false, true) => Some(ra - rb),
                _ => None,
            };
            How::Coaxial {
                radii: [ra, rb],
                gap,
            }
        }
        [SurfaceKind::Plane, SurfaceKind::Plane] => {
            let (na, nb) = (a.normal()?, b.normal()?);
            if !parallel(na, nb) || na.dot(nb) > 0. {
                return Ok(How::Other);
            }
            How::Facing {
                normal: na,
                gap: (points[1] - points[0]).dot(na),
            }
        }
        [SurfaceKind::Cylinder, SurfaceKind::Plane] => along(a, b, points[0], points[1])?,
        [SurfaceKind::Plane, SurfaceKind::Cylinder] => along(b, a, points[1], points[0])?,
        _ => How::Other,
    })
}

/// Whether a cylinder faces away from its axis at `p`, as a pin does, and not towards it, as a
/// hole does.
fn faces_out(cylinder: &Face, p: Point3) -> Result<bool> {
    let Some(axis) = cylinder.axis()? else {
        return Ok(false);
    };
    let off = p - axis.origin();
    let radial = off - axis.direction() * off.dot(axis.direction());
    Ok(cylinder.normal_at(p)?.dot(radial) > 0.)
}

fn along(cylinder: &Face, plane: &Face, on_cylinder: Point3, on_plane: Point3) -> Result<How> {
    let (Some(axis), Some(radius)) = (cylinder.axis()?, cylinder.radius()) else {
        return Ok(How::Other);
    };
    let normal = plane.normal()?;
    if axis.direction().dot(normal).abs() > ANGULAR_TOLERANCE || !faces_out(cylinder, on_cylinder)?
    {
        return Ok(How::Other);
    }
    Ok(How::CylinderAlongPlane {
        gap: (axis.origin() - on_plane).dot(normal) - radius,
    })
}

/// What the parts enclose together, found by their intersection where they are `crossing`, and
/// the faces of each part that bound it. Where the intersection fails, what the meshes enclose
/// together, with a warning where that fails too.
fn overlap(
    a: &MeshedFaces,
    b: &MeshedFaces,
    crossing: bool,
    warnings: &mut Vec<Warning>,
) -> (Overlap, [BTreeSet<FaceKey>; 2]) {
    let none = [BTreeSet::new(), BTreeSet::new()];
    if !(a.whole && b.whole) {
        return (Overlap::Unchecked, none);
    }
    if !crossing {
        // Meshes that do not cross have each piece of one wholly inside the other or wholly
        // outside it, and each face is in one piece.
        let inside = |outer: &MeshedFaces, inner: &MeshedFaces| {
            inner.face_corners().iter().any(|p| outer.mesh.contains(p))
        };
        let overlap = match (inside(a, b), inside(b, a)) {
            (true, _) => Overlap::Inside { inner: 1 },
            (_, true) => Overlap::Inside { inner: 0 },
            _ => Overlap::None,
        };
        return (overlap, none);
    }
    let common = golf_ops::query_boolean(
        &a.part,
        *a.placement.raw(),
        &b.part,
        *b.placement.raw(),
        golf_ops::BooleanOp::Common,
        |common, _, operands| {
            if common.faces().next().is_none() {
                return Ok((
                    Overlap::Volume {
                        volume: 0.,
                        bounds: None,
                        pieces: Vec::new(),
                    },
                    none.clone(),
                ));
            }
            let from = operands.each_ref().map(|sources| {
                sources
                    .iter()
                    .filter_map(|(_, source)| match source.key {
                        Entity::Face(face) => Some(face),
                        _ => None,
                    })
                    .collect()
            });
            let (volume, area) = measure(common)?;
            let bounds = faces_bounds(common).ok().flatten();
            Ok::<_, ClearanceError>((
                Overlap::Volume {
                    volume,
                    bounds,
                    pieces: pieces(common, (volume, area), bounds),
                },
                from,
            ))
        },
    );
    match common {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => (
            Overlap::Failed {
                error,
                estimate: None,
            },
            none,
        ),
        Err(error) => {
            let fine = || {
                let diagonal = |m: &MeshedFaces| {
                    let b = m.mesh.bounds();
                    (b.max - b.min).length()
                };
                let chord = (diagonal(a).max(diagonal(b)) * OVERLAP_CHORD_SHARE)
                    .clamp(OVERLAP_CHORD_RANGE[0], OVERLAP_CHORD_RANGE[1]);
                let a =
                    MeshedFaces::with_chord(a.part.clone(), chord, None)?.moved_by(a.placement)?;
                let b =
                    MeshedFaces::with_chord(b.part.clone(), chord, None)?.moved_by(b.placement)?;
                a.estimate_overlap(&b)
            };
            let estimate = fine()
                .or_else(|fine| {
                    a.estimate_overlap(b)
                        .map_err(|coarse| ClearanceError::OverlapEstimate {
                            fine: Box::new(fine),
                            coarse: Box::new(coarse),
                        })
                })
                .inspect_err(|e| warnings.push(Warning::MeshOverlap(e.clone())))
                .ok();
            let error = ClearanceError::Kernel {
                operation: "intersect",
                error,
            };
            (Overlap::Failed { error, estimate }, none)
        }
    }
}

/// The solids of `common`, the intersection of two parts, of `measured` volume and area within
/// `bounds`, that enclose some volume and are thicker than [`TOUCH`]; the whole of it as one piece
/// where it cannot be split.
fn pieces(common: &Part, (volume, area): (f64, f64), bounds: Option<Aabb<Vector3>>) -> Vec<Piece> {
    let point = |part: &Part| {
        part.face(part.faces().next()?.0)
            .ok()?
            .point_inside()
            .ok()?
            .map(|(_, p)| p.raw())
    };
    let whole = || {
        bounds
            .zip(point(common))
            .map(|(bounds, point)| Piece {
                volume,
                area,
                bounds,
                point,
            })
            .into_iter()
            .collect::<Vec<_>>()
    };
    let split = |shells: &[ShellKey]| {
        let faces = shells
            .iter()
            .map(|&key| {
                common
                    .shell(key)
                    .map(|shell| shell.face_keys().collect::<Vec<_>>())
            })
            .collect::<core::result::Result<Vec<_>, _>>()
            .ok()?
            .into_iter()
            .flatten()
            .collect::<BTreeSet<_>>();
        let mut measures = Vec::new();
        let mut area = 0.;
        let mut bounds: Option<Aabb<Vector3>> = None;
        let mut local: Option<Aabb<Vector3>> = None;
        let mut point = None;
        for key in faces {
            let face = common.face(key).ok()?;
            let measure = face.measure_local().ok()?;
            area += measure.area;
            measures.push(measure);
            // The volume is summed in the frame the faces were measured in.
            let next = face.bounds_local().ok()?;
            local = Some(local.map_or(next, |local| local.union(&next)));
            let next = face.bounds().ok()?.raw();
            bounds = Some(bounds.map_or(next, |bounds| bounds.union(&next)));
            point = point.or_else(|| face.point_inside().ok()?.map(|(_, point)| point.raw()));
        }
        let volume = golf_core::geometry::FaceMeasure::enclosed(measures.iter(), local).volume;
        Some(Piece {
            volume,
            area,
            bounds: bounds?,
            point: point?,
        })
    };
    let mut found = match golf_ops::solids(common) {
        Ok(solids) if solids.len() > 1 => solids
            .iter()
            .map(|shells| split(shells))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_else(whole),
        _ => whole(),
    };
    found.retain(|p| p.volume > 0. && (p.bounds.max - p.bounds.min).min_element() > TOUCH);
    sort_pieces(&mut found);
    found
}

/// The solids of what the parts of `a` and `b` enclose together, found by their intersection, as
/// [`Overlap::Volume`] gives them.
pub fn common_pieces(a: &MeshedFaces, b: &MeshedFaces) -> Result<Vec<Piece>> {
    golf_ops::query_boolean(
        &a.part,
        *a.placement.raw(),
        &b.part,
        *b.placement.raw(),
        golf_ops::BooleanOp::Common,
        |common, _, _| {
            if common.faces().next().is_none() {
                return Ok(Vec::new());
            }
            let measured = measure(common)?;
            Ok(pieces(
                common,
                measured,
                faces_bounds(common).ok().flatten(),
            ))
        },
    )
    .map_err(|error| ClearanceError::Kernel {
        operation: "intersect",
        error,
    })?
}

/// The volume and area of a closed part.
fn measure(part: &Part) -> Result<(f64, f64)> {
    let uses = part
        .faces()
        .flat_map(|(_, face)| face.loops().iter().flatten())
        .fold(BTreeMap::new(), |mut uses, c| {
            *uses.entry(c.edge_key()).or_insert(0_usize) += 1;
            uses
        });
    if uses.values().any(|&n| n != 2) {
        return Err(ClearanceError::invalid(
            "volume",
            "the part is not closed, so it has no volume",
        ));
    }
    part.mass_properties()
        .map(|m| (m.volume, m.area))
        .map_err(|error| ClearanceError::Domain {
            operation: "volume",
            error,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangle_mesh(points: [Point3; 3]) -> MeshedFaces<'static> {
        let body = FacetBody::new(points.to_vec(), vec![[0, 1, 2]])
            .expect("one triangle has finite corners");
        let part =
            golf_core::part::from_facets(&body, 0.).expect("the triangle makes an open mesh face");
        MeshedFaces::of_part(Arc::new(part), None).expect("the mesh face is retained")
    }

    #[test]
    fn a_rounding_sized_positive_gap_has_positive_distance() {
        const GAP: f64 = f64::EPSILON;
        let points = [Point3::ZERO, Point3::X, Point3::Y];
        let a = triangle_mesh(points);
        let b = triangle_mesh(points.map(|p| p + Vector3::Z * GAP));
        for (a, b) in [(&a, &b), (&b, &a)] {
            assert_eq!(
                distance(a, b)
                    .expect("parallel mesh faces can be measured")
                    .distance,
                GAP
            );
        }
    }

    #[test]
    fn proper_triangle_crossings_supply_zero_distance_candidates() {
        let a = triangle_mesh([Point3::ZERO, Point3::X * 2., Point3::Y * 2.]);
        for depth in [0.25, 0.5] {
            let b = triangle_mesh([
                Point3::new(0.25, 0.25, -depth),
                Point3::new(0.75, 0.25, depth),
                Point3::new(0.75, 0.25, -depth),
            ]);
            for (a, b) in [(&a, &b), (&b, &a)] {
                let pairs = a
                    .face_pairs(b, 0.)
                    .expect("crossing faces are candidates at zero distance");
                assert_eq!(pairs.len(), 1);
                let (_, _, nears) = &pairs[0];
                assert_eq!(nears.len(), 1);
                assert_eq!(nears[0].distance, 0.);
            }
        }
    }

    #[test]
    fn aggregate_face_bounds_populate_the_selected_owner() {
        let part = golf_ops::cuboid(2., 2., 2.).expect("the box constructs").0;
        let bounds = faces_bounds(&part).expect("the box has face bounds");
        let fresh = part
            .faces()
            .try_fold(None::<Aabb<Vector3>>, |all, (_, face)| {
                let next = face.uncached().tight_bounds_local()?;
                Ok::<_, DomainError>(Some(all.map_or(next, |held| Aabb {
                    min: held.min.min(next.min),
                    max: held.max.max(next.max),
                })))
            })
            .expect("uncached face bounds compute");
        assert_eq!(bounds, fresh);
        assert_eq!(faces_bounds(&part).expect("warm bounds compute"), fresh);
    }

    #[test]
    fn a_plane_face_has_no_deviation_only_while_its_part_is_readable() {
        const DEVIATION: f64 = 0.25;
        let part = golf_ops::cuboid(2., 2., 2.).expect("the box constructs").0;
        let mut operation = golf_core::part::Operation::new(part).expect("edit the box");
        let snapshot = operation.snapshot().expect("the candidate snapshot");
        let (face, _) = snapshot.faces().next().expect("the box has faces");
        let points = vec![Point3::ZERO, Point3::X, Point3::Y];
        let mesh = |part| {
            MeshedFaces::from_mesh(
                part,
                points.clone(),
                &[([0, 1, 2], face)],
                Some(DEVIATION),
                None,
            )
            .expect("one triangle makes a mesh")
        };
        let live = mesh(PartRef::Borrowed(&snapshot));
        assert_eq!(Deviations::new([&live, &live]).deviation(0, 0), 0.);
        drop(operation);
        let aborted = mesh(PartRef::Borrowed(&snapshot));
        assert_eq!(
            Deviations::new([&aborted, &aborted]).deviation(0, 0),
            DEVIATION
        );
    }

    #[test]
    fn the_face_box_of_an_aborted_part_cannot_open_its_faces() {
        let part = golf_ops::cuboid(2., 2., 2.).expect("the box constructs").0;
        let mut operation = golf_core::part::Operation::new(part).expect("edit the box");
        let snapshot = operation.snapshot().expect("the candidate snapshot");
        drop(operation);
        assert!(matches!(
            faces_bounds(&snapshot),
            Err(ClearanceError::Part {
                error: AccessError::Context(golf_core::geometry::ContextError::Aborted),
                ..
            })
        ));
    }

    #[test]
    fn the_face_box_of_a_face_with_no_frame_is_a_domain_error() {
        use golf_core::geometry::Curve;
        use golf_core::geometry::Line;
        use golf_core::geometry::Umm;
        use golf_core::part::BASE_TOLERANCE;
        use golf_spaces::Point3;
        // A unit square in no shell, staged with no frame, so no owner places it in the part.
        let corners = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), Point3::Y];
        let mut operation =
            golf_core::part::Operation::construction().expect("a part stream is available");
        let mut batch = operation.batch().expect("the operation is editable");
        let vertices = corners.map(|point| {
            batch
                .add_vertex(point, BASE_TOLERANCE)
                .expect("the tolerance is valid")
        });
        let coedges = (0..4)
            .map(|i| {
                let j = (i + 1) % 4;
                let (line, placement) =
                    Line::between(&corners[i], &corners[j]).expect("the corners differ");
                let curve = batch
                    .add_free_curve(std::sync::Arc::new(Curve::Line(line)))
                    .expect("a line curve");
                let edge = batch
                    .add_edge(
                        curve,
                        placement,
                        (Umm(0.), Umm(1.)),
                        [vertices[i], vertices[j]],
                        BASE_TOLERANCE,
                    )
                    .expect("the line bounds an edge");
                golf_core::part::Coedge::new(edge, false)
            })
            .collect();
        let (plane, placement) =
            golf_core::geometry::Plane::about(Point3::ZERO, Vector3::Z, Vector3::X)
                .expect("a plane");
        let surface = batch
            .add_surface(std::sync::Arc::new(golf_core::geometry::Surface::Plane(
                plane,
            )))
            .expect("a plane surface");
        let face = batch
            .add_face(surface, placement, true, vec![coedges], BASE_TOLERANCE)
            .expect("the loop closes");
        let face = batch
            .materialize()
            .expect("the square has valid structure")
            .face(face)
            .expect("the face was installed");
        let part = operation.part().expect("the construction is open");
        assert!(matches!(
            faces_bounds(part),
            Err(ClearanceError::Domain {
                error: DomainError::Access(golf_core::geometry::AccessError::MissingFrame(
                    golf_core::part::Entity::Face(key)
                )),
                ..
            }) if key == face
        ));
    }
}
