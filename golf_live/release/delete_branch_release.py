# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Remove a merged branch's moving release, its tag and its plugin marketplace branch, if present."""

import argparse
import json
import subprocess
import tempfile

from simple_index import update_pages

try:
    from .publish_branch import tag_for
except ImportError:
    from publish_branch import tag_for

REPO = "designonce/golf-live"
MARKETPLACE_REPO = "designonce/DesignOnce"


def recorded_branch(tag):
    """The branch the release's index names, or None when it names none."""
    with tempfile.TemporaryDirectory() as tmp:
        result = subprocess.run(
            ["gh", "release", "download", tag, "--repo", REPO, "--pattern", f"{tag}.json", "--dir", tmp],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0:
            raise RuntimeError(result.stderr)
        with open(f"{tmp}/{tag}.json") as index:
            return json.load(index).get("branch")


def delete(branch):
    tag = tag_for(branch)
    result = subprocess.run(["gh", "release", "view", tag, "--repo", REPO], capture_output=True, text=True)
    if result.returncode == 0:
        recorded = recorded_branch(tag)
        if recorded is not None and recorded != branch:
            print(f"{tag} was published from {recorded}, not {branch}; left in place")
            return
        subprocess.run(["gh", "release", "delete", tag, "--repo", REPO, "--yes"], check=True)
    elif "release not found" not in result.stderr:
        raise RuntimeError(result.stderr)
    ref = f"repos/{REPO}/git/ref/tags/{tag}"
    result = subprocess.run(["gh", "api", ref], capture_output=True, text=True)
    if result.returncode == 0:
        subprocess.run(["gh", "api", "-X", "DELETE", f"repos/{REPO}/git/refs/tags/{tag}"], check=True)
    elif "404" not in result.stderr and "Not Found" not in result.stderr:
        raise RuntimeError(result.stderr)
    update_pages(REPO, "gh-pages", tag)
    delete_marketplace_branch(tag)


def delete_marketplace_branch(tag):
    """Delete the `plugin/<tag>` branch that holds the release's plugin, if present."""
    name = f"heads/plugin/{tag}"
    result = subprocess.run(["gh", "api", f"repos/{MARKETPLACE_REPO}/git/ref/{name}"], capture_output=True, text=True)
    if result.returncode == 0:
        subprocess.run(["gh", "api", "-X", "DELETE", f"repos/{MARKETPLACE_REPO}/git/refs/{name}"], check=True)
    elif "404" not in result.stderr and "Not Found" not in result.stderr:
        raise RuntimeError(result.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--branch", required=True)
    args = parser.parse_args()
    delete(args.branch)


if __name__ == "__main__":
    main()
