/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Single-batch application of a planned `remove_faces` edit and edge-range extension helper.

use std::collections::BTreeMap;
use std::sync::Arc;

use golf_core::geometry::StoredCurve;
use golf_core::geometry::SurfaceKey;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Coedge;
use golf_core::part::Edge;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::MarkInput;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::Vertex;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use golf_spaces::Vector2;

use super::closure::PlanVertex;
use super::crossing::ExtendedCurveGeometry;
use super::crossing::PlanEdgeRef;
use super::crossing::PlannedBody;
use super::crossing::PlannedLoopCoedge;
use super::crossing::compute_extended_curve;
use crate::OpError;
use crate::curves::Uncertainty;
use crate::curves::pcurve_over;

/// Puts `edge_key` onto a longer range `new_range` (in `edge_key`'s original curve parameters)
/// with endpoints `new_ends`.
///
/// Always calls `set_edge_curve` with a curve record covering the new increasing range and never
/// modifies a curve record shared with another edge.
pub(super) fn put_edge_on_range(
    part: &Part,
    batch: &mut Batch<'_>,
    edge_key: EdgeKey,
    new_range: (f64, f64),
    new_ends: [BatchRef<Vertex>; 2],
) -> Result<ExtendedCurveGeometry, OpError> {
    let geom = compute_extended_curve(part, edge_key, new_range)?;
    apply_edge_geometry(part, batch, edge_key, &geom, new_ends)?;
    Ok(geom)
}

fn apply_edge_geometry(
    part: &Part,
    batch: &mut Batch<'_>,
    edge_key: EdgeKey,
    geom: &ExtendedCurveGeometry,
    new_ends: [BatchRef<Vertex>; 2],
) -> Result<(), OpError> {
    let edge_rec = part.edge_record(edge_key)?;
    let edge_ref = batch.edge(edge_key)?;
    let curve_ref = match geom.reuse_stored_curve {
        true => batch.curve(edge_rec.curve_key())?,
        false => batch.add_free_curve(Arc::new(geom.curve.clone()))?,
    };
    batch.set_edge_curve(edge_ref, curve_ref, geom.isometry, geom.range)?;
    batch.set_edge_ends(edge_ref, new_ends)?;
    Ok(())
}

/// Applies `planned` to `operation` in one batch, then removes unused records.
pub(super) fn apply(
    operation: &mut Operation,
    planned: &PlannedBody,
    tolerance: f64,
) -> Result<(), OpError> {
    operation.step(|operation| {
        crate::stage(operation, |batch, part| {
            let shells: Vec<(golf_core::part::ShellKey, Vec<FaceKey>)> = part
                .shells()
                .map(|(s, rec)| (s, rec.face_keys().collect::<Vec<_>>()))
                .filter(|(_, members)| members.iter().any(|f| planned.removed_faces.contains(f)))
                .collect();

            // Precompute shifted/merged face marks.
            let mut face_marks_updates: Vec<(FaceKey, Vec<MarkInput>)> = Vec::new();
            for (&rep, pf) in &planned.planned_faces {
                let mut combined: Vec<MarkInput> = Vec::new();
                let mut any_change = false;
                for (mk, mark) in part.face_marks(rep) {
                    if pf.surface.replaced && pf.surface.shift != [0., 0.] {
                        let shifted = mark
                            .pcurve()
                            .translated(Vector2::new(pf.surface.shift[0], pf.surface.shift[1]))?;
                        let moved = mark.with_pcurve(shifted, mark.range())?;
                        combined.push(MarkInput::Continues(mk, moved));
                        any_change = true;
                    } else {
                        combined.push(MarkInput::Continues(mk, mark.clone()));
                    }
                }
                for &member in &pf.removed_members {
                    let member_face = part.face(member)?;
                    let member_surf = member_face.owned_surface_local();
                    for (mk, mark) in part.face_marks(member) {
                        let curve = mark.curve_on(member_surf.clone())?;
                        let uncertainty = Uncertainty {
                            curve: mark.tolerance,
                            surface: member_face.tolerance(),
                        };
                        let (pc, error) = pcurve_over(
                            &pf.surface.surface,
                            &curve,
                            mark.range(),
                            tolerance,
                            uncertainty,
                        )?;
                        let mut moved = mark.with_pcurve(pc, mark.range())?;
                        moved.tolerance = moved.tolerance.max(error);
                        combined.push(MarkInput::Continues(mk, moved));
                        any_change = true;
                    }
                }
                if any_change {
                    face_marks_updates.push((rep, combined));
                }
            }

            let mut replaced_by_face: BTreeMap<FaceKey, (SurfaceKey, Rigid<Isometry3>, [f64; 2])> =
                BTreeMap::new();
            for (&rep, pf) in &planned.planned_faces {
                if pf.surface.replaced {
                    let face = part.face(rep)?;
                    replaced_by_face.insert(
                        rep,
                        (
                            face.surface_key(),
                            face.surface_local().isometry,
                            pf.surface.shift,
                        ),
                    );
                }
            }

            // 1. Add new vertices in deterministic order.
            let mut new_vertex_refs: Vec<BatchRef<Vertex>> =
                Vec::with_capacity(planned.new_vertices.len());
            for &(pt, tol) in &planned.new_vertices {
                new_vertex_refs.push(batch.add_vertex(pt, tol)?);
            }
            let resolve_vertex =
                |batch: &mut Batch<'_>, v: PlanVertex| -> Result<BatchRef<Vertex>, OpError> {
                    match v {
                        PlanVertex::Existing(vk) => Ok(batch.vertex(vk)?),
                        PlanVertex::New(idx) => Ok(new_vertex_refs[idx]),
                    }
                };

            // 2. Replace extended surfaces and rebind only `OnSurface` edge curves whose own
            //    supporting surface record and placement belong to an adjacent replaced face.
            let mut new_surface_refs: BTreeMap<FaceKey, BatchRef<golf_core::geometry::Surface>> =
                BTreeMap::new();
            for (&rep, pf) in &planned.planned_faces {
                if pf.surface.replaced {
                    let sref = batch
                        .add_surface(Arc::new(pf.surface.surface.geometry.as_ref().clone()))?;
                    let fref = batch.face(rep)?;
                    batch.set_face_surface(
                        fref,
                        sref,
                        pf.surface.surface.isometry,
                        pf.surface.same_sense,
                    )?;
                    new_surface_refs.insert(rep, sref);
                }
            }
            let mut pcurve_refresh_faces: std::collections::BTreeSet<FaceKey> =
                std::collections::BTreeSet::new();
            if !replaced_by_face.is_empty() {
                let extra_faces: std::collections::BTreeSet<FaceKey> =
                    planned.extra_face_updates.iter().map(|u| u.face).collect();
                for (ek, rec) in part.edges() {
                    if planned.absorbed_edges.contains_key(&ek)
                        || planned.kept_edge_updates.contains_key(&ek)
                    {
                        continue;
                    }
                    let StoredCurve::OnSurface {
                        surface: support_surface,
                        pcurve,
                        ..
                    } = rec.curve_data()
                    else {
                        continue;
                    };
                    let support_sk = support_surface.key;
                    let beside = part.edge_faces(ek)?;
                    let matched = beside.iter().find_map(|f| {
                        let &(old_sk, old_iso, shift) = replaced_by_face.get(f)?;
                        (old_sk == support_sk && old_iso == rec.placement_local)
                            .then_some((*f, shift))
                    });
                    if let Some((rep, shift)) = matched
                        && let Some(&new_sref) = new_surface_refs.get(&rep)
                    {
                        let shifted = pcurve.translated(Vector2::new(shift[0], shift[1]))?;
                        let cref = batch.add_surface_curve(new_sref, Arc::new(shifted))?;
                        let eref = batch.edge(ek)?;
                        batch.set_edge_curve(eref, cref, rec.placement_local, rec.range())?;
                        // Changing `ek`'s stored curve pointer makes `golf_core` drop coedge
                        // pcurves on any other incident face that is not also updated in this
                        // batch. Re-emit those faces' loops with fresh `Arc`s so valid pcurves
                        // on unchanged non-analytic neighbours are preserved.
                        for &other in beside {
                            if other != rep
                                && !planned.removed_faces.contains(&other)
                                && !planned.planned_faces.contains_key(&other)
                                && !extra_faces.contains(&other)
                            {
                                pcurve_refresh_faces.insert(other);
                            }
                        }
                    }
                }
            }

            // 3. Extend / join / close kept edges using the edge-range helper.
            for (&keep, upd) in &planned.kept_edge_updates {
                let ends = [
                    resolve_vertex(batch, upd.new_ends[0])?,
                    resolve_vertex(batch, upd.new_ends[1])?,
                ];
                put_edge_on_range(part, batch, keep, upd.new_range_in_keep, ends)?;
            }

            // 4. Add brand-new edges in deterministic order.
            let mut new_edge_refs: Vec<BatchRef<Edge>> =
                Vec::with_capacity(planned.new_edges.len());
            for ne in &planned.new_edges {
                let cref = batch.add_free_curve(Arc::new(ne.built.curve.clone()))?;
                let ends = [
                    resolve_vertex(batch, ne.start)?,
                    resolve_vertex(batch, ne.end)?,
                ];
                let eref = batch.add_edge(
                    cref,
                    ne.built.isometry,
                    ne.built.range,
                    ends,
                    ne.built.tolerance,
                )?;
                new_edge_refs.push(eref);
            }

            let build_batch_loops =
                |batch: &mut Batch<'_>,
                 loops: &[Vec<PlannedLoopCoedge>]|
                 -> Result<Vec<Vec<Coedge<BatchRef<Edge>>>>, OpError> {
                    loops
                        .iter()
                        .map(|l| {
                            l.iter()
                                .map(|c| {
                                    let eref = match c.edge {
                                        PlanEdgeRef::Kept(ek) => batch.edge(ek)?,
                                        PlanEdgeRef::New(nid) => new_edge_refs[nid],
                                    };
                                    Ok(Coedge::new(eref, c.reversed)
                                        .with_pcurve(Some(Arc::new(c.pcurve.clone()))))
                                })
                                .collect::<Result<Vec<_>, OpError>>()
                        })
                        .collect()
                };

            // 5. Set face marks and face loops once per changed face.
            for (face_key, marks) in face_marks_updates {
                let fref = batch.face(face_key)?;
                batch.set_face_marks(fref, marks)?;
            }
            for (&rep, pf) in &planned.planned_faces {
                let fref = batch.face(rep)?;
                let loops = build_batch_loops(batch, &pf.loops)?;
                batch.set_face_loops(fref, loops)?;
            }
            for extra in &planned.extra_face_updates {
                let fref = batch.face(extra.face)?;
                let loops = build_batch_loops(batch, &extra.loops)?;
                batch.set_face_loops(fref, loops)?;
            }
            for fk in pcurve_refresh_faces {
                let face_rec = part.face_record(fk)?;
                let mut loops = Vec::with_capacity(face_rec.loops().len());
                for l in face_rec.loops() {
                    let mut row = Vec::with_capacity(l.len());
                    for c in l {
                        let eref = batch.edge(c.edge_key())?;
                        let fresh_pc = c.pcurve.as_ref().map(|pc| Arc::new((**pc).clone()));
                        row.push(Coedge::new(eref, c.reversed).with_pcurve(fresh_pc));
                    }
                    loops.push(row);
                }
                let fref = batch.face(fk)?;
                batch.set_face_loops(fref, loops)?;
            }

            // 6. Remove removed faces (and absorbed coincident members) from shells and the part.
            for (shell_key, members) in shells {
                let kept = members
                    .into_iter()
                    .filter(|f| !planned.removed_faces.contains(f))
                    .map(|f| batch.face(f))
                    .collect::<Result<Vec<_>, _>>()?;
                let sref = batch.shell(shell_key)?;
                batch.set_shell_faces(sref, kept)?;
            }
            for &f in &planned.removed_faces {
                let fref = batch.face(f)?;
                batch.remove_face(fref)?;
            }
            for &ae in planned.absorbed_edges.keys() {
                let eref = batch.edge(ae)?;
                batch.remove_edge(eref)?;
            }
            Ok(())
        })?;
        operation.remove_unused()?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;
    use core::f64::consts::TAU;
    use std::sync::Arc;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Umm;
    use golf_core::part::Part;
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Rigid;

    use super::*;

    const POS_ROUNDING: f64 = 1e-12;
    const TOL: f64 = 1e-6;

    #[test]
    fn edge_range_helper_extends_line_at_its_start() {
        let mut op = Operation::new(Part::new().expect("part creates")).expect("op opens");
        let (e_key, v_end) = {
            let mut batch = op.batch().expect("batch opens");
            let v0 = batch.add_vertex(Point3::new(0., 0., 0.), TOL).expect("v0");
            let v1 = batch.add_vertex(Point3::new(10., 0., 0.), TOL).expect("v1");
            let (line, iso) =
                Line::between(&Point3::new(0., 0., 0.), &Point3::new(10., 0., 0.)).expect("line");
            let c = batch
                .add_free_curve(Arc::new(Curve::Line(line)))
                .expect("curve");
            let e = batch
                .add_edge(
                    c,
                    Rigid::new(iso).expect("rigid"),
                    (Umm(0.), Umm(10.)),
                    [v0, v1],
                    TOL,
                )
                .expect("edge");
            let res = batch.materialize().expect("materialize");
            (res.edge(e).expect("ek"), res.vertex(v1).expect("v1k"))
        };

        let (_, res) = crate::stage(&mut op, |batch, snapshot| {
            let new_start = batch.add_vertex(Point3::new(-5., 0., 0.), TOL)?;
            let old_end = batch.vertex(v_end)?;
            put_edge_on_range(snapshot, batch, e_key, (-5., 10.), [new_start, old_end])?;
            Ok(())
        })
        .expect("line extends at start");

        let mapped_e = res
            .changes()
            .edge(e_key)
            .expect("change lookup")
            .expect("edge still exists");
        let part = op.part().expect("part reads");
        let rec = part.edge_record(mapped_e).expect("edge record");
        let (u0, u1) = rec.range();
        assert!((u0.0 - 0.).abs() <= POS_ROUNDING);
        assert!((u1.0 - 15.).abs() <= POS_ROUNDING);
        let p0 = rec.curve_local().point(u0);
        let p1 = rec.curve_local().point(u1);
        assert!((p0 - Point3::new(-5., 0., 0.)).length() <= POS_ROUNDING);
        assert!((p1 - Point3::new(10., 0., 0.)).length() <= POS_ROUNDING);
    }

    #[test]
    fn edge_range_helper_closes_circle_arc_to_whole_turn() {
        let mut op = Operation::new(Part::new().expect("part creates")).expect("op opens");
        let radius = 4.;
        let (e_key, v_start) = {
            let mut batch = op.batch().expect("batch opens");
            let v0 = batch
                .add_vertex(Point3::new(radius, 0., 0.), TOL)
                .expect("v0");
            let v1 = batch
                .add_vertex(Point3::new(0., radius, 0.), TOL)
                .expect("v1");
            let circ = Circle::new(radius, 0.5 * PI * radius).expect("circle");
            let c = batch
                .add_free_curve(Arc::new(Curve::Circle(circ)))
                .expect("curve");
            let e = batch
                .add_edge(
                    c,
                    Rigid::IDENTITY,
                    (Umm(0.), Umm(0.5 * PI * radius)),
                    [v0, v1],
                    TOL,
                )
                .expect("edge");
            let res = batch.materialize().expect("materialize");
            (res.edge(e).expect("ek"), res.vertex(v0).expect("v0k"))
        };

        let (_, res) = crate::stage(&mut op, |batch, snapshot| {
            let vref = batch.vertex(v_start)?;
            put_edge_on_range(snapshot, batch, e_key, (0., TAU * radius), [vref, vref])?;
            Ok(())
        })
        .expect("circle closes to whole turn");

        let mapped_e = res
            .changes()
            .edge(e_key)
            .expect("change lookup")
            .expect("edge still exists");
        let mapped_v = res
            .changes()
            .vertex(v_start)
            .expect("vertex lookup")
            .expect("vertex kept");
        let part = op.part().expect("part reads");
        let rec = part.edge_record(mapped_e).expect("edge record");
        assert_eq!(rec.ends(), [mapped_v, mapped_v]);
        let (u0, u1) = rec.range();
        assert!(((u1.0 - u0.0) - TAU * radius).abs() <= POS_ROUNDING);
    }

    #[test]
    fn edge_range_helper_joins_two_arcs_of_one_circle() {
        let mut op = Operation::new(Part::new().expect("part creates")).expect("op opens");
        let radius = 5.;
        let (e1, e2, v0, v2) = {
            let mut batch = op.batch().expect("batch opens");
            let v0 = batch
                .add_vertex(Point3::new(radius, 0., 0.), TOL)
                .expect("v0");
            let v1 = batch
                .add_vertex(Point3::new(0., radius, 0.), TOL)
                .expect("v1");
            let v2 = batch
                .add_vertex(Point3::new(-radius, 0., 0.), TOL)
                .expect("v2");
            let circ = Circle::full(radius).expect("circle");
            let c1 = batch
                .add_free_curve(Arc::new(Curve::Circle(circ)))
                .expect("c1");
            let c2 = batch
                .add_free_curve(Arc::new(Curve::Circle(circ)))
                .expect("c2");
            let e1 = batch
                .add_edge(
                    c1,
                    Rigid::IDENTITY,
                    (Umm(0.), Umm(0.5 * PI * radius)),
                    [v0, v1],
                    TOL,
                )
                .expect("e1");
            let e2 = batch
                .add_edge(
                    c2,
                    Rigid::IDENTITY,
                    (Umm(0.5 * PI * radius), Umm(PI * radius)),
                    [v1, v2],
                    TOL,
                )
                .expect("e2");
            let res = batch.materialize().expect("materialize");
            (
                res.edge(e1).expect("e1k"),
                res.edge(e2).expect("e2k"),
                res.vertex(v0).expect("v0k"),
                res.vertex(v2).expect("v2k"),
            )
        };

        let (_, res) = crate::stage(&mut op, |batch, snapshot| {
            let sref = batch.vertex(v0)?;
            let eref = batch.vertex(v2)?;
            put_edge_on_range(snapshot, batch, e1, (0., PI * radius), [sref, eref])?;
            let drop_ref = batch.edge(e2)?;
            batch.remove_edge(drop_ref)?;
            Ok(())
        })
        .expect("two circle arcs join");

        let mapped_e1 = res
            .changes()
            .edge(e1)
            .expect("e1 lookup")
            .expect("joined edge exists");
        assert_eq!(res.changes().edge(e2).expect("e2 lookup"), None);
        let mapped_v0 = res.changes().vertex(v0).expect("v0").expect("v0 kept");
        let mapped_v2 = res.changes().vertex(v2).expect("v2").expect("v2 kept");
        let part = op.part().expect("part reads");
        let rec = part.edge_record(mapped_e1).expect("joined edge record");
        assert_eq!(rec.ends(), [mapped_v0, mapped_v2]);
        let (u0, u1) = rec.range();
        assert!(((u1.0 - u0.0) - PI * radius).abs() <= POS_ROUNDING);
        assert_eq!(part.edges().count(), 1);
    }

    #[test]
    fn edge_range_helper_leaves_shared_curve_record_unchanged() {
        let mut op = Operation::new(Part::new().expect("part creates")).expect("op opens");
        let (e1, e2, v1_end, shared_curve_key) = {
            let mut batch = op.batch().expect("batch opens");
            let v0 = batch.add_vertex(Point3::new(0., 0., 0.), TOL).expect("v0");
            let v1 = batch.add_vertex(Point3::new(5., 0., 0.), TOL).expect("v1");
            let v2 = batch.add_vertex(Point3::new(0., 5., 0.), TOL).expect("v2");
            let v3 = batch.add_vertex(Point3::new(5., 5., 0.), TOL).expect("v3");
            let line = Line::new(5.).expect("line");
            let shared_c = batch
                .add_free_curve(Arc::new(Curve::Line(line)))
                .expect("curve");
            let e1 = batch
                .add_edge(shared_c, Rigid::IDENTITY, (Umm(0.), Umm(5.)), [v0, v1], TOL)
                .expect("e1");
            let e2 = batch
                .add_edge(
                    shared_c,
                    Rigid::new(Isometry3::from_translation(Point3::new(0., 5., 0.)))
                        .expect("rigid"),
                    (Umm(0.), Umm(5.)),
                    [v2, v3],
                    TOL,
                )
                .expect("e2");
            let res = batch.materialize().expect("materialize");
            (
                res.edge(e1).expect("e1k"),
                res.edge(e2).expect("e2k"),
                res.vertex(v1).expect("v1k"),
                res.curve(shared_c).expect("ck"),
            )
        };

        let (_, res) = crate::stage(&mut op, |batch, snapshot| {
            let new_start = batch.add_vertex(Point3::new(-3., 0., 0.), TOL)?;
            let old_end = batch.vertex(v1_end)?;
            put_edge_on_range(snapshot, batch, e1, (-3., 5.), [new_start, old_end])?;
            Ok(())
        })
        .expect("extending e1 succeeds");

        let mapped_e1 = res.changes().edge(e1).expect("e1").expect("e1 exists");
        let mapped_e2 = res.changes().edge(e2).expect("e2").expect("e2 exists");
        let mapped_shared = res
            .changes()
            .curve(shared_curve_key)
            .expect("curve")
            .expect("shared curve kept");
        let part = op.part().expect("part reads");
        let rec1 = part.edge_record(mapped_e1).expect("e1 record");
        let rec2 = part.edge_record(mapped_e2).expect("e2 record");
        assert_ne!(rec1.curve_key(), mapped_shared);
        assert_eq!(rec2.curve_key(), mapped_shared);
        assert_eq!(rec2.range(), (Umm(0.), Umm(5.)));
        assert!((rec1.range().1.0 - 8.).abs() <= POS_ROUNDING);
    }
}
