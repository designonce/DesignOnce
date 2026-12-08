/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Mesh files.

use std::collections::HashMap;

use golf_spaces::Point3;

use crate::FacetBody;
use crate::FacetError;

/// Bytes in a binary STL file's header, and in each of its triangles.
const HEADER: usize = 80;
const RECORD: usize = 50;

/// A mesh body from an STL file, binary or text, with points shared where they are equal. A
/// closed body turned inside out is turned over. A coordinate of -0 is read as 0.
///
/// # Errors
///
/// - [`FacetError::NotText`] or [`FacetError::BinaryLength`] when the bytes are neither binary STL
///   nor text.
/// - [`FacetError::Line`] or [`FacetError::OpenLoop`] when a text file can't be read.
/// - [`FacetError::NoVertices`] when the file has no triangles.
/// - [`FacetError::NotFinite`] when a coordinate is infinite or NaN.
pub fn read_stl(bytes: &[u8]) -> Result<FacetBody, FacetError> {
    let corners = match binary_count(bytes) {
        Some(count) => (0..count)
            .flat_map(|t| {
                let at = HEADER + 4 + t * RECORD + 12;
                (0..3).map(move |k| {
                    let xyz = [0, 1, 2].map(|i| {
                        let o = at + 12 * k + 4 * i;
                        f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]])
                    });
                    xyz.map(f64::from)
                })
            })
            .collect::<Vec<_>>(),
        None => match std::str::from_utf8(bytes) {
            Ok(text) => text_corners(text)?,
            Err(_) => {
                return Err(match header_count(bytes) {
                    Some(triangles) => FacetError::BinaryLength {
                        bytes: bytes.len(),
                        triangles,
                    },
                    None => FacetError::NotText,
                });
            }
        },
    };
    if corners.is_empty() {
        return Err(FacetError::NoVertices);
    }
    // Equal points shared, by their bits, with -0 read as 0 so that it joins.
    let mut index: HashMap<[u64; 3], u32> = HashMap::new();
    let mut points = Vec::new();
    let ids = corners
        .iter()
        .map(|c| {
            let c = c.map(|v| v + 0.);
            *index.entry(c.map(f64::to_bits)).or_insert_with(|| {
                points.push(Point3::new(c[0], c[1], c[2]));
                (points.len() - 1) as u32
            })
        })
        .collect::<Vec<_>>();
    let triangles = ids.chunks(3).map(|t| [t[0], t[1], t[2]]).collect();
    FacetBody::new(points, triangles)?.outward()
}

/// The corners of a text STL file's facets, three to each `outer loop`.
fn text_corners(text: &str) -> Result<Vec<[f64; 3]>, FacetError> {
    let mut corners = Vec::new();
    // The corners of the loop being read, if one is.
    let mut open: Option<Vec<[f64; 3]>> = None;
    for (n, line) in text.lines().enumerate() {
        let bad = || FacetError::Line(n + 1);
        let mut words = line.split_whitespace();
        match words.next() {
            Some("outer") if open.is_some() => return Err(bad()),
            Some("outer") => open = Some(Vec::new()),
            Some("vertex") => {
                let xyz = words
                    .map(|w| w.parse::<f64>().map_err(|_| bad()))
                    .collect::<Result<Vec<_>, _>>()?;
                let corner = <[f64; 3]>::try_from(xyz).map_err(|_| bad())?;
                open.as_mut().ok_or_else(bad)?.push(corner);
            }
            Some("endloop") => match open.take() {
                Some(three) if three.len() == 3 => corners.extend(three),
                _ => return Err(bad()),
            },
            _ => {}
        }
    }
    match open {
        Some(_) => Err(FacetError::OpenLoop),
        None => Ok(corners),
    }
}

/// The number of triangles of a binary STL file, where the bytes are one: its length matches the
/// count in its header.
fn binary_count(bytes: &[u8]) -> Option<usize> {
    let count = header_count(bytes)?;
    (binary_length(count) == Some(bytes.len())).then_some(count)
}

/// The count of triangles a binary STL file's header gives.
fn header_count(bytes: &[u8]) -> Option<usize> {
    let count = bytes.get(HEADER..HEADER + 4)?;
    usize::try_from(u32::from_le_bytes([count[0], count[1], count[2], count[3]])).ok()
}

/// The length of a binary STL file of `count` triangles, where it fits in a `usize`.
fn binary_length(count: usize) -> Option<usize> {
    count.checked_mul(RECORD)?.checked_add(HEADER + 4)
}

/// A mesh body from the points (`v`) and faces (`f`) of an OBJ file. Faces of more than three
/// corners are split into triangles by [`ear_clip`](crate::ear_clip) in their own plane; a negative
/// index counts back from the last point read. Each name a `g` or `o` line gives has its own face
/// id, in the order the names first have faces. A closed body turned inside out is turned over.
/// A face of fewer than three distinct corners is skipped.
///
/// # Errors
///
/// - [`FacetError::Line`] when a `v` or `f` line can't be read, or a face can't be split.
/// - [`FacetError::NoVertices`] when the file has no `v` lines.
/// - [`FacetError::NotFinite`] when a coordinate is infinite or NaN.
pub fn read_obj(text: &str) -> Result<FacetBody, FacetError> {
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    // Each name's face id, and the name of the group being read, empty before any `g` or `o`.
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut name = "";
    let mut any_group = false;
    for (n, line) in text.lines().enumerate() {
        let bad = || FacetError::Line(n + 1);
        let mut words = line.split_whitespace();
        match words.next() {
            Some("v") => {
                let xyz = words
                    .take(3)
                    .map(|w| w.parse::<f64>().map_err(|_| bad()))
                    .collect::<Result<Vec<_>, _>>()?;
                let [x, y, z] = <[f64; 3]>::try_from(xyz).map_err(|_| bad())?;
                points.push(Point3::new(x + 0., y + 0., z + 0.));
            }
            Some("f") => {
                let corners = words
                    .map(|w| {
                        let index = w.split('/').next().ok_or_else(bad)?;
                        let i = index.parse::<i64>().map_err(|_| bad())?;
                        let at = match i {
                            0 => return Err(bad()),
                            i if i > 0 => i - 1,
                            i => points.len() as i64 + i,
                        };
                        u32::try_from(at).map_err(|_| bad())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let polygon = corners
                    .iter()
                    .map(|&i| points.get(i as usize).copied().ok_or_else(bad))
                    .collect::<Result<Vec<_>, _>>()?;
                let split = crate::ear_clip(&polygon).ok_or_else(bad)?;
                if split.is_empty() {
                    continue;
                }
                let next = ids.len() as u32;
                let group = *ids.entry(name).or_insert(next);
                for [a, b, c] in split {
                    triangles.push([corners[a], corners[b], corners[c]]);
                    groups.push(group);
                }
            }
            Some("g") | Some("o") => {
                name = line.trim()[1..].trim();
                any_group = true;
            }
            _ => {}
        }
    }
    if points.is_empty() {
        return Err(FacetError::NoVertices);
    }
    let body = FacetBody::new(points, triangles)?;
    match any_group {
        true => body.with_groups(groups),
        false => Ok(body),
    }?
    .outward()
}
