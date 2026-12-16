# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Collect CAD importer diagnostics for a model build."""

import collections
import contextlib
import functools
import gzip
import hashlib
import re
import sys
from contextvars import ContextVar
from pathlib import Path

import golf_py

from .targets import file_hash, logical_path

# The numbers of a `StepImport`'s report given for each STEP file a script reads.
STEP_REPORT = (
    "num_faces",
    "faces_skipped",
    "num_edges",
    "recognised",
    "surfaces_recognised",
    "tolerances_raised",
    "largest_gap",
    "tolerances_raised_to_faces",
    "largest_face_gap",
    "largest_recognised",
    "tolerances_capped",
    "largest_stated_tolerance",
    "edges_lowered",
    "slivers_collapsed",
    "widest_sliver",
    "slivers_kept",
)


_step_source = ContextVar("step_source", default=None)
_XT_SUFFIXES = {".x_t", ".x_b", ".xmt_txt", ".xmt_bin"}


def feature_definitions(assembly, whitelist=None, blacklist=None):
    """Select STEP definitions for recognition. Keep original indices for diagnostics."""
    for key, names in (("whitelist", whitelist), ("blacklist", blacklist)):
        if names is not None and (not isinstance(names, list) or not all(isinstance(n, str) for n in names)):
            raise ValueError(f"{key} must be a list of part names")
    if whitelist is not None and blacklist is not None:
        raise ValueError("whitelist and blacklist are mutually exclusive; remove whitelist to use blacklist")
    allowed = None if whitelist is None else set(whitelist)
    excluded = set(blacklist or ())
    selected = []
    seen = set()
    for index, part in enumerate(assembly.iter_unique_parts(), 1):
        name = part.name()
        seen.add(name)
        if (allowed is None or name in allowed) and name not in excluded:
            selected.append((index, part))
    for key, names in (("whitelist", allowed), ("blacklist", excluded)):
        missing = (names or set()) - seen
        if missing:
            print(f"Warning: {key} names not found in STEP definitions: {sorted(missing)!r}", file=sys.stderr)
    if len(selected) >= 100:
        print(
            f"Warning: feature detection on {len(selected)} unique STEP definitions can take a long time "
            "and may exceed the script timeout. In pyproject.toml, set the model target's "
            'params = { occlusion = false, whitelist = ["Bracket"] } using the exact part names you need. '
            "Use whitelist = [] to import the full assembly without feature detection.",
            file=sys.stderr,
            flush=True,
        )
    return selected


def _cadir(path):
    return path.name.lower().endswith(".cadir.json")


def _known_single_file(path):
    if _cadir(path):
        return True
    # The generic reader can find a SolidWorks component tree even in a file
    # with a different extension. Treat containers as potentially multi-file.
    if path.suffix.lower() not in _XT_SUFFIXES:
        return False
    with path.open("rb") as stream:
        header = stream.read(64)
    return (
        header.startswith(b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ") or re.match(rb"T[0-9]+ : TRANSMIT FILE", header) is not None
    )


def read_step_asset(path):
    """Import a STEP file or a gzip-compressed STEP file from a project."""
    path = Path(path).absolute()
    if path.suffix.lower() != ".gz":
        return golf_py.import_step_file(str(path))
    compressed = path.read_bytes()
    data = gzip.decompress(compressed)
    token = _step_source.set((data, path, hashlib.sha256(compressed).hexdigest()))
    try:
        return golf_py.import_step(data)
    finally:
        _step_source.reset(token)


def warning_kind(warning):
    """A reading warning without the instance it names or the numbers in brackets, so that
    warnings of one kind count together."""
    return re.sub(r" \([^)]*\)", "", re.sub(r"^#\d+: ", "", warning))


def step_import(source, imported):
    """What reading a STEP file found: the file (`None` for bytes), its parts, its warnings by
    kind and each of them, and its report. `import_cad_file` imports use the same fields."""
    found = list(imported.warnings())
    return {
        "file": source,
        "parts": sum(1 for _ in imported.assembly.iter_placed_parts()),
        "complete": imported.is_complete(),
        "kinds": dict(collections.Counter(map(warning_kind, found)).most_common()),
        "report": {name: getattr(imported, name)() for name in STEP_REPORT},
        "warnings": found,
    }


@contextlib.contextmanager
def replaced(owner, functions):
    """While open, the attributes of `owner` named in `functions` are those functions."""
    originals = {name: getattr(owner, name) for name in functions}
    for name, function in functions.items():
        setattr(owner, name, function)
    try:
        yield
    finally:
        for name, original in originals.items():
            setattr(owner, name, original)


@contextlib.contextmanager
def recording_step_imports(imports, observed=None, root=None):
    """Observe the bytes consumed by STEP, STL, CADIR and the path-based CAD reader."""
    root = root or Path.cwd()
    originals = {
        name: getattr(golf_py, name)
        for name in (
            "import_step",
            "import_step_file",
            "import_cadir",
            "import_cadir_file",
            "import_cad_file",
            "import_stl",
            "import_stl_file",
        )
    }

    def recorded(name):
        is_file = name.endswith("_file")

        @functools.wraps(originals[name])
        def read(*args, **kwargs):
            if observed is None and "stl" in name:
                return originals[name](*args, **kwargs)
            key = "path" if is_file else "data"
            value = args[0] if args else kwargs.pop(key)
            path = Path(value).absolute() if is_file else None
            cadir_file = name == "import_cadir_file" or (name == "import_cad_file" and _cadir(path))
            if name == "import_cad_file" and not cadir_file:
                # Native container readers resolve components beside this path.
                content_hash = file_hash(path)
                imported = originals[name](str(path), *args[1:], **kwargs)
                single_file = observed is None or _known_single_file(path)
                if file_hash(path) != content_hash:
                    raise ValueError(f"CAD input changed during execution: {logical_path(root, path)}")
                if not single_file:
                    observed.setdefault(
                        "volatile",
                        f"import_cad_file may read companion files for {path.suffix or path.name}; "
                        "capture a snapshot or convert to STEP to reuse this revision",
                    )
            else:
                if cadir_file:
                    # Match golf_cadir_io::MAX_BYTES and let the reader diagnose overflow.
                    with path.open("rb") as stream:
                        data = stream.read(256 * 1024 * 1024 + 1)
                else:
                    data = path.read_bytes() if is_file else value
                content_hash = hashlib.sha256(data).hexdigest()
                binary_import = "import_cadir" if cadir_file else name.removesuffix("_file")
                try:
                    imported = originals[binary_import](data, *args[1:], **kwargs)
                except golf_py.GolfError as error:
                    if is_file and getattr(error, "operation", None) == binary_import:
                        error.operation = name
                        message = str(error)
                        if message.startswith(binary_import + ":"):
                            error.args = (name + message[len(binary_import) :],)
                        error.add_note(f"{name} reading {logical_path(root, path)}")
                    raise
            asset_hash = content_hash
            if name == "import_step" and (gzip_source := _step_source.get()) is not None and gzip_source[0] is data:
                _, path, asset_hash = gzip_source
            source = logical_path(root, path) if path is not None else None
            if observed is not None:
                if source is None:
                    observed.setdefault(
                        "volatile", f"{name} read bytes without a source path; use a file importer for reuse"
                    )
                elif observed["assets"].setdefault(source, asset_hash) != asset_hash:
                    raise ValueError(f"CAD input changed during execution: {source}")
            if "stl" not in name:
                record = step_import(source, imported)
                record["sha256"] = content_hash
                imports.append(record)
            return imported

        return read

    with replaced(golf_py, {name: recorded(name) for name in originals}):
        yield
