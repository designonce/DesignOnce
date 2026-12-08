/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Node and field definitions, in the terms of the XT Format Reference's
//! schema files.

use std::borrow::Cow;

/// A field's type, by the reference's one-letter code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
    /// `u`: unsigned byte.
    Byte,
    /// `c`: character.
    Char,
    /// `l`: logical.
    Logical,
    /// `n`: short integer.
    Short,
    /// `w`: Unicode character, as a short integer.
    Unicode,
    /// `d`: integer.
    Int,
    /// `t`: integer tag.
    Tag,
    /// `p`: pointer, as a node index.
    Pointer,
    /// `f`: double.
    Real,
    /// `i`: interval, two doubles.
    Interval,
    /// `v`: vector, three doubles.
    Vector,
    /// `b`: box, six doubles.
    Box,
    /// `h`: an intersection point: its position, three doubles. Deltas files also write its
    /// surface parameters, tangent and curve parameter, eight more doubles.
    Hvec,
}

impl FieldType {
    /// The type with this one-letter code; `None` for a byte that is not one.
    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            b'u' => Self::Byte,
            b'c' => Self::Char,
            b'l' => Self::Logical,
            b'n' => Self::Short,
            b'w' => Self::Unicode,
            b'd' => Self::Int,
            b't' => Self::Tag,
            b'p' => Self::Pointer,
            b'f' => Self::Real,
            b'i' => Self::Interval,
            b'v' => Self::Vector,
            b'b' => Self::Box,
            b'h' => Self::Hvec,
            _ => return None,
        })
    }

    /// The type's one-letter code.
    pub fn code(self) -> char {
        match self {
            Self::Byte => 'u',
            Self::Char => 'c',
            Self::Logical => 'l',
            Self::Short => 'n',
            Self::Unicode => 'w',
            Self::Int => 'd',
            Self::Tag => 't',
            Self::Pointer => 'p',
            Self::Real => 'f',
            Self::Interval => 'i',
            Self::Vector => 'v',
            Self::Box => 'b',
            Self::Hvec => 'h',
        }
    }

    /// The fewest bytes one value takes in a binary file.
    pub(crate) fn min_binary_size(self) -> usize {
        match self {
            Self::Byte | Self::Char | Self::Logical => 1,
            Self::Short | Self::Unicode | Self::Pointer => 2,
            Self::Int | Self::Tag => 4,
            Self::Real => 8,
            Self::Interval => 16,
            Self::Vector | Self::Hvec => 24,
            Self::Box => 48,
        }
    }
}

/// How many values a field holds, from its element count in the schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// Element count 0: one value.
    Scalar,
    /// Element count 1: as many values as the node's variable length.
    Variable,
    /// Element count n > 1: n values.
    Fixed(u32),
}

/// One field of a node type, as a schema file's field specifier gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDef {
    /// The field's name.
    pub name: Cow<'static, str>,
    /// The type of each of its values.
    pub ty: FieldType,
    /// For a pointer, the node class or node type it may point to; 0 for any other type and for a
    /// pointer that may point to any node.
    pub class: u16,
    /// 0 for a scalar, 1 for a variable-length field, n > 1 for an array of n.
    pub n_elts: u32,
    /// Whether the field is written to a file. Only fields that are not written but are variable
    /// length can be false: they still make a node variable length.
    pub transmit: bool,
}

impl FieldDef {
    /// How many values the field holds, from [`n_elts`](Self::n_elts).
    pub fn count(&self) -> Count {
        match self.n_elts {
            0 => Count::Scalar,
            1 => Count::Variable,
            n => Count::Fixed(n),
        }
    }
}

/// A node type: its code, name and fields in file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeDef {
    /// The type's code, as files write it before each node of the type.
    pub code: u16,
    /// The type's name, such as `"FACE"`.
    pub name: Cow<'static, str>,
    /// A short description of the type, as the schema gives it, such as `"Assembly"`.
    pub description: Cow<'static, str>,
    /// Every field a schema lists for transmission, written or not, in order.
    pub fields: Cow<'static, [FieldDef]>,
}

impl NodeDef {
    /// Whether a node of this type has a variable length after its type in a file.
    pub fn is_variable(&self) -> bool {
        self.fields.iter().any(|field| field.n_elts == 1)
    }

    /// The fields written to a file, which are the fields a node of this type holds values for.
    pub fn transmitted(&self) -> impl Iterator<Item = &FieldDef> {
        self.fields.iter().filter(|field| field.transmit)
    }

    /// The position of a field among the transmitted fields.
    pub fn position(&self, name: &str) -> Option<usize> {
        self.transmitted().position(|field| field.name == name)
    }
}

/// The node types each node class of the base schema allows, from the unions in the reference's
/// "Schema Definition". `None` for a class the base schema does not define.
pub fn class_members(class: u16) -> Option<&'static [u16]> {
    const SURFACES: [u16; 12] = [50, 51, 52, 53, 54, 56, 59, 60, 67, 68, 120, 124];
    const CURVES: [u16; 8] = [30, 31, 32, 38, 130, 133, 134, 137];
    const fn concat<const N: usize>(parts: &[&[u16]]) -> [u16; N] {
        let mut out = [0; N];
        let mut at = 0;
        let mut part = 0;
        while part < parts.len() {
            let mut i = 0;
            while i < parts[part].len() {
                out[at] = parts[part][i];
                at += 1;
                i += 1;
            }
            part += 1;
        }
        out
    }
    const GEOMETRY: [u16; 22] = concat(&[&SURFACES, &CURVES, &[29, 100]]);
    const GEOMETRIC: [u16; 20] = concat(&[&SURFACES, &CURVES]);
    const ATTRIBUTE_OWNER: [u16; 32] = concat(&[
        &[10, 11, 12, 13, 19, 14, 15, 16, 17, 18],
        &SURFACES,
        &CURVES,
        &[29, 90],
    ]);
    const GROUP_MEMBER: [u16; 27] = concat(&[&[11, 14, 19, 15, 16, 18], &SURFACES, &CURVES, &[29]]);
    Some(match class {
        1003 => &GEOMETRY,
        1005 => &[12, 10],
        1006 => &SURFACES,
        1007 => &[14, 12, 10, 101],
        1008 => &CURVES,
        1010 => &[16, 17, 12, 10, 101],
        1011 => &[18, 12, 10, 101],
        1012 => &[74],
        1013 => &[12, 10, 101],
        1015 => &ATTRIBUTE_OWNER,
        // The reference lists GROUP_OWNER without a union; a group's owner is a part.
        1016 => &[12, 10],
        1017 => &GROUP_MEMBER,
        1018 => &[82, 83, 84, 85, 86, 87, 88, 89, 98],
        1019 => &[81, 90, 91],
        1023 => &[11, 101],
        1027 => &[121, 122],
        1028 => &GEOMETRIC,
        1029 => &[12, 13],
        1037 => &[84, 98],
        _ => return None,
    })
}
