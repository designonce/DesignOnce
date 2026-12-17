# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Checks of golf_py's API and golf_py.compat's: part and face colours, with and without opacity,
written to STEP and read back by golf and by OCCT; the read report; empty and open parts; errors
with their kinds and entities; ids and records; selections, axes and planes as build123d has them;
and results compared with build123d's on OCCT. Exits with 1 if a check fails."""

import ast
import math
import sys
import tempfile
from pathlib import Path

import build123d
import golf_py.compat as compat
import golf_py
from build123d.importers import Sequence_TDF_Label
from numpy.polynomial.legendre import leggauss
from OCP.BRepAdaptor import BRepAdaptor_Curve
from OCP.GeomAbs import GeomAbs_BSplineCurve
from OCP.gp import gp_Pnt, gp_Vec
from OCP.Quantity import Quantity_ColorRGBA, Quantity_TOC_sRGB
from OCP.STEPCAFControl import STEPCAFControl_Reader
from OCP.TCollection import TCollection_ExtendedString
from OCP.TDocStd import TDocStd_Document
from OCP.TopAbs import TopAbs_FACE, TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer
from OCP.XCAFDoc import XCAFDoc_ColorSurf, XCAFDoc_DocumentTool

BODY = (0.75, 0.5, 0.25, None)
TOP = (0.25, 0.5, 0.25, 0.5)
# OCCT keeps colours in f32 as linear values; back in sRGB they are this near what was written.
OCCT = 1e-7
# How near, relative to build123d's, a volume must be; and a box or centre, in millimetres.
RELATIVE = 1e-9
PLACED = 1e-9

failures = []


def check(what, found, expected):
    if found != expected:
        failures.append(f"{what}: {found!r}, expected {expected!r}")


def raises(what, error, call):
    """`call` raises `error`, which it returns, or the failure is recorded."""
    try:
        call()
    except error as e:
        return e
    failures.append(f"{what}: no {error.__name__}")
    return None


def coloured_box():
    box = golf_py.Part.cuboid(1.0, 2.0, 3.0)
    box.set_colour(BODY)
    top = box.faces().highest(box, golf_py.Axis.Z)[0]
    box.set_face_colour(top, TOP)
    return box


def in_golf(folder):
    box = coloured_box()
    top = box.faces().highest(box, golf_py.Axis.Z)[0]
    bottom = box.faces().lowest(box, golf_py.Axis.Z)[0]
    check("body colour", box.colour(), BODY)
    check("top colour", top.colour(box), TOP)
    check("bottom colour", bottom.colour(box), BODY)
    check("uncoloured", golf_py.Part.cuboid(1.0, 1.0, 1.0).colour(), None)
    path = folder / "box.step"
    box.set_name("box")
    golf_py.export_step_file([box], str(path))
    read = golf_py.import_step_file(str(path))
    check("read warnings", read.warnings(), [])
    check("read faces", (read.num_faces(), read.faces_skipped()), (6, 0))
    check("read names", [p.name() for p in read.assembly.iter_unique_parts()], ["box"])
    back = next(read.assembly.iter_unique_parts())
    check("read body colour", back.colour(), BODY)
    check("read top colour", back.faces().highest(back, golf_py.Axis.Z)[0].colour(back), TOP)
    check("read bottom colour", back.faces().lowest(back, golf_py.Axis.Z)[0].colour(back), BODY)
    return path


def parasolid_imports(folder):
    fixtures = Path(__file__).resolve().parents[1] / "crates" / "golf_test_data" / "data"
    nut_volume = math.pi * (25.4**2 - 12.7**2) * 25.4
    # Relative allowances for integration on curved faces and rounding on planar faces.
    for file, volume, relative, faces in (
        ("nist/nut.x_t", nut_volume, 1e-8, 4),
        ("openswx/block.x_b", 100.0 * 20.0 * 60.0, 1e-12, 6),
    ):
        read = golf_py.import_cad_file(str(fixtures / file))
        part = next(read.assembly.iter_unique_parts())
        check(f"{file} part count", len(list(read.assembly.iter_unique_parts())), 1)
        check(f"{file} name", part.name(), "body 1")
        check(f"{file} warnings", read.warnings(), [])
        check(f"{file} faces", (read.num_faces(), read.faces_skipped()), (faces, 0))
        actual = part.volume()
        if not math.isclose(actual, volume, rel_tol=relative):
            failures.append(f"{file} volume: {actual!r}, expected {volume!r}")
    path = folder / "invalid.x_t"
    path.write_bytes(b"not a CAD file")
    for what, name in (("invalid Parasolid", path.name), ("missing Parasolid file", "none.x_b")):
        error = raises(what, golf_py.IoError, lambda: golf_py.import_cad_file(str(folder / name)))
        if error is not None:
            check(f"{what} operation", error.operation, "import_cad_file")


def in_occt(path):
    """The colours OCCT finds on the parts' solids and faces, in sRGB with opacity."""
    doc = TDocStd_Document(TCollection_ExtendedString("doc"))
    reader = STEPCAFControl_Reader()
    reader.SetColorMode(True)
    reader.ReadFile(str(path))
    reader.Transfer(doc)
    shapes = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
    colours = XCAFDoc_DocumentTool.ColorTool_s(doc.Main())
    labels = Sequence_TDF_Label()
    shapes.GetShapes(labels)
    found = {"solid": [], "face": []}
    for i in range(labels.Length()):
        label = labels.Value(i + 1)
        if shapes.IsAssembly_s(label):
            continue
        shape = shapes.GetShape_s(label)
        for kind, name in [(TopAbs_SOLID, "solid"), (TopAbs_FACE, "face")]:
            explorer = TopExp_Explorer(shape, kind)
            while explorer.More():
                colour = Quantity_ColorRGBA()
                if colours.GetColor(explorer.Current(), XCAFDoc_ColorSurf, colour):
                    found[name].append((*colour.GetRGB().Values(Quantity_TOC_sRGB), colour.Alpha()))
                explorer.Next()
    return found


def near(found, expected):
    return len(found) == len(expected) and all(
        all(abs(a - b) <= OCCT for a, b in zip(f, e)) for f, e in zip(found, expected)
    )


def empty_and_open(folder):
    box = golf_py.Part.cuboid(1.0, 1.0, 1.0)
    empty = golf_py.Part.difference(box, [box])
    check("empty faces", len(empty.faces()), 0)
    e = raises("empty box", golf_py.InvalidArgumentError, empty.bounding_box)
    check("empty box message", str(e), "bounding_box: an empty part has no box")
    # The faces keep their boxes, so a second call gives the first's exact corners.
    box = golf_py.Part.cuboid(10.0, 20.0, 30.0)
    first, second = box.bounding_box(), box.bounding_box()
    check("repeated box", (second.min(), second.max()), (first.min(), first.max()))
    # A part that is not closed has an area and no volume.
    path = folder / "triangle.stl"
    path.write_text(
        "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\n"
        "endloop\nendfacet\nendsolid t\n"
    )
    triangle = golf_py.import_stl_file(str(path))
    check("open area", triangle.area(), 0.5)
    e = raises("open volume", golf_py.InvalidArgumentError, triangle.volume)
    check("open volume message", str(e), "volume: the part is not closed, so it has no volume")
    raises("missing file", golf_py.IoError, lambda: golf_py.import_step_file(str(folder / "none.step")))


def errors_ids_and_records():
    tool = golf_py.Part.cylinder(3.0, 4.0)
    plate = golf_py.Part.cuboid(10.0, 20.0, 4.0)
    plate.cut(tool)
    slot = golf_py.Part.empty()
    golf_py.Sketch.slot(slot, 8.0, 2.0).extrude(slot, 1.0)
    ends = slot.edges().of_kind(slot, golf_py.CurveKind.Circle)
    e = raises("curved fillet", golf_py.UnsupportedError, lambda: slot.fillet(ends, 0.5))
    if e is not None:
        check("error kind", e.kind, "Unsupported")
        check("error operation", e.operation, "fillet")
        check("error entities", e.debug_record_keys, ends.debug_record_keys())
        check("unsupported is NotImplementedError", isinstance(e, NotImplementedError), True)
    top = plate.faces().highest(plate, golf_py.Axis.Z)[0]
    check("face by id", plate.debug_face_by_record_key(top.debug_record_key()) == top, True)
    e = raises(
        "missing id",
        golf_py.NotFoundError,
        lambda: plate.debug_face_by_record_key(golf_py.VolatileRecordKey.parse("Face(999v1)")),
    )
    if e is not None:
        check("missing id entities", [k.text() for k in e.debug_record_keys], ["Face(999v1)"])
    e = raises("bad id", golf_py.InvalidArgumentError, lambda: golf_py.VolatileRecordKey.parse("a face"))
    if e is not None:
        check("bad id is ValueError", isinstance(e, ValueError), True)
    raises(
        "even version",
        golf_py.NotFoundError,
        lambda: plate.debug_face_by_record_key(
            golf_py.VolatileRecordKey.parse(top.debug_record_key().text().rsplit("v", 1)[0] + "v2)")
        ),
    )
    wall = plate.faces().of_kind(plate, golf_py.SurfaceKind.Cylinder)[0]
    sources = plate.debug_record().sources()
    check(
        "wall from the tool",
        any(s.entity() == wall.debug_record_key() and s.part() == tool.revision_id() for s in sources),
        True,
    )


def selections():
    """Selections compare the part and the entity, as build123d's do."""
    b = compat
    box = b.Box(1, 1, 1)
    first, again = box.edges(), box.edges()
    check("repeated query", [e.is_same(f) for e, f in zip(first, again)], [True] * 12)
    check("repeated query set", len(set(first) | set(again)), 12)
    check("repeated faces", box.faces() == box.faces(), True)
    check("edge and face", first[0] == box.faces()[0], False)
    other = b.Box(1, 1, 1)
    check("equal-looking edges", first[0].is_same(other.edges()[0]), False)
    check("moved edges", first[0].is_same((b.Pos(0, 0, 0) * box.fork()).edges()[0]), False)
    # Axis directions of any length select alike; a zero one is refused.
    long = b.Axis((0, 0, 0), (0, 0, 2))
    check("axis scaled", list(long.direction), [0.0, 0.0, 1.0])
    check("scaled axis edges", box.edges().filter_by(long) == box.edges().filter_by(b.Axis.Z), True)
    check("scaled axis faces", len(box.faces().filter_by(long)), 2)
    raises("zero axis", ValueError, lambda: b.Axis((0, 0, 0), (0, 0, 0)))
    plane = b.Plane((0, 0, 0), x_dir=(1, 0, 1), z_dir=(0, 0, 3))
    check("plane", (list(plane.x_dir), list(plane.z_dir)), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]))
    # Empty selections, and the order of ties kept.
    diagonal = b.Axis((0, 0, 0), (1, 1, 1))
    check("empty selection", len(box.edges().filter_by(diagonal)), 0)
    raises("empty fillet", ValueError, lambda: b.fillet(box.edges().filter_by(diagonal), 0.1))
    # Vertices lie exactly at their corners, so those level along z are ties.
    part = golf_py.Part.cuboid(1.0, 1.0, 1.0)
    corners = part.vertices()
    lowest = [v for v in corners if v.point(part)[2] == -0.5]
    check("stable order", list(corners.sort_along(part, golf_py.Axis.Z))[:4], lowest)


def measured(part):
    lo, hi = part.bounding_box().min, part.bounding_box().max
    return part.volume, list(part.center()), list(lo), list(hi)


def like_build123d(what, make):
    """`make` on both kernels gives the same volume, centre and box."""
    ours, theirs = measured(make(compat)), measured(make(build123d))
    if abs(ours[0] - theirs[0]) > RELATIVE * abs(theirs[0]):
        failures.append(f"{what} volume: {ours[0]!r}, build123d {theirs[0]!r}")
    for name, a, b in zip(["centre", "low corner", "high corner"], ours[1:], theirs[1:]):
        if any(abs(x - y) > PLACED for x, y in zip(a, b)):
            failures.append(f"{what} {name}: {a}, build123d {b}")


def enclosed(edges):
    """The area the closed planar edges enclose, by Gauss-Legendre quadrature over each knot span:
    exact, to rounding, for lines and polynomial splines. OCCT's own mass properties are only
    near it along splines."""
    nodes, weights = leggauss(8)
    total = 0.0
    for edge in edges:
        curve = BRepAdaptor_Curve(edge.wrapped)
        breaks = [curve.FirstParameter(), curve.LastParameter()]
        if curve.GetType() == GeomAbs_BSplineCurve:
            spline = curve.BSpline()
            breaks = [spline.Knot(i) for i in range(1, spline.NbKnots() + 1)]
        for a, z in zip(breaks, breaks[1:]):
            for x, w in zip(nodes, weights):
                p, d = gp_Pnt(), gp_Vec()
                curve.D1((a + z) / 2 + (z - a) / 2 * x, p, d)
                total += w * (z - a) / 2 * (p.X() * d.Y() - p.Y() * d.X())
    return abs(total) / 2


def splines():
    """A face of a spline closed by a line encloses what build123d's does: the splines are one."""
    for what, points, tangents in [
        ("spline", [(0, 0), (1, 2), (3, 1), (5, 3), (6, 0)], None),
        ("spline through four", [(0, 0), (1, 1), (3, 2), (6, 0)], None),
        ("spline through three", [(0, 0), (2, 2), (4, 0)], None),
        ("spline with tangents", [(0, 0), (1, 1), (3, 2), (6, 0)], [(1, 1), (1, -1)]),
    ]:
        ours = compat.make_face(
            compat.Wire([compat.Spline(*points, tangents=tangents), compat.Line(points[-1], points[0])])
        ).area()
        theirs = enclosed([build123d.Spline(*points, tangents=tangents), build123d.Line(points[-1], points[0])])
        if abs(ours - theirs) > RELATIVE * theirs:
            failures.append(f"{what} area: {ours!r}, build123d {theirs!r}")


def operations():
    like_build123d("negative extrusion", lambda b: b.extrude(b.Rectangle(1, 2), -3))
    like_build123d(
        "quarter revolution",
        lambda b: b.revolve(b.Pos(3, 0, 0) * b.Rectangle(2, 2), b.Axis.Y, 90),
    )
    like_build123d(
        "compound placement",
        lambda b: b.Pos(1, 2, 3) * b.Rot(0, 0, 90) * b.Rot(30, 0, 0) * b.Box(1, 2, 3),
    )
    b = compat
    box = b.Box(1, 1, 1)
    edge = box.edges().filter_by(b.Axis.Z)[0]
    rounded = b.fillet(box.fork().edges().filter_by(b.Axis.Z)[0], 0.1)
    check("single edge fillet", round(rounded.volume, 12), round(1 - (1 - math.pi / 4) * 0.01, 12))
    check("single edge chamfer", round(b.chamfer(edge, 0.1).volume, 12), round(1 - 0.005, 12))
    raises("chamfer by angle", NotImplementedError, lambda: b.chamfer(edge, 0.1, angle=30))
    sketch = b.Plane.XY * b.Pos(3, 0, 0) * b.Rectangle(2, 2)
    raises("axis off the plane", ValueError, lambda: b.revolve(sketch, b.Axis((0, 0, 1), (0, 1, 0)), 90))


def stubs():
    """golf_py.pyi names every class, member and function golf_py has, and no others."""
    tree = ast.parse(Path(golf_py.__file__).with_suffix("").with_suffix(".pyi").read_text())

    def names(node):
        if isinstance(node, ast.FunctionDef):
            return [node.name]
        if isinstance(node, ast.AnnAssign):
            return [node.target.id]
        if isinstance(node, ast.Assign):
            return [t.id for t in node.targets if isinstance(t, ast.Name)]
        return []

    stubbed = {}
    for node in tree.body:
        if isinstance(node, ast.ClassDef):
            members = {n for child in node.body for n in names(child)}
            stubbed[node.name] = {n for n in members if not n.startswith("_")}
        elif isinstance(node, ast.FunctionDef):
            stubbed[node.name] = set()
    for name in dir(golf_py):
        value = getattr(golf_py, name)
        if name.startswith("_") or not callable(value):
            continue
        if name not in stubbed:
            failures.append(f"{name} is not in golf_py.pyi")
        elif isinstance(value, type) and not issubclass(value, BaseException):
            members = {m for m in vars(value) if not m.startswith("_")}
            check(f"{name}'s stubbed members", stubbed[name], members)
    check("stubs of nothing", set(stubbed) - set(dir(golf_py)), set())


def main():
    stubs()
    selections()
    operations()
    splines()
    errors_ids_and_records()
    with tempfile.TemporaryDirectory() as folder:
        empty_and_open(Path(folder))
        parasolid_imports(Path(folder))
        path = in_golf(Path(folder))
        found = in_occt(path)
        # No opacity given is opaque.
        if not near(found["solid"], [(*BODY[:3], 1.0)]):
            failures.append(f"OCCT's solid colours: {found['solid']}")
        if not near(found["face"], [TOP]):
            failures.append(f"OCCT's face colours: {found['face']}")
        check("OCCT's solids", len(build123d.import_step(str(path)).solids()), 1)
    for f in failures:
        print(f)
    print(f"{len(failures)} failures")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
