/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part scaled about the origin.

use std::collections::BTreeSet;

use golf_core::part::Entity;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::Product;

use crate::OpError;
use crate::boolean::Placing;
use crate::boolean::copy_into;
use crate::check::Empty;

/// A new part, `target` scaled by `by` about the origin: every point, length, parameter and
/// tolerance `by` times its own, each entity with its source. Its profiles are scaled too, with
/// new identities. Where `target` chose its product, the new part chooses what its members became;
/// otherwise its product is automatic.
///
/// # Errors
///
/// [`OpError::Invalid`] when `by` is not positive and finite. [`OpError::Unsupported`] when a
/// surface or curve cannot be scaled with its parameters. [`OpError::Operation`] when `target` is
/// not a committed part. [`OpError::Tracking`] when `target` chose a product owner an edit could
/// not follow. [`OpError::InvalidResult`], [`OpError::InsideOut`],
/// [`OpError::CrossingLoops`] or [`OpError::NotPositive`] when the result is not valid; the first
/// three come in [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open.
/// Other errors when a record cannot be copied.
pub fn scaled(target: &Part, by: f64) -> Result<(Part, OperationRecord), OpError> {
    if !(by.is_finite() && by > 0.) {
        return Err(OpError::Invalid("a scale needs a positive factor"));
    }
    target.check_committed_source()?;
    let chosen = match target.product() {
        Product::Automatic => None,
        Product::Explicit(_) => Some(
            target
                .product_owners()?
                .into_iter()
                .map(Entity::from)
                .collect::<BTreeSet<_>>(),
        ),
    };
    let mut operation = Operation::new(Part::new()?)?;
    operation.step(|operation| {
        let mut batch = operation.batch()?;
        batch.set_colour(target.colour())?;
        if let Some(name) = target.name() {
            batch.set_name(name.to_owned())?;
        }
        let mut origins = Vec::new();
        copy_into(
            &mut batch,
            target,
            Placing::Scaled(by),
            target.colour(),
            &mut origins,
            None,
        )?;
        let members = chosen.as_ref().map(|chosen| {
            origins
                .iter()
                .filter(|(_, source)| chosen.contains(&source.identity().key))
                .map(|&(entity, _)| entity)
                .collect::<Vec<_>>()
        });
        for (entity, source) in origins {
            batch.add_source(entity, source)?;
        }
        for (_, profile) in target.profiles() {
            batch.add_profile(profile.scaled(by).map_err(OpError::from)?)?;
        }
        let made = batch.materialize()?;
        if let Some(members) = members {
            let owners = members
                .into_iter()
                .map(|entity| {
                    made.resolve(entity)?
                        .owner()
                        .ok_or(OpError::Invalid("a product member must be an owner"))
                })
                .collect::<Result<_, OpError>>()?;
            operation.choose_product(owners)?;
        }
        crate::check::validate(operation, Empty::Allowed)
    })?;
    Ok(operation.commit_report()?)
}
