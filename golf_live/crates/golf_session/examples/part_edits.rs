/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::error::Error;

use golf::modelling_api::Axis;
use golf::modelling_api::CurveKind;
use golf::modelling_api::Filter;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf_session::Run;
use golf_session::ShowOptions;

fn main() -> Result<(), Box<dyn Error>> {
    let case = std::env::args().nth(1).ok_or("missing case")?;
    if matches!(case.as_str(), "distance-once" | "distance-twice") {
        let left = Part::cuboid(10., 10., 10., None)?;
        let right = Part::cuboid(10., 10., 10., Some(&Location::translation(15., 0., 0.)?))?;
        let first = left.distance_to(&right)?;
        assert_eq!(first.distance, 5.);
        if case == "distance-twice" {
            assert_eq!(left.distance_to(&right)?.distance, first.distance);
        }
        return Ok(());
    }
    let show = match case.as_str() {
        "script" => false,
        "script-show" => true,
        _ => return Err("unknown case".into()),
    };
    let mut run = Run::new();
    let mut part = Part::cuboid(40., 30., 10., None)?;
    for step in 0..20 {
        let top = part.faces().highest(&part, &Axis::Z)?;
        match step {
            0 => {
                part.shell(2., &top)?;
            }
            3 | 6 => {
                let x = if step == 3 { -6. } else { 6. };
                let tool = Part::cylinder(2., 20., Some(&Location::translation(x, 0., 0.)?))?;
                part.cut(&tool)?;
            }
            4 | 7 => {
                let rings = part
                    .edges()
                    .filter_by(&part, &Filter::Curve(CurveKind::Circle))?;
                let rings = rings.highest(&part, &Axis::X)?.lowest(&part, &Axis::Z)?;
                assert_eq!(rings.len(), 1);
                part.fillet(&rings, 0.25)?;
            }
            _ => part.move_by(&Location::translation(0., 0.125, 0.)?)?,
        };
        if show {
            run.show(&part, ShowOptions::default())?;
        }
    }
    assert_eq!(run.shown().len(), if show { 20 } else { 0 });
    println!("faces={} edges={}", part.faces().len(), part.edges().len());
    Ok(())
}
