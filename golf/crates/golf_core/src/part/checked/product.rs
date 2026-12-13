/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which of a part's bodies, sheets and wireframes are its finished geometry.

use super::*;

/// A body, sheet or wireframe of a part, by its identity in the part's history.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ProductMember {
    /// A solid body.
    Body(StableId<Body>),
    /// A sheet.
    Sheet(StableId<Sheet>),
    /// A wireframe.
    Wireframe(StableId<Wireframe>),
}

/// The owners of a part that make up what the part is: what placing the whole part, exporting it
/// and checking it for overlap use. The others, such as a cutting tool kept for later, stay in the
/// part for modelling.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Product {
    /// All the part's bodies where it has any, otherwise all its sheets, otherwise all its
    /// wireframes, as the part is now.
    #[default]
    Automatic,
    /// The owners these identities lead to now: the pieces of a split member, one merged owner
    /// for members merged together, and none for a removed member. Owners an edit makes are not
    /// members unless chosen.
    Explicit(BTreeSet<ProductMember>),
}

impl Part {
    /// The choice of the owners that make up the part.
    pub fn product(&self) -> &Product {
        &self.metadata.product
    }

    /// The owners that make up the part now, in key order with bodies first.
    ///
    /// # Errors
    ///
    /// [`TrackingError::Unresolved`] where an edit could not say what a chosen owner became.
    pub fn product_owners(&self) -> Result<Vec<Owner>, TrackingError> {
        let members = match &self.metadata.product {
            Product::Automatic => {
                let bodies = self
                    .owners
                    .bodies
                    .keys()
                    .map(Owner::Body)
                    .collect::<Vec<_>>();
                if !bodies.is_empty() {
                    return Ok(bodies);
                }
                let sheets = self
                    .owners
                    .sheets
                    .keys()
                    .map(Owner::Sheet)
                    .collect::<Vec<_>>();
                if !sheets.is_empty() {
                    return Ok(sheets);
                }
                return Ok(self
                    .owners
                    .wireframes
                    .keys()
                    .map(Owner::Wireframe)
                    .collect());
            }
            Product::Explicit(members) => members,
        };
        let issuer = self.key();
        let mut owners = BTreeSet::new();
        for member in members {
            match *member {
                ProductMember::Body(id) => owners.extend(
                    self.resolve(TrackedId { issuer, id })?
                        .into_iter()
                        .map(Owner::Body),
                ),
                ProductMember::Sheet(id) => owners.extend(
                    self.resolve(TrackedId { issuer, id })?
                        .into_iter()
                        .map(Owner::Sheet),
                ),
                ProductMember::Wireframe(id) => owners.extend(
                    self.resolve(TrackedId { issuer, id })?
                        .into_iter()
                        .map(Owner::Wireframe),
                ),
            }
        }
        Ok(owners.into_iter().collect())
    }

    /// The identity of `owner` as a member of a [`Product::Explicit`].
    ///
    /// # Errors
    ///
    /// [`TrackingError::Missing`] where the part has no such owner.
    pub fn product_member(&self, owner: Owner) -> Result<ProductMember, TrackingError> {
        Ok(match owner {
            Owner::Body(key) => ProductMember::Body(self.stable_id(key)?),
            Owner::Sheet(key) => ProductMember::Sheet(self.stable_id(key)?),
            Owner::Wireframe(key) => ProductMember::Wireframe(self.stable_id(key)?),
        })
    }

    /// Whether every member of `product` is an identity this part's history has given out.
    pub(super) fn knows_members(&self, product: &Product) -> bool {
        let Product::Explicit(members) = product else {
            return true;
        };
        let given = |kind, id: u64| self.gave_out(kind, id);
        members.iter().all(|member| match *member {
            ProductMember::Body(id) => given(TrackedKind::Body, id.value()),
            ProductMember::Sheet(id) => given(TrackedKind::Sheet, id.value()),
            ProductMember::Wireframe(id) => given(TrackedKind::Wireframe, id.value()),
        })
    }
}
