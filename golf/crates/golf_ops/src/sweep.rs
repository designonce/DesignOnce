/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::GeometryError;
use golf_core::geometry::Isometry;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Entity;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_sketch::Profile;
use golf_sketch::Region;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_surfacing::PathSegment;
use golf_surfacing::SeparationOptions;

use crate::Axis;
use crate::BooleanOp;
use crate::Mapping;
use crate::OpError;
use crate::SharedFace;
use crate::cap::Caps;
use crate::cap::EndFaces;
use crate::check::Empty;
use crate::check::checked;

/// How far from the profile's plane, relative to the plane's distance from the origin, rounding may
/// leave a path start that is on it.
const ON_PLANE: f64 = 1e-9;

/// The tolerance that sews a chain's pieces together. Each piece starts on the plane where the one
/// before ends, so their edges there are apart by rounding only.
const PIECES_MEET: f64 = BASE_TOLERANCE;

/// A piece of a path a profile is swept along.
#[derive(Clone, Debug)]
pub enum SweepPiece {
    /// A line, along which the profile moves without turning, or an arc, with which it turns.
    Segment(PathSegment),
    /// The profile carried in the frame's x and y plane over `range` of its path, as
    /// [`crate::sweep_framed`] carries it; `separation` bounds the work that shows its sections
    /// apart.
    Framed {
        /// The frame along the piece.
        frame: Arc<SweepFrame>,
        /// The range of the frame's path the piece covers.
        range: [Umm; 2],
        /// As [`crate::sweep_framed`] takes it.
        separation: SeparationOptions,
    },
}

impl From<PathSegment> for SweepPiece {
    fn from(segment: PathSegment) -> Self {
        Self::Segment(segment)
    }
}

/// The part `region`, on the plane `plane` places, sweeps along `path`: an extrusion along each
/// line, a revolution round each arc and a framed sweep along each framed piece, carried on from
/// where the last ended, fused. The path must start on the profile's plane and run on smoothly, and
/// each piece must be across the profile carried to it, all within `BASE_TOLERANCE`. A framed
/// piece's frame must place the profile at the start of its range where the pieces before leave
/// it, or where `plane` puts it for the first piece, within `BASE_TOLERANCE` at the profile's
/// reach from the plane's origin.
///
/// # Errors
///
/// [`OpError::Invalid`] when `path` is empty, does not start on the profile's plane, has a piece
/// of no length, or has a framed piece that does not start where the profile is carried to.
/// [`OpError::Surfacing`] when the lines and arcs do not run on smoothly.
/// [`OpError::Unsupported`] when a piece is not across the profile carried to it. A framed piece
/// has the errors of [`crate::sweep_framed`].
/// [`OpError::Invalid`] when a loop of `region` is open or has no curves, loops cross or touch, or
/// a hole is outside the outer loop or inside another hole.
/// [`OpError::Geometry`] when `plane` is not a rigid transform. Other errors when a piece cannot
/// be built, or the fused result is not valid.
pub fn sweep(
    region: &Region,
    plane: &Isometry<3>,
    path: &[impl Clone + Into<SweepPiece>],
) -> Result<(Part, OperationRecord), OpError> {
    let path = path.iter().cloned().map(Into::into).collect::<Vec<_>>();
    let (operation, _) = build_sweep(region, golf_spaces::Rigid::new(*plane)?, &path, Caps::On)?;
    checked(operation, Empty::Refused)
}

/// The faces of [`sweep`] other than its caps, where the profile is at the path's start and end: a
/// part of sheets, one for each set of faces that join. Along a closed path there are no caps, and
/// a region's sheets are closed. A chain's pieces are built one by one and sewn where they meet,
/// within `BASE_TOLERANCE`; the record is that of [`crate::sew`], and its sources are faces of the
/// pieces, which are not returned.
///
/// # Errors
///
/// The errors of [`sweep`]. [`OpError::Invalid`] also when a chain is closed, has no curves or
/// meets itself. Other errors when a chain's pieces cannot be sewn as [`crate::sew`] sews them.
pub fn sweep_open(
    profile: Profile<'_>,
    plane: &Isometry<3>,
    path: &[impl Clone + Into<SweepPiece>],
) -> Result<(Part, OperationRecord), OpError> {
    let path = path.iter().cloned().map(Into::into).collect::<Vec<_>>();
    let path = path.as_slice();
    let plane = golf_spaces::Rigid::new(*plane)?;
    let region = match profile {
        Profile::Region(region) => region,
        Profile::Chain(_) => {
            let pieces = pieces(profile, plane, path, Caps::Off)?
                .into_iter()
                .map(|(operation, _, _)| Ok(crate::sheets::opened(operation)?.0))
                .collect::<Result<Vec<_>, OpError>>()?;
            let faces = pieces
                .iter()
                .flat_map(|part| part.faces().map(move |(f, _)| (part, f)))
                .collect::<Vec<_>>();
            return crate::sew(&faces, PIECES_MEET);
        }
    };
    let (mut operation, caps) = build_sweep(region, plane, path, Caps::Off)?;
    let caps = caps.into_iter().collect::<BTreeSet<_>>();
    if !caps.is_empty() {
        operation.step(|operation| {
            let part = operation.part()?;
            let shells = part
                .shells()
                .map(|(s, rec)| (s, rec.face_keys().collect::<Vec<_>>()))
                .filter(|(_, faces)| faces.iter().any(|f| caps.contains(f)))
                .collect::<Vec<_>>();
            let mut batch = operation.batch()?;
            for (s, faces) in shells {
                let kept = faces
                    .into_iter()
                    .filter(|f| !caps.contains(f))
                    .map(|f| batch.face(f))
                    .collect::<Result<Vec<_>, _>>()?;
                let shell = batch.shell(s)?;
                batch.set_shell_faces(shell, kept)?;
            }
            for &f in &caps {
                let face = batch.face(f)?;
                batch.remove_face(face)?;
            }
            batch.materialize()?;
            operation.remove_unused()?;
            Ok::<_, OpError>(())
        })?;
    }
    crate::sheets::opened(operation)
}

/// Each piece of the sweep of `profile` along `path`, built by itself with caps as `caps` says,
/// with the plane the profile is on at the piece's start and the piece's caps.
fn pieces(
    profile: Profile<'_>,
    plane: golf_spaces::Rigid<Isometry<3>>,
    path: &[SweepPiece],
    caps: Caps,
) -> Result<Vec<(Operation, golf_spaces::Rigid<Isometry<3>>, EndFaces)>, OpError> {
    if let Some(SweepPiece::Segment(first)) = path.first() {
        let normal = plane.rotation() * Vector3::Z;
        let off = (first.start() - plane * Point3::ZERO).dot(normal);
        if off.abs() > BASE_TOLERANCE.max(ON_PLANE * plane.translation().length()) {
            return Err(OpError::Invalid(
                "a sweep's path must start on the profile's plane",
            ));
        }
    }
    // A chain's runs of curves are joined once, for every piece, so that pieces sewn together have
    // the same edges where they meet. A region's extrusions join their own, and the Boolean that
    // fuses the pieces does not need them to match.
    let merged;
    let profile = match profile {
        Profile::Chain(chain) => {
            merged = crate::extrude::profile::merged_wire(chain);
            Profile::Chain(&merged)
        }
        region => region,
    };
    let join_curves = matches!(profile, Profile::Region(_));
    let mut built = Vec::with_capacity(path.len());
    // Where the profile is at the start of the next piece, and where the path before it ends.
    let mut placed = plane;
    let mut end = None;
    for run in
        path.chunk_by(|a, b| matches!((a, b), (SweepPiece::Segment(_), SweepPiece::Segment(_))))
    {
        let segments = run
            .iter()
            .filter_map(|piece| match piece {
                SweepPiece::Segment(segment) => Some(*segment),
                SweepPiece::Framed { .. } => None,
            })
            .collect::<Vec<_>>();
        if let [
            SweepPiece::Framed {
                frame,
                range,
                separation,
            },
        ] = run
        {
            let at = |u: Umm| {
                let at = frame
                    .derivatives::<1>(u)
                    .ok_or(GeometryError::UndefinedFrame)?;
                let isometry = golf_core::geometry::isometry_from_axes(
                    at.origin[0],
                    at.axes[2][0],
                    at.axes[0][0],
                )?;
                Ok::<_, OpError>((golf_spaces::Rigid::new(isometry)?, at.origin[0]))
            };
            let ((start, _), (finish, last)) = (at(range[0])?, at(range[1])?);
            let reach = reach(profile)?;
            let apart = (start * Point3::ZERO - placed * Point3::ZERO).length()
                + reach
                    * [Vector3::X, Vector3::Y]
                        .iter()
                        .map(|&axis| (start.rotation() * axis - placed.rotation() * axis).length())
                        .sum::<f64>();
            if apart > BASE_TOLERANCE {
                return Err(OpError::Invalid(
                    "a framed piece of a sweep must start where the profile is carried to",
                ));
            }
            let operation = crate::sweep_framed::build_sweep_framed(
                profile,
                frame.clone(),
                *range,
                separation,
                caps,
            )?;
            let part = operation.part()?;
            let ends = [caps_on(part, start), caps_on(part, finish)];
            built.push((operation, start, ends));
            placed = finish;
            end = Some(last);
            continue;
        }
        if let (Some(end), Some(first)) = (end, segments.first())
            && (first.start() - end).length() > BASE_TOLERANCE
        {
            return Err(OpError::Invalid(
                "a sweep's path pieces must join end to end",
            ));
        }
        let stations = golf_surfacing::stations(&segments, BASE_TOLERANCE)?;
        for (piece, station) in segments.iter().zip(&stations) {
            let placed = station.compose(placed)?;
            let n = placed.rotation() * Vector3::Z;
            let [start, _] = piece
                .directions()
                .ok_or(OpError::Invalid("a path piece of no length"))?;
            // Off across by so little that the piece's far end moves by no more than the tolerance.
            if n.cross(start).length() * piece.length() > BASE_TOLERANCE {
                return Err(OpError::Unsupported("a profile not across its path"));
            }
            let (operation, ends) = match *piece {
                PathSegment::Line { from, to } => crate::extrude::build_extrude(
                    profile,
                    placed,
                    (to - from).dot(n),
                    join_curves,
                    caps,
                )?,
                PathSegment::Arc {
                    centre,
                    axis,
                    angle,
                    ..
                } => {
                    let origin = placed.inverse_transform_point(centre);
                    let direction = placed.inverse_transform_vector(axis);
                    let sign = angle.signum();
                    let axis = Axis {
                        origin: Point2::new(origin.x, origin.y),
                        direction: Vector2::new(direction.x, direction.y) * sign,
                    };
                    crate::revolve::build_revolve(profile, placed, axis, angle.abs(), caps)?
                }
            };
            built.push((operation, placed, ends));
        }
        if let (Some(last), Some(station)) = (segments.last(), stations.last()) {
            placed = last.motion()?.compose(*station)?.compose(placed)?;
            end = Some(last.end()?);
        }
    }
    if built.is_empty() {
        return Err(OpError::Invalid("a sweep needs a path"));
    }
    Ok(built)
}

/// How far the profile reaches from its plane's origin.
fn reach(profile: Profile<'_>) -> Result<f64, OpError> {
    let wire = match profile {
        Profile::Region(region) => &region.outer,
        Profile::Chain(chain) => chain,
    };
    wire.curves.iter().try_fold(
        0f64,
        |most, c| Ok(most.max(c.pcurve.reach(|p| p.length())?)),
    )
}

/// The operation that makes [`sweep`]'s result, and where `caps` is off, the faces of that result
/// that the first piece made as its start cap and the last piece as its end cap.
fn build_sweep(
    region: &Region,
    plane: golf_spaces::Rigid<Isometry<3>>,
    path: &[SweepPiece],
    caps: Caps,
) -> Result<(Operation, Vec<golf_core::part::FaceKey>), OpError> {
    let mut parts = pieces(region.into(), plane, path, Caps::On)?.into_iter();
    let (mut operation, _, [starts, mut ends]) = parts
        .next()
        .ok_or(OpError::Invalid("a sweep needs a path"))?;
    crate::check::validate(&mut operation, Empty::Refused)?;
    for (mut part, placed, [_, end_caps]) in parts {
        crate::check::validate(&mut part, Empty::Refused)?;
        let (part, _) = part.commit()?;
        // The piece starts where the part so far ends: its cap there is on the part's, facing the
        // other way, which the Boolean need not look for.
        let mut mapping = Mapping::new();
        if let ([end], [start]) = (
            caps_on(operation.part()?, placed).as_slice(),
            caps_on(&part, placed).as_slice(),
        ) {
            let shared = |face| {
                vec![SharedFace {
                    face,
                    same_direction: false,
                }]
            };
            mapping.set_face(0, *end, shared(*start));
            mapping.set_face(1, *start, shared(*end));
        }
        // The result's entities are made by the sweep, except that the piece's end caps keep
        // their source until they are found and removed.
        let marked = match caps {
            Caps::On => Vec::new(),
            Caps::Off => end_caps,
        };
        let sources = crate::entities(&part)
            .into_iter()
            .map(|entity| {
                let source = match entity {
                    Entity::Face(f) if marked.contains(&f) => vec![part.source(entity)?],
                    _ => Vec::new(),
                };
                Ok((entity, source))
            })
            .collect::<Result<_, OpError>>()?;
        crate::boolean::apply_boolean(
            &mut operation,
            &part,
            BooleanOp::Fuse,
            mapping,
            Some(&sources),
            crate::boolean::ToolThreads::Plain,
        )?;
        if caps == Caps::On {
            continue;
        }
        let marked = marked
            .iter()
            .map(|&f| Ok(part.source(Entity::Face(f))?.identity()))
            .collect::<Result<Vec<_>, OpError>>()?;
        let result = operation.part()?;
        ends = result
            .faces()
            .map(|(f, _)| {
                let origins = operation.source_origins(&result.source(Entity::Face(f))?)?;
                Ok(origins.iter().any(|o| marked.contains(o)).then_some(f))
            })
            .filter_map(Result::transpose)
            .collect::<Result<Vec<_>, OpError>>()?;
    }
    let found = match caps {
        Caps::On => Vec::new(),
        // A cap that the path's last piece covered, along a closed path, is gone.
        Caps::Off => {
            let faces = operation
                .part()?
                .faces()
                .map(|(f, _)| f)
                .collect::<BTreeSet<_>>();
            starts
                .into_iter()
                .chain(ends)
                .filter(|f| faces.contains(f))
                .collect()
        }
    };
    Ok((operation, found))
}

/// The faces of `part` on the plane `plane` places at z = 0.
fn caps_on(part: &Part, plane: golf_spaces::Rigid<Isometry<3>>) -> Vec<golf_core::part::FaceKey> {
    let (origin, normal) = (
        plane * golf_spaces::Point3::ZERO,
        plane.rotation() * Vector3::Z,
    );
    part.faces()
        .filter(|(_, rec)| {
            let surface = rec.surface_local();
            let golf_core::geometry::Surface::Plane(_) = *surface.as_geometry() else {
                return false;
            };
            let iso = &surface.isometry;
            let along = (iso * golf_spaces::Point3::ZERO - origin).dot(normal);
            (iso.rotation() * Vector3::Z).cross(normal).length() <= crate::PARALLEL
                && along.abs() <= BASE_TOLERANCE.max(ON_PLANE * origin.length())
        })
        .map(|(f, _)| f)
        .collect()
}
