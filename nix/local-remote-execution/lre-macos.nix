# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
{
  pkgs,
  llvmPackages,
  # Apple's macOS SDK (../apple-sdk.nix), or null when the user has not accepted Apple's SDK
  # licence. Without it the toolchains file has no [kmart_apple_sdk] section, and macOS builds stop
  # with a message that names the licence (build/ainc/toolchains/apple_sdk.bzl).
  sdk ? null,
  darling ?
    if pkgs.stdenv.hostPlatform.system == "x86_64-linux"
    then import ../darling.nix {inherit pkgs llvmPackages;}
    else null,
}: let
  buckconfig_string = import ./buckconfig.nix "local-remote-execution/lre-macos.nix in the open-source nix/ folder";
  # Unlike the SDK, compiler-rt belongs to the compiler version. Availability
  # guards call this helper even when every API they guard is weakly linked.
  osVersionCheck = pkgs.fetchurl {
    url = "https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-${llvmPackages.llvm.version}/compiler-rt/lib/builtins/os_version_check.c";
    sha256 = "37accdfb259f9228c1e5049e8bc3dcc2c996fa17c7fda542eed977237af71a9e";
  };
  # No Darwin setup hooks or libraries enter the Linux kmart-env. Both target
  # architectures use these Linux executables with explicit target and sysroot flags.
  toolchains =
    pkgs.lib.optionalAttrs (sdk != null) {
      kmart_apple_sdk = {
        developer_dir = "${sdk}";
        sdk_root = "${sdk}/${sdk.sdkRelativePath}";
        version = sdk.version;
      };
    }
    // {
      kmart_cxx_macos = {
        clang = "${llvmPackages.clang-unwrapped}/bin/clang";
        clangxx = "${llvmPackages.clang-unwrapped}/bin/clang++";
        ld64_lld = "${llvmPackages.lld}/bin/ld64.lld";
        llvm_bin = "${llvmPackages.llvm}/bin";
        os_version_check = "${osVersionCheck}";
      };
    }
    // pkgs.lib.optionalAttrs (darling != null) {
      kmart_darling = {
        darling = "${darling}/bin/darling";
        mode = "shell";
      };
    };
  buckconfig_text = buckconfig_string toolchains;
  kmart_macos_toolchains_file = pkgs.writeText "kmart-macos-toolchains.ini" buckconfig_text;
in {inherit sdk darling buckconfig_text kmart_macos_toolchains_file;}
