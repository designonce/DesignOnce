/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `smoke`: a plate with a filleted hole, and a pin through it.

use core::f64::consts::PI;

use golf_modelling_api::Axis;
use golf_modelling_api::CurveKind;
use golf_modelling_api::Filter;
use golf_modelling_api::Group;
use golf_modelling_api::Member;
use golf_modelling_api::Part;
use golf_modelling_api::Result;

use crate::check::check_part;
use crate::check::parts;

/// How near, relative to its closed form, an integrated volume must be.
const INTEGRATED: f64 = 1e-9;

fn plate() -> Result<Part> {
    let mut part = Part::cuboid(40., 30., 10., None)?;
    let top = part.faces().highest(&part, &Axis::Z)?[0]
        .plane(&part)?
        .location()
        .expect("finite placement");
    part.hole(&[top], 6., None)?;
    // The two circles where the hole meets the top and bottom faces.
    let rims = part
        .edges()
        .filter_by(&part, &Filter::Curve(CurveKind::Circle))?;
    part.fillet(&rims, 1.5)?;
    part.set_name("plate")?;
    Ok(part)
}

fn pin() -> Result<Part> {
    let mut part = Part::cylinder(4., 20., None)?;
    part.set_name("pin")?;
    Ok(part)
}

fn build() -> Result<Group> {
    Ok(Group {
        name: "smoke".to_owned(),
        members: vec![
            Member::Part(std::sync::Arc::new(plate()?.snapshot())),
            Member::Part(std::sync::Arc::new(pin()?.snapshot())),
        ],
    })
}

#[test]
fn smoke() {
    let model = build().expect("the model builds");
    let parts = parts(&model);
    let names = parts.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
    assert_eq!(names, ["smoke/plate", "smoke/pin"]);
    for (path, part) in &parts {
        check_part(path, part, 1);
    }
    // Each rim takes from the plate the square of side r at its corner less a quarter of the
    // ball, turned about the hole's axis: by Pappus, 2π times its first moment about the axis.
    let (big, r) = (6_f64, 1.5_f64);
    let moment = r * r * (big + r / 2.) - PI * r * r / 4. * (big + r - 4. * r / (3. * PI));
    let plate = 40. * 30. * 10. - PI * big * big * 10. - 2. * 2. * PI * moment;
    for ((path, part), expected) in parts.iter().zip([plate, PI * 16. * 20.]) {
        let volume = part.volume().expect("a volume");
        assert!(
            (volume - expected).abs() <= INTEGRATED * expected,
            "{path}: {volume} mm³, expected {expected}"
        );
    }
    let text = golf_modelling_api::export_group(&model).expect("a STEP file");
    let read = golf_modelling_api::import_step(text.as_bytes(), &Default::default())
        .expect("the file reads back");
    assert_eq!(read.parts.len(), 2);
}
