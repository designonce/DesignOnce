/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Vector3;

use super::ShellQuery;
use crate::geometry::AccessError;
use crate::geometry::FaceKey;
use crate::geometry::Shell;
use crate::geometry::ShellKey;
use crate::geometry::Surface;
use crate::geometry::domain::available_geometry;
use crate::part::PartView;

/// Why the kind of a shell, or which shells make up a solid, cannot be decided.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ShellError {
    /// The part cannot be read; see [`AccessError`].
    #[error(transparent)]
    Access(#[from] AccessError),
    /// No face of the shell has a point inside it to test from.
    #[error("a shell with no point inside any face")]
    NoInteriorPoint,
    /// Every ray tried from the test point touches a face or meets a face's boundary, so the
    /// crossings cannot be counted.
    #[error("a point every ray from which touches a face or meets its boundary")]
    UndecidableRay,
    /// A void shell is inside no outer shell.
    #[error("a void inside no shell that faces out")]
    VoidOutside,
    /// A shell is inside two or more shells, and no one of them is the nearest.
    #[error("a shell has no unique enclosing shell")]
    AmbiguousContainment,
}

/// The least cosine between a ray off a face and its normal, so that it leaves the face.
const OFF_FACE: f64 = 0.2;

impl<'a> ShellQuery<'a> {
    /// The shell's faces that the first countable ray from a point inside one of its faces
    /// crosses; `None` where no ray counts. Tries planes, then turned surfaces, then the rest, in
    /// shell order, and skips a face with no interior point.
    pub fn crossed_off_local(&self, tolerance: f64) -> Result<Option<Vec<FaceKey>>, AccessError> {
        let walls = self.walls_local(tolerance)?;
        let mut faces = self.record.face_handles().iter().collect::<Vec<_>>();
        faces.sort_by_key(|face| match face.surface_local().as_geometry() {
            Surface::Plane(_) => 0,
            Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) | Surface::Torus(_) => 1,
            _ => 2,
        });
        for face in faces {
            let Some((uv, point)) =
                available_geometry(self.face_query(face)?.try_point_inside_local())?.flatten()
            else {
                continue;
            };
            let Some(out) = face.normal_local(uv) else {
                continue;
            };
            let others = crate::geometry::RAY_DIRECTIONS
                .into_iter()
                .filter_map(|direction| {
                    let direction = Vector3::from(direction).normalize();
                    let along = direction.dot(out);
                    (along.abs() >= OFF_FACE).then(|| direction * along.signum())
                });
            if let Some(crossed) = core::iter::once(out)
                .chain(others)
                .find_map(|direction| walls.crossed(&point, &direction))
            {
                self.part.validate_read()?;
                return Ok(Some(crossed));
            }
        }
        self.part.validate_read()?;
        Ok(None)
    }

    /// Whether the shell is an outer shell or a void, from how many of the part's other faces
    /// enclose it. `tolerance`, in millimetres, is how near a ray must come to a face to meet it.
    ///
    /// # Errors
    ///
    /// A [`ShellError`] when the part cannot be read, the shell has no point to test from, or no
    /// ray from it can be counted.
    pub fn nesting(&self, tolerance: f64) -> Result<crate::geometry::ShellKind, ShellError> {
        nesting_of_faces(self.part, &self.face_keys().collect::<Vec<_>>(), tolerance)
    }

    /// The shells of the solid this shell belongs to, as [`grouped_solids`] gives them: the outer
    /// shell first, then its voids.
    ///
    /// # Errors
    ///
    /// The errors of [`grouped_solids`], and [`AccessError::Missing`] when no solid holds the
    /// shell.
    pub fn solid(&self, tolerance: f64) -> Result<Vec<ShellKey>, ShellError> {
        match grouped_solids(self.part, tolerance)?
            .into_iter()
            .find(|group| group.contains(&self.key()))
        {
            Some(group) => Ok(group),
            None => Err(AccessError::Missing {
                part: self.part.part().key(),
                entity: crate::geometry::Entity::Shell(self.key()),
            }
            .into()),
        }
    }
}

/// Whether the other faces of `part` hold `faces`, as a shell: the kind of shell it is.
pub fn nesting_of_faces(
    part: PartView<'_>,
    faces: &[crate::geometry::FaceKey],
    tolerance: f64,
) -> Result<crate::geometry::ShellKind, ShellError> {
    part.validate_read()?;
    let prepared = part
        .faces()
        .filter(|(key, _)| !faces.contains(key))
        .map(|(key, _)| Ok((key, part.face(key)?.try_ray_geometry_local()?)))
        .collect::<Result<Vec<_>, AccessError>>()?;
    let walls = crate::geometry::FaceWalls::from_prepared(prepared, tolerance);
    let point = point_inside(part, faces.iter().copied(), |point| {
        walls.touching(point).is_empty()
    })?
    .ok_or(ShellError::NoInteriorPoint)?;
    part.validate_read()?;
    let held = walls.encloses(&point).ok_or(ShellError::UndecidableRay)?;
    part.validate_read()?;
    Ok(crate::geometry::ShellKind::held_by(usize::from(held)))
}

/// The shells of each solid of `part`: each outer shell, then each void it holds nearest.
pub fn grouped_solids(
    part: PartView<'_>,
    tolerance: f64,
) -> Result<Vec<Vec<ShellKey>>, ShellError> {
    grouped_shells(part, part.shells().map(|(key, _)| key), tolerance)
}

/// Groups closed bounding shells and their voids, ignoring shells outside the selection.
pub fn grouped_shells(
    part: PartView<'_>,
    keys: impl IntoIterator<Item = ShellKey>,
    tolerance: f64,
) -> Result<Vec<Vec<ShellKey>>, ShellError> {
    let keys: Vec<_> = keys.into_iter().collect();
    let kinds = nested_shell_kinds(part, &keys, tolerance)?;
    grouped_with_roles(part, keys.into_iter().zip(kinds), tolerance)
}

/// Groups shells whose producer supplies their bounding or void roles.
pub fn grouped_with_roles(
    part: PartView<'_>,
    roles: impl IntoIterator<Item = (ShellKey, crate::geometry::ShellKind)>,
    tolerance: f64,
) -> Result<Vec<Vec<ShellKey>>, ShellError> {
    part.validate_read()?;
    let (outer_keys, void_keys): (Vec<_>, Vec<_>) = roles
        .into_iter()
        .partition(|(_, kind)| *kind == crate::geometry::ShellKind::Outer);
    let records = |keys: Vec<(ShellKey, crate::geometry::ShellKind)>| {
        keys.into_iter()
            .map(|(key, _)| Ok((key, part.shell_record(key)?)))
            .collect::<Result<Vec<_>, AccessError>>()
    };
    let outers = records(outer_keys)?;
    let voids = records(void_keys)?;
    if voids.is_empty() {
        return Ok(outers.into_iter().map(|(key, _)| vec![key]).collect());
    }
    let mut solids: Vec<_> = outers.iter().map(|(key, _)| vec![*key]).collect();
    for (key, _) in &voids {
        let mut owner = None;
        for (i, (outer, _)) in outers.iter().enumerate() {
            if !shell_contains(part, *outer, *key, tolerance, false)? {
                continue;
            }
            let mut in_cavity = false;
            for (cavity, _) in &voids {
                if cavity != key
                    && shell_contains(part, *outer, *cavity, tolerance, false)?
                    && shell_contains(part, *cavity, *key, tolerance, false)?
                {
                    in_cavity = true;
                    break;
                }
            }
            if !in_cavity && owner.replace(i).is_some() {
                return Err(ShellError::AmbiguousContainment);
            }
        }
        solids[owner.ok_or(ShellError::VoidOutside)?].push(*key);
    }
    part.validate_read()?;
    Ok(solids)
}

/// The role of each closed shell of a surface model, from the chain of shells that contains it.
pub fn nested_shell_kinds(
    part: PartView<'_>,
    keys: &[ShellKey],
    tolerance: f64,
) -> Result<Vec<crate::geometry::ShellKind>, ShellError> {
    if keys.len() < 2 {
        return Ok(vec![crate::geometry::ShellKind::Outer; keys.len()]);
    }
    let mut containers = Vec::with_capacity(keys.len());
    for &key in keys {
        let mut parents = Vec::new();
        for (j, &other) in keys.iter().enumerate() {
            if key != other && shell_contains(part, other, key, tolerance, true)? {
                parents.push(j);
            }
        }
        containers.push(parents);
    }
    containers
        .iter()
        .map(|parents| {
            nearest_holder(parents, &containers)?;
            Ok(crate::geometry::ShellKind::held_by(parents.len()))
        })
        .collect()
}

fn nearest_holder(
    parents: &[usize],
    containers: &[Vec<usize>],
) -> Result<Option<usize>, ShellError> {
    if parents.is_empty() {
        return Ok(None);
    }
    for (i, &a) in parents.iter().enumerate() {
        if parents[i + 1..]
            .iter()
            .any(|&b| containers[a].contains(&b) == containers[b].contains(&a))
        {
            return Err(ShellError::AmbiguousContainment);
        }
    }
    parents
        .iter()
        .copied()
        .find(|&p| {
            parents
                .iter()
                .all(|&other| other == p || containers[p].contains(&other))
        })
        .map(Some)
        .ok_or(ShellError::AmbiguousContainment)
}

fn shell_points(
    part: PartView<'_>,
    shell: &Shell,
    skip_undecided: bool,
) -> Result<Vec<golf_spaces::Point3>, ShellError> {
    let mut points = Vec::new();
    for key in shell.face_keys() {
        let face = part.face_record(key)?;
        if let crate::geometry::Surface::Mesh(mesh) = face.surface_local().geometry.as_ref() {
            let facets = mesh.facets();
            for triangle in 0..facets.triangles().len() {
                let [a, b, c] = facets.triangle(triangle);
                points.push(face.surface_local().isometry * ((a + b + c) / 3.));
            }
            continue;
        }
        let point =
            crate::geometry::domain::available_geometry(part.face(key)?.try_point_inside_local())?
                .flatten();
        if let Some((_, point)) = point {
            points.push(point);
        } else if !skip_undecided {
            return Err(ShellError::NoInteriorPoint);
        }
    }
    for key in shell
        .vertex_keys()
        .collect::<std::collections::BTreeSet<_>>()
    {
        points.push(part.vertex(key)?.point_local());
    }
    if points.is_empty() {
        return Err(ShellError::NoInteriorPoint);
    }
    Ok(points)
}

/// Returns whether the sampled boundary is inside the outer shell. Contact fails a strict
/// test. With `skip_touching`, at least one clear sample must decide containment.
pub fn shell_contains(
    part: PartView<'_>,
    outer: ShellKey,
    inner: ShellKey,
    tolerance: f64,
    skip_touching: bool,
) -> Result<bool, ShellError> {
    let walls = part.shell(outer)?.walls_local(tolerance)?;
    let meshes: Vec<_> = part
        .shell_record(outer)?
        .face_records()
        .filter_map(|face| match face.surface.pointer.as_ref() {
            crate::geometry::Surface::Mesh(mesh) => {
                Some((face.surface_local().isometry, mesh.facets()))
            }
            _ => None,
        })
        .collect();
    let mut decision = None;
    for point in shell_points(part, part.shell_record(inner)?, skip_touching)? {
        if !walls.touching(&point).is_empty()
            || meshes.iter().any(|(iso, mesh)| {
                mesh.closest(&iso.inverse_transform_point(point))
                    .is_some_and(|hit| hit.distance <= tolerance)
            })
        {
            if skip_touching {
                continue;
            }
            return Err(ShellError::UndecidableRay);
        }
        let held = if meshes.is_empty() {
            walls.encloses(&point)
        } else {
            crate::geometry::RAY_DIRECTIONS.into_iter().find_map(|d| {
                let direction = golf_spaces::Vector3::from(d).normalize();
                let hits = walls.crossed(&point, &direction)?.len();
                meshes
                    .iter()
                    .try_fold(hits, |n, (iso, mesh)| {
                        mesh.ray_crossings(
                            &iso.inverse_transform_point(point),
                            &iso.inverse_transform_vector(direction),
                        )
                        .map(|m| n + m)
                    })
                    .map(|n| n % 2 == 1)
            })
        };
        let Some(held) = held else {
            if skip_touching {
                continue;
            }
            return Err(ShellError::UndecidableRay);
        };
        if skip_touching && !held {
            return Ok(false);
        }
        if decision
            .replace(held)
            .is_some_and(|previous| previous != held)
        {
            return Err(ShellError::AmbiguousContainment);
        }
    }
    decision.ok_or(ShellError::UndecidableRay)
}

fn point_inside(
    part: PartView<'_>,
    faces: impl IntoIterator<Item = crate::geometry::FaceKey>,
    clear: impl Fn(&golf_spaces::Point3) -> bool,
) -> Result<Option<golf_spaces::Point3>, AccessError> {
    let mut first = None;
    for key in faces {
        let point =
            crate::geometry::domain::available_geometry(part.face(key)?.try_point_inside_local())?
                .flatten()
                .map(|(_, point)| point);
        let Some(point) = point else {
            continue;
        };
        if clear(&point) {
            return Ok(Some(point));
        }
        first.get_or_insert(point);
    }
    Ok(first)
}
