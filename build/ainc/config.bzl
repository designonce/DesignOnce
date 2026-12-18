# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//utils/buckconfig.bzl", "read_bool")
load("@prelude//utils/selects.bzl", "selects")

_incremental_enabled_cfg = read_bool("ainc", "rust_incremental_enabled", default = False, root_cell = True)

def _incremental_enabled(is_test: bool = False) -> bool:
    """
    whether to enable incremental builds for our local code (does not apply to third party)
    this could be a config_setting & modifier, but that would mean enabling/disabling would use different builds of every 3rd party dependency.
    if we only use this locally, it's ok to mix incremental and non-incremental builds done with/without -cainc.rust_incremental_enabled=true/false flag.

    To enable:
        - add

              [ainc]
              rust_incremental_enabled = true

          to your .buckconfig.local

        - In a package you want to be incremental, like oss/golf/PACKAGE:

              write_package_value("ainc.rust_incremental_enabled", True, overwrite = True)
    """
    return _incremental_enabled_cfg and (read_package_value("ainc.rust_incremental_enabled") or is_test)

wasm_debuginfo_third_party = select({
    "config//cpu:wasm32": select({
        "oss//build/ainc/mode:debug": ["-Cdebuginfo=line-tables-only"],
        "oss//build/ainc/mode:release": ["-Cdebuginfo=none"],
        "oss//build/ainc/mode:test": ["-Cdebuginfo=none"],
    }),
    "DEFAULT": [],
})

wasm_debuginfo_ours = select({
    "config//cpu:wasm32": select({
        "oss//build/ainc/mode:debug": ["-Cdebuginfo=line-tables-only"],
        "oss//build/ainc/mode:release": ["-Cdebuginfo=line-tables-only"],
        "oss//build/ainc/mode:test": ["-Cdebuginfo=line-tables-only"],
    }),
    "DEFAULT": [],
})

# bevy_ecs's `track_change_detection`, which makes `DetectChanges::changed_by()` available: every
# component and resource write in the process stores the `&'static Location` of its caller, so a
# system can name the code that last wrote a value instead of only the entity holding it. That cost
# is paid by every write whether or not anything reads the location, so release builds go without.
#
# `build_defs:cargo_package.bzl` puts the feature on the third_party bevy_ecs target.
track_change_detection = select({
    "oss//build/ainc/mode:release": [],
    "DEFAULT": ["track_change_detection"],
})

# The same switch as `--cfg` for our own crates, applied by `build_defs:rust_library.bzl`, so
# `#[cfg(track_change_detection)]` code compiles exactly when the bevy_ecs feature is enabled.
track_change_detection_cfgs = selects.apply(
    track_change_detection,
    lambda features: ["--cfg={}".format(feature) for feature in features],
)

rust_config = struct(
    # optimize all dependencies all the time
    dep_opt_level_args = select({
        "oss//build/ainc/mode:debug": ["-Copt-level=1", "-Cdebuginfo=1", "-Cdebug-assertions=true", "-Cforce-frame-pointers=yes"],
        "oss//build/ainc/mode:release": ["-Copt-level=3", "-Cdebug-assertions=false", "-Cforce-frame-pointers=yes"],
        "oss//build/ainc/mode:test": ["-Copt-level=3", "-Cdebug-assertions=true", "-Cforce-frame-pointers=yes"],
        "DEFAULT": [],
    }) + wasm_debuginfo_third_party,

    # ours -- only sometimes
    opt_level_args = select({
        "oss//build/ainc/mode:debug": ["-Cdebug-assertions=true", "-Cforce-frame-pointers=yes"],
        "oss//build/ainc/mode:release": ["-Copt-level=3", "-Cdebuginfo=1", "-Cdebug-assertions=false", "-Cforce-frame-pointers=yes"],
        # Linux CI needs file and line numbers for backtraces. Omit the extra DWARF
        # records carried in each crate archive. Leave release profiling unchanged.
        "oss//build/ainc/mode:test": ["-Copt-level=3"] + select({
            "config//os:linux": ["-Cdebuginfo=line-tables-only"],
            "DEFAULT": ["-Cdebuginfo=1"],
        }) + ["-Cdebug-assertions=true", "-Cforce-frame-pointers=yes"],
        "DEFAULT": [],
    }) + wasm_debuginfo_ours,
    incremental_enabled = _incremental_enabled,
    # Overrides -Copt-level=3 for cold / glue crates on wasm32 release builds without affecting
    # native builds or hot geometry crates.
    wasm_opt_z_args = select({
        "config//cpu:wasm32": select({
            "oss//build/ainc/mode:release": ["-Copt-level=z"],
            "DEFAULT": [],
        }),
        "DEFAULT": [],
    }),
)
