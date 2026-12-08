# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import importlib.metadata
import json
import os
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

from design_once import wheel_cache
from design_once.project_env import project_pin

from .artifact import _replace


def invoking_release():
    dev = os.environ.get("GOLF_DEV_WHEEL")
    if dev:
        version = Path(dev).name.split("-")[1]
        if Path(dev).name != wheel_cache.wheel_name(version):
            raise ValueError("GOLF_DEV_WHEEL must be a compatible self-contained Golf wheel")
        return version, "dev"
    version = importlib.metadata.version("design-once")
    import golf_py

    channel = Path(golf_py.__file__).resolve().parents[1] / "channel"
    return version, channel.read_text(encoding="utf-8").strip()


def project_release(config):
    mapping = config.get("tool", {}).get("uv", {})
    source = mapping.get("sources", {}).get("design-once", {})
    if source:
        index = next(i["url"] for i in mapping["index"] if i["name"] == source["index"])
    else:
        index = wheel_cache.PYPI
    return project_pin(config), index


def ensure_runtime(root, venv, config, *, explicitly_selected=False):
    version, index = project_release(config)
    python = venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    env = os.environ.copy()
    for key in ("PYTHONPATH", "PYTHONHOME", "VIRTUAL_ENV", "GOLF_LIVE_WORKER"):
        env.pop(key, None)
    uv = shutil.which("uv")
    if not python.is_file():
        if explicitly_selected and not venv.is_dir():
            raise ValueError(f"Selected venv does not exist: {venv}")
        if venv.exists() and any(venv.iterdir()):
            raise ValueError(f"Cannot create a venv in nonempty {venv}. Select a dedicated venv with --venv.")
        subprocess.run([sys.executable, "-m", "venv", *(["--without-pip"] if uv else []), venv], env=env, check=True)
    probe = (
        "import importlib.metadata as m, json, sys, platform;"
        "print(json.dumps([sys.prefix, sys.base_prefix, list(sys.version_info[:2]), platform.python_implementation(),"
        "next((d.version for d in m.distributions(name='design-once')), None)]))"
    )
    prefix, base, abi, implementation, installed = json.loads(
        subprocess.check_output([python, "-I", "-c", probe], env=env)
    )
    if Path(prefix).resolve() != venv.resolve() or prefix == base or abi < [3, 11] or implementation != "CPython":
        raise ValueError(f"Incompatible venv {venv}. Select a dedicated CPython 3.11+ venv with --venv.")
    if installed and installed != version:
        raise ValueError(
            f"{venv} has design-once=={installed}; the project requires {version}. Sync the project dependency first."
        )
    if not installed:
        hashes = []
        lockfile = root / "uv.lock"
        if lockfile.is_file():
            packages = tomllib.loads(lockfile.read_text(encoding="utf-8"))["package"]
            platform_package = wheel_cache.split_names(version)[1].split("-")[0].replace("_", "-")
            pinned = [package for package in packages if package.get("version") == version]
            for package in pinned:
                if package["name"] in {"design-once", platform_package}:
                    hashes.extend(w["hash"].removeprefix("sha256:") for w in package.get("wheels", []) if "hash" in w)
            if not hashes or not any(p["name"] == "design-once" and p.get("wheels") for p in pinned):
                raise ValueError("uv.lock does not contain the pinned Golf wheel hashes. Update the project lockfile.")
        if dev := env.get("GOLF_DEV_WHEEL"):
            if Path(dev).name != wheel_cache.wheel_name(version):
                raise ValueError(f"Project requires a development wheel for design-once=={version}")
            with Path(dev).open("rb") as stream:
                digest = env.get("GOLF_DEV_WHEEL_SHA256", "")
                if hashes and digest not in hashes:
                    raise ValueError("Development wheel differs from locked dependency")
                wheels = [
                    wheel_cache.retain(stream, Path(dev).resolve().as_uri(), wheel_cache.wheel_name(version), digest)
                ]
        else:
            wheels = wheel_cache.obtain_wheels(
                version, index, allowed_hashes=hashes, offline=env.get("UV_OFFLINE", "").lower() in {"1", "true"}
            )
        installer = [uv, "pip", "install", "--python", python] if uv else [python, "-m", "pip", "install"]
        subprocess.run([*installer, "--no-deps", "--no-index", *wheels], env=env, check=True, stdout=sys.stderr)
    return python, env


def provision(root, venv, config, *, explicitly_selected=False):
    python, env = ensure_runtime(root, venv, config, explicitly_selected=explicitly_selected)
    check = (
        "import golf_py, pathlib, sysconfig, json;"
        "from golf_live_worker.__main__ import loaded_build_id;"
        "import golf_live_worker as w;"
        "b=loaded_build_id(pathlib.Path(w.__file__).parent,lambda:golf_py.__file__);"
        "assert b, 'the project SDK and worker have no matching build ID';"
        "print(json.dumps([sysconfig.get_path('purelib'), b]))"
    )
    site, build_id = json.loads(subprocess.check_output([python, "-I", "-c", check], env=env))
    src = (root / config["tool"]["golf"].get("src", "src")).resolve()
    if "\n" in str(src) or "\r" in str(src):
        raise ValueError("A project source path cannot contain a newline")
    _replace(Path(site) / "golf_project_src.pth", (str(src) + "\n").encode())
    local = root / ".golf/environment.json"
    local.parent.mkdir(exist_ok=True)
    path = str(venv.relative_to(root)) if venv.is_relative_to(root) else str(venv)
    _replace(local, json.dumps({"schema": 1, "venv": path, "build_id": build_id}).encode())
    return python, env
