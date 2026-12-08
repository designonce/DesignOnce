/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reading the primitive values of the node data, in text and in neutral
//! binary.

use crate::schema::FieldType;
use crate::value::NULL_INT;
use crate::value::NULL_REAL;

/// Why a value could not be read, at a byte offset in the data being read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fail {
    pub offset: usize,
    pub message: String,
}

pub(crate) type Read<T> = Result<T, Fail>;

/// The primitive reads both encodings provide, each named for the reference's term.
pub(crate) trait Input {
    fn offset(&self) -> usize;
    fn remaining(&self) -> usize;
    /// The fewest bytes one value of this type takes.
    fn min_size(&self, ty: FieldType) -> usize;

    fn byte(&mut self) -> Read<u8>;
    fn char(&mut self) -> Read<u8>;
    fn logical(&mut self) -> Read<bool>;
    fn short(&mut self) -> Read<i16>;
    fn unicode(&mut self) -> Read<u16>;
    fn int(&mut self) -> Read<i32>;
    fn real(&mut self) -> Read<f64>;
    fn pointer(&mut self) -> Read<u32>;
    fn vector(&mut self) -> Read<[f64; 3]>;
    fn interval(&mut self) -> Read<[f64; 2]>;
    fn bbox(&mut self) -> Read<[f64; 6]>;

    /// A node type at the start of a node.
    fn node_type(&mut self) -> Read<u16>;
    /// The length of a variable-length node.
    fn var_length(&mut self) -> Read<u32>;
    /// A positive integer in an embedded schema, written as a pointer index is.
    fn positive(&mut self) -> Read<u32> {
        self.pointer()
    }
    /// A string as a length byte and that many characters.
    fn short_string(&mut self) -> Read<Vec<u8>> {
        let length = self.byte()?;
        self.chars(length.into())
    }
    fn chars(&mut self, count: usize) -> Read<Vec<u8>> {
        let mut out = Vec::with_capacity(count.min(self.remaining()));
        for _ in 0..count {
            out.push(self.char()?);
        }
        Ok(out)
    }

    /// The lengths and user field size in the flag sequence.
    fn version_length(&mut self) -> Read<usize>;
    fn schema_length(&mut self) -> Read<usize>;
    fn node_type_count(&mut self) -> Read<u16>;
    fn user_field_size(&mut self) -> Read<u32>;

    /// Sets whether a backslash in text starts an escape; binary has none.
    fn set_escapes(&mut self, _escapes: bool) {}

    /// Escapes found that were not part of the format, as offsets.
    fn take_unknown_escapes(&mut self) -> Vec<usize> {
        Vec::new()
    }
}

/// Text node data, with line breaks and the trailing spaces of each line removed.
pub(crate) struct Text {
    data: Vec<u8>,
    at: usize,
    /// Whether `\` starts an escape: files written by Parasolid 12.1 and later.
    escapes: bool,
    /// Spaces still to give from a `\9`.
    pending_spaces: u8,
    unknown_escapes: Vec<usize>,
}

impl Text {
    pub fn new(raw: &[u8]) -> Self {
        let mut data = Vec::with_capacity(raw.len());
        for line in raw.split(|&byte| byte == b'\n') {
            let line: Vec<u8> = line.iter().copied().filter(|&byte| byte != b'\r').collect();
            let end = line
                .iter()
                .rposition(|&byte| byte != b' ')
                .map_or(0, |last| last + 1);
            data.extend_from_slice(line.get(..end).unwrap_or_default());
        }
        Self {
            data,
            at: 0,
            escapes: false,
            pending_spaces: 0,
            unknown_escapes: Vec::new(),
        }
    }

    fn fail<T>(&self, message: impl Into<String>) -> Read<T> {
        Err(Fail {
            offset: self.at,
            message: message.into(),
        })
    }

    fn skip_spaces(&mut self) {
        while self.data.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }

    /// A number's text, or `None` for `?`, after any spaces; the one space after a number is read
    /// with it.
    fn token(&mut self) -> Read<Option<&[u8]>> {
        // Spaces left from a `\9` that ran past the end of its string belong to no field.
        self.pending_spaces = 0;
        self.skip_spaces();
        if self.data.get(self.at) == Some(&b'?') {
            self.at += 1;
            return Ok(None);
        }
        let start = self.at;
        let rest = self.data.get(start..).unwrap_or_default();
        let length = rest
            .iter()
            .position(|&byte| byte == b' ')
            .unwrap_or(rest.len());
        if length == 0 {
            return self.fail("expected a number, found the end of the data");
        }
        self.at = start + length;
        if self.data.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        Ok(self.data.get(start..start + length))
    }

    fn integer(&mut self, what: &str) -> Read<Option<i64>> {
        let offset = self.at;
        let Some(token) = self.token()? else {
            return Ok(None);
        };
        std::str::from_utf8(token)
            .ok()
            .and_then(|text| text.parse::<i64>().ok())
            .map(Some)
            .ok_or_else(|| Fail {
                offset,
                message: format!(
                    "expected {what}, found {:?}",
                    String::from_utf8_lossy(token)
                ),
            })
    }

    fn ranged<T: TryFrom<i64>>(&mut self, what: &str, null: Option<T>) -> Read<T> {
        let offset = self.at;
        match self.integer(what)? {
            None => null.ok_or_else(|| Fail {
                offset,
                message: format!("expected {what}, found ?"),
            }),
            Some(value) => T::try_from(value).map_err(|_| Fail {
                offset,
                message: format!("{value} is out of range for {what}"),
            }),
        }
    }
}

impl Text {
    /// A vector, interval or box: its reals, or one `?` when it is unset.
    fn reals<const N: usize>(&mut self) -> Read<[f64; N]> {
        self.skip_spaces();
        if self.data.get(self.at) == Some(&b'?') {
            self.at += 1;
            return Ok([NULL_REAL; N]);
        }
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.real()?;
        }
        Ok(values)
    }
}

const NULL_SHORT: i16 = NULL_INT as i16;

impl Input for Text {
    fn offset(&self) -> usize {
        self.at
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.at)
    }

    fn min_size(&self, _ty: FieldType) -> usize {
        1
    }

    fn byte(&mut self) -> Read<u8> {
        self.ranged("a byte", None)
    }

    fn char(&mut self) -> Read<u8> {
        if self.pending_spaces > 0 {
            self.pending_spaces -= 1;
            return Ok(b' ');
        }
        let Some(&byte) = self.data.get(self.at) else {
            return self.fail("expected a character, found the end of the data");
        };
        self.at += 1;
        if byte != b'\\' || !self.escapes {
            return Ok(byte);
        }
        let Some(&next) = self.data.get(self.at) else {
            return Ok(byte);
        };
        let decoded = match next {
            b'0' => 0,
            b'n' => b'\n',
            b'r' => b'\r',
            b'\\' => b'\\',
            b'9' => {
                self.pending_spaces = 8;
                b' '
            }
            _ => {
                self.unknown_escapes.push(self.at - 1);
                return Ok(byte);
            }
        };
        self.at += 1;
        Ok(decoded)
    }

    fn logical(&mut self) -> Read<bool> {
        match self.data.get(self.at) {
            Some(b'T') => {
                self.at += 1;
                Ok(true)
            }
            Some(b'F') => {
                self.at += 1;
                Ok(false)
            }
            Some(&other) => self.fail(format!(
                "expected a logical T or F, found {:?}",
                char::from(other)
            )),
            None => self.fail("expected a logical, found the end of the data"),
        }
    }

    fn short(&mut self) -> Read<i16> {
        self.ranged("a short integer", Some(NULL_SHORT))
    }

    fn unicode(&mut self) -> Read<u16> {
        let offset = self.at;
        let value: i32 = self.ranged("a Unicode character", None)?;
        // A short integer: characters past U+7FFF may be written as negative numbers.
        u16::try_from(value)
            .ok()
            .or_else(|| i16::try_from(value).ok().map(|short| short as u16))
            .ok_or_else(|| Fail {
                offset,
                message: format!("{value} is out of range for a Unicode character"),
            })
    }

    fn int(&mut self) -> Read<i32> {
        self.ranged("an integer", Some(NULL_INT))
    }

    fn real(&mut self) -> Read<f64> {
        let offset = self.at;
        let Some(token) = self.token()? else {
            return Ok(NULL_REAL);
        };
        let valid = token
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'));
        valid
            .then(|| std::str::from_utf8(token).ok())
            .flatten()
            .and_then(|text| text.parse::<f64>().ok())
            .ok_or_else(|| Fail {
                offset,
                message: format!(
                    "expected a real, found {:?}",
                    String::from_utf8_lossy(token)
                ),
            })
    }

    fn pointer(&mut self) -> Read<u32> {
        self.ranged("a node index", None)
    }

    fn vector(&mut self) -> Read<[f64; 3]> {
        self.reals()
    }

    fn interval(&mut self) -> Read<[f64; 2]> {
        self.reals()
    }

    fn bbox(&mut self) -> Read<[f64; 6]> {
        self.reals()
    }

    fn node_type(&mut self) -> Read<u16> {
        self.ranged("a node type", None)
    }

    fn var_length(&mut self) -> Read<u32> {
        self.ranged("a variable length", None)
    }

    fn short_string(&mut self) -> Read<Vec<u8>> {
        let length: usize = self.ranged("a string length", None)?;
        self.chars(length)
    }

    fn version_length(&mut self) -> Read<usize> {
        self.ranged("the modeller version length", None)
    }

    fn schema_length(&mut self) -> Read<usize> {
        self.ranged("the schema name length", None)
    }

    fn node_type_count(&mut self) -> Read<u16> {
        self.ranged("the number of node types", None)
    }

    fn user_field_size(&mut self) -> Read<u32> {
        self.ranged("the user field size", None)
    }

    fn set_escapes(&mut self, escapes: bool) {
        self.escapes = escapes;
    }

    fn take_unknown_escapes(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.unknown_escapes)
    }
}

/// Binary: neutral binary is big-endian; bare binary is in the order of the machine that wrote it.
pub(crate) struct Binary<'a> {
    data: &'a [u8],
    at: usize,
    little_endian: bool,
    /// Whether the modeller version length is 4 bytes, as in bare binary, rather than 2.
    wide_version_length: bool,
}

impl<'a> Binary<'a> {
    pub fn neutral(data: &'a [u8], at: usize) -> Self {
        Self {
            data,
            at,
            little_endian: false,
            wide_version_length: false,
        }
    }

    /// Bare binary from `at`, just after the flag `B`. The byte order is taken from the modeller
    /// version length that follows, which is far below 65536 either way.
    pub fn bare(data: &'a [u8], at: usize) -> Self {
        let length = data
            .get(at..)
            .and_then(|rest| rest.get(..4))
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok());
        let little_endian = length.is_some_and(|bytes| u32::from_le_bytes(bytes) < 0x1_0000);
        Self {
            data,
            at,
            little_endian,
            wide_version_length: true,
        }
    }

    fn take<const N: usize>(&mut self, what: &str) -> Read<[u8; N]> {
        let bytes = self
            .at
            .checked_add(N)
            .and_then(|end| self.data.get(self.at..end))
            .and_then(|bytes| <[u8; N]>::try_from(bytes).ok());
        match bytes {
            Some(bytes) => {
                self.at += N;
                Ok(bytes)
            }
            None => Err(Fail {
                offset: self.at,
                message: format!("expected {what}, found the end of the data"),
            }),
        }
    }

    fn length(&mut self, value: i64, offset: usize, what: &str) -> Read<usize> {
        usize::try_from(value).map_err(|_| Fail {
            offset,
            message: format!("{value} is out of range for {what}"),
        })
    }
}

impl Input for Binary<'_> {
    fn offset(&self) -> usize {
        self.at
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.at)
    }

    fn min_size(&self, ty: FieldType) -> usize {
        ty.min_binary_size()
    }

    fn byte(&mut self) -> Read<u8> {
        Ok(self.take::<1>("a byte")?[0])
    }

    fn char(&mut self) -> Read<u8> {
        Ok(self.take::<1>("a character")?[0])
    }

    fn logical(&mut self) -> Read<bool> {
        let offset = self.at;
        match self.take::<1>("a logical")?[0] {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(Fail {
                offset,
                message: format!("expected a logical 0 or 1, found {other}"),
            }),
        }
    }

    fn short(&mut self) -> Read<i16> {
        let bytes = self.take("a short integer")?;
        Ok(match self.little_endian {
            true => i16::from_le_bytes(bytes),
            false => i16::from_be_bytes(bytes),
        })
    }

    fn unicode(&mut self) -> Read<u16> {
        let bytes = self.take("a Unicode character")?;
        Ok(match self.little_endian {
            true => u16::from_le_bytes(bytes),
            false => u16::from_be_bytes(bytes),
        })
    }

    fn int(&mut self) -> Read<i32> {
        let bytes = self.take("an integer")?;
        Ok(match self.little_endian {
            true => i32::from_le_bytes(bytes),
            false => i32::from_be_bytes(bytes),
        })
    }

    fn real(&mut self) -> Read<f64> {
        let bytes = self.take("a real")?;
        Ok(match self.little_endian {
            true => f64::from_le_bytes(bytes),
            false => f64::from_be_bytes(bytes),
        })
    }

    fn pointer(&mut self) -> Read<u32> {
        let offset = self.at;
        let mut remainder = i64::from(self.short()?);
        let mut quotient = 0;
        if remainder < 0 {
            quotient = i64::from(self.short()?);
            remainder = -remainder;
        }
        let index = quotient * 32767 + remainder - 1;
        u32::try_from(index)
            .ok()
            .filter(|_| quotient >= 0)
            .ok_or_else(|| Fail {
                offset,
                message: format!("{index} is not a node index"),
            })
    }

    fn vector(&mut self) -> Read<[f64; 3]> {
        Ok([self.real()?, self.real()?, self.real()?])
    }

    fn interval(&mut self) -> Read<[f64; 2]> {
        Ok([self.real()?, self.real()?])
    }

    fn bbox(&mut self) -> Read<[f64; 6]> {
        Ok([
            self.real()?,
            self.real()?,
            self.real()?,
            self.real()?,
            self.real()?,
            self.real()?,
        ])
    }

    fn node_type(&mut self) -> Read<u16> {
        let offset = self.at;
        let value = self.short()?;
        u16::try_from(value).map_err(|_| Fail {
            offset,
            message: format!("{value} is not a node type"),
        })
    }

    fn var_length(&mut self) -> Read<u32> {
        let offset = self.at;
        let value = self.int()?;
        u32::try_from(value).map_err(|_| Fail {
            offset,
            message: format!("{value} is not a variable length"),
        })
    }

    fn version_length(&mut self) -> Read<usize> {
        let offset = self.at;
        let value = match self.wide_version_length {
            true => self.int()?,
            false => self.short()?.into(),
        };
        self.length(value.into(), offset, "the modeller version length")
    }

    fn schema_length(&mut self) -> Read<usize> {
        let offset = self.at;
        let value = self.int()?;
        self.length(value.into(), offset, "the schema name length")
    }

    fn node_type_count(&mut self) -> Read<u16> {
        let offset = self.at;
        let value = self.short()?;
        u16::try_from(value).map_err(|_| Fail {
            offset,
            message: format!("{value} is not a number of node types"),
        })
    }

    fn user_field_size(&mut self) -> Read<u32> {
        let offset = self.at;
        let value = self.int()?;
        u32::try_from(value).map_err(|_| Fail {
            offset,
            message: format!("{value} is not a user field size"),
        })
    }
}
