# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Build a pyo3 module with Rust's cdylib output on Linux.

The prelude's Rust linker extraction handles ELF export lists. Keep the C++ extension
link for Windows and macOS until it also carries their export files across actions.
"""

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
    cxx = _name(name, "cxx_extension")

    # cdylib links the crate objects directly. A staticlib would repack the entire
    # dependency graph, including std and debug information, into another archive.
    prelude.rust_library(
        name = rlib,
        crate = name,
        rustc_flags = ["--cfg=buck_build"] + rust_config.opt_level_args + rlib_kwargs.pop("rustc_flags", []),
        link_style = "static_pic",
        preferred_linkage = select({"config//os:linux": "any", "DEFAULT": "static"}),
        **rlib_kwargs
    )

    _cxx_extension(name, base_module, rlib, cxx)
    prelude.alias(
        name = extension,
        actual = select({
            "config//os:linux": _t(rlib) + "[cdylib]",
            "DEFAULT": _t(cxx),
        }),
        visibility = visibility,
    )
    prelude.python_library(
        name = name,
        base_module = base_module,
        srcs = select({
            "config//os:linux": {name + ".so": _t(extension)},
            "DEFAULT": {},
        }),
        deps = select({"config//os:linux": [], "DEFAULT": [_t(cxx)]}),
        visibility = visibility,
    )

def _cxx_extension(name, base_module, rlib, extension):
    # Avoid building the static archive even when the whole package is requested.
    compatible = select({"config//os:linux": ["prelude//:none"], "DEFAULT": []})
    genc = _name(name, "genc")
    staticlib = _name(name, "staticlib")

    # The toolchain's advanced_unstable_linking makes a Rust library's link info an rlib without std,
    # for rustc to complete when it links a binary. This extension is linked by the C++ linker, so it
    # takes the staticlib, which contains std and the allocator shim.
    prelude.prebuilt_cxx_library(
        name = staticlib,
        target_compatible_with = compatible,
        static_lib = _t(rlib) + "[staticlib]",
        static_pic_lib = _t(rlib) + "[staticlib_pic]",
        visibility = [],
    )

    prelude.genrule(
        name = genc,
        target_compatible_with = compatible,
        out = "main.c",
        cmd = """
cat >$OUT <<EOF
extern void PyInit_MODULENAME(void);

// Ensure the linker does not throw out the PyInit because it is not referenced
void* _force_reference = (void*)PyInit_MODULENAME;
EOF
        """.replace("MODULENAME", name),
    )

    prelude.cxx_python_extension(
        name = extension,
        target_compatible_with = compatible,
        base_module = base_module,
        module_name = name,
        # pyo3_ffi refers to interpreter symbols such as _Py_NoneStruct, which the interpreter
        # provides at load time. GNU-style linkers allow undefined symbols in shared libraries by
        # default; the Darwin linker must be told to.
        linker_flags = select({
            "config//os:macos": ["-Wl,-undefined,dynamic_lookup"],
            # Rust std's native libraries, from `rustc --print native-static-libs`. rustc would add
            # these itself, but here the C++ linker does the final link.
            "config//os:windows": [
                "kernel32.lib",
                "ntdll.lib",
                "userenv.lib",
                "ws2_32.lib",
                "dbghelp.lib",
                "/defaultlib:msvcrt",
                # A DLL only exports what is marked dllexport, and rustc does not mark it in an rlib.
                "/export:PyInit_{}".format(name),
            ],
            "DEFAULT": [],
        }),
        link_style = "static_pic",
        srcs = [_t(genc)],
        deps = [_t(staticlib)] + select({
            # Windows does not allow undefined symbols in a DLL, so link the interpreter's import
            # library. pyo3-ffi asks rustc for it, but rustc does not do this link.
            "config//os:windows": ["oss//build/ainc/build_defs/rust_python_extension:python-windows-x86_64-import-lib"],
            "DEFAULT": [],
        }),
        visibility = [],
    )
