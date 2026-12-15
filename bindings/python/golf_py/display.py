# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Render parts with golf's renderer and return PNG images."""

import json
import os
from pathlib import Path

import golf_py

_DEFAULT_RENDERER = None


def _section_numbers(section):
    def numbers(plane):
        plane = getattr(plane, "inner", plane)
        if isinstance(plane, golf_py.Plane):
            normal = plane.z_dir()
            origin = plane.origin()
            return [*normal, sum(a * b for a, b in zip(normal, origin))]
        if isinstance(plane, (tuple, list)) and len(plane) == 4:
            return list(plane)
        raise TypeError("section needs a plane or four numbers [nx, ny, nz, d]")

    if isinstance(section, (tuple, list)) and (len(section) != 4 or not isinstance(section[0], (int, float))):
        return [numbers(plane) for plane in section]
    return [numbers(section)]


class Image:
    def __init__(self, result, tile):
        info = json.loads(result.json())
        views = result.views()
        self.views = [view.label() for view in views]
        sheet = result.sheet()
        self.png = result.sheet_png() if tile else sheet if sheet is not None else views[0].png()
        self.renderer = info["renderer"]
        self.warnings = info["warnings"]
        self.resolved_render = info["resolved_render"]

    def save(self, path):
        path = Path(path)
        path.write_bytes(self.png)
        return path

    def _repr_png_(self):
        return self.png


def default_renderer():
    global _DEFAULT_RENDERER
    if _DEFAULT_RENDERER is None:
        choice = os.environ.get("GOLF_RENDERER", os.environ.get("GOLF_LIVE_RENDERER", "cpu"))
        renderers = {"cpu": golf_py.Renderer.cpu, "none": golf_py.Renderer.unavailable}
        if choice not in renderers:
            raise ValueError(f"unknown renderer {choice!r}; choose from {', '.join(renderers)}")
        _DEFAULT_RENDERER = renderers[choice]()
    return _DEFAULT_RENDERER


def set_default_renderer(renderer):
    global _DEFAULT_RENDERER
    _DEFAULT_RENDERER = renderer


def render(
    parts,
    *,
    views=None,
    size=(800, 600),
    sheet=None,
    highlight=(),
    faint=(),
    hidden=(),
    opaque=(),
    frame=None,
    frame_box=None,
    show_hidden_edges=False,
    section=None,
    section_ghost=False,
    show_features=(),
    renderer=None,
    path=None,
):
    if sheet is False and views is not None and len(views) > 1:
        raise golf_py.InvalidArgumentError(
            "sheet=False draws one view; leave sheet unset to tile several views, or call render() once per view"
        )
    names = []
    selections = {}
    for item in highlight:
        if isinstance(item, str):
            names.append(item)
        elif isinstance(item, (golf_py.Face, golf_py.Edge)):
            selections.setdefault(golf_py._handle_stream(item), []).append(item)
        else:
            raise TypeError("highlight expects faces, edges or part names")
    if isinstance(parts, golf_py.Run):
        if selections:
            raise golf_py.InvalidArgumentError("supply handle highlights when calling run.show(part, highlight=...)")
        run = parts
    else:
        run = golf_py.Run()
        if isinstance(parts, dict):
            named = parts.items()
        elif isinstance(parts, (list, tuple)):
            named = ((None, part) for part in parts)
        else:
            named = [(None, parts)]
        for name, part in named:
            definition = getattr(part, "inner", part)
            selected = selections.pop(definition.part_stream(), None) if selections else None
            run.show(definition, name=name, colour=None, group=None, solids=None, highlight=selected)
        if selections:
            raise golf_py.WrongPartError("resolve the highlighted handles on the part being drawn")

    request = {"size": size}
    if sheet is not None:
        request["sheet"] = sheet
    if views is not None:
        request["views"] = views
    if names:
        request["highlight"] = names
    if faint:
        request["faint"] = faint
    if hidden:
        request["hidden"] = hidden
    if opaque:
        request["opaque"] = opaque
    if frame is not None:
        request["frame"] = frame
    if frame_box is not None:
        request["frame_box"] = frame_box
    if show_hidden_edges:
        request["show_hidden_edges"] = True
    if section is not None:
        request["section"] = _section_numbers(section)
    if section_ghost:
        request["section_ghost"] = True
    if show_features:
        holes = []
        walls = []
        order = []
        for feature in show_features:
            if isinstance(feature, golf_py.Hole):
                order.append((True, len(holes)))
                holes.append(feature)
            elif isinstance(feature, golf_py.ThinWall):
                order.append((False, len(walls)))
                walls.append(feature)
            else:
                raise TypeError("show_features needs Hole or ThinWall objects from part.features()")
        order = [index if is_hole else len(holes) + index for is_hole, index in order]
        result = run.render_with_features(
            json.dumps(request),
            renderer if renderer is not None else default_renderer(),
            holes,
            walls,
            json.dumps(order),
        )
    else:
        result = run.render(json.dumps(request), renderer if renderer is not None else default_renderer())
    if sheet is False and len(result.views()) > 1:
        raise golf_py.InvalidArgumentError(
            "sheet=False draws one view; leave sheet unset to tile several views, or call render() once per view"
        )
    image = Image(result, sheet is not False and len(result.views()) > 1)
    if path is not None:
        image.save(path)
    return image
