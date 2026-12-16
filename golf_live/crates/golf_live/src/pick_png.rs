/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A private ancillary PNG chunk. The upper-case final letter asks PNG editors to drop
//! it when changing pixels. Its first 32 bytes bind it to every byte of the original PNG.

use std::io;
use std::ops::Range;

use anyhow::Context;
use anyhow::ensure;
use sha2::Digest;
use sha2::Sha256;

use crate::render::pick_meta::PickMetadata;

pub(crate) const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const KIND: &[u8; 4] = b"gpIK";
const MAX_RECORD: usize = 32 << 20;
pub(crate) const MAX_FILE: usize = 192 << 20;
/// The most pixels an image `golf pick` reads may have, padding between tiles included. `golf
/// render` refuses to record a larger image before it draws it.
pub(crate) const MAX_PIXELS: u64 = 32_000_000;

/// Refuses an image of `width` by `height` pixels that is larger than [`MAX_PIXELS`].
pub(crate) fn check_pixels(width: u32, height: u32) -> anyhow::Result<()> {
    ensure!(
        u64::from(width) * u64::from(height) <= MAX_PIXELS,
        "An image of {width}x{height} pixels is larger than the {MAX_PIXELS} pixels golf pick \
         reads. Render at a smaller --size or with fewer views, or pass --no-pick-metadata."
    );
    Ok(())
}

pub(crate) fn model_hash(name: &str) -> String {
    format!("{:x}", Sha256::digest(name.as_bytes()))
}

struct Layout {
    width: u32,
    height: u32,
    record: Option<Range<usize>>,
}

fn number(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().expect("four checked bytes"))
}

fn layout(png: &[u8]) -> anyhow::Result<Layout> {
    ensure!(
        png.starts_with(SIGNATURE) && png.len() <= MAX_FILE,
        "Invalid or oversized PNG"
    );
    ensure!(
        png.len() >= 33 && number(&png[8..]) == 13 && &png[12..16] == b"IHDR",
        "Missing PNG header"
    );
    let width = number(&png[16..]);
    let height = number(&png[20..]);
    ensure!(width != 0 && height != 0, "Empty PNG");
    let mut start = SIGNATURE.len();
    let mut record = None;
    let mut data = false;
    while png.len() - start >= 12 {
        let n = number(&png[start..]) as usize;
        ensure!(n <= png.len() - start - 12, "Truncated PNG chunk");
        let end = start + n + 12;
        let kind = &png[start + 4..start + 8];
        ensure!(
            crc32fast::hash(&png[start + 4..end - 4]) == number(&png[end - 4..]),
            "PNG checksum mismatch"
        );
        if kind == KIND {
            ensure!(
                record.is_none() && (32..=MAX_RECORD).contains(&n),
                "Invalid or duplicate Golf metadata"
            );
            record = Some(start..end);
        } else if kind == b"IDAT" {
            data = true;
        } else if kind == b"IEND" {
            ensure!(n == 0 && data && end == png.len(), "Invalid PNG end");
            return Ok(Layout {
                width,
                height,
                record,
            });
        }
        start = end;
    }
    anyhow::bail!("Missing PNG end")
}

pub(crate) fn embed(png: &[u8], value: &serde_json::Value) -> anyhow::Result<Vec<u8>> {
    let image = layout(png)?;
    ensure!(image.record.is_none(), "PNG already has Golf metadata");
    check_pixels(image.width, image.height)?;
    let meta: PickMetadata = serde_json::from_value(value.clone())?;
    meta.check(image.width, image.height)?;
    let json = serde_json::to_vec(&meta)?;
    let n = json.len() + 32;
    ensure!(
        n <= MAX_RECORD && png.len() + n + 12 <= MAX_FILE,
        "Golf PNG metadata exceeds image limits"
    );
    let end = png.len() - 12;
    let mut result = Vec::with_capacity(png.len() + n + 12);
    result.extend_from_slice(&png[..end]);
    result.extend_from_slice(&(n as u32).to_be_bytes());
    result.extend_from_slice(KIND);
    result.extend_from_slice(&Sha256::digest(png));
    result.extend_from_slice(&json);
    result.extend_from_slice(&crc32fast::hash(&result[end + 4..]).to_be_bytes());
    result.extend_from_slice(&png[end..]);
    Ok(result)
}

pub(crate) fn extract(png: &[u8]) -> anyhow::Result<PickMetadata> {
    let image = layout(png)?;
    let record = image.record.context("No picking metadata. Run golf render again without --no-pick-metadata and use the original PNG.")?;
    let digest = Sha256::new()
        .chain_update(&png[..record.start])
        .chain_update(&png[record.end..])
        .finalize();
    ensure!(
        digest[..] == png[record.start + 8..record.start + 40],
        "PNG changed since rendering. Run golf render again."
    );
    let meta: PickMetadata = serde_json::from_slice(&png[record.start + 40..record.end - 4])?;
    meta.check(image.width, image.height)?;
    check_pixels(image.width, image.height)?;
    Ok(meta)
}

/// Drops private metadata from a copy for publication, without decoding pixels.
pub(crate) fn strip(bytes: &mut Vec<u8>) -> io::Result<bool> {
    if !bytes.starts_with(SIGNATURE) || !bytes.windows(4).any(|word| word == KIND) {
        return Ok(false);
    }
    if let Some(range) = layout(bytes).map_err(io::Error::other)?.record {
        bytes.drain(range);
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
pub(crate) fn fixture() -> (Vec<u8>, Vec<u8>) {
    let png = golf_render::encode_png(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255]).expect("image");
    let matrix = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
    let data = serde_json::json!({
        "schema":"golf.render-pick","version":1,"size":[2,1],"fingerprint":"abc",
        "model_hash":model_hash("stand"),
        "renderer":{"name":"golf_render","recipe":1,"mesh":"session","samples":1,
            "edge_depth_bias":{"scene_depth":{"fraction":0.001,"min_mm":1e-6}}},
        "request":{"digest":model_hash("request"),"section":[],"section_ghost":false,"show_hidden_edges":false},
        "parts":[],"tiles":[{"rect":[0,0,2,1],"view":"iso","camera":{"projection":"orthographic",
            "view":matrix,"projection_matrix":matrix,"near":1,"far":5}}]
    });
    let picked = embed(&png, &data).expect("embed");
    (png, picked)
}

#[test]
fn png_must_match_the_render_even_after_valid_chunk_edits() {
    let (png, mut picked) = fixture();
    assert_eq!(extract(&picked).expect("extract").fingerprint, "abc");
    assert!(extract(&png).is_err());
    let record = layout(&picked).expect("PNG").record.expect("chunk");
    let mut duplicate = picked.clone();
    duplicate.splice(
        record.start..record.start,
        picked[record.clone()].iter().copied(),
    );
    assert!(extract(&duplicate).is_err());
    let mut changed = golf_render::encode_png(2, 1, &[99; 8]).expect("new pixels");
    let pos = changed.len() - 12;
    changed.splice(pos..pos, picked[record].iter().copied());
    assert!(
        extract(&changed)
            .expect_err("different image")
            .to_string()
            .contains("changed")
    );
    assert!(strip(&mut picked).expect("strip"));
    assert_eq!(picked, png);
    assert!(!strip(&mut picked).expect("already stripped"));
}
