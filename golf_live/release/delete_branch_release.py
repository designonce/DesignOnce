# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Remove a merged branch's catalog entry, plugin ref, release, tag and Pages index."""

import argparse
import base64
import json
import subprocess
import tempfile

from simple_index import _git_api, _git_sha, _GitApiError, update_pages

try:
    from .publish_branch import tag_for
except ImportError:
    from publish_branch import tag_for

REPO = "designonce/golf-live"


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


def optional_api(path):
    try:
        return _git_api(REPO, path)
    except _GitApiError as error:
        if error.status == 404:
            return None
        raise


def identity(tag):
    release = optional_api(f"releases/tags/{tag}")
    ref = optional_api(f"git/ref/heads/plugin/{tag}")
    return (release["id"] if release else None, _git_sha(ref["object"]["sha"]) if ref else None)


def catalog_tags():
    from publish_marketplace import MAIN_CATALOGS, validate_branch_catalogs

    head = _git_sha(_git_api(REPO, "git/ref/heads/main")["object"]["sha"])
    tree = _git_sha(_git_api(REPO, f"git/commits/{head}")["tree"]["sha"])
    response = _git_api(REPO, f"git/trees/{tree}?recursive=1")
    if response.get("truncated") is not False:
        raise ValueError("truncated golf-live main tree")
    entries = {item["path"]: item for item in response["tree"]}
    catalogs = {}
    for path in MAIN_CATALOGS:
        blob = _git_api(REPO, f"git/blobs/{_git_sha(entries[path]['sha'])}")
        if blob.get("encoding") != "base64":
            raise ValueError("invalid catalog encoding")
        catalogs[path] = json.loads(base64.b64decode("".join(blob["content"].split()), validate=True))
    return validate_branch_catalogs(catalogs)


def catalog_still_absent(tag):
    if tag in catalog_tags():
        raise RuntimeError(f"{tag} was republished during cleanup; review manually")


def delete(branch):
    """Separate tags may be cleaned up concurrently; do not publish while merging the same tag."""
    from publish_marketplace import update_branch_catalog

    tag = tag_for(branch)
    release_id, ref_sha = identity(tag)
    tag_ref = optional_api(f"git/ref/tags/{tag}")
    if release_id is None and tag not in catalog_tags():
        if ref_sha is not None or tag_ref is not None:
            raise RuntimeError(f"{tag} has no release or matching catalog entry; review manually")
    if release_id is not None:
        recorded = recorded_branch(tag)
        if recorded != branch:
            raise RuntimeError(f"{tag} was published from {recorded}, not {branch}; left in place")
    # This also validates ownership of an entry if a release is already missing.
    update_branch_catalog(tag, remove=True)
    if identity(tag) != (release_id, ref_sha):
        raise RuntimeError(f"{tag} changed during cleanup; review manually")
    catalog_still_absent(tag)
    if ref_sha is not None:
        subprocess.run(["gh", "api", "-X", "DELETE", f"repos/{REPO}/git/refs/heads/plugin/{tag}"], check=True)
    if release_id is not None:
        subprocess.run(["gh", "release", "delete", tag, "--repo", REPO, "--cleanup-tag", "--yes"], check=True)
    update_pages(REPO, "gh-pages", tag)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--branch", required=True)
    args = parser.parse_args()
    delete(args.branch)


if __name__ == "__main__":
    main()
