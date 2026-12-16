/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A CADIR body as a golf part: each face on its surface, bounded by loops of edges cut from
//! their curves at their vertices. golf fits the pcurves as it makes each face's domain.

use core::f64::consts::TAU;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Colour;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::Spline;
use golf_core::nurbs::SplineSurface;
use golf_core::part::Batch;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::wire::*;

/// The tolerance records are made at where nothing of their own raises it, as golf's STEP reader
/// makes them.
const PRECISE_TOLERANCE: f64 = 1e-6;
/// The largest tolerance geometry is recognised at, as golf's STEP reader caps a file's.
const MAX_TOLERANCE: f64 = 1e-3;

/// How far a placement's columns may be from unit length and from right angles to each other and
/// still be rigid after the exporter rounds matrix entries to decimal values.
const RIGID_ROUNDING: f64 = 1e-9;

type VertexRef = BatchRef<golf_core::geometry::Vertex>;
type EdgeRef = BatchRef<golf_core::geometry::Edge>;
type FaceRef = BatchRef<golf_core::geometry::Face>;
type Coedge = golf_core::geometry::Coedge<EdgeRef>;

/// A body built as a part, with the faces left out of it.
pub struct BodyPart<'ir> {
    /// `None` where the part could not be made.
    pub part: Option<Part>,
    /// The face each face of the part was made from.
    pub faces: HashMap<FaceKey, &'ir IrFace>,
    /// The faces left out, each with why.
    pub left_out: Vec<LeftOut>,
}

/// A face of the file left out of its part, or a body left out whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// The id of the face or body in the file.
    pub id: String,
    pub why: String,
}

impl core::fmt::Display for LeftOut {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.id, self.why)
    }
}

/// A document's records by their ids, from which its bodies are built as parts.
pub struct Records<'ir> {
    regions: HashMap<&'ir str, Vec<&'ir Region>>,
    shells: HashMap<&'ir str, &'ir Shell>,
    shell_faces: HashMap<&'ir str, Vec<&'ir IrFace>>,
    surfaces: HashMap<&'ir str, &'ir IrSurface>,
    curves: HashMap<&'ir str, &'ir IrCurve>,
    edges: HashMap<&'ir str, &'ir IrEdge>,
    vertices: HashMap<&'ir str, &'ir IrVertex>,
    points: HashMap<&'ir str, Point3>,
    loops: HashMap<&'ir str, &'ir IrLoop>,
    coedges: HashMap<&'ir str, &'ir IrCoedge>,
    /// How close two points must be to be one, which decides what is recognised.
    tolerance: f64,
    /// The tolerance a record is made at.
    made: f64,
}

impl<'ir> Records<'ir> {
    pub fn new(ir: &'ir CadIr) -> Self {
        let g = &ir.geometry;
        let tolerance = ir.tolerances.linear.min(MAX_TOLERANCE);
        let mut regions = HashMap::<_, Vec<_>>::new();
        let mut shell_faces = HashMap::<_, Vec<_>>::new();
        for r in &g.regions {
            regions.entry(r.body.as_str()).or_default().push(r);
        }
        for f in &g.faces {
            shell_faces.entry(f.shell.as_str()).or_default().push(f);
        }
        Self {
            regions,
            shell_faces,
            shells: g.shells.iter().map(|s| (s.id.as_str(), s)).collect(),
            surfaces: g.surfaces.iter().map(|s| (s.id.as_str(), s)).collect(),
            curves: g.curves.iter().map(|c| (c.id.as_str(), c)).collect(),
            edges: g.edges.iter().map(|e| (e.id.as_str(), e)).collect(),
            vertices: g.vertices.iter().map(|v| (v.id.as_str(), v)).collect(),
            points: g
                .points
                .iter()
                .map(|p| (p.id.as_str(), point(p.position)))
                .collect(),
            loops: g.loops.iter().map(|l| (l.id.as_str(), l)).collect(),
            coedges: g.coedges.iter().map(|c| (c.id.as_str(), c)).collect(),
            tolerance,
            made: tolerance.clamp(golf_core::part::BASE_TOLERANCE, PRECISE_TOLERANCE),
        }
    }

    /// How close two points must be to be one, in millimetres: the file's linear tolerance, no
    /// more than golf's STEP reader allows.
    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    pub fn face_count(&self, body: &IrBody) -> usize {
        self.regions
            .get(body.id.as_str())
            .into_iter()
            .flatten()
            .flat_map(|r| r.known_shells())
            .filter_map(|id| self.shell_faces.get(id.as_str()))
            .map(Vec::len)
            .sum()
    }

    /// Each solid region owns its exterior and all its cavities. Build it atomically.
    pub fn body(&self, body: &'ir IrBody) -> BodyPart<'ir> {
        let mut left_out = Vec::new();
        let built = (|| {
            if body.kind != "solid" || body.unstated.is_some() {
                return Err("expected a fully stated solid".into());
            }
            let mut operation = Operation::construction().map_err(|e| e.to_string())?;
            let (result, faces) = Builder {
                index: self,
                batch: operation.batch().map_err(|e| e.to_string())?,
                vertices: HashMap::new(),
                edges: HashMap::new(),
                points: HashMap::new(),
                faces: Vec::new(),
            }
            .shells(body)?;
            let faces = faces
                .into_iter()
                .filter_map(
                    |(made, face)| match result.resolve(BatchEntity::Face(made)) {
                        Ok(Entity::Face(key)) => Some((key, face)),
                        _ => None,
                    },
                )
                .collect::<HashMap<_, _>>();
            operation.remove_unused().map_err(|e| e.to_string())?;
            let part = operation.commit().map_err(|e| e.to_string())?.0;
            if let Some(issue) = part.validate_structure().first() {
                return Err(format!("invalid topology {issue:?}"));
            }
            if let Some(issue) = part.validate_closure().first() {
                return Err(format!("open or non-manifold boundary {issue:?}"));
            }
            Ok::<_, String>((part, faces))
        })();
        match built {
            Ok((part, faces)) => BodyPart {
                part: Some(part),
                faces,
                left_out,
            },
            Err(why) => {
                left_out.push(LeftOut {
                    id: body.id.as_str().to_owned(),
                    why,
                });
                BodyPart {
                    part: None,
                    faces: HashMap::new(),
                    left_out,
                }
            }
        }
    }

    fn point(&self, vertex: &str) -> Result<(Point3, f64), String> {
        let v = self
            .vertices
            .get(vertex)
            .ok_or_else(|| format!("no vertex {vertex}"))?;
        let p = self
            .points
            .get(v.point.as_str())
            .ok_or_else(|| format!("no point {}", v.point.as_str()))?;
        let own = v.tolerance.unwrap_or_default();
        Ok((*p, self.made.max(own)))
    }
}

/// A file's colour as golf's.
pub(crate) fn colour(c: Color) -> Colour {
    Colour {
        red: c.r as f32,
        green: c.g as f32,
        blue: c.b as f32,
        alpha: Some(c.a as f32),
    }
}

/// Adds a body's records to a batch. A command that fails poisons the batch, so each is checked
/// first and a face that fails a check is left out.
struct Builder<'a, 'ir, 'b> {
    index: &'a Records<'ir>,
    batch: Batch<'b>,
    vertices: HashMap<&'ir str, VertexRef>,
    /// Each edge made, or `None` for one shorter than its tolerance.
    edges: HashMap<&'ir str, Option<Made>>,
    points: HashMap<VertexRef, Point3>,
    faces: Vec<(FaceRef, &'ir IrFace)>,
}

/// A batch's result, and each face it made with the face it was made from.
type Installed<'ir> = (golf_core::part::BatchResult, Vec<(FaceRef, &'ir IrFace)>);

#[derive(Clone, Copy)]
struct Made {
    edge: EdgeRef,
    ends: [VertexRef; 2],
}

impl<'ir> Builder<'_, 'ir, '_> {
    /// Adds each shell's faces, leaving out those that fail, and installs them.
    fn shells(mut self, body: &IrBody) -> Result<Installed<'ir>, String> {
        let mut count = 0;
        for region in self
            .index
            .regions
            .get(body.id.as_str())
            .into_iter()
            .flatten()
        {
            if region.unstated.is_some() || region.shells.is_empty() {
                return Err(format!("incomplete region {}", region.id));
            }
            let frame = self
                .batch
                .reserve_body(golf_spaces::typed::Isometry::identity())
                .map_err(|e| e.to_string())?;
            let mut shells = Vec::new();
            for id in &region.shells {
                let shell = self
                    .index
                    .shells
                    .get(id.as_str())
                    .ok_or_else(|| format!("no shell {id}"))?;
                if shell.region != region.id
                    || shell.unstated.is_some()
                    || !shell.members.is_empty()
                {
                    return Err(format!("incomplete or unsupported shell {id}"));
                }
                let faces = self
                    .index
                    .shell_faces
                    .get(id.as_str())
                    .ok_or_else(|| format!("empty shell {id}"))?;
                let mut added = Vec::new();
                for face in faces {
                    added.push(
                        self.face(face)
                            .map_err(|why| format!("{}: {why}", face.id))?,
                    );
                }
                shells.push(self.batch.add_shell(added).map_err(|e| e.to_string())?);
            }
            let outer = shells.remove(0);
            let owner = self
                .batch
                .add_body(outer, shells, body.color.map(colour))
                .map_err(|e| e.to_string())?;
            self.batch
                .bind_frame(frame, owner)
                .map_err(|e| e.to_string())?;
            count += 1;
        }
        if count == 0 {
            return Err("no solid regions".into());
        }
        if let Some(name) = &body.name {
            self.batch
                .set_name(name.clone())
                .map_err(|e| e.to_string())?;
        }
        let result = self.batch.materialize().map_err(|e| e.to_string())?;
        Ok((result, self.faces))
    }

    fn vertex(&mut self, id: &'ir str) -> Result<VertexRef, String> {
        if let Some(&v) = self.vertices.get(id) {
            return Ok(v);
        }
        let (point, tolerance) = self.index.point(id)?;
        golf_core::part::check_vertex(point, tolerance).map_err(|e| e.to_string())?;
        let v = self
            .batch
            .add_vertex(point, tolerance)
            .map_err(|e| e.to_string())?;
        self.vertices.insert(id, v);
        self.points.insert(v, point);
        Ok(v)
    }

    fn edge(&mut self, id: &'ir str) -> Result<Option<Made>, String> {
        if let Some(made) = self.edges.get(id) {
            return Ok(*made);
        }
        let made = self.make_edge(id)?;
        self.edges.insert(id, made);
        Ok(made)
    }

    fn make_edge(&mut self, id: &'ir str) -> Result<Option<Made>, String> {
        let index = self.index;
        let edge = index.edges.get(id).ok_or_else(|| format!("no edge {id}"))?;
        let ends = edge
            .ends
            .as_ref()
            .ok_or_else(|| format!("edge {id} has no vertices"))?;
        let curve = edge.carrier.curve.as_ref();
        let interval = edge.carrier.param_range;
        let record = curve
            .map(|curve| {
                index
                    .curves
                    .get(curve.as_str())
                    .ok_or_else(|| format!("no curve {}", curve.as_str()))
            })
            .transpose()?;
        let degenerate = record.is_none_or(|r| {
            matches!(
                solved_curve(&r.geometry),
                Ok(SolvedCurveGeometry::Degenerate)
            )
        });
        let (Some(record), false) = (record, degenerate) else {
            // An edge that is one point, as at a pole, bounds nothing golf needs.
            return match ends.start == ends.end {
                true => Ok(None),
                false => Err(format!("edge {id} has no curve")),
            };
        };
        let interval = interval.or(record.parameter_range);
        if interval.is_some_and(|[a, b]| a == b) && ends.start == ends.end {
            return Ok(None);
        }
        if interval.is_some_and(|[a, b]| a > b) {
            return Err(format!("invalid interval on {id}"));
        }
        let carrier = Carrier::of(&record.geometry)?;
        let start = self.vertex(ends.start.as_str())?;
        let end = self.vertex(ends.end.as_str())?;
        let (p, q) = (self.points[&start], self.points[&end]);
        let own = edge.tolerance.unwrap_or_default();
        let tolerance = index.made.max(own);
        let Some((whole, isometry, apart)) = carrier.trimmed(
            &p,
            &q,
            ends.start == ends.end,
            interval,
            index.tolerance.max(own),
        )?
        else {
            return Ok(None);
        };
        let span = whole.span();
        let rigid = golf_spaces::Rigid::new(isometry).map_err(|e| format!("{e:?}"))?;
        let curve = SpaceCurve::free(whole, rigid);
        // The curve can end further from its vertices than the tolerance: the edge then takes
        // the gap as its tolerance.
        let gap = [Umm(0.), Umm(span)]
            .iter()
            .zip([p, q])
            .map(|(&u, v)| (curve.point(u) - v).length())
            .fold(0., f64::max);
        let tolerance = (tolerance + apart.bound()).max(gap);
        golf_core::part::check_input_frame(tolerance, isometry).map_err(|e| e.to_string())?;
        let geometry = Arc::new(curve);
        golf_core::geometry::check_parameter_range(span, geometry.period(), (Umm(0.), Umm(span)))
            .map_err(|e| e.to_string())?;
        let (stored, placement) = self
            .batch
            .add_placed_curve(&geometry)
            .map_err(|e| e.to_string())?;
        let made = self
            .batch
            .add_edge(
                stored,
                placement,
                (Umm(0.), Umm(span)),
                [start, end],
                tolerance,
            )
            .map_err(|e| e.to_string())?;
        Ok(Some(Made {
            edge: made,
            ends: [start, end],
        }))
    }

    fn face(&mut self, face: &'ir IrFace) -> Result<FaceRef, String> {
        let index = self.index;
        let surface = index
            .surfaces
            .get(face.surface.as_str())
            .ok_or_else(|| format!("no surface {}", face.surface.as_str()))?;
        let sheet = Sheet::of(&surface.geometry)?;
        let built = sheet.surface(index.tolerance)?;
        let mut loops = Vec::new();
        for id in face.loops.stated()? {
            let wire = index
                .loops
                .get(id.as_str())
                .ok_or_else(|| format!("no loop {id}"))?;
            if wire.face != face.id {
                return Err(format!("wrong owner of loop {id}"));
            }
            let ring = match &wire.boundary {
                LoopBoundary::Ring { coedges } if !coedges.is_empty() => coedges,
                LoopBoundary::Ring { .. } => return Err(format!("empty loop {id}")),
                LoopBoundary::Vertex { vertex } => {
                    index.point(vertex)?;
                    continue;
                }
            };
            let mut coedges = Vec::new();
            for coedge in ring {
                let coedge = index
                    .coedges
                    .get(coedge.as_str())
                    .ok_or_else(|| format!("no coedge {}", coedge.as_str()))?;
                if coedge.owner_loop != *id {
                    return Err(format!("wrong owner of coedge {}", coedge.id));
                }
                if let Some(made) = self.edge(coedge.edge.as_str())? {
                    coedges.push((made, coedge.sense == Sense::Reversed));
                }
            }
            if !coedges.is_empty() {
                loops.push(coedges);
            }
        }
        loops.iter().enumerate().try_for_each(|(row, coedges)| {
            let ends = coedges
                .iter()
                .map(|&(made, reversed)| {
                    let [a, b] = made.ends;
                    if reversed { [b, a] } else { [a, b] }
                })
                .collect::<Vec<_>>();
            golf_core::part::check_loop(row, &ends).map_err(|e| e.to_string())
        })?;
        let loops = loops
            .into_iter()
            .map(|coedges| {
                coedges
                    .into_iter()
                    .map(|(made, reversed)| Coedge::new(made.edge, reversed))
                    .collect()
            })
            .collect();
        let own = face.tolerance.unwrap_or_default();
        let tolerance = index.made.max(own) + built.apart.bound() + built.snapped;
        let placed = Placed::new(built.surface, built.isometry);
        golf_core::part::check_input_frame(tolerance, placed.isometry)
            .map_err(|e| e.to_string())?;
        let same_sense = (face.sense == Sense::Forward) != built.reversed;
        let stored = self
            .batch
            .add_surface(placed.geometry.clone())
            .map_err(|e| e.to_string())?;
        let made = self
            .batch
            .add_face(stored, placed.isometry, same_sense, loops, tolerance)
            .map_err(|e| e.to_string())?;
        if let Some(c) = face.color {
            self.batch
                .set_face_colour(made, Some(colour(c)))
                .map_err(|e| e.to_string())?;
        }
        self.faces.push((made, face));
        Ok(made)
    }
}

/// The solved geometry of a carrier, looking through a procedural construction to its cache.
fn solved_curve(geometry: &CurveGeometry) -> Result<&SolvedCurveGeometry, String> {
    match geometry {
        CurveGeometry::Solved(solved)
        | CurveGeometry::Procedural {
            cache: Some(solved),
            ..
        } => Ok(solved),
        CurveGeometry::Unsupported | CurveGeometry::Procedural { cache: None, .. } => {
            Err("procedural curve without a solved cache".to_owned())
        }
    }
}

fn solved_surface(geometry: &SurfaceGeometry) -> Result<&SolvedSurfaceGeometry, String> {
    match geometry {
        SurfaceGeometry::Solved(solved)
        | SurfaceGeometry::Procedural {
            cache: Some(solved),
            ..
        } => Ok(solved),
        SurfaceGeometry::Unsupported | SurfaceGeometry::Procedural { cache: None, .. } => {
            Err("procedural surface without a solved cache".to_owned())
        }
    }
}

pub fn point(p: Xyz) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}
pub fn unit(v: Xyz) -> Result<Vector3, String> {
    let v = Vector3::new(v.x, v.y, v.z);
    if !v.length().is_finite() {
        return Err("invalid direction".into());
    }
    v.try_normalize_over(golf_spaces::rounding::of(v.length()))
        .ok_or_else(|| "invalid direction".to_owned())
}
fn frame(z: Xyz, x: Xyz) -> Result<(Vector3, Vector3), String> {
    let (z, x) = (unit(z)?, unit(x)?);
    const AXIS_ROUNDING: f64 = 1e-8;
    if z.dot(x).abs() > AXIS_ROUNDING {
        return Err("non-orthogonal axes".into());
    }
    Ok((z, x))
}
fn radius(r: f64) -> Result<f64, String> {
    if r > 0. {
        Ok(r)
    } else {
        Err("non-positive radius".into())
    }
}

/// An affine map of a placement, and whether it keeps lengths and angles.
pub(crate) struct Affine {
    rows: Transform,
}

impl Affine {
    pub(crate) fn new(transform: &Transform) -> Self {
        Self { rows: *transform }
    }

    fn point(&self, p: Point3) -> Point3 {
        let r = &self.rows;
        Point3::new(
            r[0][0] * p.x + r[0][1] * p.y + r[0][2] * p.z + r[0][3],
            r[1][0] * p.x + r[1][1] * p.y + r[1][2] * p.z + r[1][3],
            r[2][0] * p.x + r[2][1] * p.y + r[2][2] * p.z + r[2][3],
        )
    }

    fn vector(&self, v: Vector3) -> Vector3 {
        let r = &self.rows;
        Vector3::new(
            r[0][0] * v.x + r[0][1] * v.y + r[0][2] * v.z,
            r[1][0] * v.x + r[1][1] * v.y + r[1][2] * v.z,
            r[2][0] * v.x + r[2][1] * v.y + r[2][2] * v.z,
        )
    }

    /// Whether the map moves without stretching, so an analytic carrier stays one.
    pub(crate) fn is_rigid(&self) -> bool {
        let columns =
            [0, 1, 2].map(|j| Vector3::new(self.rows[0][j], self.rows[1][j], self.rows[2][j]));
        let unit = columns
            .iter()
            .all(|c| (c.length() - 1.0).abs() <= RIGID_ROUNDING);
        let square =
            (0..3).all(|i| (i + 1..3).all(|j| columns[i].dot(columns[j]).abs() <= RIGID_ROUNDING));
        unit && square && columns[0].cross(columns[1]).dot(columns[2]) > 0.
    }

    fn nurbs_curve(&self, n: &Spline<Vector3>) -> Result<Spline<Vector3>, String> {
        n.mapped(|p| self.point(p)).map_err(|e| e.to_string())
    }

    fn nurbs_surface(&self, n: &SplineSurface) -> Result<SplineSurface, String> {
        let points = n
            .homogeneous()
            .iter()
            .map(|h| Homogeneous::new(self.point(h.point()), h.weight))
            .collect();
        SplineSurface::from_homogeneous(n.u_knots().clone(), n.v_knots().clone(), points)
            .map_err(|e| e.to_string())
    }
}

/// A 3D curve, before it is cut to an edge.
enum Carrier {
    /// Through `origin` along unit `direction`, its parameter the distance along it.
    Line {
        origin: Point3,
        direction: Vector3,
    },
    /// `origin + a·cos θ·x + b·sin θ·(z × x)`.
    Conic {
        origin: Point3,
        z: Vector3,
        x: Vector3,
        radii: (f64, f64),
    },
    Nurbs(Spline<Vector3>),
}

impl Carrier {
    fn of(geometry: &CurveGeometry) -> Result<Self, String> {
        Self::solved(solved_curve(geometry)?)
    }

    fn solved(solved: &SolvedCurveGeometry) -> Result<Self, String> {
        Ok(match solved {
            SolvedCurveGeometry::Line { origin, direction } => Self::Line {
                origin: point(*origin),
                direction: unit(*direction)?,
            },
            SolvedCurveGeometry::Circle {
                center,
                axis,
                ref_direction,
                radius: r,
            } => {
                let (z, x) = frame(*axis, *ref_direction)?;
                Self::Conic {
                    origin: point(*center),
                    z,
                    x,
                    radii: (radius(*r)?, *r),
                }
            }
            SolvedCurveGeometry::Ellipse {
                center,
                axis,
                major_direction,
                major_radius,
                minor_radius,
            } => {
                let (z, x) = frame(*axis, *major_direction)?;
                Self::Conic {
                    origin: point(*center),
                    z,
                    x,
                    radii: (radius(*major_radius)?, radius(*minor_radius)?),
                }
            }
            SolvedCurveGeometry::Nurbs {
                degree,
                knots,
                poles,
            } => {
                let (knots, n) = spline_axis(knots, *degree)?;
                let points = match poles {
                    Poles::Polynomial { points } if points.len() == n => points
                        .iter()
                        .map(|p| Homogeneous::new(point(*p), 1.))
                        .collect(),
                    Poles::Rational { points } if points.len() == n => {
                        points.iter().map(weighted).collect::<Result<_, _>>()?
                    }
                    _ => return Err("wrong number of NURBS poles".into()),
                };
                Self::Nurbs(
                    Spline::from_homogeneous(knots, points)
                        .and_then(|c| c.clamped())
                        .map_err(|e| e.to_string())?,
                )
            }
            SolvedCurveGeometry::Transformed { basis, transform } => {
                Self::solved(basis)?.moved(&Affine::new(transform))?
            }
            _ => return Err("unsupported curve".into()),
        })
    }

    fn moved(self, map: &Affine) -> Result<Self, String> {
        match self {
            Self::Nurbs(n) => Ok(Self::Nurbs(map.nurbs_curve(&n)?)),
            _ if !map.is_rigid() => Err("analytic curve under a stretching placement".to_owned()),
            Self::Line { origin, direction } => Ok(Self::Line {
                origin: map.point(origin),
                direction: map.vector(direction),
            }),
            Self::Conic {
                origin,
                z,
                x,
                radii,
            } => Ok(Self::Conic {
                origin: map.point(origin),
                z: map.vector(z),
                x: map.vector(x),
                radii,
            }),
        }
    }

    fn at(&self, t: f64) -> Point3 {
        match self {
            Self::Line { origin, direction } => origin + direction * t,
            Self::Conic {
                origin,
                z,
                x,
                radii: (a, b),
            } => origin + x * (a * real::cos(t)) + z.cross(*x) * (b * real::sin(t)),
            Self::Nurbs(n) => n.point(t),
        }
    }

    /// The curve from `start` to `end`, which are on it, as an edge: in standard position, with
    /// the isometry that places it and how far a NURBS recognised as a simpler curve was found
    /// from it. With `interval`, the edge runs from the carrier's point at its start; it goes
    /// all the way round where `closed`. `None` for an edge shorter than `tolerance`.
    fn trimmed(
        &self,
        start: &Point3,
        end: &Point3,
        closed: bool,
        interval: Option<[f64; 2]>,
        tolerance: f64,
    ) -> Result<Option<(Curve<Vector3>, Isometry<3>, Error)>, String> {
        // The edge runs along the carrier where its start is at the interval's start.
        let same_sense = interval.is_none_or(|[low, _]| {
            let at = self.at(low);
            closed || (at - start).length() <= (at - end).length()
        });
        let sense = if same_sense { 1. } else { -1. };
        match self {
            Self::Line { origin, direction } => {
                let along = |p: &Point3| (p - origin).dot(*direction);
                let length = along(end) - along(start);
                if length.abs() <= tolerance {
                    return Ok(None);
                }
                let from = origin + direction * along(start);
                let (line, isometry) =
                    Line::along(&from, &(direction * length.signum()), length.abs())
                        .map_err(|e| e.to_string())?;
                Ok(Some((Curve::Line(line), isometry, Error::ZERO)))
            }
            Self::Conic {
                origin,
                z,
                x,
                radii: (a, b),
            } => {
                let y = z.cross(*x);
                let angle = |p: &Point3| {
                    let d = p - origin;
                    real::atan2(d.dot(y) / b, d.dot(*x) / a)
                };
                let (from, to) = (angle(start), angle(end));
                let turn = match closed {
                    true => TAU,
                    false => ((to - from) * sense).rem_euclid(TAU),
                };
                if turn * a.max(*b) <= tolerance {
                    return Ok(None);
                }
                let made = match a == b {
                    true => {
                        let on = origin + (x * real::cos(from) + y * real::sin(from)) * *a;
                        let tangent = z.cross(on - origin) * sense;
                        Circle::from_centre(origin, &on, &tangent, turn * a)
                            .map(|(c, i)| (Curve::Circle(c), i))
                    }
                    false => Ellipse::from_centre(
                        origin,
                        x,
                        &(y * sense),
                        (*a, *b),
                        from * sense,
                        turn * (a + b) / 2.,
                    )
                    .map(|(e, i)| (Curve::Ellipse(e), i)),
                };
                made.map(|(c, i)| Some((c, i, Error::ZERO)))
                    .map_err(|e| e.to_string())
            }
            Self::Nurbs(nurbs) => {
                let (min, max) = nurbs.domain();
                // Each spline is trimmed in its own parameters: the file's, or for an open edge
                // without an interval, those of the curve moved to start at zero.
                let along;
                let (spline, low, high) = match (interval, closed) {
                    (Some([low, high]), _) => (nurbs, low.max(min), high.min(max)),
                    (None, true) => (nurbs, min, max),
                    (None, false) => {
                        along = NurbsCurve::new(nurbs.clone()).map_err(|e| e.to_string())?;
                        let precision = 1e-12 * along.span();
                        let project = |p: &Point3| {
                            let request = ProjectionRequest::Parameter(precision);
                            along.project_for_or(p, None, request, 0.).0
                        };
                        let (s, e) = (project(start), project(end));
                        (along.spline(), s.min(e), s.max(e))
                    }
                };
                if high <= low {
                    return Ok(None);
                }
                let piece = match (low, high) == spline.domain() {
                    true => spline.clone(),
                    false => spline.segment(low, high).map_err(|e| e.to_string())?,
                };
                // Without an interval the edge runs from the end nearer its start vertex.
                let forward = match interval {
                    Some(_) => same_sense,
                    None => {
                        let first = piece.point(piece.domain().0);
                        (first - start).length() <= (first - end).length()
                    }
                };
                let piece = if forward { piece } else { piece.reversed() };
                if (piece.point(piece.domain().0) - piece.point(piece.domain().1)).length()
                    <= tolerance
                    && !closed
                {
                    return Ok(None);
                }
                Curve::recognised(piece, tolerance)
                    .map(Some)
                    .map_err(|e| e.to_string())
            }
        }
    }
}

/// A surface, before it is made a face's.
enum Sheet {
    Plane {
        origin: Point3,
        z: Vector3,
        x: Vector3,
    },
    Cylinder {
        origin: Point3,
        z: Vector3,
        x: Vector3,
        radius: f64,
    },
    Cone {
        origin: Point3,
        z: Vector3,
        x: Vector3,
        radius: f64,
        half_angle: f64,
    },
    Sphere {
        origin: Point3,
        z: Vector3,
        x: Vector3,
        radius: f64,
    },
    Torus {
        origin: Point3,
        z: Vector3,
        x: Vector3,
        major: f64,
        minor: f64,
    },
    /// With whether its normal is the other way from the one its parameters give.
    Nurbs(SplineSurface, bool),
}

/// A surface as golf makes it.
struct FaceSurface {
    surface: Surface,
    isometry: golf_spaces::Rigid<Isometry<3>>,
    /// Whether its normal points the other way from the carrier's.
    reversed: bool,
    apart: Error,
    snapped: f64,
}

impl Sheet {
    fn of(geometry: &SurfaceGeometry) -> Result<Self, String> {
        Self::solved(solved_surface(geometry)?)
    }

    fn solved(solved: &SolvedSurfaceGeometry) -> Result<Self, String> {
        Ok(match solved {
            SolvedSurfaceGeometry::Plane {
                origin,
                normal,
                u_axis,
            } => {
                let (z, x) = frame(*normal, *u_axis)?;
                Self::Plane {
                    origin: point(*origin),
                    z,
                    x,
                }
            }
            SolvedSurfaceGeometry::Cylinder {
                origin,
                axis,
                ref_direction,
                radius: r,
            } => {
                let (z, x) = frame(*axis, *ref_direction)?;
                Self::Cylinder {
                    origin: point(*origin),
                    z,
                    x,
                    radius: radius(*r)?,
                }
            }
            SolvedSurfaceGeometry::Cone {
                origin,
                axis,
                ref_direction,
                radius: r,
                half_angle,
                ratio,
            } if *ratio == 1. => {
                let (z, x) = frame(*axis, *ref_direction)?;
                Self::Cone {
                    origin: point(*origin),
                    z,
                    x,
                    radius: *r,
                    half_angle: *half_angle,
                }
            }
            SolvedSurfaceGeometry::Sphere {
                center,
                axis,
                ref_direction,
                radius: r,
            } => {
                let (z, x) = frame(*axis, *ref_direction)?;
                Self::Sphere {
                    origin: point(*center),
                    z,
                    x,
                    radius: radius(*r)?,
                }
            }
            SolvedSurfaceGeometry::Torus {
                center,
                axis,
                ref_direction,
                major_radius,
                minor_radius,
            } => {
                let (z, x) = frame(*axis, *ref_direction)?;
                Self::Torus {
                    origin: point(*center),
                    z,
                    x,
                    major: radius(*major_radius)?,
                    minor: radius(*minor_radius)?,
                }
            }
            SolvedSurfaceGeometry::Nurbs {
                u_degree,
                v_degree,
                u_knots,
                v_knots,
                poles,
                normal_reversed,
            } => {
                let (u, n) = spline_axis(u_knots, *u_degree)?;
                let (v, m) = spline_axis(v_knots, *v_degree)?;
                if n.checked_mul(m).is_none_or(|count| count > 250_000) {
                    return Err("NURBS grid too large".into());
                }
                let points = match poles {
                    Grid::Polynomial { rows }
                        if rows.len() == n && rows.iter().all(|row| row.0.len() == m) =>
                    {
                        rows.iter()
                            .flat_map(|row| &row.0)
                            .map(|p| Homogeneous::new(point(*p), 1.))
                            .collect()
                    }
                    Grid::Rational { rows }
                        if rows.len() == n && rows.iter().all(|row| row.0.len() == m) =>
                    {
                        rows.iter()
                            .flat_map(|row| &row.0)
                            .map(weighted)
                            .collect::<Result<_, _>>()?
                    }
                    _ => return Err("invalid NURBS grid".into()),
                };
                let surface = SplineSurface::from_homogeneous(u, v, points)
                    .and_then(|s| s.clamped())
                    .map_err(|e| e.to_string())?;
                Self::Nurbs(surface, *normal_reversed)
            }
            SolvedSurfaceGeometry::Transformed { basis, transform } => {
                Self::solved(basis)?.moved(&Affine::new(transform))?
            }
            _ => return Err("unsupported surface".into()),
        })
    }

    fn moved(self, map: &Affine) -> Result<Self, String> {
        if let Self::Nurbs(n, reversed) = self {
            return Ok(Self::Nurbs(map.nurbs_surface(&n)?, reversed));
        }
        if !map.is_rigid() {
            return Err("analytic surface under a stretching placement".to_owned());
        }
        let p = |p: Point3| map.point(p);
        let v = |v: Vector3| map.vector(v);
        Ok(match self {
            Self::Plane { origin, z, x } => Self::Plane {
                origin: p(origin),
                z: v(z),
                x: v(x),
            },
            Self::Cylinder {
                origin,
                z,
                x,
                radius,
            } => Self::Cylinder {
                origin: p(origin),
                z: v(z),
                x: v(x),
                radius,
            },
            Self::Cone {
                origin,
                z,
                x,
                radius,
                half_angle,
            } => Self::Cone {
                origin: p(origin),
                z: v(z),
                x: v(x),
                radius,
                half_angle,
            },
            Self::Sphere {
                origin,
                z,
                x,
                radius,
            } => Self::Sphere {
                origin: p(origin),
                z: v(z),
                x: v(x),
                radius,
            },
            Self::Torus {
                origin,
                z,
                x,
                major,
                minor,
            } => Self::Torus {
                origin: p(origin),
                z: v(z),
                x: v(x),
                major,
                minor,
            },
            Self::Nurbs(..) => unreachable!("moved above"),
        })
    }

    /// The surface as golf makes it, a NURBS as the plane, cylinder, cone, sphere, torus or
    /// surface of revolution it is where it is one within `tolerance`.
    fn surface(self, tolerance: f64) -> Result<FaceSurface, String> {
        let analytic =
            |made: Result<(Surface, Isometry<3>), golf_core::geometry::GeometryError>| {
                let (surface, isometry) = made.map_err(|e| e.to_string())?;
                Ok(FaceSurface {
                    surface,
                    isometry: golf_spaces::Rigid::new(isometry).map_err(|e| format!("{e:?}"))?,
                    reversed: false,
                    apart: Error::ZERO,
                    snapped: 0.,
                })
            };
        match self {
            Self::Plane { origin, z, x } => {
                analytic(Plane::about(origin, z, x).map(|(s, i)| (s.into(), i)))
            }
            Self::Cylinder {
                origin,
                z,
                x,
                radius,
            } => analytic(Cylinder::about(origin, z, x, radius).map(|(s, i)| (s.into(), i))),
            Self::Cone {
                origin,
                z,
                x,
                radius,
                half_angle,
            } => {
                analytic(Cone::about(origin, z, x, radius, half_angle).map(|(s, i)| (s.into(), i)))
            }
            Self::Sphere {
                origin,
                z,
                x,
                radius,
            } => analytic(Sphere::about(origin, z, x, radius).map(|(s, i)| (s.into(), i))),
            Self::Torus {
                origin,
                z,
                x,
                major,
                minor,
            } if major > minor => {
                analytic(Torus::about(origin, z, x, major, minor).map(|(s, i)| (s.into(), i)))
            }
            Self::Torus { .. } => Err("spindle or horn torus is not read".to_owned()),
            Self::Nurbs(surface, reversed) => {
                let mut made = nurbs_surface(surface, tolerance)?;
                made.reversed ^= reversed;
                Ok(made)
            }
        }
    }
}

/// `surface` as the analytic surface it is, or else as a NURBS in standard position: periodic in
/// each parameter where its two edges are one curve, and with each edge within the tolerance of
/// one point collapsed to it.
fn nurbs_surface(surface: SplineSurface, tolerance: f64) -> Result<FaceSurface, String> {
    if let Some(found) = Surface::recognised(&surface, tolerance) {
        return Ok(FaceSurface {
            surface: found.surface,
            isometry: found.isometry,
            reversed: found.reversed,
            apart: found.apart,
            snapped: 0.,
        });
    }
    let (surface, isometry, snapped) =
        golf_core::geometry::NurbsSurface::imported(surface, tolerance)
            .map_err(|e| e.to_string())?;
    Ok(FaceSurface {
        surface: surface.into(),
        isometry: golf_spaces::Rigid::new(isometry).map_err(|e| format!("{e:?}"))?,
        reversed: false,
        apart: Error::ZERO,
        snapped,
    })
}

fn weighted(p: &Weighted) -> Result<Homogeneous<Vector3>, String> {
    if p.weight <= 0. {
        return Err("non-positive NURBS weight".into());
    }
    Ok(Homogeneous::new(point(p.point), p.weight))
}
fn spline_axis(knots: &[f64], degree: usize) -> Result<(KnotVector, usize), String> {
    if !(1..=32).contains(&degree) || knots.len() < 2 * (degree + 1) {
        return Err("invalid NURBS degree or knot count".into());
    }
    Ok((
        KnotVector::unclamped(knots.to_vec(), degree).map_err(|e| e.to_string())?,
        knots.len() - degree - 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_nurbs_edge_on_knots_that_do_not_start_at_zero_runs_between_its_vertices() {
        /// How near the trimmed edge's ends come to its vertices: the reader's tolerance.
        const TOLERANCE: f64 = 1e-12;
        let knots = KnotVector::new(vec![0.3, 0.3, 0.3, 0.6, 0.9, 0.9, 0.9], 2, false)
            .expect("clamped knots from 0.3 to 0.9");
        let points = vec![Point3::ZERO, Point3::Y, Point3::new(1., 1., 0.), Point3::X];
        let spline = Spline::new(knots, points, None).expect("four points for two spans");
        let carrier = Carrier::Nurbs(spline.clone());
        for (from, to) in [(0.3, 0.9), (0.9, 0.7), (0.7, 0.3)] {
            let [start, end] = [from, to].map(|t| spline.point(t));
            let (piece, at, _) = carrier
                .trimmed(&start, &end, false, None, TOLERANCE)
                .expect("the edge is trimmed")
                .expect("the endpoints are apart");
            let ends = [0., piece.span()].map(|u| at * piece.point(Umm(u)));
            assert!(
                (ends[0] - start).length() <= TOLERANCE && (ends[1] - end).length() <= TOLERANCE,
                "{from} to {to}: {ends:?} for {start:?} to {end:?}"
            );
        }
    }
}
