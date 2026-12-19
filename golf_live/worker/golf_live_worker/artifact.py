# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Persist trusted Python model values and their native geometry in an ordinary pickle."""

import copyreg
import errno
import hashlib
import io
import json
import os
import pickle
import re
import sys
import uuid
from contextlib import contextmanager
from dataclasses import fields, is_dataclass
from pathlib import Path
from types import FunctionType, GetSetDescriptorType, MemberDescriptorType, MethodType, ModuleType

import golf_py

from .__main__ import read_build_id

SCHEMA = 3
PICKLE_PROTOCOL = 5
GOLF_PROTOCOL = Path(__file__).with_name("protocol_version.txt").read_text().strip()

# The native reader uses the same envelope. Both arguments use BINBYTES8 so the geometry
# starts at a fixed offset and neither reader needs to run the pickle to find it.
_MODEL_PREFIX = (
    pickle.PROTO
    + bytes([PICKLE_PROTOCOL])
    + pickle.GLOBAL
    + b"golf_live_worker.artifact\n_restore_model\n"
    + pickle.BINBYTES8
)
_MODEL_SUFFIX = pickle.TUPLE2 + pickle.REDUCE + pickle.STOP
_GEOMETRY_OFFSET = len(_MODEL_PREFIX) + 8


def file_module_name(relative):
    return "_golf_file_" + hashlib.sha256(relative.encode()).hexdigest()


def _geometry_names(value):
    names = {}
    seen = set()

    def visit(obj, path):
        if id(obj) in seen:
            return
        seen.add(id(obj))
        if isinstance(obj, golf_py.Part):
            names[id(obj)] = path or "part"
        elif isinstance(obj, dict):
            for key, child in obj.items():
                if isinstance(key, (str, int)):
                    visit(child, f"{path}.{key}" if path else str(key))
        elif isinstance(obj, (tuple, list)):
            for index, child in enumerate(obj):
                visit(child, f"{path}[{index}]")
        elif is_dataclass(obj) and not isinstance(obj, type):
            for field in fields(obj):
                visit(getattr(obj, field.name), f"{path}.{field.name}" if path else field.name)

        elif type(obj).__module__ != "builtins" and not isinstance(
            obj, (type, FunctionType, MethodType, ModuleType, golf_py.Assembly)
        ):
            # Read stored attributes only. Properties may perform arbitrary work.
            for cls in type(obj).__mro__:
                namespace = vars(cls).get("__dict__")
                if isinstance(namespace, GetSetDescriptorType):
                    for key, child in namespace.__get__(obj).items():
                        if isinstance(key, str):
                            visit(child, f"{path}.{key}" if path else key)
                for key, descriptor in vars(cls).items():
                    if isinstance(descriptor, MemberDescriptorType):
                        try:
                            child = descriptor.__get__(obj)
                        except AttributeError:
                            continue
                        visit(child, f"{path}.{key}" if path else key)

    visit(value, "")
    return names


# Handle pickles contain identity only. Bind them if their part is present independently.
_HANDLES = (
    golf_py.Face,
    golf_py.Edge,
    golf_py.Vertex,
    golf_py.Body,
    golf_py.Sheet,
    golf_py.Wireframe,
    golf_py.Mark,
    golf_py.Sketch,
    golf_py.Chain,
    golf_py.Features,
    golf_py.Hole,
    golf_py.HoleStep,
    golf_py.ThinWall,
    golf_py.Pocket,
    golf_py.Fillet,
    golf_py.Chamfer,
    golf_py.Blend,
    golf_py.Thread,
    golf_py.SharpCorner,
    golf_py.FeatureFaces,
    golf_py.FeatureSkipped,
    golf_py.FeatureDiagnostic,
)


class _HandleStream:
    def __init__(self, stream):
        self.stream = stream


class _ModelPickler(pickle.Pickler):
    """Pickles a return value in one pass, with its parts, assemblies and placements as references.

    References number each kind in the order the pickle finds them. The value's own parts and
    assemblies are shown. Detached placements can also reach private definitions.
    `metadata` records where `geometry` stores each part it numbered.
    """

    def __init__(self, stream, value):
        super().__init__(stream, protocol=PICKLE_PROTOCOL)
        self.names = _geometry_names(value)
        self.parts = []
        self.shown = []
        self.assemblies = []
        self.placements = []
        self.references = {}
        self.shown_assemblies = None
        self.handle_streams = {}

    def reducer_override(self, obj):
        # A comparison binds each side to its own history, which may hold no handle at all.
        if isinstance(obj, golf_py.EntityMatches):
            restore, (saved,) = copyreg.dispatch_table[type(obj)](obj)
            before, after = golf_py._entity_matches_streams(obj)
            return restore, (saved, self._history(before), self._history(after))
        if not isinstance(obj, _HANDLES):
            return NotImplemented
        restore, (identity,) = copyreg.dispatch_table[type(obj)](obj)
        return restore, (identity, self._history(golf_py._handle_stream(obj)))

    def _history(self, stream):
        if stream not in self.handle_streams:
            self.handle_streams[stream] = _HandleStream(stream)
        return self.handle_streams[stream]

    def persistent_id(self, obj):
        if isinstance(obj, _HandleStream):
            return "history", obj.stream
        if isinstance(obj, golf_py.Part):
            shown = self.shown_assemblies is None
            kind, collection = "part", self.parts
        elif isinstance(obj, golf_py.Assembly):
            kind, collection = "assembly", self.assemblies
        elif isinstance(obj, golf_py.Placement):
            kind, collection = "placement", self.placements
        else:
            return None
        key = id(obj)
        if key not in self.references:
            self.references[key] = (kind, len(collection))
            collection.append(obj)
            if kind == "part":
                self.shown.append(shown)
        elif kind == "part" and shown:
            self.shown[self.references[key][1]] = True
        return self.references[key]

    def metadata(self, value_bytes):
        """The metadata to store before `value_bytes`: where each part is stored, then each
        placement's row. Parts and assemblies found from here on are kept without being shown."""
        self.shown_assemblies = len(self.assemblies)
        rows = io.BytesIO()
        _RowPickler(rows, self).dump(self._placement_rows())
        # All explicit roots and placement targets are now known, including parts
        # encountered after their handles. Only reference existing definitions.
        bindings = {}
        if self.handle_streams:
            bindings = {
                part.part_stream(): index
                for index, part in enumerate(self.parts)
                if part.part_stream() in self.handle_streams
            }
        positions = {index: position for position, index in enumerate(self._stored())}
        header = pickle.dumps(
            ([positions[index] for index in range(len(self.parts))], bindings), protocol=PICKLE_PROTOCOL
        )
        return header + rows.getvalue() + value_bytes

    def _placement_rows(self):
        # A placement of an assembly the model holds is stored as that assembly's child, so that
        # loading gives the same object as the assembly's `placements`.
        wanted = {id(placement) for placement in self.placements}
        attached = {}
        # An assembly only a placement reaches holds its placements too.
        pending = list(self.assemblies) + [
            placement.target for placement in self.placements if isinstance(placement.target, golf_py.Assembly)
        ]
        seen = set()
        while pending:
            assembly = pending.pop()
            if id(assembly) in seen:
                continue
            seen.add(id(assembly))
            for index, placement in enumerate(assembly.placements):
                if id(placement) in wanted:
                    attached.setdefault(id(placement), (assembly, index))
                if isinstance(placement.target, golf_py.Assembly):
                    pending.append(placement.target)
                elif self.handle_streams and placement.target.part_stream() in self.handle_streams:
                    self.persistent_id(placement.target)
        rows = []
        for placement in self.placements:
            if id(placement) in attached:
                rows.append(attached[id(placement)])
            else:
                _, (target, *state) = placement.__reduce__()
                rows.append((target, *state))
        return rows

    def _stored(self):
        return [index for index, shown in enumerate(self.shown) if shown] + [
            index for index, shown in enumerate(self.shown) if not shown
        ]

    def geometry(self):
        stored = self._stored()
        shown = sum(self.shown)
        parts = [
            (part, None if part.name() is not None else self.names.get(id(part), f"part{index}"))
            for index, part in ((index, self.parts[index]) for index in stored[:shown])
        ]
        return golf_py._pickle_assembly(
            parts + [(assembly, None) for assembly in self.assemblies[: self.shown_assemblies]],
            [self.parts[index] for index in stored[shown:]] + self.assemblies[self.shown_assemblies :],
        )


def _drawn_roots(writer):
    """The roots of the saved model `writer` pickled, without those another root places."""
    roots = [part for part, shown in zip(writer.parts, writer.shown) if shown]
    roots += writer.assemblies[: writer.shown_assemblies]
    # As the saved model does, keep only the roots that no root places.
    nested = {}
    pending = [
        placement.target for root in roots if isinstance(root, golf_py.Assembly) for placement in root.placements
    ]
    while pending:
        target = pending.pop()
        if id(target) not in nested:
            nested[id(target)] = target
            if isinstance(target, golf_py.Assembly):
                pending.extend(placement.target for placement in target.placements)
    return [root for root in roots if id(root) not in nested]


def _drawn(roots):
    """Each part the page draws for `roots`, in order: the part, its root, its use path below the
    root, the index of its first drawn node and how many nodes it draws."""
    drawn = 0
    for root in roots:
        if isinstance(root, golf_py.Assembly):
            uses = ((use.part, use.path, use.bodies) for use in root.iter_placed_parts())
        else:
            uses = [(root, (), None)]
        for part, trail, bodies in uses:
            # Each body, sheet and wireframe a use draws is one drawn node.
            count = (
                len(bodies)
                if bodies is not None
                else len(part.product_bodies()) + len(part.product_sheets()) + len(part.product_wireframes())
            )
            yield part, root, trail, drawn, count
            drawn += count


def _pickled(value):
    stream = io.BytesIO()
    writer = _ModelPickler(stream, value)
    writer.dump(value)
    writer.metadata(stream.getvalue())
    return writer


def drawn_occurrence(value, selected, path=()):
    """The page's node path for a selected geometry object, or the use `path` below it.

    Pages draw a saved model as a flat list of bodies, `/0`, `/1` and on, in depth-first order of
    the saved roots. The result is `None` when the selection does not draw exactly one body there.
    """
    roots = _drawn_roots(_pickled(value))
    if not any(root is selected for root in roots):
        return None
    for _, root, trail, drawn, count in _drawn(roots):
        if root is selected and trail == tuple(path):
            return f"/{drawn}" if count == 1 else None
    return None


class _RowPickler(pickle.Pickler):
    """Pickles placement rows with the references of `model`, the pickler of the value."""

    def __init__(self, stream, model):
        super().__init__(stream, protocol=PICKLE_PROTOCOL)
        self.model = model

    def reducer_override(self, obj):
        return self.model.reducer_override(obj)

    def persistent_id(self, obj):
        return self.model.persistent_id(obj)


# The most node ranges a saved model records for the parts its inputs gave it. Past it, the
# manifest says the parts' origins are not known.
MAX_ORIGIN_RANGES = 1024


def input_parts(value):
    """The first drawn node of each part of `value`, a loaded input model, by the part's id."""
    first = {}
    for part, _, _, drawn, _ in _drawn(_drawn_roots(_pickled(value))):
        first.setdefault(id(part), drawn)
    return first


def _origins(roots, inputs):
    """Which drawn nodes of the saved model came from which input: `{"nodes": n, "inputs":
    {argument: [[first, count, first in the input], ...]}}`, the ranges in drawn order, where
    `inputs` gives `input_parts` of each input by argument name. A part counts as the input's
    when the script placed the input's own part object; a part the script made from it, moved or
    cut, is the script's own. `None` when the ranges are more than `MAX_ORIGIN_RANGES`."""
    ranges = {}
    count = 0
    total = 0
    for part, _, _, drawn, nodes in _drawn(roots):
        total = drawn + nodes
        found = next(
            ((argument, first[id(part)]) for argument, first in inputs.items() if id(part) in first),
            None,
        )
        if found is None or not nodes:
            continue
        argument, start = found
        rows = ranges.setdefault(argument, [])
        if rows and rows[-1][0] + rows[-1][1] == drawn and rows[-1][2] + rows[-1][1] == start:
            rows[-1][1] += nodes
            continue
        count += 1
        if count > MAX_ORIGIN_RANGES:
            return None
        rows.append([drawn, nodes, start])
    return {"nodes": total, "inputs": ranges}


class _ModelReader(pickle.Unpickler):
    """Reads a saved model's value. `read_only` gives the saved part versions and placements that
    refuse changes, as an analysis reads its inputs; otherwise each load gets editable forks."""

    def __init__(self, serialized, geometry, file_modules=None, load_file_module=None, *, read_only=False):
        stream = io.BytesIO(serialized)
        header = pickle.load(stream)
        if type(header) is not tuple or len(header) != 2:
            raise pickle.UnpicklingError("invalid Golf model header")
        positions, bindings = header
        if type(bindings) is not dict or any(type(key) is not str for key in bindings):
            raise pickle.UnpicklingError("invalid Golf handle bindings")
        parts, assemblies, self.display = geometry.restore(read_only)
        # Parts only assemblies reach are stored after those the pickle numbered.
        if (
            type(positions) is not list
            or any(type(position) is not int or not 0 <= position < len(parts) for position in positions)
            or len(set(positions)) != len(positions)
        ):
            raise pickle.UnpicklingError("invalid Golf part positions")
        self.geometry = {"part": [parts[position] for position in positions], "assembly": assemblies}
        self.bindings = {stream: self.persistent_load(("part", index)) for stream, index in bindings.items()}
        self.file_modules = file_modules
        self.load_file_module = load_file_module
        rows = _RowReader(stream, self).load()
        self.geometry["placement"] = [
            target.placements[state[0]]
            if isinstance(target, golf_py.Assembly) and len(state) == 1
            else _detached_placement(target, state, read_only)
            for target, *state in rows
        ]
        super().__init__(stream)

    def find_class(self, module, name):
        if self.load_file_module is not None and module in self.file_modules:
            self.load_file_module(self.file_modules[module])
        return super().find_class(module, name)

    def persistent_load(self, reference):
        kind, index = reference
        if kind == "history":
            return self.bindings.get(index)
        if type(index) is not int or index < 0 or kind not in self.geometry:
            raise pickle.UnpicklingError(f"invalid Golf geometry reference {reference!r}")
        try:
            return self.geometry[kind][index]
        except IndexError as error:
            raise pickle.UnpicklingError(f"invalid Golf geometry reference {reference!r}") from error


def _detached_placement(target, state, read_only):
    placement = golf_py._restore_placement(target, *state)
    if read_only:
        golf_py._read_only_placement(placement)
    return placement


class _RowReader(pickle.Unpickler):
    """Loads placement rows with the references of `model`, the reader of the value."""

    def __init__(self, stream, model):
        super().__init__(stream)
        self.model = model

    def find_class(self, module, name):
        return self.model.find_class(module, name)

    def persistent_load(self, reference):
        return self.model.persistent_load(reference)


def _restore_model(geometry, metadata):
    """Restore the build function's return value when Python loads the pickle directly."""
    return _ModelReader(metadata, golf_py._decode_assembly(geometry)).load()


def _model_slices(serialized):
    if not serialized.startswith(_MODEL_PREFIX) or len(serialized) < _GEOMETRY_OFFSET:
        raise ValueError("Invalid model pickle header")
    geometry_end = _GEOMETRY_OFFSET + int.from_bytes(serialized[len(_MODEL_PREFIX) : _GEOMETRY_OFFSET], "little")
    metadata_start = geometry_end + 9
    if geometry_end <= _GEOMETRY_OFFSET or serialized[geometry_end : geometry_end + 1] != pickle.BINBYTES8:
        raise ValueError("Invalid geometry length in model pickle")
    metadata_length = int.from_bytes(serialized[geometry_end + 1 : metadata_start], "little")
    metadata_end = metadata_start + metadata_length
    if (
        not metadata_length
        or metadata_end + len(_MODEL_SUFFIX) != len(serialized)
        or not serialized.endswith(_MODEL_SUFFIX)
    ):
        raise ValueError("Invalid metadata length in model pickle")
    return slice(_GEOMETRY_OFFSET, geometry_end), slice(metadata_start, metadata_end)


def _encode_model(geometry, metadata):
    serialized = b"".join(
        (
            _MODEL_PREFIX,
            len(geometry).to_bytes(8, "little"),
            geometry,
            pickle.BINBYTES8,
            len(metadata).to_bytes(8, "little"),
            metadata,
            _MODEL_SUFFIX,
        )
    )
    geometry_slice, _ = _model_slices(serialized)
    return serialized, {"offset": geometry_slice.start, "length": geometry_slice.stop - geometry_slice.start}


@contextmanager
def _locked(folder, *, shared=False, name=".lock", blocking=True):
    with (folder / name).open("a+b") as lock:
        if os.name == "nt":
            import ctypes
            import msvcrt
            from ctypes import wintypes

            class Overlapped(ctypes.Structure):
                _fields_ = [
                    ("internal", ctypes.c_size_t),
                    ("internal_high", ctypes.c_size_t),
                    ("offset", wintypes.DWORD),
                    ("offset_high", wintypes.DWORD),
                    ("event", wintypes.HANDLE),
                ]

            kernel = ctypes.WinDLL("kernel32", use_last_error=True)
            acquire = kernel.LockFileEx
            acquire.argtypes = [
                wintypes.HANDLE,
                wintypes.DWORD,
                wintypes.DWORD,
                wintypes.DWORD,
                wintypes.DWORD,
                ctypes.POINTER(Overlapped),
            ]
            acquire.restype = wintypes.BOOL
            handle = msvcrt.get_osfhandle(lock.fileno())
            flags = (0 if shared else 2) | (0 if blocking else 1)
            offset = Overlapped()
            if not acquire(handle, flags, 0, 1, 0, ctypes.byref(offset)):
                error = ctypes.get_last_error()
                if error == 33 and not blocking:  # ERROR_LOCK_VIOLATION
                    raise BlockingIOError(errno.EAGAIN, "File lock is held")
                raise ctypes.WinError(error)
        else:
            import fcntl

            mode = fcntl.LOCK_SH if shared else fcntl.LOCK_EX
            fcntl.flock(lock, mode if blocking else mode | fcntl.LOCK_NB)
        yield


def _replace(path, data, *, mode=0o600):
    staged = path.with_name(f".golf-write-{uuid.uuid4().hex}")
    descriptor = os.open(staged, os.O_WRONLY | os.O_EXCL | os.O_CREAT, mode)
    try:
        with os.fdopen(descriptor, "wb") as stream:
            if path.exists():
                os.chmod(staged, path.stat().st_mode & 0o777)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(staged, path)
    finally:
        staged.unlink(missing_ok=True)


def _build_id():
    return read_build_id(Path(__file__).resolve().parent)


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _reclaim_payloads(folder, active):
    try:
        for old in folder.iterdir():
            if old != active and re.fullmatch(
                r"(?:[a-f0-9]{64}\.(?:golf-transfer|pickle)|\.golf-write-[a-f0-9]{32})", old.name
            ):
                try:
                    old.unlink()
                except OSError as error:
                    print(f"warning: could not remove old model payload {old}: {error}", file=sys.stderr)
    except OSError as error:
        print(f"warning: could not list old model payloads in {folder}: {error}", file=sys.stderr)


def _check_model_destination(folder):
    current = folder / "manifest.json"
    for temp in folder.glob(".golf-write-*"):
        if re.fullmatch(r"\.golf-write-[a-f0-9]{32}", temp.name) and temp.is_file():
            temp.unlink()
    if current.exists():
        prior = json.loads(current.read_bytes())
        prior_payloads = prior.get("payloads") if isinstance(prior, dict) else None
        # Recognize old model directories so a rebuild can replace them without reading either old payload.
        owned = isinstance(prior_payloads, dict) and (
            (prior.get("schema") in (2, SCHEMA) and set(prior_payloads) == {"python"})
            or (prior.get("schema") == 1 and set(prior_payloads) == {"geometry", "python"})
        )
        if not owned:
            raise ValueError(f"Refusing to replace a foreign manifest at {current}")
    elif any(child.name not in {".lock", "payloads"} for child in folder.iterdir()):
        raise ValueError(f"Output directory already contains unrelated files: {folder}")


def save_model(folder, value, provenance, inputs=None):
    """Publish one pickle containing the return value and its geometry. `inputs`, the
    `input_parts` of each input by argument name, records in `provenance["parts"]` which drawn
    nodes came from which input (`_origins`)."""
    from . import scratch

    scratch.check("save a model")
    stream = io.BytesIO()
    try:
        writer = _ModelPickler(stream, value)
        writer.dump(value)
        metadata = writer.metadata(stream.getvalue())
    except (pickle.PicklingError, AttributeError, TypeError) as error:
        error.add_note(f"Cannot pickle the model for {folder}.")
        raise
    if inputs is not None:
        provenance = {**provenance, "parts": _origins(_drawn_roots(writer), inputs)}
    serialized, snapshot = _encode_model(writer.geometry(), metadata)
    fingerprint = _digest(serialized)
    manifest = {
        "schema": SCHEMA,
        "build_id": _build_id(),
        "golf_protocol": GOLF_PROTOCOL,
        "pickle_protocol": PICKLE_PROTOCOL,
        "python_version": list(sys.version_info[:2]),
        "fingerprint": fingerprint,
        "payloads": {"python": fingerprint},
        "snapshot": snapshot,
        "provenance": provenance,
    }
    encoded = json.dumps(manifest, indent=2, allow_nan=False).encode() + b"\n"
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    with _locked(folder):
        _check_model_destination(folder)
        payloads = folder / "payloads"
        if payloads.is_symlink():
            raise ValueError(f"Cannot publish to a linked payload directory: {payloads}")
        payloads.mkdir(exist_ok=True)
        path = payloads / (fingerprint + ".pickle")
        if path.is_symlink() or not path.is_file() or _digest(path.read_bytes()) != fingerprint:
            _replace(path, serialized)
        _replace(folder / "manifest.json", encoded)
        _reclaim_payloads(payloads, path)
    return manifest


def _payload(folder, manifest):
    digest = manifest["fingerprint"]
    rebuild = manifest.get("provenance", {}).get("command", "golf build")
    try:
        path = (folder / "payloads" / (digest + ".pickle")).resolve(strict=True)
        if not path.is_relative_to(folder.resolve()):
            raise ValueError(f"The python payload leaves {folder}. Rebuild with {rebuild}")
        data = path.read_bytes()
    except OSError as error:
        raise ValueError(f"Cannot read the python payload at {folder}. Rebuild with {rebuild}") from error
    if _digest(data) != digest:
        raise ValueError(f"Corrupt python payload. Rebuild with {rebuild}")
    try:
        geometry, metadata = _model_slices(data)
    except ValueError as error:
        raise ValueError(f"Invalid model pickle at {folder}. Rebuild with {rebuild}") from error
    snapshot = manifest.get("snapshot")
    if (
        not isinstance(snapshot, dict)
        or type(snapshot.get("offset")) is not int
        or type(snapshot.get("length")) is not int
        or snapshot != {"offset": geometry.start, "length": geometry.stop - geometry.start}
    ):
        raise ValueError(f"Invalid model snapshot range in {folder}. Rebuild with {rebuild}")
    return data, geometry, metadata


@contextmanager
def _snapshot(folder):
    if not (folder / "manifest.json").is_file():
        raise FileNotFoundError(f"No model at {folder}. Run golf build first.")
    with _locked(folder, shared=True):
        manifest = json.loads((folder / "manifest.json").read_bytes())
        rebuild = manifest.get("provenance", {}).get("command", "golf build")
        if manifest.get("build_record", {}).get("retained") is False:
            raise ValueError(f"Intermediate pickle at {folder} was evicted. Run {rebuild} to retain the output.")
        if (
            manifest.get("schema") != SCHEMA
            or manifest.get("golf_protocol") != GOLF_PROTOCOL
            or manifest.get("build_id") != _build_id()
        ):
            if manifest.get("kind") == "snapshot":
                raise ValueError(
                    f"Snapshot at {folder} requires Golf build {manifest.get('build_id')} and protocol {manifest.get('golf_protocol')}"
                )
            raise ValueError(f"Incompatible model at {folder}. Rebuild with {rebuild}")
        fingerprint = manifest.get("fingerprint")
        if (
            not isinstance(fingerprint, str)
            or not re.fullmatch(r"[0-9a-f]{64}", fingerprint)
            or manifest.get("payloads") != {"python": fingerprint}
        ):
            raise ValueError(f"Invalid model fingerprint in {folder}. Rebuild with {rebuild}")
        yield manifest


def read_geometry_frame(folder):
    folder = Path(folder)
    with _snapshot(folder) as manifest:
        data, geometry, _ = _payload(folder, manifest)
        fingerprint = manifest["fingerprint"]
    return data[geometry], fingerprint


def read_geometry(folder):
    frame, fingerprint = read_geometry_frame(folder)
    return golf_py._restore_assembly(frame)[2], fingerprint


def _check_python_envelope(manifest, label):
    version = manifest.get("python_version")
    protocol = manifest.get("pickle_protocol")
    if protocol == PICKLE_PROTOCOL and version == list(sys.version_info[:2]):
        return
    if manifest.get("kind") == "snapshot":
        required = ".".join(map(str, version or []))
        raise ValueError(f"Snapshot {label} requires Python {required} and pickle protocol {protocol}")
    rebuild = manifest.get("provenance", {}).get("command", "golf build")
    raise ValueError(f"Incompatible model at {label}. Rebuild with {rebuild}")


class ModelArtifact:
    """The immutable model snapshot read by one analysis or pytest session."""

    def __init__(self, folder, *, load_file_module=None):
        folder = Path(folder)
        with _snapshot(folder) as manifest:
            self.manifest = manifest
            _check_python_envelope(manifest, folder)
            data, geometry, metadata = _payload(folder, manifest)
        try:
            self.geometry = golf_py._decode_assembly(data[geometry])
        except (OSError, golf_py.GolfError) as error:
            rebuild = manifest.get("provenance", {}).get("command", "golf build")
            raise ValueError(f"Cannot decode model geometry at {folder}. Rebuild with {rebuild}") from error
        self.metadata = data[metadata]
        self.load_file_module = load_file_module
        self.file_modules = {
            file_module_name(source): source for source in manifest["provenance"].get("file_modules", [])
        }

    def load(self, *, read_only=False):
        return self.load_with_display(read_only=read_only)[0]

    def load_with_display(self, *, read_only=False):
        """Restore the value and its exact catalog root together, preserving object identity.
        `read_only` gives the saved part versions, whose ids match the saved model's, and
        assemblies and placements that refuse changes; otherwise each load is an editable fork."""
        reader = _ModelReader(
            self.metadata, self.geometry, self.file_modules, self.load_file_module, read_only=read_only
        )
        return reader.load(), reader.display
