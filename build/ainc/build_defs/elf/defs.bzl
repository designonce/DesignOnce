# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Copies of ELF files patched to run outside the Nix store.

- `elf_patch`: one file, such as a binary built against Nix's glibc.
- `elf_bundle`: shared libraries plus every library they need, in one flat directory.

Both can set the interpreter, set or remove RUNPATH, strip, and fail when an output needs a glibc
newer than `max_glibc` or a libgcc_s newer than `max_libgcc`. patchelf, readelf and strip come from `[kmart_elf]` in buckconfig.
"""

load("@prelude//utils:buckconfig.bzl", "read_string")

# The libraries glibc provides. A consumer's system has its own, matched to its dynamic loader.
GLIBC_SONAMES = [
    "ld-linux*.so.*",
    "libanl.so.*",
    "libc.so.*",
    "libdl.so.*",
    "libm.so.*",
    "libmvec.so.*",
    "libpthread.so.*",
    "libresolv.so.*",
    "librt.so.*",
    "libutil.so.*",
]

def _tool(ctx: AnalysisContext, key: str) -> str:
    value = getattr(ctx.attrs, "_" + key)
    if not value:
        fail("[kmart_elf] {} is not set in buckconfig".format(key))
    return value

def _common_args(ctx: AnalysisContext) -> cmd_args:
    return cmd_args(
        ctx.attrs._elf[RunInfo],
        "--patchelf",
        _tool(ctx, "patchelf"),
        "--readelf",
        _tool(ctx, "readelf"),
        "--strip-tool",
        _tool(ctx, "strip"),
        ["--interpreter", ctx.attrs.interpreter] if ctx.attrs.interpreter else [],
        ["--rpath", ctx.attrs.rpath] if ctx.attrs.rpath != None else [],
        ["--strip"] if ctx.attrs.strip else [],
        ["--max-glibc", ctx.attrs.max_glibc] if ctx.attrs.max_glibc else [],
        ["--max-libgcc", ctx.attrs.max_libgcc] if ctx.attrs.max_libgcc else [],
    )

_COMMON_ATTRS = {
    "interpreter": attrs.option(attrs.string(), default = None, doc = "New program interpreter, such as `/lib64/ld-linux-x86-64.so.2`."),
    "max_glibc": attrs.option(attrs.string(), default = None, doc = "Highest GLIBC_ symbol version an output may need, such as `2.34`."),
    "max_libgcc": attrs.option(attrs.string(), default = None, doc = "Highest GCC_ symbol version an output may need from libgcc_s, such as `7.0.0` (GCC 11's)."),
    "rpath": attrs.option(attrs.string(), default = None, doc = "New RUNPATH, such as `$ORIGIN`. An empty string removes RUNPATH and RPATH. None leaves them."),
    "strip": attrs.bool(default = False, doc = "Run `strip --strip-unneeded`."),
    "_elf": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/ainc/build_defs/elf:elf")),
    "_patchelf": attrs.string(default = read_string("kmart_elf", "patchelf", root_cell = True, default = "")),
    "_readelf": attrs.string(default = read_string("kmart_elf", "readelf", root_cell = True, default = "")),
    "_strip": attrs.string(default = read_string("kmart_elf", "strip", root_cell = True, default = "")),
}

def _elf_patch_impl(ctx: AnalysisContext) -> list[Provider]:
    out = ctx.actions.declare_output(ctx.attrs.out or ctx.attrs.src.basename)
    ctx.actions.run(
        cmd_args(
            _common_args(ctx),
            "patch",
            "--src",
            ctx.attrs.src,
            "--out",
            out.as_output(),
            [cmd_args("--allow-needed", pattern) for pattern in GLIBC_SONAMES] if ctx.attrs.glibc_only else [],
        ),
        category = "elf_patch",
    )
    return [DefaultInfo(default_output = out), RunInfo(args = cmd_args(out))]

elf_patch = rule(
    impl = _elf_patch_impl,
    attrs = _COMMON_ATTRS | {
        "glibc_only": attrs.bool(default = False, doc = "Reject runtime dependencies outside glibc."),
        "out": attrs.option(attrs.string(), default = None, doc = "Output file name. Defaults to the name of `src`."),
        "src": attrs.source(),
    },
)

def _elf_bundle_impl(ctx: AnalysisContext) -> list[Provider]:
    out = ctx.actions.declare_output(ctx.label.name, dir = True)
    ctx.actions.run(
        cmd_args(
            _common_args(ctx),
            "bundle",
            [cmd_args("--lib", lib) for lib in ctx.attrs.libs],
            [cmd_args("--exclude", pattern) for pattern in ctx.attrs.exclude],
            "--out",
            out.as_output(),
        ),
        category = "elf_bundle",
    )
    return [DefaultInfo(default_output = out)]

elf_bundle = rule(
    impl = _elf_bundle_impl,
    attrs = _COMMON_ATTRS | {
        "exclude": attrs.list(attrs.string(), default = GLIBC_SONAMES, doc = "Glob patterns of sonames to leave out, with everything only they need."),
        "libs": attrs.list(attrs.string(), doc = "Absolute paths of the libraries to bundle, such as /nix/store paths from buckconfig."),
    },
)
