# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Assemble a review or CAD spin page from a golf bundle; run from the golf project root."""

import argparse
import base64
import binascii
from bundle import load_bundle
import hashlib
import html
import json
import os
from pathlib import Path
import re
import shutil
import stat
import sys
import time

# The most a database document may hold, with room for its id and fields: a bound this page keeps,
# not a documented host limit.
MAX_DOCUMENT_BYTES = 7 * 1024
WORKFLOWS = {"review", "spin"}
SPIN_SENTENCE_CHARS = 160
WORKFLOW_ITEMS = ["questions", "findings", "pool", "proposals"]
MOST_FACES = 10
VISUALS = {"light", "ghost", "diff", "section", "measure", "thickness", "group", "edge", "axis", "clash", "volume"}
# A spin sentence asks the next thing only, with none of these openings.
COMMENTARY = re.compile(
    r"^\s*(good|great|nice|perfect|excellent|ok|okay|alright|right|sure|thanks|thank you|got it|understood|noted|fair|fair enough|cool|no problem|no worries|makes sense|that makes sense|that matches|i see|interesting|agreed|yes|no|so|well|ah|oh)\b"
    r"|\b(matches my read|no problem|no worries|thanks for|good point|fair enough|as you said|as expected|sounds good|makes sense|glad to)\b",
    re.I,
)


def check_review(data):
    ids = [item["id"] for item in [*data["questions"], *data["findings"]]]
    if len(ids) != len(set(ids)):
        raise ValueError("Question and finding ids must be unique")
    if len(data["questions"]) > 8:
        raise ValueError("Keep at most eight opening questions")
    for item in data["findings"]:
        if item.get("tier") not in {"stop", "mention"} or not item.get("settle"):
            raise ValueError(f"Finding {item['id']} needs a tier (stop or mention) and a settle question")
    for item in [*data["questions"], *data["findings"]]:
        check_choices(item)
    check_visuals([*data["questions"], *data["findings"]])


def is_point(value):
    return isinstance(value, list) and len(value) == 3


def check_visuals(items):
    """Fails on an item without its part or with a visual the page cannot draw, and warns about an
    item that lights many faces."""
    for item in items:
        if not isinstance(item.get("part"), str) or not item["part"]:
            raise ValueError(f"{item['id']}: an item needs the `part` it is about, a part this run shows")
        visual = item.get("visual", {"kind": "light"})
        kind = visual.get("kind")
        if kind not in VISUALS:
            raise ValueError(f"{item['id']}: visual kind is one of {sorted(VISUALS)}")
        if kind == "edge" and (
            not visual.get("label")
            or not visual.get("paths")
            or any(len(path) < 2 or not all(map(is_point, path)) for path in visual["paths"])
        ):
            raise ValueError(f"{item['id']}: an edge visual needs a label and paths of two or more points")
        if kind == "axis" and (
            not visual.get("axes")
            or any(
                not is_point(a.get("from")) or not is_point(a.get("to")) or not a.get("label") for a in visual["axes"]
            )
        ):
            raise ValueError(f"{item['id']}: an axis visual needs axes, each with from, to and a label")
        if kind == "volume" and (not visual.get("regions") or not all(isinstance(r, str) for r in visual["regions"])):
            raise ValueError(f"{item['id']}: a volume visual needs the names of the regions it lights")
        if kind == "clash" and (not visual.get("name") or not visual.get("between")):
            raise ValueError(
                f"{item['id']}: a clash visual needs the name it was shown under and the parts it is between"
            )
        measure = visual if kind == "measure" else visual.get("measure") if kind in {"edge", "axis"} else None
        if measure and (not 1 <= len(measure.get("faces", [])) <= 2 or not measure.get("field")):
            raise ValueError(
                f"{item['id']}: a measure visual, or a visual's measure, needs one or two faces and a field"
            )
        faces = {
            *item.get("faces", []),
            *visual.get("faces", []),
            *(face for group in visual.get("groups", []) for face in group.get("faces", [])),
        }
        if len(faces) > MOST_FACES:
            print(
                f"warning: {item['id']} lights {len(faces)} faces; more than {MOST_FACES} is hard to read on the model",
                file=sys.stderr,
            )


def check_spin(data):
    pool = data["pool"]
    ids = [item["id"] for item in pool]
    bad = [i for i in ids if not isinstance(i, str) or not re.fullmatch(r"[A-Za-z0-9_.~:@+-]+", i)]
    if bad:
        raise ValueError(f"Pool ids are letters, digits and _ . ~ : @ + -: {', '.join(map(str, bad))}")
    if not pool or len(ids) != len(set(ids)):
        raise ValueError("The pool needs items with unique ids")
    read = data["brief"]["read"]
    if not any(read == "Both" or not item.get("reads") or read in item["reads"] for item in pool):
        raise ValueError(f"No pool item is for the {read} read the user chose; add some or ask again")
    for item in pool:
        sentence = item.get("sentence", "")
        if (
            not sentence.endswith("?")
            or re.search(r"\d", sentence)
            or "\n" in sentence
            or len(sentence) >= SPIN_SENTENCE_CHARS
            or re.search(r"[.!?]\s+\S", sentence[:-1])
            or COMMENTARY.search(sentence)
        ):
            raise ValueError(
                f"Pool item {item['id']}: a sentence is one question on one line under {SPIN_SENTENCE_CHARS} "
                "characters, ends with '?', has no digits, and asks without commentary"
            )
        if item.get("kind") not in {"question", "finding"}:
            raise ValueError(f"Pool item {item['id']}: kind is question or finding")
    check_visuals(pool)
    if not data.get("faceInfo"):
        print(
            "warning: no faceInfo, so a comment window names a face only by its revision; spin.py's face_info writes it",
            file=sys.stderr,
        )
    for raised in data.get("threads", []):
        if raised.get("item") not in ids or not raised.get("text"):
            raise ValueError("A thread the agent raises names a pool item and has its first message, `text`")
    for proposal in data.get("proposals", []):
        if proposal.get("finding") not in ids:
            raise ValueError(f"Proposal {proposal.get('id')} names no pool item")


def check_choices(item):
    """Fails on answer `choices` the turn cannot offer: two to four, each a label or {label, means}."""
    choices = item.get("choices")
    if choices is None:
        return
    labels = [c if isinstance(c, str) else c.get("label") if isinstance(c, dict) else None for c in choices]
    if (
        not 2 <= len(choices) <= 4
        or not all(isinstance(label, str) and label.strip() for label in labels)
        or len(set(labels)) != len(labels)
        or any(isinstance(c, dict) and c.get("means") not in {None, "yes", "no"} for c in choices)
    ):
        raise ValueError(
            f"Item {item['id']}: choices are two to four different labels, each a string or "
            '{"label": ..., "means": "yes" or "no"}'
        )
    if item.get("input") == "text":
        raise ValueError(
            f'Item {item["id"]}: a turn with `choices` offers them in place of a text answer; drop "input"'
        )


READS = ["DFMA", "Mechanical", "Both"]


def check_brief(data):
    """Fails on a page without the brief: the user's aim inferred from their request."""
    brief = data.get("brief")
    if (
        not isinstance(brief, dict)
        or brief.get("read") not in READS
        or not isinstance(brief.get("said"), str)
        or not brief["said"].strip()
        or not isinstance(brief.get("answers", []), list)
        or not all(
            isinstance(a, dict)
            and all(isinstance(a.get(key), str) and a[key].strip() for key in ["question", "answer"])
            for a in brief.get("answers", [])
        )
    ):
        raise ValueError(
            "Write your guess of the user's aim from their request in "
            f'`brief`: {{"read": one of {READS}, "said": their request or your inferred aim, '
            '"answers": [{"question": ..., "answer": ...}]}; do not ask before making the page'
        )


def check_labels(data):
    """Fails on revision `labels` that are not two short names."""
    labels = data.get("labels")
    if labels is None:
        return
    if set(labels) - {"before", "after"} or not all(
        isinstance(v, str) and 0 < len(v.strip()) <= 24 for v in labels.values()
    ):
        raise ValueError('labels are {"before": ..., "after": ...}, each a name of at most 24 characters')


def raised_threads(data):
    """The seed writes of the threads a spin's agent raises from the start: each an `agent` thread
    about a pool item, with the agent's first message."""
    at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    items = {item["id"]: item for item in data.get("pool", [])}
    writes = []
    for raised in data.get("threads", []):
        item = items[raised["item"]]
        thread = f"agent-{data['id']}-{raised['item']}"
        writes += [
            {
                "path": f"threads/{thread}",
                "data": {
                    "kind": "agent",
                    "item": raised["item"],
                    "title": raised.get("title") or item.get("label") or raised["item"],
                    "titleBy": "claude",
                    "anchor": {
                        "part": item.get("part"),
                        "face": item.get("anchor") or (item.get("faces") or [None])[0],
                    },
                    "faces": [{"part": item.get("part"), "face": f} for f in item.get("faces", [])],
                    "openedAt": at,
                    "openedBy": "claude",
                },
            },
            {
                "path": f"threads/{thread}/entries/001",
                "data": {"n": 1, "by": "claude", "at": at, "text": raised["text"], "faces": []},
            },
        ]
    return writes


def check_parts(data, model_parts: set[str], run):
    """Fails on a part the page names but the saved model lacks, before anything is published."""
    check_labels(data)
    if "diff" in data and not {"before", "after"} <= set(data.get("parts", {})):
        raise ValueError("A diff needs parts.before and parts.after")
    items = [item for key in WORKFLOW_ITEMS for item in data.get(key, [])]
    clashes = [item.get("visual", {}) for item in items if item.get("visual", {}).get("kind") == "clash"]
    named = [
        *data.get("parts", {}).values(),
        *(item["part"] for item in items if item.get("part")),
        *(item["visual"]["part"] for item in items if item.get("visual", {}).get("part")),
        *(m["part"] for item in items if (m := item.get("visual", {}).get("measure") or {}).get("part")),
        *(part for visual in clashes for part in visual.get("between", [])),
        *(region for item in items for region in item.get("visual", {}).get("regions", [])),
        # The page's tree shows a clash while either part it is between does.
        *(part for entry in data.get("sweep", {}).get("entries", []) for part in entry.get("between", [])),
        *(part for entry in data.get("sweep", {}).get("entries", []) for part in entry.get("faces", {})),
        *(region for entry in data.get("sweep", {}).get("entries", []) for region in entry.get("regions", [])),
        *data.get("sweep", {}).get("parts", []),
        *data.get("sweep", {}).get("carried", []),
        *data.get("sweep", {}).get("notChecked", []),
    ]
    missing = sorted(set(named) - model_parts)
    if missing:
        raise ValueError(f"Bundle needs every part the page names; missing: {', '.join(missing)}")
    for visual in clashes:
        if not any(part.startswith(f"{visual['name']}[") for part in model_parts):
            raise ValueError(
                f'Bundle needs the clash {visual["name"]}: show(a.overlap(b), "{visual["name"]}") draws its regions'
            )
        if visual["name"] not in {clash["name"] for clash in run.get("clashes", [])}:
            raise ValueError(f"The clash {visual['name']} must be shown by this golf run")


def diff_data(data, run, model_parts: set[str]):
    native = next((item for item in run.get("diffs", []) if item["name"] == data["diff"]["name"]), None)
    if native is None:
        raise ValueError("The diff must be shown by this golf run")
    data["diff"].update({key: native[key] for key in ["method", "fallback", "summary"]})
    region_names = native["parts"]
    data["diff"]["regions"] = {
        role: [name for name in region_names if name.startswith(f"{native['name']}/{role}[")]
        for role in ["added", "removed", "common"]
    }
    if not set(region_names).issubset(model_parts):
        raise ValueError("Bundle needs every diff region the page draws")
    # The exact volumes of the two revisions, beside the regions' totals, which the mesh method
    # only approximates.
    volumes = {
        part["name"]: part.get("metrics", {}).get("volume")
        for part in run.get("parts", [])
        if part.get("name") in {data["parts"]["before"], data["parts"]["after"]}
    }
    before, after = volumes.get(data["parts"]["before"]), volumes.get(data["parts"]["after"])
    if before is not None and after is not None:
        data["diff"]["volumes"] = {"before": before, "after": after, "net": after - before}
    totals = {
        role: float(found.group(1))
        for role in ["added", "removed"]
        if (found := re.search(rf"^{role}: \d+ regions?, volume ([-0-9.e]+)", native["summary"], re.M))
    }
    if len(totals) == 2:
        data["diff"]["meshNet"] = totals["added"] - totals["removed"]
    mesh = re.search(r"the meshes within ([-0-9.e]+) of the faces; (\d+) removed", native["summary"])
    if mesh:
        data["diff"]["deviation"], data["diff"]["ignored"] = float(mesh.group(1)), int(mesh.group(2))


def raises(item, entry):
    """Whether `item` raises a sweep entry: it lights one of the entry's faces, names one of its
    regions in a `volume` visual, or draws its clash or the part it overlaps."""
    visual = item.get("visual", {})
    part = visual.get("part") or item.get("part")
    measure = visual.get("measure") or {}
    lit = (
        {(item.get("part"), face) for face in item.get("faces", [])}
        | {
            (part, face)
            for face in [
                *visual.get("faces", []),
                *(f for group in visual.get("groups", []) for f in group.get("faces", [])),
            ]
        }
        # An edge or axis visual's measure lights its faces too.
        | {(measure.get("part") or part, face) for face in measure.get("faces", [])}
    )
    regions = visual.get("regions", [])
    on = {(key, face) for key, faces in entry.get("faces", {}).items() for face in faces}
    if lit & on or set(entry.get("regions", [])) & set(regions):
        return True
    if entry["check"] != "contacts":
        return False
    # The part under review is in most items, so an item about it alone raises none of its overlaps.
    clash = entry.get("clash")
    others = set(entry["between"]) - {"bodyB"} or set(entry["between"])
    return (
        clash is not None and (visual.get("name") == clash or any(r.startswith(f"{clash}[") for r in regions))
    ) or bool(others & {item.get("part"), visual.get("part")})


def count(n, thing):
    return f"{n} {thing}{'' if n == 1 else 's'}"


SWEEP_CHECKS = ["changes", "walls", "holes", "contacts"]


def sweep_id(value):
    sizes = {"region": 2, "wall": 2, "face": 3, "bore": 3, "contact": 3}
    if (
        not isinstance(value, (list, tuple))
        or not value
        or not all(isinstance(v, str) and v for v in value)
        or len(value) != sizes.get(value[0])
    ):
        raise ValueError(
            "Sweep entry ids are tuples: region/name, wall/part, face/part/face, bore/part/face or contact/part/part"
        )
    return tuple(value)


def check_sweep(data, run):
    """Fails on a page without the starter's sweep, or with an entry no item raises and no note
    explains, `notes` being `[{"entries": [ids], "note": why they need no item}]`; then puts each
    sweep's coverage line first in the coverage."""
    sweep = data.get("sweep")
    if not isinstance(sweep, dict) or not {"checks", "entries", "reach"} <= set(sweep):
        raise ValueError("Keep the starter's sweep in the page data: its checks are required")
    if not {"changes", "walls", "holes"} <= set(sweep["checks"]) or set(sweep["checks"]) - set(SWEEP_CHECKS):
        raise ValueError(
            f"The sweep's checks are changes, walls and holes, and contacts with other parts; not {sweep['checks']}"
        )
    entries = sweep["entries"]
    ids = [sweep_id(entry.get("id")) for entry in entries]
    if len(ids) != len(set(ids)):
        raise ValueError("Sweep entry ids must be unique")
    if len(sweep["checks"]) != len(set(sweep["checks"])):
        raise ValueError("Sweep checks must be unique")
    regions = {name for diff in run.get("diffs", []) for name in diff.get("parts", [])}
    clashes = {clash["name"]: clash for clash in run.get("clashes", [])}
    kinds = {"changes": {"region", "face"}, "walls": {"wall"}, "holes": {"bore"}, "contacts": {"contact"}}
    for entry, identity in zip(entries, ids):
        check = entry.get("check")
        if check not in sweep["checks"] or identity[0] not in kinds.get(check, set()):
            raise ValueError(f"Unknown or inconsistent sweep check: {check}")
        if set(entry.get("regions", [])) - regions:
            raise ValueError("Sweep regions must be shown by this golf run")
        if identity[0] == "region" and identity[1] not in entry.get("regions", []):
            raise ValueError("A region id must name one of its entry's regions")
        if identity[0] in {"face", "bore", "wall"} and (
            identity[1] not in entry.get("faces", {})
            or (len(identity) == 3 and identity[2] not in entry["faces"][identity[1]])
        ):
            raise ValueError("A face, bore or wall id must name its entry's part and faces")
        if check == "contacts":
            if not entry.get("before") and not entry.get("after"):
                raise ValueError("A contact entry needs an earlier or later overlap")
            if list(identity[1:]) != entry.get("between") or identity[1] == identity[2]:
                raise ValueError("A contact id must name its two distinct parts in order")
            shown = entry.get("clash")
            if shown:
                native = clashes.get(shown)
                if native is None or not native.get("parts"):
                    raise ValueError("A sweep clash must be shown by this golf run")
                if entry.get("after") != {key: native[key] for key in ["volume", "uncertainty"]}:
                    raise ValueError("A sweep clash's later measurements must match this golf run")
            elif entry.get("after"):
                raise ValueError("A later overlap must name its shown clash")

    # Every region of the run's diff that encloses some volume is in a change, so no change is
    # left out of the sweep.
    volumes = {part["name"]: part.get("metrics", {}).get("volume") for part in run.get("parts", [])}
    swept = {region for entry in entries for region in entry.get("regions", [])}
    missed = [
        name
        for diff in run.get("diffs", [])
        if diff.get("name") == data.get("diff", {}).get("name")
        for name in diff.get("parts", [])
        if re.search(r"/(added|removed)\[", name) and (volumes.get(name) or 0) > 0 and name not in swept
    ]
    if missed:
        raise ValueError(f"The sweep is not of this run: it leaves out {', '.join(missed[:12])}; run the starter again")
    notes = sweep.get("notes", [])
    if not all(
        isinstance(n, dict) and isinstance(n.get("entries"), list) and n["entries"] and str(n.get("note", "")).strip()
        for n in notes
    ):
        raise ValueError('Each of sweep.notes is {"entries": [entry ids], "note": "why they need no item"}')
    noted = {sweep_id(entry) for n in notes for entry in n["entries"]}
    unknown = sorted(noted - {tuple(entry["id"]) for entry in entries})
    if unknown:
        raise ValueError(f"sweep.notes names entries the sweep does not have: {json.dumps(unknown)}")
    items = [item for key in ["questions", "findings", "pool"] for item in data.get(key, [])]
    left = [
        entry for entry in entries if tuple(entry["id"]) not in noted and not any(raises(item, entry) for item in items)
    ]
    if left:
        listed = "; ".join(f"{json.dumps(entry['id'])} ({entry['what']})" for entry in left[:12])
        more = f"; and {len(left) - 12} more" if len(left) > 12 else ""
        raise ValueError(
            "Raise each sweep entry in an item that lights its faces, region or clash, or give the reason it "
            f"needs none in sweep.notes: {listed}{more}"
        )
    after = data.get("labels", {}).get("after", "Rev B")
    one = sweep.get("revisions", 2) == 1
    changes = [entry for entry in entries if entry["check"] == "changes"]
    regions = sum(len(entry.get("regions", [])) for entry in changes)
    faces = sum(not entry.get("regions") for entry in changes)
    thinnest = min((entry["wall"] for entry in entries if entry.get("wall")), default=None)
    reach = f"{sweep['reach']:g} mm"
    parts = sweep.get("parts", [])
    carried = sweep.get("carried", [])
    lines = {
        "changes": f"Every change: none, {after} reviewed as it stands"
        if one
        else f"Every change: {count(regions, 'diff region')} and {count(faces, 'group')} of changed faces on none",
        "walls": (
            f"Walls of every part up to {reach}: " if one else f"Walls within {reach} of each change on {after}: "
        )
        + (f"thinnest {thinnest[0]:.3g} mm" if thinnest else f"none thinner than {reach}"),
        "holes": f"Bores by axis and radius: {sweep.get('bores', 0)} across every part"
        if one
        else f"Bores by axis, radius and length: {sweep.get('bores', 0)} on {after}, "
        f"{sum(entry['check'] == 'holes' for entry in entries)} changed",
        "contacts": f"Overlaps between every pair of the {count(len(parts), 'part')}"
        + ("" if one else ", in each revision")
        + f": {sum(entry['check'] == 'contacts' for entry in entries)} found"
        + (f"; carried forward: {', '.join(carried)}" if carried else ""),
    }
    coverage = data.setdefault("coverage", {})
    coverage["checked"] = [lines[check] for check in sweep["checks"]] + coverage.get("checked", [])
    unchecked = [
        *([] if "contacts" in sweep["checks"] else ["Overlaps with other parts: the file has no other part"]),
        *(
            [f"Changes to the other matched parts, which are not diffed: {', '.join(sweep['notChecked'])}"]
            if sweep.get("notChecked")
            else []
        ),
    ]
    coverage["notChecked"] = unchecked + coverage.get("notChecked", [])


def chunk(text):
    """Pieces of `text` that each fit one database document as `{"text": piece}`."""
    pieces, start = [], 0
    while start < len(text):
        end = min(len(text), start + MAX_DOCUMENT_BYTES)
        while len(json.dumps({"text": text[start:end]}, ensure_ascii=False).encode()) > MAX_DOCUMENT_BYTES:
            end = start + (end - start) * 3 // 4
        pieces.append(text[start:end])
        start = end
    return pieces


def prepare(
    workflow: str,
    analysis_path: Path,
    bundle_path: Path,
    data_path: Path,
    destination: Path,
    *,
    model_folder: Path,
    entry: str = "fragment",
    wasm: str | None = None,
) -> None:
    if workflow not in WORKFLOWS:
        raise ValueError(f"Workflow is one of {sorted(WORKFLOWS)}")
    if bundle_path.is_file():
        raise ValueError(
            "prepare takes a golf bundle; run golf bundle --out <new-folder> "
            "and pass that folder instead of export.json"
        )
    if bundle_path.resolve() == destination.resolve() or destination.is_symlink():
        raise ValueError("The output must be a new directory separate from the bundle")
    analysis = json.loads(analysis_path.read_bytes())
    data = json.loads(data_path.read_bytes())
    if not isinstance(analysis, dict) or not isinstance(analysis.get("result"), dict):
        raise ValueError("Pass the JSON reply from a successful golf analyse")
    bundle = load_bundle(bundle_path, analysis.get("inputs"), model_folder)
    run = analysis["result"]["evidence"]
    if wasm is not None and wasm not in {"both", "binary", "base64"}:
        raise ValueError(f"Invalid wasm choice: {wasm}")
    selected_wasm = wasm or bundle.manifest.get("wasm", "both")
    omitted = {"binary": "golf_js_wasm.js", "base64": "golf_js_bg.wasm"}.get(selected_wasm)
    local_runtime = bundle.manifest.get("runtime", {"mode": "bundled"})["mode"] == "bundled"
    if local_runtime and selected_wasm == "both" and not {"golf_js_bg.wasm", "golf_js_wasm.js"}.issubset(bundle.files):
        raise ValueError("The bundle does not contain both WASM copies")
    if (
        local_runtime
        and selected_wasm != "both"
        and ("golf_js_wasm.js" if selected_wasm == "base64" else "golf_js_bg.wasm") not in bundle.files
    ):
        raise ValueError(f"The bundle does not contain {selected_wasm} WASM")
    model_parts = set(bundle.parts)
    check_brief(data)
    (check_review if workflow == "review" else check_spin)(data)
    check_parts(data, model_parts, run)
    if "diff" in data or "sweep" in data:
        check_sweep(data, run)
    if "diff" in data:
        diff_data(data, run, model_parts)
    # Every clash the run showed, so the page keeps each one's regions out of the assembly tree.
    data["clashes"] = run.get("clashes", [])
    downloads = {}
    for revision, name in data.get("downloads", {}).items():
        if revision not in {"before", "after"}:
            raise ValueError(f"Unknown revision: {revision}")
        source = data_path.parent / name
        if source.suffix.lower() not in {".step", ".stp"} or not source.is_file():
            raise ValueError(f"Missing STEP download: {source}")
        downloads[revision] = source
    selected = {**bundle.manifest, "wasm": selected_wasm}
    assemble(
        workflow,
        run,
        data,
        data_path,
        destination,
        bundle.model,
        {name: bundle.root / name for name in bundle.files if name != omitted},
        selected,
        bundle_root=bundle.root,
        model_size=bundle.model_size,
        transfer_size=bundle.transfer_size,
        entry=entry,
    )


def assemble(
    workflow: str,
    run: dict,
    data: dict,
    data_path: Path,
    destination: Path,
    model_path: str,
    model_files: dict[str, Path],
    bundle_manifest: dict,
    *,
    bundle_root: Path | None = None,
    model_size: int | None = None,
    transfer_size: int | None = None,
    entry: str = "fragment",
) -> None:
    """Write a workflow page, removing it if a copied bundle file fails validation."""
    if entry not in {"fragment", "document"}:
        raise ValueError("Entry is fragment or document")
    destination.mkdir(parents=True, exist_ok=False)
    try:
        _assemble(
            workflow, run, data, data_path, destination, model_path, model_files, bundle_manifest, bundle_root, entry
        )
        if model_size is not None:
            copied = (destination / model_path).read_bytes()
            expected_hash = bundle_manifest["model"]["sha256"]
            try:
                decoded = base64.b64decode(copied, validate=True)
            except (binascii.Error, ValueError) as error:
                raise ValueError("Copied bundle model has invalid base64") from error
            if (
                len(copied) != model_size
                or len(decoded) != transfer_size
                or base64.b64encode(decoded) != copied
                or hashlib.sha256(decoded).hexdigest() != expected_hash
            ):
                raise ValueError("Copied bundle model size or SHA-256 does not match the checked bundle.json")
    except BaseException:
        shutil.rmtree(destination)
        raise


def copy_bundle_file(source: Path, target: Path, name: str, bundle_root: Path | None) -> None:
    nofollow = getattr(os, "O_NOFOLLOW", 0)
    directory = None
    pre_open = None
    try:
        if bundle_root is not None and os.open in os.supports_dir_fd and hasattr(os, "O_DIRECTORY"):
            parts = source.relative_to(bundle_root).parts
            directory = os.open(bundle_root, os.O_RDONLY | os.O_DIRECTORY | nofollow)
            for part in parts[:-1]:
                child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | nofollow, dir_fd=directory)
                os.close(directory)
                directory = child
            fd = os.open(parts[-1], os.O_RDONLY | nofollow, dir_fd=directory)
        else:
            pre_open = os.lstat(source)
            if stat.S_ISLNK(pre_open.st_mode) or not stat.S_ISREG(pre_open.st_mode):
                raise ValueError(f"Expected a regular bundle file inside the bundle: {name}")
            fd = os.open(source, os.O_RDONLY | nofollow)
        with os.fdopen(fd, "rb") as checked:
            opened = os.fstat(checked.fileno())
            if not stat.S_ISREG(opened.st_mode) or (
                pre_open is not None and (opened.st_dev, opened.st_ino) != (pre_open.st_dev, pre_open.st_ino)
            ):
                raise ValueError(f"Expected a regular bundle file inside the bundle: {name}")
            with target.open("wb") as output:
                shutil.copyfileobj(checked, output)
    except OSError as error:
        raise ValueError(f"Expected a regular bundle file inside the bundle: {name}") from error
    finally:
        if directory is not None:
            os.close(directory)


def _assemble(
    workflow: str,
    run: dict,
    data: dict,
    data_path: Path,
    destination: Path,
    model_path: str,
    model_files: dict[str, Path],
    bundle_manifest: dict,
    bundle_root: Path | None,
    entry: str,
) -> None:
    skill = Path(__file__).parent
    default_title = "Review" if workflow == "review" else "CAD spin"
    data.setdefault("title", default_title)
    template = (
        (skill / workflow / "index.html")
        .read_text()
        .replace(f"<title>{default_title}</title>", f"<title>{html.escape(data['title'])}</title>")
    )
    sheet_text = (skill / "style.css").read_text()
    layout_text = (skill / "shared" / "layout.css").read_text()
    shutil.copyfile(skill / "shared" / "page.js", destination / "page.js")
    shutil.copyfile(skill / "shared" / "layout.css", destination / "layout.css")
    shutil.copyfile(skill / workflow / f"{workflow}.js", destination / f"{workflow}.js")
    shutil.copyfile(skill / "style.css", destination / "style.css")
    components = ("viewer.js", "diff.js", "selection.js")
    (destination / "components").mkdir()
    for name in components:
        shutil.copyfile(skill / "components" / name, destination / "components" / name)
    (destination / "index.html").write_text(template)
    fragment = template.replace('<link rel="stylesheet" href="style.css">', f"<style>{sheet_text}</style>")
    fragment = fragment.replace('<link rel="stylesheet" href="layout.css">', f"<style>{layout_text}</style>")
    for tag in ["<!DOCTYPE html>", '<html lang="en">', "<head>", "</head>", "<body>", "</body>", "</html>"]:
        fragment = fragment.replace(tag, "")
    (destination / "artifact.html").write_text(fragment)
    for name, source in model_files.items():
        # Recheck the original path immediately before copy: load_bundle checked it earlier.
        if not stat.S_ISREG(source.lstat().st_mode) or (
            bundle_root is not None and not source.resolve().is_relative_to(bundle_root)
        ):
            raise ValueError(f"Expected a regular bundle file inside the bundle: {name}")
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        copy_bundle_file(source, target, name, bundle_root)
        if not stat.S_ISREG(target.lstat().st_mode):
            raise ValueError(f"Expected a regular copied bundle file: {name}")
    (destination / "bundle.json").write_text(json.dumps(bundle_manifest, indent=2))
    data["model"] = model_path
    data["fingerprint"] = bundle_manifest["model"]["fingerprint"]
    # STEP files go as text, a type every host serves; the page saves them back as `.step`.
    download_files = []
    for revision, source_name in data.get("downloads", {}).items():
        name = f"{revision}.step.txt"
        shutil.copyfile(data_path.parent / source_name, destination / name)
        download_files.append(name)
        data["downloads"][revision] = name
    (destination / f"{workflow}.json").write_text(json.dumps(data, indent=2))

    # The agent's evidence: the authored data and the run, split into documents under the
    # manifest at `reviews/<id>`.
    context = json.dumps(
        {
            **data,
            "workflow": workflow,
            "run": {key: run.get(key) for key in ["parts", "diffs", "warnings", "step_imports", "output"]},
        },
        ensure_ascii=False,
        separators=(",", ":"),
    )
    pieces = chunk(context)
    review_id = data.get("id", "review")
    manifest = {
        "id": review_id,
        "workflow": workflow,
        "fingerprint": data["fingerprint"],
        "context": {
            "collection": f"reviews/{review_id}/context",
            "chunks": len(pieces),
            "format": "Concatenate text from numbered documents in order, then parse as JSON.",
        },
    }
    if len(json.dumps(manifest).encode()) > MAX_DOCUMENT_BYTES:
        raise ValueError("Review identity is too large for the context manifest")
    (destination / "agent-context.json").write_text(json.dumps(manifest, indent=2))
    (destination / "agent-context").mkdir()
    for number, piece in enumerate(pieces):
        (destination / "agent-context" / f"{number:06d}.json").write_text(
            json.dumps({"text": piece}, ensure_ascii=False), encoding="utf-8"
        )
    seed = [{"path": f"reviews/{review_id}", "data": manifest}] + [
        {"path": f"reviews/{review_id}/context/{number:06d}", "data": {"text": piece}}
        for number, piece in enumerate(pieces)
    ]
    seed += raised_threads(data)
    (destination / "seed.json").write_text(json.dumps(seed, ensure_ascii=False))
    # No `comments`: a published page is a snapshot, and its messages do not go to the agent.
    capabilities = {
        "db": {"rules": [{"path": "reviews", "read": "view", "write": "owner"}]},
        "user": {"scopes": ["profile"]},
        "downloads": True,
    }
    if workflow == "spin":
        capabilities["sample"] = {}
    published = sorted(
        {
            "page.js",
            *(f"components/{name}" for name in components),
            "layout.css",
            f"{workflow}.js",
            "style.css",
            f"{workflow}.json",
            *model_files,
            *download_files,
            "bundle.json",
        }
    )
    (destination / "publish.json").write_text(
        json.dumps(
            {
                "entry": "index.html" if entry == "document" else "artifact.html",
                "files": published,
                "capabilities": capabilities,
                "seed": "seed.json",
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workflow", choices=sorted(WORKFLOWS))
    parser.add_argument("analysis", type=Path, help="JSON reply from golf analyse")
    parser.add_argument("--model", required=True, type=Path, help="Saved model folder used by the analysis")
    parser.add_argument("bundle", type=Path)
    parser.add_argument("data", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--entry", choices=["fragment", "document"], default="fragment")
    parser.add_argument(
        "--wasm",
        choices=["both", "binary", "base64"],
        help="Local WASM copy to publish (default: bundle's choice; npm runtime loading is unchanged)",
    )
    args = parser.parse_args()
    prepare(
        args.workflow,
        args.analysis,
        args.bundle,
        args.data,
        args.destination,
        model_folder=args.model,
        entry=args.entry,
        wasm=args.wasm,
    )
