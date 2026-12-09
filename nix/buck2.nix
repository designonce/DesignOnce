# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
{
  fetchFromGitHub,
  crane,
  pkgs,
}: let
  cargo = import ./cargo_builder.nix {inherit pkgs crane;};

  # if you change this version, set `sha256 = "sha256-pobxaSIrt7O/vK5vUTBVkCcD76w3Im64IeP7H9zyfpI=";` below, build, then set it to
  # what nix claims about.
  #
  # upstream main, 2026-10-31
  rev = "c2ab48829d9293e94d39029d00eec7860f34d0e3";

  src = pkgs.applyPatches {
    src = fetchFromGitHub {
      owner = "facebook";
      repo = "buck2";
      rev = rev;
      sha256 = "sha256-9rv7Wrd4ukfV99xTya8cpjzeUYKx1AIhj33vG5dwC2U=";
    };
    patches = [
      # rust-project always writes `sysroot_src` to rust-project.json (rust-analyzer does not add
      # `std` and `core` as dependencies of crates otherwise). Without `rust.sysroot_src_path` in
      # .buckconfig it uses `${sysroot}/lib/rustlib/src/rust/library` of `rustc --print=sysroot`,
      # and it checks that the directory has the standard library source. Adds `--sysroot-src`
      # next to `--sysroot` and `--prefer-rustup-managed-toolchain`, with the same checks.
      ./patches/buck2-rust-project-sysroot.patch
      # https://github.com/meta/buck2/pull/1366: set the platform in the REAPI Action message as
      # well as the Command message, where REAPI v2.8 deprecated it.
      ./patches/buck2-action-platform.patch
      # https://github.com/facebook/buck2/pull/1463: check that an action made its declared outputs
      # before uploading its result to the action cache, not after.
      ./patches/buck2-check-outputs-before-upload.patch
    ];
  };

  # Upstream's Cargo.lock at the revision above.
  cargoLock = ./buck2-Cargo.lock;

  # Hashes of the lockfile's git dependencies. Some revisions (grpc-rust's) are on no branch, so
  # crane's default of builtins.fetchGit cannot fetch them. Regenerate with `nix-prefetch-git`.
  outputHashes = {
    "git+https://github.com/dahosek/finl_unicode.git?rev=a1892f26245529f2ef3877a9ebd610c96cec07a6#a1892f26245529f2ef3877a9ebd610c96cec07a6" = "sha256-38S6XH4hldbkb6NP+s7lXa/NR49PI0w3KYqd+jPHND0=";
    "git+https://github.com/fbsource/darwin-libproc?rev=f73ddb1002d51ae74c1b41670fae56bd5896b7a3#f73ddb1002d51ae74c1b41670fae56bd5896b7a3" = "sha256-acLQy6I23g/bcObbBSpX/fWUQ+iVCAGSQVhiXyTZ8E4=";
    "git+https://github.com/grpc/grpc-rust?rev=de65d0a48783869d89b7d8d4a65ce703f1612249#de65d0a48783869d89b7d8d4a65ce703f1612249" = "sha256-0l1N7d+Rzae9Tex1AhpiN2YBqfa52uMQfftOETJQDMI=";
    "git+https://github.com/jsgf/rust-bindgen?rev=4d385d21c160e6ee1f443aeb7e00528a1dc7fd44#4d385d21c160e6ee1f443aeb7e00528a1dc7fd44" = "sha256-Rdo7+ASmOUBgpG068qQnQo9jl84Cl8c7KWh66y35QdA=";
    "git+https://github.com/Nero5023/perf-event.git?rev=6dae86b6d4807acec081e6dc0a53167f57f8c0f4#6dae86b6d4807acec081e6dc0a53167f57f8c0f4" = "sha256-Mvfp41Q9g9Z9xgdzFEdIdH/96YeCxrrSl2Vsm6geGMQ=";
    "git+https://github.com/rust-lang/backtrace-rs?rev=df979dcf80027eb047d7bb9e0874710c15009f31#df979dcf80027eb047d7bb9e0874710c15009f31" = "sha256-LQ/lvsn9BKVj8Xhi+5mosvSrswJ+wiuA6FEUtU0Kb90=";
    "git+https://github.com/rustls/rustls-native-certs?rev=9734b4cc0bfa88224e0fc49867abafa1c56fa28d#9734b4cc0bfa88224e0fc49867abafa1c56fa28d" = "sha256-ER9x+BZHNVMg1oLO0rdx5YhrD9el17JLVDeoVkc42lY=";
    "git+https://github.com/wezterm/wezterm.git?rev=05343b387085842b434d267f91b6b0ec157e4331#05343b387085842b434d267f91b6b0ec157e4331" = "sha256-V6WvkNZryYofarsyfcmsuvtpNJ/c3O+DmOKNvoYPbmA=";
    "git+https://github.com/z-galaxy/zbus?rev=40d8995fa012652c1b1e1e9bd96e54327024be09#40d8995fa012652c1b1e1e9bd96e54327024be09" = "sha256-9NCjcsY7AuGHQ9x4/UJUFTjIMUqVWJnHLY83dKmwhLc=";
  };

  # buck2 builds with a specific nightly rust version.
  # Check the rust-toolchain.toml in the repo for your chosen revision, the `channel = ...` field.
  nightly = "2026-08-15";

  maybeDarwinDeps = pkgs.lib.optionals pkgs.stdenv.isDarwin (with pkgs.darwin.apple_sdk.frameworks; [
    SystemConfiguration
    CoreServices
    CoreFoundation
    IOKit
    Security
  ]);

  common = {
    inherit src cargoLock nightly outputHashes;

    # otherwise openssl complains
    buildInputs = [pkgs.pkg-config pkgs.openssl pkgs.protobuf] ++ maybeDarwinDeps;
    # buck2 uses a lot of protobuf. depends on tonic as well
    nativeBuildInputs = [pkgs.protobuf];
    doCheck = false;
    version = rev;
  };

  buildBinary = pname:
    cargo.buildPackageOnly (
      common
      // {
        inherit pname;
        cargoExtraArgs = "-p ${pname}";

        # buck requires you to use these env vars if you are overriding PROTOC
        # otherwise it builds protoc from source and then fails
        BUCK2_BUILD_PROTOC = "${pkgs.protobuf}/bin/protoc";
        BUCK2_BUILD_PROTOC_INCLUDE = "${pkgs.protobuf}/include";
      }
    );

  reindeer = let
    # upstream main, 2026-10-18
    rev = "148a60e88d1fddbd3908ac7c9fda18f15fd02682";
  in
    cargo.buildPackageOnly {
      pname = "reindeer";
      version = rev;
      src = pkgs.applyPatches {
        src = fetchFromGitHub {
          owner = "facebookincubator";
          repo = "reindeer";
          inherit rev;
          sha256 = "sha256-KgCz085bltBlc1GCYwAdLyRYzfvLTza3NsvGvF9d6DM=";
        };
        patches = [
          # Treats a path dependency outside third_party_dir like a workspace member: no targets
          # for it, but its dependencies are generated. The private repo's crates depend on the
          # oss/ crates by path, and upstream fails on them ("crate sources would be inaccessible
          # from the generated BUCK file"). The other way to skip them is an `omit_targets` fixup,
          # which cannot be in the fixups folder both repos share: in the public repo the oss/
          # crates are workspace members, and reindeer then leaves out their dependencies.
          ./patches/reindeer-path-deps-outside-third-party-dir.patch
          # A relative `fixups_dir` stays relative when reindeer.toml is in the current folder, and
          # reindeer then panics ("root dir not prefix of other?") working out paths in the BUCK
          # file from it. Makes it canonical, as `third_party_dir` is.
          ./patches/reindeer-canonical-fixups-dir.patch
        ];
      };
      # Upstream's Cargo.lock has no checksum for rustls-native-certs, which crane needs to vendor
      # it. This is that file with the checksum added (from the crates.io index).
      cargoLock = ./reindeer-Cargo.lock;
      # Keep in sync with the `channel` in the repo's rust-toolchain file for the rev above.
      nightly = "2026-07-05";
      doCheck = false;
      buildInputs = [pkgs.pkg-config pkgs.openssl] ++ maybeDarwinDeps;
      nativeBuildInputs = [pkgs.pkg-config];
    };

  # Buck2 target determinator: given a set of changed files, works out which
  # targets are impacted. `supertd` is the multicall binary — `supertd targets`
  # dumps the buck2 graph, `supertd btd` diffs two dumps.
  supertd = let
    # tag: 2026-07-24
    rev = "e1755e81010e2462402a0320d9c677f51614b1de";
  in
    cargo.buildPackageOnly {
      pname = "supertd";
      version = rev;
      src = fetchFromGitHub {
        owner = "facebookincubator";
        repo = "buck2-change-detector";
        inherit rev;
        sha256 = "sha256-ADHUyPlYTOVOMS7zGDbp0636onKH9VU6SJsjuzs4WrM=";
      };
      # Cargo.lock is gitignored upstream, so we vendor one. Regenerate the same
      # way: check out the rev, `cargo generate-lockfile`,
      # copy the result here.
      cargoLock = ./supertd-Cargo.lock;
      # td_util/src/buck uses #![feature(exit_status_error)]. Keep in sync with
      # the `channel` in the repo's rust-toolchain file for the rev above.
      nightly = "2026-04-11";
      cargoExtraArgs = "-p supertd";
      doCheck = false;
      buildInputs = maybeDarwinDeps;
    };

  # for reindeer vendor.
  # this should probably just be a library dependency of reindeer
  cargo-local-registry = cargo.buildPackageOnly {
    src = fetchFromGitHub {
      owner = "cormacrelf";
      repo = "cargo-local-registry";
      # v0.2.7, 2024-09-04, plus one commit, see https://github.com/dhovart/cargo-local-registry/pull/194
      rev = "f1987e9cdc3c8d3e94700fa74f9f822032647e1a";
      sha256 = "sha256-dzdcdM2TJTqRvK44oJtSKOwishTouY5+PNsgfcMikus=";
    };
    doCheck = false;
    buildInputs = [pkgs.pkg-config pkgs.openssl] ++ maybeDarwinDeps;
    nativeBuildInputs = [pkgs.pkg-config];
  };
in {
  buck2 = buildBinary "buck2";
  rust-project = buildBinary "rust-project";
  inherit reindeer;
  inherit cargo-local-registry;
  inherit supertd;
}
