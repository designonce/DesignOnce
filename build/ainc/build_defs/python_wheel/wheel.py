# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Writes the wheels for binary_wheels and library_wheels (defs.bzl).

`platform` writes a wheel that holds one executable, plus any data files. `launcher` writes the
py3-none-any wheel that depends on every platform wheel with an environment marker, through a direct
URL or, for a package index, by name and exact version, and puts a console script on PATH. Its package holds `_platform.find()`, which locates the
installed platform package or returns None, and either the given sources or a `main` that runs the executable.
`single` writes a platform wheel with its own launcher, executable and data, without dependencies.
`library` writes a wheel that holds a package's files at their import paths, such as an extension
module.
"""

import argparse
import base64
from datetime import datetime, timezone
import hashlib
import filecmp
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile

from simple_index import WHEEL, WheelLink, install_command, update_pages, wait_for_pages

# The earliest time a zip entry can hold.
_EPOCH = (1980, 1, 1, 0, 0, 0)

_PLATFORM = '''\
"""Finds the platform package that the installer selected for {name}."""

import importlib.util
import os
import platform
import sys

_BINARIES = {binaries}


def find():
    """(platform package directory, path of the executable in it), or None if none is installed."""
    for module, filename in _BINARIES:
        spec = importlib.util.find_spec(module)
        if spec is not None:
            package = spec.submodule_search_locations[0]
            return package, os.path.join(package, "bin", filename)
    return None


def not_installed_message():
    supported = ", ".join(module for module, _ in _BINARIES)
    return "{name}: no binary is installed for {{}} {{}}. Supported packages: {{}}".format(
        sys.platform, platform.machine(), supported
    )
'''

_DEFAULT_INIT = '''\
"""Runs the {name} executable from the platform package that the installer selected."""

import os
import sys

from ._platform import find, not_installed_message


def main():
    found = find()
    if found is None:
        sys.exit(not_installed_message())
    _, path = found
    argv = [path, *sys.argv[1:]]
    if sys.platform != "win32":
        os.execv(path, argv)

    # Windows has no exec. Leave Ctrl-C to the child, which receives it from the console.
    import signal
    import subprocess

    signal.signal(signal.SIGINT, signal.SIG_IGN)
    sys.exit(subprocess.call(argv))
'''


def _read(path):
    with open(path, "rb") as f:
        return f.read()


def _tree(root, prefix):
    """Every file under `root`, keyed by `prefix/<path relative to root>`."""
    files = {}
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames.sort()
        for filename in filenames:
            path = os.path.join(dirpath, filename)
            rel = os.path.relpath(path, root).replace(os.sep, "/")
            files[f"{prefix}/{rel}"] = (_read(path), os.access(path, os.X_OK))
    return files


def _record_hash(data: bytes) -> str:
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=")
    return "sha256=" + digest.decode("ascii")


def _write_zip(out, entries):
    """Writes `entries`, a list of (path, bytes, mode), as a zip.

    Every header field is set here rather than taken from the host or the clock.
    """
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for path, data, mode in entries:
            info = zipfile.ZipInfo(path, date_time=_EPOCH)
            info.compress_type = zipfile.ZIP_DEFLATED
            # ZipInfo defaults this to 0 on Windows and 3 elsewhere.
            info.create_system = 3
            info.external_attr = mode << 16
            zf.writestr(info, data)


def _write_wheel(out, dist_info, files, wheel_lines, metadata_lines, extra_dist_info=None, description=None):
    """`files` maps archive path to (bytes, executable). `description` is the METADATA body."""
    files = dict(files)
    metadata = "\n".join(metadata_lines) + "\n"
    if description is not None:
        metadata += "\n" + description
    meta = {
        "METADATA": metadata,
        "WHEEL": "\n".join(wheel_lines) + "\n",
    }
    meta.update(extra_dist_info or {})
    for filename, text in meta.items():
        files[f"{dist_info}/{filename}"] = (text.encode("utf-8"), False)

    record_path = f"{dist_info}/RECORD"
    record = [f"{path},{_record_hash(data)},{len(data)}" for path, (data, _) in sorted(files.items())]
    record.append(f"{record_path},,")
    files[record_path] = (("\n".join(record) + "\n").encode("utf-8"), False)

    # dist-info goes last, as the wheel spec recommends.
    order = sorted(files, key=lambda path: (path.startswith(dist_info + "/"), path))
    _write_zip(
        out,
        [(path, files[path][0], 0o100755 if files[path][1] else 0o100644) for path in order],
    )


def _common_metadata(args):
    licensed = args.license_expression or args.license_file
    lines = [
        # 2.4 adds License-Expression and License-File (PEP 639).
        f"Metadata-Version: {'2.4' if licensed else '2.1'}",
        f"Name: {args.name}",
        f"Version: {args.version}",
        f"Requires-Python: {args.requires_python}",
    ]
    if args.summary:
        lines.append(f"Summary: {args.summary}")
    if args.license_expression:
        lines.append(f"License-Expression: {args.license_expression}")
    lines += [f"License-File: {name}" for name, _ in _license_files(args)]
    return lines


def _license_files(args):
    """(name, path) of each licence file, which the wheel holds in `<dist-info>/licenses/`."""
    files = [entry.split("=", 1) for entry in args.license_file]
    names = [name for name, _ in files]
    if len(set(names)) != len(names):
        raise SystemExit(f"two licence files have the same name: {names}")
    return files


def _license_entries(args):
    return {f"{args.dist_info}/licenses/{name}": (_read(path), False) for name, path in _license_files(args)}


def _wheel_lines(tag, purelib, generator="ainc binary_wheels"):
    """`tag` is the whole compatibility tag, such as `py3-none-any`."""
    return [
        "Wheel-Version: 1.0",
        f"Generator: {generator}",
        f"Root-Is-Purelib: {'true' if purelib else 'false'}",
        f"Tag: {tag}",
    ]


def _platform_files(args):
    files = _tree(args.data, args.module) if args.data else {}
    if args.python_path:
        directory = f"{args.module}/{args.python_path}"
        if not any(path.startswith(directory + "/") for path in files):
            raise SystemExit(f"no packaged modules under {directory}")
        files[f"{args.module}.pth"] = ((directory + "\n").encode(), False)
    return files


def _platform(args):
    files = _platform_files(args)
    files[f"{args.module}/__init__.py"] = (b"", False)
    files[f"{args.module}/bin/{args.filename}"] = (_read(args.binary), True)
    files.update(_license_entries(args))
    _write_wheel(
        args.out,
        args.dist_info,
        files,
        _wheel_lines(f"py3-none-{args.tag}", purelib=False),
        _common_metadata(args),
    )


_DEFAULT_SINGLE_INIT = '''\
"""Runs the {name} executable from this package."""

import os
import sys


def main():
    path = os.path.join(os.path.dirname(__file__), "bin", {filename!r})
    argv = [path, *sys.argv[1:]]
    if sys.platform != "win32":
        os.execv(path, argv)

    import signal
    import subprocess

    signal.signal(signal.SIGINT, signal.SIG_IGN)
    sys.exit(subprocess.call(argv))
'''


def _single(args: argparse.Namespace) -> None:
    files = _platform_files(args)
    files[f"{args.module}/bin/{args.filename}"] = (_read(args.binary), True)
    for src in args.src:
        dest, path = src.split("=", 1)
        files[f"{args.module}/{dest}"] = (_read(path), False)
    generated = {"__main__.py": "from . import main\n\nmain()\n"}
    if not args.src:
        generated["__init__.py"] = _DEFAULT_SINGLE_INIT.format(name=args.name, filename=args.filename)
    for dest, text in generated.items():
        path = f"{args.module}/{dest}"
        if path in files:
            raise SystemExit(f"{dest} is generated and cannot be one of the sources")
        files[path] = (text.encode("utf-8"), False)
    files.update(_license_entries(args))
    _write_wheel(
        args.out,
        args.dist_info,
        files,
        _wheel_lines(args.tag, purelib=False),
        _common_metadata(args),
        {"entry_points.txt": _entry_points(args)},
    )


def _requirement(dep, version):
    """A platform wheel as a launcher requires it: by direct URL, or by name and exact version."""
    if dep.get("url"):
        return f"Requires-Dist: {dep['name']} @ {dep['url']} ; {dep['marker']}"
    return f"Requires-Dist: {dep['name']}=={version} ; {dep['marker']}"


def _entry_points(args):
    return f"[console_scripts]\n{args.command} = {args.module}:main\n" + args.extra_entry_points


def _launcher(args):
    deps = [json.loads(d) for d in args.dep]
    binaries = [(d["module"], d["filename"]) for d in deps]
    files = {}
    for src in args.src:
        dest, path = src.split("=", 1)
        files[f"{args.module}/{dest}"] = (_read(path), False)
    generated = {
        "_platform.py": _PLATFORM.format(name=args.name, binaries=repr(binaries)),
        "__main__.py": "from . import main\n\nmain()\n",
    }
    if not args.src:
        generated["__init__.py"] = _DEFAULT_INIT.format(name=args.name)
    for dest, text in generated.items():
        path = f"{args.module}/{dest}"
        if path in files:
            raise SystemExit(f"{dest} is generated and cannot be one of the sources")
        files[path] = (text.encode("utf-8"), False)
    metadata = _common_metadata(args) + [_requirement(d, args.version) for d in deps]
    files.update(_license_entries(args))
    _write_wheel(
        args.out,
        args.dist_info,
        files,
        _wheel_lines("py3-none-any", purelib=True),
        metadata,
        {"entry_points.txt": _entry_points(args)},
    )


_README_TYPES = {".md": "text/markdown", ".rst": "text/x-rst"}


def _library(args):
    metadata = _common_metadata(args)
    description = None
    if args.readme:
        content_type = _README_TYPES.get(os.path.splitext(args.readme)[1].lower(), "text/plain")
        metadata.append(f"Description-Content-Type: {content_type}")
        description = _read(args.readme).decode("utf-8")
    files = {}
    for entry in args.package:
        dest, path = entry.split("=", 1)
        if os.path.isdir(path):
            files.update(_tree(path, dest))
        else:
            files[f"{dest}/{os.path.basename(path)}"] = (_read(path), False)
    files.update(_license_entries(args))
    _write_wheel(
        args.out,
        args.dist_info,
        files,
        _wheel_lines(args.tag, purelib=False, generator="ainc library_wheels"),
        metadata,
        description=description,
    )


def _serve(args):
    import functools
    import http.server

    url = f"http://127.0.0.1:{args.port}/{args.launcher}"
    print(f"Serving {args.directory}\n")
    print(f"  uv tool install {url}")
    print(f"  pip install {url}\n", flush=True)
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=args.directory)
    with http.server.ThreadingHTTPServer(("127.0.0.1", args.port), handler) as server:
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


def _gh(*args):
    try:
        return subprocess.run(["gh", *args], check=True, capture_output=True, text=True).stdout
    except FileNotFoundError:
        sys.exit("gh is not on PATH")
    except subprocess.CalledProcessError as error:
        sys.exit(f"gh {' '.join(args)} failed:\n{error.stderr}")


def _publish(args):
    if (
        getattr(args, "tag", None) == "beta"
        or getattr(args, "pointer_tag", None) == "beta"
        or getattr(args, "index_channel", None) == "beta"
        or getattr(args, "moving_tag", None) == "beta"
    ):
        sys.exit("beta wheels are published to PyPI by release.yml, not to GitHub Releases")
    settings = [getattr(args, key, None) for key in ("pages_branch", "index_base_url", "index_channel")]
    if any(settings):
        if not all(settings) or not getattr(args, "commit", None):
            sys.exit("Pages publication needs pages branch, index base URL, channel and commit")
        if args.index_channel != (getattr(args, "moving_tag", None) or getattr(args, "pointer_tag", None)):
            sys.exit("index channel must match the moving release or pointer")
        install_command(args.index_base_url, args.index_channel, args.version)
    names = sorted(name for name in os.listdir(args.directory) if name.endswith(".whl"))
    expected = args.expected_wheel
    if not expected or len(set(expected)) != len(expected) or set(names) != set(expected):
        sys.exit("wheel set does not match the complete expected release")
    if args.launcher not in names or not args.launcher.endswith("-py3-none-any.whl"):
        sys.exit("the launcher wheel is missing or invalid")
    if any(len(name.split("-")) != 5 or name.split("-")[1] != args.version for name in names):
        sys.exit("wheel filenames do not match the release version")
    if getattr(args, "moving_tag", None):
        if args.latest_tag or args.tag != args.moving_tag or not args.commit:
            sys.exit("moving publish needs the matching tag and commit, without latest")
        _publish_moving(args, names)
        return
    if args.latest_tag:
        _version_key(args.version)
    paths = [os.path.join(args.directory, name) for name in names]
    base = f"https://github.com/{args.repo}/releases/download/{args.tag}/"

    view = subprocess.run(
        ["gh", "release", "view", args.tag, "--repo", args.repo, "--json", "assets"],
        capture_output=True,
        text=True,
    )
    if view.returncode == 0:
        if not args.force:
            sys.exit(
                f"release {args.tag} already exists in {args.repo}; bump the version, "
                "or pass --force to finish a publish that failed partway"
            )
        published = {asset["name"] for asset in json.loads(view.stdout)["assets"]}
        with tempfile.TemporaryDirectory() as tmp:
            for name, path in zip(names, paths):
                if name not in published:
                    _gh("release", "upload", args.tag, path, "--repo", args.repo)
                    print(f"uploaded {name}")
                    continue
                # Installs may already have fetched this file, so it may not change.
                _gh("release", "download", args.tag, "--repo", args.repo, "--pattern", name, "--dir", tmp)
                if not filecmp.cmp(path, os.path.join(tmp, name), shallow=False):
                    sys.exit(f"{name} in {args.tag} differs from this build; bump the version")
                print(f"{name} is already published with the same bytes")
    elif "release not found" in view.stderr:
        url = base + args.launcher
        notes = [*args.note, "", "```", f"uv tool install {url}", f"pip install {url}", "```"]
        prerelease = ["--prerelease"] if re.search(r"(a|b|rc|\.dev)\d+$", args.version) else []
        _gh(
            "release",
            "create",
            args.tag,
            *paths,
            "--repo",
            args.repo,
            "--title",
            args.title,
            "--notes",
            "\n".join(notes).lstrip("\n"),
            *prerelease,
        )
        print(f"created {args.tag} in {args.repo}")
    else:
        sys.exit(f"gh release view {args.tag} failed:\n{view.stderr}")

    # Every URL the launcher names must now answer. A new asset can take a moment to be served.
    for name in names:
        _answers(base + name)
    print(f"all {len(names)} wheels answer under {base}")

    if getattr(args, "commit", None):
        index = _build_index(args, base, names)
        _upload_text(args.repo, args.tag, {RELEASE_INDEX: json.dumps(index, indent=2) + "\n"})
        _answers(base + RELEASE_INDEX)
        if getattr(args, "pages_branch", None):
            update_pages(args.repo, args.pages_branch, args.index_channel)
            _wait_index(args, base, names)
        if getattr(args, "pointer_tag", None):
            index.update(_install_fields(args, index["launcher"]))
            _update_pointer(args, index)
    if args.latest_tag:
        _update_latest(args, base, names)


RELEASE_INDEX = "release.json"
ATTEMPTS = 4


def _retrying(action, what, wait=time.sleep):
    """Run `action`, trying again after 2, 4 and 8 seconds before giving up."""
    for attempt in range(ATTEMPTS):
        try:
            return action()
        except (SystemExit, OSError) as error:
            if attempt == ATTEMPTS - 1:
                sys.exit(f"{what} failed {ATTEMPTS} times: {error}")
            wait(2 ** (attempt + 1))


def _answers(url):
    def head():
        with urllib.request.urlopen(urllib.request.Request(url, method="HEAD")) as response:
            if response.status != 200:
                raise OSError(f"{url} answered {response.status}")

    _retrying(head, f"HEAD {url}")


def _wait_index(args, base, names):
    links = []
    for name in names:
        match = WHEEL.fullmatch(name)
        if match and match.group(1) == args.version:
            sha = hashlib.sha256()
            with open(os.path.join(args.directory, name), "rb") as source:
                while block := source.read(1024 * 1024):
                    sha.update(block)
            links.append(WheelLink(name, base + name, sha.hexdigest(), ">=3.11"))
    wait_for_pages(args.index_base_url, args.index_channel, links)


def _install_fields(args, launcher):
    if not getattr(args, "index_channel", None):
        return {}
    return {
        "install": install_command(args.index_base_url, args.index_channel, args.version),
        "install_fallback": f"uv tool install --force '{launcher}'",
    }


def _build_index(args, base, names):
    """What a release holds: its version, each platform's build id, and where it came from."""
    branch, pr = getattr(args, "branch", None), getattr(args, "pr", None)
    return {
        "tag": args.tag,
        "version": args.version,
        "builds": _wheel_builds(args.directory, names),
        "commit": args.commit,
        **({"branch": branch} if branch else {}),
        **({"pr": pr} if pr else {}),
        **({"committed": args.committed} if getattr(args, "committed", None) else {}),
        "published": datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z"),
        "launcher": base + args.launcher,
        "wheels": names,
    }


def _upload_text(repo, tag, files):
    """Upload small text files to a release, in the order given, replacing files of those names.

    `--clobber` deletes the old file before it uploads the new one, so a failed upload is tried
    again: until it succeeds, the file is missing.
    """
    with tempfile.TemporaryDirectory() as tmp:
        for name, content in files.items():
            path = os.path.join(tmp, name)
            with open(path, "w") as out:
                out.write(content)
            _retrying(lambda: _gh("release", "upload", tag, path, "--repo", repo, "--clobber"), f"uploading {name}")


def _update_pointer(args, index):
    """Point a moving release, such as beta, at an immutable release's wheels.

    The pointer holds only `<tag>.txt` and `<tag>.json`; its index names the release it points at.
    Wheels it held itself, from before it only pointed, are deleted once no index names them.
    """
    tag = args.pointer_tag
    if not re.fullmatch(r"beta", tag):
        sys.exit(f"invalid pointer tag: {tag}")
    old, before = _moving_state(args.repo, tag)
    if old is None:
        _gh(
            "release",
            "create",
            tag,
            "--repo",
            args.repo,
            "--title",
            tag,
            "--prerelease",
            "--notes",
            f"Points at the newest build of main: {index['tag']}.",
        )
        old, before = set(), None
    pointer = {**index, "tag": tag, "release": index["tag"]}
    # Builds can finish out of order, including two publishes of the same commit.
    if before and before.get("committed") and index.get("committed"):
        if before["committed"] > index["committed"] or (
            before["committed"] == index["committed"]
            and _dev_version_key(before["version"]) > _dev_version_key(index["version"])
        ):
            print(f"{tag} names {before.get('release')}, a newer build; left in place")
            return
    if _moving_state(args.repo, tag)[1] != before:
        sys.exit(f"another publish changed {tag} meanwhile; publish again")
    # Check again between the two uploads. GitHub release assets have no compare-and-swap:
    # simultaneous publishers can still interleave, but a changed JSON index stops this one.
    _upload_text(args.repo, tag, {tag + ".txt": index.get("install", index["launcher"]) + "\n"})
    if _moving_state(args.repo, tag)[1] != before:
        sys.exit(f"another publish changed {tag} meanwhile; publish again")
    _upload_text(args.repo, tag, {tag + ".json": json.dumps(pointer, indent=2) + "\n"})
    held = set((before or {}).get("wheels", [])) if before and "release" not in before else set()
    for name in sorted(old - held - {tag + ".txt", tag + ".json"}):
        _delete_asset(args.repo, tag, name)
    _gh(
        "release",
        "edit",
        tag,
        "--repo",
        args.repo,
        "--notes",
        f"Points at the newest build of main: {index['tag']} (commit {index['commit']}).",
    )
    print(f"{tag} now names {index['tag']}")


def _dev_version_key(version):
    """Compare the numeric publication time of two beta versions of one commit."""
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.dev(0|[1-9][0-9]*)", version)
    if not match:
        sys.exit(f"unsupported beta version: {version!r}")
    return tuple(int(part) for part in match.groups())


def _publish_moving(args, names):
    """Replace one moving prerelease's index with a new build.

    The wheel names carry the publish time, so a publish never replaces a wheel. The text index,
    then the JSON index, are written after every wheel; the wheels the previous index named are
    kept until the next publish, for an install that read that index just before.
    """
    tag = args.moving_tag
    if tag == "latest" or tag.startswith("v") or not re.fullmatch(r"branch-[A-Za-z0-9._-]+", tag):
        sys.exit(f"invalid moving tag: {tag}")
    if not re.fullmatch(r"[0-9a-fA-F]{40}", args.commit):
        sys.exit("commit must be a full SHA")
    _wheel_builds(args.directory, names)
    branch = getattr(args, "branch", None)
    notes = "\n".join([f"Commit: {args.commit}", *([f"Branch: {branch}"] if branch else []), *args.note])
    old, before = _moving_state(args.repo, tag)
    if old is None:
        # The tag stays on the release repository's own commit: the built commit is in another
        # repository, so the index and the notes name it instead.
        _gh("release", "create", tag, "--repo", args.repo, "--title", tag, "--notes", notes, "--prerelease")
        old, before = set(), None
    if old & set(names):
        sys.exit(f"{tag} already has a wheel of version {args.version}; publish again a second later")
    for name in sorted(names, key=lambda n: n == args.launcher):
        _gh("release", "upload", tag, os.path.join(args.directory, name), "--repo", args.repo)
    base = f"https://github.com/{args.repo}/releases/download/{tag}/"
    for name in names:
        _answers(base + name)
    index = _build_index(args, base, names)
    # Another publish of this tag since this one started would be overwritten: stop instead.
    if _moving_state(args.repo, tag)[1] != before:
        sys.exit(f"another publish changed {tag} meanwhile; publish again")
    kept = set(names) | set((before or {}).get("wheels", [])) | {RELEASE_INDEX, tag + ".json", tag + ".txt"}
    for name in sorted(old - kept):
        _delete_asset(args.repo, tag, name)
    _upload_text(args.repo, tag, {RELEASE_INDEX: json.dumps(index, indent=2) + "\n"})
    _answers(base + RELEASE_INDEX)
    if getattr(args, "pages_branch", None):
        update_pages(args.repo, args.pages_branch, args.index_channel)
        _wait_index(args, base, names)
    index.update(_install_fields(args, index["launcher"]))
    if _moving_state(args.repo, tag)[1] != before:
        sys.exit(f"another publish changed {tag} meanwhile; publish again")
    _upload_text(args.repo, tag, {tag + ".txt": index.get("install", index["launcher"]) + "\n"})
    if _moving_state(args.repo, tag)[1] != before:
        sys.exit(f"another publish changed {tag} meanwhile; publish again")
    _upload_text(args.repo, tag, {tag + ".json": json.dumps(index, indent=2) + "\n"})
    _gh("release", "edit", tag, "--repo", args.repo, "--notes", notes)


def _moving_state(repo, tag):
    """The release's asset names and its JSON index, or (None, None) when the release is missing."""
    view = subprocess.run(
        ["gh", "release", "view", tag, "--repo", repo, "--json", "assets"], capture_output=True, text=True
    )
    if view.returncode != 0:
        if "release not found" in view.stderr:
            return None, None
        sys.exit(f"gh release view {tag} failed:\n{view.stderr}")
    assets = {asset["name"] for asset in json.loads(view.stdout)["assets"]}
    if tag + ".json" not in assets:
        return assets, None
    with tempfile.TemporaryDirectory() as tmp:
        _gh("release", "download", tag, "--repo", repo, "--pattern", tag + ".json", "--dir", tmp)
        with open(os.path.join(tmp, tag + ".json")) as index:
            return assets, json.load(index)


def _delete_asset(repo, tag, name):
    assets = json.loads(_gh("api", f"repos/{repo}/releases/tags/{tag}"))["assets"]
    for asset in assets:
        if asset["name"] == name:
            _gh("api", "-X", "DELETE", f"repos/{repo}/releases/assets/{asset['id']}")
            return
    sys.exit(f"missing asset {name} in {tag}")


def _wheel_builds(directory, names):
    """Each platform wheel's build id, by operating system as Rust's `std::env::consts::OS` names it."""
    builds, singles = {}, {}
    for name in names:
        if name.endswith("-py3-none-any.whl"):
            continue
        with zipfile.ZipFile(os.path.join(directory, name)) as archive:
            entries = [entry for entry in archive.namelist() if entry.endswith("/build-id")]
            if len(entries) != 1:
                sys.exit(f"{name}: expected one build-id")
            single = name.startswith("design_once-") and "-cp311-abi3-" in name
            if single and entries != ["design_once/build-id"]:
                sys.exit(f"{name}: expected design_once/build-id")
            build = archive.read(entries[0]).decode().strip()
        system = "linux" if "linux" in name else "windows" if "win" in name else None
        layout = singles if single else builds
        if not system or not build or system in layout:
            sys.exit(f"{name}: cannot tell its platform, its build id is missing, or its platform is duplicated")
        layout[system] = build
    if singles:
        if set(singles) != {"linux", "windows"} or (builds and set(builds) != set(singles)):
            sys.exit("self-contained wheels and any backup wheels must each form a complete pair")
        if builds and builds != singles:
            sys.exit("conflicting build id between self-contained and backup wheels")
        return singles
    if not builds:
        sys.exit("no platform build id")
    return builds


def wheel_build_ids(directory, version: str) -> dict[str, str]:
    """Validate the exact PyPI pair and read its build ids using the release layout reader."""
    names = sorted(os.listdir(directory))
    expected = {
        f"design_once-{version}-cp311-abi3-manylinux_2_34_x86_64.whl",
        f"design_once-{version}-cp311-abi3-win_amd64.whl",
    }
    if set(names) != expected:
        sys.exit(
            f"expected exactly the two self-contained wheels: missing {sorted(expected - set(names))}; unexpected {sorted(set(names) - expected)}"
        )
    return _wheel_builds(directory, names)


LATEST_INDEX = "latest.json"
# The launcher wheel's URL alone, so an install needs only `curl`.
LATEST_TEXT = "latest.txt"


def _version_key(version):
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:(a|b|rc)(0|[1-9][0-9]*))?", version)
    if not match:
        sys.exit(f"unsupported release version: {version!r}")
    major, minor, patch, phase, number = match.groups()
    return int(major), int(minor), int(patch), {"a": 0, "b": 1, "rc": 2, None: 3}[phase], int(number or 0)


def _read_latest(args):
    """The latest index and the names of the latest release's assets, or (None, set())."""
    view = subprocess.run(
        ["gh", "release", "view", args.latest_tag, "--repo", args.repo, "--json", "assets"],
        capture_output=True,
        text=True,
    )
    if view.returncode:
        if "release not found" in view.stderr:
            return None, set()
        sys.exit(f"gh release view {args.latest_tag} failed:\n{view.stderr}")
    assets = {asset["name"] for asset in json.loads(view.stdout)["assets"]}
    if LATEST_INDEX not in assets:
        sys.exit(f"{args.latest_tag} exists without {LATEST_INDEX}; repair it before publishing")
    with tempfile.TemporaryDirectory() as tmp:
        _gh("release", "download", args.latest_tag, "--repo", args.repo, "--pattern", LATEST_INDEX, "--dir", tmp)
        with open(os.path.join(tmp, LATEST_INDEX)) as source:
            index = json.load(source)
    if not isinstance(index, dict) or not isinstance(index.get("version"), str):
        sys.exit("invalid latest index")
    _version_key(index["version"])
    tag = index.get("tag")
    prefix = f"https://github.com/{args.repo}/releases/download/{tag}/"
    wheels = index.get("wheels")
    if (
        not isinstance(tag, str)
        or not tag
        or tag == args.latest_tag
        or not isinstance(wheels, list)
        or not wheels
        or any(not isinstance(url, str) or not url.startswith(prefix) or not url.endswith(".whl") for url in wheels)
        or index.get("launcher") not in wheels
        or not isinstance(index.get("install"), list)
    ):
        sys.exit("invalid latest index destinations")
    return index, assets


def _download_text(args):
    with tempfile.TemporaryDirectory() as tmp:
        _gh("release", "download", args.latest_tag, "--repo", args.repo, "--pattern", LATEST_TEXT, "--dir", tmp)
        with open(os.path.join(tmp, LATEST_TEXT)) as source:
            return source.read()


def _verify(url, expected):
    with urllib.request.urlopen(url) as response:
        if response.status != 200 or response.read().decode() != expected:
            sys.exit(f"{url} does not contain the intended release index")


def _update_latest(args, base, names):
    """Points `latest.json` and `latest.txt` at this release. An older release never replaces a newer
    one: the index's version is read first, and both files are written by one upload."""
    launcher = base + args.launcher
    index = {
        "version": args.version,
        "tag": args.tag,
        "launcher": launcher,
        "wheels": [base + name for name in names],
        "install": [f"uv tool install {launcher}", f"pip install {launcher}"],
    }
    index_text = json.dumps(index, indent=2) + "\n"
    text = launcher + "\n"
    current, assets = _read_latest(args)
    prefix = f"https://github.com/{args.repo}/releases/download/{args.latest_tag}/"
    with tempfile.TemporaryDirectory() as tmp:
        paths = {}
        for name, content in [(LATEST_INDEX, index_text), (LATEST_TEXT, text)]:
            paths[name] = os.path.join(tmp, name)
            with open(paths[name], "w") as out:
                out.write(content)
        if current:
            if _version_key(current["version"]) > _version_key(args.version):
                sys.exit(f"latest already names newer version {current['version']}")
            if _version_key(current["version"]) == _version_key(args.version):
                if current != index:
                    sys.exit("latest names inconsistent destinations for this version")
                if LATEST_TEXT in assets and _download_text(args) == text:
                    print(f"{LATEST_INDEX} and {LATEST_TEXT} already name {args.tag}")
                    return
                _gh("release", "upload", args.latest_tag, paths[LATEST_TEXT], "--repo", args.repo, "--clobber")
                _verify(prefix + LATEST_TEXT, text)
                print(f"{prefix + LATEST_TEXT} names {args.tag}")
                return
            _gh(
                "release",
                "upload",
                args.latest_tag,
                paths[LATEST_INDEX],
                paths[LATEST_TEXT],
                "--repo",
                args.repo,
                "--clobber",
            )
        else:
            _gh(
                "release",
                "create",
                args.latest_tag,
                paths[LATEST_INDEX],
                paths[LATEST_TEXT],
                "--repo",
                args.repo,
                "--title",
                "Newest release",
                "--notes",
                f"`{LATEST_INDEX}` names the newest release's wheels, and `{LATEST_TEXT}` its launcher:"
                f"\n\n{prefix + LATEST_INDEX}\n{prefix + LATEST_TEXT}",
                "--prerelease",
            )
    with urllib.request.urlopen(prefix + LATEST_INDEX) as response:
        if response.status != 200 or json.load(response) != index:
            sys.exit(f"{prefix + LATEST_INDEX} does not contain the intended release index")
    _verify(prefix + LATEST_TEXT, text)
    print(f"{prefix + LATEST_INDEX} and {LATEST_TEXT} name {args.tag}")


def _publish_pypi(args, extra):
    """Upload the complete single-project PyPI pair in one twine invocation."""
    names = sorted(os.listdir(args.directory))
    if not args.expected_wheel or set(names) != set(args.expected_wheel):
        sys.exit("wheel set does not match the complete expected release")
    if _version_key(args.version)[3] != 3:
        sys.exit(f"{args.version} is a candidate; candidates are published to GitHub only")
    normalized = re.sub(r"[-_.]+", "-", args.project).lower()
    wheel_name = normalized.replace("-", "_")
    expected = {
        f"{wheel_name}-{args.version}-cp311-abi3-manylinux_2_34_x86_64.whl",
        f"{wheel_name}-{args.version}-cp311-abi3-win_amd64.whl",
    }
    if set(names) != expected:
        sys.exit("expected the two self-contained wheels for this version")
    if "--skip-existing" in extra:
        sys.exit("a partial PyPI release requires a higher --version")
    if any(
        argument in ("--repository", "--repository-url", "-r")
        or argument.startswith(("--repository=", "--repository-url=", "-r"))
        for argument in extra
    ):
        sys.exit(
            "manual PyPI uploads support only production PyPI, which this command checks; "
            "do not pass --repository, --repository-url, or -r"
        )
    url = f"https://pypi.org/pypi/{normalized}/{args.version}/json"
    try:
        with urllib.request.urlopen(url, timeout=10) as response:
            data = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            found = set()
        else:
            sys.exit(f"cannot check PyPI {url}: HTTP {error.code}")
    except (OSError, ValueError) as error:
        sys.exit(f"cannot check PyPI {url}: {error}")
    else:
        files = data.get("urls") if isinstance(data, dict) else None
        if not isinstance(files, list) or any(
            not isinstance(file, dict) or not isinstance(file.get("filename"), str) for file in files
        ):
            sys.exit(f"PyPI response has no valid file list: {url}")
        found = {file["filename"] for file in files}
    if found:
        sys.exit(
            f"{normalized} {args.version} has files on PyPI; "
            f"existing: {', '.join(sorted(expected & found)) or 'none'}; "
            f"missing: {', '.join(sorted(expected - found)) or 'none'}; "
            f"unexpected: {', '.join(sorted(found - expected)) or 'none'}. Release a higher --version."
        )
    # The dev shell's PYTHONPATH holds Nix site-packages, which break twine's own dependencies.
    command = [
        "env",
        "-u",
        "PYTHONPATH",
        "uvx",
        "twine",
        "upload",
        *extra,
        *(os.path.join(args.directory, name) for name in names),
    ]
    if subprocess.call(command):
        sys.exit("upload failed; release a higher --version")
    sys.exit(0)


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(required=True)

    def common(p):
        p.add_argument("--name", required=True)
        p.add_argument("--version", required=True)
        p.add_argument("--summary", default="")
        p.add_argument("--requires-python", default=">=3.8")
        p.add_argument("--module", required=True)
        p.add_argument("--dist-info", required=True)
        p.add_argument("--out", required=True)
        p.add_argument("--license-expression", help="SPDX expression of the wheel's own licence.")
        p.add_argument(
            "--license-file",
            action="append",
            default=[],
            help="NAME=PATH: a licence file, put in the .dist-info/licenses folder as NAME.",
        )

    p = sub.add_parser("platform")
    common(p)
    p.add_argument("--tag", required=True)
    p.add_argument("--binary", required=True)
    p.add_argument("--filename", required=True)
    p.add_argument("--data", help="Directory whose files are added to the package.")
    p.add_argument("--python-path", help="Packaged subdirectory added to the Python import path.")
    p.set_defaults(func=_platform)

    p = sub.add_parser("single")
    p.add_argument("--extra-entry-points", default="")
    common(p)
    p.add_argument("--tag", required=True, help="Whole compatibility tag, such as cp311-abi3-win_amd64.")
    p.add_argument("--binary", required=True)
    p.add_argument("--filename", required=True)
    p.add_argument("--data", help="Directory whose files are added to the package.")
    p.add_argument("--python-path", help="Packaged subdirectory added to the Python import path.")
    p.add_argument("--command", required=True)
    p.add_argument("--src", action="append", default=[], help="DEST=PATH: a file of the package.")
    p.set_defaults(func=_single)

    p = sub.add_parser("launcher")
    p.add_argument("--extra-entry-points", default="")
    common(p)
    p.add_argument("--command", required=True)
    p.add_argument(
        "--dep",
        action="append",
        default=[],
        help="JSON object with name, url, marker, module and filename.",
    )
    p.add_argument(
        "--src",
        action="append",
        default=[],
        help="DEST=PATH: a file of the package, at DEST relative to the package directory.",
    )
    p.set_defaults(func=_launcher)

    p = sub.add_parser("library")
    common(p)
    p.add_argument("--tag", required=True, help="Whole compatibility tag, such as cp313-abi3-win_amd64.")
    p.add_argument(
        "--package",
        action="append",
        required=True,
        help="DEST=PATH: a file, or the files of a directory, under DEST in the wheel.",
    )
    p.add_argument("--readme", help="Long description. .md is Markdown, .rst is reStructuredText, else plain text.")
    p.set_defaults(func=_library)

    p = sub.add_parser("serve")
    p.add_argument("--directory", required=True)
    p.add_argument("--port", type=int, required=True)
    p.add_argument("--launcher", required=True)
    p.add_argument("--command", required=True)
    p.set_defaults(func=_serve)

    p = sub.add_parser("publish")
    p.add_argument("--directory", required=True)
    p.add_argument("--repo", required=True)
    p.add_argument("--tag", required=True)
    p.add_argument("--title", required=True)
    p.add_argument("--version", required=True, help="PEP 440. A prerelease makes a GitHub prerelease.")
    p.add_argument("--launcher", required=True)
    p.add_argument("--command", required=True)
    p.add_argument("--force", action="store_true")
    p.add_argument("--note", action="append", default=[], help="A line for a new Release's notes.")
    p.add_argument("--expected-wheel", action="append", required=True, help="Every wheel in the complete release set.")
    p.add_argument("--latest-tag", help=f"Release whose {LATEST_INDEX} is updated to name this release's wheels.")
    p.add_argument("--moving-tag", help="Replace this moving prerelease instead of publishing an immutable release.")
    p.add_argument("--commit", help="Full commit SHA for a moving prerelease.")
    p.add_argument("--branch", help="The branch a release was built from, recorded in its index.")
    p.add_argument("--pr", help="The pull request whose merge was built, recorded in the release's index.")
    p.add_argument("--pointer-tag", help="After an immutable publish, point this moving release (beta) at it.")
    p.add_argument("--committed", help="The commit's UTC time (RFC 3339); a pointer never moves to an older commit.")
    p.add_argument("--pages-branch", help="Branch containing channel simple-index pages.")
    p.add_argument("--index-base-url", help="Public base URL of the Pages site.")
    p.add_argument("--index-channel", help="Channel whose simple index is updated before pointers.")
    p.set_defaults(func=_publish)

    p = sub.add_parser("publish-pypi", help="Arguments it does not take go to twine upload.")
    p.add_argument("--directory", required=True)
    p.add_argument("--project", required=True)
    p.add_argument("--version", required=True)
    p.add_argument("--expected-wheel", action="append", required=True)
    p.set_defaults(func=_publish_pypi)

    args, extra = parser.parse_known_args()
    if args.func is _publish_pypi:
        args.func(args, extra)
    elif extra:
        parser.error(f"unrecognized arguments: {' '.join(extra)}")
    else:
        args.func(args)


if __name__ == "__main__":
    main()
