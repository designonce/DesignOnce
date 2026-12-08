# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A Python extension module written in Rust with pyo3.

`rust_python_extension(name, base_module, **kwargs)` writes:

- `<name>__rlib`: a `rust_library` with crate name `name`, built from the remaining kwargs.
- `<name>__extension`: a `cxx_python_extension` that links the staticlib of the rlib, which
  contains the standard library, into a shared library importable as `<base_module>.<name>`.
- `<name>`: a `python_library` of the extension.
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
    genc = _name(name, "genc")
    staticlib = _name(name, "staticlib")
    extension = _name(name, "extension")

    # The optimisation for the mode and the cfg, as ainc's rust_library gives its crates.
    rustc_flags = ["--cfg=buck_build"] + rust_config.opt_level_args + rlib_kwargs.pop("rustc_flags", [])
    prelude.rust_library(
        name = rlib,
        crate = name,
        rustc_flags = rustc_flags,
        # pyo3 says to use cdylib, but the cxx_python_extension below is the shared library. All
        # Rust code links statically into it, so no second shared library has to be loaded.
        link_style = "static_pic",
        preferred_linkage = "static",
        **rlib_kwargs
    )

    # The toolchain's advanced_unstable_linking makes a Rust library's link info an rlib without std,
    # for rustc to complete when it links a binary. This extension is linked by the C++ linker, so it
    # takes the staticlib, which contains std and the allocator shim.
    prelude.prebuilt_cxx_library(
        name = staticlib,
        static_lib = _t(rlib) + "[staticlib]",
        static_pic_lib = _t(rlib) + "[staticlib_pic]",
        visibility = [],
    )

    prelude.genrule(
        name = genc,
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
        base_module = base_module,
        module_name = name,
        # pyo3_ffi refers to interpreter symbols such as _Py_NoneStruct, which the interpreter
        # provides at load time. GNU-style linkers allow undefined symbols in shared libraries by
        # default; the Darwin linker must be told to.
        linker_flags = select({
            "config//os:macos": ["-Wl,-undefined,dynamic_lookup"],
            # The module uses no C++. Of the libraries the C++ driver adds, it needs only the unwinder,
            # for Rust panics. Linking it statically leaves glibc as the only dependency, and the
            # driver's own -lunwind, which comes later, is then dropped as unneeded.
            "config//os:linux": ["-Wl,--as-needed", "-l:libunwind.a"],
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
        visibility = visibility,
    )

    prelude.python_library(
        name = name,
        base_module = base_module,
        deps = [_t(extension)],
        visibility = visibility,
    )
