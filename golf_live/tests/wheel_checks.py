# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
import csv
from email import policy
from email.parser import BytesParser
import hashlib
import io
import json
from pathlib import Path
import re
import zipfile

RUNTIME_ORDER = (
    "cinema.js",
    "golf-feed.js",
    "worker.js",
    "golf_js.js",
    "golf_js_bg.wasm",
    "golf_js_wasm.js",
    "LICENSE-three.txt",
    "LICENSE-golf-MIT.txt",
    "LICENSE-golf-APACHE.txt",
)
RUNTIME = set(RUNTIME_ORDER)


# The backup set: the launcher, and one project per platform.
LAUNCHER = "design-once"
PLATFORMS = {
    "py3-none-manylinux_2_34_x86_64": "design-once-linux-x86-64-gnu",
    "py3-none-win_amd64": "design-once-win32-x64-msvc",
}
MAX_WHEEL_BYTES = 95_000_000


def check_wheel_size(path: Path) -> None:
    size = path.stat().st_size
    assert size <= MAX_WHEEL_BYTES, f"{path.name}: {size:_} bytes exceeds {MAX_WHEEL_BYTES:_} byte limit"


def normalized(name):
    """A project name as PyPI compares it (PEP 503)."""
    return re.sub(r"[-_.]+", "-", name).lower()


def check_wheels(root: str | Path, *, layout: str = "split") -> tuple[str, dict[str, str]]:
    """Check the exact split backup, self-contained, or combined release set."""
    assert layout in {"split", "single", "all"}, layout
    wheels = sorted(Path(root).iterdir())
    assert len(wheels) == {"split": 3, "single": 2, "all": 5}[layout], wheels
    assert all(path.is_file() and path.suffix == ".whl" for path in wheels), wheels
    packages, versions, runtimes, builds = set(), set(), [], {}
    for path in wheels:
        check_wheel_size(path)
        with zipfile.ZipFile(path) as archive:
            names = archive.namelist()
            assert len(names) == len(set(names)), path
            assert not any(name.endswith("golf_live_worker/runner.py") for name in names), path
            metadata_path = next(name for name in names if name.endswith(".dist-info/METADATA"))
            info = metadata_path.rsplit("/", 1)[0]
            metadata = BytesParser(policy=policy.default).parsebytes(archive.read(metadata_path))
            versions.add(metadata["Version"])
            assert path.name.split("-")[1] == metadata["Version"], path
            assert metadata["Requires-Python"] == ">=3.11", metadata
            record_path = info + "/RECORD"
            records = list(csv.reader(io.StringIO(archive.read(record_path).decode())))
            assert {row[0] for row in records} == set(names)
            for name, digest, size in records:
                if name == record_path:
                    assert (digest, size) == ("", "")
                    continue
                data = archive.read(name)
                expected = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
                assert (digest, size) == ("sha256=" + expected, str(len(data))), name
            wheel = BytesParser(policy=policy.default).parsebytes(archive.read(info + "/WHEEL"))
            (tag,) = wheel.get_all("Tag")
            assert path.name.endswith(tag + ".whl"), (path, tag)
            assert wheel["Root-Is-Purelib"] == ("true" if tag == "py3-none-any" else "false"), wheel
            if tag == "py3-none-any":
                packages.add("launcher")
                assert metadata["Name"] == LAUNCHER, metadata["Name"]
                assert "golf = design_once:main" in archive.read(info + "/entry_points.txt").decode()
                requirements = metadata.get_all("Requires-Dist")
                assert len(requirements) == 2, requirements
                assert {"linux", "win32"} == {re.search(r"sys_platform == '([^']+)'", req)[1] for req in requirements}
                for req in requirements:
                    assert "platform_machine" in req, req
                    assert f"-{metadata['Version']}-py3-none-" in req, req
                    assert "https://github.com/designonce/golf-live/releases/download/" in req
                continue
            single = tag.startswith("cp311-abi3-")
            split_tag = tag.replace("cp311-abi3-", "py3-none-", 1) if single else tag
            assert split_tag in PLATFORMS, tag
            system = "windows" if split_tag == "py3-none-win_amd64" else "linux"
            packages.add(("single" if single else "split", system))
            assert normalized(metadata["Name"]) == (LAUNCHER if single else PLATFORMS[split_tag]), metadata["Name"]
            assert metadata.get_all("Requires-Dist", []) == [], metadata
            package = metadata["Name"].replace("-", "_")
            prefix = package + "/"
            if single:
                assert (
                    archive.read(info + "/entry_points.txt")
                    == b"[console_scripts]\ngolf = design_once:main\n[pytest11]\ngolf = golf_live_worker.pytest_plugin\n"
                )
                assert prefix + "__init__.py" in names
                assert archive.read(prefix + "__main__.py") == b"from . import main\n\nmain()\n"
                assert prefix + "_platform.py" not in names
            exe = prefix + ("bin/golf.exe" if system == "windows" else "bin/golf")
            assert archive.getinfo(exe).external_attr >> 16 & 0o111, exe
            # These installed skill resources are embedded in golf, not loose files in live/.
            binary = archive.read(exe)
            for resource in (
                b"bundle.py",
                b"def load_bundle(",
                b"runtime-files.txt",
                b"components/example.html",
                b"components/findings.js",
                b"components/system-playback.js",
                b"components/selection.js",
            ):
                assert resource in binary, (path, resource)
            inventory = b"\n".join(name.encode() for name in RUNTIME_ORDER)
            assert inventory in binary, (path, "embedded runtime inventory")
            extension = prefix + "python/golf_py." + ("pyd" if system == "windows" else "so")
            assert extension in names
            assert prefix + "python/golf_live_worker/__main__.py" in names
            # A platform's two layouts must hold the same build id.
            build = archive.read(prefix + "build-id").decode()
            assert re.fullmatch(r"[0-9a-f]{32}\n", build), (path, build)
            assert builds.setdefault(system, build) == build, (path, builds, build)
            assert prefix + "channel" in names
            page_files = {
                "live.html",
                "live.js",
                "live.css",
                "report-style.css",
                "revisions.js",
                "version-list.js",
                "system-playback.js",
                "selection.js",
                "render-capture.js",
            }
            assert {prefix + "live/" + name for name in page_files} <= set(names)
            channel = archive.read(prefix + "channel").decode().strip()
            if channel in {"full", "beta"}:
                manifest = json.loads(archive.read(prefix + "live/runtime.json"))
                source = archive.read(prefix + "source-version").decode().strip()
                assert source == metadata["Version"]
                assert manifest["version"] == source.replace(".dev", "-dev.")
                runtime = manifest["sha256"]
                assert set(runtime) == RUNTIME - {"golf-feed.js"}
                assert all(re.fullmatch(r"[0-9a-f]{64}", digest) for digest in runtime.values())
                assert not {prefix + "live/" + name for name in runtime} & set(names)
                runtime["golf-feed.js"] = hashlib.sha256(archive.read(prefix + "live/golf-feed.js")).hexdigest()
            else:
                assert {prefix + "live/" + name for name in RUNTIME} <= set(names)
                runtime = {name: hashlib.sha256(archive.read(prefix + "live/" + name)).hexdigest() for name in RUNTIME}
                inline = archive.read(prefix + "live/golf_js_wasm.js").decode()
                match = re.fullmatch(r'export default "([A-Za-z0-9+/=]+)";\s*', inline)
                assert match and base64.b64decode(match[1], validate=True) == archive.read(
                    prefix + "live/golf_js_bg.wasm"
                )
            runtimes.append(runtime)
    expected_packages = set()
    if layout in {"split", "all"}:
        expected_packages.update({"launcher", ("split", "linux"), ("split", "windows")})
    if layout in {"single", "all"}:
        expected_packages.update({("single", "linux"), ("single", "windows")})
    assert packages == expected_packages, packages
    assert len(versions) == 1, versions
    version = versions.pop()
    expected_names = set()
    if layout in {"split", "all"}:
        expected_names.add(f"design_once-{version}-py3-none-any.whl")
        expected_names.update(f"{name.replace('-', '_')}-{version}-{tag}.whl" for tag, name in PLATFORMS.items())
    if layout in {"single", "all"}:
        expected_names.update(
            f"design_once-{version}-{tag.replace('py3-none-', 'cp311-abi3-')}.whl" for tag in PLATFORMS
        )
    assert {path.name for path in wheels} == expected_names, wheels
    assert all(runtime == runtimes[0] for runtime in runtimes), runtimes
    assert len(set(builds.values())) == 2, builds
    return version, {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in wheels}
