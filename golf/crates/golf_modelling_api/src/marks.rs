/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Marks: curves on faces that bound nothing.

use golf_core::geometry::Umm;
use golf_spaces::Point3;

use crate::EntityId;
use crate::ModelError;
use crate::Part;
use crate::Result;
use crate::topology::ModellingFace;
use crate::topology::failed;

/// A curve on a face that bounds nothing: it is in none of the face's loops, so the face's area,
/// mass, mesh and edges do not include it. A mark is named by its face and its place in the
/// face's marks, which an operation on the part may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModellingMark {
    face: ModellingFace,
    index: usize,
}

impl ModellingMark {
    pub(crate) fn new(face: ModellingFace, index: usize) -> Self {
        Self { face, index }
    }

    /// The face the mark is on.
    pub fn face(&self) -> ModellingFace {
        self.face
    }

    /// Its place in the face's marks.
    pub fn index(&self) -> usize {
        self.index
    }

    /// Its id, such as `Mark(Face(3v1), 0)`, which names it in records.
    pub fn id(&self) -> EntityId {
        EntityId::mark(self.face.key(), self.index as u32)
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
        self.face.view(part, operation)?;
        let kernel = part.part();
        let key = self.face.key();
        let mark = kernel
            .face_marks(key)
            .get(self.index)
            .cloned()
            .ok_or_else(|| ModelError::invalid(operation, "the face has no such mark"))?;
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
        self.view(part, "marks")?;
        Ok((0..part.part().face_marks(self.key()).len())
            .map(|i| ModellingMark::new(*self, i))
            .collect())
    }
}

impl Part {
    /// Every mark of the part, by face in key order.
    pub fn marks(&self) -> Vec<ModellingMark> {
        let at = self.part().key();
        self.part()
            .marks()
            .flat_map(|(face, marks)| {
                (0..marks.len()).map(move |i| ModellingMark::new(ModellingFace::new(at, face), i))
            })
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
        face.view(self, operation)?;
        let mut key = face.key();
        let curves = sketch.space_curves()?;
        // The pcurves of the marks made from the curves: a later curve may split them, and each
        // piece keeps its pcurve.
        let mut made = Vec::<golf_core::geometry::Pcurve>::new();
        self.edit_session(operation, &[face.id()], |op| {
            for (curve, range) in &curves {
                let (marked, new) = golf_ops::apply_add_mark(
                    op,
                    key,
                    curve,
                    *range,
                    golf_core::part::BASE_TOLERANCE,
                )?;
                key = marked;
                let marks = op.part()?.face_marks(key);
                made.extend(new.iter().map(|&i| (**marks[i].pcurve()).clone()));
            }
            Ok(())
        })?;
        let at = self.part().key();
        Ok(self
            .part()
            .face_marks(key)
            .iter()
            .enumerate()
            .filter(|(_, mark)| made.iter().any(|p| p == &**mark.pcurve()))
            .map(|(i, _)| ModellingMark::new(ModellingFace::new(at, key), i))
            .collect())
    }
}
