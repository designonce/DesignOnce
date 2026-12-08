# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs a Rust test or binary as wasm32-wasip1 and as wasm32-wasip2 with wasmtime, so that
# `buck2 test` and `buck2 run` work on it:
#
#   load("@oss//build/ainc/build_defs/wasi:defs.bzl", "wasi_test")
#
#   rust_test(name = "test-foo", ...)
#   wasi_test(name = "test-foo-wasi", test = ":test-foo")
#
# This defines `test-foo-wasi-p1` and `test-foo-wasi-p2`; `versions = ["p2"]` defines only the
# second. Each builds `test` through `oss//build/ainc/build_defs/wasi:wasm32-wasip<N>`, a
# `wasi_platform`: its own configuration with the CPU, OS and WASI version replaced, so modifiers
# such as `-m release` still apply. `test-foo` itself stays a native test. wasip1 builds a core
# wasm module, and wasip2 a component.
#
# The program sees the current folder (for tests, the project root) as `.`, and the environment of
# the wrapped test and of `env`. Both targets abort on panic, so the first failing test of a
# libtest harness stops the run.

load("@oss//build/ainc/toolchains:wasm.bzl", "kmart_wasm")
load("@prelude//cfg/modifier:name.bzl", "cfg_name")

def _wasi_platform_impl(ctx: AnalysisContext) -> list[Provider]:
    values = [value[ConstraintValueInfo] for value in ctx.attrs.values]

    def transition(platform: PlatformInfo) -> PlatformInfo:
        """The incoming configuration, with `values` in place of those of their settings."""
        constraints = dict(platform.configuration.constraints)
        for value in values:
            constraints[value.setting.label] = value
        configuration = ConfigurationInfo(constraints = constraints, values = platform.configuration.values)
        return PlatformInfo(label = cfg_name(configuration), configuration = configuration)

    return [DefaultInfo(), TransitionInfo(impl = transition)]

wasi_platform = rule(
    impl = _wasi_platform_impl,
    attrs = {
        "values": attrs.list(attrs.dep(providers = [ConstraintValueInfo]), doc = "The constraint values to set."),
    },
    is_configuration_rule = True,
)

def _wasi_test_impl(ctx: AnalysisContext) -> list[Provider]:
    test = ctx.attrs.test
    if ExternalRunnerTestInfo in test:
        test_info = test[ExternalRunnerTestInfo]

        # The wrapped test's own command, without the env wrapper that its RunInfo adds: that
        # wrapper sets the environment of wasmtime, not of the program.
        wasm = cmd_args(test_info.command)
        env = test_info.env | ctx.attrs.env
        if test_info.test_type == "rust":
            # The prelude builds Rust tests with `-Zpanic-abort-tests` for a target that aborts
            # on panic, so libtest would start each test in a new process, which WASI cannot do.
            # Run them in this process instead, as the prelude does under Miri. The option is
            # unstable, and libtest accepts it only with RUSTC_BOOTSTRAP set.
            wasm.add("-Zunstable-options", "--force-run-in-process")
            env = {"RUSTC_BOOTSTRAP": "1"} | env
    else:
        wasm = cmd_args(test[RunInfo])
        env = ctx.attrs.env

    command = cmd_args(
        kmart_wasm.wasmtime,
        "run",
        # Compiled code is not cached in $HOME, which remote workers do not keep.
        "-Ccache=n",
        "--dir=.",
        [cmd_args("--env=", k, "=", v, delimiter = "") for k, v in env.items()],
        wasm,
        ctx.attrs.args,
    )

    return [
        DefaultInfo(default_outputs = test[DefaultInfo].default_outputs),
        RunInfo(args = command),
        ExternalRunnerTestInfo(
            type = "custom",
            command = [command],
            labels = ctx.attrs.labels,
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

def _wasi_test_attrs(version: str) -> dict[str, Attr]:
    return {
        "args": attrs.list(attrs.arg(), default = []),
        "env": attrs.dict(attrs.string(), attrs.arg(), default = {}),
        "labels": attrs.list(attrs.string(), default = []),
        "test": attrs.transition_dep(
            cfg = "oss//build/ainc/build_defs/wasi:wasm32-wasi" + version,
            providers = [RunInfo],
        ),
    }

# A transition is fixed per attribute, so each WASI version has its own rule.
wasi_p1_test = rule(impl = _wasi_test_impl, attrs = _wasi_test_attrs("p1"))
wasi_p2_test = rule(impl = _wasi_test_impl, attrs = _wasi_test_attrs("p2"))

_WASI_TEST_RULES = {"p1": wasi_p1_test, "p2": wasi_p2_test}

def wasi_test(name: str, versions: list[str] = ["p1", "p2"], labels: list[str] = [], **kwargs):
    """`<name>-<version>` for each of `versions`; `kwargs` are the attributes of each"""
    for version in versions:
        _WASI_TEST_RULES[version](name = name + "-" + version, labels = ["wasi"] + labels, **kwargs)
