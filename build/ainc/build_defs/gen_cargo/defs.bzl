# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/toolchains:config.bzl", "read_toolchain")

# Set in the public repo's .buckconfig, where the root cell is the open-source code.
_OSS_REPO = read_root_config("ainc", "oss_repo", "false") == "true"

# The repository URL written into open-source crates' Cargo.toml, for crates.io. Set it in both
# repos' .buckconfig (oss/.buckconfig.oss and the private .buckconfig) once the public repo exists, so
# the generated Cargo.toml files are the same in both.
_OPEN_SOURCE_REPOSITORY = read_root_config("ainc", "open_source_repository", None)

# The files a published crate's package holds (Cargo's `include`), with each crate's
# `cargo_include` added. LICENSE-MIT and LICENSE-APACHE in each published crate's folder are links
# to the repository's.
DEFAULT_CARGO_INCLUDE = ["src/**", "examples/**/*.rs", "/README.md", "/LICENSE-*"]

def is_open_source_package() -> bool:
    """Whether the BUCK file being loaded is open source: oss/PACKAGE (the public repo's root
    PACKAGE) writes `ainc.open_source`, and folders below it inherit it. Unset means private."""
    return read_package_value("ainc.open_source") == True

def _gen_cargo_impl(ctx: AnalysisContext) -> list[Provider]:
    output = ctx.actions.declare_output("Cargo.toml")

    df = lambda dep, feats: cmd_args(dep.raw_target(), cmd_args(feats, delimiter = ","), delimiter = "=")

    def _iter_dep_feats(dep_feats):
        if type(dep_feats) == "dict":
            return dep_feats.items()
        return map(lambda x: (x, []), dep_feats)

    os_dep_features = [
        cmd_args(os, cmd_args([df(dep, feats) for dep, feats in _iter_dep_feats(dep_feats)], delimiter = ";"), delimiter = "->")
        for os, dep_feats in ctx.attrs.os_dep_features.items()
    ]

    all_deps = (
        [label.raw_target() for label in ctx.attrs.deps] +
        ["{}={}".format(name, label.raw_target()) for name, label in ctx.attrs.named_deps.items()]
    )

    open_source = ctx.attrs.open_source
    license = ctx.attrs.license or ("MIT OR Apache-2.0" if open_source else None)
    repository = ctx.attrs.repository or (_OPEN_SOURCE_REPOSITORY if open_source else None)

    ctx.actions.run(
        cmd_args(
            ctx.attrs._toml[RunInfo],
            "--taplo",
            ctx.attrs._taplo,
            "--taplo-config",
            ctx.attrs._taplo_config,
            "--name",
            ctx.attrs.crate_name,
            "--output",
            output.as_output(),
            "--cell",
            ctx.label.cell,
            "--package",
            ctx.label.package,
            "--edition",
            ctx.attrs.edition,
            cmd_args("--authors", ctx.attrs.authors) if ctx.attrs.authors else cmd_args(),
            cmd_args("--features", [
                "{}={}".format(k, ",".join(v))
                for k, v in ctx.attrs.features.items()
            ]) if ctx.attrs.features else cmd_args(),
            cmd_args("--deps", [d for d in all_deps]) if ctx.attrs.deps else cmd_args(),
            cmd_args("--no_default_features_deps", ctx.attrs.no_default_features_deps) if ctx.attrs.no_default_features_deps else cmd_args(),
            cmd_args("--dep_features", ["{}={}".format(name, ",".join(features)) for name, features in ctx.attrs.dep_features.items()]) if ctx.attrs.dep_features else cmd_args(),
            cmd_args("--crate_type", [ty for ty in ctx.attrs.crate_type]) if ctx.attrs.crate_type else cmd_args(),
            cmd_args("--bench", [b for b in ctx.attrs.benches]) if ctx.attrs.benches else cmd_args(),
            cmd_args("--test_deps", [label.raw_target() for label in ctx.attrs.test_deps]) if ctx.attrs.test_deps else cmd_args(),
            cmd_args("--test_dep_features", ["{}={}".format(name, ",".join(features)) for name, features in ctx.attrs.test_dep_features.items()]) if ctx.attrs.test_dep_features else cmd_args(),
            cmd_args("--build_deps", [label.raw_target() for label in ctx.attrs.build_deps]) if ctx.attrs.build_deps else cmd_args(),
            cmd_args("--description", ctx.attrs.description) if ctx.attrs.description else cmd_args(),
            cmd_args("--proc_macro") if ctx.attrs.proc_macro else cmd_args(),
            cmd_args("--os_dep_features", os_dep_features) if os_dep_features else cmd_args(),
            cmd_args("--bin", ["{}:{}".format(b["name"], b["src_path"]) for b in ctx.attrs.bins]) if ctx.attrs.bins else cmd_args(),
            cmd_args("--open-source") if open_source else cmd_args(),
            cmd_args("--oss-repo") if _OSS_REPO else cmd_args(),
            cmd_args("--version", ctx.attrs.version) if ctx.attrs.version else cmd_args(),
            cmd_args("--publish") if ctx.attrs.publish else cmd_args(),
            cmd_args("--readme", ctx.attrs.readme) if ctx.attrs.readme else cmd_args(),
            cmd_args("--homepage", ctx.attrs.homepage) if ctx.attrs.homepage else cmd_args(),
            cmd_args("--documentation", ctx.attrs.documentation) if ctx.attrs.documentation else cmd_args(),
            cmd_args("--keywords", ctx.attrs.keywords) if ctx.attrs.keywords else cmd_args(),
            cmd_args("--categories", ctx.attrs.categories) if ctx.attrs.categories else cmd_args(),
            cmd_args("--include", DEFAULT_CARGO_INCLUDE + ctx.attrs.include) if ctx.attrs.publish else cmd_args(),
            cmd_args("--feature_docs", ["{}={}".format(k, v) for k, v in ctx.attrs.feature_docs.items()]) if ctx.attrs.feature_docs else cmd_args(),
            cmd_args("--license", license) if license else cmd_args(),
            cmd_args("--repository", repository) if repository else cmd_args(),
        ),
        # Only opt in where workers can read the configured Taplo store path.
        local_only = read_root_config("kmart_toml", "remote", "false") != "true",
        category = "gen_cargo",
    )
    return [DefaultInfo(output)]

gen_cargo = rule(
    impl = _gen_cargo_impl,
    attrs = {
        # the name of the gen_cargo target generally has to avoid collision with the name of the library
        # so pass the name in another attribute
        "crate_name": attrs.string(),
        "crate_type": attrs.list(attrs.string(), default = []),
        "edition": attrs.string(default = "2024"),
        "authors": attrs.list(attrs.string(), default = []),
        # srcs is implied, Cargo will find everything
        # don't use attrs.dep(), use label() only; we don't require the libraries to be built!
        "deps": attrs.list(attrs.label(), default = []),
        "named_deps": attrs.dict(attrs.string(), attrs.label(), default = {}),
        "no_default_features_deps": attrs.list(attrs.string(), default = []),
        "dep_features": attrs.dict(attrs.string(), attrs.list(attrs.string()), default = {}),
        "test_deps": attrs.list(attrs.label(), default = []),
        "test_dep_features": attrs.dict(attrs.string(), attrs.list(attrs.string()), default = {}),
        "build_deps": attrs.list(attrs.label(), default = []),
        "features": attrs.dict(attrs.string(), attrs.list(attrs.string()), default = {}),
        "bins": attrs.list(attrs.dict(attrs.string(), attrs.string()), default = []),
        "os_dep_features": attrs.dict(
            attrs.string(),
            attrs.one_of(
                attrs.list(attrs.label()),
                attrs.dict(attrs.label(), attrs.list(attrs.string())),
            ),
            default = {},
        ),
        "benches": attrs.list(attrs.string(), default = []),
        "proc_macro": attrs.bool(default = False),
        "description": attrs.option(attrs.string(), default = None),
        # The crate's own version. Default: [workspace.package]'s, the one version of `golf` and
        # every crate it depends on.
        "version": attrs.option(attrs.string(), default = None),
        # Whether `cargo publish` may publish the crate. Default: no, so a new crate is not
        # published by accident.
        "publish": attrs.bool(default = False),
        # The fields below are written for published crates only.
        "readme": attrs.option(attrs.string(), default = None),
        "homepage": attrs.option(attrs.string(), default = None),
        "documentation": attrs.option(attrs.string(), default = None),
        "keywords": attrs.list(attrs.string(), default = []),
        "categories": attrs.list(attrs.string(), default = []),
        # Files the package holds besides DEFAULT_CARGO_INCLUDE.
        "include": attrs.list(attrs.string(), default = []),
        # Each feature's documentation, written as `## ` comments above it for document-features.
        # A published crate documents every feature but `default`.
        "feature_docs": attrs.dict(attrs.string(), attrs.string(), default = {}),
        # default for open-source crates: MIT OR Apache-2.0
        "license": attrs.option(attrs.string(), default = None),
        # default for open-source crates: [ainc] open_source_repository
        "repository": attrs.option(attrs.string(), default = None),
        # Gets the open-source licence, repository and header. Set by rust_library from
        # is_open_source_package().
        "open_source": attrs.bool(default = False),
        "manifest_path": attrs.string(default = "Cargo.toml", doc = """used by bargo.py"""),
        "_toml": attrs.default_only(attrs.exec_dep(providers = [RunInfo], default = "oss//build/ainc/build_defs/gen_cargo:toml")),
        "_taplo": attrs.default_only(attrs.string(default = read_toolchain("kmart_toml", "taplo"))),
        "_taplo_config": attrs.default_only(attrs.source(default = "oss//:.taplo.toml")),
    },
)
