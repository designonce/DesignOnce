/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sheets and wireframes of a part, and the result an operation gives back where it would have
//! left a body open.

use std::sync::Arc;

use golf_core::part::Owner;
use golf_core::part::PartKey;
use golf_core::part::SheetKey;
use golf_core::part::WireframeKey;

use crate::EntityId;
use crate::Location;
use crate::ModelError;
use crate::Part;
use crate::Result;
use crate::owner::OwnerHandle;
use crate::part::BoundingBox;
use crate::part::wire_or_point_bounds;
use crate::topology::ModellingEdge;
use crate::topology::ModellingFace;
use crate::topology::ModellingVertex;
use crate::topology::ShapeList;
use crate::topology::failed;

fn owner_records<'a>(
    part: &'a Part,
    owner: Owner,
    operation: &'static str,
) -> Result<Vec<&'a golf_core::part::Shell>> {
    part.part()
        .owner_shells(owner)
        .map_err(|e| failed(operation, e))?
        .into_iter()
        .map(|shell| {
            part.part()
                .shell_record(shell)
                .map_err(|e| failed(operation, e))
        })
        .collect()
}

macro_rules! owner_handle {
    ($(#[$doc:meta])* $name:ident, $key:ty, $record:ty) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(pub(crate) OwnerHandle<$key>);

        impl $name {
            pub(crate) fn historical(self) -> Self {
                Self(self.0.historical())
            }

            pub(crate) fn new(part: &golf_core::part::Part, key: $key) -> Result<Self> {
                OwnerHandle::new(part, key).map(Self)
            }

            /// The keys of what it became in `part`, where the handle may be used on `part`.
            pub(crate) fn keys_at(&self, part: &Part, operation: &'static str) -> Result<Vec<$key>> {
                self.0.keys_at(part, false, operation)
            }

            /// The handle as bytes that [`from_saved`](Self::from_saved) reads, to save with its part.
            ///
            /// # Errors
            ///
            /// [`Failed`](crate::ErrorKind::Failed) where the bytes cannot be written.
            pub fn saved(&self) -> Result<Vec<u8>> {
                self.0.saved()
            }

            /// The handle [`saved`](Self::saved) wrote. It names the same entity in the part saved with
            /// it, once that part is restored.
            ///
            /// # Errors
            ///
            /// [`Io`](crate::ErrorKind::Io) where `bytes` is not a saved handle of this kind.
            pub fn from_saved(bytes: &[u8]) -> Result<Self> {
                OwnerHandle::from_saved(bytes).map(Self)
            }

            /// Binds a saved handle to the part restored with it. Ordinary handles that resolve to
            /// one owner take its current identity. Handles in [`Changes`](crate::Changes) keep their
            /// recorded identities. Use [`resolve`](Self::resolve) for current owners.
            ///
            /// # Errors
            ///
            /// [`Io`](crate::ErrorKind::Io) where `bytes` is not a saved handle of this kind, and
            /// [`WrongPart`](crate::ErrorKind::WrongPart) where `part` was not restored from the handle's
            /// part.
            pub fn from_saved_in(bytes: &[u8], part: &Part) -> Result<Self> {
                OwnerHandle::from_saved_in(bytes, part).map(Self)
            }

            pub(crate) fn restored(
                read_at: PartKey,
                key: $key,
                tracked: golf_core::part::StableId<$record>,
            ) -> Self {
                Self(OwnerHandle::restored(read_at, key, tracked))
            }

            /// The diagnostic record key in the revision where the handle was selected.
            pub fn debug_record_key(&self) -> EntityId {
                self.0.debug_record_key()
            }

            /// The history of the part it is used on without `resolve`: the part it was loaded
            /// with, or else the part it was read from.
            pub fn history(&self) -> Option<golf_core::part::PartStreamKey> {
                self.0.history()
            }

            /// The exact history to match when saving this handle, even while detached.
            pub fn saved_history(&self) -> golf_core::part::PartStreamKey {
                self.0.saved_history()
            }

            /// Its identity in its part's history, which edits that continue it keep.
            pub fn stable_entity_id(&self) -> crate::StableEntityId {
                self.0.stable_entity_id()
            }

            /// The part version it was selected from.
            pub fn read_at(&self) -> PartKey {
                self.0.read_at
            }

            /// Its identity in its part's history, which edits that continue it keep.
            pub fn stable_id(&self) -> golf_core::part::StableId<$record> {
                self.0.tracked
            }

            /// What it became in `part`, a later version of its part or a fork of it made after
            /// it was selected: itself, the pieces an edit split it into, or none where an edit
            /// removed it or turned it into another kind of owner.
            ///
            /// # Errors
            ///
            /// [`WrongPart`](crate::ErrorKind::WrongPart) where `part` is not such a part, and
            /// [`Untracked`](crate::ErrorKind::Untracked) where an edit could not say what it
            /// became.
            pub fn resolve(&self, part: &Part) -> Result<Vec<Self>> {
                Ok(self.0.resolve(part)?.into_iter().map(Self).collect())
            }

            /// Its own colour, if it has one, which its faces without their own show in place of
            /// the part's.
            pub fn colour(&self, part: &Part) -> Result<Option<crate::Colour>> {
                self.0.colour(part)
            }

            /// Where it is placed in its part.
            pub fn placement(&self, part: &Part) -> Result<Location> {
                let owner = self.0.checked(part, "placement")?;
                let placement = part
                    .part()
                    .owner_placement(owner)
                    .map_err(|e| failed("placement", e))?;
                Location::from_pose(*placement.raw()).map_err(|e| e.during("placement"))
            }

            /// Its edges, each once, in key order.
            pub fn edges(&self, part: &Part) -> Result<ShapeList<ModellingEdge>> {
                let owner = self.0.checked(part, "edges")?;
                part
                    .part()
                    .owner_members(owner)
                    .map_err(|e| failed("edges", e))?
                    .edges
                    .into_iter()
                    .map(|key| ModellingEdge::new(part.part(), key))
                    .collect()
            }

            /// Its vertices, each once, in key order.
            pub fn vertices(&self, part: &Part) -> Result<ShapeList<ModellingVertex>> {
                let owner = self.0.checked(part, "vertices")?;
                part
                    .part()
                    .owner_members(owner)
                    .map_err(|e| failed("vertices", e))?
                    .vertices
                    .into_iter()
                    .map(|key| ModellingVertex::new(part.part(), key))
                    .collect()
            }

            /// Moves it in its part and returns its revised handle.
            pub fn move_by(&self, part: &mut Part, location: &Location) -> Result<Self> {
                self.0.move_by(part, location).map(Self)
            }

            /// A new part of it alone, with its key and identity, whose product is it: explicit
            /// where `part`'s is, and otherwise automatic.
            ///
            /// # Errors
            ///
            /// [`NotFound`](crate::ErrorKind::NotFound) or
            /// [`Ambiguous`](crate::ErrorKind::Ambiguous) where an edit removed or split it, and
            /// [`WrongPart`](crate::ErrorKind::WrongPart) for a part of another history.
            pub fn isolated(&self, part: &Part) -> Result<Part> {
                self.0.isolated(part)
            }
        }
    };
}

owner_handle!(
    /// A sheet of a part: one connected face shell, open or closed, with no inside. Two handles are
    /// equal when they name the same sheet of the same part.
    ModellingSheet,
    SheetKey,
    golf_core::part::Sheet
);

owner_handle!(
    /// A wireframe of a part: one wire of edges, or one lone point. Two handles are equal when they
    /// name the same wireframe of the same part.
    ModellingWireframe,
    WireframeKey,
    golf_core::part::Wireframe
);

impl ModellingSheet {
    /// Its faces, in the order of its shell.
    pub fn faces(&self, part: &Part) -> Result<ShapeList<ModellingFace>> {
        self.faces_for(part, "faces")
    }

    fn faces_for(&self, part: &Part, operation: &'static str) -> Result<ShapeList<ModellingFace>> {
        let owner = self.0.checked(part, operation)?;
        owner_records(part, owner, operation)?
            .into_iter()
            .flat_map(|shell| shell.face_keys())
            .map(|key| ModellingFace::new(part.part(), key))
            .collect()
    }

    /// The sum of its faces' areas, in square millimetres.
    pub fn area(&self, part: &Part) -> Result<f64> {
        self.faces_for(part, "area")?
            .iter()
            .try_fold(0., |sum, face| Ok(sum + face.area(part)?))
    }

    /// The box round its faces, each side moved in to the furthest point found on a face.
    pub fn bounding_box(&self, part: &Part) -> Result<BoundingBox> {
        self.faces_for(part, "bounding_box")?
            .iter()
            .map(|face| face.bounding_box(part))
            .reduce(|a, b| Ok(a?.union(&b?)))
            .unwrap_or_else(|| Err(failed("bounding_box", "the sheet has no faces")))
    }

    /// Whether every edge of its faces is used twice, so that it has no free edges.
    pub fn is_closed(&self, part: &Part) -> Result<bool> {
        let owner = self.0.checked(part, "is_closed")?;
        Ok(owner_records(part, owner, "is_closed")?
            .into_iter()
            .all(golf_core::part::Shell::closed_by_face_uses))
    }

    /// Triangles of this sheet alone in `part`'s frame, as [`Part::mesh`] makes them, whether or
    /// not the sheet is in the part's product. Its issues, single precision included, are those
    /// of this mesh alone; its free edges are in `open_edges` and are no issue.
    ///
    /// # Errors
    ///
    /// [`NotFound`](crate::ErrorKind::NotFound) or [`Ambiguous`](crate::ErrorKind::Ambiguous)
    /// where an edit removed or split the sheet, [`WrongPart`](crate::ErrorKind::WrongPart) for a
    /// part of another history, and [`Failed`](crate::ErrorKind::Failed) only where no mesh can be
    /// made at all.
    pub fn mesh(&self, part: &Part, chord: f64, angle: f64) -> Result<crate::Mesh> {
        self.0.mesh(part, chord, angle)
    }

    /// [`mesh`](Self::mesh) where it is a closed surface, as
    /// [`Mesh::single_precision`](crate::Mesh::single_precision) gives it, so that it is closed in
    /// an STL or GLB file too.
    ///
    /// # Errors
    ///
    /// Those of [`mesh`](Self::mesh), and [`Failed`](crate::ErrorKind::Failed) where the mesh is
    /// not a closed surface: counting its issues by kind and naming their faces and edges, as
    /// [`Part::closed_mesh`] does, or, where only its free edges leave it open, naming the sheet
    /// by its id in `part`.
    pub fn closed_mesh(&self, part: &Part, chord: f64, angle: f64) -> Result<crate::Mesh> {
        let key = self.0.key_at(part, "closed_mesh")?;
        let mesh = part.owners_mesh([Owner::Sheet(key)], chord, angle)?;
        part.closed(mesh, || Ok(vec![Self::new(part.part(), key)?]))
    }

    /// Replaces this sheet in its part with a solid, and returns the solid.
    ///
    /// Its free edges are first sewn within `tolerance`, as [`Part::sew`] sews them;
    /// [`into_solid`](golf_ops::into_solid) makes the solid. `tolerance` is a
    /// [`Tolerance`](golf_spaces::Tolerance) or a number of millimetres;
    /// [`Tolerance::Default`](golf_spaces::Tolerance::Default) lets golf pick it from its base
    /// tolerance and the part's size.
    ///
    /// # Errors
    ///
    /// - [`Opened`](crate::ErrorKind::Opened) where the sheet does not close. The error's part is
    ///   the part as it was, with this sheet; `part` does not change.
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the tolerance is not positive
    ///   and finite, or an edge would have more than two faces.
    pub fn into_solid(
        &self,
        part: &mut Part,
        tolerance: impl golf_spaces::IntoTolerance,
    ) -> Result<crate::SolidEdit> {
        let key = self.0.key_at(part, "into_solid")?;
        let tolerance = tolerance
            .into_tolerance()
            .map_err(|e| crate::ModelError::invalid("into_solid", e.to_string()))?;
        let mut body = None;
        let changes = part.edit_tracked("into_solid", &[self.debug_record_key()], |op| {
            body = Some(golf_ops::apply_into_solid(op, key, tolerance)?);
            Ok(())
        })?;
        let body = body.ok_or_else(|| failed("into_solid", "no solid was made"))?;
        let body = crate::ModellingBody::new(part.part(), body)?;
        Ok(crate::SolidEdit { changes, body })
    }

    /// Trims this sheet along the placed sketch's curves, where they land first on its faces,
    /// projected along the normal of the sketch's plane either way. Returns the one sheet kept:
    /// this one, revised.
    ///
    /// The sheet keeps the side joined, other than across the curves, to the face nearest `keep`,
    /// as [`trim_sheet`](golf_ops::trim_sheet) with
    /// [`TrimKeep::Containing`](golf_ops::TrimKeep::Containing) keeps it.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where the projection lands on no
    /// face, or leaves the sheet in one piece.
    pub fn trim(
        &self,
        part: &mut Part,
        sketch: &crate::Sketch,
        keep: golf_spaces::Point3,
    ) -> Result<crate::SheetsEdit> {
        let operation = "trim";
        let faces = self
            .faces_for(part, operation)?
            .iter()
            .copied()
            .collect::<Vec<_>>();
        let sheet = self.0.key_at(part, operation)?;
        let (keys, _) = part.face_keys(operation, &faces)?;
        let projection = part.projection_of(operation, sketch)?;
        let curves = sketch.free_curves()?;
        let mut sheets = Vec::new();
        let changes = part.edit_tracked(operation, &[self.debug_record_key()], |op| {
            let cuts = crate::part::projected_cuts(op.part()?, &keys, &curves, projection)?;
            sheets =
                golf_ops::apply_trim_sheet(op, sheet, &cuts, golf_ops::TrimKeep::Containing(keep))?;
            Ok(())
        })?;
        let sheets = sheets
            .into_iter()
            .map(|key| ModellingSheet::new(part.part(), key))
            .collect::<Result<_>>()?;
        Ok(crate::SheetsEdit { changes, sheets })
    }

    /// A new part holding copies of `faces`, all of `part`, as sheets, with the automatic product.
    /// `part` does not change.
    ///
    /// Each sheet is one set of one owner's faces that join through edges or vertices, with that
    /// owner's placement and colour. The copies keep their ids and the part's name. A sheet of
    /// `part` resolves in the new part to the sheets made of its faces; a body, of another kind,
    /// resolves to nothing.
    ///
    /// # Errors
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `faces` is empty.
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) or [`NotFound`](crate::ErrorKind::NotFound)
    ///   where a face is not of `part`.
    pub fn from_faces(part: &Part, faces: &[ModellingFace]) -> Result<Part> {
        let operation = "from_faces";
        if faces.is_empty() {
            return Err(ModelError::invalid(operation, "no faces given"));
        }
        let (keys, ids) = part.face_keys(operation, faces)?;
        part.edit_fork(|copy| {
            copy.edit_session(operation, &ids, |op| {
                golf_ops::apply_sheets_from_faces(op, &keys)?;
                // A new part of the faces: its product is every sheet in it.
                let mut batch = op.batch()?;
                batch.set_product(golf_core::part::Product::Automatic)?;
                batch.materialize()?;
                Ok(())
            })
        })
    }
}

impl Part {
    /// A new part holding, as sheets, the fillet of `radius` between face `a` of `first` and face
    /// `b` of `second`: the face a ball makes while it is on `sides` of the faces and touches both
    /// inside their bounds, as [`fillet_between`](golf_ops::fillet_between) makes it. `arc` picks
    /// the arc of a circular section: the ball's shorter arc, or that arc mirrored about the line
    /// between the contacts, or the longer arc of either circle. The faces are not changed.
    #[allow(
        clippy::too_many_arguments,
        reason = "each option of the fillet is its own argument, as in the bindings"
    )]
    /// A new part holding, as sheets, the fillet of `radius` millimetres between face `a` of
    /// `first` and face `b` of `second`. Neither part changes.
    ///
    /// The fillet is the face a ball makes while it is on `sides` of the faces and touches both
    /// inside their bounds, as [`fillet_between`](golf_ops::fillet_between) makes it. Each face is
    /// where its part places it. `arc` picks the arc of a circular section: the ball's shorter arc,
    /// that arc mirrored about the line between the contacts, or the longer arc of either circle.
    ///
    /// # Errors
    ///
    /// Each error names both faces.
    ///
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `radius` is not positive, or
    ///   a [`Flat`](crate::FilletSection::Flat) section has an arc other than
    ///   [`Short`](crate::FilletArc::Short).
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) or [`NotFound`](crate::ErrorKind::NotFound)
    ///   where a face is not of its part.
    pub fn fillet_between(
        first: &Part,
        a: &ModellingFace,
        second: &Part,
        b: &ModellingFace,
        radius: f64,
        sides: [crate::FilletSide; 2],
        section: crate::FilletSection,
        arc: crate::FilletArc,
    ) -> Result<Part> {
        let operation = "fillet_between";
        let (a_key, b_key) = (a.key_at(first, operation)?, b.key_at(second, operation)?);
        let ids = [a.debug_record_key(), b.debug_record_key()];
        let options = golf_ops::FilletBetween {
            radius,
            sides,
            section,
            arc,
        };
        golf_ops::fillet_between(first.part(), a_key, second.part(), b_key, &options)
            .map_err(|error| {
                let mut failure = ModelError::kernel(operation, error, &[]);
                if failure.debug_record_keys.is_empty() {
                    failure.debug_record_keys = ids.to_vec();
                    failure.entities = vec![
                        Some(crate::EntityHandle::Face(*a)),
                        Some(crate::EntityHandle::Face(*b)),
                    ];
                    failure.operand_indices = Box::new([Some(0), Some(1)]);
                }
                failure
            })
            .and_then(|(part, record)| Part::of(part, Some(record)))
    }
}

impl ModellingWireframe {
    /// The box round its edges, or its point.
    pub fn bounding_box(&self, part: &Part) -> Result<BoundingBox> {
        let owner = self.0.checked(part, "bounding_box")?;
        owner_records(part, owner, "bounding_box")?
            .into_iter()
            .filter_map(|shell| wire_or_point_bounds(part.part(), shell))
            .reduce(|a, b| Ok(a?.union(&b?)))
            .unwrap_or_else(|| {
                Err(ModelError::new(
                    crate::ErrorKind::Failed,
                    "bounding_box",
                    "the wireframe is empty",
                ))
            })
    }
}

/// The result an operation would have given where it would have left a body open. Each such
/// body is turned into sheets, in an independent part; the part operated on is unchanged.
#[derive(Debug)]
pub struct Opened {
    /// The whole result, as an independent part.
    pub part: Part,
    /// The sheets that the open bodies were turned into, as sheets of [`part`](Self::part).
    pub sheets: Vec<ModellingSheet>,
}

impl Opened {
    pub(crate) fn of(opened: golf_ops::Opened) -> Result<Self> {
        let failed =
            |e: golf_core::part::OperationError| ModelError::kernel("opened", e.into(), &[]);
        let part = match Arc::try_unwrap(opened.part) {
            Ok(part) => part,
            Err(shared) => shared.detach().map_err(failed)?.0,
        };
        let part = Part::of(part, Some(opened.record))?;
        Ok(Self {
            sheets: opened
                .sheets
                .into_iter()
                .map(|key| ModellingSheet::new(part.part(), key))
                .collect::<Result<_>>()?,
            part,
        })
    }

    /// The part and sheets: taken where nothing else holds `opened`, and otherwise a snapshot of
    /// the part, which its sheet handles still read.
    pub fn take(opened: Arc<Self>) -> (Part, Vec<ModellingSheet>) {
        match Arc::try_unwrap(opened) {
            Ok(opened) => (opened.part, opened.sheets),
            Err(shared) => (shared.part.snapshot(), shared.sheets.clone()),
        }
    }
}

impl PartialEq for Opened {
    fn eq(&self, other: &Self) -> bool {
        self.part.part().key() == other.part.part().key() && self.sheets == other.sheets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorKind;

    /// A box turned into a sheet, as the `Opened` error of an operation on its body.
    fn opened_box() -> (golf_ops::OpError, EntityId, Vec<SheetKey>, PartKey) {
        let mut result = golf_ops::cuboid(1., 1., 1.).expect("a box").0;
        let body = result.bodies().next().expect("the box's body").0;
        let (sheets, record) = golf_ops::into_sheet(&mut result, body).expect("a box as a sheet");
        let key = result.key();
        let opened = golf_ops::OpError::Opened(Box::new(golf_ops::Opened {
            part: Arc::new(result),
            record,
            sheets: sheets.clone(),
        }));
        (
            opened,
            golf_core::part::Entity::Body(body).into(),
            sheets,
            key,
        )
    }

    #[test]
    fn an_opened_error_holds_the_result_and_its_sheets() {
        let (opened, input, sheets, _) = opened_box();
        let error = ModelError::kernel("remove_faces", opened, &[input]);
        assert_eq!(
            (error.kind, error.operation, error.debug_record_keys.clone()),
            (ErrorKind::Opened, "remove_faces", vec![input])
        );
        let opened = error.opened.expect("the result it would have given");
        let ids = opened
            .sheets
            .iter()
            .map(ModellingSheet::debug_record_key)
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            sheets.into_iter().map(EntityId::from).collect::<Vec<_>>()
        );
        let part = &opened.part;
        assert_eq!((part.num_solids(), part.num_sheets()), (0, 1));
        assert_eq!(opened.sheets[0].faces(part).map(|f| f.len()), Ok(6));
        let made = part
            .debug_record()
            .expect("the operation's record")
            .made_keys;
        assert!(made.contains(&ids[0]), "{made:?}");
    }

    #[test]
    fn an_opened_error_under_a_context_is_still_opened() {
        let (opened, input, sheets, key) = opened_box();
        let wrapped = golf_ops::OpError::Context {
            part: key,
            source: Box::new(opened),
        };
        let error = ModelError::kernel("remove_faces", wrapped, &[input]);
        assert_eq!(
            (error.kind, error.debug_record_keys.clone()),
            (ErrorKind::Opened, vec![input])
        );
        let opened = error.opened.expect("the result under the context");
        assert_eq!(opened.part.part().key(), key);
        assert_eq!(
            opened
                .sheets
                .iter()
                .map(ModellingSheet::debug_record_key)
                .collect::<Vec<_>>(),
            sheets.into_iter().map(EntityId::from).collect::<Vec<_>>()
        );
    }
}
