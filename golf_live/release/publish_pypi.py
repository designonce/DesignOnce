# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Start a full release: DesignOnce's release.yml builds the head of its main at a final version.

The workflow publishes the npm packages, the three PyPI wheels and plugin/full, in that order, so
PyPI and npm name DesignOnce and the released commit as their source. It refuses any commit but the
one it runs on, which is the head of main when it starts.
"""

import argparse
import json
import re
import subprocess

try:
    from .final_release import check as check_version
    from .package_chatgpt import artifact_name
except ImportError:
    from final_release import check as check_version
    from package_chatgpt import artifact_name

REPO = "designonce/DesignOnce"
WORKFLOW = "release.yml"
PROJECT = "design-once"
SHA = r"[0-9a-f]{40}"
# Copybara's export commits name the hotel commit they came from.
ORIGIN = re.compile(r"^GitOrigin-RevId: ([0-9a-f]{40})$", re.MULTILINE)


def main_head() -> tuple[str, str]:
    """The head of DesignOnce's main as (SHA, message)."""
    output = subprocess.check_output(
        ["gh", "api", f"repos/{REPO}/commits/main", "--jq", "[.sha, .commit.message]"], text=True
    )
    sha, message = json.loads(output)
    return sha, message


def release_commit(requested: str | None, head: tuple[str, str]) -> tuple[str, str | None]:
    """The head of main and the hotel commit it was exported from.

    `requested`, when given, must be the head: its DesignOnce SHA, or the hotel SHA its export names."""
    if requested is not None and not re.fullmatch(SHA, requested):
        raise ValueError("--commit must be a full SHA")
    sha, message = head
    origin = ORIGIN.search(message)
    hotel = origin[1] if origin else None
    if requested not in (None, sha, hotel):
        raise ValueError(
            f"{requested} is not the head of {REPO} main, which is {sha}"
            + (f" (hotel {hotel})" if hotel else "")
            + ". A release builds only the head of main. A hotel commit appears there after main's CI "
            "passes and the export runs, and only if it changes files under oss/."
        )
    return sha, hotel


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
        input=json.dumps({"ref": "main", "inputs": {"channel": "full", "commit": commit, "version": version}}),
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
    parser.add_argument(
        "--commit",
        help="Refuse unless this is the head of DesignOnce main: its SHA or the hotel commit it was exported from",
    )
    args = parser.parse_args()
    version = check_version(args.version)
    commit, hotel = release_commit(args.commit, main_head())
    print(f"releasing {PROJECT} {version} from {REPO} {commit}" + (f" (hotel {hotel})" if hotel else ""))
    run_id = start(commit, version)
    print(f"https://pypi.org/project/{PROJECT}/{version}/")
    if url := chatgpt_zip_url(run_id, version):
        print(f"Download the ChatGPT plugin ZIP: {url}")
    else:
        print(f"No ChatGPT ZIP link returned. Check https://github.com/{REPO}/actions/runs/{run_id}")


if __name__ == "__main__":
    main()
