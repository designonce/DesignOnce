# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Toolchains for the oci rules (https://github.com/cormacrelf/oci-rules), which look them up at
# toolchains//:oci and toolchains//:tar.

load("@oci//oci:toolchain.bzl", "CraneInfo", "OciToolchainInfo")
load("@oci//tar:toolchain.bzl", "tar_toolchain")

def _host_arch() -> str:
    arch = host_info().arch
    if arch.is_x86_64:
        return "x86_64"
    elif host_info().arch.is_aarch64:
        return "arm64"
    else:
        fail("Unsupported host architecture.")

def _host_os() -> str:
    os = host_info().os
    if os.is_linux:
        return "Linux"
    elif os.is_macos:
        return "Darwin"
    elif os.is_windows:
        return "Windows"
    else:
        fail("Unsupported host os.")

def __kmart_crane_toolchain(ctx: AnalysisContext) -> list[Provider]:
    arch = ctx.attrs.arch or _host_arch()
    os = ctx.attrs.os or _host_os()
    return [
        DefaultInfo(),
        RunInfo(args = cmd_args(ctx.attrs.crane)),
        CraneInfo(
            version = ctx.attrs.crane_version,
            arch = arch,
            os = os,
        ),
    ]

kmart_crane_toolchain = rule(
    impl = __kmart_crane_toolchain,
    attrs = {
        # Now, these *should* just select() on config//os: so we can seamlessly build for arm64, for example,
        # but then images for other platforms would need configuration transitions. Best to just
        # hardcode with _host_os() etc for now.
        "arch": attrs.option(attrs.string(), default = None),
        "crane": attrs.string(),
        "crane_version": attrs.string(),
        "os": attrs.option(attrs.string(), default = None),
    },
    is_toolchain_rule = True,
)

kmart_tar_toolchain = tar_toolchain

def _oci_toolchain_impl(ctx) -> list[[DefaultInfo, OciToolchainInfo]]:
    return [
        DefaultInfo(),
        OciToolchainInfo(
            crane = ctx.attrs.crane,
        ),
    ]

kmart_oci_toolchain = rule(
    impl = _oci_toolchain_impl,
    attrs = {
        "crane": attrs.toolchain_dep(providers = [RunInfo]),
    },
    is_toolchain_rule = True,
)
