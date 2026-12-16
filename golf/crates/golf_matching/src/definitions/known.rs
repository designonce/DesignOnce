/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use super::DefinitionError;
use super::KnownDefinitions;
use super::Side;
use crate::ComparisonDefinitions;

/// Which relationship claims each definition, to find conflicts at one scope.
#[derive(Default)]
struct Claims(BTreeMap<(Side, usize), &'static str>);

impl Claims {
    fn claim(
        &mut self,
        side: Side,
        index: usize,
        what: &'static str,
    ) -> Result<(), DefinitionError> {
        match self.0.insert((side, index), what) {
            None => Ok(()),
            Some(earlier) => Err(DefinitionError::Conflict {
                side,
                index,
                reason: earlier,
            }),
        }
    }
}

pub(super) fn validate(
    before: &ComparisonDefinitions,
    after: &ComparisonDefinitions,
    known: &KnownDefinitions,
) -> Result<(), DefinitionError> {
    let counts = [before.definitions().len(), after.definitions().len()];
    let check = |side: Side, index: usize| {
        let count = counts[side as usize];
        if index < count {
            Ok(())
        } else {
            Err(DefinitionError::UnknownDefinition { side, index })
        }
    };
    let mut claims = Claims::default();
    for pair in &known.pairs {
        check(Side::Before, pair.before)?;
        check(Side::After, pair.after)?;
        claims.claim(Side::Before, pair.before, "a part pair")?;
        claims.claim(Side::After, pair.after, "a part pair")?;
    }
    for (groups, single, what) in [
        (&known.splits, Side::Before, "a split"),
        (&known.merges, Side::After, "a merge"),
    ] {
        for group in groups {
            let (one, many) = match single {
                Side::Before => (&group.before, &group.after),
                Side::After => (&group.after, &group.before),
            };
            if one.len() != 1 || many.len() < 2 {
                return Err(DefinitionError::GroupShape);
            }
            for &index in &group.before {
                check(Side::Before, index)?;
                claims.claim(Side::Before, index, what)?;
            }
            for &index in &group.after {
                check(Side::After, index)?;
                claims.claim(Side::After, index, what)?;
            }
        }
    }
    for &index in &known.removed {
        check(Side::Before, index)?;
        claims.claim(Side::Before, index, "a removal")?;
    }
    for &index in &known.added {
        check(Side::After, index)?;
        claims.claim(Side::After, index, "an addition")?;
    }
    for pair in &known.placement_fits {
        check(Side::Before, pair.before)?;
        check(Side::After, pair.after)?;
    }
    for (b, a, fits) in &known.prefitted {
        check(Side::Before, *b)?;
        check(Side::After, *a)?;
        if fits.fits.is_empty() {
            return Err(DefinitionError::NoFit(Vec::new()));
        }
    }
    Ok(())
}
