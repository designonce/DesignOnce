# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
import hashlib
import json
from pathlib import Path
import shutil
import tempfile
from types import SimpleNamespace
import unittest

from build_id import build_id
import wheel
from wheel_checks import check_wheels, PLATFORMS, RUNTIME_ORDER


class WheelLayoutFixturesTest(unittest.TestCase):
    channel = "dev"

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.layouts = {layout: self.root / layout for layout in ("split", "single", "all")}
        for directory in self.layouts.values():
            directory.mkdir()
        data = self.root / "data"
        (data / "python/golf_live_worker").mkdir(parents=True)
        worker = {"golf_live_worker/__main__.py": b"print('worker')\n"}
        (data / "python/golf_live_worker/__main__.py").write_bytes(worker["golf_live_worker/__main__.py"])
        (data / "live").mkdir()
        for name in (
            *RUNTIME_ORDER,
            "stage.html",
            "stage.js",
            "selection.js",
            "render-capture.js",
            "camera-move.js",
            "live-scan.js",
            "follow.js",
            "history.js",
            "model-state.js",
        ):
            (data / "live" / name).write_bytes(name.encode())
        wasm = (data / "live/golf_js_bg.wasm").read_bytes()
        (data / "live/golf_js_wasm.js").write_text(f'export default "{base64.b64encode(wasm).decode()}";\n')
        (data / "channel").write_text(self.channel + "\n")
        if self.channel == "full":
            hashes = {
                name: hashlib.sha256((data / "live" / name).read_bytes()).hexdigest()
                for name in RUNTIME_ORDER
                if name != "golf-feed.js"
            }
            (data / "live/runtime.json").write_text(json.dumps({"version": "1.0.0", "sha256": hashes}))
            (data / "source-version").write_text("1.0.0\n")
            for name in hashes:
                (data / "live" / name).unlink()
        binary = self.root / "binary"
        embedded = b"\n".join(
            [
                b"bundle.py",
                b"def load_bundle(",
                b"runtime-files.txt",
                b"components/example.html",
                b"components/findings.js",
                b"components/system-playback.js",
                b"components/selection.js",
                *(name.encode() for name in RUNTIME_ORDER),
            ]
        )
        self.common = dict(
            version="1.0.0",
            requires_python=">=3.11",
            summary="",
            readme=None,
            project_url=[],
            license_expression=None,
            license_file=[],
            command="golf",
            src=[],
            python_path="python",
            extra_entry_points="[pytest11]\ngolf = golf_live_worker.pytest_plugin\n",
        )
        deps = []
        for tag, name in PLATFORMS.items():
            windows = "win_amd64" in tag
            executable = embedded + (b"windows" if windows else b"linux")
            binary.write_bytes(executable)
            extension = data / "python" / ("golf_py.pyd" if windows else "golf_py.so")
            extension.write_bytes(b"extension")
            (data / "build-id").write_text(build_id(executable, extension.read_bytes(), worker, "1\n") + "\n")
            module = name.replace("-", "_")
            filename = "golf.exe" if windows else "golf"
            split_name = f"{module}-1.0.0-{tag}.whl"
            args = SimpleNamespace(
                **self.common,
                name=name,
                module=module,
                dist_info=module + "-1.0.0.dist-info",
                tag=tag.removeprefix("py3-none-"),
                binary=binary,
                filename=filename,
                data=data,
                out=self.layouts["split"] / split_name,
            )
            wheel._platform(args)
            single_tag = tag.replace("py3-none-", "cp311-abi3-")
            args.name, args.module, args.dist_info = "design-once", "design_once", "design_once-1.0.0.dist-info"
            args.tag, args.out = single_tag, self.layouts["single"] / f"design_once-1.0.0-{single_tag}.whl"
            wheel._single(args)
            deps.append(
                json.dumps(
                    {
                        "name": name,
                        "module": module,
                        "filename": filename,
                        "marker": "sys_platform == 'win32' and platform_machine == 'AMD64'"
                        if windows
                        else "sys_platform == 'linux' and platform_machine == 'x86_64'",
                        "url": "https://github.com/designonce/golf-live/releases/download/v1.0.0/" + split_name,
                    }
                )
            )
            extension.unlink()
        wheel._launcher(
            SimpleNamespace(
                **self.common,
                name="design-once",
                module="design_once",
                dist_info="design_once-1.0.0.dist-info",
                dep=deps,
                out=self.layouts["split"] / "design_once-1.0.0-py3-none-any.whl",
            )
        )
        for layout in ("split", "single"):
            for path in self.layouts[layout].iterdir():
                shutil.copyfile(path, self.layouts["all"] / path.name)

    def test_exact_split_single_and_all_sets(self):
        split = check_wheels(self.layouts["split"])
        single = check_wheels(self.layouts["single"], layout="single")
        combined = check_wheels(self.layouts["all"], layout="all")
        self.assertEqual(split[0], "1.0.0")
        self.assertEqual(single[0], "1.0.0")
        self.assertEqual(combined, ("1.0.0", split[1] | single[1]))

    def test_extra_sdists_missing_wheels_and_wrong_layout_are_rejected(self):
        for layout, root in self.layouts.items():
            with self.subTest(layout=layout):
                extra = root / "design_once-1.0.0.tar.gz"
                extra.write_bytes(b"sdist")
                with self.assertRaises(AssertionError):
                    check_wheels(root, layout=layout)
                extra.unlink()
                path = next(root.glob("*.whl"))
                payload = path.read_bytes()
                path.unlink()
                with self.assertRaises(AssertionError):
                    check_wheels(root, layout=layout)
                path.write_bytes(payload)
        with self.assertRaises(AssertionError):
            check_wheels(self.layouts["single"])
        with self.assertRaises(AssertionError):
            check_wheels(self.layouts["all"], layout="unknown")

    def test_filenames_must_match_the_exact_layout(self):
        root = self.layouts["single"]
        path = next(root.glob("*.whl"))
        path.rename(root / path.name.replace("design_once", "other_project"))
        with self.assertRaises(AssertionError):
            check_wheels(root, layout="single")


class SlimWheelLayoutFixturesTest(WheelLayoutFixturesTest):
    channel = "full"
