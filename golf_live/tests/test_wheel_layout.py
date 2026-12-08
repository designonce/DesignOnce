# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
import unittest
import zipfile
from pathlib import Path

from build_id import build_id
from wheel_checks import check_wheels


def recomputed_ids(root):
    """For each platform wheel in `root`: its `build-id`, and the id of its executable, extension
    and worker sources as the wheel holds them."""
    protocol = Path(os.environ["GOLF_PROTOCOL_VERSION"]).read_text()
    found = {}
    launcher = next(Path(root).glob("*-any.whl"))
    for path in sorted(Path(root).glob("*.whl")):
        if path.name.endswith("-any.whl"):
            continue
        with zipfile.ZipFile(path) as archive:
            names = archive.namelist()
            (written,) = [name for name in names if name.count("/") == 1 and name.endswith("/build-id")]
            prefix = written.removesuffix("build-id")
            channel = os.environ["GOLF_WHEEL_CHANNEL"]
            if archive.read(prefix + "channel") != (channel + "\n").encode():
                raise AssertionError(f"{path.name}: wheel channel is not {channel}")
            (executable,) = [name for name in names if name.startswith(prefix + "bin/")]
            (extension,) = [name for name in names if name.endswith(("/golf_py.so", "/golf_py.pyd"))]
            worker = {
                name.removeprefix(prefix + "python/"): archive.read(name)
                for name in names
                if name.startswith(prefix + "python/golf_live_worker/") and name.endswith(".py")
            }
            with zipfile.ZipFile(path if prefix == "design_once/" else launcher) as bootstrap:
                for name in ("design_once/project_env.py", "design_once/wheel_cache.py"):
                    worker[name] = bootstrap.read(name)
            assert archive.read(prefix + "python/golf_live_worker/protocol_version.txt").decode() == protocol
            found[path.name] = (
                archive.read(written).decode().strip(),
                build_id(archive.read(executable), archive.read(extension), worker, protocol),
            )
    return found


class WheelLayoutTest(unittest.TestCase):
    def test_both_platform_wheels_ship_matching_page_runtime_and_skill_resources(self):
        split = check_wheels(os.environ["GOLF_WHEEL_ROOT"])
        single = check_wheels(os.environ["GOLF_WHEEL_PYPI"], layout="single")
        combined = check_wheels(os.environ["GOLF_WHEEL_ALL"], layout="all")
        self.assertEqual(split[0], single[0])
        self.assertEqual(combined, (split[0], split[1] | single[1]))

    def test_each_build_id_is_the_hash_of_what_its_wheel_ships(self):
        found = recomputed_ids(os.environ["GOLF_WHEEL_ALL"])
        self.assertEqual(len(found), 4, found)
        by_platform = {"linux": [], "windows": []}
        for name, (written, recomputed) in found.items():
            self.assertEqual(written, recomputed, name)
            by_platform["windows" if "win_amd64" in name else "linux"].append(written)
        for platform, ids in by_platform.items():
            self.assertEqual(len(ids), 2, platform)
            self.assertEqual(ids[0], ids[1], platform)
        # The worker ships Python sources and its protocol version.
        with zipfile.ZipFile(next(Path(os.environ["GOLF_WHEEL_ROOT"]).glob("*manylinux*.whl"))) as archive:
            worker = [name for name in archive.namelist() if "/golf_live_worker/" in name]
            self.assertTrue(worker and all(name.endswith((".py", "/protocol_version.txt")) for name in worker), worker)

    def test_layouts_ship_identical_executable_extension_and_worker_bytes(self):
        by_platform = {"linux": [], "windows": []}
        for path in sorted(Path(os.environ["GOLF_WHEEL_ALL"]).glob("*.whl")):
            if path.name.endswith("-any.whl"):
                continue
            with zipfile.ZipFile(path) as archive:
                payload = {
                    name.split("/", 1)[1]: archive.read(name)
                    for name in archive.namelist()
                    if "/bin/" in name or "/python/" in name
                }
            by_platform["windows" if "win_amd64" in path.name else "linux"].append(payload)
        for platform, payloads in by_platform.items():
            self.assertEqual(len(payloads), 2, platform)
            self.assertEqual(payloads[0], payloads[1], platform)
