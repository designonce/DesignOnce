# Copyright (C) 2025 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# C/C++ toolchain for x86_64-pc-windows-msvc, cross compiled on Linux. clang
# (GNU-style driver, MSVC ABI), lld-link and llvm-lib from
# nix/local-remote-execution/lre-windows.nix; the MSVC CRT and Windows SDK from
# oss//build/ainc/build_defs/xwin:sdk.

load("@oss//build/ainc/build_defs/xwin:defs.bzl", "WindowsSdkInfo")
load("@prelude//:paths.bzl", "paths")
load(
    "@prelude//cxx:cxx_toolchain_types.bzl",
    "AsCompilerInfo",
    "AsmCompilerInfo",
    "BinaryUtilitiesInfo",
    "CCompilerInfo",
    "CxxCompilerInfo",
    "CxxInternalTools",
    "LinkerInfo",
    "LinkerType",
    "PicBehavior",
    "ShlibInterfacesMode",
    "cxx_toolchain_infos",
)
load("@prelude//cxx:headers.bzl", "HeaderMode")
load("@prelude//cxx:linker.bzl", "is_pdb_generated")
load("@prelude//linking:link_info.bzl", "LinkStyle")
load("@prelude//utils:buckconfig.bzl", "read_string")

# Absent on hosts that do not write .buckconfig.d/07-kmart-windows.ini.
def _read(key: str) -> str:
    return read_string("kmart_cxx_windows", key, root_cell = True, default = "")

kmart_cxx_windows = struct(
    clang = _read("clang"),
    clangxx = _read("clangxx"),
    lld_link = _read("lld_link"),
    llvm_lib = _read("llvm_lib"),
    # llvm-ml64 is in the same package as llvm-lib.
    llvm_ml64 = paths.join(paths.dirname(_read("llvm_lib")), "llvm-ml64") if _read("llvm_lib") else "",
    llvm_nm = _read("llvm_nm"),
    llvm_objcopy = _read("llvm_objcopy"),
    llvm_objdump = _read("llvm_objdump"),
    llvm_ranlib = _read("llvm_ranlib"),
    llvm_strip = _read("llvm_strip"),
)

# llvm-ml64 does not read response files. The prelude passes it a shell-quoted
# argsfile that itself names further argsfiles.
_EXPAND_ARGSFILES = """\
#!/usr/bin/env bash
set -euo pipefail
args=()
expand() {
  local a
  for a in "$@"; do
    if [[ $a == @* ]]; then
      eval "expand $(tr '\\n' ' ' < "${a#@}")"
    else
      args+=("$a")
    fi
  done
}
expand "${@:2}"
exec "$1" "${args[@]}"
"""

def _kmart_cxx_windows_toolchain_impl(ctx: AnalysisContext) -> list[Provider]:
    sdk = ctx.attrs.sdk[WindowsSdkInfo]
    include_dirs = [sdk.crt_include] + sdk.sdk_include
    lib_dirs = [sdk.crt_lib] + sdk.sdk_lib

    compiler_flags = cmd_args(
        "--target=x86_64-pc-windows-msvc",
        "-fms-compatibility",
        # Drop the host's system include dirs but keep clang's resource headers. -idirafter puts
        # the CRT and SDK after those, so clang's own intrinsic headers win over the CRT's.
        "-nostdlibinc",
        [cmd_args("-idirafter", d) for d in include_dirs],
    )
    c_flags = cmd_args(compiler_flags, ctx.attrs.c_flags)
    cxx_flags = cmd_args(compiler_flags, ctx.attrs.cxx_flags)
    link_flags = cmd_args(
        "/nologo",
        [cmd_args(d, format = "/libpath:{}") for d in lib_dirs],
        ctx.attrs.link_flags,
    )
    linker_type = LinkerType("windows")
    expand_argsfiles = ctx.actions.write("expand_argsfiles.sh", _EXPAND_ARGSFILES, is_executable = True)

    return [DefaultInfo()] + cxx_toolchain_infos(
        platform_name = "kmart_cxx_windows",
        internal_tools = ctx.attrs.internal_tools[CxxInternalTools],
        linker_info = LinkerInfo(
            linker = RunInfo(args = [kmart_cxx_windows.lld_link]),
            linker_flags = link_flags,
            archiver = RunInfo(args = [kmart_cxx_windows.llvm_lib]),
            # "windows" passes /Brepro, which llvm-lib rejects.
            archiver_type = "windows_clang",
            archiver_supports_argfiles = True,
            supports_content_based_paths_for_archiving = True,
            generate_linker_maps = False,
            type = linker_type,
            link_binaries_locally = False,
            archive_objects_locally = False,
            use_archiver_flags = True,
            static_dep_runtime_ld_flags = [],
            static_pic_dep_runtime_ld_flags = [],
            shared_dep_runtime_ld_flags = [],
            independent_shlib_interface_linker_flags = [],
            shlib_interfaces = ShlibInterfacesMode("disabled"),
            link_style = LinkStyle("static"),
            link_weight = 1,
            binary_extension = "exe",
            object_file_extension = "obj",
            shared_library_name_default_prefix = "",
            shared_library_name_format = "{}.dll",
            shared_library_versioned_name_format = "{}.dll",
            static_library_extension = "lib",
            force_full_hybrid_if_capable = False,
            is_pdb_generated = is_pdb_generated(linker_type, ctx.attrs.link_flags),
        ),
        binary_utilities_info = BinaryUtilitiesInfo(
            nm = RunInfo(args = [kmart_cxx_windows.llvm_nm]),
            objcopy = RunInfo(args = [kmart_cxx_windows.llvm_objcopy]),
            objdump = RunInfo(args = [kmart_cxx_windows.llvm_objdump]),
            ranlib = RunInfo(args = [kmart_cxx_windows.llvm_ranlib]),
            strip = RunInfo(args = [kmart_cxx_windows.llvm_strip]),
            dwp = None,
        ),
        cxx_compiler_info = CxxCompilerInfo(
            compiler = RunInfo(args = [kmart_cxx_windows.clangxx]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = cxx_flags,
            compiler_type = "clang",
        ),
        c_compiler_info = CCompilerInfo(
            compiler = RunInfo(args = [kmart_cxx_windows.clang]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = c_flags,
            compiler_type = "clang",
        ),
        as_compiler_info = AsCompilerInfo(
            compiler = RunInfo(args = [kmart_cxx_windows.clang]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = c_flags,
            compiler_type = "clang",
        ),
        asm_compiler_info = AsmCompilerInfo(
            compiler = RunInfo(args = [expand_argsfiles, kmart_cxx_windows.llvm_ml64]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = ["/nologo"],
            compiler_type = "windows_ml64",
        ),
        header_mode = HeaderMode("symlink_tree_only"),
        cpp_dep_tracking_mode = ctx.attrs.cpp_dep_tracking_mode,
        pic_behavior = PicBehavior("not_supported"),
        # Without an entry here the prelude adds -fPIC for clang, which rejects it for MSVC
        # targets. cxx_python_extension always compiles its sources as PIC.
        compiler_flavor_flags = {"pic": []},
    )

kmart_cxx_windows_toolchain = rule(
    impl = _kmart_cxx_windows_toolchain_impl,
    attrs = {
        "c_flags": attrs.list(attrs.string(), default = []),
        "cpp_dep_tracking_mode": attrs.string(default = "makefile"),
        "cxx_flags": attrs.list(attrs.string(), default = []),
        "internal_tools": attrs.default_only(attrs.exec_dep(providers = [CxxInternalTools], default = "prelude//cxx/tools:internal_tools")),
        "link_flags": attrs.list(attrs.string(), default = []),
        "sdk": attrs.dep(providers = [WindowsSdkInfo], default = "oss//build/ainc/build_defs/xwin:sdk"),
    },
    is_toolchain_rule = True,
)
