/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::nurbs::Spline;
use golf_spaces::Point3;
use golf_spaces::real::cos;
use golf_spaces::real::sin;

#[derive(Default)]
struct Text {
    records: Vec<String>,
}

impl Text {
    fn add(&mut self, record: String) -> usize {
        self.records.push(record);
        self.records.len()
    }

    fn point(&mut self, p: Point3) -> usize {
        self.add(format!("CARTESIAN_POINT('',({},{},{}))", p.x, p.y, p.z))
    }

    fn spline(&mut self, spline: &Spline<Point3>) -> usize {
        let controls = spline
            .control_points()
            .map(|p| {
                let id = self.point(p);
                format!("#{id}")
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut knots = Vec::<f64>::new();
        let mut multiplicities = Vec::<usize>::new();
        for &knot in spline.knots().knots() {
            if knots.last() == Some(&knot) {
                *multiplicities
                    .last_mut()
                    .expect("a knot has a multiplicity") += 1;
            } else {
                knots.push(knot);
                multiplicities.push(1);
            }
        }
        self.add(format!("B_SPLINE_CURVE_WITH_KNOTS('',{},({controls}),.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)", spline.degree(), multiplicities.iter().map(ToString::to_string).collect::<Vec<_>>().join(","), knots.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")))
    }

    fn face(&mut self, edges: &[(usize, bool)], surface: usize, same: bool) -> usize {
        let uses = edges
            .iter()
            .map(|&(edge, forward)| {
                let id = self.add(format!(
                    "ORIENTED_EDGE('',*,*,#{edge},.{direction}.)",
                    direction = if forward { "T" } else { "F" }
                ));
                format!("#{id}")
            })
            .collect::<Vec<_>>()
            .join(",");
        let row = self.add(format!("EDGE_LOOP('',({uses}))"));
        let bound = self.add(format!("FACE_OUTER_BOUND('',#{row},.T.)"));
        self.add(format!(
            "ADVANCED_FACE('',(#{bound}),#{surface},.{direction}.)",
            direction = if same { "T" } else { "F" }
        ))
    }
}

pub(crate) fn crossing_torus_solid(inward: f64, crossing: bool) -> (String, usize) {
    // A small torus patch, closed below by a plane and three vertically ruled walls.
    // One spline's tube angle changes sign before it reaches the shared vertex.
    // Its inward normal displacement separates its spatial curve from the rim.
    const MAJOR: f64 = 10.;
    const MINOR: f64 = 2.;
    const BOTTOM: f64 = -2.;
    let on_torus = |u: f64, v: f64, inward: f64| {
        let radius = MINOR - inward;
        Point3::new(
            (MAJOR + radius * cos(v)) * cos(u),
            (MAJOR + radius * cos(v)) * sin(u),
            radius * sin(v),
        )
    };
    let parameters = (0..=32).map(|i| i as f64 / 32.).collect::<Vec<_>>();
    let top_points = [
        parameters
            .iter()
            .map(|&t| {
                on_torus(
                    0.3 * t,
                    if crossing {
                        0.1875 * (1. - t) * (0.8 - t)
                    } else {
                        0.15 * (1. - t)
                    },
                    inward * 4. * t * (1. - t) * (1. + 0.2 * t),
                )
            })
            .collect::<Vec<_>>(),
        parameters
            .iter()
            .map(|&t| on_torus(0.3 * (1. - t), 0., 0.))
            .collect::<Vec<_>>(),
        parameters
            .iter()
            .map(|&t| on_torus(0., 0.15 * t, 0.))
            .collect::<Vec<_>>(),
    ];
    let mut text = Text::default();
    let origin = text.point(Point3::ZERO);
    let z = text.add("DIRECTION('',(0.,0.,1.))".into());
    let x = text.add("DIRECTION('',(1.,0.,0.))".into());
    let down = text.add("DIRECTION('',(0.,0.,-1.))".into());
    let down = text.add(format!("VECTOR('',#{down},1.)"));
    let axis = text.add(format!("AXIS2_PLACEMENT_3D('',#{origin},#{z},#{x})"));
    let torus = text.add(format!("TOROIDAL_SURFACE('',#{axis},{MAJOR},{MINOR})"));
    let bottom_origin = text.point(Point3::new(0., 0., BOTTOM));
    let bottom_axis = text.add(format!("AXIS2_PLACEMENT_3D('',#{bottom_origin},#{z},#{x})"));
    let plane = text.add(format!("PLANE('',#{bottom_axis})"));
    let mut vertices = Vec::new();
    let mut vertex_points = Vec::new();
    for bottom in [false, true] {
        for points in &top_points {
            let mut p = points[0];
            if bottom {
                p.z = BOTTOM;
            }
            let p = text.point(p);
            vertex_points.push(p);
            vertices.push(text.add(format!("VERTEX_POINT('',#{p})")));
        }
    }
    let mut edges = Vec::new();
    let mut curves = Vec::new();
    for bottom in [false, true] {
        for (i, points) in top_points.iter().enumerate() {
            let points = points
                .iter()
                .map(|&p| {
                    if bottom {
                        Point3::new(p.x, p.y, BOTTOM)
                    } else {
                        p
                    }
                })
                .collect::<Vec<_>>();
            let spline = Spline::interpolate(&parameters, &points, 3, [None, None])
                .expect("smooth constructed edge interpolates");
            let curve = text.spline(&spline);
            let offset = if bottom { 3 } else { 0 };
            let (a, b) = (vertices[offset + i], vertices[offset + (i + 1) % 3]);
            curves.push(curve);
            edges.push(text.add(format!("EDGE_CURVE('',#{a},#{b},#{curve},.T.)")));
        }
    }
    for i in 0..3 {
        let point = vertex_points[i];
        let curve = text.add(format!("LINE('',#{point},#{down})"));
        let (a, b) = (vertices[i], vertices[3 + i]);
        edges.push(text.add(format!("EDGE_CURVE('',#{a},#{b},#{curve},.T.)")));
    }
    let mut faces = vec![
        text.face(
            &[(edges[0], true), (edges[1], true), (edges[2], true)],
            torus,
            false,
        ),
        text.face(
            &[(edges[5], false), (edges[4], false), (edges[3], false)],
            plane,
            true,
        ),
    ];
    for i in 0..3 {
        let curve = curves[i];
        let surface = text.add(format!("SURFACE_OF_LINEAR_EXTRUSION('',#{curve},#{down})"));
        faces.push(text.face(
            &[
                (edges[i], false),
                (edges[6 + i], true),
                (edges[3 + i], true),
                (edges[6 + (i + 1) % 3], false),
            ],
            surface,
            false,
        ));
    }
    let named_face = faces[0];
    text.records[named_face - 1] = text.records[named_face - 1]
        .replace("ADVANCED_FACE('',", "ADVANCED_FACE('torus inspection',");
    let shell = text.add(format!(
        "CLOSED_SHELL('',({}))",
        faces
            .iter()
            .map(|f| format!("#{f}"))
            .collect::<Vec<_>>()
            .join(",")
    ));
    let body = text.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let unit = text.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))".into());
    let context = text.add(format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#{unit}))REPRESENTATION_CONTEXT('',''))"));
    text.add(format!(
        "ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{axis},#{body}),#{context})"
    ));
    (
        format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{}\nENDSEC;END-ISO-10303-21;",
            text.records
                .iter()
                .enumerate()
                .map(|(i, record)| format!("#{}={record};", i + 1))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        named_face,
    )
}

pub(crate) fn export_part(part: std::sync::Arc<golf_core::part::Part>) -> String {
    let mut assembly = golf_core::part::Assembly::new();
    let key = assembly
        .store_part(part.clone())
        .expect("store comparison part");
    for owner in part.owners() {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner,
                    name: "constructed solid".into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::identity(),
                },
            )
            .expect("place comparison part");
    }
    crate::write(&assembly, &Default::default()).expect("comparison STEP export")
}
