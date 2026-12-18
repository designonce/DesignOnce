/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Pcurve repair in the STEP import contract.

use golf_core::geometry::Surface;
use golf_core::mesh::EdgePlans;
use golf_core::mesh::MeshError;
use golf_core::mesh::MeshScope;
use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::mesh::mesh_face;
pub use golf_step_io::write;
#[path = "../src/trim_repair_fixture.rs"]
mod fixture;
use fixture::crossing_torus_solid;
use fixture::export_part;

#[test]
fn a_crossing_torus_trim_is_repaired_without_opening_the_solid() {
    let (text, source) = crossing_torus_solid(0.02, true);
    let read =
        golf_step_io::read(text.as_bytes(), &Default::default()).expect("constructed STEP reads");
    assert_eq!(read.report.faces_skipped, 0);
    let (_, part) = read.assembly.parts().next().expect("one constructed part");
    assert_eq!(part.faces().count(), 5);
    assert_eq!(part.bodies().count(), 1);
    assert!(part.validate().is_empty());
    assert!(part.validate_closure().is_empty());
    let face = part
        .faces()
        .find(|(_, f)| matches!(&*f.surface, Surface::Torus(_)))
        .map(|(key, _)| key)
        .expect("torus face");
    let domain = part
        .face(face)
        .expect("torus face exists")
        .domain()
        .expect("torus has a domain");
    let domain = &domain
        .parametric()
        .expect("torus domain is parametric")
        .domain;
    let owner = part.owners().next().expect("solid owner");
    for factor in [1., 0.5, 0.25] {
        let tolerance = Tolerance::new(golf_core::mesh::size(part) * 1e-3 * factor, 0.5);
        let scope =
            MeshScope::of_owner_faces(part, owner, &[face], UvSource::Pcurve).expect("face scope");
        let plans = EdgePlans::plan_all(part, scope.members(), &tolerance)
            .expect("edge plans")
            .plans;
        let mesh = mesh_face(
            &scope,
            face,
            &plans,
            golf_core::part::BASE_TOLERANCE,
            &tolerance,
        );
        assert!(mesh.is_ok(), "the repaired torus face must mesh");
        let body =
            golf_core::mesh::mesh(part, owner, &tolerance, UvSource::Pcurve).expect("body mesh");
        assert!(body.whole().is_ok(), "{body:?}");
    }
    assert!(!domain.loops_cross());
    assert_eq!(
        read.warnings,
        vec![golf_step_io::ReadWarning {
            id: Some(golf_step::Id(source as u64)),
            problem: golf_step_io::Problem::RepairedFaceTrims,
        }]
    );
    assert_eq!(read.report.tolerances_raised, 0);
    assert_eq!(read.report.largest_gap, 0.);
    assert_eq!(read.report.tolerances_raised_to_faces, 1);
    let notes = part
        .face_notes()
        .map(|(_, note)| (note.text.as_str(), note.faces.clone()))
        .collect::<Vec<_>>();
    assert_eq!(notes, vec![("torus inspection", vec![face])]);
    let exported = export_part(part.clone());
    let again =
        golf_step_io::read(exported.as_bytes(), &Default::default()).expect("export reads again");
    assert_eq!(
        again
            .warnings
            .iter()
            .map(|w| &w.problem)
            .collect::<Vec<_>>(),
        vec![&golf_step_io::Problem::RepairedFaceTrims]
    );
    let (_, again) = again.assembly.parts().next().expect("reimported part");
    assert_eq!(again.faces().count(), part.faces().count());
    assert_eq!(again.edges().count(), part.edges().count());
    for (key, _) in again.faces() {
        let domain = again
            .face(key)
            .expect("reimported face")
            .domain()
            .expect("reimported domain");
        assert!(domain.parametric().is_some_and(|p| !p.domain.loops_cross()));
    }
    let owner = again.owners().next().expect("reimported owner");
    let tolerance = Tolerance::new(golf_core::mesh::size(again) * 1e-3, 0.5);
    let mesh = golf_core::mesh::mesh(again, owner, &tolerance, UvSource::Pcurve)
        .expect("reimported body mesh");
    assert!(mesh.whole().is_ok());
}

#[test]
fn a_face_without_crossing_keeps_its_fitted_trims() {
    let (text, _) = crossing_torus_solid(0.02, false);
    let read =
        golf_step_io::read(text.as_bytes(), &Default::default()).expect("constructed STEP reads");
    assert!(read.warnings.is_empty());
    let (_, part) = read.assembly.parts().next().expect("one constructed part");
    let face = part
        .faces()
        .find(|(_, f)| matches!(&*f.surface, Surface::Torus(_)))
        .map(|(key, _)| key)
        .expect("torus face");
    let query = part.face(face).expect("torus face exists");
    assert!(
        query
            .record()
            .loops()
            .iter()
            .flatten()
            .all(|c| c.pcurve.is_none())
    );
    let domain = query.domain().expect("torus domain");
    assert!(
        !domain
            .parametric()
            .expect("parametric face")
            .domain
            .loops_cross()
    );
    let owner = part.owners().next().expect("solid owner");
    let tolerance = Tolerance::new(golf_core::mesh::size(part) * 1e-3, 0.5);
    let scope =
        MeshScope::of_owner_faces(part, owner, &[face], UvSource::Pcurve).expect("face scope");
    let plans = EdgePlans::plan_all(part, scope.members(), &tolerance)
        .expect("edge plans")
        .plans;
    assert!(
        mesh_face(
            &scope,
            face,
            &plans,
            golf_core::part::BASE_TOLERANCE,
            &tolerance
        )
        .is_ok()
    );
}

#[test]
fn a_crossing_that_exceeds_its_frozen_face_gap_keeps_its_mesh_issue() {
    let (text, _) = crossing_torus_solid(0.0001, true);
    let read =
        golf_step_io::read(text.as_bytes(), &Default::default()).expect("constructed STEP reads");
    assert!(read.warnings.is_empty(), "no repair may be reported");
    let (_, part) = read.assembly.parts().next().expect("one constructed part");
    let face = part
        .faces()
        .find(|(_, f)| matches!(&*f.surface, Surface::Torus(_)))
        .map(|(key, _)| key)
        .expect("torus face");
    let query = part.face(face).expect("torus face exists");
    assert!(
        query
            .record()
            .loops()
            .iter()
            .flatten()
            .all(|c| c.pcurve.is_none())
    );
    assert!(
        query
            .domain()
            .expect("torus domain")
            .parametric()
            .expect("parametric face")
            .domain
            .loops_cross()
    );
    let owner = part.owners().next().expect("solid owner");
    let tolerance = Tolerance::new(golf_core::mesh::size(part) * 1e-3, 0.5);
    let scope =
        MeshScope::of_owner_faces(part, owner, &[face], UvSource::Pcurve).expect("face scope");
    let plans = EdgePlans::plan_all(part, scope.members(), &tolerance)
        .expect("edge plans")
        .plans;
    assert!(matches!(
        mesh_face(
            &scope,
            face,
            &plans,
            golf_core::part::BASE_TOLERANCE,
            &tolerance
        ),
        Err(MeshError::SelfIntersectingBoundary { .. })
    ));
}
