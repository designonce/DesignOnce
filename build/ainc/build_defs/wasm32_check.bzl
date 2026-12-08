# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/build_defs:wasm.bzl", "transition_to_wasm")

def _wasm32_check_impl(ctx: AnalysisContext) -> list[Provider]:
    # Expose the transitioned output so building this target compiles its wasm32 dependency.
    return [DefaultInfo(default_outputs = ctx.attrs.src[DefaultInfo].default_outputs)]

wasm32_check = rule(
    impl = _wasm32_check_impl,
    attrs = {
        "src": attrs.transition_dep(
            cfg = transition_to_wasm,
            providers = [DefaultInfo],
        ),
    },
)
