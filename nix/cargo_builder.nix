# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
# Simple wrapper around crane that uses llvm + mold linker, can use a custom rust version easily
# and separates the dependencies build from the binary
{
  pkgs,
  crane,
}: let
  # let's build all our binaries with llvm
  # TODO: use an appropriate LLVM (see rust-toolchain.toml), but changing this will invalidate everyone's Nix too much
  customStdenv = p:
    import ./llvmStdenv.nix {
      pkgs = p;
      llvmPackages = p.llvmPackages;
    };
  # A function to build a cargo binary from source
  mapper = args @ {
    stableVersion ? "1.80.0",
    nightly ? null,
    ...
  }: f: let
    rust =
      if (nightly == null)
      then pkgs.rust-bin.stable.${stableVersion}
      else pkgs.rust-bin.nightly.${nightly};

    craneLib = (crane.mkLib pkgs).overrideToolchain rust.default;
    commonArgs =
      {
        stdenv = customStdenv;
        strictDeps = true;
      }
      // args;
  in
    f craneLib commonArgs;
in {
  buildPackage = args:
    mapper args (craneLib: modifiedArgs:
      # Additional target for external dependencies to simplify caching.
      let
        cargoArtifacts = craneLib.buildDepsOnly modifiedArgs;
      in
        craneLib.buildPackage modifiedArgs // {inherit cargoArtifacts;});

  buildPackageOnly = args: mapper args (craneLib: modifiedArgs: craneLib.buildPackage modifiedArgs);
  buildDepsOnly = args: mapper args (craneLib: modifiedArgs: craneLib.buildDepsOnly modifiedArgs);
}
