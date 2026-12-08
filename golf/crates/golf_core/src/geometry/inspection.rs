/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Estimated distances on trimmed geometry, without tessellation.

use std::sync::Arc;

use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use crate::geometry::Axis;
use crate::geometry::Curve;
use crate::geometry::Domain;
use crate::geometry::Location;
use crate::geometry::Objective;
use crate::geometry::PlacedOwnerRef;
use crate::geometry::Sinusoid;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::meet;
use crate::geometry::meet::Raised;
use crate::geometry::meet::Ranged;
use crate::geometry::meet::Track;

/// Intervals for initial curve samples.
const CURVE_STEPS: usize = 8;
/// Intervals for raised coedge samples.
const BOUNDARY_STEPS: usize = 4;
/// Cells each way for initial interior samples.
const INTERIOR_STEPS: usize = 4;
/// Starts retained across each prepared target.
const MAX_STARTS: usize = 12;
/// Alternating refinements for each pair of starts.
const PAIR_STEPS: usize = 12;
/// Newton steps on both points of a pair together.
const NEWTON_STEPS: usize = 16;
/// Times a Newton step is halved before it is given up.
const HALVINGS: usize = 8;
/// Step, per unit of a parameter and its size, for second derivatives taken as central differences
/// of first ones.
const DIFFERENCE_STEP: f64 = 1e-6;
/// The smallest pivot, as a share of the largest entry, of a Newton system that is solved.
const SINGULAR: f64 = 1e-14;
/// The longest cross product of two unit datum directions that are parallel up to rounding.
const PARALLEL: f64 = 1e-12;

/// Where on its geometry a [`Site`] lies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Parameter {
    /// The site is the point of a [`GeometryWithDomain::Point`].
    Point,
    /// The site is at this parameter of a curve.
    Curve(Umm),
    /// The site is at this parameter inside a face's surface.
    Surface(UVmm),
    /// The site is on a face's boundary, on one coedge of one of its loops.
    Boundary {
        /// The index of the loop in the face's domain.
        loop_index: usize,
        /// The index of the coedge in its loop.
        coedge: usize,
        /// The parameter along the coedge's pcurve.
        u: Umm,
        /// The surface parameter at `u`.
        uv: UVmm,
    },
    /// The site is on this triangle, by index, of a mesh surface.
    Triangle(usize),
    /// The site is on an axis or plane.
    Datum,
}

/// A point on one of the two geometries of a [`Distance`], with where it lies on that geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    /// The point, in the frame both geometries are placed in.
    pub point: Point3,
    /// Where the point lies on its geometry.
    pub parameter: Parameter,
}

/// A geometry that [`distance`] measures to or from, with its trim and placement.
///
/// `D` is how a face holds its [`Domain`]: borrowed in [`Geometry`], shared in
/// [`RetainedGeometry`].
#[derive(Clone, Copy)]
pub enum GeometryWithDomain<'a, D> {
    /// A point.
    Point(Point3),
    /// A range of a curve.
    Curve {
        /// The curve.
        curve: SpaceCurveRef<'a>,
        /// The start and end parameters of the range.
        range: (Umm, Umm),
        /// The placement applied to the curve.
        placement: golf_spaces::Rigid<Isometry3>,
    },
    /// The area of a surface inside a face's loops.
    Face {
        /// The face's surface.
        surface: PlacedOwnerRef<'a, Surface>,
        /// The face's loops, in the surface's parameters.
        domain: D,
        /// The placement applied to the surface.
        placement: golf_spaces::Rigid<Isometry3>,
    },
    /// The triangles of a mesh surface. Another kind of surface has no points here.
    Mesh {
        /// The surface, a [`Surface::Mesh`].
        surface: PlacedOwnerRef<'a, Surface>,
        /// The placement applied to the surface.
        placement: golf_spaces::Rigid<Isometry3>,
    },
    /// An infinite line.
    Axis(Axis),
    /// An infinite plane.
    Plane {
        /// A point on the plane.
        origin: Point3,
        /// The plane's unit normal.
        normal: Vector3,
    },
}

/// A [`GeometryWithDomain`] that borrows its face's domain.
pub type Geometry<'a> = GeometryWithDomain<'a, &'a Domain>;
/// A [`GeometryWithDomain`] that shares its face's domain, so it can outlive the face record.
pub type RetainedGeometry<'a> = GeometryWithDomain<'a, Arc<Domain>>;

/// The nearest or farthest pair of points that [`distance`] found between two geometries.
#[derive(Clone, Debug, PartialEq)]
pub struct Distance {
    /// The point on the first geometry, then the point on the second.
    pub sites: [Site; 2],
    /// The distance between the two points, in millimetres.
    pub distance: f64,
    /// Whether the [`SearchBudget`] ran out, so a nearer or farther pair may be missing.
    pub exhausted: bool,
    /// Whether a search for the farthest point of a face was crowded, as
    /// [`Searched::crowded`](crate::geometry::Searched::crowded) says: a farther point may be
    /// missing.
    pub crowded: bool,
}

/// Counts the search steps of [`distance`].
#[derive(Clone, Debug)]
pub struct SearchBudget {
    /// The steps still allowed.
    pub remaining: usize,
    /// The steps taken.
    pub used: usize,
    /// Whether a step was asked for after none remained.
    pub exhausted: bool,
}

impl SearchBudget {
    /// A budget that allows `limit` steps.
    pub fn new(limit: usize) -> Self {
        Self {
            remaining: limit,
            used: 0,
            exhausted: false,
        }
    }

    /// Whether a step remains. Takes it if so, and otherwise marks the budget exhausted.
    pub fn take(&mut self) -> bool {
        if self.remaining == 0 {
            self.exhausted = true;
            return false;
        }
        self.remaining -= 1;
        self.used += 1;
        true
    }
}

impl<'a, D> GeometryWithDomain<'a, D> {
    /// This geometry moved by `by`.
    ///
    /// # Errors
    ///
    /// A [`PlacementError`](golf_spaces::PlacementError) when `by` composed with the placement
    /// is not a finite isometry.
    pub fn moved(
        self,
        by: golf_spaces::Rigid<Isometry3>,
    ) -> Result<Self, golf_spaces::PlacementError> {
        Ok(match self {
            Self::Point(p) => Self::Point(by * p),
            Self::Curve {
                curve,
                range,
                placement,
            } => Self::Curve {
                curve,
                range,
                placement: by.compose(placement)?,
            },
            Self::Face {
                surface,
                domain,
                placement,
            } => Self::Face {
                surface,
                domain,
                placement: by.compose(placement)?,
            },
            Self::Mesh { surface, placement } => Self::Mesh {
                surface,
                placement: by.compose(placement)?,
            },
            Self::Axis(a) => Self::Axis(a.moved(by)),
            Self::Plane { origin, normal } => Self::Plane {
                origin: by * origin,
                normal: by.transform_vector(normal),
            },
        })
    }

    /// This geometry with its face's domain borrowed.
    pub fn borrowed(&self) -> Geometry<'_>
    where
        D: std::borrow::Borrow<Domain>,
    {
        match self {
            Self::Point(point) => Geometry::Point(*point),
            Self::Curve {
                curve,
                range,
                placement,
            } => Geometry::Curve {
                curve: *curve,
                range: *range,
                placement: *placement,
            },
            Self::Face {
                surface,
                domain,
                placement,
            } => Geometry::Face {
                surface: *surface,
                domain: domain.borrow(),
                placement: *placement,
            },
            Self::Mesh { surface, placement } => Geometry::Mesh {
                surface: *surface,
                placement: *placement,
            },
            Self::Axis(axis) => Geometry::Axis(*axis),
            Self::Plane { origin, normal } => Geometry::Plane {
                origin: *origin,
                normal: *normal,
            },
        }
    }

    /// The curve of a [`Curve`](Self::Curve).
    fn curve(self) -> Option<SpaceCurveRef<'a>> {
        match self {
            Self::Curve { curve, .. } => Some(curve),
            _ => None,
        }
    }

    /// Whether this geometry is an infinite axis or plane.
    pub fn unbounded(&self) -> bool {
        matches!(self, Self::Axis(_) | Self::Plane { .. })
    }
}

struct MovedCurve<'a> {
    curve: SpaceCurveRef<'a>,
    placement: golf_spaces::Rigid<Isometry3>,
}

impl Track<Vector3> for MovedCurve<'_> {
    fn at(&self, u: f64) -> Vector3 {
        self.placement * self.curve.point(Umm(u))
    }
    fn along(&self, u: f64) -> Vector3 {
        self.placement.rotation() * self.curve.tangent(Umm(u))
    }
    fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, golf_spaces::Rigid<Isometry3>)> {
        self.curve
            .sinusoid()
            .and_then(|(s, tf)| Some((s, self.placement.compose(tf).ok()?)))
    }
    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.curve.breaks(lo, hi)
    }
    fn curve(&self) -> Option<(&Curve<Vector3>, golf_spaces::Rigid<Isometry3>)> {
        self.curve
            .curve()
            .and_then(|(c, tf)| Some((c, self.placement.compose(tf).ok()?)))
    }
    fn straight_between_breaks(&self) -> bool {
        self.curve.straight_between_breaks()
    }
}

/// A face's boundary coedge raised through the face's surface.
type RaisedCoedge<'a> = Raised<'a, &'a Arc<Surface>>;

/// Each boundary coedge of a face, raised through its surface in the part frame.
fn raised<'a>(geometry: &'a Geometry<'a>) -> Vec<RaisedCoedge<'a>> {
    match geometry {
        Geometry::Face {
            surface, domain, ..
        } => domain
            .loops()
            .iter()
            .flat_map(|l| {
                l.coedges.iter().map(move |c| Raised {
                    surface,
                    pcurve: &c.pcurve,
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

struct Prepared<'a> {
    geometry: Geometry<'a>,
    seeds: Vec<Site>,
    agreement: f64,
    /// A curve's index, in the part frame.
    curve: Option<Ranged<'a, Vector3, SpaceCurveRef<'a>>>,
    /// The loop and coedge numbers of each of a face's raised coedges, with its index in the part
    /// frame.
    boundary: Vec<(usize, usize, Ranged<'a, Vector3, RaisedCoedge<'a>>)>,
    /// Whether a search for stationary points over the face's surface was crowded.
    crowded: std::cell::Cell<bool>,
}

impl<'a> Prepared<'a> {
    /// `raised` is [`raised`] of `geometry`.
    fn new(
        geometry: Geometry<'a>,
        raised: &'a [RaisedCoedge<'a>],
        curve: Option<&'a SpaceCurveRef<'a>>,
        agreement: f64,
        budget: &mut SearchBudget,
    ) -> Self {
        let curve = match (geometry, curve) {
            (Geometry::Curve { range, .. }, Some(curve)) => {
                Some(Ranged::new(curve, (range.0.0, range.1.0)))
            }
            _ => None,
        };
        let boundary = match geometry {
            Geometry::Face { domain, .. } => domain
                .loops()
                .iter()
                .enumerate()
                .flat_map(|(li, l)| (0..l.coedges.len()).map(move |ci| (li, ci)))
                .zip(raised)
                .map(|((li, ci), r)| {
                    let (a, b) = domain.loops()[li].coedges[ci].ends();
                    (li, ci, Ranged::new(r, (a.0, b.0)))
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut seeds = Vec::new();
        // Sampling stops where the budget runs out.
        'sampling: {
            match geometry {
                Geometry::Point(point) => seeds.push(Site {
                    point,
                    parameter: Parameter::Point,
                }),
                Geometry::Axis(a) => seeds.push(Site {
                    point: a.origin(),
                    parameter: Parameter::Datum,
                }),
                Geometry::Plane { origin, .. } => seeds.push(Site {
                    point: origin,
                    parameter: Parameter::Datum,
                }),
                Geometry::Curve {
                    curve,
                    range,
                    placement,
                } => {
                    for i in 0..=CURVE_STEPS {
                        if !budget.take() {
                            break;
                        }
                        let u = Umm(
                            range.0.0 + (range.1.0 - range.0.0) * i as f64 / CURVE_STEPS as f64
                        );
                        seeds.push(Site {
                            point: placement * curve.point(u),
                            parameter: Parameter::Curve(u),
                        });
                    }
                }
                Geometry::Face {
                    surface,
                    domain,
                    placement,
                } => {
                    let at = |point| placement * (surface.isometry * point);
                    if let Some(uv) = domain.interior_point()
                        && budget.take()
                    {
                        seeds.push(Site {
                            point: at(surface.geometry.point(uv)),
                            parameter: Parameter::Surface(uv),
                        });
                    }
                    for (li, l) in domain.loops().iter().enumerate() {
                        for (ci, c) in l.coedges.iter().enumerate() {
                            for i in 0..=BOUNDARY_STEPS {
                                if !budget.take() {
                                    break 'sampling;
                                }
                                let (a, b) = c.ends();
                                let u = Umm(a.0 + (b.0 - a.0) * i as f64 / BOUNDARY_STEPS as f64);
                                let uv = c.pcurve.point(u);
                                seeds.push(Site {
                                    point: at(surface.geometry.point(uv)),
                                    parameter: Parameter::Boundary {
                                        loop_index: li,
                                        coedge: ci,
                                        u,
                                        uv,
                                    },
                                });
                            }
                        }
                    }
                    if let Some((lo, hi)) = domain.parameter_box() {
                        for i in 0..INTERIOR_STEPS {
                            for j in 0..INTERIOR_STEPS {
                                if !budget.take() {
                                    break 'sampling;
                                }
                                let uv = UVmm(
                                    lo + (hi - lo)
                                        * Vector2::new(
                                            (i as f64 + 0.5) / INTERIOR_STEPS as f64,
                                            (j as f64 + 0.5) / INTERIOR_STEPS as f64,
                                        ),
                                );
                                if domain.locate(uv, 0.) == Location::Inside {
                                    seeds.push(Site {
                                        point: at(surface.geometry.point(uv)),
                                        parameter: Parameter::Surface(uv),
                                    });
                                }
                            }
                        }
                    }
                }
                Geometry::Mesh { surface, placement } => {
                    if let Surface::Mesh(mesh) = surface.as_geometry() {
                        let at = |point| placement * (surface.isometry * point);
                        for i in 0..mesh.facets().triangles().len() {
                            for point in mesh.facets().triangle(i) {
                                if !budget.take() {
                                    break 'sampling;
                                }
                                seeds.push(Site {
                                    point: at(point),
                                    parameter: Parameter::Triangle(i),
                                });
                            }
                        }
                    }
                }
            }
        }
        seeds.retain(|s| s.point.is_finite());
        Self {
            geometry,
            seeds,
            agreement,
            curve,
            boundary,
            crowded: std::cell::Cell::new(false),
        }
    }

    fn nearest(&self, p: Point3, budget: &mut SearchBudget) -> Option<Site> {
        if !budget.take() {
            return None;
        }
        match self.geometry {
            Geometry::Point(point) => Some(Site {
                point,
                parameter: Parameter::Point,
            }),
            Geometry::Axis(a) => Some(Site {
                point: a.origin() + a.direction() * a.position_of(p),
                parameter: Parameter::Datum,
            }),
            Geometry::Plane { origin, normal } => Some(Site {
                point: p - normal * (p - origin).dot(normal),
                parameter: Parameter::Datum,
            }),
            Geometry::Curve { placement, .. } => {
                let found = self
                    .curve
                    .as_ref()?
                    .nearest(placement.inverse_transform_point(p));
                Some(Site {
                    point: placement * found.point,
                    parameter: Parameter::Curve(Umm(found.u)),
                })
            }
            Geometry::Mesh { surface, placement } => {
                let Surface::Mesh(mesh) = surface.as_geometry() else {
                    return None;
                };
                let at = |point| placement * (surface.isometry * point);
                let found = mesh.facets().closest(
                    &surface
                        .isometry
                        .inverse_transform_point(placement.inverse_transform_point(p)),
                )?;
                Some(Site {
                    point: at(found.point),
                    parameter: Parameter::Triangle(found.triangle),
                })
            }
            Geometry::Face {
                surface,
                domain,
                placement,
            } => {
                let at = |point| placement * (surface.isometry * point);
                let (local, in_part) = (
                    surface
                        .isometry
                        .inverse_transform_point(placement.inverse_transform_point(p)),
                    placement.inverse_transform_point(p),
                );
                let mut best = self.seeds.iter().copied().min_by(|a, b| {
                    a.point
                        .distance_squared(p)
                        .total_cmp(&b.point.distance_squared(p))
                });
                // Every raised boundary remains feasible, including holes and artificial limits.
                for (li, ci, index) in &self.boundary {
                    if !budget.take() {
                        return best;
                    }
                    let found = index.nearest(in_part);
                    let u = Umm(found.u);
                    let site = Site {
                        point: placement * found.point,
                        parameter: Parameter::Boundary {
                            loop_index: *li,
                            coedge: *ci,
                            u,
                            uv: domain.loops()[*li].coedges[*ci].pcurve.point(u),
                        },
                    };
                    keep_nearer(&mut best, site, p);
                }
                for hint in std::iter::once(None).chain(
                    self.seeds
                        .iter()
                        .filter_map(|s| match s.parameter {
                            Parameter::Surface(uv) | Parameter::Boundary { uv, .. } => {
                                Some(Some(uv))
                            }
                            _ => None,
                        })
                        .step_by(self.seeds.len().div_ceil(MAX_STARTS).max(1))
                        .take(MAX_STARTS),
                ) {
                    if !budget.take() {
                        break;
                    }
                    let projected = match hint {
                        Some(hint) => surface.geometry.refine_from(&local, hint, self.agreement),
                        None => surface.geometry.project_for_or_within(
                            &local,
                            None,
                            crate::geometry::ProjectionRequest::Foot(self.agreement),
                            self.agreement,
                        ),
                    };
                    let Ok(uv) = projected else {
                        continue;
                    };
                    let uv = domain.in_period_window(surface.geometry.periods(), uv);
                    if domain.locate(uv, 0.) != Location::Outside {
                        keep_nearer(
                            &mut best,
                            Site {
                                point: at(surface.geometry.point(uv)),
                                parameter: Parameter::Surface(uv),
                            },
                            p,
                        );
                    }
                }
                best
            }
        }
    }

    /// The farthest point from `p`: of the seeds, the stationary points of the distance from `p`
    /// over a curve's range or inside a face's trim, and the farthest point along each of a face's
    /// raised boundary coedges.
    fn furthest(&self, p: Point3, budget: &mut SearchBudget) -> Option<Site> {
        let mut best = self.seeds.iter().copied().max_by(|a, b| {
            a.point
                .distance_squared(p)
                .total_cmp(&b.point.distance_squared(p))
        })?;
        let mut keep = |site: Site| {
            if site.point.distance_squared(p) > best.point.distance_squared(p) {
                best = site;
            }
        };
        match self.geometry {
            Geometry::Curve {
                curve, placement, ..
            } => {
                if let Some(index) = &self.curve
                    && budget.take()
                {
                    let u = index
                        .farthest(placement.inverse_transform_point(p), self.agreement)
                        .at;
                    keep(Site {
                        point: placement * curve.point(u),
                        parameter: Parameter::Curve(u),
                    });
                }
            }
            Geometry::Face {
                surface,
                domain,
                placement,
            } => {
                // The point in the surface's frame, and a surface point in the part's.
                let local = surface
                    .isometry
                    .inverse_transform_point(placement.inverse_transform_point(p));
                let at = |point| placement * (surface.isometry * point);
                if let Some((lo, hi)) = domain.parameter_box()
                    && budget.take()
                {
                    let searched = surface
                        .geometry
                        .stationary(Objective::DistanceTo(local), [UVmm(lo), UVmm(hi)]);
                    self.crowded.set(self.crowded.get() || searched.crowded);
                    searched
                        .found
                        .into_iter()
                        .map(|s| domain.in_period_window(surface.geometry.periods(), s.at))
                        .filter(|&uv| domain.locate(uv, 0.) != Location::Outside)
                        .for_each(|uv| {
                            keep(Site {
                                point: at(surface.geometry.point(uv)),
                                parameter: Parameter::Surface(uv),
                            });
                        });
                }
                // Each boundary coedge on its own, so that a hole cannot hide an outer extreme.
                let in_part = placement.inverse_transform_point(p);
                for (li, ci, index) in &self.boundary {
                    if !budget.take() {
                        break;
                    }
                    let u = index.farthest(in_part, self.agreement).at;
                    let uv = domain.loops()[*li].coedges[*ci].pcurve.point(u);
                    keep(Site {
                        point: placement * index.track().at(u.0),
                        parameter: Parameter::Boundary {
                            loop_index: *li,
                            coedge: *ci,
                            u,
                            uv,
                        },
                    });
                }
            }
            _ => {}
        }
        Some(best)
    }

    fn extreme(&self, p: Point3, maximum: bool, budget: &mut SearchBudget) -> Option<Site> {
        if maximum {
            self.furthest(p, budget)
        } else {
            self.nearest(p, budget)
        }
    }

    /// Coordinates for Newton steps from `site`: the target's own parameters, those of the
    /// boundary coedge the site is on, or none.
    fn chart(&self, site: Site) -> (Chart, [f64; 2]) {
        match (self.geometry, site.parameter) {
            (Geometry::Curve { .. }, Parameter::Curve(u)) => (Chart::Own, [u.0, 0.]),
            (Geometry::Face { .. }, Parameter::Surface(uv)) => (Chart::Own, uv.0.to_array()),
            (
                Geometry::Face { .. },
                Parameter::Boundary {
                    loop_index,
                    coedge,
                    u,
                    ..
                },
            ) => (Chart::Coedge { loop_index, coedge }, [u.0, 0.]),
            (Geometry::Axis(a), _) => (Chart::Own, [a.position_of(site.point), 0.]),
            (Geometry::Plane { origin, normal }, _) => {
                let (e0, e1) = normal.any_orthonormal_pair();
                (
                    Chart::Own,
                    [(site.point - origin).dot(e0), (site.point - origin).dot(e1)],
                )
            }
            _ => (Chart::Fixed(site), [0.; 2]),
        }
    }

    /// How many of `chart`'s coordinates [`at`](Self::at) takes; the others are ignored.
    fn dimensions(&self, chart: Chart) -> usize {
        match (chart, self.geometry) {
            (Chart::Fixed(_), _) => 0,
            (Chart::Coedge { .. }, _) => 1,
            (Chart::Own, Geometry::Curve { .. } | Geometry::Axis(_)) => 1,
            (Chart::Own, Geometry::Face { .. } | Geometry::Plane { .. }) => 2,
            (Chart::Own, Geometry::Point(_) | Geometry::Mesh { .. }) => 0,
        }
    }

    /// The site at coordinates `x` of `chart`; `None` outside the curve's range, the coedge's
    /// ends or the face's trim.
    fn at(&self, chart: Chart, x: [f64; 2]) -> Option<Site> {
        match (chart, self.geometry) {
            (Chart::Fixed(site), _) => Some(site),
            (
                Chart::Coedge { loop_index, coedge },
                Geometry::Face {
                    surface,
                    domain,
                    placement,
                },
            ) => {
                let c = &domain.loops()[loop_index].coedges[coedge];
                let (a, b) = c.ends();
                if !(a.0.min(b.0)..=a.0.max(b.0)).contains(&x[0]) {
                    return None;
                }
                let u = Umm(x[0]);
                let uv = c.pcurve.point(u);
                Some(Site {
                    point: placement * surface.point(uv),
                    parameter: Parameter::Boundary {
                        loop_index,
                        coedge,
                        u,
                        uv,
                    },
                })
            }
            (Chart::Coedge { .. }, _) => None,
            (Chart::Own, Geometry::Point(point)) => Some(Site {
                point,
                parameter: Parameter::Point,
            }),
            (
                Chart::Own,
                Geometry::Curve {
                    curve,
                    range,
                    placement,
                },
            ) => (range.0.0..=range.1.0).contains(&x[0]).then(|| Site {
                point: placement * curve.point(Umm(x[0])),
                parameter: Parameter::Curve(Umm(x[0])),
            }),
            (
                Chart::Own,
                Geometry::Face {
                    surface,
                    domain,
                    placement,
                },
            ) => {
                let uv = domain
                    .in_period_window(surface.geometry.periods(), UVmm(Vector2::from_array(x)));
                (domain.locate(uv, 0.) != Location::Outside).then(|| Site {
                    point: placement * surface.point(uv),
                    parameter: Parameter::Surface(uv),
                })
            }
            (Chart::Own, Geometry::Axis(a)) => Some(Site {
                point: a.origin() + a.direction() * x[0],
                parameter: Parameter::Datum,
            }),
            (Chart::Own, Geometry::Plane { origin, normal }) => {
                let (e0, e1) = normal.any_orthonormal_pair();
                Some(Site {
                    point: origin + e0 * x[0] + e1 * x[1],
                    parameter: Parameter::Datum,
                })
            }
            (Chart::Own, Geometry::Mesh { .. }) => None,
        }
    }

    /// The derivatives of [`at`](Self::at)'s point by each of `chart`'s coordinates.
    fn derivatives(&self, chart: Chart, x: [f64; 2]) -> [Vector3; 2] {
        match (chart, self.geometry) {
            (
                Chart::Coedge { loop_index, coedge },
                Geometry::Face {
                    surface,
                    domain,
                    placement,
                },
            ) => {
                let c = &domain.loops()[loop_index].coedges[coedge];
                let [du, dv] = surface.geometry.derivatives(c.pcurve.point(Umm(x[0])));
                let along = c.pcurve.tangent(Umm(x[0]));
                [
                    placement.rotation()
                        * surface.isometry.rotation()
                        * (du * along.x + dv * along.y),
                    Vector3::ZERO,
                ]
            }
            (
                Chart::Own,
                Geometry::Curve {
                    curve, placement, ..
                },
            ) => [
                placement.rotation() * curve.tangent(Umm(x[0])),
                Vector3::ZERO,
            ],
            (
                Chart::Own,
                Geometry::Face {
                    surface, placement, ..
                },
            ) => surface
                .geometry
                .derivatives(UVmm(Vector2::from_array(x)))
                .map(|d| placement.rotation() * surface.isometry.rotation() * d),
            (Chart::Own, Geometry::Axis(a)) => [a.direction(), Vector3::ZERO],
            (Chart::Own, Geometry::Plane { normal, .. }) => {
                let (e0, e1) = normal.any_orthonormal_pair();
                [e0, e1]
            }
            _ => [Vector3::ZERO; 2],
        }
    }
}

/// Coordinates for Newton steps on a target.
#[derive(Clone, Copy)]
enum Chart {
    /// The site does not move.
    Fixed(Site),
    /// The target's own parameters: a curve's, a face surface's, along an axis or across a plane.
    Own,
    /// Along one boundary coedge of a face.
    Coedge { loop_index: usize, coedge: usize },
}

fn keep_nearer(best: &mut Option<Site>, site: Site, p: Point3) {
    if site.point.is_finite()
        && best.is_none_or(|b| site.point.distance_squared(p) < b.point.distance_squared(p))
    {
        *best = Some(site);
    }
}

/// Whether `candidate` is nearer than `over`, or further for a maximum.
fn better(candidate: [Site; 2], over: Option<[Site; 2]>, maximum: bool) -> bool {
    let d = candidate[0].point.distance_squared(candidate[1].point);
    d.is_finite()
        && over.is_none_or(|q| {
            let e = q[0].point.distance_squared(q[1].point);
            if maximum { d > e } else { d < e }
        })
}

/// `pair` after Newton steps on both its points together, each kept only where it brings them
/// nearer, or further apart for a maximum, and stays on its target.
fn refine<'p>(
    a: &Prepared<'p>,
    b: &Prepared<'p>,
    pair: [Site; 2],
    maximum: bool,
    agreement: f64,
    budget: &mut SearchBudget,
) -> [Site; 2] {
    let ((ca, xa), (cb, xb)) = (a.chart(pair[0]), b.chart(pair[1]));
    let sides = [(a, ca, 1.), (b, cb, -1.)];
    let active = |k: usize| {
        let (target, chart, _) = sides[k / 2];
        k % 2 < target.dimensions(chart)
    };
    if !(0..4).any(active) {
        return pair;
    }
    let mut x = [xa[0], xa[1], xb[0], xb[1]];
    let mut best = pair;
    for _ in 0..NEWTON_STEPS {
        if !budget.take() {
            break;
        }
        let r = best[0].point - best[1].point;
        let coordinates = |side: usize| [x[2 * side], x[2 * side + 1]];
        // The derivatives of `r` by each coordinate, and of those by each coordinate of the same
        // side, as central differences.
        let first: [Vector3; 4] = std::array::from_fn(|k| {
            let (target, chart, sign) = sides[k / 2];
            target.derivatives(chart, coordinates(k / 2))[k % 2] * sign
        });
        let second = |k: usize, l: usize| {
            let (target, chart, sign) = sides[k / 2];
            let h = DIFFERENCE_STEP * (1. + x[l].abs());
            let shifted = |by: f64| {
                let mut at = coordinates(k / 2);
                at[l % 2] += by;
                target.derivatives(chart, at)[k % 2] * sign
            };
            (shifted(h) - shifted(-h)) / (2. * h)
        };
        let gradient: [f64; 4] =
            std::array::from_fn(|k| if active(k) { first[k].dot(r) } else { 0. });
        let hessian: [[f64; 4]; 4] = std::array::from_fn(|k| {
            std::array::from_fn(|l| match (active(k), active(l)) {
                (true, true) if k / 2 == l / 2 => first[k].dot(first[l]) + second(k, l).dot(r),
                (true, true) => first[k].dot(first[l]),
                _ if k == l => 1.,
                _ => 0.,
            })
        });
        let Some(step) = solve(hessian, gradient.map(|g| -g)) else {
            break;
        };
        // A step that moves the points no further than the agreement is tried once, unhalved.
        let reach: f64 = (0..4).map(|k| first[k].length() * step[k].abs()).sum();
        let tries = if reach <= agreement { 1 } else { HALVINGS };
        let accepted = (0..tries).map(|i| 0.5f64.powi(i as i32)).find_map(|share| {
            if !budget.take() {
                return None;
            }
            let next: [f64; 4] = std::array::from_fn(|k| x[k] + step[k] * share);
            let sites = [a.at(ca, [next[0], next[1]])?, b.at(cb, [next[2], next[3]])?];
            better(sites, Some(best), maximum).then_some((next, sites))
        });
        let Some((next, sites)) = accepted else {
            break;
        };
        (x, best) = (next, sites);
        if reach <= agreement {
            break;
        }
    }
    best
}

/// The solution of `matrix * x = rhs`; `None` where the matrix is singular.
fn solve(mut matrix: [[f64; 4]; 4], mut rhs: [f64; 4]) -> Option<[f64; 4]> {
    let scale = matrix.iter().flatten().fold(0f64, |m, v| m.max(v.abs()));
    for column in 0..4 {
        let pivot = (column..4)
            .max_by(|&i, &j| matrix[i][column].abs().total_cmp(&matrix[j][column].abs()))?;
        let largest = matrix[pivot][column].abs();
        if largest.is_nan() || largest <= SINGULAR * scale {
            return None;
        }
        matrix.swap(column, pivot);
        rhs.swap(column, pivot);
        let (above, below) = matrix.split_at_mut(column + 1);
        let pivot_row = above[column];
        let pivot_rhs = rhs[column];
        for (row, value) in below.iter_mut().zip(&mut rhs[column + 1..]) {
            let factor = row[column] / pivot_row[column];
            row.iter_mut()
                .zip(pivot_row)
                .skip(column)
                .for_each(|(entry, p)| *entry -= factor * p);
            *value -= factor * pivot_rhs;
        }
    }
    let mut x = [0.; 4];
    for row in (0..4).rev() {
        let known: f64 = (row + 1..4).map(|k| matrix[row][k] * x[k]).sum();
        x[row] = (rhs[row] - known) / matrix[row][row];
    }
    Some(x)
}

/// The nearest pair of points between `a` and `b`, or with `maximum` the farthest, estimated
/// without a mesh.
///
/// Points closer than `agreement`, in millimetres, count as one. Each step takes one from
/// `budget`. Returns `None` when `agreement` is not finite and positive, when `maximum` is asked
/// of an [`unbounded`](GeometryWithDomain::unbounded) geometry, or when no pair is found within
/// the budget.
pub fn distance<A: std::borrow::Borrow<Domain>, B: std::borrow::Borrow<Domain>>(
    a: GeometryWithDomain<'_, A>,
    b: GeometryWithDomain<'_, B>,
    maximum: bool,
    agreement: f64,
    budget: &mut SearchBudget,
) -> Option<Distance> {
    let a = a.borrowed();
    let b = b.borrowed();
    if !agreement.is_finite() || agreement <= 0. {
        return None;
    }
    if maximum && (a.unbounded() || b.unbounded()) {
        return None;
    }
    if !maximum {
        if let (
            Geometry::Curve {
                curve: ca,
                range: ra,
                placement: ta,
            },
            Geometry::Curve {
                curve: cb,
                range: rb,
                placement: tb,
            },
        ) = (a, b)
        {
            if !budget.take() {
                return None;
            }
            let d = meet::closest(
                &MovedCurve {
                    curve: ca,
                    placement: ta,
                },
                (ra.0.0, ra.1.0),
                &MovedCurve {
                    curve: cb,
                    placement: tb,
                },
                (rb.0.0, rb.1.0),
                agreement,
            );
            return Some(Distance {
                sites: [
                    Site {
                        point: d.points[0],
                        parameter: Parameter::Curve(Umm(d.a)),
                    },
                    Site {
                        point: d.points[1],
                        parameter: Parameter::Curve(Umm(d.b)),
                    },
                ],
                distance: d.distance,
                exhausted: budget.exhausted,
                crowded: false,
            });
        }
        if let Some(points) = datum_distance(a, b) {
            if !budget.take() {
                return None;
            }
            return Some(Distance {
                sites: points.map(|point| Site {
                    point,
                    parameter: Parameter::Datum,
                }),
                distance: points[0].distance(points[1]),
                exhausted: budget.exhausted,
                crowded: false,
            });
        }
    }
    let (raised_a, raised_b) = (raised(&a), raised(&b));
    let (curve_a, curve_b) = (a.curve(), b.curve());
    let (a, b) = (
        Prepared::new(a, &raised_a, curve_a.as_ref(), agreement, budget),
        Prepared::new(b, &raised_b, curve_b.as_ref(), agreement, budget),
    );
    for (side, point) in [(0, a.geometry), (1, b.geometry)] {
        if let Geometry::Point(p) = point {
            let (fixed, other) = if side == 0 { (&a, &b) } else { (&b, &a) };
            let point = Site {
                point: p,
                parameter: Parameter::Point,
            };
            let [_, site] = refine(
                fixed,
                other,
                [point, other.extreme(p, maximum, budget)?],
                maximum,
                agreement,
                budget,
            );
            let sites = if side == 0 {
                [point, site]
            } else {
                [site, point]
            };
            return Some(Distance {
                sites,
                distance: p.distance(site.point),
                exhausted: budget.exhausted,
                crowded: a.crowded.get() || b.crowded.get(),
            });
        }
    }
    let mut best: Option<[Site; 2]> = None;
    // The points of `a` and of `b` that earlier searches for a maximum found farthest points at.
    // Each step of such a search moves the pair no nearer together, so a search that reaches one
    // of them goes on as an earlier one did, from a pair no farther apart, and is stopped.
    let mut reached: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
    for (side, seeds) in [(0, &a.seeds), (1, &b.seeds)] {
        let (first, second) = if side == 0 { (&a, &b) } else { (&b, &a) };
        for &seed in seeds
            .iter()
            .step_by(seeds.len().div_ceil(MAX_STARTS).max(1))
            .take(MAX_STARTS)
        {
            if !budget.take() {
                break;
            }
            // Pairs on `first` and `second`, in that order.
            let mut found: Option<[Site; 2]> = None;
            let mut repeated = false;
            let mut chain: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
            let mut repeats = |on: usize, site: Site| {
                let repeat = maximum
                    && reached[on]
                        .iter()
                        .any(|r| r.distance(site.point) <= agreement);
                chain[on].push(site.point);
                repeat
            };
            let mut x = seed;
            for _ in 0..PAIR_STEPS {
                let Some(y) = second.extreme(x.point, maximum, budget) else {
                    break;
                };
                if repeats(1 - side, y) {
                    repeated = true;
                    break;
                }
                if better([x, y], found, maximum) {
                    found = Some([x, y]);
                }
                let Some(next) = first.extreme(y.point, maximum, budget) else {
                    break;
                };
                if repeats(side, next) {
                    repeated = true;
                    break;
                }
                if better([next, y], found, maximum) {
                    found = Some([next, y]);
                }
                if next.point.distance(x.point) <= agreement {
                    break;
                }
                x = next;
            }
            if maximum {
                reached
                    .iter_mut()
                    .zip(chain)
                    .for_each(|(all, new)| all.extend(new));
            }
            let Some(found) = found.filter(|_| !repeated) else {
                continue;
            };
            let [on_first, on_second] = refine(first, second, found, maximum, agreement, budget);
            let pair = if side == 0 {
                [on_first, on_second]
            } else {
                [on_second, on_first]
            };
            if better(pair, best, maximum) {
                best = Some(pair);
            }
        }
    }
    best.map(|sites| Distance {
        distance: sites[0].point.distance(sites[1].point),
        sites,
        exhausted: budget.exhausted,
        crowded: a.crowded.get() || b.crowded.get(),
    })
}

fn datum_distance(a: Geometry<'_>, b: Geometry<'_>) -> Option<[Point3; 2]> {
    match (a, b) {
        (Geometry::Axis(a), Geometry::Axis(b)) => Some(a.nearest_points(&b, PARALLEL)),
        (Geometry::Axis(a), Geometry::Plane { origin, normal }) => {
            let denom = a.direction().dot(normal);
            let p = if denom.abs() <= PARALLEL {
                a.origin()
            } else {
                a.origin() + a.direction() * (origin - a.origin()).dot(normal) / denom
            };
            Some([p, p - normal * (p - origin).dot(normal)])
        }
        (Geometry::Plane { .. }, Geometry::Axis(_)) => datum_distance(b, a).map(|[a, b]| [b, a]),
        (
            Geometry::Plane {
                origin: a,
                normal: u,
            },
            Geometry::Plane {
                origin: b,
                normal: v,
            },
        ) => {
            let d = u.cross(v);
            if d.length() <= PARALLEL {
                return Some([a, a - v * (a - b).dot(v)]);
            }
            let p = a + ((b - a).dot(v) / d.length_squared()) * d.cross(u);
            Some([p, p])
        }
        _ => None,
    }
}
