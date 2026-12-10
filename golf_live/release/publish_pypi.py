# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Start a full release: hotel's pypi-release.yml builds a commit on main at a final version.

The workflow publishes the npm packages, both PyPI wheels and plugin/full, in that order. The
commit defaults to the head of hotel's main.
"""

import argparse
import json
import re
import subprocess
import urllib.request

try:
    from .package_chatgpt import artifact_name
except ImportError:
    from package_chatgpt import artifact_name

# Only hotel has the trusted publisher and build environment for full releases.
HOTEL = False
PUBLIC = "designonce/DesignOnce"
# The repository whose workflow publishes full releases to PyPI.
REPO = PUBLIC
WORKFLOW = "pypi-release.yml"
PROJECT = "design-once"
SHA = r"[0-9a-f]{40}"
FINAL = r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"


def get_json(url: str, fetch=urllib.request.urlopen) -> dict:
    with fetch(url, timeout=15) as response:
        return json.load(response)


def main_commit(requested: str | None) -> str:
    """The requested commit, or the head of main. The workflow checks that main contains it."""
    if requested is not None:
        if not re.fullmatch(SHA, requested):
            raise ValueError("--commit must be a full SHA")
        return requested
    return subprocess.check_output(["gh", "api", f"repos/{REPO}/commits/main", "--jq", ".sha"], text=True).strip()


def final_version(requested: str, releases: dict) -> str:
    if not re.fullmatch(FINAL, requested):
        raise ValueError("final version must have three numeric parts")
    finals = [tuple(map(int, key.split("."))) for key in releases if re.fullmatch(FINAL, key)]
    if finals and tuple(map(int, requested.split("."))) <= max(finals):
        raise ValueError("final version must be above the highest final on PyPI")
    return requested


def start(commit: str, version: str) -> int:
    dispatch = subprocess.run(
        [
            "gh",
            "api",
            f"repos/{REPO}/actions/workflows/{WORKFLOW}/dispatches",
            "--method",
            "POST",
            "--header",
            "X-GitHub-Api-Version: 2026-03-10",
            "--input",
            "-",
        ],
        input=json.dumps(
            {
                "ref": "main",
                "inputs": {"commit": commit, "version": version},
            }
        ),
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    )
    run = json.loads(dispatch.stdout)
    run_id = run["workflow_run_id"]
    print(f"started {run['html_url']}", flush=True)
    subprocess.run(["gh", "run", "watch", str(run_id), "--repo", REPO, "--exit-status"], check=True)
    return run_id


def chatgpt_zip_url(run_id: int, version: str) -> str | None:
    name = artifact_name(version)
    try:
        response = subprocess.check_output(
            ["gh", "api", f"repos/{REPO}/actions/runs/{run_id}/artifacts?name={name}"], text=True
        )
    except subprocess.CalledProcessError:
        return None
    for artifact in json.loads(response)["artifacts"]:
        if artifact["name"] == name and not artifact["expired"]:
            return f"https://github.com/{REPO}/actions/runs/{run_id}/artifacts/{artifact['id']}"
    return None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="Final version, above every final on PyPI")
    parser.add_argument("--commit", help="Full hotel SHA on main; defaults to the head of main")
    args = parser.parse_args()
    if not HOTEL:
        parser.error("full releases run from hotel; use hotel's publish-pypi helper")
    releases = get_json(f"https://pypi.org/pypi/{PROJECT}/json").get("releases")
    if not isinstance(releases, dict):
        raise ValueError("PyPI did not return a releases map")
    version = final_version(args.version, releases)
    commit = main_commit(args.commit)
    print(f"releasing {PROJECT} {version} from hotel {commit}")
    run_id = start(commit, version)
    print(f"https://pypi.org/project/{PROJECT}/{version}/")
    if url := chatgpt_zip_url(run_id, version):
        print(f"Download the ChatGPT plugin ZIP: {url}")
    else:
        print(f"No ChatGPT ZIP link returned. Check https://github.com/{REPO}/actions/runs/{run_id}")


if __name__ == "__main__":
    main()
