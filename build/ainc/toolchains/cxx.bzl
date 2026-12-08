# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load(
    "@prelude//cxx:cxx_toolchain_types.bzl",
    "AsCompilerInfo",
    "AsmCompilerInfo",
    "BinaryUtilitiesInfo",
    "CCompilerInfo",
    "CvtresCompilerInfo",
    "CxxCompilerInfo",
    "CxxInternalTools",
    "CxxPlatformInfo",
    "CxxToolchainInfo",
    "LinkerInfo",
    "LinkerType",
    "PicBehavior",
    "RcCompilerInfo",
    "RuntimeDependencyHandling",
    "ShlibInterfacesMode",
    "cxx_toolchain_infos",
)
load("@prelude//cxx:debug.bzl", "SplitDebugMode")
load("@prelude//cxx:headers.bzl", "HeaderMode")
load("@prelude//cxx:linker.bzl", "is_pdb_generated")
load("@prelude//linking:link_info.bzl", "LinkOrdering", "LinkStyle")
load("@prelude//linking:lto.bzl", "LtoMode")
load("@prelude//os_lookup:defs.bzl", "Os")
load("@prelude//utils:cmd_script.bzl", "cmd_script")
load("@prelude//utils:utils.bzl", "map_val")
load(":config.bzl", "read_toolchain")

kmart_cxx = struct(
    compiler = read_toolchain("kmart_cxx", "compiler"),
    cxx_compiler = read_toolchain("kmart_cxx", "cxx_compiler"),
    compiler_type = read_toolchain("kmart_cxx", "compiler_type"),
    compiler_flags_hidden = read_toolchain("kmart_cxx", "compiler_flags_hidden"),
    linker_flags_hidden = read_toolchain("kmart_cxx", "linker_flags_hidden"),
    linker_plugin = read_toolchain("kmart_cxx", "linker_plugin"),
    gnu_libstdcxx = read_toolchain("kmart_cxx", "gnu_libstdcxx"),
    glibc_lib = read_toolchain("kmart_cxx", "glibc_lib"),
    wasm_ld = read_toolchain("kmart_cxx", "wasm_ld"),
)

# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under both the MIT license found in the
# LICENSE-MIT file in the root directory of this source tree and the Apache
# License, Version 2.0 found in the LICENSE-APACHE file in the root directory
# of this source tree.

def _kmart_cxx_toolchain_impl(ctx: AnalysisContext):
    """
    A very simple toolchain that is hardcoded to the kmart_cxx buck config
    """
    archiver_args = ["ar"]
    archiver_type = "gnu"
    archiver_supports_argfiles = True
    asm_compiler = ctx.attrs.compiler
    asm_compiler_type = ctx.attrs.compiler_type
    compiler = ctx.attrs.compiler
    cxx_compiler = ctx.attrs.cxx_compiler
    cvtres_compiler = ctx.attrs.cvtres_compiler
    rc_compiler = ctx.attrs.rc_compiler
    linker = ctx.attrs.linker
    linker_type = LinkerType("gnu")
    pic_behavior = PicBehavior("supported")
    binary_extension = ""
    object_file_extension = "o"
    static_library_extension = "a"
    shared_library_name_default_prefix = "lib"
    shared_library_name_format = "{}.so"
    shared_library_versioned_name_format = "{}.so.{}"
    if ctx.attrs.linker_type == "wasm":
        pass
    elif host_info().os.is_macos:
        archiver_supports_argfiles = False
        linker_type = LinkerType("darwin")
        pic_behavior = PicBehavior("always_enabled")
    elif host_info().os.is_windows:
        fail("unsupported at this time, probably just toolchain_alias() to a system_cxx_toolchain")
        # # msvc_tools = ctx.attrs.msvc_tools[VisualStudio]
        # archiver_args = [msvc_tools.lib_exe]
        # archiver_type = "windows"
        # asm_compiler = msvc_tools.ml64_exe
        # asm_compiler_type = "windows_ml64"
        # if compiler == "cl.exe":
        #     compiler = msvc_tools.cl_exe
        # cxx_compiler = compiler
        # if cvtres_compiler == "cvtres.exe":
        #     cvtres_compiler = msvc_tools.cvtres_exe
        # if rc_compiler == "rc.exe":
        #     rc_compiler = msvc_tools.rc_exe
        # if linker == "link.exe":
        #     linker = msvc_tools.link_exe
        # linker = _windows_linker_wrapper(ctx, linker)
        # linker_type = LinkerType("windows")
        # binary_extension = "exe"
        # object_file_extension = "obj"
        # static_library_extension = "lib"
        # shared_library_name_default_prefix = ""
        # shared_library_name_format = "{}.dll"
        # shared_library_versioned_name_format = "{}.dll"
        # pic_behavior = PicBehavior("not_supported")

    if ctx.attrs.compiler_type == "clang":
        llvm_link = RunInfo(args = ["llvm-link"])
    else:
        llvm_link = None

    if ctx.attrs.linker_type != None:
        linker_type = LinkerType(ctx.attrs.linker_type)

    # With split debug info, the prelude passes a GNU linker --rewrite-content-based-dwo-paths, for
    # a wrapper that writes the real paths of the debug info into the linked file. buck2 does not
    # publish Meta's wrapper, so wrap the linker with ours. Darwin links get no such arguments.
    #
    # The prelude lists the objects in an archive as debug info only for a thin archive. The debug
    # info of an object in a normal archive keeps its placeholder path, so use thin archives.
    archive_contents = "normal"
    if (
        SplitDebugMode(ctx.attrs.split_debug_mode) != SplitDebugMode("none") and
        linker_type == LinkerType("gnu")
    ):
        archive_contents = "thin"
        linker = cmd_script(
            actions = ctx.actions,
            name = "dwo_paths_linker",
            cmd = cmd_args(ctx.attrs.dwo_paths_linker[RunInfo], linker),
        )

    # apparently hidden=str does nothing, so we write an empty file with the filename set to the hidden value
    linker_flags_hidden = ctx.actions.write(kmart_cxx.linker_flags_hidden, "")
    compiler_flags_hidden = ctx.actions.write(kmart_cxx.compiler_flags_hidden, "")

    return [DefaultInfo()] + cxx_toolchain_infos(
        platform_name = "kmart_cxx",
        internal_tools = ctx.attrs.internal_tools[CxxInternalTools],
        linker_info = LinkerInfo(
            linker = RunInfo(args = linker),
            linker_flags = cmd_args(ctx.attrs.link_flags, hidden = linker_flags_hidden),
            post_linker_flags = ctx.attrs.post_link_flags,
            archiver = RunInfo(args = archiver_args),
            archive_contents = archive_contents,
            archiver_type = archiver_type,
            archiver_supports_argfiles = archiver_supports_argfiles,
            supports_content_based_paths_for_archiving = True,
            generate_linker_maps = False,
            lto_mode = map_val(LtoMode, ctx.attrs.lto_mode),
            type = linker_type,
            link_binaries_locally = False,
            archive_objects_locally = False,
            use_archiver_flags = True,
            static_dep_runtime_ld_flags = [],
            static_pic_dep_runtime_ld_flags = [],
            shared_dep_runtime_ld_flags = [],
            independent_shlib_interface_linker_flags = [],
            shlib_interfaces = ShlibInterfacesMode("disabled"),
            link_style = LinkStyle(ctx.attrs.link_style),
            link_weight = ctx.attrs.link_weight or 1,
            binary_extension = binary_extension,
            object_file_extension = object_file_extension,
            shared_library_name_default_prefix = shared_library_name_default_prefix,
            shared_library_name_format = shared_library_name_format,
            shared_library_versioned_name_format = shared_library_versioned_name_format,
            static_library_extension = static_library_extension,
            force_full_hybrid_if_capable = False,
            is_pdb_generated = is_pdb_generated(linker_type, ctx.attrs.link_flags),
            link_ordering = ctx.attrs.link_ordering,
        ),
        binary_utilities_info = BinaryUtilitiesInfo(
            # These resolve via the PATH set up by the entrypoint's env_dump.
            nm = RunInfo(args = ["nm"]),
            objcopy = RunInfo(args = ["objcopy"]),
            objdump = RunInfo(args = ["objdump"]),
            ranlib = RunInfo(args = ["ranlib"]),
            strip = RunInfo(args = ["strip"]),
            dwp = RunInfo(args = ["dwp"]),
        ),
        cxx_compiler_info = CxxCompilerInfo(
            compiler = RunInfo(args = [cxx_compiler]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = cmd_args(ctx.attrs.cxx_flags, hidden = compiler_flags_hidden),
            compiler_type = ctx.attrs.compiler_type,
        ),
        c_compiler_info = CCompilerInfo(
            compiler = RunInfo(args = [compiler]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = cmd_args(ctx.attrs.c_flags, hidden = compiler_flags_hidden),
            compiler_type = ctx.attrs.compiler_type,
        ),
        as_compiler_info = AsCompilerInfo(
            compiler = RunInfo(args = [compiler]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = [],
            compiler_type = ctx.attrs.compiler_type,
        ),
        asm_compiler_info = AsmCompilerInfo(
            compiler = RunInfo(args = [asm_compiler]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = [],
            compiler_type = asm_compiler_type,
        ),
        cvtres_compiler_info = CvtresCompilerInfo(
            compiler = RunInfo(args = [cvtres_compiler]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = ctx.attrs.cvtres_flags,
            compiler_type = ctx.attrs.compiler_type,
        ),
        rc_compiler_info = RcCompilerInfo(
            compiler = RunInfo(args = [rc_compiler]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = ctx.attrs.rc_flags,
            compiler_type = ctx.attrs.compiler_type,
        ),
        header_mode = HeaderMode("symlink_tree_only"),
        cpp_dep_tracking_mode = ctx.attrs.cpp_dep_tracking_mode,
        pic_behavior = pic_behavior,
        llvm_link = llvm_link,
        bolt_enabled = False,
        split_debug_mode = SplitDebugMode(ctx.attrs.split_debug_mode),
        # A binary that links a shared library from the build finds it through a symlink tree
        # next to it and an rpath. The prelude did this for Rust binaries before buck2 287c3b8b.
        runtime_dependency_handling = RuntimeDependencyHandling("symlink"),
    )

def _windows_linker_wrapper(ctx: AnalysisContext, linker: cmd_args) -> cmd_args:
    # Linkers pretty much all support @file.txt argument syntax to insert
    # arguments from the given text file, usually formatted one argument per
    # line.
    #
    # - GNU ld: https://gcc.gnu.org/onlinedocs/gcc/Overall-Options.html
    # - lld is command line compatible with GNU ld
    # - MSVC link.exe: https://learn.microsoft.com/en-us/cpp/build/reference/linking?view=msvc-170#link-command-files
    #
    # However, there is inconsistency in whether they support nesting of @file
    # arguments inside of another @file.
    #
    # We wrap the linker to flatten @file arguments down to 1 level of nesting.
    return cmd_script(
        ctx = ctx,
        name = "windows_linker",
        cmd = cmd_args(
            ctx.attrs.linker_wrapper[RunInfo],
            linker,
        ),
        os = Os("windows"),
    )

kmart_cxx_toolchain = rule(
    impl = _kmart_cxx_toolchain_impl,
    attrs = {
        "c_flags": attrs.list(attrs.string(), default = []),
        "compiler": attrs.string(default = "cl.exe" if host_info().os.is_windows else kmart_cxx.compiler),
        "compiler_type": attrs.string(default = "windows" if host_info().os.is_windows else kmart_cxx.compiler_type),  # one of CxxToolProviderType
        "cpp_dep_tracking_mode": attrs.string(default = "makefile"),
        "cvtres_compiler": attrs.string(default = "cvtres.exe"),
        "cvtres_flags": attrs.list(attrs.string(), default = []),
        "cxx_compiler": attrs.string(default = "cl.exe" if host_info().os.is_windows else kmart_cxx.cxx_compiler),
        "cxx_flags": attrs.list(attrs.string(), default = []),
        "dwo_paths_linker": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/ainc/toolchains:dwo_paths_linker")),
        "link_flags": attrs.list(attrs.string(), default = []),
        "link_ordering": attrs.option(attrs.enum(LinkOrdering.values()), default = None),
        "link_style": attrs.string(default = "shared"),
        "link_weight": attrs.option(attrs.int(), default = None),
        "linker": attrs.string(default = "link.exe" if host_info().os.is_windows else kmart_cxx.cxx_compiler),
        "linker_type": attrs.option(attrs.string(), default = None),
        "linker_wrapper": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "prelude//cxx/tools:linker_wrapper")),
        "lto_mode": attrs.enum(LtoMode.values(), default = "none"),
        "make_comp_db": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "prelude//cxx/tools:make_comp_db")),
        # "_cxx_tools_info": attrs.exec_dep(providers = [CxxToolsInfo], default = "prelude//toolchains/msvc:msvc_tools" if host_info().os.is_windows else "prelude//toolchains/cxx/clang:path_clang_tools"),
        "post_link_flags": attrs.list(attrs.string(), default = []),
        "rc_compiler": attrs.string(default = "rc.exe"),
        "rc_flags": attrs.list(attrs.string(), default = []),
        "split_debug_mode": attrs.enum(SplitDebugMode.values(), default = "none"),
        "internal_tools": attrs.default_only(attrs.exec_dep(providers = [CxxInternalTools], default = "prelude//cxx/tools:internal_tools")),
    },
    is_toolchain_rule = True,
)
