# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Fails where golf_py.pyi and golf_js.d.ts declare different classes, members or functions, a
member as a property in one and a method in the other, or methods and functions with different
argument names or order, apart from what only one language has: Python's operators and special
methods, the functions that read and write files by path, the classes and members golf_bind marks
`python_only` (Python draws images; JavaScript does not), the methods whose arguments differ by
language, and JavaScript's list classes and their members.

    python3 declarations.py GOLF_PY_PYI GOLF_JS_D_TS
"""

import ast
import re
import sys
from pathlib import Path

PYTHON_ONLY_FUNCTIONS = {
    "compare_assemblies_json",
    "import_step_file",
    "import_cad_file",
    "import_cadir",
    "import_cadir_file",
    "export_step_file",
    "import_stl_file",
    "render",
    "default_renderer",
    "set_default_renderer",
    "record_operations",
    "take_operations",
    "recorded_parts",
}
PYTHON_ONLY_CLASSES = {
    # Python compares authored assemblies. Cinema reads the resulting report and overlays.
    "ComparisonFrame",
    "GroupHypothesis",
    "ImportEvidence",
    "MaterialDiff",
    "MaterialFace",
    "MaterialRegion",
    "PartAssignments",
    "PartMatch",
    "PartMatchOptions",
    "PartMatches",
    "PlacementMatch",
    "SourceFace",
    "Unmatched",
    "Placement",
    "OccurrenceRef",  # JavaScript exposes a structured-cloneable interface.
    "GolfError",
    "InvalidArgumentError",
    "UnsupportedError",
    "FailedError",
    "WrongPartError",
    "NotFoundError",
    "AmbiguousError",
    "UntrackedError",
    "FeatureReport",
    "StaleFeatureWarning",
    "IncompleteFeatureWarning",
    "FeatureUnavailableError",
    "WrongBaseError",
    "RefreshRequiredError",
    "AlignmentError",
    "IncompleteMatchError",
    "IoError",
    "OpenedError",
    "Image",
    # Classes golf_bind marks `python_only`.
    "Renderer",
    "Rendered",
    "RenderedView",
    # The JavaScript measurement options and inputs are interfaces for plain objects.
    "MeasurementInput",
    "MeasurementOptions",
    "SimulationSettings",
    "SimulationBody",
    "SimulationJoint",
    "SimulationMotor",
    "SimulationInsertion",
    "Simulation",
    "MotionReport",
    "AssemblyReport",
    "MotionFrame",
    "AssemblyFrame",
    "PartPose",
    "JointPosition",
    "SimulationCollision",
    "AssemblyObstruction",
    "SystemModel",
    "SystemRun",
}
# Members golf_bind marks `python_only`.
PYTHON_ONLY_MEMBERS = {
    # JavaScript reads assemblies but does not author or edit placements.
    "Assembly": {
        "name",
        "new",
        "placements",
        "place",
        "remove",
        "reorder",
        "fork",
        "iter_unique_parts",
        "compare_parts",
        # Saved model selections and read-only analysis inputs are Python's until Cinema reads them.
        "read_only",
        "resolve_selection",
    },
    "PlacedPart": {"path", "placed"},
    "Run": {"render", "render_with_features"},
    "StepImport": {"assembly", "evidence"},
    "TransferImport": {"assembly"},
}
JS_CLASS_MEMBERS = {
    "Assembly": {"subassembly_at"},
    "PlacedPart": {"definition_index"},
    "Run": {"show_group"},
    "StepImport": {"group", "num_parts", "fork_parts", "fork_part"},
    "TransferImport": {"num_parts", "fork_parts", "fork_part"},
}
# Methods described once for each language, with the arguments each has: Python's take a renderer.
LANGUAGE_ARGUMENTS = {
    "function export_step": (["value", "threads"], ["parts", "threads"]),
    "function export_transfer": (
        ["assembly", "chord", "angle", "preserve_ids"],
        ["group", "chord", "angle", "preserve_ids"],
    ),
    "Assembly.resolve_occurrence": (["ref"], ["reference"]),
    "TransferImport.entity_rows": (["path"], ["part"]),
    "Session.check_run": (["run", "renderer", "preview", "events"], ["run", "events"]),
    "Session.handle": (["request", "renderer", "events"], ["request", "events"]),
}
# JavaScript's `equals` for Python's `==`, and wasm-bindgen's `free`.
JS_ONLY_MEMBERS = {"equals", "free"}
# Classes whose JavaScript toString gives the text of Python's __repr__: each handle's stable ID.
IDENTITY_TEXT_CLASSES = {
    "Distance",
    "ThreadFit",
    "Piece",
    "SharedFaces",
    "Extruded",
    "FaceMatch",
    "RegionFace",
    "Body",
    "Sheet",
    "Wireframe",
    "Face",
    "Edge",
    "Vertex",
    "Mark",
    "Sketch",
    "Chain",
    "CosmeticThread",
    "FaceList",
    "EdgeList",
    "VertexList",
}
# What JavaScript's list classes have for Python's `len` and `[]`, and to fill one.
JS_ONLY_LIST_MEMBERS = {"new", "push", "get", "to_array", "length"}


def arguments(node):
    """The argument names of a function in the stub, without `self`."""
    return [a.arg for a in node.args.args if a.arg != "self"]


def python(text):
    """Each class's members, and the module's functions, each with its argument names, or `None`
    for a property or constant."""
    tree = ast.parse(text)
    classes, functions = {}, {}
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and node.name not in PYTHON_ONLY_CLASSES:
            members = {}
            for child in node.body:
                if isinstance(child, ast.FunctionDef):
                    property_ = any(getattr(d, "id", None) == "property" for d in child.decorator_list)
                    name = "new" if child.name == "__init__" else child.name
                    members[name] = None if property_ else arguments(child)
                elif isinstance(child, ast.AnnAssign):
                    members[child.target.id] = None
            drop = PYTHON_ONLY_MEMBERS.get(node.name, set())
            classes[node.name] = {m: a for m, a in members.items() if not m.startswith("__") and m not in drop}
        elif isinstance(node, ast.FunctionDef) and node.name not in PYTHON_ONLY_FUNCTIONS:
            functions[node.name] = arguments(node)
    return classes, functions


def js_arguments(text):
    """The argument names in a TypeScript argument list."""
    names, depth, start = [], 0, 0
    parts = []
    for i, c in enumerate(text):
        if c in "(<[{":
            depth += 1
        elif c in ")>]}":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(text[start:i])
            start = i + 1
    parts.append(text[start:])
    for part in parts:
        m = re.match(r"\s*(\w+)\??\s*:", part)
        if m:
            names.append(m.group(1))
    return names


def argument_text(line, open_at):
    """The text between the bracket at `open_at` and the one that closes it."""
    depth = 0
    for i in range(open_at, len(line)):
        if line[i] == "(":
            depth += 1
        elif line[i] == ")":
            depth -= 1
            if depth == 0:
                return line[open_at + 1 : i]
    return line[open_at + 1 :]


def javascript(text):
    classes = {}
    for name, body in re.findall(r"export class (\w+) \{(.*?)\n\}", text, re.S):
        members = {}
        for line in body.splitlines():
            line = line.strip()
            if line.startswith("constructor("):
                members["new"] = js_arguments(argument_text(line, line.index("(")))
                continue
            m = re.match(r"(?:static )?(?:readonly )?(?:get )?(\w+)([(:])", line)
            if m and m.group(1) not in {"private"}:
                getter = line.startswith(("get ", "static get ")) or m.group(2) == ":"
                members[m.group(1)] = None if getter else js_arguments(argument_text(line, m.end(1)))
        drop = (
            JS_ONLY_MEMBERS
            | JS_CLASS_MEMBERS.get(name, set())
            | (JS_ONLY_LIST_MEMBERS if name.endswith("List") else set())
        )
        if name in IDENTITY_TEXT_CLASSES:
            drop = drop | {"toString"}  # Python exposes the same text through __repr__.
        # Both placement types expose Python properties as zero-argument JS methods.
        accessors = {
            "PlacedPart": ("part", "location", "bodies", "occurrence_ref"),
            "PlacedThreadReport": ("occurrence_ref", "threads"),
        }
        for accessor in accessors.get(name, ()):
            if members.get(accessor) == []:
                members[accessor] = None
        classes[name] = {m: a for m, a in members.items() if m not in drop}
    functions = {
        m.group(1): js_arguments(argument_text(text, m.end(1))) for m in re.finditer(r"export function (\w+)\(", text)
    }
    # wasm-bindgen's own exports.
    classes.pop("Group", None)
    for name in ("initSync", "__wbg_init", "export_group", "import_assembly", "join_transfer", "same_occurrence"):
        functions.pop(name, None)
    enums = set(re.findall(r"export enum (\w+) \{", text))
    return classes, functions, enums


def differences(pyi, d_ts):
    """What the stub's text and the TypeScript declarations' text declare differently."""
    py_classes, py_functions = python(pyi)
    js_classes, js_functions, js_enums = javascript(d_ts)
    failures = []

    def compare(what, py, js):
        for member in sorted(set(py) ^ set(js)):
            side = "Python" if member in py else "JavaScript"
            failures.append(f"{what}{member}: only in {side}")
        for member in sorted(set(py) & set(js)):
            kinds = ["a property" if args is None else "a method" for args in (py[member], js[member])]
            expected = LANGUAGE_ARGUMENTS.get(f"{what}{member}")
            if kinds[0] != kinds[1]:
                failures.append(f"{what}{member}: {kinds[0]} in Python, {kinds[1]} in JavaScript")
            elif expected is not None:
                for language, args, wanted in zip(("Python", "JavaScript"), (py[member], js[member]), expected):
                    if args != wanted:
                        failures.append(f"{what}{member}: arguments {args} in {language}, not {wanted}")
            elif py[member] != js[member]:
                failures.append(f"{what}{member}: arguments {py[member]} in Python, {js[member]} in JavaScript")

    # JavaScript's enumerations are plain enums; Python's are classes of class attributes.
    py_enums = {name for name in py_classes if name in js_enums}
    for name in sorted(set(py_classes) - py_enums):
        if name not in js_classes:
            failures.append(f"{name}: only in Python")
            continue
        compare(f"{name}.", py_classes[name], js_classes[name])
    js_lists = {name for name in js_classes if name.endswith("List") and name not in py_classes}
    for name in sorted(set(js_classes) - set(py_classes) - js_lists):
        failures.append(f"{name}: only in JavaScript")
    compare("function ", py_functions, js_functions)
    return failures


if __name__ == "__main__":
    failures = differences(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text())
    for f in failures:
        print(f"{sys.argv[2]}:1: {f} (compared with {sys.argv[1]})", file=sys.stderr)
    sys.exit(1 if failures else 0)
