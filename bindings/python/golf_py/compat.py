# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""`golf_py.compat`: build123d's names over golf_py, so a build123d script in algebra mode runs on
golf by changing its import to `from golf_py.compat import *`. Each name calls the golf_py method
that does the same thing. Only the names and the results' shapes are build123d's; the geometry is
golf_py's. golf_py loads this module when it is imported."""

import copyreg
import math

import golf_py

__all__ = [
    "Axis",
    "Box",
    "CenterArc",
    "Circle",
    "Cone",
    "Cylinder",
    "Helix",
    "Kind",
    "Line",
    "Location",
    "Plane",
    "Pos",
    "Rectangle",
    "RectangleRounded",
    "RegularPolygon",
    "Rot",
    "SlotOverall",
    "Sphere",
    "Spline",
    "ThreePointArc",
    "Torus",
    "Vector",
    "Wire",
    "chamfer",
    "draft",
    "export_step",
    "extrude",
    "fillet",
    "fillet_cut",
    "loft",
    "make_face",
    "mirror",
    "offset",
    "revolve",
    "sweep",
]


class Vector:
    def __init__(self, x=0.0, y=0.0, z=0.0):
        if isinstance(x, (tuple, list, Vector)):
            x, y, z = (tuple(x) + (0.0, 0.0, 0.0))[:3]
        self.X, self.Y, self.Z = float(x), float(y), float(z)

    def __iter__(self):
        return iter((self.X, self.Y, self.Z))

    def __repr__(self):
        return f"Vector({self.X}, {self.Y}, {self.Z})"


class Location:
    """A golf_py location, which moves locations, parts, sketches and planes by `*`."""

    def __init__(self, position=(0.0, 0.0, 0.0), inner=None):
        self.inner = inner if inner is not None else golf_py.Location.translation(*Vector(position))

    def __mul__(self, other):
        if isinstance(other, Location):
            return Location(inner=self.inner * other.inner)
        if isinstance(other, Part):
            result = other.fork()
            result.inner.move_by(self.inner)
            return result
        if isinstance(other, Plane):
            return Plane(inner=other.inner.moved(self.inner))
        if isinstance(other, _Sketch):
            return other.changed(lambda part, sketch: sketch.move_by(part, self.inner))
        return NotImplemented


def Pos(x=0.0, y=0.0, z=0.0):
    return Location((x, y, z))


def Rot(x=0.0, y=0.0, z=0.0):
    return Location(inner=golf_py.Location.rotation(x, y, z))


class Axis:
    def __init__(self, origin, direction):
        self.inner = golf_py.Axis(tuple(Vector(origin)), tuple(Vector(direction)))

    @property
    def position(self):
        return Vector(self.inner.origin())

    @property
    def direction(self):
        return Vector(self.inner.direction())


Axis.X = Axis((0, 0, 0), (1, 0, 0))
Axis.Y = Axis((0, 0, 0), (0, 1, 0))
Axis.Z = Axis((0, 0, 0), (0, 0, 1))


class Plane:
    def __init__(self, origin=(0, 0, 0), x_dir=(1, 0, 0), z_dir=(0, 0, 1), inner=None):
        if inner is None:
            inner = golf_py.Plane(tuple(Vector(origin)), tuple(Vector(x_dir)), tuple(Vector(z_dir)))
        self.inner = inner

    origin = property(lambda self: Vector(self.inner.origin()))
    x_dir = property(lambda self: Vector(self.inner.x_dir()))
    z_dir = property(lambda self: Vector(self.inner.z_dir()))

    def __mul__(self, other):
        """A location in the plane's coordinates moves the plane; a sketch is placed on it."""
        if isinstance(other, Location):
            return Plane(inner=self.inner.moved_local(other.inner))
        if isinstance(other, _Sketch):
            return other.changed(lambda part, sketch: sketch.place_on(part, self.inner))
        return NotImplemented

    def move(self, location):
        return Plane(inner=self.inner.moved(location.inner))

    def offset(self, amount):
        return Plane(inner=self.inner.offset(amount))


Plane.XY = Plane(inner=golf_py.Plane.XY)
Plane.XZ = Plane(inner=golf_py.Plane.XZ)
Plane.YZ = Plane(inner=golf_py.Plane.YZ)


def _bind(handle, part):
    # These wrappers explicitly own the part. Use the same restoration as a
    # Golf model, including when the selection has split or disappeared.
    restore, (identity,) = copyreg.dispatch_table[type(handle)](handle)
    return restore(identity, part)


class _Sketch:
    """A build123d sketch: a golf_py sketch in a part of its own. Moving, placing or combining it
    gives a new sketch and leaves this one as it is, as build123d's do."""

    def __init__(self, make):
        self.part = golf_py.Part.empty()
        self.inner = make(self.part)

    def __setstate__(self, state):
        self.__dict__.update(state)
        self.inner = _bind(self.inner, self.part)

    def changed(self, change):
        """A copy, changed in its own part by `change(part, sketch)`."""
        copy = _Sketch(lambda part: self.inner.copy_to(self.part, part))
        change(copy.part, copy.inner)
        return copy

    def made(self, build):
        """The part of what `build(part, sketch)` adds to a copy of the sketch's part."""
        part = self.part.fork()
        (sketch,) = self.inner.resolve(part)
        build(part, sketch)
        return Part(part)

    def area(self):
        return self.inner.area(self.part)

    def _tool(self, other, part):
        return other.inner.copy_to(other.part, part)

    def __add__(self, other):
        return self.changed(lambda part, sketch: sketch.fuse(part, self._tool(other, part)))

    def __sub__(self, other):
        return self.changed(lambda part, sketch: sketch.cut(part, self._tool(other, part)))

    def __and__(self, other):
        return self.changed(lambda part, sketch: sketch.intersect(part, self._tool(other, part)))


def Rectangle(width, height):
    return _Sketch(lambda part: golf_py.Sketch.rectangle(part, width, height))


def RectangleRounded(width, height, radius):
    return _Sketch(lambda part: golf_py.Sketch.rounded_rectangle(part, width, height, radius))


def SlotOverall(width, height):
    return _Sketch(lambda part: golf_py.Sketch.slot_overall(part, width, height))


def Circle(radius):
    return _Sketch(lambda part: golf_py.Sketch.circle(part, radius))


def RegularPolygon(radius, side_count):
    return _Sketch(lambda part: golf_py.Sketch.regular_polygon(part, radius, side_count))


_SURFACES = {
    golf_py.SurfaceKind.Plane: "PLANE",
    golf_py.SurfaceKind.Cylinder: "CYLINDER",
    golf_py.SurfaceKind.Cone: "CONE",
    golf_py.SurfaceKind.Sphere: "SPHERE",
    golf_py.SurfaceKind.Torus: "TORUS",
    golf_py.SurfaceKind.Revolution: "REVOLUTION",
    golf_py.SurfaceKind.Extrusion: "EXTRUSION",
    golf_py.SurfaceKind.Loft: "BSPLINE",
    golf_py.SurfaceKind.Sweep: "BSPLINE",
    golf_py.SurfaceKind.Helicoid: "BSPLINE",
    golf_py.SurfaceKind.Offset: "OFFSET",
    golf_py.SurfaceKind.Nurbs: "BSPLINE",
}
_CURVES = {
    golf_py.CurveKind.Line: "LINE",
    golf_py.CurveKind.Circle: "CIRCLE",
    golf_py.CurveKind.Ellipse: "ELLIPSE",
    golf_py.CurveKind.Nurbs: "BSPLINE",
    golf_py.CurveKind.Helix: "HELIX",
}


class _Kind(str):
    """A geometry type, compared and printed as its name, as build123d's `GeomType` is."""

    @property
    def name(self):
        return str(self)


class _Shape:
    """A face or edge of a part, equal to another when they are the same entity of the same part."""

    def __init__(self, inner, part):
        self.inner, self.part = inner, part

    def __setstate__(self, state):
        self.__dict__.update(state)
        self.inner = _bind(self.inner, self.part.inner)

    def center(self):
        return Vector(self.inner.centre(self.part.inner))

    def is_same(self, other):
        return type(other) is type(self) and self.inner == other.inner

    def __eq__(self, other):
        return self.is_same(other)

    def __hash__(self):
        return hash(self.inner)


class Face(_Shape):
    @property
    def geom_type(self):
        return _Kind(_SURFACES.get(self.inner.kind(self.part.inner), "OTHER"))

    @property
    def area(self):
        return self.inner.area(self.part.inner)


class Edge(_Shape):
    @staticmethod
    def make_line(start, end):
        return Line(start, end)

    @property
    def geom_type(self):
        return _Kind(_CURVES.get(self.inner.kind(self.part.inner), "OTHER"))

    @property
    def length(self):
        return self.inner.length(self.part.inner)


class ShapeList:
    """A golf_py selection of one part's faces or edges, with build123d's selectors."""

    def __init__(self, inner, part, shape):
        self.inner, self.part, self.shape = inner, part, shape

    def __setstate__(self, state):
        self.__dict__.update(state)
        restore, (handles,) = copyreg.dispatch_table[type(self.inner)](self.inner)
        self.inner = restore([_bind(handle, self.part.inner) for handle in handles])

    def _of(self, inner):
        return ShapeList(inner, self.part, self.shape)

    def __len__(self):
        return len(self.inner)

    def __iter__(self):
        return (self.shape(s, self.part) for s in self.inner)

    def __getitem__(self, index):
        if isinstance(index, slice):
            return list(self)[index]
        return self.shape(self.inner[index], self.part)

    def __eq__(self, other):
        if isinstance(other, ShapeList):
            return self.inner == other.inner
        return list(self) == list(other)

    def filter_by(self, axis, reverse=False):
        parallel = golf_py.Filter.parallel(axis.inner)
        if reverse:
            return self._of(self.inner.filter_out(self.part.inner, parallel))
        return self._of(self.inner.filter_by(self.part.inner, parallel))

    def sort_by(self, axis):
        return self._of(self.inner.sort_along(self.part.inner, axis.inner))

    def group_by(self, axis):
        return [self._of(g) for g in self.inner.group_along(self.part.inner, axis.inner)]


class BoundBox:
    def __init__(self, inner):
        self.min, self.max = Vector(inner.min()), Vector(inner.max())


class Part:
    def __init__(self, inner):
        self.inner = inner

    @property
    def volume(self):
        return self.inner.volume()

    @property
    def area(self):
        return self.inner.area()

    def center(self):
        return Vector(self.inner.centre())

    def bounding_box(self):
        return BoundBox(self.inner.bounding_box())

    def faces(self):
        return ShapeList(self.inner.faces(), self, Face)

    def edges(self):
        return ShapeList(self.inner.edges(), self, Edge)

    def fork(self):
        """Return an independently editable part at the current version."""
        return Part(self.inner.fork())

    copy = fork

    def mirror(self, about=None):
        return mirror(self, about)

    def __add__(self, other):
        result = self.fork()
        result.inner.fuse(other.inner)
        return result

    def __sub__(self, other):
        result = self.fork()
        result.inner.cut(other.inner)
        return result

    def __and__(self, other):
        result = self.fork()
        result.inner.intersect(other.inner)
        return result


def Box(length, width, height):
    return Part(golf_py.Part.cuboid(length, width, height))


def Cylinder(radius, height):
    return Part(golf_py.Part.cylinder(radius, height))


def Cone(bottom_radius, top_radius, height):
    return Part(golf_py.Part.cone(bottom_radius, top_radius, height))


def Sphere(radius):
    return Part(golf_py.Part.sphere(radius))


def Torus(major_radius, minor_radius):
    return Part(golf_py.Part.torus(major_radius, minor_radius))


def extrude(to_extrude, amount, both=False):
    """The solid a sketch sweeps along its normal by `amount`, against it where negative. With
    `both`, `amount` each way, so twice as far in all, as build123d's is."""
    if both:
        return to_extrude.made(lambda part, sketch: sketch.extrude_both_ways(part, abs(amount)))
    return to_extrude.made(lambda part, sketch: sketch.extrude(part, amount))


def revolve(sketch, axis=Axis.Z, revolution_arc=360.0):
    return sketch.made(lambda part, s: s.revolve(part, axis.inner, revolution_arc))


def loft(sections):
    part = golf_py.Part.empty()
    part.loft([s.inner.copy_to(s.part, part) for s in sections])
    return Part(part)


def _selection(objects):
    """The golf_py shapes of one shape or several, and the part they are of."""
    if isinstance(objects, ShapeList):
        return objects.inner, objects.part
    objects = [objects] if isinstance(objects, _Shape) else list(objects)
    if not objects:
        raise ValueError("no shapes given")
    return [s.inner for s in objects], objects[0].part


def fillet(objects, radius):
    edges, part = _selection(objects)
    part.inner.fillet(edges, radius)
    return part


def fillet_cut(objects, radius):
    edges, part = _selection(objects)
    part.inner.fillet_cut(edges, radius)
    return part


def chamfer(objects, length, length2=None, angle=None, reference=None):
    if angle is not None:
        raise NotImplementedError("chamfers by angle are not in the kernel yet")
    edges, part = _selection(objects)
    if length2 is None or (length2 == length and reference is None):
        part.inner.chamfer(edges, length)
    elif reference is None:
        raise ValueError("a chamfer of two lengths needs the reference face the first is along")
    else:
        part.inner.chamfer_two_distances(edges, length, length2, reference.inner)
    return part


class Kind:
    """How `offset` makes the edges it opens: rounded (`ARC`) or where the moved faces meet
    (`INTERSECTION`)."""

    ARC = "arc"
    INTERSECTION = "intersection"
    TANGENT = "tangent"


def offset(objects, amount, openings=None, kind=Kind.ARC):
    """A part moved out by `amount`, or in where negative; with `openings`, walled to that
    thickness outside it where `amount` is positive, or hollowed inside it where negative, open at
    those faces. `kind` `Kind.INTERSECTION` extends the moved faces to sharp edges where
    `Kind.ARC` rounds them."""
    if kind not in (Kind.ARC, Kind.INTERSECTION):
        raise NotImplementedError("offsets with tangent edges are not in the kernel yet")
    sharp = kind == Kind.INTERSECTION
    if openings is None:
        if sharp:
            objects.inner.offset_sharp(amount)
        else:
            objects.inner.offset(amount)
        return objects
    faces, _ = _selection(openings)
    if amount > 0 and sharp:
        objects.inner.shell_outward_sharp(amount, faces)
    elif amount > 0:
        objects.inner.shell_outward(amount, faces)
    elif sharp:
        raise NotImplementedError("shells inside a part with sharp edges are not in the kernel yet")
    else:
        objects.inner.shell(-amount, faces)
    return objects


def mirror(objects, about=None):
    """The part reflected in the plane `about`, the XZ plane by default as build123d's is."""
    plane = about if about is not None else Plane.XZ
    objects.inner.mirror_by(plane.inner)
    return objects


def draft(faces, neutral_plane, angle):
    faces, part = _selection(faces)
    part.inner.draft(faces, neutral_plane.inner, angle)
    return part


class _Edge:
    """A line, arc or spline as build123d's algebra mode gives one: a path to sweep along, or, where
    it lies in the XY plane, a curve of a face."""

    def __init__(self, path, curve):
        self._path, self._curve = path, curve

    def path(self):
        return self._path()

    def curve(self):
        return self._curve()

    def __matmul__(self, at):
        """The point at `at` of the way along: only the ends, 0 and 1."""
        ends = {0: self.path().start, 1: self.path().end}
        if at not in ends:
            raise NotImplementedError("a point of a path other than its ends")
        return Vector(ends[at]())

    def __mod__(self, at):
        """The unit direction at `at` of the way along: only the start, 0."""
        if at != 0:
            raise NotImplementedError("a direction of a path other than at its start")
        return Vector(self.path().start_direction())


def _flat(*points):
    """The points' x and y, which must be in the XY plane."""
    vectors = [Vector(p) for p in points]
    if any(v.Z != 0 for v in vectors):
        raise ValueError("a face's edges must lie in the XY plane")
    return [(v.X, v.Y) for v in vectors]


def Line(start, end):
    a, b = tuple(Vector(start)), tuple(Vector(end))
    return _Edge(lambda: golf_py.Path.line(a, b), lambda: golf_py.SketchCurve.line(*_flat(a, b)))


def CenterArc(center, radius, start_angle, arc_size):
    """An arc in the XY plane about `center`, from `start_angle` round by `arc_size` degrees."""
    c = Vector(center)
    start = golf_py.Location.rotation(0, 0, start_angle).vector((radius, 0, 0))
    begin = (c.X + start[0], c.Y + start[1], c.Z + start[2])
    return _Edge(
        lambda: golf_py.Path.arc(tuple(c), (0.0, 0.0, 1.0), begin, arc_size),
        lambda: golf_py.SketchCurve.arc(*_flat(c, begin), arc_size),
    )


def ThreePointArc(point1, point2, point3):
    """The arc from the first point through the second to the third."""
    a, b, c = (tuple(Vector(p)) for p in (point1, point2, point3))
    return _Edge(
        lambda: golf_py.Path.arc_through(a, b, c),
        lambda: golf_py.SketchCurve.arc_through(*_flat(a, b, c)),
    )


def Spline(*points, tangents=None):
    """Through the points in order, leaving the first and reaching the last along `tangents` where
    given, as build123d's is."""
    points = [tuple(Vector(p)) for p in points]
    ends = None if tangents is None else [tuple(Vector(t)) for t in tangents]

    def path():
        return golf_py.Path.spline(points, ends)

    def curve():
        flat_ends = None if ends is None else _flat(*ends)
        return golf_py.SketchCurve.spline(_flat(*points), flat_ends)

    return _Edge(path, curve)


def Helix(pitch, height, radius, center=(0, 0, 0), direction=(0, 0, 1), cone_angle=0):
    """As build123d's: anticlockwise about `direction`, rising `pitch` each turn to `height`. A
    `cone_angle` in degrees tapers it as build123d's does: the radius grows by `tan(cone_angle)`
    for each unit of height, and `pitch` is measured along the cone, so each turn rises
    `pitch * cos(cone_angle)`."""

    def curve():
        raise ValueError("a helix does not lie in a plane")

    def path():
        centre, axis = tuple(Vector(center)), tuple(Vector(direction))
        if cone_angle == 0:
            return golf_py.Path.helix(pitch, height, radius, centre, axis)
        angle = math.radians(cone_angle)
        end_radius = radius + height * math.tan(angle)
        return golf_py.Path.helix_tapered(pitch * math.cos(angle), height, radius, end_radius, centre, axis)

    return _Edge(path, curve)


def Wire(edges):
    return list(edges)


def make_face(wire):
    """The face the edges of the wire bound, in the XY plane."""
    edges = [wire] if isinstance(wire, _Edge) else wire
    return _Sketch(lambda part: golf_py.Sketch.from_curves(part, [e.curve() for e in edges]))


def sweep(profile, path, is_frenet=False):
    path = path.path() if isinstance(path, _Edge) else path
    frame = golf_py.FrameMode.Frenet if is_frenet else golf_py.FrameMode.RotationMinimizing
    return profile.made(lambda part, sketch: sketch.sweep(part, path, frame))


def export_step(part, path):
    copy = part.inner.fork()
    copy.set_name("part")
    golf_py.export_step_file([copy], path)
