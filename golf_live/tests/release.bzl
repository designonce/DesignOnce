# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Use the same Linux release configuration for the distribution and its wheels."""

load("@prelude//cfg/modifier:name.bzl", "cfg_name")

def _release(platform: PlatformInfo, refs: struct) -> PlatformInfo:
    # Buck includes the platform label in the configuration identity. Using the platform
    # target's name here would rebuild the same crates under the wheel transition's label.
    cfg = refs.release[PlatformInfo].configuration
    return PlatformInfo(label = cfg_name(cfg), configuration = cfg)

_release_cfg = transition(
    impl = _release,
    refs = {"release": "oss//golf_live/tests:linux-release-platform"},
)

release_alias = rule(
    impl = lambda ctx: ctx.attrs.actual.providers,
    attrs = {"actual": attrs.transition_dep(cfg = _release_cfg)},
)
