# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//platforms:defs.bzl", "host_configuration")
load("@prelude//rust:cargo_package.bzl", "DEFAULT_REINDEER_PLATFORMS", "set_reindeer_platforms")
load("@prelude//rust:with_workspace.bzl", "with_rust_workspace")
load("@shim//cfg:set_cfg_constructor.bzl", "set_cfg_constructor")

_OSS_REPO = read_root_config("ainc", "oss_repo", "false") == "true"

def root_cfg_modifiers(public_repo_only: bool = False) -> list[str]:
    """The modifiers the repository root PACKAGE passes to `set_cfg_modifiers`. The prelude's
    `set_cfg_modifiers` must be called from the PACKAGE file itself, so `root_package` cannot call
    it. `public_repo_only` is as for `root_package`.
    """
    if public_repo_only and not _OSS_REPO:
        return []
    return [
        # default is debug mode.
        # override with --modifier oss//build/ainc/mode:release (shorter: -m release)
        # or -m test for release optimization with debug assertions.
        "oss//build/ainc/mode:debug",
        # build for the host; override with modifiers, e.g. -m wasm32
        host_configuration.cpu,
        host_configuration.os,
    ]

def root_package(rust_workspace: list[str], public_repo_only: bool = False):
    """The calls the repository root PACKAGE makes, in both repos. oss/PACKAGE is the public repo's
    root PACKAGE but not the private one's, so it passes `public_repo_only = True`.

    `rust_workspace`: the crates rust-analyzer always loads. Opening a file adds the crates of its
    package.
    """
    if public_repo_only and not _OSS_REPO:
        return

    with_rust_workspace(rust_workspace)

    # This enables the Config Modifiers RFC.
    # Described at
    # https://github.com/facebook/buck2/blob/main/docs/rfcs/cfg-modifiers/api.md
    #
    # This function can only be called from the repository root `PACKAGE` file.
    set_cfg_constructor()

    set_reindeer_platforms(select({
        # Match linux / mac / x86_64 / arm64 etc
        "DEFAULT": DEFAULT_REINDEER_PLATFORMS,
        # Override defaults for os:none
        "prelude//os:none": select({
            "DEFAULT": None,
            "prelude//cpu:wasm32": "wasm32",
        }),
    }))
