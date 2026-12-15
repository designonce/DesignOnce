/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Surfaces through curves: lofts through sections, the places along a path a swept profile is
//! carried to, and the geometry of blends between planes.
//!
//! - Lofts: [`compatible`] splits sections so that their pieces match, and [`loft_faces`] builds
//!   the [`LoftFace`]s through them.
//! - Caps: [`fill`] makes a [`Fill`], a surface across a closed loop of curves.
//! - Sweeps: [`rotation_minimizing_frame`] carries a profile along a path without twist and
//!   [`frenet_frame`] with the path's torsion, [`stations`] places it along a path of [`PathSegment`]s, and
//!   [`validate_sweep_separation`] proves that the swept sections do not meet.
//!   [`fit_surface`] fits a B-spline surface to a sweep or an offset.
//! - Blends: [`Canal`] is the surface of a rolling ball between two planes, and [`circle_arc`],
//!   [`ellipse_arc`] and [`cylinder_plane_arc`] are where a blend meets a face.
//!
//! Lengths are in millimetres and angles in radians. Errors are [`SurfacingError`]s.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod blend;
mod canal;
mod fill;
mod fit;
mod loft;
mod pipe;
mod separation;
mod transport;

pub use blend::Through;
pub use blend::circle_arc;
pub use blend::corner_centre;
pub use blend::cylinder_plane_arc;
pub use blend::ellipse_arc;
pub use blend::fillet_axis;
pub use canal::BallFit;
pub use canal::Canal;
pub use canal::Implicit;
pub use canal::PlaneCut;
pub use canal::Radius;
pub use canal::fit_on_balls;
pub use canal::implicit_error;
pub use canal::radius_at;
pub use canal::tube_error;
pub use fill::Fill;
pub use fill::Side;
pub use fill::fill;
pub use fit::SurfaceFitOptions;
pub use fit::fit_surface;
pub use loft::Extent;
pub use loft::LoftFace;
pub use loft::LoftMatching;
pub use loft::LoftPath;
pub use loft::Piece;
pub use loft::compatible;
pub use loft::compatible_open;
pub use loft::linear_pcurve;
pub use loft::loft_face;
pub use loft::loft_faces;
pub use loft::loft_spline;
pub use loft::simpler;
pub use loft::spacing;
pub use loft::turning;
pub use pipe::PathSegment;
pub use pipe::stations;
pub use separation::SeparationOptions;
pub use separation::SweptSection;
pub use separation::validate_closed_sweep_separation;
pub use separation::validate_sweep_separation;
pub use transport::FrameOptions;
pub use transport::frenet_frame;
pub use transport::rotation_minimizing_frame;

/// Why a surface or a curve on one could not be built.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SurfacingError {
    /// A curve, surface or placement could not be built from the values found, or a NURBS curve
    /// or surface could not be built or joined
    /// ([`GeometryError`](golf_core::geometry::GeometryError)).
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// The input needs something golf does not do yet, such as a path with a corner or a closed
    /// path for [`rotation_minimizing_frame`].
    #[error("{0} is not supported yet")]
    Unsupported(UnsupportedInput),
    /// The input cannot give a surface, such as fewer than two loft sections, a piece of no
    /// length, or an edge between parallel faces.
    #[error("invalid input: {0}")]
    Invalid(InvalidInput),
    /// [`rotation_minimizing_frame`] or [`frenet_frame`] did not reach its tolerance within
    /// [`FrameOptions::max_intervals`].
    #[error("frame regularity or accuracy did not settle within the resource limits")]
    FrameUnsettled,
    /// [`frenet_frame`] along a NURBS path that may straighten, where a Frenet frame is undefined,
    /// or whose torsion may turn the profile round the path faster than along it.
    #[error("{0}")]
    FrenetTwist(FrenetTwist),
    /// The path may turn more tightly than the profile's reach, so that the sweep meets itself,
    /// or the proof may have run out of steps.
    #[error(
        "the sweep's sections could not be proven apart: the path may turn too tightly for the \
         profile's reach, or the proof ran out of steps"
    )]
    SeparationUnsettled,
    /// [`fit_surface`] did not meet its tolerance within [`SurfaceFitOptions::max_patches`] or
    /// its limit on refinements.
    #[error("surface fitting did not meet its tolerance within the resource limits")]
    SurfaceFitUnsettled,
}

/// A stretch of a path along which [`frenet_frame`] does not carry a profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrenetTwist {
    /// The stretch's first parameter on the path.
    pub from: f64,
    /// The stretch's last parameter on the path.
    pub to: f64,
    /// The path's point at the stretch's middle, placed.
    pub at: golf_spaces::Vector3,
    /// Whether the path's curvature may be zero there; otherwise its torsion may be too high.
    pub straightens: bool,
}

impl core::fmt::Display for FrenetTwist {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self {
            from,
            to,
            at,
            straightens,
        } = self;
        write!(
            f,
            "between u = {from:.4} and u = {to:.4}, near ({:.4}, {:.4}, {:.4}), ",
            at.x, at.y, at.z
        )?;
        match straightens {
            true => write!(
                f,
                "the path may straighten, where a Frenet frame is undefined"
            )?,
            false => write!(
                f,
                "the path's Frenet frame may turn the profile round the path faster than along \
                 it, as it does where a path nearly straightens"
            )?,
        }
        write!(
            f,
            "; the default frame, which turns as little as it can, carries the profile along it"
        )
    }
}

impl std::error::Error for FrenetTwist {}

/// Why surfacing input cannot give a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidInput {
    /// An edge between faces that are parallel where it runs.
    #[error("an edge between parallel faces")]
    ParallelFaces,
    /// A corner whose three faces do not meet in one point.
    #[error("a corner of faces that do not meet in a point")]
    CornerNotAPoint,
    /// An arc whose radius is zero.
    #[error("an arc of no radius")]
    ArcRadius,
    /// An arc whose normal has zero length.
    #[error("an arc's normal of no length")]
    ArcNormal,
    /// An arc whose normal is along its radius.
    #[error("an arc's normal along its radius")]
    ArcNormalAlongRadius,
    /// A cylinder whose axis has zero length.
    #[error("a cylinder's axis of no length")]
    CylinderAxis,
    /// A plane whose normal has zero length.
    #[error("a plane's normal of no length")]
    PlaneNormal,
    /// A plane that contains the direction of a cylinder's axis.
    #[error("a plane along a cylinder's axis")]
    PlaneAlongAxis,
    /// A canal whose two contact directions are parallel.
    #[error("a canal whose contacts are parallel")]
    ParallelContacts,
    /// A canal with no pieces.
    #[error("a canal of no pieces")]
    NoCanalPieces,
    /// A canal piece of zero length.
    #[error("a canal piece of no length")]
    CanalPieceLength,
    /// A canal whose radius is not above zero everywhere along it.
    #[error("a canal whose radius is not positive all along it")]
    CanalRadius,
    /// A radius law that changes too fast for its fillet, so the surface could fold.
    #[error("a radius law that bends too sharply for its fillet, whose balls' envelope may fold")]
    RadiusLawBend,
    /// A radius law whose fillet turns over along the edge.
    #[error("a radius law whose fillet turns over along the edge")]
    FilletTurnsOver,
    /// A plane cut with no parts.
    #[error("a cut of no parts")]
    NoCutParts,
    /// A fit along a canal over an empty range.
    #[error("a fit along a canal over no range")]
    FitRange,
    /// A pipe about a rational curve.
    #[error("a pipe about a rational curve")]
    RationalPipeCurve,
    /// A piece of curve outside its pipe's range.
    #[error("a piece of curve outside its pipe's range")]
    OutsidePipeRange,
    /// A cap whose curves do not have two or more joints, in order.
    #[error("a cap needs two or more joints, in order, among its curves")]
    CapJoints,
    /// A cap with fewer than two or more than four sides.
    #[error("a cap needs two to four sides")]
    CapSides,
    /// A cap curve that is on none of its sides.
    #[error("a cap's curve is on no side")]
    CapCurveSide,
    /// A fitting tolerance that is not finite and above zero, or a patch limit of zero.
    #[error("surface fitting options")]
    FitOptions,
    /// A fitting range that is not finite, or not increasing in both parameters.
    #[error("surface fitting rectangle")]
    FitRectangle,
    /// A loft with fewer than two sections.
    #[error("a loft needs two or more sections")]
    LoftSections,
    /// A loft section with no curves.
    #[error("a loft section with no curves")]
    EmptySection,
    /// A loft matched curve to curve whose sections have different numbers of curves.
    #[error("a loft matched curve to curve whose sections have different numbers of curves")]
    SectionCurveCounts,
    /// A pcurve whose range is not above zero.
    #[error("a pcurve needs a range past zero")]
    PcurveRange,
    /// Two loft sections at the same `v`.
    #[error("loft sections at the same v")]
    SectionsAtSameV,
    /// A loft face with no pieces.
    #[error("a loft face needs pieces")]
    NoLoftPieces,
    /// A path piece of zero length.
    #[error("a path piece of no length")]
    PathPieceLength,
    /// A path whose pieces do not meet end to end.
    #[error("a path whose pieces do not meet")]
    PathGap,
    /// A sweep radius that is not finite and above zero.
    #[error("a finite positive sweep radius is required")]
    SweepRadius,
    /// Section bounds that are not finite, or whose least is above their most.
    #[error("a swept section's bounds must be finite and in order")]
    SectionBounds,
    /// A span or pair limit of zero.
    #[error("separation limits must be positive")]
    SeparationLimits,
    /// A path range that is not finite and increasing within the path.
    #[error("a finite increasing path range is required")]
    PathRange,
    /// A frame radius, tolerance or starting value that is not finite, a radius or tolerance not above zero, or an interval limit of zero.
    #[error("finite positive frame radius, tolerance and interval limit are required")]
    FrameOptions,
}

/// What surfacing input needs that golf does not do yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnsupportedInput {
    /// A canal whose radius has so high a degree that its surface would pass the NURBS degree limit.
    #[error("a canal whose radius is of this degree")]
    CanalRadiusDegree,
    /// A canal whose weights stay negative.
    #[error("a canal whose weights stay negative")]
    NegativeWeights,
    /// A plane cut of a canal that runs along the plane.
    #[error("a plane cut of a canal that runs along the plane")]
    CutAlongPlane,
    /// A plane cut of a canal whose points could not be solved.
    #[error("a plane cut of a canal whose points could not be solved")]
    CutUnsolved,
    /// A plane cut of a canal that could not be fitted within its tolerance.
    #[error("a plane cut of a canal that could not be fitted within its need")]
    CutFit,
    /// A plane cut of a canal where its radius may not be above zero.
    #[error("a plane cut of a canal where its radius may not be positive")]
    CutRadius,
    /// A curve along a canal that could not be fitted within its tolerance.
    #[error("a curve along a canal that could not be fitted within its need")]
    CanalCurveFit,
    /// A cap across a loop that is not planar, whose exact surface may fold.
    #[error("a cap across a loop that is not planar whose exact surface may fold")]
    NonPlanarCap,
    /// A Coons cap whose control weights are not all above zero.
    #[error("a Coons cap whose control weights are not all positive")]
    CoonsWeights,
    /// Fitting a surface of this kind.
    #[error("fitting this surface kind")]
    FitSurfaceKind,
    /// A loft between sections that are not planar, whose directions round cannot be told.
    #[error("a loft between sections out of a plane whose ways round cannot be told")]
    LoftDirection,
    /// A path with a corner.
    #[error("a path with a corner")]
    PathCorner,
    /// Moving a frame along a closed path.
    #[error("closed-path frame transport")]
    ClosedPath,
}
