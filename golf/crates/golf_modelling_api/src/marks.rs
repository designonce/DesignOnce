/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Marks: curves on faces that bound nothing.

use golf_core::geometry::Umm;
use golf_spaces::Point3;

use crate::ErrorKind;
use crate::ModelError;
use crate::Part;
use crate::Result;
use crate::topology::ModellingFace;
use crate::topology::ModellingMark;
use crate::topology::failed;

impl ModellingMark {
    /// The face that holds the mark in `part`.
    ///
    /// # Errors
    ///
    /// As [`ModellingFace`]'s methods, where `part` does not have the mark.
    pub fn face(&self, part: &Part) -> Result<ModellingFace> {
        let key = self.key_at(part, "face")?;
        let face = part.part().mark_face(key).ok_or_else(|| {
            ModelError::new(ErrorKind::NotFound, "face", "no face holds the mark")
        })?;
        ModellingFace::new(part.part(), face)
    }

    /// The mark's curve on its face's surface, in the part's coordinates.
    fn curve(
        &self,
        part: &Part,
        operation: &'static str,
    ) -> Result<(
        golf_core::geometry::SpaceCurve,
        golf_core::geometry::Mark,
        golf_spaces::Rigid<golf_spaces::Isometry3>,
    )> {
        let mark = self.key_at(part, operation)?;
        let kernel = part.part();
        let key = kernel.mark_face(mark).ok_or_else(|| {
            ModelError::new(ErrorKind::NotFound, operation, "no face holds the mark")
        })?;
        let mark = kernel.mark(mark).map_err(|e| failed(operation, e))?.clone();
        let record = kernel.face_record(key).map_err(|e| failed(operation, e))?;
        let curve = mark
            .curve_on(record.owned_surface_local())
            .map_err(|e| failed(operation, e))?;
        let placement = kernel
            .body_placement(golf_core::part::Entity::Face(key))
            .map_err(|e| failed(operation, e))?
            .rigid();
        Ok((curve, mark, placement))
    }

    /// The point a share `t`, from 0 at its start to 1 at its end, along its parameter.
    pub fn point_at(&self, part: &Part, t: f64) -> Result<Point3> {
        if !(0. ..=1.).contains(&t) {
            return Err(ModelError::invalid(
                "point_at",
                "a share must be from 0 to 1",
            ));
        }
        let (curve, mark, placement) = self.curve(part, "point_at")?;
        let (from, to) = mark.range();
        Ok(placement * curve.point(Umm(from.0 + (to.0 - from.0) * t)))
    }

    /// The points at its start and end.
    pub fn ends(&self, part: &Part) -> Result<[Point3; 2]> {
        Ok([self.point_at(part, 0.)?, self.point_at(part, 1.)?])
    }

    /// Whether it ends where it starts, within its tolerance, as a circle drawn on a face does.
    pub fn is_closed(&self, part: &Part) -> Result<bool> {
        let (_, mark, _) = self.curve(part, "is_closed")?;
        let [a, b] = self.ends(part)?;
        Ok((a - b).length() <= mark.tolerance.max(golf_core::part::BASE_TOLERANCE))
    }
}

impl ModellingFace {
    /// The face's marks, in order.
    pub fn marks(&self, part: &Part) -> Result<Vec<ModellingMark>> {
        let key = self.key_at(part, "marks")?;
        part.part()
            .face_mark_keys(key)
            .iter()
            .map(|&mark| ModellingMark::new(part.part(), mark))
            .collect()
    }
}

impl Part {
    /// Every mark of the part, by face in key order, then in each face's order.
    pub fn marks(&self) -> Vec<ModellingMark> {
        let at = self.part().key();
        let ids = self
            .part()
            .tracked::<golf_core::part::Mark>()
            .collect::<std::collections::HashMap<_, _>>();
        self.part()
            .marks()
            .flat_map(|(_, keys)| keys)
            .filter_map(|key| Some(ModellingMark::restored(at, *key, *ids.get(key)?)))
            .collect()
    }

    /// Adds the parts of the curves of `chain` that lie inside `face` to it as marks, and returns
    /// them. The curves must lie on the face's surface. A curve is split where it crosses the
    /// face's loops or its other marks, which are split there too; parts outside the face or along
    /// its edges or other marks are left out. Refuses a chain with no part inside the face.
    pub fn add_mark(
        &mut self,
        face: &ModellingFace,
        chain: &crate::Chain,
    ) -> Result<Vec<ModellingMark>> {
        self.add_marks(face, &chain.sketch, "add_mark")
    }

    /// [`Self::add_mark`] with the closed curves of `sketch`, such as a circle drawn on a face.
    pub fn add_mark_sketch(
        &mut self,
        face: &ModellingFace,
        sketch: &crate::Sketch,
    ) -> Result<Vec<ModellingMark>> {
        self.add_marks(face, sketch, "add_mark_sketch")
    }

    fn add_marks(
        &mut self,
        face: &ModellingFace,
        sketch: &crate::Sketch,
        operation: &'static str,
    ) -> Result<Vec<ModellingMark>> {
        let mut key = face.key_at(self, operation)?;
        let curves = sketch.space_curves()?;
        // The pcurves of the marks made from the curves: a later curve may split them, and each
        // piece keeps its pcurve.
        let mut made = Vec::<golf_core::geometry::Pcurve>::new();
        self.edit_session(operation, &[face.debug_record_key()], |op| {
            for (curve, range) in &curves {
                let (marked, new) = golf_ops::apply_add_mark(
                    op,
                    key,
                    curve,
                    *range,
                    golf_core::part::BASE_TOLERANCE,
                )?;
                key = marked;
                let part = op.part()?;
                for mark in new {
                    made.push((**part.mark(mark)?.pcurve()).clone());
                }
            }
            Ok(())
        })?;
        self.part()
            .face_marks(key)
            .filter(|(_, mark)| made.iter().any(|p| p == &**mark.pcurve()))
            .map(|(mark, _)| ModellingMark::new(self.part(), mark))
            .collect()
    }
}
