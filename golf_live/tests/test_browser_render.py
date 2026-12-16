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


def pick_record(png):
    """The JSON of a PNG's Golf pick chunk, `gpIK`, after its 32-byte image digest, or `None`."""
    at = 8
    while at < len(png):
        length = int.from_bytes(png[at : at + 4], "big")
        if png[at + 4 : at + 8] == b"gpIK":
            return json.loads(png[at + 8 + 32 : at + 8 + length])
        at += 12 + length
    return None


# A block with thin fillets on its upright edges, and a bar in front of the lower part of the block.
# Seen from the front, each fillet is a strip about half a millimetre wide at the block's sides.
FILLET_MODEL = """from golf_py import Assembly, Axis, Location, Part

RADIUS = 0.5


def build():
    block = Part.cuboid(40, 40, 10)
    block.fillet(block.edges().parallel_to(block, Axis.Z), RADIUS)
    bar = Part.cuboid(50, 2, 4)
    model = Assembly()
    model.place(block, "block")
    model.place(bar, "bar", Location.translation(0, -25, -3))
    return model
"""
FILLET_RADIUS = 0.5


def project(tile, point):
    """The pixel of an image that a tile's camera draws `point`, in millimetres, at."""
    view, projection = tile["camera"]["view"], tile["camera"]["projection_matrix"]

    def apply(matrix, vector):
        return [sum(matrix[column * 4 + row] * vector[column] for column in range(4)) for row in range(4)]

    clip = apply(projection, apply(view, [*point, 1.0]))
    x, y = clip[0] / clip[3], clip[1] / clip[3]
    left, top, width, height = tile["rect"]
    return int(left + (x + 1) / 2 * width), int(top + (1 - y) / 2 * height)


def surfaces(value):
    """Each object in `value`, however deep, that has a surface `kind` and a `radius`."""
    if isinstance(value, dict):
        if isinstance(value.get("kind"), str) and "radius" in value:
            yield value
        for item in value.values():
            yield from surfaces(item)
    elif isinstance(value, list):
        for item in value:
            yield from surfaces(item)


def is_fillet(hit):
    return any(
        "cylind" in found["kind"].lower() and abs((found["radius"] or 0) - FILLET_RADIUS) < 1e-6
        for found in surfaces(hit)
    )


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

    def check_record(self, rendered, renderer):
        """Checks the pick record of the render's first image, and gives the image's path."""
        self.assertEqual(rendered["pick"], {"embedded": True, "schema": "golf.render-pick", "version": 1})
        image = Path(rendered["paths"][rendered["images"][0]["file"]])
        record = pick_record(image.read_bytes())
        self.assertIsNotNone(record)
        self.assertEqual(record["renderer"]["name"], renderer)
        self.assertEqual(record["size"], [320, 240])
        self.assertEqual(record["fingerprint"], rendered["model_fingerprint"])
        [tile] = record["tiles"]
        self.assertEqual(tile["rect"], [0, 0, 320, 240])
        self.assertEqual(tile["view"], "iso")
        self.assertEqual(len(tile["camera"]["view"]), 16)
        # No path or part name goes into the image.
        text = json.dumps(record)
        self.assertNotIn(str(self.root), text)
        for part in record["parts"]:
            self.assertRegex(part["id"], "^[0-9a-f]{32}$")
        return image

    def check_pick(self, image):
        """Picks the middle and a corner of `image` with no browser running: a face, then nothing."""
        self.assertEqual(self.browsers(), [])
        before = image.read_bytes()
        picked = self.golf("pick", str(image), "--at", "160,120", "--at", "0,0")
        middle, corner = picked["groups"]
        self.assertTrue(middle["hits"], picked)
        self.assertTrue(middle["hits"][0]["selection"]["id"].startswith("Face"), picked)
        self.assertEqual(corner["hits"], [], picked)
        self.assertTrue(Path(picked["preview"]).is_file())
        # The image picked from is left as it was.
        self.assertEqual(image.read_bytes(), before)
        return middle["hits"][0]

    def test_a_one_off_browser_s_image_is_picked_after_the_browser_has_gone(self):
        rendered = self.golf("render", "--view", "iso", "--size", "320x240")
        self.assertEqual(rendered["renderer"]["source"], "headless browser")
        image = self.check_record(rendered, "cinema-js")
        self.check_pick(image)

    def test_the_kept_page_s_image_is_picked_after_the_server_stops(self):
        server = self.open_live()
        rendered = self.golf("render", "--view", "iso", "--size", "320x240")
        self.assertEqual(rendered["renderer"]["source"], "headless live page")
        image = self.check_record(rendered, "cinema-js")
        self.golf("live", "stop")
        server.wait(timeout=30)
        self.until_gone("the browser exits when the server stops")
        self.check_pick(image)

    def test_golf_render_s_image_is_picked_and_the_flag_leaves_images_bare(self):
        env = dict(self.env, GOLF_RENDER_BROWSER="none")
        rendered = self.golf("render", "--view", "iso", "--size", "320x240", "--cpu-fallback", env=env)
        self.assertEqual(rendered["renderer"]["name"], "golf_render")
        self.assertNotIn("capture", rendered)
        self.assertNotIn("scene_parts", rendered)
        self.check_pick(self.check_record(rendered, "golf_render"))
        bare = self.golf("render", "--view", "iso", "--size", "320x240", "--no-pick-metadata", "--out", "bare")
        self.assertFalse(bare["pick"]["embedded"])
        self.assertIsNone(pick_record(Path(bare["paths"][bare["images"][0]["file"]]).read_bytes()))

    def check_fillet(self, rendered):
        """Picks a thin fillet, by point and by region, and the same fillet behind the bar, with no
        browser running; then checks the preview shows the hit where the image shows it."""
        self.assertEqual(self.browsers(), [])
        image = Path(rendered["paths"][rendered["images"][0]["file"]])
        original = image.read_bytes()
        [tile] = pick_record(original)["tiles"]
        # Halfway round the fillet at the front right edge: above the bar, then behind it.
        x = 20 - FILLET_RADIUS + FILLET_RADIUS * 0.5**0.5
        y = -20 + FILLET_RADIUS - FILLET_RADIUS * 0.5**0.5
        seen = project(tile, (x, y, 3))
        hidden = project(tile, (x, y, -3))
        at = lambda pixel: f"{pixel[0]},{pixel[1]}"  # noqa: E731
        point = self.golf("pick", str(image), "--at", at(seen), "--at", at(hidden))
        above, behind = point["groups"]
        self.assertTrue(above["hits"] and is_fillet(above["hits"][0]), above)
        # The bar hides the fillet: the face picked is the bar's, not the fillet.
        self.assertTrue(behind["hits"], behind)
        self.assertFalse(is_fillet(behind["hits"][0]), behind)
        # Through the bar, the fillet is still there behind it.
        through = self.golf("pick", str(image), "--at", at(hidden), "--all")
        [crossings] = through["groups"]
        self.assertFalse(is_fillet(crossings["hits"][0]), crossings)
        self.assertTrue(any(is_fillet(hit) for hit in crossings["hits"][1:]), crossings)
        # A region round the visible point finds the fillet's sliver; round the hidden one it
        # does not.
        region = self.golf("pick", str(image), "--at", at(seen), "--at", at(hidden), "--radius", "2")
        near_seen, near_hidden = region["groups"]
        self.assertTrue(any(is_fillet(hit) for hit in near_seen["hits"]), near_seen)
        self.assertFalse(any(is_fillet(hit) for hit in near_hidden["hits"]), near_hidden)
        # The preview keeps the image's framing and colours the picked fillet where it is drawn.
        self.assertEqual(image.read_bytes(), original)
        width, height, before = pixels(original)
        preview = pixels(Path(point["preview"]).read_bytes())
        self.assertEqual(preview[:2], (width, height))
        after = preview[2]
        colour = bytes.fromhex(above["hits"][0]["colour"].lstrip("#"))
        distance = lambda a, b: sum(abs(p - q) for p, q in zip(a, b))  # noqa: E731
        sx, sy = seen
        self.assertLess(distance(after[sy][sx], colour), distance(before[sy][sx], colour))
        # The background stays as it was.
        self.assertLess(distance(after[0][0], before[0][0]), 24)
        # The region's preview colours the fillet's sliver too, within the region round the point.
        [fillet] = [hit for hit in near_seen["hits"] if is_fillet(hit)]
        colour = bytes.fromhex(fillet["colour"].lstrip("#"))
        area = pixels(Path(region["preview"]).read_bytes())[2]
        around = [(sx + dx, sy + dy) for dx in range(-2, 3) for dy in range(-2, 3) if dx * dx + dy * dy <= 4]
        self.assertTrue(
            any(distance(area[y][x], colour) < distance(before[y][x], colour) for x, y in around),
            f"the region preview shows the fillet in {fillet['colour']} near {seen}",
        )

    def fillet_project(self):
        model = next((self.root / "src").glob("*/model.py"))
        model.write_text(FILLET_MODEL)
        self.golf("build")

    def test_a_thin_fillet_is_picked_by_point_and_region_after_a_one_off_browser_has_gone(self):
        self.fillet_project()
        rendered = self.golf("render", "--view", "front", "--size", "320x240")
        self.assertEqual(rendered["renderer"]["source"], "headless browser")
        self.check_fillet(rendered)

    def test_a_thin_fillet_in_golf_render_s_image_is_picked_by_point_and_region(self):
        self.fillet_project()
        env = dict(self.env, GOLF_RENDER_BROWSER="none")
        rendered = self.golf("render", "--view", "front", "--size", "320x240", "--cpu-fallback", env=env)
        self.assertEqual(rendered["renderer"]["name"], "golf_render")
        self.check_fillet(rendered)

    def check_sheet(self, rendered):
        """Picks the middle of each tile of a three-view sheet, and the padding in its fourth cell,
        with no browser running: each tile gives its own face of the block, the padding nothing."""
        self.assertEqual(self.browsers(), [])
        image = Path(rendered["paths"][rendered["images"][0]["file"]])
        record = pick_record(image.read_bytes())
        self.assertEqual(record["size"], [640, 480])
        self.assertEqual(
            [(tile["rect"], tile["view"]) for tile in record["tiles"]],
            [([0, 0, 320, 240], "top"), ([320, 0, 320, 240], "front"), ([0, 240, 320, 240], "right")],
        )
        middles = [
            f"{left + width // 2},{top + height // 2}"
            for left, top, width, height in (tile["rect"] for tile in record["tiles"])
        ]
        args = [arg for middle in [*middles, "480,360"] for arg in ("--at", middle)]
        picked = self.golf("pick", str(image), *args)
        *tiles, padding = picked["groups"]
        self.assertEqual(padding["hits"], [], padding)
        ids = []
        for index, group in enumerate(tiles):
            self.assertTrue(group["hits"], group)
            hit = group["hits"][0]
            self.assertEqual(hit["tile"], index, hit)
            self.assertFalse(is_fillet(hit), hit)
            ids.append(hit["selection"]["id"])
        # The top, front and right of the block are three faces.
        self.assertEqual(len(set(ids)), 3, ids)
        self.assertEqual(pixels(Path(picked["preview"]).read_bytes())[:2], (640, 480))

    def test_each_tile_of_a_three_view_sheet_is_picked_after_a_one_off_browser_has_gone(self):
        self.fillet_project()
        args = ("render", "--view", "top", "--view", "front", "--view", "right", "--sheet", "--size", "320x240")
        rendered = self.golf(*args)
        self.assertEqual(rendered["renderer"]["source"], "headless browser")
        self.check_sheet(rendered)
        cpu = self.golf(*args, "--cpu-fallback", "--out", "cpu", env=dict(self.env, GOLF_RENDER_BROWSER="none"))
        self.assertEqual(cpu["renderer"]["name"], "golf_render")
        self.check_sheet(cpu)

    def test_cpu_renders_of_two_models_into_one_folder_keep_each_image_with_its_own_record(self):
        (self.root / "other.py").write_text(
            "from golf_py import Part\n\ndef build():\n    return Part.cuboid(20, 30, 40)\n"
        )
        self.golf("build", "other.py:build", "--out", "build/other")
        env = dict(self.env, GOLF_RENDER_BROWSER="none")
        render = ["render", "--view", "top", "--view", "iso", "--sheet", "--size", "320x240", "--cpu-fallback"]
        models = [[], ["--model", "build/other"]]
        # Each model drawn alone: golf_render draws the same bytes each time.
        alone = []
        for index, model in enumerate(models):
            rendered = self.golf(*render, *model, "--out", f"alone-{index}", env=env)
            alone.append(Path(rendered["paths"]["sheet.png"]).read_bytes())
        self.assertNotEqual(*[pick_record(png)["fingerprint"] for png in alone])
        for _ in range(3):
            runs = [
                subprocess.Popen(
                    [GOLF, "--project", str(self.root), *render, *model, "--out", "shared"],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.PIPE,
                    text=True,
                    env=env,
                )
                for model in models
            ]
            for run in runs:
                _, error = run.communicate(timeout=300)
                self.assertEqual(run.returncode, 0, error)
            # Whichever render wrote last, the image is that render's, with its own record.
            self.assertIn((self.root / "shared/sheet.png").read_bytes(), alone)
            self.assertEqual([p.name for p in (self.root / "shared").iterdir()], ["sheet.png"])

    def test_a_section_s_cap_hides_a_solid_s_inside_and_not_a_sheet_s(self):
        """Cut through a solid cube and the same cube as a closed sheet. Cinema JS caps only the
        solid, so after the browser has gone, a pick in the solid's cut finds no face behind its
        cap, and one in the sheet's finds the inside of its back wall."""
        model = next((self.root / "src").glob("*/model.py"))
        model.write_text(
            "from golf_py import Assembly, Location, Part\n\n\n"
            "def build():\n"
            "    solid = Part.cuboid(20, 20, 20)\n"
            "    shell = Part.cuboid(20, 20, 20)\n"
            "    shell.bodies()[0].into_sheet(shell)\n"
            "    model = Assembly()\n"
            "    model.place(solid, 'solid', Location.translation(-15, 0, 0))\n"
            "    model.place(shell, 'shell', Location.translation(15, 0, 0))\n"
            "    return model\n"
        )
        self.golf("build")
        # The section keeps y >= 0: looking along +y, the front half is cut away.
        rendered = self.golf("render", "--view", "front", "--section", "0,1,0,0", "--size", "320x240")
        self.assertEqual(rendered["renderer"]["source"], "headless browser")
        image = Path(rendered["paths"][rendered["images"][0]["file"]])
        [tile] = pick_record(image.read_bytes())["tiles"]
        solid, shell = project(tile, (-15, 0, 0)), project(tile, (15, 0, 0))
        picked = self.golf("pick", str(image), "--at", f"{solid[0]},{solid[1]}", "--at", f"{shell[0]},{shell[1]}")
        in_solid, in_shell = picked["groups"]
        back = lambda hit: hit.get("point_mm") and abs(hit["point_mm"][1] - 10) < 0.5  # noqa: E731
        # The solid's cap is in front of its back wall: the wall is not picked.
        self.assertFalse(any(back(hit) for hit in in_solid["hits"]), in_solid)
        # The sheet has no cap: its back wall's inside is the face seen.
        self.assertTrue(in_shell["hits"] and back(in_shell["hits"][0]), in_shell)

    def test_two_placements_of_a_two_body_part_and_one_of_its_bodies_are_drawn_and_picked_by_placement(self):
        # A page names an instance for each body: pair, pair_2, ... would cross placements by name.
        (self.root / "pairs.py").write_text(
            "from golf_py import Assembly, Location, Part\n\n\ndef build():\n"
            "    pair = Part.union([Part.cuboid(10, 10, 4), Part.cuboid(10, 10, 4, Location.translation(20, 0, 0))])\n"
            "    model = Assembly()\n"
            "    model.place(pair, 'pair')\n"
            "    model.place(pair, 'pair', Location.translation(0, 30, 0))\n"
            "    model.place(pair, 'pair', Location.translation(0, 60, 0), bodies=[pair.bodies()[1]])\n"
            "    return model\n"
        )
        self.golf("build", "pairs.py:build", "--out", "build/pairs")
        # The middle of the top of each body each placement might draw.
        tops = {
            (part, x): (x, y, 2.0)
            for part, y in (("pair", 0.0), ("pair_2", 30.0), ("pair_3", 60.0))
            for x in (0.0, 20.0)
        }

        def pick(rendered):
            self.assertEqual(rendered["renderer"]["source"], "headless browser")
            self.assertEqual(self.browsers(), [])
            image = Path(rendered["paths"][rendered["images"][0]["file"]])
            record = pick_record(image.read_bytes())
            top = record["tiles"][0]
            self.assertEqual(top["view"], "top")
            at = [project(top, point) for point in tops.values()]
            args = [arg for x, y in at for arg in ("--at", f"{x},{y}")]
            picked = self.golf("pick", str(image), *args)
            found = {}
            for key, group in zip(tops, picked["groups"]):
                if group["hits"]:
                    hit = group["hits"][0]
                    # The point picked is on the body aimed at, not on another placement's.
                    for got, want in zip(hit["point_mm"], tops[key]):
                        self.assertAlmostEqual(got, want, delta=2.0, msg=(key, hit))
                    found[key] = hit
            return found

        sheet = ("render", "--model", "build/pairs", "--view", "top", "--view", "iso", "--sheet", "--size", "320x240")
        found = pick(self.golf(*sheet))
        # The third placement draws only the second body.
        self.assertEqual(sorted(found), sorted(key for key in tops if key != ("pair_3", 0.0)))
        for (part, _), hit in found.items():
            self.assertEqual(hit["part"], part, hit)
        occurrences = {part: hit["selection"]["occurrence"] for (part, _), hit in found.items()}
        self.assertEqual(len({json.dumps(value) for value in occurrences.values()}), 3, occurrences)
        # Hidden and faint follow the placement named, with every one of its bodies.
        styled = self.golf(*sheet, "--hidden", "pair_2", "--faint", "pair", "--out", "build/styled")
        found = pick(styled)
        self.assertEqual(sorted(found), [("pair", 0.0), ("pair", 20.0), ("pair_3", 20.0)])
        self.assertEqual(
            {key: hit["faint"] for key, hit in found.items()},
            {("pair", 0.0): True, ("pair", 20.0): True, ("pair_3", 20.0): False},
        )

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
