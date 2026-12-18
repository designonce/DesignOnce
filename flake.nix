# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
{
  description = "golf dev shell";

  inputs = {
    # The private repo's flake takes this flake as an input and uses its nixpkgs, crane, flake-parts
    # and dev shell parts, so both repos build with the same toolchains.
    nixpkgs.url = "nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # glibc 2.34, which the Buck toolchain links against (nix/glibc-link.nix), so Linux binaries run
    # on distributions with glibc 2.34 or newer. nixos-22.05 is the last release with it.
    nixpkgs-glibc.url = "github:NixOS/nixpkgs/nixos-22.05";
    # also builds rust packages
    crane.url = "github:ipetkov/crane";
    flake-parts.url = "github:hercules-ci/flake-parts";
    # Runs programs with the host's GPU driver (nix/gpu.nix). Its latest commit, patched in
    # nix/patches/nixgl-*.patch.
    nixgl = {
      url = "github:nix-community/nixGL/b6105297e6f0cd041670c3e8628394d4ee247ed5";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs @ {
    nixpkgs,
    rust-overlay,
    crane,
    flake-parts,
    nixgl,
    ...
  }:
    flake-parts.lib.mkFlake {inherit inputs;}
    {
      # aarch64-darwin builds macOS targets on a Mac (build/macos/README.md); Linux builds everything.
      systems = ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
      perSystem = {system, ...}: let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [(import rust-overlay)];
        };
        # The dev shell parts. `options` are nix/shell.nix's optional arguments.
        mkShellParts = options:
          import ./nix/shell.nix ({
              inherit pkgs crane nixpkgs nixgl;
              inherit (inputs) nixpkgs-glibc;
            }
            // options);
        # Apple's macOS SDK is downloaded only when the user accepts Apple's SDK licence with
        # ACCEPT_APPLE_SDK_LICENSE=1. Flakes see environment variables only with --impure. See
        # build/macos/README.md.
        shell = mkShellParts {
          acceptAppleSdkLicense = builtins.getEnv "ACCEPT_APPLE_SDK_LICENSE" == "1";
        };
      in {
        # `default`, and `nvidia` and `mesa` for the GPU driver .gpu_driver chooses (see .envrc).
        devShells = shell.gpuShells (gpu:
          shell.mkDevShell {
            rootMarker = "nix/shell.nix";
            inherit gpu;
          });

        # The private repo's flake builds its dev shell from these, so both shells use one nixpkgs.
        legacyPackages = {inherit pkgs shell mkShellParts;};

        packages =
          {
            inherit (shell) rust-analyzer;
            inherit (shell.buck2-binaries) buck2 rust-project reindeer supertd;
          }
          // pkgs.lib.optionalAttrs (system == "x86_64-linux") {
            darling = shell.lre-macos.darling;
          };
      };
    };
}
