/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use crate::NameOrigin;

pub const SCORE_VERSION: u32 = 1;
/// Maximum contribution of each available signal, without per-candidate renormalization.
const WEIGHTS: [f64; 6] = [0.15, 0.15, 0.05, 0.05, 0.25, 0.25];
pub(crate) const CONTEXT_WEIGHTS: [f64; 3] = [WEIGHTS[1], WEIGHTS[2], WEIGHTS[3]];
/// The fraction of name weight contributed by version-stripped matching names.
const FUZZY_SHARE: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameMatch {
    Different,
    Fuzzy,
    Exact,
    Unavailable,
}

impl NameMatch {
    pub fn of(a: &str, a_origin: NameOrigin, b: &str, b_origin: NameOrigin) -> Self {
        if a_origin == NameOrigin::Generated
            || b_origin == NameOrigin::Generated
            || a.is_empty()
            || b.is_empty()
        {
            return Self::Unavailable;
        }
        if a == b {
            return Self::Exact;
        }
        let a = Self::tokens(a);
        if !a.is_empty() && a == Self::tokens(b) {
            Self::Fuzzy
        } else {
            Self::Different
        }
    }

    pub fn tokens(name: &str) -> Vec<String> {
        name.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .map(|token| {
                let before_digits = token.trim_end_matches(|c: char| c.is_ascii_digit());
                if before_digits.len() == token.len() {
                    return token;
                }
                before_digits
                    .strip_suffix("rev")
                    .or_else(|| before_digits.strip_suffix('v'))
                    .map(|stem| stem.trim_end_matches(|c: char| c.is_ascii_digit()))
                    .unwrap_or(token)
            })
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn evidence(self) -> Evidence {
        match self {
            Self::Different => Evidence::Available(0.),
            Self::Fuzzy => Evidence::Available(FUZZY_SHARE),
            Self::Exact => Evidence::Available(1.),
            Self::Unavailable => Evidence::Unavailable(MissingEvidence::Name),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    Name,
    Placement,
    AncestorNames,
    AncestorTransforms,
    Faces,
    WholeEdges,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingEvidence {
    Name,
    Context,
    GeometryUnavailable,
    GeometryIncomplete,
    EmptyCategory,
    NotCompared,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum Evidence {
    Available(f64),
    Unavailable(MissingEvidence),
}

impl Evidence {
    pub fn fraction(matched: usize, total: usize) -> Self {
        if total == 0 {
            Self::Unavailable(MissingEvidence::EmptyCategory)
        } else {
            Self::Available(matched as f64 / total as f64)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Component {
    pub signal: Signal,
    pub weight: f64,
    pub evidence: Evidence,
    pub contribution: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Score {
    components: [Component; 6],
    total: f64,
    supported_weight: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("signal {0:?} must be finite and between zero and one")]
pub struct ScoreError(pub Signal);

impl Score {
    pub fn new(evidence: [Evidence; 6]) -> Result<Self, ScoreError> {
        let signals = [
            Signal::Name,
            Signal::Placement,
            Signal::AncestorNames,
            Signal::AncestorTransforms,
            Signal::Faces,
            Signal::WholeEdges,
        ];
        for (&signal, value) in signals.iter().zip(&evidence) {
            if let Evidence::Available(value) = value
                && (!value.is_finite() || !(0. ..=1.).contains(value))
            {
                return Err(ScoreError(signal));
            }
        }
        let components = std::array::from_fn(|i| Component {
            signal: signals[i],
            weight: WEIGHTS[i],
            evidence: evidence[i],
            contribution: match evidence[i] {
                Evidence::Available(value) => value * WEIGHTS[i],
                _ => 0.,
            },
        });
        let total = components.iter().map(|c| c.contribution).sum();
        let supported_weight = components
            .iter()
            .filter(|c| matches!(c.evidence, Evidence::Available(_)))
            .map(|c| c.weight)
            .sum();
        Ok(Self {
            components,
            total,
            supported_weight,
        })
    }

    pub fn components(&self) -> &[Component; 6] {
        &self.components
    }
    pub fn total(&self) -> f64 {
        self.total
    }
    pub fn supported_weight(&self) -> f64 {
        self.supported_weight
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_identity_digits_but_strip_version_markers() {
        let explicit = NameOrigin::Explicit;
        for (a, b, expected) in [
            ("Frontplate_02V1", "Frontplate V3", NameMatch::Fuzzy),
            ("plate2", "plate3", NameMatch::Different),
            ("v3", "rev2", NameMatch::Different),
            ("body", "body", NameMatch::Exact),
            ("", "", NameMatch::Unavailable),
        ] {
            assert_eq!(NameMatch::of(a, explicit, b, explicit), expected);
        }
        assert_eq!(
            NameMatch::of("body", NameOrigin::Generated, "body", explicit),
            NameMatch::Unavailable
        );
    }

    #[test]
    fn missing_evidence_does_not_increase_supported_scores() {
        let missing = Evidence::Unavailable(MissingEvidence::GeometryUnavailable);
        let score = Score::new([
            Evidence::Available(1.),
            missing,
            missing,
            missing,
            missing,
            missing,
        ])
        .expect("valid signal");
        assert_eq!(score.total(), WEIGHTS[0]);
        assert_eq!(score.supported_weight(), WEIGHTS[0]);
        assert_eq!(score.components()[4].evidence, missing);
        let full = Score::new([Evidence::Available(1.); 6]).expect("all available");
        assert_eq!(full.total(), WEIGHTS.iter().sum::<f64>());
        assert_eq!(
            Evidence::fraction(0, 0),
            Evidence::Unavailable(MissingEvidence::EmptyCategory)
        );
        assert_eq!(Evidence::fraction(0, 4), Evidence::Available(0.));
        assert!(matches!(
            Score::new([Evidence::Available(f64::NAN); 6]),
            Err(ScoreError(Signal::Name))
        ));
    }
}
