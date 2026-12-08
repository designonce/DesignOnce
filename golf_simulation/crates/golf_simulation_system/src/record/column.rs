/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use serde::de::Error as _;
use serde::ser::Error as _;

use super::Recording;

const BLOCK_SIZE: usize = 1024;
// Differences of two coefficients must also be exact JavaScript integers.
const MAX_COEFFICIENT: i64 = (1 << 52) - 1;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Block<'a> {
    Raw(Cow<'a, [f64]>),
    Constant {
        count: usize,
        value: f64,
    },
    Decimal {
        exponent: i32,
        first: i64,
        deltas: Vec<i64>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Encoded<'a> {
    Raw(Cow<'a, [f64]>),
    Blocks { blocks: Vec<Block<'a>> },
}

struct Column<'a>(&'a [f64]);

impl Serialize for Column<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let blocks = self
            .0
            .chunks(BLOCK_SIZE)
            .map(|values| {
                let raw = Block::Raw(Cow::Borrowed(values));
                let first = values[0];
                let candidate = if values.iter().all(|v| v.to_bits() == first.to_bits()) {
                    Some(Block::Constant {
                        count: values.len(),
                        value: first,
                    })
                } else {
                    decimal_block(values)
                };
                match candidate {
                    Some(block)
                        if serde_json::to_vec(&block)?.len() < serde_json::to_vec(&raw)?.len() =>
                    {
                        Ok(block)
                    }
                    _ => Ok(raw),
                }
            })
            .collect::<Result<Vec<_>, serde_json::Error>>()
            .map_err(S::Error::custom)?;
        let encoded = Encoded::Blocks { blocks };
        let compact_size = serde_json::to_vec(&encoded)
            .map_err(S::Error::custom)?
            .len();
        let raw_size = serde_json::to_vec(self.0).map_err(S::Error::custom)?.len();
        if compact_size < raw_size {
            encoded.serialize(serializer)
        } else {
            self.0.serialize(serializer)
        }
    }
}

fn decimal_block(values: &[f64]) -> Option<Block<'_>> {
    let decimals = values
        .iter()
        .map(|value| {
            let text = value.to_string();
            let (mantissa, power) = match text.split_once('e') {
                Some((m, e)) => (m, e.parse::<i32>().ok()?),
                None => (text.as_str(), 0),
            };
            let fraction = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
            let digits = mantissa.replace('.', "");
            let trimmed = digits.trim_end_matches('0');
            if trimmed.is_empty() || trimmed == "-" {
                return Some((0i64, 0));
            }
            let exponent = power - fraction as i32 + (digits.len() - trimmed.len()) as i32;
            Some((trimmed.parse::<i64>().ok()?, exponent))
        })
        .collect::<Option<Vec<_>>>()?;
    let exponent = decimals
        .iter()
        .filter(|(n, _)| *n != 0)
        .map(|(_, e)| *e)
        .min()?;
    let integers = decimals
        .iter()
        .zip(values)
        .map(|(&(n, e), value)| {
            let integer = if n == 0 {
                0
            } else {
                n.checked_mul(10i64.checked_pow((e - exponent).try_into().ok()?)?)?
            };
            if !(-MAX_COEFFICIENT..=MAX_COEFFICIENT).contains(&integer) {
                return None;
            }
            let restored = format!("{integer}e{exponent}").parse::<f64>().ok()?;
            (restored.to_bits() == value.to_bits()).then_some(integer)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Block::Decimal {
        exponent,
        first: integers[0],
        deltas: integers.windows(2).map(|pair| pair[1] - pair[0]).collect(),
    })
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<f64>, D::Error> {
    let encoded = Encoded::deserialize(deserializer)?;
    let blocks = match encoded {
        Encoded::Raw(values) => return Ok(values.into_owned()),
        Encoded::Blocks { blocks } => blocks,
    };
    let mut values = Vec::new();
    for block in blocks {
        match block {
            Block::Raw(raw) if !raw.is_empty() && raw.len() <= BLOCK_SIZE => {
                values.extend_from_slice(&raw)
            }
            Block::Constant { count, value }
                if (1..=BLOCK_SIZE).contains(&count) && value.is_finite() =>
            {
                values.extend(std::iter::repeat_n(value, count));
            }
            Block::Decimal {
                exponent,
                first,
                deltas,
            } if (-324..=308).contains(&exponent) && deltas.len() < BLOCK_SIZE => {
                let mut integer = first;
                for delta in std::iter::once(0).chain(deltas) {
                    integer = integer
                        .checked_add(delta)
                        .ok_or_else(|| D::Error::custom("decimal coefficient overflow"))?;
                    if !(-MAX_COEFFICIENT..=MAX_COEFFICIENT).contains(&integer)
                        || !(-2 * MAX_COEFFICIENT..=2 * MAX_COEFFICIENT).contains(&delta)
                    {
                        return Err(D::Error::custom(
                            "decimal coefficient is not a safe integer",
                        ));
                    }
                    let value = format!("{integer}e{exponent}")
                        .parse::<f64>()
                        .map_err(D::Error::custom)?;
                    if !value.is_finite() {
                        return Err(D::Error::custom("decimal value is not finite"));
                    }
                    values.push(value);
                }
            }
            _ => return Err(D::Error::custom("invalid recording column block")),
        }
    }
    Ok(values)
}

pub(super) struct CompactRecording<'a>(pub &'a Recording);

impl Serialize for CompactRecording<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let recording = self.0;
        #[derive(Serialize)]
        struct Segment<'a> {
            start: u64,
            min: Column<'a>,
            max: Column<'a>,
            last: Column<'a>,
            min_step: &'a [u64],
            max_step: &'a [u64],
        }
        #[derive(Serialize)]
        struct Series<'a> {
            id: &'a str,
            unit: &'a str,
            segments: Vec<Segment<'a>>,
        }
        #[derive(Serialize)]
        struct FullRate<'a> {
            id: &'a str,
            unit: &'a str,
            values: Column<'a>,
        }
        #[derive(Serialize)]
        struct Wire<'a> {
            interval: f64,
            timestep: f64,
            end_time: f64,
            series: Vec<Series<'a>>,
            full_rate_times: Column<'a>,
            full_rate_windows: &'a [[f64; 2]],
            full_rate: Vec<FullRate<'a>>,
            events: &'a [crate::EventRecord],
            complete: bool,
            digests: &'a crate::Digests,
        }
        Wire {
            interval: recording.interval,
            timestep: recording.timestep,
            end_time: recording.end_time,
            series: recording
                .series
                .iter()
                .map(|s| Series {
                    id: &s.id,
                    unit: &s.unit,
                    segments: s
                        .segments
                        .iter()
                        .map(|s| Segment {
                            start: s.start,
                            min: Column(&s.min),
                            max: Column(&s.max),
                            last: Column(&s.last),
                            min_step: &s.min_step,
                            max_step: &s.max_step,
                        })
                        .collect(),
                })
                .collect(),
            full_rate_times: Column(&recording.full_rate_times),
            full_rate_windows: &recording.full_rate_windows,
            full_rate: recording
                .full_rate
                .iter()
                .map(|s| FullRate {
                    id: &s.id,
                    unit: &s.unit,
                    values: Column(&s.values),
                })
                .collect(),
            events: &recording.events,
            complete: recording.complete,
            digests: &recording.digests,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Decoded(#[serde(deserialize_with = "deserialize")] Vec<f64>);

    #[test]
    fn blocks_preserve_samples_including_steps_spikes_and_signed_zero() {
        let values = (1000..2024)
            .map(|i| f64::from(i) / 1000.)
            .chain(std::iter::repeat_n(-0., BLOCK_SIZE))
            .chain([0., 1., 1e100, -1e100, f64::MIN_POSITIVE, f64::from_bits(1)])
            .collect::<Vec<_>>();
        let text = serde_json::to_string(&Column(&values)).expect("finite samples serialize");
        let wire: serde_json::Value = serde_json::from_str(&text).expect("the column is JSON");
        assert_eq!(wire["blocks"][0]["exponent"], -3);
        assert_eq!(wire["blocks"][0]["first"], 1000);
        assert_eq!(
            wire["blocks"][0]["deltas"],
            serde_json::json!(vec![1; BLOCK_SIZE - 1])
        );
        assert_eq!(wire["blocks"][1]["count"], BLOCK_SIZE);
        let decoded: Decoded = serde_json::from_str(&text).expect("encoded samples decode");
        assert_eq!(
            decoded.0.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn raw_arrays_stay_raw_when_blocks_cost_more() {
        assert_eq!(
            serde_json::to_string(&Column(&[1., 2.])).expect("samples serialize"),
            "[1.0,2.0]"
        );
        let decoded: Decoded =
            serde_json::from_str("[1,2]").expect("version 1 columns still decode");
        assert_eq!(decoded.0, [1., 2.]);
    }

    #[test]
    fn malformed_blocks_fail_before_expansion() {
        for text in [
            r#"{"blocks":[{"count":1025,"value":1}]}"#,
            r#"{"blocks":[{"count":0,"value":1}]}"#,
            r#"{"blocks":[{"exponent":309,"first":1,"deltas":[]}]}"#,
            r#"{"blocks":[{"exponent":308,"first":9,"deltas":[]}]}"#,
            r#"{"blocks":[{"exponent":0,"first":4503599627370495,"deltas":[1]}]}"#,
            r#"{"blocks":[[]]}"#,
        ] {
            assert!(serde_json::from_str::<Decoded>(text).is_err(), "{text}");
        }
    }
}
