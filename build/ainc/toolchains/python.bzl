# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# A fork of @prelude//toolchains:python.bzl `system_python_toolchain` pinned to the kmart
# /nix/store interpreter, with a standalone (PEX) builder, which the prelude's has no attribute
# for. The RE worker prepends its entrypoint (which sets up PATH etc.) to every action, so the
# interpreter is passed here as a single argv entry.

load("@prelude//python:toolchain.bzl", "PythonPlatformInfo", "PythonToolchainInfo")
load(":config.bzl", "read_toolchain")

kmart_python = struct(
    interpreter = read_toolchain("kmart_python", "interpreter"),
)

def _kmart_python_toolchain_impl(ctx):
    make_standalone = None
    if ctx.attrs.make_py_package_standalone:
        make_standalone = ctx.attrs.make_py_package_standalone[RunInfo]
    type_checker = None
    if ctx.attrs.type_checker:
        type_checker = ctx.attrs.type_checker[RunInfo]
    interpreter = RunInfo(args = [ctx.attrs.interpreter])
    return [
        DefaultInfo(),
        PythonToolchainInfo(
            binary_linker_flags = ctx.attrs.binary_linker_flags,
            linker_flags = ctx.attrs.linker_flags,
            host_interpreter = interpreter,
            interpreter = interpreter,
            compile = RunInfo(args = ["echo", "COMPILEINFO"]),
            package_style = ctx.attrs.package_style,
            pex_extension = ctx.attrs.pex_extension,
            native_link_strategy = ctx.attrs.native_link_strategy,
            make_py_package_standalone = make_standalone,
            build_standalone_binaries_locally = True,
            type_checker = type_checker,
        ),
        PythonPlatformInfo(name = "x86_64"),
    ]

kmart_python_toolchain = rule(
    impl = _kmart_python_toolchain_impl,
    attrs = {
        "binary_linker_flags": attrs.default_only(attrs.list(attrs.arg(), default = [])),
        "interpreter": attrs.string(default = kmart_python.interpreter),
        "linker_flags": attrs.default_only(attrs.list(attrs.arg(), default = [])),
        "make_py_package_standalone": attrs.option(
            attrs.exec_dep(providers = [RunInfo]),
            default = None,
        ),
        "native_link_strategy": attrs.string(default = "separate"),
        "package_style": attrs.string(default = "inplace"),
        "pex_extension": attrs.string(default = ".pex"),
        "type_checker": attrs.option(
            attrs.exec_dep(providers = [RunInfo]),
            default = None,
        ),
    },
    is_toolchain_rule = True,
)

def _kmart_python_interpreter_impl(ctx):
    return [
        DefaultInfo(),
        RunInfo(args = [ctx.attrs.interpreter]),
    ]

# The kmart interpreter as a runnable target, for `$(exe ...)` in rule attributes and fixups.
kmart_python_interpreter = rule(
    impl = _kmart_python_interpreter_impl,
    attrs = {
        "interpreter": attrs.string(default = kmart_python.interpreter),
    },
)
