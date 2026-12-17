/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::nurbs::Spline;
use golf_spaces::Point2;
use skrifa::DrawMemory;
use skrifa::ScalerFont;
use skrifa::font::glyph::outline::PathElement;
use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::kern::SubtableKind;

use super::JOIN;
use super::Sketch;
use super::SketchCurve;
use super::positive;
use crate::ErrorKind;
use crate::ModelError;
use crate::Plane;
use crate::Result;

/// The font for a line of [`Sketch::text`]. WebAssembly callers supply the bytes.
#[derive(Debug)]
pub enum Font {
    /// An installed family. Golf prefers the regular face.
    #[cfg(not(target_arch = "wasm32"))]
    Family(String),
    /// The first face in a font file.
    #[cfg(not(target_arch = "wasm32"))]
    File(std::path::PathBuf),
    /// One face in a font file or collection.
    Bytes {
        /// The complete file.
        data: Vec<u8>,
        /// The zero-based face index. Use zero for a single font.
        index: u32,
    },
}

impl Font {
    fn load(self) -> Result<skrifa::Font> {
        let (data, index) = match self {
            Self::Bytes { data, index } => (data, index),
            #[cfg(not(target_arch = "wasm32"))]
            Self::File(path) => (
                std::fs::read(&path).map_err(|e| {
                    ModelError::new(
                        ErrorKind::Io,
                        "text",
                        format!("cannot read font {path:?}: {e}"),
                    )
                })?,
                0,
            ),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Family(name) => {
                let mut db = fontdb::Database::new();
                db.load_system_fonts();
                let id = db
                    .query(&fontdb::Query {
                        families: &[fontdb::Family::Name(&name)],
                        ..Default::default()
                    })
                    .ok_or_else(|| {
                        ModelError::new(
                            ErrorKind::NotFound,
                            "text",
                            format!("no installed font family named {name:?}"),
                        )
                    })?;
                db.with_face_data(id, |data, index| (data.to_vec(), index))
                    .ok_or_else(|| {
                        ModelError::new(
                            ErrorKind::Io,
                            "text",
                            format!("cannot read font family {name:?}"),
                        )
                    })?
            }
        };
        skrifa::Font::new(data, index).ok_or_else(|| {
            ModelError::invalid("text", format!("invalid font or face index {index}"))
        })
    }
}

impl Sketch {
    /// One line of left-to-right Latin text on XY, with its baseline at the origin.
    /// `height` is the positive, finite capital height in millimetres.
    ///
    /// Glyphs use their advances and simple horizontal kerning pairs. Spaces add width without curves.
    /// Use [`aligned`](Self::aligned) to position the visible outlines.
    ///
    /// # Errors
    /// - [`NotFound`](ErrorKind::NotFound) for an absent family or glyph.
    /// - [`Io`](ErrorKind::Io) if the font file cannot be read.
    /// - [`InvalidArgument`](ErrorKind::InvalidArgument) for invalid height, font, line or outlines.
    /// - Errors from [`fuse`](Self::fuse) if overlapping glyphs cannot form closed regions.
    pub fn text(text: &str, font: Font, height: f64) -> Result<Self> {
        positive("text", &[height])?;
        if text.trim().is_empty()
            || text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(ModelError::invalid(
                "text",
                "give one line of text with visible characters",
            ));
        }
        let scaler = ScalerFont::unhinted(font.load()?, None);
        let font = scaler.font();
        let map = font.charmap();
        let metrics = font.glyph_metrics();
        let cap = scaler
            .metrics()
            .cap_height()
            .filter(|&h| h > 0.)
            .or_else(|| {
                metrics
                    .extents(map.map_unicode('H')?)
                    .map(|bounds| bounds.height)
            })
            .filter(|&h| h > 0.)
            .ok_or_else(|| {
                ModelError::invalid("text", "the font has no capital height or measurable H")
            })?;
        let scale = height / f64::from(cap);
        // Kerning is optional. Ignore unreadable tables and formats that require layout.
        let kern = font.tables().kern().ok().and_then(|table| {
            table.subtables().find_map(|subtable| {
                let subtable = subtable.ok()?;
                if !subtable.is_horizontal() || subtable.is_cross_stream() || subtable.is_variable()
                {
                    return None;
                }
                match subtable.kind().ok()? {
                    SubtableKind::Format0(pairs) => Some(pairs),
                    _ => None,
                }
            })
        });
        let mut line = Self {
            plane: Plane::XY,
            wires: Vec::new(),
        };
        let mut right = f64::NEG_INFINITY;
        let mut previous = None;
        let mut x = 0.;
        let mut path = Vec::new();
        for ch in text.chars() {
            let id = map.map_unicode(ch).ok_or_else(|| {
                ModelError::new(
                    ErrorKind::NotFound,
                    "text",
                    format!("the font has no glyph for {ch:?}"),
                )
            })?;
            if let Some(adjustment) = previous.and_then(|left| kern.as_ref()?.kerning(left, id)) {
                x += f64::from(adjustment);
            }
            if !ch.is_whitespace() {
                path.clear();
                let outline = scaler
                    .outline(id)
                    .ok_or_else(|| ModelError::invalid("text", format!("no outline for {ch:?}")))?;
                outline
                    .draw(DrawMemory::Scratch, &mut path)
                    .map_err(|e| ModelError::invalid("text", format!("cannot draw {ch:?}: {e}")))?;
                let glyph = glyph_sketch(&path, x, scale).map_err(|e| {
                    ModelError::invalid("text", format!("invalid outline for {ch:?}: {e}"))
                })?;
                let (lo, hi) = glyph.bounds()?;
                if lo[0] > right + JOIN {
                    line.wires.extend(glyph.wires);
                } else {
                    line = line.fuse(&glyph)?;
                }
                right = right.max(hi[0]);
            }
            previous = Some(id);
            x += f64::from(metrics.h_advance(id));
        }
        Ok(line)
    }
}

fn glyph_sketch(path: &[PathElement], offset: f64, scale: f64) -> Result<Sketch> {
    let point = |x: f32, y: f32| Point2::new(offset + f64::from(x), f64::from(y)) * scale;
    let mut curves = Vec::with_capacity(path.len());
    let mut first = Point2::ZERO;
    let mut start = first;
    for &element in path {
        let (end, controls) = match element {
            PathElement::MoveTo { x, y } => {
                first = point(x, y);
                start = first;
                continue;
            }
            PathElement::LineTo { x, y } => (point(x, y), None),
            PathElement::QuadTo { cx0, cy0, x, y } => {
                let end = point(x, y);
                (end, Some(vec![start, point(cx0, cy0), end]))
            }
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => {
                let end = point(x, y);
                (
                    end,
                    Some(vec![start, point(cx0, cy0), point(cx1, cy1), end]),
                )
            }
            PathElement::Close => (first, None),
        };
        if !start.is_finite() || !end.is_finite() {
            return Err(ModelError::invalid(
                "text",
                "the scaled outline exceeds the coordinate range",
            ));
        }
        if let Some(points) = controls {
            curves.push(SketchCurve::Spline(
                Spline::bezier(points).map_err(ModelError::geometry)?,
            ));
        } else if start != end {
            curves.push(SketchCurve::Line { start, end });
        }
        start = end;
    }
    if curves.is_empty() {
        return Err(ModelError::invalid("text", "the glyph has no curves"));
    }
    Sketch::from_curves(&curves)
}
