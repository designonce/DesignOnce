# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publish a branch release and print its install instructions."""

import argparse
from datetime import datetime, timedelta, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import time
import urllib.error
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
    safe = re.sub(r"[^a-z0-9-]", "-", branch.lower())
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


def next_version(tag: str):
    """Reserve a new timestamp if the moving index already names this second."""
    now = datetime.now(timezone.utc)
    url = f"https://github.com/designonce/golf-live/releases/download/{tag}/{tag}.json"
    try:
        with urllib.request.urlopen(url, timeout=30) as response:
            previous = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code != 404:
            raise
        previous = {}
    base = publish_moving.base_version()
    previous_version = previous.get("version")
    if previous_version is not None and not re.fullmatch(re.escape(base) + r"\.dev\d{14}", previous_version):
        raise RuntimeError(f"{tag} names an unexpected wheel version: {previous_version}")
    for seconds in range(3):
        version = publish_moving.dev_version(base, now + timedelta(seconds=seconds))
        if previous_version is None or version.rsplit(".dev", 1)[1] > previous_version.rsplit(".dev", 1)[1]:
            return version
    raise RuntimeError(f"{tag} already uses the next three publish versions; retry later")


def wait_for_index(tag, sha, version, fetch=None, sleep=None, clock=None, wait_seconds=60):
    """Wait for the uploaded release index to become available and current."""
    fetch = fetch or urllib.request.urlopen
    sleep = sleep or time.sleep
    clock = clock or time.monotonic
    url = f"https://github.com/designonce/golf-live/releases/download/{tag}/{tag}.json"
    deadline = clock() + wait_seconds
    delay = 1
    while True:
        try:
            with fetch(url, timeout=30) as response:
                index = json.load(response)
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
        except (urllib.error.URLError, TimeoutError):
            pass
        else:
            # GitHub can briefly serve the previous release after replacing this moving tag.
            if index.get("version") == version:
                if index.get("commit") != sha:
                    raise SystemExit(f"{tag} index changed after publishing; plugin not published")
                return index
        if clock() >= deadline:
            raise SystemExit(
                f"{tag} release was uploaded but its index could not be read within {wait_seconds} seconds; "
                "the plugin was not published"
            )
        sleep(min(delay, deadline - clock()))
        delay = min(delay * 2, 5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--branch")
    args = parser.parse_args()
    publish_moving.to_repository_root()
    branch = args.branch or discover_branch()
    tag = tag_for(branch)
    sha, _ = publish_moving.commit_info()
    check_source_commit(sha)
    version = publish_moving.publish(tag, commit=sha, branch=branch, version=next_version(tag))
    index = wait_for_index(tag, sha, version)
    try:
        from . import publish_marketplace
    except ImportError:
        import publish_marketplace
    publish_marketplace.publish(tag, version, index["builds"], sha, launcher_url=index["launcher"])
    name = publish_marketplace.branch_plugin_name(tag)
    print(
        f"Published {tag}. Ask before replacing a working golf. Disable the stable design-once@design-once or design-once-beta@design-once plugin while testing; keep its marketplace registration. Start a new session after disabling it."
    )
    print("Claude Code: claude plugin marketplace add designonce/golf-live")
    print(f"             claude plugin install {name}@golf-live")
    print("After another publish: claude plugin marketplace update golf-live")
    print(f"                       claude plugin update {name}@golf-live")
    print(f"In session: /plugin marketplace add designonce/golf-live; /plugin install {name}@golf-live")
    print(f"            /plugin marketplace update golf-live; /plugin update {name}@golf-live")
    print(
        f"Claude app (Cowork or a Code session; Chat cannot run golf): add https://github.com/designonce/golf-live and select {name}."
    )
    print("Codex: codex plugin marketplace add designonce/golf-live")
    print(f"       codex plugin add {name}@golf-live")
    print("After another publish: codex plugin marketplace upgrade golf-live")
    print(f"                       codex plugin add {name}@golf-live")
    print(
        f"On exit, disable/uninstall {name}@golf-live, re-enable the stable plugin, and keep the installed golf CLI until you choose a different build."
    )
    print(
        "If the branch ref disappears, installed copies may remain cached but cannot update; choose a live branch or stable plugin."
    )


if __name__ == "__main__":
    main()
