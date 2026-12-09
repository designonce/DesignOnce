/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Units: parsing, conversion to SI and the errors that name what is wrong.
use std::f64::consts::PI;

use golf_simulation_system::Dim;
use golf_simulation_system::Unit;
use golf_simulation_system::UnitError;

fn parse(text: &str) -> Unit {
    Unit::parse(text).expect("the unit text is valid")
}

#[test]
fn compound_units_have_their_si_dimensions() {
    let force = Dim([1, 1, -2, 0, 0]);
    assert_eq!(parse("N·m/rad").dim, force * Dim::LENGTH);
    assert_eq!(parse("kg·m²").dim, Dim([2, 1, 0, 0, 0]));
    assert_eq!(parse("kg m^2").dim, Dim([2, 1, 0, 0, 0]));
    assert_eq!(parse("N·s/m").dim, Dim([0, 1, -1, 0, 0]));
    assert_eq!(parse("m^3/s").dim, Dim([3, 0, -1, 0, 0]));
    assert_eq!(parse("m/s²").dim, Dim([1, 0, -2, 0, 0]));
    assert_eq!(parse("m³/Pa").dim, Dim([4, -1, 2, 0, 0]));
    assert_eq!(parse("s^-1").dim, Dim([0, 0, -1, 0, 0]));
    assert_eq!(parse("V").dim * parse("A").dim, parse("W").dim);
    assert_eq!(parse("Ω").dim, parse("V/A").dim);
    assert_eq!(parse("F").dim, parse("A·s/V").dim);
    assert_eq!(parse("H").dim, parse("V·s/A").dim);
    assert_eq!(parse("N·m").dim * parse("rad/s").dim, parse("W").dim);
    assert_eq!(parse("").dim, Dim::NONE);
    assert_eq!(parse("1").dim, Dim::NONE);
}

#[test]
fn scaled_units_convert_to_si() {
    assert_eq!(parse("mm").to_si(250.), 0.25);
    assert_eq!(parse("rpm").scale, 2. * PI / 60.);
    // Hz is 1/s as in SI, so 1/f is the period; 60 rpm is 2π rad/s, which reads as 2π Hz.
    assert_eq!(parse("Hz").to_si(50.), 50.);
    assert_eq!(parse("Hz").dim, parse("1/s").dim);
    assert_eq!(parse("deg").scale, PI / 180.);
    assert_eq!(parse("rev").scale, 2. * PI);
    assert_eq!(parse("%").to_si(50.), 0.5);
    assert_eq!(parse("kN").to_si(2.), 2000.);
    assert_eq!(parse("bar").to_si(1.), 1e5);
    assert_eq!(parse("ms").to_si(4.), 0.004);
    assert_eq!(parse("µF").scale, 1e-6);
    assert_eq!(parse("g").scale, 1e-3);
    assert_eq!(parse("mm/s").from_si(1.), 1000.);
}

#[test]
fn affine_and_unknown_units_are_rejected() {
    assert_eq!(
        Unit::parse("degC"),
        Err(UnitError::Affine {
            unit: "degC".to_string()
        })
    );
    assert_eq!(
        Unit::parse("N·furlong"),
        Err(UnitError::UnknownSymbol {
            unit: "N·furlong".to_string(),
            symbol: "furlong".to_string()
        })
    );
    assert_eq!(
        Unit::parse("m^x"),
        Err(UnitError::BadPower {
            unit: "m^x".to_string(),
            power: "m^x".to_string()
        })
    );
    assert_eq!(
        Unit::parse("N/"),
        Err(UnitError::EmptyFactor {
            unit: "N/".to_string()
        })
    );
}
