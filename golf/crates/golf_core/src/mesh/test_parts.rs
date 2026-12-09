/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Parts of one owner for the mesher's unit tests, built through `Batch`, and their edges' plans.

use core::f64::consts::TAU;
use std::sync::Arc;

use golf_spaces::Error;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Toleranced;
use golf_spaces::Vector3;
use golf_spaces::real;

use super::FaceMesh;
use super::body::PreparedFace;
use super::mesh_face;
use crate::geometry::Circle;
use crate::geometry::Curve;
use crate::geometry::Cylinder;
use crate::geometry::Domain;
use crate::geometry::DomainLoop;
use crate::geometry::DomainReport;
use crate::geometry::FaceDomain;
use crate::geometry::Line;
use crate::geometry::ParametricDomain;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::Plane;
use crate::geometry::SpaceCurve;
use crate::geometry::Surface;
use crate::geometry::Umm;
use crate::mesh::EdgePlan;
use crate::mesh::EdgePlans;
use crate::mesh::MeshScope;
use crate::mesh::Tolerance;
use crate::mesh::UvSource;
use crate::part::BASE_TOLERANCE;
use crate::part::Batch;
use crate::part::BatchRef;
use crate::part::Coedge;
use crate::part::EdgeKey;
use crate::part::FaceKey;
use crate::part::Operation;
use crate::part::OperationError;
use crate::part::Part;
use crate::part::ShellInput;

/// The tolerance the tests mesh to.
pub(in crate::mesh) const TOLERANCE: Tolerance = Tolerance {
    chord: 0.01,
    angle: 0.,
    max_length: 0.,
};

/// The least distance points merge within.
pub(in crate::mesh) const LEAST: f64 = 1e-7;

/// A part of one owner, with its edges and faces in the order the fixture added them.
pub(in crate::mesh) struct Fixture {
    pub part: Part,
    pub edges: Vec<EdgeKey>,
    pub faces: Vec<FaceKey>,
    /// The edges planned in three equal chords where a fixture is planned coarsely.
    coarse: Vec<EdgeKey>,
}

impl Fixture {
    /// The part's one owner, read with its pcurves.
    pub fn scope(&self) -> MeshScope<'_> {
        let owner = self.part.owners().next().expect("the fixture has an owner");
        MeshScope::of_owner(&self.part, owner, UvSource::Pcurve).expect("the fixture can be read")
    }

    /// Every edge planned by its own curve at `tolerance`, but the fixture's coarse edges in
    /// `coarse` equal chords where it is given, each straying the chord tolerance.
    pub fn plans(&self, coarse: Option<usize>, tolerance: &Tolerance) -> EdgePlans<'_> {
        let owner = self.part.owners().next().expect("the fixture has an owner");
        let members = self
            .part
            .owner_members(owner)
            .expect("the owner's members can be read");
        let plans = self.edges.iter().map(|&e| {
            let edge = self.part.edge_record(e).expect("the part has the edge");
            let (from, to) = edge.range();
            let params = match coarse.filter(|_| self.coarse.contains(&e)) {
                Some(chords) => {
                    equal_chords(from.0, to.0, chords, Error::estimated(TOLERANCE.chord))
                }
                None => edge.curve_local().plan((from, to), tolerance),
            };
            let plan = EdgePlan {
                tolerance: *tolerance,
                range: (from.0, to.0),
                params,
            };
            (e, Arc::new(plan))
        });
        EdgePlans::from_plans(&self.part, &members, plans).expect("the part has its edges")
    }
}

/// Each of the scope's faces meshed on its own, in key order.
pub(in crate::mesh) fn face_meshes(
    scope: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    tolerance: &Tolerance,
) -> Vec<FaceMesh> {
    scope
        .faces()
        .map(|face| mesh_face(scope, face.key, plans, LEAST, tolerance).expect("the face meshes"))
        .collect()
}

/// The loops of a face's parametric domain.
pub(in crate::mesh) fn domain_loops(face: &PreparedFace<'_>) -> Vec<DomainLoop> {
    face.domain
        .parametric()
        .expect("the face has a parametric domain")
        .domain
        .loops()
        .to_vec()
}

/// The scope of `body` with the face at `place` of its list given no loops, so that it has no
/// place in its parameters for any point of its edges.
pub(in crate::mesh) fn lost(body: &Fixture, place: usize) -> MeshScope<'_> {
    let mut scope = body.scope();
    let face = scope.face_mut(body.faces[place]).expect("the face is read");
    set_domain(face, Vec::new());
    scope
}

/// Gives `face` the parametric domain of `loops`.
pub(in crate::mesh) fn set_domain(face: &mut PreparedFace<'_>, loops: Vec<DomainLoop>) {
    face.domain = Arc::new(FaceDomain::Parametric(ParametricDomain {
        domain: Arc::new(Domain::new(loops)),
        report: DomainReport::default(),
    }));
}

/// `chords` equal chords from `from` to `to`, with `error`.
pub(in crate::mesh) fn equal_chords(
    from: f64,
    to: f64,
    chords: usize,
    error: Error,
) -> Toleranced<Vec<f64>> {
    let params = (0..=chords)
        .map(|k| from + (to - from) * k as f64 / chords as f64)
        .collect();
    Toleranced::new(params, error)
}

/// A coedge of a fixture: an edge's place, whether the loop runs against it, and its pcurve where it
/// is given.
type FixtureCoedge = (usize, bool, Option<Arc<Pcurve>>);

/// The records a fixture adds, by their places in its lists.
struct Build<'o> {
    batch: Batch<'o>,
    points: Vec<Point3>,
    vertices: Vec<BatchRef<crate::part::Vertex>>,
    edges: Vec<BatchRef<crate::part::Edge>>,
    coarse: Vec<usize>,
    faces: Vec<BatchRef<crate::part::Face>>,
}

impl Build<'_> {
    fn vertex(&mut self, p: Point3) -> usize {
        let v = self
            .batch
            .add_vertex(p, BASE_TOLERANCE)
            .expect("the tolerance is a length");
        self.points.push(p);
        self.vertices.push(v);
        self.vertices.len() - 1
    }

    fn edge(
        &mut self,
        curve: SpaceCurve,
        range: (f64, f64),
        ends: [usize; 2],
    ) -> Result<usize, OperationError> {
        let e = self.batch.add_placed_edge(
            &curve,
            (Umm(range.0), Umm(range.1)),
            ends.map(|v| self.vertices[v]),
            BASE_TOLERANCE,
        )?;
        self.edges.push(e);
        Ok(self.edges.len() - 1)
    }

    /// The straight edge between two vertices.
    fn line(&mut self, ends: [usize; 2]) -> Result<usize, OperationError> {
        let (a, b) = (self.points[ends[0]], self.points[ends[1]]);
        let (line, isometry) = Line::between(&a, &b).expect("the ends differ");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            Rigid::new(isometry).expect("finite placement"),
        );
        self.edge(curve, (0., (b - a).length()), ends)
    }

    /// The whole circle of `radius` round the z axis at height `z`, anticlockwise from above,
    /// starting at angle 0 at a vertex of its own; planned in three chords where the fixture is
    /// planned coarsely.
    fn circle(&mut self, radius: f64, z: f64) -> Result<usize, OperationError> {
        let vertex = self.vertex(Point3::new(radius, 0., z));
        let placement = Isometry3::from_parts(Point3::new(0., 0., z), Rotation3::IDENTITY);
        let curve = SpaceCurve::free(
            Curve::Circle(Circle::full(radius).expect("the radius is positive")),
            Rigid::new(placement).expect("finite placement"),
        );
        let e = self.edge(curve, (0., TAU * radius), [vertex; 2])?;
        self.coarse.push(e);
        Ok(e)
    }

    /// A face on `surface`; each coedge is an edge's place and whether the loop runs against it.
    fn face(
        &mut self,
        surface: Arc<Placed<Surface>>,
        same_sense: bool,
        loops: &[&[(usize, bool)]],
    ) -> Result<(), OperationError> {
        let loops = loops
            .iter()
            .map(|l| l.iter().map(|&(e, reversed)| (e, reversed, None)).collect())
            .collect::<Vec<Vec<_>>>();
        let loops = loops.iter().map(Vec::as_slice).collect::<Vec<_>>();
        self.face_with_pcurves(surface, same_sense, &loops)
    }

    /// [`Self::face`] with each coedge's pcurve, where it is given.
    fn face_with_pcurves(
        &mut self,
        surface: Arc<Placed<Surface>>,
        same_sense: bool,
        loops: &[&[FixtureCoedge]],
    ) -> Result<(), OperationError> {
        let loops = loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|(e, reversed, pcurve)| {
                        Coedge::new(self.edges[*e], *reversed).with_pcurve(pcurve.clone())
                    })
                    .collect()
            })
            .collect();
        let f = self
            .batch
            .add_placed_face(&surface, same_sense, loops, BASE_TOLERANCE)?;
        self.faces.push(f);
        Ok(())
    }
}

/// The body or sheet of one shell whose records `add` adds.
fn build(body: bool, add: impl FnOnce(&mut Build<'_>) -> Result<(), OperationError>) -> Fixture {
    let mut operation = Operation::construction().expect("a part stream is available");
    let (edges, coarse, faces) = {
        let mut build = Build {
            batch: operation.batch().expect("the operation is editable"),
            points: Vec::new(),
            vertices: Vec::new(),
            edges: Vec::new(),
            coarse: Vec::new(),
            faces: Vec::new(),
        };
        add(&mut build).expect("the fixture's records are valid");
        let shell = build
            .batch
            .add_shell_contents(ShellInput::Faces(build.faces.clone()))
            .expect("the faces make a shell");
        match body {
            true => build.batch.add_body(shell, Vec::new(), None).map(|_| ()),
            false => build.batch.add_sheet(shell, None).map(|_| ()),
        }
        .expect("the shell makes an owner");
        let result = build
            .batch
            .materialize()
            .expect("the fixture has valid structure");
        let edges = build
            .edges
            .iter()
            .map(|&e| result.edge(e).expect("the edge was added"))
            .collect::<Vec<_>>();
        let coarse = build.coarse.iter().map(|&e| edges[e]).collect();
        let faces = build
            .faces
            .iter()
            .map(|&f| result.face(f).expect("the face was added"))
            .collect();
        (edges, coarse, faces)
    };
    let part = operation.commit().expect("the fixture accepts").0;
    Fixture {
        part,
        edges,
        faces,
        coarse,
    }
}

/// The cylinder of radius `r` round the z axis.
fn cylinder(r: f64) -> Arc<Placed<Surface>> {
    Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
        Rigid::IDENTITY,
    ))
}

/// The plane at height `z`, with parameters x and y.
fn plane(z: f64) -> Arc<Placed<Surface>> {
    let (plane, isometry) =
        Plane::about(Point3::new(0., 0., z), Vector3::Z, Vector3::X).expect("the axes are apart");
    Arc::new(Placed::new(
        Surface::Plane(plane),
        Rigid::new(isometry).expect("the plane's placement is rigid"),
    ))
}

/// A cylinder round the z axis of radius `r` from z = 0 to `h`, with a disc at each end. Its
/// faces are the side, the bottom and the top; its edges the bottom and top circles, both coarse.
pub(in crate::mesh) fn capped_cylinder(r: f64, h: f64) -> Fixture {
    build(true, |b| {
        let bottom = b.circle(r, 0.)?;
        let top = b.circle(r, h)?;
        b.face(cylinder(r), true, &[&[(bottom, false)], &[(top, true)]])?;
        // The bottom faces down, against the plane's normal, so its loop runs clockwise.
        b.face(plane(0.), false, &[&[(bottom, true)]])?;
        b.face(plane(h), true, &[&[(top, false)]])
    })
}

/// A tube round the z axis from z = 0 to `h`, between radii `inner` and `outer`, with an annulus
/// at each end. Its faces are the outer wall, the inner wall, the bottom and the top; its edges
/// the outer circles, bottom and top, then the inner ones. Only the inner circles are coarse.
pub(in crate::mesh) fn tube(inner: f64, outer: f64, h: f64) -> Fixture {
    let mut fixture = build(true, |b| {
        let outer_bottom = b.circle(outer, 0.)?;
        let outer_top = b.circle(outer, h)?;
        let inner_bottom = b.circle(inner, 0.)?;
        let inner_top = b.circle(inner, h)?;
        b.face(
            cylinder(outer),
            true,
            &[&[(outer_bottom, false)], &[(outer_top, true)]],
        )?;
        // The inner wall faces the axis, against the cylinder's normal.
        b.face(
            cylinder(inner),
            false,
            &[&[(inner_bottom, true)], &[(inner_top, false)]],
        )?;
        b.face(
            plane(0.),
            false,
            &[&[(outer_bottom, true)], &[(inner_bottom, false)]],
        )?;
        b.face(
            plane(h),
            true,
            &[&[(outer_top, false)], &[(inner_top, true)]],
        )
    });
    fixture.coarse = fixture.edges[2..].to_vec();
    fixture
}

/// The unit square at z = 0 as a sheet. Its edges are its sides from the origin anticlockwise,
/// the first coarse.
pub(in crate::mesh) fn square() -> Fixture {
    let mut fixture = build(false, |b| {
        let v =
            [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| b.vertex(Point3::new(x, y, 0.)));
        let sides = [
            b.line([v[0], v[1]])?,
            b.line([v[1], v[2]])?,
            b.line([v[2], v[3]])?,
            b.line([v[3], v[0]])?,
        ];
        b.face(
            plane(0.),
            true,
            &[&[
                (sides[0], false),
                (sides[1], false),
                (sides[2], false),
                (sides[3], false),
            ]],
        )
    });
    fixture.coarse = fixture.edges[..1].to_vec();
    fixture
}

/// A cylinder's side alone as a body, of radius `r` from z = 0 to `h`, whose loops start at
/// `start` along its circumference, each circle given its pcurve.
pub(in crate::mesh) fn cylinder_side(r: f64, h: f64, start: f64) -> Fixture {
    build(true, |b| {
        let side = cylinder(r);
        let round = Line::new(TAU * r).expect("the length is positive");
        let angle = start / r;
        let mut circle = |z: f64| {
            let vertex = b.vertex(Point3::new(r * real::cos(angle), r * real::sin(angle), z));
            let pcurve = Pcurve::new(
                Curve::Line(round),
                Rigid::new(Isometry2::translation(start, z)).expect("finite pcurve placement"),
            );
            let curve = SpaceCurve::on_surface(side.clone(), pcurve).expect("the depth is small");
            b.edge(curve, (0., TAU * r), [vertex; 2])
        };
        let bottom = circle(0.)?;
        let top = circle(h)?;
        b.face(side, true, &[&[(bottom, false)], &[(top, true)]])
    })
}

/// The side of a cylinder round the z axis of radius `r` from z = 0 to 1 alone as a body, on a
/// clamped rational NURBS surface, which closes on itself with no period: `u` from 0 to 1 once
/// round from angle 0, and `v` the height. Its edges are the bottom and top circles, built on the
/// surface along `u`, and the seam at angle 0, which the side uses twice, at `u` = 1 up and at
/// `u` = 0 down, each use given its pcurve.
pub(in crate::mesh) fn nurbs_cylinder_side(r: f64) -> Fixture {
    let ring = [
        (1., 0.),
        (1., 1.),
        (0., 1.),
        (-1., 1.),
        (-1., 0.),
        (-1., -1.),
        (0., -1.),
        (1., -1.),
        (1., 0.),
    ];
    let corner = core::f64::consts::FRAC_1_SQRT_2;
    let points = ring
        .iter()
        .flat_map(|&(x, y)| [0., 1.].map(|z| Point3::new(r * x, r * y, z)))
        .collect();
    let weights = (0..ring.len())
        .flat_map(|i| [if i % 2 == 1 { corner } else { 1. }; 2])
        .collect();
    let knots = |knots: Vec<f64>, degree| {
        crate::nurbs::KnotVector::new(knots, degree, false).expect("the knots are clamped")
    };
    let around = knots(
        vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
        2,
    );
    let nurbs = crate::nurbs::NurbsSurface::new(
        around,
        knots(vec![0., 0., 1., 1.], 1),
        points,
        Some(weights),
    )
    .expect("the net matches the knots");
    let side = Arc::new(Placed::new(
        Surface::Nurbs(Box::new(crate::geometry::NurbsSurface::new(nurbs))),
        Rigid::IDENTITY,
    ));
    // The straight pcurve from `a` to `b`, of parameters 0 to 1.
    let pcurve = |a: Point2, b: Point2| {
        let line = crate::geometry::Polyline::new(vec![a, b]).expect("the ends are apart");
        Pcurve::new(Curve::Polyline(line), Rigid::IDENTITY)
    };
    let seam_at = |u: f64| Some(Arc::new(pcurve(Point2::new(u, 0.), Point2::new(u, 1.))));
    build(true, |b| {
        let ends = [0., 1.].map(|z| b.vertex(Point3::new(r, 0., z)));
        let mut circle = |v: f64, vertex: usize| {
            let along = pcurve(Point2::new(0., v), Point2::new(1., v));
            let curve =
                SpaceCurve::on_surface(side.clone(), along).expect("the pcurve is on the surface");
            b.edge(curve, (0., 1.), [vertex; 2])
        };
        let bottom = circle(0., ends[0])?;
        let top = circle(1., ends[1])?;
        let seam = b.line(ends)?;
        b.face_with_pcurves(
            side.clone(),
            true,
            &[&[
                (bottom, false, None),
                (seam, false, seam_at(1.)),
                (top, true, None),
                (seam, true, seam_at(0.)),
            ]],
        )
    })
}

/// The unit cube as a body.
pub(in crate::mesh) fn cube() -> Part {
    const FACES: [[usize; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let corner = |i: usize| Point3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64);
    let mut operation = Operation::construction().expect("a part stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let vertices = (0..8)
        .map(|i| {
            batch
                .add_vertex(corner(i), BASE_TOLERANCE)
                .expect("the tolerance is a length")
        })
        .collect::<Vec<_>>();
    let mut edges = Vec::new();
    let faces = FACES
        .iter()
        .map(|&corners| {
            let coedges = (0..4)
                .map(|k| {
                    let (a, b) = (corners[k], corners[(k + 1) % 4]);
                    if let Some(&(_, edge)) = edges.iter().find(|(ends, _)| *ends == [b, a]) {
                        return Coedge::new(edge, true);
                    }
                    let (line, isometry) =
                        Line::between(&corner(a), &corner(b)).expect("the corners differ");
                    let curve = SpaceCurve::free(
                        Curve::Line(line),
                        Rigid::new(isometry).expect("finite placement"),
                    );
                    let edge = batch
                        .add_placed_edge(
                            &curve,
                            (Umm(0.), Umm(1.)),
                            [vertices[a], vertices[b]],
                            BASE_TOLERANCE,
                        )
                        .expect("the corners exist");
                    edges.push(([a, b], edge));
                    Coedge::new(edge, false)
                })
                .collect();
            let [a, b, c, _] = corners.map(corner);
            let (plane, isometry) =
                Plane::about(a, (b - a).cross(c - a), b - a).expect("the corners make a plane");
            let surface = Placed::new(
                Surface::Plane(plane),
                Rigid::new(isometry).expect("finite placement"),
            );
            batch
                .add_placed_face(&surface, true, vec![coedges], BASE_TOLERANCE)
                .expect("the loop joins up")
        })
        .collect::<Vec<_>>();
    let shell = batch.add_shell(faces).expect("the faces make a shell");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("the shell makes a body");
    batch.materialize().expect("the cube has valid structure");
    operation.commit().expect("the cube accepts").0
}
