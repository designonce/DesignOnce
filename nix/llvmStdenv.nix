# @vendored
# Adapted from `local-remote-execution/overlays/stdenv.nix` in NativeLink
# (https://github.com/TraceMachina/nativelink), which was Apache-2.0 when this was copied (the
# repository changed its licence in September 2025). The toolchain and the TODO comments below
# come from there.
# Copyright The NativeLink Authors
# SPDX-License-Identifier: Apache-2.0
# Changes by Admix Pty. Ltd. (2025-2026), also under MIT OR Apache-2.0: the `linkGlibc` option
# and the `libc`, `bintools` and `nixSupport` overrides that use it, and a different argument list.
{
  pkgs,
  llvmPackages,
  # A C library to compile and link against instead of nixpkgs' glibc (glibc-link.nix).
  linkGlibc ? null,
  ...
}: let
  clang =
    if linkGlibc == null
    then llvmPackages.clangUseLLVM
    else
      llvmPackages.clangUseLLVM.override (old: {
        libc = linkGlibc;
        bintools = old.bintools.override {
          libc = linkGlibc;
          # Binaries name nixpkgs' dynamic linker itself, so they run where only nixpkgs' glibc is
          # in /nix/store, such as the CI images.
          sharedLibraryLoader = pkgs.lib.getLib pkgs.glibc;
        };
        # nixpkgs' shared libraries (libgcc_s, libc++) were linked against nixpkgs' glibc and use
        # its newer symbols, which linkGlibc's libraries lack. They run with nixpkgs' glibc, which
        # has them, so the linker must not check them.
        nixSupport =
          old.nixSupport
          // {
            cc-ldflags = (old.nixSupport.cc-ldflags or []) ++ ["--allow-shlib-undefined"];
          };
      });

  llvmToolchain =
    pkgs.overrideCC
    (
      llvmPackages.libcxxStdenv.override {
        targetPlatform =
          pkgs.stdenv.targetPlatform
          // {
            useLLVM = true;
          };
      }
    )
    clang;

  toolchain =
    if pkgs.stdenv.targetPlatform.isDarwin
    then llvmToolchain # Mold doesn't support darwin.
    else pkgs.useMoldLinker llvmToolchain;
in
  # This toolchain uses Clang as compiler, Mold as linker, libc++ as C++
  # standard library and compiler-rt as compiler runtime. Resulting rust
  # binaries depend dynamically linked on the nixpkgs distribution of glibc.
  # C++ binaries additionally depend dynamically on libc++, libunwind and
  # libcompiler-rt. Due to a bug we also depend on libgcc_s.
  #
  # TODO(aaronmondal): At the moment this toolchain is only used for the Cargo
  # build. The Bazel build uses a different mostly hermetic LLVM toolchain. We
  # should merge the two by generating the Bazel cc_toolchain from this stdenv.
  # This likely requires a rewrite of
  # https://github.com/bazelbuild/bazel-toolchains as the current implementation
  # has poor compatibility with custom container images and doesn't support
  # generating toolchain configs from image archives.
  #
  # TODO(aaronmondal): Due to various issues in the nixpkgs LLVM toolchains
  # we're not getting a pure Clang/LLVM toolchain here. My guess is that the
  # runtimes were not built with the degenerate LLVM toolchain but with the
  # regular GCC stdenv from nixpkgs.
  #
  # For instance, outputs depend on libgcc_s since libcxx seems to have been was
  # built with a GCC toolchain. We're also not using builtin atomics, or at
  # least we're redundantly linking libatomic.
  #
  # Fix this as it fixes a large number of issues, including better
  # cross-platform compatibility, reduced closure size, and
  # static-linking-friendly licensing. This requires building the llvm project
  # with the correct multistage bootstrapping process.
  toolchain
