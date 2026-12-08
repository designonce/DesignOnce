# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/macos_deployment_target:defs.bzl", "MACOS_DEPLOYMENT_TARGET_SETTING", "macos_deployment_target_value")
load("@prelude//utils:buckconfig.bzl", "read_string")

def _transition_to_macos(platform: PlatformInfo, refs: struct) -> PlatformInfo:
    constraints = {}

    # Keep the build mode and the minimum macOS version; replace the rest.
    for setting in [refs.mode, refs.deployment_target]:
        label = setting[ConstraintSettingInfo].label
        if label in platform.configuration.constraints:
            constraints[label] = platform.configuration.constraints[label]
    constraints[refs.os[ConstraintSettingInfo].label] = refs.os_macos[ConstraintValueInfo]
    constraints[refs.cpu[ConstraintSettingInfo].label] = refs.cpu_value[ConstraintValueInfo]
    platform_label = str(refs.cpu_value[ConstraintValueInfo].label)
    deployment_target_value = getattr(refs, "deployment_target_value", None)
    if deployment_target_value:
        value = deployment_target_value[ConstraintValueInfo]
        constraints[refs.deployment_target[ConstraintSettingInfo].label] = value
        platform_label += "_" + str(value.label)
    return PlatformInfo(
        label = platform_label,
        configuration = ConfigurationInfo(constraints = constraints, values = platform.configuration.values),
    )

_MACOS_REFS = {
    "cpu": "config//cpu/constraints:cpu",
    "deployment_target": MACOS_DEPLOYMENT_TARGET_SETTING,
    "mode": "oss//build/ainc/mode/constraints:mode",
    "os": "config//os/constraints:os",
    "os_macos": "config//os/constraints:macos",
}

transition_to_macos = transition(
    impl = _transition_to_macos,
    refs = _MACOS_REFS | {"cpu_value": "config//cpu/constraints:x86_64"},
)

transition_to_macos_arm64 = transition(
    impl = _transition_to_macos,
    refs = _MACOS_REFS | {"cpu_value": "config//cpu/constraints:arm64"},
)

# A second minimum macOS version, which oss//build/macos:cross_test builds alongside the default.
CROSS_TEST_DEPLOYMENT_TARGET = "13.0"

transition_to_macos_arm64_newer = transition(
    impl = _transition_to_macos,
    refs = _MACOS_REFS | {
        "cpu_value": "config//cpu/constraints:arm64",
        "deployment_target_value": macos_deployment_target_value(CROSS_TEST_DEPLOYMENT_TARGET),
    },
)

def _darling_test_impl(ctx: AnalysisContext) -> list[Provider]:
    if ctx.label.package != "build/macos" and not ctx.label.package.startswith("build/macos/"):
        fail("Darling tests must live under oss/build/macos")
    if not ctx.attrs.darling:
        fail("[kmart_darling] darling is not set in .buckconfig.local")
    test = ctx.attrs.test
    if ExternalRunnerTestInfo in test:
        exe = cmd_args(test[ExternalRunnerTestInfo].command)
        env = test[ExternalRunnerTestInfo].env | ctx.attrs.env
    else:
        exe = cmd_args(test[RunInfo])
        env = ctx.attrs.env
    command = cmd_args(ctx.attrs._runner[RunInfo], ctx.attrs.mode, ctx.attrs.darling, exe, ctx.attrs.args)
    return [
        DefaultInfo(),
        RunInfo(args = command),
        ExternalRunnerTestInfo(
            type = "custom",
            command = [command],
            env = env,
            labels = ctx.attrs.labels,
            default_executor = CommandExecutorConfig(local_enabled = True, remote_enabled = False),
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

_darling_test = rule(
    impl = _darling_test_impl,
    attrs = {
        "args": attrs.list(attrs.arg(), default = []),
        "env": attrs.dict(attrs.string(), attrs.arg(), default = {}),
        "labels": attrs.list(attrs.string(), default = []),
        "test": attrs.transition_dep(cfg = transition_to_macos, providers = [RunInfo]),
        "darling": attrs.string(default = read_string("kmart_darling", "darling", root_cell = True, default = "")),
        "mode": attrs.enum(["shell", "standalone"], default = read_string("kmart_darling", "mode", root_cell = True, default = "shell")),
        "_runner": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/macos:run-darling")),
    },
)

def darling_test(name, labels = [], **kwargs):
    _darling_test(name = name, labels = ["darling"] + labels, **kwargs)
