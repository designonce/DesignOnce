/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Mesh bodies: triangles over shared points, measured exactly over the triangles,
//! with closest points, distances and inside tests through a box tree, read from STL and OBJ,
//! Booleans of closed bodies, and the convex hull of points.
//!
//! - [`FacetBody`] is a mesh body. [`FacetBody::new`] makes one from points and triangles;
//!   [`read_stl`] and [`read_obj`] read one from a file's contents. It gives its volume, area and
//!   centre, the point nearest a point ([`Closest`]), the nearest triangles of two bodies
//!   ([`Near`]), and whether it contains a point.
//! - [`boolean`] and [`checked_boolean`] fuse, cut or intersect two closed bodies ([`FacetOp`]),
//!   giving a [`FacetBoolean`] that names each result triangle's [`Source`].
//! - [`FacetBody::issues`] lists each [`FacetIssue`] that makes a closed body a wrong Boolean
//!   operand.
//! - [`convex_hull`] gives the convex hull of points, and [`ear_clip`] splits a polygon into
//!   triangles.
//!
//! Every function that fails gives a [`FacetError`]. Coordinates have no set unit: a volume is in
//! the cube of the points' unit, an area in its square. golf's points are in millimetres.
//!
//! The crate needs only [`golf_bvh`], [`golf_spaces`] and two crates of mesh Booleans and exact
//! tests, so it can be used without the rest of the kernel.
//!
//! # Examples
//!
//! ```
//! use golf_facets::FacetBody;
//! use golf_spaces::Point3;
//!
//! // A tetrahedron, each triangle anticlockwise about its outward side.
//! let points = vec![
//!     Point3::new(0., 0., 0.),
//!     Point3::new(1., 0., 0.),
//!     Point3::new(0., 1., 0.),
//!     Point3::new(0., 0., 1.),
//! ];
//! let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
//! let body = FacetBody::new(points, triangles)?;
//! assert!(body.is_closed());
//! assert!((body.volume()? - 1. / 6.).abs() <= body.volume_rounding());
//! assert!(body.contains(&Point3::new(0.1, 0.1, 0.1)));
//! # Ok::<(), golf_facets::FacetError>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod body;
mod boolean;
mod hull;
mod polygon;
mod read;
mod triangle;

pub use body::Closest;
pub use body::FacetBody;
pub use body::FacetIssue;
pub use body::Near;
pub use boolean::FacetBoolean;
pub use boolean::FacetOp;
pub use boolean::Source;
pub use boolean::boolean;
pub use boolean::checked_boolean;
pub use hull::convex_hull;
pub use polygon::ear_clip;
pub use read::read_obj;
pub use read::read_stl;

/// Why making, reading, measuring or combining a mesh body failed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum FacetError {
    /// A triangle names a point past the end of the points ([`FacetBody::new`]).
    #[error("triangle {triangle} names point {index}, past the {points} points")]
    Index {
        /// The index of the triangle.
        triangle: usize,
        /// The point index it names.
        index: u32,
        /// How many points there are.
        points: usize,
    },
    /// A point has a coordinate that is infinite or NaN ([`FacetBody::new`], [`convex_hull`]).
    #[error("point {point} has a coordinate that is not a finite number")]
    NotFinite {
        /// The index of the point.
        point: usize,
    },
    /// The number of face ids is not the number of triangles ([`FacetBody::with_groups`]).
    #[error("{groups} face ids for {triangles} triangles")]
    Groups {
        /// How many face ids were given.
        groups: usize,
        /// How many triangles the body has.
        triangles: usize,
    },
    /// An operand of a Boolean is open; the value is its number of open edges.
    #[error("a Boolean of a body with {0} open edges")]
    Open(usize),
    /// An operand of a Boolean is inside out: its volume, the value, is below zero by more than
    /// [`FacetBody::volume_rounding`], or is NaN.
    #[error("a Boolean of a body inside out, with volume {0}")]
    InsideOut(f64),
    /// An operand of a Boolean has an issue that [`boolean`] or [`checked_boolean`] refuses.
    #[error("operand {operand} of a Boolean is a wrong operand: {issue}")]
    Operand {
        /// The operand: 0 for the first body, 1 for the second.
        operand: usize,
        /// The first issue found.
        issue: FacetIssue,
    },
    /// The Boolean library refused the bodies or panicked in a way no other variant names; the
    /// value is its message, for people to read.
    #[error("the Boolean failed: {0}")]
    Boolean(String),
    /// An operand of a Boolean, the value (0 or 1), has an edge that more than two triangles
    /// share, with points at the same place counted as one.
    #[error(
        "operand {0} of a Boolean has an edge that more than two triangles share, \
         counting points at the same place as one point"
    )]
    SharedEdge(usize),
    /// The result of a Boolean has an edge that more than two triangles share, as where the
    /// bodies touch along a line.
    #[error(
        "the Boolean's result has an edge that more than two triangles share, \
         as where the bodies touch along a line"
    )]
    SharedEdgeResult,
    /// The bytes given to [`read_stl`] are not UTF-8 text and have no binary STL header.
    #[error("the file is neither binary STL nor text")]
    NotText,
    /// The bytes given to [`read_stl`] are not text, and their length is not that of a binary STL
    /// file of the number of triangles its header gives.
    #[error("{bytes} bytes, not the length of a binary STL file of {triangles} triangles")]
    BinaryLength {
        /// The number of bytes.
        bytes: usize,
        /// The number of triangles the header gives.
        triangles: usize,
    },
    /// A line of a text STL or OBJ file can't be read; the value is its number, from 1. In STL,
    /// a `vertex` without three numbers or outside a loop, a loop inside a loop, or a loop without
    /// three vertices; in OBJ, a `v` without three numbers, or an `f` whose indices are not
    /// numbers, are zero or name no point read before.
    #[error("line {0} of the file could not be read")]
    Line(usize),
    /// A text STL file ends inside an `outer loop`.
    #[error("the file ends inside a facet's loop")]
    OpenLoop,
    /// The file has no points ([`read_stl`], [`read_obj`]).
    #[error("the file has no vertices")]
    NoVertices,
    /// The result of a Boolean is open; the value is its number of open edges.
    #[error("the Boolean's result has {0} open edges")]
    OpenResult(usize),
    /// The result of a Boolean has a volume, the value, that is not above zero by more than
    /// [`FacetBody::volume_rounding`].
    #[error("the Boolean's result has volume {0}, not positive")]
    NotPositive(f64),
    /// The fuse of two bodies that are not both empty is empty.
    #[error("the fuse of bodies that are not empty is empty")]
    EmptyResult,
    /// The body is open, so it has no volume, centre or solids; the value is its number of open
    /// edges.
    #[error("the body has {0} open edges, so it bounds no volume")]
    NotClosed(usize),
    /// The body encloses no more volume than [`FacetBody::volume_rounding`], so it has no centre.
    #[error("the body encloses no volume beyond rounding, so it has no centre")]
    NoVolume,
    /// The points given to [`convex_hull`] lie in one plane, or fewer than four of them are
    /// distinct.
    #[error("the points lie in one plane, so their hull encloses nothing")]
    Flat,
}
