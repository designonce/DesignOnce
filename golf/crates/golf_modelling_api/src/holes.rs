/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Holes, and a part cut by a plane or by sheets.

use golf_spaces::Point2;

use crate::Axis;
use crate::Keep;
use crate::Location;
use crate::ModelError;
use crate::Part;
use crate::Plane;
use crate::Result;
use crate::Sketch;
use crate::sketch::positive;

impl Part {
    /// Cuts a hole of `radius` millimetres at each location, along the location's -z, `depth` deep
    /// or through the whole part where `None`. Each hole is also open above its location, as far as
    /// it goes below.
    pub fn hole(
        &mut self,
        locations: &[Location],
        radius: f64,
        depth: Option<f64>,
    ) -> Result<crate::Drilled> {
        let operation = "hole";
        let tools = self.hole_tools(operation, locations, radius, depth)?;
        self.cut_holes(operation, &tools)
    }

    /// The solids [`hole`](Self::hole) cuts from the part.
    pub(crate) fn hole_tools(
        &self,
        operation: &'static str,
        locations: &[Location],
        radius: f64,
        depth: Option<f64>,
    ) -> Result<Vec<Part>> {
        positive(operation, &[radius])?;
        let h = self.hole_depth(operation, locations, depth)?;
        turned_at(
            operation,
            locations,
            &[(0., -h), (radius, -h), (radius, h), (0., h)],
        )
    }

    /// Cuts a hole of `radius` millimetres at each location, as [`hole`](Self::hole) does, widened
    /// to `bore_radius` for `bore_depth` below the location.
    pub fn counter_bore_hole(
        &mut self,
        locations: &[Location],
        radius: f64,
        bore_radius: f64,
        bore_depth: f64,
        depth: Option<f64>,
    ) -> Result<crate::Drilled> {
        let operation = "counter_bore_hole";
        positive(operation, &[radius, bore_radius, bore_depth])?;
        let h = self.hole_depth(operation, locations, depth)?;
        if bore_radius <= radius {
            return Err(ModelError::invalid(
                operation,
                "the bore must be wider than the hole",
            ));
        }
        let profile = match bore_depth < h {
            true => vec![
                (0., -h),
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
        self.cut_holes(operation, &turned_at(operation, locations, &profile)?)
    }

    /// Cuts a hole of `radius` millimetres at each location, as [`hole`](Self::hole) does, widened
    /// at the location by a cone of `sink_radius` whose sides are `angle` degrees apart, as a
    /// countersunk screw's head is.
    pub fn counter_sink_hole(
        &mut self,
        locations: &[Location],
        radius: f64,
        sink_radius: f64,
        depth: Option<f64>,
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
        let h = self.hole_depth(operation, locations, depth)?;
        // The cone runs to its tip whatever the hole's depth, as build123d's does.
        let slope = golf_spaces::real::tan((angle / 2.).to_radians());
        let (tip, meets) = (sink_radius / slope, (sink_radius - radius) / slope);
        let top = [(sink_radius, 0.), (sink_radius, h), (0., h)];
        let below = match (meets < h, tip > h) {
            (false, _) => vec![(0., -tip)],
            (true, true) => vec![
                (0., -tip),
                (sink_radius - h * slope, -h),
                (radius, -h),
                (radius, -meets),
            ],
            (true, false) => vec![(0., -h), (radius, -h), (radius, -meets)],
        };
        let profile = below.into_iter().chain(top).collect::<Vec<_>>();
        self.cut_holes(operation, &turned_at(operation, locations, &profile)?)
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

    /// How deep a hole goes: `depth`, or past the far side of the part from every location.
    fn hole_depth(
        &self,
        operation: &'static str,
        locations: &[Location],
        depth: Option<f64>,
    ) -> Result<f64> {
        if locations.is_empty() {
            return Err(ModelError::invalid(operation, "no locations for holes"));
        }
        if let Some(d) = depth {
            positive(operation, &[d])?;
            return Ok(d);
        }
        let bounds = self.whole_bounds().map_err(|e| e.during(operation))?;
        let middle = bounds.centre();
        let furthest = locations
            .iter()
            .map(|l| (l.position() - middle).length())
            .fold(0., f64::max);
        Ok(bounds.size().length() + furthest)
    }

    /// The part with the tools cut away, each a hole.
    fn cut_holes(&mut self, operation: &'static str, tools: &[Part]) -> Result<crate::Drilled> {
        let cut = self.cut_all(tools).map_err(|e| e.during(operation))?;
        let holes = tools
            .iter()
            .map(|tool| {
                crate::edits::source_faces(self, |part, entity| {
                    part == tool.part().key() && matches!(entity, golf_core::part::Entity::Face(_))
                })
            })
            .collect();
        Ok(crate::Drilled {
            changes: cut.changes,
            holes,
        })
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
