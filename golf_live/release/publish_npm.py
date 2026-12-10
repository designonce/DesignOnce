# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publish checked npm packages through GitHub trusted publishing."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request

from check_npm import check

REGISTRY = "https://registry.npmjs.org/"
# npm scans a new version before it serves it: "Your package is being processed and may take a few
# minutes to become available."
VISIBLE_TIMEOUT_SECONDS = 30 * 60
VISIBLE_INTERVAL_SECONDS = 30


def registry_integrity(name: str, version: str, fetch=urllib.request.urlopen) -> str | None:
    url = f"{REGISTRY}{urllib.parse.quote(name, safe='')}/{urllib.parse.quote(version, safe='')}"
    try:
        with fetch(url, timeout=20) as response:
            data = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise
    if data.get("name") != name or data.get("version") != version:
        raise ValueError(f"unexpected registry metadata for {name}@{version}")
    integrity = data.get("dist", {}).get("integrity")
    if not isinstance(integrity, str) or not integrity.startswith("sha512-"):
        raise ValueError(f"no SHA-512 integrity for {name}@{version}")
    return integrity


def registry_tag(name: str, tag: str, fetch=urllib.request.urlopen) -> str | None:
    url = f"{REGISTRY}-/package/{urllib.parse.quote(name, safe='')}/dist-tags"
    try:
        with fetch(url, timeout=20) as response:
            tags = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise
    if not isinstance(tags, dict) or (tag in tags and not isinstance(tags[tag], str)):
        raise ValueError(f"invalid {tag} dist-tag for {name}")
    return tags.get(tag)


def beta_order(version: str) -> tuple[int, int, int, int]:
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)-dev\.(\d+)", version)
    if not match:
        raise ValueError(f"invalid beta version: {version}")
    return tuple(map(int, match.groups()))


def update_tag(
    name: str,
    version: str,
    tag: str,
    *,
    fetch=urllib.request.urlopen,
    run=None,
    sleep=time.sleep,
    clock=time.monotonic,
) -> str:
    # npm publishes before the beta wheels, so the beta index does not name this version yet.
    # The tag only moves forward: a stale run's older version leaves it in place.
    found = registry_tag(name, tag, fetch)
    if found == version:
        return "current"
    if tag == "beta" and found is not None and beta_order(found) > beta_order(version):
        print(f"{name}@{version}: beta already points to newer {found}")
        return "newer"
    (run or subprocess.run)(
        ["npm", "dist-tag", "add", f"{name}@{version}", tag, "--registry", REGISTRY, "--ignore-scripts"],
        check=True,
    )
    # The registry can serve the old dist-tags for some time after it accepts the change.
    deadline = clock() + VISIBLE_TIMEOUT_SECONDS
    while True:
        found = registry_tag(name, tag, fetch)
        if found == version:
            return "updated"
        if tag == "beta" and found is not None and beta_order(found) > beta_order(version):
            print(f"{name}@{version}: beta already points to newer {found}")
            return "newer"
        remaining = deadline - clock()
        if remaining <= 0:
            raise ValueError(
                f"{name}: {tag} did not point to {version} within {VISIBLE_TIMEOUT_SECONDS}s of the update"
            )
        print(f"{name}: {tag} still points to {found}; checking again")
        sleep(min(VISIBLE_INTERVAL_SECONDS, remaining))


def wait_until_visible(
    name: str, version: str, fetch=urllib.request.urlopen, sleep=time.sleep, clock=time.monotonic
) -> str:
    """The integrity npm serves for a version it accepted, once its processing has finished."""
    deadline = clock() + VISIBLE_TIMEOUT_SECONDS
    while True:
        found = registry_integrity(name, version, fetch)
        if found is not None:
            return found
        remaining = deadline - clock()
        if remaining <= 0:
            raise ValueError(
                f"{name}@{version}: npm accepted it but did not serve it within {VISIBLE_TIMEOUT_SECONDS}s"
            )
        print(f"{name}@{version}: not served yet; checking again")
        sleep(min(VISIBLE_INTERVAL_SECONDS, remaining))


def publish_one(
    directory: Path,
    tag: str,
    fetch=urllib.request.urlopen,
    run=None,
    dry_run: bool = False,
    sleep=time.sleep,
    clock=time.monotonic,
) -> str:
    manifest = json.loads((directory / "package.json").read_text())
    name, version = manifest["name"], manifest["version"]
    # npm pack's integrity is the SHA-512 of the archive that npm publish would send.
    packed = json.loads(
        subprocess.check_output(["npm", "pack", "--dry-run", "--json", "--ignore-scripts"], cwd=directory, text=True)
    )
    local = packed[0]["integrity"]
    # npm adds provenance automatically when the trusted publisher runs in public DesignOnce.
    command = [
        "npm",
        "publish",
        "--ignore-scripts",
        "--access",
        "public",
        "--tag",
        f"pending-{os.environ.get('GITHUB_RUN_ID', 'local')}",
        "--registry",
        REGISTRY,
    ]
    if dry_run:
        (run or subprocess.run)(["npm", "publish", "--dry-run", *command[2:]], cwd=directory, check=True)
    existing = registry_integrity(name, version, fetch)
    if existing is not None:
        if existing != local:
            raise ValueError(f"{name}@{version} already exists with different integrity; release a new version")
        print(f"{name}@{version} already published with identical integrity")
        return "skipped"
    if dry_run:
        print(f"{name}@{version} absent from npm; dry run only")
        return "absent"
    result = (run or subprocess.run)(command, cwd=directory, capture_output=True, text=True)
    print(result.stdout, end="")
    print(result.stderr, end="")
    # A retry of a version npm accepted but does not serve yet: npm refuses it, so wait for the first.
    if result.returncode != 0 and "cannot publish over" not in result.stderr.lower():
        raise subprocess.CalledProcessError(result.returncode, command, result.stdout, result.stderr)
    if wait_until_visible(name, version, fetch, sleep, clock) != local:
        raise ValueError(f"{name}@{version}: published integrity differs from staged archive")
    print(f"Published {name}@{version} (pending)")
    return "published"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--tag", choices=("latest", "beta"), required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--publish", action="store_true", help="Actually publish (CI only)")
    mode.add_argument("--dry-run", action="store_true", help="Check registry and run npm publish --dry-run")
    args = parser.parse_args()
    if not args.dry_run and (
        os.environ.get("GITHUB_ACTIONS") != "true" or not os.environ.get("ACTIONS_ID_TOKEN_REQUEST_URL")
    ):
        raise SystemExit("publishing requires GitHub Actions OIDC")
    check(args.root)
    names = ("golf-js", "cinema-js")
    for name in names:
        publish_one(args.root / name, args.tag, dry_run=args.dry_run)
    if not args.dry_run:
        # Both immutable versions must exist before any moving tag is changed. Re-read the
        # beta index and each registry tag immediately before updating it, including retries.
        version = json.loads((args.root / "golf-js/package.json").read_text())["version"]
        for name in names:
            update_tag(f"@design-once/{name}", version, args.tag)


if __name__ == "__main__":
    main()
