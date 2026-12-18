# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Build a pyo3 module with Rust's cdylib output."""

load("@oss//build/ainc/config.bzl", "rust_config")

prelude = native

def _name(name: str, suffix: str) -> str:
    return "{}__{}".format(name, suffix)

def _t(name: str) -> str:
    return ":{}".format(name)

def rust_python_extension(**rlib_kwargs):
    name = rlib_kwargs.pop("name")
    base_module = rlib_kwargs.pop("base_module", None)
    visibility = rlib_kwargs.pop("visibility", [])
    rlib = _name(name, "rlib")
    extension = _name(name, "extension")

    # cdylib links the crate objects and every dependency, C libraries included. rustc gives the
    # link the allocator functions and the list of symbols to export.
    prelude.rust_library(
        name = rlib,
        crate = name,
        rustc_flags = ["--cfg=buck_build"] + rust_config.opt_level_args + rlib_kwargs.pop("rustc_flags", []),
        linker_flags = rlib_kwargs.pop("linker_flags", []) + select({
            # The interpreter provides its symbols, such as _Py_NoneStruct, at load time. The Darwin
            # linker must be told to allow that.
            "config//os:macos": ["-Wl,-undefined,dynamic_lookup", "-Wl,-dead_strip"],
            "DEFAULT": [],
        }),
        # Windows does not allow undefined symbols in a DLL, so link the interpreter's import
        # library. pyo3-ffi asks rustc for it, but rustc does not do this link.
        deps = rlib_kwargs.pop("deps", []) + select({
            "config//os:windows": ["oss//build/ainc/build_defs/rust_python_extension:python-windows-x86_64-import-lib"],
            "DEFAULT": [],
        }),
        link_style = "static_pic",
        **rlib_kwargs
    )

    prelude.alias(
        name = extension,
        actual = _t(rlib) + "[cdylib]",
        visibility = visibility,
    )
    prelude.python_library(
        name = name,
        base_module = base_module,
        srcs = select({
            "config//os:windows": {name + ".pyd": _t(extension)},
            "DEFAULT": {name + ".so": _t(extension)},
        }),
        visibility = visibility,
    )
