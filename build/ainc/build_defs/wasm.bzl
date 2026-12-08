# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Preserve mode and config values, but discard host constraints for wasm32.
def _to_wasm(platform: PlatformInfo, refs: struct) -> PlatformInfo:
    original = platform.configuration.constraints
    mode = refs.mode[ConstraintSettingInfo]
    constraints = {}
    if mode.label in original:
        constraints[mode.label] = original[mode.label]
    constraints[refs.os[ConstraintSettingInfo].label] = refs.os_none[ConstraintValueInfo]
    constraints[refs.cpu[ConstraintSettingInfo].label] = refs.cpu_wasm32[ConstraintValueInfo]
    return PlatformInfo(
        label = platform.label,
        configuration = ConfigurationInfo(
            constraints = constraints,
            values = platform.configuration.values,
        ),
    )

transition_to_wasm = transition(
    impl = _to_wasm,
    refs = {
        "mode": "oss//build/ainc/mode/constraints:mode",
        "os": "config//os/constraints:os",
        "os_none": "config//os/constraints:os[none]",
        "cpu": "config//cpu/constraints:cpu",
        "cpu_wasm32": "config//cpu/constraints:cpu[wasm32]",
    },
)
