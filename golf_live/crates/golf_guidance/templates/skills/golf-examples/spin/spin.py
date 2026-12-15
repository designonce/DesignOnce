# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Starter CAD spin for a part or an assembly, in two STEP revisions or one with separate build and analyse entries."""

from collections import Counter
from golf_py import GolfError, diff, import_step_file
import math
import re

before_file = "step/rev-a.step"  # None reviews after_file as it stands, with no earlier revision
after_file = "step/rev-b.step"
# What the page calls each revision, such as the drawing revisions "2023" and "Rev 008".
labels = {"before": "Rev A", "after": "Rev B"}
# Guess the user's aim from their request before the first page: the read ("DFMA", "Mechanical"
# or "Both"), their request or your inferred aim in said, and any answers already given, as
# {"question": ..., "answer": ...}. Do not ask first; prepare.py requires a nonempty brief.
brief = {"read": "Both", "said": "", "answers": []}
# The part under review in each file, by name; a name repeated in one file is "name", "name_2" and
# so on, in the file's order. None picks a file's only part.
review_part = {"before": None, "after": None}
# Earlier parts whose names changed, each with the later part it became; parts of the same name in
# both files are matched already. An earlier part matched to none is carried forward: kept as it
# was, checked for overlaps with the later parts and raised as a question. Match it to None once the
# engineer says it was removed.
matches = {}
spin_id = "spin-1"


def file_name(name):
    return re.sub(r"[^A-Za-z0-9._-]", "_", name).lower()


def named(parts):
    """Give each part a distinct page label, including when two names map to the same file."""
    found, files = {}, {"bodya", "bodyb", "delta", "assembly"}
    for part in parts:
        base = name = part.name() or "part"
        n = 1
        while not any(c.isalnum() for c in name) or file_name(name) in files:
            n += 1
            name = f"{base}_{n}"
        files.add(file_name(name))
        found[name] = part
    return found


def chosen(parts, name, file):
    if name is None and len(parts) == 1:
        return next(iter(parts))
    if name not in parts:
        raise ValueError(f"Set review_part to the part under review in {file}, one of: {', '.join(parts)}")
    return name


def named_part(part, name, colour=None):
    copy = part.fork()
    copy.set_name(name)
    if colour is not None:
        copy.set_colour(colour)
    return copy


def placed_parts(path):
    for occurrence in import_step_file(path).assembly.iter_placed_parts():
        part = occurrence.part.fork()
        part.move_by(occurrence.location)
        yield part


def build():
    after = named(placed_parts(after_file))
    before = named(placed_parts(before_file)) if before_file else {}
    kb = chosen(after, review_part["after"], after_file)
    ka = chosen(before, review_part["before"], before_file) if before_file else None
    unknown = [f"{n}: {m}" for n, m in matches.items() if n not in before or (m is not None and m not in after)]
    if unknown:
        raise ValueError(f"matches names parts the files do not have: {', '.join(unknown)}")
    paired = {**{name: name for name in before if name in after}, **matches}
    if before_file:
        if matches.get(ka, kb) != kb:
            raise ValueError(f"matches pairs {ka}, the part under review, with {matches[ka]}; review_part pairs it")
        paired[ka] = kb
    taken = Counter(m for m in paired.values() if m is not None)
    if any(n > 1 for n in taken.values()):
        raise ValueError(f"Each later part matches one earlier part: {', '.join(m for m, n in taken.items() if n > 1)}")
    b = after[kb]
    parts = {"bodyB": named_part(b, "bodyB", (0.27, 0.60, 0.73))}
    output_files = {"bodya", "bodyb", "assembly"}
    # Each revision's parts under the names the later revision shows them by. The part under review
    # is bodyB in both; a carried part is in both as the same part.
    revisions = {"after": {"bodyB": b}}
    for name, part in after.items():
        if name != kb:
            parts[name] = named_part(part, name)
            output_files.add(file_name(name))
            revisions["after"][name] = part
    if before_file:
        a = before[ka]
        parts["bodyA"] = named_part(a, "bodyA", (0.55, 0.57, 0.60))
        revisions = {"before": {"bodyB": a}, **revisions}
        for name, part in before.items():
            if name == ka or paired.get(name, "") is None:
                continue
            if name in paired:
                revisions["before"][paired[name]] = part
            else:
                base = carried = f"{name} ({labels['before']}, carried)"
                suffix = 1
                while file_name(carried) in output_files:
                    suffix += 1
                    carried = f"{base}_{suffix}"
                parts[carried] = named_part(part, carried, (0.71, 0.32, 0.32))
                output_files.add(file_name(carried))
                revisions["before"][carried] = revisions["after"][carried] = part
        a, b = parts["bodyA"], parts["bodyB"]
        changes = [
            {"change": str(m.change()), "before": m.faces(0), "after": m.faces(1)} for m in a.match_faces(b, 0.01)
        ]
        delta = diff(a, b)
        diff_name, suffix = "delta", 1
        while any(
            file_name(candidate) in output_files
            for candidate in [
                diff_name,
                *[
                    f"{diff_name}/{role}[{i}]"
                    for role in ("removed", "added", "common")
                    for i, _ in enumerate(getattr(delta, role)())
                ],
            ]
        ):
            suffix += 1
            diff_name = f"delta_{suffix}"
        compared = {"bodyA": a, "bodyB": b}
        region_faces = {}
        colours = {"removed": (0.86, 0.16, 0.14), "added": (0.18, 0.72, 0.26), "common": (0.62, 0.68, 0.75)}
        volumes = {role: [] for role in colours}
        region_names = []
        for role in volumes:
            for i, region in enumerate(getattr(delta, role)()):
                name = f"{diff_name}/{role}[{i}]"
                materialized = region.part_with_sources()
                parts[name] = named_part(materialized.part(), name, colours[role])
                region_faces[name] = diff_faces(parts[name], materialized.sources(), compared)
                volumes[role].append(region.volume())
                region_names.append(name)
        difference = {
            "name": diff_name,
            "parts": region_names,
            "volumes": volumes,
            "totals": {role: getattr(delta.totals(), role)() for role in ("common", "removed", "added", "net")},
            "deviation": delta.deviation(),
            "ignored": delta.ignored(),
            "method": delta.method(),
            "fallback": delta.fallback(),
            "summary": delta.summary(),
        }
    else:
        changes, region_faces, difference = [], {}, None
    clashes = []
    contacts = overlaps(revisions, parts, clashes, region_faces)
    later = revisions["after"]
    earlier = revisions.get("before", {})
    return {
        "parts": parts,
        "difference": difference,
        "changes": changes,
        "region_faces": region_faces,
        "contacts": contacts,
        "clashes": clashes,
        "after_names": list(later),
        "part_name": kb,
        "downloads": {"before": str(before_file), "after": str(after_file)}
        if before_file
        else {"after": str(after_file)},
        "carried": [k for k in later if k != "bodyB" and earlier.get(k) is later[k]],
        "not_checked": [k for k in later if k != "bodyB" and k in earlier and earlier[k] is not later[k]],
    }


def record_key(entity):
    """Encode a selected entity for the page's transfer file."""
    return entity.debug_record_key().text()


def diff_faces(region_part, sources, parts, tolerance=1e-3):
    """Map the region's displayed faces to tracked faces of the revision parts."""
    if sources:
        return {
            record_key(face): {key: row.sources(i) for i, key in enumerate(parts) if row.sources(i)}
            for row in sources
            for face in row.face().resolve(region_part)
        }
    candidates = {key: [(f, f.kind(part), f.bounding_box(part)) for f in part.faces()] for key, part in parts.items()}
    found = {}
    for face in region_part.faces():
        p = face.closest_point(region_part, face.centre(region_part))
        on = {}
        for key, listed in candidates.items():
            for candidate, kind, box in listed:
                near = all(box.min()[k] - tolerance <= p[k] <= box.max()[k] + tolerance for k in range(3))
                if (
                    kind == face.kind(region_part)
                    and near
                    and math.dist(candidate.closest_point(parts[key], p), p) < tolerance
                ):
                    on[key] = [candidate]
                    break
        if on:
            found[record_key(face)] = on
    return found


def page_diff_faces(regions):
    """Encode the revision faces while constructing the page payload."""
    return {
        name: {
            key: {part: [record_key(face) for face in faces] for part, faces in matches.items()}
            for key, matches in region.items()
        }
        for name, region in regions.items()
    }


def volume(*regions):
    """A `volume` visual: the whole of each region named, of a diff ("delta/added[0]") or a clash
    named "clash[0]", highlighted as one region."""
    return {"kind": "volume", "regions": list(regions)}


def measured(part, faces, field):
    """A `measure` visual carrying the value golf measures in this run, which the page shows at once."""
    report = part.measure(faces)
    found = report.pairs()[0].measurements() if len(faces) == 2 else report.items()[0].measurements()
    name = field[0].upper() + field[1:]
    m = next(m for m in found if str(m.field()).split(".")[-1] == name and m.value() is not None)
    record_keys = [record_key(face) for face in faces]
    return {"kind": "measure", "faces": record_keys, "field": field, "value": m.value(), "unit": m.unit()}


def edge_line(part, edges, label, samples=24):
    """An `edge` visual: each edge as a line of `samples` points along it, labelled `label`."""
    return {
        "kind": "edge",
        "label": label,
        "paths": [[list(edge.point_at(part, i / (samples - 1))) for i in range(samples)] for edge in edges],
    }


def axis_lines(part, faces, label):
    """An `axis` visual: each round face's axis, drawn along the face's length, labelled `label`."""
    axes = []
    for face in faces:
        axis = face.axis(part)
        origin, direction = axis.origin(), axis.direction()
        low, high = face.extent_along(part, axis)
        ends = [[o + t * d for o, d in zip(origin, direction)] for t in (low, high)]
        axes.append({"from": ends[0], "to": ends[1], "label": label})
    return {"kind": "axis", "axes": axes}


def face_info(part):
    """Each face's kind, area and radius, which the page uses to name a face the user comments on."""
    info = {}
    for face in part.faces():
        entry = {"kind": str(face.kind(part)).split(".")[-1], "area": round(face.area(part), 3)}
        if face.radius(part) is not None:
            entry["radius"] = round(face.radius(part), 3)
        info[record_key(face)] = entry
    return info


def walls(part, selected_faces, reach):
    """The thinnest wall at each selected face, up to `reach` mm: `{face: [thickness, opposite
    face]}`, measured from the face's centre and the middle of each of its edges to the nearest
    point, straight through the material, of a face that shares no edge with it and faces the other
    way; a face with none is left out."""
    faces = part.faces()
    boxes = {face: (face.bounding_box(part).min(), face.bounding_box(part).max()) for face in faces}
    edges = {face: face.edges(part) for face in faces}
    adjacent = {face: set(edges[face]) for face in faces}
    found = {}
    for face in selected_faces:
        low, high = boxes[face]
        near = [
            other
            for other, (glow, ghigh) in boxes.items()
            if other != face
            and not adjacent[face] & adjacent[other]
            and all(glow[k] <= high[k] + reach and ghigh[k] >= low[k] - reach for k in range(3))
        ]
        for p in [face.closest_point(part, face.centre(part)), *(edge.point_at(part, 0.5) for edge in edges[face])]:
            try:
                n = face.normal_at(part, p)
            except GolfError:  # a point with no normal, such as a cone's tip
                continue
            for other in near:
                q = other.closest_point(part, p)
                step = [y - x for x, y in zip(p, q)]
                t = math.sqrt(sum(s * s for s in step))
                if t <= 1e-6 or t > reach or (face in found and t >= found[face][0]):
                    continue
                if -sum(s * z for s, z in zip(step, n)) / t < 0.9:
                    continue
                try:
                    facing = sum(x * y for x, y in zip(n, other.normal_at(part, q)))
                except GolfError:
                    continue
                if facing < -0.5:
                    found[face] = [t, other]
    return found


def neighbours(part):
    """For each face, the faces that share an edge with it and the face itself."""
    faces = {face: face.edges(part) for face in part.faces()}
    by_edge = {}
    for fid, edges in faces.items():
        for e in edges:
            by_edge.setdefault(e, set()).add(fid)
    return {fid: {fid}.union(*(by_edge[e] for e in edges)) for fid, edges in faces.items()}


def bores(part):
    """The part's bores: concave cylinders, coaxial ones of one radius together, that go at least
    three quarters of the way round, each `[radius, faces]`."""
    found = []
    for face in part.faces():
        if str(face.kind(part)).endswith("Cylinder") and str(face.curvature(part)).endswith("Concave"):
            same = (b for b in found if abs(b[0] - face.radius(part)) < 1e-6 and b[1][0].is_coaxial(part, face))
            bore = next(same, None)
            if bore:
                bore[1].append(face)
            else:
                found.append([face.radius(part), [face]])
    return [b for b in found if sum(face.angular_range(part) or 0 for face in b[1]) >= 270]


def extent(part, faces, axis):
    """How far the faces reach along `axis`, `[lowest, highest]`."""
    spans = [face.extent_along(part, axis) for face in faces]
    return [min(s[0] for s in spans), max(s[1] for s in spans)]


def sweep(parts, d, name, faces, changes, model, reach=10.0):
    """The checks prepare.py requires and lists in the coverage. `parts` is {"bodyA": a, "bodyB": b},
    before then after, or {"bodyB": b} for one file reviewed as it stands; `d` their diff shown as
    `name` (None for one file), `faces` its `diff_faces` and `changes` the face changes.
    `revisions` holds each revision's parts as above, every pair of which is checked for overlaps.
    Each entry needs an item that raises it or a note in `notes`: a change, which is a diff region
    with the changed faces that touch it or a group of touching changed faces on no region, with
    the thinnest wall at its later faces within `reach` mm; a changed bore; an overlap; or, for one
    file, each part's thinnest wall."""
    later = {key: model["parts"][key] for key in model["after_names"]}
    if d is not None:
        entries = changed_entries(parts, d, name, faces, changes, reach)
    else:
        entries = []
        for key, part in later.items():
            found = walls(part, part.faces(), reach)
            if found:
                face, (thickness, opposite) = min(found.items(), key=lambda x: x[1][0])
                entries.append(
                    {
                        "id": ("wall", key),
                        "check": "walls",
                        "what": f"thinnest wall of {key}",
                        "wall": [thickness, record_key(face), record_key(opposite)],
                        "faces": {key: [record_key(face), record_key(opposite)]},
                    }
                )
    entries += model["contacts"]
    others = [key for key in later if key != "bodyB"]
    return {
        "checks": ["changes", "walls", "holes", *(["contacts"] if others else [])],
        "reach": reach,
        "revisions": 2 if d is not None else 1,
        "bores": len(bores(parts["bodyB"])) if d is not None else sum(len(bores(p)) for p in later.values()),
        "parts": list(later),
        "carried": model["carried"],
        # Only the part under review is diffed; reread objects do not prove an unchanged shape.
        "notChecked": model["not_checked"],
        "entries": entries,
        "notes": [],
    }


def overlaps(revisions, geometry, evidence, reserved):
    """Each pair of parts that overlap in either revision, new, in both revisions or gone, with the
    volume and its uncertainty in each, and the allocated name of its shown later clash. A pair of
    the same objects in both revisions is checked once."""
    names = list(dict.fromkeys(name for parts in revisions.values() for name in parts))
    found, pair_names = {}, {}
    files = {file_name(n) for n in [*names, *reserved, "bodyA", "bodyB", "delta", "assembly"]}

    def overlap(p, q):
        key = (id(p), id(q))
        if key not in found:
            pbox, qbox = p.bounding_box(), q.bounding_box()
            apart = any(pbox.min()[k] > qbox.max()[k] or qbox.min()[k] > pbox.max()[k] for k in range(3))
            clash = None if apart else p.overlap(q)
            found[key] = clash if clash and clash.regions() else None
        return found[key]

    entries = []
    for i, p in enumerate(names):
        for q in names[i + 1 :]:
            state, clashes = {}, {}
            for revision, parts in revisions.items():
                if p in parts and q in parts:
                    clashes[revision] = overlap(parts[p], parts[q])
                    c = clashes[revision]
                    state[revision] = {"volume": c.volume(), "uncertainty": c.uncertainty()} if c else None
            if not any(state.values()):
                continue
            if clashes.get("after"):
                base = shown = f"clash-{p}-{q}"
                suffix = 1
                while any(
                    file_name(candidate) in files
                    for candidate in [shown, *[f"{shown}[{i}]" for i, _ in enumerate(clashes["after"].regions())]]
                ):
                    suffix += 1
                    shown = f"{base}_{suffix}"
                clash = clashes["after"]
                regions = []
                for index, region in enumerate(clash.regions()):
                    label = f"{shown}[{index}]"
                    geometry[label] = named_part(region.part(), label)
                    regions.append(label)
                evidence.append(
                    {
                        "name": shown,
                        "parts": regions,
                        "volume": clash.volume(),
                        "uncertainty": clash.uncertainty(),
                        "method": clash.method(),
                    }
                )
                pair_names[(p, q)] = shown
                files.update(
                    file_name(candidate)
                    for candidate in [shown, *[f"{shown}[{i}]" for i, _ in enumerate(clashes["after"].regions())]]
                )
            shown = pair_names.get((p, q))
            was, now = state.get("before"), state.get("after")
            status = (
                ""
                if "before" not in revisions
                else ", in both revisions"
                if was and now
                else ", new"
                if now
                else ", gone"
            )
            entries.append(
                {
                    "id": ("contact", p, q),
                    "check": "contacts",
                    "what": f"overlap between {p} and {q}{status}",
                    "between": [p, q],
                    "clash": shown,
                    **state,
                }
            )
    return entries


def changed_entries(parts, d, name, faces, changes, reach):
    """The sweep's entries for each change, with its thinnest wall, and each changed bore."""
    (ka, a), (kb, b) = parts.items()
    pieces = []
    for role in ("removed", "added"):
        for i, volume in enumerate(d["volumes"][role]):
            if volume > 0:  # a mesh sliver can enclose nothing
                rid = f"{name}/{role}[{i}]"
                on = {key: {f for lies in faces.get(rid, {}).values() for f in lies.get(key, [])} for key in parts}
                pieces.append({"regions": [rid], "what": [f"{role} region"], "volume": volume, "faces": on})
    changed = {ka: set(), kb: set()}
    for c in changes:
        kind = c["change"].split(".")[-1]
        if kind in {"Added", "Removed", "Reshaped"}:
            on = {ka: set(c["before"]), kb: set(c["after"])}
            pieces.append({"regions": [], "what": [f"{kind.lower()} face"], "volume": 0, "faces": on})
            for key in parts:
                changed[key] |= on[key]
    near = {key: neighbours(part) for key, part in parts.items()}

    def touching(piece, other):
        reached = {k: set().union(*(near[k][f] for f in piece["faces"][k] & changed[k])) & changed[k] for k in parts}
        return any(reached[k] & other["faces"][k] for k in parts)

    def merge(into, piece):
        for key in ("regions", "what"):
            into[key] += piece[key]
        into["volume"] += piece["volume"]
        for k in parts:
            into["faces"][k] |= piece["faces"][k]

    regions = sorted((p for p in pieces if p["regions"]), key=lambda p: -p["volume"])
    loose = []
    for piece in (p for p in pieces if not p["regions"]):
        for joined in [g for g in loose if touching(piece, g)]:
            loose.remove(joined)
            merge(piece, joined)
        loose.append(piece)
    groups = list(regions)
    for piece in loose:
        home = next((r for r in regions if touching(piece, r)), None)
        if home:
            merge(home, piece)
        else:
            groups.append(piece)
    entries = []
    for g in sorted(groups, key=lambda g: -g["volume"]):
        what = ", ".join(f"{n} {w}{'s' * (n > 1)}" for w, n in sorted(Counter(g["what"]).items()))
        key = kb if g["faces"][kb] else ka
        entries.append(
            {
                "id": ("region", g["regions"][0])
                if g["regions"]
                else ("face", key, min(record_key(face) for face in g["faces"][key])),
                "check": "changes",
                "what": what,
                "regions": g["regions"],
                "volume": g["volume"],
                "faces": {k: sorted(g["faces"][k], key=record_key) for k in parts},
            }
        )
    selected = sorted({f for e in entries for f in e["faces"][kb]}, key=record_key)
    thinnest = walls(b, selected, reach)
    for entry in entries:
        at = [[thinnest[f][0], record_key(f), record_key(thinnest[f][1])] for f in entry["faces"][kb] if f in thinnest]
        entry["wall"] = min(at, default=None)
        entry["faces"] = {key: [record_key(face) for face in faces] for key, faces in entry["faces"].items()}
    before, after = bores(a), bores(b)
    for radius, faces in after:
        old = [o for o in before if o[1][0].is_coaxial(a, faces[0], b)]
        same = next((o for o in old if abs(o[0] - radius) < 1e-6), None)
        axis = faces[0].axis(b)
        if same and all(abs(x - y) < 1e-3 for x, y in zip(extent(a, same[1], axis), extent(b, faces, axis))):
            continue
        what = "bore of a new length" if same else "resized bore" if old else "added bore"
        entries.append(
            {
                "id": ("bore", kb, record_key(faces[0])),
                "check": "holes",
                "what": what,
                "radius": radius,
                "faces": {kb: [record_key(face) for face in faces]},
            }
        )
    for radius, faces in before:
        if not any(n[1][0].is_coaxial(b, faces[0], a) for n in after):
            entries.append(
                {
                    "id": ("bore", ka, record_key(faces[0])),
                    "check": "holes",
                    "what": "removed bore",
                    "radius": radius,
                    "faces": {ka: [record_key(face) for face in faces]},
                }
            )
    return entries


def carried_question(name, entries):
    """An opening question for a part carried forward, on its overlap with the later parts if any."""
    base = name.removesuffix(f" ({labels['before']}, carried)")
    # A name in the sentence must keep it one question without digits.
    what = f"The {base}" if re.fullmatch(r"[A-Za-z][A-Za-z _-]{0,38}", base) else "One part"
    clash = next((e for e in entries if e["check"] == "contacts" and name in e["between"] and e["clash"]), None)
    return {
        "kind": "question",
        "text": f"{what} is not in the new export, "
        + ("and the earlier one overlaps the new design" if clash else "so I kept the earlier one in place")
        + "; is it still used, recut or removed?",
        "label": f"carried {base}",
        "part": name,
        "faces": [],
        "visual": {"kind": "clash", "name": clash["clash"], "between": clash["between"]}
        if clash
        else {"kind": "ghost", "part": name, "faces": []},
    }


# A finding about a hole draws its axis: `"visual": axis_lines(part, <the hole's round faces>, "drill
# exit")`. One about a sharp edge draws it: `"visual": edge_line(part, <the edges>, "knife-edge lip")`.
# Either can carry a `measure` (as a measure visual) to show its value beside the line.
#
# The pool: one item per question or finding, listed on the page from the start. Infer the aim
# from the request without asking first; the pool asks about what the model shows. Add findings and
# questions in later updates after the first diff page. A sentence is one question on one
# line, first person, ends with "?", and has no digits and no commentary ("Good", "No problem");
# numbers go in a measure visual. The user answers each in its thread on the page.
def analyse(model):
    parts = model["parts"]
    a, b = parts.get("bodyA"), parts["bodyB"]
    delta = model["difference"]
    diff_name = delta["name"] if delta else None
    kb = model["part_name"]
    pool = [
        {
            "id": "mates",
            "kind": "question",
            "sentence": "What bolts to this part or sits in it, and can you send me those models?",
            "label": "mates",
            "visual": {"kind": "light"},
        },
    ]
    compared = {"bodyB": b} if a is None else {"bodyA": a, "bodyB": b}
    region_faces = model["region_faces"]
    # The checks every review makes: prepare.py refuses an entry that no item raises or note explains.
    swept = sweep(compared, delta, diff_name, region_faces, model["changes"], model)
    for n, name in enumerate(swept["carried"]):
        question = carried_question(name, swept["entries"])
        pool.append({"id": f"carried-{n + 1}", "sentence": question.pop("text"), **question})
    for item in pool:
        item.setdefault("part", "bodyB")
        item.setdefault("faces", [])
        if not item["sentence"].endswith("?") or re.search(r"\d", item["sentence"]):
            raise ValueError(f"{item['id']}: a sentence ends with '?' and has no digits")

    data = {
        "id": spin_id,
        "title": "Revision spin" if a is not None else "Part spin",
        "about": f"{kb}, {labels['after']} against {labels['before']}" if a is not None else f"{kb}, as it stands",
        # The part's name for the assembly tree, whose one row holds both revisions and the diff.
        "partName": kb,
        "parts": {"after": "bodyB"} if a is None else {"before": "bodyA", "after": "bodyB"},
        "labels": labels,
        "brief": brief,
        **({} if delta is None else {"diff": {"name": diff_name, "faces": page_diff_faces(region_faces)}}),
        "downloads": model["downloads"],
        "faceInfo": {
            **({} if a is None else {"bodyA": face_info(a)}),
            **{name: face_info(part) for name, part in ((key, parts[key]) for key in model["after_names"])},
        },
        "sweep": swept,
        "pool": pool,
        "coverage": {
            "checked": [
                "STEP import and solid validation"
                + ("" if delta is None else ", golf volume diff and face correspondence")
            ],
            "notChecked": ["Material and process suitability", "Mating parts and fits", "Loads and stiffness"],
        },
        "proposals": [],
    }
    evidence = {
        "parts": [{"name": name, "metrics": {"volume": part.volume()}} for name, part in parts.items()],
        "diffs": [delta] if delta else [],
        "clashes": model["clashes"],
    }
    return {"page": data, "evidence": evidence}
