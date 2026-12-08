/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::hash::Hash;
use core::hash::Hasher;
use core::ops::Deref;

use golf_core::geometry::Curvature;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::PartKey;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::Axis;
use crate::CurveMoments;
use crate::EntityId;
use crate::ErrorKind;
use crate::ModelError;
use crate::Part;
use crate::Plane;
use crate::Result;
use crate::owner::OwnerHandle;
use crate::part::BoundingBox;
use crate::placement::ANGULAR_TOLERANCE;
use crate::sketch::JOIN;

/// How many decimal places of a key `group_by` compares.
const GROUP_DIGITS: i32 = 6;
/// Shares of an edge's parameter at which three points of a circle or ellipse are apart, and two
/// tangents of a circle are not parallel, on a whole circle too.
const THIRDS: [f64; 3] = [0., 1. / 3., 2. / 3.];

pub(crate) fn failed(operation: &'static str, e: impl std::fmt::Display) -> ModelError {
    ModelError::new(ErrorKind::Failed, operation, e.to_string())
}

pub use golf_core::geometry::CurveKind;
pub use golf_core::geometry::SurfaceKind;

macro_rules! handle {
    ($(#[$doc:meta])* $name:ident, $key:ty, $view:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name {
            read_at: PartKey,
            key: $key,
        }

        impl $name {
            pub(crate) fn new(read_at: PartKey, key: $key) -> Self {
                Self { read_at, key }
            }

            pub(crate) fn key(&self) -> $key {
                self.key
            }

            /// The entity's id, the same on every run of the same script.
            pub fn id(&self) -> EntityId {
                self.key().into()
            }

            pub(crate) fn view<'a>(
                &self,
                part: &'a Part,
                operation: &'static str,
            ) -> Result<golf_core::geometry::$view<'a>> {
                let current = part.part().key();
                if self.read_at.index() != current.index() {
                    return Err(ModelError::new(
                        ErrorKind::WrongPart,
                        operation,
                        format!("{} belongs to another part", self.id()),
                    )
                    .with_entities([self.id()]));
                }
                golf_core::geometry::$view::new(self.key, part.part().view()).map_err(|error| {
                    match error {
                        golf_core::geometry::AccessError::Missing { .. } => ModelError::new(
                            ErrorKind::NotFound,
                            operation,
                            format!(
                                "{} was read at part {} and is missing at part {}",
                                self.id(),
                                self.read_at,
                                current
                            ),
                        )
                        .with_entities([self.id()]),
                        other => failed(operation, other),
                    }
                })
            }
        }

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.read_at.index() == other.read_at.index() && self.key == other.key
            }
        }

        impl Eq for $name {}

        impl Hash for $name {
            fn hash<H: Hasher>(&self, state: &mut H) {
                self.read_at.index().hash(state);
                self.key.hash(state);
            }
        }
    };
}

/// A body of one retained part version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModellingBody(OwnerHandle<golf_core::part::BodyKey>);

impl ModellingBody {
    pub(crate) fn new(read_at: PartKey, key: golf_core::part::BodyKey) -> Self {
        Self(OwnerHandle::new(read_at, key))
    }

    /// The body's id, the same on every run of the same script.
    pub fn id(&self) -> EntityId {
        self.0.id()
    }

    /// The body's own colour, or `None` where it has none.
    pub fn colour(&self, part: &Part) -> Result<Option<crate::Colour>> {
        self.0.colour(part)
    }

    /// Moves this body in its part and returns its revised handle.
    pub fn move_by(&self, part: &mut Part, location: &crate::Location) -> Result<Self> {
        self.0.move_by(part, location).map(Self)
    }

    /// Turns this body into sheets in its part, with its placement and colour, and returns them.
    /// Each sheet is one shell, or one set of a shell's joined faces, in the order of the shells.
    pub fn into_sheet(&self, part: &mut Part) -> Result<Vec<crate::ModellingSheet>> {
        self.0.checked(part, "into_sheet")?;
        let mut sheets = Vec::new();
        part.edit_session("into_sheet", &[self.id()], |op| {
            sheets = golf_ops::apply_into_sheet(op, self.0.key)?;
            Ok(())
        })?;
        let read_at = part.part().key();
        Ok(sheets
            .into_iter()
            .map(|key| crate::ModellingSheet::new(read_at, key))
            .collect())
    }
}

handle!(
    /// A face of a part: a copyable handle that names the face and the part it was selected from.
    ///
    /// Each method takes the part to read, which must be a version of that part, or else the error
    /// is [`WrongPart`](ErrorKind::WrongPart). Where that version no longer has the face, the error
    /// is [`NotFound`](ErrorKind::NotFound). Handles compare and hash by their id and part.
    ModellingFace,
    FaceKey,
    FaceQuery
);
handle!(
    /// An edge of a part: a copyable handle that names the edge and the part it was selected from.
    ///
    /// Each method takes the part to read, as [`ModellingFace`]'s do, with the same errors.
    ModellingEdge,
    EdgeKey,
    EdgeQuery
);
handle!(
    /// A vertex of a part: a copyable handle that names the vertex and the part it was selected
    /// from.
    ///
    /// Each method takes the part to read, as [`ModellingFace`]'s do, with the same errors.
    ModellingVertex,
    VertexKey,
    VertexQuery
);

impl ModellingFace {
    /// The kind of the face's surface, such as a plane or a cylinder.
    pub fn kind(&self, part: &Part) -> Result<SurfaceKind> {
        Ok(self.view(part, "kind")?.surface_local().geometry.kind())
    }

    /// The face's area, in square millimetres.
    pub fn area(&self, part: &Part) -> Result<f64> {
        self.view(part, "area")?
            .area()
            .map_err(|e| failed("area", e))
    }

    /// The centre of the face's area, integrated over it.
    pub fn centre(&self, part: &Part) -> Result<Point3> {
        self.view(part, "centre")?
            .centre()
            .map(|p| p.raw())
            .map_err(|e| failed("centre", e))
    }

    /// The outward unit normal at the point of the face nearest `p`: on its boundary where the
    /// nearest point of its surface is outside it.
    pub fn normal_at(&self, part: &Part, p: Point3) -> Result<Vector3> {
        let face = self.view(part, "normal_at")?;
        face.nearest(golf_spaces::typed::Point::from_raw(p))
            .and_then(|(uv, _)| {
                face.normal(uv)?
                    .map(|v| v.raw())
                    .ok_or(golf_core::geometry::FaceError::NoNormal)
            })
            .map_err(|e| ModelError::face("normal_at", e))
    }

    /// The point of the face nearest `p`: on its boundary where the nearest point of its surface
    /// is outside it.
    pub fn closest_point(&self, part: &Part, p: Point3) -> Result<Point3> {
        self.view(part, "closest_point")?
            .nearest(golf_spaces::typed::Point::from_raw(p))
            .map(|(_, point)| point.raw())
            .map_err(|e| ModelError::face("closest_point", e))
    }

    /// The outward unit normal at a point inside the face.
    pub fn normal(&self, part: &Part) -> Result<Vector3> {
        let (_, p) = self
            .view(part, "normal")?
            .point_inside()
            .map_err(|error| failed("normal", error))?
            .ok_or_else(|| failed("normal", "the face has no point inside it"))?;
        self.normal_at(part, p.raw())
    }

    /// The plane of a flat face, facing out, with x along its surface's x axis, and its origin
    /// where the centre of the face's bounding box is nearest.
    pub fn plane(&self, part: &Part) -> Result<Plane> {
        let Some(frame) = self
            .view(part, "plane")?
            .plane_frame()
            .map_err(|e| ModelError::face("plane", e))?
        else {
            return Err(
                ModelError::invalid("plane", "the face is not flat").with_entities([self.id()])
            );
        };
        Plane::new(frame.origin.raw(), frame.x_dir.raw(), frame.z_dir.raw())
            .map_err(|e| e.during("plane"))
    }

    /// The radius of a cylinder or sphere, and `None` for other surfaces.
    pub fn radius(&self, part: &Part) -> Result<Option<f64>> {
        Ok(self.view(part, "radius")?.surface_local().geometry.radius())
    }

    /// The axis of a cylinder, cone, torus or surface of revolution, its origin where the centre of
    /// the face's bounding box is nearest; `None` for other surfaces.
    pub fn axis(&self, part: &Part) -> Result<Option<Axis>> {
        self.view(part, "axis")?
            .axis()
            .map(|a| a.map(|a| a.raw()))
            .map_err(|e| ModelError::face("axis", e))
    }

    /// The lowest and highest positions of the face's points along the axis, from its origin.
    pub fn extent_along(&self, part: &Part, axis: &Axis) -> Result<(f64, f64)> {
        self.view(part, "extent_along")?
            .extent_along_axis(&golf_core::geometry::typed::Axis::from_raw(*axis))
            .map_err(|e| ModelError::face("extent_along", e))?
            .ok_or_else(|| failed("extent_along", "the face has no loops"))
    }

    /// How far round its axis a face of a cylinder, cone, sphere, torus or surface of revolution
    /// turns, in degrees; `None` for other surfaces.
    pub fn angular_range(&self, part: &Part) -> Result<Option<f64>> {
        let range = self
            .view(part, "angular_range")?
            .angular_range()
            .map_err(|e| failed("angular_range", e))?;
        Ok(range.map(f64::to_degrees))
    }

    /// Which way the face bends against its outward normal; `None` for a mesh face and a surface
    /// with no second derivatives.
    pub fn curvature(&self, part: &Part) -> Result<Option<Curvature>> {
        self.view(part, "curvature")?
            .curvature()
            .map_err(|e| failed("curvature", e))
    }

    /// Whether the two faces turn about one axis, within the larger of their tolerances wherever
    /// it crosses the box round both: a sphere about its centre on the other's axis, or at the
    /// other sphere's centre. `false` where either is not a cylinder, cone, sphere, torus or
    /// surface of revolution.
    pub fn is_coaxial(
        &self,
        part: &Part,
        other: &ModellingFace,
        other_part: Option<&Part>,
    ) -> Result<bool> {
        self.view(part, "is_coaxial")?
            .is_coaxial(&other.view(other_part.unwrap_or(part), "is_coaxial")?)
            .map_err(|e| ModelError::face("is_coaxial", e))
    }

    /// The edges the face's loops use, each once.
    pub fn edges(&self, part: &Part) -> Result<ShapeList<ModellingEdge>> {
        Ok(self
            .view(part, "edges")?
            .edges()
            .map_err(|e| failed("edges", e))?
            .iter()
            .copied()
            .map(|key| ModellingEdge::new(part.part().key(), key))
            .collect())
    }

    /// The vertices of the face's loops, each once.
    pub fn vertices(&self, part: &Part) -> Result<ShapeList<ModellingVertex>> {
        Ok(self
            .view(part, "vertices")?
            .vertex_keys()
            .into_iter()
            .map(|key| ModellingVertex::new(part.part().key(), key))
            .collect())
    }

    /// The box round the face, each side moved in to the furthest point found on the face.
    pub fn bounding_box(&self, part: &Part) -> Result<BoundingBox> {
        let b = self
            .view(part, "bounding_box")?
            .tight_bounds()
            .map_err(|e| failed("bounding_box", e))?;
        Ok(BoundingBox {
            min: b.min.raw(),
            max: b.max.raw(),
        })
    }

    /// An explicit face colour takes precedence over its body and part colours.
    pub fn colour(&self, part: &Part) -> Result<Option<golf_core::part::Colour>> {
        self.view(part, "colour")?;
        Ok(part.part().face_colour(self.key))
    }
}

impl ModellingEdge {
    /// The kind of the edge's curve, such as a line or a circle. A straight pcurve on a plane is a
    /// line, and one round the axis of a surface of revolution a circle.
    pub fn kind(&self, part: &Part) -> Result<CurveKind> {
        Ok(self.view(part, "kind")?.shape(ANGULAR_TOLERANCE, JOIN).0)
    }

    /// Its length, integrated along its range.
    pub fn length(&self, part: &Part) -> Result<f64> {
        Ok(self.view(part, "length")?.length())
    }

    /// Its length and the integrals along it, by arc length, of its points and of the products
    /// of their coordinates, in the part's frame: the mass properties of a wire of unit mass per
    /// unit length. Exact for lines and arcs of circles, and integrated to
    /// [`MEASURE_AGREEMENT`](golf_core::geometry::MEASURE_AGREEMENT) of each integral's size
    /// otherwise; `converged` is false where the integrals did not agree that far.
    pub fn moments(&self, part: &Part) -> Result<CurveMoments> {
        let view = self.view(part, "moments")?;
        let curve = view.curve().map_err(|e| failed("moments", e))?;
        Ok(curve.moments(view.range(), golf_core::geometry::MEASURE_AGREEMENT))
    }

    /// The point a share `t`, from 0 at its start to 1 at its end, along its parameter.
    pub fn point_at(&self, part: &Part, t: f64) -> Result<Point3> {
        self.view(part, "point_at")?
            .point_at_share(t)
            .map(|p| p.raw())
            .map_err(|e| failed("point_at", e))
    }

    /// The unit tangent a share `t` along its parameter, in the direction it runs.
    pub fn tangent_at(&self, part: &Part, t: f64) -> Result<Vector3> {
        self.view(part, "tangent_at")?
            .tangent_at_share(t)
            .map(|v| v.raw())
            .map_err(ModelError::space_curve)
    }

    /// The points at its start and end.
    pub fn ends(&self, part: &Part) -> Result<[Point3; 2]> {
        Ok([self.point_at(part, 0.)?, self.point_at(part, 1.)?])
    }

    /// The point half way along its parameter.
    pub fn centre(&self, part: &Part) -> Result<Point3> {
        self.view(part, "centre")?
            .centre()
            .map(|p| p.raw())
            .map_err(|e| failed("centre", e))
    }

    /// The radius of a circle, and `None` for other curves.
    pub fn radius(&self, part: &Part) -> Result<Option<f64>> {
        Ok(self.view(part, "radius")?.shape(ANGULAR_TOLERANCE, JOIN).1)
    }

    /// The axis of a circle, through its centre, about which the edge runs anticlockwise; `None`
    /// for other curves.
    pub fn axis(&self, part: &Part) -> Result<Option<Axis>> {
        self.view(part, "axis")?
            .axis(ANGULAR_TOLERANCE, JOIN)
            .map(|a| a.map(|a| a.raw()))
            .map_err(ModelError::space_curve)
    }

    /// Whether the two edges are arcs of circles about one axis, within the larger of their
    /// tolerances along each axis from either circle's centre out by the larger radius. `false`
    /// where either is not a circle.
    pub fn is_coaxial(
        &self,
        part: &Part,
        other: &ModellingEdge,
        other_part: Option<&Part>,
    ) -> Result<bool> {
        self.view(part, "is_coaxial")?
            .is_coaxial(
                &other.view(other_part.unwrap_or(part), "is_coaxial")?,
                ANGULAR_TOLERANCE,
                JOIN,
            )
            .map_err(ModelError::space_curve)
    }

    /// The faces whose loops use the edge.
    pub fn faces(&self, part: &Part) -> Result<ShapeList<ModellingFace>> {
        Ok(self
            .view(part, "faces")?
            .incident_faces()
            .map_err(|e| failed("faces", e))?
            .iter()
            .copied()
            .map(|key| ModellingFace::new(part.part().key(), key))
            .collect())
    }

    /// How many times the faces' loops use the edge: twice where the part is closed there, both
    /// times by one face along a seam.
    pub fn uses(&self, part: &Part) -> Result<usize> {
        self.view(part, "uses")?
            .uses()
            .map_err(|e| failed("uses", e))
    }

    /// Whether one face's loops use the edge once, as along the edge of a sheet. A seam, which one
    /// face uses twice, is not a boundary.
    pub fn is_boundary(&self, part: &Part) -> Result<bool> {
        let view = self.view(part, "is_boundary")?;
        match view.faces_around().map_err(|e| failed("is_boundary", e))? {
            golf_core::geometry::EdgeFaces::One(_) => {
                Ok(view.uses().map_err(|e| failed("is_boundary", e))? == 1)
            }
            golf_core::geometry::EdgeFaces::Two(_) | golf_core::geometry::EdgeFaces::None => {
                Ok(false)
            }
        }
    }

    /// Whether no face uses the edge, as for an edge of a wire.
    pub fn is_free(&self, part: &Part) -> Result<bool> {
        Ok(self
            .view(part, "is_free")?
            .faces_around()
            .map_err(|e| failed("is_free", e))?
            == golf_core::geometry::EdgeFaces::None)
    }

    /// The vertices of the edge's ends, each once.
    pub fn vertices(&self, part: &Part) -> Result<ShapeList<ModellingVertex>> {
        Ok(self
            .view(part, "vertices")?
            .vertex_keys()
            .map(|key| ModellingVertex::new(part.part().key(), key))
            .collect())
    }
}

impl ModellingVertex {
    /// The vertex's point, in millimetres.
    pub fn point(&self, part: &Part) -> Result<Point3> {
        self.view(part, "point")?
            .point()
            .map(|p| p.raw())
            .map_err(|e| failed("point", e))
    }

    /// The edges that end at the vertex.
    pub fn edges(&self, part: &Part) -> Result<ShapeList<ModellingEdge>> {
        Ok(self
            .view(part, "edges")?
            .incident_edges()
            .map_err(|e| failed("edges", e))?
            .iter()
            .copied()
            .map(|key| ModellingEdge::new(part.part().key(), key))
            .collect())
    }
}

/// What a list of faces, edges or vertices can be filtered by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    /// Flat faces whose normal, and straight edges whose direction, is along the axis either way.
    Parallel(Axis),
    /// Flat faces parallel to the plane, and edges that lie in a plane parallel to it.
    ParallelToPlane(Plane),
    /// Faces whose surface is of this kind.
    Surface(SurfaceKind),
    /// Edges whose curve is of this kind.
    Curve(CurveKind),
}

/// What a list of faces, edges or vertices can be sorted and grouped by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortBy {
    /// How far each one's centre is along the axis.
    Axis(Axis),
    /// Each edge's length.
    Length,
    /// Each face's area.
    Area,
    /// Shapes with no radius are left out.
    Radius,
    /// How far each one's centre is from the origin.
    Distance,
}

/// A face, edge or vertex, as the selectors of a [`ShapeList`] see it.
pub trait Shape: Clone {
    /// The shape's id.
    fn id(&self) -> EntityId;
    /// `Ok` where `part` has the shape; otherwise the error a read of it gives, naming `operation`.
    fn check(&self, part: &Part, operation: &'static str) -> Result<()>;
    /// The point selectors place the shape at: a face's at the centre of its bounding box, an
    /// edge's half way along its parameter, a vertex's at its point.
    fn position(&self, part: &Part) -> Result<Point3>;
    /// Whether `filter` keeps the shape.
    fn matches(&self, part: &Part, filter: &Filter) -> Result<bool>;
    /// The value `by` sorts by; `None` where the shape has none, as a line has no radius.
    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>>;
}

fn not_applicable(what: &str) -> ModelError {
    ModelError::invalid("sort_by", format!("{what} have no such measure"))
}

impl Shape for ModellingFace {
    fn check(&self, part: &Part, operation: &'static str) -> Result<()> {
        self.view(part, operation).map(|_| ())
    }

    fn id(&self) -> EntityId {
        ModellingFace::id(self)
    }

    fn position(&self, part: &Part) -> Result<Point3> {
        Ok(self.bounding_box(part)?.centre())
    }

    fn matches(&self, part: &Part, filter: &Filter) -> Result<bool> {
        let flat_normal = || -> Result<Option<Vector3>> {
            Ok(match self.kind(part)? {
                SurfaceKind::Plane => Some(self.normal(part)?),
                _ => None,
            })
        };
        Ok(match filter {
            Filter::Parallel(axis) => flat_normal()?
                .is_some_and(|n| axis.direction().cross(n).length() <= ANGULAR_TOLERANCE),
            Filter::ParallelToPlane(plane) => {
                flat_normal()?.is_some_and(|n| n.cross(plane.z_dir).length() <= ANGULAR_TOLERANCE)
            }
            Filter::Surface(kind) => self.kind(part)? == *kind,
            Filter::Curve(_) => {
                self.check(part, "filter_by")?;
                false
            }
        })
    }

    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>> {
        Ok(Some(match by {
            SortBy::Axis(axis) => axis.position_of(self.position(part)?),
            SortBy::Area => self.area(part)?,
            SortBy::Radius => return self.radius(part),
            SortBy::Distance => self.position(part)?.length(),
            SortBy::Length => {
                self.check(part, "sort_by")?;
                return Err(not_applicable("faces"));
            }
        }))
    }
}

impl Shape for ModellingEdge {
    fn check(&self, part: &Part, operation: &'static str) -> Result<()> {
        self.view(part, operation).map(|_| ())
    }

    fn id(&self) -> EntityId {
        ModellingEdge::id(self)
    }

    fn position(&self, part: &Part) -> Result<Point3> {
        ModellingEdge::centre(self, part)
    }

    fn matches(&self, part: &Part, filter: &Filter) -> Result<bool> {
        Ok(match filter {
            Filter::Parallel(axis) => {
                self.kind(part)? == CurveKind::Line
                    && axis.direction().cross(self.tangent_at(part, 0.)?).length()
                        <= ANGULAR_TOLERANCE
            }
            Filter::ParallelToPlane(plane) => match self.kind(part)? {
                CurveKind::Line => {
                    self.tangent_at(part, 0.)?.dot(plane.z_dir).abs() <= ANGULAR_TOLERANCE
                }
                CurveKind::Circle | CurveKind::Ellipse => {
                    let edge = self.view(part, "point_at")?;
                    let curve = edge.curve().map_err(|e| failed("parallel_to_plane", e))?;
                    let (from, to) = edge.range();
                    let samples = THIRDS.map(|t| {
                        let u = Umm(from.0 + (to.0 - from.0) * t);
                        let (point, at) = match curve {
                            SpaceCurveRef::Free(c) => (c.geometry.point(u), c.isometry),
                            SpaceCurveRef::OnSurface {
                                free: Some(c),
                                pcurve,
                                ..
                            } if (0. ..=pcurve.span()).contains(&u.0) => {
                                (c.geometry.point(u), c.isometry)
                            }
                            SpaceCurveRef::OnSurface {
                                surface, pcurve, ..
                            } => (surface.geometry.point(pcurve.point(u)), surface.isometry),
                        };
                        let placed = at * point;
                        (placed, rounding::size_of([point, placed, at.translation()]))
                    });
                    let [a, b, c] = samples.map(|(p, _)| p);
                    let corner = samples.into_iter().map(|(_, size)| size).fold(0., f64::max);
                    let (u, v) = (b - a, c - a);
                    u.cross(v)
                        .try_normalize_over(rounding::of_cross(corner, u.length(), v.length()))
                        .is_some_and(|n| n.cross(plane.z_dir).length() <= ANGULAR_TOLERANCE)
                }
                _ => false,
            },
            Filter::Curve(kind) => self.kind(part)? == *kind,
            Filter::Surface(_) => {
                self.check(part, "filter_by")?;
                false
            }
        })
    }

    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>> {
        Ok(Some(match by {
            SortBy::Axis(axis) => axis.position_of(self.position(part)?),
            SortBy::Length => self.length(part)?,
            SortBy::Radius => return self.radius(part),
            SortBy::Distance => self.position(part)?.length(),
            SortBy::Area => {
                self.check(part, "sort_by")?;
                return Err(not_applicable("edges"));
            }
        }))
    }
}

impl Shape for ModellingVertex {
    fn check(&self, part: &Part, operation: &'static str) -> Result<()> {
        self.view(part, operation).map(|_| ())
    }

    fn id(&self) -> EntityId {
        ModellingVertex::id(self)
    }

    fn position(&self, part: &Part) -> Result<Point3> {
        self.point(part)
    }

    fn matches(&self, part: &Part, _filter: &Filter) -> Result<bool> {
        self.check(part, "filter_by")?;
        Ok(false)
    }

    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>> {
        Ok(Some(match by {
            SortBy::Axis(axis) => axis.position_of(self.point(part)?),
            SortBy::Distance => self.point(part)?.length(),
            SortBy::Radius => {
                self.check(part, "sort_by")?;
                return Ok(None);
            }
            SortBy::Length | SortBy::Area => {
                self.check(part, "sort_by")?;
                return Err(not_applicable("vertices"));
            }
        }))
    }
}

/// Faces, edges or vertices, in order, with selectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeList<T>(Vec<T>);

impl<T> Deref for ShapeList<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> Default for ShapeList<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> FromIterator<T> for ShapeList<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<T> IntoIterator for ShapeList<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<T> From<Vec<T>> for ShapeList<T> {
    fn from(shapes: Vec<T>) -> Self {
        Self(shapes)
    }
}

impl<T: Shape> ShapeList<T> {
    /// The shapes, in order.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }

    /// The shapes' ids, in order.
    pub fn ids(&self) -> Vec<EntityId> {
        self.0.iter().map(Shape::id).collect()
    }

    /// Adds `shape` at the end.
    pub fn push(&mut self, shape: T) {
        self.0.push(shape);
    }

    /// The shapes that match the filter, in order.
    pub fn filter_by(&self, part: &Part, filter: &Filter) -> Result<Self> {
        self.filter_with(part, |s| s.matches(part, filter))
    }

    /// The shapes that do not match the filter, in order.
    pub fn filter_out(&self, part: &Part, filter: &Filter) -> Result<Self> {
        self.filter_with(part, |s| s.matches(part, filter).map(|m| !m))
    }

    /// The shapes `keep` keeps, in order; its first error is returned, and it is not asked again.
    pub fn filter_with(
        &self,
        part: &Part,
        mut keep: impl FnMut(&T) -> Result<bool>,
    ) -> Result<Self> {
        self.0
            .iter()
            .filter_map(|s| {
                s.check(part, "filter_by")
                    .and_then(|()| keep(s))
                    .map(|k| k.then(|| s.clone()))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()
            .map(Self)
    }

    /// The shapes whose centres are from `min` to `max` along the axis, both included, sorted
    /// along it.
    pub fn filter_by_position(&self, part: &Part, axis: &Axis, min: f64, max: f64) -> Result<Self> {
        self.filter_with(part, |s| {
            Ok((min..=max).contains(&axis.position_of(s.position(part)?)))
        })?
        .sort_by(part, &SortBy::Axis(*axis))
    }

    fn keyed(&self, part: &Part, by: &SortBy) -> Result<Vec<(f64, T)>> {
        let mut keyed = Vec::new();
        for s in &self.0 {
            if let Some(k) = s.key(part, by)? {
                keyed.push((k, s.clone()));
            }
        }
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(keyed)
    }

    /// The shapes sorted by `by`, lowest first, keeping the order of equal ones.
    pub fn sort_by(&self, part: &Part, by: &SortBy) -> Result<Self> {
        Ok(self.keyed(part, by)?.into_iter().map(|(_, s)| s).collect())
    }

    /// The shapes in groups whose values of `by` agree to six decimal places, lowest first.
    pub fn group_by(&self, part: &Part, by: &SortBy) -> Result<Vec<Self>> {
        let scale = 10f64.powi(GROUP_DIGITS);
        let mut groups: Vec<(f64, Vec<T>)> = Vec::new();
        for (k, s) in self.keyed(part, by)? {
            let k = (k * scale).round() / scale;
            match groups.last_mut() {
                Some((at, group)) if *at == k => group.push(s),
                _ => groups.push((k, vec![s])),
            }
        }
        Ok(groups.into_iter().map(|(_, g)| Self(g)).collect())
    }

    /// These shapes, then those of `other` that are not among them, each once, in order.
    pub fn union(&self, other: &Self) -> Self
    where
        T: Eq + std::hash::Hash,
    {
        let mut seen = std::collections::HashSet::new();
        self.0
            .iter()
            .chain(&other.0)
            .filter(|s| seen.insert(*s))
            .cloned()
            .collect()
    }

    /// These shapes that are not among those of `other`, in order.
    pub fn difference(&self, other: &Self) -> Self
    where
        T: Eq + std::hash::Hash,
    {
        let theirs = other.0.iter().collect::<std::collections::HashSet<_>>();
        self.0
            .iter()
            .filter(|s| !theirs.contains(s))
            .cloned()
            .collect()
    }

    /// The shapes in reverse order.
    pub fn reversed(&self) -> Self {
        Self(self.0.iter().rev().cloned().collect())
    }

    /// The shapes of the group highest along the axis.
    pub fn highest(&self, part: &Part, axis: &Axis) -> Result<Self> {
        Ok(self
            .group_by(part, &SortBy::Axis(*axis))?
            .pop()
            .unwrap_or_else(|| Self(Vec::new())))
    }

    /// The shapes of the group lowest along the axis.
    pub fn lowest(&self, part: &Part, axis: &Axis) -> Result<Self> {
        Ok(self
            .group_by(part, &SortBy::Axis(*axis))?
            .into_iter()
            .next()
            .unwrap_or_else(|| Self(Vec::new())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_rims_need_a_resolvable_normal_at_their_placement() {
        for (x, count) in [(1e9, 2), (1e12, 0)] {
            let at = crate::Location::translation(x, 0., 0.).expect("finite location");
            let part = Part::cylinder(1., 2., Some(&at)).expect("cylinder");
            let rims = part
                .edges()
                .filter_by(&part, &Filter::Curve(CurveKind::Circle))
                .expect("circle filter");
            assert_eq!(rims.len(), 2);
            let parallel = rims
                .filter_by(&part, &Filter::ParallelToPlane(Plane::XY))
                .expect("plane filter");
            assert_eq!(parallel.len(), count);
        }
    }
}
