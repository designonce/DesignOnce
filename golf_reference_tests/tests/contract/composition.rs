/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

/// A fork of `part` whose batch is `edit`, and the map of the edit.
fn edited(
    part: &Part,
    edit: impl FnOnce(&mut golf::part::Batch<'_>) -> Result<(), golf::part::OperationError>,
) -> (Part, golf::part::ChangeMap) {
    let mut fork = part.fork().expect("an editable copy").0;
    let (_, changes) = fork
        .edit(|operation| {
            let mut batch = operation.batch()?;
            edit(&mut batch)?;
            batch.materialize()?;
            Ok::<_, golf::part::OperationError>(())
        })
        .expect("the edit accepts");
    (fork, changes)
}

#[test]
fn face_colour_uses_the_selected_part_without_changing_shared_records() {
    const RED: golf::geometry::Colour = golf::geometry::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    const BLUE: golf::geometry::Colour = golf::geometry::Colour {
        red: 0.,
        green: 0.,
        blue: 1.,
        alpha: Some(0.5),
    };
    let part = cube();
    let key = part.faces().next().expect("the cube has faces").0;
    let record = |part: &Part, key| part.face_handle(key).expect("the face exists").pointer;
    let [(left, _), (right, _)] =
        [RED, BLUE].map(|colour| edited(&part, |batch| batch.set_colour(Some(colour))));
    let shared = record(&left, key);
    assert!(Arc::ptr_eq(&shared, &record(&right, key)));
    let left_view = left.face(key).expect("the left face exists");
    let right_view = right.face(key).expect("the right face exists");
    assert_eq!(left_view.colour_or_part(), Ok(Some(RED)));
    assert_eq!(right_view.colour_or_part(), Ok(Some(BLUE)));
    assert_eq!(left_view.area(), right_view.area());
    let (own, changes) = edited(&right, |batch| {
        let face = batch.face(key)?;
        batch.set_face_colour(face, Some(RED))
    });
    let coloured = changes
        .face(key)
        .expect("the map is of the right part")
        .expect("the face remains");
    assert!(Arc::ptr_eq(&shared, &record(&own, coloured)));
    assert_eq!(
        own.face(coloured)
            .expect("the coloured face exists")
            .colour_or_part(),
        Ok(Some(RED))
    );
    assert_eq!(left.own_face_colour(key), None);
    let mut coloured = part.fork().expect("editable cube").0;
    coloured
        .edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_colour(Some(RED))?;
            batch.materialize()?;
            Ok::<_, golf::part::OperationError>(())
        })
        .expect("the part colour accepts");
    let coloured = Arc::new(coloured);
    assert_eq!(
        coloured
            .face(key)
            .expect("the face exists")
            .colour_or_part(),
        Ok(Some(RED))
    );
    assert_eq!(coloured.face_colour(key), Some(RED));
    assert_eq!(coloured.face_colour(FaceKey::default()), Some(RED));
}

/// A sheet of one cylinder face of radius 1 about the z axis, from z = 0 to 1, whose loop runs
/// round its bottom circle, up its seam, back round its top circle and down the seam. Returns the
/// part, the face and the seam.
fn seamed_band() -> (Part, FaceKey, EdgeKey) {
    use golf::geometry::Circle;
    use golf::geometry::Curve;
    use golf::geometry::Line;
    use golf::geometry::Umm;
    use golf::part::BASE_TOLERANCE;
    use golf::spaces::Point3;
    use golf::spaces::Vector3;
    let mut operation =
        golf::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let [low, high] = [Point3::X, Point3::new(1., 0., 1.)].map(|point| {
        batch
            .add_vertex(point, BASE_TOLERANCE)
            .expect("the tolerance is valid")
    });
    let mut edge = |curve, placement, length, ends| {
        let curve = batch.add_free_curve(Arc::new(curve)).expect("a free curve");
        batch
            .add_edge(
                curve,
                placement,
                (Umm(0.), Umm(length)),
                ends,
                BASE_TOLERANCE,
            )
            .expect("the curve bounds an edge")
    };
    let [bottom, top] = [0., 1.].map(|z| {
        let (circle, placement) = Circle::from_centre(
            &Point3::new(0., 0., z),
            &Point3::new(1., 0., z),
            &Vector3::Y,
            std::f64::consts::TAU,
        )
        .expect("a whole circle");
        let end = if z == 0. { low } else { high };
        edge(
            Curve::Circle(circle),
            placement,
            std::f64::consts::TAU,
            [end, end],
        )
    });
    let (line, placement) =
        Line::between(&Point3::X, &Point3::new(1., 0., 1.)).expect("the ends differ");
    let seam = edge(Curve::Line(line), placement, 1., [low, high]);
    let (cylinder, placement) =
        golf::geometry::Cylinder::about(Point3::ZERO, Vector3::Z, Vector3::X, 1.)
            .expect("a cylinder");
    let surface = batch
        .add_surface(Arc::new(Surface::Cylinder(cylinder)))
        .expect("a cylinder surface");
    let face = batch
        .add_face(
            surface,
            placement,
            true,
            vec![
                [(bottom, false), (seam, false), (top, true), (seam, true)]
                    .map(|(edge, reversed)| golf::part::Coedge::new(edge, reversed))
                    .to_vec(),
            ],
            BASE_TOLERANCE,
        )
        .expect("the loop closes");
    let shell = batch.add_shell(vec![face]).expect("sheet shell");
    batch.add_sheet(shell, None).expect("sheet");
    let result = batch.materialize().expect("the band has valid structure");
    let face = result.face(face).expect("the face was installed");
    let seam = result.edge(seam).expect("the seam was installed");
    (operation.commit().expect("the band accepts").0, face, seam)
}

#[test]
fn edge_use_counts_follow_adjacency_and_preserve_seam_multiplicity() {
    let uses = |part: &Part, edge| part.edge(edge).expect("the edge exists").uses();
    let part = cube();
    let (edge, _) = part.edges().next().expect("the cube has edges");
    assert_eq!(
        part.edge_faces(edge)
            .expect("the cube has the edge")
            .iter()
            .copied()
            .collect::<Vec<_>>()
            .len(),
        2
    );
    assert_eq!(uses(&part, edge), Ok(2));

    let (band, wall, seam) = seamed_band();
    assert_eq!(
        band.edge_faces(seam)
            .expect("the band has the seam")
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [wall]
    );
    assert_eq!(uses(&band, seam), Ok(2));

    let corners = [
        golf::spaces::Point3::ZERO,
        golf::spaces::Point3::X,
        golf::spaces::Point3::new(1., 1., 0.),
        golf::spaces::Point3::Y,
    ];
    let (sheet, _) = sheet(&[(&corners, true)]);
    let (boundary, _) = sheet.edges().next().expect("the sheet has edges");
    assert_eq!(uses(&sheet, boundary), Ok(1));
}

#[test]
fn vertex_incident_faces_match_forward_topology() {
    let part = cube();
    let vertex = part.vertices().next().expect("the cube has vertices").0;
    let expected = part
        .faces()
        .filter_map(|(key, face)| {
            face.loops()
                .iter()
                .flatten()
                .any(|coedge| coedge.edge.ends().contains(&vertex))
                .then_some(key)
        })
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 3);
    let view = part.vertex_query(vertex).expect("the vertex exists");
    assert_eq!(view.incident_faces(), Ok(expected));
}

#[test]
fn coedges_preserve_direction_and_return_every_use_of_a_seam_edge() {
    let part = cube();
    let (_, view) = part.faces().next().expect("the cube has a face");
    let mut record = view.clone();
    let forward = record.loops[0][0].clone();
    let mut backward = forward.clone();
    backward.reversed = !forward.reversed;
    assert!(std::ptr::eq(forward.start(), backward.end()));
    assert!(std::ptr::eq(forward.end(), backward.start()));
    record.update(|inputs| inputs.loops[0].push(backward));
    let uses = record.coedges(forward.edge.key).collect::<Vec<_>>();
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0].reversed, forward.reversed);
    assert_eq!(uses[1].reversed, !forward.reversed);
    assert_eq!(record.coedges(EdgeKey::default()).count(), 0);
}
