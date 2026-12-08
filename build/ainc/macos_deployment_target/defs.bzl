# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The minimum macOS version a target supports, as a constraint.

A target that needs a newer minimum adds its constraint value as a modifier, for example
`modifiers = ["oss//build/ainc/macos_deployment_target:13.0"]`, or a transition sets it. Targets
with different minimums can build together; their dependencies build once for each minimum.
"""

MACOS_DEPLOYMENT_TARGETS = ["11.0", "12.0", "13.0", "14.0", "15.0", "26.0"]

DEFAULT_MACOS_DEPLOYMENT_TARGET = "11.0"

MACOS_DEPLOYMENT_TARGET_SETTING = "oss//build/ainc/macos_deployment_target:macos_deployment_target"

def macos_deployment_target_value(version: str) -> str:
    return "oss//build/ainc/macos_deployment_target:" + version

def macos_deployment_target():
    """The selected minimum macOS version, as a string such as "11.0"."""
    return select({macos_deployment_target_value(v): v for v in MACOS_DEPLOYMENT_TARGETS} | {
        "DEFAULT": DEFAULT_MACOS_DEPLOYMENT_TARGET,
    })
