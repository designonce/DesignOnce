# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# The dev shell parts both repos use. The public flake (flake.nix next to this folder) and the
# private repo's flake.nix both call this file, so they get the same toolchains.
{
  pkgs,
  crane,
  nixpkgs,
  nixgl,
  nixpkgs-glibc,
  # Whether the user has accepted Apple's SDK licence, so the dev shell may download Apple's macOS
  # SDK for macOS cross builds (apple-sdk.nix). The public flake sets it from
  # ACCEPT_APPLE_SDK_LICENSE=1.
  acceptAppleSdkLicense ? false,
}: let
  linuxOnly = deps: pkgs.lib.optionals pkgs.stdenv.isLinux deps;

  rust-toolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
  rustfmt-nightly = pkgs.rust-bin.nightly."2026-05-01".default.availableComponents.rustfmt;

  # add rust-analyzer separately because we sometimes want to use a fork, and if you add/remove it from
  # the extensions list, you change the path to rustc and invalidate all build caches.
  rust-analyzer = pkgs.callPackage ./rust-analyzer.nix {inherit crane;};

  buck2-binaries = pkgs.callPackage ./buck2.nix {inherit crane;};
  gpuDrivers = import ./gpu.nix {inherit pkgs nixpkgs nixgl;};

  # keep this up to date with rustc --version --verbose, basically.
  llvmPackages = pkgs.llvmPackages_22;
  # Linux binaries built with customStdenv need glibc 2.34 or newer, not this nixpkgs' glibc.
  linkGlibc =
    if pkgs.stdenv.isLinux
    then
      pkgs.callPackage ./glibc-link.nix {
        oldGlibc = nixpkgs-glibc.legacyPackages.${pkgs.stdenv.hostPlatform.system}.glibc;
      }
    else null;
  # On macOS, nixpkgs' own stdenv: cache.nixos.org has it, and the macOS toolchain does not use it
  # (local-remote-execution/lre-macos.nix).
  customStdenv =
    if pkgs.stdenv.isDarwin
    then pkgs.stdenv
    else pkgs.callPackage ./llvmStdenv.nix {inherit llvmPackages linkGlibc;};
  mkShell = pkgs.mkShell.override {stdenv = customStdenv;};

  # The binaries available to build actions. They are part of the build environment that the
  # toolchain hashes in lre-cc.nix are taken from.
  toolchainBinaryDeps = {python}: [
    python
    rust-toolchain

    pkgs.jq
    pkgs.protobuf
    pkgs.binaryen # wasm-opt
    pkgs.pkg-config

    # tools
    pkgs.which
    pkgs.coreutils
    pkgs.findutils # xargs
    pkgs.bash # not bashInteractive
    pkgs.gnugrep
    pkgs.ripgrep
    pkgs.fd
    pkgs.sd
    pkgs.zstd
    pkgs.gnutar
  ];

  # Libraries that build actions can link to. Not glibc: customStdenv's compiler adds linkGlibc,
  # and a library here would put its headers before libc++'s.
  toolchainLibraryDeps = [
    # customStdenv builds C++ against libc++, so its binaries link libc++.so.1 / libc++abi.so.1.
    llvmPackages.libcxx
  ];

  lre-cc = import ./local-remote-execution/lre-cc.nix {
    inherit pkgs rust-toolchain customStdenv llvmPackages;
    buildInputs = toolchainLibraryDeps;
    # A plain python313: the dev shell's python313.withPackages contains it.
    nativeBuildInputs = toolchainBinaryDeps {python = pkgs.python313;};
  };

  # x86_64-pc-windows-msvc cross toolchain for kmart. Only x86_64-linux, the kmart worker system.
  isX86_64Linux = pkgs.stdenv.hostPlatform.system == "x86_64-linux";
  # Runs x86_64-pc-windows-msvc binaries. vulkanSupport lets winevulkan pass Vulkan through to the
  # host loader, so a Windows binary can render with lavapipe.
  wine = pkgs.wineWow64Packages.minimal.override {vulkanSupport = true;};
  lre-windows = import ./local-remote-execution/lre-windows.nix {
    inherit pkgs llvmPackages wine;
  };
  lre-macos = import ./local-remote-execution/lre-macos.nix {
    inherit pkgs llvmPackages;
    sdk =
      if acceptAppleSdkLicense
      then pkgs.callPackage ./apple-sdk.nix {acceptLicense = true;}
      else null;
  };

  # mdformat plugins are enabled simply by being installed
  python = pkgs.python313.withPackages (ps:
    with ps; [
      mdformat
      mdformat-gfm
      mdformat-frontmatter
    ]);

  bargo = pkgs.writeScriptBin "bargo" ''
    #!${pkgs.runtimeShell}
    # requires ${pkgs.ast-grep}

    exec ${buck2-binaries.buck2}/bin/buck2 run --console=none -v0 oss//build/ainc/bargo:bargo -- "$@"
  '';

  devShellInputs =
    toolchainBinaryDeps {inherit python;}
    ++ toolchainLibraryDeps
    ++ [
      rust-analyzer

      buck2-binaries.buck2
      buck2-binaries.rust-project
      buck2-binaries.reindeer
      # target determinator: `supertd targets` / `supertd btd`
      buck2-binaries.supertd
      pkgs.watchman
      pkgs.bazel-buildtools # buildifier, formats BUCK / .bzl files

      bargo
      # for `bargo add`
      pkgs.ast-grep
      # bargo's interactive prompts
      pkgs.gum

      # Formatters
      rustfmt-nightly # rust
      pkgs.ruff # python
      pkgs.alejandra # nix
      pkgs.taplo # toml
      # mdformat and its plugins are in `python`

      # licences and security advisories of third-party crates (deny.toml)
      pkgs.cargo-deny
      # a published crate's API changes against crates.io (CONTRIBUTING.md, "Versioning")
      pkgs.cargo-semver-checks

      # runs golf_js's tests (oss/bindings/wasm/golf_js)
      pkgs.nodejs

      pkgs.git

      pkgs.typescript # tsc, for the cinema browser test checks and oss/cinema_js

      pkgs.biome # formats and lints oss/cinema_js

      # timing (hyperfine), and on Linux profiling (perf) and allocations (heaptrack)
      pkgs.hyperfine
    ]
    ++ linuxOnly [
      pkgs.perf
      pkgs.heaptrack
    ]
    ++ pkgs.lib.optionals isX86_64Linux [wine lre-macos.darling];

  # Each repo calls this through `gpuShells`, with its own extra inputs and shellHook. `gpu` is the
  # GPU driver of the shell (gpu.nix).
  #
  # The shellHook writes the toolchain sections from local-remote-execution/lre-cc.nix, and
  # `extraToolchains` (more sections, as an attrset), to .buckconfig.d/06-kmart-toolchains.ini, the
  # cinema tool paths, with the driver's Vulkan command for the local GPU tests, to
  # .buckconfig.d/07-cinema-tools.ini, and on x86_64 Linux the Windows cross toolchain from
  # local-remote-execution/lre-windows.nix to .buckconfig.d/07-kmart-windows.ini, and the macOS
  # cross toolchain and SDK from lre-macos.nix to .buckconfig.d/07-kmart-macos.ini on Linux. On a Mac
  # that file has lre-macos.nix's tools and the installed Xcode's SDK.
  #
  # The shellHook runs in whatever folder the shell was started from. It only writes generated files
  # when that folder is the root of the repo the flake belongs to: the folder where `rootMarker` (a
  # path relative to the root) exists. This stops `nix develop ./oss` in the private repo from
  # writing the public file over the private one. `extraGeneratedFiles` maps more paths (relative to
  # the root) to files to write there, under the same check.
  mkDevShell = {
    rootMarker,
    gpu ? "default",
    extraInputs ? [],
    extraShellHook ? "",
    extraToolchains ? {},
    extraGeneratedFiles ? {},
  }:
    mkShell {
      RUST_SRC_PATH = "${rust-toolchain}/lib/rustlib/src/rust/library";

      buildInputs = devShellInputs ++ gpuDrivers.${gpu}.inputs ++ extraInputs;
      shellHook =
        ''
          # if unchanged, don't touch the file, as this triggers buck to see a new filesystem state
          # which shows up as buck unnecessarily waiting for other commands to finish if you direnv
          # reload / open new terminals
          overwrite() {
            local a="$1"
            local b="$2"
            if ! [ -f "$b" ] || ! diff "$a" "$b" 2>&1 >/dev/null; then
              cp "$a" "$b"
              chmod u+w "$b"
            fi
          }

          if [ -f ${rootMarker} ]; then
            mkdir -p .buckconfig.d
            overwrite ${lre-cc.mkToolchainsFile extraToolchains} .buckconfig.d/06-kmart-toolchains.ini
            overwrite ${cinema-tools gpu} .buckconfig.d/07-cinema-tools.ini
            ${pkgs.lib.optionalString isX86_64Linux "overwrite ${lre-windows.kmart_windows_toolchains_file} .buckconfig.d/07-kmart-windows.ini"}
            ${pkgs.lib.optionalString pkgs.stdenv.isLinux "overwrite ${lre-macos.kmart_macos_toolchains_file} .buckconfig.d/07-kmart-macos.ini"}
            ${pkgs.lib.optionalString pkgs.stdenv.isDarwin ''
            # On a Mac, the SDK is the one of the installed Xcode or Command Line Tools.
            macos_ini=$(mktemp)
            { cat ${lre-macos.kmart_macos_toolchains_file}; "$(dirname ${rootMarker})/../build/macos/xcode_sdk_buckconfig.sh"; } > "$macos_ini" \
              && overwrite "$macos_ini" .buckconfig.d/07-kmart-macos.ini
            rm -f "$macos_ini"
          ''}
            ${pkgs.lib.concatStringsSep "\n" (pkgs.lib.mapAttrsToList (dest: src: "overwrite ${src} ${dest}") extraGeneratedFiles)}
          else
            echo "dev shell: not at the repo root, so generated files such as .buckconfig.d/06-kmart-toolchains.ini were not updated" >&2
          fi
        ''
        + extraShellHook;
    };

  cinema-tools = gpuName:
    (import ./cinema-tools.nix {
      inherit pkgs;
      inherit (gpuDrivers.${gpuName}) vulkanRunner;
    }).buckconfig_file;

  # The dev shells by name, from the GPU drivers `mkShellFor` is called with: `default`, `nvidia`
  # and `mesa`.
  gpuShells = mkShellFor: builtins.mapAttrs (name: _: mkShellFor name) gpuDrivers;
in {
  inherit
    rust-analyzer
    buck2-binaries
    lre-cc
    lre-windows
    lre-macos
    mkDevShell
    gpuShells
    ;
}
