/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bvh::Aabb;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::error::GeometryError;
use crate::nurbs::Homogeneous;
use crate::nurbs::KnotVector;
use crate::nurbs::Spline;
use crate::nurbs::bezier;
use crate::nurbs::insert;
use crate::nurbs::knots::BASIS_LEN;
use crate::nurbs::knots::BINOMIAL;
use crate::nurbs::knots::SMALL_LEN;

/// A NURBS surface in three dimensions, with its own knots along `u` and along `v`.
#[derive(Clone, Debug, PartialEq)]
pub struct SplineSurface {
    u: KnotVector,
    v: KnotVector,
    /// u-major: the control point at `(i, j)` is at `i * v_count + j`.
    net: Vec<Homogeneous<Vector3>>,
    /// False when every weight is one.
    rational: bool,
}

/// One Bézier piece of a surface, over the part of the surface's domain it covers.
#[derive(Clone, Debug, PartialEq)]
pub struct BezierPatch {
    /// The surface's `u` parameters the patch covers, from start to end.
    pub u: (f64, f64),
    /// The surface's `v` parameters the patch covers, from start to end.
    pub v: (f64, f64),
    /// The patch's degree along `u` and along `v`.
    pub degrees: [usize; 2],
    /// u-major, `degrees[0] + 1` by `degrees[1] + 1`.
    pub net: Vec<Homogeneous<Vector3>>,
}

/// The most spans [`SplineSurface::extended_smoothly`] carries a side on in. A design
/// value, not rounding.
const MOST_PIECES: usize = 64;

impl SplineSurface {
    /// A surface through the u-major net `points`, which are not multiplied by their weights.
    pub fn new(
        u: KnotVector,
        v: KnotVector,
        points: Vec<Point3>,
        weights: Option<Vec<f64>>,
    ) -> Result<Self, GeometryError> {
        let net = crate::nurbs::homogeneous_points(points, weights)?;
        Self::from_homogeneous(u, v, net)
    }

    /// A surface through the u-major homogeneous `net`. Where every weight is the same, the points
    /// are divided by it, which leaves the shape alone, and the surface is not rational.
    pub fn from_homogeneous(
        u: KnotVector,
        v: KnotVector,
        net: Vec<Homogeneous<Vector3>>,
    ) -> Result<Self, GeometryError> {
        crate::nurbs::check_count(u.control_point_count() * v.control_point_count(), net.len())?;
        crate::nurbs::check_points(&net)?;
        Ok(Self::from_valid(u, v, net))
    }

    /// The caller guarantees one point per control point, each with a finite positive weight.
    pub(in crate::nurbs) fn from_valid(
        u: KnotVector,
        v: KnotVector,
        mut net: Vec<Homogeneous<Vector3>>,
    ) -> Self {
        let rational = crate::nurbs::normalize_weights(&mut net);
        Self {
            u,
            v,
            net,
            rational,
        }
    }

    /// The knots along `u`, which also give the degree and domain along `u`.
    pub fn u_knots(&self) -> &KnotVector {
        &self.u
    }

    /// The knots along `v`, which also give the degree and domain along `v`.
    pub fn v_knots(&self) -> &KnotVector {
        &self.v
    }

    /// Whether the weights differ. When they are all equal they are stored as one, and the
    /// surface is a polynomial.
    pub fn is_rational(&self) -> bool {
        self.rational
    }

    /// The number of control points along u and along v.
    pub fn counts(&self) -> (usize, usize) {
        (self.u.control_point_count(), self.v.control_point_count())
    }

    /// The u-major control net.
    pub fn homogeneous(&self) -> &[Homogeneous<Vector3>] {
        &self.net
    }

    /// The box around the control points, which holds the whole surface.
    pub fn control_box(&self) -> Aabb<Vector3> {
        Aabb::around(self.net.iter().map(Homogeneous::point))
    }

    /// The surface moved by `offset`.
    pub fn translated(&self, offset: &Vector3) -> Result<Self, GeometryError> {
        let net = self
            .net
            .iter()
            .map(|h| Homogeneous {
                weighted: h.weighted + offset * h.weight,
                weight: h.weight,
            })
            .collect();
        Self::from_homogeneous(self.u.clone(), self.v.clone(), net)
    }

    /// The surface `D(u, v) = a(u) - b(v)`, exactly: `u` runs over `a`'s knots and `v` over `b`'s,
    /// so the knots of both stay knots, and a crease of either is a crease of `D`.
    pub fn difference(a: &Spline, b: &Spline) -> Result<Self, GeometryError> {
        // (P_i - Q_j) w_i w_j, from the weighted points w_i P_i and w_j Q_j.
        let net = a
            .homogeneous()
            .iter()
            .flat_map(|p| {
                b.homogeneous().iter().map(move |q| Homogeneous {
                    weighted: p.weighted * q.weight - q.weighted * p.weight,
                    weight: p.weight * q.weight,
                })
            })
            .collect();
        Self::from_homogeneous(a.knots().clone(), b.knots().clone(), net)
    }

    /// The u and v domains as the corners of a box.
    pub fn domain(&self) -> (Point2, Point2) {
        let (u, v) = (self.u.domain(), self.v.domain());
        (Point2::new(u.0, v.0), Point2::new(u.1, v.1))
    }

    /// `uv` wrapped or clamped into the domain in each direction.
    pub fn constrain(&self, uv: Point2) -> Point2 {
        Point2::new(self.u.constrain(uv.x), self.v.constrain(uv.y))
    }

    /// The point at `uv`, which is first wrapped or clamped into the domain.
    pub fn point(&self, uv: Point2) -> Point3 {
        let uv = self.constrain(uv);
        let (span_u, span_v) = (self.u.span(uv.x), self.v.span(uv.y));
        let basis_u = self.u.basis(span_u, uv.x);
        let basis_v = self.v.basis(span_v, uv.y);
        let (p, q) = (self.u.degree(), self.v.degree());
        let count_v = self.v.control_point_count();
        let sum = (0..=p).fold(Homogeneous::zero(), |sum, r| {
            let row = (span_u - p + r) * count_v + span_v - q;
            let across = (0..=q).fold(Homogeneous::zero(), |across, s| {
                across + self.net[row + s] * basis_v[s]
            });
            sum + across * basis_u[r]
        });
        if self.rational {
            sum.point()
        } else {
            sum.weighted
        }
    }

    /// `ders[k][l]` is the point differentiated `k` times by u and `l` times by v, at `uv`, for
    /// `k + l < COUNT`. The other entries are zero. `uv` is first wrapped or clamped into the
    /// domain.
    pub fn derivatives<const COUNT: usize>(&self, uv: Point2) -> [[Vector3; COUNT]; COUNT] {
        self.derivatives_from_left(uv, [false; 2])
    }

    /// [`Self::derivatives`], taken from the span to the left of an interior knot along each axis
    /// where `left` is set. At the domain's ends both use the span of non-zero width inside the
    /// domain.
    pub fn derivatives_from_left<const COUNT: usize>(
        &self,
        uv: Point2,
        left: [bool; 2],
    ) -> [[Vector3; COUNT]; COUNT] {
        match self.u.small() && self.v.small() {
            true => self.derivatives_from_left_in::<SMALL_LEN, COUNT>(uv, left),
            false => self.derivatives_from_left_in::<BASIS_LEN, COUNT>(uv, left),
        }
    }

    fn derivatives_from_left_in<const N: usize, const COUNT: usize>(
        &self,
        uv: Point2,
        left: [bool; 2],
    ) -> [[Vector3; COUNT]; COUNT] {
        let uv = self.constrain(uv);
        let span = |knots: &KnotVector, parameter, left| match left {
            true => knots.span_from_left(parameter),
            false => knots.span(parameter),
        };
        let (span_u, span_v) = (span(&self.u, uv.x, left[0]), span(&self.v, uv.y, left[1]));
        let ders_u = self.u.basis_derivatives_in::<N, COUNT>(span_u, uv.x);
        let ders_v = self.v.basis_derivatives_in::<N, COUNT>(span_v, uv.y);
        let (p, q) = (self.u.degree(), self.v.degree());
        let count_v = self.v.control_point_count();

        let mut homogeneous = [[Homogeneous::zero(); COUNT]; COUNT];
        for k in 0..COUNT.min(p + 1) {
            let mut across = [Homogeneous::<Vector3>::zero(); N];
            for (r, &weight) in ders_u[k][..=p].iter().enumerate() {
                let row = (span_u - p + r) * count_v + span_v - q;
                for (sum, point) in across.iter_mut().zip(&self.net[row..=row + q]) {
                    *sum = *sum + *point * weight;
                }
            }
            for l in 0..(COUNT - k).min(q + 1) {
                homogeneous[k][l] =
                    (0..=q).fold(Homogeneous::zero(), |sum, s| sum + across[s] * ders_v[l][s]);
            }
        }
        if !self.rational {
            return homogeneous.map(|row| row.map(|h| h.weighted));
        }

        let weight = |k: usize, l: usize| homogeneous[k][l].weight;
        let mut ders = [[Vector3::ZERO; COUNT]; COUNT];
        for k in 0..COUNT {
            for l in 0..COUNT - k {
                let mut v = homogeneous[k][l].weighted;
                for j in 1..=l {
                    v -= ders[k][l - j] * (BINOMIAL[l][j] * weight(0, j));
                }
                for i in 1..=k {
                    v -= ders[k - i][l] * (BINOMIAL[k][i] * weight(i, 0));
                    let mut mixed = Vector3::ZERO;
                    for j in 1..=l {
                        mixed += ders[k - i][l - j] * (BINOMIAL[l][j] * weight(i, j));
                    }
                    v -= mixed * BINOMIAL[k][i];
                }
                ders[k][l] = v / weight(0, 0);
            }
        }
        ders
    }

    /// The point at `uv` and its first derivatives by u and by v: what [`Self::derivatives`] gives
    /// with a `COUNT` of 2, to rounding. `uv` is first wrapped or clamped into the domain.
    pub fn point_and_derivatives(&self, uv: Point2) -> (Point3, [Vector3; 2]) {
        match self.u.small() && self.v.small() {
            true => self.point_and_derivatives_in::<SMALL_LEN>(uv),
            false => self.point_and_derivatives_in::<BASIS_LEN>(uv),
        }
    }

    /// [`Self::point_and_derivatives`], working in arrays of `N`, which must be more than either
    /// degree.
    fn point_and_derivatives_in<const N: usize>(&self, uv: Point2) -> (Point3, [Vector3; 2]) {
        let uv = self.constrain(uv);
        let (span_u, span_v) = (self.u.span(uv.x), self.v.span(uv.y));
        let (basis_u, derivative_u) = self.u.basis_and_derivative::<N>(span_u, uv.x);
        let (basis_v, derivative_v) = self.v.basis_and_derivative::<N>(span_v, uv.y);
        let (p, q) = (self.u.degree(), self.v.degree());
        let count_v = self.v.control_point_count();
        let zero = Homogeneous::zero();
        let (mut a, mut a_u, mut a_v) = (zero, zero, zero);
        for r in 0..=p {
            let row = (span_u - p + r) * count_v + span_v - q;
            let (across, across_v) = self.net[row..=row + q]
                .iter()
                .zip(&basis_v)
                .zip(&derivative_v)
                .fold((zero, zero), |(sum, sum_v), ((&h, &n), &d)| {
                    (sum + h * n, sum_v + h * d)
                });
            a = a + across * basis_u[r];
            a_u = a_u + across * derivative_u[r];
            a_v = a_v + across_v * basis_u[r];
        }
        quotient(self.rational, a, [a_u, a_v])
    }

    /// The u basis functions at `u`, which is first wrapped or clamped into the domain, for
    /// evaluating rows at that u again ([`SurfaceRow::point_and_derivatives_with`]).
    pub(crate) fn row_basis(&self, u: f64) -> RowBasis {
        let u = self.u.constrain(u);
        let span = self.u.span(u);
        let (basis, derivative) = self.u.basis_and_derivative::<BASIS_LEN>(span, u);
        RowBasis {
            span,
            basis,
            derivative,
        }
    }

    /// The surface along u at `v`, which is first wrapped or clamped into the domain, for
    /// evaluating many points at one v.
    pub fn row(&self, v: f64) -> SurfaceRow<'_> {
        let mut row = SurfaceRow {
            surface: self,
            points: Vec::new(),
        };
        row.move_to(v);
        row
    }

    /// The curve along v at the fixed parameter `u`.
    pub fn isocurve_u(&self, u: f64) -> Spline {
        let u = self.u.constrain(u);
        let span = self.u.span(u);
        let basis = self.u.basis(span, u);
        let (p, count_v) = (self.u.degree(), self.v.control_point_count());
        let points = (0..count_v)
            .map(|j| {
                (0..=p).fold(Homogeneous::zero(), |sum, r| {
                    sum + self.net[(span - p + r) * count_v + j] * basis[r]
                })
            })
            .collect();
        Spline::from_valid(self.v.clone(), points)
    }

    /// The curve along u at the fixed parameter `v`.
    pub fn isocurve_v(&self, v: f64) -> Spline {
        let v = self.v.constrain(v);
        let span = self.v.span(v);
        let basis = self.v.basis(span, v);
        let (q, (count_u, count_v)) = (self.v.degree(), self.counts());
        let points = (0..count_u)
            .map(|i| {
                (0..=q).fold(Homogeneous::zero(), |sum, s| {
                    sum + self.net[i * count_v + span - q + s] * basis[s]
                })
            })
            .collect();
        Spline::from_valid(self.u.clone(), points)
    }

    /// The same surface with its knots mapped linearly so the domain runs over `u` and `v`.
    pub fn reparameterized(&self, u: (f64, f64), v: (f64, f64)) -> Result<Self, GeometryError> {
        Self::from_homogeneous(
            self.u.reparameterized(u.0, u.1)?,
            self.v.reparameterized(v.0, v.1)?,
            self.net.clone(),
        )
    }

    /// The surface carried on past its domain by `u` (before, after) along `u` and `v` along `v`,
    /// each zero or more, as [`Spline::extended`] carries on its rows: over its domain it is
    /// unchanged. A closed direction is not carried on, as its parameters wrap past its seam; it and
    /// a direction carried on by nothing keep their knots, and so their periods.
    pub fn extended(&self, u: (f64, f64), v: (f64, f64)) -> Result<Self, GeometryError> {
        self.extended_by(|curve, (before, after)| curve.extended(before, after), u, v)
    }

    /// The surface with each column of its net carried on by `u` and then each row by `v`, each
    /// as `carry` carries on the curve through it.
    fn extended_by(
        &self,
        carry: impl Fn(&Spline<Vector3>, (f64, f64)) -> Result<Spline<Vector3>, GeometryError>,
        u: (f64, f64),
        v: (f64, f64),
    ) -> Result<Self, GeometryError> {
        let open = |knots: &KnotVector, by: (f64, f64)| match knots.is_closed() {
            true => (0., 0.),
            false => by,
        };
        let (u, v) = (open(&self.u, u), open(&self.v, v));
        let (nu, nv) = self.counts();
        // Along `u`: each column of the net, one `v` index, as a curve.
        let columns = (0..nv)
            .map(|j| {
                let points = (0..nu).map(|i| self.net[i * nv + j]).collect();
                carried_row(&self.u, points, |c| carry(c, u))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let u_knots = columns[0].0.clone();
        let nu = u_knots.control_point_count();
        // Along `v`: each row of that net, one `u` index.
        let rows = (0..nu)
            .map(|i| {
                let points = columns.iter().map(|(_, c)| c[i]).collect();
                carried_row(&self.v, points, |c| carry(c, v))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let v_knots = rows[0].0.clone();
        let net = rows.into_iter().flat_map(|(_, row)| row).collect();
        Self::from_homogeneous(u_knots, v_knots, net)
    }

    /// The surface carried on as [`Self::extended`] carries it on, with each side carried on in
    /// the fewest of 1, 2, 4 and so on up to 64 spans of equal length that give positive weights,
    /// as [`Spline::extended_in_pieces`] carries on its rows: over its domain it is unchanged,
    /// with the same knots inside it, and a closed direction is not carried on. An error where no
    /// such count of spans gives positive weights.
    pub fn extended_smoothly(&self, u: (f64, f64), v: (f64, f64)) -> Result<Self, GeometryError> {
        // The fewest pieces that suit every column, then every row.
        let fewest = |try_with: &dyn Fn(usize) -> Result<Self, GeometryError>| {
            let mut pieces = 1;
            loop {
                match try_with(pieces) {
                    Err(GeometryError::Weight { .. }) if pieces < MOST_PIECES => pieces *= 2,
                    other => return other,
                }
            }
        };
        let along_u = fewest(&|pieces| {
            self.extended_by(
                |curve, (before, after)| curve.extended_in_pieces(before, after, pieces),
                u,
                (0., 0.),
            )
        })?;
        fewest(&|pieces| {
            along_u.extended_by(
                |curve, (before, after)| curve.extended_in_pieces(before, after, pieces),
                (0., 0.),
                v,
            )
        })
    }

    /// The surface over its domain with clamped knots both ways, as an open surface.
    pub fn clamped(&self) -> Result<Self, GeometryError> {
        let (p, q) = (self.u.degree(), self.v.degree());
        let count_v = self.v.control_point_count();
        let (u, net) = insert::clamped(self.u.knots(), p, &self.net, count_v, self.u.domain());
        let count_u = net.len() / count_v;
        // Rows that run along v, to clamp along v.
        let across = (0..count_v)
            .flat_map(|j| (0..count_u).map(move |i| (i, j)))
            .map(|(i, j)| net[i * count_v + j])
            .collect::<Vec<_>>();
        let (v, across) = insert::clamped(self.v.knots(), q, &across, count_u, self.v.domain());
        let count_v = across.len() / count_u;
        let net = (0..count_u)
            .flat_map(|i| (0..count_v).map(move |j| (i, j)))
            .map(|(i, j)| across[j * count_u + i])
            .collect();
        Ok(Self::from_valid(
            KnotVector::new(u, p, false)?,
            KnotVector::new(v, q, false)?,
            net,
        ))
    }

    /// The surface scaled by `factor` about the origin.
    pub fn scaled(&self, factor: f64) -> Result<Self, GeometryError> {
        let net = self
            .net
            .iter()
            .map(|h| Homogeneous {
                weighted: h.weighted * factor,
                weight: h.weight,
            })
            .collect();
        Self::from_homogeneous(self.u.clone(), self.v.clone(), net)
    }

    /// The surface split into Bézier patches at its knots.
    pub fn bezier_patches(&self) -> Vec<BezierPatch> {
        let (p, q) = (self.u.degree(), self.v.degree());
        let count_v = self.v.control_point_count();
        let mut patches = Vec::new();
        bezier::decompose(self.u.knots(), p, &self.net, count_v, |u, strip| {
            // Rows run along u in the strip; decomposing along v needs rows that run along v.
            let along_v = (0..count_v)
                .flat_map(|j| (0..=p).map(move |i| strip[i * count_v + j]))
                .collect::<Vec<_>>();
            bezier::decompose(self.v.knots(), q, &along_v, p + 1, |v, piece| {
                let net = (0..=p)
                    .flat_map(|i| (0..=q).map(move |j| piece[j * (p + 1) + i]))
                    .collect();
                patches.push(BezierPatch {
                    u,
                    v,
                    degrees: [p, q],
                    net,
                });
            });
        });
        patches
    }

    /// The cross product of the u and v derivatives at `uv`. Not normalised.
    pub fn normal(&self, uv: Point2) -> Vector3 {
        let (_, [su, sv]) = self.point_and_derivatives(uv);
        su.cross(sv)
    }
}

/// The knots and points of the curve through `points` over `knots`, carried on by `carry`, each
/// point keeping its weight against the other rows': a curve whose weights are all equal is made
/// one of weights 1, so those are scaled back.
fn carried_row(
    knots: &KnotVector,
    points: Vec<Homogeneous<Vector3>>,
    carry: impl Fn(&Spline<Vector3>) -> Result<Spline<Vector3>, GeometryError>,
) -> Result<(KnotVector, Vec<Homogeneous<Vector3>>), GeometryError> {
    let first = points.first().map_or(1., |p| p.weight);
    let scale = match points.iter().all(|p| p.weight == first) {
        true => first,
        false => 1.,
    };
    let carried = carry(&Spline::from_homogeneous(knots.clone(), points)?)?;
    Ok((
        carried.knots().clone(),
        carried.homogeneous().iter().map(|h| *h * scale).collect(),
    ))
}

/// A surface along u at one v: for each u control point, the net contracted with the v basis
/// functions and with their derivatives.
#[derive(Clone, Debug)]
pub struct SurfaceRow<'s> {
    surface: &'s SplineSurface,
    points: Vec<[Homogeneous<Vector3>; 2]>,
}

impl SurfaceRow<'_> {
    /// Moves the row to `v`, which is first wrapped or clamped into the domain.
    pub fn move_to(&mut self, v: f64) {
        match self.surface.v.small() {
            true => self.move_to_in::<SMALL_LEN>(v),
            false => self.move_to_in::<BASIS_LEN>(v),
        }
    }

    /// [`Self::move_to`], working in arrays of `N`, which must be more than the v degree.
    fn move_to_in<const N: usize>(&mut self, v: f64) {
        let surface = self.surface;
        let v = surface.v.constrain(v);
        let span = surface.v.span(v);
        let (basis, derivative) = surface.v.basis_and_derivative::<N>(span, v);
        let (q, (count_u, count_v)) = (surface.v.degree(), surface.counts());
        let zero = Homogeneous::zero();
        self.points.clear();
        self.points.extend((0..count_u).map(|i| {
            let first = i * count_v + span - q;
            surface.net[first..=first + q]
                .iter()
                .zip(&basis)
                .zip(&derivative)
                .fold([zero; 2], |[sum, sum_v], ((&h, &n), &d)| {
                    [sum + h * n, sum_v + h * d]
                })
        }));
    }

    /// The point at `u` on the row, which is first wrapped or clamped into the domain, and its
    /// first derivatives by u and by v: what [`SplineSurface::point_and_derivatives`] gives, to
    /// rounding.
    pub fn point_and_derivatives(&self, u: f64) -> (Point3, [Vector3; 2]) {
        match self.surface.u.small() {
            true => self.point_and_derivatives_in::<SMALL_LEN>(u),
            false => self.point_and_derivatives_in::<BASIS_LEN>(u),
        }
    }

    /// [`Self::point_and_derivatives`], working in arrays of `N`, which must be more than the u
    /// degree.
    fn point_and_derivatives_in<const N: usize>(&self, u: f64) -> (Point3, [Vector3; 2]) {
        let knots = &self.surface.u;
        let u = knots.constrain(u);
        let span = knots.span(u);
        let (basis, derivative) = knots.basis_and_derivative::<N>(span, u);
        self.contracted(span, &basis, &derivative)
    }

    /// [`Self::point_and_derivatives`] at the u that `basis`, of this row's surface, was made at.
    pub(crate) fn point_and_derivatives_with(&self, basis: &RowBasis) -> (Point3, [Vector3; 2]) {
        self.contracted(basis.span, &basis.basis, &basis.derivative)
    }

    /// The point and its first derivatives from the u basis functions non-zero on `span` and their
    /// derivatives.
    fn contracted(&self, span: usize, basis: &[f64], derivative: &[f64]) -> (Point3, [Vector3; 2]) {
        let p = self.surface.u.degree();
        let zero = Homogeneous::zero();
        let (a, a_u, a_v) = self.points[span - p..=span]
            .iter()
            .zip(basis)
            .zip(derivative)
            .fold(
                (zero, zero, zero),
                |(a, a_u, a_v), ((&[h, h_v], &n), &d)| (a + h * n, a_u + h * d, a_v + h_v * n),
            );
        quotient(self.surface.rational, a, [a_u, a_v])
    }
}

/// The u basis functions of a surface at one u, and their derivatives, from
/// [`SplineSurface::row_basis`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowBasis {
    span: usize,
    basis: [f64; BASIS_LEN],
    derivative: [f64; BASIS_LEN],
}

/// The point and its first derivatives from the homogeneous point `a` and its derivatives, by the
/// quotient rule where the surface is rational.
fn quotient(
    rational: bool,
    a: Homogeneous<Vector3>,
    derivatives: [Homogeneous<Vector3>; 2],
) -> (Point3, [Vector3; 2]) {
    if !rational {
        return (a.weighted, derivatives.map(|d| d.weighted));
    }
    let point = a.weighted / a.weight;
    (
        point,
        derivatives.map(|d| (d.weighted - point * d.weight) / a.weight),
    )
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;
    use golf_spaces::Vector2;

    use super::*;

    /// A biquadratic sheet with an interior knot along u, and a raised middle control point.
    fn sheet() -> SplineSurface {
        let points = (0..4)
            .flat_map(|i| {
                (0..3).map(move |j| {
                    let z = if (i, j) == (1, 1) || (i, j) == (2, 1) {
                        2.
                    } else {
                        0.
                    };
                    Point3::new(i as f64, j as f64, z)
                })
            })
            .collect();
        SplineSurface::new(
            KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("valid"),
            KnotVector::bezier(2).expect("valid"),
            points,
            None,
        )
        .expect("a 4 by 3 net matches the knots")
    }

    #[test]
    fn small_derivative_arrays_match_full_arrays() {
        for degree in 1..SMALL_LEN {
            let knots = KnotVector::bezier(degree).expect("supported degree");
            let points = (0..(degree + 1) * (degree + 1))
                .map(|i| Point3::new(i as f64, (i % (degree + 1)) as f64, (i % 3) as f64))
                .collect::<Vec<_>>();
            for weights in [
                None,
                Some((0..points.len()).map(|i| 1. + i as f64).collect()),
            ] {
                let surface =
                    SplineSurface::new(knots.clone(), knots.clone(), points.clone(), weights)
                        .expect("square net matches knots");
                for uv in [Point2::ZERO, Point2::new(0.3, 0.7), Point2::ONE] {
                    for left in [[false; 2], [true; 2]] {
                        assert_eq!(
                            surface.derivatives_from_left::<4>(uv, left),
                            surface.derivatives_from_left_in::<BASIS_LEN, 4>(uv, left),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn points_and_derivatives() {
        let sheet = sheet();
        assert_eq!(sheet.point(Point2::new(1., 0.5)), Point3::new(1.5, 1., 1.));
        let ders = sheet.derivatives::<3>(Point2::new(1., 0.5));
        assert_eq!(ders[0][0], Vector3::new(1.5, 1., 1.));
        assert_eq!(ders[1][0], Vector3::new(1., 0., 0.));
        assert_eq!(ders[0][1], Vector3::new(0., 2., 0.));
        assert_eq!(ders[0][2], Vector3::new(0., 0., -8.));
        assert_eq!(ders[2][2], Vector3::ZERO, "k + l above the count");
    }

    /// A flat 3 by 7 patch reparameterized to its side lengths moves at unit speed both ways.
    #[test]
    fn reparameterizing_to_arc_length() {
        let patch = SplineSurface::new(
            KnotVector::bezier(1).expect("valid"),
            KnotVector::bezier(1).expect("valid"),
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(0., 7., 0.),
                Point3::new(3., 0., 0.),
                Point3::new(3., 7., 0.),
            ],
            None,
        )
        .expect("valid");
        let (u, v) = patch.isocurve_lengths(1e-9);
        let rescaled = patch
            .reparameterized((0., u), (0., v))
            .expect("positive lengths");
        assert_eq!(
            rescaled.domain(),
            (Point2::new(0., 0.), Point2::new(3., 7.))
        );
        let ders = rescaled.derivatives::<2>(Point2::new(1.5, 3.5));
        assert_eq!((ders[1][0], ders[0][1]), (Vector3::X, Vector3::Y));
        assert_eq!(
            rescaled.point(Point2::new(1.5, 3.5)),
            patch.point(Point2::new(0.5, 0.5))
        );
    }

    #[test]
    fn isocurves_lie_on_the_surface() {
        let sheet = sheet();
        assert_eq!(
            sheet.isocurve_u(1.).point(0.5),
            sheet.point(Point2::new(1., 0.5))
        );
        assert_eq!(
            sheet.isocurve_v(0.5).point(1.),
            sheet.point(Point2::new(1., 0.5))
        );
    }

    /// A quadratic along u with knots that are not clamped, by a cubic along v with a repeated
    /// interior knot.
    fn unclamped() -> SplineSurface {
        let points = (0..4)
            .flat_map(|i| {
                (0..7).map(move |j| Point3::new(i as f64, j as f64, ((i * 3 + j * 5) % 4) as f64))
            })
            .collect();
        SplineSurface::new(
            KnotVector::new(vec![0., 1., 2.5, 3., 4., 6., 7.], 2, true).expect("valid"),
            KnotVector::new(vec![0., 0., 0., 0., 1., 1., 2., 3., 3., 3., 3.], 3, false)
                .expect("valid"),
            points,
            Some((0..28).map(|k| 1. + 0.25 * (k % 3) as f64).collect()),
        )
        .expect("a 4 by 7 net matches the knots")
    }

    #[test]
    fn a_surface_on_knots_that_are_not_clamped_keeps_its_shape_clamped() {
        /// How far a point of the clamped surface may be from the same point of the other.
        const ROUNDING: f64 = 1e-14;
        let given = unclamped();
        let open = SplineSurface::from_homogeneous(
            KnotVector::unclamped(given.u_knots().knots().to_vec(), 2).expect("in order"),
            given.v_knots().clone(),
            given.homogeneous().to_vec(),
        )
        .expect("the same net");
        let clamped = open.clamped().expect("a domain with width");
        assert_eq!(clamped.u_knots().knots(), [2.5, 2.5, 2.5, 3., 4., 4., 4.]);
        assert_eq!(clamped.counts(), (4, 7));
        let (min, max) = open.domain();
        let apart = (0..=10)
            .flat_map(|i| (0..=10).map(move |j| (i, j)))
            .map(|(i, j)| {
                let uv = min + (max - min) * Vector2::new(i as f64 / 10., j as f64 / 10.);
                (clamped.point(uv) - open.point(uv)).length()
            })
            .fold(0., f64::max);
        assert!(apart <= ROUNDING, "{apart}");
    }

    #[test]
    fn bezier_patches_split_at_the_interior_knot() {
        let patches = sheet().bezier_patches();
        let summary = patches
            .iter()
            .map(|patch| (patch.u, patch.v, patch.net[4].point()))
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            vec![
                ((0., 1.), (0., 1.), Point3::new(1., 1., 2.)),
                ((1., 2.), (0., 1.), Point3::new(2., 1., 2.)),
            ]
        );
        assert_eq!(patches[0].net[7].point(), Point3::new(1.5, 1., 2.));
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "tests use the system math")]
    fn a_row_s_points_and_derivatives_from_a_basis_are_the_general_derivatives() {
        /// How far apart the two may be, relative to the size of the derivatives, by rounding.
        const DERIVATIVE_ROUNDING: f64 = 1e-14;
        // Closed along u over the domain 2 to 6, its first two control points repeated at its end.
        let ring = [(1., 0., 0.), (0., 2., 1.), (-1., 1., 0.), (-1., -1., 2.)]
            .map(|(x, y, z)| Point3::new(x, y, z));
        let closed = SplineSurface::new(
            KnotVector::new((0..9).map(f64::from).collect(), 2, true).expect("knots in order"),
            KnotVector::bezier(1).expect("linear knots"),
            ring.iter()
                .chain(&ring[..2])
                .flat_map(|&p| [p, p + Vector3::new(0.5, 0., 3.)])
                .collect(),
            None,
        )
        .expect("a 6 by 2 net");
        // Rational, bicubic by quadratic, with two spans each way.
        let open = SplineSurface::new(
            KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false).expect("clamped"),
            KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("clamped"),
            (0..5)
                .flat_map(|i| {
                    (0..4).map(move |j| {
                        let (x, y) = (i as f64, j as f64);
                        Point3::new(x, y, ((x * 1.3).sin() + (y * 0.7).cos()) * 1.5)
                    })
                })
                .collect(),
            Some((0..20).map(|k| 1. + 0.4 * (k % 3) as f64).collect()),
        )
        .expect("a 5 by 4 net");
        // Degrees 5 and 4, beyond the small arrays the lower degrees are worked in.
        let high = SplineSurface::new(
            KnotVector::quasi_uniform(5, 8).expect("clamped"),
            KnotVector::quasi_uniform(4, 6).expect("clamped"),
            (0..8)
                .flat_map(|i| {
                    (0..6).map(move |j| {
                        let (x, y) = (f64::from(i), f64::from(j));
                        Point3::new(x, y, (x * 0.9).cos() * (y * 0.4).sin())
                    })
                })
                .collect(),
            Some((0..48).map(|k| 1. + 0.3 * f64::from(k % 4)).collect()),
        )
        .expect("an 8 by 6 net");
        for surface in [closed, open, high] {
            let (lo, hi) = surface.domain();
            let mut row = surface.row(lo.y);
            for i in 0..=20 {
                for j in 0..=20 {
                    let uv = Point2::new(
                        lo.x + (hi.x - lo.x) * f64::from(i) / 20.,
                        lo.y + (hi.y - lo.y) * f64::from(j) / 20.,
                    );
                    let ders = surface.derivatives::<2>(uv);
                    let size = 1. + ders[1][0].length().max(ders[0][1].length());
                    // A row is moved to each v from the one before.
                    row.move_to(uv.y);
                    let (point, [su, sv]) =
                        row.point_and_derivatives_with(&surface.row_basis(uv.x));
                    for (got, want) in [(point, ders[0][0]), (su, ders[1][0]), (sv, ders[0][1])] {
                        assert!(
                            (got - want).length() <= DERIVATIVE_ROUNDING * size,
                            "{got:?} against {want:?} at {uv:?}"
                        );
                    }
                }
            }
        }
    }
}
