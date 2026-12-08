/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

impl Batch<'_> {
    /// Adds a placed curve: its curve, and for a curve on a surface that surface too, as
    /// [`add_free_curve`](Self::add_free_curve) or [`add_surface`](Self::add_surface) and
    /// [`add_surface_curve_at_depth`](Self::add_surface_curve_at_depth) do. Gives the curve's
    /// reference with the placement to give an edge on it.
    ///
    /// # Errors
    ///
    /// As those methods.
    pub fn add_placed_curve(
        &mut self,
        curve: &crate::geometry::SpaceCurve,
    ) -> Result<
        (
            BatchRef<StoredCurve>,
            golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        ),
        OperationError,
    > {
        match curve {
            crate::geometry::SpaceCurve::Free(curve) => {
                Ok((self.add_free_curve(curve.geometry.clone())?, curve.isometry))
            }
            crate::geometry::SpaceCurve::OnSurface {
                surface,
                pcurve,
                depth,
                ..
            } => {
                let support = self.add_surface(surface.geometry.clone())?;
                let curve = self.add_surface_curve_at_depth(support, pcurve.clone(), *depth)?;
                Ok((curve, surface.isometry))
            }
        }
    }

    /// Adds a placed curve on a surface the batch already names, `surface`, as
    /// [`add_surface_curve_at_depth`](Self::add_surface_curve_at_depth) does. Gives the curve's
    /// reference with the placement to give an edge on it.
    ///
    /// # Errors
    ///
    /// [`OperationError::MismatchedCurveSupport`] where `curve` does not lie on `surface`'s record
    /// (the same [`Arc`]), and the errors of
    /// [`add_surface_curve_at_depth`](Self::add_surface_curve_at_depth).
    pub fn add_placed_curve_with_surface(
        &mut self,
        curve: &crate::geometry::SpaceCurve,
        surface: BatchRef<Surface>,
    ) -> Result<
        (
            BatchRef<StoredCurve>,
            golf_spaces::Rigid<crate::geometry::Isometry<3>>,
        ),
        OperationError,
    > {
        self.submitted = true;
        let shape = match self.surface_input(surface) {
            Ok(shape) => shape,
            Err(error) => return self.operation.fail(error),
        };
        let crate::geometry::SpaceCurve::OnSurface {
            surface: support,
            pcurve,
            depth,
            ..
        } = curve
        else {
            return self.operation.fail(OperationError::MismatchedCurveSupport);
        };
        if !Arc::ptr_eq(&support.geometry, shape) {
            return self.operation.fail(OperationError::MismatchedCurveSupport);
        }
        let curve = self.add_surface_curve_at_depth(surface, pcurve.clone(), *depth)?;
        Ok((curve, support.isometry))
    }

    /// Adds an edge on a placed curve, as [`add_placed_curve`](Self::add_placed_curve) and
    /// [`add_edge`](Self::add_edge) do.
    ///
    /// # Errors
    ///
    /// As those methods.
    pub fn add_placed_edge(
        &mut self,
        curve: &crate::geometry::SpaceCurve,
        range: (Umm, Umm),
        ends: [BatchRef<Vertex>; 2],
        tolerance: f64,
    ) -> Result<BatchRef<Edge>, OperationError> {
        let (curve, placement) = self.add_placed_curve(curve)?;
        self.add_edge(curve, placement, range, ends, tolerance)
    }

    /// Adds a face on a placed surface, as [`add_surface`](Self::add_surface) and
    /// [`add_face`](Self::add_face) do.
    ///
    /// # Errors
    ///
    /// As those methods.
    pub fn add_placed_face(
        &mut self,
        surface: &crate::geometry::Placed<Surface>,
        same_sense: bool,
        loops: Vec<Vec<Coedge<BatchRef<Edge>>>>,
        tolerance: f64,
    ) -> Result<BatchRef<Face>, OperationError> {
        let reference = self.add_surface(surface.geometry.clone())?;
        self.add_face(reference, surface.isometry, same_sense, loops, tolerance)
    }
}

impl Operation {
    /// Raises polyline edge tolerances to their distance from the face's surface.
    /// Corners bound the gap on planes; distances to other surfaces are sampled.
    pub fn raise_polyline_gaps(&mut self, face: FaceKey) -> Result<ChangeMap, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let face = part.face(face)?;
            let surface = face.owned_surface_local();
            let reason = match surface.as_geometry() {
                Surface::Plane(_) => crate::part::Reason::Gap,
                _ => crate::part::Reason::Sampled,
            };
            let gaps = if matches!(*surface.as_geometry(), Surface::Mesh(_)) {
                Vec::new()
            } else {
                face.edges()?
                    .iter()
                    .map(|&key| {
                        let edge = part.edge_record(key)?;
                        let gap = polyline_gap(edge.curve_local(), edge.range(), &surface)
                            .transpose()
                            .map_err(|points| OperationError::RecordAt {
                                part: part.key(),
                                source: crate::part::PartError::Unprojected { edge: key, points },
                            })?;
                        Ok(gap.map(|gap| (key, gap)))
                    })
                    .collect::<Result<Vec<_>, OperationError>>()?
                    .into_iter()
                    .flatten()
                    .collect()
            };
            let mut batch = operation.batch()?;
            gaps.into_iter().try_for_each(|(key, gap)| {
                let edge = batch.edge(key)?;
                batch.raise_edge_tolerance(edge, gap, reason)
            })?;
            Ok(batch.materialize()?.changes().clone())
        })
    }
}

fn polyline_gap(
    curve: crate::geometry::SpaceCurveRef<'_>,
    (from, to): (Umm, Umm),
    surface: &crate::geometry::Placed<Surface>,
) -> Option<Result<f64, usize>> {
    let crate::geometry::SpaceCurveRef::Free(placed) = curve else {
        return None;
    };
    let crate::geometry::Curve::Polyline(line) = placed.as_geometry() else {
        return None;
    };
    let corners = line.corners();
    let samples = [from.0, to.0]
        .into_iter()
        .chain(corners.iter().copied().filter(|&t| t > from.0 && t < to.0))
        .chain(
            corners
                .windows(2)
                .map(|pair| (pair[0] + pair[1]) / 2.)
                .filter(|&t| t > from.0 && t < to.0),
        );
    let (gap, failed) = samples.fold((0., 0), |(gap, failed), t| {
        let point = surface
            .isometry
            .inverse_transform_point(curve.point(Umm(t)));
        match surface.geometry.project(&point, None) {
            Ok(uv) => (
                f64::max(gap, (surface.geometry.point(uv) - point).length()),
                failed,
            ),
            Err(_) => (gap, failed + 1),
        }
    });
    Some(match failed {
        0 => Ok(gap),
        failed => Err(failed),
    })
}
