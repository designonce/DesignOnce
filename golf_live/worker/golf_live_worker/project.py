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
from pathlib import Path

from .artifact import ModelArtifact, _replace, file_module_name, save_model
from .report import Publication


class _ProjectSource(importlib.machinery.SourceFileLoader):
    def get_code(self, fullname):
        # Timestamp-based bytecode can match a same-size edit made in the same second.
        return self.source_to_code(self.get_data(self.path), self.path)


@contextlib.contextmanager
def _read_project_source(root):
    package_dirs = {Path(sysconfig.get_path(key)).resolve() for key in ("purelib", "platlib")}

    class ProjectFinder(importlib.machinery.PathFinder):
        @classmethod
        def find_spec(cls, fullname, path=None, target=None):
            spec = super().find_spec(fullname, path, target)
            if spec and isinstance(spec.loader, importlib.machinery.SourceFileLoader):
                source = Path(spec.origin).resolve()
                if source.is_relative_to(root) and not any(source.is_relative_to(folder) for folder in package_dirs):
                    spec.loader = _ProjectSource(fullname, str(source))
            return spec

    # Keep the order and behavior of Python's other import hooks.
    index = sys.meta_path.index(importlib.machinery.PathFinder)
    sys.meta_path[index] = ProjectFinder
    try:
        yield
    finally:
        if ProjectFinder in sys.meta_path:
            sys.meta_path[sys.meta_path.index(ProjectFinder)] = importlib.machinery.PathFinder


class Project:
    def __init__(self, directory):
        directory = Path(directory).resolve()
        for folder in (directory, *directory.parents):
            path = folder / "pyproject.toml"
            if path.is_file():
                try:
                    metadata = tomllib.loads(path.read_text(encoding="utf-8"))
                except tomllib.TOMLDecodeError as error:
                    raise ValueError(f"Cannot read {path}: {error}") from error
                config = metadata.get("tool", {}).get("golf")
                if config is not None:
                    self.root = folder
                    self.metadata = metadata
                    self.config = config
                    break
            if (folder / ".git").exists():
                raise ValueError(f"No Golf project at {directory}. Run golf init first.")
        else:
            raise ValueError(f"No Golf project at {directory}. Run golf init first.")
        if self.config.get("schema", 1) != 1:
            raise ValueError(f"Unsupported project schema at {self.root}. Update Golf.")
        self.src = self.root / self.config.get("src", "src")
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
        path = (self.root / source).resolve()
        relative = path.relative_to(self.root).as_posix()
        name = file_module_name(relative)
        if path.is_relative_to(self.src):
            parts = list(path.relative_to(self.src).with_suffix("").parts)
            if parts[-1] == "__init__":
                parts.pop()
            if parts and all(part.isidentifier() for part in parts):
                module = importlib.import_module(".".join(parts))
                if Path(module.__file__).resolve() != path:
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


def execute(project, command, entry, models, params, output):
    imports = []
    with _read_project_source(project.root), contextlib.ExitStack() as stack:
        if command == "build":
            from .cad_imports import recording_step_imports

            stack.enter_context(recording_step_imports(imports))
        return _execute(project, command, entry, models, params, output, imports)


def _execute(project, command, entry, models, params, output, imports):
    sys.path[:0] = [str(project.src), str(project.root)]
    os.chdir(project.root)
    entry = entry or project.default
    if not models and command == "analyse":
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
    file_modules = (
        {(project.root / module).resolve().relative_to(project.root).as_posix()} if module.endswith(".py") else set()
    )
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
    if destination.is_relative_to(pages) or pages.is_relative_to(destination):
        raise ValueError("Model and report outputs must be outside the authored pages directory")
    for name, path in paths.items():
        source = (project.root / path).resolve()
        if destination == source or destination.is_relative_to(source) or source.is_relative_to(destination):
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
    publication = Publication(destination, provenance) if command == "analyse" else None

    def record_output():
        if output and destination != project.root and destination.is_relative_to(project.root):
            relative = destination.relative_to(project.root).as_posix()
            registry = project.root / ".golf" / "outputs" / command
            registry.mkdir(parents=True, exist_ok=True)
            record = registry / (hashlib.sha256(relative.encode()).hexdigest() + ".json")
            _replace(record, json.dumps(relative).encode())

    try:
        if publication is not None:
            record_output()
        result = _invoke(project, entry, paths, params, file_modules, destination, provenance, imports, publication)
        if publication is None:
            record_output()
        return result
    except BaseException as error:
        if publication is not None:
            publication.fail(error)
        raise


def _invoke(project, entry, paths, params, file_modules, destination, provenance, imports, publication):
    function = project.entry(entry)
    values = _bindings(params, values=True)
    if paths.keys() & values.keys():
        raise ValueError("A model and a parameter have the same argument name")
    positional = []
    for name, path in paths.items():
        snapshot = project.load_model(path)
        provenance["inputs"][name or "model"] = snapshot.manifest["fingerprint"]
        file_modules.update(snapshot.manifest["provenance"].get("file_modules", []))
        if name:
            values[name] = snapshot.load()
        else:
            positional.append(snapshot.load())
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
    if publication is None:
        value = function(*bound.args, **bound.kwargs)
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
        manifest = save_model(destination, value, provenance)
        name = next(
            (key for key, path in project.models.items() if (project.root / path).resolve() == destination), None
        )
        if name is None and destination.is_relative_to(project.root):
            name = destination.relative_to(project.root).as_posix()
        return {"model": str(destination), "artifact": name, "fingerprint": manifest["fingerprint"]}
    return publication.publish(function(*bound.args, **bound.kwargs))


def main(argv=None):
    from .process_lifetime import bind_to_parent

    bind_to_parent()
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", type=Path, default=Path.cwd())
    parser.add_argument("--runtime-build", required=True)
    parser.add_argument("--runtime-protocol", required=True)
    parser.add_argument("--source-version")
    parser.add_argument("command", choices=["build", "analyse"])
    parser.add_argument("entry", nargs="?")
    parser.add_argument("--model", action="append", default=[])
    parser.add_argument("--param", action="append", default=[])
    parser.add_argument("--out")
    args = parser.parse_args(argv)
    # Reserve a private reply stream. Native code and subprocesses also inherit stderr for fd 1.
    with os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8") as reply:
        sys.stdout.flush()
        os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
        try:
            project = Project(args.project)
            project.check_runtime(args.runtime_build, args.runtime_protocol, args.source_version)
            result = execute(project, args.command, args.entry, args.model, args.param, args.out)
            print(json.dumps(result, allow_nan=False), file=reply)
        except Exception as error:
            traceback.print_exception(error, file=sys.stderr)
            if all(hasattr(error, field) for field in ("kind", "operation", "entities")):
                print(f"Golf {error.kind}, operation {error.operation}, entities {error.entities}", file=sys.stderr)
            parser.exit(1)


if __name__ == "__main__":
    main()
