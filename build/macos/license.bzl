# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Targets that build for macOS need Apple's macOS SDK, which the Nix dev shell downloads only after
# the user accepts Apple's SDK licence (ACCEPT_APPLE_SDK_LICENSE=1, see README.md). Without it they
# require a constraint no platform has, so `//...` skips them instead of failing in analysis.
def needs_apple_sdk_license() -> list[str]:
    return [] if read_root_config("kmart_apple_sdk", "sdk_root", "") else ["oss//build/macos:apple_sdk_license_accepted"]
