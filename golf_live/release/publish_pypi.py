# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Release a build of golf-live's main branch to PyPI.

Takes a release in designonce/golf-live (`v<version>.dev<time>`, one for each merge to main), reads
the commit it was built from in its `release.json`, and checks that the PyPI version (by default the
release's base version, such as 0.1.0) is final and not on PyPI yet. Then it starts the
`pypi-release.yml` workflow, which builds that commit at the PyPI version and publishes it with
PyPI's trusted publishing, and follows it. Needs `gh` logged in with permission to run workflows.
"""

import argparse
import json
import re
import subprocess
import urllib.error
import urllib.request

try:
    from .package_chatgpt import artifact_name
    from .publish_moving import to_repository_root
except ImportError:
    from package_chatgpt import artifact_name
    from publish_moving import to_repository_root

# The repository whose workflow publishes to PyPI.
REPO = "designonce/DesignOnce"
RELEASES = "designonce/golf-live"
WORKFLOW = "pypi-release.yml"
PROJECT = "design-once"


def final(version: str) -> bool:
    return bool(re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version))


def expected_wheels(version: str) -> set[str]:
    return {
        f"design_once-{version}-cp311-abi3-manylinux_2_34_x86_64.whl",
        f"design_once-{version}-cp311-abi3-win_amd64.whl",
    }


def on_pypi(version: str, fetch=urllib.request.urlopen) -> set[str]:
    """Files already published for this version of design-once. Only a 404 means absent."""
    try:
        with fetch(f"https://pypi.org/pypi/{PROJECT}/{version}/json", timeout=10) as response:
            data = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return set()
        raise
    urls = data.get("urls") if isinstance(data, dict) else None
    if not isinstance(urls, list) or any(
        not isinstance(file, dict) or not isinstance(file.get("filename"), str) for file in urls
    ):
        raise ValueError("PyPI response has no valid file list")
    return {file["filename"] for file in urls}


def check(version: str, fetch=urllib.request.urlopen) -> None:
    if not final(version):
        raise SystemExit(f"{version} is not a final version; PyPI gets releases such as 0.1.0")
    found = on_pypi(version, fetch)
    if found:
        expected = expected_wheels(version)
        if found == expected:
            raise SystemExit(f"{PROJECT} {version} is on PyPI already: give a higher --version")
        raise SystemExit(
            f"{PROJECT} {version} has files on PyPI; missing: {', '.join(sorted(expected - found)) or 'none'}; "
            f"unexpected: {', '.join(sorted(found - expected)) or 'none'}. Release a higher --version."
        )


def release_index(tag: str, fetch=urllib.request.urlopen) -> dict:
    """The release's `release.json`: its version and the commit it was built from."""
    if tag in ("beta", "latest") or tag.startswith("branch-"):
        raise SystemExit(f"{tag} moves; name a release of one build, such as v0.1.0.dev20261127031500")
    url = f"https://github.com/{RELEASES}/releases/download/{tag}/release.json"
    try:
        with fetch(url, timeout=10) as response:
            index = json.load(response)
    except urllib.error.HTTPError as error:
        raise SystemExit(f"{tag} has no release.json in {RELEASES} ({error.code}); it is not a build of main")
    if not re.fullmatch(r"[0-9a-f]{40}", index.get("commit", "")):
        raise SystemExit(f"{tag}'s release.json names no commit")
    return index


def pypi_version(release_version: str) -> str:
    """The release's base version: 0.1.0 for 0.1.0.dev20261127031500."""
    return re.sub(r"\.dev\d+$", "", release_version)


def start(tag: str, commit: str, version: str) -> int:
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
        input=json.dumps({"ref": "main", "inputs": {"release": tag, "commit": commit, "version": version}}),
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
    parser.add_argument("--release", required=True, help="A release of one build, such as v0.1.0.dev20261127031500.")
    parser.add_argument("--version", help="The PyPI version; default: the release's base version.")
    args = parser.parse_args()
    to_repository_root()
    index = release_index(args.release)
    version = args.version or pypi_version(index["version"])
    check(version)
    print(f"releasing {PROJECT} {version} to PyPI from {args.release} (commit {index['commit'][:12]})")
    run_id = start(args.release, index["commit"], version)
    print(f"https://pypi.org/project/{PROJECT}/{version}/")
    if url := chatgpt_zip_url(run_id, version):
        print(f"Download the ChatGPT plugin ZIP: {url}")
    else:
        print(f"No ChatGPT ZIP link returned. Check https://github.com/{REPO}/actions/runs/{run_id}")


if __name__ == "__main__":
    main()
