# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check that a full release's version is final, above every final on PyPI and not on PyPI yet."""

import argparse
import json
import re
import urllib.error
import urllib.request

PROJECT = "design-once"
FINAL = r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
TAGS = ("manylinux_2_34_x86_64", "win_amd64", "macosx_11_0_arm64")


def final_version(requested: str, releases: dict) -> str:
    if not re.fullmatch(FINAL, requested):
        raise ValueError("final version must have three numeric parts")
    finals = [tuple(map(int, key.split("."))) for key in releases if re.fullmatch(FINAL, key)]
    if finals and tuple(map(int, requested.split("."))) <= max(finals):
        raise ValueError("final version must be above the highest final on PyPI")
    return requested


def unused(version: str, files: list[str]) -> None:
    """Refuse a version PyPI already has files for, naming the files of a partial release."""
    if not files:
        return
    expected = [f"design_once-{version}-cp311-abi3-{tag}.whl" for tag in TAGS]
    if sorted(set(files)) == sorted(expected):
        raise ValueError(f"{PROJECT} {version} is on PyPI already; use a higher version")
    existing = ", ".join(sorted(set(files)))
    missing = ", ".join(name for name in expected if name not in files)
    raise ValueError(
        f"{PROJECT} {version} has a partial release on PyPI; existing: {existing}; missing: {missing}; "
        "release a higher version"
    )


def get_json(url: str, fetch=urllib.request.urlopen) -> dict | None:
    """The JSON at url, or None when PyPI answers 404."""
    try:
        with fetch(url, timeout=15) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise


def check(version: str, fetch=urllib.request.urlopen) -> str:
    project = get_json(f"https://pypi.org/pypi/{PROJECT}/json", fetch)
    releases = project.get("releases") if project else None
    if not isinstance(releases, dict):
        raise ValueError("PyPI did not return a releases map")
    final_version(version, releases)
    release = get_json(f"https://pypi.org/pypi/{PROJECT}/{version}/json", fetch)
    urls = release.get("urls") if release else []
    if not isinstance(urls, list) or not all(
        isinstance(item, dict) and isinstance(item.get("filename"), str) for item in urls
    ):
        raise ValueError(f"PyPI returned invalid JSON for {PROJECT} {version}")
    unused(version, [item["filename"] for item in urls])
    return version


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    try:
        print(check(args.version))
    except ValueError as error:
        raise SystemExit(f"::error::{error}")


if __name__ == "__main__":
    main()
