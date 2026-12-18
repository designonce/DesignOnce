# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Analysis results and publication of immutable report snapshots."""

import contextlib
import errno
import json
import re
import shutil
import tempfile
import uuid
from dataclasses import dataclass, field
from pathlib import Path

import golf_py

from . import scratch
from .artifact import _locked, _replace, save_model


@dataclass
class Overlay:
    geometry: golf_py.Part | golf_py.Assembly
    model: str | None = None
    chord: float = 0.1


@dataclass
class Report:
    summary: object
    overlays: dict[str, Overlay] = field(default_factory=dict)
    private: object = None


def _check_comparison(comparison, inputs):
    schema = comparison.get("schema") if isinstance(comparison, dict) else None
    if schema != 2:
        if schema == 1:
            raise ValueError("Assembly comparison schema 1 is no longer supported; expected schema 2")
        raise ValueError(f"Unknown assembly comparison schema {schema!r}; expected schema 2")
    for side in ("before", "after"):
        source = comparison.get(side) or {}
        role = source.get("input")
        if role not in inputs or inputs[role] != source.get("fingerprint") or not source.get("artifact"):
            raise ValueError(f"Assembly comparison does not identify its {side} input")


def _json(value):
    return (json.dumps(value, indent=2, allow_nan=False) + "\n").encode()


def _attempt_active(folder, name):
    if not (folder / name).exists():
        return False
    try:
        with _locked(folder, name=name, shared=True, blocking=False):
            return False
    except OSError as error:
        if error.errno in (errno.EACCES, errno.EAGAIN):
            return True
        raise


def _reclaim(folder, published):
    for staged in folder.glob(".golf-write-*"):
        if re.fullmatch(r"\.golf-write-[0-9a-f]{32}", staged.name) and staged.is_file() and not staged.is_symlink():
            staged.unlink()
    active = set()
    for lease in folder.glob(".attempt-*"):
        token = lease.name.removeprefix(".attempt-")
        if not re.fullmatch("[0-9a-f]{32}", token) or lease.is_symlink():
            continue
        if _attempt_active(folder, lease.name):
            active.add(token)
        else:
            lease.unlink(missing_ok=True)
    generations = folder / "generations"
    if not generations.is_dir() or generations.is_symlink():
        return
    for entry in generations.iterdir():
        match = re.fullmatch(r"(?:\.work-([0-9a-f]{32})-.+|([0-9a-f]{32}))", entry.name)
        if not match or entry.is_symlink() or not entry.is_dir():
            continue
        token = match[1] or match[2]
        if token not in active and token != published:
            shutil.rmtree(entry, ignore_errors=True)


def _state(folder, *, check_running=False):
    path = folder / "manifest.json"
    if path.exists():
        state = json.loads(path.read_bytes())
        if state.get("format") != "golf-report" or state.get("schema") != 1:
            raise ValueError(f"Unrecognized report manifest at {path}")
        attempt = state["attempt"]
        if check_running and attempt["status"] == "running" and attempt.get("lease"):
            token = uuid.UUID(hex=attempt["id"]).hex
            if not _attempt_active(folder, f".attempt-{token}"):
                attempt.update(status="failed", error="Analysis process stopped before publishing")
        return state
    if any(
        child.name != ".lock" and not re.fullmatch(r"\.(?:attempt|golf-write)-[a-f0-9]{32}", child.name)
        for child in folder.iterdir()
    ):
        raise ValueError(f"Report destination contains unrelated files: {folder}")
    return {"format": "golf-report", "schema": 1, "published": None}


def _recover_summary(folder):
    """Finish or roll back the stable JSON copy using the committed generation."""
    journal = folder / ".summary-pending"
    if not journal.exists():
        return
    published = _state(folder)["published"]
    if published is None:
        (folder / "report.json").unlink(missing_ok=True)
    else:
        identifier = uuid.UUID(hex=published["id"]).hex
        data = (folder / "generations" / identifier / "report.json").read_bytes()
        if not (folder / "report.json").is_file() or (folder / "report.json").read_bytes() != data:
            _replace(folder / "report.json", data)
    journal.unlink()


class Publication:
    def __init__(self, folder, provenance, *, commit=contextlib.nullcontext):
        scratch.check("publish a report")
        self.folder = Path(folder)
        self.folder.mkdir(parents=True, exist_ok=True)
        self.token = uuid.uuid4().hex
        self.provenance = provenance
        self.commit = commit
        with _locked(self.folder):
            _recover_summary(self.folder)
            state = _state(self.folder)
            _reclaim(self.folder, (state["published"] or {}).get("id"))
            self.lease_path = self.folder / f".attempt-{self.token}"
            self.lease = _locked(self.folder, name=self.lease_path.name)
            self.lease.__enter__()
            self.previous_status = state.get("attempt", {}).get("status")
            state["attempt"] = {"id": self.token, "status": "running", "lease": True, "provenance": provenance}
            with self.commit():
                _replace(self.folder / "manifest.json", _json(state))

    def close(self):
        if self.lease is not None:
            self.lease.__exit__(None, None, None)
            self.lease = None
            self.lease_path.unlink(missing_ok=True)

    def fail(self, error):
        try:
            with _locked(self.folder):
                _recover_summary(self.folder)
                state = _state(self.folder)
                if state["attempt"]["id"] == self.token and state["attempt"]["status"] == "running":
                    state["attempt"].update(status="failed", error=str(error) or type(error).__name__)
                    with self.commit():
                        _replace(self.folder / "manifest.json", _json(state))
        finally:
            self.close()

    def publish(self, value):
        report = value if isinstance(value, Report) else Report(value)
        summary = _json(report.summary)
        inputs = self.provenance["inputs"]
        if isinstance(report.summary, dict) and "assembly_comparison" in report.summary:
            _check_comparison(report.summary["assembly_comparison"], inputs)
        generations = self.folder / "generations"
        generations.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=generations, prefix=f".work-{self.token}-") as scratch:
            staged = Path(scratch) / self.token
            staged.mkdir()
            (staged / "report.json").write_bytes(summary)
            overlays = {}
            for index, (name, overlay) in enumerate(report.overlays.items()):
                if not isinstance(name, str) or not name or not isinstance(overlay, Overlay):
                    raise ValueError("Each named overlay must be an Overlay with a nonempty string name")
                model = overlay.model
                if model is None and len(inputs) == 1:
                    model = next(iter(inputs))
                if model not in inputs:
                    raise ValueError(f"Overlay {name!r} must name an input model from {list(inputs)}")
                geometry = overlay.geometry
                if isinstance(geometry, golf_py.Part):
                    assembly = golf_py.Assembly(name)
                    assembly.place(geometry)
                    geometry = assembly
                data = golf_py.export_transfer(geometry, chord=overlay.chord)
                golf_py.import_transfer(data)
                filename = f"overlay-{index}.golf-transfer"
                (staged / filename).write_bytes(data)
                overlays[name] = {"model": model, "fingerprint": inputs[model], "file": filename}
            if report.private is not None:
                save_model(staged / "private", report.private, self.provenance)
            with _locked(self.folder):
                state = _state(self.folder)
                if state["attempt"]["id"] != self.token:
                    raise ValueError("A newer analysis superseded this run")
                previous = state["published"]
                staged.rename(generations / self.token)
                state["published"] = {"id": self.token, "overlays": overlays, "provenance": self.provenance}
                state["attempt"]["status"] = "complete"
                journal = self.folder / ".summary-pending"
                _replace(journal, self.token.encode())
                try:
                    _replace(self.folder / "manifest.json", _json(state))
                    _replace(self.folder / "report.json", summary)
                except OSError:
                    _recover_summary(self.folder)
                    if (_state(self.folder)["published"] or {}).get("id") != self.token:
                        raise
                else:
                    journal.unlink()
                if previous and uuid.UUID(hex=previous["id"]).hex == previous["id"]:
                    shutil.rmtree(generations / previous["id"], ignore_errors=True)
        self.close()
        return {"report": str(self.folder / "report.json"), "result": report.summary, "inputs": inputs}


def read_report(folder, current_inputs):
    """Return the public summary and overlay bytes from a single publication."""
    folder = Path(folder)
    if (folder / ".summary-pending").exists():
        with _locked(folder):
            _recover_summary(folder)
    with _locked(folder, shared=True):
        state = _state(folder, check_running=True)
        published = state["published"]
        result = {"status": state["attempt"]["status"], "error": state["attempt"].get("error")}
        if published is None:
            return result
        generation = folder / "generations" / published["id"]
        provenance = published["provenance"]
        stale = {name for name, digest in provenance["inputs"].items() if current_inputs.get(name) != digest}
        summary = json.loads((generation / "report.json").read_bytes())
        comparison = isinstance(summary, dict) and "assembly_comparison" in summary
        visible = result["status"] != "failed"
        if comparison:
            _check_comparison(summary["assembly_comparison"], provenance["inputs"])
            visible = result["status"] == "complete" and not stale
        result.update(
            summary=summary,
            stale_inputs=sorted(stale),
            command=provenance["command"],
            overlays={
                name: {"model": overlay["model"], "geometry": (generation / overlay["file"]).read_bytes()}
                for name, overlay in published["overlays"].items()
                if visible and overlay["model"] not in stale
            },
        )
        return result
