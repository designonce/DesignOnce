# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Shared PEP 440 to SemVer conversion for Codex manifests and npm packages."""

import re

VERSION = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:(a|b|rc|\.dev)(0|[1-9]\d*))?$")


def codex_version(version: str) -> str:
    """Codex and npm require SemVer; the wheel uses Python package version syntax."""
    match = VERSION.fullmatch(version)
    if not match:
        raise SystemExit(f"unsupported golf version: {version}")
    major, minor, patch, phase, number = match.groups()
    if phase is None:
        return version
    return f"{major}.{minor}.{patch}-{phase.lstrip('.')}.{number}"
