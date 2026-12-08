/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Colours from presentation styles.

use std::collections::HashMap;

use golf_core::part::Colour;
use golf_step::Id;
use golf_step::StepData;

/// The colour each styled item (a solid, shell or face) is given.
pub(crate) fn colors(data: &StepData) -> HashMap<Id, Colour> {
    let mut colors = HashMap::new();
    let contexts: HashMap<_, _> = data
        .all("SHAPE_DEFINITION_REPRESENTATION")
        .into_iter()
        .filter_map(|sdr| {
            let sdr = sdr.record("SHAPE_DEFINITION_REPRESENTATION")?;
            let shape = data
                .get(sdr.reference(0).ok()?)?
                .record("PRODUCT_DEFINITION_SHAPE")?;
            let usage = shape.reference(2).ok()?;
            data.get(usage)?.record("NEXT_ASSEMBLY_USAGE_OCCURRENCE")?;
            Some((sdr.reference(1).ok()?, usage))
        })
        .collect();
    // Plain styles first, so overriding ones win.
    for name in ["STYLED_ITEM", "OVER_RIDING_STYLED_ITEM"] {
        for entity in data.all(name) {
            let Some(record) = entity.record(name) else {
                continue;
            };
            let (Ok(styles), Ok(item)) = (record.references(1), record.reference(2)) else {
                continue;
            };
            for style in styles {
                let Some(color) = assignment_color(data, style) else {
                    continue;
                };
                let target = match data
                    .get(style)
                    .and_then(|s| s.record("PRESENTATION_STYLE_BY_CONTEXT"))
                {
                    Some(context) => context
                        .reference(1)
                        .ok()
                        .and_then(|rep| contexts.get(&rep).copied()),
                    None => Some(item),
                };
                if let Some(target) = target {
                    colors.insert(target, color);
                }
            }
        }
    }
    colors
}

/// The surface colour a `PRESENTATION_STYLE_ASSIGNMENT` gives, with any
/// transparency.
fn assignment_color(data: &StepData, id: Id) -> Option<Colour> {
    let entity = data.get(id)?;
    let styles = entity.records.iter().find_map(|r| r.references(0).ok())?;
    styles.into_iter().find_map(|usage| {
        // SURFACE_STYLE_USAGE(.BOTH., SURFACE_SIDE_STYLE('', (styles...))).
        let usage = data.get(usage)?.record("SURFACE_STYLE_USAGE")?;
        let side = data
            .get(usage.reference(1).ok()?)?
            .record("SURFACE_SIDE_STYLE")?;
        let elements = side.references(1).ok()?;
        let mut color = None;
        let mut transparency = None;
        // An element that can't be read gives nothing, and the others are still read.
        for element in elements {
            let Some(element) = data.get(element) else {
                continue;
            };
            if let Some(fill) = element.record("SURFACE_STYLE_FILL_AREA") {
                color = color.or_else(|| fill_color(data, fill.reference(0).ok()?));
            } else if let Some(rendering) =
                element.record("SURFACE_STYLE_RENDERING_WITH_PROPERTIES")
            {
                color = color.or_else(|| colour(data, rendering.reference(1).ok()?));
                for property in rendering.references(2).into_iter().flatten() {
                    if let Some(t) = data
                        .get(property)
                        .and_then(|p| p.record("SURFACE_STYLE_TRANSPARENT"))
                    {
                        transparency = t.real(0).ok();
                    }
                }
            }
        }
        // An opacity only where the file gives a transparency, even none.
        let mut color = color?;
        color.alpha = transparency.map(|t| (1.0 - t).clamp(0.0, 1.0) as f32);
        Some(color)
    })
}

/// `FILL_AREA_STYLE('', (FILL_AREA_STYLE_COLOUR('', colour)))`.
fn fill_color(data: &StepData, id: Id) -> Option<Colour> {
    let fill = data.get(id)?.record("FILL_AREA_STYLE")?;
    fill.references(1).ok()?.into_iter().find_map(|f| {
        let fill_colour = data.get(f)?.record("FILL_AREA_STYLE_COLOUR")?;
        colour(data, fill_colour.reference(1).ok()?)
    })
}

/// A `COLOUR_RGB`, or a `DRAUGHTING_PRE_DEFINED_COLOUR` by name.
fn colour(data: &StepData, id: Id) -> Option<Colour> {
    let entity = data.get(id)?;
    let rgb = |r: f64, g: f64, b: f64| Colour {
        red: r.clamp(0.0, 1.0) as f32,
        green: g.clamp(0.0, 1.0) as f32,
        blue: b.clamp(0.0, 1.0) as f32,
        alpha: None,
    };
    if let Some(found) = entity.record("COLOUR_RGB") {
        let (r, g, b) = (
            found.real(1).ok()?,
            found.real(2).ok()?,
            found.real(3).ok()?,
        );
        return Some(rgb(r, g, b));
    }
    let named = entity.record("DRAUGHTING_PRE_DEFINED_COLOUR")?;
    let [r, g, b] = match named.string(0).ok()? {
        "red" => [1.0, 0.0, 0.0],
        "green" => [0.0, 1.0, 0.0],
        "blue" => [0.0, 0.0, 1.0],
        "yellow" => [1.0, 1.0, 0.0],
        "magenta" => [1.0, 0.0, 1.0],
        "cyan" => [0.0, 1.0, 1.0],
        "black" => [0.0, 0.0, 0.0],
        "white" => [1.0, 1.0, 1.0],
        _ => return None,
    };
    Some(rgb(r, g, b))
}
