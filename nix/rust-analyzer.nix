# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
{
  pkgs,
  crane,
  fetchFromGitHub,
}: let
  cargo = import ./cargo_builder.nix {inherit pkgs crane;};

  # Altogether these changes match those in the rust-project binary (see ./buck2.nix)
  rev = "2026-05-04";

  # When you are upgrading these deps and direnv keeps getting in the way
  #
  # 1. comment out rust-analyzer-custom in flake.nix (and pkgs.rustup)
  # 2. `CFG_RELEASE=true cargo build --release -p rust-analyzer && mv target/release/rust-analyzer ~/.local/bin` in the RA repo
  # 3. `which rust-analyzer` should now be ~/.local/bin/rust-analyzer, if your PATH lets it override ~/.cargo/bin
  # 4. Test out your changes in the repository. May also need to change .vscode/settings.json (comment out the server.path)
  # 5. Push the changes to your fork; open nix/rust-analyzer.nix, update the commit id.
  # 6. nix build .#rust-analyzer --no-link
  # 7. Uncomment in flake.nix

  src =
    fetchFromGitHub
    {
      owner = "rust-lang";
      repo = "rust-analyzer";
      rev = rev;
      # when you change rev, set this to pkgs.lib.fakeSha256 and then copy the new sha from the error message when you direnv reload
      sha256 = "sha256-AO068PumYkLmubBSjlEQKAsnhVdF1Es7NC25X3KmuOw=";
    };

  maybeDarwinDeps = pkgs.lib.optionals pkgs.stdenv.isDarwin [
    pkgs.darwin.apple_sdk.frameworks.CoreServices
  ];
in
  cargo.buildPackage {
    stableVersion = "1.95.0";
    inherit src;
    # https://github.com/rust-lang/rust-analyzer/blob/b5626032bde6c6d7b7988cffb50fabc67e6d3804/crates/rust-analyzer/build.rs#L9
    # to disable the developer features we must set this environment variable
    CFG_RELEASE = "true";
    cargoExtraArgs = "-p rust-analyzer --bin rust-analyzer";
    pname = "rust-analyzer";
    version = rev;
    buildInputs = [pkgs.cacert] ++ maybeDarwinDeps;
  }
