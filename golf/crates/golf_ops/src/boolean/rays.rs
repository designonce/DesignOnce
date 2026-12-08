/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whether a part's faces hold a point.

use golf_spaces::Point3;

use crate::OpError;

/// Whether `walls` hold `point`; `Unsupported` where every ray from it touches a face or meets
/// its boundary.
pub(crate) fn encloses(
    walls: &golf_core::geometry::FaceWalls<'_>,
    point: &Point3,
) -> Result<bool, OpError> {
    walls.encloses(point).ok_or(OpError::Unsupported(
        "a point every ray from which touches a face or meets its boundary",
    ))
}

#[cfg(test)]
mod tests {
    use golf_core::part::FaceKey;
    use golf_spaces::Isometry3;
    use golf_spaces::Vector3;

    use super::*;
    use crate::BooleanOp;

    #[test]
    fn rays_cross_the_same_faces_through_the_shells_trees_as_through_one_tree_of_all_faces() {
        // A block with a ball cut out of its middle, an inner shell, and a rod's hole through it.
        let tolerance = golf_core::part::BASE_TOLERANCE;
        let (mut block, _) = crate::cuboid(10., 10., 10.).expect("the block is valid");
        let (mut ball, _) = crate::sphere(2.).expect("the ball is valid");
        let (mut rod, _) = crate::cylinder(1., 20.).expect("the rod is valid");
        ball.edit(|op| op.move_by(&Isometry3::translation(5., 5., 5.)))
            .expect("move ball");
        crate::boolean(&mut block, &ball, BooleanOp::Cut).expect("the ball is cut out");
        rod.edit(|op| op.move_by(&Isometry3::translation(2., 2., -5.)))
            .expect("move rod");
        crate::boolean(&mut block, &rod, BooleanOp::Cut).expect("the hole is cut");
        assert_eq!(block.shells().count(), 2);
        assert!(block.each_face_in_one_shell());
        let shells = block
            .face_walls_local(tolerance)
            .expect("the accepted part has valid cache contexts");
        assert!(block.shells().all(|(key, _)| {
            block
                .shell(key)
                .expect("the shell exists")
                .holds_face_tree()
                .expect("the context is valid")
        }));
        let all = golf_core::geometry::FaceWalls::from_prepared(
            block
                .faces()
                .map(|(key, face)| (key, face.uncached().ray_geometry_local())),
            tolerance,
        );
        let sorted = |keys: Option<Vec<FaceKey>>| {
            keys.map(|mut keys| {
                keys.sort_unstable();
                keys
            })
        };
        let at = |k: usize| -1. + 12. * k as f64 / 4.;
        let grid = (0..5).flat_map(|i| (0..5).flat_map(move |j| (0..5).map(move |k| (i, j, k))));
        for (i, j, k) in grid {
            let p = Point3::new(at(i), at(j), at(k));
            for direction in golf_core::geometry::RAY_DIRECTIONS {
                let d = Vector3::from(direction).normalize();
                assert_eq!(
                    sorted(shells.crossed(&p, &d)),
                    sorted(all.crossed(&p, &d)),
                    "{p:?} along {d:?}"
                );
            }
        }
    }
}
