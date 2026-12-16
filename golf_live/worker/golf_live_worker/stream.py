# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Sends each part a build places into an assembly, and the geometry queries it makes, to golf live
while a page watches the build.

golf-live sets GOLF_LIVE_STREAM to the folder for the placed parts' transfers when a page is open.
Without it, nothing here runs and `Assembly.place` and the query methods are golf_py's own.

A part's transfer holds the part without its placement, so a part placed many times is written
once. Each `part` line gives the part's path and its location in the outermost assembly known so
far. When an assembly is placed into another, the parts already sent from it are sent again with
the longer path and the combined location, each naming the path it `replaces`.
"""

import hashlib
import os
import sys
import threading
from contextlib import contextmanager
from pathlib import Path

import golf_py

from . import queries

# The environment variable that holds the folder the transfers are written to.
STREAM = "GOLF_LIVE_STREAM"
# A part with a larger transfer is reported as skipped, without its transfer.
MAX_BYTES = 12 * 1024 * 1024
# The most `part` lines one build function sends. Later placements are not sent.
MAX_PARTS = 256
# The deepest assembly nesting followed to find the outermost assembly.
MAX_DEPTH = 64
# The mesh settings of the saved model's transfer the page loads (model_artifacts.rs).
CHORD = 0.1
ANGLE = 15.0


def folder():
    """The folder to write transfers to, or None when no page watches."""
    value = os.environ.get(STREAM)
    return Path(value) if value else None


@contextmanager
def streaming(files, target, send, root=".", sources=None):
    """While open, each `Assembly.place` writes the placed part's transfer into `files` and calls
    `send` with `part` lines for golf-live, and the build's geometry queries are sent as `query`
    lines (see `queries`). Script lines are given relative to `root`. Threads may place parts at
    the same time. `sources` gives, by a part object's id, the input target whose saved model gave
    it, where that saved model is the one the build's last saved model was built from: its lines
    name that target as `input`, as the part is as the saved model has it."""
    place = golf_py.Assembly.place
    recorder = queries.Recorder(target, send, root)
    parts = _Parts(files, target, send, place, recorder, sources or {})

    def placed(assembly, *args, **kwargs):
        placement = place(assembly, *args, **kwargs)
        try:
            # The script's own object, which its queries were made on.
            given = args[0] if args else kwargs.get("target", placement.target)
            parts.placed(assembly, placement, given)
        except Exception as error:
            print(f"golf live: could not send a placed part to the page: {error}", file=sys.stderr)
        return placement

    originals = queries.patch(recorder)
    golf_py.Assembly.place = placed
    try:
        yield
    finally:
        golf_py.Assembly.place = place
        queries.restore(originals)
        try:
            recorder.finish()
        except Exception as error:
            print(f"golf live: could not send the build's queries to the page: {error}", file=sys.stderr)


def matrix(location):
    """The 16 numbers of `location`'s 4x4 matrix, column by column."""
    rows = location.matrix()
    x, y, z = location.position()
    columns = [[*(row[column] for row in rows), 0.0] for column in range(3)]
    return [*columns[0], *columns[1], *columns[2], x, y, z, 1.0]


class _Parts:
    """What one build function has placed: each part's transfer, the assemblies each assembly was
    placed into, and the path each part was last sent with."""

    def __init__(self, files, target, send, place, recorder, sources):
        self.files = files
        self.sources = sources
        self.target = target
        self.send = send
        self.place = place
        self.recorder = recorder
        self.lock = threading.Lock()
        self.sent = 0
        # Each Part's transfer by the part's id and colour. Holding the part keeps its id from
        # being given to another object.
        self.transfers = {}
        # The placements each assembly has in other assemblies, by the assembly's id: each the
        # parent, the placement name and location.
        self.parents = {}
        # The assemblies parts or assemblies were placed into, and those placed, by id. Holding
        # them keeps their ids from being given to other objects.
        self.held = {}

    def placed(self, assembly, placement, given):
        child = placement.target
        with self.lock:
            if self.sent >= MAX_PARTS:
                return
            # The paths and locations of `assembly` in the outermost assemblies it is in.
            outer = self._outer(assembly, 0)
            self.held.setdefault(id(assembly), assembly)
            if isinstance(child, golf_py.Part):
                name = placement.name or child.name() or "part"
                source = self.sources.get(id(given)) or self.sources.get(id(child))
                transfer = self._transfer(child, placement.colour, source)
                for prefix, location in outer:
                    line = self._line([*prefix, name], location * placement.location, transfer)
                    if line is None:
                        return
                self.recorder.placed(given, ".".join([*outer[0][0], name]))
            elif isinstance(child, golf_py.Assembly):
                self.held.setdefault(id(child), child)
                name = placement.name or child.name or "assembly"
                # The parts sent before from `child` are sent again inside `assembly`. Where
                # `child` was outermost, these replace the ones sent with its own paths; a further
                # placement of `child` adds copies.
                first = id(child) not in self.parents
                self.parents.setdefault(id(child), []).append((assembly, name, placement.location))
                for leaf, inner, transfer in self._leaves(child, 0):
                    replaced = ".".join([child.name, *leaf] if child.name else leaf) if first else None
                    for prefix, location in outer:
                        path = [*prefix, name, *leaf]
                        line = self._line(path, location * placement.location * inner, transfer, replaced)
                        if line is None:
                            return
                    if replaced is not None:
                        self.recorder.moved(replaced, ".".join([*outer[0][0], name, *leaf]))

    def _outer(self, assembly, depth):
        """The path segments and location of `assembly` in each outermost assembly it is in."""
        parents = self.parents.get(id(assembly))
        if not parents or depth >= MAX_DEPTH:
            return [([assembly.name] if assembly.name else [], golf_py.Location.IDENTITY)]
        return [
            ([*prefix, name], location * placed)
            for parent, name, placed in parents
            for prefix, location in self._outer(parent, depth + 1)
        ]

    def _leaves(self, assembly, depth):
        """The parts sent from inside `assembly`: each one's path segments and location in it, and
        its transfer."""
        if depth >= MAX_DEPTH:
            return []
        leaves = []
        for placement in assembly.placements:
            child = placement.target
            if isinstance(child, golf_py.Part):
                transfer = self.transfers.get((id(child), placement.colour))
                if transfer is not None:
                    leaves.append(([placement.name or child.name() or "part"], placement.location, transfer[1]))
            elif isinstance(child, golf_py.Assembly):
                self.held.setdefault(id(child), child)
                name = placement.name or child.name or "assembly"
                for leaf, inner, transfer in self._leaves(child, depth + 1):
                    leaves.append(([name, *leaf], placement.location * inner, transfer))
        return leaves

    def _transfer(self, part, colour, source=None):
        """The `blob` or `skipped` fields of `part`'s transfer, written once for each part, and
        `input`, the input target that gave the part, where `source` names one."""
        key = (id(part), colour)
        if key not in self.transfers:
            transfer = _export(self.files, self.place, part, colour)
            if source is not None:
                transfer["input"] = source
            self.transfers[key] = (part, transfer)
        return self.transfers[key][1]

    def _line(self, path, location, transfer, replaces=None):
        """Sends one `part` line; None once the build has sent the most it may."""
        if self.sent >= MAX_PARTS:
            return None
        self.sent += 1
        line = {"target": self.target, "path": ".".join(path), "location": matrix(location), **transfer}
        if replaces is not None:
            line["replaces"] = replaces
        self.send({"part": line})
        return line


def _export(files, place, part, colour):
    """Writes `part`'s transfer, at no placement, into `files` where it is not there already."""
    single = golf_py.Assembly()
    place(single, part, part.name() or "part", None, colour)
    data = golf_py.export_transfer(single, CHORD, ANGLE)
    if len(data) > MAX_BYTES:
        return {"bytes": len(data), "skipped": "too large"}
    digest = hashlib.sha256(data).hexdigest()
    stored = files / digest
    if not stored.is_file() or stored.stat().st_size != len(data):
        files.mkdir(parents=True, exist_ok=True)
        # Another worker may write the same transfer: write a file of our own, then rename it. The
        # page reads it while the build runs; it need not outlive a crash, so it is not synced.
        staged = files / f".{digest}.{os.getpid()}.{threading.get_ident()}"
        try:
            staged.write_bytes(data)
            os.chmod(staged, 0o644)
            os.replace(staged, stored)
        finally:
            staged.unlink(missing_ok=True)
    return {"bytes": len(data), "blob": digest}
