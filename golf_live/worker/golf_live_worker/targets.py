# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Named project targets and the files that can invalidate a recipe."""

import hashlib
import importlib.metadata
import json
import keyword
import os
import platform
import re
import sys
from pathlib import Path
from urllib.parse import urlparse
from urllib.request import url2pathname


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, allow_nan=False).encode()).hexdigest()


def file_hash(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def logical_path(root, path):
    # Do not normalize "..": after a symlink it can refer to a different directory.
    path = Path(path).absolute()
    return path.relative_to(root).as_posix() if path.is_relative_to(root) else str(path)


def verify_search(root, observed):
    for path, present in observed.get("search", {}).items():
        if (root / path).is_file() != present:
            return f"Python import candidate changed: {path}"
    for path, present in observed.get("search_dirs", {}).items():
        if (root / path).is_dir() != present:
            return f"Python import candidate changed: {path}"
    return None


def is_portable(name):
    return not (
        not isinstance(name, str)
        or not re.fullmatch("[A-Za-z0-9_][A-Za-z0-9_-]*", name)
        or name.lower() in {"snapshots", "reports", "site", "renders", "exports", "con", "prn", "aux", "nul"}
        or re.fullmatch("(?i)(?:com|lpt)[0-9]", name)
    )


def portable(name):
    if not is_portable(name):
        raise ValueError(f"Choose a portable target or snapshot name: {name!r}")
    return name


def overlap(a, b):
    return a.is_relative_to(b) or b.is_relative_to(a)


class Targets:
    def __init__(self, project):
        self.project = project
        self.reports = Path(project.config.get("reports", "build/reports"))
        self.snapshots = project.root / "build/snapshots"
        self.specs = {}
        self.outputs = {}
        self.operations = {}
        self.reserved = [self.snapshots, *(project.root / s for s in (".git", ".golf", ".venv", "pages"))]
        if project.src.resolve() != project.root:
            self.reserved.append(project.src)
        if (settings := project.root / ".golf/environment.json").is_file():
            env = project.root / json.loads(settings.read_bytes())["venv"]
            self.reserved.append(env)
        used = {}
        for table, op in (("models", "build"), ("analyses", "analyse")):
            entries = project.config.get(table, {})
            if not isinstance(entries, dict):
                raise ValueError(f"Expected a [tool.golf.{table}] table")
            for name, spec in entries.items():
                portable(name)
                if name.casefold() in used:
                    raise ValueError(f"Duplicate project target {name!r}")
                if not isinstance(spec, dict):
                    raise ValueError(f"{name}: expected a target table")
                base = Path("build") if op == "build" else self.reports
                destination = spec.get("output")
                if "output" in spec and (not isinstance(destination, str) or not destination):
                    raise ValueError(f"{name}: expected an output path")
                output = (project.root / (destination or base / name)).resolve()
                if not output.is_relative_to(project.root) or any(
                    overlap(output, p.resolve()) for p in [*self.reserved, *self.outputs.values()]
                ):
                    raise ValueError(f"{name}: overlapping or out-of-project output {output}")
                self.outputs[name] = output
                self.specs[name] = spec
                self.operations[name] = op
                used[name.casefold()] = name

    def _validate_spec(self, name, chain):
        spec = self.specs[name]
        allowed = {"entry", "inputs", "params", "files", "optional_files", "output"}
        if self.operations[name] == "build":
            allowed.add("cache")
        if spec.keys() - allowed or not isinstance(spec.get("entry"), str):
            raise ValueError(f"{chain}: expected a target table with an entry and supported fields")
        for key in ("inputs", "params"):
            arguments = spec.get(key, {})
            if not isinstance(arguments, dict) or any(not k.isidentifier() or keyword.iskeyword(k) for k in arguments):
                raise ValueError(f"{chain}: invalid {key} argument names")
        if spec.get("inputs", {}).keys() & spec.get("params", {}).keys():
            raise ValueError(f"{chain}: a parameter and input have the same name")
        for key in ("files", "optional_files"):
            patterns = spec.get(key, [])
            if not isinstance(patterns, list) or any(not isinstance(p, str) or not p for p in patterns):
                raise ValueError(f"{chain}: {key} must contain file paths or patterns")
        cache = spec.get("cache", True)
        if type(cache) is not bool and cache not in ("auto", "volatile"):
            raise ValueError(f"{chain}: use true, false, 'auto' or 'volatile' for cache")

    def validate_graph(self, target=None):
        """Check the requested model closure and return its named targets."""
        visited = set()

        def visit(name, path):
            if name in path:
                raise ValueError("Dependency cycle: " + " -> ".join([*path, name]))
            if name in visited:
                return
            self._validate_spec(name, " -> ".join([*path, name]))
            for child in self.specs[name].get("inputs", {}).values():
                if isinstance(child, str) and child.startswith("snapshot:"):
                    portable(child.removeprefix("snapshot:"))
                elif isinstance(child, str) and self.operations.get(child) == "build":
                    visit(child, [*path, name])
                else:
                    raise ValueError("Unknown model dependency: " + " -> ".join([*path, name, str(child)]))
            visited.add(name)

        for name in self.specs if target is None else (target,):
            visit(name, [])
        return visited

    def separate(self, destination):
        if any(overlap(destination, path.resolve()) for path in [*self.reserved, *self.outputs.values()]):
            raise ValueError(f"{destination} overlaps a reserved project output. Choose a separate --out.")

    def excluded_source_dirs(self):
        root = self.project.root
        selected = root / ".venv"
        settings = root / ".golf/environment.json"
        if settings.is_file():
            selected = root / json.loads(settings.read_bytes())["venv"]
        return {
            p.resolve()
            for p in [
                *self.outputs.values(),
                self.snapshots,
                Path(sys.prefix),
                selected,
                root / "build",
                root / self.reports,
                root / ".git",
                root / ".golf",
                root / ".venv",
                root / "pages",
            ]
        }

    def inventory(self):
        root = self.project.root
        excluded = self.excluded_source_dirs()
        names = set()
        scanned = set()
        for base in dict.fromkeys((root, self.project.src)):
            if base in scanned:
                continue
            ancestors = {}
            for folder, dirs, files in os.walk(base, followlinks=True):
                folder = Path(folder)
                try:
                    resolved = folder.resolve()
                except RuntimeError:
                    dirs.clear()
                    continue
                parents = ancestors.pop(folder, frozenset())
                if resolved in parents or (folder != base and any(resolved.is_relative_to(p) for p in excluded)):
                    dirs.clear()
                    continue
                scanned.add(folder)
                dirs[:] = [d for d in dirs if d not in {".git", ".golf", ".venv", "__pycache__", ".pytest_cache"}]
                for directory in dirs:
                    ancestors[folder / directory] = parents | {resolved}
                names.update(
                    logical_path(root, folder / f) for f in files if f.endswith(".py") and (folder / f).is_file()
                )
        return digest(sorted(names))

    def recipe(self, name, runtime, inventory):
        spec = self.specs[name]
        return dict(
            entry=spec["entry"],
            bindings=spec.get("inputs", {}),
            params=spec.get("params", {}),
            files=self.files(name),
            runtime=runtime,
            inventory=inventory,
            src=str(self.project.src.relative_to(self.project.root)),
            policy=spec.get("cache", True),
        )

    def files(self, name):
        import glob

        root = self.project.root
        result = {}
        spec = self.specs[name]
        for key in ("files", "optional_files"):
            for pattern in spec.get(key, []):
                paths = sorted(
                    root / p for p in glob.iglob(pattern, root_dir=root, recursive=True) if (root / p).is_file()
                )
                if not paths and key == "files":
                    raise ValueError(f"{name}: no file matches {pattern!r}")
                for path in paths:
                    result[logical_path(root, path)] = file_hash(path)
        return result


def environment(project, build, protocol):
    distributions = []
    editable = []
    untracked = []
    for dist in importlib.metadata.distributions():
        metadata = dist.read_text("direct_url.json")
        direct = json.loads(metadata or "{}")
        name = dist.metadata.get("Name")
        if not name or not dist.version:
            untracked.append(name or "<distribution without a name>")
            continue
        record = dist.read_text("RECORD")
        if direct.get("dir_info", {}).get("editable"):
            url = urlparse(direct.get("url", ""))
            if url.scheme == "file" and Path(url2pathname(url.path)).resolve() == project.root:
                # The source loader tracks ordinary imports from this checkout. An editable
                # pointing anywhere else, including the original of a copy, is not equivalent.
                metadata = {**direct, "url": "."}
            else:
                editable.append(name)
        elif record is None:
            untracked.append(name)
        # Installed wheel metadata identifies a normal install even without a lock file.
        distributions.append((name, dist.version, digest([record, metadata])))
    lock = project.root / "uv.lock"
    return {
        "build": build,
        "protocol": protocol,
        "python": sys.version,
        "platform": platform.platform(),
        "packages": digest(sorted(distributions)),
        "editable": sorted(editable),
        "untracked": sorted(untracked),
        "prefix": logical_path(project.root, sys.prefix),
        "lock": file_hash(lock) if lock.exists() else None,
    }


def probe(root, operation, name, build, protocol, source_version):
    """Return current recipe inputs without opening manifests or importing project code."""
    import importlib.util
    import tomllib
    from types import SimpleNamespace

    from design_once.project_env import project_pin, selected_venv

    root = Path(root).resolve()
    raw = (root / "pyproject.toml").read_bytes()
    env_path = root / ".golf/environment.json"
    env_hash = file_hash(env_path) if env_path.is_file() else None
    metadata = tomllib.loads(raw.decode("utf-8"))
    config = metadata["tool"]["golf"]
    if config.get("schema") != 2:
        raise ValueError("Native warm validation requires schema 2.")
    default = config["default"]
    name = name or default
    worker = Path(__file__).resolve().parent
    extension = importlib.util.find_spec("golf_py")
    ext = Path(extension.origin).resolve() if extension and extension.origin else None
    if (
        ext is None
        or ext.parent != worker.parent
        or not ext.name.startswith("golf_py.")
        or (worker.parent.parent / "build-id").read_text().strip() != build
        or (worker / "protocol_version.txt").read_text().strip() != protocol
    ):
        raise ValueError("The native Golf CLI and Python worker differ.")
    if not source_version and Path(sys.prefix).resolve() != selected_venv(root):
        raise ValueError("Select the project environment.")
    if project_pin(metadata) != (source_version or importlib.metadata.version("design-once")):
        raise ValueError("The selected runtime must match the project pin.")
    project = SimpleNamespace(root=root, config=config, src=root / config.get("src", "src"))
    graph = Targets(project)
    if graph.operations.get(default) != "build" or graph.operations.get(name) != operation:
        raise ValueError("Select a configured model or analysis target.")
    closure = graph.validate_graph(name)
    stamp = graph.inventory()
    runtime = environment(project, build, protocol)
    if runtime["editable"] or runtime["untracked"]:
        raise ValueError("The selected runtime contains an untracked distribution.")
    targets = {
        target: dict(folder=str(graph.outputs[target]), recipe=graph.recipe(target, runtime, stamp))
        for target in closure
    }
    checks = {
        "pyproject.toml": hashlib.sha256(raw).hexdigest(),
        "uv.lock": runtime["lock"],
        ".golf/environment.json": env_hash,
    }
    return dict(
        name=name, targets=targets, checks=checks, python=list(sys.version_info[:2]), snapshots=str(graph.snapshots)
    ), graph


def verify_probe_inputs(graph, sampled):
    targets = sampled["targets"]
    inventory = graph.inventory()
    return all(
        target["recipe"]["inventory"] == inventory and target["recipe"]["files"] == graph.files(name)
        for name, target in targets.items()
    )


if __name__ == "__main__":
    from .process_lifetime import bind_to_parent

    bind_to_parent()
    sampled, graph = probe(*sys.argv[1:])
    print(json.dumps({"probe": sampled}), flush=True)
    if (command := sys.stdin.readline()) and json.loads(command):
        print(json.dumps({"result": verify_probe_inputs(graph, sampled)}))
    else:
        print(json.dumps({"result": False}))
