/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Representation contexts' units, as factors to millimetres and radians.

use core::f64::consts::PI;

use golf_step::Entity;
use golf_step::Id;
use golf_step::StepData;

/// A degree, in radians.
const DEGREE: f64 = PI / 180.;
/// How near a plane angle unit must be to a degree, relative to it, to be taken as one: a degree
/// written with as few as 9 digits is.
const DEGREE_SNAP: f64 = 1e-8;

/// Factors taking a representation's lengths to millimetres and its angles
/// to radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Units {
    pub length: f64,
    pub angle: f64,
}

impl Default for Units {
    fn default() -> Self {
        Self {
            length: 1.0,
            angle: 1.0,
        }
    }
}

/// The units of representation `representation`'s context, by default where
/// it doesn't say.
pub(crate) fn representation_units(data: &StepData, representation: Id) -> Units {
    context(data, representation).map_or_else(Units::default, |c| context_units(data, c))
}

/// The length uncertainty of representation `representation`'s context, in
/// millimetres, where it gives one.
pub(crate) fn representation_uncertainty(data: &StepData, representation: Id) -> Option<f64> {
    let context = context(data, representation)?;
    let measures = data
        .get(context)?
        .record("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT")?
        .references(0)
        .ok()?;
    measures
        .into_iter()
        .filter_map(|m| {
            // UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05), #unit, 'name', 'description').
            let measure = data.get(m)?;
            if !measure.is("UNCERTAINTY_MEASURE_WITH_UNIT") {
                return None;
            }
            let (value, unit) = value_and_unit(measure)?;
            let unit = data.get(unit)?;
            if !unit.is("LENGTH_UNIT") {
                return None;
            }
            Some(value * factor(data, unit, 1e3, 0)?)
        })
        .filter(|u| u.is_finite() && *u > 0.0)
        .reduce(f64::max)
}

/// A representation's context.
fn context(data: &StepData, representation: Id) -> Option<Id> {
    data.get(representation)
        .and_then(|r| r.records.iter().find_map(|record| record.reference(2).ok()))
}

/// The units a `GLOBAL_UNIT_ASSIGNED_CONTEXT` assigns.
pub(crate) fn context_units(data: &StepData, context: Id) -> Units {
    let mut units = Units::default();
    let Some(assigned) = data
        .get(context)
        .and_then(|c| c.record("GLOBAL_UNIT_ASSIGNED_CONTEXT"))
        .and_then(|r| r.references(0).ok())
    else {
        return units;
    };
    for unit in assigned {
        let Some(entity) = data.get(unit) else {
            continue;
        };
        if entity.is("LENGTH_UNIT")
            && let Some(factor) = factor(data, entity, 1e3, 0)
        {
            units.length = factor;
        } else if entity.is("PLANE_ANGLE_UNIT")
            && let Some(factor) = factor(data, entity, 1.0, 0)
        {
            units.angle = match ((factor - DEGREE) / DEGREE).abs() <= DEGREE_SNAP {
                true => DEGREE,
                false => factor,
            };
        }
    }
    units
}

/// The size of length unit `unit`, in millimetres, where it is one the reader knows.
pub(crate) fn length_unit(data: &StepData, unit: Id) -> Option<f64> {
    let unit = data.get(unit)?;
    match unit.is("LENGTH_UNIT") {
        true => factor(data, unit, 1e3, 0),
        false => None,
    }
}

/// A unit's size in the base unit (mm or radians), where `si` is the size of
/// the unprefixed SI unit (a metre is 1000 mm).
fn factor(data: &StepData, unit: &Entity, si: f64, depth: usize) -> Option<f64> {
    if depth > 8 {
        return None;
    }
    if let Some(record) = unit.record("SI_UNIT") {
        let prefix = match record.param(0).ok()?.as_enum() {
            Some(prefix) => si_prefix(prefix)?,
            None => 1.0,
        };
        return Some(prefix * si);
    }
    if let Some(record) = unit.record("CONVERSION_BASED_UNIT") {
        // 'INCH', LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4), #mm).
        let (value, base) = value_and_unit(data.get(record.reference(1).ok()?)?)?;
        return Some(value * factor(data, data.get(base)?, si, depth + 1)?);
    }
    None
}

/// A measure's value and unit, from whichever of its records holds them: in a complex instance an
/// empty `LENGTH_MEASURE_WITH_UNIT()` stands beside the `MEASURE_WITH_UNIT` that does.
fn value_and_unit(measure: &Entity) -> Option<(f64, Id)> {
    measure
        .records
        .iter()
        .filter(|r| r.name.ends_with("MEASURE_WITH_UNIT"))
        .find_map(|r| Some((r.real(0).ok()?, r.reference(1).ok()?)))
}

fn si_prefix(prefix: &str) -> Option<f64> {
    Some(match prefix {
        "EXA" => 1e18,
        "PETA" => 1e15,
        "TERA" => 1e12,
        "GIGA" => 1e9,
        "MEGA" => 1e6,
        "KILO" => 1e3,
        "HECTO" => 1e2,
        "DECA" => 1e1,
        "DECI" => 1e-1,
        "CENTI" => 1e-2,
        "MILLI" => 1e-3,
        "MICRO" => 1e-6,
        "NANO" => 1e-9,
        "PICO" => 1e-12,
        "FEMTO" => 1e-15,
        "ATTO" => 1e-18,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(lines: &str) -> Units {
        let file = format!(
            "ISO-10303-21;HEADER;ENDSEC;DATA;{lines}#9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2))REPRESENTATION_CONTEXT('',''));ENDSEC;END-ISO-10303-21;"
        );
        context_units(
            &StepData::parse(file.as_bytes()).expect("the test file parses"),
            Id(9),
        )
    }

    #[test]
    fn si_and_conversion_based_units() {
        let mm = units(
            "#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));",
        );
        assert_eq!(
            mm,
            Units {
                length: 1.0,
                angle: 1.0
            }
        );
        let metres = units(
            "#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));",
        );
        assert_eq!(metres.length, 1000.0);
        let inches = units(
            "#3=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));#4=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#3);#1=(CONVERSION_BASED_UNIT('INCH',#4)LENGTH_UNIT()NAMED_UNIT(#5));#5=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\
             #6=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));#7=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#6);#2=(CONVERSION_BASED_UNIT('DEGREE',#7)NAMED_UNIT(#5)PLANE_ANGLE_UNIT());",
        );
        assert!((inches.length - 25.4).abs() < 1e-12);
        // A degree given to 9 digits is a degree.
        assert_eq!(inches.angle, DEGREE);
        // The same, each measure a complex instance whose first record is empty.
        let complex = units(
            "#3=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));#4=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#3));#1=(CONVERSION_BASED_UNIT('INCH',#4)LENGTH_UNIT()NAMED_UNIT(#5));#5=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\
             #6=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));#7=(MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#6)PLANE_ANGLE_MEASURE_WITH_UNIT());#2=(CONVERSION_BASED_UNIT('DEGREE',#7)NAMED_UNIT(#5)PLANE_ANGLE_UNIT());",
        );
        assert_eq!(complex, inches);
    }

    #[test]
    fn uncertainty_is_in_millimetres() {
        const EXPECTED: Option<f64> = Some(0.01);
        let file = "ISO-10303-21;HEADER;ENDSEC;DATA;\
             #1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));\
             #8=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#1,'distance_accuracy_value','');\
             #9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#8))\
             GLOBAL_UNIT_ASSIGNED_CONTEXT((#1))REPRESENTATION_CONTEXT('',''));\
             #10=SHAPE_REPRESENTATION('',(),#9);ENDSEC;END-ISO-10303-21;";
        let data = StepData::parse(file.as_bytes()).expect("the file parses");
        assert_eq!(representation_uncertainty(&data, Id(10)), EXPECTED);
        let complex = file.replace(
            "#8=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#1,'distance_accuracy_value','');",
            "#8=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#1)UNCERTAINTY_MEASURE_WITH_UNIT('distance_accuracy_value',''));",
        );
        let data = StepData::parse(complex.as_bytes()).expect("the file parses");
        assert_eq!(representation_uncertainty(&data, Id(10)), EXPECTED);
    }
}
