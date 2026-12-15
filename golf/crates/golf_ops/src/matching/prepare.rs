/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_core::geometry::Curve;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::EdgeKey;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::MatchIssue;
use super::MatchIssueKind;
use super::MatchOptions;
use super::PreparationReport;
use super::descriptors::DIMENSIONS;
use super::descriptors::DISTANCES;

/// The middle of an edge's recorded parameter interval.
pub(super) const MIDDLE: f64 = 0.5;
/// Quarter shares supply reversal-independent local chord lengths.
const QUARTERS: [f64; 2] = [0.25, 0.75];

pub(super) fn rounding(points: &[Point3]) -> f64 {
    golf_spaces::rounding::of(golf_spaces::rounding::size_of(points.iter().copied()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Family {
    Line,
    Circle,
    Ellipse,
    Nurbs,
}

pub(super) struct Conic {
    pub centre: Point3,
    pub x: Vector3,
    pub normal: Vector3,
    /// Whether increasing parameter turns about the positive frame normal.
    pub positive: bool,
    pub radii: [f64; 2],
}

pub(super) struct PreparedEdge {
    pub key: EdgeKey,
    pub ends: [VertexKey; 2],
    pub points: [Point3; 3],
    pub tangents: [Option<Vector3>; 2],
    pub family: Option<Family>,
    pub conic: Option<Conic>,
    pub hint: [usize; 2],
    pub uncertainty: f64,
    pub signature: [f64; DIMENSIONS],
    pub signature_rounding: f64,
    pub span: f64,
    pub period: Option<f64>,
}

impl PreparedEdge {
    pub fn full(&self, options: MatchOptions) -> bool {
        self.conic.is_some()
            && self.period.is_some_and(|period| {
                let slack = options.position_slack + self.uncertainty + rounding(&self.points);
                (self.span - period).abs() <= slack
                    && self.points[0].distance(self.points[2]) <= slack
            })
    }
}

pub(super) struct Incidence {
    pub edge: usize,
}

#[derive(Default)]
pub(super) struct Neighborhood {
    pub topological: usize,
    pub sum: Vector3,
    pub incidences: Vec<Incidence>,
}

pub(super) struct Prepared<'a> {
    pub analytic: bool,
    pub part: &'a Part,
    pub edges: Vec<PreparedEdge>,
    pub neighborhoods: BTreeMap<VertexKey, Neighborhood>,
    pub report: PreparationReport,
}

impl<'a> Prepared<'a> {
    pub fn new(part: &'a Part) -> Self {
        Self::prepare(part, false)
    }

    pub(super) fn prepare(part: &'a Part, analytic: bool) -> Self {
        let mut report = PreparationReport {
            vertices: part.vertices().count(),
            faces: part.faces().count(),
            ..PreparationReport::default()
        };
        let mut edges = Vec::new();
        let mut neighborhoods = BTreeMap::<VertexKey, Neighborhood>::new();
        for (key, edge) in part.edges() {
            report.edges += 1;
            edge.ends().iter().for_each(|&vertex| {
                neighborhoods.entry(vertex).or_default().topological += 1;
            });
            let view = match part.edge(key) {
                Ok(view) => view,
                Err(error) => {
                    report.issue(MatchIssue {
                        kind: MatchIssueKind::InvalidGeometry,
                        edge: Some(key),
                        face: None,
                        detail: Some(error.to_string()),
                    });
                    continue;
                }
            };
            let (curve, vertices) = match view
                .curve()
                .and_then(|curve| Ok((curve, view.vertex_positions()?)))
            {
                Ok(values) => values,
                Err(error) => {
                    report.issue(MatchIssue {
                        kind: MatchIssueKind::InvalidGeometry,
                        edge: Some(key),
                        face: None,
                        detail: Some(error.to_string()),
                    });
                    continue;
                }
            };
            if analytic
                && !curve.as_free().is_some_and(|(c, _)| {
                    matches!(
                        c.as_ref(),
                        Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_)
                    )
                })
            {
                continue;
            }
            let point_at = |share| curve.point_at_share(edge.range(), share);
            let points = [0., MIDDLE, 1.].map(point_at);
            let span = edge.range().1.0 - edge.range().0.0;
            let uncertainty = edge
                .ends
                .iter()
                .map(|v| v.tolerance)
                .fold(edge.tolerance.max(BASE_TOLERANCE), f64::max);
            if !points.iter().all(|p| p.is_finite())
                || !span.is_finite()
                || span <= 0.
                || !uncertainty.is_finite()
                || uncertainty < 0.
                || !points[0].distance(points[2]).is_finite()
            {
                report.issue(MatchIssue {
                    kind: MatchIssueKind::InvalidGeometry,
                    edge: Some(key),
                    face: None,
                    detail: None,
                });
                continue;
            }
            let period = curve.period();
            let mut conic = None;
            let mut hint = [0, 0];
            let family = match curve.as_free() {
                Some((curve, placement)) => match curve.as_ref() {
                    Curve::Line(_) => Some(Family::Line),
                    Curve::Circle(c) => {
                        conic = Some(Conic {
                            centre: placement.translation(),
                            x: placement.rotation() * Vector3::X,
                            normal: placement.rotation() * Vector3::Z,
                            positive: c.arc().is_sign_positive(),
                            radii: [c.radius(); 2],
                        });
                        Some(Family::Circle)
                    }
                    Curve::Ellipse(e) => {
                        let (major, minor, x) = if e.x_radius() >= e.y_radius() {
                            (e.x_radius(), e.y_radius(), Vector3::X)
                        } else {
                            (e.y_radius(), e.x_radius(), Vector3::Y)
                        };
                        conic = Some(Conic {
                            centre: placement.translation(),
                            x: placement.rotation() * x,
                            normal: placement.rotation() * Vector3::Z,
                            positive: e.arc().is_sign_positive(),
                            radii: [major, minor],
                        });
                        Some(if major == minor {
                            Family::Circle
                        } else {
                            Family::Ellipse
                        })
                    }
                    Curve::Nurbs(n) => {
                        hint = [
                            n.spline().knots().degree(),
                            n.spline().knots().knots().len(),
                        ];
                        Some(Family::Nurbs)
                    }
                    _ => None,
                },
                None => None,
            };
            if family.is_none() {
                report.issue(MatchIssue {
                    kind: MatchIssueKind::UnsupportedCurve,
                    edge: Some(key),
                    face: None,
                    detail: None,
                });
            }
            if vertices
                .map(|point| point.raw())
                .iter()
                .zip([points[0], points[2]])
                .any(|(v, p)| !v.is_finite() || v.distance(p) > uncertainty + rounding(&points))
            {
                report.issue(MatchIssue {
                    kind: MatchIssueKind::EndpointGap,
                    edge: Some(key),
                    face: None,
                    detail: None,
                });
            }
            let tangents = [0., 1.].map(|s| match curve.tangent_at_share(edge.range(), s) {
                Ok(t) if t.is_finite() => Some(t),
                Ok(_) => {
                    report.issue(MatchIssue {
                        kind: MatchIssueKind::InvalidGeometry,
                        edge: Some(key),
                        face: None,
                        detail: None,
                    });
                    None
                }
                Err(e) => {
                    report.issue(MatchIssue {
                        kind: MatchIssueKind::NoTangent,
                        edge: Some(key),
                        face: None,
                        detail: Some(e.to_string()),
                    });
                    None
                }
            });
            let mut signature = [0.; DIMENSIONS];
            signature[0] = points[0].distance(points[2]);
            let mut signature_rounding = rounding(&points);
            if family.is_some_and(|f| f != Family::Line) {
                let quarters = QUARTERS.map(point_at);
                if !quarters.iter().all(|p| p.is_finite()) {
                    report.issue(MatchIssue {
                        kind: MatchIssueKind::InvalidGeometry,
                        edge: Some(key),
                        face: None,
                        detail: None,
                    });
                    continue;
                }
                let samples = [points[0], quarters[0], points[1], quarters[1], points[2]];
                signature_rounding = rounding(&samples);
                let mut halves = [points[0].distance(points[1]), points[1].distance(points[2])];
                halves.sort_by(f64::total_cmp);
                signature[1..3].copy_from_slice(&halves);
                let mut quarters =
                    std::array::from_fn::<_, 4, _>(|i| samples[i].distance(samples[i + 1]));
                quarters.sort_by(f64::total_cmp);
                signature[3..DISTANCES].copy_from_slice(&quarters);
            }
            if let Some(c) = &conic {
                signature[DISTANCES..].copy_from_slice(&c.radii);
            }
            if family.is_some() {
                report.prepared += 1;
            }
            edges.push(PreparedEdge {
                key,
                ends: edge.ends(),
                points,
                tangents,
                family,
                conic,
                hint,
                uncertainty,
                signature,
                signature_rounding,
                span,
                period,
            });
        }
        for (i, edge) in edges.iter().enumerate() {
            for (side, &vertex) in edge.ends.iter().enumerate() {
                if let Some(tangent) = edge.tangents[side] {
                    let direction = if side == 0 { tangent } else { -tangent };
                    let neighborhood = neighborhoods.entry(vertex).or_default();
                    neighborhood.sum += direction;
                    neighborhood.incidences.push(Incidence { edge: i });
                }
            }
        }
        Self {
            analytic,
            part,
            edges,
            neighborhoods,
            report,
        }
    }
}
