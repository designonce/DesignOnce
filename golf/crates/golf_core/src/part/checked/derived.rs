/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use once_cell::sync::OnceCell;

use super::*;
use crate::part::Issue;

/// What a part derives from its records and keeps with them: the indexes between records, which
/// records are registered, and each face's prepared values. An initialized table holds exactly one
/// prepared row for each live face.
#[derive(Clone, Debug, Default)]
pub(super) struct Derived {
    pub indexes: indexes::Indexes,
    pub registration: Arc<registration::Registration<Key<()>>>,
    pub faces: crate::geometry::SecondaryMap<Face, crate::geometry::FacePrepared>,
}

impl Derived {
    pub fn get<'a>(cell: &'a OnceCell<Self>, geometry: &Geometry) -> Result<&'a Self, Issue> {
        cell.get_or_try_init(|| Self::from_geometry(geometry))
    }

    pub fn from_geometry(geometry: &Geometry) -> Result<Self, Issue> {
        let (indexes, registration) = Self::build_tables(geometry)?;
        // On this thread: the tables are built inside their cell, and a thread that waited on the
        // thread pool while holding it could take another reader's job that waits on the cell.
        let faces = geometry
            .faces
            .iter()
            .map(|(key, face)| (key, crate::geometry::FacePrepared::of(face)))
            .collect();
        Ok(Self {
            indexes,
            registration: Arc::new(registration),
            faces,
        })
    }

    pub fn from_geometry_parallel(geometry: &Geometry) -> Result<Self, Issue> {
        let (indexes, registration) = Self::build_tables(geometry)?;
        let faces = crate::part::levels::prepare_faces(
            geometry
                .faces
                .iter()
                .map(|(key, face)| (key, face.as_ref()))
                .collect(),
        )
        .into_iter()
        .collect();
        Ok(Self {
            indexes,
            registration: Arc::new(registration),
            faces,
        })
    }

    /// Rebuilds the topology indexes after a scope change.
    pub fn for_scope<'a>(
        geometry: &Geometry,
        prepared: impl Fn(FaceKey) -> Option<&'a crate::geometry::FacePrepared>,
    ) -> Result<Self, ContextError> {
        let (indexes, registration) =
            Self::build_tables(geometry).map_err(|_| ContextError::Inconsistent)?;
        let faces = geometry
            .faces
            .keys()
            .map(|key| {
                Ok((
                    key,
                    prepared(key).ok_or(ContextError::Inconsistent)?.clone(),
                ))
            })
            .collect::<Result<_, ContextError>>()?;
        Ok(Self {
            indexes,
            registration: Arc::new(registration),
            faces,
        })
    }

    fn build_tables(
        geometry: &Geometry,
    ) -> Result<(indexes::Indexes, registration::Registration<Key<()>>), Issue> {
        let mut indexes = indexes::Indexes::default();
        let mut registration = registration::Registration::default();
        for (key, shape) in geometry.surfaces.iter() {
            registration.surface(key.cast(), Some(Arc::as_ptr(shape) as usize));
        }
        for (key, curve) in geometry.curves.iter() {
            if let Some(surface) = curve.supporting_surface()
                && !geometry.surfaces.contains_key(surface)
            {
                return Err(Issue::NoSupportingSurface {
                    curve: key,
                    surface,
                });
            }
            indexes
                .curve(None, Some((key, curve)))
                .map_err(|_| Issue::CurveSupport { curve: key })?;
            registration.curve(key.cast(), Some(registration::CurveIdentity::of(curve)));
        }
        for (key, edge) in geometry.edges.iter() {
            if !geometry.curves.contains_key(edge.curve.key) {
                return Err(Issue::NoCurve {
                    edge: key,
                    curve: edge.curve.key,
                });
            }
            for vertex in edge.ends() {
                if !geometry.vertices.contains_key(vertex) {
                    return Err(Issue::NoVertex { edge: key, vertex });
                }
            }
            indexes
                .edge(None, Some((key, edge)), EdgeAffected::default())
                .map_err(|_| Issue::StaleEdgeHandle { edge: key })?;
        }
        for (key, face) in geometry.faces.iter() {
            if !geometry.surfaces.contains_key(face.surface.key) {
                return Err(Issue::NoSurface {
                    face: key,
                    surface: face.surface.key,
                });
            }
            for coedge in face.loops.iter().flatten() {
                if !geometry.edges.contains_key(coedge.edge.key) {
                    return Err(Issue::NoEdge {
                        face: key,
                        edge: coedge.edge.key,
                    });
                }
            }
            indexes
                .face(None, Some((key, face)), FaceAffected::default())
                .map_err(|_| Issue::StaleFaceHandle { face: key })?;
        }
        for (key, shell) in geometry.shells.iter() {
            let stale = match shell.contents() {
                ShellContents::Wire(edges) => edges.iter().any(|e| {
                    geometry
                        .edges
                        .get(e.key)
                        .is_none_or(|record| !Arc::ptr_eq(record, &e.pointer))
                }),
                ShellContents::Point(v) => geometry
                    .vertices
                    .get(v.key)
                    .is_none_or(|record| !Arc::ptr_eq(record, &v.pointer)),
                ShellContents::Faces(_) => false,
            };
            if stale {
                return Err(Issue::StaleShellHandle { shell: key });
            }
            for face in shell.face_keys() {
                if !geometry.faces.contains_key(face) {
                    return Err(Issue::NoFace { shell: key, face });
                }
            }
            indexes
                .shell(None, Some((key, shell)), ShellAffected::default())
                .map_err(|_| Issue::StaleShellHandle { shell: key })?;
        }
        Ok((indexes, registration))
    }
}
