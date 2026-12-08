# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# A command that opens a page in Playwright Chromium and exits 0 when the page sets
# `window.__result = { ok: true, ... }`. It is not a test by itself: wrap it in local_gpu_test,
# which makes it a local-only test. The driver serves the page, extra files and a
# wasm-bindgen `--target web` directory from a local HTTP server, prints every console line and a
# `BROWSER_RESULT {json}` line, and exits 0 only on `ok: true`.
#
#   load("@oss//build/ainc/build_defs:browser_test.bzl", "wasm_browser_page")
#   load("@oss//build/ainc/build_defs:local_gpu_test.bzl", "local_gpu_test")
#
#   wasm_browser_page(
#       name = "page",
#       dist = ":app_web",              # wasm-bindgen output, served at /dist/
#       page = "web/index.html",        # served at /
#       files = ["web/page.mjs"],       # served at /<basename>
#   )
#   local_gpu_test(name = "page_test", test = ":page")
#
# Configure [cinema] node, playwright_module and playwright_browsers through the shared shell
# configuration. Missing tools fail when the page is run, not when native tests are loaded.

load("@prelude//utils:buckconfig.bzl", "read_string")

def _wasm_browser_page_impl(ctx: AnalysisContext) -> list[Provider]:
    # `env` puts the variables on the command line, so a wrapping test rule that reads only
    # RunInfo (local_gpu_test) still passes them on.
    env = {
        "PLAYWRIGHT_BROWSERS_PATH": ctx.attrs._browsers,
        "PLAYWRIGHT_MODULE": ctx.attrs._playwright,
    } | ctx.attrs.env
    runner = ctx.actions.write(
        "browser_runner.sh",
        """#!/bin/sh
if [ ! -x \"{node}\" ]; then
    echo 'wasm_browser_page: Node executable missing (set [cinema] node)' >&2
    exit 1
fi
exec \"{node}\" \"$@\"
""".format(node = ctx.attrs._node),
        is_executable = True,
    )
    command = cmd_args(
        "env",
        [cmd_args(k, v, delimiter = "=") for k, v in env.items()],
        runner,
        ctx.attrs._driver,
        "--dist",
        ctx.attrs.dist[DefaultInfo].default_outputs[0],
        "--page",
        ctx.attrs.page,
        [cmd_args("--file", f) for f in ctx.attrs.files],
        "--timeout-ms",
        str(ctx.attrs.timeout_ms),
        cmd_args("--scenario", ctx.attrs.scenario) if ctx.attrs.scenario else cmd_args(),
    )
    return [DefaultInfo(), RunInfo(args = command)]

_wasm_browser_page = rule(
    impl = _wasm_browser_page_impl,
    attrs = {
        "dist": attrs.dep(providers = [DefaultInfo]),
        "env": attrs.dict(attrs.string(), attrs.arg(), default = {}),
        "files": attrs.list(attrs.source(), default = []),
        "labels": attrs.list(attrs.string(), default = []),
        "page": attrs.source(),
        "scenario": attrs.option(attrs.source(), default = None),
        "timeout_ms": attrs.int(default = 120000),
        "_browsers": attrs.string(default = read_string("cinema", "playwright_browsers", default = "", root_cell = True)),
        "_driver": attrs.source(default = "oss//build/ainc/build_defs:browser_test_driver.mjs"),
        "_node": attrs.string(default = read_string("cinema", "node", default = "", root_cell = True)),
        "_playwright": attrs.string(default = read_string("cinema", "playwright_module", default = "", root_cell = True)),
    },
)

def wasm_browser_page(name, labels = [], **kwargs):
    _wasm_browser_page(name = name, labels = labels + ["cinema_local"], **kwargs)
