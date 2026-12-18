# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/build_defs/gen_cargo:defs.bzl", "is_open_source_package", _gen_cargo = "gen_cargo")
load("@oss//build/ainc/config.bzl", "rust_config", "track_change_detection_cfgs")
load("@prelude//utils/selects.bzl", "selects")

# you have to choose some string to use incremental builds.
_INCREMENTAL_BUILD_MODE = "ainc"

prelude = native

_dedup = lambda x: selects.apply(x, lambda x: sorted(list(dict(map(lambda y: (y, ()), x)).keys())))

def _add_os_deps(deps, os_deps):
    def _getor(x, k):
        listordict = x[k] if k in x else []
        if type(listordict) == "dict":
            return list(listordict.keys())
        return listordict

    not_wasm = _getor(os_deps, "not_wasm")

    return select({
        "config//os:macos": _dedup(deps + _getor(os_deps, "macos") + not_wasm),
        "config//os:windows": _dedup(deps + _getor(os_deps, "windows") + not_wasm),
        "config//os:linux": _dedup(deps + _getor(os_deps, "linux") + not_wasm),
        "config//cpu:wasm32": _dedup(deps + _getor(os_deps, "wasm")),
        "DEFAULT": _dedup(deps + not_wasm),
    })

_SELECT_TYPE = type(select({"DEFAULT": []}))

def _mk_rustdoc_info_html(ctx: AnalysisContext) -> list[Provider]:
    deps = ctx.attrs.deps
    stringlist = lambda key, strings: cmd_args(
        "window.buck2_info.{} = [".format(key),
        cmd_args(['"{}"'.format(s) for s in strings], delimiter = ", "),
        "];",
        delimiter = "",
    )
    out = ctx.actions.write("rustdoc-deps.html", cmd_args(
        '<script type="text/javascript">',
        cmd_args("window.buck2_info = {};"),
        stringlist("deps", [str(label.raw_target()) for label in ctx.attrs.deps]),
        stringlist("features", ctx.attrs.features),
        cmd_args("console.log(\"window.buck2_info\", window.buck2_info);", delimiter = ""),
        "</script>",
        delimiter = "\n",
    ))
    return [DefaultInfo(out)]

rustdoc_info_html = rule(
    impl = _mk_rustdoc_info_html,
    attrs = {
        "deps": attrs.list(attrs.label()),
        "features": attrs.list(attrs.string(), default = []),
    },
)

def _mk_rustdoc_flags(prefix: str, deps, features) -> list[str]:
    name = "{}-deps-html".format(prefix)
    rustdoc_info_html(
        name = name,
        deps = deps,
        features = features,
    )
    return ["--html-before-content=$(location :{})".format(name)]

def _mk_rustc_flags(rustc_flags, allow_unused = None, wasm_opt_level = None):
    if allow_unused == False:
        unused = ["-Wunused-crate-dependencies"]
    elif allow_unused == True:
        unused = ["-Aunused-crate-dependencies"]
    else:
        unused = []
    wasm_opt = select({
        "config//cpu:wasm32": select({
            "oss//build/ainc/mode:release": ["-Copt-level=" + wasm_opt_level],
            "DEFAULT": [],
        }),
        "DEFAULT": [],
    }) if wasm_opt_level else []
    return unused + ["--cfg=buck_build"] + track_change_detection_cfgs + rust_config.opt_level_args + wasm_opt + rustc_flags

def _override_bool(kwargs_val: bool | None, fallback: bool) -> bool:
    if kwargs_val != None:
        return kwargs_val
    return fallback

def _set_incremental(kwargs) -> typing.Any:
    original_incremental_enabled = kwargs.pop("incremental_enabled", None)

    # kwargs["incremental_build_mode"] = _INCREMENTAL_BUILD_MODE
    return lambda is_test: _override_bool(original_incremental_enabled, rust_config.incremental_enabled(is_test = is_test))

def rust_library(
        name,
        srcs = [],
        description = None,
        crate_root = None,
        os_deps = {},
        test_deps = [],
        test_resources = None,
        bin_deps = [],
        deps = [],
        # simply added to deps, allows us to keep deps = [] simple for codemods (bargo)
        extra_deps = [],
        visibility = [],
        example_deps = [],
        examples = [],
        tests = [],
        test_data = [],
        # Extra files for some tests only, by test name: source files from another test's folder
        # that the test includes with #[path].
        test_data_per_test = {},
        # Extra dependencies for some tests only, by test name. They are also the generated
        # Cargo.toml's dev-dependencies.
        test_deps_per_test = {},
        binary_only = False,
        bins = [],
        preferred_linkage = "any",
        link_style = None,
        rustc_flags = [],
        wasm_opt_level = None,
        proc_macro = False,
        # Write a Cargo.toml. Default: for open-source crates only. Nothing in the private repo is
        # built with Cargo, so private crates need none.
        gen_cargo = None,
        gen_cargo_only = False,
        cargo_env = False,
        cargo_features = None,
        cargo_authors = [],
        # For publishing to crates.io. gen_cargo fills in license and repository for open-source
        # crates when these are not set. The version defaults to [workspace.package]'s. Only crates
        # with cargo_publish = True can be published; they need a description, and the cargo_*
        # fields below are written for them only.
        cargo_version = None,
        cargo_publish = False,
        cargo_readme = None,
        cargo_homepage = None,
        cargo_documentation = None,
        cargo_keywords = [],
        cargo_categories = [],
        # Files the package holds besides gen_cargo's DEFAULT_CARGO_INCLUDE.
        cargo_include = [],
        # {feature: text}: written above each feature for document-features.
        cargo_feature_docs = {},
        cargo_license = None,
        cargo_repository = None,
        cargo_build_deps = [],
        cargo_manifest_path = "Cargo.toml",
        cargo_crate_type = [],
        cargo_exclude_deps = [],
        cargo_no_default_features_deps = [],
        cargo_dep_features = {},
        # Features of test_deps in the generated Cargo.toml. A crate can name itself in test_deps to
        # turn on its own features for its tests.
        cargo_test_dep_features = {},
        benches = [],
        doctests = None,
        doc_link_style = None,
        unittest = True,
        **kwargs):
    deps = deps + extra_deps
    for test in list(test_data_per_test.keys()) + list(test_deps_per_test.keys()):
        if test not in tests:
            fail("{} is not in tests".format(test))
    open_source = is_open_source_package()
    if gen_cargo == None:
        gen_cargo = open_source
    if gen_cargo:
        gen = True
        if cargo_features == None:
            features = kwargs.get("features", [])
            if type(features) == _SELECT_TYPE:
                warning("in {}/BUCK: you must specify cargo_features manually if you are select()ing the features".format(package_name()))
                gen = False
            else:
                cargo_features = {"default": features} | {feat: [] for feat in features}
        if gen:
            named_deps = kwargs.get("named_deps", {})
            exclude_deps = set(cargo_exclude_deps)

            def _exclude(deps: list[str]) -> list[str]:
                if not exclude_deps:
                    return deps
                return [dep for dep in deps if dep not in exclude_deps]

            def exclude(deps):
                return selects.apply(deps, _exclude)

            def _exclude_os(deps):
                if type(deps) == "dict":
                    return {dep: feats for dep, feats in deps.items() if dep not in exclude_deps}
                return _exclude(deps)

            cargo_os_deps = {os: _exclude_os(os_deps_for) for os, os_deps_for in os_deps.items()}
            cargo_deps = deps
            per_test_deps = [dep for listed in test_deps_per_test.values() for dep in listed]
            cargo_test_deps = test_deps + bin_deps + example_deps + per_test_deps
            if bins or binary_only:
                cargo_deps = deps + bin_deps
                cargo_test_deps = test_deps + example_deps + per_test_deps

            _gen_cargo(
                name = "{}-cargo".format(name),
                crate_name = kwargs.get("crate", name),
                # The OS-specific deps go only in their target tables (os_dep_features).
                deps = _dedup(exclude(cargo_deps)),
                edition = kwargs.get("edition", "2024"),
                named_deps = named_deps,
                test_deps = exclude(_dedup(cargo_test_deps)),
                build_deps = cargo_build_deps,
                features = cargo_features,
                no_default_features_deps = cargo_no_default_features_deps,
                dep_features = cargo_dep_features,
                test_dep_features = cargo_test_dep_features,
                benches = benches,
                description = description,
                authors = cargo_authors,
                version = cargo_version,
                publish = cargo_publish,
                readme = cargo_readme,
                homepage = cargo_homepage,
                documentation = cargo_documentation,
                keywords = cargo_keywords,
                categories = cargo_categories,
                include = cargo_include,
                feature_docs = cargo_feature_docs,
                license = cargo_license,
                repository = cargo_repository,
                manifest_path = cargo_manifest_path,
                open_source = open_source,
                crate_type = cargo_crate_type,
                os_dep_features = cargo_os_deps,
                proc_macro = proc_macro,
                bins = bins,
            )

    # A gen_cargo_only target exists for its Cargo.toml alone, so it makes nothing without gen_cargo.
    if gen_cargo_only:
        return

    lib_target = ":{}-lib".format(name) if binary_only else ":{}".format(name)
    lib_target_deps = [] if binary_only else [lib_target]

    # clone because immutable
    env = {k: v for k, v in kwargs.pop("env", {}).items()}
    if cargo_env:
        env["CARGO_MANIFEST_DIR"] = "."
        env["CARGO_PKG_NAME"] = name
        env["CARGO_PKG_VERSION"] = "0.0.0"
        env["CARGO_PKG_AUTHORS"] = "Admix Pty. Ltd."
        env["CARGO_PKG_DESCRIPTION"] = description or "Description"
        srcs = selects.apply(srcs, lambda srcs: srcs + ["Cargo.toml"])

    kwargs["env"] = env

    # see comments on rust_config.incremental_enabled (goto def)
    # we allow individual crates to override this
    incremental_enabled = _set_incremental(kwargs)

    # rust-project doesn't merge these into a megatarget any more.
    test_targets = [":test-{}".format(test) for test in tests]

    resources = kwargs.pop("resources", [])
    if test_resources == None:
        test_resources = resources
    elif type(resources) == type({}):
        test_resources = resources | test_resources
    else:
        test_resources = resources + test_resources

    create_test_target = unittest and kwargs.get("default_target_platform") != "oss//build/platforms:wasm32"

    if binary_only:
        crate_root = crate_root or "src/main.rs"
        if create_test_target:
            prelude.rust_test(
                # rust-project also expects we name the test targets with "-unittest"
                #
                name = "{}-unittest".format(name),
                srcs = srcs,
                crate_root = crate_root,
                deps = _add_os_deps(deps + test_deps, os_deps),
                resources = test_resources,
                link_style = link_style,
                rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = False),
                incremental_enabled = incremental_enabled(True),
                **kwargs
            )
            test_targets = test_targets + [":{}-unittest".format(name)]
        prelude.rust_binary(
            name = name,
            crate_root = crate_root,
            srcs = srcs,
            deps = _add_os_deps(deps + bin_deps, os_deps),
            link_style = link_style,
            visibility = visibility,
            tests = test_targets,
            resources = resources,
            rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = False, wasm_opt_level = wasm_opt_level),
            incremental_enabled = incremental_enabled(False),
            **kwargs
        )
    else:
        crate_root = crate_root or "src/lib.rs"
        if create_test_target and not proc_macro:
            prelude.rust_test(
                # rust-project also expects we name the test targets with "-unittest"
                #
                name = "{}-unittest".format(name),
                srcs = srcs,
                crate_root = crate_root,
                deps = _add_os_deps(deps + test_deps, os_deps),
                resources = test_resources,
                link_style = link_style,
                rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = False),
                incremental_enabled = incremental_enabled(True),
                **kwargs
            )
            test_targets = test_targets + [":{}-unittest".format(name)]

        _deps = _add_os_deps(deps, os_deps)
        rustdoc_flags = _mk_rustdoc_flags(
            prefix = name,
            deps = _deps,
            features = kwargs.get("features", []),
        )
        prelude.rust_library(
            name = name,
            deps = _deps,
            srcs = srcs,
            crate_root = crate_root,
            visibility = visibility,
            preferred_linkage = preferred_linkage,
            proc_macro = proc_macro,
            tests = test_targets,
            doctests = doctests,
            doc_link_style = doc_link_style,
            resources = resources,
            link_style = link_style,
            rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = False, wasm_opt_level = wasm_opt_level),
            rustdoc_flags = rustdoc_flags,
            incremental_enabled = incremental_enabled(False),
            **kwargs
        )

    for example in examples:
        source = "examples/{}.rs".format(example)
        ex_srcs = [source]
        if cargo_env:
            ex_srcs = ex_srcs + ["Cargo.toml"]
        prelude.rust_binary(
            name = "example-{}".format(example),
            crate_root = source,
            srcs = ex_srcs,
            deps = _add_os_deps(deps + example_deps + bin_deps + lib_target_deps, os_deps),
            link_style = link_style,
            resources = resources,
            rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = True),
            incremental_enabled = incremental_enabled(False),
            **kwargs
        )
    for test in tests:
        named_rs = "tests/{}.rs".format(test)
        main_rs = "tests/{}/main.rs".format(test)
        test_srcs = glob([named_rs, "tests/{}/**/*.rs".format(test)] + test_data + test_data_per_test.get(test, []))
        if named_rs in test_srcs:
            source = named_rs
        elif main_rs in test_srcs:
            source = main_rs
        else:
            fail("tests/{}.rs or tests/{}/main.rs must be present".format(test, test))
        if cargo_env:
            test_srcs = test_srcs + ["Cargo.toml"]
        prelude.rust_test(
            name = "test-{}".format(test),
            crate_root = source,
            srcs = test_srcs,
            deps = _add_os_deps(deps + test_deps + bin_deps + lib_target_deps + test_deps_per_test.get(test, []), os_deps),
            resources = test_resources,
            link_style = link_style,
            rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = True),
            incremental_enabled = incremental_enabled(True),
            **kwargs
        )
    for bin in bins:
        prelude.rust_binary(
            name = "bin-{}".format(bin["name"]) if bin["name"] == name else bin["name"],
            crate_root = bin["src_path"],
            srcs = srcs + [bin["src_path"]],
            deps = _add_os_deps(deps + lib_target_deps + bin_deps + test_deps, os_deps),
            link_style = link_style,
            resources = resources,
            visibility = visibility,
            rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = True),
            incremental_enabled = incremental_enabled(False),
            **kwargs
        )
    for bench in benches:
        crate_root = "benches/{}.rs".format(bench)
        prelude.rust_binary(
            name = "bench-{}".format(bench),
            srcs = [crate_root],
            crate_root = crate_root,
            deps = _add_os_deps(deps + lib_target_deps + bin_deps + test_deps, os_deps),
            link_style = link_style,
            resources = resources,
            rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = True),
            incremental_enabled = incremental_enabled(False),
            **kwargs
        )

def rust_protobuf_library(
        name,
        srcs,
        build_script,
        protos,
        build_deps = [],
        build_env = {},
        env = {},
        **kwargs):
    build_name = name + "-build"
    proto_name = name + "-proto"

    prelude.rust_binary(
        name = build_name,
        crate_root = build_script,
        srcs = [build_script],
        deps = build_deps + [
            "third_party//rust:prost-build",
        ],
    )

    build_env = build_env or {}
    prelude.genrule(
        name = proto_name,
        srcs = protos,
        cmd = "$(exe :{})".format(build_name),
        env = build_env,
        out = ".",
    )

    env = env or {}
    env["OUT_DIR"] = "$(location :{})".format(proto_name)
    srcs = srcs + []
    rust_library(name = name, srcs = srcs, env = env, **kwargs)

def rust_binary(name, **kwargs):
    kwargs["binary_only"] = True
    rust_library(name, **kwargs)

def rust_test(rustc_flags = [], **kwargs):
    rustc_flags = _mk_rustc_flags(rustc_flags, allow_unused = True)
    incremental_enabled = _set_incremental(kwargs)
    kwargs["incremental_enabled"] = incremental_enabled(True)
    kwargs["rustc_flags"] = rustc_flags
    prelude.rust_test(**kwargs)

def rust_test_binary(rustc_flags = [], **kwargs):
    """Build a Rust test harness for another runner, without registering a standalone test."""
    incremental_enabled = _set_incremental(kwargs)
    kwargs["incremental_enabled"] = incremental_enabled(True)
    kwargs["rustc_flags"] = _mk_rustc_flags(rustc_flags + ["--test"], allow_unused = True)
    prelude.rust_binary(**kwargs)
