# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Targets that build for Windows need the MSVC CRT and the Windows SDK, which xwin downloads only
# after the user accepts Microsoft's licence (`[licenses] accept_msvc_license = true`, see
# README.md). Without it they require a constraint no platform has, so `//...` skips them instead
# of failing in the download.
def needs_msvc_license() -> list[str]:
    accepted = read_root_config("licenses", "accept_msvc_license", "false").lower() in ("true", "1", "yes")
    return [] if accepted else ["oss//build/windows:msvc_license_accepted"]
