# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
{
  pkgs,
  llvmPackages ? pkgs.llvmPackages_22,
}: let
  # Darling builds Linux tools and Darwin libraries in the same CMake project.
  # Only the Linux compiler invocations may use Nix's host include/link flags.
  compiler = pkgs.writeShellScriptBin "darling-clang" ''
    previous=""
    for arg in "$@"; do
      if [[ "$previous" = -target || "$previous" = --target ]]; then
        case "$arg" in
          *apple-darwin*) exec ${llvmPackages.clang-unwrapped}/bin/clang "$@" ;;
        esac
      fi
      case "$arg" in
        --target=*apple-darwin*) exec ${llvmPackages.clang-unwrapped}/bin/clang "$@" ;;
      esac
      previous="$arg"
    done
    exec ${llvmPackages.stdenv.cc}/bin/clang "$@"
  '';
  compilerxx = pkgs.writeShellScriptBin "darling-clang++" ''
    previous=""
    for arg in "$@"; do
      if [[ "$previous" = -target || "$previous" = --target ]]; then
        case "$arg" in
          *apple-darwin*) exec ${llvmPackages.clang-unwrapped}/bin/clang++ "$@" ;;
        esac
      fi
      case "$arg" in
        --target=*apple-darwin*) exec ${llvmPackages.clang-unwrapped}/bin/clang++ "$@" ;;
      esac
      previous="$arg"
    done
    exec ${llvmPackages.stdenv.cc}/bin/clang++ "$@"
  '';
  runtime = llvmPackages.stdenv.mkDerivation rec {
    pname = "darling";
    version = "0.1.20260608";
    # The release archive includes the exact submodule sources for this release.
    src = pkgs.fetchurl {
      url = "https://github.com/darlinghq/darling/releases/download/v${version}/darling-source.tar.xz";
      sha256 = "4fc9eb9a94af2aa396d4fafa0b6bbf0bcd7e210170854d143c080de3b5bb8df7";
    };

    nativeBuildInputs = with pkgs; [cmake ninja pkg-config python3 bison flex libcap binutils];
    buildInputs = with pkgs; [libbsd openssl libxml2];
    dontFixCmake = true;
    dontPatchShebangs = true;
    dontCheckForBrokenSymlinks = true;
    cmakeBuildType = " ";
    cmakeFlags = [
      "-DCMAKE_POLICY_VERSION_MINIMUM=3.5"
      "-DCMAKE_C_COMPILER=${compiler}/bin/darling-clang"
      "-DCMAKE_CXX_COMPILER=${compilerxx}/bin/darling-clang++"
      "-DCMAKE_ASM-ATT_COMPILER=${pkgs.binutils}/bin/as"
      "-DTARGET_i386=OFF"
      "-DCOMPONENTS=system"
      "-DCOMPILE_PY2_BYTECODE=OFF"
      "-DENABLE_METAL=OFF"
      "-DDARLING_NO_CCACHE=ON"
    ];
    postPatch = ''
      chmod +x src/external/bootstrap_cmds/migcom.tproj/mig.sh
      patchShebangs src/external/bootstrap_cmds/migcom.tproj/mig.sh \
        src/external/darlingserver/scripts src/external/openssl_certificates/scripts
      # The Nix store cannot supply setuid executables. The launcher below starts
      # the normal Darling environment inside an unprivileged user namespace.
      substituteInPlace src/startup/CMakeLists.txt --replace-fail SETUID ""
      substituteInPlace src/external/basic_cmds/CMakeLists.txt --replace-fail SETGID ""
      substituteInPlace CMakeLists.txt \
        --replace-fail 'install(CODE "execute_process(COMMAND bash ''${DARLING_TOP_DIRECTORY}/tools/shutdown-user.sh)")' ""
    '';
    meta = {
      description = "Darling's stable Darwin runtime for Linux command-line programs";
      homepage = "https://www.darlinghq.org/";
      license = pkgs.lib.licenses.gpl3Plus;
      platforms = ["x86_64-linux"];
      mainProgram = "darling";
    };
  };
  launcher = pkgs.writeShellScript "darling" ''
    set -e
    export DPREFIX="''${DPREFIX:-$HOME/.darling}"
    if [[ -r "$DPREFIX/.init.pid" ]]; then
      darling_pid=$(<"$DPREFIX/.init.pid")
      if [[ "$darling_pid" =~ ^[0-9]+$ && -r "/proc/$darling_pid/comm" ]] \
          && [[ $(<"/proc/$darling_pid/comm") = darlingserver ]]; then
        exec ${pkgs.util-linux}/bin/nsenter --target "$darling_pid" --user \
          --preserve-credentials ${runtime}/bin/darling "$@"
      fi
    fi
    if [[ ! -d "$DPREFIX" ]]; then
      # --version creates the prefix without starting its server. Create mutable
      # directories in the upper layer: store-owned lower directories cannot be
      # written or chowned from an unprivileged user namespace.
      ${pkgs.util-linux}/bin/unshare --user --map-root-user --mount \
        ${runtime}/bin/darling --version >/dev/null 2>&1
      ${pkgs.coreutils}/bin/mkdir -p "$DPREFIX/private/tmp" "$DPREFIX/Users/Shared"
    fi
    exec ${pkgs.util-linux}/bin/unshare --user --map-root-user --mount \
      ${runtime}/bin/darling "$@"
  '';
in
  pkgs.symlinkJoin {
    name = "darling-${runtime.version}";
    inherit (runtime) version meta;
    paths = [runtime];
    postBuild = ''
      rm "$out/bin/darling"
      ln -s ${launcher} "$out/bin/darling"
    '';
  }
