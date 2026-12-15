# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# TESTING ONLY DO NOT USE FOR ANYTHING

def _windows_python_script_impl(ctx: AnalysisContext) -> list[Provider]:
    python = ctx.attrs.python[DefaultInfo].default_outputs[0]

    # Wine runs on Linux. Link the wheel sets, interpreters and tools rather than
    # copying hundreds of MB into a second tree before the tests can start.
    tree = ctx.actions.symlinked_dir("tree", {
        path: dep[DefaultInfo].default_outputs[0]
        for path, dep in ctx.attrs.srcs.items()
    } | {ctx.attrs.main.basename: ctx.attrs.main})

    return [
        DefaultInfo(default_output = tree),
        RunInfo(args = cmd_args(
            cmd_args(python, format = "{}/python.exe"),
            cmd_args(tree, format = "{}/" + ctx.attrs.main.basename),
        )),
    ]

# Runs `main` with a Windows `python.exe`. `srcs` maps paths beside `main` to targets, so an
# extension at `foo/bar/mod.pyd` imports as `foo.bar.mod`. Run it with `wine_test`.
windows_python_script = rule(
    impl = _windows_python_script_impl,
    attrs = {
        "main": attrs.source(),
        # An unpacked Windows CPython with python.exe at the top.
        "python": attrs.dep(),
        "srcs": attrs.dict(attrs.string(), attrs.dep(), default = {}),
    },
)
