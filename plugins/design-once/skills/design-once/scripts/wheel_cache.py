# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Download the exact Golf wheel into the cache used by the plugin and golf init."""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit, urlunsplit

PYPI = "https://pypi.org/simple"


def cache_dir():
    if override := os.environ.get("GOLF_WHEEL_CACHE"):
        return Path(override)
    base = os.environ.get("LOCALAPPDATA" if os.name == "nt" else "XDG_CACHE_HOME")
    return (Path(base) if base else Path.home() / ".cache") / "golf" / "wheels-v1"


def wheel_name(version):
    if not re.fullmatch(r"[a-zA-Z0-9.+!]+", version):
        raise ValueError(f"Invalid wheel version {version!r}")
    if sys.implementation.name != "cpython" or sys.version_info < (3, 11):
        raise ValueError("Golf requires CPython 3.11 or newer")
    host = sys.platform, platform.machine().lower()
    if host in {("win32", "amd64"), ("win32", "x86_64")}:
        tag = "win_amd64"
    elif host == ("darwin", "arm64"):
        tag = "macosx_11_0_arm64"
    elif host == ("linux", "x86_64"):
        libc = os.confstr("CS_GNU_LIBC_VERSION") or ""
        parsed = re.fullmatch(r"glibc (\d+)\.(\d+)", libc)
        if not parsed or tuple(map(int, parsed.groups())) < (2, 34):
            raise ValueError("Golf requires Linux glibc 2.34 or newer")
        tag = "manylinux_2_34_x86_64"
    else:
        raise ValueError(f"No Golf wheel for {host}")
    return f"design_once-{version}-cp311-abi3-{tag}.whl"


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []

    def handle_starttag(self, tag, attrs):
        if tag == "a" and (link := dict(attrs).get("href")):
            self.links.append(link)


def _sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def _digest(text):
    if not re.fullmatch("[0-9a-f]{64}", text):
        raise ValueError("The wheel source did not provide a SHA-256 digest")
    return text


def _record_path(index, filename):
    key = hashlib.sha256(index.rstrip("/").encode()).hexdigest()
    return cache_dir() / "sources" / key / (filename + ".json")


def retain(stream, index, filename, expected):
    digest = _digest(expected)
    if Path(filename).name != filename or not filename.endswith(".whl"):
        raise ValueError(f"Invalid wheel filename {filename!r}")
    directory = cache_dir() / "sha256" / digest
    directory.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as temp:
        staged = Path(temp.name)
    try:
        with staged.open("wb") as out:
            shutil.copyfileobj(stream, out)
        if _sha256(staged) != digest:
            raise ValueError(f"SHA-256 mismatch for {filename}")
        wheel = directory / filename
        os.replace(staged, wheel)
        record = _record_path(index, filename)
        record.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=record.parent, delete=False) as temp:
            temp.write(json.dumps({"source": index, "sha256": digest}).encode())
            metadata = Path(temp.name)
        os.replace(metadata, record)
        return wheel
    finally:
        staged.unlink(missing_ok=True)


def _cached(index, filename, allowed_hashes):
    record = _record_path(index, filename)
    if not record.is_file():
        return None
    digest = _digest(json.loads(record.read_bytes())["sha256"])
    wheel = cache_dir() / "sha256" / digest / filename
    if not wheel.is_file():
        return None
    if (allowed_hashes and digest not in allowed_hashes) or _sha256(wheel) != digest:
        raise ValueError(
            f"Cached {filename} does not match its expected digest. Check the project lockfile, remove {record} and retry online."
        )
    return wheel


def split_names(version):
    tag = wheel_name(version).split("-")[-1].removesuffix(".whl")
    package = {
        "macosx_11_0_arm64": "design_once_darwin_arm64",
        "manylinux_2_34_x86_64": "design_once_linux_x86_64_gnu",
        "win_amd64": "design_once_win32_x64_msvc",
    }[tag]
    return f"design_once-{version}-py3-none-any.whl", f"{package}-{version}-py3-none-{tag}.whl"


def _release_wheels(version, channel, index, allowed_hashes):
    if not re.fullmatch(r"branch-[A-Za-z0-9._-]+", channel):
        raise ValueError("GitHub wheel backup is available only for branch channels")
    tag = channel
    api = f"https://api.github.com/repos/designonce/golf-live/releases/tags/{tag}"
    with urllib.request.urlopen(api, timeout=30) as response:
        release = json.load(response)
    if release.get("tag_name") != tag:
        raise ValueError(f"GitHub returned a different release than {tag}")
    assets = {asset["name"]: asset for asset in release["assets"]}
    wheels = []
    for name in split_names(version):
        if name not in assets:
            raise ValueError(f"Release {tag} does not contain the exact wheel {name}")
        asset = assets[name]
        digest = _digest((asset.get("digest") or "").removeprefix("sha256:"))
        if allowed_hashes and digest not in allowed_hashes:
            raise ValueError(f"Published digest for {name} differs from the project lockfile")
        url = f"https://github.com/designonce/golf-live/releases/download/{tag}/{name}"
        if asset.get("browser_download_url") != url:
            raise ValueError(f"Unexpected download location for {name}")
        with urllib.request.urlopen(url, timeout=60) as response:
            wheels.append(retain(response, index, name, digest))
    return wheels


def obtain_wheels(version, index=PYPI, *, allowed_hashes=(), offline=False):
    filename = wheel_name(version)
    index = index.rstrip("/")
    if wheel := _cached(index, filename, allowed_hashes):
        return [wheel]
    channel = re.fullmatch(r"https://designonce\.github\.io/golf-live/(branch-[A-Za-z0-9._-]+)/simple", index)
    if channel:
        split = [_cached(index, name, allowed_hashes) for name in split_names(version)]
        if all(split):
            return split
    if offline:
        raise FileNotFoundError(
            f"Offline and {filename} is missing from the Golf cache. Retry golf init with access to {index}."
        )
    page = index + "/design-once/"
    request = urllib.request.Request(page, headers={"Accept": "text/html"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            html = response.read().decode("utf-8")
    except (urllib.error.URLError, TimeoutError) as error:
        if not channel or isinstance(error, urllib.error.HTTPError) and error.code != 403:
            raise OSError(
                f"Cannot fetch the pinned Golf wheel from {page}. Restore access and rerun golf init: {error}"
            ) from error
        print(f"The Golf index at {index} was unreachable. Using the exact GitHub release backup.", file=sys.stderr)
        return _release_wheels(version, channel[1], index, allowed_hashes)
    links = Links()
    links.feed(html)
    for href in links.links:
        url = urlsplit(urljoin(page, href))
        if unquote(url.path.rsplit("/", 1)[-1]) != filename:
            continue
        digest = _digest(url.fragment.removeprefix("sha256="))
        if allowed_hashes and digest not in allowed_hashes:
            raise ValueError(f"Published digest for {filename} differs from the project lockfile")
        with urllib.request.urlopen(urlunsplit(url._replace(fragment="")), timeout=60) as response:
            return [retain(response, index, filename, digest)]
    raise FileNotFoundError(f"{filename} is unavailable at {page}. Select an available Golf version explicitly.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("--index", default=PYPI)
    parser.add_argument("--install", action="store_true")
    args = parser.parse_args()
    wheels = obtain_wheels(args.version, args.index, offline=os.environ.get("UV_OFFLINE", "").lower() in {"1", "true"})
    if args.install:
        with tempfile.TemporaryDirectory() as directory:
            command = ["uv", "tool", "install", "--offline", "--force", "--python", sys.executable]
            if len(wheels) == 2:
                platform_wheel = wheels[1]
                package = platform_wheel.name.split("-")[0]
                override = Path(directory) / "override.txt"
                override.write_text(f"{package} @ {platform_wheel.resolve().as_uri()}\n")
                command.extend(["--overrides", str(override)])
            subprocess.run([*command, str(wheels[0])], check=True)
    for wheel in wheels:
        print(wheel)


if __name__ == "__main__":
    main()
