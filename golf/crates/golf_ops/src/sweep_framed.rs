/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchRef;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::rounding;
use golf_surfacing::SeparationOptions;

type Coedge = golf_core::geometry::Coedge<BatchRef<golf_core::geometry::Edge>>;

use crate::OpError;
use crate::cap;
use crate::cap::Caps;
use crate::check::Empty;
use crate::check::checked;
use crate::extrude::line_pcurve;
use crate::orient;

/// Relative allowance for profile coordinates, joins and orientation arithmetic.
const PROFILE_ROUNDING: f64 = 128. * f64::EPSILON;
/// Margin for the displacement of both ends of a joined segment.
const JOIN_MARGIN: f64 = 4.;
/// How far, as a share of the tolerance, the pcurves of a planar side's edges along the path may be
/// from those edges.
const PLANAR: f64 = 0.1;
/// How close, as a share of the tolerance, those pcurves are fitted to the sweep's sides with the
/// fewest of [`ALONG_SPANS`] that comes that close; the closest fit within [`PLANAR`] otherwise.
const ALONG_AIM: f64 = 1e-4;
/// Spans of the maps fitted for a pcurve along the path on a planar side, tried in turn.
const ALONG_SPANS: [usize; 4] = [64, 256, 1024, 4096];
/// Points fitted in each span, its ends included.
const ALONG_POINTS: usize = 5;
/// Maximum edges admitted by the quadratic convex-profile check.
const MAX_PROFILE_EDGES: usize = 1024;

/// The solid a profile of one whole circle, or of lines round a strictly convex polygon, in the
/// frame's x and y plane, sweeps along the frame over `range` of its path.
///
/// # Errors
///
/// [`OpError::Unsupported`] when the profile has holes, or is not one whole circle or a strictly
/// convex loop of lines. [`OpError::Invalid`] when the profile is open or has no curves.
/// [`OpError::Surfacing`] when the profile's discs across the path cannot be proven apart:
/// [`SeparationUnsettled`](golf_surfacing::SurfacingError::SeparationUnsettled).
/// [`OpError::Geometry`] when the frame is not defined at a point of `range`, or a profile point is
/// not finite. Other errors when a face cannot be built or the result is not valid.
pub fn sweep_framed(
    region: &Region,
    frame: Arc<SweepFrame>,
    range: [Umm; 2],
    separation: &SeparationOptions,
) -> Result<(Part, OperationRecord), OpError> {
    checked(
        build_sweep_framed(region.into(), frame, range, separation, Caps::On)?,
        Empty::Refused,
    )
}

/// The side faces of [`sweep_framed`] without its caps: a part of one sheet. A chain of lines and
/// arcs is swept as a region is. Where the frame at the range's end places the profile within
/// `BASE_TOLERANCE` of where it is at the start, a region's sheet is closed.
///
/// # Errors
///
/// The errors of [`sweep_framed`]. [`OpError::Invalid`] also when a chain is closed, has no curves
/// or meets itself, and [`OpError::Unsupported`] when it has curves other than lines and arcs.
pub fn sweep_framed_open(
    profile: Profile<'_>,
    frame: Arc<SweepFrame>,
    range: [Umm; 2],
    separation: &SeparationOptions,
) -> Result<(Part, OperationRecord), OpError> {
    crate::sheets::opened(build_sweep_framed(
        profile,
        frame,
        range,
        separation,
        Caps::Off,
    )?)
}

fn build_sweep_framed(
    profile: Profile<'_>,
    frame: Arc<SweepFrame>,
    range: [Umm; 2],
    separation: &SeparationOptions,
    end_caps: Caps,
) -> Result<Operation, OpError> {
    let (wire, radius) = match (profile, end_caps) {
        (Profile::Region(region), _) => self::profile(region)?,
        (Profile::Chain(_), Caps::On) => {
            return Err(OpError::Invalid("an open profile cannot be capped"));
        }
        (Profile::Chain(chain), Caps::Off) => chain_profile(chain)?,
    };
    let [x, y] = [0, 1].map(|axis| {
        wire.curves
            .iter()
            .map(|c| c.pcurve.reach_along(axis))
            .try_fold(0f64, |most, reach| reach.map(|r| most.max(r)))
    });
    let radius = frame.turning_reach([x?, y?], radius);
    let [from, to] = range.map(|u| u.0);
    let placement = |u: f64| {
        let at = frame
            .derivatives::<1>(Umm(u))
            .ok_or(golf_core::geometry::GeometryError::UndefinedFrame)?;
        Ok::<_, OpError>([at.origin[0], at.axes[0][0], at.axes[1][0], at.axes[2][0]])
    };
    // Without caps, a path whose frame at the end places the profile where it is at the start
    // gives a closed sheet, cut across at the middle of the range as well as at its ends, so that
    // no face meets itself.
    let closed = end_caps == Caps::Off && {
        let ([o0, x0, y0, _], [o1, x1, y1, _]) = (placement(from)?, placement(to)?);
        (o1 - o0).length() + radius * ((x1 - x0).length() + (y1 - y0).length()) <= BASE_TOLERANCE
    };
    match closed {
        true => {
            golf_surfacing::validate_closed_sweep_separation(&frame, range, radius, separation)?
        }
        false => golf_surfacing::validate_sweep_separation(&frame, range, radius, separation)?,
    }
    let stations = match closed {
        true => vec![from, (from + to) / 2., to],
        false => vec![from, to],
    };
    let segments = stations.len() - 1;
    // The stations whose vertices and edges are made: along a closed path the last is the first.
    let layers = if closed { segments } else { stations.len() };
    let layer = |s: usize| s % layers;
    let planes = stations[..layers]
        .iter()
        .map(|&u| {
            let [origin, x, _, z] = placement(u)?;
            Ok::<_, OpError>(orient::plane(golf_spaces::Rigid::new(
                golf_core::geometry::isometry_from_axes(origin, z, x)?,
            )?))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let n = wire.curves.len();
    let points = cap::corner_points(&wire);
    let corners = points.len();
    let joins = cap::corner_tolerances(&wire);
    // Each segment's side surfaces, and those swept from lines that stay in one plane.
    let sides = (0..segments)
        .map(|g| {
            let span = [Umm(stations[g]), Umm(stations[g + 1])];
            wire.curves
                .iter()
                .map(|c| {
                    let side = Arc::new(Placed::new(
                        Surface::from(Sweep::new(c.pcurve.clone(), frame.clone(), span)?),
                        golf_spaces::Rigid::IDENTITY,
                    ));
                    let plane = match (c.pcurve.curve(), n > 1 || !wire.closed) {
                        (Curve::Line(_), true) => planar_side(&frame, span, c, &side),
                        _ => None,
                    };
                    Ok::<_, OpError>((side, plane))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let tolerance = BASE_TOLERANCE;
    let mut operation = Operation::construction()?;
    let mut edit = operation.batch()?;
    let vertices = planes
        .iter()
        .map(|plane| {
            points
                .iter()
                .zip(&joins)
                .map(|(p, &join)| edit.add_vertex(plane.isometry * Point3::new(p.x, p.y, 0.), join))
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    // The edges along the path at each corner over each segment; a closed wire of one curve has
    // none.
    let mut uprights = vec![vec![None; corners]; segments];
    if !(wire.closed && n == 1) {
        for (g, row) in uprights.iter_mut().enumerate() {
            let [low, high] = [stations[g], stations[g + 1]];
            for (j, upright) in row.iter_mut().enumerate() {
                // On the plane of a side either side of it, where one is planar, so that other
                // faces can take its pcurve; otherwise on a side's own sweep.
                let after = (wire.closed || j < n).then_some(j % n);
                let before = (wire.closed || j > 0).then_some((j + n - 1) % n);
                let plane = |side: Option<usize>| side.and_then(|k| sides[g][k].1.as_ref());
                let curve = match (plane(after), plane(before)) {
                    (Some(side), _) => {
                        SpaceCurve::on_surface(side.plane.clone(), side.pcurves[0].clone())?
                    }
                    (None, Some(side)) => {
                        SpaceCurve::on_surface(side.plane.clone(), side.pcurves[1].clone())?
                    }
                    (None, None) => {
                        // Where the corner is along the side's curve: its start, or for a chain's
                        // last corner the end of the curve before it.
                        let (k, end) = match after {
                            Some(k) => (k, false),
                            None => (n - 1, true),
                        };
                        let c = &wire.curves[k];
                        let u = match end != c.reversed {
                            true => c.pcurve.span(),
                            false => 0.,
                        };
                        let pcurve = line_pcurve(Point2::new(u, low), Point2::new(u, high))?;
                        SpaceCurve::on_surface(sides[g][k].0.clone(), pcurve)?
                    }
                };
                *upright = Some(edit.add_placed_edge(
                    &curve,
                    (Umm(0.), Umm(high - low)),
                    [vertices[layer(g)][j], vertices[layer(g + 1)][j]],
                    joins[j],
                )?);
            }
        }
    }
    // Each curve's edge across the path at each layer, with its loop on the cap there.
    let mut cap_loops = vec![Vec::with_capacity(n); layers];
    let mut across = vec![Vec::with_capacity(n); layers];
    for (i, plane) in planes.iter().enumerate() {
        for (j, c) in wire.curves.iter().enumerate() {
            let next = (j + 1) % corners;
            let ends = if c.reversed { [next, j] } else { [j, next] };
            let curve = SpaceCurve::on_surface(plane.clone(), c.pcurve.clone())?;
            let edge = edit.add_placed_edge(
                &curve,
                (Umm(0.), Umm(c.pcurve.span())),
                ends.map(|v| vertices[i][v]),
                tolerance,
            )?;
            cap_loops[i]
                .push(Coedge::new(edge, c.reversed).with_pcurve(Some(Arc::new(c.pcurve.clone()))));
            across[i].push(edge);
        }
    }
    let mut faces = Vec::with_capacity(n * segments + 2);
    for (g, sides) in sides.iter().enumerate() {
        let [low_v, high_v] = [stations[g], stations[g + 1]];
        for (j, (c, (side, planar))) in wire.curves.iter().zip(sides).enumerate() {
            let next = (j + 1) % corners;
            let span = c.pcurve.span();
            let [low_edge, high_edge] = [across[layer(g)][j], across[layer(g + 1)][j]];
            let coedge = |edge, reversed, pcurve: Pcurve| {
                Coedge::new(edge, reversed).with_pcurve(Some(Arc::new(pcurve)))
            };
            let low = coedge(
                low_edge,
                c.reversed,
                line_pcurve(Point2::new(0., low_v), Point2::new(span, low_v))?,
            );
            let high = coedge(
                high_edge,
                !c.reversed,
                line_pcurve(Point2::new(0., high_v), Point2::new(span, high_v))?,
            );
            let [start, end] = if c.reversed { [span, 0.] } else { [0., span] };
            let loops = match (uprights[g][j], uprights[g][next]) {
                (Some(a), Some(b)) => vec![vec![
                    low,
                    coedge(
                        b,
                        false,
                        line_pcurve(Point2::new(end, low_v), Point2::new(end, high_v))?,
                    ),
                    high,
                    coedge(
                        a,
                        true,
                        line_pcurve(Point2::new(start, low_v), Point2::new(start, high_v))?,
                    ),
                ]],
                _ => vec![vec![low], vec![high]],
            };
            let (surface, same, loops) = match planar {
                Some(plane) => {
                    let along = [
                        (uprights[g][j], &plane.pcurves[0]),
                        (uprights[g][next], &plane.pcurves[1]),
                        (Some(low_edge), &plane.caps[0]),
                        (Some(high_edge), &plane.caps[1]),
                    ];
                    let loops = loops
                        .into_iter()
                        .map(|l| {
                            l.into_iter()
                                .map(|coedge| {
                                    let pcurve = along
                                        .iter()
                                        .find(|(e, _)| *e == Some(coedge.edge))
                                        .map(|(_, p)| Arc::new((*p).clone()));
                                    coedge.with_pcurve(pcurve)
                                })
                                .collect()
                        })
                        .collect();
                    (plane.plane.clone(), plane.same, loops)
                }
                None => (side.clone(), !c.reversed, loops),
            };
            faces.push(edit.add_placed_face(&surface, same, loops, joins[j].max(joins[next]))?);
        }
    }
    if end_caps == Caps::On {
        let cap_tolerance = joins.iter().copied().fold(tolerance, f64::max);
        let ends = [(0, false), (layers - 1, true)];
        for ((i, same), loop_) in ends
            .into_iter()
            .zip([&cap_loops[0], &cap_loops[layers - 1]])
        {
            let loop_ = loop_.clone();
            let loop_ = if same { loop_ } else { orient::reversed(loop_) };
            faces.push(edit.add_placed_face(&planes[i], same, vec![loop_], cap_tolerance)?);
        }
    }
    let bounding = edit.add_shell(faces)?;
    edit.add_body(bounding, Vec::new(), None)?;
    edit.materialize()?;
    Ok(operation)
}

/// The chain to sweep, and the radius about the frame's origin that holds it: `Unsupported` where
/// a curve is not a line or an arc.
fn chain_profile(chain: &Wire) -> Result<(Wire, f64), OpError> {
    crate::extrude::profile::check_chain(chain)?;
    if chain
        .curves
        .iter()
        .any(|c| !matches!(c.pcurve.curve(), Curve::Line(_) | Curve::Circle(_)))
    {
        return Err(OpError::Unsupported(
            "a framed sweep of a chain of curves other than lines and arcs",
        ));
    }
    let [x, y] = [0, 1].map(|axis| {
        chain
            .curves
            .iter()
            .map(|c| c.pcurve.reach_along(axis))
            .try_fold(0f64, |most, reach| reach.map(|r| most.max(r)))
    });
    Ok((chain.clone(), golf_spaces::real::hypot(x?, y?)))
}

/// A side swept from a line that lies in one plane.
struct PlanarSide {
    plane: Arc<Placed<Surface>>,
    /// Whether the side's face, facing out of the solid, faces along the plane's normal.
    same: bool,
    /// The pcurves on the plane of the edges along the path from the line's start and end, in the
    /// wire's direction, each sharing its edge's `u`.
    pcurves: [Pcurve; 2],
    /// The pcurves on the plane of the line's edges on the caps at the range's start and end.
    caps: [Pcurve; 2],
}

/// The plane the side swept from the line `c` lies in, where the line is square to an axis of the
/// frame that stays the same all along; `None` otherwise, or where the pcurves of its edges along
/// the path do not fit within [`PLANAR`] of the tolerance.
fn planar_side(
    frame: &SweepFrame,
    range: [Umm; 2],
    c: &golf_sketch::WireCurve,
    side: &Placed<Surface>,
) -> Option<PlanarSide> {
    let [p, q] = c.ends();
    let along = q - p;
    let at = |v: f64| frame.derivatives::<2>(Umm(v));
    let point = |f: &golf_core::geometry::FrameDerivatives<2>, at: Point2| {
        f.origin[0] + f.axes[0][0] * at.x + f.axes[1][0] * at.y
    };
    let ruling = |f: &golf_core::geometry::FrameDerivatives<2>| {
        f.axes[0][0] * along.x + f.axes[1][0] * along.y
    };
    let [from, to] = range.map(|u| u.0);
    let first = at(from)?;
    let start = point(&first, p);
    let moving = first.origin[1] + first.axes[0][1] * p.x + first.axes[1][1] * p.y;
    let ruling = ruling(&first);
    let normal = ruling
        .cross(moving)
        .try_normalize_over(rounding::of(ruling.length() * moving.length()))?;
    let off = [ALONG_AIM, PLANAR].map(|share| share * BASE_TOLERANCE);
    frame
        .constant_axis()
        .filter(|&axis| along[axis].abs() <= rounding::of(along.length()))?;
    let (plane, isometry) = golf_core::geometry::Plane::about(start, normal, ruling).ok()?;
    let local = |x: Point3| isometry.inverse_transform_point(x);
    // Where the frame's or the path's derivatives may jump.
    let knots = match frame.path().as_geometry() {
        Curve::Nurbs(n) => n.spline().knots().breakpoints().collect(),
        _ => Vec::new(),
    };
    let breaks = frame
        .derivative_breaks()
        .into_iter()
        .map(|b| b.0)
        .chain(knots)
        .collect::<Vec<_>>();
    let pcurves = [p, q].map(|corner| {
        along_path(range, &breaks, off, |v| {
            let l = local(point(&at(v)?, corner));
            Some(Point2::new(l.x, l.y))
        })
    });
    let [a, b] = pcurves;
    let line = [0., c.pcurve.span()].map(|u| c.pcurve.point(Umm(u)).0);
    let cap = |v: f64| {
        let f = at(v)?;
        let [s, e] = line.map(|corner| local(point(&f, corner)));
        line_pcurve(Point2::new(s.x, s.y), Point2::new(e.x, e.y)).ok()
    };
    // The sweep side's normal at its middle, turned out as its face is.
    let middle = golf_core::geometry::UVmm::new(c.pcurve.span() / 2., (from + to) / 2.);
    let [su, sv] = side.geometry.derivatives(middle);
    let out = side.isometry.rotation() * su.cross(sv) * if c.reversed { -1. } else { 1. };
    Some(PlanarSide {
        plane: Arc::new(Placed::new(
            Surface::Plane(plane),
            golf_spaces::Rigid::new(isometry).ok()?,
        )),
        same: out.dot(normal) > 0.,
        pcurves: [a?, b?],
        caps: [cap(from)?, cap(to)?],
    })
}

/// The pcurve of the path's points `at(v)` over `range`, with `u` the distance along the range from
/// its start, each coordinate a cubic map free to bend at each of `breaks`: the fit with the fewest
/// spans within `aim` of the points, else the closest within `off`; `None` where none is.
fn along_path(
    range: [Umm; 2],
    breaks: &[f64],
    [aim, off]: [f64; 2],
    at: impl Fn(f64) -> Option<Point2>,
) -> Option<Pcurve> {
    let [from, to] = range.map(|u| u.0);
    let width = to - from;
    let fit = |spans: usize| {
        let mut ends = (1..spans)
            .map(|i| width * i as f64 / spans as f64)
            .filter(|u| rounding::splits(from + u, from, to))
            .chain(
                breaks
                    .iter()
                    .filter(|&&b| rounding::splits(b, from, to))
                    .map(|b| b - from),
            )
            .collect::<Vec<_>>();
        ends.sort_by(f64::total_cmp);
        ends.dedup_by(|a, b| rounding::params_equal(*a, *b, rounding::range_size(from, to)));
        ends.insert(0, 0.);
        ends.push(width);
        let fitted = ends
            .windows(2)
            .enumerate()
            .flat_map(|(k, w)| {
                let first = usize::from(k > 0);
                (first..ALONG_POINTS)
                    .map(move |i| w[0] + (w[1] - w[0]) * i as f64 / (ALONG_POINTS - 1) as f64)
            })
            .map(|u| Some((u, at(from + u)?)))
            .collect::<Option<Vec<_>>>()?;
        let coordinate = |k: usize| {
            let points = fitted.iter().map(|(u, p)| (*u, p[k])).collect::<Vec<_>>();
            golf_core::geometry::Map::fit(&ends, &points).ok()
        };
        let curve: golf_core::geometry::Coordinates<golf_spaces::Vector2> =
            golf_core::geometry::Coordinates::new(vec![coordinate(0)?, coordinate(1)?]).ok()?;
        let miss = fitted.windows(2).try_fold(0f64, |most, w| {
            let u = (w[0].0 + w[1].0) / 2.;
            Some(most.max((curve.point(Umm(u)) - at(from + u)?).length()))
        })?;
        Some((curve, miss))
    };
    let mut closest: Option<(golf_core::geometry::Coordinates<golf_spaces::Vector2>, f64)> = None;
    for (curve, miss) in ALONG_SPANS.into_iter().filter_map(fit) {
        if miss <= aim {
            closest = Some((curve, miss));
            break;
        }
        if miss <= off && closest.as_ref().is_none_or(|(_, m)| miss < *m) {
            closest = Some((curve, miss));
        }
    }
    closest.map(|(curve, _)| Pcurve::new(Curve::Coordinates(curve), golf_spaces::Rigid::IDENTITY))
}

fn profile(region: &Region) -> Result<(Wire, f64), OpError> {
    if !region.holes.is_empty() {
        return Err(OpError::Unsupported("holes in a framed sweep profile"));
    }
    let mut wire = region.outer.clone();
    if !wire.closed || wire.curves.is_empty() {
        return Err(OpError::Invalid("a sweep needs a nonempty closed profile"));
    }
    if let [c] = wire.curves.as_mut_slice()
        && let Curve::Circle(circle) = c.pcurve.curve()
        && rounding::params_equal(circle.span(), circle.period(), circle.period())
    {
        let isometry = c.pcurve.isometry();
        let centre = isometry.translation();
        let radius = golf_spaces::real::hypot(centre.x, centre.y) + circle.radius();
        let forward = circle.arc() > 0.;
        let whole = golf_core::geometry::Circle::new(
            circle.radius(),
            circle.period().copysign(circle.arc()),
        )?;
        c.pcurve = Pcurve::new(Curve::Circle(whole), isometry);
        if forward == c.reversed {
            wire = wire.reversed();
        }
        return Ok((wire, radius));
    }
    if wire.curves.len() < 3
        || wire.curves.len() > MAX_PROFILE_EDGES
        || wire
            .curves
            .iter()
            .any(|c| !matches!(c.pcurve.curve(), Curve::Line(_)))
    {
        return Err(OpError::Unsupported(
            "a sweep profile other than a circle or convex line loop",
        ));
    }
    let ends = wire.curves.iter().map(|c| c.ends()).collect::<Vec<_>>();
    if ends.iter().flatten().any(|p| !p.is_finite()) {
        return Err(golf_core::geometry::GeometryError::Coefficient.into());
    }
    let radius = ends
        .iter()
        .flatten()
        .map(|p| golf_spaces::real::hypot(p.x, p.y))
        .fold(0f64, f64::max);
    // Corners may be apart by a gap the sketch's join left, which moves each side's ends.
    let gap = wire.gaps().into_iter().fold(0f64, f64::max);
    let slack = (PROFILE_ROUNDING * radius).max(gap);
    if !(radius.is_finite() && gap.is_finite()) {
        return Err(golf_core::geometry::GeometryError::Coefficient.into());
    }
    let points = ends.iter().map(|e| e[0]).collect::<Vec<_>>();
    let turn = (points[1] - points[0])
        .perp_dot(points[2] - points[0])
        .signum();
    for (i, &p) in points.iter().enumerate() {
        let next = (i + 1) % points.len();
        let a = points[next] - p;
        for (j, &q) in points.iter().enumerate() {
            if j == i || j == next {
                continue;
            }
            let b = q - p;
            let cross = turn * a.perp_dot(b);
            let margin = PROFILE_ROUNDING * ((a.x * b.y).abs() + (a.y * b.x).abs())
                + JOIN_MARGIN * slack * (a.length() + b.length());
            if !cross.is_finite() || cross <= margin {
                return Err(OpError::Unsupported(
                    "a sweep profile without certified strict convexity",
                ));
            }
        }
    }
    if turn < 0. {
        wire = wire.reversed();
    }
    Ok((wire, radius))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearly_whole_circle_uses_the_exact_period_in_either_direction() {
        let period = std::f64::consts::TAU;
        for direction in [-1., 1.] {
            for (short, accepted) in [(0.5e-12, true), (2e-12, false)] {
                let circle =
                    golf_core::geometry::Circle::new(1., direction * period * (1. - short))
                        .expect("valid arc");
                let region = Region {
                    outer: Wire {
                        curves: vec![golf_sketch::WireCurve {
                            pcurve: Pcurve::new(
                                Curve::Circle(circle),
                                golf_spaces::Rigid::IDENTITY,
                            ),
                            reversed: false,
                        }],
                        closed: true,
                    },
                    holes: vec![],
                };
                let fitted = profile(&region);
                assert_eq!(fitted.is_ok(), accepted);
                if let Ok((wire, _)) = fitted {
                    assert_eq!(wire.curves[0].pcurve.span(), period);
                    assert_eq!(wire.curves[0].reversed, direction < 0.);
                }
            }
        }
    }

    #[test]
    fn shifted_path_range_keeps_only_distinct_internal_breaks() {
        let from = 1e9;
        let range = [Umm(from), Umm(from + 64.)];
        let breaks = [0.0005, 0.002, 1.0005, 1.002, 63.9995].map(|v| from + v);
        let curve = along_path(range, &breaks, [1e-6; 2], |v| {
            Some(Point2::new(v - from, 0.))
        })
        .expect("a straight path fits");
        let Curve::Coordinates(curve) = curve.curve() else {
            panic!("expected fitted coordinates")
        };
        let mut expected = (0..=64).map(f64::from).collect::<Vec<_>>();
        expected.extend([breaks[1] - from, breaks[3] - from]);
        expected.sort_by(f64::total_cmp);
        assert_eq!(curve.maps()[0].breaks().collect::<Vec<_>>(), expected);
    }
}
