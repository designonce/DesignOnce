# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# Tools for x86_64-pc-windows-msvc cross builds on kmart. The MSVC CRT and
# Windows SDK are not here; buck2 downloads them (oss//build/ainc/build_defs/xwin).
{
  pkgs,
  llvmPackages,
  wine,
}: let
  buckconfig_string = import ./buckconfig.nix "local-remote-execution/lre-windows.nix in the open-source nix/ folder";

  # clang-unwrapped, not the nix cc wrapper: the wrapper adds Linux glibc
  # include and lib paths from NIX_CFLAGS_COMPILE / NIX_LDFLAGS, which the
  # kmart entrypoint exports for the Linux toolchain.
  kmart_windows_toolchains = {
    kmart_cxx_windows = {
      clang = "${llvmPackages.clang-unwrapped}/bin/clang";
      clangxx = "${llvmPackages.clang-unwrapped}/bin/clang++";
      lld_link = "${llvmPackages.lld}/bin/lld-link";
      llvm_lib = "${llvmPackages.llvm}/bin/llvm-lib";
      llvm_nm = "${llvmPackages.llvm}/bin/llvm-nm";
      llvm_objcopy = "${llvmPackages.llvm}/bin/llvm-objcopy";
      llvm_objdump = "${llvmPackages.llvm}/bin/llvm-objdump";
      llvm_ranlib = "${llvmPackages.llvm}/bin/llvm-ranlib";
      llvm_strip = "${llvmPackages.llvm}/bin/llvm-strip";
    };
    kmart_wine = {
      wine = "${wine}/bin/wine";
    };
  };

  buckconfig_text = buckconfig_string kmart_windows_toolchains;
  kmart_windows_toolchains_file = pkgs.writeText "kmart-windows-toolchains.ini" buckconfig_text;
in {inherit buckconfig_text kmart_windows_toolchains_file;}
