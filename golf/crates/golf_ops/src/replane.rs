/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part made of planes with some of its faces on new planes.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchEntity;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceDomain;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::Reason;
use golf_core::part::VertexKey;
use golf_spaces::Matrix3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_spaces::rounding::Sign;

use crate::OpError;
use crate::assemble::Assembler;
use crate::planar::Flat;
use crate::planar::check_ahead;
use crate::planar::flat;
use crate::planar::is_line;
use crate::planar::segment;

/// `part`, every face a plane and every edge a line, with the faces in `planes` on those planes:
/// each vertex where its faces' planes meet, and each edge straight between its ends. A vertex with
/// a moved face must have three faces, or more whose planes meet in one point.
pub(crate) fn replane(
    operation: &mut Operation,
    planes: &HashMap<FaceKey, Flat>,
) -> Result<HashMap<EdgeKey, EdgeKey>, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let mut flats = BTreeMap::new();
        for (f, _) in part.faces() {
            let plane = match planes.get(&f) {
                Some(p) => *p,
                None => flat(part, f).ok_or(OpError::Unsupported(
                    "moving the faces of a part that is not all planes",
                ))?,
            };
            flats.insert(f, plane);
        }
        if part.edges().any(|(e, _)| !is_line(part, e)) {
            return Err(OpError::Unsupported(
                "moving the faces of a part with curved edges",
            ));
        }
        let mut points: HashMap<VertexKey, Point3> = HashMap::new();
        for (v, rec) in part.vertices() {
            let faces = part
                .vertex_query(v)
                .and_then(|vertex| vertex.incident_faces())?;
            if !faces.iter().any(|f| planes.contains_key(f)) {
                points.insert(v, rec.point_local());
                continue;
            }
            let planes = faces.iter().map(|f| flats[f]).collect::<Vec<_>>();
            points.insert(v, meeting(&planes, rec.point_local())?);
        }
        // A face whose plane and vertices stay where they were stays as it is.
        let mut moved = Vec::new();
        for (f, rec) in part.faces() {
            let shifted = rec.loops().iter().flatten().any(|coedge| {
                let e = coedge.edge_key();
                part.edge_record(e).is_ok_and(|r| {
                    r.ends().iter().any(|v| {
                        part.vertex(*v)
                            .is_ok_and(|rv| points.get(v).is_some_and(|p| *p != rv.point_local()))
                    })
                })
            });
            if planes.contains_key(&f) || shifted {
                moved.push(f);
            }
        }
        for &f in &moved {
            if !same_way(part, f, &points, &flats[&f])? {
                return Err(OpError::Invalid("faces moved past each other"));
            }
        }
        let mut edges = HashMap::new();
        let mut unchanged_edges = HashMap::new();
        let ((), result) = crate::stage(operation, |edit, part| {
            let mut a = Assembler::new(edit, BASE_TOLERANCE);
            // A vertex that moves, however little, is made again at its new point.
            a.adopt_part(part, |v| {
                part.vertex(v)
                    .is_ok_and(|r| points.get(&v) == Some(&r.point_local()))
            })?;
            for (f, rec) in part.faces() {
                if !moved.contains(&f) {
                    for coedge in rec.loops().iter().flatten() {
                        let e = coedge.edge_key();
                        unchanged_edges.insert(e, e);
                    }
                    continue;
                }
                let mut loops = Vec::new();
                for l in rec.loops() {
                    let mut coedges = Vec::new();
                    for c in l {
                        let rec = part.edge_record(c.edge_key())?;
                        let [s, t] = rec.ends();
                        let [s, t] = if c.reversed { [t, s] } else { [s, t] };
                        let (from, to) = (points[&s], points[&t]);
                        let before = part.vertex(t)?.point_local() - part.vertex(s)?.point_local();
                        check_ahead(before, from, to, rec.tolerance().max(BASE_TOLERANCE))?;
                        let made = a.coedge(&segment(from, to)?)?;
                        if edges.insert(c.edge_key(), made.edge).is_none()
                            && made.edge != a.edit.edge(c.edge_key())?
                        {
                            a.edit.add_continuation(
                                BatchEntity::Edge(made.edge),
                                part.source(Entity::Edge(c.edge_key()))?,
                            )?;
                        }
                        coedges.push(made);
                    }
                    loops.push(coedges);
                }
                let (surface, same) = match planes.get(&f) {
                    Some(p) => {
                        let along = rec
                            .loops()
                            .iter()
                            .flatten()
                            .next()
                            .map(|c| -> Result<Vector3, OpError> {
                                let [s, t] = part.edge_record(c.edge_key())?.ends();
                                Ok(points[&t] - points[&s])
                            })
                            .ok_or(OpError::Invalid("a face with no edges"))??;
                        let (plane, isometry) = Plane::about(p.point, p.normal, along)?;
                        (
                            Arc::new(Placed::new(
                                Surface::Plane(plane),
                                golf_spaces::Rigid::new(isometry)?,
                            )),
                            true,
                        )
                    }
                    None => (rec.owned_surface_local(), rec.same_sense()),
                };
                let before = rec
                    .loops()
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|c| a.edit.coedge(c).map_err(OpError::from))
                            .collect::<Result<Vec<_>, OpError>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let loops = crate::assemble::keep_pcurves(loops, &before);
                let face = a.edit.face(f)?;
                a.edit.set_face_loops(face, loops)?;
                if let Some(p) = planes.get(&f) {
                    let measured = vertices(part, f)?
                        .iter()
                        .map(|v| (points[v] - p.point).dot(p.normal).abs())
                        .fold(0., f64::max);
                    let surface_key = a.edit.add_surface(surface.geometry.clone())?;
                    a.edit
                        .set_face_surface(face, surface_key, surface.isometry, same)?;
                    a.edit.raise_face_tolerance(face, measured, Reason::Gap)?;
                }
                a.edit
                    .add_continuation(BatchEntity::Face(face), part.source(Entity::Face(f))?)?;
            }
            a.source_vertices(part, &points)?;
            Ok(())
        })?;
        let out = operation.part()?;
        for &f in &moved {
            let f = result
                .changes()
                .face(f)?
                .ok_or(OpError::Invalid("a moved face was removed"))?;
            if let FaceDomain::Parametric(d) = out.face(f)?.domain()?.as_ref()
                && d.domain.loops_cross()
            {
                return Err(OpError::Invalid("faces moved past each other"));
            }
        }
        let mut resolved = unchanged_edges;
        for (old, reference) in edges {
            resolved.insert(old, result.edge(reference)?);
        }
        let cleanup = operation.remove_unused()?;
        for edge in resolved.values_mut() {
            *edge = cleanup
                .changes()
                .edge(*edge)?
                .ok_or(OpError::Invalid("a rebuilt edge was pruned"))?;
        }
        crate::assemble::shells(operation)?;
        Ok(resolved)
    })
}

/// The point where three or more planes at a vertex meet, found from `near`. Of more than three,
/// the three that meet most squarely give the point, and each other plane must pass within
/// the greater of [`BASE_TOLERANCE`] and coordinate rounding of it.
fn meeting(planes: &[Flat], near: Point3) -> Result<Point3, OpError> {
    let tolerance = BASE_TOLERANCE.max(rounding::of(rounding::size_of(
        planes.iter().map(|p| p.point).chain([near]),
    )));
    if let Ok(three) = <[Flat; 3]>::try_from(planes) {
        return corner(three, near, tolerance).ok_or(OpError::Invalid(
            "three faces at a vertex that do not meet in a point",
        ));
    }
    if planes.len() < 3 {
        return Err(OpError::Unsupported(
            "moving faces at a vertex of fewer than three faces",
        ));
    }
    let n = planes.len();
    let squareness = |[a, b, c]: [Flat; 3]| a.normal.cross(b.normal).dot(c.normal).abs();
    let best = (0..n)
        .flat_map(|i| (i + 1..n).flat_map(move |j| (j + 1..n).map(move |k| [i, j, k])))
        .map(|ijk| ijk.map(|i| planes[i]))
        .max_by(|x, y| squareness(*x).total_cmp(&squareness(*y)))
        .ok_or(OpError::Invalid("a vertex with no faces"))?;
    let point = corner(best, near, tolerance).ok_or(OpError::Invalid(
        "faces at a vertex whose moved planes do not meet in a point",
    ))?;
    match planes
        .iter()
        .all(|p| (point - p.point).dot(p.normal).abs() <= tolerance)
    {
        true => Ok(point),
        false => Err(OpError::Unsupported(
            "a vertex whose moved faces do not meet in one point",
        )),
    }
}

/// Where the three planes meet, found as a step from `near`, or `None` where rounding could move
/// that step by more than `tolerance`, as where the planes are near parallel.
fn corner(planes: [Flat; 3], near: Point3, tolerance: f64) -> Option<Point3> {
    let [a, b, c] = planes;
    let m = Matrix3::from_cols(a.normal, b.normal, c.normal).transpose();
    let rhs = Vector3::new(
        a.normal.dot(a.point - near),
        b.normal.dot(b.point - near),
        c.normal.dot(c.point - near),
    );
    let det = m.determinant();
    if !det.is_finite() || det == 0. {
        return None;
    }
    let inverse = m.inverse();
    let x = inverse * rhs;
    let size = |m: &Matrix3| {
        (m.x_axis.length_squared() + m.y_axis.length_squared() + m.z_axis.length_squared()).sqrt()
    };
    // Solving moves the result by about the machine epsilon times the matrix's condition number
    // times the result's size.
    let rounding = f64::EPSILON * size(&m) * size(&inverse) * x.length();
    (rounding <= tolerance).then_some(near + x)
}

/// The vertices round the face's loops.
fn vertices(part: &Part, f: FaceKey) -> Result<Vec<VertexKey>, OpError> {
    let mut found = Vec::new();
    for c in part.face(f)?.loops().iter().flatten() {
        found.extend(part.edge_record(c.edge_key())?.ends());
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// Whether the face's loops, their vertices at `points` and the face on `plane`, each still run
/// the way round they did and together still bound a positive area.
fn same_way(
    part: &Part,
    f: FaceKey,
    points: &HashMap<VertexKey, Point3>,
    plane: &Flat,
) -> Result<bool, OpError> {
    let before = flat(part, f).ok_or(OpError::Unsupported(
        "moving the faces of a part that is not all planes",
    ))?;
    // Twice the area each loop runs anticlockwise round the normal, from its coedges' starts,
    // about the first of them so that the sum keeps its digits far from the origin.
    let area = |at: &dyn Fn(VertexKey) -> Result<Point3, OpError>,
                normal: &Vector3,
                l: &[golf_core::geometry::Coedge<golf_core::geometry::EdgeHandle>]|
     -> Result<(f64, f64), OpError> {
        let starts = l
            .iter()
            .map(|c| {
                let [s, t] = part.edge_record(c.edge_key())?.ends();
                at(if c.reversed { t } else { s })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let n = starts.len();
        let from = |i: usize| starts[i % n] - starts[0];
        let extent = (0..n).map(|i| from(i).length_squared()).fold(0., f64::max);
        let twice = (0..n)
            .map(|i| from(i).cross(from(i + 1)).dot(*normal))
            .sum();
        Ok((twice, extent))
    };
    let old = |v: VertexKey| Ok(part.vertex(v)?.point_local());
    let new = |v: VertexKey| {
        points
            .get(&v)
            .copied()
            .ok_or(OpError::Invalid("a vertex with no point"))
    };
    let mut total = 0.;
    let mut count = 0;
    let mut size = 0f64;
    for l in part.face(f)?.loops() {
        let ((was, old_size), (now, new_size)) = (
            area(&old, &before.normal, l)?,
            area(&new, &plane.normal, l)?,
        );
        let old_sign = rounding::sign(was, rounding::over(l.len(), old_size));
        let new_sign = rounding::sign(now, rounding::over(l.len(), new_size));
        if !matches!(old_sign, Sign::Positive | Sign::Negative) || old_sign != new_sign {
            return Ok(false);
        }
        total += now;
        count += l.len();
        size = size.max(new_size);
    }
    Ok(rounding::sign(total, rounding::over(count, size)) == Sign::Positive)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;
    use golf_spaces::real;

    use super::*;

    #[test]
    fn meeting_allows_coordinate_rounding_but_not_resolved_gaps() {
        let near = Point3::splat(1e9);
        let tolerance = rounding::of(rounding::size_of([near]));
        let mut planes = [Vector3::X, Vector3::Y, Vector3::Z, Vector3::X].map(|normal| Flat {
            point: near,
            normal,
        });
        planes[3].point.x += tolerance / 2.;
        let point = meeting(&planes, near).expect("the gap is within coordinate rounding");
        assert!((point - near).length() <= tolerance);
        planes[3].point.x = near.x + 2. * tolerance;
        assert!(matches!(
            meeting(&planes, near),
            Err(OpError::Unsupported(_))
        ));
    }

    #[test]
    fn a_moved_loop_keeps_a_resolved_area_and_its_orientation_at_either_scale() {
        for side in [1., 1e4] {
            let body = crate::cuboid(side, side, side).expect("the box is valid").0;
            let (face, plane) = body
                .faces()
                .find_map(|(f, _)| {
                    let plane = flat(&body, f)?;
                    (plane.normal == Vector3::Z).then_some((f, plane))
                })
                .expect("the box has a top face");
            for (height, kept) in [(1e-10, true), (1e-13, false), (-1., false)] {
                let points = body
                    .vertices()
                    .map(|(v, rec)| {
                        let mut p = rec.point_local();
                        p.y *= height;
                        (v, p)
                    })
                    .collect();
                assert_eq!(
                    same_way(&body, face, &points, &plane).expect("valid loop"),
                    kept
                );
            }
        }
    }

    #[test]
    fn a_hole_can_leave_too_little_area_even_when_both_loops_keep_their_orientation() {
        use golf_sketch::Sketch;
        use golf_sketch::SketchSurface;
        use golf_sketch::regions;
        use golf_sketch::wires;
        use golf_spaces::Point2;

        let mut sketch = Sketch::new(SketchSurface::Plane(golf_spaces::Rigid::IDENTITY));
        for extent in [1., 0.5] {
            sketch.polygon(
                &[(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)]
                    .map(|(x, y)| Point2::new(extent * x, extent * y)),
            );
        }
        let region = regions(&wires(&sketch, BASE_TOLERANCE).expect("two closed wires")).remove(0);
        let body = crate::extrude(&region, &Isometry3::IDENTITY, 1.)
            .expect("plate with a square hole")
            .0;
        let (face, plane) = body
            .faces()
            .find_map(|(f, _)| {
                let plane = flat(&body, f)?;
                (plane.normal == Vector3::Z).then_some((f, plane))
            })
            .expect("the plate has a top face");
        for (gap, kept) in [(1e-10, true), (1e-13, false)] {
            let points = body
                .vertices()
                .map(|(v, rec)| {
                    let mut p = rec.point_local();
                    if p.x.abs() == 0.5 {
                        p.x *= 2. * (1. - gap);
                        p.y *= 2. * (1. - gap);
                    }
                    (v, p)
                })
                .collect();
            assert_eq!(
                same_way(&body, face, &points, &plane).expect("valid loops"),
                kept
            );
        }
    }

    #[test]
    fn a_box_far_from_the_origin_moves_its_faces_in() {
        // Turned off the axes and 1e9 from the origin, where the products of its corners'
        // coordinates round by more than its faces' areas.
        let turn = Isometry3::from_parts(
            Vector3::splat(1e9) + Vector3::new(0.123, 0.456, 0.789),
            real::rotation3(Vector3::new(1., 2., 3.).normalize(), 0.7),
        );
        let mut part = crate::cuboid(10., 10., 10.).expect("the box is valid").0;
        part.edit(|op| op.move_by(&turn)).expect("idle rigid move");
        let planes = part
            .faces()
            .map(|(f, _)| {
                let p = flat(&part, f).expect("the face is a plane");
                let moved = Flat {
                    point: p.point - p.normal,
                    normal: p.normal,
                };
                (f, moved)
            })
            .collect::<HashMap<_, _>>();
        let mut operation = Operation::new(part).expect("start the edit");
        replane(&mut operation, &planes).expect("the faces move in");
        assert_eq!(operation.part().expect("candidate").validate(), Vec::new());
        assert_eq!(operation.part().expect("candidate").faces().count(), 6);
    }

    #[test]
    fn three_planes_meet_in_a_point_unless_they_are_near_parallel() {
        let flat = |normal: Vector3| Flat {
            point: Point3::new(1., 2., 3.),
            normal: normal.normalize(),
        };
        assert_eq!(
            corner(
                [flat(Vector3::X), flat(Vector3::Y), flat(Vector3::Z)],
                Point3::ZERO,
                BASE_TOLERANCE
            ),
            Some(Point3::new(1., 2., 3.))
        );
        let tilted = [Vector3::new(1e-9, 0., 1.), Vector3::new(0., 1e-9, 1.)].map(flat);
        assert_eq!(
            corner(
                [flat(Vector3::Z), tilted[0], tilted[1]],
                Point3::ZERO,
                BASE_TOLERANCE
            ),
            None
        );
    }
}
