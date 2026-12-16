# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Records the geometry queries a build makes while a page watches it, for the page's inspect scan.

`stream.streaming` opens a `Recorder` only while golf-live sets GOLF_LIVE_STREAM. Without it,
nothing here runs and golf_py's methods are its own.

A record names the part, the faces the calls selected or measured where they are known, the method
and the script line. The calls of one line, one after another on one part, make one record. Each
face is resolved on the part the call was given and sent as its record key, such as `Face(3v1)`: the
page names the faces of the part it draws by these keys.
"""

import os
import sys
import threading
from pathlib import Path

import golf_py

# The most records one build function sends. Later queries are not sent.
MAX_RECORDS = 64
# The most face ids one record holds. Later faces are not sent.
MAX_FACES = 256

# The methods recorded, by class. Each gives the faces it involves; see `_faces`.
PART = (
    "volume",
    "area",
    "centre",
    "bounding_box",
    "distance_to",
    "match_faces",
    "validate",
    "is_valid",
    "faces",
    "edges",
    "vertices",
    "measure",
    "features",
    "overlap",
    "diff",
)
FACE = (
    "kind",
    "area",
    "centre",
    "normal",
    "normal_at",
    "closest_point",
    "distance_to",
    "plane",
    "radius",
    "axis",
    "extent_along",
    "angular_range",
    "curvature",
    "is_coaxial",
    "bounding_box",
)
EDGE = ("kind", "length", "centre", "ends", "point_at", "radius", "axis", "is_coaxial", "faces")
SELECTION = (
    "filter_by",
    "filter_out",
    "filter_by_position",
    "sort_by",
    "sort_along",
    "group_by",
    "group_along",
    "highest",
    "lowest",
    "parallel_to",
    "parallel_to_plane",
    "of_kind",
)
# Vertices have no direction or kind to select by.
VERTEX_SELECTION = tuple(name for name in SELECTION if name not in ("parallel_to", "parallel_to_plane", "of_kind"))
RECORDED = {
    golf_py.Part: PART,
    golf_py.Face: FACE,
    golf_py.Edge: EDGE,
    golf_py.FaceList: SELECTION,
    golf_py.EdgeList: SELECTION,
    golf_py.VertexList: VERTEX_SELECTION,
}


def _skipped_files():
    """The files whose frames are not the script's: this package's and golf_py's."""
    folders = [Path(__file__).parent, *map(Path, getattr(golf_py, "__path__", []))]
    files = [Path(golf_py.__file__)] if getattr(golf_py, "__file__", None) else []
    # Frames give paths as they were imported: match both those and the resolved ones.
    folders = {str(form) + os.sep for folder in folders for form in (folder, folder.resolve())}
    files = {str(form) for file in files for form in (file, file.resolve())}
    return tuple(folders), files


class Recorder:
    """Joins the queries of a build into records and sends each with `send`, in order.

    A record waits until its part is placed into an assembly, so that it names the part as its
    `part_shown` record does; at the end, a part never placed is named by its own name. Threads may
    call it at the same time: their calls are recorded one at a time.
    """

    def __init__(self, target, send, root):
        self.target = target
        self.send = send
        self.root = Path(root).resolve()
        self.records = []
        self.made = 0
        # The placed parts by id, each with its path. Holding the part keeps its id from being
        # given to another object.
        self.paths = {}
        # Whether this thread is inside a recorded call, whose own calls are not recorded.
        self.local = threading.local()
        self.lock = threading.RLock()
        self.folders, self.files = _skipped_files()

    def placed(self, part, path):
        """`part` was placed at `path`: records about it can be sent."""
        with self.lock:
            self.paths.setdefault(id(part), (part, path))
            self._flush(len(self.records) - 1)

    def moved(self, old, new):
        """The part sent at path `old` is now sent at `new`: later records name it there."""
        with self.lock:
            for key, (part, path) in self.paths.items():
                if path == old:
                    self.paths[key] = (part, new)

    def finish(self):
        """Sends every record left."""
        with self.lock:
            self._flush(len(self.records), final=True)

    def call(self, cls, name, receiver, args, kwargs, result):
        """Records the call `receiver.name(*args, **kwargs)` that gave `result`."""
        # Past the limit, calls still join the last record; only new records are refused.
        if (self.made >= MAX_RECORDS and not self.records) or getattr(self.local, "inside", False):
            return
        self.local.inside = True
        try:
            with self.lock:
                self._call(cls, name, receiver, args, kwargs, result)
        except Exception as error:
            print(f"golf live: could not record a query for the page: {error}", file=sys.stderr)
        finally:
            self.local.inside = False

    def _call(self, cls, name, receiver, args, kwargs, result):
        part = receiver if cls is golf_py.Part else (args[0] if args else kwargs.get("part"))
        if not isinstance(part, golf_py.Part):
            return
        last = self.records[-1] if self.records else None
        # Past the limit, only a call on the last record's part can join it: skip the frame walk.
        if self.made >= MAX_RECORDS and (last is None or last["object"] is not part):
            return
        line = self._line()
        if last is None or last["line"] != line or last["object"] is not part:
            if self.made >= MAX_RECORDS:
                return
            self.made += 1
            self._flush(len(self.records))
            last = {"object": part, "faces": {}, "line": line}
            self.records.append(last)
        last["call"] = f"{cls.__name__}.{name}"
        faces = last["faces"]
        if cls is golf_py.FaceList:
            # A narrower selection replaces the one it was made from.
            for face in _keys(part, receiver):
                faces.pop(face, None)
        for face in _faces(cls, name, receiver, part, args, kwargs, result):
            if len(faces) < MAX_FACES:
                faces[face] = None

    def _line(self):
        frame = sys._getframe(3)
        while frame is not None:
            name = frame.f_code.co_filename
            if name in self.files or any(name.startswith(folder) for folder in self.folders):
                frame = frame.f_back
                continue
            path = Path(name)
            if path.is_absolute() and path.is_relative_to(self.root):
                name = path.relative_to(self.root).as_posix()
            return f"{name}:{frame.f_lineno}"
        return "?"

    def _flush(self, closed, final=False):
        """Sends the records before index `closed` whose parts are known, in order, stopping at the
        first part not yet placed; with `final`, sends them all."""
        sent = 0
        for record in self.records[:closed]:
            part = record["object"]
            _, path = self.paths.get(id(part), (None, None))
            if path is None and not final:
                break
            if path is None:
                path = part.name() or None
            self.send(
                {
                    "query": {
                        "target": self.target,
                        "part": path,
                        "faces": list(record["faces"]),
                        "call": record["call"],
                        "line": record["line"],
                    }
                }
            )
            sent += 1
        del self.records[:sent]


def _keys(part, faces):
    """The record keys of `faces` as they are in `part`: a split face gives each of its pieces, a
    removed one none. Handles from another part give none."""
    if not faces:
        return []
    try:
        current = part.resolve(list(faces))
    except golf_py.GolfError:
        return []
    return [face.debug_record_key().text() for face in current if isinstance(face, golf_py.Face)]


def _faces(cls, name, receiver, part, args, kwargs, result):
    """The record keys of the faces of `part` the call selected or measured."""
    if cls is golf_py.Part:
        if name == "distance_to":
            other = args[0] if args else kwargs.get("other")
            return _keys(part, result.faces() if other is part else result.faces()[:1])
        if name == "measure":
            selections = args[0] if args else kwargs.get("selections", [])
            return _keys(part, [item for item in selections if isinstance(item, golf_py.Face)])
        return []
    if cls is golf_py.Face:
        faces = [receiver]
        if name in ("distance_to", "is_coaxial"):
            other = args[1] if len(args) > 1 else kwargs.get("other")
            other_part = args[2] if len(args) > 2 else kwargs.get("other_part")
            if isinstance(other, golf_py.Face) and (other_part is None or other_part is part):
                faces.append(other)
        return _keys(part, faces)
    if cls is golf_py.Edge:
        return _keys(part, result) if name == "faces" else []
    if cls is golf_py.FaceList:
        if isinstance(result, list):
            return _keys(part, [face for group in result for face in group])
        return _keys(part, result)
    return []


def _wrap(recorder, cls, name, method):
    def recorded(receiver, *args, **kwargs):
        result = method(receiver, *args, **kwargs)
        recorder.call(cls, name, receiver, args, kwargs, result)
        return result

    recorded.__name__ = name
    recorded.__doc__ = method.__doc__
    return recorded


def patch(recorder):
    """Replaces the recorded methods with ones that tell `recorder`; returns what restores them."""
    originals = [(cls, name, getattr(cls, name)) for cls, names in RECORDED.items() for name in names]
    try:
        for cls, name, method in originals:
            setattr(cls, name, _wrap(recorder, cls, name, method))
    except BaseException:
        restore(originals)
        raise
    return originals


def restore(originals):
    for cls, name, method in originals:
        setattr(cls, name, method)
