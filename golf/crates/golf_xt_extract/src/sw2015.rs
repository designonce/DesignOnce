/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The container SolidWorks 2015 and later write: a ZIP archive with changed
//! signatures, names whose bytes have their two 4-bit halves swapped, and
//! records between the sections that hold no valid data.

use crate::Extracted;
use crate::Format;
use crate::Issue;
use crate::IssueKind;
use crate::Section;
use crate::SectionEncoding;
use crate::SectionKind;
use crate::checksum::crc32;
use crate::error::ExtractError;
use crate::inflate;
use crate::inflate::Wrapper;
use crate::section::Budget;
use crate::section::configuration_id;
use crate::xt::find;

/// The version-needed field of a section header: 20.
const VERSION: [u8; 2] = [0x14, 0x00];
/// Version 20, flags 6 and deflate: how every section header seen starts.
const SECTION_MARK: [u8; 6] = [0x14, 0x00, 0x06, 0x00, 0x08, 0x00];
const METHOD_DEFLATE: [u8; 2] = [0x08, 0x00];
const METHOD_STORED: [u8; 2] = [0x00, 0x00];
/// The bytes from the version field to the end of the fixed header.
const FIXED_LEN: usize = 26;
const SIGNATURE_LEN: usize = 4;
/// A longer name is not taken as a section's.
const MAX_NAME: usize = 1024;
/// How much of a record too large to keep is inflated to see whether it is
/// deflate data.
const PEEK_LEN: usize = 64;
/// The first section header is within this many bytes of the start.
const SNIFF_WINDOW: usize = 512;

pub(crate) fn looks_like(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(&[0, 0, 0, 4][..])
        && bytes
            .get(..SNIFF_WINDOW.min(bytes.len()))
            .and_then(|start| find(start, &SECTION_MARK))
            .is_some()
}

struct Record<'a> {
    /// The file offset of the 4-byte signature before the version field.
    offset: usize,
    method: [u8; 2],
    crc: u32,
    stored_size: usize,
    size: u64,
    name: String,
    data: &'a [u8],
    /// The file offset just past the data.
    end: usize,
}

/// The record whose version field is at `at`, when its fields fit the file.
fn record_at(bytes: &[u8], at: usize) -> Option<Record<'_>> {
    let fixed = bytes.get(at..at + FIXED_LEN)?;
    let method = [fixed[4], fixed[5]];
    if fixed[..2] != VERSION || !(method == METHOD_DEFLATE || method == METHOD_STORED) {
        return None;
    }
    let u32_at =
        |i: usize| u32::from_le_bytes([fixed[i], fixed[i + 1], fixed[i + 2], fixed[i + 3]]);
    let u16_at = |i: usize| usize::from(u16::from_le_bytes([fixed[i], fixed[i + 1]]));
    let (crc, stored_size, size) = (u32_at(10), u32_at(14), u32_at(18));
    let (name_len, extra_len) = (u16_at(22), u16_at(24));
    if name_len == 0 || name_len > MAX_NAME || at < SIGNATURE_LEN {
        return None;
    }
    let name_start = at + FIXED_LEN;
    let raw_name = bytes.get(name_start..name_start + name_len)?;
    let name: Vec<u8> = raw_name.iter().map(|byte| byte.rotate_left(4)).collect();
    if !name.iter().all(|&b| (0x20..0x7f).contains(&b) || b >= 0x80) {
        return None;
    }
    let data_start = name_start + name_len + extra_len;
    let stored_size = usize::try_from(stored_size).ok()?;
    let end = data_start.checked_add(stored_size)?;
    let data = bytes.get(data_start..end)?;
    Some(Record {
        offset: at - SIGNATURE_LEN,
        method,
        crc,
        stored_size,
        size: u64::from(size),
        name: String::from_utf8_lossy(&name).into_owned(),
        data,
        end,
    })
}

enum Checked {
    Valid(Vec<u8>),
    Invalid,
    OverLimit,
}

impl Record<'_> {
    /// Decodes the data; it is valid when it gives the stated size and CRC-32.
    fn check(&self, budget: &mut Budget) -> Checked {
        if self.method == METHOD_STORED {
            let valid = self.data.len() as u64 == self.size && crc32(self.data) == self.crc;
            return match (valid, budget.reserve(self.size)) {
                (false, Ok(len)) => {
                    budget.release(len);
                    Checked::Invalid
                }
                (false, Err(_)) => Checked::Invalid,
                (true, Ok(_)) => Checked::Valid(self.data.to_vec()),
                (true, Err(_)) => Checked::OverLimit,
            };
        }
        let Ok(len) = budget.reserve(self.size) else {
            // Too large to keep: say so only when the start inflates.
            let head = inflate::head(self.data, Wrapper::Raw, PEEK_LEN);
            return if head.is_empty() {
                Checked::Invalid
            } else {
                Checked::OverLimit
            };
        };
        match inflate::inflate(self.data, Wrapper::Raw, len) {
            Ok(data) if crc32(&data) == self.crc => Checked::Valid(data),
            _ => {
                budget.release(len);
                Checked::Invalid
            }
        }
    }
}

pub(crate) fn extract(bytes: &[u8], budget: &mut Budget) -> Result<Extracted, ExtractError> {
    let mut extracted = Extracted::new(Format::SolidWorks2015);
    let mut unused = 0;
    // Each candidate costs its stored size to check; stop past a multiple of
    // the file size so that crafted overlapping records cannot make it slow.
    let mut work = bytes.len().saturating_mul(8).saturating_add(1 << 20);
    let mut from = SIGNATURE_LEN;
    while let Some(found) = bytes.get(from..).and_then(|rest| find(rest, &VERSION)) {
        let at = from + found;
        from = at + 1;
        let Some(record) = record_at(bytes, at) else {
            continue;
        };
        if record.stored_size > work {
            extracted.issues.push(Issue {
                section: Some(record.name.clone()),
                kind: IssueKind::Structure {
                    reason: "stopped reading: too many records to check".to_string(),
                },
            });
            break;
        }
        work -= record.stored_size;
        let data = match record.check(budget) {
            Checked::Invalid => {
                unused += 1;
                continue;
            }
            Checked::Valid(data) => Some(data),
            Checked::OverLimit => {
                extracted.issues.push(Issue {
                    section: Some(record.name.clone()),
                    kind: IssueKind::OverLimit { size: record.size },
                });
                None
            }
        };
        from = record.end;
        extracted.sections.push(Section {
            kind: SectionKind::of(&record.name),
            configuration: configuration_id(&record.name),
            encoding: if record.method == METHOD_STORED {
                SectionEncoding::Stored
            } else {
                SectionEncoding::Deflate
            },
            offset: Some(record.offset as u64),
            stored_size: record.stored_size as u64,
            size: record.size,
            data,
            name: record.name,
        });
    }
    if extracted.sections.is_empty() {
        return Err(ExtractError::NoSections);
    }
    if unused > 0 {
        extracted.issues.push(Issue {
            section: None,
            kind: IssueKind::UnusedRecords { count: unused },
        });
    }
    Ok(extracted)
}
