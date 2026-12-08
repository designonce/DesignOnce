/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Changes to an input file: bit flips, byte and integer values, cut and copied ranges, numbers
//! in text replaced with extreme ones, and parts of two files joined.

/// A xorshift64* generator: the same seed gives the same inputs, so a run can be repeated.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // Zero is the one state xorshift never leaves.
        Self(seed ^ 0x9E37_79B9_7F4A_7C15 | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number in `0..n`; 0 when `n` is 0.
    pub fn below(&mut self, n: usize) -> usize {
        match n {
            0 => 0,
            n => (self.next_u64() % n as u64) as usize,
        }
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// Bytes that mean something in STEP or XT text, or are edge values.
const BYTES: [u8; 20] = [
    0, 0xff, 0x7f, 0x80, b'(', b')', b',', b';', b'#', b'\'', b'=', b' ', b'\n', b'0', b'9', b'-',
    b'.', b'E', b'$', b'*',
];

/// Numbers that are zero, negative, or at the edge of a 32-bit, 64-bit or `f64` range.
const NUMBERS: [&str; 30] = [
    "0",
    "-0",
    "1",
    "-1",
    "2",
    "127",
    "128",
    "255",
    "256",
    "32767",
    "65535",
    "65536",
    "2147483647",
    "2147483648",
    "-2147483649",
    "4294967295",
    "4294967296",
    "9223372036854775807",
    "9223372036854775808",
    "-9223372036854775809",
    "18446744073709551616",
    "99999999999999999999999999",
    "1e308",
    "-1e308",
    "1E+400",
    "1e-320",
    "0.",
    ".5",
    "NaN",
    "inf",
];

/// Integers and `f64` bit patterns at the edges of their ranges, for binary files.
const WORDS: [u64; 16] = [
    0,
    1,
    u64::MAX,
    0x7f,
    0x80,
    0xff,
    0x7fff,
    0x8000,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    i64::MAX as u64,
    i64::MIN as u64,
    0x7ff8_0000_0000_0000, // NaN
    0x7ff0_0000_0000_0000, // infinity
];

/// The longest a range that is cut or copied usually is; one change in eight takes any length.
const SHORT_RANGE: usize = 64;

/// Applies one random change to `input`. `other` is another input to take bytes from.
pub fn mutate(input: &mut Vec<u8>, other: &[u8], rng: &mut Rng) {
    let len = input.len();
    match rng.below(9) {
        0 if len > 0 => {
            let at = rng.below(len);
            input[at] ^= 1 << rng.below(8);
        }
        1 if len > 0 => {
            let at = rng.below(len);
            input[at] = *rng.pick(&BYTES);
        }
        2 if len > 0 => {
            let (start, end) = range(len, rng);
            input.drain(start..end);
        }
        3 if len > 0 => {
            let (start, end) = range(len, rng);
            let copy = input[start..end].to_vec();
            let at = rng.below(len + 1);
            input.splice(at..at, copy);
        }
        4 if len > 0 => input.truncate(rng.below(len)),
        5 => replace_number(input, rng),
        6 if !other.is_empty() => {
            let keep = rng.below(len + 1);
            let from = rng.below(other.len());
            input.truncate(keep);
            input.extend_from_slice(&other[from..]);
        }
        7 if len > 0 => {
            let width = *rng.pick(&[1, 2, 4, 8]).min(&len);
            let at = rng.below(len - width + 1);
            let word = *rng.pick(&WORDS);
            let bytes = match rng.below(2) {
                0 => word.to_le_bytes(),
                _ => word.to_be_bytes(),
            };
            input[at..at + width].copy_from_slice(&bytes[..width]);
        }
        _ => {
            let at = rng.below(len + 1);
            let text = rng.pick(&NUMBERS).as_bytes();
            input.splice(at..at, text.iter().copied());
        }
    }
}

/// A range of `0..len`, `len > 0`, usually short.
fn range(len: usize, rng: &mut Rng) -> (usize, usize) {
    let start = rng.below(len);
    let most = match rng.below(8) {
        0 => len - start,
        _ => SHORT_RANGE.min(len - start),
    };
    (start, start + 1 + rng.below(most))
}

/// Replaces the first number at or after a random place (wrapping to the start) with one of
/// [`NUMBERS`]; inserts one where the input has no digit.
fn replace_number(input: &mut Vec<u8>, rng: &mut Rng) {
    let len = input.len();
    let from = rng.below(len);
    let Some(digit) = (from..len)
        .chain(0..from)
        .find(|&i| input[i].is_ascii_digit())
    else {
        let text = rng.pick(&NUMBERS).as_bytes();
        input.splice(from..from, text.iter().copied());
        return;
    };
    let in_number = |byte: u8| byte.is_ascii_digit() || b"+-.eE".contains(&byte);
    let start = (0..digit)
        .rev()
        .take_while(|&i| in_number(input[i]))
        .last()
        .unwrap_or(digit);
    let end = (digit..len).find(|&i| !in_number(input[i])).unwrap_or(len);
    let text = rng.pick(&NUMBERS).as_bytes();
    input.splice(start..end, text.iter().copied());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_changes() {
        let changed = |seed| {
            let mut rng = Rng::new(seed);
            let mut input = b"#1=CARTESIAN_POINT('',(0.,1.5,-2.));".to_vec();
            (0..32).for_each(|_| mutate(&mut input, b"#2=VERTEX_POINT('',#1);", &mut rng));
            input
        };
        assert_eq!(changed(7), changed(7));
        assert_ne!(changed(7), changed(8));
    }

    #[test]
    fn a_number_is_replaced_whole() {
        // Every place in the input leads to the one number, so any choice replaces all of it.
        for seed in 0..64 {
            let mut input = b"(-1.5E+3)".to_vec();
            replace_number(&mut input, &mut Rng::new(seed));
            let text = String::from_utf8(input).expect("text stays text");
            let inner = &text[1..text.len() - 1];
            assert!(NUMBERS.contains(&inner), "{text}");
        }
    }

    #[test]
    fn empty_input_takes_every_change() {
        let mut rng = Rng::new(1);
        (0..1000).for_each(|_| mutate(&mut Vec::new(), b"", &mut rng));
    }
}
