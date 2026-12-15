/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::ShellContents;
use golf_core::geometry::StoredCurve;
use golf_core::geometry::Surface;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::PartKey;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;

use super::Alignment;
use super::MatchOptions;
use super::PartComparison;
use super::PartMatcher;
use super::descriptors::Description;
use super::prepare::rounding;
use crate::EdgeAlong;
use crate::EdgeMatch;
use crate::Mapping;
use crate::OpError;
use crate::SharedFace;
use crate::VertexMatch;

/// Low mantissa bits discarded for duplicate nomination; a hit still requires exact input checks.
const HASH_BITS: u32 = 12;

/// An exact geometric and topological correspondence, retaining each part's entity keys.
#[derive(Clone, Debug)]
pub struct PartReuse {
    parts: [PartKey; 2],
    representative_to_member: Rigid<Isometry3>,
    vertices: BTreeMap<VertexKey, VertexKey>,
    edges: BTreeMap<EdgeKey, EdgeKey>,
    faces: BTreeMap<FaceKey, FaceKey>,
}

impl PartMatcher<'_> {
    /// A transform-independent nomination hash, not an equality proof.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when a value of `options` is out of its range, such as a negative slack
    /// or an angle above a quarter turn.
    pub fn reuse_signature(&self, options: MatchOptions) -> Result<u64, OpError> {
        options.validate()?;
        let coarse = |bits: u64| bits.saturating_add(1 << (HASH_BITS - 1)) >> HASH_BITS;
        let mut descriptions = self
            .prepared
            .edges
            .iter()
            .map(|edge| {
                let values = Description::new(edge, options).key().0.map(coarse);
                (
                    edge.family.map(|family| family as u8),
                    edge.full(options),
                    values,
                )
            })
            .collect::<Vec<_>>();
        descriptions.sort();
        let mut hasher = std::hash::DefaultHasher::new();
        [
            self.prepared.report.vertices,
            self.prepared.report.edges,
            self.prepared.report.faces,
            self.prepared.part.shells().count(),
        ]
        .hash(&mut hasher);
        descriptions.hash(&mut hasher);
        let mut surfaces = self
            .prepared
            .part
            .faces()
            .map(|(_, face)| {
                let dimensions = match &*face.surface {
                    Surface::Plane(_) => vec![],
                    Surface::Cylinder(s) => vec![s.radius()],
                    Surface::Cone(s) => vec![s.radius(), s.half_angle()],
                    Surface::Sphere(s) => vec![s.radius()],
                    Surface::Torus(s) => vec![s.major_radius(), s.minor_radius()],
                    _ => vec![],
                };
                let mut h = std::hash::DefaultHasher::new();
                std::mem::discriminant(&*face.surface).hash(&mut h);
                dimensions
                    .into_iter()
                    .map(|value| coarse(value.to_bits()))
                    .collect::<Vec<_>>()
                    .hash(&mut h);
                h.finish()
            })
            .collect::<Vec<_>>();
        surfaces.sort();
        surfaces.hash(&mut hasher);
        Ok(hasher.finish())
    }

    /// Confirms matching record order and numeric inputs up to an exact local translation.
    /// Unsupported independent surface/curve representations remain unconfirmed.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when a value of `options` is out of its range, such as a negative slack
    /// or an angle above a quarter turn. Parts that do not match give `None`, not an error.
    pub fn exact_reuse(
        &self,
        member: &PartMatcher<'_>,
        options: MatchOptions,
    ) -> Result<Option<PartReuse>, OpError> {
        options.validate()?;
        let source = self.prepared.part;
        let target = member.prepared.part;
        if [&self.prepared, &member.prepared].iter().any(|prepared| {
            prepared
                .edges
                .iter()
                .any(|edge| rounding(&edge.points) > options.position_slack + edge.uncertainty)
        }) {
            return Ok(None);
        }
        let shift = match (source.vertices().next(), target.vertices().next()) {
            (Some((_, a)), Some((_, b))) => b.point_local - a.point_local,
            _ => match (source.faces().next(), target.faces().next()) {
                (Some((_, a)), Some((_, b))) => {
                    b.placement_local.translation() - a.placement_local.translation()
                }
                _ => golf_spaces::Vector3::ZERO,
            },
        };
        let transform = Isometry3::from_translation(shift);
        let Ok(placement) = golf_spaces::Rigid::new(transform) else {
            return Ok(None);
        };
        let mut reuse = PartReuse {
            parts: [source.key(), target.key()],
            representative_to_member: placement,
            vertices: BTreeMap::new(),
            edges: BTreeMap::new(),
            faces: BTreeMap::new(),
        };
        let a = source.vertices().collect::<Vec<_>>();
        let b = target.vertices().collect::<Vec<_>>();
        if a.len() != b.len() {
            return Ok(None);
        }
        for ((ak, a), (bk, b)) in a.into_iter().zip(b) {
            if transform * a.point_local != b.point_local
                || a.tolerance != b.tolerance
                || a.maximum != b.maximum
            {
                return Ok(None);
            }
            reuse.vertices.insert(ak, bk);
        }
        let a = source.edges().collect::<Vec<_>>();
        let b = target.edges().collect::<Vec<_>>();
        if a.len() != b.len() {
            return Ok(None);
        }
        for ((ak, a), (bk, b)) in a.into_iter().zip(b) {
            if placement.compose(a.placement_local) != Ok(b.placement_local)
                || a.range != b.range
                || a.tolerance != b.tolerance
                || a.maximum != b.maximum
                || a.ends
                    .iter()
                    .zip(&b.ends)
                    .any(|(a, b)| reuse.vertices.get(&a.key) != Some(&b.key))
                || !same_stored_curve(&a.curve, &b.curve)
            {
                return Ok(None);
            }
            reuse.edges.insert(ak, bk);
        }
        let a = source.faces().collect::<Vec<_>>();
        let b = target.faces().collect::<Vec<_>>();
        if a.len() != b.len() {
            return Ok(None);
        }
        for ((ak, a), (bk, b)) in a.into_iter().zip(b) {
            if placement.compose(a.placement_local) != Ok(b.placement_local)
                || a.same_sense != b.same_sense
                || a.tolerance != b.tolerance
                || a.maximum != b.maximum
                || !same_surface(&a.surface.pointer, &b.surface.pointer)
                || a.loops.len() != b.loops.len()
                || a.loops.iter().zip(&b.loops).any(|(a, b)| {
                    a.len() != b.len()
                        || a.iter().zip(b).any(|(a, b)| {
                            reuse.edges.get(&a.edge.key) != Some(&b.edge.key)
                                || a.reversed != b.reversed
                                || !same_pcurve(a.pcurve.as_deref(), b.pcurve.as_deref())
                        })
                })
            {
                return Ok(None);
            }
            reuse.faces.insert(ak, bk);
        }
        let a = source.shells().collect::<Vec<_>>();
        let b = target.shells().collect::<Vec<_>>();
        if a.len() != b.len() {
            return Ok(None);
        }
        let mut shells = BTreeMap::new();
        for ((ak, a), (bk, b)) in a.into_iter().zip(b) {
            let equal = match (a.contents(), b.contents()) {
                (ShellContents::Faces(a), ShellContents::Faces(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(a, b)| reuse.faces.get(&a.key) == Some(&b.key))
                }
                (ShellContents::Wire(a), ShellContents::Wire(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(a, b)| reuse.edges.get(&a.key) == Some(&b.key))
                }
                (ShellContents::Point(a), ShellContents::Point(b)) => {
                    reuse.vertices.get(&a.key) == Some(&b.key)
                }
                _ => false,
            };
            if !equal {
                return Ok(None);
            }
            shells.insert(ak, bk);
        }
        let world_transform = |a: &golf_core::part::Body, b: &golf_core::part::Body| {
            b.placement
                .rigid()
                .compose(placement)?
                .compose(a.placement.rigid().inverse()?)
        };
        if let Some(((_, a), (_, b))) = source.bodies().zip(target.bodies()).next() {
            let Ok(transform) = world_transform(a, b) else {
                return Ok(None);
            };
            reuse.representative_to_member = transform;
        }
        if source.bodies().count() != target.bodies().count()
            || source
                .bodies()
                .zip(target.bodies())
                .any(|((_, a), (_, b))| {
                    world_transform(a, b) != Ok(reuse.representative_to_member)
                        || a.voids.len() != b.voids.len()
                        || a.shells()
                            .zip(b.shells())
                            .any(|(a, b)| shells.get(&a) != Some(&b))
                })
        {
            return Ok(None);
        }
        Ok(Some(reuse))
    }
}

fn same_curve<V: Coords>(a: &Curve<V>, b: &Curve<V>) -> bool {
    matches!(
        a,
        Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Nurbs(_)
            | Curve::Polyline(_)
    ) && a == b
}

fn same_pcurve(a: Option<&Pcurve>, b: Option<&Pcurve>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.isometry() == b.isometry()
                && a.origin() == b.origin()
                && same_curve(a.curve(), b.curve())
        }
        _ => false,
    }
}

fn same_surface(a: &Arc<Surface>, b: &Arc<Surface>) -> bool {
    if Arc::ptr_eq(a, b) {
        return true;
    }
    match (&**a, &**b) {
        (Surface::Plane(_), Surface::Plane(_)) => true,
        (Surface::Cylinder(a), Surface::Cylinder(b)) => a.radius() == b.radius(),
        (Surface::Cone(a), Surface::Cone(b)) => {
            a.radius() == b.radius() && a.half_angle() == b.half_angle()
        }
        (Surface::Sphere(a), Surface::Sphere(b)) => a.radius() == b.radius(),
        (Surface::Torus(a), Surface::Torus(b)) => {
            a.major_radius() == b.major_radius() && a.minor_radius() == b.minor_radius()
        }
        (Surface::Nurbs(a), Surface::Nurbs(b)) => a.spline() == b.spline(),
        _ => false,
    }
}

fn same_stored_curve(a: &StoredCurve, b: &StoredCurve) -> bool {
    match (a, b) {
        (StoredCurve::Free(a), StoredCurve::Free(b)) => Arc::ptr_eq(a, b) || same_curve(&**a, &**b),
        (
            StoredCurve::OnSurface {
                surface: a,
                pcurve: ap,
                depth: ad,
                free: af,
                ..
            },
            StoredCurve::OnSurface {
                surface: b,
                pcurve: bp,
                depth: bd,
                free: bf,
                ..
            },
        ) => {
            ad == bd
                && same_surface(&a.pointer, &b.pointer)
                && same_pcurve(Some(ap), Some(bp))
                && match (af, bf) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        a.isometry == b.isometry && same_curve(a.as_geometry(), b.as_geometry())
                    }
                    _ => false,
                }
        }
        _ => false,
    }
}

impl PartReuse {
    /// The correspondence of `part` with itself: each record matches itself, at the identity.
    pub fn identity(part: &Part) -> Self {
        Self {
            parts: [part.key(); 2],
            representative_to_member: Rigid::IDENTITY,
            vertices: part.vertices().map(|(key, _)| (key, key)).collect(),
            edges: part.edges().map(|(key, _)| (key, key)).collect(),
            faces: part.faces().map(|(key, _)| (key, key)).collect(),
        }
    }

    /// The rigid transform that places the representative part on the member part.
    pub fn representative_to_member(&self) -> Rigid<Isometry3> {
        self.representative_to_member
    }

    /// The representative part and the member part.
    pub fn parts(&self) -> [PartKey; 2] {
        self.parts
    }
    /// Requires evidence from the exact representative parts.
    /// Matching part IDs do not establish provenance.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when `comparison` is not between the representatives of `self` and
    /// `target`, or names an entity that a correspondence does not cover. [`OpError::Geometry`]
    /// when a placement composed from the correspondences is not finite or not rigid.
    pub fn comparison(
        &self,
        target: &Self,
        comparison: &PartComparison,
    ) -> Result<PartComparison, OpError> {
        if comparison.parts != [self.parts[0], target.parts[0]] {
            return Err(OpError::Invalid(
                "reuse needs evidence from the supplied representatives",
            ));
        }
        let mut result = PartComparison {
            parts: [self.parts[1], target.parts[1]],
            status: comparison.status,
            alignments: Vec::new(),
            preparation: comparison.preparation.clone(),
            work: comparison.work,
        };
        result.alignments = comparison
            .alignments
            .iter()
            .map(|alignment| self.alignment(target, alignment))
            .collect::<Result<_, _>>()?;
        for (side, reuse) in [self, target].into_iter().enumerate() {
            for issue in &mut result.preparation[side].issues {
                reuse.issue(issue)?;
            }
        }
        Ok(result)
    }

    /// The alignment must refer to these exact representative parts, in source/target order.
    ///
    /// # Errors
    ///
    /// [`OpError::Invalid`] when `alignment` names an entity that a correspondence does not cover.
    /// [`OpError::Geometry`] when a placement composed from the correspondences is not finite or
    /// not rigid.
    pub fn alignment(&self, target: &Self, alignment: &Alignment) -> Result<Alignment, OpError> {
        let missing = || OpError::Invalid("reuse correspondence does not cover an evidence entity");
        let operands = [self, target];
        let rebase = |at| {
            target
                .representative_to_member
                .compose(at)?
                .compose(self.representative_to_member.inverse()?)
        };
        let mut result = Alignment {
            same_bodies: alignment.same_bodies,
            source_to_target: rebase(alignment.source_to_target)?,
            refined: alignment.refined.map(rebase).transpose()?,
            mapping: Mapping::new(),
            faces: alignment.faces.clone(),
            coverage: alignment.coverage,
            support: alignment.support.clone(),
            residual: alignment.residual,
            underconstrained: alignment.underconstrained,
            complete: alignment.complete,
            issues: alignment.issues.clone(),
        };
        let mut mapping = Mapping::new();
        for (side, own) in operands.iter().enumerate() {
            let other = operands[1 - side];
            for (&old, &new) in &own.vertices {
                if let Some(found) = alignment.mapping.vertex(side, old) {
                    let found = match found {
                        VertexMatch::Vertex(key) => {
                            VertexMatch::Vertex(*other.vertices.get(&key).ok_or_else(missing)?)
                        }
                        VertexMatch::OnEdge { edge, t } => VertexMatch::OnEdge {
                            edge: *other.edges.get(&edge).ok_or_else(missing)?,
                            t,
                        },
                        VertexMatch::OnFace { face, uv } => VertexMatch::OnFace {
                            face: *other.faces.get(&face).ok_or_else(missing)?,
                            uv,
                        },
                        VertexMatch::New => VertexMatch::New,
                    };
                    mapping.set_vertex(side, new, found);
                }
            }
            for (&old, &new) in &own.edges {
                if let Some(found) = alignment.mapping.edge(side, old) {
                    let along = found
                        .along
                        .iter()
                        .map(|along| {
                            Ok(match *along {
                                EdgeAlong::Whole {
                                    edge,
                                    same_direction,
                                } => EdgeAlong::Whole {
                                    edge: *other.edges.get(&edge).ok_or_else(missing)?,
                                    same_direction,
                                },
                                EdgeAlong::Part {
                                    edge,
                                    own,
                                    other: interval,
                                } => EdgeAlong::Part {
                                    edge: *other.edges.get(&edge).ok_or_else(missing)?,
                                    own,
                                    other: interval,
                                },
                            })
                        })
                        .collect::<Result<_, OpError>>()?;
                    let on_faces = found
                        .on_faces
                        .iter()
                        .map(|key| other.faces.get(key).copied().ok_or_else(missing))
                        .collect::<Result<_, _>>()?;
                    mapping.set_edge(side, new, EdgeMatch { along, on_faces });
                }
            }
            for (&old, &new) in &own.faces {
                if let Some(found) = alignment.mapping.face(side, old) {
                    let shared = found
                        .iter()
                        .map(|found| {
                            Ok(SharedFace {
                                face: *other.faces.get(&found.face).ok_or_else(missing)?,
                                same_direction: found.same_direction,
                            })
                        })
                        .collect::<Result<_, OpError>>()?;
                    mapping.set_face(side, new, shared);
                }
            }
            for face in &mut result.faces {
                face.faces[side] = face.faces[side]
                    .iter()
                    .map(|key| own.faces.get(key).copied().ok_or_else(missing))
                    .collect::<Result<_, _>>()?;
            }
            for issue in &mut result.issues[side] {
                own.issue(issue)?;
            }
            for support in &mut result.support {
                support.edges[side] = *own.edges.get(&support.edges[side]).ok_or_else(missing)?;
                support.neighbors[side] = support.neighbors[side]
                    .iter()
                    .map(|key| own.edges.get(key).copied().ok_or_else(missing))
                    .collect::<Result<_, _>>()?;
                if let Some(companions) = &mut support.companions {
                    companions[side] = *own.edges.get(&companions[side]).ok_or_else(missing)?;
                }
            }
        }
        result.mapping = mapping;
        Ok(result)
    }

    fn issue(&self, issue: &mut super::MatchIssue) -> Result<(), OpError> {
        let missing = || OpError::Invalid("reuse correspondence does not cover an issue entity");
        issue.edge = issue
            .edge
            .map(|key| self.edges.get(&key).copied().ok_or_else(missing))
            .transpose()?;
        issue.face = issue
            .face
            .map(|key| self.faces.get(&key).copied().ok_or_else(missing))
            .transpose()?;
        Ok(())
    }
}
