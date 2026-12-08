/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The plain look: the colours and sizes the renderer draws with. They are in `src/look.json`,
//! which Cinema JS reads too, so its pages and images look the same.

use std::sync::LazyLock;

use serde::Deserialize;

const TEXT: &str = include_str!("look.json");

/// `look.json`, read.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Look {
    #[serde(deserialize_with = "hex")]
    pub background: [f32; 3],
    #[serde(deserialize_with = "hex")]
    pub highlight: [f32; 3],
    #[serde(deserialize_with = "hex")]
    pub edge: [f32; 3],
    /// How much of a faint body's face is mixed over what is behind it.
    pub faint_opacity: f32,
    /// How far a faint body's edges are mixed towards white.
    pub faint_edges: f32,
    /// How far an edge behind faces is mixed towards white, unless it is highlighted.
    pub hidden_edges: f32,
    /// The lengths of a hidden edge's dashes and of the gaps between them, in pixels.
    pub dash: f64,
    pub gap: f64,
    /// The width of an edge and of a highlighted one, in pixels.
    pub edge_width: i64,
    pub highlight_width: i64,
    /// The colour of a section view's cap: the face drawn where a section plane clips a closed body.
    #[serde(deserialize_with = "hex")]
    pub section_fill: [f32; 3],
    /// The colour and width, in pixels, of the line round a section view's cap.
    #[serde(deserialize_with = "hex")]
    pub section_edge: [f32; 3],
    pub section_edge_width: f64,
    /// The shade of a triangle edge-on to the light; one facing it has shade 1.
    pub ambient: f32,
    /// How far the light is above and to the left of the viewer, for each unit towards the bodies.
    pub light_up: f64,
    pub light_left: f64,
}

static LOOK: LazyLock<Look> =
    LazyLock::new(|| serde_json::from_str(TEXT).expect("look.json is checked by a test"));

/// The look the renderer draws with.
pub fn look() -> &'static Look {
    &LOOK
}

/// `colour` mixed towards white by `amount`, 0 to 1.
pub fn lighter(colour: [f32; 3], amount: f32) -> [f32; 3] {
    colour.map(|c| c + (1. - c) * amount)
}

/// A colour of 0 to 1 channels as CSS hex.
pub fn to_hex(rgb: [f32; 3]) -> String {
    let [r, g, b] = rgb.map(|c| (c.clamp(0., 1.) * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn hex<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f32; 3], D::Error> {
    let text = String::deserialize(d)?;
    let digits = text
        .strip_prefix('#')
        .filter(|s| s.len() == 6)
        .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not #rrggbb")))?;
    let channel = |i: usize| {
        u8::from_str_radix(&digits[i..i + 2], 16)
            .map(|v| f32::from(v) / 255.)
            .map_err(serde::de::Error::custom)
    };
    Ok([channel(0)?, channel(2)?, channel(4)?])
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_look_reads() {
        let look = super::look();
        assert!(super::TEXT.contains(&super::to_hex(look.highlight)));
        assert!(look.faint_opacity > 0. && look.faint_opacity < 1.);
        assert!(super::TEXT.contains(&super::to_hex(look.section_fill)));
        assert!(look.section_edge_width > 0.);
    }
}
