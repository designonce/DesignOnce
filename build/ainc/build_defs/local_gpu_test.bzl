# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Local GPU and display tests. Test commands run on this machine (never on the kmart remote
# workers), and these helpers give them the lavapipe software Vulkan driver.
#
# Tool paths come from buckconfig keys in [cinema]; missing paths fail when a GPU test runs:
#   lavapipe_icd       the lavapipe ICD file (<mesa>/share/vulkan/icd.d/lvp_icd.x86_64.json)
#   vulkan_loader_lib  the Vulkan loader library directory (<vulkan-loader>/lib)
#   mesa_lib           the Mesa library directory (<mesa>/lib)
#   vulkan_runner      optional: a command that runs a test with a hardware Vulkan driver as well
#                      as lavapipe. The dev shell sets it to `nixVulkan` where `.gpu_driver` at the
#                      repo root names a driver (oss/nix/gpu.nix). The runner lists only the
#                      hardware driver, so the lavapipe ICD is added to its list afterwards: tests
#                      that ask for a CPU adapter still find one, and the others can use the GPU.
#                      Images recorded on lavapipe can differ on hardware.
#
# lavapipe_env() is the one source of the lavapipe environment
# (VK_ICD_FILENAMES, LD_LIBRARY_PATH=<loader>/lib:<mesa>/lib, MESA_VK_DEVICE_SELECT=llvmpipe). A
# test target can take it directly, so the variables exist at process start:
#
#   load("@oss//build/ainc/build_defs:local_gpu_test.bzl", "lavapipe_env")
#   rust_test(name = "gpu", ..., env = lavapipe_env(), remote_execution = "disabled")
#
# A plain `env` cannot check that the tools exist. local_gpu_test does: it runs any test or
# executable with the same environment, fails with a message that names the buckconfig key when a
# tool is missing, and is local-only. Use it for a GPU test built as a non-test
# executable (a `rust_binary` with `rustc_flags = ["--test"]`), so no plain test target runs the GPU
# test without the environment:
#
#   rust_binary(name = "gpu_readback", crate_root = "tests/gpu_readback.rs", ...,
#               rustc_flags = ["--test"])
#   local_gpu_test(name = "gpu_readback_gpu", test = ":gpu_readback")
#
# `bargo test oss//pkg:` then runs it like any other test. `bargo test` does not accept `-c`, so a
# buckconfig override must live in a config file.

load("@prelude//utils:buckconfig.bzl", "read_string")

def _config(key: str) -> str:
    return read_string("cinema", key, default = "", root_cell = True)

def _lavapipe_env(icd: str, loader: str, mesa_lib: str) -> dict[str, str]:
    return {
        "LD_LIBRARY_PATH": loader + ":" + mesa_lib,
        "MESA_VK_DEVICE_SELECT": "llvmpipe",
        "VK_ICD_FILENAMES": icd,
    }

def lavapipe_env() -> dict[str, str]:
    """The lavapipe environment for a test target's `env`, from the [cinema] keys."""
    return _lavapipe_env(
        _config("lavapipe_icd"),
        _config("vulkan_loader_lib"),
        _config("mesa_lib"),
    )

_RUNNER = """\
#!/bin/sh
set -u
check() {{
    if [ ! "$1" "$2" ]; then
        echo "local_gpu_test: $3 not found at $2 (set [cinema] $4)" >&2
        exit 1
    fi
}}
runner="{runner}"
check -d "{loader}" "Vulkan loader directory" vulkan_loader_lib
if [ ! -f "{loader}/libvulkan.so.1" ] && [ ! -f "{loader}/libvulkan.so" ]; then
    echo 'local_gpu_test: Vulkan loader missing (set [cinema] vulkan_loader_lib)' >&2
    exit 1
fi
check -f "{icd}" "lavapipe ICD" lavapipe_icd
if [ -z "$runner" ]; then
    check -d "{mesa_lib}" "Mesa library directory" mesa_lib
    if [ ! -f "{mesa_lib}/libvulkan_lvp.so" ]; then
        echo 'local_gpu_test: lavapipe library missing (set [cinema] mesa_lib)' >&2
        exit 1
    fi
fi
if [ -n "$runner" ]; then
    check -x "$runner" "Vulkan runner" vulkan_runner
    # The runner chooses the hardware driver; lavapipe is added to its list below. Mesa's device
    # selection must not force llvmpipe.
    unset VK_ICD_FILENAMES VK_DRIVER_FILES MESA_VK_DEVICE_SELECT
fi
# Serialize native and browser GPU work across all workspaces and temporary directories.
lock_dir="${{HOME:?HOME is required for the per-user GPU lock}}/.cache/cinema"
mkdir -p "$lock_dir"
exec 8>>"$lock_dir/local-gpu.lock"
lock_start=$(date +%s%3N)
flock 8
export CINEMA_GPU_LOCK_HELD=1
export CINEMA_GPU_LOCK_WAIT_MS="$(($(date +%s%3N) - lock_start))"
echo "local_gpu_test: GPU lock wait $CINEMA_GPU_LOCK_WAIT_MS ms"
# Runs under the Vulkan runner, and adds lavapipe's ICD ($1) to the driver list the runner chose, so
# tests see the hardware driver and lavapipe. The loader reads VK_DRIVER_FILES before
# VK_ICD_FILENAMES; where the runner sets neither, VK_ADD_DRIVER_FILES keeps the drivers the loader
# finds itself. A list that already has a lavapipe ICD is left alone, so lavapipe is not listed twice.
add_lavapipe='
icd=$1
shift
add() {{
    case ":$1:" in
    *"/lvp_icd."*) echo "$1" ;;
    *) echo "${{1:+$1:}}$icd" ;;
    esac
}}
if [ -n "${{VK_DRIVER_FILES:-}}" ]; then
    VK_DRIVER_FILES=$(add "$VK_DRIVER_FILES")
    export VK_DRIVER_FILES
elif [ -n "${{VK_ICD_FILENAMES:-}}" ]; then
    VK_ICD_FILENAMES=$(add "$VK_ICD_FILENAMES")
    export VK_ICD_FILENAMES
else
    VK_ADD_DRIVER_FILES=$(add "${{VK_ADD_DRIVER_FILES:-}}")
    export VK_ADD_DRIVER_FILES
fi
exec "$@"
'
if [ -n "$runner" ]; then
    exec "$runner" /bin/sh -c "$add_lavapipe" add_lavapipe "{icd}" "$@"
else
    exec "$@"
fi
"""

def _local_gpu_test_impl(ctx: AnalysisContext) -> list[Provider]:
    runner = ctx.actions.write(
        "local_gpu_runner.sh",
        _RUNNER.format(
            icd = ctx.attrs._icd,
            loader = ctx.attrs._loader,
            mesa_lib = ctx.attrs._mesa_lib,
            runner = ctx.attrs._runner,
        ),
        is_executable = True,
    )

    # The test process gets the lavapipe variables at start, from the same values lavapipe_env()
    # gives, after the runner has checked that the tools exist.
    lavapipe = _lavapipe_env(ctx.attrs._icd, ctx.attrs._loader, ctx.attrs._mesa_lib)
    test = ctx.attrs.test
    if ExternalRunnerTestInfo in test:
        # rust_test and python_test expose their command and env here.
        exe = cmd_args(test[ExternalRunnerTestInfo].command)
        env = test[ExternalRunnerTestInfo].env | lavapipe | ctx.attrs.env
    else:
        exe = cmd_args(test[RunInfo])
        env = lavapipe | ctx.attrs.env
    command = cmd_args(runner, exe, ctx.attrs.args)

    return [
        DefaultInfo(default_output = runner),
        RunInfo(args = command),
        ExternalRunnerTestInfo(
            type = "custom",
            command = [command],
            env = env,
            labels = ctx.attrs.labels + ["local_only"],
            default_executor = CommandExecutorConfig(local_enabled = True, remote_enabled = False),
            run_from_project_root = True,
            use_project_relative_paths = True,
        ),
    ]

_local_gpu_test = rule(
    impl = _local_gpu_test_impl,
    attrs = {
        "args": attrs.list(attrs.arg(), default = []),
        "env": attrs.dict(attrs.string(), attrs.arg(), default = {}),
        "labels": attrs.list(attrs.string(), default = []),
        "test": attrs.dep(providers = [DefaultInfo]),
        "_icd": attrs.string(default = _config("lavapipe_icd")),
        "_loader": attrs.string(default = _config("vulkan_loader_lib")),
        "_mesa_lib": attrs.string(default = _config("mesa_lib")),
        "_runner": attrs.string(default = _config("vulkan_runner")),
    },
)

def local_gpu_test(name, labels = [], **kwargs):
    _local_gpu_test(name = name, labels = labels + ["cinema_local"], **kwargs)
