# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/toolchains:apple_sdk.bzl", "AppleSdkToolchainInfo")
load(":darling_test.bzl", "CROSS_TEST_DEPLOYMENT_TARGET", "transition_to_macos", "transition_to_macos_arm64", "transition_to_macos_arm64_newer")

def _macos_cross_test_impl(ctx: AnalysisContext) -> list[Provider]:
    return [
        DefaultInfo(),
        ExternalRunnerTestInfo(
            type = "custom",
            command = [ctx.attrs._runner[RunInfo]],
            env = {
                "MACOS_DEPLOYMENT_TARGET": ctx.attrs._sdk[AppleSdkToolchainInfo].deployment_target,
                "MACOS_NEWER_DEPLOYMENT_TARGET": CROSS_TEST_DEPLOYMENT_TARGET,
                "MACOS_SDK_VERSION": ctx.attrs._sdk[AppleSdkToolchainInfo].version,
                "HELLO_X86_64": ctx.attrs.hello_x86_64[DefaultInfo].default_outputs[0],
                "HELLO_ARM64": ctx.attrs.hello_arm64[DefaultInfo].default_outputs[0],
                "HEADERS_X86_64": ctx.attrs.headers_x86_64[DefaultInfo].default_outputs[0],
                "HEADERS_ARM64": ctx.attrs.headers_arm64[DefaultInfo].default_outputs[0],
                "HELLO_ARM64_NEWER": ctx.attrs.hello_arm64_newer[DefaultInfo].default_outputs[0],
                "HEADERS_ARM64_NEWER": ctx.attrs.headers_arm64_newer[DefaultInfo].default_outputs[0],
            },
            labels = [],
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

macos_cross_test = rule(
    impl = _macos_cross_test_impl,
    attrs = {
        "hello_x86_64": attrs.transition_dep(cfg = transition_to_macos),
        "hello_arm64": attrs.transition_dep(cfg = transition_to_macos_arm64),
        "headers_x86_64": attrs.transition_dep(cfg = transition_to_macos),
        "headers_arm64": attrs.transition_dep(cfg = transition_to_macos_arm64),
        # The arm64 executables again, built in the same build with a newer minimum macOS version.
        "hello_arm64_newer": attrs.transition_dep(cfg = transition_to_macos_arm64_newer),
        "headers_arm64_newer": attrs.transition_dep(cfg = transition_to_macos_arm64_newer),
        "_runner": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/macos:cross-test-runner")),
        "_sdk": attrs.toolchain_dep(providers = [AppleSdkToolchainInfo], default = "toolchains//:apple-sdk"),
    },
)
