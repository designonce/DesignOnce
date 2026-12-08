# Copyright (C) 2025 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//utils/buckconfig.bzl", "read_bool", "read_string")

# Directories inside an `xwin splat` output, for x86_64 desktop.
WindowsSdkInfo = provider(fields = dict(
    crt_include = provider_field(Artifact),
    crt_lib = provider_field(Artifact),
    sdk_include = provider_field(list[Artifact]),
    sdk_lib = provider_field(list[Artifact]),
))

def _xwin_splat_impl(ctx: AnalysisContext) -> list[Provider]:
    out = ctx.actions.declare_output("splat", dir = True)
    ctx.actions.run(
        cmd_args(
            ctx.attrs._splat[RunInfo],
            "--xwin",
            ctx.attrs.xwin[DefaultInfo].default_outputs[0],
            "--channel-manifest",
            ctx.attrs.channel_manifest,
            "--package-manifest",
            ctx.attrs.package_manifest,
            "--package-manifest-listed-sha256",
            ctx.attrs.package_manifest_listed_sha256,
            "--crt-version",
            ctx.attrs.crt_version,
            "--sdk-version",
            ctx.attrs.sdk_version,
            "--ca-bundle",
            ctx.attrs._ca_bundle,
            "--out",
            out.as_output(),
            ["--accept-msvc-license"] if ctx.attrs._accept_msvc_license else [],
        ),
        category = "xwin_splat",
        # xwin downloads the CRT and SDK payloads. kmart workers may have no
        # network, so this runs locally and uploads its result to the cache.
        local_only = True,
        allow_cache_upload = True,
    )
    return [
        DefaultInfo(default_output = out),
        WindowsSdkInfo(
            crt_include = out.project("crt/include"),
            crt_lib = out.project("crt/lib/x86_64"),
            sdk_include = [out.project("sdk/include/" + d) for d in ["ucrt", "um", "shared", "winrt"]],
            sdk_lib = [out.project("sdk/lib/{}/x86_64".format(d)) for d in ["ucrt", "um"]],
        ),
    ]

# The MSVC CRT and Windows SDK, as laid out by `xwin splat`.
xwin_splat = rule(
    impl = _xwin_splat_impl,
    attrs = {
        "xwin": attrs.exec_dep(providers = [DefaultInfo]),
        "channel_manifest": attrs.source(doc = "VS channel manifest (VisualStudio.17.Release.chman)."),
        "package_manifest": attrs.source(doc = "VS package manifest (VisualStudio.vsman) that the channel manifest lists."),
        "package_manifest_listed_sha256": attrs.string(doc = "The package manifest's sha256 as listed in the channel manifest. It does not match the file."),
        "crt_version": attrs.string(),
        "sdk_version": attrs.string(),
        "_splat": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/ainc/build_defs/xwin:splat")),
        # xwin downloads only after the user accepts Microsoft's licence for the Visual Studio
        # build tools and the Windows SDK: `[licenses] accept_msvc_license = true` (build/windows/README.md).
        "_accept_msvc_license": attrs.bool(default = read_bool("licenses", "accept_msvc_license", default = False, required = False, root_cell = True)),
        "_ca_bundle": attrs.string(default = read_string("kmart_certs", "ca_bundle", root_cell = True, default = "")),
    },
)
