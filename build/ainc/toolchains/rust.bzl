# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//rust:attrs.bzl", "rust_common")
load("@prelude//rust:rust_toolchain.bzl", "PanicRuntime", "RustExplicitSysrootDeps", "RustToolchainInfo")
load(":apple_sdk.bzl", "AppleSdkToolchainInfo")
load(":config.bzl", "read_toolchain")
load(":cxx.bzl", "kmart_cxx")
load(":rustc_target_triple.bzl", "RUSTC_TARGET_TRIPLE")

kmart_rust = struct(
    sysroot = read_toolchain("kmart_rust", "sysroot"),
)

def _kmart_rust_toolchain_impl(ctx: AnalysisContext) -> list[Provider]:
    #################################################################
    # This is the main purpose of our custom toolchain -- make sure
    # every command line has a /nix/store path in it, so that we can
    # be sure that if we upgrade the nix flake, we invalidate the cache.
    #
    def binary(name: str) -> RunInfo:
        return RunInfo(args = ["{}/bin/{}".format(kmart_rust.sysroot, name)])

    lto_flags = [
        # turn on LTO
        "-Clinker-plugin-lto={}".format(kmart_cxx.linker_plugin),
    ] if ctx.attrs.lto else []

    # The prelude passes the explicit sysroot deps as `--extern noprelude:...`, which is unstable.
    rustc_flags = ["-Zunstable-options"] + ctx.attrs.rustc_flags + lto_flags
    apple_env = {}
    if ctx.attrs.apple_sdk:
        sdk = ctx.attrs.apple_sdk[AppleSdkToolchainInfo]
        apple_env = {"MACOSX_DEPLOYMENT_TARGET": sdk.deployment_target, "SDKROOT": sdk.sdk_root}

    return [
        DefaultInfo(),
        RustToolchainInfo(
            advanced_unstable_linking = True,
            # Buck tracks split debug files separately. Do not send a second copy
            # of each .dwo inside every rlib and staticlib.
            strip_dwo_from_rlibs = True,
            allow_lints = ctx.attrs.allow_lints,
            clippy_driver = binary("clippy-driver"),
            clippy_toml = ctx.attrs.clippy_toml[DefaultInfo].default_outputs[0] if ctx.attrs.clippy_toml else None,
            compiler = binary("rustc"),
            default_edition = ctx.attrs.default_edition,
            # The standard library as targets (see rust_sysroot.bzl). advanced_unstable_linking
            # needs it: rustc gets an empty sysroot, and the C++ linker links the rlibs.
            explicit_sysroot_deps = RustExplicitSysrootDeps(
                core = ctx.attrs.sysroot_core,
                proc_macro = ctx.attrs.sysroot_proc_macro,
                std = ctx.attrs.sysroot_std,
                panic_unwind = ctx.attrs.sysroot_panic_unwind,
                panic_abort = ctx.attrs.sysroot_panic_abort,
                others = ctx.attrs.sysroot_others,
            ),
            # must match the target's panic strategy, from `rustc --print target-spec-json`
            panic_runtime = PanicRuntime(ctx.attrs.panic_runtime),
            deny_lints = ctx.attrs.deny_lints,
            doctests = ctx.attrs.doctests,
            # advanced_unstable_linking needs it. The prelude then passes RUSTC_BOOTSTRAP=1 to rustc and
            # rustdoc, so they accept the nightly flags of rustc_flags and rustdoc_flags.
            nightly_features = True,
            report_unused_deps = ctx.attrs.report_unused_deps,
            # rustc_action = ctx.attrs.rustc_action[RunInfo],
            rustc_binary_flags = ctx.attrs.rustc_binary_flags,
            rustc_flags = rustc_flags,
            rustc_env = apple_env,
            rustc_target_triple = ctx.attrs.rustc_target_triple,
            rustc_test_flags = ctx.attrs.rustc_test_flags,
            rustdoc = binary("rustdoc"),
            rustdoc_flags = ctx.attrs.rustdoc_flags,
            rustdoc_env = apple_env,
            warn_lints = ctx.attrs.warn_lints,
        ),
    ]

def _internal_tools_toolchain():
    tca = rust_common.rust_toolchain_arg()
    return {
        "_rust_internal_tools_toolchain": tca["_rust_internal_tools_toolchain"],
        # ignore _rust_toolchain
    }

kmart_rust_toolchain = rule(
    impl = _kmart_rust_toolchain_impl,
    attrs = _internal_tools_toolchain() | {
        "apple_sdk": attrs.option(attrs.toolchain_dep(providers = [AppleSdkToolchainInfo]), default = None),
        "allow_lints": attrs.list(attrs.string(), default = []),
        "clippy_toml": attrs.option(attrs.dep(providers = [DefaultInfo]), default = None),
        "default_edition": attrs.option(attrs.string(), default = None),
        "deny_lints": attrs.list(attrs.string(), default = []),
        "doctests": attrs.bool(default = False),
        "report_unused_deps": attrs.bool(default = False),
        "rustc_binary_flags": attrs.list(attrs.string(), default = []),
        "rustc_flags": attrs.list(attrs.arg(), default = []),
        "panic_runtime": attrs.enum(PanicRuntime.values(), default = "unwind"),
        "sysroot_core": attrs.dep(),
        "sysroot_others": attrs.list(attrs.dep(), default = []),
        "sysroot_panic_abort": attrs.dep(),
        "sysroot_panic_unwind": attrs.dep(),
        "sysroot_proc_macro": attrs.dep(),
        "sysroot_std": attrs.dep(),
        "lto": attrs.bool(default = False, doc = "enable LTO (cxx toolchain must have LtoMode(\"thin\"))"),
        "rustc_target_triple": attrs.string(default = RUSTC_TARGET_TRIPLE),
        "rustc_test_flags": attrs.list(attrs.arg(), default = []),
        "rustdoc_flags": attrs.list(attrs.arg(), default = []),
        "warn_lints": attrs.list(attrs.string(), default = []),
    },
    is_toolchain_rule = True,
)

kmart_rust_lld = rule(
    doc = """
    Need to use a rust-lld from the sysroot, as the linker for the cxx toolchain.
    This will configure it, in such a way that doesn't hardcode x86_64-unknown-linux-gnu as the exec platform in the path to rust-lld.
    """,
    impl = lambda ctx: [DefaultInfo(), RunInfo(args = [
        "{}/lib/rustlib/{}/bin/rust-lld".format(kmart_rust.sysroot, ctx.attrs._rustc_target_triple),
    ])],
    attrs = {
        "_rustc_target_triple": attrs.default_only(attrs.string(default = RUSTC_TARGET_TRIPLE)),
    },
)
