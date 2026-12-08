/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Computing faces' prepared values, and the derived levels a mesher keeps.

use rayon::prelude::*;

use crate::geometry::DomainError;
use crate::geometry::Face;
use crate::geometry::FaceKey;
use crate::geometry::FacePrepared;

/// Estimated work per Rayon worker task before adding another worker.
pub(in crate::part) const WORK_PER_WORKER: u64 = 512;
/// Minimum batch work for parallel face preparation (at least two workers).
pub(in crate::part) const PARALLEL_WORK: u64 = 2 * WORK_PER_WORKER;

/// A kind of value a mesher keeps in a part's [`MeshCache`](crate::part::MeshCache)s, which
/// [`Part::release`](crate::part::Part::release) drops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Each edge's mesh points, kept as the parameters along its curve.
    EdgePoints,
    /// Each face's own mesh.
    FaceMesh,
}

/// A kind of value a mesher keeps in a part's [`MeshCache`](crate::part::MeshCache)s, which
/// [`Part::holds`](crate::part::Part::holds) reports on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Each edge's mesh points, kept as the parameters along its curve.
    EdgePoints,
    /// Each face's own mesh.
    FaceMesh,
}

/// Prepares `faces` in input order, using parallel tasks once estimated work reaches
/// [`PARALLEL_WORK`].
pub(in crate::part) fn prepare_faces(faces: Vec<(FaceKey, &Face)>) -> Vec<(FaceKey, FacePrepared)> {
    let prepare = |(key, face): (FaceKey, &Face)| (key, FacePrepared::of(face));
    if faces.len() <= 1 {
        return faces.into_iter().map(prepare).collect();
    }
    let weights = faces
        .iter()
        .map(|(_, face)| domain_work(face))
        .collect::<Vec<_>>();
    let total_work = weights.iter().copied().fold(0u64, u64::saturating_add);
    let workers = worker_count(faces.len(), total_work, rayon::current_num_threads());
    if workers <= 1 {
        return faces.into_iter().map(prepare).collect();
    }
    partition_work(faces, &weights, workers)
        .into_par_iter()
        .flat_map_iter(|chunk| chunk.into_iter().map(prepare))
        .collect()
}

fn worker_count(face_count: usize, total_work: u64, available_threads: usize) -> usize {
    if face_count <= 1 || total_work < PARALLEL_WORK || available_threads <= 1 {
        return 1;
    }
    let desired = usize::try_from(total_work / WORK_PER_WORKER).unwrap_or(usize::MAX);
    desired.min(face_count).min(available_threads).max(1)
}

/// Splits `items` into at most `workers` contiguous chunks balanced by precomputed `weights`.
fn partition_work<T>(items: Vec<T>, weights: &[u64], workers: usize) -> Vec<Vec<T>> {
    debug_assert_eq!(items.len(), weights.len());
    let workers = workers.min(items.len());
    if workers <= 1 {
        return if items.is_empty() {
            Vec::new()
        } else {
            vec![items]
        };
    }
    let total: u128 = weights.iter().map(|&weight| u128::from(weight)).sum();
    let workers_u128 = workers as u128;
    let mut chunks = Vec::with_capacity(workers);
    let mut current = Vec::new();
    let mut done = 0u128;
    for (item, &weight) in items.into_iter().zip(weights) {
        let after = done + u128::from(weight);
        if chunks.len() + 1 < workers && !current.is_empty() {
            let boundary = total.saturating_mul(chunks.len() as u128 + 1);
            let after_scaled = after.saturating_mul(workers_u128);
            if after_scaled > boundary {
                let before_gap = boundary.abs_diff(done.saturating_mul(workers_u128));
                let after_gap = after_scaled.abs_diff(boundary);
                if before_gap < after_gap {
                    chunks.push(std::mem::take(&mut current));
                }
            }
        }
        current.push(item);
        done = after;
        if chunks.len() + 1 < workers
            && done.saturating_mul(workers_u128) >= total.saturating_mul(chunks.len() as u128 + 1)
        {
            chunks.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Cost of a coedge on the face's own surface (skips fitting and projection).
const OWN_SURFACE_WEIGHT: u64 = 1;
/// Cost of measuring a supplied pcurve on a plane.
const SUPPLIED_PLANE_WEIGHT: u64 = 1;
/// Cost of fitting a pcurve on a plane.
const PLANE_WEIGHT: u64 = 2;
/// Cost of measuring a supplied pcurve on a cylinder, cone, sphere or torus.
const SUPPLIED_TURNED_WEIGHT: u64 = 2;
/// Cost of fitting an analytic curve on a cylinder, cone, sphere or torus.
const TURNED_WEIGHT: u64 = 4;
/// Cost of measuring a supplied pcurve on a freeform surface.
const SUPPLIED_OTHER_WEIGHT: u64 = 8;
/// Cost of fitting a non-analytic curve on a cylinder, cone, sphere or torus.
const TURNED_COMPLEX_WEIGHT: u64 = 32;
/// Cost of fitting a pcurve on a freeform surface.
const OTHER_WEIGHT: u64 = 64;
/// Mesh patch points per unit of [`domain_work`].
const MESH_POINTS_PER_UNIT: usize = 64;

pub(in crate::part) fn domain_work(face: &Face) -> u64 {
    use crate::geometry::Curve;
    use crate::geometry::SpaceCurveRef;
    use crate::geometry::Surface;

    #[derive(Clone, Copy)]
    enum Tier {
        Plane,
        Turned,
        Other,
    }

    let placed = face.surface_local();
    let tier = match placed.as_geometry() {
        Surface::Mesh(patch) => {
            let points = (patch.facets().points().len() / MESH_POINTS_PER_UNIT).max(1) as u64;
            let coedges = face
                .loops()
                .iter()
                .map(|loop_coedges| loop_coedges.len() as u64)
                .fold(0u64, u64::saturating_add);
            return points.saturating_add(coedges);
        }
        Surface::Plane(_) => Tier::Plane,
        Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) | Surface::Torus(_) => {
            Tier::Turned
        }
        Surface::Nurbs(_)
        | Surface::Extrusion(_)
        | Surface::Revolution(_)
        | Surface::Loft(_)
        | Surface::Sweep(_)
        | Surface::Offset(_) => Tier::Other,
    };
    let surface = placed.as_ref();
    let work = face
        .loops()
        .iter()
        .flatten()
        .map(|coedge| {
            let curve = coedge.edge.curve_local();
            if let SpaceCurveRef::OnSurface {
                surface: supporting,
                ..
            } = curve
                && supporting.same_geometry(&surface)
            {
                return OWN_SURFACE_WEIGHT;
            }
            if coedge.pcurve.is_some() {
                return match tier {
                    Tier::Plane => SUPPLIED_PLANE_WEIGHT,
                    Tier::Turned => SUPPLIED_TURNED_WEIGHT,
                    Tier::Other => SUPPLIED_OTHER_WEIGHT,
                };
            }
            match tier {
                Tier::Plane => PLANE_WEIGHT,
                Tier::Turned => match curve {
                    SpaceCurveRef::Free(c) | SpaceCurveRef::OnSurface { free: Some(c), .. }
                        if matches!(
                            c.geometry,
                            Curve::Line(_)
                                | Curve::Circle(_)
                                | Curve::Ellipse(_)
                                | Curve::Polyline(_)
                        ) =>
                    {
                        TURNED_WEIGHT
                    }
                    SpaceCurveRef::OnSurface {
                        surface, pcurve, ..
                    } if matches!(*surface.as_geometry(), Surface::Plane(_))
                        && matches!(
                            pcurve.curve(),
                            Curve::Line(_)
                                | Curve::Circle(_)
                                | Curve::Ellipse(_)
                                | Curve::Polyline(_)
                        ) =>
                    {
                        TURNED_WEIGHT
                    }
                    _ => TURNED_COMPLEX_WEIGHT,
                },
                Tier::Other => OTHER_WEIGHT,
            }
        })
        .fold(0u64, u64::saturating_add);
    work.max(1)
}

impl crate::part::Part {
    /// The faces of `faces` whose domains could not be made, and why, in key order, each once.
    /// Faces that are not in the part are left out.
    pub fn domain_failures(&self, faces: &[FaceKey]) -> Vec<(FaceKey, DomainError)> {
        let mut keys = faces.to_vec();
        keys.sort_unstable();
        keys.dedup();
        keys.into_iter()
            .filter(|&face| self.face_record(face).is_ok())
            .filter_map(|face| {
                let error = match self.face(face) {
                    Ok(query) => query.domain().err()?,
                    Err(error) => error.into(),
                };
                Some((face, error))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use golf_spaces::Isometry2;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::Coedge;
    use crate::geometry::Curve;
    use crate::geometry::CurveKey;
    use crate::geometry::Cylinder;
    use crate::geometry::Edge;
    use crate::geometry::EdgeKey;
    use crate::geometry::Handle;
    use crate::geometry::Line;
    use crate::geometry::MeshPatch;
    use crate::geometry::NurbsCurve;
    use crate::geometry::Pcurve;
    use crate::geometry::Plane;
    use crate::geometry::StoredCurve;
    use crate::geometry::Surface;
    use crate::geometry::SurfaceKey;
    use crate::geometry::Umm;
    use crate::geometry::Vertex;
    use crate::geometry::VertexKey;

    fn test_vertex(n: u32, p: Point3) -> crate::geometry::VertexHandle {
        Handle::new(
            VertexKey::from_parts(n, 1).expect("nonzero vertex key"),
            Arc::new(Vertex {
                point_local: p,
                tolerance: crate::part::BASE_TOLERANCE,
                maximum: false,
            }),
        )
    }

    fn test_edge(n: u32, curve: StoredCurve, range: (f64, f64)) -> crate::geometry::EdgeHandle {
        let a = test_vertex(n * 2, Point3::ZERO);
        let b = test_vertex(n * 2 + 1, Point3::new(1., 0., 0.));
        Handle::new(
            EdgeKey::from_parts(n, 1).expect("nonzero edge key"),
            Arc::new(Edge::new(
                Handle::new(
                    CurveKey::from_parts(n, 1).expect("nonzero curve key"),
                    Arc::new(curve),
                ),
                golf_spaces::Rigid::IDENTITY,
                (Umm(range.0), Umm(range.1)),
                [a, b],
                crate::part::BASE_TOLERANCE,
                false,
            )),
        )
    }

    fn line_pcurve() -> Arc<Pcurve> {
        Arc::new(Pcurve::new(
            Curve::Line(Line::new(1.).expect("positive length")),
            golf_spaces::Rigid::IDENTITY,
        ))
    }

    #[test]
    fn domain_work_distinguishes_tiers_known_pcurves_curve_kinds_and_meshes() {
        let cyl_shape = Arc::new(Surface::Cylinder(
            Cylinder::new(2.).expect("positive radius"),
        ));
        let cyl_handle = Handle::new(
            SurfaceKey::from_parts(1, 1).expect("nonzero surface key"),
            cyl_shape.clone(),
        );
        let other_cyl = Handle::new(
            SurfaceKey::from_parts(2, 1).expect("nonzero surface key"),
            Arc::new(Surface::Cylinder(
                Cylinder::new(3.).expect("positive radius"),
            )),
        );
        let plane_handle = Handle::new(
            SurfaceKey::from_parts(3, 1).expect("nonzero surface key"),
            Arc::new(Surface::Plane(Plane)),
        );
        let extrusion_handle = Handle::new(
            SurfaceKey::from_parts(4, 1).expect("nonzero surface key"),
            Arc::new(Surface::Extrusion(Box::new(
                crate::geometry::Extrusion::new(
                    Curve::Line(Line::new(1.).expect("positive length")),
                    Isometry2::IDENTITY,
                )
                .expect("valid extrusion"),
            ))),
        );
        let own_edge = test_edge(
            1,
            StoredCurve::on_surface_at_depth(cyl_handle.clone(), line_pcurve(), 1)
                .expect("zero-origin pcurve"),
            (0., 1.),
        );
        let line_edge = test_edge(
            2,
            StoredCurve::Free(Arc::new(Curve::Line(
                Line::new(1.).expect("positive length"),
            ))),
            (0., 1.),
        );
        let (nurbs_curve, _) = NurbsCurve::fit_and_standardised(
            &[0., 1.],
            &[
                (0., Vector3::ZERO),
                (0.33, Vector3::new(0.3, 0.2, 0.)),
                (0.66, Vector3::new(0.7, -0.1, 0.)),
                (1., Vector3::X),
            ],
        )
        .expect("valid cubic nurbs curve");
        assert!(matches!(nurbs_curve, Curve::Nurbs(_)));
        let nurbs_edge = test_edge(3, StoredCurve::Free(Arc::new(nurbs_curve)), (0., 1.));
        // Foreign OnSurface whose lifted free curve is analytic (line on plane) vs non-analytic
        // (helix on another cylinder, which has no analytic free curve).
        let foreign_analytic_edge = test_edge(
            4,
            StoredCurve::on_surface_at_depth(plane_handle.clone(), line_pcurve(), 1)
                .expect("zero-origin pcurve"),
            (0., 1.),
        );
        let helix_pcurve = Arc::new(Pcurve::new(
            Curve::Line(Line::new(1.).expect("positive length")),
            golf_spaces::Rigid::new(Isometry2 {
                rotation: golf_spaces::Rotation2::from_cos_sin_unchecked(
                    std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                ),
                translation: golf_spaces::Point2::ZERO,
            })
            .expect("valid test placement"),
        ));
        let foreign_complex_edge = test_edge(
            5,
            StoredCurve::on_surface_at_depth(other_cyl, helix_pcurve, 1)
                .expect("zero-origin pcurve"),
            (0., 1.),
        );

        let face_on = |surface: crate::geometry::SurfaceHandle,
                       coedge: Coedge<crate::geometry::EdgeHandle>| {
            Face::new(
                surface,
                golf_spaces::Rigid::IDENTITY,
                true,
                vec![vec![coedge]],
                crate::part::BASE_TOLERANCE,
            )
        };

        let mut supplied_line = Coedge::new(line_edge.clone(), false);
        supplied_line.set_pcurve(Some(line_pcurve()));

        assert_eq!(
            domain_work(&face_on(cyl_handle.clone(), Coedge::new(own_edge, false))),
            OWN_SURFACE_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(cyl_handle.clone(), supplied_line.clone())),
            SUPPLIED_TURNED_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(
                cyl_handle.clone(),
                Coedge::new(line_edge.clone(), false)
            )),
            TURNED_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(
                cyl_handle.clone(),
                Coedge::new(foreign_analytic_edge, false)
            )),
            TURNED_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(
                cyl_handle.clone(),
                Coedge::new(foreign_complex_edge, false)
            )),
            TURNED_COMPLEX_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(cyl_handle, Coedge::new(nurbs_edge, false))),
            TURNED_COMPLEX_WEIGHT
        );

        assert_eq!(
            domain_work(&face_on(
                plane_handle.clone(),
                Coedge::new(line_edge.clone(), false)
            )),
            PLANE_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(plane_handle, supplied_line.clone())),
            SUPPLIED_PLANE_WEIGHT
        );

        assert_eq!(
            domain_work(&face_on(
                extrusion_handle.clone(),
                Coedge::new(line_edge.clone(), false)
            )),
            OTHER_WEIGHT
        );
        assert_eq!(
            domain_work(&face_on(extrusion_handle, supplied_line)),
            SUPPLIED_OTHER_WEIGHT
        );

        let points = (0..256)
            .map(|i| Point3::new(i as f64, 0., 0.))
            .collect::<Vec<_>>();
        let facets = golf_facets::FacetBody::new(points, vec![[0, 1, 2]]).expect("valid facets");
        let mesh_face = Face::new(
            Handle::new(
                SurfaceKey::from_parts(5, 1).expect("nonzero surface key"),
                Arc::new(Surface::Mesh(Arc::new(MeshPatch::new(facets)))),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            Vec::new(),
            crate::part::BASE_TOLERANCE,
        );
        assert_eq!(domain_work(&mesh_face), (256 / MESH_POINTS_PER_UNIT) as u64);

        let small_facets =
            golf_facets::FacetBody::new(vec![Point3::ZERO, Point3::X, Point3::Y], vec![[0, 1, 2]])
                .expect("valid small facets");
        let small_mesh_with_loops = Face::new(
            Handle::new(
                SurfaceKey::from_parts(6, 1).expect("nonzero surface key"),
                Arc::new(Surface::Mesh(Arc::new(MeshPatch::new(small_facets)))),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            vec![vec![
                Coedge::new(line_edge.clone(), false),
                Coedge::new(line_edge, false),
            ]],
            crate::part::BASE_TOLERANCE,
        );
        assert_eq!(domain_work(&small_mesh_with_loops), 1 + 2);
    }

    #[test]
    fn worker_count_and_partition_work_balance_and_handle_large_weights() {
        assert_eq!(worker_count(0, PARALLEL_WORK, 8), 1);
        assert_eq!(worker_count(1, PARALLEL_WORK * 4, 8), 1);
        assert_eq!(worker_count(2, PARALLEL_WORK - 1, 8), 1);
        assert_eq!(worker_count(2, PARALLEL_WORK, 8), 2);
        assert_eq!(worker_count(2, PARALLEL_WORK, 1), 1);
        assert_eq!(worker_count(2, PARALLEL_WORK * 8, 8), 2);
        assert_eq!(worker_count(16, u64::MAX, 8), 8);

        // Nearest boundary around the midpoint avoids putting 2047 into the second chunk.
        let skew_weights = [1u64, 1024, 1023];
        let skew_chunks = partition_work(vec![0usize, 1, 2], &skew_weights, 2);
        let skew_sums: Vec<u64> = skew_chunks
            .iter()
            .map(|c| c.iter().map(|&i| skew_weights[i]).sum())
            .collect();
        assert_eq!(skew_chunks, vec![vec![0, 1], vec![2]]);
        assert_eq!(skew_sums, vec![1025, 1023]);

        // Homogeneous medium weights must not pile shortfall into the last chunk.
        let hom_weights = [704u64; 20];
        let hom_chunks = partition_work((0usize..20).collect(), &hom_weights, 13);
        assert_eq!(hom_chunks.len(), 13);
        let hom_flat: Vec<usize> = hom_chunks.iter().flatten().copied().collect();
        assert_eq!(hom_flat, (0..20).collect::<Vec<_>>());
        for chunk in &hom_chunks {
            let chunk_work: u64 = chunk.iter().map(|&i| hom_weights[i]).sum();
            assert!(
                chunk_work == 704 || chunk_work == 1408,
                "unexpected chunk work {chunk_work}"
            );
        }

        // Mixed weights cut near cumulative boundaries.
        let mixed_weights = [500u64, 500, 1500, 100, 100, 100];
        let mixed_chunks = partition_work((0usize..6).collect(), &mixed_weights, 3);
        let mixed_sums: Vec<u64> = mixed_chunks
            .iter()
            .map(|c| c.iter().map(|&i| mixed_weights[i]).sum())
            .collect();
        assert_eq!(mixed_chunks, vec![vec![0, 1], vec![2], vec![3, 4, 5]]);
        assert_eq!(mixed_sums, vec![1000, 1500, 300]);

        // Synthetic weights whose sum exceeds 2^32 (32-bit usize overflow guard).
        let huge_weights = [1u64 << 31, 1u64 << 31, 1u64 << 31, 1u64 << 31];
        let huge_chunks = partition_work((0usize..4).collect(), &huge_weights, 2);
        assert_eq!(huge_chunks, vec![vec![0, 1], vec![2, 3]]);
    }

    #[test]
    fn prepare_faces_matches_serial_for_heterogeneous_valid_and_invalid_faces() {
        let loopless_plane = Face::new(
            Handle::new(
                SurfaceKey::from_parts(1, 1).expect("nonzero surface key"),
                Arc::new(Surface::Plane(Plane)),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            Vec::new(),
            crate::part::BASE_TOLERANCE,
        );
        let torus_small = Face::new(
            Handle::new(
                SurfaceKey::from_parts(2, 1).expect("nonzero surface key"),
                Arc::new(Surface::Torus(
                    crate::geometry::Torus::new(2., 1.).expect("regular torus"),
                )),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            Vec::new(),
            crate::part::BASE_TOLERANCE,
        );
        let torus_large = Face::new(
            Handle::new(
                SurfaceKey::from_parts(3, 1).expect("nonzero surface key"),
                Arc::new(Surface::Torus(
                    crate::geometry::Torus::new(5., 1.5).expect("regular torus"),
                )),
            ),
            golf_spaces::Rigid::IDENTITY,
            true,
            Vec::new(),
            crate::part::BASE_TOLERANCE,
        );

        let key1 = FaceKey::from_parts(1, 1).expect("nonzero key");
        let single = prepare_faces(vec![(key1, &torus_small)]);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].0, key1);
        assert!(single[0].1.geometry.is_ok());

        // Exceed PARALLEL_WORK so prepare_faces runs in parallel with mixed valid and invalid faces.
        let count = usize::try_from(PARALLEL_WORK + 4).expect("count fits in usize");
        let inputs: Vec<(FaceKey, &Face)> = (0..count)
            .map(|i| {
                let key = FaceKey::from_parts(i as u32 + 1, 1).expect("nonzero key");
                let face = match i % 3 {
                    0 => &torus_small,
                    1 => &torus_large,
                    _ => &loopless_plane,
                };
                (key, face)
            })
            .collect();
        let expected: Vec<(FaceKey, FacePrepared)> = inputs
            .iter()
            .map(|&(key, face)| (key, FacePrepared::of(face)))
            .collect();
        let actual = prepare_faces(inputs);
        assert_eq!(actual.len(), expected.len());
        for ((a_key, a_row), (e_key, e_row)) in actual.iter().zip(&expected) {
            assert_eq!(a_key, e_key);
            assert_eq!(a_row.precision, e_row.precision);
            match (&a_row.geometry, &e_row.geometry) {
                (Ok(a_geom), Ok(e_geom)) => {
                    let a_dom = a_geom.domain.parametric().expect("torus domain");
                    let e_dom = e_geom.domain.parametric().expect("torus domain");
                    assert_eq!(a_dom.report, e_dom.report);
                    assert!(a_dom.domain.limits().eq(e_dom.domain.limits()));
                }
                (Err(a_err), Err(e_err)) => assert_eq!(a_err, e_err),
                _ => panic!("serial and parallel prepare_faces diverged for {a_key:?}"),
            }
        }
    }
}
