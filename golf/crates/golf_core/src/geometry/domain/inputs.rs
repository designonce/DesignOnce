/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use golf_spaces::Point3;

use crate::geometry::DomainEdge;
use crate::geometry::DomainError;
use crate::geometry::DomainOptions;
use crate::geometry::Face;
use crate::geometry::FaceDomain;
use crate::geometry::FacetDomain;
use crate::geometry::FitOptions;
use crate::geometry::ParametricDomain;
use crate::geometry::Placed;
use crate::geometry::PlacedRef;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Surface;
use crate::geometry::Umm;
use crate::geometry::domain::build::UseFit;
use crate::geometry::edge_id;
use crate::geometry::precision::CoedgePrecision;
use crate::geometry::precision::measure_coedge;
use crate::geometry::vertex_id;

/// The domain of `face`, writing to `fits` a row for each loop with each use's
/// [`crate::geometry::domain::build::UseFit`] where its pcurve was fitted, as far as fitting went.
pub(in crate::geometry) fn compute_domain_and_fits(
    face: &Face,
    fits: &mut Vec<Vec<Option<UseFit>>>,
) -> Result<FaceDomain, DomainError> {
    let placed = face.surface_local();
    let surface = placed.as_ref();
    if let Surface::Mesh(patch) = surface.geometry {
        return facet_domain(face, surface, patch).map(FaceDomain::Facets);
    }
    let mut slack = face.tolerance;
    // Each edge's curve made free once, for all its uses: a seam's uses then share one fit.
    let mut synthesized = Vec::new();
    let mut made_for = HashMap::new();
    let mut lent = Vec::new();
    let mut loops = Vec::with_capacity(face.loops.len());
    for boundary in &face.loops {
        let mut row = Vec::with_capacity(boundary.len());
        for coedge in boundary {
            let edge = &coedge.edge;
            let curve = edge.curve_local();
            let known = known_pcurve(coedge, surface);
            let view = if known.is_some() {
                None
            } else if let Some(&made) = made_for.get(&edge.key) {
                lent.push((loops.len(), row.len(), made));
                None
            } else {
                match curve.as_free() {
                    Some((Cow::Borrowed(curve), placement)) => {
                        Some(Placed::borrowing(curve, placement))
                    }
                    Some((Cow::Owned(curve), placement)) => {
                        synthesized.push((curve, placement));
                        made_for.insert(edge.key, synthesized.len() - 1);
                        lent.push((loops.len(), row.len(), synthesized.len() - 1));
                        None
                    }
                    None => None,
                }
            };
            let vertex_tolerance = edge.ends[0].tolerance.max(edge.ends[1].tolerance);
            slack = slack.max(face.tolerance + edge.tolerance + vertex_tolerance);
            row.push(DomainEdge {
                edge: edge_id(edge.key),
                view,
                reversed: coedge.reversed,
                range: edge.range,
                ends: edge.ends().map(vertex_id),
                known,
                tolerance: edge.tolerance,
                points: Some(edge.vertex_positions_local()),
            });
        }
        loops.push(row);
    }
    for &(row, index, made) in &lent {
        let (curve, placement) = &synthesized[made];
        loops[row][index].view = Some(Placed::borrowing(curve, *placement));
    }
    let options = DomainOptions {
        fit: FitOptions {
            surface_tolerance: face.tolerance,
            keep_best: true,
            ..FitOptions::default()
        },
        tolerance: slack,
    };
    let (domain, report) = crate::geometry::domain::build::face_domain_and_fits(
        surface.geometry,
        &surface.isometry,
        face.same_sense,
        &loops,
        &options,
        Some(fits),
    )?;
    Ok(FaceDomain::Parametric(ParametricDomain {
        domain: Arc::new(domain),
        report,
    }))
}

/// Each coedge's precision values for `face`, one row for each loop in the record's order: from
/// `fits` where the domain fitted the coedge's pcurve, otherwise measured by
/// [`crate::geometry::precision::measure_coedge`]. A face on a mesh has none measured.
pub(in crate::geometry) fn face_precision(
    face: &Face,
    fits: &[Vec<Option<UseFit>>],
) -> Vec<Vec<CoedgePrecision>> {
    let placed = face.surface_local();
    let surface = placed.as_ref();
    let mesh = matches!(surface.geometry, Surface::Mesh(_));
    face.loops
        .iter()
        .enumerate()
        .map(|(l, boundary)| {
            boundary
                .iter()
                .enumerate()
                .map(|(i, coedge)| {
                    if mesh {
                        return CoedgePrecision::UNKNOWN;
                    }
                    let edge = &coedge.edge;
                    let fit = fits.get(l).and_then(|row| row.get(i)).copied().flatten();
                    match fit {
                        Some(UseFit {
                            curve_to_surface: Some(gap),
                            strip,
                        }) => CoedgePrecision {
                            pcurve_to_curve: strip.map(|(gap, _)| gap),
                            curve_to_surface: Some(gap),
                            strip: strip.map(|(_, area)| area),
                            measured: true,
                        },
                        Some(UseFit {
                            curve_to_surface: None,
                            strip,
                        }) => CoedgePrecision {
                            pcurve_to_curve: strip.map(|(gap, _)| gap),
                            strip: strip.map(|(_, area)| area),
                            ..measure_coedge(edge.curve_local(), edge.range, surface, None)
                        },
                        None => {
                            let known = known_pcurve(coedge, surface);
                            measure_coedge(edge.curve_local(), edge.range, surface, known)
                        }
                    }
                })
                .collect()
        })
        .collect()
}

/// The pcurve `coedge` has on `surface` without fitting: its own, or else its edge's where the
/// edge's curve is built on the same placed surface.
fn known_pcurve<'a>(
    coedge: &'a crate::geometry::Coedge<crate::geometry::EdgeHandle>,
    surface: PlacedRef<'_, Surface>,
) -> Option<&'a crate::geometry::Pcurve> {
    coedge
        .pcurve
        .as_deref()
        .or_else(|| match coedge.edge.curve_local() {
            SpaceCurveRef::OnSurface {
                surface: supporting,
                pcurve,
                ..
            } if supporting.same_geometry(&surface) => Some(pcurve),
            _ => None,
        })
}

fn facet_domain(
    face: &Face,
    surface: PlacedRef<'_, Surface>,
    patch: &crate::geometry::MeshPatch,
) -> Result<FacetDomain, DomainError> {
    /// How many times the larger of the face tolerance and the base tolerance a boundary vertex
    /// may be from the patch point it matches.
    const FACET_VERTEX_SLACK: f64 = 10.;
    let points = patch.facets().points();
    let near = face.tolerance.max(crate::geometry::BASE_TOLERANCE) * FACET_VERTEX_SLACK;
    let cell = |p: &Point3| [0, 1, 2].map(|k| (p[k] / near).floor() as i64);
    let cells = points.iter().enumerate().fold(
        HashMap::<[i64; 3], Vec<u32>>::new(),
        |mut cells, (index, point)| {
            cells.entry(cell(point)).or_default().push(index as u32);
            cells
        },
    );
    let find = |point: &Point3| {
        let [x, y, z] = cell(point);
        (x - 1..=x + 1)
            .flat_map(|i| {
                (y - 1..=y + 1).flat_map(move |j| (z - 1..=z + 1).map(move |k| [i, j, k]))
            })
            .flat_map(|c| cells.get(&c).into_iter().flatten().copied())
            .filter(|&index| (points[index as usize] - point).length() <= near)
            .min()
    };
    let mut loops = Vec::new();
    let mut vertices = Vec::new();
    for row in &face.loops {
        let mut chain = Vec::new();
        for coedge in row {
            let curve = coedge.edge.curve_local();
            let (from, to) = coedge.edge.range;
            let mut ts = match curve {
                SpaceCurveRef::Free(placed) => match placed.geometry {
                    crate::geometry::Curve::Polyline(polyline) => polyline
                        .corners()
                        .iter()
                        .copied()
                        .filter(|&t| t > from.0 && t < to.0)
                        .collect(),
                    _ => Vec::new(),
                },
                SpaceCurveRef::OnSurface { .. } => Vec::new(),
            };
            ts.insert(0, from.0);
            if coedge.reversed {
                ts.push(to.0);
                ts.reverse();
                ts.pop();
            }
            let start = chain.len();
            for t in ts {
                let point = surface
                    .isometry
                    .inverse_transform_point(curve.point(Umm(t)));
                let index = find(&point).ok_or(DomainError::OffMesh(edge_id(coedge.edge.key)))?;
                chain.push(index);
            }
            let vertex = vertex_id(coedge.edge.ends[usize::from(coedge.reversed)].key);
            vertices.extend(chain.get(start).map(|&index| (vertex, index)));
        }
        loops.push(chain);
    }
    Ok(FacetDomain { loops, vertices })
}
