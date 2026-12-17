/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api as api;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;

use crate::FeatureRef;
use crate::section::MAX_SECTION_PLANES;

#[derive(Clone, Debug)]
pub struct HoleGeometry {
    pub axis_origin: [f64; 3],
    pub axis_direction: [f64; 3],
    pub depth: f64,
    pub tip_length: f64,
    pub max_radius: f64,
    pub faces: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct WallGeometry {
    pub points: [[f64; 3]; 2],
    pub thickness: f64,
    pub face_axes: [Option<[f64; 3]>; 2],
    pub faces: Vec<String>,
    pub context_radius: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeatureView {
    /// Unit normal points into the kept side: n·p >= d.
    pub plane: [f64; 4],
    /// The camera looks along this vector from the removed side.
    pub view: [f64; 3],
    pub highlight: Vec<String>,
    /// [xmin, ymin, zmin, xmax, ymax, zmax].
    pub frame_box: [f64; 6],
}

#[derive(Clone, Debug, PartialEq)]
pub struct CombinedFeatureView {
    pub planes: Vec<[f64; 4]>,
    pub view: [f64; 3],
    pub highlight: Vec<String>,
    pub frame_box: [f64; 6],
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("a section view can have at most three feature planes")]
pub struct TooManyFeaturePlanes;

/// A near-parallel direction cannot define a reliable section normal.
const PARALLEL_LENGTH: f64 = 1e-6;
/// An empty axis of the frame still needs enough width for the view to be usable (millimetres).
const MIN_FRAME_MARGIN: f64 = 1.0;
/// The extra space around a hole, as a share of its widest radius.
const HOLE_MARGIN_SHARE: f64 = 0.5;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > PARALLEL_LENGTH).then(|| v.map(|c| c / length))
}

fn projected_normal(direction: [f64; 3]) -> Option<[f64; 3]> {
    [[0., 0., 1.], [1., 0., 0.], [0., 1., 0.]]
        .into_iter()
        .find_map(|world| {
            let projection = dot(world, direction);
            unit(std::array::from_fn(|i| {
                world[i] - direction[i] * projection
            }))
        })
}

fn orient(mut normal: [f64; 3]) -> [f64; 3] {
    // For a horizontal section look from above; for a vertical one prefer +X, then +Y.
    let component = [normal[2], normal[0], normal[1]]
        .into_iter()
        .find(|c| c.abs() > PARALLEL_LENGTH)
        .unwrap_or(0.);
    // The camera is on the negative side, opposite the normal.
    if component > 0. {
        normal = normal.map(|c| -c);
    }
    normal
}

fn frame(points: [[f64; 3]; 2], margin: f64) -> [f64; 6] {
    std::array::from_fn(|i| {
        let axis = i % 3;
        if i < 3 {
            points[0][axis].min(points[1][axis]) - margin
        } else {
            points[0][axis].max(points[1][axis]) + margin
        }
    })
}

pub fn view_for_feature(
    part: &api::Part,
    feature: FeatureRef<'_>,
) -> Result<FeatureView, ErrorReply> {
    view_for_owner(part, part, feature)
}

pub(crate) fn view_for_owner(
    part: &api::Part,
    owner: &api::Part,
    feature: FeatureRef<'_>,
) -> Result<FeatureView, ErrorReply> {
    let (id, view) = match feature {
        FeatureRef::Hole { info: hole, faces } => (
            hole.id.as_str(),
            hole_view(&HoleGeometry {
                axis_origin: hole.axis.origin,
                axis_direction: hole.axis.direction,
                depth: hole.depth_mm,
                tip_length: hole
                    .steps
                    .windows(2)
                    .filter_map(|steps| {
                        (steps[1].kind == "ConeTip")
                            .then(|| {
                                steps[0]
                                    .max_radius_mm
                                    .zip(steps[1].tip_angle_rad)
                                    .map(|(radius, angle)| radius / (angle / 2.).tan())
                            })
                            .flatten()
                    })
                    .next_back()
                    .unwrap_or(0.),
                max_radius: hole
                    .steps
                    .iter()
                    .filter_map(|step| step.max_radius_mm)
                    .fold(hole.diameter_mm / 2., f64::max),
                faces: faces.iter().map(ToString::to_string).collect(),
            }),
        ),
        FeatureRef::Wall { info: wall, faces } => (
            wall.id.as_str(),
            wall_view(&wall_geometry(
                part,
                owner,
                wall.nearest_points,
                wall.thickness_mm,
                faces.map(|face| face.to_string()).to_vec(),
            )?),
        ),
        FeatureRef::LocalHole(hole) => (
            "hole",
            hole_view(&HoleGeometry {
                axis_origin: hole.axis.origin().to_array(),
                axis_direction: hole.axis.direction().to_array(),
                depth: hole.depth,
                tip_length: hole
                    .sections
                    .windows(2)
                    .filter_map(|sections| {
                        (sections[1].kind == api::HoleSectionKind::ConeTip)
                            .then(|| {
                                sections[0]
                                    .max_diameter
                                    .or(sections[0].diameter)
                                    .zip(sections[1].tip_angle_radians)
                                    .map(|(diameter, angle)| diameter / 2. / (angle / 2.).tan())
                            })
                            .flatten()
                    })
                    .next_back()
                    .unwrap_or(0.),
                max_radius: hole
                    .sections
                    .iter()
                    .filter_map(|section| section.max_diameter.or(section.diameter))
                    .map(|diameter| diameter / 2.)
                    .fold(hole.diameter / 2., f64::max),
                faces: hole
                    .faces
                    .iter()
                    .map(|face| face.debug_record_key().to_string())
                    .collect(),
            }),
        ),
        FeatureRef::LocalWall(wall) => (
            "wall",
            wall_view(&wall_geometry(
                part,
                owner,
                wall.points.map(|point| point.to_array()),
                wall.thickness,
                wall.faces
                    .iter()
                    .map(|face| face.debug_record_key().to_string())
                    .collect(),
            )?),
        ),
    };
    view.ok_or_else(|| {
        ErrorReply::new(
            ErrorKind::BadRequest,
            format!("feature {id:?} has no usable section geometry; rerun features"),
        )
    })
}

fn wall_geometry(
    part: &api::Part,
    owner: &api::Part,
    points: [[f64; 3]; 2],
    thickness: f64,
    faces: Vec<String>,
) -> Result<WallGeometry, ErrorReply> {
    let mut axes = [None; 2];
    let mut radius = 0_f64;
    for (index, id) in faces.iter().enumerate() {
        let id = id
            .parse::<api::EntityId>()
            .map_err(|error| ErrorReply::new(ErrorKind::BadRequest, error.to_string()))?;
        let face = part
            .debug_face_by_record_key(&id)
            .map_err(|error| crate::model_error::with_owners(&error, &[Some(owner)]))?;
        let kind = face
            .kind(part)
            .map_err(|error| crate::model_error::with_owners(&error, &[Some(owner)]))?;
        if matches!(kind, api::SurfaceKind::Cylinder | api::SurfaceKind::Cone) {
            axes[index] = face
                .axis(part)
                .map_err(|error| crate::model_error::with_owners(&error, &[Some(owner)]))?
                .map(|axis| axis.direction().to_array());
            radius = radius.max(
                face.radius(part)
                    .map_err(|error| crate::model_error::with_owners(&error, &[Some(owner)]))?
                    .unwrap_or(0.),
            );
        }
    }
    Ok(WallGeometry {
        points,
        thickness,
        face_axes: axes,
        faces,
        context_radius: radius,
    })
}

/// Returns None for non-finite, negative or directionless geometry.
pub fn hole_view(hole: &HoleGeometry) -> Option<FeatureView> {
    let origin = hole.axis_origin;
    let direction = unit(hole.axis_direction)?;
    if !origin.iter().all(|c| c.is_finite())
        || !hole.depth.is_finite()
        || hole.depth < 0.
        || !hole.tip_length.is_finite()
        || hole.tip_length < 0.
        || !hole.max_radius.is_finite()
        || hole.max_radius < 0.
    {
        return None;
    }
    let normal = orient(projected_normal(direction)?);
    let end = std::array::from_fn(|i| origin[i] + (hole.depth + hole.tip_length) * direction[i]);
    let margin = hole.max_radius * (1. + HOLE_MARGIN_SHARE) + MIN_FRAME_MARGIN;
    let frame_box = frame([origin, end], margin);
    let distance = dot(normal, origin);
    (distance.is_finite() && frame_box.iter().all(|c| c.is_finite())).then(|| FeatureView {
        plane: [normal[0], normal[1], normal[2], distance],
        view: normal,
        highlight: hole.faces.clone(),
        frame_box,
    })
}

/// Returns None for non-finite, negative or coincident-point geometry.
pub fn wall_view(wall: &WallGeometry) -> Option<FeatureView> {
    if !wall.points.iter().flatten().all(|c| c.is_finite())
        || !wall.thickness.is_finite()
        || wall.thickness < 0.
        || !wall.context_radius.is_finite()
        || wall.context_radius < 0.
    {
        return None;
    }
    let segment = std::array::from_fn(|i| wall.points[1][i] - wall.points[0][i]);
    let direction = unit(segment)?;
    if wall
        .face_axes
        .iter()
        .flatten()
        .any(|axis| !axis.iter().all(|c| c.is_finite()))
    {
        return None;
    }
    // Of the usable face axes, choose the section most nearly horizontal; ties keep face order.
    let normal = wall
        .face_axes
        .iter()
        .flatten()
        .filter_map(|axis| unit(*axis).and_then(|axis| unit(cross(direction, axis))))
        .reduce(|best, next| {
            if best[2].abs() >= next[2].abs() {
                best
            } else {
                next
            }
        })
        .or_else(|| projected_normal(direction))?;
    let normal = orient(normal);
    // A view along the section plane alone sees parallel wall faces edge-on.
    let view = if wall.face_axes.iter().all(Option::is_none) {
        unit(std::array::from_fn(|i| normal[i] - direction[i]))?
    } else {
        normal
    };
    let midpoint = std::array::from_fn(|i| wall.points[0][i] + segment[i] / 2.);
    let margin = wall.context_radius + wall.thickness + MIN_FRAME_MARGIN;
    let frame_box = frame(wall.points, margin);
    let distance = dot(normal, midpoint);
    (distance.is_finite() && frame_box.iter().all(|c| c.is_finite())).then(|| FeatureView {
        plane: [normal[0], normal[1], normal[2], distance],
        view,
        highlight: wall.faces.clone(),
        frame_box,
    })
}

/// Keeps ordered planes and the first camera direction, and combines frames.
pub fn combine_feature_views(
    views: &[FeatureView],
) -> Result<Option<CombinedFeatureView>, TooManyFeaturePlanes> {
    if views.len() > MAX_SECTION_PLANES {
        return Err(TooManyFeaturePlanes);
    }
    let Some(first) = views.first() else {
        return Ok(None);
    };
    let planes = views.iter().map(|view| view.plane).collect();
    let highlight =
        views
            .iter()
            .flat_map(|view| &view.highlight)
            .fold(Vec::new(), |mut faces, face| {
                if !faces.contains(face) {
                    faces.push(face.clone());
                }
                faces
            });
    let frame_box = std::array::from_fn(|i| {
        let coords = views.iter().map(|view| view.frame_box[i]);
        if i < 3 {
            coords.fold(f64::INFINITY, f64::min)
        } else {
            coords.fold(f64::NEG_INFINITY, f64::max)
        }
    });
    Ok(Some(CombinedFeatureView {
        planes,
        view: first.view,
        highlight,
        frame_box,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_features_draw_the_same_sections_as_session_features() {
        const CHORD: f64 = 0.01;
        const ANGLE: f64 = 0.5;
        let mut drilled = api::Part::cuboid(10., 10., 10., None).expect("fixture block");
        drilled
            .hole(
                &[api::Location::translation(0., 0., 5.).expect("finite location")],
                1.,
                Some(3.),
            )
            .expect("fixture hole");
        let details = drilled
            .features(CHORD, ANGLE.to_degrees())
            .expect("modelled features");
        let reply = crate::FeatureAnalysis::build(&drilled, &drilled, "drilled", 1)
            .expect("session features");
        assert_eq!(details.holes.len(), 1);
        assert_eq!(reply.holes.len(), 1);
        assert_eq!(
            view_for_feature(&drilled, FeatureRef::LocalHole(&details.holes[0]))
                .expect("local hole view"),
            view_for_feature(&drilled, reply.resolve("Hole(1v1)").expect("hole"))
                .expect("session hole view")
        );

        let pocket = api::Part::cuboid(
            2.,
            2.,
            4.2,
            Some(&api::Location::translation(0., 0., 0.4).expect("finite location")),
        )
        .expect("the pocket tool moves");
        let mut recessed = api::Part::cuboid(10., 10., 5., None).expect("fixture plate");
        recessed.cut(&pocket).expect("fixture recess");
        let details = recessed
            .features(CHORD, ANGLE.to_degrees())
            .expect("modelled walls");
        let reply = crate::FeatureAnalysis::build(&recessed, &recessed, "recessed", 1)
            .expect("session walls");
        assert_eq!(details.thin_walls.len(), 1);
        assert_eq!(reply.thin_walls.len(), 1);
        assert_eq!(
            view_for_feature(&recessed, FeatureRef::LocalWall(&details.thin_walls[0]))
                .expect("local wall view"),
            view_for_feature(&recessed, reply.resolve("Wall(1v1)").expect("wall"))
                .expect("session wall view")
        );
    }

    #[test]
    fn vertical_blind_hole_uses_x_fallback_and_contains_axis() {
        let view = hole_view(&HoleGeometry {
            axis_origin: [10., -5., 0.],
            axis_direction: [0., 0., -1.],
            depth: 20.,
            tip_length: 0.,
            max_radius: 3.,
            faces: vec!["Face(1v1)".into()],
        })
        .expect("vertical bore has a section");
        assert_eq!(view.plane, [-1., 0., 0., -10.]);
        assert_eq!(view.view, [-1., 0., 0.]);
        assert_eq!(view.frame_box, [4.5, -10.5, -25.5, 15.5, 0.5, 5.5]);
        assert_eq!(view.highlight, ["Face(1v1)"]);
    }

    #[test]
    fn horizontal_bore_looks_down_from_removed_side() {
        let view = hole_view(&HoleGeometry {
            axis_origin: [-22., -90., -38.],
            axis_direction: [0., 1., 0.],
            depth: 25.,
            tip_length: 0.,
            max_radius: 4.,
            faces: vec![],
        })
        .expect("horizontal bore has a section");
        // Keeping z <= -38 removes the top half; the camera at z > -38 looks down along -Z.
        assert_eq!(view.plane, [0., 0., -1., 38.]);
        assert_eq!(view.view, [0., 0., -1.]);
        assert_eq!(view.frame_box, [-29., -97., -45., -15., -58., -31.]);
    }

    #[test]
    fn cross_bore_wall_prefers_the_top_and_frames_the_gap() {
        let wall = WallGeometry {
            points: [[-11., -89.5, -38.], [-10.83, -89.5, -38.]],
            thickness: 0.17,
            face_axes: [Some([0., 0., 1.]), Some([0., 1., 0.])],
            faces: vec!["Face(25v1)".into(), "Face(42v1)".into()],
            context_radius: 10.,
        };
        let view = wall_view(&wall).expect("cross bore wall has a section");
        assert_eq!(view.plane, [0., 0., -1., 38.]);
        assert_eq!(view.view, [0., 0., -1.]);
        let margin = 10. + 0.17 + 1.;
        assert_eq!(
            view.frame_box,
            [
                -11. - margin,
                -89.5 - margin,
                -38. - margin,
                -10.83 + margin,
                -89.5 + margin,
                -38. + margin
            ]
        );
    }

    #[test]
    fn parallel_wall_axis_uses_world_z_projection() {
        let view = wall_view(&WallGeometry {
            points: [[1., 2., 3.], [3., 2., 3.]],
            thickness: 1.,
            face_axes: [Some([1., 0., 0.]), None],
            faces: vec![],
            context_radius: 2.,
        })
        .expect("wall with a parallel face axis uses the world axes");
        assert_eq!(view.plane, [0., 0., -1., -3.]);
        assert_eq!(view.view, [0., 0., -1.]);
        assert_eq!(view.frame_box, [-3., -2., -1., 7., 6., 7.]);
    }

    #[test]
    fn planar_floor_wall_is_not_seen_edge_on() {
        let view = wall_view(&WallGeometry {
            points: [[0., 0., 0.], [0., 0., 1.]],
            thickness: 1.,
            face_axes: [None, None],
            faces: vec![],
            context_radius: 0.,
        })
        .expect("floor wall view");
        assert_eq!(view.plane, [-1., 0., 0., 0.]);
        assert_eq!(view.view, [-1., 0., -1.].map(|v| v / 2_f64.sqrt()));
    }

    #[test]
    fn degenerate_frame_axes_still_have_width() {
        let view = hole_view(&HoleGeometry {
            axis_origin: [0., 0., 0.],
            axis_direction: [0., 0., 1.],
            depth: 0.,
            tip_length: 0.,
            max_radius: 0.,
            faces: vec![],
        })
        .expect("zero depth still has a view");
        assert_eq!(view.frame_box, [-1., -1., -1., 1., 1., 1.]);
        assert_eq!(view.plane, [-1., 0., 0., 0.]);
    }

    #[test]
    fn views_combine_in_order_with_unique_faces_and_union_frame() {
        let first = hole_view(&HoleGeometry {
            axis_origin: [-22., -90., -38.],
            axis_direction: [0., 1., 0.],
            depth: 25.,
            tip_length: 0.,
            max_radius: 4.,
            faces: vec!["a".into(), "b".into()],
        })
        .expect("first bore");
        let second = hole_view(&HoleGeometry {
            axis_origin: [10., -5., 0.],
            axis_direction: [0., 0., -1.],
            depth: 20.,
            tip_length: 0.,
            max_radius: 3.,
            faces: vec!["b".into(), "c".into()],
        })
        .expect("second bore");
        let combined = combine_feature_views(&[first, second])
            .expect("two planes fit")
            .expect("views exist");
        assert_eq!(combined.planes, [[0., 0., -1., 38.], [-1., 0., 0., -10.]]);
        assert_eq!(combined.view, [0., 0., -1.]);
        assert_eq!(combined.highlight, ["a", "b", "c"]);
        assert_eq!(combined.frame_box, [-29., -97., -45., 15.5, 0.5, 5.5]);
        assert_eq!(combine_feature_views(&[]).expect("empty is valid"), None);
        assert_eq!(
            combine_feature_views(&[
                combined_to_view(),
                combined_to_view(),
                combined_to_view(),
                combined_to_view()
            ]),
            Err(TooManyFeaturePlanes)
        );
    }

    #[test]
    fn long_drill_tip_is_in_the_frame() {
        let tip_length = 10. / (10_f64.to_radians()).tan();
        let view = hole_view(&HoleGeometry {
            axis_origin: [0., 0., 0.],
            axis_direction: [0., 0., -1.],
            depth: 2.,
            tip_length,
            max_radius: 10.,
            faces: vec![],
        })
        .expect("blind hole view");
        assert_eq!(view.frame_box[2], -2. - tip_length - 16.);
    }

    fn combined_to_view() -> FeatureView {
        FeatureView {
            plane: [1., 0., 0., 0.],
            view: [1., 0., 0.],
            highlight: vec![],
            frame_box: [-1., -1., -1., 1., 1., 1.],
        }
    }
}
