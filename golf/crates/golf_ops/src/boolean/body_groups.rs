/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Body membership across a Boolean's sections and enclosed regions.

use std::collections::HashMap;

use golf_core::geometry::Owner;
use golf_core::part::Colour;
use golf_core::part::Entity;
use golf_core::part::Part;
use golf_core::part::ShellKey;
use golf_core::part::SourceEntity;

use super::Copied;
use super::FaceId;
use super::Side;
use super::arrange::Region;
use super::sections::Found;
use crate::OpError;
use crate::assemble::join;
use crate::assemble::root;

pub(crate) struct Member {
    /// The body or sheet's first key.
    pub first: Owner,
    pub colour: Option<Colour>,
    pub sources: Vec<SourceEntity>,
}

#[derive(Clone, Copy)]
pub(crate) struct FaceOrigin {
    pub group: usize,
    /// The first key of the target's body or sheet that holds the face; none for the tool's.
    pub target: Option<Owner>,
    pub default_colour: Option<Colour>,
    pub explicit: bool,
}

pub(crate) struct Groups {
    pub faces: HashMap<FaceId, FaceOrigin>,
    pub members: Vec<[Vec<Member>; 2]>,
}

/// A body or sheet of an operand: its side, key, first key, shells and colour.
struct Holder {
    side: usize,
    owner: Owner,
    first: Owner,
    shells: Vec<ShellKey>,
    colour: Option<Colour>,
}

impl Holder {
    /// The bodies, then the sheets, of each operand, in key order.
    fn all(parts: [&Part; 2]) -> Vec<Self> {
        let mut holders = Vec::new();
        for (side, part) in parts.into_iter().enumerate() {
            for (key, body) in part.bodies() {
                holders.push(Self {
                    side,
                    owner: Owner::Body(key),
                    first: Owner::Body(body.first_key.unwrap_or(key)),
                    shells: body.shells().collect(),
                    colour: body.colour,
                });
            }
            for (key, sheet) in part.sheets() {
                holders.push(Self {
                    side,
                    owner: Owner::Sheet(key),
                    first: Owner::Sheet(sheet.first_key.unwrap_or(key)),
                    shells: vec![sheet.shell],
                    colour: sheet.colour,
                });
            }
        }
        holders
    }
}

impl Groups {
    pub fn new(
        parts: [&Part; 2],
        regions: &[Region],
        sides: &[Side],
        found: &Found,
        copied: Option<&Copied>,
    ) -> Result<Self, OpError> {
        let holders = Holder::all(parts);
        let mut faces = HashMap::new();
        let mut vertices = HashMap::new();
        for (index, holder) in holders.iter().enumerate() {
            let part = parts[holder.side];
            for &shell in &holder.shells {
                for face in part.shell_record(shell)?.face_keys() {
                    faces.insert(FaceId(holder.side, face), index);
                    for edge in part.face_record(face)?.edges_uncached() {
                        for vertex in part.edge_record(edge)?.ends() {
                            vertices.insert((holder.side, vertex), index);
                        }
                    }
                }
            }
        }

        let mut parent = (0..holders.len()).collect::<Vec<_>>();
        let mut points = HashMap::new();
        for (vertex, point) in &found.vertices {
            if let Some(&holder) = vertices.get(vertex)
                && let Some(other) = points.insert(found.points.root(*point), holder)
            {
                join(&mut parent, other, holder);
            }
        }
        for section in &found.sections {
            for (a, b, _) in &section.cuts {
                join(&mut parent, faces[a], faces[b]);
                if let super::sections::SectionCurve::Edge(edge) = section.curve {
                    for source in found.contributors.get(&(*a, edge)).into_iter().flatten() {
                        join(&mut parent, faces[a], faces[source]);
                    }
                }
            }
        }
        // A contained solid can contribute no boundary intersection. Use a point
        // already classified inside or on the other operand to identify its body. A sheet
        // encloses nothing, so only bodies are tested.
        let mut walls = HashMap::new();
        for (region, classification) in regions.iter().zip(sides) {
            if matches!(classification, Side::Outside) {
                continue;
            }
            let own = faces[&region.face];
            for (other, holder) in holders.iter().enumerate() {
                if region.face.0 == holder.side
                    || !matches!(holder.owner, Owner::Body(_))
                    || root(&mut parent, own) == root(&mut parent, other)
                {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(slot) = walls.entry(other) {
                    slot.insert(parts[holder.side].shell_walls_local(
                        holder.shells.iter().copied(),
                        golf_core::part::BASE_TOLERANCE,
                    )?);
                }
                join_enclosed(&mut parent, own, other, &walls[&other], &region.inside)?;
            }
        }
        let mut members = (0..holders.len())
            .map(|_| [Vec::new(), Vec::new()])
            .collect::<Vec<_>>();
        let faces = faces
            .into_iter()
            .map(|(id, index)| {
                let holder = &holders[index];
                (
                    id,
                    FaceOrigin {
                        group: root(&mut parent, index),
                        target: (holder.side == 0).then_some(holder.first),
                        default_colour: holder.colour.or(parts[holder.side].colour()),
                        explicit: parts[holder.side].own_face_colour(id.1).is_some(),
                    },
                )
            })
            .collect();
        for (i, holder) in holders.into_iter().enumerate() {
            let side = holder.side;
            let entity = Entity::from(holder.owner);
            let sources = match copied
                .and_then(|map| map.get(&entity))
                .filter(|_| side == 1)
            {
                Some(original) => original.clone(),
                None => vec![parts[side].source(entity)?],
            };
            members[root(&mut parent, i)][side].push(Member {
                first: holder.first,
                colour: holder.colour.or_else(|| {
                    parts[side]
                        .colour()
                        .filter(|c| Some(*c) != parts[0].colour())
                }),
                sources,
            });
        }
        Ok(Self { faces, members })
    }
}

fn join_enclosed(
    parent: &mut [usize],
    own: usize,
    other: usize,
    walls: &golf_core::geometry::FaceWalls<'_>,
    point: &golf_spaces::Point3,
) -> Result<(), OpError> {
    if !walls.touching(point).is_empty()
        || walls
            .encloses(point)
            .ok_or(golf_core::geometry::ShellError::UndecidableRay)?
    {
        join(parent, own, other);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::*;

    #[test]
    fn a_sheet_across_a_box_is_indexed_with_its_faces_and_grouped_with_the_box() {
        let (solid, _) = crate::cuboid(2., 2., 2.).expect("the box is valid");
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.polygon(&[
            golf_spaces::Point2::new(-1., -1.),
            golf_spaces::Point2::new(3., -1.),
            golf_spaces::Point2::new(3., 3.),
            golf_spaces::Point2::new(-1., 3.),
        ]);
        let wires =
            golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("it closes");
        let region = golf_sketch::regions(&wires).remove(0);
        let (sheet, _) =
            crate::face_from_region(&region, &golf_spaces::Isometry3::translation(0., 0., 1.))
                .expect("a sheet");
        let tolerances = super::super::tolerances::Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let found = super::super::sections::sections(
            [solid.view(), sheet.view()],
            tolerances,
            super::super::mapping::Mapping::default(),
        )
        .expect("sections");
        assert!(!found.sections.is_empty());
        let groups =
            Groups::new([&solid, &sheet], &[], &[], &found, None).expect("the owners group");
        let (key, _) = sheet.sheets().next().expect("the sheet");
        let (face, _) = sheet.faces().next().expect("the sheet's face");
        let origin = groups.faces[&FaceId(1, face)];
        assert_eq!(origin.target, None);
        let (body, _) = solid.bodies().next().expect("the box");
        let groups_of = groups
            .members
            .iter()
            .filter(|[targets, tools]| !targets.is_empty() || !tools.is_empty())
            .map(|[targets, tools]| {
                (
                    targets.iter().map(|m| m.first).collect::<Vec<_>>(),
                    tools.iter().map(|m| m.first).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            groups_of,
            vec![(vec![Owner::Body(body)], vec![Owner::Sheet(key)])]
        );
    }

    #[test]
    fn rays_through_tool_corners_leave_the_input_unchanged() -> Result<(), OpError> {
        let (stock, _) = crate::cuboid(1., 1., 1.)?;
        let mut faces = Vec::new();
        for direction in golf_core::geometry::RAY_DIRECTIONS {
            // Each ray meets the corner of a box before crossing any other box.
            let corner = Vector3::from(direction) * 10.;
            for (key, _) in stock.faces() {
                let mut face = stock.face(key)?.ray_geometry_local().expect("cuboid face");
                face.surface.isometry = face
                    .surface
                    .isometry
                    .translated(corner)
                    .expect("finite translation");
                face.bounds = None;
                faces.push((key, Some(face)));
            }
        }
        let walls =
            golf_core::geometry::FaceWalls::from_prepared(faces, golf_core::part::BASE_TOLERANCE);
        let mut target = stock.fork()?.0;
        let before = target.key();
        let mut groups = [0, 1];
        let result = target.edit(|op| {
            let mut batch = op.batch()?;
            batch.set_name("candidate".to_owned())?;
            batch.materialize()?;
            join_enclosed(&mut groups, 0, 1, &walls, &Point3::ZERO)
        });
        assert!(matches!(
            result,
            Err(OpError::Unsupported(
                "a point every ray from which touches a face or meets its boundary"
            ))
        ));
        assert_eq!(groups, [0, 1]);
        assert_eq!(target.key(), before);
        Ok(())
    }
}
