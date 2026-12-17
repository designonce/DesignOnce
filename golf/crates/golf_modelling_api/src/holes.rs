/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Holes, and a part cut by a plane or by sheets.

use golf_spaces::Point2;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::Axis;
use crate::DrilledHole;
use crate::Keep;
use crate::Location;
use crate::ModelError;
use crate::ModellingEdge;
use crate::ModellingFace;
use crate::Part;
use crate::Plane;
use crate::Result;
use crate::ShapeList;
use crate::Sketch;
use crate::SurfaceKind;
use crate::sketch::positive;

/// The depth and end shape of a drilled hole.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoleOptions {
    /// Depth in millimetres to the end of the cylinder, or `None` for a through hole.
    pub depth: Option<f64>,
    /// Included angle of the drill point in degrees, strictly between 0 and 180.
    /// A point requires a depth. Without a point the hole ends flat.
    pub tip_angle: Option<f64>,
}

impl From<Option<f64>> for HoleOptions {
    fn from(depth: Option<f64>) -> Self {
        Self {
            depth,
            tip_angle: None,
        }
    }
}

impl Part {
    /// Cuts a hole of `radius` millimetres along each location's -z, also open as far above.
    /// Pass a depth in millimetres, `None` to drill through, or [`HoleOptions`] for a drill point.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) for no locations, invalid sizes
    /// or an invalid drill point. Otherwise the errors of [`cut`](Self::cut).
    pub fn hole(
        &mut self,
        locations: &[Location],
        radius: f64,
        depth: impl Into<HoleOptions>,
    ) -> Result<crate::Drilled> {
        let operation = "hole";
        let tools = self.hole_tools(operation, locations, radius, depth.into())?;
        self.cut_holes(operation, &tools, locations, radius)
    }

    /// The solids [`hole`](Self::hole) cuts from the part.
    pub(crate) fn hole_tools(
        &self,
        operation: &'static str,
        locations: &[Location],
        radius: f64,
        options: HoleOptions,
    ) -> Result<Vec<Part>> {
        positive(operation, &[radius])?;
        let (h, tip) = self.hole_depth(operation, locations, radius, options)?;
        turned_at(
            operation,
            locations,
            &[(0., -tip), (radius, -h), (radius, h), (0., h)],
        )
    }

    /// Cuts a hole of `radius` millimetres at each location, as [`hole`](Self::hole) does, widened
    /// to `bore_radius` for `bore_depth` millimetres below the location.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) if the counterbore is no wider
    /// than the hole or reaches a drill point. Otherwise the errors of [`hole`](Self::hole).
    pub fn counter_bore_hole(
        &mut self,
        locations: &[Location],
        radius: f64,
        bore_radius: f64,
        bore_depth: f64,
        depth: impl Into<HoleOptions>,
    ) -> Result<crate::Drilled> {
        let operation = "counter_bore_hole";
        positive(operation, &[radius, bore_radius, bore_depth])?;
        let options = depth.into();
        let (h, tip) = self.hole_depth(operation, locations, radius, options)?;
        if options.tip_angle.is_some() && bore_depth >= h {
            return Err(ModelError::invalid(
                operation,
                "the counterbore must stop before the drill point",
            ));
        }
        if bore_radius <= radius {
            return Err(ModelError::invalid(
                operation,
                "the bore must be wider than the hole",
            ));
        }
        let profile = match bore_depth < h {
            true => vec![
                (0., -tip),
                (radius, -h),
                (radius, -bore_depth),
                (bore_radius, -bore_depth),
                (bore_radius, h),
                (0., h),
            ],
            // A bore as deep as the hole is all there is.
            false => vec![
                (0., -bore_depth),
                (bore_radius, -bore_depth),
                (bore_radius, h),
                (0., h),
            ],
        };
        let tools = turned_at(operation, locations, &profile)?;
        self.cut_holes(operation, &tools, locations, radius)
    }

    /// Cuts a hole of `radius` millimetres at each location, as [`hole`](Self::hole) does, widened
    /// at the location by a cone of `sink_radius` whose sides are `angle` degrees apart, as a
    /// countersunk screw's head is.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) if the countersink is no wider than
    /// the hole, its angle is outside (0, 180) degrees or it would cut away the bore or point.
    /// Otherwise the errors of [`hole`](Self::hole).
    pub fn counter_sink_hole(
        &mut self,
        locations: &[Location],
        radius: f64,
        sink_radius: f64,
        depth: impl Into<HoleOptions>,
        angle: f64,
    ) -> Result<crate::Drilled> {
        let operation = "counter_sink_hole";
        positive(operation, &[radius, sink_radius])?;
        if !(angle > 0. && angle < 180.) {
            return Err(ModelError::invalid(
                operation,
                "the countersink's angle must be between 0 and 180 degrees",
            ));
        }
        if sink_radius <= radius {
            return Err(ModelError::invalid(
                operation,
                "the countersink must be wider than the hole",
            ));
        }
        let options = depth.into();
        let (h, point) = self.hole_depth(operation, locations, radius, options)?;
        // The cone runs to its tip whatever the hole's depth, as build123d's does.
        let slope = golf_spaces::real::tan((angle / 2.).to_radians());
        let (tip, meets) = (sink_radius / slope, (sink_radius - radius) / slope);
        let top = [(sink_radius, 0.), (sink_radius, h), (0., h)];
        // A pointed drill must leave a cylinder and contain the rest of the countersink cone.
        if options.tip_angle.is_some()
            && (rounding::sign(h - meets, rounding::of(h.max(meets))) != rounding::Sign::Positive
                || rounding::sign(tip - point, rounding::of(tip.max(point)))
                    == rounding::Sign::Positive)
        {
            return Err(ModelError::invalid(
                operation,
                "the countersink would cut away the bore or drill point",
            ));
        }
        let below = match (meets < h, tip > h && options.tip_angle.is_none()) {
            (false, _) => vec![(0., -tip)],
            (true, true) => vec![
                (0., -tip),
                (sink_radius - h * slope, -h),
                (radius, -h),
                (radius, -meets),
            ],
            (true, false) => vec![(0., -point), (radius, -h), (radius, -meets)],
        };
        let profile = below.into_iter().chain(top).collect::<Vec<_>>();
        let tools = turned_at(operation, locations, &profile)?;
        self.cut_holes(operation, &tools, locations, radius)
    }

    /// Keeps the part's solids on the side of `plane` that `keep` names, above being the side its
    /// normal points to; none are left where they are all on the other side.
    ///
    /// [`Keep::Both`] keeps each side as solids of their own in the one part. A plane that only
    /// touches a solid leaves it whole. Sheets and wires stay as they are.
    pub fn split(&mut self, plane: &Plane, keep: Keep) -> Result<crate::Split> {
        let surface = golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            plane.isometry()?,
        );
        self.split_on("split", keep, |op| {
            golf_ops::apply_slice_by_surface(op, surface, true)
        })
    }

    /// Cuts the part's solids by `tool`'s sheets and keeps the side that `keep` names, above being
    /// the side the sheets' faces point to. [`Keep::Both`] keeps each side as solids of their own.
    ///
    /// A solid the sheets do not cut takes the side of the tool face whose surface, extended past
    /// the face's edges, is nearest it. Sheets and wires stay as they are.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::ErrorKind::Unsupported) where:
    ///
    /// - a sheet stops inside a solid, only touches it, or lies along one of its faces;
    /// - `tool` holds solids or wires, or cuts no solid;
    /// - with [`Keep::Above`] or [`Keep::Below`], a solid lies between two sheets that face the
    ///   same way, so it is on both sides of the tool.
    pub fn split_by(&mut self, tool: &Part, keep: Keep) -> Result<crate::Split> {
        self.split_on("split_by", keep, |op| {
            let solids = op.part()?.bodies().count();
            // Keeping both sides needs no sides, so a body between sheets that face the same
            // way is taken.
            let sides = match keep {
                Keep::Both => {
                    golf_ops::apply_slice_unsided(op, tool.part())?;
                    golf_ops::Sides::default()
                }
                Keep::Above | Keep::Below => golf_ops::apply_slice(op, tool.part())?,
            };
            // A solid the sheets cut becomes two or more.
            if op.part()?.bodies().count() == solids {
                return Err(golf_ops::OpError::Unsupported("a tool that cuts no solid"));
            }
            Ok(sides)
        })
    }

    fn split_on(
        &mut self,
        operation: &'static str,
        keep: Keep,
        slice: impl FnOnce(
            &mut golf_core::part::Operation,
        ) -> Result<golf_ops::Sides, golf_ops::OpError>,
    ) -> Result<crate::Split> {
        let mut sides = golf_ops::Sides::default();
        let changes = self.edit_tracked(operation, &[], |op| {
            sides = slice(op)?;
            keep_side(op, &sides, keep)
        })?;
        let bodies = |keys: Vec<_>| {
            keys.into_iter()
                .map(|key| crate::ModellingBody::new(self.part(), key))
                .collect::<Result<Vec<_>>>()
        };
        Ok(crate::Split {
            changes,
            above: if matches!(keep, Keep::Below) {
                Vec::new()
            } else {
                bodies(sides.above)?
            },
            below: if matches!(keep, Keep::Above) {
                Vec::new()
            } else {
                bodies(sides.below)?
            },
        })
    }

    /// Depths to the end of the cylinder and the tip, equal for a flat end.
    fn hole_depth(
        &self,
        operation: &'static str,
        locations: &[Location],
        radius: f64,
        options: HoleOptions,
    ) -> Result<(f64, f64)> {
        if locations.is_empty() {
            return Err(ModelError::invalid(operation, "no locations for holes"));
        }
        if let Some(depth) = options.depth {
            positive(operation, &[depth])?;
            let Some(angle) = options.tip_angle else {
                return Ok((depth, depth));
            };
            if !(angle > 0. && angle < 180.) {
                return Err(ModelError::invalid(
                    operation,
                    "the tip angle must be between 0 and 180 degrees",
                ));
            }
            let tip = depth + radius / real::tan((angle / 2.).to_radians());
            positive(operation, &[tip])?;
            if rounding::sign(tip - depth, rounding::of(tip)) != rounding::Sign::Positive {
                return Err(ModelError::invalid(
                    operation,
                    "the drill point is too short for this depth",
                ));
            }
            return Ok((depth, tip));
        }
        if options.tip_angle.is_some() {
            return Err(ModelError::invalid(
                operation,
                "a drill point requires a depth",
            ));
        }
        let bounds = self.whole_bounds().map_err(|e| e.during(operation))?;
        let middle = bounds.centre();
        let furthest = locations
            .iter()
            .map(|l| (l.position() - middle).length())
            .fold(0., f64::max);
        let through = bounds.size().length() + furthest;
        Ok((through, through))
    }

    fn cut_holes(
        &mut self,
        operation: &'static str,
        tools: &[Part],
        locations: &[Location],
        radius: f64,
    ) -> Result<crate::Drilled> {
        let cut = self.cut_all(tools).map_err(|e| e.during(operation))?;
        let holes = tools
            .iter()
            .zip(locations)
            .map(|(tool, location)| -> Result<_> {
                let faces = crate::edits::tool_faces(self, [tool]);
                let bore_faces = self.bore_faces(&faces, radius)?;
                let entry_rim = self.entry_rim(&bore_faces, location)?;
                Ok(DrilledHole {
                    faces,
                    bore_faces,
                    entry_rim,
                })
            })
            .collect::<Result<_>>()
            .map_err(|e| e.during(operation))?;
        Ok(crate::Drilled {
            changes: cut.changes,
            holes,
        })
    }

    pub(crate) fn bore_faces(
        &self,
        faces: &ShapeList<ModellingFace>,
        radius: f64,
    ) -> Result<ShapeList<ModellingFace>> {
        faces.filter_with(self, |face| {
            Ok(face.kind(self)? == SurfaceKind::Cylinder
                && face.radius(self)?.is_some_and(|r| {
                    rounding::sign(r - radius, rounding::of(radius)) == rounding::Sign::Zero
                }))
        })
    }

    fn entry_rim(
        &self,
        walls: &[ModellingFace],
        location: &Location,
    ) -> Result<Option<ModellingEdge>> {
        let axis = Axis::Z.moved(location.pose());
        let entry = walls.iter().try_fold(f64::NEG_INFINITY, |high, wall| {
            wall.extent_along(self, &axis).map(|(_, top)| high.max(top))
        })?;
        for wall in walls {
            for edge in wall.edges(self)? {
                if edge.kind(self)? != crate::CurveKind::Circle {
                    continue;
                }
                let [p, _] = edge.ends(self)?;
                let size = rounding::size_of([axis.origin(), p]).max(entry.abs());
                if rounding::sign(axis.position_of(p) - entry, rounding::of(size))
                    == rounding::Sign::Zero
                {
                    return Ok(Some(edge));
                }
            }
        }
        Ok(None)
    }
}

/// The profile, given as (distance from the axis, height), turned about each location's z axis.
fn turned_at(
    operation: &'static str,
    locations: &[Location],
    profile: &[(f64, f64)],
) -> Result<Vec<Part>> {
    let points = profile
        .iter()
        .map(|&(x, y)| Point2::new(x, y))
        .collect::<Vec<_>>();
    Sketch::polygon(&points)
        .and_then(|s| s.placed_on(&Plane::XZ)?.revolve(&Axis::Z, 360.))
        .map_err(|e| e.during(operation))?
        .placed_at(locations)
}

/// Removes the solids on the side of a slice that `keep` leaves out, keeping the part's sheets and
/// wireframes.
fn keep_side(
    op: &mut golf_core::part::Operation,
    sides: &golf_ops::Sides,
    keep: Keep,
) -> std::result::Result<(), golf_ops::OpError> {
    let gone = match keep {
        Keep::Above => &sides.below,
        Keep::Below => &sides.above,
        Keep::Both => return Ok(()),
    };
    if gone.is_empty() {
        return Ok(());
    }
    let part = op.part()?;
    let mut shells = Vec::new();
    for (key, body) in part.bodies() {
        if !gone.contains(&key) {
            shells.extend(body.shells());
        }
    }
    shells.extend(part.sheets().map(|(_, sheet)| sheet.shell));
    shells.extend(part.wireframes().map(|(_, wireframe)| wireframe.shell));
    golf_ops::retain_shells(op, &shells)
}
