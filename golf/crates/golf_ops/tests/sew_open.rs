/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! An open builder's sheet sewn to faces from regions over its ends is the capped solid.

use golf_core::part::Issue;
use golf_core::part::Part;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;

/// How near an integrated volume must be to its closed form, relative to it.
const VOLUME: f64 = 1e-9;

fn square(side: f64) -> Region {
    let h = side / 2.;
    let corners = [(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, y)| Point2::new(x, y));
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&corners);
    let mut found = regions(&wires(&sketch, 1e-9).expect("the curves join"));
    assert_eq!(found.len(), 1);
    found.remove(0)
}

fn volume(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

#[test]
fn an_open_extrusion_sewn_to_two_caps_is_the_capped_solid() {
    let (side, height) = (3., 5.);
    let region = square(side);
    let top = Isometry3::translation(0., 0., height);
    let (sides, _) = golf_ops::extrude_open((&region).into(), &Isometry3::IDENTITY, height)
        .expect("it extrudes");
    let (bottom_cap, _) =
        golf_ops::face_from_region(&region, &Isometry3::IDENTITY).expect("a face");
    let (top_cap, _) = golf_ops::face_from_region(&region, &top).expect("a face");
    let faces = [&sides, &bottom_cap, &top_cap]
        .into_iter()
        .flat_map(|part| part.faces().map(move |(face, _)| (part, face)))
        .collect::<Vec<_>>();
    assert_eq!(faces.len(), 6);
    let (sewn, _) =
        golf_ops::sew_solid(&faces, golf_core::part::BASE_TOLERANCE).expect("the faces close");
    assert_eq!(sewn.validate_solid(), Vec::<Issue>::new());
    assert_eq!((sewn.bodies().count(), sewn.sheets().count()), (1, 0));
    assert_eq!(
        (
            sewn.faces().count(),
            sewn.edges().count(),
            sewn.vertices().count()
        ),
        (6, 12, 8)
    );
    let (capped, _) =
        golf_ops::extrude(&region, &Isometry3::IDENTITY, height).expect("it extrudes");
    let expected = side * side * height;
    for v in [volume(&sewn), volume(&capped)] {
        assert!(
            (v - expected).abs() <= VOLUME * expected,
            "the volume is {v}, not {expected}"
        );
    }
}
