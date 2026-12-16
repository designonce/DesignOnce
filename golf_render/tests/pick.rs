/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Picks replayed from the scenes and cameras the CPU renderer draws with, checked against its
//! pixels.

use std::collections::BTreeMap;

use golf_render::Body;
use golf_render::DVec3;
use golf_render::Direction;
use golf_render::Edge;
use golf_render::NamedView;
use golf_render::Renderer;
use golf_render::Scene;
use golf_render::SectionPlane;
use golf_render::Style;
use golf_render::View;
use golf_render::decode_png;
use golf_render::look::look;
use golf_render::pick::Entity;
use golf_render::pick::Kind;
use golf_render::pick::Options;
use golf_render::pick::PickCamera;
use golf_render::pick::PickError;
use golf_render::pick::PickImage;
use golf_render::pick::Picker;
use golf_render::pick::Query;
use golf_render::pick::Recipe;
use golf_render::pick::Region;
use golf_render::pick::Tile;
use golf_render::pick::Vertex;
use golf_render::pick::assign;
use golf_render::pick::pick;
use golf_render::pick::tile_at;
use golf_render::sheet;

/// How far a picked point may be from where it is worked out another way, in millimetres.
const ROUNDING: f64 = 1e-9;

/// A box from -1 to 1 in x and z and from y = 0 to `depth`, its triangles anticlockwise about its
/// outside: faces -z, +z, -y (the front view's near wall), +y (its far wall), -x and +x, each in
/// its own colour.
fn box_body(name: &str, depth: f64, style: Style) -> Body {
    let corner = |i: u32| {
        DVec3::new(
            f64::from(i & 1) * 2. - 1.,
            f64::from(i >> 1 & 1) * depth,
            f64::from(i >> 2 & 1) * 2. - 1.,
        )
    };
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let colours = [
        [1., 0., 0.],
        [0., 1., 0.],
        [0., 0., 1.],
        [1., 1., 0.],
        [0., 1., 1.],
        [1., 0., 1.],
    ];
    Body {
        name: name.to_owned(),
        positions: (0..8).map(corner).collect(),
        triangles: quads
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect(),
        triangle_faces: (0..12).map(|t| t / 2).collect(),
        face_names: (1..=6).map(|f| format!("Face({f}v1)")).collect(),
        markers: Vec::new(),
        edges: Vec::new(),
        colour: [0.5, 0.5, 0.5],
        face_colours: colours.map(Some).to_vec(),
        style,
        highlighted_faces: Vec::new(),
        highlighted_edges: Vec::new(),
        threads: Vec::new(),
    }
}

/// The box moved by `offset`.
fn moved(mut body: Body, offset: DVec3) -> Body {
    body.positions.iter_mut().for_each(|p| *p += offset);
    body
}

fn edge(points: &[[f64; 3]], cosmetic: bool) -> Edge {
    Edge {
        name: "Edge(1v1)".to_owned(),
        points: points.iter().map(|&p| DVec3::from_array(p)).collect(),
        cosmetic,
    }
}

fn view(direction: Direction, size: (u32, u32)) -> View {
    View { direction, size }
}

fn iso(size: (u32, u32)) -> View {
    view(Direction::Named(NamedView::Iso), size)
}

fn front(size: (u32, u32)) -> View {
    view(Direction::Named(NamedView::Front), size)
}

fn scene(bodies: Vec<Body>) -> Scene {
    Scene {
        bodies,
        ..Scene::default()
    }
}

fn picker(scene: &Scene, view: View) -> Picker<'_> {
    Picker::new(
        scene,
        &PickCamera::cpu(scene, view),
        view.size,
        Recipe::cpu(scene, view),
    )
    .expect("the CPU camera replays")
}

/// The RGBA pixels the CPU renderer draws the view with.
fn drawn(scene: &Scene, view: View) -> Vec<[u8; 4]> {
    let images = Renderer::cpu()
        .render(scene, &[view])
        .expect("the CPU renderer draws");
    let (_, _, pixels) = decode_png(&images[0].png).expect("a PNG");
    pixels
        .chunks_exact(4)
        .map(|p| [p[0], p[1], p[2], p[3]])
        .collect()
}

fn background() -> [u8; 4] {
    let [r, g, b] = look().background.map(|c| (c * 255.).round() as u8);
    [r, g, b, 255]
}

/// Checks that each pixel the picker finds a face at has the one colour the renderer draws that
/// face with, a different one for each face, and that the others are the background.
fn assert_mask_matches(scene: &Scene, view: View) -> usize {
    let mask = picker(scene, view).face_mask();
    let pixels = drawn(scene, view);
    let mut colours = BTreeMap::<(usize, u32), [u8; 4]>::new();
    for (i, (face, pixel)) in mask.iter().zip(&pixels).enumerate() {
        match face {
            None => assert_eq!(*pixel, background(), "pixel {i} shows something"),
            Some(face) => {
                let colour = *colours.entry(*face).or_insert(*pixel);
                assert_eq!(colour, *pixel, "pixel {i} of {face:?}");
            }
        }
    }
    let distinct = colours.values().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(distinct.len(), colours.len(), "{colours:?}");
    colours.len()
}

#[test]
fn the_faces_picked_at_each_pixel_are_those_the_cpu_renderer_draws_there() {
    // From the iso view, three faces of each box show, one partly hidden by the nearer box.
    let mut far = moved(
        box_body("far", 1., Style::Normal),
        DVec3::new(1.5, 1.5, 0.5),
    );
    far.face_colours = far
        .face_colours
        .iter()
        .map(|c| c.map(|c| c.map(|k| 0.3 + 0.4 * k)))
        .collect();
    let bodies = vec![box_body("near", 2., Style::Normal), far];
    let shown = assert_mask_matches(&scene(bodies.clone()), iso((96, 80)));
    assert_eq!(shown, 6);
    assert_eq!(assert_mask_matches(&scene(bodies), front((64, 64))), 2);
}

#[test]
fn a_section_cap_hides_what_is_behind_it_and_is_not_picked() {
    let mut cut = scene(vec![box_body("box", 2., Style::Normal)]);
    // Keeps y >= 1: the front view sees the cap at y = 1, not the far wall.
    cut.section = vec![SectionPlane {
        normal: DVec3::Y,
        distance: 1.,
    }];
    let view = front((64, 64));
    let picker = picker(&cut, view);
    assert_eq!(picker.face_at([32, 32]), Ok(None));
    let through = picker.through([32, 32]).expect("inside the tile");
    // The ray crosses the far wall only: the near wall is cut away, and caps are not faces.
    assert_eq!(
        through
            .iter()
            .map(|h| (h.face, h.occluded))
            .collect::<Vec<_>>(),
        vec![(3, true)]
    );
    let pixels = drawn(&cut, view);
    let [r, g, b] = look().section_fill.map(|c| (c * 255.).round() as u8);
    assert_eq!(pixels[32 * 64 + 32], [r, g, b, 255]);
}

#[test]
fn a_faint_face_in_front_is_picked_and_an_area_counts_what_shows_through_it() {
    let bodies = vec![
        box_body("glass", 0.5, Style::Faint),
        moved(
            box_body("behind", 1., Style::Normal),
            DVec3::new(0., 2., 0.),
        ),
    ];
    let scene = scene(bodies);
    let picker = picker(&scene, front((64, 64)));
    let hit = picker
        .face_at([20, 30])
        .expect("inside the tile")
        .expect("a face");
    assert_eq!((hit.body, hit.face, hit.faint), (0, 2, true));
    assert!((hit.point.y - 0.).abs() < ROUNDING, "{}", hit.point);
    let region = Region::Box {
        min: [20., 30.],
        max: [22., 31.],
    };
    let found = picker.region(region, Kind::Face).expect("a small area");
    // The faint box draws only its near wall; the solid box behind shows through it. Each comes
    // with the sample nearest the area's middle where it is drawn, and whether it is faint there.
    let summary = found
        .iter()
        .map(|c| (c.entity, c.samples, c.faint, c.point.map(|p| p.y)))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![
            (Entity::Face { body: 0, face: 2 }, 2, true, Some(0.)),
            (Entity::Face { body: 1, face: 2 }, 2, false, Some(2.)),
        ]
    );
}

#[test]
fn a_ray_crosses_each_face_once_in_order_even_on_the_line_between_two_triangles() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let picker = picker(&scene, front((64, 64)));
    // The middle pixel's centre is on the near and far walls' diagonals.
    for pixel in [[32, 32], [10, 50]] {
        let through = picker.through(pixel).expect("inside the tile");
        let faces = through
            .iter()
            .map(|h| (h.face, h.front, h.occluded))
            .collect::<Vec<_>>();
        assert_eq!(faces, vec![(2, true, false), (3, false, true)], "{pixel:?}");
        assert!(through[0].depth < through[1].depth);
    }
}

#[test]
fn an_edge_is_picked_near_where_it_is_drawn_and_not_where_a_face_hides_it() {
    let mut body = box_body("box", 1., Style::Normal);
    body.edges = vec![
        // Along the near wall's middle, seen.
        edge(&[[0., 0., -1.], [0., 0., 1.]], false),
        // Along the far wall's middle, hidden by the near wall.
        edge(&[[0.5, 1., -1.], [0.5, 1., 1.]], false),
        // A thread's end, drawn but not topology.
        edge(&[[-0.5, 0., -1.], [-0.5, 0., 1.]], true),
    ];
    let scene = scene(vec![body]);
    let view = front((64, 64));
    let picker = picker(&scene, view);
    let x = |p: [f64; 3]| picker.pixel_of(DVec3::from_array(p)).expect("in front")[0];
    let near = x([0., 0., 0.]);
    let hit = picker
        .edge_near([near as u32 + 3, 20], 6.)
        .expect("inside the tile")
        .expect("an edge");
    assert_eq!(hit.entity, Entity::Edge { body: 0, edge: 0 });
    assert!((hit.distance - (near.floor() + 3.5 - near)).abs() < ROUNDING);
    assert_eq!(picker.edge_near([near as u32 + 8, 20], 6.), Ok(None));
    let hidden = x([0.5, 1., 0.]) as u32;
    assert_eq!(picker.edge_near([hidden, 20], 2.), Ok(None));
    let thread = x([-0.5, 0., 0.]) as u32;
    assert_eq!(picker.edge_near([thread, 20], 2.), Ok(None));
    let found = picker
        .region(
            Region::Circle {
                centre: [near, 32.],
                radius: 4.,
            },
            Kind::Edge,
        )
        .expect("a small area");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].entity, Entity::Edge { body: 0, edge: 0 });
}

#[test]
fn a_piece_of_an_edge_a_section_cuts_names_the_whole_edge() {
    let mut body = box_body("box", 2., Style::Normal);
    body.edges = vec![
        edge(&[[1., 0., 1.], [1., 2., 1.]], false),
        edge(&[[-1., 0., 1.], [-1., 2., 1.]], false),
    ];
    let mut cut = scene(vec![body]);
    cut.section = vec![SectionPlane {
        normal: DVec3::Y,
        distance: 1.,
    }];
    // From above, the second edge runs down the image's left side, half of it kept.
    let view = view(Direction::Named(NamedView::Top), (64, 64));
    let picker = picker(&cut, view);
    let at = |p: [f64; 3]| {
        picker
            .pixel_of(DVec3::from_array(p))
            .expect("in front")
            .map(|c| c as u32)
    };
    let kept = at([-1., 1.5, 1.]);
    let hit = picker
        .edge_near(kept, 2.)
        .expect("inside")
        .expect("an edge");
    assert_eq!(hit.entity, Entity::Edge { body: 0, edge: 1 });
    assert!(hit.point.y >= 1. - ROUNDING, "{}", hit.point);
    let removed = at([-1., 0.5, 1.]);
    assert_eq!(picker.edge_near(removed, 2.), Ok(None));
}

#[test]
fn a_vertex_is_an_end_of_an_edge_or_an_isolated_point() {
    let mut body = box_body("box", 1., Style::Normal);
    body.edges = vec![edge(&[[-1., 0., -1.], [1., 0., -1.]], false)];
    body.markers = vec![golf_render::PointMarker {
        name: "Vertex(9v1)".to_owned(),
        position: DVec3::new(0., -0.5, 0.),
    }];
    let scene = scene(vec![body]);
    let picker = picker(&scene, front((64, 64)));
    let at = |p: [f64; 3]| {
        picker
            .pixel_of(DVec3::from_array(p))
            .expect("in front")
            .map(|c| c as u32)
    };
    let end = picker
        .vertex_near(at([1., 0., -1.]), 3.)
        .expect("inside")
        .expect("a vertex");
    assert_eq!(
        end.entity,
        Entity::Vertex {
            body: 0,
            vertex: Vertex::EdgeEnd { edge: 0, end: 1 }
        }
    );
    let marker = picker
        .vertex_near(at([0., -0.5, 0.]), 3.)
        .expect("inside")
        .expect("a vertex");
    assert_eq!(
        marker.entity,
        Entity::Vertex {
            body: 0,
            vertex: Vertex::Marker(0)
        }
    );
    let [x, y] = at([0., -0.5, 0.]).map(f64::from);
    let around = Region::Circle {
        centre: [x + 0.5, y + 0.5],
        radius: 3.,
    };
    let found = picker.region(around, Kind::Vertex).expect("a small area");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].entity, marker.entity);
    assert_eq!(found[0].point, Some(DVec3::new(0., -0.5, 0.)));
}

#[test]
fn a_perspective_camera_picks_what_it_looks_at() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    // Three.js's camera at y = -5 looking along +y with z up, and a 40 degree field of view.
    let view = glam::DMat4::from_cols(
        glam::DVec4::new(1., 0., 0., 0.),
        glam::DVec4::new(0., 0., -1., 0.),
        glam::DVec4::new(0., 1., 0., 0.),
        glam::DVec4::new(-0.2, -0.1, -5., 1.),
    );
    let (near, far) = (0.1, 100.);
    let f = 1. / 20f64.to_radians().tan();
    let projection = glam::DMat4::from_cols(
        glam::DVec4::new(f, 0., 0., 0.),
        glam::DVec4::new(0., f, 0., 0.),
        glam::DVec4::new(0., 0., (far + near) / (near - far), -1.),
        glam::DVec4::new(0., 0., 2. * far * near / (near - far), 0.),
    );
    let camera = PickCamera {
        view: view.to_cols_array(),
        projection: projection.to_cols_array(),
    };
    let picker = Picker::new(
        &scene,
        &camera,
        (64, 64),
        Recipe::cinema(vec![false], vec![Vec::new()]),
    )
    .expect("a camera");
    let hit = picker.face_at([32, 32]).expect("inside").expect("a face");
    assert_eq!(hit.face, 2);
    let at = picker.pixel_of(hit.point).expect("in front");
    assert!(
        (at[0] - 32.5).abs() < 1e-6 && (at[1] - 32.5).abs() < 1e-6,
        "{at:?}"
    );
    assert!((hit.depth - 5.).abs() < 1e-6, "{}", hit.depth);
    let through = picker.through([32, 32]).expect("inside");
    assert_eq!(
        through.iter().map(|h| h.face).collect::<Vec<_>>(),
        vec![2, 3]
    );
    // A corner pixel misses the box.
    assert_eq!(picker.face_at([0, 0]), Ok(None));
}

#[test]
fn each_tile_of_a_sheet_replays_its_own_view() {
    let scene = scene(vec![box_body("box", 2., Style::Normal)]);
    let views = [
        front((48, 40)),
        iso((48, 40)),
        view(Direction::Named(NamedView::Top), (48, 40)),
    ];
    let images = Renderer::cpu().render(&scene, &views).expect("draws");
    let png = sheet(&images, 2).expect("tiles");
    let (width, _, pixels) = decode_png(&png).expect("a PNG");
    let tiles = views
        .iter()
        .enumerate()
        .map(|(i, &v)| Tile {
            rect: [(i % 2) as u32 * 48, (i / 2) as u32 * 40, 48, 40],
            camera: PickCamera::cpu(&scene, v),
        })
        .collect::<Vec<_>>();
    // The padding right of the last tile is in no tile.
    assert_eq!(tile_at(&tiles, [60, 50]), None);
    assert_eq!(tile_at(&tiles, [48, 0]), Some((1, [0, 0])));
    assert_eq!(tile_at(&tiles, [47, 39]), Some((0, [47, 39])));
    for (i, v) in views.iter().enumerate() {
        let picker = Picker::new(&scene, &tiles[i].camera, v.size, Recipe::cpu(&scene, *v))
            .expect("replays");
        let mask = picker.face_mask();
        let mut colours = BTreeMap::new();
        for y in 0..40 {
            for x in 0..48 {
                let (gx, gy) = (tiles[i].rect[0] + x, tiles[i].rect[1] + y);
                assert_eq!(tile_at(&tiles, [gx, gy]), Some((i, [x, y])));
                let k = 4 * (gy * width + gx) as usize;
                let pixel = [pixels[k], pixels[k + 1], pixels[k + 2], pixels[k + 3]];
                match mask[(y * 48 + x) as usize] {
                    None => assert_eq!(pixel, background(), "tile {i} at {x}, {y}"),
                    Some(face) => {
                        let colour = *colours.entry(face).or_insert(pixel);
                        assert_eq!(colour, pixel, "tile {i} at {x}, {y}");
                    }
                }
            }
        }
    }
}

#[test]
fn pixels_and_areas_outside_their_limits_are_refused() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let picker = picker(&scene, front((64, 64)));
    assert_eq!(
        picker.face_at([64, 0]),
        Err(PickError::Outside {
            x: 64,
            y: 0,
            width: 64,
            height: 64
        })
    );
    let nan = Region::Circle {
        centre: [f64::NAN, 1.],
        radius: 1.,
    };
    assert_eq!(picker.region(nan, Kind::Face), Err(PickError::Region));
    // Clamped to the tile, a huge box looks at its 4096 pixels.
    let everything = Region::Box {
        min: [-1e9, -1e9],
        max: [1e9, 1e9],
    };
    assert!(picker.region(everything, Kind::Face).is_ok());
    let flat = PickCamera {
        view: [0.; 16],
        projection: [0.; 16],
    };
    assert!(matches!(
        Picker::new(
            &scene,
            &flat,
            (8, 8),
            Recipe::cinema(vec![false], vec![Vec::new()])
        ),
        Err(PickError::Camera)
    ));
}

/// An image of `views` of `scene` drawn by the CPU renderer as a sheet of `columns`, with its
/// tiles, and its pixels.
/// The tiles of an image with how each was drawn, its size and its RGBA pixels.
type TiledImage = (Vec<(Tile, Recipe)>, (u32, u32), Vec<u8>);

fn sheet_image(scene: &Scene, views: &[View], columns: usize) -> TiledImage {
    let images = Renderer::cpu().render(scene, views).expect("draws");
    let png = sheet(&images, columns).expect("tiles");
    let (w, h, rgba) = decode_png(&png).expect("a PNG");
    let tiles = views
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let tile = Tile {
                rect: [
                    (i % columns) as u32 * v.size.0,
                    (i / columns) as u32 * v.size.1,
                    v.size.0,
                    v.size.1,
                ],
                camera: PickCamera::cpu(scene, v),
            };
            (tile, Recipe::cpu(scene, v))
        })
        .collect();
    (tiles, (w, h), rgba)
}

fn rgb(rgba: &[u8], width: u32, [x, y]: [u32; 2]) -> [u8; 3] {
    let i = 4 * (y * width + x) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

#[test]
fn a_pick_colours_the_face_it_finds_over_the_original_image_and_nothing_else() {
    // Two placements of one box, side by side.
    let scene = scene(vec![
        box_body("left", 1., Style::Normal),
        moved(box_body("right", 1., Style::Normal), DVec3::new(3., 0., 0.)),
    ]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((96, 48))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let picker = Picker::new(
        &scene,
        &image.tiles[0].0.camera,
        (96, 48),
        image.tiles[0].1.clone(),
    )
    .expect("replays");
    let at = |p: [f64; 3]| {
        picker
            .pixel_of(DVec3::from_array(p))
            .expect("in front")
            .map(|c| c as u32)
    };
    let (left, right) = (at([0., 0., 0.]), at([3., 0., 0.]));
    let point = |at| Query::Point {
        at,
        kind: Kind::Face,
        tolerance: None,
    };
    let queries = [
        point(left),
        point(right),
        point([left[0] + 1, left[1]]),
        point([0, 0]),
    ];
    let output = pick(&image, &queries, &Options::default()).expect("picks");
    let hits = output
        .groups
        .iter()
        .map(|g| g.hits.clone())
        .collect::<Vec<_>>();
    assert_eq!(hits[0][0].entity, Entity::Face { body: 0, face: 2 });
    assert_eq!(hits[1][0].entity, Entity::Face { body: 1, face: 2 });
    // One colour for one face in one placement, another for the other placement.
    assert_eq!(hits[0][0].colour, hits[2][0].colour);
    assert_ne!(hits[0][0].colour, hits[1][0].colour);
    assert!(hits[3].is_empty());
    let (w, h, overview) = decode_png(&output.overview).expect("a PNG");
    assert_eq!((w, h), size);
    assert_ne!(rgb(&overview, w, left), rgb(&rgba, w, left));
    assert_eq!(rgb(&overview, w, [0, 0]), rgb(&rgba, w, [0, 0]));
    // Each face's middle is mixed with its colour, the same over the face.
    let mixed = rgb(&overview, w, left);
    assert_eq!(rgb(&overview, w, [left[0] + 3, left[1] + 2]), mixed);
    assert!(output.through.is_none() && output.through_tiles.is_empty());
}

#[test]
fn a_face_query_with_a_tolerance_takes_the_nearest_pixel_showing_a_face() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((64, 64))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    // The box spans 90% of the image, from 3.2 pixels in: the first column whose centre it covers
    // is three pixels right of the image's first.
    let query = |tolerance| Query::Point {
        at: [0, 32],
        kind: Kind::Face,
        tolerance,
    };
    let output = pick(
        &image,
        &[query(None), query(Some(5.)), query(Some(1.))],
        &Options::default(),
    )
    .expect("picks");
    assert!(output.groups[0].hits.is_empty());
    let snapped = &output.groups[1].hits[0];
    assert_eq!(snapped.entity, Entity::Face { body: 0, face: 2 });
    assert_eq!(snapped.distance, Some(3.));
    assert!(output.groups[2].hits.is_empty());
}

#[test]
fn a_through_pick_views_each_crossing_up_to_the_cap() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((40, 40)), iso((40, 40))], 2);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let queries = [
        Query::Through { at: [20, 20] },
        Query::Through { at: [61, 20] },
    ];
    let capped = Options {
        through_tiles: 3,
        ..Options::default()
    };
    let output = pick(&image, &queries, &capped).expect("picks");
    let front = &output.groups[0].hits;
    assert_eq!(
        front
            .iter()
            .map(|h| (h.entity, h.front))
            .collect::<Vec<_>>(),
        vec![
            (Entity::Face { body: 0, face: 2 }, Some(true)),
            (Entity::Face { body: 0, face: 3 }, Some(false))
        ]
    );
    let iso_hits = output.groups[1].hits.len();
    assert!(iso_hits >= 2, "{iso_hits}");
    assert_eq!(output.through_tiles.len(), 3);
    assert_eq!(output.omitted_through_tiles, 2 + iso_hits - 3);
    assert_eq!(
        (front[0].through_tile, front[1].through_tile),
        (Some(0), Some(1))
    );
    assert_eq!(output.groups[1].hits[0].through_tile, Some(2));
    assert_eq!(output.groups[1].hits[1].through_tile, None);
    let tile = output.through_tiles[1];
    assert_eq!(
        (tile.query, tile.hit, tile.rect[2], tile.rect[3]),
        (0, 1, 40, 40)
    );
    let (w, h, sheet) = decode_png(output.through.as_ref().expect("a sheet")).expect("a PNG");
    // Each view has a caption 14 pixels high below it.
    assert_eq!((w, h), (2 * 40 + 4, 2 * (40 + 14) + 4));
    // The far wall's view shows it, in its colour, through the faded near wall: unlike the
    // near wall's view at the same pixel.
    let near = rgb(&sheet, w, [10, 10]);
    let far = rgb(&sheet, w, [tile.rect[0] + 10, tile.rect[1] + 10]);
    assert_ne!(near, far);
}

#[test]
fn an_area_finds_every_face_showing_in_it_in_each_tile_it_reaches() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (tiles, size, rgba) = sheet_image(&scene, &[iso((48, 48)), iso((48, 48))], 2);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    // A box over the boundary between the tiles, and a circle round the iso view's middle.
    let queries = [
        Query::Box {
            min: [20, 0],
            max: [72, 48],
            kind: Kind::Face,
        },
        Query::Circle {
            at: [24, 24],
            radius: 6.,
            kind: Kind::Face,
        },
    ];
    let output = pick(&image, &queries, &Options::default()).expect("picks");
    let tiles_hit = output.groups[0]
        .hits
        .iter()
        .map(|h| h.tile)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(tiles_hit, [0, 1].into());
    let faces = output.groups[1]
        .hits
        .iter()
        .map(|h| h.entity)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(faces.len(), 3, "{faces:?}");
    assert!(
        output.groups[1]
            .hits
            .iter()
            .all(|h| h.samples.is_some_and(|s| s > 0))
    );
}

#[test]
fn queries_outside_the_image_are_refused_before_any_runs() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((32, 32))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let outside = Query::Through { at: [32, 0] };
    assert_eq!(
        pick(&image, &[outside], &Options::default()),
        Err(PickError::OutsideImage { x: 32, y: 0 })
    );
    let empty = Query::Box {
        min: [4, 4],
        max: [4, 8],
        kind: Kind::Face,
    };
    assert_eq!(
        pick(&image, &[empty], &Options::default()),
        Err(PickError::Region)
    );
    let short = PickImage {
        rgba: &rgba[4..],
        ..image
    };
    assert_eq!(
        pick(&short, &[], &Options::default()),
        Err(PickError::Pixels)
    );
}

#[test]
fn colours_differ_for_every_entity_and_most_for_neighbours() {
    let face = |face: u32| Entity::Face { body: 0, face };
    // Many more entities than the palette, packed close together.
    let places = (0..200)
        .map(|i| (face(i), [f64::from(i % 20) * 3., f64::from(i / 20) * 3.]))
        .collect::<Vec<_>>();
    let colours = assign(&places);
    assert_eq!(colours.len(), 200);
    let distinct = colours.values().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(distinct.len(), 200);
    // The second of two neighbours does not get a colour close to the first's.
    let pair = assign(&[(face(0), [0., 0.]), (face(1), [1., 0.])]);
    let [a, b] = [pair[&face(0)], pair[&face(1)]].map(|c| c.map(i32::from));
    let apart = (0..3).map(|k| (a[k] - b[k]).abs()).sum::<i32>();
    assert!(apart > 200, "{a:?} {b:?}");
    // The same entity found twice keeps one colour, and the result does not change between runs.
    let twice = assign(&[
        (face(0), [0., 0.]),
        (face(1), [9., 0.]),
        (face(0), [50., 50.]),
    ]);
    assert_eq!(twice.len(), 2);
    assert_eq!(
        twice,
        assign(&[
            (face(0), [0., 0.]),
            (face(1), [9., 0.]),
            (face(0), [50., 50.])
        ])
    );
}

/// The index of the largest of a colour's channels.
fn strongest(c: [u8; 3]) -> usize {
    (0..3).max_by_key(|&k| c[k]).expect("three channels")
}

#[test]
fn a_through_view_shows_all_of_a_hidden_face_and_the_overview_is_seen_through() {
    // A grey plate, so a picked face's colour stands out. From the iso view the ray through the
    // top face's middle leaves through the bottom face, hidden behind it.
    let mut body = box_body("plate", 2., Style::Normal);
    body.face_colours = Vec::new();
    body.positions.iter_mut().for_each(|p| p.z *= 0.25);
    let scene = scene(vec![body]);
    let view = iso((64, 64));
    let (tiles, size, rgba) = sheet_image(&scene, &[view], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let picker = picker(&scene, view);
    let top = picker
        .pixel_of(DVec3::new(0., 1., 0.25))
        .expect("in front")
        .map(|c| c as u32);
    let output = pick(&image, &[Query::Through { at: top }], &Options::default()).expect("picks");
    let hits = &output.groups[0].hits;
    assert_eq!(
        hits.iter().map(|h| h.entity).collect::<Vec<_>>(),
        vec![
            Entity::Face { body: 0, face: 1 },
            Entity::Face { body: 0, face: 0 }
        ]
    );
    let (w, _, sheet) = decode_png(output.through.as_ref().expect("a sheet")).expect("a PNG");
    let bottom = output.through_tiles[1];
    // Across the bottom face, not only near the crossing, its view shows it in its colour.
    for p in [
        [0.8, 0.2, -0.25],
        [-0.8, 1.8, -0.25],
        [0.8, 1.8, -0.25],
        [-0.8, 0.2, -0.25],
    ] {
        let at = picker
            .pixel_of(DVec3::from_array(p))
            .expect("in front")
            .map(|c| c as u32);
        let pixel = rgb(&sheet, w, [bottom.rect[0] + at[0], bottom.rect[1] + at[1]]);
        assert_eq!(
            strongest(pixel),
            strongest(hits[1].colour),
            "at {p:?}: {pixel:?}"
        );
        assert_ne!(pixel[0], pixel[2], "at {p:?}: {pixel:?}");
    }
    // The overview shows the hidden face through the top one: unlike the original, where the
    // box is grey there, a picked colour shows.
    let (ow, _, overview) = decode_png(&output.overview).expect("a PNG");
    let inside = picker
        .pixel_of(DVec3::new(0.5, 1.5, 0.25))
        .expect("in front")
        .map(|c| c as u32);
    let original = rgb(&rgba, ow, inside);
    assert_eq!((original[0], original[1]), (original[1], original[2]));
    assert_ne!(rgb(&overview, ow, inside), original);
}

#[test]
fn the_through_sheet_stops_short_of_its_pixel_budget_and_counts_what_it_leaves_out() {
    // A wide tile above a tall one: a sheet of their two views would need cells of 4000 by 4000.
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (wide, tall) = (front((4000, 64)), front((64, 4000)));
    let tile = |rect, view| {
        (
            Tile {
                rect,
                camera: PickCamera::cpu(&scene, view),
            },
            Recipe::cpu(&scene, view),
        )
    };
    let size = (4000, 4064);
    let rgba = vec![255; 4000 * 4064 * 4];
    let image = PickImage {
        scene: &scene,
        size,
        tiles: vec![tile([0, 0, 4000, 64], wide), tile([0, 64, 64, 4000], tall)],
        rgba: &rgba,
    };
    let queries = [
        Query::Through { at: [2000, 32] },
        Query::Through { at: [32, 2064] },
    ];
    let output = pick(&image, &queries, &Options::default()).expect("picks");
    // Each ray crosses the near and far walls; only the wide tile's first view fits, with a
    // second wide one: 2 by 1 cells of 4000 by 4000 would be over the budget.
    let hits = output
        .groups
        .iter()
        .map(|g| g.hits.len())
        .collect::<Vec<_>>();
    assert_eq!(hits, vec![2, 2]);
    assert_eq!(output.through_tiles.len(), 2);
    assert_eq!(output.omitted_through_tiles, 2);
    let (w, h, _) = decode_png(output.through.as_ref().expect("a sheet")).expect("a PNG");
    assert!(u64::from(w) * u64::from(h) <= golf_render::pick::MAX_THROUGH_PIXELS);
    assert!(
        output.groups[1]
            .hits
            .iter()
            .all(|h| h.through_tile.is_none())
    );
    let many = vec![Query::Through { at: [0, 0] }; golf_render::pick::MAX_QUERIES + 1];
    assert_eq!(
        pick(&image, &many, &Options::default()),
        Err(PickError::TooManyQueries {
            queries: golf_render::pick::MAX_QUERIES + 1
        })
    );
}

/// The side of a cylinder of radius 1 about z, from z = -1 to 1, as `sides` flat strips of one
/// face, open at its ends, its triangles anticlockwise about its outside.
fn tube(sides: u32) -> Body {
    let corner = |i: u32, z: f64| {
        let angle = std::f64::consts::TAU * f64::from(i) / f64::from(sides);
        DVec3::new(angle.cos(), angle.sin(), z)
    };
    let positions = (0..sides)
        .flat_map(|i| [corner(i, -1.), corner(i, 1.)])
        .collect::<Vec<_>>();
    let triangles = (0..sides)
        .flat_map(|i| {
            let j = (i + 1) % sides;
            let (a, b, c, d) = (2 * i, 2 * j, 2 * j + 1, 2 * i + 1);
            [[a, b, c], [a, c, d]]
        })
        .collect::<Vec<_>>();
    let mut body = box_body("tube", 1., Style::Normal);
    body.triangle_faces = vec![0; triangles.len()];
    body.positions = positions;
    body.triangles = triangles;
    body.face_names = vec!["Face(1v1)".to_owned()];
    body.face_colours = Vec::new();
    body
}

#[test]
fn the_exit_view_of_a_curved_face_shows_its_far_side_and_the_entry_view_its_near_side() {
    let scene = scene(vec![tube(32)]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((64, 64))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let output = pick(
        &image,
        &[Query::Through { at: [32, 32] }],
        &Options::default(),
    )
    .expect("picks");
    let hits = &output.groups[0].hits;
    let crossings = hits
        .iter()
        .map(|h| (h.entity, h.front, h.point.map(|p| p.y.round())))
        .collect::<Vec<_>>();
    let face = Entity::Face { body: 0, face: 0 };
    assert_eq!(
        crossings,
        vec![(face, Some(true), Some(-1.)), (face, Some(false), Some(1.))]
    );
    let (w, _, sheet) = decode_png(output.through.as_ref().expect("a sheet")).expect("a PNG");
    let [entry, exit] = [0, 1].map(|k| output.through_tiles[k].rect);
    // Below the rings, the entry view shows the near side solid, the exit view the far side with
    // the near side faded over it.
    let at = |rect: [u32; 4], [x, y]: [u32; 2]| rgb(&sheet, w, [rect[0] + x, rect[1] + y]);
    for p in [[32, 48], [20, 40]] {
        assert_ne!(at(entry, p), at(exit, p), "at {p:?}");
    }
    // The views mark the crossing with rings of different sizes: 5 and 8 pixels out.
    assert_ne!(at(entry, [32, 37]), at(exit, [32, 37]));
}

#[test]
fn a_vertex_above_any_section_plane_is_kept_and_one_below_all_of_them_is_not() {
    let mut body = box_body("box", 1., Style::Normal);
    body.edges = vec![edge(&[[-1., 0., -1.], [1., 0., -1.]], false)];
    body.markers = vec![golf_render::PointMarker {
        name: "Vertex(9v1)".to_owned(),
        position: DVec3::new(0.5, -0.5, -0.5),
    }];
    let mut cut = scene(vec![body]);
    // Keeps x >= 0 and z >= 0: removes only what is below both.
    cut.section = vec![
        SectionPlane {
            normal: DVec3::X,
            distance: 0.,
        },
        SectionPlane {
            normal: DVec3::Z,
            distance: 0.,
        },
    ];
    let picker = picker(&cut, front((64, 64)));
    let at = |p: [f64; 3]| {
        picker
            .pixel_of(DVec3::from_array(p))
            .expect("in front")
            .map(|c| c as u32)
    };
    let vertex = |p| {
        picker
            .vertex_near(at(p), 2.)
            .expect("inside")
            .map(|h| h.entity)
    };
    // Above x = 0 only.
    assert_eq!(
        vertex([1., 0., -1.]),
        Some(Entity::Vertex {
            body: 0,
            vertex: Vertex::EdgeEnd { edge: 0, end: 1 }
        })
    );
    assert_eq!(
        vertex([0.5, -0.5, -0.5]),
        Some(Entity::Vertex {
            body: 0,
            vertex: Vertex::Marker(0)
        })
    );
    // Below both.
    assert_eq!(vertex([-1., 0., -1.]), None);
}

#[test]
fn cinema_draws_a_cut_body_from_both_sides_even_when_faint() {
    let mut cut = scene(vec![box_body("box", 1., Style::Faint)]);
    // Keeps y >= 0.5: the near wall is cut away and the far wall shows its inside.
    cut.section = vec![SectionPlane {
        normal: DVec3::Y,
        distance: 0.5,
    }];
    let view = front((64, 64));
    let camera = PickCamera::cpu(&cut, view);
    let replay = |recipe| {
        Picker::new(&cut, &camera, view.size, recipe)
            .expect("replays")
            .face_at([32, 32])
            .expect("inside")
            .map(|h| (h.face, h.faint))
    };
    // The CPU renderer draws a faint body's faces from the front only.
    assert_eq!(replay(Recipe::cpu(&cut, view)), None);
    assert_eq!(
        replay(Recipe::cinema(vec![true], vec![Vec::new()])),
        Some((3, true))
    );
    assert_eq!(replay(Recipe::cinema(vec![false], vec![Vec::new()])), None);
}

/// The CPU renderer's mix of `colour` over `under`, as a pick's overview mixes it.
fn mixed(under: [u8; 3], colour: [u8; 3]) -> [u8; 3] {
    [0, 1, 2].map(|k| {
        let (u, o) = (f32::from(under[k]), f32::from(colour[k]));
        (u + (o - u) * 0.55).round() as u8
    })
}

#[test]
fn an_area_overview_shows_a_solid_behind_a_faint_cover() {
    let scale = |mut body: Body, by: f64, offset: DVec3| {
        body.positions.iter_mut().for_each(|p| {
            *p = DVec3::new(p.x * by, p.y, p.z * by) + offset;
        });
        body
    };
    let cover = box_body("cover", 0.5, Style::Faint);
    let small = scale(
        box_body("small", 0.5, Style::Normal),
        0.3,
        DVec3::new(0., 2., 0.),
    );
    let scene = scene(vec![cover, small]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((64, 64))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let area = Query::Box {
        min: [4, 4],
        max: [60, 60],
        kind: Kind::Face,
    };
    let output = pick(&image, &[area], &Options::default()).expect("picks");
    let hits = &output.groups[0].hits;
    let solid = hits
        .iter()
        .find(|h| h.entity == Entity::Face { body: 1, face: 2 })
        .expect("the solid behind the cover");
    let cover = hits
        .iter()
        .find(|h| h.entity == Entity::Face { body: 0, face: 2 })
        .expect("the cover");
    assert!(cover.faint && !solid.faint);
    let (w, _, overview) = decode_png(&output.overview).expect("a PNG");
    // Inside the small box's image, both colours show: the small face's at most pixels, the
    // cover's at some.
    let shows = |colour| {
        (28..36u32)
            .flat_map(|y| (28..36u32).map(move |x| [x, y]))
            .filter(|&p| rgb(&overview, w, p) == mixed(rgb(&rgba, w, p), colour))
            .count()
    };
    let (small, covering) = (shows(solid.colour), shows(cover.colour));
    assert!(small > covering && covering > 0, "{small} {covering}");
}

#[test]
fn a_ray_through_many_plates_lists_every_crossing_and_bounds_its_views() {
    let plates = (0..100)
        .map(|i| {
            moved(
                box_body("plate", 0.01, Style::Normal),
                DVec3::new(0., 0.05 * f64::from(i), 0.),
            )
        })
        .collect();
    let scene = scene(plates);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((32, 32))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let output = pick(
        &image,
        &[Query::Through { at: [16, 16] }],
        &Options::default(),
    )
    .expect("picks");
    assert_eq!(output.groups[0].hits.len(), 200);
    assert_eq!(output.through_tiles.len(), 12);
    assert_eq!(output.omitted_through_tiles, 188);
}

#[test]
fn tiles_no_query_reaches_are_not_replayed() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (mut tiles, size, rgba) = sheet_image(&scene, &[front((32, 32)), front((32, 32))], 2);
    // The second tile's camera cannot be replayed: a pick that does not reach it still works.
    tiles[1].0.camera = PickCamera {
        view: [0.; 16],
        projection: [0.; 16],
    };
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let queries = [
        Query::Point {
            at: [16, 16],
            kind: Kind::Face,
            tolerance: None,
        },
        Query::Box {
            min: [0, 0],
            max: [32, 32],
            kind: Kind::Face,
        },
    ];
    let output = pick(&image, &queries, &Options::default()).expect("picks");
    assert_eq!(output.groups[0].hits.len(), 1);
    let reaching = Query::Through { at: [40, 16] };
    assert_eq!(
        pick(&image, &[reaching], &Options::default()),
        Err(PickError::Camera)
    );
}

#[test]
fn colours_for_five_thousand_entities_are_given_quickly_and_neighbours_differ() {
    let face = |face: u32| Entity::Face { body: 0, face };
    let places = (0..5000)
        .map(|i| (face(i), [f64::from(i % 100) * 4., f64::from(i / 100) * 4.]))
        .collect::<Vec<_>>();
    let start = std::time::Instant::now();
    let colours = assign(&places);
    assert_eq!(colours.len(), 5000);
    for i in 0..5000 {
        if i % 100 != 99 {
            assert_ne!(colours[&face(i)], colours[&face(i + 1)], "{i}");
        }
        if i + 100 < 5000 {
            assert_ne!(colours[&face(i)], colours[&face(i + 100)], "{i}");
        }
    }
    // All at one point, as a whole-frame box gives them without points.
    let together = (0..5000).map(|i| (face(i), [0., 0.])).collect::<Vec<_>>();
    assert_eq!(assign(&together).len(), 5000);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_thin_strip_behind_a_faint_cover_shows_in_an_area_overview_wherever_it_lies() {
    for shift in [0., 1.] {
        // One pixel spans 2.2 / 64 millimetres: a diagonal strip about a pixel wide, at y = 2.
        let pixel = 2.2 / 64.;
        let offset = shift * pixel;
        let ends = [[-0.8, -0.8], [0.8, 0.8]];
        let side = [pixel * 0.6, -pixel * 0.6];
        let corner =
            |e: [f64; 2], s: f64| DVec3::new(e[0] + offset + s * side[0], 2., e[1] + s * side[1]);
        let mut strip = box_body("strip", 1., Style::Normal);
        strip.positions = vec![
            corner(ends[0], -1.),
            corner(ends[0], 1.),
            corner(ends[1], 1.),
            corner(ends[1], -1.),
        ];
        // Facing the front view: anticlockwise seen from -y.
        strip.triangles = vec![[0, 1, 2], [0, 2, 3]];
        strip.triangle_faces = vec![0, 0];
        strip.face_names = vec!["Face(1v1)".to_owned()];
        strip.face_colours = Vec::new();
        let cover = box_body("cover", 0.5, Style::Faint);
        let scene = scene(vec![cover, strip]);
        let (tiles, size, rgba) = sheet_image(&scene, &[front((64, 64))], 1);
        let image = PickImage {
            scene: &scene,
            size,
            tiles,
            rgba: &rgba,
        };
        let area = Query::Box {
            min: [2, 2],
            max: [62, 62],
            kind: Kind::Face,
        };
        let output = pick(&image, &[area], &Options::default()).expect("picks");
        let hit = output.groups[0]
            .hits
            .iter()
            .find(|h| h.entity == Entity::Face { body: 1, face: 0 })
            .expect("the strip");
        let (w, h, overview) = decode_png(&output.overview).expect("a PNG");
        let coloured = (0..h)
            .flat_map(|y| (0..w).map(move |x| [x, y]))
            .filter(|&p| {
                let c = rgb(&overview, w, p);
                c == mixed(rgb(&rgba, w, p), hit.colour)
                    || c == hit.colour.map(|v| (f32::from(v) * 0.5).round() as u8)
            })
            .count();
        // The strip covers about 47 pixels along the diagonal; most show its colour.
        assert!(coloured >= 25, "shift {shift}: {coloured}");
    }
}

#[test]
fn cinema_caps_each_solid_owner_and_not_a_sheet() {
    let mut cut = scene(vec![box_body("box", 2., Style::Normal)]);
    cut.section = vec![SectionPlane {
        normal: DVec3::Y,
        distance: 1.,
    }];
    let view = front((64, 64));
    let camera = PickCamera::cpu(&cut, view);
    let replay = |recipe| {
        Picker::new(&cut, &camera, view.size, recipe)
            .expect("replays")
            .face_at([32, 32])
            .expect("inside")
            .map(|h| h.face)
    };
    // As a solid, the cut shows a cap; as a sheet of the same faces, the far wall's inside.
    assert_eq!(
        replay(Recipe::cinema(
            vec![true],
            vec![std::iter::once(0..12).collect()]
        )),
        None
    );
    assert_eq!(
        replay(Recipe::cinema(vec![true], vec![Vec::new()])),
        Some(3)
    );
    assert_eq!(replay(Recipe::cpu(&cut, view)), None);
}

#[test]
fn each_through_view_is_captioned_with_its_place_and_depth() {
    let scene = scene(vec![box_body("box", 1., Style::Normal)]);
    let (tiles, size, rgba) = sheet_image(&scene, &[front((64, 64))], 1);
    let image = PickImage {
        scene: &scene,
        size,
        tiles,
        rgba: &rgba,
    };
    let output = pick(
        &image,
        &[Query::Through { at: [32, 32] }],
        &Options::default(),
    )
    .expect("picks");
    let (w, h, sheet) = decode_png(output.through.as_ref().expect("a sheet")).expect("a PNG");
    assert_eq!(h, 64 + 14);
    // The caption's pixels are dark, below each view, and differ between the views.
    let caption = |left: u32| {
        (64..h)
            .flat_map(|y| (left..left + 64).map(move |x| [x, y]))
            .filter(|&p| rgb(&sheet, w, p) != [255, 255, 255])
            .collect::<Vec<_>>()
    };
    let rects = output
        .through_tiles
        .iter()
        .map(|t| t.rect)
        .collect::<Vec<_>>();
    let (first, second) = (caption(rects[0][0]), caption(rects[1][0]));
    assert!(!first.is_empty());
    let shifted = second
        .iter()
        .map(|p| [p[0] - rects[1][0], p[1]])
        .collect::<Vec<_>>();
    assert_ne!(first, shifted);
}
