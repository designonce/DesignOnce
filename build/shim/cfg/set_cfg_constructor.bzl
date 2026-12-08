# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under both the MIT license found in the
# LICENSE-MIT file in the root directory of this source tree and the Apache
# License, Version 2.0 found in the LICENSE-APACHE file in the root directory
# of this source tree.

load("@prelude//cfg/modifier:cfg_constructor.bzl", "cfg_constructor_post_constraint_analysis", "cfg_constructor_pre_constraint_analysis")

MODIFIER_METADATA_KEY = "buck.cfg_modifiers"

# This gives us: buck2 build ... -m release
_ALIASES = struct(
    debug = "oss//build/ainc/mode:debug",
    release = "oss//build/ainc/mode:release",
    test = "oss//build/ainc/mode:test",
    incrsan = "oss//build/ainc/incrsan:enabled",
    nightly = "oss//build/ainc/rust_channel:nightly",
    # an alias can stand for several modifiers
    wasm32 = ["prelude//cpu:wasm32", "prelude//os:none"],
    # x86_64-pc-windows-msvc, cross compiled with oss//build/ainc/toolchains:cxx_windows.bzl
    windows = ["prelude//os:windows", "prelude//cpu:x86_64", "prelude//abi:msvc"],
)

def set_cfg_constructor():
    # This is to be buck1-proof.
    set_cfg_constructor_func = getattr(native, "set_cfg_constructor", None)
    if set_cfg_constructor_func:
        set_cfg_constructor_func(
            stage0 = cfg_constructor_pre_constraint_analysis,
            stage1 = cfg_constructor_post_constraint_analysis,
            key = MODIFIER_METADATA_KEY,
            aliases = _ALIASES,
            extra_data = struct(),
        )
