# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# The GPU drivers a dev shell can run programs with. `.gpu_driver` at the repo root, which git
# ignores, chooses one, and .envrc enters the shell of that name: `nvidia` for NVIDIA's driver, `mesa`
# for Mesa's drivers (Intel and AMD), or the default shell, for none, where the file is missing or
# empty.
#
# Each shell has `nixGL` and `nixVulkan`, which run a command with the driver for OpenGL and for
# Vulkan; in the default shell they say how to choose a driver. `vulkanRunner` is the Vulkan one,
# which cinema's local GPU tests run under (`vulkan_runner` in .buckconfig.d/07-cinema-tools.ini);
# without it they render with lavapipe.
{
  pkgs,
  nixpkgs,
  nixgl,
}: let
  system = pkgs.stdenv.hostPlatform.system;
  # nixGL reads the version of the host's NVIDIA driver from /proc/driver/nvidia/version, which
  # needs `--impure`, and builds the libraries of the same version, which are unfree.
  nixGL =
    import (pkgs.applyPatches {
      name = "nixgl-patched";
      src = nixgl;
      patches = [
        ./patches/nixgl-nvidia-595.patch
        ./patches/nixgl-vulkan-ld-warning.patch
      ];
    }) {
      pkgs = import nixpkgs {
        inherit system;
        config.allowUnfree = true;
      };
      # Nothing here is 32-bit, and with 32-bit drivers nixVulkan lists the i686 Mesa drivers beside
      # the x86_64 ones, so the Vulkan loader loads each twice and lists every GPU twice.
      enable32bits = false;
      enableIntelX86Extensions = system == "x86_64-linux";
    };

  # Mesa's device selection layer, which nixVulkanIntel does not list.
  mesaVulkanEnv = pkgs.writeShellScript "mesa-vulkan-env" ''
    export VK_IMPLICIT_LAYER_PATH=${pkgs.mesa}/share/vulkan/implicit_layer.d
    exec "$@"
  '';

  # `name`, which runs a command with nixGL's script `run`, through `env` where it is not "": `env`
  # runs after `run`, so what it exports wins over nixGL's. nixGL adds the Vulkan driver list it
  # starts with to its own, so the list is cleared first: lavapipe's, that the local GPU tests start with,
  # or a nested call's.
  wrapper = name: run: env:
    pkgs.writeShellScriptBin name ''
      unset VK_ICD_FILENAMES VK_DRIVER_FILES MESA_VK_DEVICE_SELECT
      export LD_LIBRARY_PATH="${pkgs.vulkan-loader}/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
      exec ${run}/bin/${run.name} ${env} "$@"
    '';

  missing = name:
    pkgs.writeShellScriptBin name ''
      echo "$0: write nvidia or mesa to .gpu_driver at the repo root to choose a GPU driver, then run direnv reload" >&2
      exit 1
    '';

  driver = {
    gl,
    vulkan,
  }: {
    inputs = [gl vulkan];
    vulkanRunner = "${vulkan}/bin/nixVulkan";
  };
in {
  default = {
    inputs = [(missing "nixGL") (missing "nixVulkan")];
    vulkanRunner = null;
  };
  nvidia = driver {
    gl = wrapper "nixGL" nixGL.auto.nixGLNvidia "";
    vulkan = wrapper "nixVulkan" nixGL.auto.nixVulkanNvidia "";
  };
  mesa = driver {
    gl = wrapper "nixGL" nixGL.nixGLIntel "";
    vulkan = wrapper "nixVulkan" nixGL.nixVulkanIntel mesaVulkanEnv;
  };
}
