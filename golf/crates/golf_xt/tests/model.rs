/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The model contract in CONTRACT.md, on hand-written XT text.

use std::f64::consts::FRAC_PI_2;
use std::f64::consts::PI;
use std::f64::consts::TAU;

use golf_xt::XtFile;
use golf_xt::model::BodyId;
use golf_xt::model::BodyType;
use golf_xt::model::CurveId;
use golf_xt::model::EdgeId;
use golf_xt::model::FaceId;
use golf_xt::model::FaceSide;
use golf_xt::model::IssueKind;
use golf_xt::model::LoopKind;
use golf_xt::model::Model;
use golf_xt::model::Part;
use golf_xt::model::RegionKind;
use golf_xt::model::Sense;
use golf_xt::model::SurfaceId;
use golf_xt::model::consistency;
use golf_xt::model::consistency::CheckOptions;
use golf_xt::model::consistency::Entity;
use golf_xt::model::consistency::Measure;

/// How far a point evaluated in closed form at unit size may be from its expected value.
const ROUNDING: f64 = 1e-14;

/// One field of a node in the text format.
#[derive(Clone, Copy)]
enum F {
    I(i64),
    P(u32),
    R(f64),
    V([f64; 3]),
    C(char),
    /// An unset real or vector.
    Null,
    L(bool),
}

/// Builds the node data of a text XT file written with the base schema.
#[derive(Default)]
struct Xt {
    nodes: String,
}

impl Xt {
    fn fields(&mut self, fields: &[F]) {
        for f in fields {
            let text = match *f {
                F::I(v) => format!("{v} "),
                F::P(v) => format!("{v} "),
                F::R(v) => format!("{v:?} "),
                F::V([x, y, z]) => format!("{x:?} {y:?} {z:?} "),
                F::C(c) => c.to_string(),
                F::Null => "?".to_owned(),
                F::L(b) => if b { "T" } else { "F" }.to_owned(),
            };
            self.nodes.push_str(&text);
        }
    }

    fn node(&mut self, code: u16, index: u32, fields: &[F]) {
        self.nodes.push_str(&format!("{code} {index} "));
        self.fields(fields);
    }

    /// A node of a variable-length type: `length` is the length of its last field.
    fn var_node(&mut self, code: u16, length: usize, index: u32, fields: &[F]) {
        self.nodes.push_str(&format!("{code} {length} {index} "));
        self.fields(fields);
    }

    fn text(&self) -> String {
        let version = ": TRANSMIT FILE created by modeller version 1300000";
        let schema = "SCH_1300000_13006";
        let stream = format!(
            "T{} {version}{} {schema}0 {}1 0 ",
            version.len(),
            schema.len(),
            self.nodes
        );
        records(&stream)
    }
}

/// `stream` as Parasolid writes it: records of 80 characters, a space that would end one moved
/// to the start of the next.
fn records(stream: &str) -> String {
    let mut out = String::new();
    let mut line = String::new();
    for c in stream.chars() {
        if line.len() == 80 {
            let kept = line.trim_end_matches(' ');
            let moved = line.len() - kept.len();
            out.push_str(kept);
            out.push('\n');
            line = " ".repeat(moved);
        }
        line.push(c);
    }
    out.push_str(&line);
    out.push('\n');
    out
}

fn parse(text: &str) -> XtFile {
    XtFile::parse(text.as_bytes()).expect("the fixture reads to its terminator")
}

/// What to change in [`box_text`]'s box.
#[derive(Clone, Copy, Default)]
struct BoxOptions {
    /// Give the first face a plane whose normal points inwards, with sense `-`.
    reversed_plane: bool,
    /// Give the first face sense `-`, which contradicts its loop.
    wrong_face_sense: bool,
    /// Point the first fin's edge at a plane.
    fin_edge_is_plane: bool,
    /// Make the first face the next back face after itself.
    face_chain_loops: bool,
    /// Give the first fin no forward fin, so its loop's ring does not close.
    loop_ring_cut: bool,
}

const BOX: [f64; 3] = [0.01, 0.02, 0.03];

/// Node indices of [`box_text`]'s entities.
const BODY: u32 = 1;
const FIRST_FACE: u32 = 6;
const FIRST_PLANE: u32 = 18;
const FIRST_EDGE: u32 = 24;
const FIRST_LINE: u32 = 36;
const FIRST_VERTEX: u32 = 48;
const FIRST_POINT: u32 = 56;
const FIRST_FIN: u32 = 64;

/// A solid box from the origin to [`BOX`], with outward plane normals, as XT text.
fn box_text(options: BoxOptions) -> String {
    let corner = |k: usize| [0, 1, 2].map(|d| if (k >> d) & 1 == 1 { BOX[d] } else { 0.0 });
    let unit = |d: usize| {
        let mut e = [0.0; 3];
        e[d] = 1.0;
        e
    };
    // Edges join corners that differ in one bit, from the lower corner.
    let edges: Vec<(usize, usize, usize)> = (0..8)
        .flat_map(|k| {
            (0..3)
                .filter(move |d| (k >> d) & 1 == 0)
                .map(move |d| (k, k | (1 << d), d))
        })
        .collect();
    let edge_of = |a: usize, b: usize| {
        edges
            .iter()
            .position(|&(s, e, _)| (s, e) == (a, b) || (s, e) == (b, a))
            .expect("corners of a face share an edge")
    };
    // Faces: axis d at side s, corners anticlockwise seen from outside.
    let faces: Vec<(usize, usize, [usize; 4])> = (0..3)
        .flat_map(|d| (0..2).map(move |s| (d, s)))
        .map(|(d, s)| {
            let (d1, d2) = ((d + 1) % 3, (d + 2) % 3);
            let at = |p: usize, q: usize| (s << d) | (p << d1) | (q << d2);
            let mut ring = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
            if s == 0 {
                ring.reverse();
            }
            (d, s, ring)
        })
        .collect();
    // Fin 4 f + k runs from corner k to corner k + 1 of face f.
    let fin_index = |f: usize, k: usize| FIRST_FIN + (4 * f + k) as u32;
    let fins: Vec<(usize, usize, usize, Sense)> = faces
        .iter()
        .enumerate()
        .flat_map(|(f, &(_, _, ring))| {
            (0..4).map(move |k| {
                let (a, b) = (ring[k], ring[(k + 1) % 4]);
                (f, a, b, a)
            })
        })
        .map(|(f, a, b, from)| {
            let e = edge_of(a, b);
            let sense = if edges[e].0 == from {
                Sense::Positive
            } else {
                Sense::Negative
            };
            (f, e, b, sense)
        })
        .collect();
    let sense_char = |s: Sense| if s == Sense::Positive { '+' } else { '-' };
    let mut xt = Xt::default();
    use F::*;
    xt.node(
        12,
        BODY,
        &[
            I(100),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            R(1000.0),
            R(1e-8),
            P(0),
            P(0),
            P(0),
            I(1),
            P(0),
            I(1),
            I(1),
            P(5),
            P(FIRST_PLANE),
            P(FIRST_LINE),
            P(FIRST_POINT),
            P(2),
            P(FIRST_EDGE),
            P(FIRST_VERTEX),
        ],
    );
    xt.node(19, 2, &[I(2), P(0), P(BODY), P(3), P(0), P(4), C('V')]);
    xt.node(19, 3, &[I(3), P(0), P(BODY), P(0), P(2), P(5), C('S')]);
    xt.node(
        13,
        4,
        &[
            I(4),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(2),
            P(FIRST_FACE),
        ],
    );
    xt.node(
        13,
        5,
        &[
            I(5),
            P(0),
            P(BODY),
            P(0),
            P(FIRST_FACE),
            P(0),
            P(0),
            P(3),
            P(0),
        ],
    );
    for (f, &(d, s, ring)) in faces.iter().enumerate() {
        let face = FIRST_FACE + f as u32;
        let chain = |i: usize| if i < 6 { FIRST_FACE + i as u32 } else { 0 };
        let next = if options.face_chain_loops && f == 0 {
            face
        } else {
            chain(f + 1)
        };
        let previous = if f == 0 { 0 } else { chain(f - 1) };
        let wrong = options.wrong_face_sense && f == 0;
        xt.node(
            14,
            face,
            &[
                I(face.into()),
                P(0),
                Null,
                P(next),
                P(previous),
                P(12 + f as u32),
                P(5),
                P(FIRST_PLANE + f as u32),
                C(if wrong { '-' } else { '+' }),
                P(0),
                P(0),
                P(next),
                P(previous),
                P(4),
            ],
        );
        xt.node(
            15,
            12 + f as u32,
            &[I(12 + f as i64), P(0), P(fin_index(f, 0)), P(face), P(0)],
        );
        let outward = if s == 1 { unit(d) } else { unit(d).map(|x| -x) };
        let reversed = options.reversed_plane && f == 0;
        let normal = if reversed {
            outward.map(|x| -x)
        } else {
            outward
        };
        xt.node(
            50,
            FIRST_PLANE + f as u32,
            &[
                I(FIRST_PLANE as i64 + f as i64),
                P(0),
                P(face),
                P(0),
                P(0),
                P(0),
                C(if reversed { '-' } else { '+' }),
                V(corner(ring[0])),
                V(normal),
                V(unit((d + 1) % 3)),
            ],
        );
    }
    for (e, &(start, end, d)) in edges.iter().enumerate() {
        let index = FIRST_EDGE + e as u32;
        let positive = fins
            .iter()
            .position(|&(_, fe, _, s)| fe == e && s == Sense::Positive)
            .expect("each edge has a positive fin");
        let next = if e + 1 < 12 { index + 1 } else { 0 };
        let previous = if e == 0 { 0 } else { index - 1 };
        xt.node(
            16,
            index,
            &[
                I(index.into()),
                P(0),
                Null,
                P(FIRST_FIN + positive as u32),
                P(previous),
                P(next),
                P(FIRST_LINE + e as u32),
                P(0),
                P(0),
                P(BODY),
            ],
        );
        xt.node(
            30,
            FIRST_LINE + e as u32,
            &[
                I(FIRST_LINE as i64 + e as i64),
                P(0),
                P(index),
                P(0),
                P(0),
                P(0),
                C('+'),
                V(corner(start)),
                V(unit(d)),
            ],
        );
        let _ = end;
    }
    for k in 0..8 {
        let index = FIRST_VERTEX + k as u32;
        let ending: Vec<usize> = (0..24).filter(|&i| fins[i].2 == k).collect();
        let next = if k + 1 < 8 { index + 1 } else { 0 };
        let previous = if k == 0 { 0 } else { index - 1 };
        xt.node(
            18,
            index,
            &[
                I(index.into()),
                P(0),
                P(FIRST_FIN + ending[0] as u32),
                P(previous),
                P(next),
                P(FIRST_POINT + k as u32),
                Null,
                P(BODY),
            ],
        );
        xt.node(
            29,
            FIRST_POINT + k as u32,
            &[
                I(FIRST_POINT as i64 + k as i64),
                P(0),
                P(index),
                P(0),
                P(0),
                V(corner(k)),
            ],
        );
    }
    for (i, &(f, e, end, sense)) in fins.iter().enumerate() {
        let k = i % 4;
        let other = (0..24)
            .find(|&j| j != i && fins[j].1 == e)
            .expect("each edge has two fins");
        let ending: Vec<usize> = (0..24).filter(|&j| fins[j].2 == end).collect();
        let at = ending
            .iter()
            .position(|&j| j == i)
            .expect("the fin ends at its vertex");
        let next_at = ending.get(at + 1).map_or(0, |&j| FIRST_FIN + j as u32);
        xt.node(
            17,
            FIRST_FIN + i as u32,
            &[
                P(0),
                P(12 + f as u32),
                P(if options.loop_ring_cut && i == 0 {
                    0
                } else {
                    fin_index(f, (k + 1) % 4)
                }),
                P(fin_index(f, (k + 3) % 4)),
                P(FIRST_VERTEX + end as u32),
                P(FIRST_FIN + other as u32),
                P(if options.fin_edge_is_plane && i == 0 {
                    FIRST_PLANE
                } else {
                    FIRST_EDGE + e as u32
                }),
                P(0),
                P(next_at),
                C(sense_char(sense)),
            ],
        );
    }
    xt.text()
}

#[test]
fn the_sheet_annulus_has_two_ring_edges() {
    const OUTER: EdgeId = EdgeId(8);
    const INNER: EdgeId = EdgeId(18);
    let file = parse(&records(&golf_test_data::sheet_annulus::nodes()));
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    assert_eq!(model.parts(), [Part::Body(BodyId(1))]);
    let body = model.body(BodyId(1)).expect("the root body");
    assert_eq!(body.body_type, BodyType::Sheet);
    assert_eq!(body.faces.len(), 1);
    assert_eq!(body.edges, [OUTER, INNER]);
    assert_eq!(body.vertices, []);
    let region = model
        .region(golf_xt::model::RegionId(2))
        .expect("one region");
    assert_eq!((region.kind, region.exterior), (RegionKind::Void, true));
    let face = model.face(body.faces[0]).expect("the face");
    assert_eq!(face.surface, Some(SurfaceId(10)));
    assert_eq!(face.loops.len(), 2);
    for &loop_id in &face.loops {
        let l = model.loop_(loop_id).expect("a loop");
        assert_eq!(l.kind, LoopKind::Fins);
        assert_eq!(l.fins.len(), 1);
    }
    // Ring edges: no vertices, one fin in a loop and one dummy fin each.
    for id in [OUTER, INNER] {
        let edge = model.edge(id).expect("the edge");
        assert_eq!((edge.start, edge.end, edge.tolerance), (None, None, None));
        assert_eq!(edge.fins.len(), 2);
        assert_eq!(model.edge_fins(id).count(), 1);
        assert_eq!(model.edge_faces(id), [face.id]);
        let bounds = model
            .edge_bounds(id)
            .expect("the circle bounds its ring edge");
        assert_eq!((bounds.start, bounds.end), (0.0, TAU));
    }
    // The colour attribute on the face, listed by name and read as a colour.
    assert_eq!(model.colour(face.id), Some([0.25, 0.75, 0.5]));
    assert_eq!(model.colour(OUTER), None);
    let attributes = model.attributes(face.id);
    assert_eq!(attributes.len(), 1);
    assert_eq!(attributes[0].name(), Some("SDL/TYSA_COLOUR"));
    assert_eq!(
        attributes[0].definition.as_ref().and_then(|d| d.type_id),
        Some(8001)
    );
    assert_eq!(model.node_id(OUTER), Some(6));
    assert_eq!(model.node_id(INNER), Some(11));
    let report = consistency::check(&model, &CheckOptions::default());
    assert_eq!(report.open_loops, []);
    assert_eq!(report.wrong_fins, []);
    assert_eq!(report.failures, []);
    // The annulus's area from its loops: the integral over the 24-sided polygons the loops are
    // sampled as, within the rounding of the quadrature. The radii are 3 and 1, so the area
    // divided by 9 - 1 is the unit polygon's, with the same rounding.
    const POLYGON_ROUNDING: f64 = 1e-12;
    let samples = CheckOptions::default().integral_samples as f64;
    let polygon = samples / 2.0 * libm::sin(TAU / samples);
    let area = report.bodies[0].face_areas[0]
        .1
        .clone()
        .expect("the annulus's area");
    assert!(
        (area / 8.0 - polygon).abs() <= POLYGON_ROUNDING,
        "{area} against 8 × {polygon}"
    );
}

#[test]
fn a_box_has_its_topology_and_traversals() {
    let file = parse(&box_text(BoxOptions::default()));
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    let body = model.body(BodyId(BODY)).expect("the box");
    assert_eq!(body.body_type, BodyType::Solid);
    assert_eq!(
        (body.faces.len(), body.edges.len(), body.vertices.len()),
        (6, 12, 8)
    );
    assert_eq!(body.regions.len(), 2);
    assert_eq!(body.exterior(), Some(golf_xt::model::RegionId(2)));
    let solid = model
        .shell(golf_xt::model::ShellId(5))
        .expect("the solid shell");
    assert!(solid.faces().all(|(_, side)| side == FaceSide::Back));
    assert_eq!(model.shell_faces(solid.id).len(), 6);
    assert_eq!(model.shell_edges(solid.id).len(), 12);
    assert_eq!(model.shell_vertices(solid.id).len(), 8);
    for &f in &body.faces {
        assert_eq!(model.face_edges(f).len(), 4);
        assert_eq!(model.face_vertices(f).len(), 4);
    }
    for &e in &body.edges {
        assert_eq!(model.edge_faces(e).len(), 2);
        let edge = model.edge(e).expect("an edge");
        assert!(edge.start.is_some() && edge.end.is_some());
    }
    for &v in &body.vertices {
        assert_eq!(model.vertex_edges(v).len(), 3);
        assert_eq!(model.vertex_faces(v).len(), 3);
    }
}

#[test]
fn a_box_is_consistent_with_an_exact_volume() {
    let expected = BOX[0] * BOX[1] * BOX[2];
    // Planes and lines integrate exactly; what is left is rounding.
    const VOLUME_ROUNDING: f64 = 1e-12;
    for reversed_plane in [false, true] {
        let file = parse(&box_text(BoxOptions {
            reversed_plane,
            ..BoxOptions::default()
        }));
        let model = Model::build(&file);
        let report = consistency::check(&model, &CheckOptions::default());
        assert_eq!(report.failures, []);
        assert_eq!(report.open_loops, []);
        assert_eq!(report.wrong_fins, []);
        // 24 vertex-on-curve, 24 vertex-on-surface, 12 edges x 2 faces x 7 samples.
        assert_eq!(report.measurements.len(), 24 + 24 + 168);
        assert!(report.measurements.iter().all(|m| m.within()));
        assert!(report.measurements.iter().all(|m| matches!(
            (m.measure, m.entity),
            (
                Measure::VertexOnCurve | Measure::VertexOnSurface,
                Entity::Vertex(_)
            ) | (Measure::EdgeOnSurface, Entity::Edge(_))
        )));
        assert_eq!(report.edges, 12);
        let body = &report.bodies[0];
        assert!(body.closed);
        let volume = body.volume.expect("the box's volume");
        assert!(
            (volume - expected).abs() <= VOLUME_ROUNDING * expected,
            "{volume} against {expected}"
        );
        assert!(
            body.face_areas
                .iter()
                .all(|(_, a)| a.as_ref().is_ok_and(|a| *a > 0.0))
        );
    }
}

#[test]
fn a_face_whose_sense_contradicts_its_loop_has_negative_area() {
    let file = parse(&box_text(BoxOptions {
        wrong_face_sense: true,
        ..BoxOptions::default()
    }));
    let model = Model::build(&file);
    let report = consistency::check(&model, &CheckOptions::default());
    let body = &report.bodies[0];
    let (face, area) = &body.face_areas[0];
    assert_eq!(face.0, FIRST_FACE);
    assert!(area.as_ref().is_ok_and(|a| *a < 0.0), "{area:?}");
}

#[test]
fn bad_links_are_issues_and_the_rest_is_kept() {
    let build = |options: BoxOptions| {
        let file = parse(&box_text(options));
        let model = Model::build(&file);
        let counts = model.issue_counts();
        let faces = model.faces().count();
        let fins = model.fins().count();
        (counts, faces, fins)
    };
    let (counts, faces, fins) = build(BoxOptions {
        fin_edge_is_plane: true,
        ..BoxOptions::default()
    });
    assert_eq!(counts.get(&IssueKind::WrongType), Some(&1));
    assert_eq!((faces, fins), (6, 24));
    let (counts, faces, _) = build(BoxOptions {
        face_chain_loops: true,
        ..BoxOptions::default()
    });
    // The face is its own next back face and next front face: both shells' chains loop.
    assert_eq!(counts.get(&IssueKind::Cycle), Some(&2));
    assert_eq!(faces, 6);
    let file = parse(&box_text(BoxOptions {
        loop_ring_cut: true,
        ..BoxOptions::default()
    }));
    let model = Model::build(&file);
    assert_eq!(model.issue_counts().get(&IssueKind::Inconsistent), Some(&1));
    let report = consistency::check(&model, &CheckOptions::default());
    assert_eq!(report.open_loops.len(), 1);
}

#[test]
fn every_geometry_type_evaluates_to_its_closed_form() {
    use F::*;
    let mut xt = Xt::default();
    let z = [0.0, 0.0, 1.0];
    let x = [1.0, 0.0, 0.0];
    let curve = |sense: char| [I(0), P(0), P(0), P(0), P(0), P(0), C(sense)];
    xt.node(
        12,
        1,
        &[
            I(100),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            R(1000.0),
            R(1e-8),
            P(0),
            P(0),
            P(0),
            I(1),
            P(0),
            I(1),
            I(1),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
        ],
    );
    let with = |head: [F; 7], tail: &[F]| -> Vec<F> { head.iter().chain(tail).copied().collect() };
    xt.node(30, 2, &with(curve('+'), &[V([1.0, 2.0, 3.0]), V(z)]));
    xt.node(31, 3, &with(curve('+'), &[V(x), V(z), V(x), R(2.0)]));
    xt.node(
        32,
        4,
        &with(curve('+'), &[V([0.0; 3]), V(z), V(x), R(3.0), R(1.0)]),
    );
    xt.node(50, 5, &with(curve('+'), &[V([0.0; 3]), V(z), V(x)]));
    xt.node(51, 6, &with(curve('+'), &[V([0.0; 3]), V(z), R(1.0), V(x)]));
    xt.node(
        52,
        7,
        &with(
            curve('+'),
            &[V([0.0; 3]), V(z), R(1.0), R(0.6), R(0.8), V(x)],
        ),
    );
    xt.node(53, 8, &with(curve('+'), &[V([0.0; 3]), R(2.0), V(z), V(x)]));
    xt.node(
        54,
        9,
        &with(curve('+'), &[V([0.0; 3]), V(z), R(3.0), R(1.0), V(x)]),
    );
    xt.node(67, 10, &with(curve('+'), &[P(3), V(z), Null]));
    xt.node(
        68,
        11,
        &with(
            curve('+'),
            &[P(12), V([0.0; 3]), V(z), Null, Null, Null, Null, V(x), Null],
        ),
    );
    xt.node(30, 12, &with(curve('+'), &[V(x), V(z)]));
    xt.node(
        60,
        13,
        &with(curve('+'), &[C('V'), L(false), P(8), R(0.5), Null]),
    );
    // A quarter circle as a rational quadratic, weights multiplied into x, y, z.
    xt.node(134, 14, &with(curve('+'), &[P(15), P(0)]));
    xt.node(
        136,
        15,
        &[
            I(2),
            I(3),
            I(4),
            I(2),
            I(1),
            L(false),
            L(false),
            L(true),
            I(1),
            P(16),
            P(17),
            P(18),
        ],
    );
    let w = std::f64::consts::FRAC_1_SQRT_2;
    xt.var_node(
        45,
        12,
        16,
        &[
            R(1.0),
            R(0.0),
            R(0.0),
            R(1.0),
            R(w),
            R(w),
            R(0.0),
            R(w),
            R(0.0),
            R(1.0),
            R(0.0),
            R(1.0),
        ],
    );
    xt.var_node(127, 2, 17, &[I(3), I(3)]);
    xt.var_node(128, 2, 18, &[R(0.0), R(1.0)]);
    // An SP-curve on the plane: (u, v) = (t, 2t).
    xt.node(137, 19, &with(curve('+'), &[P(5), P(20), P(0), Null]));
    xt.node(134, 20, &with(curve('+'), &[P(21), P(0)]));
    xt.node(
        136,
        21,
        &[
            I(1),
            I(2),
            I(2),
            I(2),
            I(1),
            L(false),
            L(false),
            L(false),
            I(1),
            P(22),
            P(23),
            P(24),
        ],
    );
    xt.var_node(45, 4, 22, &[R(0.0), R(0.0), R(1.0), R(2.0)]);
    xt.var_node(127, 2, 23, &[I(2), I(2)]);
    xt.var_node(128, 2, 24, &[R(0.0), R(1.0)]);
    let circle = |t: f64| [1.0 + 2.0 * libm::cos(t), 2.0 * libm::sin(t), 0.0];
    xt.node(
        133,
        25,
        &with(
            curve('+'),
            &[P(3), V(circle(0.5)), V(circle(2.0)), R(0.5), R(2.0)],
        ),
    );
    // The plane and the cylinder meet in the unit circle; the chart runs anticlockwise.
    xt.node(
        38,
        26,
        &with(curve('+'), &[P(5), P(6), P(27), P(28), P(29)]),
    );
    let chart: Vec<[f64; 3]> = (0..=8)
        .map(|i| {
            let a = PI * f64::from(i) / 8.0;
            [libm::cos(a), libm::sin(a), 0.0]
        })
        .collect();
    let mut fields = vec![R(0.0), R(1.0), I(9), Null, Null, Null, Null];
    fields.extend(chart.iter().map(|&p| V(p)));
    xt.var_node(40, 9, 27, &fields);
    xt.var_node(41, 1, 28, &[C('L'), V(chart[0])]);
    xt.var_node(41, 1, 29, &[C('L'), V(chart[8])]);
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);

    let near = |a: [f64; 3], b: [f64; 3]| {
        let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!(d <= ROUNDING * 10.0, "{a:?} against {b:?}");
    };
    let c = |id: u32, t: f64| {
        model
            .curve_eval(CurveId(id), t)
            .expect("the curve evaluates")
    };
    let s = |id: u32, u: f64, v: f64| {
        model
            .surface_eval(SurfaceId(id), u, v)
            .expect("the surface evaluates")
    };
    near(c(2, 2.0).point, [1.0, 2.0, 5.0]);
    near(c(3, FRAC_PI_2).point, [1.0, 2.0, 0.0]);
    near(c(3, FRAC_PI_2).derivative, [-2.0, 0.0, 0.0]);
    near(c(4, FRAC_PI_2).point, [0.0, 1.0, 0.0]);
    near(s(5, 2.0, 3.0).point, [2.0, 3.0, 0.0]);
    near(s(5, 2.0, 3.0).normal.expect("a plane's normal"), z);
    near(s(6, FRAC_PI_2, 4.0).point, [0.0, 1.0, 4.0]);
    near(
        s(6, FRAC_PI_2, 4.0).normal.expect("a cylinder's normal"),
        [0.0, 1.0, 0.0],
    );
    // The cone widens along its axis: radius 1 + v tan(a), tan(a) = 0.75.
    near(s(7, 0.0, 2.0).point, [2.5, 0.0, 2.0]);
    near(
        s(7, 0.0, 2.0).normal.expect("a cone's normal"),
        [0.8, 0.0, -0.6],
    );
    near(
        s(7, 0.0, -4.0 / 3.0).normal.expect("the limit at the apex"),
        [0.8, 0.0, -0.6],
    );
    near(s(8, 0.0, FRAC_PI_2).point, [0.0, 0.0, 2.0]);
    near(
        s(8, 0.0, FRAC_PI_2).normal.expect("the limit at the pole"),
        z,
    );
    near(s(9, 0.0, 0.0).point, [4.0, 0.0, 0.0]);
    near(
        s(9, 0.0, PI).normal.expect("a torus's normal"),
        [-1.0, 0.0, 0.0],
    );
    near(s(10, FRAC_PI_2, 1.0).point, [1.0, 2.0, 1.0]);
    // The spun line makes a unit cylinder; its natural normal, du x dv, points inwards.
    near(s(11, 1.0, FRAC_PI_2).point, [0.0, 1.0, 1.0]);
    near(
        s(11, 1.0, FRAC_PI_2)
            .normal
            .expect("a spun surface's normal"),
        [0.0, -1.0, 0.0],
    );
    near(s(13, 0.0, 0.0).point, [2.5, 0.0, 0.0]);
    near(c(14, 0.5).point, [w, w, 0.0]);
    near(c(19, 0.5).point, [0.5, 1.0, 0.0]);
    near(c(19, 0.5).derivative, [1.0, 2.0, 0.0]);
    near(c(25, 1.0).point, circle(1.0));

    let domain = |id: u32| model.curve_domain(CurveId(id)).expect("a domain");
    assert_eq!(domain(3).period, Some(TAU));
    assert_eq!(domain(25).range, [0.5, 2.0]);
    let sphere = model.surface_domain(SurfaceId(8)).expect("a domain");
    assert_eq!(
        (sphere.v_degenerate, sphere.u_period),
        ([true, true], Some(TAU))
    );
    let cone = model.surface_domain(SurfaceId(7)).expect("a domain");
    assert_eq!(cone.v_degenerate, [true, false]);

    // The intersection reaches each chart point at its parameter, the sum of the chords, and
    // lies on both surfaces between them.
    /// How far a point moved onto two surfaces may be from them when the iteration stops.
    const ON_BOTH: f64 = 1e-12;
    let chord = (2.0 - 2.0 * libm::cos(PI / 8.0)).sqrt();
    let range = domain(26).range;
    assert!((range[1] - 8.0 * chord).abs() <= ROUNDING, "{range:?}");
    for (i, &p) in chart.iter().enumerate() {
        near(c(26, i as f64 * chord).point, p);
    }
    let mid = c(26, 2.5 * chord).point;
    let radius = (mid[0] * mid[0] + mid[1] * mid[1]).sqrt();
    assert!(
        (radius - 1.0).abs() <= ON_BOTH && mid[2].abs() <= ON_BOTH,
        "{mid:?}"
    );

    let found = model
        .surface_project(SurfaceId(8), [0.0, 0.0, 5.0], None)
        .expect("a projection onto the sphere");
    assert!((found.distance - 3.0).abs() <= ROUNDING, "{found:?}");
    let found = model
        .curve_project(CurveId(14), [2.0, 2.0, 0.0], None)
        .expect("a projection onto the B-curve");
    assert!((found.t - 0.5).abs() <= 1e-9, "{found:?}");
    let report = consistency::check(&model, &CheckOptions::default());
    assert_eq!(report.chart_segments_backward, 0);
    assert_eq!(report.chart_segments_forward, 8);
}

#[test]
fn damaged_files_build_without_panicking() {
    let good = box_text(BoxOptions::default());
    let bytes = good.as_bytes();
    let options = CheckOptions {
        volumes: true,
        ..CheckOptions::default()
    };
    // Replace single digits throughout the file: pointers then reach other nodes or none.
    let digits: Vec<usize> = (0..bytes.len())
        .filter(|&i| bytes[i].is_ascii_digit())
        .collect();
    for (n, &at) in digits.iter().enumerate().step_by(7) {
        let mut damaged = bytes.to_vec();
        damaged[at] = b'0' + ((damaged[at] - b'0' + 1 + (n % 9) as u8) % 10);
        let Ok(file) = XtFile::parse_partial(&damaged) else {
            continue;
        };
        let model = Model::build(&file);
        let _ = consistency::check(&model, &options);
    }
}

/// A BODY node with no topology: `ref_instance`, `next` and `owner` as given.
fn bare_body(xt: &mut Xt, index: u32, ref_instance: u32, next: u32, owner: u32) {
    use F::*;
    xt.node(
        12,
        index,
        &[
            I(10),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            R(1000.0),
            R(1e-8),
            P(ref_instance),
            P(next),
            P(0),
            I(1),
            P(owner),
            I(1),
            I(1),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
        ],
    );
}

#[test]
fn an_assembly_places_its_instances_by_their_transforms() {
    use F::*;
    let mut xt = Xt::default();
    xt.node(
        10,
        1,
        &[
            I(10),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            R(1000.0),
            R(1e-8),
            P(0),
            P(0),
            P(0),
            I(1),
            P(0),
            I(1),
            P(2),
        ],
    );
    xt.node(
        11,
        2,
        &[I(2), P(0), I(1), P(3), P(4), P(1), P(0), P(0), P(0), P(0)],
    );
    bare_body(&mut xt, 3, 2, 0, 0);
    // A quarter turn about z by rows, then a move along x.
    xt.node(
        100,
        4,
        &[
            I(4),
            P(2),
            P(0),
            P(0),
            R(0.0),
            R(-1.0),
            R(0.0),
            R(1.0),
            R(0.0),
            R(0.0),
            R(0.0),
            R(0.0),
            R(1.0),
            V([1.0, 0.0, 0.0]),
            R(1.0),
            I(3),
            Null,
        ],
    );
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    assert_eq!(
        model.parts(),
        [Part::Assembly(golf_xt::model::AssemblyId(1))]
    );
    let assembly = model
        .assembly(golf_xt::model::AssemblyId(1))
        .expect("the root assembly");
    let instance = model.instance(assembly.instances[0]).expect("one instance");
    assert_eq!(instance.part, Some(Part::Body(BodyId(3))));
    let transform = model
        .instance_transform(instance.id)
        .expect("its transform");
    assert_eq!(transform.apply([1.0, 0.0, 0.0]), [1.0, 1.0, 0.0]);
    assert_eq!(transform.apply_vector([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);
}

#[test]
fn a_partition_lists_the_bodies_its_world_chains() {
    use F::*;
    let mut xt = Xt::default();
    xt.node(
        101,
        1,
        &[
            P(0),
            P(0),
            P(2),
            P(0),
            P(0),
            P(0),
            P(0),
            L(true),
            P(0),
            I(7),
            I(7),
        ],
    );
    bare_body(&mut xt, 2, 0, 3, 1);
    bare_body(&mut xt, 3, 0, 0, 1);
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    let partition = model.partition().expect("a WORLD root");
    assert_eq!(partition.bodies, [BodyId(2), BodyId(3)]);
    assert_eq!(
        (partition.alive, partition.current_id),
        (Some(true), Some(7))
    );
    assert_eq!(
        model.parts(),
        [Part::Body(BodyId(2)), Part::Body(BodyId(3))]
    );
}

#[test]
fn an_intersection_reaches_the_terminator_beyond_its_chart() {
    use F::*;
    let mut xt = Xt::default();
    bare_body(&mut xt, 1, 0, 0, 0);
    let curve = |sense: char| [I(0), P(0), P(0), P(0), P(0), P(0), C(sense)];
    let with = |head: [F; 7], tail: &[F]| -> Vec<F> { head.iter().chain(tail).copied().collect() };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    // A cone of radius 1 + 0.75 v with its apex at v = -4/3, and the plane y = 0 through its
    // axis. They meet in the line (1 + 0.75 v, 0, v); the chart stops short of the apex, which
    // is a terminator: the cone is singular there.
    xt.node(50, 2, &with(curve('+'), &[V([0.0; 3]), V(y), V(x)]));
    xt.node(
        52,
        3,
        &with(
            curve('+'),
            &[V([0.0; 3]), V(z), R(1.0), R(0.6), R(0.8), V(x)],
        ),
    );
    xt.node(38, 4, &with(curve('+'), &[P(3), P(2), P(5), P(6), P(7)]));
    let on_line = |v: f64| [1.0 + 0.75 * v, 0.0, v];
    let chart: Vec<[f64; 3]> = [0.0, -0.5, -1.0, -1.3].into_iter().map(on_line).collect();
    let apex = on_line(-4.0 / 3.0);
    let mut fields = vec![R(0.0), R(1.0), I(4), Null, Null, Null, Null];
    fields.extend(chart.iter().map(|&p| V(p)));
    xt.var_node(40, 4, 5, &fields);
    xt.var_node(41, 1, 6, &[C('L'), V(chart[0])]);
    xt.var_node(41, 2, 7, &[C('T'), V(apex), V(chart[3])]);
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);

    /// How far a point found by iteration may be from the line.
    const ON_LINE: f64 = 1e-12;
    let near = |a: [f64; 3], b: [f64; 3]| {
        let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!(d <= ON_LINE, "{a:?} is {d} from {b:?}");
    };
    // The chart's tangents follow its chords, so the parameter is the length along the line,
    // 1.25 per unit of v, up to the apex at 5/3.
    let domain = model.curve_domain(CurveId(4)).expect("a domain");
    assert!(
        domain.range[0].abs() <= ON_LINE && (domain.range[1] - 5.0 / 3.0).abs() <= ON_LINE,
        "{domain:?}"
    );
    let at = |t: f64| model.curve_eval(CurveId(4), t).expect("a point").point;
    near(at(5.0 / 3.0), apex);
    near(at(1.65), on_line(-1.32));
    let found = model
        .curve_project(CurveId(4), apex, None)
        .expect("a projection onto the intersection");
    assert!(found.distance <= ON_LINE, "{found:?}");
}

fn planar_sheet(surface: u32, curve: u32, plane_fields: [F; 3]) -> Xt {
    let mut xt = Xt::default();
    xt.nodes.push_str(&format!(
        "12 1 30 0 0 {surface} {curve} 0 0 1e3 1e-8 0 0 0 1 0 3 1 3 10 9 0 2 8 0 "
    ));
    xt.nodes.push_str(concat!(
        "19 2 2 0 1 0 0 3 V",
        "13 3 3 0 1 0 4 0 0 2 4 ",
        "14 4 4 0 ?0 0 5 3 10 +0 0 0 0 3 ",
        "15 5 5 0 6 4 0 ",
        "17 6 0 5 6 6 0 7 8 0 0 +",
        "17 7 0 0 0 0 0 6 8 0 0 -",
        "16 8 6 0 ?6 0 0 9 0 0 1 ",
        "50 10 8 0 4 0 0 0 +",
    ));
    xt.fields(&plane_fields);
    xt
}

#[test]
fn an_intersection_chart_extends_an_offset_past_its_base() {
    use F::*;
    const OFFSET: SurfaceId = SurfaceId(20);
    const BASE: SurfaceId = SurfaceId(21);
    const INTERSECTION: CurveId = CurveId(26);
    const PROJECTION_ROUNDING: f64 = 1e-12;
    let origin = V([0.5, 0.0, 0.0]);
    let x = V([1.0, 0.0, 0.0]);
    let y = V([0.0, 1.0, 0.0]);
    let mut xt = planar_sheet(OFFSET.0, INTERSECTION.0, [origin, x, y]);
    xt.nodes
        .push_str("31 9 7 0 8 0 0 0 +0.5 0 0 1 0 0 0 1 0 2 ");
    // Offset of a bilinear unit square in z = 0.
    xt.nodes.push_str(concat!(
        "60 20 20 0 1 0 0 0 +VT21 0.01 ?",
        "124 21 21 0 0 0 0 20 +22 0 ",
        "126 22 FF1 1 2 2 1 1 2 2 FFF1 3 23 24 24 25 25 ",
        "45 12 23 0 0 0 0 1 0 1 0 0 1 1 0 ",
        "127 2 24 2 2 ",
        "128 2 25 0 1 ",
        "38 26 26 0 1 0 0 0 +20 10 27 28 29 ",
    ));
    let chart = [[0.5, -0.2, 0.01], [0.5, 0.5, 0.01], [0.5, 1.2, 0.01]];
    xt.var_node(
        40,
        chart.len(),
        27,
        &[
            R(0.0),
            R(1.0),
            I(3),
            Null,
            Null,
            Null,
            Null,
            V(chart[0]),
            V(chart[1]),
            V(chart[2]),
        ],
    );
    xt.var_node(41, 1, 28, &[C('L'), V(chart[0])]);
    xt.var_node(41, 1, 29, &[C('L'), V(chart[2])]);
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    let body = model.body(BodyId(1)).expect("the sheet body");
    assert_eq!(body.faces, [FaceId(4)]);
    assert_eq!(body.construction_surfaces, [OFFSET]);
    let domain = model.surface_domain(OFFSET).expect("the offset's domain");
    assert_eq!((domain.u, domain.v), ([0.0, 1.0], [0.0, 1.0]));
    let base = model.surface_eval(BASE, 0.5, -0.2).expect("a base point");
    assert_eq!(base.point[1], 0.0);
    let foot = model
        .surface_project(OFFSET, chart[0], None)
        .expect("a projection onto the offset");
    assert!(
        (foot.v - chart[0][1]).abs() <= PROJECTION_ROUNDING,
        "{foot:?}"
    );
    assert!(foot.distance <= PROJECTION_ROUNDING, "{foot:?}");
    let report = consistency::check(&model, &CheckOptions::default());
    let distances: Vec<_> = report
        .measurements
        .iter()
        .filter(|m| {
            m.curve == Some(INTERSECTION) && m.measure == consistency::Measure::ChartOnSurface
        })
        .map(|m| m.distance)
        .collect();
    assert_eq!(distances.len(), 2 * chart.len());
    for distance in distances {
        assert!(
            distance <= PROJECTION_ROUNDING,
            "{distance} m from the surface"
        );
    }
}

#[test]
fn face_integrals_sample_the_corners_of_a_many_span_boundary() {
    use F::*;
    const SPANS: usize = 25;
    const AREA_ROUNDING: f64 = 1e-12;
    let mut xt = planar_sheet(0, 0, [V([0.0; 3]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0])]);
    xt.nodes
        .push_str("133 9 7 0 8 0 0 0 +20 0.5 0 0 0.5 0 0 0 1 ");
    xt.nodes.push_str("137 20 20 0 0 0 0 9 +10 21 0 ?");
    xt.nodes.push_str("134 21 21 0 0 0 0 20 +22 0 ");
    let count = SPANS + 1;
    xt.nodes
        .push_str(&format!("136 22 1 {count} 2 {count} 1 FTF1 23 24 25 "));

    // Three sides of the square and half of its bottom edge lie before the first baseline sample.
    let mut poles: Vec<_> = [[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]]
        .into_iter()
        .flatten()
        .map(R)
        .collect();
    const SUBDIVISIONS: f64 = 99.0;
    let mut knots: Vec<_> = (0..=4).map(|k| R(f64::from(k) / SUBDIVISIONS)).collect();
    for k in 1..=SPANS - 4 {
        let frac = k as f64 / (SPANS - 4) as f64;
        poles.extend([R(frac * 0.5), R(0.0)]);
        knots.push(R((4.0 + (SUBDIVISIONS - 4.0) * frac) / SUBDIVISIONS));
    }
    let mut multiplicities = vec![I(1); count];
    multiplicities[0] = I(2);
    multiplicities[SPANS] = I(2);
    xt.var_node(45, poles.len(), 23, &poles);
    xt.var_node(127, count, 24, &multiplicities);
    xt.var_node(128, count, 25, &knots);
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    let area = consistency::face_integrals(
        &model,
        FaceId(4),
        [0.0; 3],
        CheckOptions::default().integral_samples,
    )
    .expect("the square's face integral")
    .area;
    assert!((area - 1.0).abs() <= AREA_ROUNDING, "{area}");
}

/// A circle: centre, normal, X axis, radius.
type Circle = ([f64; 3], [f64; 3], [f64; 3], f64);

/// A solid body of one face with sense `+` on the torus with centre at the origin, axis z, X axis
/// x, major radius 3 and minor radius 1. Each loop is one fin, with the sense given, on a ring
/// edge whose curve is the circle given; loops on the same circle share its edge, and a fin
/// alone on its edge is its own other fin.
fn torus_face_text(circles: &[Circle], loops: &[(usize, Sense)]) -> String {
    use F::*;
    const FACE: u32 = 6;
    const SURFACE: u32 = 7;
    const LOOP: u32 = 10;
    const FIN: u32 = 20;
    const EDGE: u32 = 30;
    const CIRCLE: u32 = 40;
    let mut xt = Xt::default();
    let chain = |first: u32, k: usize, n: usize| if k < n { first + k as u32 } else { 0 };
    xt.node(
        12,
        1,
        &[
            I(100),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            R(1000.0),
            R(1e-8),
            P(0),
            P(0),
            P(0),
            I(1),
            P(0),
            I(1),
            I(1),
            P(5),
            P(SURFACE),
            P(CIRCLE),
            P(0),
            P(2),
            P(EDGE),
            P(0),
        ],
    );
    xt.node(19, 2, &[I(2), P(0), P(1), P(3), P(0), P(4), C('V')]);
    xt.node(19, 3, &[I(3), P(0), P(1), P(0), P(2), P(5), C('S')]);
    xt.node(
        13,
        4,
        &[I(4), P(0), P(0), P(0), P(0), P(0), P(0), P(2), P(FACE)],
    );
    xt.node(
        13,
        5,
        &[I(5), P(0), P(1), P(0), P(FACE), P(0), P(0), P(3), P(0)],
    );
    xt.node(
        14,
        FACE,
        &[
            I(FACE.into()),
            P(0),
            Null,
            P(0),
            P(0),
            P(LOOP),
            P(5),
            P(SURFACE),
            C('+'),
            P(0),
            P(0),
            P(0),
            P(0),
            P(4),
        ],
    );
    xt.node(
        54,
        SURFACE,
        &[
            I(SURFACE.into()),
            P(0),
            P(FACE),
            P(0),
            P(0),
            P(0),
            C('+'),
            V([0.0; 3]),
            V([0.0, 0.0, 1.0]),
            R(3.0),
            R(1.0),
            V([1.0, 0.0, 0.0]),
        ],
    );
    for (k, &(circle, sense)) in loops.iter().enumerate() {
        let fin = FIN + k as u32;
        let other = loops
            .iter()
            .enumerate()
            .find(|&(j, &(c, _))| j != k && c == circle)
            .map_or(fin, |(j, _)| FIN + j as u32);
        xt.node(
            15,
            LOOP + k as u32,
            &[
                I(LOOP as i64 + k as i64),
                P(0),
                P(fin),
                P(FACE),
                P(chain(LOOP, k + 1, loops.len())),
            ],
        );
        xt.node(
            17,
            fin,
            &[
                P(0),
                P(LOOP + k as u32),
                P(fin),
                P(fin),
                P(0),
                P(other),
                P(EDGE + circle as u32),
                P(0),
                P(0),
                C(if sense == Sense::Positive { '+' } else { '-' }),
            ],
        );
    }
    for (j, &(centre, normal, x_axis, radius)) in circles.iter().enumerate() {
        let first_fin = loops
            .iter()
            .position(|&(c, s)| c == j && s == Sense::Positive)
            .or_else(|| loops.iter().position(|&(c, _)| c == j))
            .expect("each circle has a fin");
        let edge = EDGE + j as u32;
        xt.node(
            16,
            edge,
            &[
                I(edge.into()),
                P(0),
                Null,
                P(FIN + first_fin as u32),
                P(if j == 0 { 0 } else { edge - 1 }),
                P(chain(EDGE, j + 1, circles.len())),
                P(CIRCLE + j as u32),
                P(0),
                P(0),
                P(1),
            ],
        );
        xt.node(
            31,
            CIRCLE + j as u32,
            &[
                I(CIRCLE as i64 + j as i64),
                P(0),
                P(edge),
                P(0),
                P(0),
                P(0),
                C('+'),
                V(centre),
                V(normal),
                V(x_axis),
                R(radius),
            ],
        );
    }
    xt.text()
}

/// The area and volume integrals use 24 points per edge; what is left is quadrature error.
const INTEGRAL_ROUNDING: f64 = 1e-6;

fn torus_face_check(circles: &[Circle], loops: &[(usize, Sense)]) -> consistency::BodyCheck {
    let file = parse(&torus_face_text(circles, loops));
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    let report = consistency::check(&model, &CheckOptions::default());
    assert_eq!(report.open_loops, []);
    report.bodies[0].clone()
}

fn assert_close(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() <= INTEGRAL_ROUNDING * expected.abs(),
        "{found} against {expected}"
    );
}

#[test]
fn a_whole_torus_cut_along_one_circle_has_the_whole_area_and_volume() {
    // Two loops along one ring edge on the inner equator, v = pi, bound the whole surface.
    let inner = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0);
    let body = torus_face_check(&[inner], &[(0, Sense::Positive), (0, Sense::Negative)]);
    assert!(body.closed);
    let area = body.face_areas[0].1.clone().expect("the torus face's area");
    assert_close(area, 4.0 * PI * PI * 3.0);
    assert_close(
        body.volume.expect("the torus's volume"),
        2.0 * PI * PI * 3.0,
    );
}

#[test]
fn a_torus_band_across_the_parameter_seam_has_positive_area() {
    // The band from v = 2.5 to v = 2 pi - 2.5, around the inner equator at v = pi where the v
    // parameter wraps. The torus normal points away from the tube's centre circle, so with the
    // face on the left the loop at v = 2.5 runs with u and the other against it.
    let v = 2.5_f64;
    let (s, c) = (libm::sin(v), libm::cos(v));
    let circle = |z: f64| ([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 3.0 + c);
    let body = torus_face_check(
        &[circle(s), circle(-s)],
        &[(0, Sense::Positive), (1, Sense::Negative)],
    );
    let area = body.face_areas[0].1.clone().expect("the band's area");
    // 2 pi b times the integral of a + b cos v from v to 2 pi - v.
    assert_close(area, TAU * (3.0 * (TAU - 2.0 * v) - 2.0 * s));
}

#[test]
fn a_torus_band_between_two_meridians_has_positive_area() {
    // The band from u = 0 to u = 1, bounded by two circles of the tube, each running with v. Its
    // loops wrap in v, not u, so the integral runs along v.
    let meridian = |u: f64| {
        let rho = [libm::cos(u), libm::sin(u), 0.0];
        // rho x z, so that the circle's parameter is the torus's v.
        let normal = [rho[1], -rho[0], 0.0];
        (rho.map(|x| 3.0 * x), normal, rho, 1.0)
    };
    let body = torus_face_check(
        &[meridian(0.0), meridian(1.0)],
        &[(0, Sense::Negative), (1, Sense::Positive)],
    );
    let area = body.face_areas[0].1.clone().expect("the band's area");
    assert_close(area, TAU * 3.0);
}

#[test]
fn an_edge_closed_at_one_vertex_on_a_trimmed_circle_spans_the_trimmed_range() {
    use F::*;
    let mut xt = Xt::default();
    bare_body(&mut xt, 1, 0, 0, 0);
    // Edge 2 starts and ends at vertex 5, at the point of the circle where t = pi.
    xt.node(
        16,
        2,
        &[I(2), P(0), Null, P(3), P(0), P(0), P(7), P(0), P(0), P(1)],
    );
    for (fin, other, sense) in [(3, 4, '+'), (4, 3, '-')] {
        xt.node(
            17,
            fin,
            &[
                P(0),
                P(0),
                P(fin),
                P(fin),
                P(5),
                P(other),
                P(2),
                P(0),
                P(0),
                C(sense),
            ],
        );
    }
    xt.node(18, 5, &[I(5), P(0), P(3), P(0), P(0), P(6), Null, P(1)]);
    let at = [-2.0, 0.0, 0.0];
    xt.node(29, 6, &[I(6), P(0), P(5), P(0), P(0), V(at)]);
    xt.node(
        133,
        7,
        &[
            I(7),
            P(0),
            P(2),
            P(0),
            P(0),
            P(0),
            C('+'),
            P(8),
            V(at),
            V(at),
            R(PI),
            R(3.0 * PI),
        ],
    );
    xt.node(
        31,
        8,
        &[
            I(8),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            C('+'),
            V([0.0; 3]),
            V([0.0, 0.0, 1.0]),
            V([1.0, 0.0, 0.0]),
            R(2.0),
        ],
    );
    let file = parse(&xt.text());
    let model = Model::build(&file);
    let bounds = model.edge_bounds(EdgeId(2)).expect("the edge's bounds");
    assert_eq!((bounds.start, bounds.end), (PI, 3.0 * PI));
}

#[test]
fn splines_use_their_declared_knot_and_control_point_counts() {
    let mut xt = Xt::default();
    bare_body(&mut xt, 1, 0, 0, 0);
    xt.nodes.push_str(concat!(
        "134 2 0 0 0 0 0 0 +3 0 ",
        "136 3 3 4 3 2 6 FFF1 4 5 6 ",
        "45 13 4 0 0 0 1 0 0 2 0 0 3 0 0 -31415800000000 ",
        "127 3 5 4 4 0 ",
        "128 3 6 0 1 -31415800000000 ",
        "67 7 0 0 0 0 0 0 +2 0 0 1 ?",
        "124 8 0 0 0 0 0 0 +9 0 ",
        "126 9 FF1 1 2 2 6 6 2 2 TFF1 4 10 11 12 13 14 ",
        "45 17 10 0 0 0 2 0 2 0 2 2 0 0 2 2 2 0 2 -31415800000000 ",
        "127 2 11 2 2 ",
        "127 3 12 2 2 0 ",
        "128 2 13 0 1 ",
        "128 4 14 0 1 -31415800000000 -31415800000000 ",
        "50 15 0 0 0 0 0 0 +0 0.5 0 0 -1 0 1 0 0 ",
        "38 16 0 0 0 0 0 0 +8 15 17 0 0 ",
        "40 2 17 0 1 2 ????0 0.5 0 1 0.5 0 ",
        "134 18 0 0 0 0 0 0 +19 0 ",
        "136 19 3 4 3 4 6 FFF1 4 5 6 ",
    ));
    let file = parse(&xt.text());
    let model = Model::build(&file);
    let swept = model
        .surface_eval(SurfaceId(7), 0.5, 2.0)
        .expect("the padded cubic is usable as a swept profile");
    assert_eq!(swept.point, [1.5, 0.0, 2.0]);
    let intersection = model
        .curve_eval(CurveId(16), 0.25)
        .expect("the intersection uses the padded rational surface");
    assert_eq!(intersection.point, [0.25, 0.5, 0.0]);
    assert!(model.curve(CurveId(18)).is_none());
    assert!(
        model
            .issues()
            .iter()
            .any(|issue| { issue.index == 19 && issue.kind == IssueKind::BadGeometry })
    );
    let raw = model.node(6_u32).expect("raw knot data");
    assert_eq!(
        raw.field("knots")
            .and_then(|v| v.as_reals())
            .map(<[_]>::len),
        Some(3)
    );
}

#[test]
fn cliff_edge_supports_follow_line_and_circle_spines() {
    let mut xt = Xt::default();
    bare_body(&mut xt, 1, 0, 0, 0);
    let end = std::f64::consts::FRAC_1_SQRT_2;
    xt.nodes.push_str(concat!(
        "30 2 0 0 0 0 0 0 +0 0 0 1 0 0 ",
        "50 3 0 0 0 0 0 0 +0 0 0 0 0 1 1 0 0 ",
        "50 4 0 0 0 0 0 0 +0 0 0 0 1 0 1 0 0 ",
        "56 5 0 0 0 0 0 0 +R3 4 2 0 0 1 1 0 0 0 0 ",
        "30 6 0 0 0 0 0 0 +0 2 0 1 0 0 ",
        "50 7 0 0 0 0 0 0 +0 0 2 0 0 1 1 0 0 ",
        "56 8 0 0 0 0 0 0 +E5 7 15 2 -2 1 1 0 0 0 0 ",
        "31 9 0 0 0 0 0 0 +0 0 0 0 0 1 1 0 0 1 ",
        "51 10 0 0 0 0 0 0 +0 0 0 0 0 1 1 1 0 0 ",
        "56 11 0 0 0 0 0 0 +R3 10 9 0 0 1 1 0 0 0 0 ",
        "59 12 0 0 0 0 0 0 +1 11 ",
        "38 13 0 0 0 0 0 0 +3 12 14 0 0 ",
        "133 15 0 0 0 0 0 0 +6 0 2 0 10 2 0 0 10 ",
    ));
    use F::*;
    xt.var_node(
        40,
        2,
        14,
        &[
            R(0.0),
            R(1.0),
            I(2),
            Null,
            Null,
            Null,
            Null,
            V([end, -end, 0.0]),
            V([end, end, 0.0]),
        ],
    );
    let file = parse(&xt.text());
    let model = Model::build(&file);
    let foot = model
        .surface_eval(SurfaceId(8), 3.0, 1.0)
        .expect("the outer blend can touch the unbounded line");
    for (value, expected) in foot.point.into_iter().zip([3.0, 0.0, 0.0]) {
        assert!((value - expected).abs() <= ROUNDING, "{foot:?}");
    }

    let at = model
        .curve_eval(CurveId(13), end)
        .expect("the boundary crosses the chord plane at the circle seam");
    for (value, expected) in at.point.into_iter().zip([1.0, 0.0, 0.0]) {
        assert!((value - expected).abs() <= ROUNDING, "{at:?}");
    }
    for (value, expected) in at.derivative.into_iter().zip([0.0, 1.0, 0.0]) {
        assert!((value - expected).abs() <= ROUNDING, "{at:?}");
    }
}

#[test]
fn a_tolerant_ring_traverses_the_live_sp_curve_interval_in_reverse() {
    let mut xt = Xt::default();
    bare_body(&mut xt, 1, 0, 0, 0);
    xt.nodes.push_str(concat!(
        "16 2 2 0 1e-8 3 0 0 0 0 0 1 ",
        "17 3 0 4 3 3 0 3 2 5 0 +",
        "15 4 4 0 3 0 0 ",
        "133 5 0 0 3 0 0 0 +6 -1 0 0 -1 0 0 0 -1 ",
        "137 6 0 0 0 0 0 0 -7 8 0 ?",
        "52 7 0 0 0 0 0 0 +0 0 0 0 0 1 1 0.6 0.8 1 0 0 ",
        "134 8 0 0 0 0 0 0 +9 0 ",
        "136 9 1 2 2 2 6 FFF1 10 11 12 ",
        "127 2 11 2 2 ",
        "128 2 12 0 1 ",
        "133 13 0 0 0 0 0 0 +6 -1 0 0 -1 0 0 0 -1 ",
    ));
    xt.var_node(45, 4, 10, &[F::R(3.0 * PI), F::R(0.0), F::R(PI), F::R(0.0)]);
    let file = parse(&xt.text());
    let model = Model::build(&file);
    let trim_parameters = |id| {
        let curve = model.curve(CurveId(id)).expect("the trim is usable");
        let golf_xt::model::CurveKind::Trimmed(trim) = &curve.kind else {
            panic!("expected a trimmed curve");
        };
        [trim.parm_1, trim.parm_2]
    };
    assert_eq!(trim_parameters(5), [1.0, 0.0]);
    assert_eq!(trim_parameters(13), [0.0, -1.0]);
    let at = model
        .curve_eval(CurveId(5), 0.75)
        .expect("a point on the ring");
    assert!(at.point[0].abs() <= ROUNDING, "{at:?}");
    assert!((at.point[1] + 1.0).abs() <= ROUNDING, "{at:?}");
    assert_eq!(at.point[2], 0.0);
    let raw = model.node(5_u32).expect("the raw trim");
    assert_eq!(raw.real("parm_2"), Some(-1.0));
}

#[test]
fn a_blend_whose_spine_ends_at_a_terminator_closes_to_a_point() {
    check_blend_terminator(0.25);
}

#[test]
fn coincident_blend_feet_do_not_form_an_arc_from_rounding() {
    check_blend_terminator(0.0002);
}

fn check_blend_terminator(radius: f64) {
    use F::*;
    let mut xt = Xt::default();
    bare_body(&mut xt, 1, 0, 0, 0);
    let curve = |sense: char| [I(0), P(0), P(0), P(0), P(0), P(0), C(sense)];
    let with = |head: [F; 7], tail: &[F]| -> Vec<F> { head.iter().chain(tail).copied().collect() };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let support_radius = 1.0 + radius;
    // A ball inside two cylinders, one along x and one along y.
    // Its centre runs on the cylinders of radius 1 on the same axes, which meet in the ellipse
    // (cos t, cos t, sin t). At t = pi/2 they touch: a terminator, where the ball touches both
    // supports on the z-axis.
    xt.node(51, 2, &with(curve('+'), &[V([0.0; 3]), V(x), R(1.0), V(y)]));
    xt.node(51, 3, &with(curve('+'), &[V([0.0; 3]), V(y), R(1.0), V(z)]));
    xt.node(38, 4, &with(curve('+'), &[P(3), P(2), P(5), P(6), P(7)]));
    let on_spine = |t: f64| [libm::cos(t), libm::cos(t), libm::sin(t)];
    let chart: Vec<[f64; 3]> = [0.0, 0.4, 0.8, 1.2, 1.5]
        .into_iter()
        .map(on_spine)
        .collect();
    let mut fields = vec![R(0.0), R(1.0), I(5), Null, Null, Null, Null];
    fields.extend(chart.iter().map(|&p| V(p)));
    xt.var_node(40, 5, 5, &fields);
    xt.var_node(41, 1, 6, &[C('L'), V(chart[0])]);
    xt.var_node(41, 2, 7, &[C('T'), V([0.0, 0.0, 1.0]), V(chart[4])]);
    xt.node(
        51,
        8,
        &with(curve('+'), &[V([0.0; 3]), V(x), R(support_radius), V(z)]),
    );
    xt.node(
        51,
        9,
        &with(curve('+'), &[V([0.0; 3]), V(y), R(support_radius), V(z)]),
    );
    xt.node(
        56,
        10,
        &with(
            curve('+'),
            &[
                C('R'),
                P(8),
                P(9),
                P(4),
                R(-radius),
                R(-radius),
                R(1.0),
                R(1.0),
                P(0),
                P(0),
                P(0),
                P(0),
            ],
        ),
    );
    let file = parse(&xt.text());
    let model = Model::build(&file);
    assert_eq!(model.issues(), []);
    let blend = SurfaceId(10);

    /// How far a point found by iteration may be from where it should be.
    const NEAR: f64 = 1e-12;
    let near = |a: [f64; 3], b: [f64; 3]| {
        let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!(d <= NEAR, "{a:?} is {d} from {b:?}");
    };
    let domain = model.surface_domain(blend).expect("a domain");
    let [start, end] = domain.u;
    // At the chart's first point the ball touches the cylinder along y at v = 0 (the spine's
    // sense is positive) and the cylinder along x at v = 1.
    let at = |u: f64, v: f64| model.surface_eval(blend, u, v).expect("a point");
    near(at(start, 0.0).point, [support_radius, 1.0, 0.0]);
    near(at(start, 1.0).point, [1.0, support_radius, 0.0]);
    // At the terminator every v gives the point where the ball touches both supports, the
    // derivative in v is zero, and the normal is the limit of the normals beside it.
    let tip = [0.0, 0.0, support_radius];
    for v in [0.0, 0.5, 1.0] {
        let p = at(end, v);
        near(p.point, tip);
        assert_eq!(p.dv, [0.0; 3]);
        let normal = p.normal.expect("a normal at the terminator");
        let beside = at(end - 1e-3 * (end - start), v)
            .normal
            .expect("a normal beside the terminator");
        let dot: f64 = (0..3).map(|k| normal[k] * beside[k]).sum();
        assert!(
            normal[2].abs() > 1.0 - NEAR && dot > 0.99,
            "{normal:?} {beside:?}"
        );
    }
    let found = model
        .surface_project(blend, tip, None)
        .expect("a projection onto the blend's end");
    assert!(
        (found.u - end).abs() <= NEAR && found.v == 0.0 && found.distance <= NEAR,
        "{found:?}"
    );
}
