/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Planar faces bounded by a sketch region's loops: the caps of an extrusion, and a face made from
//! a region.

use std::sync::Arc;

use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Operation;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Point2;
use golf_spaces::Point3;

use crate::OpError;
use crate::orient;

pub(crate) type VertexKey = BatchRef<golf_core::geometry::Vertex>;
pub(crate) type EdgeKey = BatchRef<golf_core::geometry::Edge>;
pub(crate) type Coedge = golf_core::geometry::Coedge<EdgeKey>;
pub(crate) type FaceKey = BatchRef<golf_core::geometry::Face>;

/// Whether a builder closes its result with faces across its profile's ends, making a body, or
/// leaves them open, making sheets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caps {
    On,
    Off,
}

/// The faces a builder made across its profile where the sweep starts and where it ends.
pub(crate) type EndFaces = [Vec<golf_core::part::FaceKey>; 2];

/// Builds into one batch of `operation` with `build`, which returns the faces it made across the
/// profile at the start and at the end, and returns those faces' keys in the result.
pub(crate) fn build_ends(
    operation: &mut Operation,
    build: impl FnOnce(&mut Batch<'_>) -> Result<[Vec<FaceKey>; 2], OpError>,
) -> Result<EndFaces, OpError> {
    let mut edit = operation.batch()?;
    let ends = build(&mut edit)?;
    let result = edit.materialize()?;
    let [start, end] = ends.map(|faces| {
        faces
            .into_iter()
            .map(|f| result.face(f))
            .collect::<Result<Vec<_>, _>>()
    });
    Ok([start?, end?])
}

/// A body of one open shell of `faces`, which a chain sweeps, and the chain's caps: none.
pub(crate) fn chain_body(
    edit: &mut Batch<'_>,
    faces: Vec<FaceKey>,
) -> Result<[Vec<FaceKey>; 2], OpError> {
    let bounding = edit.add_shell(faces)?;
    edit.add_body(bounding, Vec::new(), None)?;
    Ok([Vec::new(), Vec::new()])
}

/// The corners of `wire`, where each curve starts as the wire runs, and for an open wire also
/// where its last curve ends.
pub(crate) fn corner_points(wire: &Wire) -> Vec<Point2> {
    let last = wire.curves.last().filter(|_| !wire.closed);
    wire.curves
        .iter()
        .map(|c| c.ends()[0])
        .chain(last.map(|c| c.ends()[1]))
        .collect()
}

/// The tolerance of each corner of `wire` as [`corner_points`] gives them: the gap the sketch's
/// join left there, and at least the base tolerance.
pub(crate) fn corner_tolerances(wire: &Wire) -> Vec<f64> {
    let end = (!wire.closed).then_some(0.);
    wire.gaps()
        .into_iter()
        .chain(end)
        .map(|gap| BASE_TOLERANCE.max(gap))
        .collect()
}

/// A vertex at each corner of `wire` from [`corner_points`], at the point `at` gives for it, with
/// the corner's tolerance from [`corner_tolerances`].
pub(crate) fn corners(
    edit: &mut Batch<'_>,
    wire: &Wire,
    tolerances: &[f64],
    at: impl Fn(Point2) -> Point3,
) -> Result<Vec<VertexKey>, OpError> {
    corner_points(wire)
        .into_iter()
        .zip(tolerances)
        .map(|(p, &tolerance)| Ok(edit.add_vertex(at(p), tolerance)?))
        .collect()
}

/// The corners where curve `j` of a wire starts and ends, in the curve's own direction, from the
/// wire's corners as [`corners`] makes them.
pub(crate) fn curve_ends(corners: &[VertexKey], j: usize, c: &WireCurve) -> [VertexKey; 2] {
    let (s, t) = (corners[j], corners[(j + 1) % corners.len()]);
    match c.reversed {
        false => [s, t],
        true => [t, s],
    }
}

/// A plane that holds a region's loops, in the region's coordinates.
pub(crate) struct Cap {
    surface: Arc<Placed<Surface>>,
    key: BatchRef<Surface>,
}

impl Cap {
    /// The plane `plane` places, its x and y the region's, added to the batch.
    pub(crate) fn new(
        edit: &mut Batch<'_>,
        plane: golf_spaces::Rigid<Isometry<3>>,
    ) -> Result<Self, OpError> {
        let surface = orient::plane(plane);
        let key = edit.add_surface(surface.geometry.clone())?;
        Ok(Self { surface, key })
    }

    /// The edge along wire curve `c` on the plane, between `ends` in the curve's direction.
    pub(crate) fn edge(
        &self,
        edit: &mut Batch<'_>,
        c: &WireCurve,
        ends: [VertexKey; 2],
    ) -> Result<EdgeKey, OpError> {
        let curve = SpaceCurve::on_surface(self.surface.clone(), c.pcurve.clone())?;
        let (curve, placement) = edit.add_placed_curve_with_surface(&curve, self.key)?;
        Ok(edit.add_edge(
            curve,
            placement,
            (Umm(0.), Umm(c.pcurve.span())),
            ends,
            BASE_TOLERANCE,
        )?)
    }

    /// The face of the plane inside `loops`, given in a region's directions: the outer loop
    /// anticlockwise about the plane's normal and the holes clockwise. The face's normal is the
    /// plane's where `up`, and against it otherwise.
    pub(crate) fn face(
        &self,
        edit: &mut Batch<'_>,
        loops: Vec<Vec<Coedge>>,
        up: bool,
    ) -> Result<BatchRef<golf_core::geometry::Face>, OpError> {
        let loops = match up {
            true => loops,
            false => loops.into_iter().map(orient::reversed).collect(),
        };
        Ok(edit.add_face(self.key, self.surface.isometry, up, loops, BASE_TOLERANCE)?)
    }
}
