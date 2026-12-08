# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/macos_deployment_target:defs.bzl", "macos_deployment_target")
load("@prelude//tests:test_toolchain.bzl", "noop_test_toolchain")
load("@prelude//toolchains:genrule.bzl", "system_genrule_toolchain")
load("@prelude//toolchains:python.bzl", "system_python_bootstrap_toolchain")
load("@prelude//toolchains:remote_test_execution.bzl", "remote_test_execution_toolchain")
load(":apple_sdk.bzl", "apple_sdk_toolchain")
load(":config.bzl", "read_toolchain")
load(":cxx.bzl", "kmart_cxx", "kmart_cxx_toolchain")
load(":cxx_macos.bzl", "kmart_cxx_macos_toolchain")
load(":cxx_windows.bzl", "kmart_cxx_windows_toolchain")
load(":oci.bzl", "kmart_crane_toolchain", "kmart_oci_toolchain", "kmart_tar_toolchain")
load(":python.bzl", "kmart_python", "kmart_python_interpreter", "kmart_python_toolchain")
load(":rust.bzl", "kmart_rust", "kmart_rust_toolchain")
load(":rust_sysroot.bzl", "PANIC_RUNTIME", "SYSROOT_EXTERN_FLAGS", "kmart_rust_sysroot", "kmart_rust_sysroot_crate")
load(":rustc_target_triple.bzl", "RUSTC_TARGET_TRIPLE")

# The host tools of the sysroot: wasm-component-ld, the linker of wasm32-wasip2.
_RUST_HOST_BIN = "{}/lib/rustlib/x86_64-unknown-linux-gnu/bin".format(kmart_rust.sysroot)

def _wasi_self_contained(triple):
    """The C library and start code of a WASI target, which rustc links from the sysroot itself
    (`link_self_contained`). The prelude links Rust binaries with the C++ linker instead."""
    return "{}/lib/rustlib/{}/lib/self-contained".format(kmart_rust.sysroot, triple)

# What rustc passes to the linker for every wasm32 target: a 1 MiB stack, before the data, so that
# a stack overflow traps instead of overwriting it; and the names in the name section left mangled,
# for wasm-bindgen to demangle. Demangled, two copies of one generic function, made by two crates,
# have one name, and wasm-bindgen can export both under it.
_WASM_LINK_FLAGS = ["-z", "stack-size=1048576", "--stack-first", "--no-demangle"]

def _wasi_link_flags(triple):
    """What rustc passes to the linker for a WASI target: wasi-libc's start code, which calls
    main, and the flags of every wasm32 target."""
    return [_wasi_self_contained(triple) + "/crt1-command.o"] + _WASM_LINK_FLAGS

# The toolchains, called from the root BUCK file of the toolchains cell (build/toolchains). Each
# function defines its targets in the package that calls it, under the names the prelude and other
# rules look up (toolchains//:rust and so on).

def _rust_sysroot_crate(name, link, deps = [], **kwargs):
    kmart_rust_sysroot_crate(
        name = "rust-sysroot-" + name,
        crate = name,
        link = link,
        deps = [":rust-sysroot-" + d for d in deps],
        sysroot = ":rust-sysroot",
        **kwargs
    )

def _rust_sysroot():
    """The standard library crates for the Rust toolchain, toolchains//:rust-sysroot-<crate>"""
    kmart_rust_sysroot(
        name = "rust-sysroot",
        rustc_target_triple = RUSTC_TARGET_TRIPLE,
        sysroot = kmart_rust.sysroot,
    )

    _rust_sysroot_crate("core", link = ["core"])
    _rust_sysroot_crate("compiler_builtins", link = ["compiler_builtins"], deps = ["core"])
    _rust_sysroot_crate("alloc", link = ["alloc"], deps = ["core"])
    _rust_sysroot_crate(
        "std",
        link = ["std"],
        link_std = True,
        deps = ["alloc", "core"],
        # Rust std's native libraries, from `rustc --print native-static-libs`. rustc would add
        # these itself, but the C++ linker does the link.
        exported_post_linker_flags = select({
            "config//cpu:wasm32": select({
                # wasi-libc, which the sysroot has as its own copy
                "config//os:wasi": select({
                    "oss//build/ainc/build_defs/wasi:p1": ["-L" + _wasi_self_contained("wasm32-wasip1"), "-lc"],
                    "oss//build/ainc/build_defs/wasi:p2": ["-L" + _wasi_self_contained("wasm32-wasip2"), "-lc"],
                }),
                "DEFAULT": [],
            }),
            # libcmt: the toolchain links the CRT statically (+crt-static) on Windows
            "config//os:windows": ["kernel32.lib", "ntdll.lib", "userenv.lib", "ws2_32.lib", "dbghelp.lib", "/defaultlib:libcmt"],
            "config//os:macos": ["-lSystem"],
            "DEFAULT": ["-lgcc_s", "-lutil", "-lrt", "-lpthread", "-lm", "-ldl", "-lc"],
        }),
    )
    _rust_sysroot_crate("panic_unwind", link = ["panic_unwind"], deps = ["alloc", "core"])
    _rust_sysroot_crate("panic_abort", link = ["panic_abort"], deps = ["core"])
    _rust_sysroot_crate("proc_macro", link = ["proc_macro", "rustc_literal_escaper"], deps = ["std"])
    _rust_sysroot_crate("test", link = ["test", "getopts"], deps = ["std"])

def rust_toolchain():
    """toolchains//:rust and the standard library crates it uses"""
    _rust_sysroot()

    kmart_rust_toolchain(
        name = "rust",
        apple_sdk = select({
            "config//os:macos": ":apple-sdk",
            "DEFAULT": None,
        }),
        sysroot_core = ":rust-sysroot-core",
        sysroot_std = ":rust-sysroot-std",
        sysroot_proc_macro = ":rust-sysroot-proc_macro",
        sysroot_panic_unwind = ":rust-sysroot-panic_unwind",
        sysroot_panic_abort = ":rust-sysroot-panic_abort",
        # for `extern crate alloc;`, the `extern crate compiler_builtins;` that rustc adds to no_std
        # crates, and the `extern crate test;` of test harnesses
        sysroot_others = [":rust-sysroot-alloc", ":rust-sysroot-compiler_builtins", ":rust-sysroot-test"],
        panic_runtime = PANIC_RUNTIME,
        # crates that do not set an edition (third-party crates always do)
        default_edition = "2024",
        # mostly configure rustc_flags on individual targets
        # because we want different opt levels for 3rd party etc
        rustc_target_triple = RUSTC_TARGET_TRIPLE,
        rustc_flags = [
            # either we are using LTO via linker-plugin-lto, or we do not need embedded bitcode.
            # The default is yes, for legacy reasons, which results in slower compiles, even in debug mode.
            # Plus, I think rustc might tell LLVM to run LTO even if we don't explicitly enable it!
            # So disable it.
            "-Cembed-bitcode=no",
        ] + select({
            # Link the CRT statically, so the .exe does not need vcruntime140.dll.
            "config//os:windows": ["-Ctarget-feature=+crt-static"],
            # macOS defaults to `packed`, which runs dsymutil after each link. There is no dsymutil
            # here; `unpacked` leaves the debug info in the object files.
            "config//os:macos": ["-Csplit-debuginfo=unpacked"],
            "DEFAULT": [],
        }) + select({
            "config//cpu:wasm32": select({
                "oss//build/ainc/mode:release": ["-Ccodegen-units=1"],
                "oss//build/ainc/mode:test": ["-Ccodegen-units=1"],
                "DEFAULT": [],
            }),
            "DEFAULT": [],
        }) + SYSROOT_EXTERN_FLAGS,
        report_unused_deps = True,

        # uncomment to enable LTO in release mode only.
        # lto = select({
        #     "oss//build/ainc/mode:release": True,
        #     "DEFAULT": False,
        # }),
        #
        # nightly only flag that means we only load these assets once
        rustdoc_flags = [
            "-Zunstable-options",
            # a rustdoc warning fails the [doc] sub-target, so check.sh finds it even when cached
            "-Dwarnings",
            # nightly only flag that means we only load these assets once
            "--static-root-path=/static.files/",
            # add a theme
            "--theme=$(location oss//build/ainc/toolchains:fake-ainc-dark)",
            "--theme=$(location oss//build/ainc/toolchains:fake-ainc-light)",
            "--default-theme=ainc-dark",
            # insert some html
            "--html-before-content=$(location oss//build/ainc/toolchains:rustdoc.before-content.html)",
            "--html-after-content=$(location oss//build/ainc/toolchains:rustdoc.after-content.html)",
        ] + select({
            # rustc links doctests itself, on the machine that runs the test. The linker adds the
            # host's library folders (/lib64, /usr/lib) to the RUNPATH when they hold a library it
            # links, and the dynamic linker would then load the host's libc.so.6 instead of the one
            # beside it. Put the dynamic linker's own folder first.
            "config//os:linux": ["-Clink-arg=-Wl,-rpath,{}".format(kmart_cxx.glibc_lib)],
            "DEFAULT": [],
        }),
        visibility = ["PUBLIC"],
    )

def cxx_toolchain():
    """toolchains//:cxx, selecting the Windows, macOS or Linux/Wasm toolchain."""
    native.toolchain_alias(
        name = "cxx",
        actual = select({
            "config//os:windows": ":cxx-windows",
            "config//os:macos": ":cxx-macos",
            "DEFAULT": ":cxx-default",
        }),
        visibility = ["PUBLIC"],
    )

    kmart_cxx_windows_toolchain(
        name = "cxx-windows",
    )

    apple_sdk_toolchain(
        name = "apple-sdk",
        deployment_target = macos_deployment_target(),
        visibility = ["PUBLIC"],
    )

    kmart_cxx_macos_toolchain(
        name = "cxx-macos",
        target_triple = select({
            "config//cpu:arm64": "aarch64-apple-darwin",
            "config//cpu:x86_64": "x86_64-apple-darwin",
        }),
    )

    kmart_cxx_toolchain(
        name = "cxx-default",
        linker = select({
            "config//cpu:wasm32": select({
                "config//os:wasi": select({
                    "oss//build/ainc/build_defs/wasi:p1": kmart_cxx.wasm_ld,
                    # Runs wasm-ld, then wraps the module in a component.
                    "oss//build/ainc/build_defs/wasi:p2": _RUST_HOST_BIN + "/wasm-component-ld",
                }),
                "DEFAULT": kmart_cxx.wasm_ld,
            }),
            "config//os:macos": kmart_cxx.compiler,
            "DEFAULT": kmart_cxx.cxx_compiler,
        }),
        # rustc passed these when it linked Rust binaries; the prelude now links them as C++ does.
        # wasm-ld removes unused sections by default.
        link_flags = select({
            "config//cpu:wasm32": select({
                "config//os:wasi": select({
                    "oss//build/ainc/build_defs/wasi:p1": _wasi_link_flags("wasm32-wasip1"),
                    # Also the wasm-ld that wasm-component-ld runs, and the exports that the
                    # component's start code and adapter call.
                    "oss//build/ainc/build_defs/wasi:p2": [
                        "--wasm-ld-path=" + kmart_cxx.wasm_ld,
                        "--export=__main_void",
                        "--export=cabi_realloc",
                    ] + _wasi_link_flags("wasm32-wasip2"),
                }),
                "DEFAULT": _WASM_LINK_FLAGS,
            }),
            "config//os:macos": ["-Wl,-dead_strip"],
            # rustc linked with its own lld, which leaves out the dynamic imports of removed code.
            # mold keeps them, so a binary would import glibc math functions it never calls.
            "DEFAULT": [
                # --ld-path wins over the -fuse-ld=mold that the nix clang wrapper adds.
                "--ld-path={}/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/ld.lld".format(kmart_rust.sysroot),
                "-Wl,--gc-sections",
            ],
        }),
        linker_type = select({
            "config//cpu:wasm32": "wasm",
            "config//os:macos": "darwin",
            "DEFAULT": "gnu",
        }),
        # split debuginfo is not stable on wasm, and macOS has no dwp
        split_debug_mode = select({
            "config//cpu:wasm32": "none",
            "config//os:macos": "none",
            "DEFAULT": "single",
        }),
        # the mold linker is parallel, let's try not to schedule other work while it runs
        link_weight = 16,
        visibility = ["PUBLIC"],
    )

def genrule_toolchain():
    """toolchains//:genrule"""
    system_genrule_toolchain(
        name = "genrule",
        visibility = ["PUBLIC"],
    )

def python_toolchains():
    """toolchains//:python, toolchains//:python_bootstrap and toolchains//:cpython"""
    kmart_python_toolchain(
        name = "python",
        make_py_package_standalone = "oss//build/ainc/toolchains:make_py_package_standalone",
        # Gives python targets a [typecheck] subtarget. pyrefly by default; ty with `-m oss//build/ainc/python/constraints:ty`.
        type_checker = select({
            "oss//build/ainc/python/constraints:none": None,
            "oss//build/ainc/python/constraints:ty": "oss//build/ainc/python/ty:ty",
            "DEFAULT": "oss//build/ainc/python/pyrefly:buck-check",
        }),
        visibility = ["PUBLIC"],
    )

    system_python_bootstrap_toolchain(
        name = "python_bootstrap",
        interpreter = kmart_python.interpreter,
        visibility = ["PUBLIC"],
    )

    kmart_python_interpreter(
        name = "cpython",
        visibility = ["PUBLIC"],
    )

def oci_toolchains():
    """toolchains//:oci and toolchains//:tar, for the oci rules"""
    kmart_tar_toolchain(
        name = "tar",
        visibility = ["PUBLIC"],
    )

    kmart_crane_toolchain(
        name = "crane",
        crane = read_toolchain("kmart_oci", "crane"),
        crane_version = read_toolchain("kmart_oci", "crane_version"),
        visibility = ["PUBLIC"],
    )

    kmart_oci_toolchain(
        name = "oci",
        crane = ":crane",
        visibility = ["PUBLIC"],
    )

def test_toolchains():
    """toolchains//:remote_test_execution and toolchains//:test, which buck2 needs to run tests"""
    remote_test_execution_toolchain(
        name = "remote_test_execution",
        visibility = ["PUBLIC"],
    )
    noop_test_toolchain(
        name = "test",
        visibility = ["PUBLIC"],
    )
