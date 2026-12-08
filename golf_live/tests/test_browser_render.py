# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""With no page the user has open, `golf render` draws with Cinema JS in a headless Chromium:
`golf live open`'s, or a one-off one where golf live open is not running. The browser is
Playwright's Chromium, which GOLF_TEST_CHROMIUM_BROWSERS holds."""

import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import zlib
from pathlib import Path

DIST = Path(os.environ["GOLF_DIST"])
GOLF = str(DIST / "bin/golf-live")


def chromium():
    browsers = Path(os.environ["GOLF_TEST_CHROMIUM_BROWSERS"])
    return next(browsers.glob("chromium-*/chrome-linux64/chrome"))


def pixels(png):
    """The width, height and rows of RGB or RGBA pixels of an 8-bit PNG without interlacing."""
    assert png[:8] == b"\x89PNG\r\n\x1a\n", png[:8]
    at, data = 8, b""
    while at < len(png):
        length = int.from_bytes(png[at : at + 4], "big")
        kind, body = png[at + 4 : at + 8], png[at + 8 : at + 8 + length]
        if kind == b"IHDR":
            width, height = int.from_bytes(body[0:4], "big"), int.from_bytes(body[4:8], "big")
            depth, colour, interlace = body[8], body[9], body[12]
            assert (depth, interlace) == (8, 0) and colour in (2, 6), (depth, colour, interlace)
            size = 3 if colour == 2 else 4
        elif kind == b"IDAT":
            data += body
        at += 12 + length
    raw, stride, rows, previous = zlib.decompress(data), width * size, [], bytes(width * size)
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for x in range(stride):
            left = line[x - size] if x >= size else 0
            up, corner = previous[x], previous[x - size] if x >= size else 0
            if kind == 1:
                line[x] = (line[x] + left) & 255
            elif kind == 2:
                line[x] = (line[x] + up) & 255
            elif kind == 3:
                line[x] = (line[x] + (left + up) // 2) & 255
            elif kind == 4:
                estimate = left + up - corner
                near = min(
                    (abs(estimate - left), 0, left), (abs(estimate - up), 1, up), (abs(estimate - corner), 2, corner)
                )
                line[x] = (line[x] + near[2]) & 255
        rows.append([tuple(line[i : i + 3]) for i in range(0, stride, size)])
        previous = bytes(line)
    return width, height, rows


class BrowserRender(unittest.TestCase):
    def setUp(self):
        scratch = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, scratch, ignore_errors=True)
        self.root = scratch / "project"
        self.root.mkdir()
        wheel = next(Path(os.environ["GOLF_WHEEL_PYPI"]).glob("*manylinux*.whl")).resolve()
        uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
        venv = scratch / "venv"
        subprocess.run([sys.executable, "-m", "venv", "--without-pip", venv], check=True)
        kept = {k: v for k, v in os.environ.items() if not k.startswith(("GOLF_", "CLAUDE", "CODEX_", "PYTHONPATH"))}
        self.env = dict(
            kept,
            PYTHONPATH=str(DIST / "python"),
            PYTHONDONTWRITEBYTECODE="1",
            GIT_CEILING_DIRECTORIES=str(scratch.resolve()),
            XDG_CACHE_HOME=str(scratch / "cache"),
            GOLF_RENDER_BROWSER=str(chromium()),
        )
        digest = hashlib.sha256(wheel.read_bytes()).hexdigest()
        init = dict(
            self.env,
            GOLF_DEV_WHEEL=str(wheel),
            GOLF_DEV_WHEEL_SHA256=digest,
            UV_OFFLINE="true",
            PATH=os.pathsep.join([str(uv.parent), self.env["PATH"]]),
        )
        self.golf("init", "--venv", str(venv), env=init)
        self.golf("build")

    def golf(self, *args, env=None):
        done = subprocess.run(
            [GOLF, "--project", str(self.root), *args],
            capture_output=True,
            text=True,
            timeout=300,
            env=env or self.env,
        )
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def check_image(self, rendered):
        image = Path(rendered["paths"][rendered["images"][0]["file"]])
        width, height, rows = pixels(image.read_bytes())
        self.assertEqual((width, height), (320, 240))
        # The model fills the middle of the image; the corner is the background.
        self.assertNotEqual(rows[height // 2][width // 2], rows[0][0])

    def open_live(self, *args):
        """Starts `golf live open` in the background and gives it once it has printed its status."""
        process = subprocess.Popen(
            [GOLF, "--project", str(self.root), "live", "open", *args],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            env=self.env,
        )
        self.addCleanup(lambda: process.poll() is None and process.kill())
        lines = []
        for line in process.stdout:
            lines.append(line)
            if line.rstrip() == "}":
                break
        self.assertTrue(json.loads("".join(lines))["url"])
        return process

    def browsers(self):
        """The processes whose command line names a profile folder of golf's kept browser."""
        profiles = str(Path(self.env["XDG_CACHE_HOME"]) / "golf/render-profiles/golf-page-")
        found = []
        for proc in Path("/proc").iterdir():
            try:
                if profiles.encode() in (proc / "cmdline").read_bytes():
                    found.append(int(proc.name))
            except (OSError, ValueError):
                continue
        return found

    def until_gone(self, what):
        deadline = time.monotonic() + 20
        while self.browsers():
            self.assertLess(time.monotonic(), deadline, what)
            time.sleep(0.2)

    def test_with_no_live_open_a_one_off_browser_draws_without_a_flag(self):
        rendered = self.golf("render", "--view", "iso", "--size", "320x240")
        self.assertEqual(rendered["renderer"]["source"], "headless browser")
        self.assertEqual(rendered["renderer"]["browser"], self.env["GOLF_RENDER_BROWSER"])
        self.assertIn(rendered["renderer"]["gpu"], ("hardware", "swiftshader"))
        self.assertEqual(
            rendered["renderer"]["skipped"], [{"renderer": "live page", "reason": "golf live open is not running"}]
        )
        self.check_image(rendered)

    def test_live_open_keeps_a_headless_page_that_draws_and_exits_with_the_server(self):
        server = self.open_live()
        for _ in range(2):
            rendered = self.golf("render", "--view", "iso", "--size", "320x240")
            self.assertEqual(rendered["renderer"]["source"], "headless live page")
            self.assertIn(rendered["renderer"]["gpu"], ("hardware", "swiftshader"))
            self.assertEqual(
                rendered["renderer"]["skipped"], [{"renderer": "live page", "reason": "no live page is open"}]
            )
            self.assertNotIn("warnings", rendered)
            self.check_image(rendered)
        # golf's headless page is not the user: no one watches the page.
        self.assertFalse(self.golf("live", "status")["viewer_connected"])
        self.assertTrue(self.browsers())
        self.golf("live", "stop")
        server.wait(timeout=30)
        self.until_gone("the browser exits when the server stops")
        profiles = Path(self.env["XDG_CACHE_HOME"]) / "golf/render-profiles"
        self.assertEqual([p.name for p in profiles.iterdir() if p.name.startswith("golf-page-")], [])

    def test_the_headless_browser_exits_when_golf_is_killed(self):
        server = self.open_live()
        deadline = time.monotonic() + 30
        while not self.browsers():
            self.assertLess(time.monotonic(), deadline, "golf live open starts its browser")
            time.sleep(0.2)
        server.send_signal(signal.SIGKILL)
        server.wait(timeout=30)
        self.until_gone("the browser exits when golf dies")

    def test_no_browser_leaves_renders_to_a_user_page(self):
        self.open_live("--no-browser")
        refused = subprocess.run(
            [GOLF, "--project", str(self.root), "render", "--size", "320x240"],
            capture_output=True,
            text=True,
            timeout=300,
            env=self.env,
        )
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn(
            "live page: no live page is open; headless live page: golf live open --no-browser turned it off",
            refused.stderr,
        )
        self.assertEqual(self.browsers(), [])


if __name__ == "__main__":
    unittest.main()
