# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@oss//build/ainc/config.bzl", "rust_config", "track_change_detection")
load("@prelude//rust:cargo_package.bzl", "apply_platform_attrs", _cargo = "cargo")
load("@prelude//utils:selects.bzl", "selects")

prelude = native

# Features that depend on Buck constraints reindeer platforms do not have, such as incrsan. An
# -incrsan variant of every reindeer platform would be too much work.
#
# crate name -> extra features selector
FEATURE_PATCHES = {
    # keep sorted
    "bevy_ecs": track_change_detection,
    "incremental": select({
        "oss//build/ainc/incrsan:enabled": ["nightly-incrsan"],
        "DEFAULT": [],
    }),
}

# Crates linked as shared libraries in debug builds, so the many binaries that use them do not each
# link a copy. Each links its own dependencies statically, as Bevy's `dynamic_linking` feature does
# through its bevy_dylib crate.
_SHARED_IN_DEBUG = ["bevy_internal"]

# Prefixed with _ for macro crates, may not be necessary
#
_CRATE_VERSION = regex("""^_?(?P<crate_name>[\\p{L}\\p{N}_-]+)-(?P<semver>(?P<major>0|[1-9]\\d*)\\.(?P<minor>0|[1-9]\\d*)\\.(?P<patch>0|[1-9]\\d*)(?:-(?P<prerelease>(?:0|[1-9]\\d*|\\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\\.(?:0|[1-9]\\d*|\\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\\+(?P<buildmetadata>[0-9a-zA-Z-]+(?:\\.[0-9a-zA-Z-]+)*))?)$""")
_SEMVER_ONLY = regex("""^-(?P<semver>(?P<major>0|[1-9]\\d*)\\.(?P<minor>0|[1-9]\\d*)\\.(?P<patch>0|[1-9]\\d*)(?:-(?P<prerelease>(?:0|[1-9]\\d*|\\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\\.(?:0|[1-9]\\d*|\\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\\+(?P<buildmetadata>[0-9a-zA-Z-]+(?:\\.[0-9a-zA-Z-]+)*))?)$""")

def _split_crate_version(name: str) -> None | typing.Any:
    if not _CRATE_VERSION.match(name):
        return None

    # there is regex().match, but no getting the match groups back out
    # so do this manually
    for i in range(0, len(name)):
        substr = name[i:]
        if _SEMVER_ONLY.match(substr):
            break

    # failed to find
    if i + 1 == len(name):
        return None

    common_name = name[:i]
    semver = name[i + 1:]

    return (common_name, semver)

def _rust_library_with_rustdoc(name, rustc_flags = [], **kwargs):
    crate = kwargs.get("crate", "___________")
    features = kwargs.pop("features", [])
    env = kwargs.pop("env", {})
    if crate in FEATURE_PATCHES:
        features = selects.apply(features, lambda fs: fs + FEATURE_PATCHES[crate])

    # make rustdoc link to docs.rs whenever we are building docs for one of our crates.
    #
    # it is possible to configure at the time rustdoc is documenting our crates, however
    # buck2 prelude has recently removed --extern-html-root-url support, because it was
    # not flexible enough / couldn't easily be customized through the toolchain alone.
    # It wasn't good enough to let you encode docs.rs links because you can't pass a regex
    # version splitter function through a toolchain attribute. So that would have had to be
    # programmed into the rust rules.
    #
    # This way is pretty neat anyway.
    #
    spl = _split_crate_version(name)
    if spl != None:
        (n, semver) = spl
        docs_rs_url = "https://docs.rs/{}/{}/".format(n, semver)

        # must modify the rustc_flags (not rustdoc_flags), because the crate attribute
        # for doc(html_root_url) has to be embedded in the .rlib file.
        # buck2 gives rustdoc the static-pic .rlib of all the dependencies, I believe.

        # we need "nightly" rust for this one unstable compiler flag (-Zcrate-attr)
        # but we don't want to allow third party crates to actually use any unstable
        # features via #![feature(...)].
        #
        # -Zallow-features= disables all unstable features.
        # if you try to use one, you get:
        #
        # error[E0725]: the feature `type_alias_impl_trait` is not in the list of allowed features
        #  --> ./thing/main.rs:1:12
        #   |
        # 1 | #![feature(type_alias_impl_trait)]
        #   |            ^^^^^^^^^^^^^^^^^^^^^
        #
        # However, don't do that if we are configured to use the nightly channel anyway.
        no_nightly_features = select({
            "oss//build/ainc/rust_channel:nightly": [],
            "DEFAULT": ["-Zallow-features="],
        })
        rustc_flags = selects.apply(
            no_nightly_features,
            # this weird ordering is just so we don't kill the cache
            lambda nnf: rustc_flags + [
                "-Zunstable-options",
            ] + nnf + [
                "-Zcrate-attr=doc(html_root_url = \"{}\")".format(docs_rs_url),
            ],
        )

    if crate in _SHARED_IN_DEBUG:
        kwargs["preferred_linkage"] = select({
            "oss//build/ainc/mode:debug": select({
                "config//os:linux": "shared",
                "DEFAULT": "any",
            }),
            "DEFAULT": "any",
        })
        kwargs["link_style"] = "static_pic"

    _cargo.rust_library(
        name,
        features = features,
        # set the ones from the fixups.toml to go last, so they win
        rustc_flags = selects.apply(rustc_flags, lambda flags: rust_config.dep_opt_level_args + flags),
        env = env,
        **kwargs
    )

cargo = struct(
    rust_library = _rust_library_with_rustdoc,
    rust_binary = _cargo.rust_binary,
)
