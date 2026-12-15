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
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::rounding;
use golf_surfacing::SeparationOptions;
use golf_surfacing::SweptSection;

type Coedge = golf_core::geometry::Coedge<BatchRef<golf_core::geometry::Edge>>;

use crate::OpError;
use crate::cap;
use crate::cap::Caps;
use crate::cap::FaceKey;
use crate::check::Empty;
use crate::check::checked;
use crate::extrude::line_pcurve;
use crate::orient;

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

/// The solid a region in the frame's x and y plane sweeps along the frame over `range` of its
/// path. Its loops may run either way, and its curves are lines, circles, ellipses or NURBS.
///
/// # Errors
///
/// [`OpError::Invalid`] when a loop is open, has no curves or encloses no area, loops cross or
/// touch, or a hole is outside the outer loop or inside another hole. [`OpError::Surfacing`] when
/// the profile's sections across the path cannot be proven apart:
/// [`SeparationUnsettled`](golf_surfacing::SurfacingError::SeparationUnsettled).
/// [`OpError::Geometry`] when the frame is not defined at a point of `range`, a profile point is
/// not finite, or a curve is of another kind. Other errors when a face cannot be built or the result is not valid.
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

/// The side faces of [`sweep_framed`] without its caps: a part of sheets, one for each loop. A
/// chain is swept as a region's outer loop is. Where the frame at the range's end places the
/// profile within `BASE_TOLERANCE` of where it is at the start, each of a region's sheets is
/// closed.
///
/// # Errors
///
/// The errors of [`sweep_framed`]. [`OpError::Invalid`] also when a chain is closed, has no curves
/// or meets itself.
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

pub(crate) fn build_sweep_framed(
    profile: Profile<'_>,
    frame: Arc<SweepFrame>,
    range: [Umm; 2],
    separation: &SeparationOptions,
    end_caps: Caps,
) -> Result<Operation, OpError> {
    let wires = match (profile, end_caps) {
        (Profile::Region(region), _) => self::profile(region)?,
        (Profile::Chain(_), Caps::On) => {
            return Err(OpError::Invalid("an open profile cannot be capped"));
        }
        (Profile::Chain(chain), Caps::Off) => {
            crate::extrude::profile::check_chain(chain)?;
            vec![smooth(chain)?]
        }
    };
    let reach = |measure: &dyn Fn(Vector2) -> f64| {
        wires
            .iter()
            .flat_map(|w| &w.curves)
            .map(|c| c.pcurve.reach(measure))
            .try_fold(0f64, |most, reach| reach.map(|r| most.max(r)))
    };
    let radius = reach(&|p| p.length())?;
    let [x, y] = [0, 1].map(|axis| {
        Ok::<_, OpError>([
            -reach(&|p: Vector2| -p[axis])?,
            reach(&|p: Vector2| p[axis])?,
        ])
    });
    let bounds = [x?, y?];
    let radius = frame.turning_reach(bounds.map(|[lo, hi]| hi.max(-lo)), radius);
    let section = SweptSection { radius, bounds };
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
            golf_surfacing::validate_closed_sweep_separation(&frame, range, &section, separation)?
        }
        false => golf_surfacing::validate_sweep_separation(&frame, range, &section, separation)?,
    }
    let stations = match closed {
        true => vec![from, (from + to) / 2., to],
        false => vec![from, to],
    };
    // The stations whose vertices and edges are made: along a closed path the last is the first.
    let layers = if closed {
        stations.len() - 1
    } else {
        stations.len()
    };
    let planes = stations[..layers]
        .iter()
        .map(|&u| {
            let [origin, x, _, z] = placement(u)?;
            Ok::<_, OpError>(orient::plane(golf_spaces::Rigid::new(
                golf_core::geometry::isometry_from_axes(origin, z, x)?,
            )?))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut operation = Operation::construction()?;
    let mut edit = operation.batch()?;
    let stations = Stations {
        frame: &frame,
        stations: &stations,
        planes: &planes,
    };
    let mut faces = Vec::new();
    // Each loop's coedges on the plane at each layer, the outer loop first.
    let mut cap_loops = vec![Vec::with_capacity(wires.len()); layers];
    let mut cap_tolerance = BASE_TOLERANCE;
    for wire in &wires {
        let (loops, joins) = stations.wire(&mut edit, wire, &mut faces)?;
        for (all, one) in cap_loops.iter_mut().zip(loops) {
            all.push(one);
        }
        cap_tolerance = joins.into_iter().fold(cap_tolerance, f64::max);
    }
    if end_caps == Caps::On {
        for (i, same) in [(0, false), (layers - 1, true)] {
            let loops = cap_loops[i]
                .iter()
                .cloned()
                .map(|l| if same { l } else { orient::reversed(l) })
                .collect();
            faces.push(edit.add_placed_face(&planes[i], same, loops, cap_tolerance)?);
        }
    }
    let bounding = edit.add_shell(faces)?;
    edit.add_body(bounding, Vec::new(), None)?;
    edit.materialize()?;
    Ok(operation)
}

/// Where a framed sweep is cut across its path.
struct Stations<'a> {
    frame: &'a Arc<SweepFrame>,
    /// The path parameters, in order.
    stations: &'a [f64],
    /// The planes across the path at the stations whose vertices and edges are made: along a
    /// closed path, all but the last, which is the first.
    planes: &'a [Arc<Placed<Surface>>],
}

impl Stations<'_> {
    /// The side faces `wire` sweeps, pushed onto `faces`; the loop of its edges on the plane at
    /// each layer, in the wire's direction; and the tolerance of each of its corners.
    fn wire(
        &self,
        edit: &mut Batch<'_>,
        wire: &Wire,
        faces: &mut Vec<FaceKey>,
    ) -> Result<(Vec<Vec<Coedge>>, Vec<f64>), OpError> {
        let Self {
            frame,
            stations,
            planes,
        } = *self;
        let segments = stations.len() - 1;
        let layer = |s: usize| s % planes.len();
        let n = wire.curves.len();
        let points = cap::corner_points(wire);
        let corners = points.len();
        let joins = cap::corner_tolerances(wire);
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
                            (Curve::Line(_), true) => planar_side(frame, span, c, &side),
                            _ => None,
                        };
                        Ok::<_, OpError>((side, plane))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let vertices = planes
            .iter()
            .map(|plane| {
                points
                    .iter()
                    .zip(&joins)
                    .map(|(p, &join)| {
                        edit.add_vertex(plane.isometry * Point3::new(p.x, p.y, 0.), join)
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        // The edges along the path at each corner over each segment; a whole circle has none.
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
                            // Where the corner is along the side's curve: its start, or for a
                            // chain's last corner the end of the curve before it.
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
        // Each curve's edge across the path at each layer, with its loop on the plane there.
        let mut loops = vec![Vec::with_capacity(n); planes.len()];
        let mut across = vec![Vec::with_capacity(n); planes.len()];
        for (i, plane) in planes.iter().enumerate() {
            for (j, c) in wire.curves.iter().enumerate() {
                let next = (j + 1) % corners;
                let ends = if c.reversed { [next, j] } else { [j, next] };
                let curve = SpaceCurve::on_surface(plane.clone(), c.pcurve.clone())?;
                let edge = edit.add_placed_edge(
                    &curve,
                    (Umm(0.), Umm(c.pcurve.span())),
                    ends.map(|v| vertices[i][v]),
                    BASE_TOLERANCE,
                )?;
                loops[i].push(
                    Coedge::new(edge, c.reversed).with_pcurve(Some(Arc::new(c.pcurve.clone()))),
                );
                across[i].push(edge);
            }
        }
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
                let bounds = match (uprights[g][j], uprights[g][next]) {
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
                let (surface, same, bounds) = match planar {
                    Some(plane) => {
                        let along = [
                            (uprights[g][j], &plane.pcurves[0]),
                            (uprights[g][next], &plane.pcurves[1]),
                            (Some(low_edge), &plane.caps[0]),
                            (Some(high_edge), &plane.caps[1]),
                        ];
                        let bounds = bounds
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
                        (plane.plane.clone(), plane.same, bounds)
                    }
                    None => (side.clone(), !c.reversed, bounds),
                };
                faces.push(edit.add_placed_face(
                    &surface,
                    same,
                    bounds,
                    joins[j].max(joins[next]),
                )?);
            }
        }
        Ok((loops, joins))
    }
}

/// `wire` with each curve cut where its tangent jumps, and a closed wire of one curve other than a
/// whole circle cut at its middle, so that each piece sweeps a regular side between edges along
/// the path.
fn smooth(wire: &Wire) -> Result<Wire, OpError> {
    let whole = |c: &WireCurve| {
        matches!(c.pcurve.curve(), Curve::Circle(_))
            && c.pcurve.curve().period() == Some(c.pcurve.span())
    };
    let alone = wire.closed && wire.curves.len() == 1;
    let curves = wire
        .curves
        .iter()
        .map(|c| {
            let span = c.pcurve.span();
            let mut cuts = c
                .pcurve
                .curve()
                .derivative_breaks()
                .into_iter()
                .filter(|&(u, continuity)| continuity < 1 && 0. < u.0 && u.0 < span)
                .map(|(u, _)| u.0)
                .collect::<Vec<_>>();
            if alone && cuts.is_empty() && !whole(c) {
                cuts.push(span / 2.);
            }
            if cuts.is_empty() {
                return Ok(vec![c.clone()]);
            }
            let ends = std::iter::once(0.)
                .chain(cuts)
                .chain(std::iter::once(span))
                .collect::<Vec<_>>();
            let mut pieces = ends
                .windows(2)
                .map(|w| {
                    Ok(WireCurve {
                        pcurve: c.pcurve.trimmed(w[0], w[1])?,
                        reversed: c.reversed,
                    })
                })
                .collect::<Result<Vec<_>, OpError>>()?;
            if c.reversed {
                pieces.reverse();
            }
            Ok(pieces)
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    Ok(Wire {
        curves: curves.into_iter().flatten().collect(),
        closed: wire.closed,
    })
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

/// The loops of `region` to sweep as [`smooth`] cuts them, the outer first, running anticlockwise
/// and the holes clockwise; a loop of one circle within rounding of a whole turn is a whole circle.
fn profile(region: &Region) -> Result<Vec<Wire>, OpError> {
    crate::extrude::profile::check(region)?;
    std::iter::once((&region.outer, true))
        .chain(region.holes.iter().map(|hole| (hole, false)))
        .map(|(wire, outer)| {
            let mut wire = wire.clone();
            if let [c] = wire.curves.as_mut_slice()
                && let Curve::Circle(circle) = c.pcurve.curve()
                && rounding::params_equal(circle.span(), circle.period(), circle.period())
            {
                let whole = golf_core::geometry::Circle::new(
                    circle.radius(),
                    circle.period().copysign(circle.arc()),
                )?;
                c.pcurve = Pcurve::new(Curve::Circle(whole), c.pcurve.isometry());
            }
            let (_, anticlockwise) = wire
                .inside(BASE_TOLERANCE)
                .ok_or(OpError::Invalid("a profile loop encloses no area"))?;
            if anticlockwise != outer {
                wire = wire.reversed();
            }
            smooth(&wire)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearly_whole_circle_uses_the_exact_period_and_another_is_cut_in_two() {
        let period = std::f64::consts::TAU;
        for direction in [-1., 1.] {
            for (short, whole) in [(0.5e-12, true), (2e-12, false)] {
                let arc = direction * period * (1. - short);
                let circle = golf_core::geometry::Circle::new(1., arc).expect("valid arc");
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
                let wires = profile(&region).expect("a closed loop");
                let curves = &wires[0].curves;
                // Run anticlockwise either way it was drawn.
                assert!(curves.iter().all(|c| c.reversed == (direction < 0.)));
                match whole {
                    true => {
                        assert_eq!(curves.len(), 1);
                        assert_eq!(curves[0].pcurve.span(), period);
                    }
                    false => {
                        let spans = curves.iter().map(|c| c.pcurve.span()).collect::<Vec<_>>();
                        assert_eq!(spans, [arc.abs() / 2.; 2]);
                    }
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
