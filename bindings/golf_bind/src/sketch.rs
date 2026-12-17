/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Point2;
use golf::modelling_api::Vector2;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;
use golf_bind_macro::function;

use crate::api;

/// The two end tangents of a spline, where given.
pub(crate) fn two<V: Copy>(
    operation: &'static str,
    tangents: Option<Vec<V>>,
) -> api::Result<Option<[V; 2]>> {
    match tangents.as_deref() {
        None => Ok(None),
        Some(&[a, b]) => Ok(Some([a, b])),
        Some(_) => Err(api::ModelError::new(
            api::ErrorKind::InvalidArgument,
            operation,
            "give two tangents, one for each end",
        )),
    }
}

/// A line, arc, circle or spline in a sketch's plane.
#[class(wraps = api::SketchCurve, list)]
impl SketchCurve {
    fn line(start: Point2, end: Point2) -> api::SketchCurve {
        api::SketchCurve::Line { start, end }
    }

    /// The arc about `centre` from `start`, turning anticlockwise by `angle` degrees, clockwise
    /// where negative.
    fn arc(centre: Point2, start: Point2, angle: f64) -> api::SketchCurve {
        api::SketchCurve::Arc {
            centre,
            start,
            angle,
        }
    }

    /// The arc from `start` to `end` about `centre`. Give distinct points with equal radii.
    fn arc_between(
        start: Point2,
        end: Point2,
        centre: Point2,
        clockwise: bool,
    ) -> api::Result<api::SketchCurve> {
        api::SketchCurve::arc_between(start, end, centre, clockwise)
    }

    /// The arc from `a` through `b` to `c`.
    fn arc_through(a: Point2, b: Point2, c: Point2) -> api::Result<api::SketchCurve> {
        api::SketchCurve::arc_through(a, b, c)
    }

    fn circle(centre: Point2, radius: f64) -> api::SketchCurve {
        api::SketchCurve::Circle { centre, radius }
    }

    /// The spline through the points in order, leaving the first and reaching the last along the
    /// two tangents where given.
    fn spline(
        points: Vec<Point2>,
        tangents: Option<Vec<Vector2>>,
    ) -> api::Result<api::SketchCurve> {
        api::SketchCurve::spline(&points, two("spline", tangents)?)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!("{:?}", self)
    }
}

/// Adds the sketch `made` makes to `part`.
fn add(part: &mut api::Part, made: api::Result<api::SketchGeometry>) -> api::Result<api::Sketch> {
    part.add_sketch(&made?)
}

/// Adds the chain `made` makes to `part`.
fn add_chain(
    part: &mut api::Part,
    made: api::Result<api::ChainGeometry>,
) -> api::Result<api::Chain> {
    part.add_chain(&made?)
}

/// The geometry of `tools`, sketches of `part`.
fn tool_geometry(part: &api::Part, tools: &[api::Sketch]) -> api::Result<Vec<api::SketchGeometry>> {
    tools.iter().map(|t| t.sketch(part)).collect()
}

/// Closed regions in a plane, bounded by curves, kept by a part as construction geometry: a handle
/// that names the sketch in its part. Its edits change it in place and keep its id, so every handle
/// to it sees them; `copy` makes another with an id of its own. Two sketches are equal when they
/// are the same entity of the same part.
#[class(wraps = api::Sketch, identity_copy, eq, hash, list)]
impl Sketch {
    /// One line of left-to-right Latin text on XY. Give a font family or a font file path
    /// and the capital height in millimetres. The baseline starts at the origin.
    #[bind(python_only)]
    fn text(
        part: &mut api::Part,
        text: String,
        font: String,
        height: f64,
    ) -> api::Result<api::Sketch> {
        let path = std::path::Path::new(&font);
        let source = if path.components().count() > 1
            || path.is_file()
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["ttf", "otf", "ttc", "otc"]
                        .iter()
                        .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                }) {
            api::Font::File(path.to_owned())
        } else {
            api::Font::Family(font)
        };
        add(part, api::SketchGeometry::text(&text, source, height))
    }

    /// One line of left-to-right Latin text on XY. Supply the font bytes and the capital
    /// height in millimetres. The baseline starts at the origin.
    #[bind(js_only)]
    fn text(
        part: &mut api::Part,
        text: String,
        font: Vec<u8>,
        height: f64,
    ) -> api::Result<api::Sketch> {
        let source = api::Font::Bytes {
            data: font,
            index: 0,
        };
        add(part, api::SketchGeometry::text(&text, source, height))
    }

    /// The regions the curves bound, added to `part`.
    fn from_curves(
        part: &mut api::Part,
        curves: Vec<api::SketchCurve>,
    ) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::from_curves(&curves))
    }

    fn polygon(part: &mut api::Part, corners: Vec<Point2>) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::polygon(&corners))
    }

    /// A rectangle centred on the origin.
    fn rectangle(part: &mut api::Part, width: f64, height: f64) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::rectangle(width, height))
    }

    fn rounded_rectangle(
        part: &mut api::Part,
        width: f64,
        height: f64,
        radius: f64,
    ) -> api::Result<api::Sketch> {
        add(
            part,
            api::SketchGeometry::rounded_rectangle(width, height, radius),
        )
    }

    fn circle(part: &mut api::Part, radius: f64) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::circle(radius))
    }

    /// The polygon of `sides` sides with its corners `radius` from the origin.
    fn regular_polygon(
        part: &mut api::Part,
        radius: f64,
        sides: usize,
    ) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::regular_polygon(radius, sides))
    }

    /// A slot whose end centres are `centre_distance` apart.
    fn slot(part: &mut api::Part, centre_distance: f64, width: f64) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::slot(centre_distance, width))
    }

    /// A slot `length` long overall.
    fn slot_overall(part: &mut api::Part, length: f64, width: f64) -> api::Result<api::Sketch> {
        add(part, api::SketchGeometry::slot_overall(length, width))
    }

    fn trapezoid(
        part: &mut api::Part,
        width: f64,
        height: f64,
        left_angle: f64,
        right_angle: f64,
    ) -> api::Result<api::Sketch> {
        add(
            part,
            api::SketchGeometry::trapezoid(width, height, left_angle, right_angle),
        )
    }

    /// Its id, such as `Sketch(1v1)`.
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history, such as `Sketch#1@` and the history's key: edits that
    /// continue it keep it.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Sketch>> {
        self.resolve(part)
    }

    fn plane(&self, part: &api::Part) -> api::Result<api::Plane> {
        Ok(*self.sketch(part)?.plane())
    }

    fn curves(&self, part: &api::Part) -> api::Result<Vec<api::SketchCurve>> {
        self.sketch(part)?.curves()
    }

    /// The box round the curves in the plane's coordinates: its lowest and highest corners.
    fn bounds(&self, part: &api::Part) -> api::Result<(Point2, Point2)> {
        let (lo, hi) = self.sketch(part)?.bounds()?;
        Ok((Point2::from(lo), Point2::from(hi)))
    }

    fn area(&self, part: &api::Part) -> api::Result<f64> {
        Ok(self.sketch(part)?.area())
    }

    /// A copy in `part`, with an id of its own.
    fn copy(&self, part: &mut api::Part) -> api::Result<api::Sketch> {
        self.copy(part)
    }

    /// A copy of the sketch of `part` in `to`, with an id of its own.
    fn copy_to(&self, part: &api::Part, to: &mut api::Part) -> api::Result<api::Sketch> {
        self.copy_to(part, to)
    }

    /// Moves it so that its bounds are placed against the plane's origin as asked, along x and y.
    fn align(
        &self,
        part: &mut api::Part,
        x: Option<api::Align>,
        y: Option<api::Align>,
    ) -> api::Result<api::Sketch> {
        self.edit(part, "align", |s| s.aligned([x, y]))
    }

    fn translate(&self, part: &mut api::Part, x: f64, y: f64) -> api::Result<api::Sketch> {
        self.edit(part, "translate", |s| s.translated(x, y))
    }

    /// Turns it about the plane's origin by `angle` degrees.
    fn rotate(&self, part: &mut api::Part, angle: f64) -> api::Result<api::Sketch> {
        self.edit(part, "rotate", |s| s.rotated(angle))
    }

    fn move_by(&self, part: &mut api::Part, location: &api::Location) -> api::Result<api::Sketch> {
        self.edit(part, "move_by", |s| s.moved(location))
    }

    /// Puts the same regions on another plane.
    fn place_on(&self, part: &mut api::Part, plane: &api::Plane) -> api::Result<api::Sketch> {
        self.edit(part, "place_on", |s| s.placed_on(plane))
    }

    /// Replaces it with a copy at each location, in the plane's coordinates, fused.
    fn place_at(
        &self,
        part: &mut api::Part,
        locations: Vec<api::Location>,
    ) -> api::Result<api::Sketch> {
        self.edit(part, "place_at", |s| s.placed_at(&locations))
    }

    /// Rounds each corner of its loops, where the curves either side meet at an angle, by an arc
    /// of `radius` touching both.
    fn fillet_corners(&self, part: &mut api::Part, radius: f64) -> api::Result<api::Sketch> {
        self.edit(part, "fillet_corners", |s| s.fillet_corners(radius))
    }

    /// Grows it by `distance`, with arcs at its corners, or shrinks it where `distance` is
    /// negative.
    fn offset(&self, part: &mut api::Part, distance: f64) -> api::Result<api::Sketch> {
        self.edit(part, "offset", |s| s.offset(distance))
    }

    /// Grows it by `distance`, or shrinks it where negative, with the corners it moves away from
    /// filled by `corners`: `Corners.Extend` runs a line on along each moved side to where the two
    /// meet.
    fn offset_with(
        &self,
        part: &mut api::Part,
        distance: f64,
        corners: api::Corners,
    ) -> api::Result<api::Sketch> {
        self.edit(part, "offset_with", |s| s.offset_with(distance, corners))
    }

    /// Replaces it with the band `width` wide along its outlines and holes, on the side asked for,
    /// its edge moved as `offset_with` moves it. Where the sketch shrunk by `width` leaves nothing,
    /// the band inside is the whole sketch.
    fn outline(
        &self,
        part: &mut api::Part,
        width: f64,
        side: api::OutlineSide,
        corners: api::Corners,
    ) -> api::Result<api::Sketch> {
        self.edit(part, "outline", |s| s.outline(width, side, corners))
    }

    /// Keeps the part on one side of the line through `through` along `direction`: its left for
    /// `Keep.Above`, its right for `Keep.Below`.
    fn split(
        &self,
        part: &mut api::Part,
        through: Point2,
        direction: Vector2,
        keep: api::Keep,
    ) -> api::Result<api::Sketch> {
        self.edit(part, "split", |s| s.split(through, direction, keep))
    }

    /// Adds the regions of `tool`, a sketch of `part`, which stays.
    fn fuse(&self, part: &mut api::Part, tool: &api::Sketch) -> api::Result<api::Sketch> {
        let tool = tool.sketch(part)?;
        self.edit(part, "fuse", |s| s.fuse(&tool))
    }

    /// Removes the regions of `tool`, a sketch of `part`, which stays.
    fn cut(&self, part: &mut api::Part, tool: &api::Sketch) -> api::Result<api::Sketch> {
        let tool = tool.sketch(part)?;
        self.edit(part, "cut", |s| s.cut(&tool))
    }

    /// Keeps only what is also in `tool`, a sketch of `part`, which stays.
    fn intersect(&self, part: &mut api::Part, tool: &api::Sketch) -> api::Result<api::Sketch> {
        let tool = tool.sketch(part)?;
        self.edit(part, "intersect", |s| s.intersect(&tool))
    }

    /// Adds the regions of each of `tools`, sketches of `part`, which stay.
    fn fuse_all(&self, part: &mut api::Part, tools: Vec<api::Sketch>) -> api::Result<api::Sketch> {
        let tools = tool_geometry(part, &tools)?;
        self.edit(part, "fuse_all", |s| s.fuse_all(&tools))
    }

    /// Removes the regions of each of `tools`, sketches of `part`, which stay.
    fn cut_all(&self, part: &mut api::Part, tools: Vec<api::Sketch>) -> api::Result<api::Sketch> {
        let tools = tool_geometry(part, &tools)?;
        self.edit(part, "cut_all", |s| s.cut_all(&tools))
    }

    /// Adds to `part` the solid each region sweeps carried `distance` along the plane's normal, or
    /// against it where negative, each a body. Returns each body with its faces on the sketch's
    /// plane, at the far end, and swept by its curves. The sketch stays.
    fn extrude(&self, part: &mut api::Part, distance: f64) -> api::Result<api::Extrusion> {
        self.extrude(part, distance)
    }

    /// Fuses the solid `extrude` would make to `target`, a body of `part`, in one edit. A region
    /// that would not touch `target` raises `InvalidArgumentError` naming it, and the part is
    /// unchanged. Returns the bodies made with their faces from the extrusion.
    fn extrude_add(
        &self,
        part: &mut api::Part,
        target: &api::Body,
        distance: f64,
    ) -> api::Result<api::Extrusion> {
        self.extrude_add(part, target, distance)
    }

    /// Cuts the solid `extrude` would make from `target`, a body of `part`, in one edit. A region
    /// that would remove nothing raises `InvalidArgumentError` naming it, and the part is
    /// unchanged. Returns the bodies left with their faces from the extrusion: a blind pocket's
    /// floor is among the end faces; a cut through has none.
    fn extrude_cut(
        &self,
        part: &mut api::Part,
        target: &api::Body,
        distance: f64,
    ) -> api::Result<api::Extrusion> {
        self.extrude_cut(part, target, distance)
    }

    /// Adds to `part` the sides of `extrude` without its caps, as sheets: one for each loop of
    /// each region.
    fn extrude_open(&self, part: &mut api::Part, distance: f64) -> api::Result<api::Made> {
        self.make(part, "extrude_open", |s| s.extrude_open(distance))
    }

    /// Adds to `part` a sheet for each region: the face of the plane it bounds, with its holes.
    fn face(&self, part: &mut api::Part) -> api::Result<api::Made> {
        self.make(part, "face", api::SketchGeometry::face)
    }

    /// Adds to `part` the solids of the regions carried `distance` each way along the plane's
    /// normal.
    fn extrude_both_ways(&self, part: &mut api::Part, distance: f64) -> api::Result<api::Made> {
        self.make(part, "extrude_both_ways", |s| s.extrude_both_ways(distance))
    }

    fn extrude_along(
        &self,
        part: &mut api::Part,
        direction: Vector3,
        distance: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "extrude_along", |s| {
            s.extrude_along(direction, distance)
        })
    }

    /// Adds to `part` the solids of `extrude` with their sides turned in by `angle` degrees about
    /// the sketch's plane, out where negative; holes widen where the outside narrows.
    fn extrude_tapered(
        &self,
        part: &mut api::Part,
        distance: f64,
        angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "extrude_tapered", |s| {
            s.extrude_tapered(distance, angle)
        })
    }

    /// As `extrude_tapered`, with each corner the sides move apart at filled by a cone about the
    /// sketch's normal with its apex at the corner, so each section is the sketch grown or shrunk
    /// with round corners.
    fn extrude_tapered_rounded(
        &self,
        part: &mut api::Part,
        distance: f64,
        angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "extrude_tapered_rounded", |s| {
            s.extrude_tapered_rounded(distance, angle)
        })
    }

    /// Adds to `part` the solids of the regions turned about the axis by `angle` degrees.
    fn revolve(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "revolve", |s| s.revolve(axis, angle))
    }

    /// Adds to `part` the faces of `revolve` other than the regions at the start and end of the
    /// turn, as sheets. All the way round, a region's sheets are closed.
    fn revolve_open(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "revolve_open", |s| s.revolve_open(axis, angle))
    }

    /// Adds to `part` the solids of the regions turned by `angle` degrees about an axis anywhere,
    /// as drawn on the XY plane with x out from the axis towards `start` and y along the axis.
    fn revolve_about(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        start: Vector3,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "revolve_about", |s| {
            s.revolve_about(axis, start, angle)
        })
    }

    /// Adds to `part` the solids of the regions turned about `axis`, which lies in the sketch's
    /// plane, while they advance `pitch` along it each turn, until they have advanced `height`. A
    /// negative pitch turns the other way, left-handed. The plane through the axis cuts the solid
    /// in the sketch, once each pitch. Each corner sweeps a helix, and each curve a helicoid face,
    /// or a cylinder face where it runs along the axis.
    fn sweep_helical(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        pitch: f64,
        height: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_helical", |s| {
            s.sweep_helical(axis, pitch, height)
        })
    }

    /// `sweep_helical`, with every point also moving in towards the axis as it advances, along a
    /// line `angle` degrees from the axis; out from it where `angle` is negative.
    fn sweep_helical_tapered(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        pitch: f64,
        height: f64,
        angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_helical_tapered", |s| {
            s.sweep_helical_tapered(axis, pitch, height, angle)
        })
    }

    /// Adds to `part` the faces of `sweep_helical` other than the sketch at its two ends, as
    /// sheets.
    fn sweep_helical_open(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        pitch: f64,
        height: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_helical_open", |s| {
            s.sweep_helical_open(axis, pitch, height)
        })
    }

    /// Adds to `part` the solids of the regions carried along the path, each piece of it in the
    /// frame its kind has: along a helix they keep their angle to its axis, along a tapered helix
    /// a Frenet frame carries them, and along a spline one that turns as little as it can. A
    /// `frame` carries them along every helix and spline in that frame instead; see `FrameMode`
    /// for where a Frenet frame along a spline is refused.
    fn sweep(
        &self,
        part: &mut api::Part,
        path: &api::Path,
        frame: Option<api::FrameMode>,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep", |s| match frame {
            Some(mode) => s.sweep_with(path, mode),
            None => s.sweep(path),
        })
    }

    /// Adds to `part` the faces of `sweep` other than its caps at the path's start and end, as
    /// sheets. Along a closed path a region's sheets are closed.
    fn sweep_open(
        &self,
        part: &mut api::Part,
        path: &api::Path,
        frame: Option<api::FrameMode>,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_open", |s| match frame {
            Some(mode) => s.sweep_open_with(path, mode),
            None => s.sweep_open(path),
        })
    }

    /// Adds to `part` the solids of the regions carried along the path without turning: each
    /// point of the sketch follows the path moved to start there. The path must keep rising along
    /// the sketch's normal or keep falling, even for a helix with a tilted axis.
    fn sweep_translated(&self, part: &mut api::Part, path: &api::Path) -> api::Result<api::Made> {
        self.make(part, "sweep_translated", |s| s.sweep_translated(path))
    }

    /// Adds to `part` the faces of `sweep_translated` other than the sketch at the path's start
    /// and end, as sheets.
    fn sweep_translated_open(
        &self,
        part: &mut api::Part,
        path: &api::Path,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_translated_open", |s| {
            s.sweep_translated_open(path)
        })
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

/// An extrusion edit and its resulting bodies with role-specific faces.
#[class(wraps = api::Extrusion, identity_copy)]
impl Extrusion {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// The resulting bodies with their start, end and wall faces.
    fn regions(&self) -> Vec<api::Extruded> {
        self.regions.clone()
    }
}

/// One body an extrusion made or changed, with its faces the extrusion made.
#[class(wraps = api::Extruded, identity_copy, list)]
impl Extruded {
    fn body(&self) -> api::Body {
        self.body
    }

    /// Its faces on the sketch's plane, where the extrusion starts.
    fn start_faces(&self) -> Vec<api::Face> {
        self.start_faces.clone()
    }

    /// Its faces where the extrusion ends.
    fn end_faces(&self) -> Vec<api::Face> {
        self.end_faces.clone()
    }

    /// Its faces the sketch's curves swept.
    fn walls(&self) -> Vec<api::Face> {
        self.walls.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        crate::printed::extruded(self)
    }

    #[bind(js_only)]
    fn toString(&self) -> String {
        crate::printed::extruded(self)
    }
}

/// Curves in a plane joined end to end into one open chain, which bounds no area, kept by a part
/// as construction geometry: a handle that names the chain in its part, edited and copied as a
/// `Sketch` is. The open builders sweep it into sheets.
#[class(wraps = api::Chain, identity_copy, eq, hash, list)]
impl Chain {
    /// The chain the curves make, joined end to end, added to `part`. Curves that close a loop or
    /// make more than one chain are refused.
    fn from_curves(part: &mut api::Part, curves: Vec<api::SketchCurve>) -> api::Result<api::Chain> {
        add_chain(part, api::ChainGeometry::from_curves(&curves))
    }

    /// The straight lines through the points in order, added to `part`.
    fn polyline(part: &mut api::Part, points: Vec<Point2>) -> api::Result<api::Chain> {
        add_chain(part, api::ChainGeometry::polyline(&points))
    }

    /// Its id, such as `Chain(1v1)`.
    fn debug_record_key(&self) -> api::VolatileRecordKey {
        self.debug_record_key()
    }

    /// Its identity in its part's history, such as `Chain#1@` and the history's key: edits that
    /// continue it keep it.
    fn stable_id(&self) -> String {
        self.stable_entity_id().to_string()
    }

    /// What this handle names in `part`, a later version of its part or a fork of it: none where
    /// it was removed.
    fn resolve(&self, part: &api::Part) -> api::Result<Vec<api::Chain>> {
        self.resolve(part)
    }

    fn plane(&self, part: &api::Part) -> api::Result<api::Plane> {
        Ok(*self.chain(part)?.plane())
    }

    /// The curves from the chain's start to its end.
    fn curves(&self, part: &api::Part) -> api::Result<Vec<api::SketchCurve>> {
        self.chain(part)?.curves()
    }

    /// A copy in `part`, with an id of its own.
    fn copy(&self, part: &mut api::Part) -> api::Result<api::Chain> {
        self.copy(part)
    }

    /// A copy of the chain of `part` in `to`, with an id of its own.
    fn copy_to(&self, part: &api::Part, to: &mut api::Part) -> api::Result<api::Chain> {
        self.copy_to(part, to)
    }

    fn translate(&self, part: &mut api::Part, x: f64, y: f64) -> api::Result<api::Chain> {
        self.edit(part, "translate", |c| c.translated(x, y))
    }

    /// Turns it about the plane's origin by `angle` degrees.
    fn rotate(&self, part: &mut api::Part, angle: f64) -> api::Result<api::Chain> {
        self.edit(part, "rotate", |c| c.rotated(angle))
    }

    fn move_by(&self, part: &mut api::Part, location: &api::Location) -> api::Result<api::Chain> {
        self.edit(part, "move_by", |c| c.moved(location))
    }

    /// Puts the same chain on another plane.
    fn place_on(&self, part: &mut api::Part, plane: &api::Plane) -> api::Result<api::Chain> {
        self.edit(part, "place_on", |c| c.placed_on(plane))
    }

    /// Adds to `part` the chain moved `distance` to its left, seen from the side the plane's
    /// normal points to, or to its right where `distance` is negative, with the gaps at the
    /// corners the moved curves part at filled by `corners` and nothing at its ends. The moved
    /// curves are cut where they cross, the parts nearer the chain than the distance are left out,
    /// and the rest join into chains that run its way, and into loops, each a sketch: none where
    /// nothing is left. The chain stays.
    fn offset(
        &self,
        part: &mut api::Part,
        distance: f64,
        corners: api::Corners,
    ) -> api::Result<api::ChainOffset> {
        self.offset(part, distance, corners, false)
    }

    /// `offset` to both sides at once, the two sides cut against each other. A distance that is
    /// not positive is refused.
    fn offset_both(
        &self,
        part: &mut api::Part,
        distance: f64,
        corners: api::Corners,
    ) -> api::Result<api::ChainOffset> {
        self.offset(part, distance, corners, true)
    }

    /// Adds to `part` the sheet the chain sweeps carried `distance` along the plane's normal.
    fn extrude_open(&self, part: &mut api::Part, distance: f64) -> api::Result<api::Made> {
        self.make(part, "extrude_open", |c| c.extrude_open(distance))
    }

    /// Adds to `part` the sheet the chain sweeps turned about the axis by `angle` degrees.
    fn revolve_open(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "revolve_open", |c| c.revolve_open(axis, angle))
    }

    /// Adds to `part` the sheet the chain sweeps turned about `axis`, which lies in the chain's
    /// plane, while it advances `pitch` along it each turn, until it has advanced `height`.
    fn sweep_helical_open(
        &self,
        part: &mut api::Part,
        axis: &api::Axis,
        pitch: f64,
        height: f64,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_helical_open", |c| {
            c.sweep_helical_open(axis, pitch, height)
        })
    }

    /// Adds to `part` the sheet the chain sweeps carried along the path, in the frames
    /// `Sketch.sweep` uses, or in `frame` along every helix and spline.
    fn sweep_open(
        &self,
        part: &mut api::Part,
        path: &api::Path,
        frame: Option<api::FrameMode>,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_open", |c| match frame {
            Some(mode) => c.sweep_open_with(path, mode),
            None => c.sweep_open(path),
        })
    }

    /// Adds to `part` the sheet the chain sweeps along the path without turning: each point of
    /// the chain follows the path moved to start there. The path must keep rising along the
    /// chain's normal or keep falling, even for a helix with a tilted axis.
    fn sweep_translated_open(
        &self,
        part: &mut api::Part,
        path: &api::Path,
    ) -> api::Result<api::Made> {
        self.make(part, "sweep_translated_open", |c| {
            c.sweep_translated_open(path)
        })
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

/// What a chain's offset added to its part: the parts that join into open chains, and those that
/// join into loops.
#[class(wraps = api::ChainOffset, identity_copy)]
impl ChainOffset {
    fn changes(&self) -> api::Changes {
        self.changes.clone()
    }

    /// The open chains, each running the way the chain offset does.
    fn chains(&self) -> Vec<api::Chain> {
        self.chains.clone()
    }

    /// A sketch for each loop, its curves running the way the chain offset does.
    fn loops(&self) -> Vec<api::Sketch> {
        self.loops.clone()
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        format!(
            "ChainOffset(chains={}, loops={})",
            self.chains.len(),
            self.loops.len()
        )
    }
}

/// The parts of the curves at least `distance` from every curve of the chains, chains of `part`:
/// each curve is cut where it crosses itself or another and where it passes that distance from a
/// chain, and the parts nearer a chain are left out. The curves are in the chains' plane's
/// coordinates.
#[function]
fn trim_offsets(
    part: &api::Part,
    curves: Vec<api::SketchCurve>,
    chains: Vec<api::Chain>,
    distance: f64,
) -> api::Result<Vec<api::SketchCurve>> {
    let chains = chains
        .iter()
        .map(|c| c.chain(part))
        .collect::<api::Result<Vec<_>>>()?;
    api::trim_offsets(&curves, &chains, distance)
}

/// How an offset fills the corners its outline moves away from: an arc about the corner, or two
/// lines on along the moved sides to where they meet.
#[enumeration(wraps = api::Corners)]
pub enum Corners {
    Round,
    Extend,
}

/// How a sweep's frame turns about the path's tangent along a helix or a spline: `Frenet` keeps
/// its angle to the path's principal normal, and `RotationMinimizing` turns as little as it can.
/// A `Frenet` sweep along a spline is refused where the spline may straighten, or where its frame
/// may turn the sketch round the path faster than along it; the error names the place.
#[enumeration(wraps = api::FrameMode)]
pub enum FrameMode {
    Frenet,
    RotationMinimizing,
}

/// Which side of its outlines and holes `Sketch.outline` puts the band on; `Both` puts the width
/// on each side.
#[enumeration(wraps = api::OutlineSide)]
pub enum OutlineSide {
    Inside,
    Outside,
    Both,
}
