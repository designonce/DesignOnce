/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! SolidWorks zlib blocks: a 16-byte identifier, then chunks, each its
//! inflated and deflated sizes (u32 little-endian) and that many bytes of
//! zlib data, ended by a chunk with both sizes 0. A chunk inflates to at most
//! 1 MiB, so larger data takes several. A block inside a section is also
//! preceded by its length from the identifier to the end; a `__ZLB` stream is
//! one block without it.

use crate::Extracted;
use crate::Issue;
use crate::IssueKind;
use crate::SectionEncoding;
use crate::SectionKind;
use crate::StreamKind;
use crate::XtGuise;
use crate::XtStream;
use crate::inflate;
use crate::inflate::InflateError;
use crate::inflate::Wrapper;
use crate::section::Budget;
use crate::section::configuration_id;
use crate::xt;

/// The identifier that starts every SolidWorks zlib block.
const BLOCK_ID: [u8; 16] = [
    0x23, 0x1D, 0xD5, 0x71, 0xDA, 0x81, 0x48, 0xA2, 0xA8, 0x58, 0x98, 0xB2, 0x1B, 0x89, 0xEF, 0x99,
];
/// The two sizes before each chunk's data.
const CHUNK_HEADER_LEN: usize = 8;
/// How much of a block is inflated to see whether it holds XT.
const PEEK_LEN: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum BlockError {
    #[error("the stream does not start with a SolidWorks zlib block")]
    NoBlock,
    #[error("chunk {chunk} of the block states {stated} deflated bytes but holds {held}")]
    Truncated {
        chunk: usize,
        stated: u64,
        held: u64,
    },
    #[error("the block ends without its closing chunk")]
    Unterminated,
    #[error("the block is over a size limit")]
    OverLimit(u64),
    #[error("the block's data: {0}")]
    Inflate(#[from] InflateError),
}

impl BlockError {
    pub(crate) fn into_issue(self) -> IssueKind {
        match self {
            BlockError::OverLimit(size) => IssueKind::OverLimit { size },
            error => IssueKind::Damaged {
                reason: error.to_string(),
            },
        }
    }
}

struct Chunk<'a> {
    inflated_size: u32,
    deflated: &'a [u8],
}

struct Block<'a> {
    chunks: Vec<Chunk<'a>>,
    /// The offset just past the closing chunk, or past the last whole chunk
    /// when the block is broken.
    end: usize,
    /// Why the chain of chunks could not be followed to its closing chunk.
    broken: Option<BlockError>,
}

/// The block whose identifier starts at `at`.
fn block_at(data: &[u8], at: usize) -> Result<Block<'_>, BlockError> {
    if !data
        .get(at..)
        .is_some_and(|rest| rest.starts_with(&BLOCK_ID))
    {
        return Err(BlockError::NoBlock);
    }
    let mut block = Block {
        chunks: Vec::new(),
        end: at + BLOCK_ID.len(),
        broken: None,
    };
    loop {
        let Some(sizes) = data.get(block.end..block.end + CHUNK_HEADER_LEN) else {
            block.broken = Some(BlockError::Unterminated);
            return Ok(block);
        };
        let word =
            |i: usize| u32::from_le_bytes([sizes[i], sizes[i + 1], sizes[i + 2], sizes[i + 3]]);
        let (inflated_size, deflated_size) = (word(0), word(4));
        let start = block.end + CHUNK_HEADER_LEN;
        if inflated_size == 0 && deflated_size == 0 {
            block.end = start;
            return Ok(block);
        }
        let Some(deflated) = usize::try_from(deflated_size)
            .ok()
            .and_then(|len| data.get(start..start.checked_add(len)?))
        else {
            block.broken = Some(BlockError::Truncated {
                chunk: block.chunks.len() + 1,
                stated: u64::from(deflated_size),
                held: (data.len() - start.min(data.len())) as u64,
            });
            return Ok(block);
        };
        block.end = start + deflated.len();
        block.chunks.push(Chunk {
            inflated_size,
            deflated,
        });
    }
}

impl Block<'_> {
    fn inflated_size(&self) -> u64 {
        self.chunks
            .iter()
            .map(|chunk| u64::from(chunk.inflated_size))
            .sum()
    }

    /// The first chunk's deflated data, from which a stream's header is read.
    fn first_deflated(&self) -> &[u8] {
        self.chunks.first().map_or(&[], |chunk| chunk.deflated)
    }

    /// The chunks' data inflated and joined.
    fn inflate(&self, budget: &mut Budget) -> Result<Vec<u8>, BlockError> {
        if let Some(broken) = &self.broken {
            return Err(broken.clone());
        }
        let size = self.inflated_size();
        let len = budget
            .reserve(size)
            .map_err(|_| BlockError::OverLimit(size))?;
        let joined = self
            .chunks
            .iter()
            .try_fold(Vec::new(), |mut joined, chunk| {
                let part =
                    inflate::inflate(chunk.deflated, Wrapper::Zlib, chunk.inflated_size as usize)?;
                joined.extend(part);
                Ok(joined)
            });
        joined.inspect_err(|_| budget.release(len))
    }
}

const ZLB_SUFFIX: &str = "__ZLB";

/// Decodes each section named `...__ZLB`, which holds one bare block, and
/// removes the suffix from its name. A section whose block cannot be decoded
/// keeps its stored bytes and name, with an issue.
pub(crate) fn unwrap_zlb_sections(extracted: &mut Extracted, budget: &mut Budget) {
    for section in &mut extracted.sections {
        let Some(name) = section.name.strip_suffix(ZLB_SUFFIX) else {
            continue;
        };
        let Some(stored) = &section.data else {
            continue;
        };
        let decoded = block_at(stored, 0)
            .and_then(|block| Ok((block.inflate(budget)?, block.inflated_size())));
        match decoded {
            Ok((data, size)) => {
                budget.release(stored.len());
                let name = name.to_string();
                section.kind = SectionKind::of(&name);
                section.configuration = configuration_id(&name);
                section.name = name;
                section.encoding = SectionEncoding::SolidWorksZlib;
                section.size = size;
                section.data = Some(data);
            }
            Err(error) => extracted.issues.push(Issue {
                section: Some(section.name.clone()),
                kind: error.into_issue(),
            }),
        }
    }
}

/// Adds to `extracted.streams` every XT stream in any section: those in
/// SolidWorks zlib blocks, and those stored uncompressed.
pub(crate) fn find_streams(extracted: &mut Extracted, budget: &mut Budget) {
    for (index, section) in extracted.sections.iter().enumerate() {
        let Some(data) = &section.data else { continue };
        let mut found: Vec<XtStream> = Vec::new();
        let mut keep = |offset: usize,
                        header: xt::XtHeader,
                        size: u64,
                        bytes: Result<Vec<u8>, BlockError>,
                        length_known: bool| {
            let bytes = bytes.map_err(|error| {
                extracted.issues.push(Issue {
                    section: Some(section.name.clone()),
                    kind: error.into_issue(),
                })
            });
            found.push(XtStream {
                name: section.name.clone(),
                section: index,
                offset,
                kind: stream_kind(section.kind, header.guise),
                configuration: section.configuration,
                header,
                size,
                length_known,
                data: bytes.ok(),
            });
        };
        let mut from = 0;
        while let Some(at) = xt::find(&data[from..], &BLOCK_ID).map(|found| from + found) {
            from = at + 1;
            let Ok(block) = block_at(data, at) else {
                continue;
            };
            let head = inflate::head(block.first_deflated(), Wrapper::Zlib, PEEK_LEN);
            let Some(header) = xt::header(&head) else {
                continue;
            };
            from = block.end;
            let size = block.inflated_size();
            keep(at, header, size, block.inflate(budget), true);
        }
        for (start, deflated) in preamble_zlib_streams(data) {
            let head = inflate::head(deflated, Wrapper::Zlib, PEEK_LEN);
            let Some(header) = xt::header(&head) else {
                continue;
            };
            let largest = budget.largest();
            let inflated = budget
                .reserve(largest)
                .map_err(|_| BlockError::OverLimit(largest))
                .and_then(|limit| {
                    let result = inflate::inflate_to_end(deflated, Wrapper::Zlib, limit);
                    budget.release(limit - result.as_ref().map_or(0, Vec::len));
                    result.map_err(|error| match error {
                        InflateError::TooLong(_) => BlockError::OverLimit(largest),
                        error => BlockError::from(error),
                    })
                });
            let size = inflated
                .as_ref()
                .map_or(largest, |bytes| bytes.len() as u64);
            keep(start, header, size, inflated, true);
        }
        for raw in raw_streams(data) {
            let size = (raw.end - raw.start) as u64;
            let bytes = budget
                .reserve(size)
                .map(|_| data[raw.start..raw.end].to_vec())
                .map_err(|_| BlockError::OverLimit(size));
            keep(raw.start, raw.header, size, bytes, raw.length_known);
        }
        found.sort_by_key(|stream| stream.offset);
        if found.len() > 1 {
            for (n, stream) in found.iter_mut().enumerate() {
                stream.name = format!("{}#{}", stream.name, n + 1);
            }
        }
        extracted.streams.append(&mut found);
    }
}

struct RawStream {
    start: usize,
    end: usize,
    header: xt::XtHeader,
    length_known: bool,
}

/// XT streams stored as they are inside a section (NX parts, SolidWorks
/// weldment data). A stream's length is known when the four bytes before it
/// hold it (u32 little-endian); otherwise it runs to the next stream or the
/// end of the section.
fn raw_streams(data: &[u8]) -> Vec<RawStream> {
    const MARK: &[u8] = b": TRANSMIT FILE";
    /// A stated length shorter than this cannot hold the header line.
    const MIN_LEN: usize = 32;
    let mut starts: Vec<(usize, xt::XtHeader)> = Vec::new();
    let mut from = 0;
    while let Some(at) = xt::find(&data[from..], MARK).map(|found| from + found) {
        from = at + MARK.len();
        // The flag and length before the line: `PS` + 4 bytes, `B` + 4 bytes,
        // or `T` and decimal digits for text.
        let candidates = (1..=8).filter_map(|back| at.checked_sub(back));
        let Some((start, header)) = candidates
            .filter(|&start| matches!(data[start], b'P' | b'B' | b'T'))
            .find_map(|start| xt::header(&data[start..]).map(|header| (start, header)))
        else {
            continue;
        };
        starts.push((with_preamble(data, start), header));
    }
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|(start, _)| *start)
        .chain([data.len()])
        .collect();
    starts
        .into_iter()
        .zip(ends)
        .map(|((start, header), next)| {
            let stated = start
                .checked_sub(4)
                .and_then(|at| data.get(at..start))
                .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]) as usize)
                .filter(|&len| {
                    len >= MIN_LEN && start.checked_add(len).is_some_and(|end| end <= next)
                });
            RawStream {
                start,
                end: stated.map_or(next, |len| start + len),
                header,
                length_known: stated.is_some(),
            }
        })
        .collect()
}

/// Adds to `extracted.streams` every zlib stream in any section whose data
/// starts with an XT header.
pub(crate) fn find_zlib_streams(extracted: &mut Extracted, budget: &mut Budget) {
    for (index, section) in extracted.sections.iter().enumerate() {
        let Some(data) = &section.data else { continue };
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(at) = xt::find(&data[from..], &[0x78]).map(|found| from + found) {
            from = at + 1;
            if !matches!(data.get(at + 1), Some(0x01 | 0x5e | 0x9c | 0xda)) {
                continue;
            }
            let head = inflate::head(&data[at..], Wrapper::Zlib, PEEK_LEN);
            let Some(header) = xt::header(&head) else {
                continue;
            };
            let largest = budget.largest();
            let inflated = budget
                .reserve(largest)
                .map_err(|_| BlockError::OverLimit(largest))
                .and_then(|limit| {
                    let result = inflate::inflate_to_end(&data[at..], Wrapper::Zlib, limit);
                    budget.release(limit - result.as_ref().map_or(0, Vec::len));
                    result.map_err(|error| match error {
                        InflateError::TooLong(_) => BlockError::OverLimit(largest),
                        error => BlockError::from(error),
                    })
                })
                .map_err(|error| {
                    extracted.issues.push(Issue {
                        section: Some(section.name.clone()),
                        kind: error.into_issue(),
                    })
                });
            found.push(XtStream {
                name: section.name.clone(),
                section: index,
                offset: at,
                kind: stream_kind(section.kind, header.guise),
                configuration: section.configuration,
                header,
                size: inflated
                    .as_ref()
                    .map_or(largest, |bytes| bytes.len() as u64),
                length_known: true,
                data: inflated.ok(),
            });
        }
        if found.len() > 1 {
            for (n, stream) in found.iter_mut().enumerate() {
                stream.name = format!("{}#{}", stream.name, n + 1);
            }
        }
        extracted.streams.append(&mut found);
    }
}

/// Each text preamble followed by zlib data, as NX writes some XT streams:
/// the preamble's start and the bytes from the zlib header on.
fn preamble_zlib_streams(data: &[u8]) -> Vec<(usize, &[u8])> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(start) = xt::find(&data[from..], xt::TEXT_PREAMBLE).map(|found| from + found) {
        from = start + 1;
        let Some(end) = xt::find(&data[start..], xt::END_OF_HEADER) else {
            break;
        };
        let Some(line_end) = data[start + end..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let body = start + end + line_end + 1;
        if data.get(body) == Some(&0x78) {
            out.push((start, &data[body..]));
        }
    }
    out
}

/// `start`, or the start of a text preamble that ends just before it.
fn with_preamble(data: &[u8], start: usize) -> usize {
    /// How far before a stream its preamble may start.
    const SEARCH: usize = 8192;
    let window = &data[start.saturating_sub(SEARCH)..start];
    let Some(found) = window
        .windows(xt::TEXT_PREAMBLE.len())
        .rposition(|w| w == xt::TEXT_PREAMBLE)
    else {
        return start;
    };
    let preamble = start - window.len() + found;
    let header_end = xt::find(&data[preamble..start], xt::END_OF_HEADER);
    let line_end = header_end.and_then(|end| {
        data[preamble + end..start]
            .iter()
            .position(|&b| b == b'\n')
            .map(|nl| preamble + end + nl + 1)
    });
    if line_end == Some(start) {
        preamble
    } else {
        start
    }
}

fn stream_kind(section: SectionKind, guise: XtGuise) -> StreamKind {
    match (section, guise) {
        (SectionKind::Partition, XtGuise::Partition) => StreamKind::Partition,
        (SectionKind::Partition, XtGuise::Deltas) => StreamKind::Deltas,
        (SectionKind::GhostPartition, XtGuise::Partition) => StreamKind::GhostPartition,
        (SectionKind::GhostPartition, XtGuise::Deltas) => StreamKind::GhostDeltas,
        (
            SectionKind::ResolvedFeatures | SectionKind::Configuration | SectionKind::FeatureBodies,
            XtGuise::Part,
        ) => StreamKind::FeatureBody,
        (SectionKind::MatesList, XtGuise::Part) => StreamKind::MateBody,
        (SectionKind::SolidEdgeModel | SectionKind::Other, XtGuise::Partition) => {
            StreamKind::Partition
        }
        (SectionKind::SolidEdgeModel, XtGuise::Deltas) => StreamKind::Deltas,
        (SectionKind::SolidEdgeModel, XtGuise::Part) => StreamKind::Model,
        (SectionKind::SolidEdgeSketch, _) => StreamKind::Sketch,
        (SectionKind::Other, XtGuise::Deltas) => StreamKind::Deltas,
        _ => StreamKind::Other,
    }
}
