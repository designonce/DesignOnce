# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Version-independent project lookup performed before the native CLI parses its arguments."""

import importlib.metadata
import json
import os
import re
import signal
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

OPTIONS_WITH_VALUES = {
    "--renderer",
    "--memory-limit",
    "--timeout-prepare",
    "--timeout-script",
    "--timeout-validate",
    "--timeout-measure",
    "--timeout-mesh",
    "--timeout-step",
    "--timeout-render",
    "--timeout-export",
    "--timeout-compare",
}


def _locate(argv):
    directory = Path.cwd()
    command = None
    destination = None
    venv = None
    inputs = []
    words = iter(argv)
    for token in words:
        if token == "--":
            inputs.extend(words)
            break
        flag, equals, value = token.partition("=")
        if (
            flag in OPTIONS_WITH_VALUES
            or flag == "--project"
            or (command == "init" and flag in ("--directory", "--venv"))
        ):
            if not equals:
                value = next(words, None)
            if value is None:
                return None
            if flag == "--project":
                directory = Path(value)
            elif flag == "--directory":
                destination = Path(value)
            elif flag == "--venv":
                venv = value
        elif command is None:
            if flag in ("--version", "-V", "--help", "-h"):
                return None
            if not token.startswith("-"):
                command = token
        elif command == "init":
            if token.startswith("-"):
                return None
            inputs.append(token)
    if command is None:
        return None
    initializing = command == "init"
    if initializing and destination is None and len(inputs) == 1:
        candidate = Path(inputs[0])
        if candidate.suffix.lower() not in (".step", ".stp") and not candidate.is_file():
            destination = candidate
    directory = (destination or directory).resolve()
    for folder in (directory,) if initializing else (directory, *directory.parents):
        project = folder / "pyproject.toml"
        if project.is_file():
            try:
                cfg = tomllib.loads(project.read_text(encoding="utf-8"))
            except tomllib.TOMLDecodeError as error:
                raise ValueError(f"Cannot read {project}: {error}") from error
            if "golf" in cfg.get("tool", {}):
                return folder, cfg, initializing, venv
        if command in {"build", "analyse", "live"} and (folder / "golf_project.json").is_file():
            raise ValueError(f"Run golf init --directory {folder} to migrate the existing Golf project.")
        if (folder / ".git").exists():
            break
    return None


def selected_venv(root, override=None):
    if override:
        return Path(override).resolve()
    record = root / ".golf/environment.json"
    if record.is_file():
        settings = json.loads(record.read_bytes())
        if settings.get("schema") != 1:
            raise ValueError(f"Unsupported environment schema in {record}. Update the bootstrap CLI.")
        return (root / settings["venv"]).resolve()
    return (root / ".venv").resolve()


def project_pin(config):
    pins = [
        r
        for r in config.get("project", {}).get("dependencies", [])
        if re.fullmatch(r"design[-_]once\s*==\s*[^\s;]+", r, re.I)
    ]
    if len(pins) != 1:
        raise ValueError("Declare one exact design-once==VERSION dependency in pyproject.toml")
    return pins[0].split("==")[1].strip()


def invoking_runtime():
    package = Path(__file__).resolve().parent
    if not (package / "build-id").is_file():
        from ._platform import find, not_installed_message

        found = find()
        if found is None:
            raise ValueError(not_installed_message())
        package = Path(found[0])
    return {
        "id": (package / "build-id").read_text().strip(),
        "protocol": (package / "python/golf_live_worker/protocol_version.txt").read_text().strip(),
        "channel": (package / "channel").read_text().strip(),
        "version": importlib.metadata.version("design-once"),
        "python": sys.executable,
    }


def finish_init_lock(root):
    pending = root / ".golf/init-lock-pending"
    if not pending.exists():
        return
    uv = shutil.which("uv")
    if uv is None:
        raise ValueError(f"Install uv and rerun golf init --directory {root} to finish updating uv.lock.")
    subprocess.run([uv, "lock"], cwd=root, check=True, stdout=sys.stderr)
    pending.unlink(missing_ok=True)


def dispatch():
    located = _locate(sys.argv[1:])
    if located is None:
        return
    root, config, initializing, override = located
    if config["tool"]["golf"].get("schema", 1) not in (1, 2):
        raise ValueError(f"Unsupported project schema in {root}. Update the bootstrap CLI.")
    venv = selected_venv(root, override)
    pin = project_pin(config)
    if Path(sys.prefix).resolve() == venv:
        if importlib.metadata.version("design-once") != pin:
            raise ValueError(f"The project requires design-once=={pin}. Sync {venv} before running Golf.")
        if not os.environ.pop("GOLF_PROJECT_DISPATCH", None):
            os.environ.pop("GOLF_INVOKING_RUNTIME", None)
        os.environ["GOLF_PROJECT_RELEASE"] = pin
        return
    python = venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    if initializing:
        finish_init_lock(root)
        from golf_live_worker.environment import ensure_runtime

        ensure_runtime(root, venv, config, explicitly_selected=bool(override))
    elif not python.is_file():
        raise ValueError(f"Project environment missing at {venv}. Run golf init --directory {root}.")
    if os.environ.get("GOLF_PROJECT_DISPATCH"):
        raise ValueError(f"Project dispatch failed to enter {venv}. Run golf init --directory {root}.")
    env = os.environ.copy()
    env["GOLF_PROJECT_DISPATCH"] = str(root)
    env["GOLF_INVOKING_RUNTIME"] = json.dumps(invoking_runtime())
    argv = [str(python), "-I", "-m", "design_once", *sys.argv[1:]]
    if os.name != "nt":
        os.execve(python, argv, env)
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    raise SystemExit(subprocess.call(argv, env=env))


def enter_project():
    try:
        dispatch()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"golf: {error}") from error
