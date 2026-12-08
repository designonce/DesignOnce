# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Collect CAD importer diagnostics for a model build."""

import collections
import contextlib
import functools
import gzip
import hashlib
from contextvars import ContextVar
from pathlib import Path
import re

import golf_py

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


def read_step_asset(path):
    """Import a STEP file or a gzip-compressed STEP file from a project."""
    path = Path(path)
    if path.suffix.lower() != ".gz":
        return golf_py.import_step_file(str(path))
    with gzip.open(path, "rb") as stream:
        data = stream.read()
    token = _step_source.set(path)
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
def recording_step_imports(imports):
    """While open, golf_py's `import_step`, `import_step_file` and `import_cad_file` add what
    they read to `imports`, however the script or its helpers reach them."""

    def recorded(name):
        original = getattr(golf_py, name)
        is_file = name.endswith("_file")

        @functools.wraps(original)
        def read(*args, **kwargs):
            value = args[0] if args else kwargs.get("path" if is_file else "data")
            path = Path(value) if is_file else _step_source.get()
            before = path.stat() if is_file else None
            imported = original(*args, **kwargs)
            if is_file:
                with path.open("rb") as stream:
                    digest = hashlib.file_digest(stream, "sha256").hexdigest()
                after = path.stat()
                if (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) != (
                    after.st_dev,
                    after.st_ino,
                    after.st_size,
                    after.st_mtime_ns,
                ):
                    raise ValueError(f"Input changed during CAD import: {path}")
            else:
                digest = hashlib.sha256(value).hexdigest()
            source = None
            if path is not None:
                absolute = path.resolve()
                source = (
                    absolute.relative_to(Path.cwd()).as_posix()
                    if absolute.is_relative_to(Path.cwd())
                    else str(absolute)
                )
            record = step_import(source, imported)
            record["sha256"] = digest
            imports.append(record)
            return imported

        return read

    names = ("import_step", "import_step_file", "import_cad_file")
    with replaced(golf_py, {name: recorded(name) for name in names}):
        yield
