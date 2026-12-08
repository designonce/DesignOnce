/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::Sinusoid;
use crate::geometry::SpaceCurve;
use crate::geometry::Umm;
use crate::geometry::edge_graph::EdgeGraph;
use crate::geometry::edge_graph::end_vertices;
use crate::geometry::meet::Track;

/// A curve in space over a range of its parameter, run either way.
#[derive(Clone, Debug)]
pub struct CompositePiece {
    /// The curve, placed in the part frame.
    pub curve: SpaceCurve,
    /// Finite, with `range.0 < range.1`.
    pub range: (Umm, Umm),
    /// Whether the piece runs from `range.1` to `range.0`.
    pub reversed: bool,
}

impl CompositePiece {
    /// The curve over its span, forwards.
    pub fn whole(curve: SpaceCurve) -> Self {
        let span = curve.span();
        Self {
            curve,
            range: (Umm(0.), Umm(span)),
            reversed: false,
        }
    }

    /// The length of [`range`](Self::range) in the curve's parameter, an [`Umm`] value.
    pub fn span(&self) -> f64 {
        self.range.1.0 - self.range.0.0
    }

    /// The curve's parameter `s` along the piece from its start.
    fn curve_u(&self, s: f64) -> Umm {
        match self.reversed {
            true => Umm(self.range.1.0 - s),
            false => Umm(self.range.0.0 + s),
        }
    }

    /// Where the piece starts and ends, the way it runs.
    pub fn ends(&self) -> [Point3; 2] {
        [0., self.span()].map(|s| self.curve.point(self.curve_u(s)))
    }

    fn check(&self, piece: usize) -> Result<(), CompositeError> {
        let (lo, hi) = (self.range.0.0, self.range.1.0);
        match lo.is_finite() && hi.is_finite() && lo < hi {
            true => Ok(()),
            false => Err(CompositeError::Range(piece)),
        }
    }
}

/// Pieces joined end to end. Its `u` runs from zero through each piece in turn, by the piece's own
/// parameter, to the sum of the pieces' spans.
#[derive(Clone, Debug)]
pub struct CompositeCurve {
    pieces: Vec<CompositePiece>,
    /// Where each piece starts in `u`, then the composite's span.
    starts: Vec<f64>,
    closed: bool,
}

/// Why a [`CompositeCurve`] cannot be made from its pieces.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CompositeError {
    /// No pieces were given.
    #[error("a composite curve has no pieces")]
    Empty,
    /// The piece at this index has a [`range`](CompositePiece::range) that is not finite or
    /// does not increase.
    #[error("piece {0}'s range is not finite and increasing")]
    Range(usize),
    /// A piece ends farther than the tolerance from where the next one starts.
    #[error("piece {piece} ends {gap} from where the next starts, farther than the tolerance")]
    Gap {
        /// The index of the piece whose end is too far away; for a closed composite, the last
        /// piece's index means the gap back to the first.
        piece: usize,
        /// The distance, in millimetres, between the piece's end and the next piece's start.
        gap: f64,
    },
}

impl CompositeCurve {
    /// The pieces in order, each ending within `tolerance` of where the next starts, and where
    /// `closed`, the last within it of where the first starts.
    pub fn new(
        pieces: Vec<CompositePiece>,
        closed: bool,
        tolerance: f64,
    ) -> Result<Self, CompositeError> {
        if pieces.is_empty() {
            return Err(CompositeError::Empty);
        }
        for (i, piece) in pieces.iter().enumerate() {
            piece.check(i)?;
        }
        let composite = Self::joined(pieces, closed);
        match composite
            .gaps()
            .into_iter()
            .enumerate()
            .find(|(_, gap)| *gap > tolerance)
        {
            Some((piece, gap)) => Err(CompositeError::Gap { piece, gap }),
            None => Ok(composite),
        }
    }

    fn joined(pieces: Vec<CompositePiece>, closed: bool) -> Self {
        let starts = core::iter::once(0.)
            .chain(pieces.iter().scan(0., |at, p| {
                *at += p.span();
                Some(*at)
            }))
            .collect();
        Self {
            pieces,
            starts,
            closed,
        }
    }

    /// The pieces, in any order and each run either way, joined where their ends share a vertex
    /// of [`end_vertices`] within `tolerance`, as [`EdgeGraph::chains`] runs edges: every piece
    /// is in one composite, each running its lowest piece the way it was given. `tolerance` is
    /// positive.
    pub fn chain(pieces: Vec<CompositePiece>, tolerance: f64) -> Result<Vec<Self>, CompositeError> {
        for (i, piece) in pieces.iter().enumerate() {
            piece.check(i)?;
        }
        let ends = pieces
            .iter()
            .flat_map(CompositePiece::ends)
            .collect::<Vec<_>>();
        let vertex = end_vertices(&ends, tolerance);
        let graph =
            EdgeGraph::new((0..pieces.len()).map(|i| (i, [vertex[2 * i], vertex[2 * i + 1]])));
        let mut pieces = pieces.into_iter().map(Some).collect::<Vec<_>>();
        Ok(graph
            .chains()
            .into_iter()
            .map(|run| {
                let joined = run
                    .edges
                    .iter()
                    .filter_map(|&(i, backwards)| {
                        let mut piece = pieces[i].take()?;
                        piece.reversed ^= backwards;
                        Some(piece)
                    })
                    .collect();
                Self::joined(joined, run.closed)
            })
            .collect())
    }

    /// The pieces in the order the composite runs through them.
    pub fn pieces(&self) -> &[CompositePiece] {
        &self.pieces
    }

    /// Whether the last piece ends where the first starts.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The composite runs from `u = 0` to `u = span`.
    pub fn span(&self) -> f64 {
        self.starts[self.pieces.len()]
    }

    /// The piece `u` is on and how far along it from its start; at a join, the piece after it,
    /// and before zero or past the span, the first or last piece.
    pub fn piece_at(&self, u: Umm) -> (usize, f64) {
        let i = self.starts[1..self.pieces.len()]
            .partition_point(|&s| s <= u.0)
            .min(self.pieces.len() - 1);
        (i, u.0 - self.starts[i])
    }

    /// The point at `u`, in the part frame.
    pub fn point(&self, u: Umm) -> Point3 {
        let (i, s) = self.piece_at(u);
        let piece = &self.pieces[i];
        piece.curve.point(piece.curve_u(s))
    }

    /// The derivative of [`Self::point`] by `u`, in the part frame.
    pub fn tangent(&self, u: Umm) -> Vector3 {
        let (i, s) = self.piece_at(u);
        let piece = &self.pieces[i];
        let tangent = piece.curve.tangent(piece.curve_u(s));
        match piece.reversed {
            true => -tangent,
            false => tangent,
        }
    }

    /// Where the first piece starts and the last ends.
    pub fn ends(&self) -> [Point3; 2] {
        let first = self.pieces[0].ends()[0];
        let last = self.pieces[self.pieces.len() - 1].ends()[1];
        [first, last]
    }

    /// The distance from each piece's end to where the next starts; where closed, the last's to
    /// where the first starts too.
    pub fn gaps(&self) -> Vec<f64> {
        let next = self.pieces.iter().skip(1);
        let joins = match self.closed {
            true => next.chain(self.pieces.first()).collect::<Vec<_>>(),
            false => next.collect(),
        };
        self.pieces
            .iter()
            .zip(joins)
            .map(|(a, b)| a.ends()[1].distance(b.ends()[0]))
            .collect()
    }

    /// The sum of the pieces' lengths in millimetres, each measured as
    /// [`SpaceCurveRef::length_between`](crate::geometry::SpaceCurveRef::length_between) does.
    pub fn length(&self) -> f64 {
        self.pieces
            .iter()
            .map(|p| p.curve.borrowed().length_between(p.range))
            .sum()
    }
}

impl Track<Vector3> for CompositeCurve {
    fn at(&self, u: f64) -> Vector3 {
        self.point(Umm(u))
    }

    fn along(&self, u: f64) -> Vector3 {
        self.tangent(Umm(u))
    }

    fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, golf_spaces::Rigid<Isometry3>)> {
        None
    }

    /// The joins and each piece's own breaks, in order.
    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.pieces
            .iter()
            .enumerate()
            .flat_map(|(i, piece)| {
                let (start, end) = (self.starts[i], self.starts[i + 1]);
                let (a, b) = (lo.max(start), hi.min(end));
                let inner = match a < b {
                    true => {
                        let (from, to) = (piece.curve_u(a - start).0, piece.curve_u(b - start).0);
                        let mut own = piece
                            .curve
                            .breaks(from.min(to), from.max(to))
                            .into_iter()
                            .map(|t| match piece.reversed {
                                true => start + (piece.range.1.0 - t),
                                false => start + (t - piece.range.0.0),
                            })
                            .collect::<Vec<_>>();
                        own.sort_by(f64::total_cmp);
                        own
                    }
                    false => Vec::new(),
                };
                let join = (i > 0 && start > lo && start < hi).then_some(start);
                join.into_iter().chain(inner)
            })
            .collect()
    }
}
