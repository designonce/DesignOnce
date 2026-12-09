/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which regions of a part's faces can be seen from a direction, found on a mesh of the part: each
//! triangle is projected onto the plane square to the direction, and where two overlap, the one in
//! front hides the other.
//!
//! [`MeshedBody::new`] meshes a part once; [`MeshedBody::visibility`] then gives a [`Visibility`]
//! for any direction, with a [`FaceVisibility`] for each face. The [`View`] it holds gives the
//! projection plane and depth along the direction. Areas are in square millimetres.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf_core::geometry::FaceKey;
use golf_core::mesh::MeshError;
use golf_core::mesh::PartMesh;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::MeshTolerance;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use rayon::prelude::*;

mod convex;
mod scene;
mod view;

pub use view::View;

use crate::scene::Class;
use crate::scene::Scene;

/// Pieces narrower than this share of the mesh's size are left out.
const NARROW: f64 = 1e-9;

/// The least margin, as a share of the mesh's size, for a mesh that follows the part exactly.
const LEAST_MARGIN: f64 = 1e-9;

/// The spacing of the points beside an edge-on triangle, as a share of the mesh's size.
const SPACING: f64 = 1. / 256.;

/// Which way a face's outward normal points against the view's direction, by its triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    /// Every triangle faces the viewer.
    Toward,
    /// Every triangle faces away: the part's own material is in front of it.
    Away,
    /// Every triangle is edge-on, or the face has none, so that it projects to no area.
    Across,
    /// Its triangles are of more than one of these.
    Partly,
}

/// What can be seen of one face.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceVisibility {
    /// Which way the face's triangles point against the view's direction.
    pub facing: Facing,
    /// The projected area of the face's triangles that face the viewer, in square millimetres.
    pub projected_area: f64,
    /// The part of [`projected_area`](Self::projected_area) that no triangle is in front of.
    pub visible_area: f64,
    /// The area of the face's edge-on triangles.
    pub edge_on_area: f64,
    /// The part of [`edge_on_area`](Self::edge_on_area) that is seen from just beside it.
    pub edge_on_seen: f64,
    /// The faces in front of some of it, in key order; the face itself where one of its
    /// triangles hides another.
    pub blocked_by: Vec<FaceKey>,
}

impl FaceVisibility {
    /// The visible area as a share of the projected area, or for a face that projects to no area,
    /// the share of its edge-on area seen; `None` where both are zero.
    pub fn visible_share(&self) -> Option<f64> {
        match (self.projected_area > 0., self.edge_on_area > 0.) {
            (true, _) => Some(self.visible_area / self.projected_area),
            (false, true) => Some(self.edge_on_seen / self.edge_on_area),
            (false, false) => None,
        }
    }
}

/// What can be seen of each face of a part from a direction.
#[derive(Clone, Debug)]
pub struct Visibility {
    /// The direction looked from, and the plane faces are projected onto.
    pub view: View,
    /// Every face of the part that is not in [`skipped`](Self::skipped).
    pub faces: BTreeMap<FaceKey, FaceVisibility>,
    /// The faces the mesher left without triangles, in key order.
    pub skipped: Vec<Skipped>,
}

/// A face whose visibility could not be found, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    /// The face.
    pub face: FaceKey,
    /// Why it was skipped: a [`VisibilityError::Mesh`] with the mesher's error for the face.
    pub error: VisibilityError,
}

/// The error from [`MeshedBody`]'s constructors and [`MeshedBody::visibility`], or why one face
/// was [`Skipped`].
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum VisibilityError {
    /// The direction to look from is zero or not finite.
    #[error("the direction {0:?} is zero or not finite")]
    Direction(Vector3),
    /// The mesh tolerance's chord, in millimetres, is not positive and finite.
    #[error("a chord of {0} is not positive and finite")]
    Chord(f64),
    /// The part, or one face of it, could not be meshed: any [`MeshError`].
    #[error(transparent)]
    Mesh(#[from] MeshError),
}

/// A triangle of the mesh.
pub(crate) struct Facet {
    pub face: FaceKey,
    pub points: [Point3; 3],
    /// Unit, square to the triangle, on the side of the face's outward normal at its corners.
    pub normal: Vector3,
    /// The mean of the face's outward unit normals at its corners.
    pub surface_normal: Vector3,
    pub area: f64,
    /// Its longest side.
    pub longest: f64,
}

fn check_chord(chord: f64) -> Result<(), VisibilityError> {
    match chord > 0. && chord.is_finite() {
        true => Ok(()),
        false => Err(VisibilityError::Chord(chord)),
    }
}

/// What a face's triangles add up to.
#[derive(Default)]
struct Found {
    classes: BTreeSet<Class>,
    projected_area: f64,
    visible_area: f64,
    edge_on_area: f64,
    edge_on_seen: f64,
    blocked_by: BTreeSet<FaceKey>,
}

impl Found {
    fn add(&mut self, seen: scene::Seen) {
        self.classes.extend(seen.class);
        self.projected_area += seen.area;
        self.visible_area += seen.visible;
        self.edge_on_area += seen.beside;
        self.edge_on_seen += seen.beside_seen;
        self.blocked_by.extend(seen.by);
    }

    fn into_visibility(mut self) -> FaceVisibility {
        self.classes.remove(&Class::Degenerate);
        let only = match self.classes.len() {
            1 => self.classes.first().copied(),
            _ => None,
        };
        let facing = match (self.classes.is_empty(), only) {
            (true, _) | (_, Some(Class::EdgeOn)) => Facing::Across,
            (_, Some(Class::Front)) => Facing::Toward,
            (_, Some(Class::Back)) => Facing::Away,
            _ => Facing::Partly,
        };
        FaceVisibility {
            facing,
            projected_area: self.projected_area,
            visible_area: self.visible_area,
            edge_on_area: self.edge_on_area,
            edge_on_seen: self.edge_on_seen,
            blocked_by: self.blocked_by.into_iter().collect(),
        }
    }
}

/// A part's mesh, from which what can be seen of each face is found for any direction.
pub struct MeshedBody {
    facets: Vec<Facet>,
    faces: Vec<FaceKey>,
    failed: Vec<(FaceKey, MeshError)>,
    tolerance: MeshTolerance,
    deviation: f64,
    size: f64,
}

impl MeshedBody {
    /// Each owner of `part` meshed within `tolerance` by [`mesh`](golf_core::mesh::mesh), and the
    /// meshes joined, each face that cannot be meshed left without triangles and listed in
    /// [`failed`](Self::failed).
    ///
    /// # Errors
    ///
    /// - [`VisibilityError::Chord`] when `tolerance.chord` is not positive and finite.
    /// - [`VisibilityError::Mesh`] when the part cannot be read or its edges planned.
    pub fn new(part: &Part, tolerance: &MeshTolerance) -> Result<Self, VisibilityError> {
        check_chord(tolerance.chord)?;
        let owners = part.owners().map(|owner| {
            golf_core::mesh::mesh(part, owner, tolerance, golf_core::mesh::UvSource::Pcurve)
        });
        let meshed = golf_core::mesh::join_owners(owners, tolerance)?;
        Self::from_mesh(part, meshed, tolerance)
    }

    /// `part`'s faces seen on `meshed`, a mesh of its owners made for `tolerance`. The mesh is
    /// not checked against the part: each triangle is taken for the face whose key it carries.
    ///
    /// # Errors
    ///
    /// [`VisibilityError::Chord`] when `tolerance.chord` is not positive and finite.
    pub fn from_mesh(
        part: &Part,
        meshed: PartMesh,
        tolerance: &MeshTolerance,
    ) -> Result<Self, VisibilityError> {
        let chord = tolerance.chord;
        check_chord(chord)?;
        let positions = &meshed.mesh.positions;
        let facets = meshed
            .mesh
            .triangles
            .iter()
            .map(|t| {
                let points = t.vertices.map(|v| positions[v as usize]);
                let [a, b, c] = points;
                let cross = (b - a).cross(c - a);
                let outward = t.normals[0] + t.normals[1] + t.normals[2];
                let normal = match cross.dot(outward) < 0. {
                    true => -cross,
                    false => cross,
                };
                Facet {
                    face: t.face,
                    points,
                    normal: normal
                        .try_normalize_over(golf_spaces::rounding::of_triangle(points))
                        .unwrap_or_default(),
                    surface_normal: outward / 3.,
                    area: cross.length() / 2.,
                    longest: [b - a, c - b, a - c]
                        .iter()
                        .map(|s| s.length())
                        .fold(0., f64::max),
                }
            })
            .collect::<Vec<_>>();
        let (min, max) = positions.iter().fold(
            (
                Vector3::splat(f64::INFINITY),
                Vector3::splat(f64::NEG_INFINITY),
            ),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        let size = match positions.is_empty() {
            true => 0.,
            false => (max - min).length(),
        };
        Ok(Self {
            facets,
            faces: part.faces().map(|(key, _)| key).collect(),
            failed: meshed.failed,
            tolerance: *tolerance,
            deviation: meshed
                .deviation
                .map(|e| e.bound())
                .filter(|d| d.is_finite())
                .unwrap_or(chord),
            size,
        })
    }

    /// The tolerance the mesh was made for.
    pub fn tolerance(&self) -> &MeshTolerance {
        &self.tolerance
    }

    /// Each triangle's face and corners.
    pub fn triangles(&self) -> impl Iterator<Item = (FaceKey, [Point3; 3])> + '_ {
        self.facets.iter().map(|f| (f.face, f.points))
    }

    /// The faces the mesher left without triangles, and why, as it gives them.
    pub fn failed(&self) -> &[(FaceKey, MeshError)] {
        &self.failed
    }

    /// How far the mesh may be from the part, in millimetres: the mesh's measured deviation, or
    /// the tolerance's chord where it has none.
    pub fn deviation(&self) -> f64 {
        self.deviation
    }

    /// How far in front of a point a triangle must be to hide it, and how far beside an edge-on
    /// triangle its points are seen from, in millimetres.
    pub fn margin(&self) -> f64 {
        2. * self.deviation + LEAST_MARGIN * self.size
    }

    /// What can be seen of each face looking back along `direction`, which points from the part
    /// towards the viewer and need not be a unit vector.
    ///
    /// # Errors
    ///
    /// [`VisibilityError::Direction`] when `direction` is zero or not finite.
    pub fn visibility(&self, direction: Vector3) -> Result<Visibility, VisibilityError> {
        let view = View::new(direction).ok_or(VisibilityError::Direction(direction))?;
        let scene = Scene::new(
            view,
            &self.facets,
            self.margin(),
            NARROW * self.size,
            SPACING * self.size,
        );
        let seen = (0..self.facets.len())
            .into_par_iter()
            .map(|i| scene.seen(i))
            .collect::<Vec<_>>();
        let failed = self.failed.iter().map(|(k, _)| *k).collect::<BTreeSet<_>>();
        let mut found = self
            .faces
            .iter()
            .filter(|k| !failed.contains(k))
            .map(|&key| (key, Found::default()))
            .collect::<BTreeMap<_, _>>();
        for (facet, seen) in self.facets.iter().zip(seen) {
            if let Some(face) = found.get_mut(&facet.face) {
                face.add(seen);
            }
        }
        let faces = found
            .into_iter()
            .map(|(key, face)| (key, face.into_visibility()))
            .collect();
        let mut skipped = self
            .failed
            .iter()
            .map(|(face, error)| Skipped {
                face: *face,
                error: VisibilityError::Mesh(error.clone()),
            })
            .collect::<Vec<_>>();
        skipped.sort_by_key(|s| s.face);
        Ok(Visibility {
            view,
            faces,
            skipped,
        })
    }
}
