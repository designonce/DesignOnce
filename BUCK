# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# A target that does nothing, so scripts can read package settings from oss/PACKAGE without naming
# a real target, e.g. the cells open-source code may use:
#   buck2 uquery oss//:package --output-attribute within_view
export_file(
    name = ".taplo.toml",
    src = ".taplo.toml",
    visibility = ["PUBLIC"],
)

# golf_reference_tests runs the README's Rust example as a doctest.
export_file(
    name = "README.md",
    src = "README.md",
    visibility = ["oss//golf_reference_tests/..."],
)

export_file(
    name = "LICENSE-MIT",
    src = "LICENSE-MIT",
    visibility = ["PUBLIC"],
)

export_file(
    name = "LICENSE-APACHE",
    src = "LICENSE-APACHE",
    visibility = ["PUBLIC"],
)

filegroup(
    name = "package",
    srcs = [],
)
