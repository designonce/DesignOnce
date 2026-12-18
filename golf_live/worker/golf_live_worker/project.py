# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Run a project's Python build and analysis functions."""

import argparse
import contextlib
import hashlib
import importlib
import importlib.machinery
import importlib.metadata
import importlib.util
import inspect
import json
import os
import shlex
import sys
import sysconfig
import tomllib
import traceback
import threading
import time
from pathlib import Path

from . import golf_errors
from .artifact import ModelArtifact, _replace, file_module_name, input_parts, save_model
from .report import Publication
from .targets import logical_path


_observations = None
# Writes one line to golf-live: set by main() to its private reply stream.
_send = None


def _progress(phase):
    """Tells golf-live which phase starts, for the live page, while a page watches."""
    from . import stream

    if _send is not None and stream.folder() is not None:
        _send({"progress": phase})


@contextlib.contextmanager
def _observe_project_sources(record):
    # One target executes per worker process. Its threads must share the record.
    global _observations
    previous, _observations = _observations, record
    try:
        yield
    finally:
        _observations = previous


class _ProjectSource(importlib.machinery.SourceFileLoader):
    def get_code(self, fullname):
        # Timestamp-based bytecode can match a same-size edit made in the same second.
        data = self.get_data(self.path)
        if (record := _observations) is not None:
            source = [logical_path(Path(record["root"]), self.path), hashlib.sha256(data).hexdigest()]
            if record["sources"].setdefault(fullname, source) != source:
                raise ValueError(f"Python source changed during execution: {source[0]}")
        return self.source_to_code(data, self.path)


@contextlib.contextmanager
def _read_project_source(root, src=None, excluded=()):
    package_dirs = {Path(sysconfig.get_path(key)).resolve() for key in ("purelib", "platlib")}
    initial_path = [str(src), str(root), *sys.path] if src is not None else None
    path_hooks = list(sys.path_hooks)
    package_paths = {}

    def local(path):
        return (path.is_relative_to(root) or (src is not None and path.is_relative_to(src))) and not any(
            path.resolve().is_relative_to(folder) for folder in (*package_dirs, *excluded)
        )

    def record_candidate(search, candidate, present):
        key = logical_path(root, candidate)
        if search.setdefault(key, present) != present:
            raise ValueError(f"Python import candidate changed during execution: {key}")

    def uses_cwd(item):
        return isinstance(item, str) and not Path(item).is_absolute()

    def current_finders():
        if ProjectFinder not in sys.meta_path:
            return sys.meta_path
        return sys.meta_path[: sys.meta_path.index(ProjectFinder) + 1]

    class ProjectFinder(importlib.machinery.PathFinder):
        @classmethod
        def find_spec(cls, fullname, path=None, target=None):
            record = _observations
            if record is not None and initial_path is not None:
                if (
                    sys.path != initial_path
                    or current_finders() != initial_finders
                    or sys.path_hooks != path_hooks
                    or (Path.cwd() != root and any(map(uses_cwd, sys.path)))
                ):
                    record.setdefault("volatile", "project changed the Python import search path")
                parent = fullname.rpartition(".")[0]
                if path is not None and parent in package_paths and tuple(path) != package_paths[parent]:
                    record.setdefault("volatile", "project changed a Python package search path")
                search = record.setdefault("search", {})
                search_dirs = record.setdefault("search_dirs", {})
                leaf = fullname.rsplit(".", 1)[-1]
                for location in sys.path if path is None else path:
                    if not isinstance(location, str):
                        continue
                    folder = Path(location).absolute()
                    if not local(folder):
                        if path is not None and not any(
                            folder.is_relative_to(Path(base).absolute())
                            for base in sys.path
                            if isinstance(base, str) and base
                        ):
                            record.setdefault("volatile", "Python package uses an untracked search path")
                        continue
                    # An earlier missing candidate may shadow the source on the next run.
                    package = folder / leaf
                    record_candidate(search_dirs, package, package.is_dir())
                    for suffix in importlib.machinery.all_suffixes():
                        for candidate in (folder / (leaf + suffix), package / ("__init__" + suffix)):
                            record_candidate(search, candidate, candidate.is_file())
            spec = super().find_spec(fullname, path, target)
            if record is not None and spec and spec.submodule_search_locations is not None:
                package_paths[fullname] = tuple(spec.submodule_search_locations)
            if spec and isinstance(spec.loader, importlib.machinery.SourceFileLoader):
                source = Path(spec.origin).absolute()
                if local(source):
                    spec.loader = _ProjectSource(fullname, str(source))
                elif (
                    record is not None
                    and source.is_relative_to(root)
                    and not any(source.resolve().is_relative_to(folder) for folder in package_dirs)
                ):
                    record.setdefault("volatile", "Python imported source from an excluded project directory")
            elif record is not None and spec and spec.has_location and local(Path(spec.origin).absolute()):
                record.setdefault("volatile", "Python loaded project code without a source file")
            return spec

    # Keep the order and behavior of Python's other import hooks.
    index = sys.meta_path.index(importlib.machinery.PathFinder)
    sys.meta_path[index] = ProjectFinder
    initial_finders = current_finders()
    before = set(sys.modules)
    if (record := _observations) is not None:
        for module in list(sys.modules.values()):
            spec = getattr(module, "__spec__", None)
            if spec and spec.has_location and local(Path(spec.origin).absolute()):
                record.setdefault("volatile", "Python loaded project code before source tracking started")
                break
    try:
        yield
    finally:
        if (record := _observations) is not None:
            for name in sys.modules.keys() - before:
                module = sys.modules.get(name)
                spec = getattr(module, "__spec__", None)
                if spec and spec.has_location and local(Path(spec.origin).absolute()) and name not in record["sources"]:
                    # Explicit file entries can also alias an already recorded package module.
                    if not (name.startswith("_golf_file_") and spec.name in record["sources"]):
                        record.setdefault("volatile", "Python loaded project code through an untracked importer")
        if ProjectFinder in sys.meta_path:
            sys.meta_path[sys.meta_path.index(ProjectFinder)] = importlib.machinery.PathFinder


class Project:
    def __init__(self, directory):
        directory = Path(directory).resolve()
        for folder in (directory, *directory.parents):
            path = folder / "pyproject.toml"
            if path.is_file():
                data = path.read_bytes()
                try:
                    metadata = tomllib.loads(data.decode("utf-8"))
                except (tomllib.TOMLDecodeError, UnicodeDecodeError) as error:
                    raise ValueError(f"Cannot read {path}: {error}") from error
                config = metadata.get("tool", {}).get("golf")
                if config is not None:
                    self.root = folder
                    self.metadata = metadata
                    self.config = config
                    self.config_hash = hashlib.sha256(data).hexdigest()
                    break
            if (folder / ".git").exists():
                raise ValueError(f"No Golf project at {directory}. Run golf init first.")
        else:
            raise ValueError(f"No Golf project at {directory}. Run golf init first.")
        self.schema = self.config.get("schema", 1)
        if self.schema not in (1, 2):
            raise ValueError(f"Unsupported project schema at {self.root}. Update Golf.")
        self.src = self.root / self.config.get("src", "src")
        self.targets = None
        if self.schema == 2:
            from .targets import Targets

            self.targets = Targets(self)
            self.models = {
                k: str(v.relative_to(self.root))
                for k, v in self.targets.outputs.items()
                if self.targets.operations[k] == "build"
            }
        else:
            self.models = self.config["models"]
        self.default = self.config["default"]
        if self.default not in self.models:
            raise ValueError(f"Default model {self.default!r} is missing from [tool.golf.models]")

    def check_runtime(self, build, protocol, source_version):
        import golf_py
        from design_once.project_env import project_pin, selected_venv
        from .__main__ import loaded_build_id
        from .artifact import GOLF_PROTOCOL

        worker = Path(__file__).resolve().parent
        if protocol != GOLF_PROTOCOL or loaded_build_id(worker, lambda: golf_py.__file__) != build:
            raise ValueError("The native Golf CLI and Python worker differ. Select the matching Golf installation.")
        pin = project_pin(self.metadata)
        if source_version is None:
            venv = selected_venv(self.root)
            if Path(sys.prefix).resolve() != venv:
                raise ValueError(f"Run golf with the project environment at {venv}.")
            version = importlib.metadata.version("design-once")
        else:
            version = source_version
        if version != pin:
            raise ValueError(f"The project requires design-once=={pin}, but this runtime is {version}.")

    def entry(self, spec):
        module, sep, name = spec.rpartition(":")
        if not sep or not name.isidentifier():
            raise ValueError(f"Expected module:function or file.py:function, got {spec!r}")
        if module.endswith(".py"):
            module = self.file_module(module).__name__
        loaded = importlib.import_module(module)
        return getattr(loaded, name)

    def file_module(self, source):
        path = self.root / source
        if not path.resolve().is_relative_to(self.root):
            raise ValueError(f"Project entry is outside the project: {source}")
        relative = path.relative_to(self.root).as_posix()
        name = file_module_name(relative)
        if path.is_relative_to(self.src):
            parts = list(path.relative_to(self.src).with_suffix("").parts)
            if parts[-1] == "__init__":
                parts.pop()
            if parts and all(part.isidentifier() for part in parts):
                module = importlib.import_module(".".join(parts))
                if Path(module.__file__).absolute() != path:
                    raise ValueError(f"Project source conflicts with imported module {module.__name__}: {path}")
                sys.modules[name] = module
                return module
        if name not in sys.modules:
            spec = importlib.util.spec_from_file_location(name, path, loader=_ProjectSource(name, str(path)))
            if spec is None or spec.loader is None:
                raise ImportError(f"Cannot import {relative}")
            module = importlib.util.module_from_spec(spec)
            sys.modules[name] = module
            try:
                spec.loader.exec_module(module)
            except BaseException:
                del sys.modules[name]
                raise
        return sys.modules[name]

    def load_model(self, path):
        return ModelArtifact(self.root / path, load_file_module=self.file_module)


def _bindings(arguments, *, values):
    result = {}
    for argument in arguments:
        name, separator, value = argument.partition("=")
        if not separator or not name.isidentifier() or name in result:
            raise ValueError(f"Expected a unique name=value, got {argument!r}")
        if values:
            try:
                value = json.loads(value)
            except ValueError:
                pass
        result[name] = value
    return result


def execute(project, command, entry, models, params, output, *, job=None, scratch_name=None):
    imports = []
    with contextlib.ExitStack() as stack:
        if command == "scratch":
            from . import scratch

            stack.enter_context(scratch.running())
        if job or command == "build":
            from .cad_imports import recording_step_imports

            stack.enter_context(recording_step_imports(imports, job["observed"] if job else None, project.root))
        if job:
            stack.enter_context(_observe_project_sources(job["observed"]))
        excluded = project.targets.excluded_source_dirs() if project.targets else ()
        stack.enter_context(_read_project_source(project.root, project.src if job else None, excluded))
        return _execute(
            project,
            command,
            entry,
            models,
            params,
            output,
            imports,
            job,
            scratch=command == "scratch",
            scratch_name=scratch_name,
        )


def _execute(project, command, entry, models, params, output, imports, job, *, scratch=False, scratch_name=None):
    if scratch:
        if output:
            raise ValueError("--scratch cannot be used with --out")
        if not entry or ":" not in entry:
            raise ValueError("--scratch requires a module:function or file.py:function entry")
        if not models and scratch_name is None:
            raise ValueError("--scratch requires --model with an already built input")
    sys.path[:0] = [str(project.src), str(project.root)]
    os.chdir(project.root)
    if job:
        job["search_path"] = list(sys.path)
    entry = entry or project.default
    if not models and command == "analyse" and not job:
        models = [project.models[project.default]]
    if len(models) == 1 and "=" not in models[0]:
        paths = {"": models[0]}
    else:
        paths = _bindings(models, values=False)
    module, separator, function_name = entry.rpartition(":")
    if (
        not separator
        or not function_name.isidentifier()
        or not (module.endswith(".py") or all(part.isidentifier() for part in module.split(".")))
    ):
        raise ValueError(f"Expected module:function or file.py:function, got {entry!r}")
    file_modules = {logical_path(project.root, project.root / module)} if module.endswith(".py") else set()
    if command == "build":
        destination = output or project.models.get(entry)
        if not destination:
            raise ValueError("Specify --out for a build entry without a configured output.")
    else:
        key = module
        if module.endswith(".py"):
            key = (project.root / module).resolve().relative_to(project.root).with_suffix("").as_posix()
        destination = output or Path(project.config.get("reports", "build/reports")) / key / function_name
    destination = (project.root / destination).resolve()
    pages = (project.root / "pages").resolve()
    if not scratch and (destination.is_relative_to(pages) or pages.is_relative_to(destination)):
        raise ValueError("Model and report outputs must be outside the authored pages directory")
    if project.targets and not job and not scratch:
        project.targets.separate(destination)
    for name, path in paths.items():
        source = (project.root / path).resolve()
        if not scratch and (
            destination == source or destination.is_relative_to(source) or source.is_relative_to(destination)
        ):
            raise ValueError("Model input and output paths overlap")
        paths[name] = (
            source.relative_to(project.root).as_posix() if source.is_relative_to(project.root) else str(source)
        )
    argv = ["golf", command, entry]
    for name, path in paths.items():
        argv.extend(["--model", f"{name}={path}" if name else path])
    for param in params:
        argv.extend(["--param", param])
    if output:
        argv.extend(
            [
                "--out",
                destination.relative_to(project.root).as_posix()
                if destination.is_relative_to(project.root)
                else str(destination),
            ]
        )
    provenance = dict(
        entry=entry,
        inputs={},
        input_paths={name or "model": path for name, path in paths.items()},
        command=shlex.join(argv),
    )
    if job:
        provenance.update(command=job["command"], input_paths=job["input_paths"])
    publication = Publication(destination, provenance) if command == "analyse" and not scratch else None

    def record_output():
        if not job and output and destination != project.root and destination.is_relative_to(project.root):
            relative = destination.relative_to(project.root).as_posix()
            registry = project.root / ".golf" / "outputs" / command
            registry.mkdir(parents=True, exist_ok=True)
            record = registry / (hashlib.sha256(relative.encode()).hexdigest() + ".json")
            _replace(record, json.dumps(relative).encode())

    try:
        if publication is not None:
            record_output()
        result = _invoke(
            project,
            entry,
            paths,
            params,
            file_modules,
            destination,
            provenance,
            imports,
            publication,
            job,
            scratch=scratch,
            scratch_name=scratch_name,
        )
        if publication is None and not scratch:
            record_output()
        return result
    except BaseException as error:
        if publication is not None:
            publication.fail(error)
        raise


def _catalog_sources(project, paths, provenance):
    sources = {name: None for name in paths}
    candidates = dict(project.models)
    if project.targets:
        candidates.update(
            {
                name: str(path)
                for name, path in project.targets.outputs.items()
                if project.targets.operations[name] == "build"
            }
        )
        snapshots = project.targets.snapshots
        if snapshots.is_dir():
            candidates.update({"snapshot:" + path.name: str(path) for path in snapshots.iterdir() if path.is_dir()})
    registry = project.root / ".golf/outputs/build"
    if registry.is_dir():
        configured_paths = {(project.root / path).resolve() for path in candidates.values()}
        for record in registry.glob("*.json"):
            path = json.loads(record.read_text())
            if (project.root / path).resolve() not in configured_paths:
                candidates.setdefault(path, path)
    for name in paths:
        # Named builds execute from pinned cache paths, not their logical source paths.
        resolved = (project.root / provenance["input_paths"][name]).resolve()
        matches = [key for key, candidate in candidates.items() if (project.root / candidate).resolve() == resolved]
        if len(matches) == 1:
            sources[name] = matches[0]
    return sources


def _invoke(
    project,
    entry,
    paths,
    params,
    file_modules,
    destination,
    provenance,
    imports,
    publication,
    job,
    *,
    scratch=False,
    scratch_name=None,
):
    _progress("prepare")
    function = project.entry(entry)
    values = _bindings(params, values=True)
    if paths.keys() & values.keys():
        raise ValueError("A model and a parameter have the same argument name")
    positional = []
    loaded = {}
    # The parts each input gave, by argument name, read before the script can change them: the
    # saved model records which of its parts came from which input.
    origins = {} if publication is None else None
    for name, path in paths.items():
        if path not in loaded:
            start = time.perf_counter()
            try:
                snapshot = project.load_model(path)
                # An analysis reads its inputs as saved; a builder or modifier edits its own copy.
                loaded[path] = snapshot, *snapshot.load_with_display(read_only=publication is not None or scratch)
            except Exception as error:
                remedy = ""
                if scratch_name is not None:
                    target = project.targets.specs[scratch_name]["inputs"][name]
                    if target.startswith("snapshot:"):
                        snapshot_name = target.removeprefix("snapshot:")
                        existing = (project.root / path).exists()
                        problem = "cannot be read" if existing else "does not exist"
                        replacement = " --replace" if existing else ""
                        remedy = f" Snapshot {snapshot_name} {problem}: golf snapshot TARGET --as {snapshot_name}{replacement}"
                    else:
                        remedy = f" Build {target} first: golf build {target}"
                raise ValueError(
                    f"Cannot load {provenance['input_paths'].get(name or 'model', path)}: {error}.{remedy}"
                ) from error
            if job:
                job["observed"]["load_seconds"][name] = time.perf_counter() - start
        snapshot, value, _ = loaded[path]
        provenance["inputs"][name or "model"] = snapshot.manifest["fingerprint"]
        if origins is not None:
            try:
                origins[name or "model"] = input_parts(value)
            except Exception:
                # A value golf cannot walk: the saved model does not say which parts are whose.
                origins = None
        file_modules.update(snapshot.manifest["provenance"].get("file_modules", []))
        if name:
            values[name] = value
        else:
            positional.append(value)
    bound = inspect.signature(function).bind(*positional, **values)
    bound.apply_defaults()
    parameter_values = {name: value for name, value in bound.arguments.items() if name not in paths}
    if positional:
        parameter_values.pop(next(iter(bound.arguments)))
    for name, value in parameter_values.items():
        try:
            json.dumps(value, allow_nan=False)
        except (ValueError, TypeError):
            parameter_values[name] = {"python_type": type(value).__qualname__, "repr": repr(value)}
    provenance.update(params=parameter_values, file_modules=sorted(file_modules))
    _progress("script")
    start = time.perf_counter()
    with contextlib.ExitStack() as stack:
        from . import stream

        if not scratch and _send is not None and (files := stream.folder()) is not None:
            target = job.get("target") if job else None
            if target is None:
                target = _artifact_name(project, destination) if publication is None else entry
            if target is None:
                # The page shows only the project's models.
                print(
                    f"golf live: {destination} is outside the project, so the page does not show its parts",
                    file=sys.stderr,
                )
            else:
                # The parts each unchanged input target gave, by the part's id: a part the script
                # places as such an input gave it is sent with that target, so the page knows it is
                # as the saved model has it.
                targets = job.get("unchanged_inputs", {}) if job else {}
                sources = {
                    part: targets[name] for name, parts in (origins or {}).items() if name in targets for part in parts
                }
                stack.enter_context(stream.streaming(files, target, _send, project.root, sources))
        if entry == "golf_live_worker.revisions:compare":
            from . import revisions

            sources = _catalog_sources(project, paths, provenance)
            previous, revisions._input_sources = revisions._input_sources, sources
            try:
                value = function(*bound.args, **bound.kwargs)
            finally:
                revisions._input_sources = previous
        elif publication is not None and len(paths) >= 2:
            from .assembly_comparison import bind_inputs

            displays = {name: loaded[path][2] for name, path in paths.items()}
            with bind_inputs(displays, provenance["inputs"], lambda: _catalog_sources(project, paths, provenance)):
                value = function(*bound.args, **bound.kwargs)
        else:
            value = function(*bound.args, **bound.kwargs)
    _progress("export")
    if job:
        job["observed"]["build_seconds"] = time.perf_counter() - start
        if list(sys.path) != job["search_path"]:
            job["observed"]["volatile"] = "project changed the Python import path"
    if scratch:
        from .report import Report

        if isinstance(value, Report):
            if value.overlays or value.private is not None:
                raise ValueError("Scratch analyses cannot return overlays or private payloads")
            value = value.summary
        if not isinstance(value, dict):
            raise ValueError("Scratch analyses must return a Report summary or a plain dict")
        json.dumps(value, allow_nan=False)
        return {"summary": value, "inputs": provenance["inputs"]}
    if publication is None:
        if imports:
            provenance["cad_imports"] = imports
        for source in imports:
            label = source["file"] or f"bytes read by {entry}"
            for warning in source["warnings"]:
                print(f"{label}: {warning}", file=sys.stderr)
            if skipped := source["report"]["faces_skipped"]:
                raise ValueError(f"{label}: CAD import skipped {skipped} faces. Model was not published.")
            if not source["complete"]:
                raise ValueError(f"{label}: CAD conversion omitted geometry. Model was not published.")
        start = time.perf_counter()
        manifest = save_model(destination, value, provenance, origins)
        if job:
            job["observed"]["write_seconds"] = time.perf_counter() - start
        name = _artifact_name(project, destination)
        return {"model": str(destination), "artifact": name, "fingerprint": manifest["fingerprint"]}
    return publication.publish(value)


def configured_target(project, command, entry):
    """The one named target whose entry is `entry`, so `golf build module:function` builds it.

    `None` when no target has that entry, which leaves a one-off run. Several targets can share an
    entry with different parameters; the caller must then choose one by name.
    """
    names = [
        name
        for name, spec in project.targets.specs.items()
        if spec.get("entry") == entry and project.targets.operations.get(name) == command
    ]
    if len(names) > 1:
        listed = ", ".join(sorted(names))
        raise ValueError(f"{entry} is the entry of several {command} targets: {listed}. Name one of them.")
    return names[0] if names else None


def _artifact_name(project, destination):
    """The configured model saved at `destination`, else its path in the project, else None."""
    name = next((key for key, path in project.models.items() if (project.root / path).resolve() == destination), None)
    if name is None and destination.is_relative_to(project.root):
        name = destination.relative_to(project.root).as_posix()
    return name


def dispatch(project, args, exchange):
    from . import build_graph, build_store

    if args.job:
        job = json.loads(args.job.read_bytes())
        job["observed"] = {"root": str(project.root), "sources": {}, "assets": {}, "load_seconds": {}}
        result = execute(project, job["operation"], job["entry"], job["models"], job["params"], job["output"], job=job)
        observed = job["observed"]
        observed.pop("root")
        return {"reply": result, "observed": observed}
    if args.command == "cache":
        if not project.targets:
            raise ValueError("golf cache requires a schema-2 project.")
        return build_store.cache(project, args.entry == "prune")
    entry = args.entry
    if args.command == "scratch":
        if entry and ":" not in entry:
            if args.model or args.param:
                raise ValueError(f"{entry} takes its inputs and parameters from pyproject.toml")
            targets = project.targets
            if targets is None or entry not in targets.specs:
                raise ValueError(f"Unknown analysis {entry!r}")
            targets.validate_graph(entry)
            if targets.operations[entry] != "analyse":
                raise ValueError(f"{entry} is not an analysis. Scratch runs analyses only.")
            spec = targets.specs[entry]
            models = [
                f"{name}={targets.snapshots / target.removeprefix('snapshot:') if target.startswith('snapshot:') else targets.outputs[target]}"
                for name, target in spec.get("inputs", {}).items()
            ]
            params = [f"{name}={json.dumps(value)}" for name, value in spec.get("params", {}).items()]
            return execute(project, "scratch", spec["entry"], models, params, args.out, scratch_name=entry)
        return execute(project, "scratch", entry, args.model, args.param, args.out)
    if project.targets and ":" in (entry or "") and not (args.model or args.out):
        # Without inputs or an output, a configured target's own entry means that target.
        entry = configured_target(project, args.command, entry) or entry
    if project.targets and ":" not in (entry or ""):
        if args.model:
            raise ValueError(
                "Named targets take inputs from pyproject.toml. Use an explicit Python entry with --model."
            )
        return build_graph.run_named(
            project,
            args.command,
            entry,
            args.param,
            args.out,
            exchange,
            args.runtime_build,
            args.runtime_protocol,
            compare=getattr(args, "compare", False),
            send=_send,
        )
    return execute(project, args.command, args.entry, args.model, args.param, args.out)


def line_writer(reply):
    """A function that writes one JSON message as a line to `reply`. Threads of a build may send
    lines at the same time: each line is written whole, in one call, so lines never mix."""
    lock = threading.Lock()

    def write(message, *, flush=True):
        line = json.dumps(message, allow_nan=False) + "\n"
        with lock:
            reply.write(line)
            if flush:
                reply.flush()

    return write


def main(argv=None):
    from .process_lifetime import bind_to_parent

    bind_to_parent()
    from .part_build import install_part_build

    install_part_build()
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", type=Path, default=Path.cwd())
    parser.add_argument("--runtime-build", required=True)
    parser.add_argument("--runtime-protocol", required=True)
    parser.add_argument("--source-version")
    parser.add_argument("command", choices=["build", "analyse", "scratch", "cache"])
    parser.add_argument("--job", type=Path)
    parser.add_argument("entry", nargs="?")
    parser.add_argument("--model", action="append", default=[])
    parser.add_argument("--param", action="append", default=[])
    parser.add_argument("--out")
    parser.add_argument("--compare", action="store_true")
    args = parser.parse_args(argv)
    # Reserve a private reply stream. Native code and subprocesses also inherit stderr for fd 1.
    with (
        os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8") as reply,
        os.fdopen(os.dup(sys.stdin.fileno()), encoding="utf-8") as incoming,
        open(os.devnull, "rb") as empty,
    ):
        os.dup2(empty.fileno(), sys.stdin.fileno())

        write = line_writer(reply)
        global _send
        _send = write

        def exchange(job):
            key = "schedule" if "event" in job else "execute"
            write({key: job})
            response = json.loads(incoming.readline())
            if "error" in response:
                raise ValueError(f"{job.get('command', args.command)}: {response['error']}")
            return response

        sys.stdout.flush()
        os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
        try:
            project = Project(args.project)
            project.check_runtime(args.runtime_build, args.runtime_protocol, args.source_version)
            result = dispatch(project, args, exchange)
            write({"result": result}, flush=False)
        except Exception as error:
            traceback.print_exception(error, file=sys.stderr)
            if golf_errors.is_golf_error(error):
                # The same JSON line golf-live prints for a modelling error of its own.
                print(json.dumps({"golf": golf_errors.detail(error)}), file=sys.stderr)
            if args.job:
                write({"result": {"error": f"{type(error).__name__}: {error}"}}, flush=False)
            else:
                parser.exit(1)


if __name__ == "__main__":
    main()
