/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use miniz_oxide::inflate::DecompressError;
use miniz_oxide::inflate::TINFLStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wrapper {
    /// Raw deflate, as in a ZIP record.
    Raw,
    /// Deflate with the two-byte zlib header and Adler-32 trailer.
    Zlib,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum InflateError {
    #[error("the deflate data is invalid")]
    Invalid,
    #[error("the deflate data ends early")]
    Truncated,
    #[error("the zlib checksum does not match")]
    Checksum,
    #[error("it inflates to more than the stated {0} bytes")]
    TooLong(usize),
    #[error("it inflates to {got} bytes, not the stated {stated}")]
    TooShort { got: usize, stated: usize },
}

/// Inflates `input`, which must give exactly `size` bytes. Never allocates
/// more than `size + 1` bytes, nor more than twice the input.
pub(crate) fn inflate(
    input: &[u8],
    wrapper: Wrapper,
    size: usize,
) -> Result<Vec<u8>, InflateError> {
    let limit = size.saturating_add(1);
    let result = match wrapper {
        Wrapper::Raw => miniz_oxide::inflate::decompress_to_vec_with_limit(input, limit),
        Wrapper::Zlib => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(input, limit),
    };
    let output = result.map_err(|DecompressError { status, .. }| match status {
        TINFLStatus::HasMoreOutput => InflateError::TooLong(size),
        TINFLStatus::NeedsMoreInput | TINFLStatus::FailedCannotMakeProgress => {
            InflateError::Truncated
        }
        TINFLStatus::Adler32Mismatch => InflateError::Checksum,
        _ => InflateError::Invalid,
    })?;
    match output.len() {
        got if got == size => Ok(output),
        got if got > size => Err(InflateError::TooLong(size)),
        got => Err(InflateError::TooShort { got, stated: size }),
    }
}

/// Inflates the stream at the start of `input`, which may be followed by other
/// bytes, to at most `limit` bytes.
pub(crate) fn inflate_to_end(
    input: &[u8],
    wrapper: Wrapper,
    limit: usize,
) -> Result<Vec<u8>, InflateError> {
    let result = match wrapper {
        Wrapper::Raw => miniz_oxide::inflate::decompress_to_vec_with_limit(input, limit),
        Wrapper::Zlib => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(input, limit),
    };
    result.map_err(|DecompressError { status, .. }| match status {
        TINFLStatus::HasMoreOutput => InflateError::TooLong(limit),
        TINFLStatus::NeedsMoreInput | TINFLStatus::FailedCannotMakeProgress => {
            InflateError::Truncated
        }
        TINFLStatus::Adler32Mismatch => InflateError::Checksum,
        _ => InflateError::Invalid,
    })
}

/// The first bytes `input` inflates to, at most `len`; empty when it does not
/// start as valid deflate data.
pub(crate) fn head(input: &[u8], wrapper: Wrapper, len: usize) -> Vec<u8> {
    let result = match wrapper {
        Wrapper::Raw => miniz_oxide::inflate::decompress_to_vec_with_limit(input, len),
        Wrapper::Zlib => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(input, len),
    };
    match result {
        Ok(output) => output,
        Err(DecompressError { status, output }) => match status {
            TINFLStatus::HasMoreOutput
            | TINFLStatus::NeedsMoreInput
            | TINFLStatus::FailedCannotMakeProgress => output,
            _ => Vec::new(),
        },
    }
}

#[cfg(test)]
fn deflate(bytes: &[u8], wrapper: Wrapper) -> Vec<u8> {
    match wrapper {
        Wrapper::Raw => miniz_oxide::deflate::compress_to_vec(bytes, 6),
        Wrapper::Zlib => miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_inflates_only_to_its_stated_size() {
        let text = b"TRANSMIT FILE ".repeat(50);
        for wrapper in [Wrapper::Raw, Wrapper::Zlib] {
            let packed = deflate(&text, wrapper);
            assert_eq!(inflate(&packed, wrapper, text.len()), Ok(text.clone()));
            assert_eq!(
                inflate(&packed, wrapper, text.len() - 1),
                Err(InflateError::TooLong(text.len() - 1))
            );
            assert_eq!(
                inflate(&packed, wrapper, text.len() + 1),
                Err(InflateError::TooShort {
                    got: text.len(),
                    stated: text.len() + 1
                })
            );
            assert_eq!(
                inflate(&packed[..packed.len() / 2], wrapper, text.len()),
                Err(InflateError::Truncated)
            );
        }
    }
}
