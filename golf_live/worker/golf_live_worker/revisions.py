# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publish adjacent, measured revision differences for the built-in slider."""

import time
from collections.abc import Callable, Sequence

import golf_py

from .artifact import drawn_occurrence
from .report import Overlay, Report


# Set only by the worker for the built-in entry; never supplied by analysis parameters.
_input_sources: dict[str, str | None] | None = None


def _placed(value, name, select):
    if select is not None:
        selected = select(value)
    elif isinstance(value, golf_py.Part):
        selected = value
    elif isinstance(value, golf_py.Assembly) and name is not None:
        selected = value
    elif isinstance(value, dict) and name is not None:
        selected = value.get(name)
    elif name is not None:
        selected = vars(value).get(name) if hasattr(value, "__dict__") else None
    else:
        raise ValueError(
            "Select one aligned part in each revision for the slider; "
            "use Assembly.compare_parts and matches.report for whole assemblies"
        )
    if isinstance(selected, golf_py.Assembly):

        def named(use):
            node = selected
            label = None
            for index in use.path:
                placement = node.placements[index]
                label = placement.name
                node = placement.target
            return name in (label, use.part.name())

        matches = [use for use in selected.iter_placed_parts() if named(use)]
        if len(matches) != 1:
            raise ValueError(f"Part {name!r} must identify exactly one placed occurrence")
        use = matches[0]
        result = use.placed().fork()
        result.move_by(use.location)
        node = selected
        inherited = None
        for index in use.path:
            placement = node.placements[index]
            if placement.colour is not None:
                inherited = placement.colour
            node = placement.target
        if inherited is not None:
            result.set_colour(inherited)
        return result, drawn_occurrence(value, selected, use.path)
    if not isinstance(selected, golf_py.Part):
        raise ValueError(f"Revision part {name!r} is missing or is not a Part")
    return selected.fork(), drawn_occurrence(value, selected)


def revision_report(
    revisions: Sequence[tuple[str, object]],
    *,
    labels: Sequence[str] | None = None,
    select: Callable[[object], golf_py.Part] | None = None,
) -> Report:
    """Compare selected, already aligned Parts without changing the source revisions."""
    return _report(revisions, labels, None, select)


def compare(
    order: list[str], labels: list[str] | None = None, part: str | list[str] | None = None, **revisions: object
) -> Report:
    """Compare neighbouring named model inputs, for a zero-Python TOML analysis entry.

    `part` names the compared part in every revision, or is a list with one name per revision in `order`.
    """
    if not isinstance(order, list) or len(order) < 2 or any(not isinstance(k, str) or not k for k in order):
        raise ValueError("order must contain at least two input names")
    if len(set(order)) != len(order) or set(order) != set(revisions):
        raise ValueError("order must list each revision input exactly once")
    return _report([(key, revisions[key]) for key in order], labels, part, None)


def _report(revisions, labels, part, select):
    keys = [key for key, _ in revisions]
    if len(keys) < 2 or any(not isinstance(key, str) or not key for key in keys) or len(set(keys)) != len(keys):
        raise ValueError("Revisions need at least two distinct named inputs")
    if labels is not None and (len(labels) != len(keys) or any(not isinstance(v, str) or not v for v in labels)):
        raise ValueError("labels must contain one nonempty label per revision")
    names = part if isinstance(part, list) else [part] * len(keys)
    if part is not None and (len(names) != len(keys) or any(not isinstance(v, str) or not v for v in names)):
        raise ValueError("part must be a nonempty part name, or a list of one per revision")
    selected = [_placed(value, name, select) for name, (_, value) in zip(names, revisions)]
    overlays = {}
    stops = []
    for i, (key, _) in enumerate(revisions):
        geometry, occurrence = selected[i]
        original = f"revision-{i}/original"
        overlays[original] = Overlay(geometry, model=key)
        artifact = (_input_sources or {}).get(key)
        stops.append(
            {
                "key": key,
                "label": labels[i] if labels is not None else key,
                "input": key,
                # Without one drawn node in the saved model, the slider draws the selected copy.
                "source": {"artifact": artifact, "occurrence": occurrence} if artifact and occurrence else None,
                "original": original,
            }
        )
    pairs = []
    for i, (before, after) in enumerate(zip(selected, selected[1:])):
        diff = before[0].diff(after[0])
        pair = {"from": keys[i], "to": keys[i + 1]}
        skipped = 0
        for role in ("common", "removed", "added"):
            name = f"pair-{i}/{role}"
            parts = []
            for region in getattr(diff, role)():
                # One region golf cannot make a part of, such as a mesh region with an inside-out
                # void, is left out of the drawing so that the rest of the report is kept.
                try:
                    parts.append(region.part())
                except golf_py.GolfError:
                    skipped += 1
            pair[role] = name if parts else None
            if parts:
                assembly = golf_py.Assembly(name)
                for part in parts:
                    assembly.place(part)
                overlays[name] = Overlay(assembly, model=keys[i + 1] if role == "added" else keys[i])
        totals = diff.totals()
        pair.update(
            method=diff.method(),
            fallback=diff.fallback(),
            deviation=diff.deviation(),
            ignored=diff.ignored(),
            skipped=skipped,
            totals={role: getattr(totals, role)() for role in ("common", "removed", "added", "net")},
        )
        pairs.append(pair)
    return Report(
        {"revision_slider": {"schema": 1, "created_at": int(time.time() * 1000), "stops": stops, "pairs": pairs}},
        overlays,
    )
