# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs every fixture on this kernel through golf_py.compat, measures it as reference.py measures
build123d's, and compares the two. Each result is also checked on this kernel (its records agree
and its mesh is closed), and its STEP file is read back by OCCT and compared again. Writes
`comparison.json`, which is committed so a change shows as a diff, prints one line per fixture,
and exits with 1 if any fixture not in `KNOWN` fails. `comparison.json` has each fixture's status,
differences and counts of faces and edges; `--full PATH` also writes every measurement and the
time to PATH.

    oss/golf/comparisons/build_golf_py.sh
    oss/golf/comparisons/run.sh oss/golf/comparisons/compare.py [--full PATH]
"""

import argparse
import json
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path

import build123d
import golf_py.compat as compat

from fixtures import FIXTURES
from measure import measure

HERE = Path(__file__).resolve().parent

# What `comparison.json` keeps of each fixture's result: what stays the same from run to run.
KEPT = ("status", "reason", "differences", "faces", "edges", "seams")

# How near this kernel's measurements must be to build123d's. The worst agreement so far is 4e-11
# relative for volume and area and 4e-10 mm for the centre; OCCT pads its boxes by about 1e-7 mm.
RELATIVE = 1e-9
CENTRE = 1e-8
BOX = 1e-6
# The same for golf's STEP file read back by OCCT. The file has no pcurves, which OCCT then builds
# by projection: its measurements are good to 6e-8 relative and 1.4e-7 mm for the centre.
STEP_RELATIVE = 1e-7
STEP_CENTRE = 1e-6
# The volume of the parts of either shape outside the other, relative to the reference's volume.
APART = 1e-7
# The mesh whose edges must each be used once each way: its chord in millimetres and angle in
# degrees.
CHORD = 0.05
ANGLE = 17.0

# Fixtures whose results differ from OCCT's, with why: what this kernel does not build correctly
# yet, or why OCCT's result is not the one to match. They are reported but do not fail the check;
# one that matches must be removed from here.
KNOWN = {
    # OCCT splits the upper half of each ellipse where nothing else meets it, giving 6 ellipse
    # edges; this kernel splits each ellipse only where the two cross, giving 4.
    "crossed_cylinders": "OCCT splits ellipses where nothing meets them",
    # OCCT fits one B-spline surface through three or more sections; golf's loft interpolates
    # them pointwise, which is a different surface.
    "three_section_loft": "a loft matching OCCT's through three or more sections",
    # Where the ball's centre is nearer the axis than its radius, OCCT's fillet is a spindle torus;
    # this kernel's tori are ring tori, so it turns the fillet's arc about the axis instead. The
    # solids agree; only the surface's type differs.
    "filleted_cylinder_rim": "a spindle torus, which this kernel makes as a surface of revolution",
    "filleted_thin_cylinder_rim": "a spindle torus, which this kernel makes as a surface of revolution",
    # The pin left standing by a hole in a tilted extrusion, cut out of a box: its cylinder is one
    # face in OCCT and two here (areas 7.48 and 12.73 against 20.20). Volume and area agree.
}


# Fixtures whose swept surfaces, or curves where blends meet, OCCT approximates by B-splines, so
# that its measurements are only this near the exact ones, relative for volume and area and in
# millimetres for the centre and box; the API's tests check this kernel's against closed forms.
# Their edges are compared by number alone, as OCCT's are B-splines where this kernel's are lines
# and circles, and their STEP files are not compared by the volume outside each other, as OCCT's
# Boolean of the two fails.
APPROXIMATE = {
    "helical_spring": (1e-5, 1e-4),
    "helical_vane": (1e-5, 1e-4),
    "spline_blade": (1e-4, 1e-3),
    "spline_arm": (1e-4, 1e-3),
    "mirrored_spring": (1e-5, 1e-4),
    "bladed_disc": (1e-4, 1e-3),
    "clip_arm": (1e-4, 1e-3),
    # OCCT's curves where the blends meet at the corners are B-splines, and its volume is 2.8e-8
    # relative from the integral of the top's height; this kernel's is 2e-12 from it.
    "rounded_split_ring_top": (1e-7, 1e-6),
}


def differences(ours, theirs, relative=RELATIVE, centre=CENTRE, box=BOX, approximate=False):
    """What differs, as text, or nothing. Measurements are given by how far apart they are, to two
    figures, so the text changes only when the difference does."""
    found = []
    for key in ("volume", "area"):
        a, b = ours[key], theirs[key]
        off = abs(a - b) / max(abs(b), 1.0)
        if off > relative:
            found.append(f"{key} off by {off:.1e} relative")
    points = [("centre", centre, ours["centre"], theirs["centre"])]
    points += [("box", box, a, b) for a, b in zip(ours["box"], theirs["box"])]
    for key, allowed, a, b in points:
        off = max(abs(x - y) for x, y in zip(a, b))
        if off > allowed:
            found.append(f"{key} off by {off:.1e} mm")
    if ours["faces"] != theirs["faces"]:
        found.append(f"faces {ours['faces']} against {theirs['faces']}")
    edges = ours["edges"] != theirs["edges"]
    if approximate:
        edges = sum(ours["edges"].values()) != sum(theirs["edges"].values())
    if edges:
        found.append(f"edges {ours['edges']} against {theirs['edges']}")
    return found


def own_checks(part):
    """What is wrong with the part on this kernel: issues its records report, and mesh edges not
    used once each way."""
    found = [f"issue {i}" for i in part.inner.validate()]
    mesh = part.inner.mesh(CHORD, ANGLE)
    if mesh.open_edges():
        found.append(f"{len(mesh.open_edges())} mesh edges not used once each way")
    if mesh.deviation() is None:
        found.append("the mesh has no bound on its deviation from the body")
    return found


def step_checks(part, name, theirs, folder):
    """What differs once the part's STEP file is read back by OCCT: its measurements, and the
    volume of the parts of it and the reference outside each other."""
    path = folder / f"{name}.step"
    compat.export_step(part, str(path))
    read = build123d.import_step(str(path))
    if name in APPROXIMATE:
        relative, apart = APPROXIMATE[name]
        found = differences(measure(read), theirs, relative, apart, apart, approximate=True)
        return [f"STEP {d}" for d in found]
    found = [f"STEP {d}" for d in differences(measure(read), theirs, STEP_RELATIVE, STEP_CENTRE)]
    reference = build123d.import_step(str(HERE / "reference" / f"{name}.step"))
    try:
        apart = (read - reference).volume + (reference - read).volume
    except Exception as e:  # noqa: BLE001 - OCCT failing to compare is reported
        return found + [f"STEP OCCT could not compare the shapes: {type(e).__name__}: {e}"]
    if apart > APART * abs(theirs["volume"]):
        found.append(f"STEP {apart:.3g} of volume outside the other shape")
    return found


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--full", type=Path, help="also write every measurement and time here")
    args = parser.parse_args()
    reference = json.loads((HERE / "reference.json").read_text())["fixtures"]
    results = {}
    folder = Path(tempfile.mkdtemp())
    for name, fixture in FIXTURES.items():
        started = time.perf_counter()
        try:
            part = fixture(compat)
            # As reference.py times OCCT: the fixture alone, not measuring it.
            seconds = time.perf_counter() - started
            result = measure(part)
        except NotImplementedError as e:
            results[name] = {"status": "unsupported", "reason": str(e)}
            continue
        except Exception as e:  # noqa: BLE001 - a fixture this kernel fails on is reported
            results[name] = {"status": "error", "reason": f"{type(e).__name__}: {e}"}
            continue
        result["seconds"] = round(seconds, 4)
        if name in APPROXIMATE:
            relative, apart = APPROXIMATE[name]
            found = differences(result, reference[name], relative, apart, apart, approximate=True)
        else:
            found = differences(result, reference[name])
        try:
            found += own_checks(part) + step_checks(part, name, reference[name], folder)
        except Exception as e:  # noqa: BLE001 - a check that fails is a difference
            found.append(f"check failed: {type(e).__name__}: {e}")
        result["status"] = "differs" if found else "matches"
        result["differences"] = found
        results[name] = result
    kept = {name: {k: v for k, v in r.items() if k in KEPT} for name, r in results.items()}
    (HERE / "comparison.json").write_text(json.dumps(kept, indent=1, sort_keys=True) + "\n")
    if args.full:
        args.full.write_text(json.dumps(results, indent=1, sort_keys=True) + "\n")
    failed = []
    for name, r in results.items():
        status = r["status"]
        known = KNOWN.get(name)
        if status != "matches" and known is None:
            failed.append(name)
        if status == "matches" and known is not None:
            failed.append(name)
            status += f", but is listed as known to fail: {known}"
        note = f" (known: {known})" if known and r["status"] != "matches" else ""
        print(f"{name}: {status}{note}" + "".join(f"\n    {d}" for d in r.get("differences", [])))
        if "reason" in r:
            print(f"    {r['reason']}")
    print(dict(Counter(r["status"] for r in results.values())))
    if failed:
        print("failed:", ", ".join(failed))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
