/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// Millimetres in an inch.
pub(crate) const MM_PER_INCH: f64 = 25.4;

/// `value` with at most six decimals and no trailing zeros, as designations write numbers.
pub(crate) fn format(value: f64) -> String {
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A plain decimal number: digits with at most one point, no sign and no exponent.
pub(crate) fn parse(text: &str) -> Option<f64> {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    let points = text.chars().filter(|c| *c == '.').count();
    (digits > 0 && digits + points == text.len() && points <= 1)
        .then(|| text.parse().ok())
        .flatten()
}

/// `value` rounded half away from zero to `places` decimals.
pub(crate) fn round_to(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}
