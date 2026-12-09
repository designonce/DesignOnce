/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Physical units: the [`Dim`] of a quantity, a [`Unit`] parsed from text such as `"N·m/s"`, and
//! the [`UnitError`] when the text is not a unit.
//!
//! Every value in a [`ModelSpec`](crate::ModelSpec) has a declared unit; a [`Model`](crate::Model)
//! holds values in SI and checks dimensions when it compiles.

use std::f64::consts::PI;
use std::fmt;
use std::ops::Div;
use std::ops::Mul;

use serde::Serialize;

/// Exponents over the SI base units m, kg, s, A and K.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize)]
pub struct Dim(pub [i8; 5]);

impl Mul for Dim {
    type Output = Dim;

    fn mul(self, other: Dim) -> Dim {
        Dim(std::array::from_fn(|i| self.0[i] + other.0[i]))
    }
}

impl Div for Dim {
    type Output = Dim;

    fn div(self, other: Dim) -> Dim {
        Dim(std::array::from_fn(|i| self.0[i] - other.0[i]))
    }
}

const BASE_NAMES: [&str; 5] = ["m", "kg", "s", "A", "K"];

impl Dim {
    /// No dimension: a pure number, or an angle.
    pub const NONE: Dim = Dim([0; 5]);
    /// Length, m.
    pub const LENGTH: Dim = Dim([1, 0, 0, 0, 0]);
    /// Time, s.
    pub const TIME: Dim = Dim([0, 0, 1, 0, 0]);
    /// Mass, kg.
    pub const MASS: Dim = Dim([0, 1, 0, 0, 0]);
    /// Force, N = kg·m/s².
    pub const FORCE: Dim = Dim([1, 1, -2, 0, 0]);
    /// Energy, J = kg·m²/s².
    pub const ENERGY: Dim = Dim([2, 1, -2, 0, 0]);
    /// Power, W = kg·m²/s³.
    pub const POWER: Dim = Dim([2, 1, -3, 0, 0]);

    /// This dimension to the power `n`: each exponent times `n`.
    pub fn pow(self, n: i8) -> Dim {
        Dim(self.0.map(|e| e * n))
    }

    /// The dimension whose square is this one: each exponent halved. Returns `None` when an
    /// exponent is odd.
    pub fn sqrt(self) -> Option<Dim> {
        self.0
            .iter()
            .all(|e| e % 2 == 0)
            .then(|| Dim(self.0.map(|e| e / 2)))
    }

    /// Whether this is [`Dim::NONE`], with every exponent zero.
    pub fn is_none(self) -> bool {
        self == Dim::NONE
    }
}

impl fmt::Display for Dim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            return f.write_str("1");
        }
        let parts = BASE_NAMES
            .iter()
            .zip(self.0)
            .filter(|(_, e)| *e != 0)
            .map(|(name, e)| match e {
                1 => (*name).to_string(),
                _ => format!("{name}^{e}"),
            })
            .collect::<Vec<_>>();
        f.write_str(&parts.join("·"))
    }
}

/// A unit: a dimension and the factor that converts a value in it to SI.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Unit {
    /// The quantity's dimension.
    pub dim: Dim,
    /// The value of one of this unit in SI: 1e-3 for `mm`.
    pub scale: f64,
}

/// Why [`Unit::parse`] cannot read a unit's text.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum UnitError {
    /// A factor's symbol is not a known unit.
    #[error("unknown unit symbol {symbol:?} in {unit:?}")]
    UnknownSymbol {
        /// The whole unit text.
        unit: String,
        /// The symbol that is not known.
        symbol: String,
    },
    /// The unit is degrees Celsius or Fahrenheit, which have an offset from zero; use `K`.
    #[error("{unit:?} is an affine temperature; use K")]
    Affine {
        /// The whole unit text.
        unit: String,
    },
    /// A power after `^` is not an integer from -128 to 127.
    #[error("bad power {power:?} in {unit:?}")]
    BadPower {
        /// The whole unit text.
        unit: String,
        /// The factor with the power, such as `m^x`.
        power: String,
    },
    /// A part between two `/` has no factors.
    #[error("empty factor in {unit:?}")]
    EmptyFactor {
        /// The whole unit text.
        unit: String,
    },
}

impl Mul for Unit {
    type Output = Unit;

    fn mul(self, other: Unit) -> Unit {
        Unit {
            dim: self.dim * other.dim,
            scale: self.scale * other.scale,
        }
    }
}

impl Div for Unit {
    type Output = Unit;

    fn div(self, other: Unit) -> Unit {
        Unit {
            dim: self.dim / other.dim,
            scale: self.scale / other.scale,
        }
    }
}

impl Unit {
    /// The unit `1` of a pure number.
    pub const NONE: Unit = Unit {
        dim: Dim::NONE,
        scale: 1.,
    };

    /// The SI unit of `dim`, with scale 1.
    pub fn si(dim: Dim) -> Unit {
        Unit { dim, scale: 1. }
    }

    /// Reads a unit from text such as `"mm"`, `"N·m/s"`, `"kg*m^2"` or `"m/s²"`.
    ///
    /// The text is factors joined by `·`, `⋅`, `*` or spaces, with parts divided by `/` from left
    /// to right. A factor is a symbol with an optional power: `^n`, `^(n)`, or a superscript from
    /// `⁻³` to `⁴`. Empty text and `"1"` are [`Unit::NONE`]. The symbols are SI units with common
    /// prefixes (`mm`, `kN`, `MPa`, `µF`), `min`, `h`, `bar`, `%`, and the angles `rad`, `deg`,
    /// `°` and `rev`, which have no dimension. `rpm` is `rev/min`, 2π/60 rad/s.
    ///
    /// `Hz` is 1/s, as in SI: a frequency `f` in Hz has the period 1/`f` and the angular speed
    /// 2π·`f` in rad/s. Because angles have no dimension, a speed in rad/s or rpm read in Hz
    /// gives radians per second, not cycles: 60 rpm reads as 2π Hz.
    ///
    /// # Errors
    ///
    /// - [`UnitError::Affine`] for `degC`, `°C`, `degF` or `°F`.
    /// - [`UnitError::UnknownSymbol`] for a symbol not listed above.
    /// - [`UnitError::BadPower`] for a power after `^` that is not an `i8`.
    /// - [`UnitError::EmptyFactor`] when a part between `/` is empty.
    pub fn parse(text: &str) -> Result<Unit, UnitError> {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed == "1" {
            return Ok(Unit::NONE);
        }
        if ["degC", "°C", "degF", "°F"].contains(&trimmed) {
            return Err(UnitError::Affine {
                unit: text.to_string(),
            });
        }
        trimmed
            .split('/')
            .enumerate()
            .try_fold(Unit::NONE, |acc, (i, part)| {
                let part_unit = parse_product(text, part)?;
                Ok(if i == 0 {
                    acc * part_unit
                } else {
                    acc / part_unit
                })
            })
    }

    /// This unit to the power `n`.
    pub fn pow(self, n: i8) -> Unit {
        Unit {
            dim: self.dim.pow(n),
            scale: self.scale.powi(i32::from(n)),
        }
    }

    /// `value`, in this unit, in SI.
    pub fn to_si(self, value: f64) -> f64 {
        value * self.scale
    }

    /// `value`, in SI, in this unit.
    pub fn from_si(self, value: f64) -> f64 {
        value / self.scale
    }
}

fn parse_product(unit: &str, part: &str) -> Result<Unit, UnitError> {
    let factors = part
        .split(['·', '*', ' ', '⋅'])
        .filter(|f| !f.is_empty())
        .collect::<Vec<_>>();
    if factors.is_empty() {
        return Err(UnitError::EmptyFactor {
            unit: unit.to_string(),
        });
    }
    factors.into_iter().try_fold(Unit::NONE, |acc, factor| {
        Ok(acc * parse_factor(unit, factor)?)
    })
}

fn parse_factor(unit: &str, factor: &str) -> Result<Unit, UnitError> {
    let (symbol, power) = split_power(unit, factor)?;
    let base = symbol_unit(symbol).ok_or_else(|| {
        if ["degC", "°C", "degF", "°F"].contains(&symbol) {
            UnitError::Affine {
                unit: unit.to_string(),
            }
        } else {
            UnitError::UnknownSymbol {
                unit: unit.to_string(),
                symbol: symbol.to_string(),
            }
        }
    })?;
    Ok(base.pow(power))
}

fn split_power<'a>(unit: &str, factor: &'a str) -> Result<(&'a str, i8), UnitError> {
    let bad = || UnitError::BadPower {
        unit: unit.to_string(),
        power: factor.to_string(),
    };
    if let Some((symbol, power)) = factor.split_once('^') {
        let power = power.trim_start_matches('(').trim_end_matches(')');
        return power.parse::<i8>().map(|p| (symbol, p)).map_err(|_| bad());
    }
    let superscripts = [
        ("⁻¹", -1),
        ("⁻²", -2),
        ("⁻³", -3),
        ("¹", 1),
        ("²", 2),
        ("³", 3),
        ("⁴", 4),
    ];
    Ok(superscripts
        .iter()
        .find_map(|(sup, p)| factor.strip_suffix(sup).map(|s| (s, *p)))
        .unwrap_or((factor, 1)))
}

fn symbol_unit(symbol: &str) -> Option<Unit> {
    let d = |m: i8, kg: i8, s: i8, a: i8, k: i8| Dim([m, kg, s, a, k]);
    let length = d(1, 0, 0, 0, 0);
    let mass = d(0, 1, 0, 0, 0);
    let time = d(0, 0, 1, 0, 0);
    let current = d(0, 0, 0, 1, 0);
    let force = d(1, 1, -2, 0, 0);
    let energy = d(2, 1, -2, 0, 0);
    let power = d(2, 1, -3, 0, 0);
    let pressure = d(-1, 1, -2, 0, 0);
    let voltage = d(2, 1, -3, -1, 0);
    let resistance = d(2, 1, -3, -2, 0);
    let conductance = d(-2, -1, 3, 2, 0);
    let capacitance = d(-2, -1, 4, 2, 0);
    let inductance = d(2, 1, -2, -2, 0);
    let frequency = d(0, 0, -1, 0, 0);
    let (dim, scale) = match symbol {
        "1" => (Dim::NONE, 1.),
        "%" => (Dim::NONE, 0.01),
        "m" => (length, 1.),
        "mm" => (length, 1e-3),
        "µm" | "um" | "μm" => (length, 1e-6),
        "km" => (length, 1e3),
        "s" => (time, 1.),
        "ms" => (time, 1e-3),
        "µs" | "us" | "μs" => (time, 1e-6),
        "min" => (time, 60.),
        "h" => (time, 3600.),
        "kg" => (mass, 1.),
        "g" => (mass, 1e-3),
        "N" => (force, 1.),
        "kN" => (force, 1e3),
        "J" => (energy, 1.),
        "kJ" => (energy, 1e3),
        "W" => (power, 1.),
        "kW" => (power, 1e3),
        "Pa" => (pressure, 1.),
        "kPa" => (pressure, 1e3),
        "MPa" => (pressure, 1e6),
        "bar" => (pressure, 1e5),
        "V" => (voltage, 1.),
        "mV" => (voltage, 1e-3),
        "A" => (current, 1.),
        "mA" => (current, 1e-3),
        "Ω" | "ohm" => (resistance, 1.),
        "S" => (conductance, 1.),
        "F" => (capacitance, 1.),
        "µF" | "uF" | "μF" => (capacitance, 1e-6),
        "H" => (inductance, 1.),
        "mH" => (inductance, 1e-3),
        "K" => (d(0, 0, 0, 0, 1), 1.),
        "rad" => (Dim::NONE, 1.),
        "deg" | "°" => (Dim::NONE, PI / 180.),
        "rev" => (Dim::NONE, 2. * PI),
        "rpm" => (frequency, 2. * PI / 60.),
        "Hz" => (frequency, 1.),
        _ => return None,
    };
    Some(Unit { dim, scale })
}
