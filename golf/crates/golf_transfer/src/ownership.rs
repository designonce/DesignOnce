/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::part::ShellContents;

use crate::Body;
use crate::Colour;
use crate::Error;
use crate::Id;
use crate::Members;
use crate::OwnedShell;
use crate::OwnerId;
use crate::Ownership;
use crate::Part;
use crate::RecordError;
use crate::SheetOrWireframe;
use crate::ShellOwner;
use crate::geometry::Transform;
use crate::topology::Topology;

impl OwnedShell {
    fn from_kernel(
        part: &golf_core::part::Part,
        key: golf_core::part::ShellKey,
    ) -> Result<Self, Error> {
        let shell = part.shell_record(key)?;
        let contents = match shell.contents() {
            ShellContents::Faces(faces) => {
                Members::Faces(faces.iter().map(|f| f.key.into()).collect())
            }
            ShellContents::Wire(edges) => {
                Members::Wire(edges.iter().map(|e| e.key.into()).collect())
            }
            ShellContents::Point(vertex) => Members::Point(vertex.key.into()),
        };
        Ok(Self {
            id: key.into(),
            contents,
            closed: shell.closed_by_face_uses(),
        })
    }
}

impl From<golf_core::part::Owner> for OwnerId {
    fn from(owner: golf_core::part::Owner) -> Self {
        match owner {
            golf_core::part::Owner::Body(key) => Self::Body(key.into()),
            golf_core::part::Owner::Sheet(key) => Self::Other(ShellOwner::Sheet, key.into()),
            golf_core::part::Owner::Wireframe(key) => {
                Self::Other(ShellOwner::Wireframe, key.into())
            }
        }
    }
}

impl OwnerId {
    pub(crate) fn of(kind: ShellOwner, id: Id) -> Self {
        Self::Other(kind, id)
    }
}

impl SheetOrWireframe {
    pub(crate) fn owner(&self) -> OwnerId {
        OwnerId::of(self.kind, self.id)
    }

    fn from_kernel<K>(
        part: &golf_core::part::Part,
        kind: ShellOwner,
        key: golf_core::geometry::Key<K>,
        first_key: Option<golf_core::geometry::Key<K>>,
        shell: golf_core::part::ShellKey,
        (placement, colour): (
            golf_core::geometry::BodyPlacement,
            Option<golf_core::part::Colour>,
        ),
    ) -> Result<Self, Error> {
        Ok(Self {
            kind,
            id: key.into(),
            first_key: first_key.unwrap_or(key).into(),
            placement: Transform::from_kernel(placement.rigid()),
            colour: colour.map(Colour::from_kernel).transpose()?,
            shell: OwnedShell::from_kernel(part, shell)?,
        })
    }
}

impl Ownership {
    /// Each owner's id and first key: the bodies, then the sheets and wireframes.
    pub(crate) fn owners(&self) -> impl Iterator<Item = (OwnerId, OwnerId)> + '_ {
        self.bodies
            .iter()
            .map(|body| (OwnerId::Body(body.id), OwnerId::Body(body.first_key)))
            .chain(
                self.sheets_and_wireframes
                    .iter()
                    .map(|row| (row.owner(), OwnerId::of(row.kind, row.first_key))),
            )
    }

    /// The owners that make up the part, as [`owners`](Self::owners) gives them.
    pub(crate) fn product_owners(&self) -> Vec<(OwnerId, OwnerId)> {
        match &self.product {
            Some(chosen) => self.chosen(chosen),
            None => {
                let bodies = self.owners().take(self.bodies.len()).collect::<Vec<_>>();
                if !bodies.is_empty() {
                    return bodies;
                }
                let others = self.owners().skip(self.bodies.len());
                let (sheets, wireframes): (Vec<_>, Vec<_>) = others
                    .partition(|(id, _)| matches!(id, OwnerId::Other(crate::ShellOwner::Sheet, _)));
                if sheets.is_empty() {
                    wireframes
                } else {
                    sheets
                }
            }
        }
    }

    /// The owners of `chosen`, as [`owners`](Self::owners) gives them.
    pub(crate) fn chosen(&self, chosen: &[OwnerId]) -> Vec<(OwnerId, OwnerId)> {
        let chosen = chosen.iter().collect::<HashSet<_>>();
        self.owners()
            .filter(|(id, _)| chosen.contains(id))
            .collect()
    }

    /// Whether `chosen` names owners of the part, each once, in the order of the owners.
    pub(crate) fn is_chosen(&self, chosen: &[OwnerId]) -> bool {
        let mut owners = self.owners().map(|(id, _)| id);
        chosen.iter().all(|id| owners.any(|owner| owner == *id))
    }

    pub(crate) fn from_kernel(part: &golf_core::part::Part) -> Result<Self, Error> {
        let bodies = part
            .bodies()
            .map(|(key, body)| {
                Ok(Body {
                    id: key.into(),
                    first_key: body.first_key.unwrap_or(key).into(),
                    placement: Transform::from_kernel(body.placement.rigid()),
                    colour: body.colour.map(Colour::from_kernel).transpose()?,
                    bounding: OwnedShell::from_kernel(part, body.bounding)?,
                    voids: body
                        .voids
                        .iter()
                        .map(|&key| OwnedShell::from_kernel(part, key))
                        .collect::<Result<_, _>>()?,
                })
            })
            .collect::<Result<_, Error>>()?;
        let sheets_and_wireframes = part
            .sheets()
            .map(|(key, sheet)| {
                SheetOrWireframe::from_kernel(
                    part,
                    ShellOwner::Sheet,
                    key,
                    sheet.first_key,
                    sheet.shell,
                    (sheet.placement, sheet.colour),
                )
            })
            .chain(part.wireframes().map(|(key, wireframe)| {
                SheetOrWireframe::from_kernel(
                    part,
                    ShellOwner::Wireframe,
                    key,
                    wireframe.first_key,
                    wireframe.shell,
                    (wireframe.placement, wireframe.colour),
                )
            }))
            .collect::<Result<_, Error>>()?;
        let product = match part.product() {
            golf_core::part::Product::Automatic => None,
            golf_core::part::Product::Explicit(_) => Some(
                part.product_owners()?
                    .into_iter()
                    .map(|owner| match owner {
                        golf_core::part::Owner::Body(key) => OwnerId::Body(key.into()),
                        golf_core::part::Owner::Sheet(key) => {
                            OwnerId::Other(ShellOwner::Sheet, key.into())
                        }
                        golf_core::part::Owner::Wireframe(key) => {
                            OwnerId::Other(ShellOwner::Wireframe, key.into())
                        }
                    })
                    .collect(),
            ),
        };
        Ok(Self {
            part: part.key().into(),
            bodies,
            sheets_and_wireframes,
            product,
        })
    }

    pub(crate) fn topology(&self, part: &Part) -> Result<Topology, Error> {
        fn positions(ids: impl Iterator<Item = Id>) -> Result<HashMap<Id, u32>, Error> {
            ids.enumerate()
                .map(|(i, id)| Ok((id, u32::try_from(i)?)))
                .collect()
        }
        let faces = positions(part.faces.iter().map(|row| row.id))?;
        let edges = positions(part.edges.iter().map(|row| row.id))?;
        let vertices = positions(part.vertices.iter().map(|row| row.id))?;
        let row = |ids: &HashMap<Id, u32>, key: &Id| {
            ids.get(key)
                .copied()
                .ok_or(Error::Records(RecordError::MissingShellMember))
        };
        let mut owners = HashSet::new();
        if !self.owners().all(|(id, _)| owners.insert(id)) {
            return Err(Error::Records(RecordError::RepeatedOwner));
        }
        if self
            .product
            .as_deref()
            .is_some_and(|chosen| !self.is_chosen(chosen))
        {
            return Err(Error::Records(RecordError::ChosenOwner));
        }
        let mut ids = HashSet::new();
        let mut shells = Vec::new();
        let owned = self
            .bodies
            .iter()
            .flat_map(|body| std::iter::once(&body.bounding).chain(&body.voids))
            .chain(self.sheets_and_wireframes.iter().map(|row| &row.shell));
        for shell in owned {
            if !ids.insert(shell.id) {
                return Err(Error::Records(RecordError::RepeatedShell));
            }
            let members = match &shell.contents {
                Members::Faces(keys) => ShellContents::Faces(
                    keys.iter()
                        .map(|id| row(&faces, id))
                        .collect::<Result<_, _>>()?,
                ),
                Members::Wire(keys) => ShellContents::Wire(
                    keys.iter()
                        .map(|id| row(&edges, id))
                        .collect::<Result<_, _>>()?,
                ),
                Members::Point(key) => ShellContents::Point(row(&vertices, key)?),
            };
            shells.push(members);
        }
        Ok(Topology {
            vertices: part.vertices.clone(),
            edges: part.edges.clone(),
            faces: part.faces.clone(),
            shells,
        })
    }
}
