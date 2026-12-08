# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Drives golf_py's Session with the fixture of session.mjs, printing what it gives, one JSON line
each, for check.sh to compare with what session.mjs prints through golf_js. The images are Python's
alone: it checks them here and prints the rest, with the preview skipped as golf_js skips it."""

import json
import sys

import golf_py as g


def plate():
    part = g.Part.cuboid(40, 30, 5)
    corners = [g.Location.translation(x, y, 2.5) for x in (-12, 12) for y in (-8, 8)]
    part.hole(corners, 2)
    part.fillet(part.edges().parallel_to(part, g.Axis.Z).sort_along(part, g.Axis.X)[:4], 3)
    return part


def post():
    return g.Part.cylinder(4, 20, at=g.Location.translation(0, 0, 12.5))


def kept(reply):
    """The reply's JSON, without what depends on the renderer's or the mesher's floating point:
    file bytes and triangle counts."""
    value = json.loads(reply.json())
    for f in value.get("ok", {}).get("files", []):
        f.get("check", {}).pop("triangles", None)
    return value


phases = []
session = g.Session()
renderer = g.Renderer.cpu()
run = session.start_run()
run.show(plate(), "plate", (0.8, 0.3, 0.2), "stand")
run.show(post(), "post", None, "stand", 1)
PNG = b"\x89PNG"
image = run.render(json.dumps({"views": ["top"], "size": [64, 48]}), renderer)
assert [(v.label(), v.png()[:4]) for v in image.views()] == [("top", PNG)], image.json()
previewed = session.check_run(run, renderer, True)
assert ["preview.png"] == [o.name() for o in previewed.outputs() if o.kind() == "png"], previewed.json()
checked = session.check_run(run, renderer, False, phases.append)
value = kept(checked)
print(json.dumps({"check": value["ok"]["status"], "parts": value["ok"]["parts"]}))
print(json.dumps({"outputs": [[o.name(), o.kind()] for o in checked.outputs()], "phases": phases}))
session.commit(run)
print(json.dumps({"names": session.names(), "run": run.names()}))
requests = [
    {"method": "inspect", "params": {"part": "plate"}},
    {"method": "inspect", "params": {"part": "post", "summary": True}},
    {"method": "validate", "params": {"part": "plate", "chord": 0.05}},
    {"method": "contacts", "params": {"within": 1}},
    {"method": "export", "params": {"format": "step", "folder": "."}},
    {"method": "export", "params": {"format": "stl", "folder": "."}},
    {"method": "export", "params": {"format": "glb", "folder": "."}},
    {"method": "inspect", "params": {"part": "lid"}},
]
for request in requests:
    reply = session.handle(json.dumps(request), renderer)
    print(
        json.dumps({"request": request["method"], "reply": kept(reply), "outputs": [o.name() for o in reply.outputs()]})
    )
render = {"method": "render", "params": {"views": ["front", "iso"], "folder": "."}}
rendered = session.handle(json.dumps(render), renderer)
assert [o.bytes()[:4] for o in rendered.outputs()] == [PNG, PNG], rendered.json()
restored = g.Session()
again = restored.start_run()
again.show(plate(), "plate", (0.8, 0.3, 0.2), "stand")
again.show(post(), "post", None, "stand", 1)
print(json.dumps({"restore": json.loads(restored.restore(again).json())}))
sys.stdout.flush()
