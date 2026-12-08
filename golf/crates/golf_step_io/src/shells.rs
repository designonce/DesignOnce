/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which closed shells of a part hold which, by counting where rays cross their faces.

use golf_core::part::FaceKey;
use golf_core::part::Part;

/// Whether every edge of the faces bounds two of them, or one of them twice; `false` where the part
/// does not have one of them.
pub(crate) fn is_closed(part: &Part, faces: &[FaceKey]) -> bool {
    faces
        .iter()
        .map(|&f| part.face_record(f))
        .collect::<Result<Vec<_>, _>>()
        .is_ok_and(golf_core::geometry::closed_by_face_uses)
}

/// The faces of a solid's outer shell, and of each of its voids.
pub(crate) type FaceSolid = (Vec<FaceKey>, Vec<Vec<FaceKey>>);

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Plane;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Umm;
    use golf_core::part::BASE_TOLERANCE;
    use golf_core::part::Operation;
    use golf_spaces::Point3;

    use super::*;

    #[test]
    fn closedness_counts_only_the_supplied_face_uses_and_preserves_multiplicity() {
        let mut operation = Operation::construction().expect("new test stream");
        let mut part = operation.batch().expect("construction batch");
        let vertex = part
            .add_vertex(Point3::new(1., 0., 0.), BASE_TOLERANCE)
            .expect("the tolerance is positive");
        let curve = Arc::new(SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("the radius is positive")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let range = (Umm(0.), Umm(curve.span()));
        let edge = part
            .add_placed_edge(&curve, range, [vertex; 2], BASE_TOLERANCE)
            .expect("the vertex exists");
        part.add_placed_edge(&curve, range, [vertex; 2], BASE_TOLERANCE)
            .expect("an unused edge is permitted");
        let surface = Arc::new(Placed::new(
            Surface::Plane(Plane),
            golf_spaces::Rigid::IDENTITY,
        ));
        let faces = [false, true].map(|reversed| {
            part.add_placed_face(
                &surface,
                !reversed,
                vec![vec![golf_core::part::Coedge::new(edge, reversed)]],
                BASE_TOLERANCE,
            )
            .expect("the circular loop closes")
        });
        let result = part.materialize().expect("complete face inputs");
        let faces = faces.map(|face| result.face(face).expect("constructed face"));
        let part = operation.part().expect("materialized part");
        assert!(!is_closed(part, &[]));
        assert!(!is_closed(part, &faces[..1]));
        assert!(is_closed(part, &faces));
        assert!(is_closed(part, &[faces[0], faces[0]]));
        assert!(!is_closed(part, &[FaceKey::default()]));
    }
}
