# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

load("@prelude//utils/buckconfig.bzl", "read_string")

def read_toolchain(section: str, key: str) -> str:
    """A toolchain value from .buckconfig.d/06-kmart-toolchains.ini, which the dev shell writes.

    Fails with a clear message when the file is missing, rather than a type error later on.
    """
    value = read_string(section, key, root_cell = True)
    if value == None:
        fail((
            "[{}] {} is not set. The dev shell writes it to .buckconfig.d/06-kmart-toolchains.ini: " +
            "run `direnv allow`, or run buck2 inside `nix develop`, at the root of the repo."
        ).format(section, key))
    return value
