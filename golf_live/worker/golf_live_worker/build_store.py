# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Storage for published models, immutable snapshots, and intermediate cache records."""

import contextlib
import errno
import json
import os
import re
import shutil
import tempfile
import uuid
from pathlib import Path

from .artifact import SCHEMA, _check_model_destination, _locked, _reclaim_payloads, _replace
from .report import _json, _recover_summary, _state
from .targets import digest, file_hash, verify_search


def manifest(folder):
    try:
        return json.loads((folder / "manifest.json").read_bytes())
    except FileNotFoundError:
        return {}


def payload(folder, state):
    key = state.get("fingerprint", "")
    if not isinstance(key, str) or not re.fullmatch("[0-9a-f]{64}", key) or state.get("payloads") != {"python": key}:
        raise ValueError(f"Invalid pickle fingerprint in {folder}")
    path = folder / "payloads" / (key + ".pickle")
    if path.parent.is_symlink():
        raise ValueError(f"Cannot publish to a linked payload directory: {path.parent}")
    return path


def link(source, destination):
    destination.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.link(source, destination)
    except OSError:
        shutil.copyfile(source, destination)


def publish_pickle(source, folder, state):
    # Payloads are replaced by rename and never rewritten in place, because comparison snapshots
    # share their inode.
    destination = payload(folder, state)
    destination.parent.mkdir(exist_ok=True)
    if destination.is_symlink() or not destination.exists() or file_hash(destination) != state["fingerprint"]:
        staging = destination.with_name(".golf-write-" + uuid.uuid4().hex)
        try:
            link(source, staging)
            os.replace(staging, destination)
        finally:
            staging.unlink(missing_ok=True)


def check_destination(folder, previous, report):
    if report:
        _recover_summary(folder)
        return _state(folder)
    _check_model_destination(folder)
    return previous


def load_cost(commit_dir, name, fingerprint):
    path = commit_dir / "load-times" / digest(name)
    if path.is_file():
        record = json.loads(path.read_bytes())
        if record["fingerprint"] == fingerprint:
            return record["seconds"]
    return None


def store_load_cost(commit_dir, name, fingerprint, seconds):
    folder = commit_dir / "load-times"
    folder.mkdir(exist_ok=True)
    _replace(folder / digest(name), _json({"fingerprint": fingerprint, "seconds": seconds}))


def retention(policy, observed, size, requested, read_seconds=None):
    if requested:
        return True, "explicit output"
    if policy is True:
        return True, "cache = true"
    if policy == "auto":
        # Include the cost of moving compressed bytes on a modest disk (64 MiB/s).
        worth_keeping = observed["build_seconds"] >= max(
            0.1, observed["write_seconds"] + (read_seconds or 0), size / (64 * 1024 * 1024)
        )
        return (
            worth_keeping,
            "auto: rebuild cost exceeds storage cost" if worth_keeping else "auto: inexpensive to rebuild",
        )
    return False, f"cache = {str(policy).lower()}"


def generation(state):
    revision = state.get("build_record", {}).get("generation")
    if revision and state.get("format") == "golf-report":
        return (revision, state["attempt"]["id"], state["attempt"]["status"])
    return revision or (digest(state) if state else None)


def verify_sources(root, observed):
    for path, expected in [*observed.get("sources", {}).values(), *observed.get("assets", {}).items()]:
        try:
            matches = file_hash(root / path) == expected
        except (FileNotFoundError, IsADirectoryError, PermissionError):
            matches = False
        if not matches:
            return f"input changed: {path}"
    return verify_search(root, observed)


@contextlib.contextmanager
def request_directory(project):
    parent = project.root / ".golf/requests"
    parent.mkdir(parents=True, exist_ok=True)
    with _locked(parent):
        for old in parent.glob("run-*"):
            if old.is_dir() and not old.is_symlink():
                try:
                    with _locked(old, blocking=False):
                        pass
                    shutil.rmtree(old)
                except OSError as error:
                    if error.errno not in (errno.EAGAIN, errno.EACCES):
                        raise
        scratch = Path(tempfile.mkdtemp(prefix="run-", dir=parent))
        lease = _locked(scratch)
        lease.__enter__()
    try:
        yield scratch
    finally:
        with _locked(parent):
            lease.__exit__(None, None, None)
            shutil.rmtree(scratch, ignore_errors=True)


def cache(project, prune):
    items = {}
    commit = project.root / ".golf"
    commit.mkdir(exist_ok=True)
    folders = dict(project.targets.outputs)
    if project.targets.snapshots.is_dir():
        folders.update(
            {"snapshot:" + p.name: p for p in project.targets.snapshots.iterdir() if p.is_dir() and not p.is_symlink()}
        )
    for name, folder in folders.items():
        named_model = project.targets.operations.get(name) == "build"
        if not (folder / "manifest.json").is_file() and not (prune and named_model and folder.is_dir()):
            continue
        try:
            with _locked(folder, shared=not prune, blocking=False):
                state = manifest(folder)
                record = state.get("build_record")
                if prune and named_model:
                    _check_model_destination(folder)
                    # A killed publisher can leave a staged payload before its first manifest swap.
                    directory = folder / "payloads"
                    if (
                        directory.is_dir()
                        and not directory.is_symlink()
                        and (not state or state.get("schema") == SCHEMA)
                    ):
                        keep = payload(folder, state) if state and (record or {}).get("retained", True) else None
                        _reclaim_payloads(directory, keep)
                if not record:
                    continue
                item = items[name] = {"retention": record["retention"], "bytes": 0, "reclaimable": 0}
                item.update(
                    {k: v for k, v in record.get("observed", {}).items() if k in {"build_seconds", "write_seconds"}}
                )
                item["load_seconds"] = load_cost(commit, name, state.get("fingerprint"))
                if project.targets.operations.get(name) == "analyse":
                    item["bytes"] = sum(p.stat().st_size for p in (folder / "generations").rglob("*") if p.is_file())
                    continue
                path = payload(folder, state)
                if path.is_symlink():
                    item["error"] = "linked pickle"
                    continue
                if not path.is_file():
                    if record["retained"]:
                        item["error"] = "missing pickle"
                    continue
                info = path.stat()
                item["bytes"] = info.st_size
                if record["requested"]:
                    continue
                item["reclaimable"] = info.st_size if info.st_nlink == 1 else 0
                if prune:
                    before = dict(record)
                    with _locked(commit, name="project-commit"):
                        record.update(retained=False, retention="pruned", generation=uuid.uuid4().hex)
                        _replace(folder / "manifest.json", _json(state))
                    try:
                        path.unlink()
                    except PermissionError:
                        with _locked(commit, name="project-commit"):
                            state["build_record"] = {**before, "generation": uuid.uuid4().hex}
                            _replace(folder / "manifest.json", _json(state))
                        item["reason"] = "open payload; try prune again"
                    else:
                        item.update(removed=item["bytes"], retention="pruned", bytes=0, reclaimable=0)
        except BlockingIOError:
            items[name] = {"retention": "active reader or writer"}
    return {"targets": items, "reclaimable": sum(i.get("reclaimable", 0) for i in items.values())}
