/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Lists of three numbers written as one little-endian byte string, for meshes and lines, which a
//! reader can view as a typed array.

use std::fmt;
use std::marker::PhantomData;

use serde::Deserializer;
use serde::Serializer;
use serde::de::Visitor;

pub trait Word: Copy {
    fn to_le(self) -> [u8; 4];
    fn from_le(bytes: [u8; 4]) -> Self;
}

impl Word for f32 {
    fn to_le(self) -> [u8; 4] {
        self.to_le_bytes()
    }
    fn from_le(bytes: [u8; 4]) -> Self {
        f32::from_le_bytes(bytes)
    }
}

pub fn serialize<T: Word, S: Serializer>(
    items: &[[T; 3]],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let bytes: Vec<u8> = items.iter().flatten().flat_map(|v| v.to_le()).collect();
    serializer.serialize_bytes(&bytes)
}

pub fn deserialize<'de, T: Word, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<[T; 3]>, D::Error> {
    deserializer.deserialize_bytes(Packed(PhantomData))
}

struct Packed<T>(PhantomData<T>);

impl<T: Word> Visitor<'_> for Packed<T> {
    type Value = Vec<[T; 3]>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a byte string of twelve-byte items")
    }

    fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
        if !bytes.len().is_multiple_of(12) {
            return Err(E::invalid_length(bytes.len(), &self));
        }
        Ok(bytes
            .chunks_exact(12)
            .map(|item| {
                [0, 1, 2].map(|k| {
                    T::from_le([
                        item[4 * k],
                        item[4 * k + 1],
                        item[4 * k + 2],
                        item[4 * k + 3],
                    ])
                })
            })
            .collect())
    }

    fn visit_byte_buf<E: serde::de::Error>(self, bytes: Vec<u8>) -> Result<Self::Value, E> {
        self.visit_bytes(&bytes)
    }
}

/// Triangles' indices as little-endian bytes, prefixed by their width: 2 when every index fits in
/// 16 bits, otherwise 4.
pub mod indices {
    use super::*;

    pub fn serialize<S: Serializer>(
        triangles: &[[u32; 3]],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let narrow = triangles
            .iter()
            .flatten()
            .all(|&i| i <= u32::from(u16::MAX));
        let width = if narrow { 2 } else { 4 };
        let bytes = std::iter::once(width)
            .chain(
                triangles
                    .iter()
                    .flatten()
                    .flat_map(|index| index.to_le_bytes().into_iter().take(usize::from(width))),
            )
            .collect::<Vec<_>>();
        serializer.serialize_bytes(&bytes)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<[u32; 3]>, D::Error> {
        deserializer.deserialize_bytes(Indices)
    }

    struct Indices;

    impl Visitor<'_> for Indices {
        type Value = Vec<[u32; 3]>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a width byte, 2 or 4, then whole triangles of indices of that width")
        }

        fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
            let (width, data) = match bytes.split_first() {
                Some((&width @ (2 | 4), data))
                    if data.len().is_multiple_of(3 * usize::from(width)) =>
                {
                    (usize::from(width), data)
                }
                _ => return Err(E::invalid_length(bytes.len(), &self)),
            };
            Ok(data
                .chunks_exact(3 * width)
                .map(|t| {
                    [0, 1, 2].map(|k| {
                        let b = &t[k * width..(k + 1) * width];
                        if width == 2 {
                            u32::from(u16::from_le_bytes([b[0], b[1]]))
                        } else {
                            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                        }
                    })
                })
                .collect())
        }

        fn visit_byte_buf<E: serde::de::Error>(self, bytes: Vec<u8>) -> Result<Self::Value, E> {
            self.visit_bytes(&bytes)
        }
    }
}
