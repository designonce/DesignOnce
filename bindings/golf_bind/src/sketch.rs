/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Point2;
use golf::modelling_api::Vector2;
use golf::modelling_api::Vector3;
use golf_bind_macro::class;
use golf_bind_macro::enumeration;
use golf_bind_macro::function;

use crate::api;

/// A Frenet frame where `frenet`, and otherwise one that turns as little as it can.
fn frame_mode(frenet: bool) -> api::FrameMode {
    match frenet {
        true => api::FrameMode::Frenet,
        false => api::FrameMode::RotationMinimizing,
    }
}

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

/// Closed regions in a plane, bounded by curves.
#[class(wraps = api::Sketch, list)]
impl Sketch {
    /// The regions the curves bound.
    fn from_curves(curves: Vec<api::SketchCurve>) -> api::Result<api::Sketch> {
        api::Sketch::from_curves(&curves)
    }

    fn polygon(corners: Vec<Point2>) -> api::Result<api::Sketch> {
        api::Sketch::polygon(&corners)
    }

    /// A rectangle centred on the origin.
    fn rectangle(width: f64, height: f64) -> api::Result<api::Sketch> {
        api::Sketch::rectangle(width, height)
    }

    fn rounded_rectangle(width: f64, height: f64, radius: f64) -> api::Result<api::Sketch> {
        api::Sketch::rounded_rectangle(width, height, radius)
    }

    fn circle(radius: f64) -> api::Result<api::Sketch> {
        api::Sketch::circle(radius)
    }

    /// The polygon of `sides` sides with its corners `radius` from the origin.
    fn regular_polygon(radius: f64, sides: usize) -> api::Result<api::Sketch> {
        api::Sketch::regular_polygon(radius, sides)
    }

    /// A slot whose end centres are `centre_distance` apart.
    fn slot(centre_distance: f64, width: f64) -> api::Result<api::Sketch> {
        api::Sketch::slot(centre_distance, width)
    }

    /// A slot `length` long overall.
    fn slot_overall(length: f64, width: f64) -> api::Result<api::Sketch> {
        api::Sketch::slot_overall(length, width)
    }

    fn trapezoid(
        width: f64,
        height: f64,
        left_angle: f64,
        right_angle: f64,
    ) -> api::Result<api::Sketch> {
        api::Sketch::trapezoid(width, height, left_angle, right_angle)
    }

    fn plane(&self) -> api::Plane {
        *self.plane()
    }

    fn curves(&self) -> api::Result<Vec<api::SketchCurve>> {
        self.curves()
    }

    /// The box round the curves in the plane's coordinates: its lowest and highest corners.
    fn bounds(&self) -> api::Result<(Point2, Point2)> {
        let (lo, hi) = self.bounds()?;
        Ok((Point2::from(lo), Point2::from(hi)))
    }

    fn area(&self) -> f64 {
        self.area()
    }

    /// Moved so that its bounds are placed against the plane's origin as asked, along x and y.
    fn aligned(&self, x: Option<api::Align>, y: Option<api::Align>) -> api::Result<api::Sketch> {
        self.aligned([x, y])
    }

    fn translated(&self, x: f64, y: f64) -> api::Result<api::Sketch> {
        self.translated(x, y)
    }

    /// Turned about the plane's origin by `angle` degrees.
    fn rotated(&self, angle: f64) -> api::Result<api::Sketch> {
        self.rotated(angle)
    }

    fn moved(&self, location: &api::Location) -> api::Result<api::Sketch> {
        self.moved(location)
    }

    /// The same regions, on another plane.
    fn placed_on(&self, plane: &api::Plane) -> api::Result<api::Sketch> {
        self.placed_on(plane)
    }

    /// A copy at each location, in the plane's coordinates, fused.
    fn placed_at(&self, locations: Vec<api::Location>) -> api::Result<api::Sketch> {
        self.placed_at(&locations)
    }

    /// Each corner of its loops, where the curves either side meet at an angle, rounded by an arc
    /// of `radius` touching both.
    fn fillet_corners(&self, radius: f64) -> api::Result<api::Sketch> {
        self.fillet_corners(radius)
    }

    /// Grown by `distance`, with arcs at its corners, or shrunk where `distance` is negative.
    fn offset(&self, distance: f64) -> api::Result<api::Sketch> {
        self.offset(distance)
    }

    /// Grown by `distance`, or shrunk where it is negative, with the corners it moves away from
    /// filled by `corners`: `Corners.Extend` runs a line on along each moved side to where the two
    /// meet.
    fn offset_with(&self, distance: f64, corners: api::Corners) -> api::Result<api::Sketch> {
        self.offset_with(distance, corners)
    }

    /// The band `width` wide along its outlines and holes, on the side asked for, its edge moved
    /// as `offset_with` moves it. Where the sketch shrunk by `width` leaves nothing, the band
    /// inside is the whole sketch.
    fn outline(
        &self,
        width: f64,
        side: api::OutlineSide,
        corners: api::Corners,
    ) -> api::Result<api::Sketch> {
        self.outline(width, side, corners)
    }

    /// The part on one side of the line through `through` along `direction`: its left for
    /// `Keep.Above`, its right for `Keep.Below`.
    fn split(
        &self,
        through: Point2,
        direction: Vector2,
        keep: api::Keep,
    ) -> api::Result<api::Sketch> {
        self.split(through, direction, keep)
    }

    fn fuse(&self, other: &api::Sketch) -> api::Result<api::Sketch> {
        self.fuse(other)
    }

    fn cut(&self, other: &api::Sketch) -> api::Result<api::Sketch> {
        self.cut(other)
    }

    #[bind(operator = "&")]
    fn intersect(&self, other: &api::Sketch) -> api::Result<api::Sketch> {
        self.intersect(other)
    }

    #[bind(operator = "+")]
    fn fuse_all(&self, others: Vec<api::Sketch>) -> api::Result<api::Sketch> {
        self.fuse_all(&others)
    }

    #[bind(operator = "-")]
    fn cut_all(&self, others: Vec<api::Sketch>) -> api::Result<api::Sketch> {
        self.cut_all(&others)
    }

    /// The regions carried `distance` along the plane's normal.
    fn extrude(&self, distance: f64) -> api::Result<api::Part> {
        self.extrude(distance)
    }

    /// The sides of `extrude` without its caps, as sheets: one for each loop of each region,
    /// gathered into one part, not fused.
    fn extrude_open(&self, distance: f64) -> api::Result<api::Part> {
        self.extrude_open(distance)
    }

    /// A sheet for each region: the face of the plane it bounds, with its holes. The sheets are
    /// gathered into one part, not fused.
    fn face(&self) -> api::Result<api::Part> {
        self.face()
    }

    /// The regions carried `distance` each way along the plane's normal.
    fn extrude_both_ways(&self, distance: f64) -> api::Result<api::Part> {
        self.extrude_both_ways(distance)
    }

    fn extrude_along(&self, direction: Vector3, distance: f64) -> api::Result<api::Part> {
        self.extrude_along(direction, distance)
    }

    /// Extruded with its sides turned in by `angle` degrees about the sketch's plane, out where
    /// negative; holes widen where the outside narrows.
    fn extrude_tapered(&self, distance: f64, angle: f64) -> api::Result<api::Part> {
        self.extrude_tapered(distance, angle)
    }

    /// As `extrude_tapered`, with each corner the sides move apart at filled by a cone about the
    /// sketch's normal with its apex at the corner, so each section is the sketch grown or shrunk
    /// with round corners.
    fn extrude_tapered_rounded(&self, distance: f64, angle: f64) -> api::Result<api::Part> {
        self.extrude_tapered_rounded(distance, angle)
    }

    /// The regions turned about the axis by `angle` degrees.
    fn revolve(
        &self,
        axis: &api::Axis,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Part> {
        self.revolve(axis, angle)
    }

    /// The faces of `revolve` other than the regions at the start and end of the turn, as sheets
    /// gathered into one part. All the way round, a region's sheets are closed.
    fn revolve_open(
        &self,
        axis: &api::Axis,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Part> {
        self.revolve_open(axis, angle)
    }

    /// The regions turned by `angle` degrees about an axis anywhere, as drawn on the XY plane
    /// with x out from the axis towards `start` and y along the axis.
    fn revolve_about(
        &self,
        axis: &api::Axis,
        start: Vector3,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Part> {
        self.revolve_about(axis, start, angle)
    }

    /// The regions carried along the path, by a Frenet frame where `frenet`, and otherwise by one
    /// that turns as little as it can.
    fn sweep(
        &self,
        path: &api::Path,
        #[bind(default = false)] frenet: bool,
    ) -> api::Result<api::Part> {
        self.sweep_with(path, frame_mode(frenet))
    }

    /// The faces of `sweep` other than its caps at the path's start and end, as sheets gathered
    /// into one part. Along a closed path a region's sheets are closed.
    fn sweep_open(
        &self,
        path: &api::Path,
        #[bind(default = false)] frenet: bool,
    ) -> api::Result<api::Part> {
        self.sweep_open_with(path, frame_mode(frenet))
    }

    /// The regions carried along the path without turning: each point of the sketch follows the
    /// path moved to start there. The path must keep rising along the sketch's normal, or keep
    /// falling; a helix is not supported.
    fn sweep_translated(&self, path: &api::Path) -> api::Result<api::Part> {
        self.sweep_translated(path)
    }

    /// The faces of `sweep_translated` other than the sketch at the path's start and end, as
    /// sheets gathered into one part.
    fn sweep_translated_open(&self, path: &api::Path) -> api::Result<api::Part> {
        self.sweep_translated_open(path)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let plane = self.plane();
        format!(
            "Sketch(area={}, origin={:?}, normal={:?})",
            self.area(),
            plane.origin().to_array(),
            plane.z_dir().to_array()
        )
    }
}

/// Curves in a plane joined end to end into one open chain, which bounds no area: a profile the
/// open builders sweep into a sheet.
#[class(wraps = api::Chain, list)]
impl Chain {
    /// The chain the curves make, joined end to end. Curves that close a loop or make more than
    /// one chain are refused.
    fn from_curves(curves: Vec<api::SketchCurve>) -> api::Result<api::Chain> {
        api::Chain::from_curves(&curves)
    }

    /// The straight lines through the points in order.
    fn polyline(points: Vec<Point2>) -> api::Result<api::Chain> {
        api::Chain::polyline(&points)
    }

    fn plane(&self) -> api::Plane {
        *self.plane()
    }

    /// The curves from the chain's start to its end.
    fn curves(&self) -> api::Result<Vec<api::SketchCurve>> {
        self.curves()
    }

    fn translated(&self, x: f64, y: f64) -> api::Result<api::Chain> {
        self.translated(x, y)
    }

    /// Turned about the plane's origin by `angle` degrees.
    fn rotated(&self, angle: f64) -> api::Result<api::Chain> {
        self.rotated(angle)
    }

    fn moved(&self, location: &api::Location) -> api::Result<api::Chain> {
        self.moved(location)
    }

    /// The same chain, on another plane.
    fn placed_on(&self, plane: &api::Plane) -> api::Result<api::Chain> {
        self.placed_on(plane)
    }

    /// Moved `distance` to its left, seen from the side the plane's normal points to, or to its
    /// right where `distance` is negative, with the gaps at the corners the moved curves part at
    /// filled by `corners` and nothing at its ends. The moved curves are cut where they cross,
    /// the parts nearer the chain than the distance are left out, and the rest join into chains
    /// that run its way, and into loops, each a sketch: none where nothing is left.
    fn offset(&self, distance: f64, corners: api::Corners) -> api::Result<api::ChainOffset> {
        self.offset(distance, corners)
    }

    /// `offset` to both sides at once, the two sides cut against each other. A distance that is
    /// not positive is refused.
    fn offset_both(&self, distance: f64, corners: api::Corners) -> api::Result<api::ChainOffset> {
        self.offset_both(distance, corners)
    }

    /// The sheet the chain sweeps carried `distance` along the plane's normal.
    fn extrude_open(&self, distance: f64) -> api::Result<api::Part> {
        self.extrude_open(distance)
    }

    /// The sheet the chain sweeps turned about the axis by `angle` degrees.
    fn revolve_open(
        &self,
        axis: &api::Axis,
        #[bind(default = 360.)] angle: f64,
    ) -> api::Result<api::Part> {
        self.revolve_open(axis, angle)
    }

    /// The sheet the chain sweeps carried along the path, by a Frenet frame where `frenet`, and
    /// otherwise by one that turns as little as it can.
    fn sweep_open(
        &self,
        path: &api::Path,
        #[bind(default = false)] frenet: bool,
    ) -> api::Result<api::Part> {
        self.sweep_open_with(path, frame_mode(frenet))
    }

    /// The sheet the chain sweeps along the path without turning: each point of the chain follows
    /// the path moved to start there. The path must keep rising along the chain's normal, or keep
    /// falling; a helix is not supported.
    fn sweep_translated_open(&self, path: &api::Path) -> api::Result<api::Part> {
        self.sweep_translated_open(path)
    }

    #[bind(repr)]
    fn repr(&self) -> String {
        let plane = self.plane();
        format!(
            "Chain(curves={}, origin={:?}, normal={:?})",
            self.curves().map_or(0, |c| c.len()),
            plane.origin().to_array(),
            plane.z_dir().to_array()
        )
    }
}

/// What a chain's offset leaves: the parts that join into open chains, and those that join into
/// loops.
#[class(wraps = api::ChainOffset)]
impl ChainOffset {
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

/// The parts of the curves at least `distance` from every curve of the chains: each curve is cut
/// where it crosses itself or another and where it passes that distance from a chain, and the
/// parts nearer a chain are left out. The curves are in the chains' plane's coordinates.
#[function]
fn trim_offsets(
    curves: Vec<api::SketchCurve>,
    chains: Vec<api::Chain>,
    distance: f64,
) -> api::Result<Vec<api::SketchCurve>> {
    api::trim_offsets(&curves, &chains, distance)
}

/// How an offset fills the corners its outline moves away from: an arc about the corner, or two
/// lines on along the moved sides to where they meet.
#[enumeration(wraps = api::Corners)]
pub enum Corners {
    Round,
    Extend,
}

/// Which side of its outlines and holes `Sketch.outline` puts the band on; `Both` puts the width
/// on each side.
#[enumeration(wraps = api::OutlineSide)]
pub enum OutlineSide {
    Inside,
    Outside,
    Both,
}
