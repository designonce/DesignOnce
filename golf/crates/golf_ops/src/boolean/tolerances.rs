/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The distances a Boolean compares with, made once from the operation's tolerance, so that every
//! stage asks the same question the same way.

use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::TrimPrecision;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::PartView;
use golf_core::part::VertexKey;

/// How many times its tolerance an entity reaches: a point nearer than this to it is on it.
const REACH: f64 = 10.;
/// The most, as a share of an entity's size, that a distance about it may be: so that a face
/// narrower, or an edge shorter, than its tolerance allows keeps its sides or its ends apart.
pub(crate) const SIZE_SHARE: f64 = 0.1;
/// How many times its reach, on the surface, a point found inside a region is from each curve near
/// it, where such a point is found.
pub(crate) const CLEAR: f64 = 10.;
/// The fewest times its reach, on the surface, a point inside a region must be from each curve near
/// it: outside the reach of every one.
pub(crate) const LEAST_CLEAR: f64 = 1.;
/// The share of a parameter range, or of 1 where the range is shorter, within which two parameters
/// are one by rounding.
const SAME_PARAMETER: f64 = 1e-9;

/// An entity's tolerance, and the most any distance about it may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Own {
    pub tolerance: f64,
    /// The tolerance where it is a maximum, or less where the entity is small for it; infinite
    /// where there is no such bound.
    pub most: f64,
}

impl Own {
    /// A tolerance with no maximum.
    pub fn of(tolerance: f64) -> Self {
        Self {
            tolerance,
            most: f64::INFINITY,
        }
    }

    fn record(tolerance: f64, maximum: bool) -> Self {
        Self {
            tolerance,
            most: match maximum {
                true => tolerance,
                false => f64::INFINITY,
            },
        }
    }

    pub fn vertex(rec: &golf_core::part::Vertex) -> Self {
        Self::record(rec.tolerance(), rec.tolerance_is_maximum())
    }

    pub fn edge(rec: &golf_core::part::Edge) -> Self {
        Self::record(rec.tolerance(), rec.tolerance_is_maximum())
    }

    pub fn face(rec: &golf_core::part::Face) -> Self {
        Self::record(rec.tolerance(), rec.tolerance_is_maximum())
    }

    /// The larger tolerance of the two, and the smaller maximum.
    pub fn looser(self, other: Self) -> Self {
        Self {
            tolerance: self.tolerance.max(other.tolerance),
            most: self.most.min(other.most),
        }
    }

    /// With its maximum no more than `most`.
    pub fn at_most(self, most: f64) -> Self {
        Self {
            most: self.most.min(most),
            ..self
        }
    }

    /// With its maximum no less than `least`.
    pub fn at_least(self, least: f64) -> Self {
        Self {
            most: self.most.max(least),
            ..self
        }
    }

    /// The tolerance, but no more than the maximum.
    pub fn bounded(self) -> f64 {
        self.tolerance.min(self.most)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tolerances {
    base: f64,
}

impl Tolerances {
    pub fn new(base: f64) -> Self {
        Self { base }
    }

    /// The operation's tolerance, for what it makes and fits.
    pub fn base(&self) -> f64 {
        self.base
    }

    /// How near each other two points the operation makes must be to be one.
    pub fn merge(&self) -> f64 {
        REACH * self.base
    }

    /// How near a point must be to a point, curve or surface of tolerance `own` to be on it: no
    /// more than its maximum, nor less than the operation's tolerance.
    pub fn reach(&self, own: Own) -> f64 {
        (self.merge() + REACH * own.tolerance).min(own.most.max(self.base))
    }

    /// How near, in a face's parameters, two ends of curves on it must be to be one point: its
    /// tolerance, or its edges', no more than its maximum, nor than [`SIZE_SHARE`] of `size`, the
    /// length of its shortest coedge or its width, whichever is less.
    pub fn face_epsilon(&self, own: Own, size: f64) -> f64 {
        own.tolerance
            .min(own.most.max(self.base))
            .min(SIZE_SHARE * size)
    }

    /// How near two parameters in a range `span` long must be to be one.
    pub fn same_parameter(span: f64) -> f64 {
        SAME_PARAMETER * span.abs().max(1.)
    }
}

/// The tolerance of each vertex, edge and face of an operation's operands, found once for it.
pub(crate) struct Owns {
    vertices: HashMap<(usize, VertexKey), Own>,
    edges: HashMap<(usize, EdgeKey), Own>,
    faces: HashMap<(usize, FaceKey), Own>,
    /// Only measured departures of boundary curves from their face, never a nominal tolerance.
    gaps: HashMap<(usize, FaceKey), f64>,
    trims: HashMap<(usize, FaceKey), Arc<TrimPrecision>>,
    /// Each face's tolerance from its edges' tolerances alone, not lowered by what was measured,
    /// for tracing a pair of faces again where the tighter tracing falls short.
    faces_without_measurements: HashMap<(usize, FaceKey), Own>,
}

impl Owns {
    pub fn new(operands: [PartView<'_>; 2]) -> Result<Self, crate::OpError> {
        let mut owns = Self {
            vertices: HashMap::new(),
            edges: HashMap::new(),
            faces: HashMap::new(),
            gaps: HashMap::new(),
            trims: HashMap::new(),
            faces_without_measurements: HashMap::new(),
        };
        for (o, part) in operands.into_iter().enumerate() {
            // A face's size, and its maximum where its tolerance is one, limit its edges'.
            let mut limits = HashMap::new();
            let mut precisions = HashMap::new();
            for (f, rec) in part.faces() {
                let query = part.face(f)?;
                let size = SIZE_SHARE * face_size(&query);
                let most = match rec.tolerance_is_maximum() {
                    true => rec.tolerance().min(size),
                    false => {
                        precisions.insert(f, query.precision()?);
                        size
                    }
                };
                limits.insert(f, most);
            }
            owns.edges.extend(
                part.edges()
                    .map(|(e, rec)| {
                        let own = part
                            .edge_faces(e)?
                            .iter()
                            .filter_map(|f| limits.get(f))
                            .fold(Own::edge(rec), |own, &most| own.at_most(most));
                        Ok(((o, e), own))
                    })
                    .collect::<Result<Vec<_>, crate::OpError>>()?,
            );
            // A face's own where that is a maximum, and otherwise the larger of its own and each
            // edge's share, with the smallest of their maxima. An edge's share is its tolerance,
            // or how far it was measured from this face where that is less: an edge on this face
            // and off another gives this face no more than it is off this one. Without the
            // measurements, each share is the edge's tolerance, as `faces_without_measurements`
            // keeps.
            for (f, rec) in part.faces() {
                let own = Own::face(rec);
                let precision = precisions.remove(&f);
                let mut largest_gap = 0_f64;
                let mut shares = HashMap::<_, f64>::new();
                let (measured, without) = match &precision {
                    None => (own, own),
                    Some(precision) => rec
                        .loops()
                        .iter()
                        .zip(precision.iter())
                        .flat_map(|(coedges, values)| coedges.iter().zip(values))
                        .map(|(coedge, value)| {
                            let edge = Own::edge(&coedge.edge);
                            let share = value.curve_to_surface.map_or(edge, |gap| {
                                let tolerance = gap.min(edge.tolerance);
                                largest_gap = largest_gap.max(tolerance);
                                Own { tolerance, ..edge }
                            });
                            shares
                                .entry(coedge.edge.key)
                                .and_modify(|value| *value = value.max(share.bounded()))
                                .or_insert(share.bounded());
                            (share, edge)
                        })
                        .fold((own, own), |(measured, without), (share, edge)| {
                            (measured.looser(share), without.looser(edge))
                        }),
                };
                let query = part.face(f)?;
                if let Some(g) = query.ray_geometry_local() {
                    let bound = query.bound_domain()?;
                    let floor = golf_spaces::rounding::of(
                        g.domain
                            .parameter_box()
                            .map_or(0., |(lo, hi)| golf_spaces::rounding::size_of([lo, hi])),
                    );
                    let coedges = g
                        .domain
                        .loops()
                        .iter()
                        .map(|l| {
                            l.coedges
                                .iter()
                                .map(|c| {
                                    let Some(id) = c.edge() else {
                                        return Ok(floor);
                                    };
                                    let edge = bound.bindings.edges.get(&id).ok_or(
                                        crate::OpError::Invalid(
                                            "a trim edge without a domain binding",
                                        ),
                                    )?;
                                    let share = match &precision {
                                        None => own.tolerance,
                                        Some(_) => *shares.get(&edge.key).ok_or(
                                            crate::OpError::Invalid(
                                                "a bound trim edge without a coedge share",
                                            ),
                                        )?,
                                    };
                                    Ok(share.max(own.tolerance).max(floor).min(limits[&f]))
                                })
                                .collect::<Result<Vec<_>, crate::OpError>>()
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    owns.trims
                        .insert((o, f), Arc::new(TrimPrecision { coedges }));
                }
                if largest_gap > own.tolerance {
                    owns.gaps.insert((o, f), largest_gap);
                }
                owns.faces.insert((o, f), measured.at_most(limits[&f]));
                owns.faces_without_measurements
                    .insert((o, f), without.at_most(limits[&f]));
            }
            // No more than its edges' maxima, nor than `SIZE_SHARE` of the distance to the nearest
            // vertex an edge joins it to, so that a short edge keeps its ends apart.
            let edges = &owns.edges;
            let vertices = part
                .vertices()
                .map(|(v, rec)| {
                    let own = part
                        .vertex_edges(v)?
                        .iter()
                        .filter_map(|&e| Some((edges.get(&(o, e))?, part.edge_record(e).ok()?)))
                        .fold(Own::vertex(rec), |own, (edge, e)| {
                            let apart = e
                                .ends
                                .iter()
                                .filter(|w| w.key != v)
                                .map(|w| (w.point_local() - rec.point_local()).length())
                                .fold(f64::INFINITY, f64::min);
                            own.at_most(edge.most).at_most(SIZE_SHARE * apart)
                        });
                    // Points that an earlier operation merged into the vertex are as far from it
                    // as its tolerance says, so a limit cannot be less than that.
                    Ok(((o, v), own.at_least(rec.tolerance())))
                })
                .collect::<Result<Vec<_>, crate::OpError>>()?;
            owns.vertices.extend(vertices);
        }
        Ok(owns)
    }

    /// A face's tolerance: its own where that is a maximum, and otherwise the larger of its own
    /// and each edge's share (the edge's tolerance, or its measured distance from this face where
    /// that is less); with a maximum no more than [`SIZE_SHARE`] of its size.
    pub fn face(&self, operand: usize, face: FaceKey) -> Own {
        self.faces
            .get(&(operand, face))
            .copied()
            .unwrap_or(Own::of(0.))
    }

    pub fn trim_precision(&self, operand: usize, face: FaceKey) -> Option<Arc<TrimPrecision>> {
        self.trims.get(&(operand, face)).cloned()
    }

    /// The two fitted surfaces can miss their common boundary in opposite directions.
    /// Only independent measurements can raise the bound, and all maxima still apply.
    pub(super) fn refit_bound(&self, a: FaceKey, b: FaceKey, pair: Own) -> Option<f64> {
        let sum = self.gaps.get(&(0, a))? + self.gaps.get(&(1, b))?;
        let bound = sum.min(pair.most);
        (bound > pair.bounded()).then_some(bound)
    }

    /// The looser of two faces' tolerances, as of a region of one lying on the other.
    pub fn faces(&self, a: super::FaceId, b: super::FaceId) -> Own {
        self.face(a.0, a.1).looser(self.face(b.0, b.1))
    }

    /// [`Self::face`] from its edges' tolerances alone, not lowered by what was measured.
    pub fn face_without_measurements(&self, operand: usize, face: FaceKey) -> Own {
        self.faces_without_measurements
            .get(&(operand, face))
            .copied()
            .unwrap_or(Own::of(0.))
    }

    /// An edge's tolerance, with a maximum no more than its faces': no distance about the edge on
    /// a face is more than the face's maximum, nor than [`SIZE_SHARE`] of the face's size.
    pub fn edge(&self, operand: usize, edge: EdgeKey) -> Own {
        self.edges
            .get(&(operand, edge))
            .copied()
            .unwrap_or(Own::of(0.))
    }

    /// A vertex's tolerance, with a maximum no more than its edges', nor than [`SIZE_SHARE`] of the
    /// distance to the nearest vertex an edge joins it to.
    pub fn vertex(&self, operand: usize, vertex: VertexKey) -> Own {
        self.vertices
            .get(&(operand, vertex))
            .copied()
            .unwrap_or(Own::of(0.))
    }
}

/// The smaller of the shortest distance between the ends of a face's edges and its width at its
/// point inside, on its surface; infinite where neither is known.
fn face_size(face: &golf_core::geometry::FaceQuery<'_>) -> f64 {
    let shortest = face
        .loops()
        .iter()
        .flatten()
        .map(|coedge| {
            let [a, b] = coedge.edge.vertex_positions_local();
            (a - b).length()
        })
        .filter(|&d| d > 0.)
        .fold(f64::INFINITY, f64::min);
    let width = face
        .domain()
        .ok()
        .and_then(|domain| {
            let interior = domain.parametric()?.domain.interior()?;
            Some(2. * interior.clearance * stretch(face.surface_local().geometry, interior.point))
        })
        .unwrap_or(f64::INFINITY);
    shortest.min(width)
}

/// The least ratio of a step's length on `surface` at `uv` to its length in the parameters: 1 on
/// planes and cylinders, whose parameters are lengths; 0 where the derivatives are parallel.
pub(crate) fn stretch(
    surface: &golf_core::geometry::Surface,
    uv: golf_core::geometry::UVmm,
) -> f64 {
    stretches(surface, uv)[0]
}

/// The greatest ratio of a step's length on `surface` at `uv` to its length in the parameters: 1
/// on planes and cylinders.
pub(crate) fn widest_stretch(
    surface: &golf_core::geometry::Surface,
    uv: golf_core::geometry::UVmm,
) -> f64 {
    stretches(surface, uv)[1]
}

/// The least and greatest ratios of a step's length on `surface` at `uv` to its length in the
/// parameters.
fn stretches(surface: &golf_core::geometry::Surface, uv: golf_core::geometry::UVmm) -> [f64; 2] {
    use golf_core::geometry::Surface;
    match surface {
        Surface::Plane(_) | Surface::Cylinder(_) => [1., 1.],
        other => golf_spaces::rounding::stretches(other.derivatives(uv)),
    }
}

#[cfg(test)]
mod tests {

    use golf_core::part::Part;
    use golf_core::part::Reason;
    use golf_spaces::Isometry3;

    use super::*;

    /// How far the bottom face is moved off its edges, and the tolerance those edges are raised to,
    /// as a file's reader raises an edge to how far it was measured from a face.
    const SHIFT: f64 = 1e-4;

    /// The furthest a face's tolerance may be from its closed form through rounding.
    const ROUNDING: f64 = 1e-15;

    /// A unit cube whose bottom face is moved `SHIFT` off its four edges, which are raised to
    /// `raise` where that is more than zero, and the bottom face's key.
    fn cube_with_a_loose_face(raise: f64) -> (Part, FaceKey) {
        let (part, _) = crate::primitives::cuboid(1., 1., 1.).expect("the cuboid is made");
        let bottom = part
            .faces()
            .find(|(_, face)| {
                face.loops
                    .iter()
                    .flatten()
                    .all(|c| c.edge.vertex_positions_local().iter().all(|p| p.z == 0.))
            })
            .map(|(f, _)| f)
            .expect("the cuboid has a bottom face");
        let mut moved = part;
        moved
            .edit(|operation| -> Result<(), golf_core::part::OperationError> {
                let face = operation.part()?.face_record(bottom)?.clone();
                let edges = face.edges_uncached();
                let placement = face
                    .placement_local
                    .translated(golf_spaces::Vector3::Z * SHIFT)
                    .expect("finite translation");
                let mut batch = operation.batch()?;
                let shape = batch.add_surface(face.surface.pointer.clone())?;
                let reference = batch.face(bottom)?;
                batch.set_face_surface(reference, shape, placement, face.same_sense)?;
                for edge in edges.into_iter().filter(|_| raise > 0.) {
                    let reference = batch.edge(edge)?;
                    batch.raise_edge_tolerance(reference, raise, Reason::Gap)?;
                }
                batch.materialize().map(|_| ())
            })
            .expect("the face moves");
        let bottom = moved
            .faces()
            .find(|(_, face)| face.placement_local.translation().z == SHIFT)
            .map(|(f, _)| f)
            .expect("the moved face is there");
        (moved, bottom)
    }

    #[test]
    fn trim_precision_uses_pcurve_error_on_the_matching_coedge() {
        let (part, bottom) = cube_with_a_loose_face(SHIFT);
        let owns = Owns::new([part.view(), part.view()]).expect("the tolerances are found");
        for (f, record) in part.faces() {
            let query = part.face(f).expect("face exists");
            let geometry = query.ray_geometry_local().expect("face has a domain");
            let trim = owns.trim_precision(0, f).expect("local allowances exist");
            for (l, values) in geometry.domain.loops().iter().zip(&trim.coedges) {
                for (c, &value) in l.coedges.iter().zip(values) {
                    let edge = golf_core::geometry::edge_key(c.edge().expect("cube has no limits"));
                    let source = record
                        .loops()
                        .iter()
                        .flatten()
                        .find(|c| c.edge.key == edge)
                        .expect("installed edge has a source");
                    let expected = if f == bottom {
                        SHIFT
                    } else {
                        record.tolerance()
                    };
                    assert!(
                        (value - expected).abs() <= ROUNDING,
                        "{f:?} {edge:?}: {value}"
                    );
                    assert!(value <= source.edge.tolerance().max(record.tolerance()));
                }
            }
        }
    }

    #[test]
    fn unequal_trim_allowances_follow_domain_bindings_after_a_rekey() {
        use golf_core::geometry::BodyPlacement;
        use golf_core::geometry::Location;
        use golf_core::geometry::UVmm;
        use golf_core::geometry::Umm;
        use golf_spaces::Vector2;

        let (mut part, bottom) = cube_with_a_loose_face(0.);
        let edges = part.face_record(bottom).expect("bottom face").loops()[0]
            .iter()
            .map(|c| c.edge.key)
            .collect::<Vec<_>>();
        let allowances = [SHIFT, SHIFT / 2., SHIFT / 4., SHIFT / 8.];
        part.edit(|op| -> Result<(), golf_core::part::OperationError> {
            let mut batch = op.batch()?;
            for (edge, allowance) in edges.iter().zip(allowances) {
                let edge = batch.edge(*edge)?;
                batch.raise_edge_tolerance(edge, allowance, Reason::Gap)?;
            }
            batch.materialize().map(|_| ())
        })
        .expect("unequal edge tolerances");
        let bottom = part
            .faces()
            .find(|(_, f)| f.placement_local.translation().z == SHIFT)
            .expect("shifted bottom")
            .0;
        let query = part.face(bottom).expect("bottom face");
        let before = query.bound_domain().expect("installed domain");
        let expected = before
            .domain
            .parametric()
            .expect("plane domain")
            .domain
            .loops()
            .iter()
            .map(|l| {
                l.coedges
                    .iter()
                    .map(|c| before.bindings.edges[&c.edge().expect("no limits")].tolerance())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(expected[0], allowances);
        let (rekeyed, _) = part
            .edit(|op| {
                op.express_in_frame(
                    BodyPlacement::translation_by(10., 20., 30.).expect("rigid frame"),
                )
            })
            .expect("rekey in another construction frame");
        let face = rekeyed
            .changes()
            .face(bottom)
            .expect("face mapping")
            .expect("bottom survives");
        let query = part.face(face).expect("rekeyed face");
        let after = query.bound_domain().expect("rebound domain");
        assert!(Arc::ptr_eq(&before.domain, &after.domain));
        assert!(
            after
                .bindings
                .edges
                .iter()
                .any(|(id, edge)| golf_core::geometry::edge_key(*id) != edge.key)
        );
        let owns = Owns::new([part.view(), part.view()]).expect("bound allowances");
        let trim = owns.trim_precision(0, face).expect("trim precision");
        assert_eq!(trim.coedges, expected);
        let mut geometry = query.ray_geometry_local().expect("plane geometry");
        geometry.trim_precision = Some(trim);
        for (l, values) in geometry.domain.loops().iter().zip(&expected) {
            for (c, &allowance) in l.coedges.iter().zip(values) {
                let (a, b) = c.ends();
                let u = Umm((a.0 + b.0) / 2.);
                let p = c.pcurve.point(u);
                let tangent = c.pcurve.tangent(u).normalize();
                let normal = Vector2::new(-tangent.y, tangent.x);
                for sign in [-1., 1.] {
                    for (factor, held) in [(0.5, true), (1.5, false)] {
                        let uv = UVmm(p.0 + normal * (sign * factor * allowance));
                        if geometry.domain.locate(uv, 0.) == Location::Outside {
                            assert_eq!(
                                geometry.contains_trim_uv(uv, 0.),
                                held,
                                "{uv:?} allowance {allowance}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_face_takes_its_edges_measured_distances_from_it_not_their_tolerances() {
        let (part, bottom) = cube_with_a_loose_face(SHIFT);
        let owns = Owns::new([part.view(), part.view()]).expect("the tolerances are found");
        for (f, face) in part.faces() {
            let measured = owns.face(0, f).tolerance;
            let without = owns.face_without_measurements(0, f).tolerance;
            let shares_an_edge = face.edges_uncached().iter().any(|e| {
                part.edge_record(*e)
                    .is_ok_and(|edge| edge.tolerance() == SHIFT)
            });
            let expected_without = if shares_an_edge {
                SHIFT
            } else {
                face.tolerance()
            };
            assert_eq!(without, expected_without, "{f:?}");
            // The bottom face is `SHIFT` off its edges; its neighbours lie on them.
            let expected = if f == bottom { SHIFT } else { face.tolerance() };
            assert!(
                (measured - expected).abs() <= ROUNDING,
                "{f:?}: {measured}, expected {expected}"
            );
        }
    }

    #[test]
    fn a_pocket_shallower_than_a_faces_loose_edges_is_cut_where_they_lie_on_it() {
        // The side face x = 1 shares an edge, raised to `SHIFT`, with the loose bottom face, but
        // the edge lies on it; a pocket half that deep is cut into it.
        const DEPTH: f64 = 5e-5;
        /// How far an integrated volume may be from its closed form.
        const VOLUME: f64 = 1e-9;
        let (part, _) = cube_with_a_loose_face(SHIFT);
        let mut tool = crate::primitives::cuboid(1., 0.5, 0.5)
            .expect("the box is made")
            .0;

        tool.edit(|op| op.move_by(&Isometry3::translation(1. - DEPTH, 0.25, 0.25)))
            .expect("a rigid motion");
        let (mut cut, _) = part.fork().expect("independent cut");
        crate::boolean::boolean(&mut cut, &tool, crate::BooleanOp::Cut).expect("the pocket is cut");
        assert_eq!(cut.validate(), Vec::new());
        assert_eq!(cut.faces().count(), 11, "the pocket's five faces are added");
        let volume = |part: &Part| {
            part.mass_properties()
                .expect("every face has a domain")
                .volume
        };
        let pocket = 0.5 * 0.5 * DEPTH;
        assert!((volume(&part) - pocket - volume(&cut)).abs() <= VOLUME);
    }

    #[test]
    fn a_face_further_from_its_edges_than_their_tolerances_takes_no_more_than_those() {
        let (part, bottom) = cube_with_a_loose_face(0.);
        let owns = Owns::new([part.view(), part.view()]).expect("the tolerances are found");
        let face = owns.face(0, bottom);
        assert_eq!(face, owns.face_without_measurements(0, bottom));
        assert!(face.tolerance < SHIFT, "{face:?}");
    }

    /// A sheet of one face with a maximum tolerance of 10, on a cylinder of radius 1 about the z
    /// axis, bounded by a unit square with one edge on the axis, where no pcurve can be fitted, so
    /// that the face has no domain. Returns the part and the face.
    fn square_across_a_cylinder_axis() -> (Part, FaceKey) {
        use std::sync::Arc;

        use golf_core::geometry::Curve;
        use golf_core::geometry::Line;
        use golf_core::geometry::Umm;
        use golf_core::part::BASE_TOLERANCE;
        use golf_spaces::Point3;
        use golf_spaces::Vector3;
        let mut operation =
            golf_core::part::Operation::construction().expect("a part stream is available");
        let mut batch = operation.batch().expect("the operation is editable");
        let corners = [Point3::ZERO, Point3::X, Point3::new(1., 0., 1.), Point3::Z];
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
                    .add_free_curve(Arc::new(Curve::Line(line)))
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
            .collect::<Vec<_>>();
        let (cylinder, placement) =
            golf_core::geometry::Cylinder::about(Point3::ZERO, Vector3::Z, Vector3::X, 1.)
                .expect("a cylinder");
        let surface = batch
            .add_surface(Arc::new(golf_core::geometry::Surface::Cylinder(cylinder)))
            .expect("a cylinder surface");
        let face = batch
            .add_face(surface, placement, true, vec![coedges], BASE_TOLERANCE)
            .expect("the loop closes");
        batch
            .set_face_tolerance(face, 10., true)
            .expect("the tolerance is valid");
        let shell = batch.add_shell(vec![face]).expect("sheet shell");
        batch.add_sheet(shell, None).expect("sheet");
        let result = batch.materialize().expect("the square has valid structure");
        let face = result.face(face).expect("the face was installed");
        (operation.commit().expect("the square accepts").0, face)
    }

    #[test]
    fn a_maximum_face_with_no_width_caps_its_edges_by_its_shortest_edge() {
        /// The length of the square's edges, all of which are its shortest.
        const SHORTEST: f64 = 1.;
        let (part, face) = square_across_a_cylinder_axis();
        assert_eq!(
            part.face(face)
                .expect("the part has the face")
                .domain()
                .err(),
            Some(golf_core::geometry::DomainError::Fit(
                golf_core::geometry::FitError::Ambiguous
            ))
        );
        let (edge, record) = part.edges().next().expect("the square has edges");
        assert_eq!(
            part.edge_faces(edge)
                .expect("the part has the edge")
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            [face]
        );
        assert!(!record.tolerance_is_maximum());
        let owns = Owns::new([part.view(), part.view()]).expect("the tolerances are found");
        assert_eq!(owns.edge(0, edge).most, SIZE_SHARE * SHORTEST);
    }
}
