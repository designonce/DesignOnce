# nix

Nix dev shell parts used by `flake.nix`.

## Binary cache

Some of the dev shell's packages are not on cache.nixos.org: buck2, reindeer and supertd, Wine,
Darling, rust-analyzer and the Rust toolchains. Without a cache, the first `nix develop` builds
them, which takes more than half an hour on a CI runner. The public Cachix cache `designonce` has
them. To use it, add these lines to `/etc/nix/nix.conf` (or `~/.config/nix/nix.conf` if you are a
trusted user), then restart the Nix daemon:

```
extra-substituters = https://designonce.cachix.org
extra-trusted-public-keys = designonce.cachix.org-1:BLbXVltoZ/WqQRRz8KklJtUChHyPxPmQ034ls4+JvmU=
```

CI reads the same cache (`.github/workflows/ci.yml`). It only reads: the maintainers fill it when
the Nix files change.

## Generated toolchain configuration

The developer shell writes the locked tool paths to `.buckconfig.d/06-kmart-toolchains.ini`. After
pulling a toolchain change, run `direnv reload` or enter `nix develop` at the repository root before
running Buck2. For example, manifest generation requires `[kmart_toml] taplo` and fails at rule load
time if an older generated configuration lacks it. Regenerate through the shell rather than editing
that file manually.

## GPU drivers

`.gpu_driver` at the repo root, which git ignores, chooses the GPU driver the dev shell runs
programs with. `.envrc` enters the shell it names:

| `.gpu_driver`    | Shell     | Driver                                               |
| ---------------- | --------- | ---------------------------------------------------- |
| missing or empty | `default` | none: the local GPU tests render with lavapipe       |
| `nvidia`         | `nvidia`  | the host's NVIDIA driver, through nixGL (`--impure`) |
| `mesa`           | `mesa`    | Mesa's drivers for Intel and AMD, through nixGL      |

Run `direnv reload` after changing it. Each shell has `nixGL` and `nixVulkan`, which run a command
with the driver for OpenGL and for Vulkan. In the `nvidia` and `mesa` shells,
`.buckconfig.d/07-cinema-tools.ini` sets `[cinema] vulkan_runner` to `nixVulkan`, so the local GPU
tests (`build/ainc/build_defs/local_gpu_test.bzl`) run with the card's driver. The runner adds
lavapipe to the driver list after the card's, so tests that ask for a CPU adapter still find one.
Images and pixel values were recorded on lavapipe, so some differ on the card by rounding.
`-c cinema.vulkan_runner=` runs the tests on lavapipe alone.

nixGL builds the NVIDIA libraries of the version the host's kernel module has, read from
`/proc/driver/nvidia/version`. After a driver update, `direnv reload` builds the new version.
`gpu.nix` builds the drivers, and `patches/nixgl-*.patch` fix nixGL for newer drivers.
