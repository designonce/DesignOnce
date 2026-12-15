/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

pub use golf_ops::FaceChange;

use crate::ModelError;
use crate::ModellingFace;
use crate::Part;
use crate::Result;

/// A group of faces of two parts that lie on the same surfaces, from [`Part::match_faces`], and how
/// they changed.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceMatch {
    /// How the faces of the first part became those of the second.
    pub change: FaceChange,
    /// First this part, then the other, each in face-key order.
    pub faces: [Vec<ModellingFace>; 2],
}

impl Part {
    /// Every face of both parts, grouped where faces lie on the same surfaces, with how each group
    /// changed from this part to `other`. Both parts are read where they are placed now.
    ///
    /// Faces on one surface, within `tolerance` or the larger of their own tolerances, whose boxes
    /// overlap, are the same. Groups come in the order of this part's faces, then this part's faces
    /// alone, then `other`'s. `tolerance` is a [`Tolerance`](golf_spaces::Tolerance) or a number of
    /// millimetres; [`Tolerance::Default`](golf_spaces::Tolerance::Default) is
    /// [`BASE_TOLERANCE`](golf_core::part::BASE_TOLERANCE), or the rounding of both parts' largest
    /// coordinate where that is larger.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `tolerance` is not positive
    ///   and finite.
    /// - [`Failed`](crate::ErrorKind::Failed) where a face cannot be read.
    pub fn match_faces(
        &self,
        other: &Part,
        tolerance: impl golf_spaces::IntoTolerance,
    ) -> Result<Vec<FaceMatch>> {
        let tolerance = tolerance
            .into_tolerance()
            .map_err(|e| ModelError::invalid("match_faces", e.to_string()))?;
        let parts = [self.part(), other.part()];
        let size = parts.iter().try_fold(0_f64, |size, part| {
            let bounds = part
                .bounds()
                .map_err(|e| crate::topology::failed("match_faces", e))?;
            Ok::<_, ModelError>(
                size.max(bounds.map_or(0., |b| golf_spaces::rounding::size_of([b.min, b.max]))),
            )
        })?;
        let tolerance = tolerance.resolve(golf_core::part::BASE_TOLERANCE, size);
        let mut mapping = golf_ops::Mapping::new();
        mapping
            .fill_within(parts[0], parts[1], tolerance)
            .map_err(|error| crate::topology::failed("match_faces", error))?;
        mapping
            .match_faces(parts.map(golf_core::part::Part::view))
            .map_err(|e| crate::topology::failed("match_faces", e))?
            .into_iter()
            .map(|m| {
                let [a, b] = m.faces;
                Ok(FaceMatch {
                    change: m.change,
                    faces: [
                        a.into_iter()
                            .map(|key| ModellingFace::new(parts[0], key))
                            .collect::<Result<_>>()?,
                        b.into_iter()
                            .map(|key| ModellingFace::new(parts[1], key))
                            .collect::<Result<_>>()?,
                    ],
                })
            })
            .collect()
    }
}
