# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# Tool paths for the cinema browser and GPU rules and the Cinema JS build. The dev shell writes these
# values to .buckconfig.d/07-cinema-tools.ini, so Buck does not depend on a machine-specific default.
# Each tool is the version in the flake.lock nixpkgs.
# `vulkanRunner`, where the shell has a GPU driver (gpu.nix), runs the local GPU tests with it.
{
  pkgs,
  vulkanRunner ? null,
}: let
  playwright = pkgs.playwright-driver;
  # The default browser set also contains Firefox and WebKit. Keep only Chromium and its headless
  # shell, which the browser tests use.
  browsers = playwright.browsers.override {
    withChromium = true;
    withFirefox = false;
    withWebkit = false;
  };
  cinema =
    {
      node = "${pkgs.nodejs_24}/bin/node";
      tsc = "${pkgs.typescript}/bin/tsc";
      # esbuild bundles and Biome formats and lints oss/cinema_js.
      esbuild = "${pkgs.esbuild}/bin/esbuild";
      biome = "${pkgs.biome}/bin/biome";
    }
    # The browser and GPU tests run only on Linux, where nixpkgs has these.
    // pkgs.lib.optionalAttrs pkgs.stdenv.isLinux {
      playwright_module = "${playwright}";
      playwright_browsers = "${browsers}";
      lavapipe_icd = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
      vulkan_loader_lib = "${pkgs.vulkan-loader}/lib";
      mesa_lib = "${pkgs.mesa}/lib";
      glvnd_lib = "${pkgs.libglvnd}/lib";
    }
    // pkgs.lib.optionalAttrs (vulkanRunner != null) {vulkan_runner = vulkanRunner;};
  buckconfig = import ./local-remote-execution/buckconfig.nix "nix/cinema-tools.nix";
  buckconfig_text = buckconfig {
    inherit cinema;
  };
in {
  inherit buckconfig_text;
  buckconfig_file = pkgs.writeText "cinema-tools.ini" buckconfig_text;
}
