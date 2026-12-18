# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Plan one request from disk records. Only supervised target workers load project objects."""

import json
import shlex
import shutil
import sys
import uuid

from .artifact import GOLF_PROTOCOL, SCHEMA, _build_id, _check_python_envelope, _locked, _reclaim_payloads, _replace
from .report import Publication, _json, _recover_summary
from .targets import digest, environment, file_hash, portable
from .build_store import (
    check_destination,
    generation,
    link,
    load_cost,
    manifest,
    payload,
    publish_pickle,
    request_directory,
    retention,
    store_load_cost,
    verify_sources,
)


class NeedValues(Exception):
    def __init__(self, targets):
        self.targets = targets


class Request:
    def __init__(self, project, scratch, run, runtime, *, compare=False, send=None):
        self.project = project
        self.root = project.root
        self.targets = project.targets
        self.scratch = scratch
        self.run = run
        self.runtime = runtime
        self.compare = compare
        self.send = send
        self.inventory = self.targets.inventory()
        self.config_hash = project.config_hash
        self.attempt = None
        self.guards = {}
        self.values = {}
        self.trace = {}
        self.commands = {}
        self.observed_inputs = {}
        self._snapshots = {}
        self.commit_dir = self.root / ".golf"
        self.commit_dir.mkdir(exist_ok=True)

    def verify(self):
        if any(generation(manifest(path)) != expected for path, expected in self.guards.items()):
            raise ValueError("A prerequisite publication changed during this request. Run the command again.")
        if self.config_hash != file_hash(self.root / "pyproject.toml"):
            raise ValueError("Project configuration changed during this request. Run the command again.")

    def verify_inputs(self):
        for name, (observed, files) in self.observed_inputs.items():
            if reason := verify_sources(self.root, observed):
                raise ValueError(f"{name}: {reason} during execution")
            if self.targets.files(name) != files:
                raise ValueError(f"{name}: declared input changed during execution")

    def pin(self, folder, state):
        key = state["fingerprint"]
        source = payload(folder, state)
        if source.is_symlink():
            raise ValueError(f"Linked model pickle at {folder}")
        target = self.scratch / uuid.uuid4().hex
        link(source, payload(target, state))
        if file_hash(payload(target, state)) != key:
            raise ValueError(f"Corrupt model payload at {folder}. Rebuild the model.")
        _replace(target / "manifest.json", _json(state))
        return target

    def forget_consumers(self, changed):
        # A recipe-only child can acquire a new fingerprint when another branch needs its value.
        # Check again any sibling whose cache hit used the previous fingerprint.
        invalid = {changed}
        for name in list(self.values):
            if invalid.intersection(self.targets.specs.get(name, {}).get("inputs", {}).values()):
                del self.values[name]
                self.observed_inputs.pop(name, None)
                invalid.add(name)
        return len(invalid) > 1

    def resolve(self, name, need, requested=False):
        existing = self.values.get(name)
        if existing and (not need or existing["path"]):
            return existing
        if name.startswith("snapshot:"):
            return self.resolve_snapshot(name, need)
        spec = self.targets.specs[name]
        report = self.targets.operations[name] == "analyse"
        folder = self.targets.outputs[name]
        children = {arg: self.values[child] for arg, child in spec.get("inputs", {}).items()}
        prior = manifest(folder)
        self.guards.setdefault(folder, generation(prior))
        record = prior.get("build_record", {})
        policy = spec.get("cache", True)
        volatile = next((v["volatile"] for v in children.values() if v["volatile"]), None)
        if policy == "volatile":
            volatile = name
        if packages := self.runtime["editable"] or self.runtime.get("untracked"):
            volatile = f"{name}: untracked distribution {', '.join(packages)}"
        inputs = {arg: v["fingerprint"] for arg, v in children.items()}
        recipe = self.targets.recipe(name, self.runtime, self.inventory)
        recipe["inputs"] = inputs
        reason = self.miss_reason(folder, prior, record, recipe, volatile, report, need)
        if not reason:
            return self.reuse(name, prior, recipe, report, need, requested)
        missing = [child for child in spec.get("inputs", {}).values() if self.values[child]["path"] is None]
        if missing:
            raise NeedValues(list(dict.fromkeys(missing)))
        staged = self.scratch / uuid.uuid4().hex
        operation = self.targets.operations[name]
        paths = {
            arg: self.targets.outputs.get(c, self.targets.snapshots / c.removeprefix("snapshot:"))
            for arg, c in spec.get("inputs", {}).items()
        }
        job = dict(
            operation=operation,
            entry=spec["entry"],
            models=[f"{arg}={v['path']}" for arg, v in children.items()],
            params=[f"{arg}={json.dumps(value)}" for arg, value in spec.get("params", {}).items()],
            output=str(staged),
            command=self.commands.get(name, f"golf {operation} {name}"),
            input_paths={a: p.relative_to(self.root).as_posix() for a, p in paths.items()},
            # The inputs whose saved models are the ones this target's saved model was built from:
            # a part the script places as one of them gave it is as the saved model has it.
            unchanged_inputs={
                arg: child
                for arg, child in spec.get("inputs", {}).items()
                if inputs.get(arg) is not None and record.get("recipe", {}).get("inputs", {}).get(arg) == inputs[arg]
            },
            target=name,
        )
        lock = self.commit_dir / "execution"
        lock.mkdir(exist_ok=True)
        with _locked(lock, name=digest(str(folder))):
            current = manifest(folder)
            if not report and generation(current) != self.guards[folder]:
                # A competing build can finish while this one waits for its execution lock.
                self.guards[folder] = generation(current)
                reason = self.miss_reason(
                    folder, current, current.get("build_record", {}), recipe, volatile, False, need
                )
                if not reason:
                    return self.reuse(name, current, recipe, False, need, requested)
            self.verify()
            execution = self.run(job)
            reply, observed = execution["reply"], execution["observed"]
            self.observed_inputs[name] = observed, recipe["files"]
            volatile = volatile or (f"{name}: {observed['volatile']}" if observed.get("volatile") else None)
            state = self.publish(name, staged, recipe, requested, observed, volatile, reply)
        record = state["build_record"]
        entry = dict(status="built", reason=reason, retention=record["retention"], bytes=record["bytes"])
        if not report and state.get("fingerprint"):
            entry["fingerprint"] = state["fingerprint"]
        if (snap := self._snapshots.pop(name, None)) is not None:
            snap_id, snap_error = snap
            if snap_id is not None:
                entry["snapshot"] = snap_id
            elif snap_error is not None:
                entry["snapshot_error"] = snap_error
        self.trace[name] = entry
        result = dict(path=staged, fingerprint=state.get("fingerprint"), volatile=volatile, reply=reply)
        self.values[name] = result
        return result

    def resolve_snapshot(self, name, need):
        folder = self.targets.snapshots / portable(name.split(":", 1)[1])
        if not (folder / "manifest.json").is_file():
            raise ValueError(f"Missing snapshot {name}")
        with _locked(folder, shared=True):
            state = manifest(folder)
            if state.get("kind") != "snapshot":
                raise ValueError(f"Invalid snapshot at {folder}")
            if state.get("build_id") != _build_id() or state.get("golf_protocol") != GOLF_PROTOCOL:
                raise ValueError(
                    f"{name} requires Golf build {state.get('build_id')} and protocol {state.get('golf_protocol')}"
                )
            _check_python_envelope(state, name)
            self.guards.setdefault(folder, generation(state))
            if file_hash(payload(folder, state)) != state["fingerprint"]:
                raise ValueError(f"Damaged snapshot {name}")
            result = dict(
                path=self.pin(folder, state) if need else None, fingerprint=state["fingerprint"], volatile=None
            )
        self.values[name] = result
        return result

    def miss_reason(self, folder, prior, record, recipe, volatile, report, need):
        reason = None
        if volatile or record.get("volatile"):
            reason = f"volatile input: {volatile or record['volatile']}"
        elif record.get("version") != 1:
            reason = "no compatible build record"
        elif record.get("recipe") != recipe:
            prior_recipe = record.get("recipe") or {}
            changed = [key for key, value in recipe.items() if prior_recipe.get(key) != value]
            reason = "recipe changed: " + ", ".join(changed)
        else:
            reason = verify_sources(self.root, record["observed"])
        if (
            not report
            and prior
            and (
                prior.get("build_id") != _build_id()
                or prior.get("schema") != SCHEMA
                or prior.get("golf_protocol") != GOLF_PROTOCOL
            )
        ):
            reason = "Golf runtime changed"
        if report and self.attempt.previous_status != "complete":
            reason = "analysis has no successful current attempt"
        if not reason and not report and record["retained"]:
            path = payload(folder, prior)
            if path.is_symlink() or not path.is_file() or file_hash(path) != prior["fingerprint"]:
                reason = "missing or damaged pickle"
        if not reason and report:
            public = prior["published"]
            files = folder / "generations" / uuid.UUID(hex=public["id"]).hex
            for relative, checksum in record.get("report_files", {}).items():
                path = files / relative
                if not path.is_file() or file_hash(path) != checksum:
                    reason = "missing or damaged report generation"
                    break
            if (
                not record.get("report_files")
                or not (folder / "report.json").is_file()
                or file_hash(folder / "report.json") != record["report_files"].get("report.json")
            ):
                reason = "missing or damaged report summary"
        if not reason and need and not record["retained"]:
            reason = "value required after eviction"
        return reason

    def reuse(self, name, prior, recipe, report, need, requested):
        folder = self.targets.outputs[name]
        inputs = recipe["inputs"]
        record = prior["build_record"]
        self.observed_inputs[name] = record["observed"], recipe["files"]
        if requested:
            self.verify_inputs()
        with _locked(folder, shared=not requested):
            if generation(manifest(folder)) != self.guards[folder]:
                raise ValueError(f"Publication of {name} changed during this request. Run the command again.")
            path = self.pin(folder, prior) if need and not report and not requested else None
            if report:
                summary = json.loads(
                    (folder / "generations" / uuid.UUID(hex=prior["published"]["id"]).hex / "report.json").read_bytes()
                )
                reply = dict(report=str(folder / "report.json"), result=summary, inputs=inputs)
            else:
                reply = dict(model=str(folder), artifact=name, fingerprint=prior["fingerprint"])
            with _locked(self.commit_dir, name="project-commit"):
                self.verify()
                promote = requested and not record["requested"]
                if promote:
                    record.update(requested=True, retention="explicit output", generation=uuid.uuid4().hex)
                if report:
                    prior["attempt"].update(status="complete", provenance=prior["published"]["provenance"])
                if promote or report:
                    _replace(folder / "manifest.json", _json(prior))
                    self.guards[folder] = generation(prior)
        self.trace[name] = dict(
            status="hit", reason="inputs match", retention=record["retention"], bytes=record["bytes"]
        )
        result = dict(path=path, fingerprint=prior.get("fingerprint"), volatile=None, reply=reply)
        self.values[name] = result
        return result

    def _make_compare_snapshot(self, folder, prior, state):
        if not prior or not prior.get("build_record", {}).get("retained", True):
            return None, None
        prior_fp = prior.get("fingerprint")
        new_fp = state.get("fingerprint")
        if not prior_fp or not new_fp or prior_fp == new_fp:
            return None, None
        try:
            old_payload = payload(folder, prior)
            new_payload = payload(folder, state)
        except ValueError:
            return None, None
        if old_payload.is_symlink() or not old_payload.is_file():
            return None, None
        snapshot_id = state["build_record"]["generation"]
        compare_dir = self.commit_dir / "compare"
        staging = compare_dir / f".staging-{snapshot_id}-{uuid.uuid4().hex}"
        destination = compare_dir / snapshot_id
        try:
            compare_dir.mkdir(parents=True, exist_ok=True)
            for side, side_manifest, source_payload in (
                ("old", prior, old_payload),
                ("new", state, new_payload),
            ):
                side_dir = staging / side
                link(source_payload, payload(side_dir, side_manifest))
                (side_dir / "manifest.json").write_bytes(_json(side_manifest))
                (side_dir / ".lock").write_bytes(b"")
            staging.rename(destination)
            return snapshot_id, None
        except Exception as error:
            shutil.rmtree(staging, ignore_errors=True)
            print(f"warning: could not write comparison snapshot for {folder}: {error}", file=sys.stderr)
            return None, str(error)

    def publish(self, name, staged, recipe, requested, observed, volatile, reply):
        folder = self.targets.outputs[name]
        report = self.targets.operations[name] == "analyse"
        spec = self.targets.specs[name]
        policy = recipe["policy"]
        inputs = recipe["inputs"]
        state = manifest(staged)
        folder.mkdir(parents=True, exist_ok=True)
        published_info = None
        with _locked(folder):
            prior = check_destination(folder, manifest(folder), report)
            keep_request = requested or prior.get("build_record", {}).get("requested", False)
            size = 0 if report else payload(staged, state).stat().st_size
            for arg, seconds in observed["load_seconds"].items():
                store_load_cost(self.commit_dir, spec["inputs"][arg], inputs[arg], seconds)
            read_cost = load_cost(self.commit_dir, name, state.get("fingerprint"))
            keep, why = retention(policy, observed, size, keep_request, read_cost)
            state["build_record"] = dict(
                version=1,
                recipe=recipe,
                generation=uuid.uuid4().hex,
                retained=keep,
                requested=keep_request,
                retention=why,
                bytes=size,
                observed=observed,
                volatile=volatile,
            )
            if report:
                gen = state["published"]["id"]
                body = staged / "generations" / gen
                state["build_record"]["report_files"] = {
                    p.relative_to(body).as_posix(): file_hash(p)
                    for p in body.rglob("*")
                    if p.is_file() and p.name != ".lock"
                }
                (folder / "generations").mkdir(exist_ok=True)
                shutil.copytree(staged / "generations" / gen, folder / "generations" / gen)
                summary = (staged / "report.json").read_bytes()
            elif keep:
                publish_pickle(payload(staged, state), folder, state)
            try:
                self.verify_inputs()
                with _locked(self.commit_dir, name="project-commit"):
                    self.verify()
                    if report:
                        state["attempt"] = {
                            **prior["attempt"],
                            "status": "complete",
                            "provenance": state["published"]["provenance"],
                        }
                        _replace(folder / ".summary-pending", gen.encode())
                        _replace(folder / "report.json", summary)
                    _replace(folder / "manifest.json", _json(state))
                    self.guards[folder] = generation(state)
                    if report:
                        # Readers can finish an interrupted cleanup using the committed manifest.
                        try:
                            (folder / ".summary-pending").unlink()
                        except OSError:
                            pass
            except BaseException:
                # Only reclaim staging that the committed manifest does not reference.
                committed = manifest(folder)
                if report and (committed.get("published") or {}).get("id") != gen:
                    _recover_summary(folder)
                    shutil.rmtree(folder / "generations" / gen, ignore_errors=True)
                elif not report and keep and committed.get("fingerprint") != state["fingerprint"]:
                    payload(folder, state).unlink(missing_ok=True)
                raise
            if report:
                if old := prior.get("published"):
                    shutil.rmtree(folder / "generations" / uuid.UUID(hex=old["id"]).hex, ignore_errors=True)
                reply["report"] = str(folder / "report.json")
            else:
                if self.compare and keep:
                    snap_id, snap_error = self._make_compare_snapshot(folder, prior, state)
                    if snap_id is not None or snap_error is not None:
                        published_info = (prior["fingerprint"], snap_id, snap_error)
                        self._snapshots[name] = (snap_id, snap_error)
                if (folder / "payloads").exists():
                    _reclaim_payloads(folder / "payloads", payload(folder, state) if keep else None)
                reply.update(model=str(folder), artifact=name)
        if published_info is not None and self.send is not None:
            prior_fp, snap_id, snap_error = published_info
            message = {"target": name, "fingerprint": state["fingerprint"], "prior": prior_fp}
            if snap_id is not None:
                message["snapshot"] = snap_id
            else:
                message["reason"] = snap_error
            self.send({"published": message})
        return state


def run_named(project, command, entry, params, output, run, build, protocol, *, compare=False, send=None):
    from .project import _bindings

    targets = project.targets
    name = entry or project.default
    if targets.operations.get(name) != command:
        raise ValueError(f"Unknown {command} target {name!r}")
    variant = bool(params or output)
    if variant:
        if command == "analyse":
            raise ValueError(
                f"Analysis {name} takes its parameters and output from pyproject.toml. Use a Python entry for --param or --out."
            )
        if not output:
            raise ValueError(f"Choose a separate --out for overrides to {name}")
        destination = (project.root / output).resolve()
        targets.separate(destination)
        if not destination.is_relative_to(project.root):
            raise ValueError(f"Choose a separate project output for {name}")
        spec = targets.specs[name]
        # Keep dependencies on the canonical target intact. A variant never supplies its recipe.
        key = destination.relative_to(project.root).as_posix()
        if key in targets.specs:
            raise ValueError(f"Output name {key!r} already selects a project target. Choose a separate --out.")
        targets.specs[key] = {
            **spec,
            "params": {**spec.get("params", {}), **_bindings(params, values=True)},
            "cache": "volatile",
        }
        targets.operations[key] = command
        targets.outputs[key] = destination
        name = key
    with request_directory(project) as scratch:
        request = Request(project, scratch, run, environment(project, build, protocol), compare=compare, send=send)
        if variant:
            cmd = ["golf", "build", entry or project.default]
            for param in params:
                cmd.extend(["--param", param])
            cmd.extend(["--out", name])
            request.commands[name] = shlex.join(cmd)
        if command == "analyse":
            provenance = {"command": f"golf analyse {name}", "inputs": {}, "input_paths": {}}
            folder = targets.outputs[name]
            request.attempt = Publication(
                folder, provenance, commit=lambda: _locked(request.commit_dir, name="project-commit")
            )
            started = manifest(folder)
            if started["attempt"]["id"] != request.attempt.token:
                request.attempt.close()
                raise ValueError(f"A newer analysis of {name} superseded this request")
            request.guards[folder] = generation(started)
        try:
            closure = targets.validate_graph(name)
            graph = {k: list(dict.fromkeys(targets.specs[k].get("inputs", {}).values())) for k in closure}
            snapshots = {child for children in graph.values() for child in children if child.startswith("snapshot:")}
            graph.update({s: [] for s in snapshots})
            event = {"event": "graph", "target": name, "inputs": graph}
            while not (step := run(event)).get("complete"):
                previous = request.values.get(step["target"])
                try:
                    result = request.resolve(step["target"], step["value"], step["requested"])
                except NeedValues as missing:
                    event = {"event": "need", "targets": missing.targets}
                else:
                    if (
                        previous
                        and previous["fingerprint"] != result["fingerprint"]
                        and request.forget_consumers(step["target"])
                    ):
                        event = {"event": "graph", "target": name, "inputs": graph}
                    else:
                        event = {"event": "resolved", "materialized": result["path"] is not None}
            result = request.values[name]
        except BaseException as error:
            if request.attempt:
                request.attempt.fail(error)
            raise
        finally:
            if request.attempt:
                request.attempt.close()
        if variant:
            registry = project.root / ".golf/outputs/build"
            registry.mkdir(parents=True, exist_ok=True)
            _replace(registry / (digest(name) + ".json"), _json(name))
        return {**result["reply"], "targets": request.trace}
