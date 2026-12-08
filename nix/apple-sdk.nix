# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
{
  lib,
  fetchurl,
  runCommand,
  pbzx,
  cpio,
  jq,
  # Apple's SDK licence allows use only on Apple-branded computers. The download happens only when
  # the caller passes true, after the user has accepted that licence (ACCEPT_APPLE_SDK_LICENSE=1 in
  # the public flake; see build/macos/README.md).
  acceptLicense ? false,
  version ? "26.5",
  url ? "https://swcdn.apple.com/content/downloads/09/08/047-91568-A_Y1CFZWQCD4/4xekpyz43i26dbp4enxfro8eb1q7wiujh5/CLTools_macOSNMOS_SDK.pkg",
  hash ? "sha256-XwRFeM14o6m5yWWkLVa61gnuXSUuHU5qp8Qvw/Nf7ns=",
}: let
  src =
    if acceptLicense
    then fetchurl {inherit url hash;}
    else
      throw ''
        nix/apple-sdk.nix downloads Apple's macOS SDK, which is under Apple's Xcode and Apple SDKs
        Agreement. That agreement allows use only on Apple-branded computers. To accept it and
        download the SDK, set ACCEPT_APPLE_SDK_LICENSE=1 and enter the dev shell with --impure (see
        build/macos/README.md).
      '';
  sdkPath = "Platforms/MacOSX.platform/Developer/SDKs/MacOSX${version}.sdk";
in
  runCommand "apple-sdk-${version}" {
    nativeBuildInputs = [pbzx cpio jq];
    passthru = {
      inherit version;
      sdkRelativePath = sdkPath;
    };
    meta.platforms = lib.platforms.linux;
  } ''
    # The SDK-only CLT payload needs no Apple executable to extract on Linux.
    pbzx ${src} | cpio -idm --quiet
    jq -e --arg version '${version}' '.Version == $version' Library/Developer/CommandLineTools/SDKs/MacOSX${lib.versions.majorMinor version}.sdk/SDKSettings.json
    mkdir -p "$out/$(dirname ${sdkPath})"
    mv Library/Developer/CommandLineTools/SDKs/MacOSX${lib.versions.majorMinor version}.sdk "$out/${sdkPath}"
    ln -s MacOSX${version}.sdk "$out/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"
  ''
