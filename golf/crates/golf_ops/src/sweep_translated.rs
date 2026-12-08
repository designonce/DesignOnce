/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::nurbs::Homogeneous;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::NurbsCurve;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::OpError;
use crate::cap;
use crate::cap::Cap;
use crate::cap::Caps;
use crate::cap::Coedge;
use crate::cap::EdgeKey;
use crate::check::Empty;
use crate::check::checked;
use crate::orient;

/// The refusal of a path that does not rise all along the profile's normal.
const NOT_RISING: &str = "a translational sweep's path must rise along the profile's normal at \
                          every point, or fall at every point";
/// How many times a Bézier span of the path whose control points do not rise is halved to show
/// that the span itself rises. A design value: a path that levels off for a moment is refused
/// after this many halvings.
const HALVINGS: usize = 16;

/// The solid `region`, on the plane `plane` places, sweeps without turning along `path`: each
/// point of the region follows the path moved to start there. The path's pieces must join end to
/// end within `BASE_TOLERANCE` and rise along the plane's normal at every point, or fall at every
/// point.
///
/// # Errors
///
/// [`OpError::Invalid`] when `path` is empty or its pieces do not join end to end. It is also
/// [`OpError::Invalid`] when the path does not rise at every point, or fall at every point.
/// [`OpError::Unsupported`] when a piece is a helix, of one radius or two, or a curve other than a
/// line, arc, ellipse or NURBS curve.
/// [`OpError::Invalid`] when a loop of `region` is open or has no curves, loops cross or touch, or
/// a hole is outside the outer loop or inside another hole.
/// [`OpError::Geometry`] when `plane` is not a rigid transform. Other errors when a face cannot be
/// built or the result is not valid.
pub fn sweep_translated(
    region: &Region,
    plane: &Isometry<3>,
    path: &[Placed<Curve<Vector3>>],
) -> Result<(Part, OperationRecord), OpError> {
    checked(
        build(
            Profile::Region(region),
            golf_spaces::Rigid::new(*plane)?,
            path,
            Caps::On,
        )?,
        Empty::Refused,
    )
}

/// The sides of [`sweep_translated`] without the profile at the path's ends: a part of sheets, one
/// for the sides of each of a region's loops, or one for the sides of a chain.
///
/// # Errors
///
/// The errors of [`sweep_translated`]. [`OpError::Invalid`] also when a chain is closed, has no
/// curves or meets itself.
pub fn sweep_translated_open(
    profile: Profile<'_>,
    plane: &Isometry<3>,
    path: &[Placed<Curve<Vector3>>],
) -> Result<(Part, OperationRecord), OpError> {
    crate::sheets::opened(build(
        profile,
        golf_spaces::Rigid::new(*plane)?,
        path,
        Caps::Off,
    )?)
}

fn build(
    profile: Profile<'_>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    path: &[Placed<Curve<Vector3>>],
    caps: Caps,
) -> Result<Operation, OpError> {
    let wires = match profile {
        Profile::Region(region) => {
            crate::extrude::profile::check(region)?;
            let region = crate::extrude::profile::merged(region);
            std::iter::once(region.outer)
                .chain(region.holes)
                .collect::<Vec<_>>()
        }
        Profile::Chain(chain) => {
            crate::extrude::profile::check_chain(chain)?;
            vec![crate::extrude::profile::merged_wire(chain)]
        }
    };
    let pieces = path.iter().map(Piece::new).collect::<Result<Vec<_>, _>>()?;
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Err(OpError::Invalid("a translational sweep needs a path"));
    };
    if pieces
        .windows(2)
        .any(|w| (w[1].start - w[0].end).length() > BASE_TOLERANCE)
    {
        return Err(OpError::Invalid(
            "a translational sweep's path pieces must join end to end",
        ));
    }
    let origin = first.start;
    let offsets = pieces
        .iter()
        .map(|p| p.start - origin)
        .chain([last.end - origin])
        .collect::<Vec<_>>();
    let normal = plane.rotation() * Vector3::Z;
    let rise = (last.end - origin).dot(normal);
    let (up, rising) =
        match rounding::sign(rise, rounding::of(rounding::size_of([origin, last.end]))) {
            rounding::Sign::Positive => (normal, true),
            rounding::Sign::Negative => (-normal, false),
            rounding::Sign::Zero | rounding::Sign::Unknown => {
                return Err(OpError::Invalid(NOT_RISING));
            }
        };
    let rises = pieces
        .iter()
        .flat_map(|p| p.nurbs.bezier_segments())
        .map(|span| span_rises(span.points, up, HALVINGS))
        .collect::<Result<Vec<_>, _>>()?;
    if !rises.into_iter().all(|rises| rises) {
        return Err(OpError::Invalid(NOT_RISING));
    }
    let mut operation = Operation::construction()?;
    {
        let mut edit = operation.batch()?;
        let ends = offsets
            .iter()
            .map(|&o| Cap::new(&mut edit, plane.translated(o)?))
            .collect::<Result<Vec<_>, OpError>>()?;
        let mut sweep = Sweeping {
            edit: &mut edit,
            plane,
            pieces: &pieces,
            offsets: &offsets,
            origin,
            caps: &ends,
            rising,
            faces: Vec::new(),
        };
        let (mut bottoms, mut tops) = (Vec::new(), Vec::new());
        for wire in &wires {
            let (bottom, top) = sweep.wire(wire)?;
            bottoms.push(bottom);
            tops.push(top);
        }
        let rising = sweep.rising;
        let mut faces = sweep.faces;
        let (Some(bottom), Some(top)) = (ends.first(), ends.last()) else {
            return Err(OpError::Invalid("a translational sweep needs a path"));
        };
        if caps == Caps::On {
            faces.push(bottom.face(&mut edit, bottoms, !rising)?);
            faces.push(top.face(&mut edit, tops, rising)?);
        }
        let bounding = edit.add_shell(faces)?;
        edit.add_body(bounding, Vec::new(), None)?;
        edit.materialize()?;
    }
    Ok(operation)
}

/// Whether the Bézier span with control points `points` rises along `up` all along: where its
/// control points rise one after another, each height is met once; otherwise its halves are tried,
/// `halvings` more times at most.
fn span_rises(
    points: Vec<Homogeneous<Vector3>>,
    up: Vector3,
    halvings: usize,
) -> Result<bool, OpError> {
    let corners = points.iter().map(Homogeneous::point).collect::<Vec<_>>();
    let error = rounding::of(rounding::size_of(corners.iter().copied()));
    let rises =
        |a: Vector3, b: Vector3| rounding::sign((b - a).dot(up), error) == rounding::Sign::Positive;
    let (Some(&start), Some(&end)) = (corners.first(), corners.last()) else {
        return Ok(false);
    };
    if !rises(start, end) {
        return Ok(false);
    }
    if corners.windows(2).all(|w| rises(w[0], w[1])) {
        return Ok(true);
    }
    if halvings == 0 {
        return Ok(false);
    }
    let degree = points.len() - 1;
    let span = NurbsCurve::from_homogeneous(
        KnotVector::bezier(degree).map_err(GeometryError::from)?,
        points,
    )
    .map_err(GeometryError::from)?;
    let (a, b) = span.split(0.5).map_err(GeometryError::from)?;
    Ok(span_rises(a.homogeneous().to_vec(), up, halvings - 1)?
        && span_rises(b.homogeneous().to_vec(), up, halvings - 1)?)
}

/// One piece of the path, and the same curve as an exact NURBS in space.
struct Piece<'a> {
    curve: &'a Placed<Curve<Vector3>>,
    nurbs: NurbsCurve<Vector3>,
    start: Point3,
    end: Point3,
    /// The unit direction of a line.
    straight: Option<Vector3>,
}

impl<'a> Piece<'a> {
    fn new(curve: &'a Placed<Curve<Vector3>>) -> Result<Self, OpError> {
        if let Curve::Sinusoid(_) | Curve::Spiral(_) = *curve.as_geometry() {
            return Err(OpError::Unsupported("a translational sweep along a helix"));
        }
        let nurbs = exact_nurbs(&curve.geometry, |v| curve.isometry * v)?;
        let span = curve.geometry.span();
        let straight = match *curve.as_geometry() {
            Curve::Line(_) => Some(curve.isometry.rotation() * curve.geometry.tangent(Umm(0.))),
            _ => None,
        };
        Ok(Self {
            curve,
            nurbs,
            start: curve.isometry * curve.geometry.point(Umm(0.)),
            end: curve.isometry * curve.geometry.point(Umm(span)),
            straight,
        })
    }

    fn point(&self, u: f64) -> Point3 {
        self.curve.isometry * self.curve.geometry.point(Umm(u))
    }
}

/// `curve` as a NURBS with the same shape, its knots from zero to the curve's span, each control
/// point placed by `place`: lines, arcs of circles and ellipses, and NURBS.
fn exact_nurbs(
    curve: &Curve<Vector3>,
    place: impl Fn(Vector3) -> Point3,
) -> Result<NurbsCurve<Vector3>, OpError> {
    let span = curve.span();
    let nurbs = match curve {
        Curve::Line(_) => NurbsCurve::new(
            KnotVector::new(vec![0., 0., span, span], 1, false).map_err(GeometryError::from)?,
            vec![curve.point(Umm(0.)), curve.point(Umm(span))],
            None,
        ),
        Curve::Circle(c) => conic(
            [c.radius(); 2],
            0.,
            c.arc() / c.radius(),
            [span, c.period()],
        ),
        Curve::Ellipse(e) => conic(
            [e.x_radius(), e.y_radius()],
            e.start(),
            e.arc() / e.scale(),
            [span, e.period()],
        ),
        Curve::Nurbs(n) => Ok(n.nurbs().clone()),
        _ => {
            return Err(OpError::Unsupported(
                "translational sweeps of curves other than lines, arcs, ellipses and NURBS",
            ));
        }
    }
    .map_err(GeometryError::from)?;
    let placed = nurbs
        .homogeneous()
        .iter()
        .map(|h| Homogeneous::new(place(h.point()), h.weight))
        .collect();
    Ok(NurbsCurve::from_homogeneous(nurbs.knots().clone(), placed).map_err(GeometryError::from)?)
}

/// The arc of the ellipse `(radii[0] cos θ, radii[1] sin θ)` in the plane z = 0 from `θ = start`
/// for `turn` radians, as a rational quadratic NURBS whose knots run from zero to `span`, closed
/// where the span is the whole `period`.
fn conic(
    radii: [f64; 2],
    start: f64,
    turn: f64,
    [span, period]: [f64; 2],
) -> Result<NurbsCurve<Vector3>, golf_core::nurbs::NurbsError> {
    let closed = rounding::params_equal(span, period, period);
    NurbsCurve::arc(
        Vector3::ZERO,
        [Vector3::X * radii[0], Vector3::Y * radii[1]],
        start,
        start + turn,
        closed,
    )?
    .reparameterized(0., span)
}

struct Sweeping<'e, 'b, 'p> {
    edit: &'e mut Batch<'b>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    pieces: &'p [Piece<'p>],
    /// Where the path is at the start of each piece and at its end, from its start.
    offsets: &'p [Vector3],
    /// Where the path starts.
    origin: Point3,
    /// The profile's plane at each of `offsets`.
    caps: &'p [Cap],
    /// Whether the path rises along the plane's normal rather than against it.
    rising: bool,
    faces: Vec<golf_core::part::BatchRef<golf_core::geometry::Face>>,
}

impl Sweeping<'_, '_, '_> {
    /// The edges and side faces of one wire, and the loops of its edges on the first and last cap,
    /// in the wire's direction.
    fn wire(&mut self, wire: &Wire) -> Result<(Vec<Coedge>, Vec<Coedge>), OpError> {
        let curves = &wire.curves;
        let m = curves.len();
        let plane = self.plane;
        let tolerances = cap::corner_tolerances(wire);
        let corner_points = cap::corner_points(wire);
        let corners = self
            .offsets
            .iter()
            .map(|&o| {
                cap::corners(self.edit, wire, &tolerances, |p| {
                    plane * Point3::new(p.x, p.y, 0.) + o
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let rings = self
            .caps
            .iter()
            .zip(&corners)
            .map(|(cap, at)| {
                curves
                    .iter()
                    .enumerate()
                    .map(|(j, c)| cap.edge(self.edit, c, cap::curve_ends(at, j, c)))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let origin = self.origin;
        // Up each piece from each corner, the piece moved there; a wire of one closed curve has a
        // corner but no edge up from it.
        let uprights = self
            .pieces
            .iter()
            .enumerate()
            .map(|(k, piece)| {
                corner_points
                    .iter()
                    .enumerate()
                    .map(|(j, &p)| {
                        if m == 1 && wire.closed {
                            return Ok(None);
                        }
                        let shift = plane * Point3::new(p.x, p.y, 0.) - origin;
                        // The upright ends at the next piece's start, which may be that far from
                        // this piece's end.
                        let gap = self
                            .pieces
                            .get(k + 1)
                            .map_or(0., |next| (next.start - piece.end).length());
                        let curve = SpaceCurve::free(
                            piece.curve.as_geometry().clone(),
                            piece.curve.isometry.translated(shift)?,
                        );
                        Ok(Some(self.edit.add_placed_edge(
                            &curve,
                            (Umm(0.), Umm(piece.curve.geometry.span())),
                            [corners[k][j], corners[k + 1][j]],
                            tolerances[j].max(gap),
                        )?))
                    })
                    .collect::<Result<Vec<_>, OpError>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (k, piece) in self.pieces.iter().enumerate() {
            for (j, c) in curves.iter().enumerate() {
                let next = (j + 1) % corner_points.len();
                let tolerance = tolerances[j].max(tolerances[next]);
                let face = self.side(
                    piece,
                    self.offsets[k],
                    c,
                    [rings[k][j], rings[k + 1][j]],
                    [uprights[k][j], uprights[k][next]],
                    tolerance,
                )?;
                self.faces.push(face);
            }
        }
        let ring = |at: &[EdgeKey]| {
            curves
                .iter()
                .zip(at)
                .map(|(c, &edge)| Coedge::new(edge, c.reversed))
                .collect::<Vec<_>>()
        };
        let (Some(first), Some(last)) = (rings.first(), rings.last()) else {
            return Err(OpError::Invalid("a translational sweep needs a path"));
        };
        Ok((ring(first), ring(last)))
    }

    /// The face wire curve `c` sweeps along `piece`, which starts `offset` from the path's start,
    /// bounded by its edges on the caps at the piece's ends and the uprights at the wire's start
    /// and end.
    fn side(
        &mut self,
        piece: &Piece<'_>,
        offset: Vector3,
        c: &golf_sketch::WireCurve,
        [low, high]: [EdgeKey; 2],
        [up_start, up_end]: [Option<EdgeKey>; 2],
        tolerance: f64,
    ) -> Result<golf_core::part::BatchRef<golf_core::geometry::Face>, OpError> {
        let plane = self.plane;
        let pcurve = &c.pcurve;
        let section = exact_nurbs(&pcurve.curve().in_xy_plane()?, |v| {
            let p = pcurve.isometry() * Vector2::new(v.x, v.y);
            plane * Point3::new(p.x, p.y, 0.)
        })?;
        let origin = self.origin;
        let (surface, apart) = match (piece.straight, pcurve.curve()) {
            (Some(along), _) => recognised(Surface::extruded(
                &section.translated(&offset).map_err(GeometryError::from)?,
                along,
                BASE_TOLERANCE,
            )?),
            (None, Curve::Line(_)) => {
                let start = section.point(0.);
                let (low, high) = section.domain();
                let along = (section.point(high) - section.point(low)).normalize();
                recognised(Surface::extruded(
                    &piece
                        .nurbs
                        .translated(&(start - origin))
                        .map_err(GeometryError::from)?,
                    along,
                    BASE_TOLERANCE,
                )?)
            }
            (None, _) => translational(&section, &piece.nurbs, origin)?,
        };
        let along_low = Coedge::new(low, c.reversed);
        let along_high = Coedge::new(high, !c.reversed);
        // Along the low edge with the wire, up at its end, back along the high edge, down at its
        // start: about the outward normal where the path rises along the plane's normal.
        let mut loops = match (up_start, up_end) {
            (Some(a), Some(b)) => vec![vec![
                along_low,
                Coedge::new(b, false),
                along_high,
                Coedge::new(a, true),
            ]],
            _ => vec![vec![along_low], vec![along_high]],
        };
        if !self.rising {
            loops = loops.into_iter().map(orient::reversed).collect();
        }
        let (middle, out) = orient::out_of_profile(plane, c);
        let span = piece.curve.geometry.span();
        let at = plane * Point3::new(middle.x, middle.y, 0.) + (piece.point(span / 2.) - origin);
        let same = orient::same_sense(&surface, at, out)?;
        Ok(self
            .edit
            .add_placed_face(&surface, same, loops, tolerance.max(apart))?)
    }
}

/// The surface found, placed, and how far the curves it was made from may be from it.
fn recognised(found: golf_core::geometry::Recognised) -> (Arc<Placed<Surface>>, f64) {
    (
        Arc::new(Placed::new(found.surface, found.isometry)),
        found.apart.bound(),
    )
}

/// The surface `section` sweeps moved along `path` from where `path` starts at `origin`: the
/// NURBS whose control points are each of the section's moved by each of the path's from its
/// first, weighted by the product of their weights; as a simpler surface where it is one.
fn translational(
    section: &NurbsCurve<Vector3>,
    path: &NurbsCurve<Vector3>,
    origin: Point3,
) -> Result<(Arc<Placed<Surface>>, f64), OpError> {
    let net = section
        .homogeneous()
        .iter()
        .flat_map(|s| {
            path.homogeneous().iter().map(move |q| {
                Homogeneous::new(s.point() + (q.point() - origin), s.weight * q.weight)
            })
        })
        .collect();
    let surface = golf_core::nurbs::NurbsSurface::from_homogeneous(
        section.knots().clone(),
        path.knots().clone(),
        net,
    )
    .map_err(GeometryError::from)?;
    if let Some(found) = Surface::recognised(&surface, BASE_TOLERANCE) {
        return Ok(recognised(found));
    }
    let (surface, back) = golf_core::geometry::NurbsSurface::standardised(surface)?;
    Ok((
        Arc::new(Placed::new(
            Surface::Nurbs(Box::new(surface)),
            golf_spaces::Rigid::new(back)?,
        )),
        0.,
    ))
}
