/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! `fillet` and `chamfer` of edges at a seam, an edge one face uses twice, of parts read from STEP
//! files, from the fillets part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::PI;

use common::edit_fork;
use golf_core::mesh::Tolerance;
use golf_core::part::EdgeKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_spaces::Point3;

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;

fn mesh_closed(part: &Part) {
    let mesh = common::whole_mesh(part, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

fn volume(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

fn check(part: &Part, expected: f64, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let found = volume(part);
    assert!(
        (found - expected).abs() <= VOLUME * expected,
        "the volume is {found}, not {expected}"
    );
    assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
    mesh_closed(part);
}

fn point(part: &Part, v: golf_core::part::VertexKey) -> Point3 {
    part.vertex(v).expect("the vertex exists").point_local()
}

/// The edges whose two ends `keep` accepts.
fn edges(part: &Part, keep: impl Fn(Point3, Point3) -> bool) -> Vec<EdgeKey> {
    part.edges()
        .filter(|(_, rec)| {
            let [a, b] = rec.ends().map(|v| point(part, v));
            keep(a, b)
        })
        .map(|(e, _)| e)
        .collect()
}

/// The names of the kinds of the faces' surfaces, sorted.
fn kinds(part: &Part) -> Vec<&'static str> {
    use golf_core::geometry::Surface;
    let mut names = part
        .faces()
        .map(|(_, rec)| match *rec.surface_local().as_geometry() {
            Surface::Plane(_) => "plane",
            Surface::Cylinder(_) => "cylinder",
            Surface::Cone(_) => "cone",
            Surface::Torus(_) => "torus",
            Surface::Sphere(_) => "sphere",
            Surface::Revolution(_) => "revolution",
            Surface::Sweep(_) => "sweep",
            Surface::Nurbs(_) => "nurbs",
            _ => "other",
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// The share of the square of a ball's radius r that a round of a right-angled convex edge takes
/// off its section, `1 - π/4`, and its centroid's distance from the edge along each face, as a
/// share of r, `(10 - 3π) / (12 - 3π)`.
fn corner_region() -> (f64, f64) {
    (1. - PI / 4., (10. - 3. * PI) / (12. - 3. * PI))
}

/// A cylinder of radius 7.9375 and height 4 whose wall has a seam edge, as many files give one.
const SEAMED_CYLINDER: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(-7.9375,0.,0.));
#4=CARTESIAN_POINT('',(-7.9375,0.,4.));
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#10=CYLINDRICAL_SURFACE('',#8,7.9375);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=CIRCLE('',#8,7.9375);
#14=CIRCLE('',#9,7.9375);
#15=VECTOR('',#5,1.);
#16=LINE('',#3,#15);
#20=VERTEX_POINT('',#3);
#21=VERTEX_POINT('',#4);
#30=EDGE_CURVE('',#20,#20,#13,.T.);
#31=EDGE_CURVE('',#21,#21,#14,.T.);
#32=EDGE_CURVE('',#20,#21,#16,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#50=EDGE_LOOP('',(#40,#41,#42,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#10,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#11,.F.);
#56=EDGE_LOOP('',(#45));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#12,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

/// [`SEAMED_CYLINDER`] as golf reads it.
fn seamed_cylinder() -> Part {
    let read = golf_step_io::read(SEAMED_CYLINDER.as_bytes(), &Default::default())
        .expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.fork().expect("an independent part").0
}

/// The volume of [`SEAMED_CYLINDER`] with `rims` of its rims rounded to radius `r`: each round
/// takes off its section turned about the axis, by Pappus.
fn seamed_cylinder_rounded(rims: f64, r: f64) -> f64 {
    let radius = 7.9375;
    let (area, centroid) = corner_region();
    PI * radius * radius * 4. - rims * area * r * r * 2. * PI * (radius - centroid * r)
}

#[test]
fn a_rim_whose_vertex_has_a_seam_on_it_rounds_and_the_seam_runs_to_the_round() {
    let part = seamed_cylinder();
    let top = edges(&part, |a, b| a == b && a.z > 2.);
    assert_eq!(top.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).expect("the rim rounds");
    // The seam runs from the bottom rim to where the round touches the wall.
    check(&round, seamed_cylinder_rounded(1., 1.), 4, 4);
    has_vertex(&round, Point3::new(-7.9375, 0., 3.));
}

#[test]
fn every_edge_of_a_cylinder_with_a_seam_rounds_its_rims_and_leaves_its_seam() {
    let part = seamed_cylinder();
    let all = part.edges().map(|(e, _)| e).collect::<Vec<_>>();
    assert_eq!(all.len(), 3);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &all, 1.)).expect("the rims round");
    check(&round, seamed_cylinder_rounded(2., 1.), 5, 5);
    has_vertex(&round, Point3::new(-7.9375, 0., 1.));
    has_vertex(&round, Point3::new(-7.9375, 0., 3.));
    let seam = edges(&part, |a, b| a != b);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &seam, 1.)).err(),
        Some(OpError::Invalid("no edges to blend"))
    );
}

/// The largest tolerance of `part`'s faces and edges.
fn tolerance_of(part: &Part) -> f64 {
    part.faces()
        .map(|(_, rec)| rec.tolerance())
        .chain(part.edges().map(|(_, rec)| rec.tolerance()))
        .fold(golf_core::part::BASE_TOLERANCE, f64::max)
}

/// Asserts that `part` has a vertex within its tolerance of `p`.
fn has_vertex(part: &Part, p: Point3) {
    let tolerance = tolerance_of(part);
    assert!(
        part.vertices()
            .any(|(_, rec)| (rec.point_local() - p).length() <= tolerance),
        "no vertex at {p:?}"
    );
}

/// `chamfer_offsets` of `edges` of `part` by `distances` from `reference`.
fn chamfered(
    part: &Part,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<golf_core::part::FaceKey>,
) -> Result<Part, OpError> {
    edit_fork(part, |target| {
        golf_ops::chamfer_offsets(target, edges, distances, reference)
    })
    .map(|(part, _)| part)
}

#[test]
fn a_rim_whose_vertex_has_a_seam_on_it_chamfers_and_the_seam_runs_to_the_chamfer() {
    let part = seamed_cylinder();
    let top = edges(&part, |a, b| a == b && a.z > 2.);
    assert_eq!(top.len(), 1);
    let d = 1.;
    let bevel = chamfered(&part, &top, [d; 2], None).expect("the rim bevels");
    let radius = 7.9375;
    let expected = PI * radius * radius * 4. - 2. * PI * (radius - d / 3.) * d * d / 2.;
    check(&bevel, expected, 4, 4);
    has_vertex(&bevel, Point3::new(-radius, 0., 3.));
    assert!(kinds(&bevel).contains(&"cone"), "{:?}", kinds(&bevel));
}

/// A prism 4 high on a closed quadratic B-spline through (0, 0) with control points (10, -8),
/// (20, 0) and (10, 8), one face round its side whose seam, up from the origin, is a crease: its
/// first and last spans leave the origin in different directions.
const CREASED_SEAM: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(10.,-8.,0.));
#4=CARTESIAN_POINT('',(10.,-8.,4.));
#5=CARTESIAN_POINT('',(20.,0.,0.));
#6=CARTESIAN_POINT('',(20.,0.,4.));
#7=CARTESIAN_POINT('',(10.,8.,0.));
#8=CARTESIAN_POINT('',(10.,8.,4.));
#9=DIRECTION('',(0.,0.,1.));
#10=DIRECTION('',(1.,0.,0.));
#11=AXIS2_PLACEMENT_3D('',#1,#9,#10);
#12=AXIS2_PLACEMENT_3D('',#2,#9,#10);
#13=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#1,#2),(#3,#4),(#5,#6),(#7,#8),(#1,#2)),.UNSPECIFIED.,.T.,.F.,.F.,(3,1,1,3),(2,2),(0.,1.,2.,3.),(0.,4.),.UNSPECIFIED.);
#14=PLANE('',#11);
#15=PLANE('',#12);
#16=B_SPLINE_CURVE_WITH_KNOTS('',2,(#1,#3,#5,#7,#1),.UNSPECIFIED.,.T.,.F.,(3,1,1,3),(0.,1.,2.,3.),.UNSPECIFIED.);
#17=B_SPLINE_CURVE_WITH_KNOTS('',2,(#2,#4,#6,#8,#2),.UNSPECIFIED.,.T.,.F.,(3,1,1,3),(0.,1.,2.,3.),.UNSPECIFIED.);
#18=VECTOR('',#9,1.);
#19=LINE('',#1,#18);
#20=VERTEX_POINT('',#1);
#21=VERTEX_POINT('',#2);
#30=EDGE_CURVE('',#20,#20,#16,.T.);
#31=EDGE_CURVE('',#21,#21,#17,.T.);
#32=EDGE_CURVE('',#20,#21,#19,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#50=EDGE_LOOP('',(#40,#41,#42,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#13,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#14,.F.);
#56=EDGE_LOOP('',(#45));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#15,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn a_seam_along_which_its_face_meets_itself_at_a_crease_is_refused() {
    let read =
        golf_step_io::read(CREASED_SEAM.as_bytes(), &Default::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    let part = entry.fork().expect("an independent part").0;
    let seam = edges(&part, |a, b| a != b);
    assert_eq!(seam.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &seam, 1.)).err(),
        Some(OpError::Unsupported(
            "a blend of a seam along which its face meets itself at a crease"
        ))
    );
}

/// [`SEAMED_CYLINDER`] with its top split along y = 0 into two faces, and its top rim into two
/// arcs, one on each side, which meet at the seam's top end and at (7.9375, 0, 4).
const SEAMED_CYLINDER_SPLIT_TOP: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(-7.9375,0.,0.));
#4=CARTESIAN_POINT('',(-7.9375,0.,4.));
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#7=CARTESIAN_POINT('',(7.9375,0.,4.));
#8=AXIS2_PLACEMENT_3D('',#1,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#10=CYLINDRICAL_SURFACE('',#8,7.9375);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=CIRCLE('',#8,7.9375);
#14=CIRCLE('',#9,7.9375);
#15=VECTOR('',#5,1.);
#16=LINE('',#3,#15);
#17=VECTOR('',#6,1.);
#18=LINE('',#4,#17);
#20=VERTEX_POINT('',#3);
#21=VERTEX_POINT('',#4);
#22=VERTEX_POINT('',#7);
#30=EDGE_CURVE('',#20,#20,#13,.T.);
#31=EDGE_CURVE('',#22,#21,#14,.T.);
#33=EDGE_CURVE('',#21,#22,#14,.T.);
#32=EDGE_CURVE('',#20,#21,#16,.T.);
#34=EDGE_CURVE('',#21,#22,#18,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#46=ORIENTED_EDGE('',*,*,#33,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#47=ORIENTED_EDGE('',*,*,#34,.T.);
#48=ORIENTED_EDGE('',*,*,#33,.T.);
#49=ORIENTED_EDGE('',*,*,#34,.F.);
#50=EDGE_LOOP('',(#40,#41,#42,#46,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#10,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#11,.F.);
#56=EDGE_LOOP('',(#45,#47));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#12,.T.);
#66=EDGE_LOOP('',(#48,#49));
#67=FACE_OUTER_BOUND('',#66,.T.);
#68=ADVANCED_FACE('',(#67),#12,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58,#68));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn half_a_rim_ending_where_its_top_runs_on_smoothly_at_the_seam_rounds_as_half_the_rim() {
    let read = golf_step_io::read(SEAMED_CYLINDER_SPLIT_TOP.as_bytes(), &Default::default())
        .expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    let part = entry.fork().expect("an independent part").0;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let r = 1.;
    // Each arc rounds alone; its round ends at both ends on the plane y = 0 square to it, so it
    // is half the round of the whole rim.
    for side in [1., -1.] {
        let arc = part
            .edges()
            .filter(|(_, rec)| {
                let (from, to) = rec.range();
                let middle = rec
                    .curve_local()
                    .point(golf_core::geometry::Umm((from.0 + to.0) / 2.));
                middle.z == 4. && middle.y * side > 1.
            })
            .map(|(e, _)| e)
            .collect::<Vec<_>>();
        assert_eq!(arc.len(), 1);
        let (round, _) =
            edit_fork(&part, |target| golf_ops::fillet(target, &arc, r)).expect("the arc rounds");
        assert_eq!(round.validate(), Vec::<Issue>::new());
        mesh_closed(&round);
        let expected = seamed_cylinder_rounded(0.5, r);
        let found = volume(&round);
        let tolerance = tolerance_of(&round);
        assert!(
            (found - expected).abs() <= 2. * PI * 7.9375 * r * tolerance + VOLUME * expected,
            "{found} {expected}"
        );
        has_vertex(&round, Point3::new(-7.9375, 0., 4. - r));
    }
}
