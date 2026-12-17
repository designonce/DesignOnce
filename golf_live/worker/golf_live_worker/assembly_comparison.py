# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Place requested material differences in both saved assembly contexts."""

import time
from contextlib import contextmanager
from contextvars import ContextVar
from itertools import product

import golf_py as g

from .report import Overlay, Report


_inputs = ContextVar("assembly_inputs", default=None)
_ROLES = ("removed", "added", "common")


def _ref(ref):
    return {"root": ref.root, "path": list(ref.path)}


def _matrix(location):
    rows = location.matrix()
    return [v for column in zip(*rows) for v in (*column, 0)] + [*location.position(), 1]


def _selection(use):
    # This is a PlacedPart from iter_placed_parts(). The iterator has already
    # resolved historical selectors and deduplicated bodies that merged.
    bodies = use.bodies
    if bodies is not None and not use.part.product_sheets() and not use.part.product_wireframes():
        if set(bodies) == set(use.part.product_bodies()):
            bodies = None
    return use.part.revision_id(), None if bodies is None else tuple(sorted(body.stable_id() for body in bodies))


def _state(use):
    return _selection(use), _matrix(use.location)


@contextmanager
def bind_inputs(displays, fingerprints, catalog):
    # The worker draws an extra root above the objects returned by a builder. Capture
    # its paths before running project code. An edited copy cannot stand in for it.
    roots = {}
    for name, display in displays.items():
        assemblies = {}
        for index, placement in enumerate(display.placements):
            if isinstance(placement.target, g.Assembly):
                assemblies[index] = (placement.target, {})
        if assemblies:
            for use in display.iter_placed_parts():
                if use.path[0] in assemblies:
                    _, rows = assemblies[use.path[0]]
                    rows[use.occurrence_ref.path[1:]] = (_ref(use.occurrence_ref), _state(use))
        roots[name] = list(assemblies.values())
    token = _inputs.set((roots, fingerprints, catalog))
    try:
        yield
    finally:
        _inputs.reset(token)


def _source(assembly, name, roots, fingerprints, catalog):
    selected = [rows for target, rows in roots.get(name, ()) if target is assembly]
    if len(selected) != 1 or not catalog.get(name):
        raise ValueError(f"Return the compared assembly as a display root of catalog input {name!r}")
    rows = selected[0]
    uses = {use.occurrence_ref.path: use for use in assembly.iter_placed_parts()}
    if rows.keys() != uses.keys() or any(rows[path][1] != _state(use) for path, use in uses.items()):
        raise ValueError(f"Assembly {name!r} changed since loading. Build the edited version before comparing.")
    source = {
        "input": name,
        "label": assembly.name or name,
        "artifact": catalog[name],
        "fingerprint": fingerprints[name],
    }
    return source, {path: row[0] for path, row in rows.items()}, uses


def _evidence(evidence):
    if evidence is None:
        return None
    return {
        "is_complete": evidence.complete,
        "faces_skipped": evidence.faces_skipped,
        "repairs": evidence.repairs,
        "warnings": list(evidence.warnings),
    }


class _Overlay:
    """Share definitions across placements, roles and views. Resolve all paths in one walk."""

    def __init__(self):
        self.geometry = g.Assembly("comparison")
        self.refs = []
        self.chord = 0.1

    def place(self, part, location, bodies):
        self.geometry.place(part, location=location, bodies=bodies)
        ref = {}
        self.refs.append(ref)
        return ref

    def finish(self, model):
        if not self.refs:
            return {}
        for use, ref in zip(self.geometry.iter_placed_parts(), self.refs, strict=True):
            ref.update(_ref(use.occurrence_ref))
        return {"comparison": Overlay(self.geometry, model, self.chord)}


def _view(overlay, delta, location, replaces):
    regions = {}
    for role in _ROLES:
        bodies = getattr(delta, role)
        regions[role] = [overlay.place(delta.part, location, bodies)] if bodies else []
    name = "comparison" if any(regions.values()) else None
    return {"overlay": name, "regions": regions, "replaces": replaces}


def _detail(row, before, after, frame, uses, refs, overlay, cache, ids, options):
    result = {
        "id": f"d{row.row}",
        "placements": ids,
        "status": "failed",
        "error": None,
        "method": None,
        "deviation": None,
        "fallback": None,
        "skipped": 0,
        "ignored": 0,
        "totals": None,
        "views": {},
    }
    if not row.before or not row.after:
        raise ValueError("A material comparison needs placements on both sides")
    old = [uses["before"][ref.path] for ref in row.before]
    new = [uses["after"][ref.path] for ref in row.after]
    if len(old) == len(new) == 1:
        if row.local is None:
            result["error"] = "Supply a local fit to compare these placements"
            return result
        key = (_selection(old[0]), _selection(new[0]), tuple(_matrix(row.local)))
        locations = {"before": old[0].location, "after": new[0].location * row.local.inverse()}
    else:
        if not row.confirmed:
            raise ValueError("Confirm the split or merge with a placement assignment before requesting details")
        key = row.row
        locations = {"before": g.Location.IDENTITY, "after": (row.group_transform or frame).inverse()}
    if key not in cache:
        try:
            cache[key] = row.diff(before, after, **options)
        except g.RefreshRequiredError:
            raise
        except g.GolfError as error:
            cache[key] = str(error)
    delta = cache[key]
    if isinstance(delta, str):
        result["error"] = delta
        return result
    return _material(result, overlay, delta, locations, refs, row)


def assembly_report(matches, before, after, details, inputs, chord=None, angle=15.0, method=None):
    """Prepare a report.

    Added placements use the nearest transformed match by after-world box centre.
    Ties use placement order. All other aligned_by values are null.
    """
    bindings = _inputs.get()
    if not bindings:
        raise ValueError("Run this report with golf analyse and two saved assembly inputs")
    if len(inputs) != 2 or inputs[0] == inputs[1]:
        raise ValueError("Specify two distinct analysis input names")
    roots, fingerprints, catalog_lookup = bindings
    catalog = catalog_lookup()
    frame = matches.frame.transform
    summary = {
        "schema": 2,
        "created_at": time.time_ns() // 1_000_000,
        "automatic": matches.automatic,
        "complete": matches.complete,
        "work": matches.work,
        "issues": list(matches.issues),
        "frame": {
            "source": "transform" if matches.frame.source == "explicit" else matches.frame.source,
            "after_to_before": _matrix(frame),
        },
        "import": {"before": _evidence(matches.before_import), "after": _evidence(matches.after_import)},
        "placements": [],
        "contexts": {},
        "details": [],
    }
    refs, uses = {}, {}
    for side, assembly, name in zip(("before", "after"), (before, after), inputs):
        summary[side], refs[side], uses[side] = _source(assembly, name, roots, fingerprints, catalog)
        summary["contexts"][side] = {"overlay": None, "placements": {}}

    def members(row):
        return {side: [refs[side][ref.path] for ref in getattr(row, side)] for side in ("before", "after")}

    summary["parts"] = [
        dict(
            members(row),
            id=row.row,
            status=row.status,
            shape=row.shape,
            geometry=row.geometry,
            underconstrained=row.underconstrained,
            reasons=row.reasons,
        )
        for row in matches.parts()
    ]
    summary["hypotheses"] = [dict(members(row), kind=row.kind, reasons=row.reasons) for row in matches.hypotheses()]
    summary["unmatched"] = [
        dict(
            side=row.side,
            kind=row.kind,
            reason=row.reason,
            occurrences=[refs[row.side][ref.path] for ref in row.occurrences],
        )
        for row in matches.unmatched()
        if row.kind != "unexamined"
    ]
    overlay = _Overlay()
    options = dict(chord=chord, angle=angle, method=method)
    cache = {}
    matched, added = [], []
    if details != "changed" and isinstance(details, str):
        raise ValueError("details must be placement matches or 'changed'")
    requested = None if details == "changed" else {item.row for item in details}
    for row in matches.placements():
        relationship = (
            "added"
            if not row.before
            else "removed"
            if not row.after
            else "split"
            if len(row.after) > 1
            else "merge"
            if len(row.before) > 1
            else "one_to_one"
        )
        after_to_before = None
        if row.before and row.after and not row.orientation_uncertain and not (row.part and row.part.underconstrained):
            if relationship == "one_to_one" and row.local is not None:
                old = uses["before"][row.before[0].path]
                new = uses["after"][row.after[0].path]
                after_to_before = old.location * row.local * new.location.inverse()
            elif relationship in ("split", "merge"):
                after_to_before = row.group_transform
        selected = (
            row.row in requested
            if requested is not None
            else (
                relationship == "one_to_one"
                and after_to_before is not None
                and row.part is not None
                and row.part.geometry == "changed"
            )
        )
        ids = []
        movement = (
            None
            if row.translation is None
            else {
                "translation": row.translation,
                "rotation": row.angle,
                "orientation_uncertain": row.orientation_uncertain,
            }
        )
        for left, right in product(row.before or (None,), row.after or (None,)):
            identifier = f"p{len(summary['placements'])}"
            ids.append(identifier)
            use = uses["after"][right.path] if right else uses["before"][left.path]
            label = use.part.name() or "Part"
            path = "/".join(str(index + 1) for index in use.path)
            summary["placements"].append(
                {
                    "label": f"{label} ({path})",
                    "definition": row.part.row if row.part else None,
                    "id": identifier,
                    "before": refs["before"][left.path] if left else None,
                    "after": refs["after"][right.path] if right else None,
                    "statuses": sorted(row.statuses),
                    "relationship": relationship,
                    "group": f"g{row.row}" if relationship in ("split", "merge") else None,
                    "confirmed": row.confirmed,
                    "movement": movement,
                    "after_to_before": _matrix(after_to_before) if after_to_before is not None else None,
                    "aligned_by": None,
                    "reasons": list(row.part.reasons) if row.part else [],
                    "detail": f"d{row.row}" if selected else None,
                }
            )
            if left and right and after_to_before is not None:
                matched.append((identifier, use.location.point(use.part.bounding_box().centre()), after_to_before))
            elif not left:
                added.append((summary["placements"][-1], use))
            elif not right:
                context = summary["contexts"]["after"]
                context["overlay"] = "comparison"
                context["placements"][identifier] = [
                    overlay.place(use.part, frame.inverse() * use.location, use.bodies)
                ]
        if selected:
            detail = _detail(row, before, after, frame, uses, refs, overlay, cache, ids, options)
            summary["details"].append(detail)
            if detail["error"]:
                summary["issues"].append(f"{detail['id']}: {detail['error']}")
            if detail["status"] == "mesh":
                summary["issues"].append(f"{detail['id']}: mesh approximation, deviation {detail['deviation']} mm")
    context = summary["contexts"]["before"]
    for placement, use in added:
        identifier = placement["id"]
        transform = frame
        if matched:
            centre = use.location.point(use.part.bounding_box().centre())
            aligned_by, _, transform = min(
                matched,
                key=lambda item: sum((a - b) ** 2 for a, b in zip(centre, item[1], strict=True)),
            )
            placement["aligned_by"] = aligned_by
            placement["after_to_before"] = _matrix(transform)
        context["overlay"] = "comparison"
        context["placements"][identifier] = [overlay.place(use.part, transform * use.location, use.bodies)]
    return Report({"assembly_comparison": summary}, overlay.finish(inputs[1]))


def _material(result, overlay, delta, locations, refs, row):
    regions = delta.regions
    result.update(
        unattributed=sum(region.unattributed for region in regions),
        unattributed_reasons=sorted({reason for region in regions for reason in region.unattributed_reasons}),
        status=delta.method,
        method=delta.method,
        fallback=delta.fallback,
        chord=delta.chord,
        deviation=delta.deviation,
        skipped=delta.unmaterialised,
        ignored=delta.ignored,
        totals={name: getattr(delta.totals(), name)() for name in (*_ROLES, "net")},
        volumes=delta.volumes,
        overlap=delta.overlap,
        balance=delta.balance,
    )
    if delta.unmaterialised:
        # Don't replace a complete placement with a partial one. The numerical
        # totals still include these regions and remain available in the report.
        result["error"] = f"Cannot display {delta.unmaterialised} material regions"
        return result
    overlay.chord = min(overlay.chord, delta.chord)
    for side, location in locations.items():
        replaces = [refs[side][ref.path] for ref in getattr(row, side)]
        result["views"][side] = _view(overlay, delta, location, replaces)
    return result
