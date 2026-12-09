/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;

/// The integer Parasolid uses for an unset value, written `?` in text.
pub const NULL_INT: i32 = -32764;
/// The real Parasolid uses for an unset value, written `?` in text.
pub const NULL_REAL: f64 = -3.14158e13;

/// One field's value. A field with an element count other than 0 holds an [`Array`], even when the
/// count makes it one value long.
///
/// Unset integers and reals keep the values Parasolid uses for them, [`NULL_INT`] and
/// [`NULL_REAL`], so text and binary files read the same. A pointer is the index of the node it
/// points to, 0 for none.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// `u`
    Byte(u8),
    /// `c`
    Char(u8),
    /// `l`
    Logical(bool),
    /// `n`
    Short(i16),
    /// `w`
    Unicode(u16),
    /// `d` and `t`
    Int(i32),
    /// `p`
    Pointer(u32),
    /// `f`
    Real(f64),
    /// `i`
    Interval([f64; 2]),
    /// `v` and `h`
    Vector([f64; 3]),
    /// `b`, as x low, x high, y low, y high, z low, z high.
    Box([f64; 6]),
    /// Any type, for a field whose element count is not 0.
    Array(Array),
}

/// The values of an array or variable-length field, by type as in [`Value`].
#[derive(Clone, Debug, PartialEq)]
pub enum Array {
    /// `u`
    Bytes(Vec<u8>),
    /// `c`: a string, one byte a character
    Chars(Vec<u8>),
    /// `l`
    Logicals(Vec<bool>),
    /// `n`
    Shorts(Vec<i16>),
    /// `w`: a string as UTF-16 code units
    Unicode(Vec<u16>),
    /// `d` and `t`
    Ints(Vec<i32>),
    /// `p`: node indices, 0 for null
    Pointers(Vec<u32>),
    /// `f`
    Reals(Vec<f64>),
    /// `i`
    Intervals(Vec<[f64; 2]>),
    /// `v` and `h`
    Vectors(Vec<[f64; 3]>),
    /// `b`
    Boxes(Vec<[f64; 6]>),
}

impl Array {
    /// The number of values.
    pub fn len(&self) -> usize {
        match self {
            Self::Bytes(values) | Self::Chars(values) => values.len(),
            Self::Logicals(values) => values.len(),
            Self::Shorts(values) => values.len(),
            Self::Unicode(values) => values.len(),
            Self::Ints(values) => values.len(),
            Self::Pointers(values) => values.len(),
            Self::Reals(values) => values.len(),
            Self::Intervals(values) => values.len(),
            Self::Vectors(values) => values.len(),
            Self::Boxes(values) => values.len(),
        }
    }

    /// Whether the array holds no values.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Value {
    /// A byte, short, Unicode character or integer as an `i64`, or `None` for any other type and
    /// for [`NULL_INT`].
    pub fn as_int(&self) -> Option<i64> {
        if self.is_null() {
            return None;
        }
        match *self {
            Self::Byte(value) => Some(value.into()),
            Self::Short(value) => Some(value.into()),
            Self::Unicode(value) => Some(value.into()),
            Self::Int(value) => Some(value.into()),
            _ => None,
        }
    }

    /// A real, or `None` for any other type and for [`NULL_REAL`].
    pub fn as_real(&self) -> Option<f64> {
        match *self {
            Self::Real(value) if value != NULL_REAL => Some(value),
            _ => None,
        }
    }

    /// A vector or intersection position, or `None` for any other type and for a vector with a
    /// [`NULL_REAL`] component.
    pub fn as_vector(&self) -> Option<[f64; 3]> {
        match *self {
            Self::Vector(value) if !value.contains(&NULL_REAL) => Some(value),
            _ => None,
        }
    }

    /// An interval, or `None` for any other type and for an interval with a [`NULL_REAL`]
    /// end.
    pub fn as_interval(&self) -> Option<[f64; 2]> {
        match *self {
            Self::Interval(value) if !value.contains(&NULL_REAL) => Some(value),
            _ => None,
        }
    }

    /// A box, or `None` for any other type and for a box with a [`NULL_REAL`] component.
    pub fn as_box(&self) -> Option<[f64; 6]> {
        match *self {
            Self::Box(value) if !value.contains(&NULL_REAL) => Some(value),
            _ => None,
        }
    }

    /// The index a pointer holds, or `None` for a null pointer and any other type.
    pub fn as_pointer(&self) -> Option<u32> {
        match *self {
            Self::Pointer(index) if index != 0 => Some(index),
            _ => None,
        }
    }

    /// A logical, or `None` for any other type.
    pub fn as_logical(&self) -> Option<bool> {
        match *self {
            Self::Logical(value) => Some(value),
            _ => None,
        }
    }

    /// A single character as its byte, or `None` for any other type.
    pub fn as_char(&self) -> Option<u8> {
        match *self {
            Self::Char(value) => Some(value),
            _ => None,
        }
    }

    /// The values of an array or variable-length field, or `None` for a single value.
    pub fn as_array(&self) -> Option<&Array> {
        match self {
            Self::Array(array) => Some(array),
            _ => None,
        }
    }

    /// A character array as text: as UTF-8 when it is valid UTF-8, otherwise each byte as Latin-1.
    pub fn as_str(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::Array(Array::Chars(chars)) => Some(latin1_fallback(chars)),
            _ => None,
        }
    }

    /// A Unicode array as text, with unpaired surrogates replaced.
    pub fn as_unicode_string(&self) -> Option<String> {
        match self {
            Self::Array(Array::Unicode(units)) => Some(String::from_utf16_lossy(units)),
            _ => None,
        }
    }

    /// The node indices of a pointer array, 0 for null; `None` for any other type.
    pub fn as_pointers(&self) -> Option<&[u32]> {
        match self {
            Self::Array(Array::Pointers(values)) => Some(values),
            _ => None,
        }
    }

    /// The values of a real array, [`NULL_REAL`] included; `None` for any other type.
    pub fn as_reals(&self) -> Option<&[f64]> {
        match self {
            Self::Array(Array::Reals(values)) => Some(values),
            _ => None,
        }
    }

    /// The values of an integer array, [`NULL_INT`] included; `None` for any other type.
    pub fn as_ints(&self) -> Option<&[i32]> {
        match self {
            Self::Array(Array::Ints(values)) => Some(values),
            _ => None,
        }
    }

    /// The values of a short array; `None` for any other type.
    pub fn as_shorts(&self) -> Option<&[i16]> {
        match self {
            Self::Array(Array::Shorts(values)) => Some(values),
            _ => None,
        }
    }

    /// The values of a byte array; `None` for any other type.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Array(Array::Bytes(values)) => Some(values),
            _ => None,
        }
    }

    /// The values of a logical array; `None` for any other type.
    pub fn as_logicals(&self) -> Option<&[bool]> {
        match self {
            Self::Array(Array::Logicals(values)) => Some(values),
            _ => None,
        }
    }

    /// The values of a vector array, unset ones included; `None` for any other type.
    pub fn as_vectors(&self) -> Option<&[[f64; 3]]> {
        match self {
            Self::Array(Array::Vectors(values)) => Some(values),
            _ => None,
        }
    }

    /// Whether the value is unset: [`NULL_INT`], [`NULL_REAL`] or a vector, interval or box with a
    /// [`NULL_REAL`] component. Arrays, pointers and other types are never unset.
    pub fn is_null(&self) -> bool {
        match self {
            Self::Int(value) => *value == NULL_INT,
            Self::Short(value) => i32::from(*value) == NULL_INT,
            Self::Real(value) => *value == NULL_REAL,
            Self::Interval(value) => value.contains(&NULL_REAL),
            Self::Vector(value) => value.contains(&NULL_REAL),
            Self::Box(value) => value.contains(&NULL_REAL),
            _ => false,
        }
    }
}

pub(crate) fn latin1_fallback(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => Cow::Owned(bytes.iter().map(|&byte| char::from(byte)).collect()),
    }
}
