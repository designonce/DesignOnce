# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from pathlib import Path
from typing import Any

class Image:
    png: bytes
    views: list[str]
    renderer: dict[str, Any]
    warnings: list[str]
    resolved_render: dict[str, Any]
    def save(self, path: str | Path) -> Path: ...
    def _repr_png_(self) -> bytes: ...

def render(
    parts: Part | list[Part] | dict[str, Part] | Run,
    *,
    views: list[str | list[float]] | None = None,
    size: tuple[int, int] = (800, 600),
    sheet: bool | None = None,
    highlight: Sequence[Face | Edge | str] = (),
    faint: Sequence[str] = (),
    hidden: Sequence[str] = (),
    opaque: Sequence[str] = (),
    frame: Sequence[str] | None = None,
    frame_box: Sequence[float] | None = None,
    show_hidden_edges: bool = False,
    section: Any = None,
    section_ghost: bool = False,
    show_features: Sequence[Hole | ThinWall] = (),
    renderer: Renderer | None = None,
    path: str | Path | None = None,
) -> Image:
    """Draw parts as a PNG.

    Leave sheet unset to tile multiple views; sheet=False accepts only one view.
    """
    ...

def default_renderer() -> Renderer: ...
def set_default_renderer(renderer: Renderer | None) -> None: ...
