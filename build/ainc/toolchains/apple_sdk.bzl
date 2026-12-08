# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//utils:buckconfig.bzl", "read_string")

AppleSdkToolchainInfo = provider(fields = {
    "sdk_root": str,
    "version": str,
    "deployment_target": str,
    "developer_dir": str,
    # Each tool supplies its own runnable command, including any Darling wrapper.
    "tools": dict[str, RunInfo],
})

def _apple_sdk_toolchain_impl(ctx: AnalysisContext) -> list[Provider]:
    if not ctx.attrs.sdk_root:
        fail(
            "[kmart_apple_sdk] sdk_root is missing. macOS builds need Apple's macOS SDK, which is " +
            "under Apple's Xcode and Apple SDKs Agreement (use only on Apple-branded computers). " +
            "To accept it, set ACCEPT_APPLE_SDK_LICENSE=1 and enter the Nix dev shell at the " +
            "repository root with --impure: see build/macos/README.md.",
        )
    return [
        DefaultInfo(),
        AppleSdkToolchainInfo(
            sdk_root = ctx.attrs.sdk_root,
            version = ctx.attrs.version,
            deployment_target = ctx.attrs.deployment_target,
            developer_dir = ctx.attrs.developer_dir,
            tools = {name: dep[RunInfo] for name, dep in ctx.attrs.tools.items()},
        ),
    ]

apple_sdk_toolchain = rule(
    impl = _apple_sdk_toolchain_impl,
    attrs = {
        "sdk_root": attrs.string(default = read_string("kmart_apple_sdk", "sdk_root", root_cell = True, default = "")),
        "version": attrs.string(default = read_string("kmart_apple_sdk", "version", root_cell = True, default = "")),
        # The minimum macOS version: a select on oss//build/ainc/macos_deployment_target.
        "deployment_target": attrs.string(),
        "developer_dir": attrs.string(default = read_string("kmart_apple_sdk", "developer_dir", root_cell = True, default = "")),
        "tools": attrs.dict(attrs.string(), attrs.exec_dep(providers = [RunInfo]), default = {}),
    },
    is_toolchain_rule = True,
)
