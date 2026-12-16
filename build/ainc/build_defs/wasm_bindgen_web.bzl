# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# wasm-bindgen `--target web` output for a Rust wasm32 binary, or a library with a `[cdylib]`.
#
# `wasm_bindgen_web_release` moves its source to wasm32, with no OS, in
# `oss//build/ainc/mode/constraints:release`, so a release wasm can be built and tested under plain
# `bargo test` (which has no `-m release`). Every other constraint of the caller's configuration is
# dropped. It uses the Buck-built wasm-bindgen CLI (third_party//rust:wasm-bindgen-cli-bin, the same
# version as the `wasm-bindgen` crate). Do not use the wasm-bindgen on PATH: its version differs and
# the CLI refuses to run.
#
#   load("@oss//build/ainc/build_defs:wasm_bindgen_web.bzl", "wasm_bindgen_web_release")
#
#   wasm_bindgen_web_release(name = "lib_web", src = ":lib", out_name = "lib", opt_level = "z")
#
# Output: a directory with `<out_name>.js`, `<out_name>_bg.wasm` and `snippets/`. Sub-targets
# `[js]`, `[bg.wasm]`, `[raw.wasm]` (the rustc output before wasm-bindgen) and, with `opt_level`
# other than "0", `[unopt]` (the wasm-bindgen directory before wasm-opt) and `[unopt.wasm]` (its module).

load("@oss//build/ainc/toolchains:wasm.bzl", "kmart_wasm")

def _to_wasm32_release(platform, refs):
    mode = refs.mode[ConstraintSettingInfo]
    os = refs.os[ConstraintSettingInfo]
    cpu = refs.cpu[ConstraintSettingInfo]
    return PlatformInfo(
        label = "<wasm32-release>",
        configuration = ConfigurationInfo(
            constraints = {
                mode.label: refs.release[ConstraintValueInfo],
                os.label: refs.os_none[ConstraintValueInfo],
                cpu.label: refs.cpu_wasm32[ConstraintValueInfo],
            },
            values = platform.configuration.values,
        ),
    )

_transition_to_wasm32_release = transition(
    impl = _to_wasm32_release,
    refs = {
        "cpu": "config//cpu/constraints:cpu",
        "cpu_wasm32": "config//cpu/constraints:cpu[wasm32]",
        "mode": "oss//build/ainc/mode/constraints:mode",
        "os": "config//os/constraints:os",
        "os_none": "config//os/constraints:os[none]",
        "release": "oss//build/ainc/mode/constraints:release",
    },
)

def _wasm_bindgen_web(ctx: AnalysisContext, src_dep: Dependency) -> (Artifact, dict[str, list[Provider]]):
    """Runs wasm-bindgen, and wasm-opt unless `opt_level` is "0", on `src_dep`."""
    out = ctx.actions.declare_output("dist", dir = True)
    js = out.project("{}.js".format(ctx.attrs.out_name))
    bg_wasm = out.project("{}_bg.wasm".format(ctx.attrs.out_name))
    snippets = out.project("snippets")

    if src_dep.get(RunInfo):
        src = src_dep[DefaultInfo].default_outputs[0]
    else:
        if not "cdylib" in src_dep[DefaultInfo].sub_targets:
            fail("wasm_bindgen_web_release src must be a rust_binary or a rust_library with a cdylib")
        src = src_dep[DefaultInfo].sub_targets["cdylib"][DefaultInfo].default_outputs[0]

    ctx.actions.run(
        cmd_args(
            ctx.attrs._wbg_wrapper[RunInfo],
            ctx.attrs._wbg[RunInfo],
            src,
            "--target",
            "web",
            "--out-name",
            ctx.attrs.out_name,
            "--out-dir",
            out.as_output(),
            "--weak-refs" if ctx.attrs.weak_refs else cmd_args(),
            "--reference-types" if ctx.attrs.weak_refs else cmd_args(),
            hidden = [js.as_output(), bg_wasm.as_output(), snippets.as_output()],
        ),
        env = {"RUST_BACKTRACE": "1"},
        category = "wasm_bindgen",
        local_only = ctx.attrs.local_only,
    )

    sub_targets = {
        "js": [DefaultInfo(default_output = js)],
        "raw.wasm": [DefaultInfo(default_output = src)],
    }
    if ctx.attrs.opt_level == "0":
        sub_targets["bg.wasm"] = [DefaultInfo(default_output = bg_wasm)]
        return out, sub_targets

    # Keep the wasm-opt flags used after wasm-bindgen.
    opt_wasm = ctx.actions.declare_output("opt/{}_bg.wasm".format(ctx.attrs.out_name))
    ctx.actions.run(
        cmd_args(
            kmart_wasm.wasm_opt,
            cmd_args("-O", ctx.attrs.opt_level, delimiter = ""),
            bg_wasm,
            "-o",
            opt_wasm.as_output(),
            "--enable-reference-types",
            "--enable-bulk-memory",
            "--enable-mutable-globals",
            # Keep the names and debug information unless `strip_debug` is set.
            "-g" if not ctx.attrs.strip_debug else cmd_args(
                "--strip-debug",
                "--strip-dwarf",
                "--strip-producers",
            ),
        ),
        category = "wasm_opt",
        weight = 16,
        local_only = ctx.attrs.local_only,
    )
    final = ctx.actions.copied_dir("final", {
        "{}.js".format(ctx.attrs.out_name): js,
        "{}_bg.wasm".format(ctx.attrs.out_name): opt_wasm,
        "snippets": snippets,
    })
    sub_targets["bg.wasm"] = [DefaultInfo(default_output = opt_wasm)]
    sub_targets["unopt"] = [DefaultInfo(default_output = out)]
    sub_targets["unopt.wasm"] = [DefaultInfo(default_output = bg_wasm)]
    return final, sub_targets

def _wasm_bindgen_web_impl(ctx: AnalysisContext) -> list[Provider]:
    out, sub_targets = _wasm_bindgen_web(ctx, ctx.attrs.src)
    return [DefaultInfo(default_output = out, sub_targets = sub_targets)]

# The attributes `_wasm_bindgen_web` reads, but `src`.
_WASM_BINDGEN_WEB_ATTRS = {
    "local_only": attrs.bool(default = False),
    "opt_level": attrs.enum(["0", "1", "2", "3", "s", "z"], default = "0"),
    "out_name": attrs.string(),
    "strip_debug": attrs.bool(default = False),
    "weak_refs": attrs.bool(default = True),
    "_wbg": attrs.default_only(
        attrs.exec_dep(default = "third_party//rust:wasm-bindgen-cli-bin"),
    ),
    "_wbg_wrapper": attrs.default_only(attrs.exec_dep(
        default = "oss//build/ainc/build_defs:wbg_wrapper",
        providers = [RunInfo],
    )),
}

wasm_bindgen_web_release = rule(
    impl = _wasm_bindgen_web_impl,
    attrs = _WASM_BINDGEN_WEB_ATTRS | {"src": attrs.transition_dep(cfg = _transition_to_wasm32_release)},
)
