/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Colour;
use golf::modelling_api::Point3;
use golf::modelling_api::ShapeList;
use golf::modelling_api::Tolerance;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;

use crate::api;

/// A revision-local record key. Only use it for diagnostics or file interchange.
#[class(wraps = api::VolatileRecordKey, eq, hash, identity_copy)]
impl VolatileRecordKey {
    /// Parse an exact key for a single revision.
    fn parse(text: String) -> api::Result<api::VolatileRecordKey> {
        crate::__convert::entity_id("parse", &text)
    }

    /// The wire spelling, for example Face(3v1).
    fn text(&self) -> String {
        self.to_string()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("VolatileRecordKey({})", self)
    }
}

#[class(wraps = api::Body, identity_copy, eq, hash, list)]
impl Body {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was split.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Body>> {
        self.resolve(part)
    }

    fn colour(&self, part: &api::Part) -> api::Result<Option<Colour>> {
        self.colour(part)
    }

    /// Triangles of this body alone, in its part's frame, whether or not it is in the part's
    /// product. Its issues, single precision included, are checked on this mesh alone. Where an
    /// edit split or removed it, the error is `Ambiguous` or `NotFound`, and for a part of another
    /// history it is `WrongPart`.
    fn mesh(&self, part: &api::Part, chord: f64, angle: f64) -> api::Result<api::Mesh> {
        self.mesh(part, chord, angle)
    }

    /// `mesh` where it is a closed surface, with points that are one in single precision joined;
    /// otherwise an error naming its issues' faces and edges. It raises as `mesh` does for a body
    /// that is split, removed or of another part (`Ambiguous`, `NotFound` or `WrongPart`).
    fn closed_mesh(&self, part: &api::Part, chord: f64, angle: f64) -> api::Result<api::Mesh> {
        self.closed_mesh(part, chord, angle)
    }

    /// Moves this body in its part and returns its revised handle.
    fn move_by(&self, part: &mut api::Part, location: &api::Location) -> api::Result<api::Body> {
        self.move_by(part, location)
    }

    /// Turns this body into sheets in its part, one for each shell, or for each set of a shell's
    /// faces that join, and returns them.
    fn into_sheet(&self, part: &mut api::Part) -> api::Result<api::SheetsEdit> {
        self.into_sheet(part)
    }
}

/// A sheet of a part: one connected face shell, open or closed, with no inside. Two sheets are
/// equal when they are the same entity of the same part.
#[class(wraps = api::Sheet, identity_copy, eq, hash, list)]
impl Sheet {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was split.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Sheet>> {
        self.resolve(part)
    }

    /// Its faces, in the order of its shell.
    fn faces(&self, part: &api::Part) -> api::Result<ShapeList<api::Face>> {
        self.faces(part)
    }

    /// Its edges, each once.
    fn edges(&self, part: &api::Part) -> api::Result<ShapeList<api::Edge>> {
        self.edges(part)
    }

    /// Its vertices, each once.
    fn vertices(&self, part: &api::Part) -> api::Result<ShapeList<api::Vertex>> {
        self.vertices(part)
    }

    /// The sum of its faces' areas.
    fn area(&self, part: &api::Part) -> api::Result<f64> {
        self.area(part)
    }

    fn bounding_box(&self, part: &api::Part) -> api::Result<api::BoundingBox> {
        self.bounding_box(part)
    }

    /// Whether every edge of its faces is used twice, so that it has no free edges.
    fn is_closed(&self, part: &api::Part) -> api::Result<bool> {
        self.is_closed(part)
    }

    /// Triangles of this sheet alone, in its part's frame, whether or not it is in the part's
    /// product. Its issues, single precision included, are checked on this mesh alone; its free
    /// edges are no issue. Where an edit split or removed it, the error is `Ambiguous` or
    /// `NotFound`, and for a part of another history it is `WrongPart`.
    fn mesh(&self, part: &api::Part, chord: f64, angle: f64) -> api::Result<api::Mesh> {
        self.mesh(part, chord, angle)
    }

    /// `mesh` where it is a closed surface, with points that are one in single precision joined;
    /// otherwise an error naming its issues' faces and edges, or, where it is open, the sheet. It
    /// raises as `mesh` does for a sheet that is split, removed or of another part (`Ambiguous`,
    /// `NotFound` or `WrongPart`).
    fn closed_mesh(&self, part: &api::Part, chord: f64, angle: f64) -> api::Result<api::Mesh> {
        self.closed_mesh(part, chord, angle)
    }

    /// Where it is placed in its part.
    fn placement(&self, part: &api::Part) -> api::Result<api::Location> {
        self.placement(part)
    }

    fn colour(&self, part: &api::Part) -> api::Result<Option<Colour>> {
        self.colour(part)
    }

    /// Moves this sheet in its part and returns its revised handle.
    fn move_by(&self, part: &mut api::Part, location: &api::Location) -> api::Result<api::Sheet> {
        self.move_by(part, location)
    }

    /// Replaces this sheet in its part with a solid, its free edges first sewn within
    /// `tolerance` as `Part.sew` sews them, and returns the solid. Where the sheet does not close,
    /// the error is `Opened`, holding the part as it was and this sheet; the part is unchanged.
    /// The tolerance is a number of millimetres above zero or a `Tolerance`; by default golf picks
    /// it.
    fn into_solid(
        &self,
        part: &mut api::Part,
        #[bind(default = api::Tolerance::Default)] tolerance: Tolerance,
    ) -> api::Result<api::SolidEdit> {
        self.into_solid(part, tolerance)
    }

    /// Trims this sheet along the placed sketch's curves, projected along the normal of the
    /// sketch's plane either way, keeping the side joined to the face nearest `keep`. Returns the
    /// one sheet kept, the piece containing that face: this one, revised.
    fn trim(
        &self,
        part: &mut api::Part,
        sketch: &api::Sketch,
        keep: Point3,
    ) -> api::Result<api::SheetsEdit> {
        let sketch = sketch.sketch(part)?;
        self.trim(part, &sketch, keep)
    }

    /// A new part holding copies of the faces, all of one part, as sheets: one for each set of
    /// faces that join. The copies keep the faces' ids; the part is unchanged. The new part has
    /// the automatic product. A sheet of the part resolves in it to the sheets made of its faces;
    /// a body resolves to nothing.
    fn from_faces(part: &api::Part, faces: Vec<api::Face>) -> api::Result<api::Part> {
        api::Sheet::from_faces(part, &faces)
    }
}

/// A wireframe of a part: one wire of edges, or one lone point. Two wireframes are equal when they
/// are the same entity of the same part.
#[class(wraps = api::Wireframe, identity_copy, eq, hash, list)]
impl Wireframe {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was split.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Wireframe>> {
        self.resolve(part)
    }

    /// Its edges, each once.
    fn edges(&self, part: &api::Part) -> api::Result<ShapeList<api::Edge>> {
        self.edges(part)
    }

    /// Its vertices, each once.
    fn vertices(&self, part: &api::Part) -> api::Result<ShapeList<api::Vertex>> {
        self.vertices(part)
    }

    /// The box round its edges, or its point.
    fn bounding_box(&self, part: &api::Part) -> api::Result<api::BoundingBox> {
        self.bounding_box(part)
    }

    /// Where it is placed in its part.
    fn placement(&self, part: &api::Part) -> api::Result<api::Location> {
        self.placement(part)
    }

    fn colour(&self, part: &api::Part) -> api::Result<Option<Colour>> {
        self.colour(part)
    }

    /// Moves this wireframe in its part and returns its revised handle.
    fn move_by(
        &self,
        part: &mut api::Part,
        location: &api::Location,
    ) -> api::Result<api::Wireframe> {
        self.move_by(part, location)
    }
}

// The viewer host isolates an owner's handle on its display part, and keeps a copy of the handle
// for each row it keeps from an earlier show, since it frees each row's handle with the row.
#[cfg(feature = "js")]
macro_rules! host_owner {
    ($($js:ident => $class:ident),*) => {$(
        #[wasm_bindgen::prelude::wasm_bindgen(js_class = $class)]
        impl $js {
            #[wasm_bindgen(skip_typescript, js_name = __hostIsolate)]
            pub fn host_isolate(
                &self,
                part: &crate::part::JsPart,
            ) -> Result<crate::part::JsPart, wasm_bindgen::JsValue> {
                self.0
                    .isolated(&part.0.borrow())
                    .map(Into::into)
                    .map_err(crate::__js::error)
            }

            #[wasm_bindgen(skip_typescript, js_name = __hostCopy)]
            pub fn host_copy(&self) -> Self {
                self.clone()
            }
        }
    )*};
}

#[cfg(feature = "js")]
host_owner!(JsBody => Body, JsSheet => Sheet, JsWireframe => Wireframe);

/// A face of a part. Two faces are equal when they are the same entity of the same part.
#[class(wraps = api::Face, identity_copy, eq, hash, selection = FaceList)]
impl Face {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was split.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Face>> {
        self.resolve(part)
    }

    fn kind(&self, part: &api::Part) -> api::Result<api::SurfaceKind> {
        self.kind(part)
    }

    fn area(&self, part: &api::Part) -> api::Result<f64> {
        self.area(part)
    }

    /// The text the file the part was read from gave about the face: callouts that point at it
    /// and were not read as a thread, and its name. Edits keep the notes of the faces they keep.
    fn notes(&self, part: &api::Part) -> api::Result<Vec<api::FaceNote>> {
        self.notes(part)
    }

    fn centre(&self, part: &api::Part) -> api::Result<Point3> {
        self.centre(part)
    }

    /// The normal at the face's centre, pointing out of the part.
    fn normal(&self, part: &api::Part) -> api::Result<Vector3> {
        self.normal(part)
    }

    /// The normal at the point of the face nearest `p`.
    fn normal_at(&self, part: &api::Part, p: Point3) -> api::Result<Vector3> {
        self.normal_at(part, p)
    }

    /// The point of the face nearest `p`: on its edges where the nearest point of its surface is
    /// outside it.
    fn closest_point(&self, part: &api::Part, p: Point3) -> api::Result<Point3> {
        self.closest_point(part, p)
    }

    /// The nearest points of this face and another, of this part or another, measured on the
    /// faces.
    fn distance_to(
        &self,
        part: &api::Part,
        other: &api::Face,
        other_part: Option<&api::Part>,
    ) -> api::Result<api::Distance> {
        self.distance_to(part, other, other_part)
    }

    /// The face's plane, for a flat face.
    fn plane(&self, part: &api::Part) -> api::Result<api::Plane> {
        self.plane(part)
    }

    /// The radius of a cylinder or sphere; none otherwise.
    fn radius(&self, part: &api::Part) -> api::Result<Option<f64>> {
        self.radius(part)
    }

    /// The axis of a cylinder, cone, torus or surface of revolution, its origin where the centre of
    /// the face's bounding box is nearest; none otherwise.
    fn axis(&self, part: &api::Part) -> api::Result<Option<api::Axis>> {
        self.axis(part)
    }

    /// The lowest and highest positions of the face's points along the axis, from its origin.
    fn extent_along(&self, part: &api::Part, axis: &api::Axis) -> api::Result<[f64; 2]> {
        let (lo, hi) = self.extent_along(part, axis)?;
        Ok([lo, hi])
    }

    /// How far round its axis, in degrees, a face of a cylinder, cone, sphere, torus or surface
    /// of revolution turns; none otherwise.
    fn angular_range(&self, part: &api::Part) -> api::Result<Option<f64>> {
        self.angular_range(part)
    }

    /// Which way the face bends against its outward normal; none for a mesh face or a surface
    /// with no second derivatives.
    fn curvature(&self, part: &api::Part) -> api::Result<Option<api::Curvature>> {
        self.curvature(part)
    }

    /// Whether the two faces turn about one axis, within their tolerances over the box round
    /// both; a sphere turns about every axis through its centre.
    fn is_coaxial(
        &self,
        part: &api::Part,
        other: &api::Face,
        other_part: Option<&api::Part>,
    ) -> api::Result<bool> {
        self.is_coaxial(part, other, other_part)
    }

    fn edges(&self, part: &api::Part) -> api::Result<ShapeList<api::Edge>> {
        self.edges(part)
    }

    fn vertices(&self, part: &api::Part) -> api::Result<ShapeList<api::Vertex>> {
        self.vertices(part)
    }

    fn bounding_box(&self, part: &api::Part) -> api::Result<api::BoundingBox> {
        self.bounding_box(part)
    }

    fn colour(&self, part: &api::Part) -> api::Result<Option<Colour>> {
        self.colour(part)
    }

    /// The face's marks, in order: curves on it that bound nothing.
    fn marks(&self, part: &api::Part) -> api::Result<Vec<api::Mark>> {
        self.marks(part)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }
}

/// A curve on a face that bounds nothing: it is in none of the face's loops, so the face's area,
/// mass, mesh and edges do not include it. An edit that keeps the mark keeps the handle's mark;
/// one that cuts it leads to its pieces. Two marks are equal when they are the same entity of the
/// same part.
#[class(wraps = api::Mark, identity_copy, eq, hash)]
impl Mark {
    /// Its id, such as `Mark(2v1)`.
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was cut.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Mark>> {
        self.resolve(part)
    }

    /// The face that holds the mark in `part`.
    fn face(&self, part: &api::Part) -> api::Result<api::Face> {
        self.face(part)
    }

    /// The point `t` of the way along the mark's parameter, from 0 at its start to 1 at its end.
    fn point_at(&self, part: &api::Part, t: f64) -> api::Result<Point3> {
        self.point_at(part, t)
    }

    /// The start and end; in JavaScript, one flat array of six.
    fn ends(&self, part: &api::Part) -> api::Result<(Point3, Point3)> {
        let [a, b] = self.ends(part)?;
        Ok((a, b))
    }

    /// Whether it ends where it starts, within its tolerance, as a circle drawn on a face does.
    fn is_closed(&self, part: &api::Part) -> api::Result<bool> {
        self.is_closed(part)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }
}

/// An edge of a part. Two edges are equal when they are the same entity of the same part.
#[class(wraps = api::Edge, identity_copy, eq, hash, selection = EdgeList)]
impl Edge {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was split.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Edge>> {
        self.resolve(part)
    }

    fn kind(&self, part: &api::Part) -> api::Result<api::CurveKind> {
        self.kind(part)
    }

    fn length(&self, part: &api::Part) -> api::Result<f64> {
        self.length(part)
    }

    /// The edge's length and the integrals along it of its points and of the products of their
    /// coordinates: the mass properties of a wire of unit mass per unit length.
    fn moments(&self, part: &api::Part) -> api::Result<api::CurveMoments> {
        self.moments(part)
    }

    /// The point `t` of the way along the edge, from 0 at its start to 1 at its end.
    fn point_at(&self, part: &api::Part, t: f64) -> api::Result<Point3> {
        self.point_at(part, t)
    }

    fn tangent_at(&self, part: &api::Part, t: f64) -> api::Result<Vector3> {
        self.tangent_at(part, t)
    }

    /// The start and end; in JavaScript, one flat array of six.
    fn ends(&self, part: &api::Part) -> api::Result<(Point3, Point3)> {
        let [a, b] = self.ends(part)?;
        Ok((a, b))
    }

    /// The point half way along the edge, on the curve: for a circle or arc, not its centre,
    /// which is `axis().origin()`.
    fn centre(&self, part: &api::Part) -> api::Result<Point3> {
        self.centre(part)
    }

    /// The radius of a circle or arc; none otherwise.
    fn radius(&self, part: &api::Part) -> api::Result<Option<f64>> {
        self.radius(part)
    }

    /// The axis of a circle or arc, through its centre, about which the edge runs anticlockwise;
    /// none otherwise.
    fn axis(&self, part: &api::Part) -> api::Result<Option<api::Axis>> {
        self.axis(part)
    }

    /// Whether the two edges are circles or arcs about one axis, within their tolerances.
    fn is_coaxial(
        &self,
        part: &api::Part,
        other: &api::Edge,
        other_part: Option<&api::Part>,
    ) -> api::Result<bool> {
        self.is_coaxial(part, other, other_part)
    }

    fn faces(&self, part: &api::Part) -> api::Result<ShapeList<api::Face>> {
        self.faces(part)
    }

    /// Whether one face uses the edge once, as along the edge of a sheet; a seam is not.
    fn is_boundary(&self, part: &api::Part) -> api::Result<bool> {
        self.is_boundary(part)
    }

    /// Whether no face uses the edge, as for an edge of a wire.
    fn is_free(&self, part: &api::Part) -> api::Result<bool> {
        self.is_free(part)
    }

    fn vertices(&self, part: &api::Part) -> api::Result<ShapeList<api::Vertex>> {
        self.vertices(part)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }
}

/// A vertex of a part. Two vertices are equal when they are the same entity of the same part.
#[class(wraps = api::Vertex, identity_copy, eq, hash, selection = VertexList)]
impl Vertex {
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history: its kind, `#`, a number, `@` and the history's key.
    /// Edits that continue it, such as a move or a mirror, keep it, where they may change `debug_record_key()`.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed, more than one where it was split.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Vertex>> {
        self.resolve(part)
    }

    fn point(&self, part: &api::Part) -> api::Result<Point3> {
        self.point(part)
    }

    fn edges(&self, part: &api::Part) -> api::Result<ShapeList<api::Edge>> {
        self.edges(part)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        self.stable_entity_id().to_string()
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        self.stable_entity_id().to_string()
    }
}

/// What a selection keeps.
#[class(wraps = api::Filter)]
impl Filter {
    /// Flat faces whose normal, and straight edges whose direction, is along the axis either way.
    fn parallel(axis: &api::Axis) -> api::Filter {
        api::Filter::Parallel(*axis)
    }

    /// Flat faces parallel to the plane, and edges that lie in a plane parallel to it.
    fn parallel_to_plane(plane: &api::Plane) -> api::Filter {
        api::Filter::ParallelToPlane(*plane)
    }

    fn surface(kind: api::SurfaceKind) -> api::Filter {
        api::Filter::Surface(kind)
    }

    fn curve(kind: api::CurveKind) -> api::Filter {
        api::Filter::Curve(kind)
    }
}

/// What a selection's `filter_by` and `filter_out` take: a filter, or, in Python, a function given
/// each shape that returns whether it matches.
pub enum Selector<T> {
    Filter(api::Filter),
    Function(Matches<T>),
}

/// A function given a shape that returns whether it matches.
pub type Matches<T> = Box<dyn FnMut(&T) -> api::Result<bool>>;

impl<T: api::Shape> Selector<T> {
    /// The shapes of `list` that match, in order, or with `matching` false the shapes that do not.
    fn kept(
        self,
        part: &api::Part,
        list: &ShapeList<T>,
        matching: bool,
    ) -> api::Result<ShapeList<T>> {
        match self {
            Selector::Filter(filter) if matching => list.filter_by(part, &filter),
            Selector::Filter(filter) => list.filter_out(part, &filter),
            Selector::Function(mut keep) => list.filter_with(part, |s| Ok(keep(s)? == matching)),
        }
    }
}

/// What a selection is sorted or grouped by.
#[class(wraps = api::SortBy)]
impl SortBy {
    #[bind(constant)]
    fn LENGTH() -> api::SortBy {
        api::SortBy::Length
    }

    #[bind(constant)]
    fn AREA() -> api::SortBy {
        api::SortBy::Area
    }

    /// Shapes with no radius are left out.
    #[bind(constant)]
    fn RADIUS() -> api::SortBy {
        api::SortBy::Radius
    }

    /// How far each one's centre is from the origin.
    #[bind(constant)]
    fn DISTANCE() -> api::SortBy {
        api::SortBy::Distance
    }

    /// How far each one's centre is along the axis.
    fn axis(axis: &api::Axis) -> api::SortBy {
        api::SortBy::Axis(*axis)
    }
}

#[enumeration(wraps = api::SurfaceKind)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Revolution,
    Extrusion,
    Loft,
    Sweep,
    Helicoid,
    Offset,
    Nurbs,
    Mesh,
}

/// Which way a face bends against its outward normal.
#[enumeration(wraps = api::Curvature)]
pub enum Curvature {
    Flat,
    /// Away from the normal, as a boss or ball does.
    Convex,
    /// Towards the normal, as a bore or an inside fillet does.
    Concave,
    Saddle,
    /// One of the others at some points and another at others.
    Varies,
}

#[enumeration(wraps = api::CurveKind)]
pub enum CurveKind {
    Line,
    Circle,
    Ellipse,
    Nurbs,
    /// A helix, of one radius or tapered.
    Helix,
    Polyline,
    Other,
}

/// The description of a selection class: the selectors every selection has, and `extra`.
macro_rules! selection {
    ($(#[$doc:meta])* $list:ident, $item:ident { $($extra:tt)* }) => {
        $(#[$doc])*
        #[class(wraps = ShapeList<api::$item>, sequence(item = api::$item), eq, identity_copy)]
        impl $list {
            fn stable_ids(&self) -> Vec<String> {
                self.iter().map(|h| h.stable_entity_id().to_string()).collect()
            }

            fn debug_record_keys(&self) -> Vec<api::VolatileRecordKey> {
                self.debug_record_keys()
            }

            /// Resolve in first-seen order, expanding splits and deduplicating merges.
            fn resolve(&self, part: &api::Part) -> api::Result<ShapeList<api::$item>> {
                let mut seen = std::collections::HashSet::new();
                let mut current = Vec::new();
                for handle in self.iter() {
                    current.extend(handle.resolve(part)?.into_iter().filter(|h| seen.insert(*h)));
                }
                Ok(current.into())
            }

            /// The shapes the filter matches, in order. In Python the filter may be a function
            /// given each shape, which matches where it returns a true value.
            fn filter_by(&self, part: &api::Part, filter: Selector<api::$item>) -> api::Result<ShapeList<api::$item>> {
                filter.kept(part, self, true)
            }

            /// The shapes the filter does not match, in order. In Python the filter may be a
            /// function given each shape, which matches where it returns a true value.
            fn filter_out(&self, part: &api::Part, filter: Selector<api::$item>) -> api::Result<ShapeList<api::$item>> {
                filter.kept(part, self, false)
            }

            /// The shapes placed from `min` to `max` along the axis, both included, sorted along it.
            fn filter_by_position(
                &self, part: &api::Part,
                axis: &api::Axis,
                min: f64,
                max: f64,
            ) -> api::Result<ShapeList<api::$item>> {
                self.filter_by_position(part, axis, min, max)
            }

            fn sort_by(&self, part: &api::Part, by: &api::SortBy) -> api::Result<ShapeList<api::$item>> {
                self.sort_by(part, by)
            }

            /// These shapes, then those of `other` that are not among them, in order.
            #[bind(operator = "+")]
            fn union(&self, other: &ShapeList<api::$item>) -> ShapeList<api::$item> {
                self.union(other)
            }

            /// These shapes that are not among those of `other`, in order.
            #[bind(operator = "-")]
            fn difference(&self, other: &ShapeList<api::$item>) -> ShapeList<api::$item> {
                self.difference(other)
            }

            /// Sorted by how far each one's centre is along the axis.
            fn sort_along(&self, part: &api::Part, axis: &api::Axis) -> api::Result<ShapeList<api::$item>> {
                self.sort_by(part, &api::SortBy::Axis(*axis))
            }

            /// Groups of equal measure, in order.
            fn group_by(&self, part: &api::Part, by: &api::SortBy) -> api::Result<Vec<ShapeList<api::$item>>> {
                self.group_by(part, by)
            }

            /// Groups at the same place along the axis, in order along it.
            fn group_along(&self, part: &api::Part, axis: &api::Axis) -> api::Result<Vec<ShapeList<api::$item>>> {
                self.group_by(part, &api::SortBy::Axis(*axis))
            }

            fn reversed(&self) -> ShapeList<api::$item> {
                self.reversed()
            }

            /// The ones furthest along the axis.
            fn highest(&self, part: &api::Part, axis: &api::Axis) -> api::Result<ShapeList<api::$item>> {
                self.highest(part, axis)
            }

            /// The ones least far along the axis.
            fn lowest(&self, part: &api::Part, axis: &api::Axis) -> api::Result<ShapeList<api::$item>> {
                self.lowest(part, axis)
            }

            #[bind(repr)]
            fn repr(&self) -> String {
                crate::printed::list(stringify!($list), self.iter().map(|h| h.stable_entity_id()))
            }

            #[bind(js_only)]
            fn toString(&self) -> String {
                crate::printed::list(stringify!($list), self.iter().map(|h| h.stable_entity_id()))
            }

            $($extra)*
        }
    };
}

selection!(
    /// A selection of faces, with selectors that each give a new selection.
    FaceList,
    Face {
        /// The flat faces whose normal is along the axis either way.
        fn parallel_to(&self, part: &api::Part, axis: &api::Axis) -> api::Result<ShapeList<api::Face>> {
            self.filter_by(part, &api::Filter::Parallel(*axis))
        }

        /// The flat faces parallel to the plane.
        fn parallel_to_plane(&self, part: &api::Part, plane: &api::Plane) -> api::Result<ShapeList<api::Face>> {
            self.filter_by(part, &api::Filter::ParallelToPlane(*plane))
        }

        fn of_kind(&self, part: &api::Part, kind: api::SurfaceKind) -> api::Result<ShapeList<api::Face>> {
            self.filter_by(part, &api::Filter::Surface(kind))
        }
    }
);

selection!(
    /// A selection of edges, with selectors that each give a new selection.
    EdgeList,
    Edge {
        /// The edges shared by distinct faces from the two sets, in selection order.
        fn between(
            &self,
            part: &api::Part,
            faces_a: Vec<api::Face>,
            faces_b: Vec<api::Face>,
        ) -> api::Result<ShapeList<api::Edge>> {
            self.between(part, &faces_a, &faces_b)
        }

        /// The straight edges along the axis either way.
        fn parallel_to(&self, part: &api::Part, axis: &api::Axis) -> api::Result<ShapeList<api::Edge>> {
            self.filter_by(part, &api::Filter::Parallel(*axis))
        }

        /// The edges that lie in a plane parallel to the plane.
        fn parallel_to_plane(&self, part: &api::Part, plane: &api::Plane) -> api::Result<ShapeList<api::Edge>> {
            self.filter_by(part, &api::Filter::ParallelToPlane(*plane))
        }

        fn of_kind(&self, part: &api::Part, kind: api::CurveKind) -> api::Result<ShapeList<api::Edge>> {
            self.filter_by(part, &api::Filter::Curve(kind))
        }
    }
);

selection!(
    /// A selection of vertices, with selectors that each give a new selection.
    VertexList,
    Vertex {}
);
