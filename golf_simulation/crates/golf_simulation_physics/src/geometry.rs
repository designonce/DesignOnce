/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Part;
use rapier3d_f64::parry::shape::TriMeshFlags;
use rapier3d_f64::prelude::Pose;
use rapier3d_f64::prelude::SharedShape;
use rapier3d_f64::prelude::Vector;

use crate::Error;
use crate::METRES_PER_MM;
use crate::Result;
use crate::Settings;

/// The shape a part collides with in the physics simulation. Assembly checks use the CAD surface
/// mesh whatever this says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollisionShape {
    /// CAD surface meshes for fixed parts, convex decomposition for dynamic parts.
    #[default]
    Automatic,
    /// Approximates concave solids with convex pieces. Small holes can disappear during
    /// decomposition.
    ConvexDecomposition,
    /// Fills every cavity and concavity.
    ConvexHull,
}

impl CollisionShape {
    pub(crate) fn build(
        self,
        part: &Part,
        settings: &Settings,
        dynamic: bool,
    ) -> Result<(SharedShape, SharedShape)> {
        let mesh = part.closed_mesh(settings.chord_mm, settings.angle_degrees)?;
        if mesh.triangles.is_empty() || mesh.points.iter().any(|p| !p.is_finite()) {
            return Err(Error::CollisionShape);
        }
        let vertices = mesh
            .points
            .iter()
            .map(|point| *point * METRES_PER_MM)
            .collect();
        let surface = SharedShape::trimesh_with_flags(
            vertices,
            mesh.triangles.clone(),
            TriMeshFlags::ORIENTED,
        )
        .map_err(|_| Error::CollisionShape)?;
        if self == Self::Automatic && !dynamic {
            return Ok((surface.clone(), surface));
        }
        let (min, max) = mesh.points.iter().fold(
            (
                Vector::splat(f64::INFINITY),
                Vector::splat(f64::NEG_INFINITY),
            ),
            |(min, max), point| (min.min(*point), max.max(*point)),
        );
        let extent = (max - min).max_element();
        if !extent.is_finite() || extent <= 0. {
            return Err(Error::CollisionShape);
        }
        let centre = (min + max) / 2.;
        // Decomposition and convex construction use absolute thresholds; normalize before both operations.
        let normalized = mesh
            .points
            .iter()
            .map(|point| (*point - centre) / extent)
            .collect::<Vec<_>>();
        let shape = match self {
            Self::ConvexHull => {
                SharedShape::convex_hull(&normalized).ok_or(Error::CollisionShape)?
            }
            Self::Automatic | Self::ConvexDecomposition => {
                SharedShape::convex_decomposition(&normalized, &mesh.triangles)
            }
        };
        let pieces = match shape.as_compound() {
            Some(compound) => compound.shapes().to_vec(),
            None => vec![(Pose::IDENTITY, shape)],
        };
        if pieces.is_empty() {
            return Err(Error::CollisionShape);
        }
        let pieces = pieces
            .into_iter()
            .map(|(mut pose, shape)| {
                let scaled = shape
                    .scale_dyn(Vector::splat(extent * METRES_PER_MM), 0)
                    .ok_or(Error::CollisionShape)?;
                pose.translation = (pose.translation * extent + centre) * METRES_PER_MM;
                Ok((pose, SharedShape(scaled.into())))
            })
            .collect::<Result<Vec<_>>>()?;
        let shape = SharedShape::compound(pieces);
        let volume = shape.mass_properties(1.).mass();
        if !volume.is_finite() || volume <= 0. {
            return Err(Error::CollisionShape);
        }
        Ok((shape, surface))
    }
}
