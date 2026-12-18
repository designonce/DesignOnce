# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Install a self-contained golf wheel and use it on this machine, with no Buck or checkout build.

    python try_wheel.py design_once-*.whl

Run it with CPython 3.11 or later; `uv` must be on PATH. `golf init` fetches pytest from PyPI.
"""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import urllib.request

SMOKE = Path(__file__).resolve().parents[2] / "bindings/python/golf_py/tests/smoke.py"
NEVER_ENDS = """
import os
from pathlib import Path


def build():
    marker = Path(__file__).with_name("builder-pid")
    marker.with_suffix(".part").write_text(str(os.getpid()))
    marker.with_suffix(".part").replace(marker)
    while True:
        pass
"""


def run(*command, cwd, env):
    print("$", *command, flush=True)
    done = subprocess.run(list(map(str, command)), cwd=cwd, env=env, capture_output=True, text=True, timeout=300)
    if done.returncode:
        raise SystemExit(f"exit {done.returncode}\n{done.stdout}\n{done.stderr}")
    return done.stdout


def running(pid):
    """Whether the process runs: a stopped one can stay as a zombie until its new parent collects it."""
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return bool(state) and not state.startswith("Z")


def check_render(golf, project, out, env, *options):
    run(golf, "render", "--view", "iso", "--out", out, *options, cwd=project, env=env)
    images = list(out.rglob("*.png"))
    assert images and all(image.read_bytes().startswith(b"\x89PNG") for image in images), images


def check_live_page(golf, project, env):
    server = subprocess.Popen(
        [golf, "--renderer", "cpu", "live", "open"], cwd=project, env=env, stdout=subprocess.PIPE, text=True
    )
    try:
        reply = ""
        for line in server.stdout:
            reply += line
            if line.startswith("}"):
                break
        with urllib.request.urlopen(json.loads(reply)["url"], timeout=30) as page:
            assert page.status == 200 and b"data-golf-project" in page.read()
    finally:
        server.terminate()
        server.wait(timeout=30)


def check_builder_stops_with_golf(golf, project, env):
    """Kills `golf build` while its builder loops, and waits for the builder's process to stop."""
    (project / "src/never_ends.py").write_text(NEVER_ENDS)
    with (project / "pyproject.toml").open("a") as config:
        config.write('\n[tool.golf.models.never_ends]\nentry = "never_ends:build"\n')
    marker = project / "src/builder-pid"
    with subprocess.Popen([golf, "build", "never_ends"], cwd=project, env=env) as process:
        deadline = time.monotonic() + 60
        while not marker.exists():
            assert process.poll() is None, "golf build stopped before its builder ran"
            assert time.monotonic() < deadline, "the builder did not start"
            time.sleep(0.05)
        builder = int(marker.read_text())
        assert builder != process.pid and running(builder)
        process.kill()
    deadline = time.monotonic() + 30
    while running(builder):
        assert time.monotonic() < deadline, f"builder {builder} still runs after golf was killed"
        time.sleep(0.05)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("wheel", type=Path)
    parser.add_argument("--browser", action="store_true", help="also render with this machine's Chrome or Edge")
    args = parser.parse_args()
    wheel = args.wheel.resolve()
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder).resolve()
        # `golf setup` writes hooks for the agent session it finds in the environment.
        private = ("PYTHON", "GOLF_", "CLAUDE", "CODEX", "AI_AGENT")
        env = {key: value for key, value in os.environ.items() if not key.startswith(private)}
        (root / "home").mkdir()
        env |= {
            "GOLF_DEV_WHEEL": str(wheel),
            "GOLF_DEV_WHEEL_SHA256": hashlib.sha256(wheel.read_bytes()).hexdigest(),
            "HOME": str(root / "home"),
            "XDG_CACHE_HOME": str(root / "cache"),
        }
        run(sys.executable, "-m", "venv", root / "venv", cwd=root, env=env)
        python, golf = root / "venv/bin/python", root / "venv/bin/golf"
        run(python, "-m", "pip", "install", "--no-index", "--no-deps", wheel, cwd=root, env=env)
        print(run(golf, "--version", cwd=root, env=env))

        # golf_py is inside the package; the launcher puts it on the path for golf's own workers.
        package = run(python, "-c", "import design_once; print(design_once.__path__[0])", cwd=root, env=env).strip()
        run(python, SMOKE, cwd=root, env=env | {"PYTHONPATH": str(Path(package) / "python")})

        project = root / "stand"
        run(golf, "init", project, cwd=root, env=env)
        built = json.loads(run(golf, "build", cwd=project, env=env))
        assert Path(built["model"]).is_dir(), built
        measured = json.loads(run(golf, "analyse", "visibility", cwd=project, env=env))
        assert math.isclose(measured["result"]["volume"], 400), measured
        run(golf, "export", "step", "--out", root / "stand.step", cwd=project, env=env)
        assert (root / "stand.step").read_bytes().startswith(b"ISO-10303-21")
        check_render(golf, project, root / "cpu", env | {"GOLF_RENDER_BROWSER": "none"}, "--cpu-fallback")
        setup = json.loads(run(golf, "setup", "--harness", "claude-remote", cwd=project, env=env))
        # Setup then waits for a page to be published; `stop` says golf does not support this machine.
        assert setup["harness"] == "claude-remote" and not setup.get("stop"), setup
        check_live_page(golf, project, env)
        check_builder_stops_with_golf(golf, project, env)
        if args.browser:
            check_render(golf, project, root / "browser", env)
    print("ok")


if __name__ == "__main__":
    main()
