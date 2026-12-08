# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publish a branch release and print its install instructions."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import urllib.request

try:
    from . import publish_moving
except ImportError:
    import publish_moving


def tag_for(branch):
    """`branch-<name>`; a name with other characters also gets a short hash of the real name, so
    `feature/foo` and `feature-foo` never share a release."""
    if not branch:
        raise ValueError("branch name is empty")
    safe = re.sub(r"[^A-Za-z0-9._-]", "-", branch)
    if safe != branch:
        safe += "-" + hashlib.sha256(branch.encode()).hexdigest()[:8]
    return "branch-" + safe


def discover_branch():
    if Path(".jj").exists():
        # A workspace's @ is empty; the bookmark belongs to its parent.
        output = subprocess.check_output(["jj", "bookmark", "list", "-r", "@-"], text=True)
        names = [line.split(":", 1)[0].strip() for line in output.splitlines() if ":" in line]
        if names:
            return names[0]
        raise ValueError("no bookmark on @-; pass --branch")
    return subprocess.check_output(["git", "branch", "--show-current"], text=True).strip()


def check_source_commit(sha):
    """The plugin copy and wheels must come from the same source as the release index."""
    if Path(".jj").exists():
        changed = subprocess.check_output(["jj", "diff", "--from", sha, "--to", "@", "--summary"], text=True)
    else:
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        if head != sha:
            raise SystemExit(f"checkout is {head}, not the release commit {sha}")
        changed = subprocess.check_output(["git", "status", "--porcelain"], text=True)
    if changed.strip():
        raise SystemExit("source checkout differs from the release commit; publish from the exact build commit")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--branch")
    args = parser.parse_args()
    publish_moving.to_repository_root()
    branch = args.branch or discover_branch()
    tag = tag_for(branch)
    sha, _ = publish_moving.commit_info()
    check_source_commit(sha)
    version = publish_moving.publish(tag, commit=sha, branch=branch)
    index_url = f"https://github.com/designonce/golf-live/releases/download/{tag}/{tag}.json"
    with urllib.request.urlopen(index_url, timeout=30) as response:
        index = json.load(response)
    if index.get("commit") != sha or index.get("version") != version:
        raise SystemExit(f"{tag} index changed after publishing; plugin not published")
    try:
        from . import publish_marketplace
    except ImportError:
        import publish_marketplace
    publish_marketplace.publish(tag, version, index["builds"], sha, launcher_url=index["launcher"])
    print(index["install"])
    print(f"Use the {tag} release.")


if __name__ == "__main__":
    main()
