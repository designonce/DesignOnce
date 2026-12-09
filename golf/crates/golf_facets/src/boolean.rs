/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Booleans of closed mesh bodies by `boolmesh`, each result triangle with the input triangle
//! `boolmesh` made it from.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;

use golf_boolmesh::prelude::BooleanError;
use golf_boolmesh::prelude::Manifold;
use golf_boolmesh::prelude::OpType;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::rounding;
use golf_spaces::rounding::Sign;

use crate::FacetBody;
use crate::FacetError;

/// Which Boolean [`boolean`] makes of two bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetOp {
    /// Everything in either body.
    Fuse,
    /// The first body less the second.
    Cut,
    /// What the bodies share.
    Common,
}

/// The input triangle a result triangle lies on: its operand, its index there, whether the result
/// turns it over, as a cut does to the second body's triangles, and whether the result triangle's
/// corners lie on its plane within 1e-9 of the bodies' size. One `boolmesh` made by merging
/// triangles of a curved surface lies on its source's plane only roughly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    /// The operand: 0 for the first body, 1 for the second.
    pub operand: usize,
    /// The index of the input triangle in its operand.
    pub triangle: usize,
    /// Whether the result triangle faces the other way from the input triangle.
    pub turned: bool,
    /// Whether the result triangle's corners lie on the input triangle's plane within 1e-9 of the
    /// size of the box around both bodies.
    pub exact: bool,
}

/// A Boolean's result, and each of its triangles' source, where `boolmesh` kept one.
#[derive(Clone, Debug)]
pub struct FacetBoolean {
    /// The result: a closed body with a volume above zero, or an empty body.
    pub body: FacetBody,
    /// The source of each of [`body`](Self::body)'s triangles, in its triangles' order, or `None`
    /// where the Boolean library kept none.
    pub sources: Vec<Option<Source>>,
}

impl FacetBoolean {
    /// How many result triangles have no source.
    pub fn untraced(&self) -> usize {
        self.sources.iter().filter(|s| s.is_none()).count()
    }
}

/// How far, relative to the bodies' size, a result triangle's corners may be from its source's
/// plane for it to lie on it exactly.
const EXACT: f64 = 1e-9;

/// The text of `boolmesh`'s error for a result with an edge that more than two triangles share.
/// `boolmesh` gives no other way to tell this error from the rest; [`shares_an_edge`] finds it in
/// an operand before `boolmesh` sees the operand.
const SHARED_EDGE: &str = "Input mesh has an edge shared by more than two faces.";

/// Whether more than two triangles of `body` share an edge, with points at the same place counted
/// as one, as `boolmesh` counts them: points with the same coordinate bits are one point, and a
/// triangle with two corners at one point is left out.
fn shares_an_edge(body: &FacetBody) -> bool {
    let mut welded = HashMap::new();
    let point = body
        .points()
        .iter()
        .map(|p| {
            let next = welded.len();
            *welded
                .entry([p.x, p.y, p.z].map(f64::to_bits))
                .or_insert(next)
        })
        .collect::<Vec<_>>();
    let mut uses = HashMap::<(usize, usize), u8>::new();
    body.triangles()
        .iter()
        .map(|t| t.map(|i| point[i as usize]))
        .filter(|[a, b, c]| a != b && b != c && c != a)
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .any(|(a, b)| {
            let count = uses.entry((a.min(b), a.max(b))).or_default();
            *count += 1;
            *count > 2
        })
}

/// `f`, with a panic in `boolmesh`, which keeps its asserts in release builds, as an error. The
/// panic hook still reports the panic. On wasm a panic aborts, so this cannot catch it there.
fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, FacetError> {
    std::panic::catch_unwind(AssertUnwindSafe(f)).map_err(|panic| {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        FacetError::Boolean(format!("boolmesh panicked: {what}"))
    })
}

/// `body` as operand `operand` of `boolmesh`.
fn manifold(body: &FacetBody, operand: usize) -> Result<Manifold, FacetError> {
    let points = body
        .points()
        .iter()
        .flat_map(|p| [p.x, p.y, p.z])
        .collect::<Vec<_>>();
    let indices = body
        .triangles()
        .iter()
        .flat_map(|t| t.map(|i| i as usize))
        .collect::<Vec<_>>();
    if shares_an_edge(body) {
        return Err(FacetError::SharedEdge(operand));
    }
    guarded(|| Manifold::new(&points, &indices))?.map_err(FacetError::Boolean)
}

/// `body` as a result of its own, each triangle its own source in operand `operand`.
fn copied(body: &FacetBody, operand: usize) -> FacetBoolean {
    FacetBoolean {
        body: body.clone(),
        sources: (0..body.triangles().len())
            .map(|triangle| {
                Some(Source {
                    operand,
                    triangle,
                    turned: false,
                    exact: true,
                })
            })
            .collect(),
    }
}

/// `boolmesh`'s error `e` for a Boolean's result as a [`FacetError`].
fn result_error(e: String) -> FacetError {
    match e == SHARED_EDGE {
        true => FacetError::SharedEdgeResult,
        false => FacetError::Boolean(e),
    }
}

fn empty() -> Result<FacetBoolean, FacetError> {
    Ok(FacetBoolean {
        body: FacetBody::new(Vec::new(), Vec::new())?,
        sources: Vec::new(),
    })
}

/// The Boolean of two closed bodies, refusing one inside out or with a shell facing the wrong way
/// for its nesting. An empty body is a closed body that encloses nothing.
///
/// A cut or common whose result is empty gives an empty body. Repeated Booleans of the same bodies
/// give the same result.
///
/// # Errors
///
/// - [`FacetError::Open`] or [`FacetError::InsideOut`] when an operand is open or inside out.
/// - [`FacetError::Operand`] when an operand of more than one shell has a shell that faces the
///   wrong way for its nesting ([`FacetIssue::Turned`](crate::FacetIssue::Turned)).
/// - [`FacetError::SharedEdge`] when an operand has an edge that more than two triangles share.
/// - [`FacetError::OpenResult`], [`FacetError::NotPositive`], [`FacetError::SharedEdgeResult`] or
///   [`FacetError::EmptyResult`] when the result is not a valid body.
/// - [`FacetError::Boolean`] when the Boolean library fails another way or panics. The panic hook
///   still reports the panic, and on wasm a panic aborts.
pub fn boolean(a: &FacetBody, b: &FacetBody, op: FacetOp) -> Result<FacetBoolean, FacetError> {
    run(a, b, op, false)
}

/// The Boolean of two closed bodies, as [`boolean`] makes it, refusing also a body with any of
/// [`FacetBody::issues`], such as triangles that cross.
///
/// # Errors
///
/// Those of [`boolean`], with [`FacetError::Operand`] for any issue of either operand.
pub fn checked_boolean(
    a: &FacetBody,
    b: &FacetBody,
    op: FacetOp,
) -> Result<FacetBoolean, FacetError> {
    run(a, b, op, true)
}

fn run(
    a: &FacetBody,
    b: &FacetBody,
    op: FacetOp,
    every_issue: bool,
) -> Result<FacetBoolean, FacetError> {
    for (operand, body) in [a, b].into_iter().enumerate() {
        if !body.is_closed() {
            return Err(FacetError::Open(body.open_edges().len()));
        }
        let volume = body.volume()?;
        if volume.is_nan() || volume < -body.volume_rounding() {
            return Err(FacetError::InsideOut(volume));
        }
        let issue = match every_issue {
            true => body.issues().first().copied(),
            false => body.turned_shell(),
        };
        if let Some(issue) = issue {
            return Err(FacetError::Operand { operand, issue });
        }
    }
    match (a.triangles().is_empty(), b.triangles().is_empty(), op) {
        (true, _, FacetOp::Cut | FacetOp::Common) | (_, true, FacetOp::Common) => return empty(),
        (true, true, FacetOp::Fuse) => return empty(),
        (false, true, FacetOp::Fuse | FacetOp::Cut) => return Ok(copied(a, 0)),
        (true, false, FacetOp::Fuse) => return Ok(copied(b, 1)),
        (false, false, _) => {}
    }
    let (ma, mb) = (manifold(a, 0)?, manifold(b, 1)?);
    let kind = match op {
        FacetOp::Fuse => OpType::Add,
        FacetOp::Cut => OpType::Subtract,
        FacetOp::Common => OpType::Intersect,
    };
    let (result, from) =
        match guarded(|| golf_boolmesh::compute_boolean_with_sources(&ma, &mb, kind))? {
            Ok(r) => r,
            Err(BooleanError::Empty) if op == FacetOp::Fuse => return Err(FacetError::EmptyResult),
            Err(BooleanError::Empty) => return empty(),
            Err(BooleanError::Failed(e)) => return Err(result_error(e)),
        };
    let points = result
        .ps
        .iter()
        .map(|p| Point3::new(p.x, p.y, p.z))
        .collect::<Vec<_>>();
    let triangles = result
        .hs
        .chunks(3)
        .map(|h| [h[0].tail as u32, h[1].tail as u32, h[2].tail as u32])
        .collect::<Vec<_>>();
    let body = FacetBody::new(points, triangles)?;
    if !body.is_closed() {
        return Err(FacetError::OpenResult(body.open_edges().len()));
    }
    let volume = body.volume()?;
    if rounding::sign(volume, body.volume_rounding()) != Sign::Positive {
        return Err(FacetError::NotPositive(volume));
    }
    let size = a.bounds().union(&b.bounds());
    let reach = EXACT * (size.max - size.min).length().max(f64::MIN_POSITIVE);
    let inputs = [a, b];
    let sources = from
        .iter()
        .enumerate()
        .map(|(t, found)| {
            let found = (*found)?;
            let input = inputs.get(found.operand)?;
            let [p, q, r] = *input.triangles().get(found.triangle)?;
            let [p, q, r] = [p, q, r].map(|i| input.points()[i as usize]);
            let (u, v) = (q - p, r - p);
            let flat = rounding::of_triangle([p, q, r]);
            let normal = u.cross(v).try_normalize_over(flat);
            let exact = normal.is_some_and(|n| {
                body.triangle(t)
                    .iter()
                    .all(|x| (x - p).dot(n).abs() <= reach)
            });
            Some(Source {
                operand: found.operand,
                triangle: found.triangle,
                turned: op == FacetOp::Cut && found.operand == 1,
                exact,
            })
        })
        .collect();
    Ok(FacetBoolean { body, sources })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tetrahedron with corner `0` at the origin and the other three at `corners`, given in an
    /// order that makes its volume positive.
    fn tetrahedron(corners: [[f64; 3]; 3]) -> (Vec<Point3>, Vec<[u32; 3]>) {
        let points = [[0.0; 3]]
            .into_iter()
            .chain(corners)
            .map(|[x, y, z]| Point3::new(x, y, z))
            .collect();
        (points, vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
    }

    /// Two tetrahedra that touch along the edge from the origin to z = 1.
    fn touching() -> [(Vec<Point3>, Vec<[u32; 3]>); 2] {
        [
            tetrahedron([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]),
            tetrahedron([[-1., 0., 0.], [0., -1., 0.], [0., 0., 1.]]),
        ]
    }

    /// [`touching`] as one mesh, whose shared edge has four triangles.
    fn touching_as_one() -> (Vec<Point3>, Vec<[u32; 3]>) {
        let [(mut points, mut triangles), (other, more)] = touching();
        let offset = points.len() as u32;
        points.extend(other);
        triangles.extend(more.iter().map(|t| t.map(|i| i + offset)));
        (points, triangles)
    }

    fn body((points, triangles): (Vec<Point3>, Vec<[u32; 3]>)) -> FacetBody {
        FacetBody::new(points, triangles).expect("a tetrahedron's indices are in range")
    }

    #[test]
    fn an_operand_edge_of_more_than_two_triangles_is_an_error_naming_it() {
        let both = body(touching_as_one());
        let other = body(tetrahedron([[5., 0., 0.], [0., 5., 0.], [0., 0., 5.]]));
        assert_eq!(
            boolean(&other, &both, FacetOp::Fuse).map(|r| r.body.triangles().len()),
            Err(FacetError::SharedEdge(1))
        );
    }

    #[test]
    fn an_edge_of_more_than_two_triangles_is_found_with_equal_points_as_one() {
        // The two tetrahedra share no point index: their edge from the origin to z = 1 has two
        // points of each, at the same places.
        assert!(shares_an_edge(&body(touching_as_one())));
        let [a, _] = touching().map(body);
        assert!(!shares_an_edge(&a));
    }

    #[test]
    fn boolmesh_error_for_an_edge_of_more_than_two_triangles_is_the_result_error() {
        // No known pair of operands gives a result with such an edge, so this takes boolmesh's
        // error from a mesh with one, which boolmesh checks as it checks a result.
        let (points, triangles) = touching_as_one();
        let coordinates = points
            .iter()
            .flat_map(|p| [p.x, p.y, p.z])
            .collect::<Vec<_>>();
        let indices = triangles
            .iter()
            .flatten()
            .map(|&i| i as usize)
            .collect::<Vec<_>>();
        let e = Manifold::new(&coordinates, &indices)
            .expect_err("boolmesh refuses an edge of four triangles");
        assert_eq!(result_error(e), FacetError::SharedEdgeResult);
        assert_eq!(
            result_error("another error".into()),
            FacetError::Boolean("another error".into())
        );
    }

    #[test]
    fn the_fuse_of_bodies_touching_along_an_edge_holds_both() {
        let [a, b] = touching().map(body);
        let fused = boolean(&a, &b, FacetOp::Fuse).expect("the bodies only touch");
        assert_eq!(fused.body.triangles().len(), 8);
        assert!(fused.body.is_closed());
        let volume = fused.body.volume().expect("the fuse is closed");
        assert_eq!(
            rounding::sign(volume - 1. / 3., fused.body.volume_rounding()),
            Sign::Zero
        );
    }

    #[test]
    fn a_panic_is_an_error_naming_it() {
        let what = "an assert";
        assert_eq!(
            guarded::<()>(|| panic!("an assert")),
            Err(FacetError::Boolean("boolmesh panicked: an assert".into()))
        );
        assert_eq!(
            guarded::<()>(|| panic!("{what} failed")),
            Err(FacetError::Boolean(
                "boolmesh panicked: an assert failed".into()
            ))
        );
    }
}
