# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//:paths.bzl", "paths")
load("@prelude//utils:buckconfig.bzl", "read_string")
load(":license.bzl", "needs_msvc_license")

def _transition_to_windows(platform: PlatformInfo, refs: struct) -> PlatformInfo:
    mode = refs.mode[ConstraintSettingInfo]

    # Ignore the incoming platform, except for mode.
    constraints = {}
    if mode.label in platform.configuration.constraints:
        constraints[mode.label] = platform.configuration.constraints[mode.label]
    constraints[refs.os[ConstraintSettingInfo].label] = refs.os_windows[ConstraintValueInfo]
    constraints[refs.cpu[ConstraintSettingInfo].label] = refs.cpu_x86_64[ConstraintValueInfo]
    constraints[refs.abi[ConstraintSettingInfo].label] = refs.abi_msvc[ConstraintValueInfo]

    return PlatformInfo(
        label = "windows-x86_64-msvc",
        configuration = ConfigurationInfo(
            constraints = constraints,
            values = platform.configuration.values,
        ),
    )

transition_to_windows = transition(
    impl = _transition_to_windows,
    refs = {
        "abi": "config//abi/constraints:abi",
        "abi_msvc": "config//abi/constraints:msvc",
        "cpu": "config//cpu/constraints:cpu",
        "cpu_x86_64": "config//cpu/constraints:x86_64",
        "mode": "oss//build/ainc/mode/constraints:mode",
        "os": "config//os/constraints:os",
        "os_windows": "config//os/constraints:windows",
    },
)

# Each run gets its own Wine prefix and HOME. The kmart env has no HOME or TMPDIR,
# so mktemp falls back to /tmp, which wineserver needs for its socket anyway.
# wineserver outlives wine by a few seconds unless it is stopped.
_RUNNER = """\
#!/bin/sh
set -u
dir="$(mktemp -d)"
export HOME="$dir" WINEPREFIX="$dir/prefix"
export WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
"{wine}" "$@"
status=$?
"{wineserver}" -k 2>/dev/null
rm -rf "$dir"
exit $status
"""

def _wine_test_impl(ctx: AnalysisContext) -> list[Provider]:
    if ctx.label.package != "build/windows" and not ctx.label.package.startswith("build/windows/"):
        fail("Wine tests must live under oss/build/windows")
    wine = ctx.attrs._wine
    if not wine:
        fail("[kmart_wine] wine is not set in buckconfig")
    runner = ctx.actions.write(
        "wine_runner.sh",
        _RUNNER.format(
            wine = wine,
            wineserver = paths.join(paths.dirname(wine), "wineserver"),
        ),
        is_executable = True,
    )

    test = ctx.attrs.test
    if ExternalRunnerTestInfo in test:
        # The wrapped test's own command, without the env wrapper that its RunInfo
        # adds, because that wrapper is a Linux program.
        exe = cmd_args(test[ExternalRunnerTestInfo].command)
        env = test[ExternalRunnerTestInfo].env | ctx.attrs.env
    else:
        exe = cmd_args(test[RunInfo])
        env = ctx.attrs.env
    command = cmd_args(runner, exe, ctx.attrs.args)

    return [
        DefaultInfo(default_output = runner),
        RunInfo(args = command),
        ExternalRunnerTestInfo(
            type = "custom",
            # Build Windows binaries on kmart, but run Wine in the Windows job image.
            default_executor = CommandExecutorConfig(local_enabled = True, remote_enabled = False),
            command = [command],
            env = env,
            labels = ctx.attrs.labels,
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

# Runs a Windows test or binary under Wine. `test` is built for x86_64-pc-windows-msvc
# whatever the platform of this target.
_wine_test = rule(
    impl = _wine_test_impl,
    attrs = {
        "args": attrs.list(attrs.arg(), default = []),
        "env": attrs.dict(attrs.string(), attrs.arg(), default = {}),
        "labels": attrs.list(attrs.string(), default = []),
        "test": attrs.transition_dep(cfg = transition_to_windows, providers = [RunInfo]),
        "_wine": attrs.string(default = read_string("kmart_wine", "wine", root_cell = True, default = "")),
    },
)

# Keep the label on the target itself so CI can exclude Wine tests before building them.
def wine_test(name, labels = [], target_compatible_with = [], **kwargs):
    _wine_test(
        name = name,
        labels = ["wine"] + labels,
        target_compatible_with = target_compatible_with + needs_msvc_license(),
        **kwargs
    )
