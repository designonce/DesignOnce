# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Verify a Golf activity and an optional native model on this project's private Site."""

import argparse
import getpass
import hashlib
from importlib.machinery import PathFinder
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import warnings
from urllib.parse import urlsplit


def local_page_files(model, project=None, golf_command=None):
    """Return `(fingerprint, index_sha, part_shas)` from `golf page files`."""
    if golf_command is None:
        search = sys.path if sys.flags.safe_path else sys.path[1:]
        package = PathFinder.find_spec("design_once", search)
        locations = package.submodule_search_locations if package else None
        golf_command = (
            [sys.executable, "-P", "-m", "design_once"]
            if locations and PathFinder.find_spec("design_once.__main__", locations)
            else ["golf"]
        )
    try:
        result = subprocess.run(
            [*golf_command, "page", "files", model],
            cwd=project,
            capture_output=True,
            text=True,
            check=True,
        )
    except FileNotFoundError as error:
        raise ValueError("Golf is required on PATH to check the hosted model") from error
    except subprocess.CalledProcessError as error:
        raise ValueError(f"Cannot compute page files for {model}. {error.stderr.strip()}") from error
    reply = json.loads(result.stdout)
    if (
        not isinstance(reply, dict)
        or not isinstance(reply.get("fingerprint"), str)
        or not isinstance(reply.get("index"), str)
        or not isinstance(reply.get("parts"), list)
        or any(not isinstance(part, str) for part in reply["parts"])
    ):
        raise ValueError("Golf page files did not report fingerprint, index and parts")
    return reply["fingerprint"], reply["index"], reply["parts"]


def contains_message(value, message):
    """Whether an activity in `value` has `message` as its docstring (`about`)."""
    if isinstance(value, dict):
        return value.get("about") == message or any(contains_message(child, message) for child in value.values())
    return isinstance(value, list) and any(contains_message(child, message) for child in value)


def verify(get, message, snapshot, entry, manifest, index_sha=None, part_shas=None):
    catalog = {}
    files = {}
    if snapshot:
        state = json.loads(get("/state.json"))
        if entry is not None:
            catalog = json.loads(get("/golf/project.json"))
        found = contains_message(state["activities"], message)
    else:
        found = False
        cursor = 0
        while True:
            query = f"after={cursor}" if cursor else "from=latest_snapshot"
            page = json.loads(get("/api/events?" + query))
            for event in page["events"]:
                data = event["data"]
                if "event_data_sha256" in data:
                    sha = data["event_data_sha256"]
                    if not re.fullmatch("[0-9a-f]{64}", sha):
                        raise ValueError("Invalid hosted event digest")
                    raw = get("/api/blobs/" + sha)
                    if hashlib.sha256(raw).hexdigest() != sha:
                        raise ValueError("Hosted event digest mismatch")
                    data = json.loads(raw)
                found |= contains_message(data, message)
                if event["type"] == "state_changed":
                    catalog = data.get("catalog", {})
                    files = data.get("project_files", {})
            if not page["has_more"]:
                break
            if page["cursor"] <= cursor:
                raise ValueError("Hosted feed cursor did not advance")
            cursor = page["cursor"]
    if message is not None and not found:
        raise ValueError("The hosted page has not received this activity")
    if entry is not None:
        model = catalog.get("models", {}).get(entry, {})
        if model.get("fingerprint") != manifest["fingerprint"]:
            raise ValueError(f"{entry} has no matching saved model fingerprint")
        fingerprint = manifest["fingerprint"]
        if not re.fullmatch("[0-9a-f]{64}", fingerprint):
            raise ValueError("Invalid local model fingerprint")
        if not isinstance(index_sha, str) or not re.fullmatch("[0-9a-f]{64}", index_sha):
            raise ValueError("Invalid local index digest")
        if part_shas is None or any(
            not isinstance(sha, str) or not re.fullmatch("[0-9a-f]{64}", sha) for sha in part_shas
        ):
            raise ValueError("Invalid local part digests")
        path = f"/golf/models/{fingerprint}.golf-index"
        if model.get("geometry") != path or (not snapshot and files.get(path) != index_sha):
            raise ValueError(f"{entry} has no matching registered geometry")
        if hashlib.sha256(get(path if snapshot else "/api/blobs/" + index_sha)).hexdigest() != index_sha:
            raise ValueError(f"{entry} returned different model bytes")
        for part_sha in part_shas:
            part_path = f"/files/{part_sha}" if snapshot else f"/api/blobs/{part_sha}"
            try:
                part_bytes = get(part_path)
            except KeyError as error:
                raise ValueError(f"{entry} is missing hosted part {part_sha}") from error
            if hashlib.sha256(part_bytes).hexdigest() != part_sha:
                raise ValueError(f"{entry} returned different part bytes for {part_sha}")


def site_reader(origin, token):
    if not token or any(ord(char) < 32 or ord(char) == 127 for char in token):
        raise ValueError("Invalid Site access token")
    header = f"OAI-Sites-Authorization: Bearer {token}\n".encode()

    def get(path):
        # Use the same proxy and TLS configuration as live push. The header travels only on stdin.
        response = subprocess.run(
            [
                "curl.exe" if sys.platform == "win32" else "curl",
                "--disable",
                "--silent",
                "--globoff",
                "--proto",
                "=https",
                "--max-time",
                "30",
                "--header",
                "@-",
                "--write-out",
                "\n%{http_code}",
                "--url",
                f"https://{origin.netloc}{path}",
            ],
            input=header,
            capture_output=True,
            check=False,
        )
        if response.returncode:
            raise ValueError(f"Hosted read failed for {path}: curl exit {response.returncode}")
        body, _, status = response.stdout.rpartition(b"\n")
        if status != b"200":
            raise ValueError(f"Hosted read failed for {path}: HTTP {status.decode('ascii')}")
        return body

    return get


def model_folder(root, name):
    config = tomllib.loads((root / "pyproject.toml").read_text())["tool"]["golf"]
    target = config["models"].get(name)
    if target is None:
        raise ValueError(f"Unknown project model: {name}")
    if config.get("schema", 1) == 2:
        return root / target.get("output", f"build/{name}")
    return root / target


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("message", nargs="?", help="Exact docstring of the setup activity's script")
    parser.add_argument("--snapshot", action="store_true")
    parser.add_argument("--model", help="Model name from [tool.golf.models] in pyproject.toml")
    args = parser.parse_args()
    if args.message is None and args.model is None:
        parser.error("Give the activity text or --model NAME")
    site = json.loads(Path("golf-site.json").read_text())
    origin = urlsplit(site.get("url") or "")
    if (
        origin.scheme != "https"
        or not origin.hostname
        or origin.username
        or origin.password
        or origin.path not in ("", "/")
        or origin.query
        or origin.fragment
    ):
        raise ValueError("Record the private Site HTTPS origin before checking it")
    if not sys.stdin.isatty():
        raise ValueError("Use a terminal for the hidden Site token prompt")
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        token = getpass.getpass("Private Site access token: ")
    model = None
    index_sha = None
    part_shas = None
    if args.model is not None:
        folder = model_folder(Path.cwd(), args.model)
        model = json.loads((folder / "manifest.json").read_text())
        fingerprint, index_sha, part_shas = local_page_files(args.model)
        if fingerprint != model["fingerprint"]:
            raise ValueError("The local model changed during verification")
    verify(site_reader(origin, token), args.message, args.snapshot, args.model, model, index_sha, part_shas)
    report = {"verified_model": args.model}
    if args.message is not None:
        report["activity"] = "snapshot_only" if args.snapshot else "verified"
    print(json.dumps(report))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, getpass.GetPassWarning) as error:
        sys.exit(str(error))
