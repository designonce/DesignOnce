/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::ShellContents;

use crate::Error;
use crate::RecordError;
use crate::Table;
use crate::read::at;

type Members = ShellContents<u32, u32, u32>;

pub(super) struct Topology {
    pub vertices: Vec<crate::Vertex>,
    pub edges: Vec<crate::Edge>,
    pub faces: Vec<crate::Face>,
    pub shells: Vec<Members>,
}

pub(super) struct Frames {
    pub vertices: Vec<golf_core::part::BodyFrame>,
    pub edges: Vec<golf_core::part::BodyFrame>,
    pub faces: Vec<golf_core::part::BodyFrame>,
    pub shells: Vec<golf_core::part::BodyFrame>,
}

fn assign(
    kind: Table,
    table: &mut [Option<golf_core::part::BodyFrame>],
    index: u32,
    frame: golf_core::part::BodyFrame,
) -> Result<(), Error> {
    let len = table.len();
    let slot = table.get_mut(index as usize).ok_or(Error::Reference {
        table: kind,
        index,
        len,
    })?;
    if slot
        .replace(frame)
        .is_some_and(|previous| previous != frame)
    {
        return Err(Error::Records(RecordError::SharedTopology));
    }
    Ok(())
}

fn complete(
    frames: Vec<Option<golf_core::part::BodyFrame>>,
) -> Result<Vec<golf_core::part::BodyFrame>, Error> {
    frames
        .into_iter()
        .map(|frame| frame.ok_or(Error::Records(RecordError::UnownedTopology)))
        .collect()
}

impl Topology {
    pub fn frames(
        &self,
        batch: &mut golf_core::part::Batch<'_>,
        placements: impl Iterator<Item = golf_core::geometry::BodyPlacement>,
    ) -> Result<Frames, Error> {
        let mut vertices = vec![None; self.vertices.len()];
        let mut edges = vec![None; self.edges.len()];
        let mut faces = vec![None; self.faces.len()];
        let mut shells = Vec::new();
        for (shell, placement) in self.shells.iter().zip(placements) {
            let frame = batch.reserve_body(placement)?;
            shells.push(frame);
            match shell {
                Members::Faces(members) => {
                    for &face in members {
                        assign(Table::Faces, &mut faces, face, frame)?;
                    }
                }
                Members::Wire(members) => {
                    for &edge in members {
                        assign(Table::Edges, &mut edges, edge, frame)?;
                    }
                }
                Members::Point(vertex) => assign(Table::Vertices, &mut vertices, *vertex, frame)?,
            }
        }
        let faces = complete(faces)?;
        for (face, frame) in self.faces.iter().zip(&faces) {
            for coedge in face.loops.iter().flatten() {
                assign(Table::Edges, &mut edges, at(coedge.edge)?, *frame)?;
            }
        }
        let edges = complete(edges)?;
        for (edge, frame) in self.edges.iter().zip(&edges) {
            for vertex in edge.ends {
                assign(Table::Vertices, &mut vertices, at(vertex)?, *frame)?;
            }
        }
        Ok(Frames {
            vertices: complete(vertices)?,
            edges,
            faces,
            shells,
        })
    }
}
