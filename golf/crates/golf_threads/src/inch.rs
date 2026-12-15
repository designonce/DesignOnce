/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fmt;

/// A nominal inch size as designations write it: a number size such as `#10`, or inches as a whole
/// number and a fraction in lowest terms, such as `1 1/4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum InchSize {
    Number(u8),
    Inches {
        whole: u8,
        numerator: u8,
        denominator: u8,
    },
}

impl InchSize {
    pub(crate) const fn inches(whole: u8, numerator: u8, denominator: u8) -> Self {
        InchSize::Inches {
            whole,
            numerator,
            denominator,
        }
    }

    /// Reads `#10`, `1/4`, `1 1/4` or `2`, and brings the fraction to lowest terms.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(number) = text.strip_prefix('#') {
            return number.trim().parse().ok().map(InchSize::Number);
        }
        let mut parts = text.split_whitespace();
        let first = parts.next()?;
        let second = parts.next();
        if parts.next().is_some() {
            return None;
        }
        let fraction = |part: &str| -> Option<(u8, u8)> {
            let (numerator, denominator) = part.split_once('/')?;
            let numerator: u8 = numerator.parse().ok()?;
            let denominator: u8 = denominator.parse().ok()?;
            (numerator > 0 && numerator < denominator).then_some((numerator, denominator))
        };
        let (whole, (numerator, denominator)) = match (first.contains('/'), second) {
            (true, None) => (0, fraction(first)?),
            (false, None) => (first.parse().ok()?, (0, 1)),
            (false, Some(second)) => (first.parse().ok()?, fraction(second)?),
            (true, Some(_)) => return None,
        };
        let divisor = gcd(numerator, denominator);
        Some(InchSize::inches(
            whole,
            numerator / divisor,
            denominator / divisor,
        ))
    }
}

fn gcd(a: u8, b: u8) -> u8 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

impl fmt::Display for InchSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            InchSize::Number(number) => write!(f, "#{number}"),
            InchSize::Inches {
                whole,
                numerator: 0,
                ..
            } => write!(f, "{whole}"),
            InchSize::Inches {
                whole: 0,
                numerator,
                denominator,
            } => {
                write!(f, "{numerator}/{denominator}")
            }
            InchSize::Inches {
                whole,
                numerator,
                denominator,
            } => {
                write!(f, "{whole} {numerator}/{denominator}")
            }
        }
    }
}
