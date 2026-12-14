/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on hand-written XT text and the XT files of `golf_test_data`.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use golf_core::part::ShellKind;
use golf_spaces::real;
use golf_step::StepData;
use golf_step_io::ReadOptions;
use golf_step_io::read;
use golf_test_data::sheet_annulus;
use golf_xt::XtFile;
use golf_xt_step::BodyForm;
use golf_xt_step::ConvertError;
use golf_xt_step::Converted;
use golf_xt_step::FitSource;
use golf_xt_step::Omission;
use golf_xt_step::Options;
use golf_xt_step::convert;
use golf_xt_step::convert_bytes;
use golf_xt_step::convert_path;

/// How far golf's volume of a part bounded by planes may be from its closed form, relative to
/// it: the rounding of sums of products of millimetre coordinates.
const PLANAR_VOLUME: f64 = 1e-12;

/// How far golf's volume of a part with curved faces may be from its closed form, relative to
/// it: golf integrates each face until its terms agree within 1e-10 of their size.
const CURVED_VOLUME: f64 = 1e-8;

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
    /// Added to every node index and every pointer that is not null.
    offset: u32,
}

impl Xt {
    fn node_index(&self, index: u32) -> u32 {
        if index == 0 { 0 } else { index + self.offset }
    }

    fn node(&mut self, code: u16, index: u32, fields: &[F]) {
        let index = self.node_index(index);
        self.nodes.push_str(&format!("{code} {index} "));
        self.fields(fields);
    }

    /// A node of a variable-length type, with its length before its index.
    fn var_node(&mut self, code: u16, length: usize, index: u32, fields: &[F]) {
        let index = self.node_index(index);
        self.nodes.push_str(&format!("{code} {length} {index} "));
        self.fields(fields);
    }

    fn fields(&mut self, fields: &[F]) {
        for f in fields {
            let text = match *f {
                F::I(v) => format!("{v} "),
                F::P(v) => format!("{} ", self.node_index(v)),
                F::R(v) => format!("{v:?} "),
                F::V([x, y, z]) => format!("{x:?} {y:?} {z:?} "),
                F::C(c) => c.to_string(),
                F::Null => "?".to_owned(),
                F::L(b) => if b { "T" } else { "F" }.to_owned(),
            };
            self.nodes.push_str(&text);
        }
    }

    /// Node 1, the root, as a part list of `parts`.
    fn part_list(&mut self, parts: &[u32]) {
        let entries: String = parts.iter().map(|p| format!("{p} ")).collect();
        self.nodes
            .push_str(&format!("74 {} 1 {} 0 {entries}", parts.len(), parts.len()));
    }

    fn text(&self) -> String {
        self.text_with_guise("")
    }

    fn text_with_guise(&self, guise: &str) -> String {
        let version = format!(": TRANSMIT FILE{guise} created by modeller version 1300000");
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

const BODY: u32 = 1;
const EXTERIOR: u32 = 2;
const SOLID: u32 = 3;
const EXTERIOR_SHELL: u32 = 4;

/// An axis-aligned box of a solid, in metres: its outer boundary, or a cavity in it.
#[derive(Clone, Copy)]
struct Cuboid {
    min: [f64; 3],
    max: [f64; 3],
    cavity: bool,
}

/// The node indices of box `k`.
struct BoxNodes(u32);

impl BoxNodes {
    fn shell(&self) -> u32 {
        self.0
    }
    fn cavity_region(&self) -> u32 {
        self.0 + 1
    }
    fn cavity_shell(&self) -> u32 {
        self.0 + 2
    }
    fn face(&self, f: usize) -> u32 {
        self.0 + 10 + f as u32
    }
    fn loop_(&self, f: usize) -> u32 {
        self.0 + 16 + f as u32
    }
    fn plane(&self, f: usize) -> u32 {
        self.0 + 22 + f as u32
    }
    fn edge(&self, e: usize) -> u32 {
        self.0 + 28 + e as u32
    }
    fn line(&self, e: usize) -> u32 {
        self.0 + 40 + e as u32
    }
    fn vertex(&self, k: usize) -> u32 {
        self.0 + 52 + k as u32
    }
    fn point(&self, k: usize) -> u32 {
        self.0 + 60 + k as u32
    }
    fn fin(&self, i: usize) -> u32 {
        self.0 + 68 + i as u32
    }
}

fn nodes(k: usize) -> BoxNodes {
    BoxNodes(10 + 100 * k as u32)
}

/// The previous and next entries of `at` in a chain.
fn chain(list: &[u32], at: u32) -> (u32, u32) {
    let i = list
        .iter()
        .position(|&x| x == at)
        .expect("the node is in its chain");
    let previous = if i == 0 { 0 } else { list[i - 1] };
    let next = list.get(i + 1).copied().unwrap_or(0);
    (previous, next)
}

fn unit(d: usize) -> [f64; 3] {
    let mut e = [0.0; 3];
    e[d] = 1.0;
    e
}

/// The edges of a box, `(start corner, end corner, axis)`; its faces, `(axis, side, corners)`
/// with the corners anticlockwise seen from the side the normal points to; and its fins, `(face,
/// edge, end corner, sense)`, fin `4 f + k` running from corner `k` to `k + 1` of face `f`.
#[allow(clippy::type_complexity)]
fn box_topology(
    cavity: bool,
) -> (
    Vec<(usize, usize, usize)>,
    Vec<(usize, usize, [usize; 4])>,
    Vec<(usize, usize, usize, bool)>,
) {
    let edges: Vec<(usize, usize, usize)> = (0..8)
        .flat_map(|k| {
            (0..3)
                .filter(move |d| (k >> d) & 1 == 0)
                .map(move |d| (k, k | (1 << d), d))
        })
        .collect();
    let faces: Vec<(usize, usize, [usize; 4])> = (0..3)
        .flat_map(|d| (0..2).map(move |s| (d, s)))
        .map(|(d, s)| {
            let (d1, d2) = ((d + 1) % 3, (d + 2) % 3);
            let at = |p: usize, q: usize| (s << d) | (p << d1) | (q << d2);
            let mut ring = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
            if (s == 0) != cavity {
                ring.reverse();
            }
            (d, s, ring)
        })
        .collect();
    let fins = faces
        .iter()
        .enumerate()
        .flat_map(|(f, &(_, _, ring))| (0..4).map(move |k| (f, ring[k], ring[(k + 1) % 4])))
        .map(|(f, a, b)| {
            let e = edges
                .iter()
                .position(|&(s, t, _)| (s, t) == (a, b) || (s, t) == (b, a))
                .expect("corners of a face share an edge");
            (f, e, b, edges[e].0 == a)
        })
        .collect();
    (edges, faces, fins)
}

/// A solid of boxes as XT text: the first box is the outer boundary with outward plane normals;
/// each other box is a cavity, its own void region, with normals into it. The solid region's
/// shells are chained last box first.
fn boxes_text(boxes: &[Cuboid]) -> String {
    let mut xt = Xt::default();
    boxes_nodes(&mut xt, boxes);
    xt.text()
}

/// The nodes of [`boxes_text`], numbered from `xt.offset`.
fn boxes_nodes(xt: &mut Xt, boxes: &[Cuboid]) {
    box_fixture(xt, boxes, BoxFixture::Solid);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BoxFixture {
    Solid,
    General,
    TolerantEdge,
}

fn box_fixture(xt: &mut Xt, boxes: &[Cuboid], fixture: BoxFixture) {
    use F::*;
    let n = boxes.len();
    let general = fixture == BoxFixture::General;
    let tolerant = fixture == BoxFixture::TolerantEdge;
    let all = |each: &dyn Fn(&BoxNodes) -> Vec<u32>| -> Vec<u32> {
        (0..n).flat_map(|k| each(&nodes(k))).collect()
    };
    let planes = all(&|b| (0..6).map(|f| b.plane(f)).collect());
    let lines = all(&|b| (0..12).map(|e| b.line(e)).collect());
    let edges_all = all(&|b| (0..12).map(|e| b.edge(e)).collect());
    let vertices = all(&|b| (0..8).map(|k| b.vertex(k)).collect());
    let points = all(&|b| (0..8).map(|k| b.point(k)).collect());
    let solid_shells: Vec<u32> = (0..n).rev().map(|k| nodes(k).shell()).collect();
    let mut regions = vec![EXTERIOR, SOLID];
    regions.extend((1..n).map(|k| nodes(k).cavity_region()));

    xt.node(
        12,
        BODY,
        &[
            I(1000),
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
            I(if general { 6 } else { 1 }),
            I(1),
            P(solid_shells[0]),
            P(planes[0]),
            P(lines[0]),
            P(points[0]),
            P(EXTERIOR),
            P(edges_all[0]),
            P(vertices[0]),
        ],
    );
    for &region in &regions {
        let (previous, next) = chain(&regions, region);
        let (shell, kind) = if region == EXTERIOR {
            (EXTERIOR_SHELL, 'V')
        } else if region == SOLID {
            (solid_shells[0], 'S')
        } else {
            (region + 1, if general { 'S' } else { 'V' })
        };
        xt.node(
            19,
            region,
            &[
                I(region.into()),
                P(0),
                P(BODY),
                P(next),
                P(previous),
                P(shell),
                C(kind),
            ],
        );
    }
    xt.node(
        13,
        EXTERIOR_SHELL,
        &[
            I(EXTERIOR_SHELL.into()),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(0),
            P(EXTERIOR),
            P(nodes(0).face(0)),
        ],
    );
    for (k, cuboid) in boxes.iter().enumerate() {
        let b = nodes(k);
        let (edges, faces, fins) = box_topology(cuboid.cavity);
        let corner = |c: usize| {
            [0, 1, 2].map(|d| {
                if (c >> d) & 1 == 1 {
                    cuboid.max[d]
                } else {
                    cuboid.min[d]
                }
            })
        };
        let (_, next_shell) = chain(&solid_shells, b.shell());
        xt.node(
            13,
            b.shell(),
            &[
                I(b.shell().into()),
                P(0),
                P(BODY),
                P(next_shell),
                P(b.face(0)),
                P(0),
                P(0),
                P(SOLID),
                P(0),
            ],
        );
        let front_shell = if cuboid.cavity {
            xt.node(
                13,
                b.cavity_shell(),
                &[
                    I(b.cavity_shell().into()),
                    P(0),
                    P(0),
                    P(0),
                    P(0),
                    P(0),
                    P(0),
                    P(b.cavity_region()),
                    P(b.face(0)),
                ],
            );
            b.cavity_shell()
        } else {
            EXTERIOR_SHELL
        };
        for (f, &(d, s, ring)) in faces.iter().enumerate() {
            let next = if f < 5 { b.face(f + 1) } else { 0 };
            let previous = if f == 0 { 0 } else { b.face(f - 1) };
            xt.node(
                14,
                b.face(f),
                &[
                    I(b.face(f).into()),
                    P(0),
                    Null,
                    P(next),
                    P(previous),
                    P(b.loop_(f)),
                    P(b.shell()),
                    P(b.plane(f)),
                    C('+'),
                    P(0),
                    P(0),
                    P(next),
                    P(previous),
                    P(front_shell),
                ],
            );
            xt.node(
                15,
                b.loop_(f),
                &[
                    I(b.loop_(f).into()),
                    P(0),
                    P(b.fin(4 * f)),
                    P(b.face(f)),
                    P(0),
                ],
            );
            let outward = (s == 1) != cuboid.cavity;
            let normal = unit(d).map(|x| if outward { x } else { -x });
            let (previous, next) = chain(&planes, b.plane(f));
            if tolerant && f == 4 {
                xt.node(
                    124,
                    b.plane(f),
                    &[
                        I(b.plane(f).into()),
                        P(0),
                        P(b.face(f)),
                        P(next),
                        P(previous),
                        P(0),
                        C('+'),
                        P(200),
                        P(0),
                    ],
                );
                continue;
            }
            xt.node(
                50,
                b.plane(f),
                &[
                    I(b.plane(f).into()),
                    P(0),
                    P(b.face(f)),
                    P(next),
                    P(previous),
                    P(0),
                    C('+'),
                    V(corner(ring[0])),
                    V(normal),
                    V(unit((d + 1) % 3)),
                ],
            );
        }
        for (e, &(start, _, d)) in edges.iter().enumerate() {
            let positive = fins
                .iter()
                .position(|&(_, fe, _, sense)| fe == e && sense)
                .expect("each edge has a positive fin");
            let (previous, next) = chain(&edges_all, b.edge(e));
            xt.node(
                16,
                b.edge(e),
                &[
                    I(b.edge(e).into()),
                    P(0),
                    if tolerant && e == 0 { R(1e-7) } else { Null },
                    P(b.fin(positive)),
                    P(previous),
                    P(next),
                    P(if tolerant && e == 0 { 0 } else { b.line(e) }),
                    P(0),
                    P(0),
                    P(BODY),
                ],
            );
            let (previous, next) = chain(&lines, b.line(e));
            xt.node(
                30,
                b.line(e),
                &[
                    I(b.line(e).into()),
                    P(0),
                    P(b.edge(e)),
                    P(next),
                    P(previous),
                    P(0),
                    C('+'),
                    V(corner(start)),
                    V(unit(d)),
                ],
            );
        }
        for c in 0..8 {
            let ending = (0..24)
                .find(|&i| fins[i].2 == c)
                .expect("a fin ends at each corner");
            let (previous, next) = chain(&vertices, b.vertex(c));
            xt.node(
                18,
                b.vertex(c),
                &[
                    I(b.vertex(c).into()),
                    P(0),
                    P(b.fin(ending)),
                    P(previous),
                    P(next),
                    P(b.point(c)),
                    Null,
                    P(BODY),
                ],
            );
            let (previous, next) = chain(&points, b.point(c));
            xt.node(
                29,
                b.point(c),
                &[
                    I(b.point(c).into()),
                    P(0),
                    P(b.vertex(c)),
                    P(next),
                    P(previous),
                    V(corner(c)),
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
            let next_at = ending.get(at + 1).map_or(0, |&j| b.fin(j));
            xt.node(
                17,
                b.fin(i),
                &[
                    P(0),
                    P(b.loop_(f)),
                    P(b.fin(4 * f + (k + 1) % 4)),
                    P(b.fin(4 * f + (k + 3) % 4)),
                    P(b.vertex(end)),
                    P(b.fin(other)),
                    P(b.edge(e)),
                    P(if tolerant && e == 0 {
                        if sense { 210 } else { 220 }
                    } else {
                        0
                    }),
                    P(next_at),
                    C(if sense { '+' } else { '-' }),
                ],
            );
        }
    }
}

/// The surface of [`rod_text`]'s side face.
#[derive(Clone, Copy, Debug)]
enum Side {
    Cylinder,
    /// A quarter torus from the bottom ring to a smaller top ring.
    Blend,
    LemonTorus,
    /// A line parallel to the axis spun about it; its natural normal points to the axis.
    SpunLine,
    /// An offset of a narrower cylinder whose sense is the one given.
    Offset {
        basis_positive: bool,
    },
}

const ROD_RADIUS: f64 = 0.01;
const ROD_HEIGHT: f64 = 0.03;
const ROD_BLEND_RADIUS: f64 = 0.002;
const LEMON_MAJOR: f64 = -0.01;
const LEMON_MINOR: f64 = 0.025;

/// A solid rod with a side face and two planar caps, bounded by two circular ring edges.
fn rod_text(side: Side) -> String {
    use F::*;
    let r = ROD_RADIUS;
    let (h, top_r) = if matches!(side, Side::Blend) {
        (ROD_BLEND_RADIUS, r - ROD_BLEND_RADIUS)
    } else {
        (ROD_HEIGHT, r)
    };
    let mut xt = Xt::default();
    let extra_surface = matches!(side, Side::Offset { .. } | Side::Blend);
    let extra_curve = matches!(side, Side::SpunLine | Side::Blend);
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
            P(17),
            P(15),
            P(0),
            P(EXTERIOR),
            P(13),
            P(0),
        ],
    );
    xt.node(19, 2, &[I(2), P(0), P(BODY), P(3), P(0), P(4), C('V')]);
    xt.node(19, 3, &[I(3), P(0), P(BODY), P(0), P(2), P(5), C('S')]);
    xt.node(
        13,
        4,
        &[I(4), P(0), P(0), P(0), P(0), P(0), P(0), P(2), P(6)],
    );
    xt.node(
        13,
        5,
        &[I(5), P(0), P(BODY), P(0), P(6), P(0), P(0), P(3), P(0)],
    );
    // Faces: 6 the side, 7 the bottom, 8 the top.
    let side_sense = if matches!(side, Side::SpunLine) {
        '-'
    } else {
        '+'
    };
    for (face, next, previous, lp, surface, sense) in [
        (6, 7, 0, 9, 17, side_sense),
        (7, 8, 6, 11, 18, '+'),
        (8, 0, 7, 12, 19, '+'),
    ] {
        xt.node(
            14,
            face,
            &[
                I(face.into()),
                P(0),
                Null,
                P(next),
                P(previous),
                P(lp),
                P(5),
                P(surface),
                C(sense),
                P(0),
                P(0),
                P(next),
                P(previous),
                P(4),
            ],
        );
    }
    for (lp, fin, face, next) in [
        (9, 21, 6, 10),
        (10, 23, 6, 0),
        (11, 22, 7, 0),
        (12, 24, 8, 0),
    ] {
        xt.node(15, lp, &[I(lp.into()), P(0), P(fin), P(face), P(next)]);
    }
    // Edges 13 (bottom) and 14 (top), on circles 15 and 16 turning anticlockwise about +z.
    for (edge, fin, previous, next, circle) in [(13, 21, 0, 14, 15), (14, 24, 13, 0, 16)] {
        xt.node(
            16,
            edge,
            &[
                I(edge.into()),
                P(0),
                Null,
                P(fin),
                P(previous),
                P(next),
                P(circle),
                P(0),
                P(0),
                P(BODY),
            ],
        );
    }
    let last_curve_next = if extra_curve { 25 } else { 0 };
    for (circle, edge, previous, next, z, radius) in [
        (15, 13, 0, 16, 0.0, r),
        (16, 14, 15, last_curve_next, h, top_r),
    ] {
        xt.node(
            31,
            circle,
            &[
                I(circle.into()),
                P(0),
                P(edge),
                P(next),
                P(previous),
                P(0),
                C('+'),
                V([0.0, 0.0, z]),
                V([0.0, 0.0, 1.0]),
                V([1.0, 0.0, 0.0]),
                R(radius),
            ],
        );
    }
    let delta = 0.002;
    match side {
        Side::Cylinder => xt.node(
            51,
            17,
            &[
                I(17),
                P(0),
                P(6),
                P(18),
                P(0),
                P(0),
                C('+'),
                V([0.0; 3]),
                V([0.0, 0.0, 1.0]),
                R(r),
                V([1.0, 0.0, 0.0]),
            ],
        ),
        Side::Blend => {
            xt.node(
                56,
                17,
                &[
                    I(17),
                    P(0),
                    P(6),
                    P(18),
                    P(0),
                    P(0),
                    C('+'),
                    C('R'),
                    P(19),
                    P(20),
                    P(25),
                    R(-h),
                    R(-h),
                    R(1.0),
                    R(1.0),
                    P(0),
                    P(0),
                    P(0),
                    P(0),
                ],
            );
            xt.node(
                51,
                20,
                &[
                    I(20),
                    P(0),
                    P(17),
                    P(0),
                    P(19),
                    P(0),
                    C('+'),
                    V([0.0; 3]),
                    V(unit(2)),
                    R(r),
                    V(unit(0)),
                ],
            );
            xt.node(
                31,
                25,
                &[
                    I(25),
                    P(0),
                    P(17),
                    P(0),
                    P(16),
                    P(0),
                    C('+'),
                    V([0.0; 3]),
                    V(unit(2)),
                    V(unit(0)),
                    R(top_r),
                ],
            );
        }
        Side::SpunLine => {
            xt.node(
                68,
                17,
                &[
                    I(17),
                    P(0),
                    P(6),
                    P(18),
                    P(0),
                    P(0),
                    C('+'),
                    P(25),
                    V([0.0; 3]),
                    V([0.0, 0.0, 1.0]),
                    Null,
                    Null,
                    Null,
                    Null,
                    V([1.0, 0.0, 0.0]),
                    Null,
                ],
            );
            xt.node(
                30,
                25,
                &[
                    I(25),
                    P(0),
                    P(17),
                    P(0),
                    P(16),
                    P(0),
                    C('+'),
                    V([r, 0.0, 0.0]),
                    V([0.0, 0.0, 1.0]),
                ],
            );
        }
        Side::LemonTorus => xt.node(
            54,
            17,
            &[
                I(17),
                P(0),
                P(6),
                P(18),
                P(0),
                P(0),
                C('+'),
                V([0.0, 0.0, h / 2.0]),
                V([0.0, 0.0, 1.0]),
                R(LEMON_MAJOR),
                R(LEMON_MINOR),
                V([1.0, 0.0, 0.0]),
            ],
        ),
        Side::Offset { basis_positive } => {
            let offset = if basis_positive { delta } else { -delta };
            xt.node(
                60,
                17,
                &[
                    I(17),
                    P(0),
                    P(6),
                    P(18),
                    P(0),
                    P(0),
                    C('+'),
                    C('V'),
                    L(true),
                    P(20),
                    R(offset),
                    Null,
                ],
            );
            xt.node(
                51,
                20,
                &[
                    I(20),
                    P(0),
                    P(17),
                    P(0),
                    P(19),
                    P(0),
                    C(if basis_positive { '+' } else { '-' }),
                    V([0.0; 3]),
                    V([0.0, 0.0, 1.0]),
                    R(r - delta),
                    V([1.0, 0.0, 0.0]),
                ],
            );
        }
    }
    let top_next = if extra_surface { 20 } else { 0 };
    for (plane, face, previous, next, z, nz) in
        [(18, 7, 17, 19, 0.0, -1.0), (19, 8, 18, top_next, h, 1.0)]
    {
        xt.node(
            50,
            plane,
            &[
                I(plane.into()),
                P(0),
                P(face),
                P(next),
                P(previous),
                P(0),
                C('+'),
                V([0.0, 0.0, z]),
                V([0.0, 0.0, nz]),
                V([1.0, 0.0, 0.0]),
            ],
        );
    }
    // Fins: the side face runs with the bottom circle and against the top one; the caps the
    // other way.
    for (fin, lp, other, edge, sense) in [
        (21, 9, 22, 13, '+'),
        (22, 11, 21, 13, '-'),
        (23, 10, 24, 14, '-'),
        (24, 12, 23, 14, '+'),
    ] {
        xt.node(
            17,
            fin,
            &[
                P(0),
                P(lp),
                P(fin),
                P(fin),
                P(0),
                P(other),
                P(edge),
                P(0),
                P(0),
                C(sense),
            ],
        );
    }
    xt.text()
}

/// The top of [`cut_rod_text`]'s rod and its edge, which has one vertex at `(r, 0, z)`.
#[derive(Clone, Copy, Debug)]
enum Top {
    /// The plane `z = h + k x`, `k` = [`CUT_SLOPE`], meeting the cylinder in an ellipse that is
    /// an INTERSECTION curve. Its chart runs anticlockwise about +z with the curve's sense
    /// positive, or clockwise with the sense negative when `reversed`: the edge runs
    /// anticlockwise either way.
    Intersection { reversed: bool },
    /// The plane `z = h`, the edge a tolerant circle: SP-curves on both fins, a rational circle
    /// on the plane and a line in the cylinder's parameters, or only the latter.
    Tolerant { both_fins: bool },
}

/// The slope of the plane that cuts [`cut_rod_text`]'s rod for an INTERSECTION edge.
const CUT_SLOPE: f64 = 0.5;

/// The tolerance of [`cut_rod_text`]'s tolerant edge, in metres.
const EDGE_TOLERANCE: f64 = 1e-5;

/// The fit tolerance in millimetres.
const FIT_TOLERANCE_MM: f64 = golf_xt_step::DEFAULT_FIT_TOLERANCE * 1000.0;

impl Top {
    fn slope(self) -> f64 {
        match self {
            Top::Intersection { .. } => CUT_SLOPE,
            Top::Tolerant { .. } => 0.0,
        }
    }
}

/// The point of the top edge at angle `theta` about +z from +x, in metres.
fn top_point(theta: f64, slope: f64) -> [f64; 3] {
    let (r, h) = (ROD_RADIUS, ROD_HEIGHT);
    let (x, y) = (r * real::cos(theta), r * real::sin(theta));
    [x, y, h + slope * x]
}

/// [`rod_text`]'s rod on a cylinder with its top replaced by `top`: three faces with outward
/// normals, a ring circle at the bottom, and a closed top edge with one vertex.
fn cut_rod_text(top: Top) -> String {
    use F::*;
    let (r, h) = (ROD_RADIUS, ROD_HEIGHT);
    let k = top.slope();
    let corner = top_point(0.0, k);
    let intersection = matches!(top, Top::Intersection { .. });
    let mut xt = Xt::default();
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
            P(17),
            P(15),
            P(26),
            P(EXTERIOR),
            P(13),
            P(25),
        ],
    );
    xt.node(19, 2, &[I(2), P(0), P(BODY), P(3), P(0), P(4), C('V')]);
    xt.node(19, 3, &[I(3), P(0), P(BODY), P(0), P(2), P(5), C('S')]);
    xt.node(
        13,
        4,
        &[I(4), P(0), P(0), P(0), P(0), P(0), P(0), P(2), P(6)],
    );
    xt.node(
        13,
        5,
        &[I(5), P(0), P(BODY), P(0), P(6), P(0), P(0), P(3), P(0)],
    );
    // Faces: 6 the side, 7 the bottom, 8 the top.
    for (face, next, previous, lp, surface) in
        [(6, 7, 0, 9, 17), (7, 8, 6, 11, 18), (8, 0, 7, 12, 19)]
    {
        xt.node(
            14,
            face,
            &[
                I(face.into()),
                P(0),
                Null,
                P(next),
                P(previous),
                P(lp),
                P(5),
                P(surface),
                C('+'),
                P(0),
                P(0),
                P(next),
                P(previous),
                P(4),
            ],
        );
    }
    for (lp, fin, face, next) in [
        (9, 21, 6, 10),
        (10, 23, 6, 0),
        (11, 22, 7, 0),
        (12, 24, 8, 0),
    ] {
        xt.node(15, lp, &[I(lp.into()), P(0), P(fin), P(face), P(next)]);
    }
    // Edge 13 is the bottom ring on circle 15; edge 14 the top, on curve 16 or tolerant.
    let (top_curve, tolerance) = if intersection {
        (16, Null)
    } else {
        (0, R(EDGE_TOLERANCE))
    };
    for (edge, fin, previous, next, curve, tolerance) in [
        (13, 21, 0, 14, 15, Null),
        (14, 24, 13, 0, top_curve, tolerance),
    ] {
        xt.node(
            16,
            edge,
            &[
                I(edge.into()),
                P(0),
                tolerance,
                P(fin),
                P(previous),
                P(next),
                P(curve),
                P(0),
                P(0),
                P(BODY),
            ],
        );
    }
    xt.node(
        31,
        15,
        &[
            I(15),
            P(0),
            P(13),
            P(top_curve),
            P(0),
            P(0),
            C('+'),
            V([0.0; 3]),
            V([0.0, 0.0, 1.0]),
            V([1.0, 0.0, 0.0]),
            R(r),
        ],
    );
    let header = |index: u32, owner: u32, sense: char| {
        [I(index.into()), P(0), P(owner), P(0), P(0), P(0), C(sense)]
    };
    let with = |head: [F; 7], tail: &[F]| -> Vec<F> { head.iter().chain(tail).copied().collect() };
    if let Top::Intersection { reversed } = top {
        // The plane's normal crossed with the cylinder's runs anticlockwise.
        let (surfaces, sense, turn) = if reversed {
            ([17, 19], '-', -1.0)
        } else {
            ([19, 17], '+', 1.0)
        };
        xt.node(
            38,
            16,
            &with(
                header(16, 14, sense),
                &[P(surfaces[0]), P(surfaces[1]), P(27), P(28), P(29)],
            ),
        );
        const SEGMENTS: usize = 32;
        let mut chart: Vec<[f64; 3]> = (0..SEGMENTS)
            .map(|i| top_point(turn * 2.0 * PI * i as f64 / SEGMENTS as f64, k))
            .collect();
        chart.push(corner);
        let mut fields = vec![
            R(0.0),
            R(1.0),
            I(chart.len() as i64),
            Null,
            Null,
            Null,
            Null,
        ];
        fields.extend(chart.iter().map(|&p| V(p)));
        xt.var_node(40, chart.len(), 27, &fields);
        xt.var_node(41, 1, 28, &[C('H'), V(corner)]);
        xt.var_node(41, 1, 29, &[C('H'), V(corner)]);
    }
    xt.node(
        51,
        17,
        &[
            I(17),
            P(0),
            P(6),
            P(18),
            P(0),
            P(0),
            C('+'),
            V([0.0; 3]),
            V([0.0, 0.0, 1.0]),
            R(r),
            V([1.0, 0.0, 0.0]),
        ],
    );
    let norm = (1.0 + k * k).sqrt();
    for (plane, face, previous, next, origin, normal, x_axis) in [
        (18, 7, 17, 19, [0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        (
            19,
            8,
            18,
            0,
            [0.0, 0.0, h],
            [-k / norm, 0.0, 1.0 / norm],
            [1.0 / norm, 0.0, k / norm],
        ),
    ] {
        xt.node(
            50,
            plane,
            &[
                I(plane.into()),
                P(0),
                P(face),
                P(next),
                P(previous),
                P(0),
                C('+'),
                V(origin),
                V(normal),
                V(x_axis),
            ],
        );
    }
    xt.node(
        18,
        25,
        &[I(25), P(0), P(23), P(0), P(0), P(26), Null, P(BODY)],
    );
    xt.node(29, 26, &[I(26), P(0), P(25), P(0), P(0), V(corner)]);
    let (side_curve, top_fin_curve) = match top {
        Top::Intersection { .. } => (0, 0),
        Top::Tolerant { both_fins } => (30, if both_fins { 37 } else { 0 }),
    };
    // Fins: the side face runs with the bottom circle and against the top edge; the caps the
    // other way.
    for (fin, lp, vertex, other, edge, curve, next_at, sense) in [
        (21, 9, 0, 22, 13, 0, 0, '+'),
        (22, 11, 0, 21, 13, 0, 0, '-'),
        (23, 10, 25, 24, 14, side_curve, 24, '-'),
        (24, 12, 25, 23, 14, top_fin_curve, 0, '+'),
    ] {
        xt.node(
            17,
            fin,
            &[
                P(0),
                P(lp),
                P(fin),
                P(fin),
                P(vertex),
                P(other),
                P(edge),
                P(curve),
                P(next_at),
                C(sense),
            ],
        );
    }
    if let Top::Tolerant { .. } = top {
        // The side fin runs clockwise from the vertex: u from 2 pi down to 0 at v = h on an
        // SP-curve of negative sense.
        let tau = 2.0 * PI;
        xt.node(
            133,
            30,
            &with(
                header(30, 0, '+'),
                &[P(31), V(corner), V(corner), R(tau), R(0.0)],
            ),
        );
        xt.node(
            137,
            31,
            &with(header(31, 0, '-'), &[P(17), P(32), P(0), Null]),
        );
        xt.node(134, 32, &with(header(32, 0, '+'), &[P(33), P(0)]));
        xt.node(
            136,
            33,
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
                P(34),
                P(35),
                P(36),
            ],
        );
        xt.var_node(45, 4, 34, &[R(0.0), R(h), R(tau), R(h)]);
        xt.var_node(127, 2, 35, &[I(2), I(2)]);
        xt.var_node(128, 2, 36, &[R(0.0), R(tau)]);
        // The top fin runs anticlockwise: a rational quadratic circle in the plane's (u, v),
        // its control points multiplied by their weights.
        xt.node(
            133,
            37,
            &with(
                header(37, 0, '+'),
                &[P(38), V(corner), V(corner), R(0.0), R(tau)],
            ),
        );
        xt.node(
            137,
            38,
            &with(header(38, 0, '+'), &[P(19), P(39), P(0), Null]),
        );
        xt.node(134, 39, &with(header(39, 0, '+'), &[P(40), P(0)]));
        xt.node(
            136,
            40,
            &[
                I(2),
                I(9),
                I(3),
                I(5),
                I(1),
                L(false),
                L(true),
                L(true),
                I(1),
                P(41),
                P(42),
                P(43),
            ],
        );
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let square = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ];
        let values: Vec<F> = square
            .iter()
            .enumerate()
            .flat_map(|(i, &(u, v))| {
                let weight = if i % 2 == 1 { w } else { 1.0 };
                [R(u * r * weight), R(v * r * weight), R(weight)]
            })
            .collect();
        xt.var_node(45, values.len(), 41, &values);
        xt.var_node(127, 5, 42, &[I(3), I(2), I(2), I(2), I(3)]);
        xt.var_node(
            128,
            5,
            43,
            &[R(0.0), R(0.5 * PI), R(PI), R(1.5 * PI), R(tau)],
        );
    }
    xt.text()
}

/// A cubic B-spline read back from the STEP data: control points in millimetres and the whole
/// knot vector.
struct Spline {
    points: Vec<[f64; 3]>,
    knots: Vec<f64>,
}

impl Spline {
    fn domain(&self) -> (f64, f64) {
        (self.knots[3], self.knots[self.knots.len() - 4])
    }

    /// The point at `t`, by de Boor's algorithm.
    fn point(&self, t: f64) -> [f64; 3] {
        let n = self.points.len();
        let span = (3..n).rev().find(|&i| self.knots[i] <= t).unwrap_or(3);
        let mut d: Vec<[f64; 3]> = (0..=3).map(|j| self.points[j + span - 3]).collect();
        for level in 1..=3 {
            for j in (level..=3).rev() {
                let i = j + span - 3;
                let width = self.knots[i + 4 - level] - self.knots[i];
                let a = if width == 0.0 {
                    0.0
                } else {
                    (t - self.knots[i]) / width
                };
                d[j] = [0, 1, 2].map(|c| d[j - 1][c] * (1.0 - a) + d[j][c] * a);
            }
        }
        d[3]
    }
}

/// Every `B_SPLINE_CURVE_WITH_KNOTS` of the data that is an edge's curve, with the edge's
/// `same_sense`.
fn edge_splines(step: &StepData) -> Vec<(Spline, bool)> {
    step.all("EDGE_CURVE")
        .into_iter()
        .filter_map(|edge| {
            let edge = edge.simple().expect("a simple EDGE_CURVE");
            let curve = step
                .record(
                    edge.reference(3).expect("a curve"),
                    "B_SPLINE_CURVE_WITH_KNOTS",
                )
                .ok()?;
            let points = curve
                .references(2)
                .expect("control points")
                .into_iter()
                .map(|id| {
                    let p = step
                        .record(id, "CARTESIAN_POINT")
                        .expect("a point")
                        .reals(1)
                        .expect("coordinates");
                    [p[0], p[1], p[2]]
                })
                .collect();
            let multiplicities = curve.integers(6).expect("multiplicities");
            let values = curve.reals(7).expect("knots");
            let knots = values
                .iter()
                .zip(&multiplicities)
                .flat_map(|(&k, &m)| std::iter::repeat_n(k, m as usize))
                .collect();
            let same_sense = edge.boolean(4).expect("a sense");
            Some((Spline { points, knots }, same_sense))
        })
        .collect()
}

/// Checks the one fitted curve of a converted [`cut_rod_text`] rod: it is within the fit
/// tolerance of the exact top edge, starts and ends at its vertex and runs anticlockwise with
/// the edge; and the rod reads as a solid of its volume.
fn check_cut_rod(converted: &Converted, top: Top) {
    let k = top.slope();
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)]),
        "{top:?}"
    );
    assert_eq!(report.faces_written, 3, "{top:?}");
    assert_eq!(report.faces_left_out, BTreeMap::new(), "{top:?}");
    assert!(
        report.fit_deviation_max <= golf_xt_step::DEFAULT_FIT_TOLERANCE,
        "{top:?}: {report}"
    );
    let splines = edge_splines(&converted.step);
    assert_eq!(splines.len(), 1, "{top:?}");
    let (spline, same_sense) = &splines[0];
    assert!(same_sense, "{top:?}");
    let corner = top_point(0.0, k).map(|x| x * 1000.0);
    assert_eq!(spline.points.first(), Some(&corner), "{top:?}");
    assert_eq!(spline.points.last(), Some(&corner), "{top:?}");
    // Anticlockwise from (r, 0): the second control point is on the side of +y.
    assert!(spline.points[1][1] > 0.0, "{top:?}");
    let (lo, hi) = spline.domain();
    const SAMPLES: usize = 4000;
    let furthest = (0..=SAMPLES)
        .map(|i| {
            let p = spline.point(lo + (hi - lo) * i as f64 / SAMPLES as f64);
            // The exact curve's point at the same angle about the axis bounds the distance to
            // the curve from above.
            let exact = top_point(real::atan2(p[1], p[0]), k).map(|x| x * 1000.0);
            ((p[0] - exact[0]).powi(2) + (p[1] - exact[1]).powi(2) + (p[2] - exact[2]).powi(2))
                .sqrt()
        })
        .fold(0.0, f64::max);
    assert!(furthest <= FIT_TOLERANCE_MM, "{top:?}: {furthest} mm");
    let volume = solid_volume(&written(converted), 3, 0);
    let (r, h) = (ROD_RADIUS * 1000.0, ROD_HEIGHT * 1000.0);
    let exact = PI * r * r * h;
    // A face boundary moved by up to the fit tolerance changes the volume by at most the
    // tolerance times the top edge's length times the rod's greatest height.
    let top_length = 2.0 * PI * r * (1.0 + k * k).sqrt();
    let bound = FIT_TOLERANCE_MM * top_length * (h + k * r) / exact;
    assert_near(volume, exact, bound.max(CURVED_VOLUME));
}

#[test]
fn an_intersection_edge_is_fitted_within_the_tolerance_in_either_direction() {
    for reversed in [false, true] {
        let top = Top::Intersection { reversed };
        let converted = convert_text(&cut_rod_text(top));
        let report = &converted.report;
        assert_eq!(
            report.curves_fitted,
            BTreeMap::from([(FitSource::Intersection, 1)]),
            "{top:?}: {report}"
        );
        assert_eq!(report.ring_vertices, 1, "{top:?}");
        check_cut_rod(&converted, top);
    }
}

#[test]
fn a_tolerant_edge_is_fitted_to_either_fins_sp_curve() {
    for both_fins in [true, false] {
        let top = Top::Tolerant { both_fins };
        let converted = convert_text(&cut_rod_text(top));
        let report = &converted.report;
        assert_eq!(
            report.curves_fitted,
            BTreeMap::from([(FitSource::TolerantEdge, 1)]),
            "{top:?}: {report}"
        );
        check_cut_rod(&converted, top);
    }
}

#[test]
fn an_intersection_that_misses_its_vertex_leaves_its_faces_out() {
    // The vertex moved off the ellipse by ten times the fit tolerance.
    let text = cut_rod_text(Top::Intersection { reversed: false });
    let corner = top_point(0.0, CUT_SLOPE);
    let moved = [corner[0], corner[1], corner[2] + 1e-6];
    let from = format!(
        "29 26 26 0 25 0 0 {:?} {:?} {:?}",
        corner[0], corner[1], corner[2]
    );
    let to = format!(
        "29 26 26 0 25 0 0 {:?} {:?} {:?}",
        moved[0], moved[1], moved[2]
    );
    let flat = text.replace('\n', "");
    assert!(
        flat.contains(&from),
        "the point node is written as expected"
    );
    let converted = convert_text(&records(&flat.replace(&from, &to)));
    let report = &converted.report;
    assert_eq!(report.faces_written, 1, "{report}");
    assert_eq!(
        report.faces_left_out,
        BTreeMap::from([(Omission::VertexOffCurve, 2)])
    );
}

fn convert_text(text: &str) -> Converted {
    let file = XtFile::parse(text.as_bytes()).expect("the fixture reads to its terminator");
    convert(&file, &Options::default())
}

fn convert_file(data: golf_test_data::TestData) -> Converted {
    convert_bytes(&data.bytes(), &Options::default()).expect("the file converts")
}

/// The STEP text, checked to parse back into the same instances.
fn written(converted: &Converted) -> String {
    let text = converted.step.write().expect("the STEP data writes");
    let back = StepData::parse(text.as_bytes()).expect("the text is Part 21");
    assert_eq!(back.issues, vec![]);
    assert_eq!(back.len(), converted.step.len());
    text
}

/// Reads the STEP text with golf, expecting one valid solid with `faces` faces and `voids`
/// void shells; returns its volume in cubic millimetres.
fn solid_volume(text: &str, faces: usize, voids: usize) -> f64 {
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("golf reads the file");
    assert_eq!(read.warnings, vec![]);
    let parts: Vec<_> = read.assembly.parts().map(|(_, p)| p).collect();
    assert_eq!(parts.len(), 1);
    let part = parts[0];
    assert_eq!(part.faces().count(), faces);
    assert_eq!(part.validate(), vec![]);
    let void_shells = part
        .shells()
        .filter(|&(key, _)| part.shell_kind(key).ok().flatten() == Some(ShellKind::Void))
        .count();
    assert_eq!(void_shells, voids);
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

fn assert_near(actual: f64, expected: f64, relative: f64) {
    assert!(
        (actual - expected).abs() <= relative * expected.abs(),
        "{actual} is not {expected}"
    );
}

fn counts(items: &[(&str, usize)]) -> BTreeMap<String, usize> {
    items.iter().map(|&(k, n)| (k.to_owned(), n)).collect()
}

const OUTER: Cuboid = Cuboid {
    min: [0.0; 3],
    max: [0.01, 0.02, 0.03],
    cavity: false,
};

#[test]
fn a_block_is_one_solid_with_its_volume() {
    let converted = convert_text(&boxes_text(&[OUTER]));
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.faces_written, 6);
    assert_eq!(report.faces_left_out, BTreeMap::new());
    assert_eq!(report.geometry, counts(&[("LINE", 12), ("PLANE", 6)]));
    assert_eq!(converted.step.all("MANIFOLD_SOLID_BREP").len(), 1);
    assert_eq!(converted.step.all("VERTEX_POINT").len(), 8);
    assert_eq!(converted.step.all("EDGE_CURVE").len(), 12);
    let volume = solid_volume(&written(&converted), 6, 0);
    assert_near(volume, 10.0 * 20.0 * 30.0, PLANAR_VOLUME);
}

#[test]
fn a_cavity_is_a_void_whatever_the_order_of_the_shells() {
    let cavity = Cuboid {
        min: [0.003, 0.006, 0.009],
        max: [0.005, 0.010, 0.015],
        cavity: true,
    };
    let converted = convert_text(&boxes_text(&[OUTER, cavity]));
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.faces_written, 12);
    assert_eq!(report.outer_shells_by_box, 0);
    assert_eq!(converted.step.all("BREP_WITH_VOIDS").len(), 1);
    assert_eq!(converted.step.all("ORIENTED_CLOSED_SHELL").len(), 1);
    let volume = solid_volume(&written(&converted), 12, 1);
    assert_near(volume, 6000.0 - 2.0 * 4.0 * 6.0, PLANAR_VOLUME);
}

#[test]
fn a_rod_has_its_volume_on_a_cylinder_a_spun_line_and_offsets() {
    for (side, surface) in [
        (Side::Cylinder, "CYLINDER"),
        (Side::SpunLine, "SPUN_SURF"),
        (
            Side::Offset {
                basis_positive: true,
            },
            "OFFSET_SURF",
        ),
        (
            Side::Offset {
                basis_positive: false,
            },
            "OFFSET_SURF",
        ),
    ] {
        let converted = convert_text(&rod_text(side));
        let report = &converted.report;
        assert_eq!(
            report.bodies_written(),
            BTreeMap::from([(BodyForm::Solid, 1)]),
            "{side:?}"
        );
        assert_eq!(report.faces_written, 3, "{side:?}");
        assert_eq!(report.ring_vertices, 2, "{side:?}");
        assert_eq!(report.geometry.get(surface), Some(&1), "{side:?}");
        let volume = solid_volume(&written(&converted), 3, 0);
        let (r, h) = (ROD_RADIUS * 1000.0, ROD_HEIGHT * 1000.0);
        assert_near(volume, PI * r * r * h, CURVED_VOLUME);
    }
}

#[test]
fn a_general_body_writes_both_regions_of_a_shared_boundary() {
    let interior = Cuboid {
        min: [0.003, 0.006, 0.009],
        max: [0.005, 0.010, 0.015],
        cavity: true,
    };
    let mut xt = Xt::default();
    box_fixture(&mut xt, &[OUTER, interior], BoxFixture::General);
    let converted = convert_text(&xt.text());
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.faces_written, 12);
    assert_eq!(report.faces_left_out, BTreeMap::new());
    assert_eq!(converted.step.all("ADVANCED_FACE").len(), 18);
    assert_eq!(converted.step.all("BREP_WITH_VOIDS").len(), 1);
    assert_eq!(converted.step.all("MANIFOLD_SOLID_BREP").len(), 1);

    let text = written(&converted);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("golf reads both regions");
    assert_eq!(read.warnings, vec![]);
    let mut parts: Vec<_> = read.assembly.parts().map(|(_, part)| part).collect();
    parts.sort_by_key(|part| part.faces().count());
    assert_eq!(parts.len(), 2);
    let inner_volume = 2.0 * 4.0 * 6.0;
    for (part, face_count, expected_volume) in [
        (parts[0], 6, inner_volume),
        (parts[1], 12, 6000.0 - inner_volume),
    ] {
        assert_eq!(part.faces().count(), face_count);
        assert_eq!(part.validate(), vec![]);
        let volume = part
            .mass_properties()
            .expect("every face has a domain")
            .volume;
        assert_near(volume, expected_volume, PLANAR_VOLUME);
    }
}

#[test]
fn a_tolerant_edge_uses_the_trimmed_rational_isoparametric_curve() {
    use F::*;
    let mut xt = Xt::default();
    box_fixture(&mut xt, &[OUTER], BoxFixture::TolerantEdge);
    // u runs from y = 20 mm to y = 0. v runs along x, with weights 2 and 1.
    xt.node(
        126,
        200,
        &[
            L(false),
            L(false),
            I(1),
            I(1),
            I(2),
            I(2),
            I(5),
            I(5),
            I(2),
            I(2),
            L(true),
            L(false),
            L(false),
            I(3),
            I(4),
            P(201),
            P(202),
            P(202),
            P(203),
            P(203),
        ],
    );
    let mut surface_poles = Vec::new();
    for y in [0.02, 0.0] {
        for (x, weight) in [(0.02, 2.0), (-0.01, 1.0)] {
            surface_poles.extend([R(x * weight), R(y * weight), R(0.0), R(weight)]);
        }
    }
    xt.var_node(45, surface_poles.len(), 201, &surface_poles);
    xt.var_node(127, 2, 202, &[I(2), I(2)]);
    xt.var_node(128, 2, 203, &[R(0.0), R(1.0)]);

    let header = |index, owner| {
        [
            I(i64::from(index)),
            P(0),
            P(owner),
            P(0),
            P(0),
            P(0),
            C('+'),
        ]
    };
    let with = |head: [F; 7], fields: &[F]| {
        head.into_iter()
            .chain(fields.iter().copied())
            .collect::<Vec<_>>()
    };
    let b = nodes(0);
    let (_, _, fins) = box_topology(false);
    for (id, sense, surface, a, b_uv, first, last) in [
        (
            210,
            true,
            b.plane(2),
            [0.0, 0.0],
            [0.0, -0.01],
            [0.0; 3],
            [0.01, 0.0, 0.0],
        ),
        (
            220,
            false,
            b.plane(4),
            [1.0, 0.4],
            [1.0, 0.9],
            [0.01, 0.0, 0.0],
            [0.0; 3],
        ),
    ] {
        let fin = fins
            .iter()
            .position(|&(_, e, _, positive)| e == 0 && positive == sense)
            .expect("the edge has a fin in each direction");
        let trim = if sense { [0.0, 1.0] } else { [0.2, 0.8] };
        xt.node(
            133,
            id,
            &with(
                header(id, b.fin(fin)),
                &[P(id + 1), V(first), V(last), R(trim[0]), R(trim[1])],
            ),
        );
        xt.node(
            137,
            id + 1,
            &with(header(id + 1, 0), &[P(surface), P(id + 2), P(0), Null]),
        );
        xt.node(134, id + 2, &with(header(id + 2, 0), &[P(id + 3), P(0)]));
        // The planar fin changes speed at its midpoint. The other fin is a linear UV trim.
        let (degree, knots, multiplicities, poles) = if sense {
            (
                2,
                vec![R(0.0), R(0.5), R(1.0)],
                vec![I(3), I(2), I(3)],
                vec![
                    R(0.0),
                    R(0.0),
                    R(0.0),
                    R(-0.001),
                    R(0.0),
                    R(-0.002),
                    R(0.0),
                    R(-0.006),
                    R(0.0),
                    R(-0.01),
                ],
            )
        } else {
            (
                1,
                vec![R(0.0), R(1.0)],
                vec![I(2), I(2)],
                vec![R(a[0]), R(a[1]), R(b_uv[0]), R(b_uv[1])],
            )
        };
        xt.node(
            136,
            id + 3,
            &[
                I(degree),
                I((poles.len() / 2) as i64),
                I(2),
                I(knots.len() as i64),
                I(5),
                L(false),
                L(false),
                L(false),
                I(1),
                P(id + 4),
                P(id + 5),
                P(id + 6),
            ],
        );
        xt.var_node(45, poles.len(), id + 4, &poles);
        xt.var_node(127, multiplicities.len(), id + 5, &multiplicities);
        xt.var_node(128, knots.len(), id + 6, &knots);
    }
    let converted = convert_text(&xt.text());
    assert_eq!(converted.report.isoparametric_edges, 1);
    assert_eq!(converted.report.curves_fitted, BTreeMap::new());
    assert_eq!(converted.report.faces_left_out, BTreeMap::new());
    assert_eq!(converted.step.all("RATIONAL_B_SPLINE_CURVE").len(), 1);
    let volume = solid_volume(&written(&converted), 6, 0);
    assert_near(volume, 10.0 * 20.0 * 30.0, PLANAR_VOLUME);
}

#[test]
fn a_lemon_torus_reads_as_a_solid_on_an_exact_revolution() {
    let converted = convert_text(&rod_text(Side::LemonTorus));
    assert_eq!(converted.report.faces_written, 3);
    assert_eq!(converted.report.faces_left_out, BTreeMap::new());
    assert_eq!(converted.step.all("SURFACE_OF_REVOLUTION").len(), 1);
    assert_eq!(converted.step.all("RATIONAL_B_SPLINE_CURVE").len(), 1);
    let volume = solid_volume(&written(&converted), 3, 0);
    let (a, b, h) = (
        LEMON_MAJOR * 1000.0,
        LEMON_MINOR * 1000.0,
        ROD_HEIGHT * 500.0,
    );
    // Integral of pi times the squared radius a + sqrt(b^2 - z^2), from -h to h.
    let expected = 2.0
        * PI
        * ((a * a + b * b) * h - h.powi(3) / 3.0
            + a * (h * (b * b - h * h).sqrt() + b * b * real::asin(h / b)));
    assert_near(volume, expected, CURVED_VOLUME);
}

#[test]
fn a_spun_half_ellipse_reads_as_an_ellipsoid() {
    use F::*;
    const EQUATOR: f64 = 0.014;
    const POLE: f64 = 0.010;
    let mut xt = Xt::default();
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
            P(7),
            P(8),
            P(0),
            P(EXTERIOR),
            P(0),
            P(0),
        ],
    );
    xt.node(19, 2, &[I(2), P(0), P(BODY), P(3), P(0), P(4), C('V')]);
    xt.node(19, 3, &[I(3), P(0), P(BODY), P(0), P(2), P(5), C('S')]);
    xt.node(
        13,
        4,
        &[I(4), P(0), P(0), P(0), P(0), P(0), P(0), P(2), P(6)],
    );
    xt.node(
        13,
        5,
        &[I(5), P(0), P(BODY), P(0), P(6), P(0), P(0), P(3), P(0)],
    );
    xt.node(
        14,
        6,
        &[
            I(6),
            P(0),
            Null,
            P(0),
            P(0),
            P(0),
            P(5),
            P(7),
            C('-'),
            P(0),
            P(0),
            P(0),
            P(0),
            P(4),
        ],
    );
    xt.node(
        68,
        7,
        &[
            I(7),
            P(0),
            P(6),
            P(0),
            P(0),
            P(0),
            C('+'),
            P(8),
            V([0.0; 3]),
            V([0.0, 0.0, 1.0]),
            V([0.0, 0.0, -POLE]),
            V([0.0, 0.0, POLE]),
            R(-PI / 2.0),
            R(PI / 2.0),
            V([1.0, 0.0, 0.0]),
            Null,
        ],
    );
    xt.node(
        32,
        8,
        &[
            I(8),
            P(0),
            P(7),
            P(0),
            P(0),
            P(0),
            C('+'),
            V([0.0; 3]),
            V([0.0, -1.0, 0.0]),
            V([1.0, 0.0, 0.0]),
            R(EQUATOR),
            R(POLE),
        ],
    );
    let converted = convert_text(&xt.text());
    assert_eq!(converted.report.faces_written, 1);
    assert_eq!(converted.report.faces_left_out, BTreeMap::new());
    let volume = solid_volume(&written(&converted), 1, 0);
    let (equator, pole) = (EQUATOR * 1000.0, POLE * 1000.0);
    assert_near(
        volume,
        4.0 / 3.0 * PI * equator * equator * pole,
        CURVED_VOLUME,
    );
}

#[test]
fn the_sheet_annulus_is_a_sheet() {
    let converted = convert_text(&records(&sheet_annulus::nodes()));
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Sheet, 1)])
    );
    assert_eq!(report.faces_written, 1);
    assert_eq!(report.ring_vertices, 2);
    assert_eq!(report.geometry, counts(&[("CIRCLE", 2), ("PLANE", 1)]));
    assert_eq!(converted.step.all("SHELL_BASED_SURFACE_MODEL").len(), 1);
    let text = written(&converted);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("golf reads the file");
    assert_eq!(read.warnings, vec![]);
    let faces: Vec<usize> = read
        .assembly
        .parts()
        .map(|(_, p)| p.faces().count())
        .collect();
    assert_eq!(faces, [1]);
}

/// The colour of each `STYLED_ITEM`'s item, by the item's type, through the style chain
/// golf's writer uses.
fn styled_colours(step: &StepData) -> BTreeMap<String, Vec<[f64; 3]>> {
    let reference = |id, name: &str, at| {
        step.get(id)
            .and_then(|e| e.record(name))
            .and_then(|r| r.references(at).ok())
            .and_then(|refs| refs.first().copied())
    };
    let mut found = BTreeMap::<String, Vec<[f64; 3]>>::new();
    for entity in step.all("STYLED_ITEM") {
        let record = entity.record("STYLED_ITEM").expect("a styled item");
        let item = record.reference(2).expect("the styled item's item");
        let colour = (|| {
            let assignment = record.references(1).ok()?.first().copied()?;
            let usage = reference(assignment, "PRESENTATION_STYLE_ASSIGNMENT", 0)?;
            let side = step
                .get(usage)?
                .record("SURFACE_STYLE_USAGE")?
                .reference(1)
                .ok()?;
            let area = reference(side, "SURFACE_SIDE_STYLE", 1)?;
            let fill = step
                .get(area)?
                .record("SURFACE_STYLE_FILL_AREA")?
                .reference(0)
                .ok()?;
            let fill_colour = reference(fill, "FILL_AREA_STYLE", 1)?;
            let rgb = step
                .get(fill_colour)?
                .record("FILL_AREA_STYLE_COLOUR")?
                .reference(1)
                .ok()?;
            let rgb = step.get(rgb)?.record("COLOUR_RGB")?;
            Some([rgb.real(1).ok()?, rgb.real(2).ok()?, rgb.real(3).ok()?])
        })()
        .expect("the style chain leads to a colour");
        let kind = step.get(item).expect("the styled item exists").records[0]
            .name
            .clone();
        found.entry(kind).or_default().push(colour);
    }
    found
}

#[test]
fn face_and_body_colour_attributes_are_written_as_styles_golf_reads() {
    const FACE: [f64; 3] = [0.25, 0.75, 0.5];
    const BODY: [f64; 3] = [0.5, 0.5, 0.5];
    // The sheet annulus's face colour, and a body colour on the body.
    let text = [
        sheet_annulus::TRANSMIT_LINE,
        &sheet_annulus::TOPOLOGY.concat(),
        &sheet_annulus::COLOUR.concat(),
        "81 1 30 0 31 1 0 0 0 0 32 80 1 31 0 33 8040 0 0 0 0 3 5 0 0 FFFFFFFFFFFFFF2 \
         83 3 32 0.5 0.5 0.5 79 17 33 SDL/TYSA_COLOUR_2",
        sheet_annulus::TERMINATOR,
    ]
    .concat()
    .replace("12 1 12 0 11 ", "12 1 12 30 11 ");
    let converted = convert_text(&records(&text));
    assert_eq!(
        (
            converted.report.bodies_coloured,
            converted.report.faces_coloured
        ),
        (1, 1)
    );
    assert_eq!(
        styled_colours(&converted.step),
        BTreeMap::from([
            ("ADVANCED_FACE".to_owned(), vec![FACE]),
            ("SHELL_BASED_SURFACE_MODEL".to_owned(), vec![BODY]),
        ])
    );
    assert_eq!(
        converted
            .step
            .all("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION")
            .len(),
        1
    );
    let text = written(&converted);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("golf reads the file");
    assert_eq!(read.warnings, vec![]);
    let parts: Vec<_> = read.assembly.parts().map(|(_, p)| p).collect();
    assert_eq!(parts.len(), 1);
    let rgb = |c: golf_core::part::Colour| [c.red, c.green, c.blue].map(f64::from);
    assert_eq!(parts[0].colour().map(rgb), Some(BODY));
    let faces: Vec<_> = parts[0]
        .faces()
        .map(|(key, _)| parts[0].face_colour(key).map(rgb))
        .collect();
    assert_eq!(faces, [Some(FACE)]);
}

#[test]
fn a_colour_out_of_range_is_not_written() {
    let values = "83 3 16 0.25 0.75 0.5 ";
    let nodes = sheet_annulus::nodes();
    assert!(nodes.contains(values), "the annulus has its colour");
    let red_out_of_range = nodes.replace(values, "83 3 16 1.5 0.75 0.5 ");
    let converted = convert_text(&records(&red_out_of_range));
    assert_eq!(converted.step.all("STYLED_ITEM").len(), 0);
}

#[test]
fn the_microstation_nut_is_a_solid_with_its_volume() {
    let converted = convert_file(golf_test_data::NUT_X_T);
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.faces_written, 4);
    assert_eq!(report.ring_vertices, 4);
    assert_eq!(
        report.geometry,
        counts(&[("CIRCLE", 4), ("CYLINDER", 2), ("PLANE", 2)])
    );
    // A tube 25.4 long with radii 25.4 and 12.7.
    let volume = solid_volume(&written(&converted), 4, 0);
    assert_near(
        volume,
        PI * (25.4 * 25.4 - 12.7 * 12.7) * 25.4,
        CURVED_VOLUME,
    );
}

#[test]
fn the_solidworks_block_is_a_solid_with_its_volume() {
    let converted = convert_file(golf_test_data::BLOCK_X_B);
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.faces_written, 6);
    assert_eq!(report.geometry, counts(&[("LINE", 12), ("PLANE", 6)]));
    let volume = solid_volume(&written(&converted), 6, 0);
    assert_near(volume, 100.0 * 20.0 * 60.0, PLANAR_VOLUME);
}

/// golf's volume of `Spine_A_H_PLOS.x_b` as converted, in cubic millimetres. It has no closed
/// form: this is the value measured with each face closed to its edges' curves, which its
/// tolerant edges let lie up to 6e-4 from the faces' trims.
const SPINE_VOLUME: f64 = 0.151_642_477_434_598;

#[test]
fn the_inventor_spine_is_written_whole_on_tolerant_edges() {
    let converted = convert_file(golf_test_data::SPINE_A_H_PLOS_X_B);
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.faces_written, 8);
    assert_eq!(report.isoparametric_edges, 1);
    assert_eq!(report.faces_left_out, BTreeMap::new());
    assert_eq!(
        report.curves_fitted,
        BTreeMap::from([(FitSource::TolerantEdge, 5)])
    );
    assert_eq!(
        report.geometry,
        counts(&[
            ("B_SURFACE", 2),
            ("CIRCLE", 2),
            ("CYLINDER", 2),
            ("PLANE", 4)
        ])
    );
    assert!(report.fit_deviation_max <= golf_xt_step::DEFAULT_FIT_TOLERANCE);
    // The fins' curves end within the vertices' tolerances of them, not on them.
    assert!(report.fit_vertex_gap_max > golf_xt_step::DEFAULT_FIT_TOLERANCE);
    // Its solid region has two shells; the box of each decides which is the void.
    assert_eq!(report.outer_shells_by_box, 1);
    assert_eq!(converted.step.all("BREP_WITH_VOIDS").len(), 1);
    let volume = solid_volume(&written(&converted), 8, 1);
    assert_near(volume, SPINE_VOLUME, 1e-6);
}

#[test]
fn bytes_that_are_no_cad_file_are_refused() {
    let result = convert_bytes(b"not a CAD file", &Options::default());
    assert!(
        matches!(result, Err(ConvertError::Extract(_))),
        "{result:?}"
    );
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The centre of [`OUTER`], in metres.
const OUTER_CENTRE: [f64; 3] = [0.005, 0.01, 0.015];

/// An ASSEMBLY whose first instance is `first_instance`.
fn assembly_node(xt: &mut Xt, index: u32, first_instance: u32) {
    use F::*;
    xt.node(
        10,
        index,
        &[
            I(index.into()),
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
            P(first_instance),
        ],
    );
}

/// An INSTANCE of `part` in `assembly`, placed by `transform` (0 for none), followed in the
/// assembly by `next`.
fn instance_node(xt: &mut Xt, index: u32, assembly: u32, part: u32, transform: u32, next: u32) {
    use F::*;
    xt.node(
        11,
        index,
        &[
            I(index.into()),
            P(0),
            I(1),
            P(part),
            P(transform),
            P(assembly),
            P(next),
            P(0),
            P(0),
            P(0),
        ],
    );
}

/// A TRANSFORM with `rotation` by rows, `translation` in metres and scale 1.
fn transform_node(
    xt: &mut Xt,
    index: u32,
    rotation: [[f64; 3]; 3],
    translation: [f64; 3],
    flag: i64,
) {
    use F::*;
    let mut fields = vec![I(index.into()), P(0), P(0), P(0)];
    fields.extend(rotation.iter().flatten().map(|&x| R(x)));
    fields.extend([V(translation), R(1.0), I(flag), V([0.0; 3])]);
    xt.node(100, index, &fields);
}

/// The rotation by `angle` about `axis`, by rows.
fn rotation_about(axis: [f64; 3], angle: f64) -> [[f64; 3]; 3] {
    let length = axis.iter().map(|x| x * x).sum::<f64>().sqrt();
    let k = axis.map(|x| x / length);
    let (sin, cos) = real::sin_cos(angle);
    let cross = [[0.0, -k[2], k[1]], [k[2], 0.0, -k[0]], [-k[1], k[0], 0.0]];
    let mut m = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let identity = if i == j { cos } else { 0.0 };
            m[i][j] = identity + sin * cross[i][j] + (1.0 - cos) * k[i] * k[j];
        }
    }
    m
}

fn transpose(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}

/// `R p + t` in millimetres, for `p` and `t` in metres and `R` by rows acting on columns.
fn moved_mm(rotation: [[f64; 3]; 3], translation: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| {
        let rotated: f64 = (0..3).map(|j| rotation[i][j] * p[j]).sum();
        (rotated + translation[i]) * 1000.0
    })
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f64>()
        .sqrt()
}

/// Reads the STEP text with golf and returns the centre of each placed solid in the world, in
/// millimetres, ordered by x.
fn placed_centres(text: &str) -> Vec<[f64; 3]> {
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("golf reads the file");
    assert_eq!(read.warnings, vec![]);
    let mut centres: Vec<[f64; 3]> = read
        .assembly
        .body_instances()
        .iter()
        .map(|instance| {
            let placed = read
                .assembly
                .placed_body(instance.key)
                .expect("the instance has its body");
            let part = read
                .assembly
                .part(placed.part)
                .expect("the body has its part");
            assert_eq!(part.validate(), vec![]);
            let centre = part
                .mass_properties()
                .expect("every face has a domain")
                .centre
                .expect("the solid has a volume");
            instance
                .placement
                .rigid()
                .transform_point(centre)
                .to_array()
        })
        .collect();
    centres.sort_by(|a, b| a[0].total_cmp(&b[0]));
    centres
}

fn assert_centres(actual: &[[f64; 3]], expected: &[[f64; 3]]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{actual:?} is not {expected:?}"
    );
    for (a, e) in actual.iter().zip(expected) {
        assert!(distance(*a, *e) <= 1e-9, "{actual:?} is not {expected:?}");
    }
}

#[test]
fn a_body_instanced_twice_reads_twice_each_where_its_transform_puts_it() {
    let rotation = rotation_about([1.0, 2.0, 2.0], PI / 3.0);
    let (moved, turned) = ([0.1, 0.0, 0.0], [0.02, -0.03, 0.05]);
    let mut xt = Xt::default();
    assembly_node(&mut xt, 1, 2);
    instance_node(&mut xt, 2, 1, 1001, 4, 3);
    instance_node(&mut xt, 3, 1, 1001, 5, 0);
    transform_node(&mut xt, 4, IDENTITY, moved, 1);
    transform_node(&mut xt, 5, rotation, turned, 3);
    xt.offset = 1000;
    boxes_nodes(&mut xt, &[OUTER]);
    let converted = convert_text(&xt.text());
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.assemblies_written, 1);
    assert_eq!(report.instances_placed, 2);
    assert_eq!(report.instances_not_rigid, 0);
    assert_eq!(report.instances_not_placed, 0);
    assert_eq!(converted.step.all("MANIFOLD_SOLID_BREP").len(), 1);
    assert_eq!(
        converted.step.all("NEXT_ASSEMBLY_USAGE_OCCURRENCE").len(),
        2
    );
    let centres = placed_centres(&written(&converted));
    let expected = [
        moved_mm(rotation, turned, OUTER_CENTRE),
        moved_mm(IDENTITY, moved, OUTER_CENTRE),
    ];
    assert_centres(&centres, &expected);
    // The transposed matrix would put the turned solid more than 5 mm away.
    let transposed = moved_mm(transpose(rotation), turned, OUTER_CENTRE);
    assert!(distance(transposed, expected[0]) > 5.0);
}

#[test]
fn a_nested_assembly_places_through_both_levels_beside_a_body_no_assembly_places() {
    let quarter_turn = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let alone = Cuboid {
        min: [0.3, 0.0, 0.0],
        max: [0.31, 0.01, 0.01],
        cavity: false,
    };
    let mut xt = Xt::default();
    // The part list holds the top assembly, the body it places, and a body nothing places.
    xt.part_list(&[2, 1001, 2001]);
    assembly_node(&mut xt, 2, 3);
    instance_node(&mut xt, 3, 2, 6, 5, 4);
    instance_node(&mut xt, 4, 2, 1001, 0, 0);
    transform_node(&mut xt, 5, IDENTITY, [0.0, 0.1, 0.0], 1);
    assembly_node(&mut xt, 6, 7);
    instance_node(&mut xt, 7, 6, 1001, 8, 0);
    transform_node(&mut xt, 8, quarter_turn, [0.05, 0.0, 0.0], 3);
    xt.offset = 1000;
    boxes_nodes(&mut xt, &[OUTER]);
    xt.offset = 2000;
    boxes_nodes(&mut xt, &[alone]);
    let converted = convert_text(&xt.text());
    let report = &converted.report;
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 2)])
    );
    assert_eq!(report.assemblies_written, 2);
    assert_eq!(report.instances_placed, 3);
    assert_eq!(report.instances_not_placed, 0);
    let centres = placed_centres(&written(&converted));
    // The quarter turn takes (5, 10, 15) to (-10, 5, 15); its transpose would give (10, -5, 15).
    assert_centres(
        &centres,
        &[[5.0, 10.0, 15.0], [40.0, 105.0, 15.0], [305.0, 5.0, 5.0]],
    );
}

#[test]
fn an_instance_that_closes_a_cycle_is_left_out() {
    let mut xt = Xt::default();
    assembly_node(&mut xt, 1, 2);
    instance_node(&mut xt, 2, 1, 4, 0, 0);
    assembly_node(&mut xt, 4, 5);
    instance_node(&mut xt, 5, 4, 1001, 0, 6);
    instance_node(&mut xt, 6, 4, 1, 0, 0);
    xt.offset = 1000;
    boxes_nodes(&mut xt, &[OUTER]);
    let converted = convert_text(&xt.text());
    let report = &converted.report;
    assert_eq!(report.assemblies_written, 2);
    assert_eq!(report.instances_placed, 2);
    assert_eq!(report.instances_not_placed, 1);
    let centres = placed_centres(&written(&converted));
    assert_centres(&centres, &[[5.0, 10.0, 15.0]]);
}

#[test]
fn a_reflected_instance_is_counted_and_written_at_its_own_coordinates() {
    let mirror = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut xt = Xt::default();
    assembly_node(&mut xt, 1, 2);
    instance_node(&mut xt, 2, 1, 1001, 3, 0);
    transform_node(&mut xt, 3, mirror, [0.2, 0.0, 0.0], 1 | 8);
    xt.offset = 1000;
    boxes_nodes(&mut xt, &[OUTER]);
    let converted = convert_text(&xt.text());
    let report = &converted.report;
    assert_eq!(report.instances_placed, 0);
    assert_eq!(report.instances_not_rigid, 1);
    assert_eq!(report.instances_not_placed, 0);
    let centres = placed_centres(&written(&converted));
    assert_centres(&centres, &[[5.0, 10.0, 15.0]]);
}

const ROUND_RADIUS: f64 = 0.002;
const ROUND_BLEND: u32 = 34;
const ROUND_FACE: u32 = 14;

fn rounded_block_text(spine_sense: char, blend_sense: char, have_spine: bool) -> String {
    use F::*;
    let mut xt = Xt::default();
    let [w, d, h] = OUTER.max;
    let r = ROUND_RADIUS;
    let (cx, cy) = (w - r, d - r);
    let (x, y, z) = (unit(0), unit(1), unit(2));
    let corners = [[0.0, 0.0], [w, 0.0], [w, cy], [cx, d], [0.0, d]];
    let point = |i: usize| {
        let [x, y] = corners[i % 5];
        [x, y, if i < 5 { 0.0 } else { h }]
    };
    let rings = [
        vec![4, 3, 2, 1, 0],
        vec![5, 6, 7, 8, 9],
        vec![0, 1, 6, 5],
        vec![1, 2, 7, 6],
        vec![2, 3, 8, 7],
        vec![3, 4, 9, 8],
        vec![4, 0, 5, 9],
    ];
    let edges: Vec<_> = (0..5)
        .map(|i| (i, (i + 1) % 5))
        .chain((0..5).map(|i| (i + 5, (i + 1) % 5 + 5)))
        .chain((0..5).map(|i| (i, i + 5)))
        .collect();
    let face_id = |i: usize| 10 + i as u32;
    let loop_id = |i: usize| 20 + i as u32;
    let surface_id = |i: usize| 30 + i as u32;
    let edge_id = |i: usize| 40 + i as u32;
    let curve_id = |i: usize| 60 + i as u32;
    let vertex_id = |i: usize| 80 + i as u32;
    let point_id = |i: usize| 90 + i as u32;
    let fin_id = |i: usize| 100 + i as u32;
    let mut fins = Vec::new();
    let mut offsets = Vec::new();
    for (f, ring) in rings.iter().enumerate() {
        offsets.push(fins.len());
        for (k, &a) in ring.iter().enumerate() {
            let b = ring[(k + 1) % ring.len()];
            let e = edges
                .iter()
                .position(|&(s, t)| (s, t) == (a, b) || (s, t) == (b, a))
                .expect("each segment of the ring is an edge");
            fins.push((f, k, e, b, edges[e].0 == a));
        }
    }

    xt.node(
        12,
        BODY,
        &[
            I(1000),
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
            P(surface_id(0)),
            P(curve_id(0)),
            P(point_id(0)),
            P(EXTERIOR),
            P(edge_id(0)),
            P(vertex_id(0)),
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
            P(face_id(0)),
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
            P(face_id(0)),
            P(0),
            P(0),
            P(3),
            P(0),
        ],
    );

    let face_ids: Vec<_> = (0..rings.len()).map(face_id).collect();
    let surface_ids: Vec<_> = (0..rings.len()).map(surface_id).collect();
    let outward = [
        z.map(|a| -a),
        z,
        y.map(|a| -a),
        x,
        [0.0; 3],
        y,
        x.map(|a| -a),
    ];
    for (f, ring) in rings.iter().enumerate() {
        let face = face_id(f);
        let surface = surface_id(f);
        let (previous, next) = chain(&face_ids, face);
        let sense = if face == ROUND_FACE && spine_sense == '+' {
            blend_sense
        } else {
            '+'
        };
        xt.node(
            14,
            face,
            &[
                I(face.into()),
                P(0),
                Null,
                P(next),
                P(previous),
                P(loop_id(f)),
                P(5),
                P(surface),
                C(sense),
                P(0),
                P(0),
                P(next),
                P(previous),
                P(4),
            ],
        );
        xt.node(
            15,
            loop_id(f),
            &[
                I(loop_id(f).into()),
                P(0),
                P(fin_id(offsets[f])),
                P(face),
                P(0),
            ],
        );
        let (previous, next) = chain(&surface_ids, surface);
        let mut fields = vec![I(surface.into()), P(0), P(face), P(next), P(previous), P(0)];
        if surface == ROUND_BLEND {
            fields.extend([
                C(blend_sense),
                C('R'),
                P(surface_id(3)),
                P(surface_id(5)),
                P(if have_spine { 76 } else { 0 }),
                R(-r),
                R(-r),
                R(1.0),
                R(1.0),
                P(0),
                P(0),
                P(0),
                P(0),
            ]);
            xt.node(56, surface, &fields);
        } else {
            fields.extend([
                C('+'),
                V(point(ring[0])),
                V(outward[f]),
                V(if f < 2 { x } else { z }),
            ]);
            xt.node(50, surface, &fields);
        }
    }
    let edge_ids: Vec<_> = (0..edges.len()).map(edge_id).collect();
    let curve_ids: Vec<_> = (0..edges.len()).map(curve_id).chain([75, 76]).collect();
    for (i, &(a, b)) in edges.iter().enumerate() {
        let edge = edge_id(i);
        let curve = curve_id(i);
        let fin = fins
            .iter()
            .position(|&(_, _, e, _, positive)| e == i && positive)
            .expect("each edge has a forward use");
        let (previous, next) = chain(&edge_ids, edge);
        xt.node(
            16,
            edge,
            &[
                I(edge.into()),
                P(0),
                Null,
                P(fin_id(fin)),
                P(previous),
                P(next),
                P(curve),
                P(0),
                P(0),
                P(BODY),
            ],
        );
        let (previous, next) = chain(&curve_ids, curve);
        let mut fields = vec![
            I(curve.into()),
            P(0),
            P(edge),
            P(next),
            P(previous),
            P(0),
            C('+'),
        ];
        let start = point(a);
        if i == 2 || i == 7 {
            fields.extend([V([cx, cy, start[2]]), V(z), V(x), R(r)]);
            xt.node(31, curve, &fields);
        } else {
            let end = point(b);
            let axis = (0..3)
                .find(|&j| start[j] != end[j])
                .expect("a nonempty axis-aligned edge");
            fields.extend([
                V(start),
                V(unit(axis).map(|v| v * (end[axis] - start[axis]).signum())),
            ]);
            xt.node(30, curve, &fields);
        }
    }
    // The spine extends beyond both ends of the block.
    xt.node(
        30,
        75,
        &[
            I(75),
            P(0),
            P(0),
            P(76),
            P(curve_id(14)),
            P(0),
            C('+'),
            V([cx, cy, 0.0]),
            V(z),
        ],
    );
    xt.node(
        133,
        76,
        &[
            I(76),
            P(0),
            P(0),
            P(0),
            P(75),
            P(0),
            C(spine_sense),
            P(75),
            V([cx, cy, -0.01]),
            V([cx, cy, 0.04]),
            R(-0.01),
            R(0.04),
        ],
    );

    let vertex_ids: Vec<_> = (0..10).map(vertex_id).collect();
    let point_ids: Vec<_> = (0..10).map(point_id).collect();
    for (i, &vertex) in vertex_ids.iter().enumerate() {
        let p = point_id(i);
        let fin = fins
            .iter()
            .position(|&(_, _, _, b, _)| b == i)
            .expect("a fin ends at each vertex");
        let (previous, next) = chain(&vertex_ids, vertex);
        xt.node(
            18,
            vertex,
            &[
                I(vertex.into()),
                P(0),
                P(fin_id(fin)),
                P(previous),
                P(next),
                P(p),
                Null,
                P(BODY),
            ],
        );
        let (previous, next) = chain(&point_ids, p);
        xt.node(
            29,
            p,
            &[
                I(p.into()),
                P(0),
                P(vertex),
                P(next),
                P(previous),
                V(point(i)),
            ],
        );
    }
    for (i, &(f, k, e, end, positive)) in fins.iter().enumerate() {
        let count = rings[f].len();
        let at = |k| fin_id(offsets[f] + k);
        let other = fins
            .iter()
            .enumerate()
            .position(|(j, fin)| i != j && fin.2 == e)
            .expect("each edge has two fins");
        let next_at_vertex = fins
            .iter()
            .enumerate()
            .skip(i + 1)
            .find(|(_, fin)| fin.3 == end)
            .map_or(0, |(j, _)| fin_id(j));
        xt.node(
            17,
            fin_id(i),
            &[
                P(0),
                P(loop_id(f)),
                P(at((k + 1) % count)),
                P(at((k + count - 1) % count)),
                P(vertex_id(end)),
                P(fin_id(other)),
                P(edge_id(e)),
                P(0),
                P(next_at_vertex),
                C(if positive { '+' } else { '-' }),
            ],
        );
    }
    xt.text()
}

fn fitted_blend_spline(step: &StepData) -> golf_xt::model::nurbs::NurbsSurface {
    use golf_xt::model::nurbs::Knots;
    use golf_xt::model::nurbs::NurbsSurface;
    let surfaces = step.all("B_SPLINE_SURFACE_WITH_KNOTS");
    assert_eq!(surfaces.len(), 1);
    let spline = surfaces[0]
        .simple()
        .expect("the fitted surface is polynomial");
    let rows = spline.list(3).expect("control net");
    let mut values = Vec::new();
    let mut v_count = 0;
    for row in rows {
        let row = row.as_list().expect("row of control points");
        v_count = row.len();
        for id in row {
            let point = step
                .record(
                    id.as_ref_id().expect("control point reference"),
                    "CARTESIAN_POINT",
                )
                .expect("control point");
            values.extend(point.reals(1).expect("point coordinates"));
        }
    }
    let knots = |axis: usize, count| {
        assert_eq!(spline.integer(1 + axis).expect("degree"), 3);
        Knots::new(
            3,
            spline.reals(10 + axis).expect("knots"),
            spline
                .integers(8 + axis)
                .expect("multiplicities")
                .into_iter()
                .map(|m| m as usize)
                .collect(),
            count,
            false,
        )
        .expect("clamped cubic knots")
    };
    NurbsSurface::new(knots(0, rows.len()), knots(1, v_count), &values, 3, false)
        .expect("a bicubic control net")
}

#[test]
fn a_blended_block_reads_as_a_solid_on_a_fitted_cylinder_in_either_sense() {
    use golf_xt::model::FaceId;
    use golf_xt::model::Model;
    use golf_xt::model::SurfaceId;
    for (spine_sense, blend_sense, same_sense) in
        [('+', '+', true), ('+', '-', true), ('-', '-', false)]
    {
        let xt = rounded_block_text(spine_sense, blend_sense, true);
        let file = XtFile::parse(xt.as_bytes()).expect("the block fixture parses");
        let converted = convert(&file, &Options::default());
        let report = &converted.report;
        assert_eq!(report.faces_left_out, BTreeMap::new());
        assert_eq!(report.faces_written, 7);
        assert_eq!(
            report.bodies_written(),
            BTreeMap::from([(BodyForm::Solid, 1)])
        );
        assert_eq!(report.blend_fits.surfaces, 1);
        let tolerance = golf_xt_step::DEFAULT_FIT_TOLERANCE;
        assert!(report.blend_fits.deviation_max <= tolerance);
        assert!(report.blend_fits.edge_gap_max <= tolerance);

        let text = written(&converted);
        let back = StepData::parse(text.as_bytes()).expect("the converted block parses");
        let (_, face) = report.bodies[0]
            .faces
            .iter()
            .find(|(f, _)| *f == FaceId(ROUND_FACE))
            .expect("the blended face was written");
        assert_eq!(
            back.record(*face, "ADVANCED_FACE")
                .expect("the blend face")
                .boolean(3),
            Ok(same_sense)
        );

        let fit = fitted_blend_spline(&back);
        assert_eq!(report.blend_fits.largest_net, [fit.n_u(), fit.n_v()]);
        let [w, d, h] = OUTER.max.map(|x| 1000.0 * x);
        let r = 1000.0 * ROUND_RADIUS;
        for j in 0..=200 {
            let v = f64::from(j) / 200.0;
            let a = if spine_sense == '+' { 1.0 - v } else { v } * PI / 2.0;
            for u in [0.0, 0.17, 0.5, 0.87, 1.0] {
                let p = fit.eval(u, v).0;
                let cylinder = [w - r + r * real::cos(a), d - r + r * real::sin(a), p[2]];
                assert!(
                    distance(p, cylinder) <= FIT_TOLERANCE_MM,
                    "{p:?}, {cylinder:?}"
                );
            }
        }
        // The support extends 10 mm beyond both block ends, so these limits identify a local fit.
        assert_near(fit.eval(0.0, 0.5).0[2], -h / 32.0, PLANAR_VOLUME);
        assert_near(fit.eval(1.0, 0.5).0[2], h + h / 32.0, PLANAR_VOLUME);

        let model = Model::build(&file);
        let original = model
            .surface_eval(SurfaceId(ROUND_BLEND), OUTER.max[2] / 2.0, 0.5)
            .expect("the model evaluates the middle of the blend");
        let (_, du, dv) = fit.eval(0.5, 0.5);
        let natural = [
            du[1] * dv[2] - du[2] * dv[1],
            du[2] * dv[0] - du[0] * dv[2],
            du[0] * dv[1] - du[1] * dv[0],
        ];
        let normal = original.normal.expect("the model gives a normal");
        let alignment: f64 = natural.into_iter().zip(normal).map(|(a, b)| a * b).sum();
        assert_eq!(alignment.is_sign_positive(), blend_sense == '+');

        let volume = w * d * h - (1.0 - PI / 4.0) * r * r * h;
        let volume_error = FIT_TOLERANCE_MM * (PI / 2.0) * r * h;
        assert_near(solid_volume(&text, 7, 0), volume, volume_error / volume);
    }
}

#[test]
fn a_blend_without_an_evaluable_spine_is_counted_and_left_out() {
    let converted = convert_text(&rounded_block_text('+', '+', false));
    let report = &converted.report;
    assert_eq!(
        report.faces_left_out,
        BTreeMap::from([(Omission::BlendNotEvaluated, 1)])
    );
    assert_eq!(report.faces_written, 6);
    assert_eq!(report.blend_fits.surfaces, 0);
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::SolidAsSurfaceModel, 1)])
    );
    let text = written(&converted);
    let back = StepData::parse(text.as_bytes()).expect("the remaining faces parse");
    assert_eq!(back.all("ADVANCED_FACE").len(), 6);
    assert_eq!(back.all("B_SPLINE_SURFACE_WITH_KNOTS").len(), 0);
}

#[test]
fn an_open_blend_can_use_more_control_points_than_an_edge_fit() {
    let xt = rounded_block_text('+', '+', true);
    let file = XtFile::parse(xt.as_bytes()).expect("the block fixture parses");
    let options = Options {
        fit_tolerance: 1e-14,
        ..Options::default()
    };
    let converted = convert(&file, &options);
    let report = &converted.report;
    assert_eq!(report.faces_left_out, BTreeMap::new());
    assert_eq!(report.faces_written, 7);
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.blend_fits.surfaces, 1);
    let [nu, nv] = report.blend_fits.largest_net;
    assert!(
        nu * nv > golf_xt_step::MAX_FIT_CONTROL_POINTS,
        "{nu} × {nv}"
    );
    assert!(report.blend_fits.deviation_max <= options.fit_tolerance);
    assert!(report.blend_fits.edge_gap_max <= options.fit_tolerance);

    let text = written(&converted);
    let [w, d, h] = OUTER.max.map(|x| 1000.0 * x);
    let r = 1000.0 * ROUND_RADIUS;
    let volume = w * d * h - (1.0 - PI / 4.0) * r * r * h;
    assert_near(solid_volume(&text, 7, 0), volume, CURVED_VOLUME);
}

#[test]
fn a_full_period_blend_reads_as_one_face_on_a_closed_spline() {
    let converted = convert_text(&rod_text(Side::Blend));
    let report = &converted.report;
    assert_eq!(report.faces_left_out, BTreeMap::new());
    assert_eq!(report.faces_written, 3);
    assert_eq!(
        report.bodies_written(),
        BTreeMap::from([(BodyForm::Solid, 1)])
    );
    assert_eq!(report.blend_fits.surfaces, 1);
    assert!(report.blend_fits.deviation_max <= golf_xt_step::DEFAULT_FIT_TOLERANCE);
    assert!(report.blend_fits.edge_gap_max <= golf_xt_step::DEFAULT_FIT_TOLERANCE);

    let text = written(&converted);
    let step = StepData::parse(text.as_bytes()).expect("the converted rod parses");
    let spline = step.all("B_SPLINE_SURFACE_WITH_KNOTS")[0]
        .simple()
        .expect("the fitted surface");
    assert_eq!(spline.boolean(5), Ok(true));
    assert_eq!(spline.boolean(6), Ok(false));
    let fit = fitted_blend_spline(&step);
    for j in 0..fit.n_v() {
        assert_eq!(fit.pole(0, j), fit.pole(fit.n_u() - 1, j));
    }

    let h = ROD_BLEND_RADIUS * 1000.0;
    let a = (ROD_RADIUS - ROD_BLEND_RADIUS) * 1000.0;
    let volume = PI * h * (a * a + PI * a * h / 2.0 + 2.0 * h * h / 3.0);
    let error = FIT_TOLERANCE_MM * (2.0 * PI * (a + h)) * (PI * h / 2.0);
    assert_near(solid_volume(&text, 3, 0), volume, error / volume);
}

fn solidworks_file(sections: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 0, 0, 0, 0, 4];
    for (name, data) in sections {
        let size = u16::try_from(data.len()).expect("fixture fits in one deflate block");
        let crc = !data.iter().fold(!0_u32, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |bits, _| {
                (bits >> 1) ^ (0xEDB8_8320 * (bits & 1))
            })
        });
        bytes.extend([0, 0, 0, 0, 20, 0, 6, 0, 8, 0, 0, 0, 0, 0]);
        bytes.extend(crc.to_le_bytes());
        bytes.extend((u32::from(size) + 5).to_le_bytes());
        bytes.extend(u32::from(size).to_le_bytes());
        bytes.extend((name.len() as u16).to_le_bytes());
        bytes.extend([0, 0]);
        bytes.extend(name.bytes().map(|byte| byte.rotate_left(4)));
        bytes.push(1);
        bytes.extend(size.to_le_bytes());
        bytes.extend((!size).to_le_bytes());
        bytes.extend_from_slice(data);
    }
    bytes
}

#[test]
fn solidworks_assembly_paths_place_shared_configured_parts_and_report_omissions() {
    use std::fs;

    let scratch = std::env::temp_dir().join(format!("xt-step-sldasm-{}", std::process::id()));
    let root = scratch.join("assembly");
    fs::create_dir_all(root.join("parts")).expect("create the part folder");
    fs::create_dir_all(root.join("sub")).expect("create the sub-assembly folder");
    let path = root.join("Main.SLDASM");
    let tree = br#"<swSolidWorks>
      <swHeader>
        <swFile id="branch" swDocType="ASSEMBLY" swPath="C:\lost\Branch.sldasm"/>
        <swFile id="pin" swDocType="PART" swPath="PARTS\pin.sldprt"/>
        <swFile id="nested-pin" swDocType="PART" swPath="..\parts\Pin.sldprt"/>
        <swFile id="outside" swDocType="PART" swPath="..\outside.sldprt"/>
        <swFile id="link" swDocType="PART" swPath="outside.sldprt"/>
        <swFile id="unc" swDocType="PART" swPath="\\host\share\outside.sldprt"/>
        <swFile id="broken" swDocType="PART" swPath="broken.sldprt"/>
      </swHeader>
      <swModelList>
        <swModel id="root">
          <swReference swName="direct" swModelRef="pin"/>
          <swReference swName="branch" swModelRef="branch"
            swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0 0.1 0 1" swHidden="YES"/>
          <swReference swName="fallback" swModelRef="pin" swConfigurationName="Unknown"
            swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.1 0 0 1"/>
          <swReference swName="external" swModelRef="outside"/>
          <swReference swName="link" swModelRef="link"/>
          <swReference swName="unc" swModelRef="unc"/>
          <swReference swName="broken" swModelRef="broken"/>
          <swReference swName="scaled" swModelRef="pin"
            swTransform="2 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"/>
          <swReference swName="suppressed" swModelRef="outside" swSuppressed="YES"/>
        </swModel>
        <swModel id="branch" swFileRef="branch">
          <swReference swName="turned" swModelRef="nested-pin" swExcludeFromBOM="YES"
            swTransform="0 1 0 0 -1 0 0 0 0 0 1 0 0.05 0 0 1"/>
        </swModel>
        <swModel id="pin" swFileRef="pin" swConfigurationName="Wide"/>
        <swModel id="nested-pin" swFileRef="nested-pin" swConfigurationName="Wide"/>
        <swModel id="outside" swFileRef="outside"/>
        <swModel id="link" swFileRef="link"/>
        <swModel id="unc" swFileRef="unc"/>
        <swModel id="broken" swFileRef="broken"/>
      </swModelList>
      <swConfigurationList><swConfiguration swModelRef="root"/></swConfigurationList>
    </swSolidWorks>"#;
    let tree_file = solidworks_file(&[("swXmlContents/COMPINSTANCETREE", tree)]);
    fs::write(&path, &tree_file).expect("write the assembly");
    fs::write(root.join("sub/branch.sldasm"), &tree_file).expect("write the sub-assembly");
    fs::write(root.join("broken.sldprt"), b"not CAD").expect("write the broken part");
    fs::write(root.join("Pin.sldprt"), b"not CAD").expect("write the fallback decoy");

    let mut base_xt = Xt::default();
    boxes_nodes(&mut base_xt, &[OUTER]);
    let base = base_xt.text_with_guise(" (partition)");
    let mut wide_xt = Xt::default();
    wide_xt.part_list(&[1001, 2001]);
    wide_xt.offset = 1000;
    boxes_nodes(
        &mut wide_xt,
        &[Cuboid {
            max: [0.02, 0.02, 0.03],
            ..OUTER
        }],
    );
    wide_xt.offset = 2000;
    boxes_nodes(
        &mut wide_xt,
        &[Cuboid {
            min: [0.03, 0.0, 0.0],
            max: [0.04, 0.01, 0.01],
            ..OUTER
        }],
    );
    let wide = wide_xt.text_with_guise(" (partition)");
    let configurations = br#"<swSolidWorks>
      <swConfiguration swID="0" swName="Default" swMostRecentConfiguration="YES"/>
      <swConfiguration swID="1" swName="Wide"/>
    </swSolidWorks>"#;
    let part = solidworks_file(&[
        ("swXmlContents/Features", configurations),
        ("Contents/Config-0-Partition", base.as_bytes()),
        ("Contents/Config-1-Partition", wide.as_bytes()),
    ]);
    fs::write(root.join("parts/Pin.sldprt"), &part).expect("write both configurations");
    fs::write(scratch.join("outside.sldprt"), &part).expect("write the out-of-tree part");
    #[cfg(unix)]
    std::os::unix::fs::symlink(scratch.join("outside.sldprt"), root.join("outside.sldprt"))
        .expect("create an out-of-tree link");

    let result = convert_path(&path, &Options::default());
    let imported = wide_xt.text();
    fs::write(
        root.join("parts/Pin.sldprt"),
        solidworks_file(&[
            ("swXmlContents/Features", configurations),
            ("Contents/Config-0-Partition", base.as_bytes()),
            ("Config-1-FeatureBodies/LocalBodies", imported.as_bytes()),
        ]),
    )
    .expect("write the wide configuration as imported bodies");
    let imported_result = convert_path(&path, &Options::default());
    fs::remove_dir_all(&scratch).expect("remove the fixture files");
    let Converted { step, report } = result.expect("convert the assembly");
    let text = step.write().expect("write the assembly");
    assert!(matches!(
        convert_bytes(&tree_file, &Options::default()),
        Err(ConvertError::AssemblyNeedsPath)
    ));
    let parsed = StepData::parse(text.as_bytes()).expect("read the STEP structure");
    assert_eq!(parsed.all("MANIFOLD_SOLID_BREP").len(), 3, "{report}");
    assert_eq!(parsed.all("NEXT_ASSEMBLY_USAGE_OCCURRENCE").len(), 6);
    assert_eq!(report.assemblies_written, 3);
    assert_eq!(report.instances_placed, 6);
    assert_eq!(report.instances_not_rigid, 1);
    let assembly = report.solidworks_assembly.expect("assembly diagnostics");
    assert_eq!(assembly.components_found, 6);
    assert_eq!(assembly.components_missing, 3);
    assert_eq!(assembly.components_left_out.values().sum::<usize>(), 5);
    assert_eq!(
        assembly.configurations_not_found,
        counts(&[("pin.sldprt (Unknown)", 1)])
    );
    assert_centres(
        &placed_centres(&text),
        &[
            [10.0, 10.0, 15.0],
            [35.0, 5.0, 5.0],
            [40.0, 110.0, 15.0],
            [45.0, 135.0, 5.0],
            [105.0, 10.0, 15.0],
        ],
    );
    let Converted {
        step: imported_step,
        report: imported_report,
    } = imported_result.expect("convert the imported bodies");
    let imported_text = imported_step.write().expect("write the imported bodies");
    assert!(
        imported_text == text,
        "partition and feature-body geometry differ"
    );
    assert_eq!(imported_report.solidworks_assembly, Some(assembly));
}
