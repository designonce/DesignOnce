/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The result cleaned: faces either side of an edge on one surface with one sense merged, then
//! edges meeting at a vertex only they use joined where they run along one curve or one line.

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::geometry::edge_graph::EdgeGraph;
use golf_core::part::ChangeMap;
use golf_core::part::Coedge;
use golf_core::part::Edge;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::Reason;
use golf_core::part::VertexKey;
use golf_spaces::Vector3;
use itertools::Itertools;

use super::sections::geometry;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::curves::Uncertainty;
use crate::curves::pcurve_over;

/// Two edges and the one edge they join into: from `a`'s other end to `b`'s, along `curve` over
/// `range`.
struct Join {
    a: EdgeKey,
    b: EdgeKey,
    /// Where `a` ends and `b` starts.
    joint: VertexKey,
    curve: Arc<SpaceCurve>,
    range: (Umm, Umm),
}

/// Takes each edge that a face uses on both sides out of that face, where the edge or the face is
/// new, or a loop of the face goes along the edge and straight back: the face without it covers the
/// same points, and a face's domain cannot close a loop across a single line through a periodic
/// face.
pub(crate) fn remove_slits(
    operation: &mut Operation,
    origins: &mut super::EdgeOrigins,
) -> Result<(), OpError> {
    operation.step(|operation| {
        loop {
            let record = operation.report()?;
            let part = operation.part()?;
            let Some((f, e)) = slit(part, &record.made) else {
                break;
            };
            let rest = part
                .face(f)?
                .loops()
                .iter()
                .flatten()
                .filter(|c| c.edge_key() != e)
                .map(Coedge::without_handle)
                .collect::<Vec<_>>();
            if rest.is_empty() {
                // The shells that hold the face hold the rest of their faces.
                let shells = part
                    .shells()
                    .filter(|(_, shell)| shell.face_keys().any(|face| face == f))
                    .map(|(key, shell)| {
                        (
                            key,
                            shell
                                .face_keys()
                                .filter(|&face| face != f)
                                .collect::<Vec<_>>(),
                        )
                    })
                    .collect::<Vec<_>>();
                let mut batch = operation.batch()?;
                for (key, faces) in shells {
                    let faces = faces
                        .into_iter()
                        .map(|face| batch.face(face))
                        .collect::<Result<Vec<_>, _>>()?;
                    let shell = batch.shell(key)?;
                    batch.set_shell_faces(shell, faces)?;
                }
                let face = batch.face(f)?;
                batch.remove_face(face)?;
                origins.remap(batch.materialize()?.changes(), [])?;
                continue;
            }
            let loops = chained(part, rest)?;
            let mut batch = operation.batch()?;
            let loops = loops
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|c| batch.coedge(&c).map_err(OpError::from))
                        .collect::<Result<Vec<_>, OpError>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            let face = batch.face(f)?;
            batch.set_face_loops(face, loops)?;
            origins.remap(batch.materialize()?.changes(), [])?;
        }
        origins.remap(operation.remove_unused()?.changes(), [])?;
        Ok(())
    })
}

/// Merges faces and joins edges as the module says, leaving the vertices of `kept`.
pub(crate) fn clean(
    operation: &mut Operation,
    tolerance: f64,
    origins: &mut super::EdgeOrigins,
    scope: Scope,
    kept: &HashSet<VertexKey>,
) -> Result<(), OpError> {
    operation.step(|operation| {
        let mut apart = HashSet::new();
        let mut merged = HashSet::new();
        loop {
            let touched = scope.entities(operation)?;
            let Some(Merge {
                mut a,
                mut b,
                moved,
            }) = mergeable(
                operation.part()?,
                &touched,
                &origins.2,
                tolerance,
                &mut apart,
            )?
            else {
                break;
            };
            if let Some(same_sense) = moved {
                let changes = onto(operation, a, b, same_sense, tolerance)?;
                origins.remap(&changes, [])?;
                merged = merged
                    .into_iter()
                    .map(|face| changes.face(face))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .flatten()
                    .collect();
                a = changes
                    .face(a)?
                    .ok_or(golf_core::part::OperationError::Removed)?;
                b = changes
                    .face(b)?
                    .ok_or(golf_core::part::OperationError::Removed)?;
            }
            let result = operation.merge_faces(a, b)?;
            origins.remap(&result.changes, [])?;
            merged = merged
                .into_iter()
                .map(|face| result.changes.face(face))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect();
            merged.insert(result.face);
        }
        join_edges(operation, tolerance, origins, scope, merged, kept)
    })
}

/// Joins edges meeting at a vertex only they use where they run along one curve or one line, and
/// one of them is in `scope` or a face of theirs is in `merged`. Leaves the vertices of `kept`.
pub(crate) fn join_edges(
    operation: &mut Operation,
    tolerance: f64,
    origins: &mut super::EdgeOrigins,
    scope: Scope,
    mut merged: HashSet<FaceKey>,
    kept: &HashSet<VertexKey>,
) -> Result<(), OpError> {
    operation.step(|operation| {
        loop {
            let touched = scope.entities(operation)?;
            let part = operation.part()?;
            let Some(Join {
                a,
                b,
                joint,
                curve,
                range,
            }) = joinable(part, &touched, &merged, kept, tolerance)
            else {
                break;
            };
            let mut fits = 0f64;
            let (ra, rb) = (part.edge_record(a)?, part.edge_record(b)?);
            let same_curve = curve.borrowed().same_curve(&ra.curve_local());
            let edge_uncertainty = ra.tolerance().max(rb.tolerance());
            let along = [ra.ends()[1] == joint, rb.ends()[0] == joint];
            // Keyed by `(face, a_reversed)` so seam edges with two opposite uses keep each use's
            // own pcurve rather than dropping both.
            let mut pcurves = Vec::<(FaceKey, bool, Option<Arc<Pcurve>>)>::new();
            for &f in part.edge_faces(a)? {
                let face = part.face(f)?;
                let uses_of_a = face
                    .loops()
                    .iter()
                    .flatten()
                    .filter(|c| c.edge_key() == a)
                    .collect::<Vec<_>>();
                let allowed = tolerance.max(edge_uncertainty).max(face.tolerance());
                let uncertainty = Uncertainty {
                    curve: edge_uncertainty,
                    surface: face.tolerance(),
                };
                if uses_of_a.len() == 1 {
                    let c_a = uses_of_a[0];
                    let pcurve = if same_curve {
                        match &c_a.pcurve {
                            None => None,
                            Some(p)
                                if reusable_pcurve(
                                    face.surface_local(),
                                    curve.borrowed(),
                                    p,
                                    range,
                                    allowed,
                                ) =>
                            {
                                Some(p.clone())
                            }
                            Some(_) => {
                                let (fitted, error) = pcurve_over(
                                    face.surface_local(),
                                    &curve,
                                    range,
                                    tolerance,
                                    uncertainty,
                                )?;
                                fits = fits.max(error);
                                Some(Arc::new(fitted))
                            }
                        }
                    } else {
                        let (fitted, error) = pcurve_over(
                            face.surface_local(),
                            &curve,
                            range,
                            tolerance,
                            uncertainty,
                        )?;
                        fits = fits.max(error);
                        Some(Arc::new(fitted))
                    };
                    pcurves.push((f, c_a.reversed, pcurve));
                } else {
                    for c_a in uses_of_a {
                        let pcurve = if same_curve {
                            c_a.pcurve
                                .as_ref()
                                .filter(|p| {
                                    reusable_pcurve(
                                        face.surface_local(),
                                        curve.borrowed(),
                                        p,
                                        range,
                                        allowed,
                                    )
                                })
                                .cloned()
                        } else {
                            None
                        };
                        pcurves.push((f, c_a.reversed, pcurve));
                    }
                }
            }
            let joined = operation.join_edges(a, b, joint, &curve, range, |f, c| {
                let new_reversed = c.reversed == along[usize::from(c.edge == b)];
                let a_reversed = new_reversed == along[0];
                pcurves
                    .iter()
                    .find(|(g, rev, _)| *g == f && *rev == a_reversed)
                    .and_then(|(_, _, p)| p.clone())
            })?;
            origins.remap(&joined.changes, [(a, joined.edge), (b, joined.edge)])?;
            merged = merged
                .into_iter()
                .map(|face| joined.changes.face(face))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect();
            let mut batch = operation.batch()?;
            let edge = batch.edge(joined.edge)?;
            batch.raise_edge_tolerance(edge, fits, Reason::Fit)?;
            let result = batch.materialize()?;
            origins.remap(result.changes(), [])?;
            merged = merged
                .into_iter()
                .map(|face| result.changes().face(face))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect();
        }
        Ok(())
    })
}

/// What the operation has made or changed so far, which cleaning keeps to.
/// Which faces and edges cleaning joins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Those beside what the operation has made or changed.
    Touched,
    /// Any of the part's.
    All,
}

impl Scope {
    fn entities(self, operation: &Operation) -> Result<HashSet<Entity>, OpError> {
        match self {
            Scope::Touched => touched(operation),
            Scope::All => Ok(crate::entities(operation.part()?).into_iter().collect()),
        }
    }
}

fn touched(operation: &Operation) -> Result<HashSet<Entity>, OpError> {
    Ok(operation.command_targets()?.collect())
}

fn slit(edit: &Part, made: &[Entity]) -> Option<(FaceKey, EdgeKey)> {
    edit.edges().find_map(|(e, _)| {
        edit.edge_faces(e)
            .ok()?
            .iter()
            .copied()
            .filter(|&f| {
                made.contains(&Entity::Edge(e))
                    || made.contains(&Entity::Face(f))
                    || turns_back_on(edit, f, e)
            })
            .find(|&f| {
                edit.face(f).is_ok_and(|face| {
                    face.loops()
                        .iter()
                        .flatten()
                        .filter(|c| c.edge_key() == e)
                        .count()
                        == 2
                })
            })
            .map(|f| (f, e))
    })
}

/// Whether a loop of the face goes along the edge and straight back along it, as the two ends of a
/// run of edges the operation joined into one do.
fn turns_back_on(edit: &Part, f: FaceKey, e: EdgeKey) -> bool {
    edit.face(f).is_ok_and(|face| {
        face.loops().iter().any(|l| {
            l.iter().enumerate().any(|(i, c)| {
                let next = &l[(i + 1) % l.len()];
                c.edge_key() == e && next.edge_key() == e && c.reversed != next.reversed
            })
        })
    })
}

/// Coedges joined into loops, each followed by the first unused one starting where it ends.
fn chained(edit: &Part, coedges: Vec<Coedge>) -> Result<Vec<Vec<Coedge>>, OpError> {
    let ends = coedges
        .iter()
        .enumerate()
        .map(|(k, c)| {
            let [a, b] = edit.edge_record(c.edge)?.ends();
            Ok((k, if c.reversed { [b, a] } else { [a, b] }))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let loops = EdgeGraph::new(ends).loops().ok_or(OpError::Invalid(
        "a face whose loops do not join without an edge it uses on both sides",
    ))?;
    Ok(loops
        .into_iter()
        .map(|l| l.into_iter().map(|k| coedges[k].clone()).collect())
        .collect())
}

/// Two faces to merge, `b` into `a`.
struct Merge {
    a: FaceKey,
    b: FaceKey,
    /// `b`'s sense on `a`'s surface, where `b` is on a surface of its own, one with `a`'s.
    moved: Option<bool>,
}

/// Two faces either side of an edge not in `kept`, on one surface with one sense, one of them made
/// or changed, with one colour. Pairs on surfaces of their own found not to be one are kept in
/// `apart`.
fn mergeable(
    edit: &Part,
    touched: &HashSet<Entity>,
    kept: &HashSet<EdgeKey>,
    tolerance: f64,
    apart: &mut HashSet<(FaceKey, FaceKey)>,
) -> Result<Option<Merge>, OpError> {
    edit.edges()
        .find_map(|(e, _)| mergeable_at(edit, e, touched, kept, tolerance, apart).transpose())
        .transpose()
}

/// [`mergeable`] for the faces either side of `e`.
fn mergeable_at(
    edit: &Part,
    e: EdgeKey,
    touched: &HashSet<Entity>,
    kept: &HashSet<EdgeKey>,
    tolerance: f64,
    apart: &mut HashSet<(FaceKey, FaceKey)>,
) -> Result<Option<Merge>, OpError> {
    if kept.contains(&e) {
        return Ok(None);
    }
    let Some([a, b]) = edit
        .edge_faces(e)
        .ok()
        .and_then(|f| f.iter().copied().collect_array())
    else {
        return Ok(None);
    };
    if a == b
        || (!touched.contains(&Entity::Face(a)) && !touched.contains(&Entity::Face(b)))
        || edit.face_colour(a) != edit.face_colour(b)
        || apart.contains(&(a, b))
    {
        return Ok(None);
    }
    let (Ok(ra), Ok(rb)) = (edit.face(a), edit.face(b)) else {
        return Ok(None);
    };
    if ra.surface_local().same_geometry(&rb.surface_local()) {
        return Ok((ra.same_sense() == rb.same_sense()).then_some(Merge { a, b, moved: None }));
    }
    let moved = sense_on(edit, a, b, tolerance)?.filter(|&s| s == ra.same_sense());
    if moved.is_none() {
        apart.insert((a, b));
    }
    Ok(moved.map(|s| Merge {
        a,
        b,
        moved: Some(s),
    }))
}

/// `b`'s sense on `a`'s surface, where the two surfaces are one within the faces' tolerances,
/// neither of which is a maximum, and `b` uses no edge twice, as a seam.
fn sense_on(edit: &Part, a: FaceKey, b: FaceKey, tolerance: f64) -> Result<Option<bool>, OpError> {
    let (Ok(ra), Ok(rb)) = (edit.face(a), edit.face(b)) else {
        return Ok(None);
    };
    let mut uses = rb
        .loops()
        .iter()
        .flatten()
        .map(|c| c.edge_key())
        .collect::<Vec<_>>();
    uses.sort();
    let seam = uses.windows(2).any(|w| w[0] == w[1]);
    if seam || ra.tolerance_is_maximum() || rb.tolerance_is_maximum() {
        return Ok(None);
    }
    let (Some(ga), Some(gb)) = (geometry(edit.view(), a), geometry(edit.view(), b)) else {
        return Ok(None);
    };
    let tolerance = tolerance.max(ra.tolerance()).max(rb.tolerance());
    if !golf_core::intersect::on_one_surface(ga, gb.clone(), tolerance)? {
        return Ok(None);
    }
    let Some(p) = gb
        .domain
        .interior_point()
        .map(|uv| gb.surface.isometry * gb.surface.geometry.point(uv))
    else {
        return Ok(None);
    };
    let (Ok(na), Ok(nb)) = (
        ra.surface_local().normal_at(p),
        rb.surface_local().normal_at(p),
    ) else {
        return Ok(None);
    };
    Ok(Some(rb.same_sense() == (na.dot(nb) > 0.)))
}

/// Puts face `b` on `a`'s surface with sense `same_sense`, its pcurves and marks fitted again on it,
/// and raises each edge's and mark's tolerance to the fit's error.
fn onto(
    operation: &mut Operation,
    a: FaceKey,
    b: FaceKey,
    same_sense: bool,
    tolerance: f64,
) -> Result<ChangeMap, OpError> {
    let edit = operation.part()?;
    let surface = edit.face(a)?.owned_surface_local();
    let face = edit.face(b)?;
    let mut fits = Vec::new();
    let loops = face
        .loops()
        .iter()
        .map(|l| {
            l.iter()
                .map(|c| {
                    let edge = edit.edge_record(c.edge_key())?;
                    let uncertainty = Uncertainty {
                        curve: edge.tolerance(),
                        surface: face.tolerance(),
                    };
                    let (pcurve, error) = pcurve_over(
                        &surface,
                        edge.curve_local(),
                        edge.range(),
                        tolerance,
                        uncertainty,
                    )?;
                    fits.push((c.edge_key(), error));
                    Ok(Coedge::new(c.edge_key(), c.reversed).with_pcurve(Some(Arc::new(pcurve))))
                })
                .collect::<Result<Vec<_>, OpError>>()
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    // `b`'s marks, fitted onto `a`'s surface in its parameters.
    let marks = edit
        .face_marks(b)
        .map(|(key, mark)| {
            let curve = mark.curve_on(face.owned_surface_local())?;
            let uncertainty = Uncertainty {
                curve: mark.tolerance,
                surface: face.tolerance(),
            };
            let (pcurve, error) =
                pcurve_over(&surface, &curve, mark.range(), tolerance, uncertainty)?;
            let mut moved = mark.with_pcurve(pcurve, mark.range())?;
            moved.tolerance = moved.tolerance.max(error);
            Ok(golf_core::part::MarkInput::Continues(key, moved))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let placement = surface.isometry;
    let new_support = edit.face(a)?.surface_key();
    let mut batch = operation.batch()?;
    let face = batch.face(b)?;
    let surface = batch.surface(new_support)?;
    batch.set_face_surface(face, surface, placement, same_sense)?;
    if !marks.is_empty() {
        batch.set_face_marks(face, marks)?;
    }
    let loops = loops
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|c| batch.coedge(&c).map_err(OpError::from))
                .collect::<Result<Vec<_>, OpError>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    batch.set_face_loops(face, loops)?;
    for (key, error) in fits {
        let edge = batch.edge(key)?;
        batch.raise_edge_tolerance(edge, error, Reason::Fit)?;
    }
    Ok(batch.materialize()?.changes().clone())
}

/// Two edges meeting at a vertex only they use, bounding the same faces, one of the edges made or
/// changed or one of the faces in `merged`, and the curve and range of the one edge they make: the
/// curve they share where their ranges meet there, or a line where both are lines along one line.
/// The first edge's other end is where the range starts.
fn joinable(
    edit: &Part,
    touched: &HashSet<Entity>,
    merged: &HashSet<FaceKey>,
    kept: &HashSet<VertexKey>,
    tolerance: f64,
) -> Option<Join> {
    // Each vertex's edges, in key order, an edge round on itself counted once.
    let mut at: BTreeMap<VertexKey, Vec<EdgeKey>> = BTreeMap::new();
    for (e, rec) in edit.edges() {
        let [p, q] = rec.ends();
        at.entry(p).or_default().push(e);
        if q != p {
            at.entry(q).or_default().push(e);
        }
    }
    at.into_iter().find_map(|(v, at)| {
        if kept.contains(&v) {
            return None;
        }
        let &[a, b] = at.as_slice() else {
            return None;
        };
        let mut fa = edit.edge_faces(a).ok()?.iter().copied().collect::<Vec<_>>();
        let mut fb = edit.edge_faces(b).ok()?.iter().copied().collect::<Vec<_>>();
        fa.sort();
        fb.sort();
        if fa != fb {
            return None;
        }
        let changed = [a, b].iter().any(|&e| touched.contains(&Entity::Edge(e)))
            || fa.iter().any(|f| merged.contains(f));
        if !changed || at_a_pole(edit, v, &fa, tolerance) {
            return None;
        }
        joined(edit, v, a, b, tolerance).or_else(|| joined(edit, v, b, a, tolerance))
    })
}

/// Whether vertex `v` is within `tolerance` of a point where the surface of one of `faces`
/// collapses, as at a pole or an apex. No one pcurve runs on through such a point, so edges meeting
/// there are not joined.
fn at_a_pole(edit: &Part, v: VertexKey, faces: &[FaceKey], tolerance: f64) -> bool {
    let Ok(vertex) = edit.vertex(v) else {
        return false;
    };
    let p = vertex.point_local();
    faces.iter().any(|&f| {
        edit.face(f).is_ok_and(|face| {
            let surface = face.surface_local();
            surface
                .geometry
                .singular_points(tolerance)
                .into_iter()
                .any(|q| (surface.isometry * q - p).length() <= tolerance)
        })
    })
}

/// `a` then `b` as one edge, where `a` ends at `v` and `b` starts there on the same curve, or both
/// are lines along one line.
fn joined(edit: &Part, v: VertexKey, a: EdgeKey, b: EdgeKey, tolerance: f64) -> Option<Join> {
    let (ra, rb) = (edit.edge_record(a).ok()?, edit.edge_record(b).ok()?);
    let near = Tolerances::same_parameter(ra.curve_local().span());
    let closed = ra.ends()[0] == ra.ends()[1] || rb.ends()[0] == rb.ends()[1];
    if closed {
        return None;
    }
    // On a closed curve the ranges may meet a whole number of periods apart, as where one ends at
    // the curve's end and the other starts at its start.
    let gap = ra.range().1.0 - rb.range().0.0;
    let periods = ra
        .curve_local()
        .period()
        .map_or(0., |p| (gap / p).round() * p);
    if ra.curve_local().same_curve(&rb.curve_local())
        && ra.ends()[1] == v
        && rb.ends()[0] == v
        && (gap - periods).abs() <= near
    {
        let range = (ra.range().0, Umm(rb.range().1.0 + periods));
        if golf_core::geometry::check_parameter_range(
            ra.curve_local().span(),
            ra.curve_local().period(),
            range,
        )
        .is_err()
        {
            return None;
        }
        // A non-free OnSurface curve cannot be refitted on a multi-use seam (or past its span)
        // without preserving reusable pcurves on every face; decline the join before editing.
        let within = range.0.0 >= -near && range.1.0 <= ra.curve_local().span() + near;
        let has_seam = edit.edge_faces(a).is_ok_and(|faces| {
            faces.iter().any(|&f| {
                edit.face(f).is_ok_and(|face| {
                    face.loops()
                        .iter()
                        .flatten()
                        .filter(|c| c.edge_key() == a)
                        .count()
                        > 1
                })
            })
        });
        let edge_uncertainty = ra.tolerance().max(rb.tolerance());
        if ra.curve_local().as_free().is_none()
            && (!within || has_seam)
            && !pcurves_reusable(edit, a, range, tolerance.max(edge_uncertainty))
        {
            return None;
        }
        return Some(Join {
            a,
            b,
            joint: v,
            curve: ra.owned_curve_local(),
            range,
        });
    }
    if let Some(join) = along_one_circle(edit, v, a, b, tolerance) {
        return Some(join);
    }
    let line = |c: golf_core::geometry::SpaceCurveRef<'_>| {
        c.as_free()
            .is_some_and(|(c, _)| matches!(c.as_ref(), Curve::Line(_)))
    };
    if !line(ra.curve_local()) || !line(rb.curve_local()) {
        return None;
    }
    let far = |ends: [VertexKey; 2]| if ends[0] == v { ends[1] } else { ends[0] };
    let p = edit.vertex(far(ra.ends())).ok()?.point_local();
    let q = edit.vertex(far(rb.ends())).ok()?.point_local();
    let m = edit.vertex(v).ok()?.point_local();
    let (along, off) = ((q - p).length(), (q - p).cross(m - p).length());
    if off > tolerance * along {
        return None;
    }
    // The joint between the far ends, or the two lines would double back over each other.
    let fraction = (m - p).dot(q - p) / (q - p).length_squared();
    if !(fraction > 0. && fraction < 1.) {
        return None;
    }
    let (line, isometry) = Line::between(&p, &q).ok()?;
    let span = Curve::<Vector3>::Line(line).span();
    let curve = Arc::new(SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).ok()?,
    ));
    // Each edge's ends move to the joined line's ends and to the joint's place along it.
    let middle = curve.point(Umm(fraction * span));
    let moved = [(ra, p), (rb, q)].into_iter().all(|(rec, end)| {
        let gap = [rec.range().0, rec.range().1]
            .into_iter()
            .zip(rec.ends())
            .map(|(t, vertex)| {
                (rec.curve_local().point(t) - if vertex == v { middle } else { end }).length()
            })
            .fold(0f64, f64::max);
        gap <= tolerance.max(rec.tolerance())
    });
    if !moved {
        return None;
    }
    Some(Join {
        a,
        b,
        joint: v,
        curve,
        range: (Umm(0.), Umm(span)),
    })
}

/// `a` then `b` as one arc, where `a` runs to `v` and `b` from it, both arcs of one circle on
/// curves of their own, together no more than the whole circle.
fn along_one_circle(
    edit: &Part,
    v: VertexKey,
    a: EdgeKey,
    b: EdgeKey,
    tolerance: f64,
) -> Option<Join> {
    let (ra, rb) = (edit.edge_record(a).ok()?, edit.edge_record(b).ok()?);
    let circle = |c: golf_core::geometry::SpaceCurveRef<'_>| {
        let (c, isometry) = c.as_free()?;
        match c.as_ref() {
            Curve::Circle(circle) => Some((*circle, isometry)),
            _ => None,
        }
    };
    let ((ca, isometry), _) = (circle(ra.curve_local())?, circle(rb.curve_local())?);
    let length = |rec: &Edge| rec.range().1.0 - rec.range().0.0;
    let (la, lb) = (length(ra), length(rb));
    let total = la + lb;
    if total > ca.period() + Tolerances::same_parameter(ca.period()) {
        return None;
    }
    // `a`'s far end, and the way along `a` from it towards `v`.
    let (start, towards) = match ra.ends()[1] == v {
        true => (ra.range().0, ra.curve_local().tangent(ra.range().0)),
        false => (ra.range().1, -ra.curve_local().tangent(ra.range().1)),
    };
    let centre = isometry * Vector3::ZERO;
    let (joined, placement) =
        Circle::from_centre(&centre, &ra.curve_local().point(start), &towards, total).ok()?;
    let curve = Arc::new(SpaceCurve::free(
        Curve::Circle(joined),
        golf_spaces::Rigid::new(placement).ok()?,
    ));
    // Each edge's ends and middle are where the joined arc has them.
    let along = |rec: &Edge, from: f64, forwards: bool| {
        let (s, e) = (rec.range().0.0, rec.range().1.0);
        let l = e - s;
        [0., 0.5, 1.].into_iter().all(|k| {
            let own = rec.curve_local().point(Umm(match forwards {
                true => s + k * l,
                false => e - k * l,
            }));
            let gap = (own - curve.point(Umm(from + k * l))).length();
            gap <= tolerance.max(rec.tolerance())
        })
    };
    let fits = along(ra, 0., ra.ends()[1] == v) && along(rb, la, rb.ends()[0] == v);
    fits.then(|| Join {
        a,
        b,
        joint: v,
        curve,
        range: (Umm(0.), Umm(total)),
    })
}

/// Intervals checked when verifying a periodic pcurve extended past its stored domain.
const VERIFY_INTERVALS: usize = 32;

fn pcurves_reusable(edit: &Part, a: EdgeKey, range: (Umm, Umm), tolerance: f64) -> bool {
    let Ok(ra) = edit.edge_record(a) else {
        return false;
    };
    edit.edge_faces(a).is_ok_and(|faces| {
        faces.iter().all(|&f| {
            edit.face(f).is_ok_and(|face| {
                let allowed = tolerance.max(face.tolerance());
                face.loops()
                    .iter()
                    .flatten()
                    .filter(|c| c.edge_key() == a)
                    .all(|c| {
                        c.pcurve.as_ref().is_some_and(|p| {
                            reusable_pcurve(
                                face.surface_local(),
                                ra.curve_local(),
                                p,
                                range,
                                allowed,
                            )
                        })
                    })
            })
        })
    })
}

/// Whether `pcurve` on `surface` can be reused on `curve` over `range` within `allowed`,
/// without extrapolating an unverified local fit past its stored span.
fn reusable_pcurve<'a, 's>(
    surface: golf_core::geometry::PlacedOwnerRef<'s, golf_core::geometry::Surface>,
    curve: golf_core::geometry::SpaceCurveRef<'a>,
    pcurve: &Pcurve,
    range: (Umm, Umm),
    allowed: f64,
) -> bool {
    if let golf_core::geometry::SpaceCurveRef::OnSurface {
        surface: own,
        pcurve: own_pcurve,
        ..
    } = curve
        && own.same_geometry(&surface)
        && pcurve == own_pcurve
    {
        return true;
    }
    if !pcurve.defined_over(range) {
        return false;
    }
    if pcurve.within_domain(range) {
        return true;
    }
    let (lo, hi) = (range.0.0, range.1.0);
    (0..=VERIFY_INTERVALS).all(|k| {
        let u = Umm(lo + (hi - lo) * k as f64 / VERIFY_INTERVALS as f64);
        let raised = surface.isometry * surface.geometry.point(pcurve.point(u));
        let off = (raised - curve.point(u)).length();
        off.is_finite() && off <= allowed
    })
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Polyline;
    use golf_core::part::Part;
    use golf_spaces::Isometry2;
    use golf_spaces::Point3;
    use golf_spaces::Vector2;

    use super::*;

    #[test]
    fn a_pcurve_reaches_past_its_span_only_where_its_formula_holds_there() {
        let plane = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        );
        let line_curve = SpaceCurve::free(
            Curve::Line(Line::new(3.).expect("length 3")),
            golf_spaces::Rigid::IDENTITY,
        );
        let short = Pcurve::new(
            Curve::Line(Line::new(1.).expect("a length of 1 is valid")),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(!reusable_pcurve(
            plane.borrowed(),
            line_curve.borrowed(),
            &short,
            (Umm(0.), Umm(3.)),
            1e-7
        ));
        // A periodic circle arc fitted over [0, 1] is verified over [0, 3]: passes when the
        // 3D curve matches, fails when the 3D curve diverges past [0, 1].
        let circle = SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("radius 1")),
            golf_spaces::Rigid::IDENTITY,
        );
        let pc = Pcurve::new(
            Curve::Circle(Circle::new(1., 1.).expect("arc of length 1")),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(reusable_pcurve(
            plane.borrowed(),
            circle.borrowed(),
            &pc,
            (Umm(0.), Umm(3.)),
            1e-7
        ));
        assert!(!reusable_pcurve(
            plane.borrowed(),
            line_curve.borrowed(),
            &pc,
            (Umm(0.), Umm(3.)),
            1e-7
        ));
        let bent = Pcurve::new(
            Curve::Polyline(
                Polyline::new(vec![Vector2::ZERO, Vector2::X, Vector2::new(1., 1.)])
                    .expect("the corners are apart"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(!reusable_pcurve(
            plane.borrowed(),
            line_curve.borrowed(),
            &bent,
            (Umm(0.), Umm(3.)),
            1e-7
        ));
        // On an OnSurface curve's own surface, a distinct short coedge pcurve is NOT reused
        // blindly past its stored span.
        let full_on_plane = Pcurve::new(
            Curve::Line(Line::new(3.).expect("length 3")),
            golf_spaces::Rigid::IDENTITY,
        );
        let own_placed = Arc::new(golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        ));
        let supported =
            SpaceCurve::on_surface(own_placed.clone(), full_on_plane.clone()).expect("supported");
        assert!(reusable_pcurve(
            own_placed.borrowed(),
            supported.borrowed(),
            &full_on_plane,
            (Umm(0.), Umm(3.)),
            1e-7
        ));
        assert!(!reusable_pcurve(
            own_placed.borrowed(),
            supported.borrowed(),
            &short,
            (Umm(0.), Umm(3.)),
            1e-7
        ));
    }

    #[test]
    fn lines_that_double_back_are_not_joined_into_the_shorter_chord() {
        const TOLERANCE: f64 = 1e-4;
        let points = [Point3::ZERO, Point3::X * 2., Point3::X];
        let mut operation =
            Operation::new(Part::new().expect("new stream")).expect("idle new stream");
        let mut edit = operation.batch().expect("construction batch");
        let vertices = points.map(|p| {
            edit.add_vertex(p, TOLERANCE)
                .expect("the tolerance is valid")
        });
        let mut edges = Vec::new();
        for i in 0..2 {
            let (line, placement) =
                Line::between(&points[i], &points[i + 1]).expect("the ends are apart");
            let curve = Arc::new(SpaceCurve::free(
                Curve::Line(line),
                golf_spaces::Rigid::new(placement).expect("finite placement"),
            ));
            let range = (Umm(0.), Umm(curve.span()));
            let edge = edit
                .add_placed_edge(&curve, range, [vertices[i], vertices[i + 1]], TOLERANCE)
                .expect("the ends exist");
            edges.push(edge);
            // Cleaning joins only edges the operation changed.
            edit.raise_edge_tolerance(edge, TOLERANCE * 2., Reason::Fit)
                .expect("the tolerance is finite");
        }
        let shell = edit
            .add_shell_contents(golf_core::part::ShellContents::Wire(edges))
            .expect("test wire");
        edit.add_wireframe(shell, None).expect("wireframe");
        edit.materialize().expect("complete wire");
        clean(
            &mut operation,
            TOLERANCE,
            &mut crate::boolean::EdgeOrigins::default(),
            Scope::Touched,
            &HashSet::new(),
        )
        .expect("cleaning leaves the two edges");
        let part = operation.commit().expect("accept wire").0;
        assert_eq!(part.edges().count(), 2);
        assert_eq!(part.vertices().count(), 3);
    }

    #[test]
    fn joining_trims_with_local_pcurves_and_reversed_loop_order_refits_without_tolerance_raise() {
        const TOLERANCE: f64 = 1e-6;
        for reversed in [false, true] {
            let mut operation =
                Operation::new(Part::new().expect("new stream")).expect("idle new stream");
            let mut edit = operation.batch().expect("construction batch");
            let v0 = edit
                .add_vertex(Point3::new(0., 0., 0.), TOLERANCE)
                .expect("v0");
            let v1 = edit
                .add_vertex(Point3::new(1., 0., 0.), TOLERANCE)
                .expect("v1");
            let v2 = edit
                .add_vertex(Point3::new(2., 0., 0.), TOLERANCE)
                .expect("v2");
            let v3 = edit
                .add_vertex(Point3::new(2., 1., 0.), TOLERANCE)
                .expect("v3");
            let v4 = edit
                .add_vertex(Point3::new(0., 1., 0.), TOLERANCE)
                .expect("v4");

            // Shared bottom curve [0, 2] split into `a` ([0, 1]) and `b` ([1, 2]) with local
            // pcurves whose domains do not cover the other half (and `b` has a shifted origin).
            let bottom = Arc::new(SpaceCurve::free(
                Curve::Line(Line::new(2.).expect("length 2")),
                golf_spaces::Rigid::IDENTITY,
            ));
            let ea = edit
                .add_placed_edge(&bottom, (Umm(0.), Umm(1.)), [v0, v1], TOLERANCE)
                .expect("ea");
            let eb = edit
                .add_placed_edge(&bottom, (Umm(1.), Umm(2.)), [v1, v2], TOLERANCE)
                .expect("eb");
            let mut side = |p: Point3, q: Point3, a_v, b_v| {
                let (line, placed) = Line::between(&p, &q).expect("distinct");
                let curve = Arc::new(SpaceCurve::free(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(placed).expect("rigid"),
                ));
                let range = (Umm(0.), Umm(curve.span()));
                edit.add_placed_edge(&curve, range, [a_v, b_v], TOLERANCE)
                    .expect("side")
            };
            let er = side(Point3::new(2., 0., 0.), Point3::new(2., 1., 0.), v2, v3);
            let et = side(Point3::new(2., 1., 0.), Point3::new(0., 1., 0.), v3, v4);
            let el = side(Point3::new(0., 1., 0.), Point3::new(0., 0., 0.), v4, v0);

            let pa = Arc::new(Pcurve::new(
                Curve::Line(Line::new(1.).expect("length 1")),
                golf_spaces::Rigid::IDENTITY,
            ));
            let pb = Arc::new(
                Pcurve::at_origin(
                    Curve::Line(Line::new(1.).expect("length 1")),
                    golf_spaces::Rigid::new(Isometry2::translation(1., 0.)).expect("rigid"),
                    1.,
                )
                .expect("shifted pcurve"),
            );

            let plane = edit
                .add_surface(Arc::new(golf_core::geometry::Surface::Plane(
                    golf_core::geometry::Plane,
                )))
                .expect("plane");
            // When `reversed == true`, `eb` precedes `ea` in the loop.
            let coedges = match reversed {
                false => vec![
                    Coedge::new(ea, false).with_pcurve(Some(pa)),
                    Coedge::new(eb, false).with_pcurve(Some(pb)),
                    Coedge::new(er, false),
                    Coedge::new(et, false),
                    Coedge::new(el, false),
                ],
                true => vec![
                    Coedge::new(eb, true).with_pcurve(Some(pb)),
                    Coedge::new(ea, true).with_pcurve(Some(pa)),
                    Coedge::new(el, true),
                    Coedge::new(et, true),
                    Coedge::new(er, true),
                ],
            };
            let face = edit
                .add_face(
                    plane,
                    golf_spaces::Rigid::IDENTITY,
                    !reversed,
                    vec![coedges],
                    TOLERANCE,
                )
                .expect("face");
            let shell = edit.add_shell(vec![face]).expect("shell");
            edit.add_body(shell, vec![], None).expect("body");
            edit.materialize().expect("materialize");

            clean(
                &mut operation,
                TOLERANCE,
                &mut crate::boolean::EdgeOrigins::default(),
                Scope::All,
                &HashSet::new(),
            )
            .expect("clean joins ea and eb");
            let part = operation.commit().expect("commit").0;
            assert_eq!(part.edges().count(), 4, "reversed={reversed}");
            let (_, joined_face) = part.faces().next().expect("face");
            assert!(
                golf_core::geometry::FacePrepared::of(joined_face)
                    .domain()
                    .is_ok()
            );
            for c in joined_face.loops().iter().flatten() {
                assert!(
                    c.edge.tolerance() <= TOLERANCE,
                    "reversed={reversed}: unexpected tolerance raise {}",
                    c.edge.tolerance()
                );
                if let Some(p) = &c.pcurve {
                    assert!(p.defined_over(c.edge.range()));
                    const POINT_ROUNDING: f64 = 1e-11;
                    for k in 0..=4 {
                        let (lo, hi) = (c.edge.range().0.0, c.edge.range().1.0);
                        let u = Umm(lo + (hi - lo) * k as f64 / 4.);
                        let raised = joined_face.surface_local().isometry
                            * joined_face.surface_local().geometry.point(p.point(u));
                        assert!(
                            (raised - c.edge.curve_local().point(u)).length() <= POINT_ROUNDING
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn foreign_supported_seam_with_short_local_pcurves_declines_join_and_keeps_domain() {
        const TOLERANCE: f64 = 1e-6;
        // Two equal-radius cylinders (distinct shapes so `as_free()` is `None` and the curve is
        // foreign on the face's cylinder): seam edges `a` ([0, 1]) and `b` ([1, 2]) have short
        // local pcurves covering only [0, 1] and [1, 2]. Joining them would drop the seam pcurves,
        // so `clean` declines the join and keeps the face's domain valid.
        let mut operation =
            Operation::new(Part::new().expect("new stream")).expect("idle new stream");
        let mut edit = operation.batch().expect("batch");
        let cyl_face_shape = Arc::new(golf_core::geometry::Surface::Cylinder(
            golf_core::geometry::Cylinder::new(2.).expect("r=2"),
        ));
        let cyl_support = Arc::new(golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Cylinder(
                golf_core::geometry::Cylinder::new(2.).expect("r=2"),
            ),
            golf_spaces::Rigid::IDENTITY,
        ));
        let seam_angle = std::f64::consts::FRAC_PI_4;
        let seam_pcurve = Pcurve::new(
            Curve::Line(Line::new(2.).expect("len 2")),
            golf_spaces::Rigid::new(Isometry2::new(Vector2::new(0., 0.), seam_angle))
                .expect("rigid"),
        );
        let seam_curve =
            Arc::new(SpaceCurve::on_surface(cyl_support, seam_pcurve).expect("depth 1"));
        assert!(seam_curve.borrowed().as_free().is_none());
        let p0 = seam_curve.point(Umm(0.));
        let p1 = seam_curve.point(Umm(1.));
        let p2 = seam_curve.point(Umm(2.));
        let v0 = edit.add_vertex(p0, TOLERANCE).expect("v0");
        let v1 = edit.add_vertex(p1, TOLERANCE).expect("v1");
        let v2 = edit.add_vertex(p2, TOLERANCE).expect("v2");
        let ea = edit
            .add_placed_edge(&seam_curve, (Umm(0.), Umm(1.)), [v0, v1], TOLERANCE)
            .expect("ea");
        let eb = edit
            .add_placed_edge(&seam_curve, (Umm(1.), Umm(2.)), [v1, v2], TOLERANCE)
            .expect("eb");
        let ring = |z: f64, at: Point3, v| {
            let circle = Circle::full(2.).expect("r=2");
            let span = circle.span();
            let angle = golf_spaces::real::atan2(at.y, at.x);
            let placed = golf_spaces::Rigid::new(golf_spaces::Isometry3::from_parts(
                Vector3::new(0., 0., z),
                golf_spaces::real::rotation3(Vector3::Z, angle),
            ))
            .expect("rigid");
            let curve = Arc::new(SpaceCurve::free(Curve::Circle(circle), placed));
            (curve, span, v)
        };
        let (c_bot, s_bot, _) = ring(p0.z, p0, v0);
        let (c_top, s_top, _) = ring(p2.z, p2, v2);
        let e_bot = edit
            .add_placed_edge(&c_bot, (Umm(0.), Umm(s_bot)), [v0, v0], TOLERANCE)
            .expect("e_bot");
        let e_top = edit
            .add_placed_edge(&c_top, (Umm(0.), Umm(s_top)), [v2, v2], TOLERANCE)
            .expect("e_top");
        let period = 2. * std::f64::consts::TAU;
        let short_a0 = Arc::new(Pcurve::new(
            Curve::Line(Line::new(1.).expect("len 1")),
            golf_spaces::Rigid::new(Isometry2::new(Vector2::new(0., 0.), seam_angle))
                .expect("rigid"),
        ));
        let short_a1 = Arc::new(
            short_a0
                .translated(Vector2::new(period, 0.))
                .expect("finite shift"),
        );
        let short_b0 = Arc::new(
            Pcurve::at_origin(
                Curve::Line(Line::new(1.).expect("len 1")),
                golf_spaces::Rigid::new(Isometry2::new(short_a0.point(Umm(1.)).0, seam_angle))
                    .expect("rigid"),
                1.,
            )
            .expect("shifted b0"),
        );
        let short_b1 = Arc::new(
            short_b0
                .translated(Vector2::new(period, 0.))
                .expect("finite shift"),
        );
        let cyl_surf = edit.add_surface(cyl_face_shape).expect("cyl surf");
        let face = edit
            .add_face(
                cyl_surf,
                golf_spaces::Rigid::IDENTITY,
                true,
                vec![vec![
                    Coedge::new(e_bot, false),
                    Coedge::new(ea, false).with_pcurve(Some(short_a1)),
                    Coedge::new(eb, false).with_pcurve(Some(short_b1)),
                    Coedge::new(e_top, true),
                    Coedge::new(eb, true).with_pcurve(Some(short_b0)),
                    Coedge::new(ea, true).with_pcurve(Some(short_a0)),
                ]],
                TOLERANCE,
            )
            .expect("face");
        let shell = edit.add_shell(vec![face]).expect("shell");
        edit.add_body(shell, vec![], None).expect("body");
        edit.materialize().expect("materialize");

        clean(
            &mut operation,
            TOLERANCE,
            &mut crate::boolean::EdgeOrigins::default(),
            Scope::All,
            &HashSet::new(),
        )
        .expect("clean declines unrecoverable foreign seam join");
        let part = operation.commit().expect("commit").0;
        assert_eq!(part.edges().count(), 4);
        let (_, f) = part.faces().next().expect("face");
        assert!(golf_core::geometry::FacePrepared::of(f).domain().is_ok());
    }
}
