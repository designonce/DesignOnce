# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""
Buck cells and labels, for the private repo and the public repo.

In the private repo, the open-source code is the cell oss// (the oss/ folder). In the public repo it
is the root cell, and `oss` is another name for it, so that BUCK files work in both repos. BUCK
files of open-source code must only use oss// labels for each other, never // or root//.
"""

import functools
import json
from pathlib import Path
from subprocess import PIPE, run


@functools.cache
def project_root() -> Path:
    out = run(["buck2", "root", "--kind", "project"], stdout=PIPE, check=True)
    return Path(out.stdout.decode("utf-8").strip())


@functools.cache
def cells() -> dict[str, Path]:
    """Each cell's name and folder."""
    out = run(["buck2", "audit", "cell", "--json"], stdout=PIPE, check=True)
    return {name: Path(path) for name, path in json.loads(out.stdout).items()}


@functools.cache
def oss_root() -> Path:
    """The folder of the open-source code: oss/ in the private repo, the repo root in the public repo.
    `cells()` has no oss in the public repo, where it is another name for the root cell."""
    out = run(["buck2", "audit", "cell", "--json", "oss"], stdout=PIPE, check=True)
    return Path(json.loads(out.stdout)["oss"])


@functools.cache
def config_section(section: str) -> dict[str, str]:
    """The settings in a buckconfig section, by key."""
    out = run(["buck2", "audit", "config", "--json", section], cwd=project_root(), stdout=PIPE, check=True)
    return {key.removeprefix(f"{section}."): value for key, value in json.loads(out.stdout).items()}


@functools.cache
def is_public_repo() -> bool:
    """`[ainc] oss_repo`, which only the public repo's .buckconfig sets."""
    key = "ainc.oss_repo"
    out = run(["buck2", "audit", "config", "--json", key], stdout=PIPE, check=True)
    return json.loads(out.stdout).get(key) == "true"


def package_label(package: Path) -> str:
    """The label of a package folder, e.g. oss//golf for oss/golf in the private repo."""
    folder = package.resolve()
    candidates = [(name, path) for name, path in cells().items() if folder.is_relative_to(path)]
    if not candidates:
        raise Exception(f"{package} is not in any cell")
    # the innermost cell, as cells can be inside other cells (oss/ is inside the root cell)
    name, path = max(candidates, key=lambda c: len(c[1].parts))
    rel = folder.relative_to(path).as_posix()
    return f"{name}//{'' if rel == '.' else rel}"


def local_label(label: str) -> str:
    """How to write a label of our own code in a BUCK file: root//x or //x as //x in the private
    repo, and as oss//x in the public repo, where the root cell is the open-source code."""
    if label.startswith("root//"):
        label = label.removeprefix("root")
    if label.startswith("//") and is_public_repo():
        return "oss" + label
    return label


def is_open_source_package(package: Path) -> bool:
    """oss// is open source, as is everything in the public repo."""
    return package_label(package).startswith("oss//") or is_public_repo()
