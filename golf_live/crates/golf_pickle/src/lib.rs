/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Build-specific, zstd-compressed frames for the private Python model cache.

use std::fs;
use std::io;
use std::io::Read;
use std::path::Path;

use sha2::Digest;

const ID_LEN: usize = 32;
pub const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024 * 1024;
const WINDOW_LOG: u32 = 27;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A distributed extension uses the same id as its CLI. A loose extension identifies its own binary.
pub fn extension_id(path: &Path) -> io::Result<String> {
    if let Some(python) = path.parent()
        && python.ends_with("python")
        && let Some(distribution) = python.parent()
    {
        match fs::read_to_string(distribution.join("build-id")) {
            Ok(text) => {
                let id = text.trim();
                if id.len() != ID_LEN
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    return Err(invalid("Invalid Golf distribution build id"));
                }
                return Ok(id.to_owned());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let mut hash = sha2::Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize())[..ID_LEN].to_owned())
}

pub fn compress(snapshot: &[u8], build: &str) -> io::Result<Vec<u8>> {
    if build.len() != ID_LEN || snapshot.len() > MAX_FRAME_BYTES {
        return Err(invalid(
            "Invalid Golf pickle build id or snapshot exceeds 2 GiB",
        ));
    }
    let mut bytes = build.as_bytes().to_vec();
    let mut encoder = zstd::stream::write::Encoder::new(&mut bytes, 1)?;
    encoder.set_pledged_src_size(Some(snapshot.len() as u64))?;
    io::Write::write_all(&mut encoder, snapshot)?;
    encoder.finish()?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(invalid("Compressed Golf snapshot exceeds 2 GiB"));
    }
    Ok(bytes)
}

pub fn decompress(bytes: &[u8], build: &str) -> io::Result<Vec<u8>> {
    if !bytes.starts_with(build.as_bytes()) || build.len() != ID_LEN {
        return Err(invalid(
            "Incompatible Golf pickle build. Rebuild the model.",
        ));
    }
    let frame = &bytes[ID_LEN..];
    if bytes.len() > MAX_FRAME_BYTES
        || zstd::zstd_safe::find_frame_compressed_size(frame).ok() != Some(frame.len())
    {
        return Err(invalid("Invalid Golf snapshot frame"));
    }
    let size = zstd::decompressed_size(frame)
        .filter(|&size| size <= MAX_FRAME_BYTES as u64)
        .ok_or_else(|| invalid("Unknown Golf snapshot size or snapshot exceeds 2 GiB"))?;
    let mut decoder = zstd::stream::read::Decoder::new(frame)?;
    decoder.window_log_max(WINDOW_LOG)?;
    let mut out = Vec::new();
    let mut chunk = [0; 32 * 1024];
    loop {
        let count = decoder.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        if (out.len() + count) as u64 > size {
            return Err(invalid("Invalid Golf snapshot size"));
        }
        out.try_reserve(count).map_err(io::Error::other)?;
        out.extend_from_slice(&chunk[..count]);
    }
    if out.len() as u64 != size {
        return Err(invalid("Truncated Golf snapshot"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_require_the_writing_build_and_exactly_one_stream() -> io::Result<()> {
        let build = "0123456789abcdef0123456789abcdef";
        let mut bytes = compress(b"warm geometry", build)?;
        assert_eq!(decompress(&bytes, build)?, b"warm geometry");
        assert!(decompress(&bytes, "1123456789abcdef0123456789abcdef").is_err());
        bytes.extend_from_within(ID_LEN..);
        assert!(decompress(&bytes, build).is_err());
        Ok(())
    }
}
