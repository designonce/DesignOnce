/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_spaces::Point3;

use crate::geometry::DomainEdge;
use crate::geometry::DomainError;
use crate::geometry::DomainOptions;
use crate::geometry::EdgeId;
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
    // Each loop's points, numbered in the order they first appear, each with the edge it is on.
    let mut corners: Vec<(Point3, EdgeId)> = Vec::new();
    let mut numbered = HashMap::new();
    let mut loops = Vec::with_capacity(face.loops.len());
    let mut starts = Vec::new();
    for row in &face.loops {
        let mut chain = Vec::new();
        for coedge in row {
            let curve = coedge.edge.curve_local();
            let start = chain.len();
            for t in facet_rim_params(coedge) {
                let point = surface
                    .isometry
                    .inverse_transform_point(curve.point(Umm(t)));
                // -0 is read as 0, so that the two are one point.
                let bits = point.to_array().map(|x| (x + 0.).to_bits());
                chain.push(*numbered.entry(bits).or_insert_with(|| {
                    corners.push((point, edge_id(coedge.edge.key)));
                    corners.len() - 1
                }));
            }
            let vertex = vertex_id(coedge.edge.ends[usize::from(coedge.reversed)].key);
            starts.extend(chain.get(start).map(|&corner| (vertex, corner)));
        }
        loops.push(chain);
    }
    let matched = match_rim_points(face, patch, &corners)?;
    Ok(FacetDomain {
        loops: loops
            .into_iter()
            .map(|chain| chain.into_iter().map(|corner| matched[corner]).collect())
            .collect(),
        vertices: starts
            .into_iter()
            .map(|(vertex, corner)| (vertex, matched[corner]))
            .collect(),
    })
}

/// The index of the patch point matched to each of `corners`: of the points on the patch's open
/// sides within the match distance, the nearest that no nearer pair took. So an exact point is
/// always taken, and two corners take two points where two are near; a corner whose near points
/// were all taken takes its nearest. `Err(OffMesh)` names the edge of the first corner with none.
fn match_rim_points(
    face: &Face,
    patch: &crate::geometry::MeshPatch,
    corners: &[(Point3, EdgeId)],
) -> Result<Vec<u32>, DomainError> {
    /// How many times the larger of the face tolerance and the base tolerance a boundary vertex
    /// may be from the patch point it matches.
    const FACET_VERTEX_SLACK: f64 = 10.;
    if corners.is_empty() {
        return Ok(Vec::new());
    }
    let facets = patch.facets();
    let points = facets.points();
    let near = face.tolerance.max(crate::geometry::BASE_TOLERANCE) * FACET_VERTEX_SLACK;
    let cell = |p: &Point3| [0, 1, 2].map(|k| (p[k] / near).floor() as i64);
    let rim = facets
        .open_edges()
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<u32>>();
    let cells = rim
        .into_iter()
        .fold(HashMap::<[i64; 3], Vec<u32>>::new(), |mut cells, index| {
            cells
                .entry(cell(&points[index as usize]))
                .or_default()
                .push(index);
            cells
        });
    // Nearer first, then by corner, then by the point's position, so that the order of the
    // patch's points decides only between equal points. A distance is not negative, so its bits
    // sort as it does.
    let order = |&(d, corner, index): &(f64, usize, u32)| {
        (
            d.to_bits(),
            corner,
            points[index as usize].to_array().map(f64::to_bits),
            index,
        )
    };
    let mut pairs = Vec::new();
    let mut nearest = Vec::with_capacity(corners.len());
    for (corner, (point, edge)) in corners.iter().enumerate() {
        let [x, y, z] = cell(point);
        let start = pairs.len();
        pairs.extend(
            (x - 1..=x + 1)
                .flat_map(|i| {
                    (y - 1..=y + 1).flat_map(move |j| (z - 1..=z + 1).map(move |k| [i, j, k]))
                })
                .flat_map(|c| cells.get(&c).into_iter().flatten().copied())
                .map(|index| ((points[index as usize] - point).length(), corner, index))
                .filter(|&(d, ..)| d <= near),
        );
        let own = pairs[start..].iter().min_by_key(|pair| order(pair));
        nearest.push(own.ok_or(DomainError::OffMesh(*edge))?.2);
    }
    pairs.sort_unstable_by_key(order);
    let mut matched = vec![None; corners.len()];
    let mut taken = HashSet::new();
    for (_, corner, index) in pairs {
        if matched[corner].is_none() && taken.insert(index) {
            matched[corner] = Some(index);
        }
    }
    Ok(matched
        .into_iter()
        .zip(nearest)
        .map(|(matched, nearest)| matched.unwrap_or(nearest))
        .collect())
}

/// The parameters of the points a mesh face's domain matches along `coedge`, in the loop's order:
/// where the coedge starts, then each corner of a free polyline strictly inside the edge's range.
pub(crate) fn facet_rim_params(
    coedge: &crate::geometry::Coedge<crate::geometry::EdgeHandle>,
) -> Vec<f64> {
    let (from, to) = coedge.edge.range;
    let mut ts = match coedge.edge.curve_local() {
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
    ts
}
