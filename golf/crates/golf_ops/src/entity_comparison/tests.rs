/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::Part;
use golf_core::part::PlacedPart;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Tolerance;
use golf_spaces::Vector3;

use super::CompareOptions;
use super::ComparePose;
use super::ComparisonIssueCode;
use super::EntityComparison;
use super::PoseEvidence;
use super::compare_entities;
use super::pose_issues;
use crate::MatchStatus;
use crate::MatchWork;
use crate::boolean::Coincidence;

/// A 10 mm plate with `n` by `n` holes of radius 2 at a pitch of 10 mm.
fn perforated(n: usize) -> Part {
    let size = 10. * n as f64;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(0., 0.),
        Point2::new(size, 0.),
        Point2::new(size, size),
        Point2::new(0., size),
    ]);
    for i in 0..n {
        for j in 0..n {
            sketch.circle(Point2::new(5. + 10. * i as f64, 5. + 10. * j as f64), 2.);
        }
    }
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .into_iter()
        .max_by_key(|r| r.holes.len())
        .expect("the plate region");
    crate::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("the plate extrudes")
        .0
}

#[test]
fn a_plate_with_repeated_holes_pairs_only_faces_whose_boxes_meet() {
    let n = 4;
    let before = perforated(n);
    let after = perforated(n);
    let placed = [
        PlacedPart::in_frame(&before, Rigid::IDENTITY).expect("a placed part"),
        PlacedPart::in_frame(&after, Rigid::IDENTITY).expect("a placed part"),
    ];
    let candidates = Coincidence::new([placed[0].view(), placed[1].view()], 1e-6)
        .expect("the parts read")
        .face_pairs()
        .len();
    // Each hole wall meets itself, the top and the bottom; the top and the bottom each meet
    // themselves, every wall and the four sides; each side meets itself, the top, the bottom and
    // its two neighbours. No two walls' boxes meet.
    let walls = n * n;
    assert_eq!(candidates, 3 * walls + 2 * (1 + walls + 4) + 4 * 5);
    let found = compare_entities(
        &before,
        &after,
        CompareOptions {
            pose: ComparePose::Given(Rigid::IDENTITY),
            tolerance: Tolerance::Default,
        },
    )
    .expect("the plates compare");
    assert_eq!(found.faces.len(), before.faces().count());
    assert_eq!(found.uncertain, Vec::new());
    let motion = Isometry3::from_parts(
        Vector3::new(100., 50., 25.),
        Rotation3::from_rotation_z(0.4),
    );
    let mut moved = after.fork().expect("a fork").0;
    moved
        .edit(|op| op.move_by(&motion))
        .expect("a rigid movement");
    let fitted = compare_entities(
        &before,
        &moved,
        CompareOptions {
            pose: ComparePose::Fit,
            tolerance: Tolerance::Default,
        },
    )
    .expect("the plates fit");
    assert_eq!(fitted.faces.len(), before.faces().count());
    assert_eq!(fitted.uncertain, Vec::new());
}

#[test]
fn a_search_limit_adds_one_issue() {
    let mut comparison = EntityComparison {
        after_to_before: Rigid::IDENTITY,
        pose: PoseEvidence::Fitted {
            status: MatchStatus::Supported,
            underconstrained: false,
            tied: false,
            residual: Some(0.),
            work: MatchWork {
                pairs_limited: true,
                ..MatchWork::default()
            },
        },
        tolerance: 1e-6,
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
        uncertain: Vec::new(),
        unsearched: Vec::new(),
        issues: Vec::new(),
    };
    pose_issues(&mut comparison);
    assert_eq!(
        comparison.issues.iter().map(|i| i.code).collect::<Vec<_>>(),
        vec![ComparisonIssueCode::SearchLimit]
    );
}

#[test]
fn direct_support_agrees_with_geometry_and_reused_cuts_preserve_trim_results() {
    use super::faces;
    use super::records;
    let distance = 1e-6;
    for (part, _) in [
        crate::cuboid(4., 5., 6.),
        crate::cylinder(2., 5.),
        crate::sphere(3.),
        crate::torus(4., 1.),
        crate::cone(2., 1., 4.),
    ]
    .map(|p| p.expect("primitive"))
    {
        let a = PlacedPart::in_frame(&part, Rigid::IDENTITY).expect("first");
        let b = PlacedPart::in_frame(&part, Rigid::IDENTITY).expect("second");
        let views = [a.view(), b.view()];
        let geometry = Coincidence::new(views, distance).expect("geometry");
        let mut reused = faces::Boundaries::new(&geometry);
        for (fa, fb) in geometry.face_pairs() {
            let keys = [fa, fb];
            if fa == fb {
                let direct = records::support(
                    views[0].face_record(fa).expect("first"),
                    views[1].face_record(fb).expect("second"),
                    distance,
                );
                let inside = [
                    faces::interior_point(views[0], fa),
                    faces::interior_point(views[1], fb),
                ];
                assert_eq!(direct, Some(true));
                assert_eq!(
                    direct,
                    geometry.same_surface(fa, fb, inside).expect("coincidence")
                );
                assert_eq!(
                    faces::overlap(views, keys, &mut reused, distance),
                    faces::Overlap::Shared
                );
            }
            let fresh = faces::touches_inside(
                views,
                keys,
                &mut faces::Boundaries::new(&geometry),
                distance,
            );
            assert_eq!(
                faces::touches_inside(views, keys, &mut reused, distance),
                fresh
            );
            assert_eq!(
                faces::touches_inside(views, keys, &mut reused, distance),
                fresh
            );
        }
    }
}
