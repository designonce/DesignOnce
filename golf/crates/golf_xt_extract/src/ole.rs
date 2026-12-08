/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The OLE2 compound file format (Microsoft's [MS-CFB]): a FAT of sector
//! chains, a mini FAT for small streams, and a directory of red-black trees.

use crate::Extracted;
use crate::Format;
use crate::Issue;
use crate::IssueKind;
use crate::Section;
use crate::SectionEncoding;
use crate::SectionKind;
use crate::error::ExtractError;
use crate::section::Budget;
use crate::section::configuration_id;

pub(crate) const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const HEADER_LEN: usize = 512;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const NO_STREAM: u32 = 0xFFFF_FFFF;
const DIRECTORY_ENTRY_LEN: usize = 128;
const HEADER_DIFAT_LEN: usize = 109;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryType {
    Storage,
    Stream,
    Root,
    Other,
}

struct Entry {
    name: String,
    kind: EntryType,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

struct Compound<'a> {
    bytes: &'a [u8],
    sector_size: usize,
    sector_count: usize,
    mini_sector_size: usize,
    mini_cutoff: u64,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    issues: Vec<Issue>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn structure(reason: impl Into<String>) -> ExtractError {
    ExtractError::Ole(reason.into())
}

pub(crate) fn extract(bytes: &[u8], budget: &mut Budget) -> Result<Extracted, ExtractError> {
    let mut file = Compound::open(bytes)?;
    let entries = file.directory()?;
    let root = entries
        .first()
        .filter(|root| root.kind == EntryType::Root)
        .ok_or_else(|| structure("the directory has no root entry"))?;
    file.mini_stream = file.chain_bytes(root.start, Some(root.size), "the mini stream");
    let mut extracted = Extracted::new(Format::Ole);
    for (path, index) in walk(&entries) {
        let entry = &entries[index];
        extracted.sections.push(file.section(path, entry, budget));
    }
    extracted.issues.append(&mut file.issues);
    Ok(extracted)
}

impl<'a> Compound<'a> {
    fn open(bytes: &'a [u8]) -> Result<Compound<'a>, ExtractError> {
        if bytes.len() < HEADER_LEN || !bytes.starts_with(&SIGNATURE) {
            return Err(structure("shorter than its 512-byte header"));
        }
        let field16 = |at| u16_at(bytes, at).unwrap_or(0);
        let field32 = |at| u32_at(bytes, at).unwrap_or(0);
        if field16(0x1C) != 0xFFFE {
            return Err(structure("the byte order mark is not 0xFFFE"));
        }
        let sector_shift = field16(0x1E);
        let mini_shift = field16(0x20);
        if !(sector_shift == 9 || sector_shift == 12) {
            return Err(structure(format!(
                "sector shift {sector_shift} is not 9 or 12"
            )));
        }
        if mini_shift == 0 || mini_shift > sector_shift {
            return Err(structure(format!(
                "mini sector shift {mini_shift} is not usable"
            )));
        }
        let sector_size = 1usize << sector_shift;
        let sector_count = (bytes.len() - sector_size.min(bytes.len())).div_ceil(sector_size);
        let mut file = Compound {
            bytes,
            sector_size,
            sector_count,
            mini_sector_size: 1usize << mini_shift,
            mini_cutoff: u64::from(field32(0x38)),
            fat: Vec::new(),
            mini_fat: Vec::new(),
            mini_stream: Vec::new(),
            issues: Vec::new(),
        };
        let fat_sectors = file.fat_sectors(
            field32(0x2C) as usize,
            field32(0x44),
            field32(0x48) as usize,
        );
        file.fat = fat_sectors
            .iter()
            .flat_map(|&sector| file.sector_words(sector))
            .collect();
        let mini_fat_bytes = file.chain_bytes(field32(0x3C), None, "the mini FAT");
        file.mini_fat = words(&mini_fat_bytes);
        Ok(file)
    }

    /// The sector ids of the FAT, from the header's 109 entries and the DIFAT
    /// chain.
    fn fat_sectors(&mut self, fat_count: usize, first_difat: u32, difat_count: usize) -> Vec<u32> {
        let header_entries = (0..HEADER_DIFAT_LEN).filter_map(|i| u32_at(self.bytes, 0x4C + 4 * i));
        let mut sectors: Vec<u32> = header_entries.collect();
        let mut seen = vec![false; self.sector_count];
        let mut next = first_difat;
        let per_sector = self.sector_size / 4 - 1;
        for _ in 0..difat_count.min(self.sector_count) {
            let Some(index) = self.in_file(next) else {
                break;
            };
            if std::mem::replace(&mut seen[index], true) {
                self.issue("the DIFAT chain loops");
                break;
            }
            let entries = self.sector_words(next);
            sectors.extend(entries.iter().take(per_sector));
            next = entries.get(per_sector).copied().unwrap_or(END_OF_CHAIN);
        }
        let usable = fat_count.min(self.sector_count);
        sectors.retain(|&sector| self.in_file(sector).is_some());
        sectors.truncate(usable);
        sectors
    }

    fn in_file(&self, sector: u32) -> Option<usize> {
        let index = usize::try_from(sector).ok()?;
        (index < self.sector_count).then_some(index)
    }

    fn sector(&self, sector: u32) -> &'a [u8] {
        self.in_file(sector)
            .map_or(&[], |index| self.sector_at(index))
    }

    fn sector_at(&self, index: usize) -> &'a [u8] {
        let start = (index + 1) * self.sector_size;
        let end = (start + self.sector_size).min(self.bytes.len());
        self.bytes.get(start..end).unwrap_or(&[])
    }

    fn sector_words(&self, sector: u32) -> Vec<u32> {
        words(self.sector(sector))
    }

    fn issue(&mut self, reason: impl Into<String>) {
        self.issues.push(Issue {
            section: None,
            kind: IssueKind::Structure {
                reason: reason.into(),
            },
        });
    }

    /// Follows a chain through `table`, stopping (with an issue) where it
    /// leaves the table or comes back to a sector already passed.
    fn chain(&mut self, start: u32, mini: bool, what: &str) -> Vec<usize> {
        let (table, limit) = if mini {
            (&self.mini_fat, self.mini_fat.len())
        } else {
            (&self.fat, self.sector_count.min(self.fat.len()))
        };
        let mut seen = vec![false; limit];
        let mut out = Vec::new();
        let mut next = start;
        let mut problem = None;
        while next != END_OF_CHAIN {
            let Some(index) = usize::try_from(next).ok().filter(|&i| i < limit) else {
                if next != NO_STREAM || !out.is_empty() {
                    problem = Some("leaves the file");
                }
                break;
            };
            if std::mem::replace(&mut seen[index], true) {
                problem = Some("loops");
                break;
            }
            out.push(index);
            next = table[index];
        }
        if let Some(problem) = problem {
            self.issue(format!("the sector chain of {what} {problem}"));
        }
        out
    }

    /// The bytes of a FAT chain, cut to `size` when given.
    fn chain_bytes(&mut self, start: u32, size: Option<u64>, what: &str) -> Vec<u8> {
        let chain = self.chain(start, false, what);
        let cap = chain.len().saturating_mul(self.sector_size);
        let len = size.map_or(cap, |size| {
            usize::try_from(size).unwrap_or(usize::MAX).min(cap)
        });
        let mut out = Vec::with_capacity(len);
        for index in chain {
            let sector = self.sector_at(index);
            let take = (len - out.len()).min(sector.len());
            out.extend_from_slice(&sector[..take]);
            if out.len() == len {
                break;
            }
        }
        out
    }

    fn mini_chain_bytes(&mut self, start: u32, size: usize, what: &str) -> Vec<u8> {
        let chain = self.chain(start, true, what);
        let mut out =
            Vec::with_capacity(size.min(chain.len().saturating_mul(self.mini_sector_size)));
        for index in chain {
            let begin = index.saturating_mul(self.mini_sector_size);
            let end = (begin + self.mini_sector_size).min(self.mini_stream.len());
            let Some(piece) = self.mini_stream.get(begin..end) else {
                break;
            };
            let take = (size - out.len()).min(piece.len());
            out.extend_from_slice(&piece[..take]);
            if out.len() == size {
                break;
            }
        }
        out
    }

    fn directory(&mut self) -> Result<Vec<Entry>, ExtractError> {
        let first = u32_at(self.bytes, 0x30).unwrap_or(END_OF_CHAIN);
        let major = u16_at(self.bytes, 0x1A).unwrap_or(0);
        let bytes = self.chain_bytes(first, None, "the directory");
        if bytes.len() < DIRECTORY_ENTRY_LEN {
            return Err(structure("the directory is empty"));
        }
        Ok(bytes
            .chunks_exact(DIRECTORY_ENTRY_LEN)
            .map(|raw| entry(raw, major))
            .collect())
    }

    fn section(&mut self, path: String, entry: &Entry, budget: &mut Budget) -> Section {
        let size = entry.size;
        let mut data = None;
        match budget.reserve(size) {
            Ok(len) => {
                let bytes = if size < self.mini_cutoff {
                    self.mini_chain_bytes(entry.start, len, &path)
                } else {
                    self.chain_bytes(entry.start, Some(size), &path)
                };
                if bytes.len() < len {
                    budget.release(len - bytes.len());
                    self.issues.push(Issue {
                        section: Some(path.clone()),
                        kind: IssueKind::Structure {
                            reason: format!("holds {} of its {size} bytes", bytes.len()),
                        },
                    });
                }
                data = Some(bytes);
            }
            Err(kind) => self.issues.push(Issue {
                section: Some(path.clone()),
                kind,
            }),
        }
        Section {
            kind: SectionKind::of(&path),
            configuration: configuration_id(&path),
            name: path,
            encoding: SectionEncoding::Stored,
            offset: None,
            stored_size: size,
            size,
            data,
        }
    }
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect()
}

fn entry(raw: &[u8], major: u16) -> Entry {
    let name_bytes = usize::from(u16_at(raw, 64).unwrap_or(0)).min(64);
    let units: Vec<u16> = raw[..name_bytes.saturating_sub(2)]
        .chunks_exact(2)
        .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
        .collect();
    let size = u64_at(raw, 120).unwrap_or(0);
    Entry {
        name: String::from_utf16_lossy(&units),
        kind: match raw[66] {
            1 => EntryType::Storage,
            2 => EntryType::Stream,
            5 => EntryType::Root,
            _ => EntryType::Other,
        },
        left: u32_at(raw, 68).unwrap_or(NO_STREAM),
        right: u32_at(raw, 72).unwrap_or(NO_STREAM),
        child: u32_at(raw, 76).unwrap_or(NO_STREAM),
        start: u32_at(raw, 116).unwrap_or(END_OF_CHAIN),
        size: if major == 3 { size & 0xFFFF_FFFF } else { size },
    }
}

/// Every stream's path and directory index, each storage's sibling tree
/// visited in order; an entry reached twice is skipped.
fn walk(entries: &[Entry]) -> Vec<(String, usize)> {
    let Some(root) = entries.first() else {
        return Vec::new();
    };
    let mut seen = vec![false; entries.len()];
    seen[0] = true;
    let mut out = Vec::new();
    let mut storages = vec![(root.child, String::new())];
    while let Some((top, prefix)) = storages.pop() {
        let mut children = Vec::new();
        let mut stack = Vec::new();
        let mut node = top;
        loop {
            while let Some(index) = usize::try_from(node)
                .ok()
                .filter(|&i| i < entries.len() && !seen[i])
            {
                seen[index] = true;
                stack.push(index);
                node = entries[index].left;
            }
            let Some(index) = stack.pop() else { break };
            let entry = &entries[index];
            let path = format!("{prefix}{}", entry.name);
            match entry.kind {
                EntryType::Stream => out.push((path, index)),
                EntryType::Storage => children.push((entry.child, format!("{path}/"))),
                EntryType::Root | EntryType::Other => {}
            }
            node = entry.right;
        }
        storages.extend(children.into_iter().rev());
    }
    out
}
