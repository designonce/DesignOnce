# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Run the multi-file example from the installed CLI's own guidance."""

import json
import math
import re
import subprocess


def materialize_example(project, guide, version):
    snippets = re.findall(r"^```(python|toml) ([\w./-]+)\n(.*?)^```$", guide, re.M | re.S)
    assert {(kind, path) for kind, path, _ in snippets} == {
        ("toml", "pyproject.toml"),
        ("python", "make_assets.py"),
        ("python", "src/frame.py"),
        ("python", "src/bracket.py"),
        ("python", "src/machine.py"),
        ("python", "src/original.py"),
        ("python", "src/extract/bracket.py"),
        ("python", "src/modify/bracket.py"),
        ("python", "src/reassemble.py"),
        ("python", "src/checks.py"),
    }
    for _, path, source in snippets:
        destination = project / path
        destination.parent.mkdir(exist_ok=True, parents=True)
        if path == "pyproject.toml":
            source = (
                f'[project]\nname = "machine"\nversion = "0.1.0"\ndependencies = ["design-once=={version}"]\n\n'
                + source
            )
        destination.write_text(source, encoding="utf-8")


def replace_once(path, old, new):
    value = path.read_text(encoding="utf-8")
    assert value.count(old) == 1
    path.write_text(value.replace(old, new), encoding="utf-8")


def check_report(value, added, removed):
    report = value["result"]
    assert math.isclose(report["added_mm3"], added, abs_tol=1e-4), report
    assert math.isclose(report["removed_mm3"], removed, abs_tol=1e-4), report
    assert report["method"] == "exact" and report["fallback"] is None, report


def exercise_project_assembly(binary, python, root, environment, version, prefix, run):
    project = root / "documented machine"
    project.mkdir()

    def cli(*args):
        return json.loads(run([binary, "--project", project, *args], cwd=project, env=environment))

    def script(source):
        run([python, "-c", source], cwd=project, env=environment)

    guide = cli("docs", "saved-models", "--json")["text"]
    materialize_example(project, guide, version)
    (project / ".golf").mkdir(exist_ok=True)
    (project / ".golf/environment.json").write_text(json.dumps({"schema": 1, "venv": prefix}), encoding="utf-8")
    run([python, "make_assets.py"], cwd=project, env=environment)

    machine = cli("build", "machine")
    assert cli("build", "machine")["fingerprint"] == machine["fingerprint"]
    old = cli("build", "bracket")["fingerprint"]
    cli("snapshot", "bracket", "--as", "accepted-bracket")
    check_report(cli("analyse", "bracket-change"), 0, 0)

    source = project / "src/bracket.py"
    config = project / "pyproject.toml"
    replace_once(source, "Part.cuboid(10, 6, thickness)", "Part.cuboid(8, 6, thickness)")
    replace_once(config, "params = { thickness = 4 }", "params = { thickness = 6 }")
    changed = cli("analyse", "bracket-change")
    check_report(changed, 96, 48)
    assert changed["inputs"]["before"] == old
    assert changed["inputs"]["after"] != old
    assert changed["inputs"]["context"] != machine["fingerprint"]

    cli("build", "modified-all")
    cli("build", "modified-one")
    check_report(cli("analyse", "supplied-change"), 2400, 0)
    cli("build", "bracket-thick")

    script("""
import json
from math import isclose
from pathlib import Path
from golf_py import import_transfer
from golf_live_worker.artifact import ModelArtifact

def load(name):
    return ModelArtifact(Path("build") / name).load()

def properties(placement):
    return (placement.name, placement.colour, placement.location.position(), placement.location.matrix())

def volume(part, expected):
    assert isclose(part.volume(), expected, abs_tol=1e-4), part.volume()

machine = load("machine")
left, right = [placement.target for placement in machine.placements[1:]]
assert left is right
assert left.placements[0].target is right.placements[0].target
volume(left.placements[0].target, 288)
volume(load("bracket-thick"), 384)

volume(load("local-bracket"), 240)
volume(load("edited-local"), 360)
original, all_uses, one_use = map(load, ("original", "modified-all", "modified-one"))
assert original.placements[0].target.placements[0].colour is not None
assert all_uses.placements[0].target is all_uses.placements[1].target
assert one_use.placements[0].target is not one_use.placements[1].target
for result, volumes in [(original, (240, 240)), (all_uses, (360, 360)), (one_use, (240, 360))]:
    for found, old, expected in zip(result.placements, original.placements, volumes, strict=True):
        assert properties(found) == properties(old)
        leaf, old_leaf = found.target.placements[0], old.target.placements[0]
        assert properties(leaf) == properties(old_leaf)
        volume(leaf.target, expected)

report = Path("build/reports/bracket-change")
published = json.loads((report / "manifest.json").read_bytes())["published"]
expected = {
    "added": [(20, 5, -2.5), (20, 5, 2.5)],
    "removed": [(20, 0.5, 0), (20, 9.5, 0)],
}
for name, centres in expected.items():
    overlay = published["overlays"][name]
    assert overlay["model"] == "context"
    assert overlay["fingerprint"] == published["provenance"]["inputs"]["context"]
    transfer = report / "generations" / published["id"] / overlay["file"]
    geometry = import_transfer(transfer.read_bytes()).assembly
    actual = sorted(
        tuple(round(value, 4) for value in use.location.point(use.part.centre()))
        for use in geometry.iter_placed_parts()
    )
    assert actual == centres, actual
""")

    rounded = cli("build", "bracket-round")
    cli("snapshot", "bracket-round", "--as", "accepted-round")
    replace_once(source, "Axis.Z), 0.5)", "Axis.Z), 0.75)")
    round_mid = cli("build", "bracket-round")
    replace_once(source, "Axis.Z), 0.75)", "Axis.Z), 1)")
    round_end = cli("build", "bracket-round")
    assert len({result["fingerprint"] for result in [rounded, round_mid, round_end]}) == 3
    script("""
from math import isclose, pi
from golf_live_worker.artifact import ModelArtifact

for path, radius in [("build/snapshots/accepted-round", 0.5), ("build/bracket-round", 1)]:
    part = ModelArtifact(path).load()
    expected = 4 * (48 - (4 - pi) * radius**2)
    assert isclose(part.volume(), expected, abs_tol=1e-4), part.volume()
""")

    replace_once(config, 'before = "snapshot:accepted-bracket"', 'before = "snapshot:accepted-round"')
    replace_once(config, 'after = "bracket", context', 'after = "bracket-round", context')
    replace_once(config, 'bracket = "bracket" }', 'bracket = "bracket-round" }')
    rounded_change = cli("analyse", "bracket-change")
    assert rounded_change["inputs"]["before"] == rounded["fingerprint"]
    assert rounded_change["inputs"]["after"] == round_end["fingerprint"]
    check_report(rounded_change, 0, 3 * (4 - math.pi))

    # Exercise the same root-source configuration and portable name in the
    # native writer/reader and in a worker's named analysis input binding.
    replace_once(config, "schema = 2", 'schema = 2\nsrc = "."')
    for path in (project / "src").glob("*.py"):
        path.rename(project / path.name)
    for invalid_name in ("com0", "LPT0", "-leading"):
        command = [binary, "--project", project, "snapshot", "bracket-round", f"--as={invalid_name}"]
        result = subprocess.run(
            list(map(str, command)), cwd=project, env=environment, capture_output=True, text=True, timeout=30
        )
        assert result.returncode != 0, result.stdout
        assert "portable snapshot name" in (result.stdout + result.stderr), result
    baseline = cli("snapshot", "bracket-round", "--as", "_accepted-1")
    assert baseline["snapshot"] == "snapshot:_accepted-1"
    catalog = cli("context")["catalog"]
    assert catalog["models"]["snapshot:_accepted-1"]["fingerprint"] == round_end["fingerprint"]
    assert "modified-one" in catalog["models"]
    selected = cli("inspect", "part", "--model", "snapshot:_accepted-1", "--summary")
    assert selected["artifact"] == "snapshot:_accepted-1"
    assert selected["model_fingerprint"] == round_end["fingerprint"]
    assert selected["entities"]["solids"] == 1
    replace_once(config, 'before = "snapshot:accepted-round"', 'before = "snapshot:_accepted-1"')
    parity = cli("analyse", "bracket-change")
    check_report(parity, 0, 0)
    assert parity["inputs"]["before"] == round_end["fingerprint"]
