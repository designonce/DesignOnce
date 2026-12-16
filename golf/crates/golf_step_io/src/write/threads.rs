/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part's thread notes as user-defined attributes of the faces they lie on, as the CAx-IF
//! practice for user-defined attributes writes them in AP214, and the circles at their band ends.

use std::collections::HashMap;

use golf_core::geometry::Isometry;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::ThreadBound;
use golf_core::part::ThreadEnd;
use golf_core::part::ThreadNote;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_step::string;
use golf_threads::Hand;
use golf_threads::Side;
use golf_threads::ThreadRecord;

use super::File;
use super::List;
use super::Ref;
use super::Result;
use super::WriteError;
use super::direction;
use super::finite;
use super::point;
use crate::threads::THREAD;

/// A thread note written, waiting for the shape of the product that holds its faces.
pub(super) struct Note {
    /// The faces' shape representation.
    faces: Ref,
    /// The attribute's representation.
    attribute: Ref,
}

/// The circles at the ends of a thread's band, in the coordinates of its faces' representation:
/// each a frame on the axis and a radius.
pub(super) type Circles = [(Rigid<Isometry<3>>, f64); 2];

impl File<'_> {
    /// Writes the attributes of the part's threads on the `written` faces, in `context`, as notes
    /// of `representation`, and gives the circles at each one's band ends.
    pub(super) fn thread_notes(
        &mut self,
        part: &Part,
        written: &HashMap<FaceKey, Ref>,
        context: Ref,
        representation: Ref,
    ) -> Result<Vec<Circles>> {
        let mut notes = Vec::new();
        let mut circles = Vec::new();
        for (_, thread) in part.threads() {
            let keys = thread
                .faces
                .iter()
                .copied()
                .filter(|key| written.contains_key(key))
                .collect::<Vec<_>>();
            let Some(&first) = keys.first() else {
                continue;
            };
            // The faces' representation is in their owner's frame.
            let placement = part.face(first)?.body_placement()?.rigid();
            let frame = placement
                .inverse()
                .and_then(|inverse| inverse.compose(thread.frame))
                .map_err(golf_core::geometry::GeometryError::from)?;
            let band = part.thread_extent_over(thread, keys.iter().copied())?;
            let faces = keys.iter().map(|key| written[key]).collect::<Vec<_>>();
            let faces = self.data.add(format_args!(
                "SHAPE_REPRESENTATION('',{},{context})",
                List(&faces)
            ));
            let attribute = self.thread_attribute(thread, &frame, band, context)?;
            notes.push(Note { faces, attribute });
            let diameters = thread.spec.diameters(thread.side);
            let other = match thread.side {
                Side::External => diameters.minor,
                Side::Internal => diameters.major,
            };
            let at = |z: f64| frame.translated(frame.rotation() * Vector3::Z * z);
            circles.push([
                (
                    at(band[0]).map_err(golf_core::geometry::GeometryError::from)?,
                    other / 2.,
                ),
                (
                    at(band[1]).map_err(golf_core::geometry::GeometryError::from)?,
                    other / 2.,
                ),
            ]);
        }
        if !notes.is_empty() {
            self.notes.insert(representation, notes);
        }
        Ok(circles)
    }

    /// The representation of one thread's attribute: its designation, the numbers that make its
    /// spec, and where it lies on its faces' axis, with `frame` in its faces' coordinates and
    /// `band` where it runs along that frame's z now.
    fn thread_attribute(
        &mut self,
        thread: &ThreadNote,
        frame: &Rigid<Isometry<3>>,
        band: [f64; 2],
        context: Ref,
    ) -> Result<Ref> {
        let [length, ..] = self.units;
        let spec = &thread.spec;
        let record = spec.record();
        let mut items = Vec::new();
        let text = |data: &mut super::Data, name: &str, value: &str| {
            data.add(format_args!(
                "DESCRIPTIVE_REPRESENTATION_ITEM({},{})",
                string(name),
                string(value)
            ))
        };
        let measure = |data: &mut super::Data, name: &str, kind: &str, value: f64| {
            Ok::<_, WriteError>(data.add(format_args!(
                "MEASURE_REPRESENTATION_ITEM({},{kind}({}),{length})",
                string(name),
                finite(value)?
            )))
        };
        items.push(text(self.data, THREAD, &spec.callout()));
        match &record.thread {
            ThreadRecord::Listed(_) => items.push(text(self.data, "thread size", "listed")),
            ThreadRecord::IsoForm {
                diameter, class, ..
            } => {
                items.push(text(self.data, "thread size", "iso metric form"));
                items.push(measure(
                    self.data,
                    "thread nominal diameter",
                    "POSITIVE_LENGTH_MEASURE",
                    *diameter,
                )?);
                if let Some(class) = class {
                    items.push(text(self.data, "thread class", class));
                }
            }
        }
        if let Some(allowance) = record.allowance {
            items.push(measure(
                self.data,
                "thread allowance",
                "LENGTH_MEASURE",
                allowance,
            )?);
        }
        let side = match thread.side {
            Side::External => "external",
            Side::Internal => "internal",
        };
        items.push(text(self.data, "thread side", side));
        let hand = match spec.hand() {
            Hand::Right => "right",
            Hand::Left => "left",
        };
        items.push(text(self.data, "thread hand", hand));
        items.push(self.data.add(format_args!(
            "VALUE_REPRESENTATION_ITEM('thread starts',COUNT_MEASURE({}))",
            finite(f64::from(spec.starts()))?
        )));
        let diameters = spec.diameters(thread.side);
        for (name, kind, value) in [
            ("thread pitch", "POSITIVE_LENGTH_MEASURE", spec.pitch()),
            (
                "thread major diameter",
                "POSITIVE_LENGTH_MEASURE",
                diameters.major,
            ),
            (
                "thread minor diameter",
                "POSITIVE_LENGTH_MEASURE",
                diameters.minor,
            ),
            ("thread length", "LENGTH_MEASURE", band[1] - band[0]),
            ("thread radius", "POSITIVE_LENGTH_MEASURE", thread.radius),
        ] {
            items.push(measure(self.data, name, kind, value)?);
        }
        let origin = point(self.data, &(frame * Point3::ZERO))?;
        let z = direction(self.data, &(frame.rotation() * Vector3::Z))?;
        let x = direction(self.data, &(frame.rotation() * Vector3::X))?;
        items.push(self.data.add(format_args!(
            "AXIS2_PLACEMENT_3D('thread frame',{origin},{z},{x})"
        )));
        items.push(measure(
            self.data,
            "thread phase",
            "LENGTH_MEASURE",
            thread.phase,
        )?);
        for (name, bound, end) in [
            ("thread start", thread.band[0], thread.ends[0]),
            ("thread stop", thread.band[1], thread.ends[1]),
        ] {
            items.push(measure(self.data, name, "LENGTH_MEASURE", bound.at())?);
            let kind = match bound {
                ThreadBound::At(_) => "fixed",
                ThreadBound::End(_) => "cylinder end",
            };
            items.push(text(self.data, &format!("{name} bound"), kind));
            if let Some(end) = end {
                let end = match end {
                    ThreadEnd::Through => "through",
                    ThreadEnd::RunOut => "run out",
                    ThreadEnd::Chamfer => "chamfer",
                };
                items.push(text(self.data, &format!("{name} end"), end));
            }
        }
        Ok(self.data.add(format_args!(
            "REPRESENTATION({},{},{context})",
            string(THREAD),
            List(&items)
        )))
    }

    /// Writes the notes of `representations` as shape aspects of `shape`, a product definition
    /// shape: each its faces' shape and its attribute.
    pub(super) fn write_notes(&mut self, shape: Ref, representations: &[Ref]) {
        let notes = representations
            .iter()
            .filter_map(|representation| self.notes.remove(representation))
            .flatten()
            .collect::<Vec<_>>();
        if notes.is_empty() {
            return;
        }
        let property = *self.thread_property.get_or_insert_with(|| {
            self.data
                .add(format_args!("GENERAL_PROPERTY('',{},$)", string(THREAD)))
        });
        for (i, Note { faces, attribute }) in notes.into_iter().enumerate() {
            let aspect = self.data.add(format_args!(
                "SHAPE_ASPECT({},'',{shape},.F.)",
                string(&format!("{THREAD} {}", i + 1))
            ));
            let shape_property = self
                .data
                .add(format_args!("PROPERTY_DEFINITION('','',{aspect})"));
            self.data.add(format_args!(
                "SHAPE_DEFINITION_REPRESENTATION({shape_property},{faces})"
            ));
            let definition = self.data.add(format_args!(
                "PROPERTY_DEFINITION({},$,{aspect})",
                string(THREAD)
            ));
            self.data.add(format_args!(
                "GENERAL_PROPERTY_ASSOCIATION('',$,{property},{definition})"
            ));
            self.data.add(format_args!(
                "PROPERTY_DEFINITION_REPRESENTATION({definition},{attribute})"
            ));
        }
    }
}
