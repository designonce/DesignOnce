# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# kmart: remote execution on a nativelink service, with the toolchains from the dev shell. Every
# action runs through the worker entrypoint, a /nix/store script that nix/local-remote-execution/
# lre-cc.nix writes and the dev shell puts in .buckconfig.d/06-kmart-toolchains.ini ([kmart_re]). It
# sources the build environment (env_dump) and execs "$@". The worker gets its path per action, as
# the `kmart_entrypoint` remote execution property, so changing the toolchains does not need a new
# worker image.

load("@oss//build/ainc/toolchains:config.bzl", "read_toolchain")
load(":defs.bzl", "mk_configuration_info")

def _kmart_impl(ctx: AnalysisContext) -> list[Provider]:
    # the configs set for `--target-platforms oss//build/platforms:kmart`
    cfg = mk_configuration_info(ctx, ctx.attrs.configs)

    # the configs set for an exec_dep when building with the kmart execution platform
    exe_cfg = mk_configuration_info(ctx, ctx.attrs.exe_configs)

    name = ctx.label.raw_target()
    platform = ExecutionPlatformInfo(
        label = name,
        configuration = exe_cfg,
        executor_config = CommandExecutorConfig(
            local_enabled = True,
            remote_enabled = True,
            use_limited_hybrid = True,
            allow_cache_uploads = True,
            remote_execution_properties = {
                "OSFamily": "linux",
                "kmart_entrypoint": ctx.attrs._entrypoint,
            },
            remote_execution_use_case = "buck2-default",
            remote_output_paths = "output_paths",
            use_windows_path_separators = ctx.attrs.use_windows_path_separators,
        ),
    )
    return [
        DefaultInfo(),
        platform,
        PlatformInfo(label = str(name), configuration = cfg),
        ExecutionPlatformRegistrationInfo(platforms = [platform]),
    ]

kmart = rule(
    impl = _kmart_impl,
    attrs = {
        "cpu_configuration": attrs.dep(providers = [ConfigurationInfo]),
        "os_configuration": attrs.dep(providers = [ConfigurationInfo]),
        "configs": attrs.list(attrs.dep(providers = [ConfigurationInfo]), default = []),
        "exe_configs": attrs.list(attrs.dep(providers = [ConfigurationInfo]), default = []),
        "use_windows_path_separators": attrs.bool(),
        "_entrypoint": attrs.string(default = read_toolchain("kmart_re", "entrypoint")),
    },
)
