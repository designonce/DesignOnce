/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! golf's build id: the `build-id` file of a distribution, which identifies its executable, native
//! extension, worker sources and protocol version.

use std::sync::LazyLock;

use golf_live_protocol::PROTOCOL_VERSION;

/// Hex digits in an id.
const LENGTH: usize = 32;

/// This executable's build id, from `build-id` in the folder above its own. `None` where there is
/// none, as in a Cargo build. The file is read on the first call.
pub fn own() -> Option<&'static str> {
    static OWN: LazyLock<Option<String>> = LazyLock::new(|| {
        let exe = std::env::current_exe().ok()?;
        let file = exe.parent()?.parent()?.join("build-id");
        parse(&std::fs::read_to_string(file).ok()?)
    });
    OWN.as_deref()
}

/// An id as the worker or a `build-id` file gives it: 32 lowercase hex digits.
pub fn channel() -> Option<&'static str> {
    static CHANNEL: LazyLock<Option<String>> = LazyLock::new(|| {
        let exe = std::env::current_exe().ok()?;
        let file = exe.parent()?.parent()?.join("channel");
        parse_channel(&std::fs::read_to_string(file).ok()?)
    });
    CHANNEL.as_deref()
}

fn parse_channel(text: &str) -> Option<String> {
    let name = text.trim_end_matches(['\r', '\n']);
    let valid_branch = name.strip_prefix("branch-").is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    });
    (matches!(name, "full" | "nightly" | "dev") || valid_branch).then(|| name.to_owned())
}

pub fn parse(text: &str) -> Option<String> {
    let id = text.trim();
    (id.len() == LENGTH && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| id.to_owned())
}

pub fn version_line() -> &'static str {
    static LINE: LazyLock<String> = LazyLock::new(|| {
        let build = own().unwrap_or("none");
        let channel = channel().unwrap_or("unknown");
        format!(
            "{} (build {build}, protocol {PROTOCOL_VERSION}, channel {channel})",
            env!("CARGO_PKG_VERSION")
        )
    });
    &LINE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_channels() {
        for name in ["full", "nightly", "dev", "branch-feature-foo"] {
            assert_eq!(parse_channel(&format!("{name}\n")).as_deref(), Some(name));
        }
        for name in [
            "",
            "branch-",
            "branch-feature/foo",
            "full extra",
            "full\nnightly",
        ] {
            assert_eq!(parse_channel(name), None);
        }
    }

    #[test]
    fn version_line_contains_channel_and_protocol() {
        assert_eq!(
            version_line(),
            format!(
                "{} (build {}, protocol {PROTOCOL_VERSION}, channel {})",
                env!("CARGO_PKG_VERSION"),
                own().unwrap_or("none"),
                channel().unwrap_or("unknown")
            )
        );
    }

    #[test]
    fn parse_takes_only_an_id() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(parse(&format!("{id}\n")).as_deref(), Some(id));
        assert_eq!(parse(&id.to_uppercase()), None);
        assert_eq!(parse(&id[1..]), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse(&format!("{id}0")), None);
    }
}
