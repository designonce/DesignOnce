/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The CPU renderer's drawing, from its pixels.

use golf_render::Body;
use golf_render::DVec3;
use golf_render::Direction;
use golf_render::Edge;
use golf_render::NamedView;
use golf_render::OrthoCamera;
use golf_render::Renderer;
use golf_render::Scene;
use golf_render::SectionPlane;
use golf_render::Style;
use golf_render::ThreadShade;
use golf_render::View;
use golf_render::decode_png;

/// A square of side 2 in the plane y = `y`, facing the front view, as two triangles of one face.
fn square(name: &str, y: f64, red: f32, style: Style) -> Body {
    let corners = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
    Body {
        name: name.to_owned(),
        positions: corners.map(|[x, z]| DVec3::new(x, y, z)).to_vec(),
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        triangle_faces: vec![0, 0],
        face_names: vec!["Face(1v1)".to_owned()],
        markers: Vec::new(),
        edges: Vec::new(),
        colour: [red, 0., 0.],
        face_colours: Vec::new(),
        style,
        highlighted_faces: Vec::new(),
        highlighted_edges: Vec::new(),
        threads: Vec::new(),
    }
}

/// The square with its triangles run the other way round, so that its front faces away from the
/// front view.
fn turned(mut body: Body) -> Body {
    body.triangles = body.triangles.iter().map(|&[a, b, c]| [a, c, b]).collect();
    body
}

/// A black box from -1 to 1 in x and z and from y = 0 to `depth`, its triangles anticlockwise about
/// its outside: faces -z, +z, -y (the front view's near wall), +y (its far wall), -x and +x.
fn box_body(depth: f64, style: Style) -> Body {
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
    Body {
        name: "box".to_owned(),
        positions: (0..8).map(corner).collect(),
        triangles: quads
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect(),
        triangle_faces: (0..12).map(|t| t / 2).collect(),
        face_names: (1..=6).map(|f| format!("Face({f}v1)")).collect(),
        markers: Vec::new(),
        edges: Vec::new(),
        colour: [0., 0., 0.],
        face_colours: Vec::new(),
        style,
        highlighted_faces: Vec::new(),
        highlighted_edges: Vec::new(),
        threads: Vec::new(),
    }
}

/// A pixel of the squares' front view, at 64 by 64, that is off the lines between their
/// triangles.
const INSIDE: [usize; 2] = [16, 24];
/// How far apart two pixel positions of one point, worked out two ways, may be.
const ROUNDING: f64 = 1e-9;

fn image(scene: &Scene) -> Vec<u8> {
    let view = View {
        direction: Direction::Named(NamedView::Front),
        size: (64, 64),
    };
    let images = Renderer::cpu()
        .render(scene, &[view])
        .expect("the CPU renderer draws");
    decode_png(&images[0].png).expect("a PNG").2
}

fn pixel(bodies: Vec<Body>, [x, y]: [usize; 2]) -> [u8; 4] {
    let pixels = image(&Scene {
        bodies,
        ..Scene::default()
    });
    let i = 4 * (y * 64 + x);
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn inside(bodies: Vec<Body>) -> [u8; 4] {
    pixel(bodies, INSIDE)
}

#[test]
fn a_body_behind_a_faint_one_shows_through_it_and_not_through_a_solid_one() {
    // The front view looks along +y, so the square at y = 0 is in front of the one at y = 1.
    let behind = || square("behind", 1., 1., Style::Normal);
    let faint = || square("front", 0., 0., Style::Faint);
    let solid = || square("front", 0., 0., Style::Normal);
    // The faint square is black, so it darkens what is behind it by its opacity.
    let darker = square(
        "behind",
        1.,
        1. - golf_render::look::look().faint_opacity,
        Style::Normal,
    );
    assert_eq!(inside(vec![faint(), behind()]), inside(vec![darker]));
    assert_eq!(inside(vec![solid(), behind()]), inside(vec![solid()]));
}

#[test]
fn a_faint_closed_body_mixes_in_only_its_near_wall() {
    let behind = square("behind", 1., 1., Style::Normal);
    let darker = square(
        "behind",
        1.,
        1. - golf_render::look::look().faint_opacity,
        Style::Normal,
    );
    assert_eq!(
        inside(vec![box_body(0.5, Style::Faint), behind]),
        inside(vec![darker])
    );
}

#[test]
fn a_highlighted_face_seen_from_behind_is_drawn() {
    let mut faint_box = box_body(0.5, Style::Faint);
    faint_box.highlighted_faces = vec![3];
    let mut far_wall = square("far", 0.5, 0., Style::Normal);
    far_wall.highlighted_faces = vec![0];
    let near_wall = square("near", 0., 0., Style::Faint);
    let drawn = inside(vec![faint_box]);
    assert_eq!(drawn, inside(vec![near_wall, far_wall]));
    assert_ne!(drawn, inside(vec![box_body(0.5, Style::Faint)]));
}

#[test]
fn a_face_turned_away_is_left_out_unless_highlighted_on_a_faint_body() {
    let behind = || square("behind", 1., 1., Style::Normal);
    let front = |style| square("front", 0., 0., style);
    let highlighted = |body: Body| Body {
        highlighted_faces: vec![0],
        ..body
    };
    assert_eq!(
        inside(vec![turned(front(Style::Normal)), behind()]),
        inside(vec![behind()])
    );
    assert_eq!(
        inside(vec![highlighted(turned(front(Style::Normal))), behind()]),
        inside(vec![behind()])
    );
    assert_eq!(
        inside(vec![highlighted(turned(front(Style::Faint))), behind()]),
        inside(vec![highlighted(front(Style::Faint)), behind()])
    );
}

#[test]
fn a_face_colour_replaces_the_body_colour() {
    let mut body = square("front", 0., 1., Style::Normal);
    body.colour = [1., 1., 1.];
    body.face_colours = vec![Some([1., 0., 0.])];
    let [red, green, blue, _] = inside(vec![body]);
    assert!(red > 127);
    assert!(green < 51);
    assert!(blue < 51);
}

#[test]
fn a_highlighted_face_of_a_faint_body_is_drawn_solid() {
    let highlighted = |style| {
        let mut body = square("front", 0., 0., style);
        body.highlighted_faces = vec![0];
        body
    };
    let behind = square("behind", 1., 1., Style::Normal);
    assert_eq!(
        inside(vec![highlighted(Style::Faint), behind]),
        inside(vec![highlighted(Style::Normal)])
    );
}

#[test]
fn faint_bodies_mix_in_the_same_order_whatever_the_order_of_the_bodies() {
    let front = || square("front", 0., 0., Style::Faint);
    let back = || square("back", 1., 1., Style::Faint);
    assert_eq!(inside(vec![front(), back()]), inside(vec![back(), front()]));
}

#[test]
fn a_faint_body_is_mixed_once_on_the_edge_between_its_triangles() {
    // The diagonal from (1, -1) to (-1, 1) runs through the middle pixel's centre; the other
    // diagonal does not.
    let split = |triangles| {
        let mut body = square("front", 0., 0., Style::Faint);
        body.triangles = triangles;
        body
    };
    let middle = [32, 32];
    assert_eq!(
        pixel(vec![split(vec![[0, 1, 3], [1, 2, 3]])], middle),
        pixel(vec![split(vec![[0, 1, 2], [0, 2, 3]])], middle)
    );
}

#[test]
fn an_edge_behind_a_face_is_dashed_only_when_asked_for() {
    // A line along z at x = 0, behind the front square, crossing the image from top to bottom.
    let mut behind = square("behind", 1., 1., Style::Normal);
    behind.edges = vec![Edge {
        name: "Edge(1v1)".to_owned(),
        points: vec![DVec3::new(0., 1., -1.), DVec3::new(0., 1., 1.)],
        cosmetic: false,
    }];
    let front = square("front", 0., 0., Style::Normal);
    let column = |show_hidden_edges| {
        let pixels = image(&Scene {
            bodies: vec![front.clone(), behind.clone()],
            show_hidden_edges,
            ..Scene::default()
        });
        (10..54)
            .map(move |y| pixels[4 * (y * 64 + 32)])
            .collect::<Vec<_>>()
    };
    let plain = column(false);
    let dashed = column(true);
    assert!(
        plain.iter().all(|&r| r == plain[10]),
        "no line without hidden edges"
    );
    assert!(
        dashed.iter().any(|&r| r != plain[10]),
        "dashes where they are asked for"
    );
    assert!(
        dashed.iter().any(|&r| r == plain[10]),
        "gaps between the dashes"
    );
}

#[test]
fn a_size_outside_the_limits_is_refused() {
    let view = View {
        direction: Direction::Named(NamedView::Iso),
        size: (8, 64),
    };
    assert!(Renderer::cpu().render(&Scene::default(), &[view]).is_err());
}

#[test]
fn a_camera_looking_at_a_framed_view_s_target_draws_it_where_the_framed_camera_does() {
    let scene = Scene {
        bodies: vec![square("a", 0., 1., Style::Normal)],
        ..Scene::default()
    };
    let view = View {
        direction: Direction::Named(NamedView::Iso),
        size: (64, 48),
    };
    let framed = OrthoCamera::new(&scene, view);
    let given = OrthoCamera::looking_at(
        framed.target + 7. * framed.forward,
        framed.forward,
        framed.up,
        framed.height(),
        view.size,
    );
    for p in &scene.bodies[0].positions {
        let [a, b] = [framed.project(*p), given.project(*p)];
        assert!(
            (0..3).all(|k| (a[k] - b[k]).abs() < ROUNDING),
            "{a:?} {b:?}"
        );
    }
}

fn plane(normal: [f64; 3], distance: f64) -> SectionPlane {
    SectionPlane {
        normal: DVec3::from_array(normal),
        distance,
    }
}

/// The front view of `bodies` in a section view with `planes`, at pixel `[x, y]`.
fn section_pixel(
    bodies: Vec<Body>,
    planes: Vec<SectionPlane>,
    section_ghost: bool,
    [x, y]: [usize; 2],
) -> [u8; 4] {
    let pixels = image(&Scene {
        bodies,
        section: planes,
        section_ghost,
        ..Scene::default()
    });
    let i = 4 * (y * 64 + x);
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn rgba(rgb: [f32; 3]) -> [u8; 4] {
    let [r, g, b] = rgb.map(|c| (c.clamp(0., 1.) * 255.).round() as u8);
    [r, g, b, 255]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[test]
fn a_plane_through_a_closed_body_shows_a_cap_in_the_section_colours() {
    let look = golf_render::look::look();
    // The box runs from y = 0 to 2; the plane keeps y >= 1, so the front view sees the cap at
    // y = 1. The box spans pixels 3.2 to 60.8, so pixels 3 and 4 are within the outline's two
    // pixels of the edge, and pixel 5 is not.
    let capped = |at| {
        section_pixel(
            vec![box_body(2., Style::Normal)],
            vec![plane([0., 1., 0.], 1.)],
            false,
            at,
        )
    };
    assert_eq!(capped(INSIDE), rgba(look.section_fill));
    assert_eq!(capped([4, 32]), rgba(look.section_edge));
    assert_eq!(capped([5, 32]), rgba(look.section_fill));
    assert_eq!(inside(vec![box_body(2., Style::Normal)]), BLACK);
}

#[test]
fn an_open_body_gets_no_cap() {
    let mut open = box_body(2., Style::Normal);
    // Without its -z face, the first two triangles.
    open.triangles = open.triangles.split_off(2);
    open.triangle_faces = open.triangle_faces.split_off(2);
    // Through the opening, the inside of the far wall.
    assert_eq!(
        section_pixel(vec![open], vec![plane([0., 1., 0.], 1.)], false, INSIDE),
        BLACK
    );
}

#[test]
fn two_planes_remove_only_what_is_below_both() {
    // The planes keep x >= 0 and z >= 0; the front view looks along +y with x to the right and z
    // up, so only the lower left quarter of the box is removed, through its whole depth.
    let planes = vec![plane([1., 0., 0.], 0.), plane([0., 0., 1.], 0.)];
    let at = |pixel| {
        section_pixel(
            vec![box_body(2., Style::Normal)],
            planes.clone(),
            false,
            pixel,
        )
    };
    assert_eq!(at([16, 48]), WHITE);
    assert_eq!(at([16, 16]), BLACK);
    assert_eq!(at([48, 16]), BLACK);
    assert_eq!(at([48, 48]), BLACK);
}

#[test]
fn the_ghost_of_the_removed_material_is_faint_over_the_cap() {
    let look = golf_render::look::look();
    let section = |ghost| {
        section_pixel(
            vec![box_body(2., Style::Normal)],
            vec![plane([0., 1., 0.], 1.)],
            ghost,
            INSIDE,
        )
    };
    // The ghost's near wall is black, so it darkens the cap by the faint opacity.
    let faint = look.section_fill.map(|c| c + (0. - c) * look.faint_opacity);
    assert_eq!(section(true), rgba(faint));
    assert_eq!(section(false), rgba(look.section_fill));
}

#[test]
fn a_thread_on_a_face_is_lit_as_if_its_ridges_had_flanks() {
    // A thread of pitch 0.5 on the square, about an axis along z behind it, whose ridge crosses the
    // square's middle line at z = 0, and plain above z = 0.5. The light is above the viewer, so
    // the flank above a ridge, which faces up, is lighter than the face, and the one below darker.
    let mut threaded = square("square", 0., 0.5, Style::Normal);
    threaded.threads = vec![ThreadShade {
        faces: vec![0],
        origin: DVec3::new(0., 1., 0.),
        axis: DVec3::Z,
        x: -DVec3::Y,
        pitch: 0.5,
        starts: 1,
        left_hand: false,
        phase: 0.,
        extent: [-1., 0.5],
        external: true,
    }];
    let view = View {
        direction: Direction::Named(NamedView::Front),
        size: (64, 64),
    };
    let scene = |body: Body| Scene {
        bodies: vec![body],
        ..Scene::default()
    };
    let camera = OrthoCamera::new(&scene(threaded.clone()), view);
    let red = |body: Body, z: f64| {
        let [x, y, _] = camera.project(DVec3::new(0., 0., z));
        let pixels = image(&scene(body));
        pixels[4 * (y as usize * 64 + x as usize)]
    };
    let plain = |z| red(square("square", 0., 0.5, Style::Normal), z);
    assert!(red(threaded.clone(), 0.11) > plain(0.11));
    assert!(red(threaded.clone(), -0.11) < plain(-0.11));
    // The crest at z = 0 and the root at z = 0.25 are flat.
    assert_eq!(red(threaded.clone(), 0.), plain(0.));
    assert_eq!(red(threaded.clone(), 0.25), plain(0.25));
    // Above the thread's extent the face is plain.
    assert_eq!(red(threaded, 0.61), plain(0.61));
}
