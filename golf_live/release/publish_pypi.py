# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Promote a specific DesignOnce PyPI beta to a hotel-built full release.

PyPI's PEP 740 publish statement has a file digest but no source commit. The
Fulcio certificate has source claims, but the integrity API does not expose
those claims as JSON. Require --commit instead of guessing from a movable
plugin branch. The hotel workflow checks the commit against both main branches.
"""

import argparse
import base64
import json
import re
import subprocess
import urllib.parse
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


def expected_wheels(version: str) -> set[str]:
    return {
        f"design_once-{version}-cp311-abi3-manylinux_2_34_x86_64.whl",
        f"design_once-{version}-cp311-abi3-win_amd64.whl",
    }


def get_json(url: str, fetch=urllib.request.urlopen) -> dict:
    with fetch(url, timeout=15) as response:
        return json.load(response)


def beta_files(beta: str, fetch=urllib.request.urlopen) -> dict[str, str]:
    if not re.fullmatch(FINAL + r"\.dev[0-9]{14}", beta):
        raise ValueError("--beta must be a full PyPI dev version, such as 0.3.2.dev20261209000000")
    data = get_json(f"https://pypi.org/pypi/{PROJECT}/{beta}/json", fetch)
    urls = data.get("urls")
    if not isinstance(urls, list) or len(urls) != 2:
        raise ValueError("beta must have exactly two PyPI wheel files")
    files = {}
    for item in urls:
        if not isinstance(item, dict) or not isinstance(item.get("filename"), str):
            raise ValueError("invalid PyPI beta file metadata")
        digest = item.get("digests", {}).get("sha256")
        if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise ValueError("PyPI beta wheel has no SHA-256 digest")
        files[item["filename"]] = digest
    if set(files) != expected_wheels(beta):
        raise ValueError("PyPI beta does not contain exactly the two expected wheels")
    return files


def check_attestation(provenance: dict, filename: str, digest: str) -> None:
    """Check PyPI's PEP 740 publisher and in-toto statement for one file.

    The PyPI integrity endpoint serves provenance over HTTPS. The statement
    subject must name the SHA-256 in PyPI file JSON.
    It has no commit: the operator supplies --commit, checked on hotel/main.
    """
    bundles = provenance.get("attestation_bundles")
    if not isinstance(bundles, list) or not bundles:
        raise ValueError(f"{filename}: missing PyPI attestations")
    for bundle in bundles:
        publisher = bundle.get("publisher", {})
        if publisher != {
            "kind": "GitHub",
            "repository": PUBLIC,
            "workflow": "beta.yml",
            "environment": "pypi",
        }:
            continue
        for attestation in bundle.get("attestations", []):
            try:
                envelope = attestation["envelope"]
                statement = json.loads(base64.b64decode(envelope["statement"], validate=True))
            except (KeyError, ValueError, TypeError, json.JSONDecodeError) as error:
                raise ValueError(f"{filename}: invalid attestation statement") from error
            if (
                statement.get("_type") == "https://in-toto.io/Statement/v1"
                and statement.get("predicateType") == "https://docs.pypi.org/attestations/publish/v1"
                and statement.get("subject") == [{"name": filename, "digest": {"sha256": digest}}]
            ):
                return
    raise ValueError(f"{filename}: no matching DesignOnce beta.yml PyPI attestation and digest")


def validate_beta(beta: str, fetch=urllib.request.urlopen) -> None:
    for filename, digest in beta_files(beta, fetch).items():
        url = f"https://pypi.org/integrity/{PROJECT}/{beta}/{urllib.parse.quote(filename)}/provenance"
        check_attestation(get_json(url, fetch), filename, digest)


def origin_trailer(message: str) -> str:
    values = [
        line.removeprefix("GitOrigin-RevId: ") for line in message.splitlines() if line.startswith("GitOrigin-RevId:")
    ]
    if len(values) != 1 or not re.fullmatch(SHA, values[0]):
        raise ValueError("public commit must have exactly one full GitOrigin-RevId trailer")
    return values[0]


def public_origin(commit: str) -> str:
    if not re.fullmatch(SHA, commit):
        raise ValueError("--commit must be a full DesignOnce SHA")
    data = json.loads(subprocess.check_output(["gh", "api", f"repos/{PUBLIC}/commits/{commit}"], text=True))
    if data.get("sha") != commit:
        raise ValueError("GitHub returned a different DesignOnce commit")
    return origin_trailer(data["commit"]["message"])


def final_version(beta: str, requested: str | None, releases: dict) -> str:
    base = beta.split(".dev", 1)[0]
    if not re.fullmatch(FINAL + r"\.dev[0-9]{14}", beta):
        raise ValueError("invalid beta version")
    version = requested or base
    if not re.fullmatch(FINAL, version):
        raise ValueError("final version must have three numeric parts")
    finals = [tuple(map(int, key.split("."))) for key in releases if re.fullmatch(FINAL, key)]
    if finals and tuple(map(int, version.split("."))) <= max(finals):
        raise ValueError("final version must be above the highest final on PyPI")
    return version


def start(beta: str, commit: str, hotel_commit: str, version: str) -> int:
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
                "inputs": {"beta": beta, "public_commit": commit, "commit": hotel_commit, "version": version},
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
    parser.add_argument("--beta", required=True, help="An exact PyPI dev version")
    parser.add_argument(
        "--commit", help="The full DesignOnce SHA that built this beta (required until certificate claims are decoded)"
    )
    parser.add_argument("--version", help="Final version; defaults to the beta's base version")
    args = parser.parse_args()
    if not HOTEL:
        parser.error("full releases run from hotel; use hotel's publish-pypi helper")
    validate_beta(args.beta)
    if not args.commit:
        parser.error("PyPI's attestation statement has no source commit; supply --commit <DesignOnce SHA>")
    origin = public_origin(args.commit)
    releases = get_json(f"https://pypi.org/pypi/{PROJECT}/json").get("releases")
    if not isinstance(releases, dict):
        raise ValueError("PyPI did not return a releases map")
    version = final_version(args.beta, args.version, releases)
    print(f"releasing {PROJECT} {version} from beta {args.beta} (DesignOnce {args.commit}, hotel {origin})")
    run_id = start(args.beta, args.commit, origin, version)
    print(f"https://pypi.org/project/{PROJECT}/{version}/")
    if url := chatgpt_zip_url(run_id, version):
        print(f"Download the ChatGPT plugin ZIP: {url}")
    else:
        print(f"No ChatGPT ZIP link returned. Check https://github.com/{REPO}/actions/runs/{run_id}")


if __name__ == "__main__":
    main()
