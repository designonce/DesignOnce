# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Build and publish golf-live from a commit.

`--tag nightly` publishes an immutable release, `v<version>`, and points the `nightly` release at it.
`--tag branch-<name>` replaces that branch's moving release.

CI publishes the npm packages before a nightly's wheels, so no nightly names npm versions that do not
exist. It first runs `--plan`, which prints the next nightly version without building, then
publishes the npm packages at that version, and then runs `--tag nightly --version <version>`.
"""

import argparse
from datetime import datetime, timezone
import os
from pathlib import Path
import re
import subprocess


def run(*command):
    return subprocess.check_output(command, text=True).strip()


def to_repository_root():
    """Work from the repository root, wherever `buck2 run` or python started this."""
    os.chdir(subprocess.check_output(["buck2", "root", "--kind", "project"], text=True).strip())


def commit_info(commit=None):
    """Return (full SHA, UTC commit time) from jj, or from a plain Git checkout."""
    if Path(".jj").exists():
        revision = commit or "@-"
        sha = run("jj", "log", "-r", revision, "--no-graph", "-T", "commit_id")
        timestamp = run("jj", "log", "-r", revision, "--no-graph", "-T", "committer.timestamp()")
    else:
        sha = run("git", "rev-parse", commit or "HEAD")
        timestamp = run("git", "show", "-s", "--format=%cI", sha)
    if not re.fullmatch(r"[0-9a-fA-F]{40}", sha):
        raise ValueError("commit must resolve to a full SHA")
    timestamp = re.sub(r"\s+([+-]\d\d:\d\d)$", r"\1", timestamp)
    return sha, datetime.fromisoformat(timestamp.replace("Z", "+00:00")).astimezone(timezone.utc)


def subject(sha):
    """The commit's title."""
    if Path(".jj").exists():
        return run("jj", "log", "-r", sha, "--no-graph", "-T", "description.first_line()")
    return run("git", "show", "-s", "--format=%s", sha)


def merge_label(title):
    """(branch, pull request number) from GitHub's "Merge pull request #N from owner/branch"."""
    match = re.match(r"Merge pull request #(\d+) from [^/\s]+/(\S+)", title)
    return (match.group(2), match.group(1)) if match else (None, None)


def dev_version(base, timestamp):
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", base):
        raise ValueError("base version must be a final PEP 440 version")
    return base + ".dev" + timestamp.astimezone(timezone.utc).strftime("%Y%m%d%H%M%S")


def checked_dev_version(version, base):
    """A version given by `--version`: a dev version of this checkout's base version."""
    if not re.fullmatch(re.escape(base) + r"\.dev\d{14}", version):
        raise ValueError(f"version {version!r} is not a dev version of {base}")
    return version


def base_version():
    config = Path("oss/build/shared.buckconfig")
    if not config.exists():
        config = Path("build/shared.buckconfig")
    match = re.search(r"^version\s*=\s*(\S+)", config.read_text(), re.MULTILINE)
    if not match:
        raise ValueError("golf_live.version is missing")
    return match.group(1)


def publish(tag, commit=None, note=None, branch=None, now=None, pr=None, merged_branch=None, version=None):
    if not re.fullmatch(r"(?:nightly|branch-[A-Za-z0-9._-]+)", tag):
        raise ValueError("invalid moving tag")
    sha, committed = commit_info(commit)
    # The publish time, not the commit time: a second publish of one commit gets new wheel names, so
    # it never replaces a wheel an index still names.
    if version:
        version = checked_dev_version(version, base_version())
    else:
        version = dev_version(base_version(), now or datetime.now(timezone.utc))
    target = "oss//golf_live:wheels" if Path("oss/golf_live/BUCK").exists() else "//golf_live:wheels"
    if tag == "nightly":
        # An immutable release, v<version>, which nightly then names.
        options = ["-m", "release", "-c", f"golf_live.version={version}", "-c", f"golf_live.channel={tag}"]
        # CI gives the pull request from GitHub's API; a merge commit's title is the fallback, since
        # squash and rebase merges do not name the branch.
        if not pr:
            merged_branch, pr = merge_label(subject(sha))
        label = f"{merged_branch} (#{pr})" if merged_branch and pr else sha[:12]
        extra = [
            "--commit",
            sha,
            "--pointer-tag",
            "nightly",
            "--title",
            f"{version} · {label}",
            "--committed",
            committed.isoformat().replace("+00:00", "Z"),
            "--note",
            f"Commit: {sha}",
        ]
        if merged_branch and pr:
            extra += ["--branch", merged_branch, "--pr", str(pr), "--note", f"Merged: {merged_branch} (#{pr})"]
    else:
        options = [
            "-m",
            "release",
            "-c",
            f"golf_live.version={version}",
            "-c",
            f"golf_live.channel={tag}",
            "-c",
            f"golf_live.release_tag={tag}",
        ]
        extra = ["--moving-tag", tag, "--commit", sha]
        if branch:
            extra += ["--branch", branch]
    options += ["-c", "golf.cadmpeg=false"]
    subprocess.run(["buck2", "build", *options, target], check=True)
    command = ["buck2", "run", *options, target + "[publish]", "--", *extra]
    if note:
        command.extend(["--note", note])
    subprocess.run(command, check=True)
    return version


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--commit")
    parser.add_argument("--note")
    parser.add_argument("--pr", help="The pull request whose merge this is (nightly).")
    parser.add_argument("--merged-branch", help="That pull request's branch (nightly).")
    parser.add_argument("--version", help="Publish at this version, from an earlier --plan, not the current time.")
    parser.add_argument("--plan", action="store_true", help="Only print the version a publish now would use.")
    args = parser.parse_args()
    if args.plan:
        # Needs no Buck: CI plans on a GitHub-hosted runner, from the repository root.
        version = dev_version(base_version(), datetime.now(timezone.utc))
        print(version)
    else:
        to_repository_root()
        version = publish(
            args.tag,
            args.commit,
            args.note,
            pr=args.pr or None,
            merged_branch=args.merged_branch or None,
            version=args.version or None,
        )
    if os.environ.get("GITHUB_OUTPUT"):
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            output.write(f"version={version}\n")


if __name__ == "__main__":
    main()
