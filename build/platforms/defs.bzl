# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

def mk_configuration_info(ctx: AnalysisContext, configs) -> ConfigurationInfo:
    constraints = dict()
    constraints.update(ctx.attrs.cpu_configuration[ConfigurationInfo].constraints)
    constraints.update(ctx.attrs.os_configuration[ConfigurationInfo].constraints)
    values = dict()
    for cfg in configs:
        constraints.update(cfg[ConfigurationInfo].constraints)
        values.update(cfg[ConfigurationInfo].values)
    return ConfigurationInfo(constraints = constraints, values = values)

# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under both the MIT license found in the
# LICENSE-MIT file in the root directory of this source tree and the Apache
# License, Version 2.0 found in the LICENSE-APACHE file in the root directory
# of this source tree.

def _execution_platform_impl(ctx: AnalysisContext) -> list[Provider]:
    cfg = mk_configuration_info(ctx, ctx.attrs.configs)
    exe_cfg = mk_configuration_info(ctx, ctx.attrs.exe_configs)

    name = ctx.label.raw_target()
    platform = ExecutionPlatformInfo(
        label = name,
        configuration = exe_cfg,
        executor_config = CommandExecutorConfig(
            local_enabled = True,
            remote_enabled = False,
            use_windows_path_separators = ctx.attrs.use_windows_path_separators,
        ),
    )

    return [
        DefaultInfo(),
        platform,
        PlatformInfo(label = str(name), configuration = cfg),
        ExecutionPlatformRegistrationInfo(platforms = [platform]),
    ]

execution_platform = rule(
    impl = _execution_platform_impl,
    attrs = {
        "cpu_configuration": attrs.dep(providers = [ConfigurationInfo]),
        "os_configuration": attrs.dep(providers = [ConfigurationInfo]),
        "configs": attrs.list(attrs.dep(providers = [ConfigurationInfo]), default = []),
        "exe_configs": attrs.list(attrs.dep(providers = [ConfigurationInfo]), default = []),
        "use_windows_path_separators": attrs.bool(),
    },
)
