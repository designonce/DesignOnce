/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;
use crate::part::Issue;
use crate::part::validate::Checks;

/// A check that [`Part::validate_with_warnings`] could not decide. It is not an [`Issue`]: the
/// records may be valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationWarning {
    /// Which way the closed shell faces could not be found, in a body with no voids.
    Orientation(ShellKey),
    /// Whether the second shell, a void, lies inside the first and apart from it could not be
    /// found. The first is the body's bounding shell or another of its voids.
    Boundary(ShellKey, ShellKey),
}

impl Part {
    /// Every [`Issue`] of the part's records, with each owner checked by its kind.
    ///
    /// A body is closed: each of its edges used exactly twice, and each of its shells closed and
    /// facing out of it. A sheet is one connected face shell whose edges are each used at most
    /// twice, the two uses running opposite ways. A wireframe is one wire or point shell. Body
    /// orientation and containment are checked only where the records have no other issue.
    pub fn validate(&self) -> Vec<Issue> {
        self.validate_bodies().0
    }
    /// The same as [`Self::validate`]: every body is closed.
    pub fn validate_solid(&self) -> Vec<Issue> {
        self.validate_bodies().0
    }
    /// The issues [`Self::validate`] finds, and a [`ValidationWarning`] for each shell orientation
    /// or containment check it could not decide.
    pub fn validate_with_warnings(&self) -> (Vec<Issue>, Vec<ValidationWarning>) {
        self.validate_bodies()
    }

    fn validate_bodies(&self) -> (Vec<Issue>, Vec<ValidationWarning>) {
        let mut warnings = Vec::new();
        let mut issues = crate::part::validate::validate(self, Checks::ALL);
        self.check_body_structure(&mut issues);
        if issues.is_empty() {
            for (key, body) in self.bodies() {
                for shell in body.shells() {
                    if !self
                        .shell_record(shell)
                        .is_ok_and(|s| s.closed_by_face_uses())
                    {
                        issues.push(Issue::OpenBody { body: key, shell });
                    } else {
                        match self.shell_faces_out(shell) {
                            Ok(Some(outward)) if outward == (shell == body.bounding) => {}
                            Ok(None) | Err(_) if body.voids.is_empty() => {
                                warnings.push(ValidationWarning::Orientation(shell))
                            }
                            _ => issues.push(Issue::ShellOrientation { body: key, shell }),
                        }
                    }
                }
                if issues.is_empty() {
                    for (i, &void) in body.voids.iter().enumerate() {
                        for other in
                            std::iter::once(body.bounding).chain(body.voids[..i].iter().copied())
                        {
                            let expected = other == body.bounding;
                            let relation = self.boundary_relation(other, void, expected);
                            if relation.is_none() {
                                warnings.push(ValidationWarning::Boundary(other, void));
                            } else if relation == Some(false) {
                                issues.push(Issue::ShellContainment {
                                    body: key,
                                    first: other,
                                    second: void,
                                });
                            }
                        }
                    }
                }
            }
        }
        (issues, warnings)
    }
    fn boundary_relation(&self, outer: ShellKey, inner: ShellKey, nested: bool) -> Option<bool> {
        let tol = crate::part::BASE_TOLERANCE;
        let faces = |shell| {
            self.shell_record(shell)
                .ok()?
                .face_handles()
                .iter()
                .map(|handle| {
                    let face = self.face(handle.key).ok()?;
                    let bounds = face.enclosing_bounds_local();
                    Some((face, bounds))
                })
                .collect::<Option<Vec<_>>>()
        };
        let outer_faces = faces(outer)?;
        let inner_faces = faces(inner)?;
        let shell_bounds = |faces: &[(_, Option<golf_bvh::Aabb<golf_spaces::Vector3>>)]| {
            let mut boxes = faces.iter().map(|(_, bounds)| *bounds);
            let first = boxes.next()??;
            boxes.try_fold(first, |a, b| Some(a.union(&b?)))
        };
        let shell_tol = outer_faces
            .iter()
            .chain(&inner_faces)
            .fold(tol, |t, (f, _)| t.max(f.tolerance()));
        if let (Some(a), Some(b)) = (shell_bounds(&outer_faces), shell_bounds(&inner_faces))
            && !a.grown(shell_tol).overlaps(&b)
        {
            return Some(!nested);
        }
        let mut undecided = false;
        for (left, bounds) in &outer_faces {
            for (right, other) in &inner_faces {
                let tolerance = tol.max(left.tolerance()).max(right.tolerance());
                if let (Some(a), Some(b)) = (bounds, other)
                    && !a.grown(tolerance).overlaps(b)
                {
                    continue;
                }
                match face_contact(left, right, tolerance) {
                    Some(true) => return Some(false),
                    Some(false) => {}
                    None => undecided = true,
                }
            }
        }
        if undecided {
            return None;
        }
        let contains = |a, b| crate::geometry::shell_contains(self.view(), a, b, tol, false).ok();
        Some(contains(outer, inner)? == nested && !contains(inner, outer)?)
    }

    /// The issues in how the records refer to each other: missing or replaced records, indexes
    /// that disagree with the records, unjoined loops, edge ranges, and owners' shells of the
    /// wrong kind. Geometry is not compared.
    pub fn validate_structure(&self) -> Vec<Issue> {
        let mut issues = crate::part::validate::validate(self, Checks::STRUCTURE);
        self.check_body_structure(&mut issues);
        issues
    }

    fn check_body_structure(&self, issues: &mut Vec<Issue>) {
        let tables = self.owner_tables();
        for owner in self.owners() {
            for shell in tables.shells(owner).unwrap_or_default() {
                if self.shell_record(shell).is_err() || self.owner_of(shell) != Some(owner) {
                    issues.push(Issue::Adjacency {
                        child: Entity::Shell(shell),
                        parent: owner.into(),
                    });
                }
            }
        }
        self.check_sheets(issues);
        for (key, wireframe) in self.wireframes() {
            if self
                .shell_record(wireframe.shell)
                .is_ok_and(|s| matches!(s.contents(), ShellContents::Faces(_)))
            {
                issues.push(Issue::WireframeShell {
                    wireframe: key,
                    shell: wireframe.shell,
                });
            }
        }
        for (key, body) in self.bodies() {
            if !body.voids.is_empty()
                && self
                    .shell_record(body.bounding)
                    .is_ok_and(|s| !matches!(s.contents(), ShellContents::Faces(_)))
            {
                issues.push(Issue::OpenBody {
                    body: key,
                    shell: body.bounding,
                });
            }
        }
        for (&shell, &first) in self.shell_owners.iter() {
            let owner = self.owner_of(shell).unwrap_or(first);
            if !tables
                .shells(owner)
                .is_some_and(|shells| shells.contains(&shell))
            {
                issues.push(Issue::Adjacency {
                    child: Entity::Shell(shell),
                    parent: owner.into(),
                });
            }
        }
    }
    /// Reports each sheet whose shell is not a face shell, or whose faces do not join through
    /// edges or vertices they share.
    fn check_sheets(&self, issues: &mut Vec<Issue>) {
        for (key, sheet) in self.sheets() {
            let Ok(shell) = self.shell_record(sheet.shell) else {
                continue;
            };
            let faces = shell.face_keys().collect::<BTreeSet<_>>();
            if !matches!(shell.contents(), ShellContents::Faces(_)) || faces.is_empty() {
                issues.push(Issue::SheetShell {
                    sheet: key,
                    shell: sheet.shell,
                });
                continue;
            }
            let faces = faces.into_iter().collect::<Vec<_>>();
            if self.joined_faces(&faces).is_ok_and(|sets| sets.len() != 1) {
                issues.push(Issue::DisconnectedSheet {
                    sheet: key,
                    shell: sheet.shell,
                });
            }
        }
    }

    /// The issues in the records' geometry: vertices off their edges' curves by more than their
    /// tolerances. Bodies' shells are not checked for orientation or containment here.
    pub fn validate_geometry(&self) -> Vec<Issue> {
        crate::part::validate::validate(self, Checks::GEOMETRY)
    }
    /// The issues in how faces join: an edge used more than twice, a body's edge used other than
    /// twice, or an edge's two uses running the same way.
    pub fn validate_closure(&self) -> Vec<Issue> {
        crate::part::validate::validate(self, Checks::CLOSURE)
    }

    pub(in crate::part) fn indexes(&self) -> Result<&indexes::Indexes, Issue> {
        Ok(&Derived::get(&self.derived, &self.geometry)?.indexes)
    }

    /// Whether a closed part must use the edge exactly twice: false for an edge of a sheet or
    /// wireframe.
    pub(in crate::part) fn paired_edge(&self, edge: EdgeKey) -> bool {
        let Ok(indexes) = self.indexes() else {
            return true;
        };
        indexes.edge_shells.parents(edge).iter().all(|&shell| {
            !matches!(
                self.owner_of(shell),
                Some(Owner::Sheet(_) | Owner::Wireframe(_))
            )
        })
    }

    pub(in crate::part) fn held_face_values(
        &self,
        key: FaceKey,
    ) -> Option<&crate::geometry::FaceValues> {
        self.cache.get()?.face_values(self.context(), key).ok()
    }

    /// Each face's prepared values, where the derived table is built.
    pub(in crate::part) fn prepared_faces(
        &self,
    ) -> Option<&crate::geometry::SecondaryMap<Face, crate::geometry::FacePrepared>> {
        Some(&self.derived.get()?.faces)
    }
}

fn face_contact(
    left: &crate::geometry::FaceQuery<'_>,
    right: &crate::geometry::FaceQuery<'_>,
    tolerance: f64,
) -> Option<bool> {
    let a = left.record().surface_local();
    let b = right.record().surface_local();
    let placement_magnitude = a
        .isometry
        .translation()
        .abs()
        .max(b.isometry.translation().abs())
        .max_element();
    if let (Surface::Mesh(first), Surface::Mesh(second)) =
        (a.geometry.as_ref(), b.geometry.as_ref())
    {
        let (first, second) = (first.facets(), second.facets());
        let distance = if a.isometry == b.isometry {
            first.distance(second)
        } else {
            let placement = a.isometry.inverse().ok()?.compose(b.isometry).ok()?;
            let moved = golf_facets::FacetBody::new(
                second.points().iter().map(|p| placement * *p).collect(),
                second.triangles().to_vec(),
            )
            .ok()?;
            first.distance(&moved)
        };
        let scale = [first.bounds(), second.bounds()]
            .into_iter()
            .fold(placement_magnitude, |scale, b| {
                scale.max(b.min.abs().max(b.max.abs()).max_element())
            });
        return if distance <= tolerance {
            Some(true)
        } else if distance.is_finite()
            && distance > tolerance + crate::geometry::enclosure_rounding(scale)
        {
            Some(false)
        } else {
            None
        };
    }
    for (face, other) in [(left, right), (right, left)] {
        let surface = face.surface_local();
        if let Some(true) = face.radially_separated_from_local(other, tolerance) {
            return Some(false);
        }
        let candidate = other.surface_local();
        if matches!(surface.geometry.as_ref(), Surface::Plane(_))
            && let Surface::Sphere(sphere) = candidate.geometry.as_ref()
        {
            let normal = surface.isometry.transform_vector(golf_spaces::Vector3::Z);
            let centre = candidate.isometry.translation();
            let signed = (centre - surface.isometry.translation()).dot(normal);
            let gap = signed.abs() - sphere.radius();
            if gap
                > tolerance
                    + crate::geometry::enclosure_rounding(placement_magnitude.max(sphere.radius()))
            {
                return Some(false);
            }
            let projection = centre - signed * normal;
            if gap.abs() <= tolerance
                && face.foot_local(projection).ok().flatten().is_some()
                && (other.loops().is_empty()
                    || other
                        .foot_local(projection)
                        .ok()
                        .flatten()
                        .is_some_and(|p| p.distance(projection) <= tolerance))
            {
                return Some(true);
            }
        }
        if let Surface::Mesh(mesh) = surface.geometry.as_ref() {
            let meeting = crate::intersect::mesh_face(
                mesh,
                &surface.isometry,
                other.ray_geometry_local()?,
                tolerance,
            )
            .ok()?;
            return (!meeting.sections.is_empty() || !meeting.coincident.is_empty())
                .then_some(true);
        }
    }
    if let Some(touch) = sphere_contact(left, right, tolerance) {
        return Some(touch);
    }
    match crate::intersect::face_face(
        left.ray_geometry_local()?,
        right.ray_geometry_local()?,
        tolerance,
    )
    .ok()?
    {
        crate::intersect::Meeting::Segments(pieces) => {
            pieces.iter().any(|p| p.complete).then_some(true)
        }
        crate::intersect::Meeting::Coincident => [(left, right), (right, left)]
            .into_iter()
            .any(|(a, b)| {
                a.point_inside_local().is_some_and(|(_, point)| {
                    b.foot_local(point)
                        .ok()
                        .flatten()
                        .is_some_and(|p| p.distance(point) <= tolerance)
                })
            })
            .then_some(true),
    }
}

/// Returns false for disjoint spheres, true for a shared trimmed point, and None otherwise.
fn sphere_contact(
    left: &crate::geometry::FaceQuery<'_>,
    right: &crate::geometry::FaceQuery<'_>,
    tolerance: f64,
) -> Option<bool> {
    let first = left.record().surface_local();
    let second = right.record().surface_local();
    let (Surface::Sphere(s), Surface::Sphere(t)) =
        (first.geometry.as_ref(), second.geometry.as_ref())
    else {
        return None;
    };
    let delta = second.isometry.translation() - first.isometry.translation();
    let d = delta.length();
    let (r, q) = (s.radius(), t.radius());
    let magnitude = first
        .isometry
        .translation()
        .abs()
        .max(second.isometry.translation().abs())
        .max_element()
        .max(r + q);
    let clearance = tolerance + crate::geometry::enclosure_rounding(magnitude);
    if d > r + q + clearance || d < (r - q).abs() - clearance {
        return Some(false);
    }
    if d == 0. {
        return None;
    }
    // At tangency the circle of intersection reduces to one point.
    let axis = delta / d;
    let x = ((d * d + r * r - q * q) / (2. * d)).clamp(-r, r);
    let y = (r * r - x * x).max(0.).sqrt();
    let point = first.isometry.translation() + axis * x + axis.any_orthonormal_vector() * y;
    [left, right]
        .iter()
        .all(|face| {
            face.foot_local(point)
                .ok()
                .flatten()
                .is_some_and(|p| p.distance(point) <= tolerance)
        })
        .then_some(true)
}
