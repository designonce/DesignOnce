# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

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
load("@prelude//linking:link_info.bzl", "LinkStyle")
load("@prelude//utils:buckconfig.bzl", "read_string")
load(":apple_sdk.bzl", "AppleSdkToolchainInfo")

def _read(key: str) -> str:
    return read_string("kmart_cxx_macos", key, root_cell = True, default = "")

def _kmart_cxx_macos_toolchain_impl(ctx: AnalysisContext) -> list[Provider]:
    sdk = ctx.attrs.sdk[AppleSdkToolchainInfo]
    target_flags = [
        "--target=" + ctx.attrs.target_triple,
        "-isysroot",
        sdk.sdk_root,
        "-mmacosx-version-min=" + sdk.deployment_target,
    ]
    llvm_bin = ctx.attrs.llvm_bin
    compiler_flags = cmd_args(target_flags)

    # Linux's libc++ is irrelevant to the target. Use the C++ headers in the SDK.
    cxx_flags = cmd_args(compiler_flags, "-nostdinc++", "-isystem", sdk.sdk_root + "/usr/include/c++/v1")
    linker_flags = cmd_args(target_flags, "-fuse-ld=lld", "--ld-path=" + ctx.attrs.ld64_lld, "-Wl,-dead_strip")
    availability_object = ctx.actions.declare_output("os_version_check.o")
    ctx.actions.run(
        cmd_args(ctx.attrs.clang, target_flags, "-O2", "-fvisibility=hidden", "-c", ctx.attrs.os_version_check, "-o", availability_object.as_output()),
        category = "apple_availability_compile",
    )
    availability_archive = ctx.actions.declare_output("libclang_rt.availability.a")
    ctx.actions.run(
        cmd_args(llvm_bin + "/llvm-ar", "rcs", availability_archive.as_output(), availability_object),
        category = "apple_availability_archive",
    )
    return [DefaultInfo()] + cxx_toolchain_infos(
        platform_name = "kmart_cxx_macos",
        internal_tools = ctx.attrs.internal_tools[CxxInternalTools],
        linker_info = LinkerInfo(
            linker = RunInfo(args = [ctx.attrs.clangxx]),
            linker_flags = linker_flags,
            post_linker_flags = [availability_archive],
            archiver = RunInfo(args = [llvm_bin + "/llvm-ar"]),
            archiver_type = "gnu",
            archiver_supports_argfiles = True,
            supports_content_based_paths_for_archiving = True,
            generate_linker_maps = False,
            type = LinkerType("darwin"),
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
            binary_extension = "",
            object_file_extension = "o",
            shared_library_name_default_prefix = "lib",
            shared_library_name_format = "{}.dylib",
            shared_library_versioned_name_format = "{}.{}.dylib",
            static_library_extension = "a",
            force_full_hybrid_if_capable = False,
            is_pdb_generated = False,
        ),
        binary_utilities_info = BinaryUtilitiesInfo(
            nm = RunInfo(args = [llvm_bin + "/llvm-nm"]),
            objcopy = RunInfo(args = [llvm_bin + "/llvm-objcopy"]),
            objdump = RunInfo(args = [llvm_bin + "/llvm-objdump"]),
            ranlib = RunInfo(args = [llvm_bin + "/llvm-ranlib"]),
            strip = RunInfo(args = [llvm_bin + "/llvm-strip"]),
            dwp = None,
        ),
        cxx_compiler_info = CxxCompilerInfo(
            compiler = RunInfo(args = [ctx.attrs.clangxx]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = cxx_flags,
            compiler_type = "clang",
        ),
        c_compiler_info = CCompilerInfo(
            compiler = RunInfo(args = [ctx.attrs.clang]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = compiler_flags,
            compiler_type = "clang",
        ),
        as_compiler_info = AsCompilerInfo(
            compiler = RunInfo(args = [ctx.attrs.clang]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = compiler_flags,
            compiler_type = "clang",
        ),
        asm_compiler_info = AsmCompilerInfo(
            compiler = RunInfo(args = [ctx.attrs.clang]),
            supports_content_based_paths = True,
            preprocessor_flags = [],
            compiler_flags = compiler_flags,
            compiler_type = "clang",
        ),
        header_mode = HeaderMode("symlink_tree_only"),
        cpp_dep_tracking_mode = "makefile",
        pic_behavior = PicBehavior("always_enabled"),
    )

kmart_cxx_macos_toolchain = rule(
    impl = _kmart_cxx_macos_toolchain_impl,
    attrs = {
        "clang": attrs.string(default = _read("clang")),
        "clangxx": attrs.string(default = _read("clangxx")),
        "ld64_lld": attrs.string(default = _read("ld64_lld")),
        "llvm_bin": attrs.string(default = _read("llvm_bin")),
        "os_version_check": attrs.string(default = _read("os_version_check")),
        "target_triple": attrs.string(),
        "sdk": attrs.toolchain_dep(providers = [AppleSdkToolchainInfo], default = "toolchains//:apple-sdk"),
        "internal_tools": attrs.default_only(attrs.exec_dep(providers = [CxxInternalTools], default = "prelude//cxx/tools:internal_tools")),
    },
    is_toolchain_rule = True,
)
