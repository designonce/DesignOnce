/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The bodies, sheets and wireframes that make up a part: what placing, exporting and checking the
//! whole part use.

use std::collections::BTreeSet;

use golf_core::part::Owner;
use golf_core::part::Product;

use crate::ErrorKind;
use crate::ModelError;
use crate::ModellingBody;
use crate::ModellingSheet;
use crate::ModellingWireframe;
use crate::Part;
use crate::Result;

impl Part {
    /// Makes the part's product these owners and what edits make of them. The others stay in the
    /// part for modelling. Owners a later edit makes are not part of the product unless chosen.
    /// Lists that are all empty make the product empty.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) naming each handle an edit removed,
    /// [`WrongPart`](ErrorKind::WrongPart) for a handle of another part, and
    /// [`Failed`](ErrorKind::Failed) where this part is a read-only snapshot. The part is unchanged
    /// then.
    pub fn set_product(
        &mut self,
        bodies: &[ModellingBody],
        sheets: &[ModellingSheet],
        wireframes: &[ModellingWireframe],
    ) -> Result<()> {
        const OPERATION: &str = "set_product";
        let (owners, ids) = crate::part::expanded(
            OPERATION,
            bodies
                .iter()
                .map(|b| {
                    (
                        (*b).into(),
                        b.keys_at(self, OPERATION)
                            .map(|keys| keys.into_iter().map(Owner::Body).collect()),
                    )
                })
                .chain(sheets.iter().map(|s| {
                    (
                        (*s).into(),
                        s.keys_at(self, OPERATION)
                            .map(|keys| keys.into_iter().map(Owner::Sheet).collect()),
                    )
                }))
                .chain(wireframes.iter().map(|w| {
                    (
                        (*w).into(),
                        w.keys_at(self, OPERATION)
                            .map(|keys| keys.into_iter().map(Owner::Wireframe).collect()),
                    )
                })),
        )?;
        let members = owners
            .into_iter()
            .map(|owner| self.part().product_member(owner))
            .collect::<std::result::Result<_, _>>()
            .map_err(|error| ModelError::new(ErrorKind::Failed, OPERATION, error.to_string()))?;
        self.edit_metadata(OPERATION, &ids, |batch| {
            batch.set_product(Product::Explicit(members))
        })
    }

    /// Makes the part's product automatic again: all its bodies where it has any, otherwise all
    /// its sheets, otherwise all its wireframes.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where this part is a read-only snapshot.
    pub fn set_automatic_product(&mut self) -> Result<()> {
        self.edit_metadata("set_automatic_product", &[], |batch| {
            batch.set_product(Product::Automatic)
        })
    }

    /// A read-only copy of the part that holds only what `bodies` became in it, as
    /// [`resolve`](ModellingBody::resolve) gives them, with the automatic product and no sketches
    /// or chains: what a placement of those bodies places. Entities and the marks of kept faces
    /// keep their ids; no bodies give an empty copy.
    ///
    /// # Errors
    ///
    /// [`WrongPart`](ErrorKind::WrongPart) where a body is not of the part's history, and
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what one became.
    pub fn with_only_bodies(&self, bodies: &[ModellingBody]) -> Result<Part> {
        const OP: &str = "with_only_bodies";
        let mut keys = BTreeSet::new();
        for body in bodies {
            keys.extend(body.resolve(self)?.iter().map(ModellingBody::key));
        }
        let shells = keys
            .into_iter()
            .map(|key| self.part().owner_shells(Owner::Body(key)))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| crate::topology::failed(OP, error))?
            .concat();
        Ok(self.extracted(&shells, OP)?.snapshot())
    }

    /// Whether the part's product is automatic, rather than chosen with
    /// [`set_product`](Self::set_product).
    pub fn product_is_automatic(&self) -> bool {
        matches!(self.part().product(), Product::Automatic)
    }

    /// The owners that make up the part now, bodies first, each in key order.
    ///
    /// # Errors
    ///
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what a chosen owner became.
    pub(crate) fn product_owners(&self, operation: &'static str) -> Result<Vec<Owner>> {
        product_owners(self.part(), operation)
    }

    /// The bodies of the part's product.
    ///
    /// # Errors
    ///
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what a chosen owner became.
    pub fn product_bodies(&self) -> Result<Vec<ModellingBody>> {
        self.product_owners("product_bodies")?
            .into_iter()
            .filter_map(Owner::body)
            .map(|key| ModellingBody::new(self.part(), key))
            .collect()
    }

    /// The sheets of the part's product.
    ///
    /// # Errors
    ///
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what a chosen owner became.
    pub fn product_sheets(&self) -> Result<Vec<ModellingSheet>> {
        self.product_owners("product_sheets")?
            .into_iter()
            .filter_map(|owner| match owner {
                Owner::Sheet(key) => Some(key),
                _ => None,
            })
            .map(|key| ModellingSheet::new(self.part(), key))
            .collect()
    }

    /// The wireframes of the part's product.
    ///
    /// # Errors
    ///
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what a chosen owner became.
    pub fn product_wireframes(&self) -> Result<Vec<ModellingWireframe>> {
        self.product_owners("product_wireframes")?
            .into_iter()
            .filter_map(|owner| match owner {
                Owner::Wireframe(key) => Some(key),
                _ => None,
            })
            .map(|key| ModellingWireframe::new(self.part(), key))
            .collect()
    }
}

/// The owners that make up `part` now, bodies first, each in key order.
///
/// # Errors
///
/// [`Untracked`](ErrorKind::Untracked) where an edit could not say what a chosen owner became.
pub(crate) fn product_owners(
    part: &golf_core::part::Part,
    operation: &'static str,
) -> Result<Vec<Owner>> {
    part.product_owners().map_err(|error| {
        let kind = match error {
            golf_core::part::TrackingError::Unresolved { .. } => ErrorKind::Untracked,
            _ => ErrorKind::Failed,
        };
        ModelError::new(kind, operation, format!("the part's product: {error}"))
    })
}

/// The bodies of `part` that a placement's chosen bodies became, each once in key order: a body
/// itself, its pieces after a split, or none after it was removed.
///
/// # Errors
///
/// [`WrongPart`](ErrorKind::WrongPart) where a body is not of `part`'s history, and
/// [`Untracked`](ErrorKind::Untracked) where an edit could not say what one became.
pub(crate) fn chosen_bodies(
    part: &golf_core::part::Part,
    bodies: &[golf_transfer::ChosenBody],
    operation: &'static str,
) -> Result<Vec<golf_core::part::BodyKey>> {
    let mut keys = std::collections::BTreeSet::new();
    for &body in bodies {
        keys.extend(chosen_body(part, body, operation)?);
    }
    Ok(keys.into_iter().collect())
}

fn chosen_body(
    part: &golf_core::part::Part,
    body: golf_transfer::ChosenBody,
    operation: &'static str,
) -> Result<Vec<golf_core::part::BodyKey>> {
    let origin = golf_core::part::TrackedId {
        issuer: body.origin.0,
        id: golf_core::part::StableId::new(body.origin_tracked),
    };
    let body = crate::ModellingBody::from_chosen(body)?;
    if part.key() == body.read_at() {
        return Ok(vec![body.key()]);
    }
    crate::topology::resolve_saved(part, body.read_at(), body.stable_id(), Some(origin))
        .map_err(|error| crate::topology::tracking_error(operation, body.debug_record_key(), error))
}
