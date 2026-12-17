# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
from contextlib import contextmanager
import csv
from collections.abc import Iterator
from functools import cache, partial
import hashlib
import http.server
import io
import json
import math
import os
from pathlib import Path
import re
import runpy
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
import unittest
from unittest.mock import patch
import urllib.parse
import urllib.request
import zipfile

from make_example_pages import prepare_examples
from test_project_assembly import exercise_project_assembly
from simple_index import WheelLink, render_channel
from wheel_checks import RUNTIME, RUNTIME_ORDER, check_wheels as validate_wheels


# Buck's input wheels stay fixed for this process. Tests that damage a plugin cache
# modify separate copies, which the plugin still verifies on every read.
@cache
def wheel_info(root, *, layout="split"):
    # Linux test-wheel-layout already checks every archive member and RECORD.
    if sys.platform != "linux":
        return validate_wheels(root, layout=layout)
    wheels = sorted(root.glob("*.whl"))
    assert len(wheels) == {"single": 2, "split": 3}[layout], wheels
    (version,) = {path.name.split("-")[1] for path in wheels}
    hashes = {}
    for path in wheels:
        with path.open("rb") as stream:
            hashes[path.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    return version, hashes


def stage_wheel(source, destination):
    if sys.platform == "linux":
        destination.symlink_to(source.resolve())
    else:
        shutil.copyfile(source, destination)


def run(command, *, cwd, env):
    result = subprocess.run(list(map(str, command)), cwd=cwd, env=env, capture_output=True, text=True, timeout=180)
    if result.returncode:
        raise AssertionError(f"{command}: {result.returncode}\n{result.stdout}\n{result.stderr}")
    return result.stdout


def local_launcher(source, destination, port):
    with zipfile.ZipFile(source) as archive:
        infos = {info.filename: info for info in archive.infolist()}
        files = {name: archive.read(name) for name in infos}
    metadata = next(name for name in files if name.endswith(".dist-info/METADATA"))
    record = next(name for name in files if name.endswith(".dist-info/RECORD"))
    files[metadata], count = re.subn(
        rb"http://127\.0\.0\.1:[0-9]+/", f"http://127.0.0.1:{port}/".encode(), files[metadata]
    )
    assert count == 2, "The served launcher must name both platform wheels over loopback"
    rows = []
    for name, data in sorted(files.items()):
        if name != record:
            digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
            rows.append([name, "sha256=" + digest, str(len(data))])
    rows.append([record, "", ""])
    content = io.StringIO()
    csv.writer(content, lineterminator="\n").writerows(rows)
    files[record] = content.getvalue().encode()
    with zipfile.ZipFile(destination, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, data in files.items():
            archive.writestr(infos[name], data)


@contextmanager
def serve_simple_index(wheels: Path, root: Path) -> Iterator[tuple[str, list[str]]]:
    """Serve the self-contained wheels as a PEP 503 index, recording every request."""
    version, hashes = wheel_info(wheels, layout="single")
    files = root / "files"
    files.mkdir(parents=True)
    for name in hashes:
        stage_wheel(wheels / name, files / name)
    requests = []

    class Handler(http.server.SimpleHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            return super().do_GET()

        def list_directory(self, path):
            self.send_error(404)

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), partial(Handler, directory=str(root)))
    base = f"http://127.0.0.1:{server.server_port}/"
    links = [WheelLink(name, f"{base}files/{name}", digest, ">=3.11") for name, digest in hashes.items()]
    try:
        pages = render_channel("branch-test", links)
        for path, html in pages.items():
            page = root / path
            page.parent.mkdir(parents=True, exist_ok=True)
            page.write_bytes(html.encode())
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
        thread.start()
        try:
            yield f"{base}branch-test/simple/", requests
        finally:
            server.shutdown()
            thread.join()
    finally:
        server.server_close()


def check_live_page(url, opened, project, cli):
    def get(relative):
        with urllib.request.urlopen(urllib.parse.urljoin(url, relative), timeout=5) as response:
            return response.read()

    assert urllib.parse.urlsplit(url).path == "/", opened
    catalog = json.loads(get("golf/project.json"))
    assert catalog["default"] == "stand.py:build", catalog
    public = catalog["models"][catalog["default"]]
    manifest = json.loads((project / "build/stand/manifest.json").read_bytes())
    assert public["fingerprint"] == manifest["fingerprint"]
    assert public["geometry"].endswith(".golf-index"), public
    geometry = get(public["geometry"])
    page_files = cli("page", "files", catalog["default"])
    assert page_files["fingerprint"] == manifest["fingerprint"]
    assert hashlib.sha256(geometry).hexdigest() == page_files["index"]
    assert page_files["parts"]
    for part_sha in page_files["parts"]:
        assert hashlib.sha256(get(f"files/{part_sha}")).hexdigest() == part_sha
    report = catalog["reports"]["marker/analyse"]
    assert report["summary"] == {"volume": 30} and not report["stale_inputs"]
    assert get(report["overlays"]["marker"]["geometry"])
    assert "pickle" not in json.dumps(catalog) and "local payload" not in json.dumps(catalog)
    rebuilt = cli("build", "--param", "height=6")
    stale = json.loads(get("golf/project.json"))["reports"]["marker/analyse"]
    assert stale["stale_inputs"] == ["model"] and not stale["overlays"]
    assert stale["summary"] == report["summary"]
    pages = project / "pages"
    nested = pages / "inspection"
    nested.mkdir(parents=True)
    (pages / "index.html").write_text("<head></head><main>stand measurements</main>")
    (nested / "index.html").write_text('<head></head><script src="plot.js"></script>')
    (nested / "plot.js").write_text("let measured = 24;")
    assert b"stand measurements" in get("")
    assert b'src="/dev-reload.js"' in get("inspection/")
    assert b"plot.js" in get("inspection/index.html")
    revision = get("dev-revision")
    (nested / "plot.js").write_text("let measured = 30;")
    assert b"measured = 30" in get("inspection/plot.js?version=2")
    assert get("dev-revision") != revision
    assert b"createHistory" in get("history.js")
    try:
        get("live.html")
    except urllib.error.HTTPError as error:
        assert error.code == 404, error
    else:
        raise AssertionError("the full live page is still served")
    measured = cli("analyse", "probe.py:analyse")
    assert math.isclose(measured["result"]["volume"], 36), measured
    assert (
        measured["inputs"]["model"] == json.loads(get("golf/project.json"))["models"]["stand.py:build"]["fingerprint"]
    )
    activity = json.loads(get("state"))["activities"]
    assert activity[-2]["tool"] == "build" and activity[-2]["result"] == {
        "artifact": catalog["default"],
        "fingerprint": rebuilt["fingerprint"],
    }, activity
    assert activity[-1]["tool"] == "analyse" and activity[-1]["result"] == {
        "inputs": {"model": rebuilt["fingerprint"]},
    }, activity


def live_check(binary, executable, project, environment, cli, *, scaffold=False):
    """golf live from the installed wheel: the page, a CAD command shown on it, Claude Code's hook
    waking the agent with the page's event, the reply, and CAD commands once the page has gone."""
    outside = {key: value for key, value in environment.items() if not key.startswith(("CLAUDE", "CODEX"))}
    # Setup's results for this test only: without them golf reads the user's cache, or none where
    # there is no HOME, as on a build worker.
    outside["GOLF_SETUP_CACHE"] = str(project.parent / "live cache")
    # golf reads Claude Code's version from the binary that runs the session's shell.
    claude = project / ("claude.cmd" if sys.platform == "win32" else "claude.sh")
    claude.write_text(
        "@echo 2.1.325 (Claude Code)\n" if sys.platform == "win32" else "#!/bin/sh\necho '2.1.325 (Claude Code)'\n"
    )
    claude.chmod(0o755)
    session = {
        **outside,
        "CLAUDE_CODE_SESSION_ID": "wheel-test",
        "CLAUDE_CODE_ENTRYPOINT": "cli",
        "CLAUDE_CODE_EXECPATH": str(claude),
    }
    golf = [binary, "--project", project]
    analysis = "visibility" if scaffold else "probe.py:analyse"
    # Claude Code reads exit 2 from the hook as a wake, so a command line golf does not take never
    # exits 2: an older Claude Code that drops the hook's arguments runs bare golf.
    for args in [[], ["live", "hook", "--bogus"]]:
        wrong = subprocess.run(list(map(str, [executable, *args])), cwd=project, env=outside, capture_output=True)
        assert wrong.returncode == 64, (args, wrong)
    too_old = {**session, "CLAUDE_CODE_EXECPATH": str(project / "no-claude")}
    refused = subprocess.run(
        list(map(str, [*golf, "live", "hook", "--install"])), cwd=project, env=too_old, capture_output=True, text=True
    )
    assert refused.returncode == 1 and "version" in refused.stderr, refused
    assert not (project / ".claude/settings.local.json").exists()
    hooks = json.loads(run([*golf, "live", "hook", "--install"], cwd=project, env=session))["hooks"]
    hook, prompt = hooks["Stop"], hooks["UserPromptSubmit"]
    assert hook["command"] == str(executable) and hook["args"] == ["live", "hook", "--project", str(project)], hook
    assert prompt["command"] == str(executable), prompt
    assert prompt["args"] == ["live", "hook", "--prompt", "--project", str(project)], prompt
    settings = json.loads((project / ".claude/settings.local.json").read_text())
    assert settings["hooks"]["Stop"] == [{"hooks": [hook]}] and hook["asyncRewake"] is True, settings
    assert settings["hooks"]["UserPromptSubmit"] == [{"hooks": [prompt]}], settings

    def run_hook(session_id):
        # As Claude Code runs a hook in exec form: the command and its arguments, no shell.
        done = subprocess.run(
            [hook["command"], *hook["args"]],
            input=json.dumps({"session_id": session_id, "hook_event_name": "Stop"}),
            cwd=project,
            env={**outside, "GOLF_LIVE_HOOK_SECONDS": "30"},
            capture_output=True,
            text=True,
            timeout=120,
        )
        return done.returncode, done.stderr

    server = subprocess.Popen(
        list(map(str, [*golf, "--renderer", "cpu", "live", "open"])),
        cwd=project,
        env=session,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    try:
        text = ""
        for line in server.stdout:
            text += line
            if line.startswith("}"):
                break
        opened = json.loads(text)
        assert opened["agent"]["route"] == "claude-hook" and opened["agent"]["session"] == "wheel-test", opened
        if sys.platform == "win32":
            status_path = project / ".golf/live/live-status.json"
            published = json.loads(status_path.read_text())
            # Windows has the file queue too, for commands a sandbox stops from opening sockets.
            assert published["routes"].get("queue") is True, published
            assert "unix" not in published["routes"], published
            # Publish a port held briefly by this test, then closed so it cannot reach the page.
            with socket.create_server(("127.0.0.1", 0)) as listener:
                unavailable_port = listener.getsockname()[1]
            endpoint_path = project / ".golf/live/live-endpoint.json"
            endpoint = json.loads(endpoint_path.read_text())
            try:
                status_path.write_text(json.dumps({**published, "routes": {"tcp": unavailable_port}}))
                endpoint_path.write_text(json.dumps({**endpoint, "port": unavailable_port}))
                local = cli("analyse", analysis)
                if scaffold:
                    assert math.isclose(local["result"]["volume"], 400) and "live_warning" in local, local
                else:
                    assert math.isclose(local["result"]["overlap"], 32), local
                # With the port closed, the file queue still reaches the page.
                status_path.write_text(json.dumps({**published, "routes": {"tcp": unavailable_port, "queue": True}}))
                queued = cli("analyse", analysis)
                assert queued.get("route_used") == "queue" and "live_warning" not in queued, queued
            finally:
                endpoint_path.write_text(json.dumps(endpoint))
                status_path.write_text(json.dumps(published))
        url = opened["url"]
        with urllib.request.urlopen(url, timeout=30) as page:
            # init_project edits the homepage before re-running init. The other fixture uses the default stage.
            expected = b"<main>authored change</main>" if scaffold else b"stage.js"
            assert expected in page.read()

        if scaffold:
            measured = cli("analyse", analysis)
            assert math.isclose(measured["result"]["volume"], 400), measured
            # The open page records the command in its history.
            with urllib.request.urlopen(urllib.parse.urljoin(url, "state"), timeout=5) as response:
                activity = json.loads(response.read())["activities"]
            assert activity[-1]["tool"] == "analyse" and activity[-1]["result"] == {
                "inputs": measured["inputs"],
            }, activity
        else:
            check_live_page(url, opened, project, cli)
        parsed = urllib.parse.urlsplit(url)
        origin = urllib.parse.urlunsplit((parsed.scheme, parsed.netloc, "", "", ""))
        # The viewer readiness event: the page's test event, which wakes the session.
        for action in [{"action": "ready", "hidden": False}]:
            posted = urllib.request.Request(
                urllib.parse.urljoin(url, "event"),
                data=json.dumps(action).encode(),
                headers={"Content-Type": "application/json", "Origin": origin},
            )
            with urllib.request.urlopen(posted, timeout=30) as reply:
                assert json.load(reply) == {}
        assert run_hook("another-session") == (0, "")
        code, woken = run_hook("wheel-test")
        assert code == 2, woken
        events = [json.loads(line) for line in woken.strip().splitlines()[1:]]
        assert [e["kind"] for e in events] == ["viewer_opened"], woken
        for event in events:
            shown = json.loads(run([*golf, "live", "reply", event["id"], "Seen"], cwd=project, env=session))
            assert shown["confirmed"] is True, shown
        outside_reply = subprocess.run(
            list(map(str, [*golf, "live", "reply", events[0]["id"], "Again"])),
            cwd=project,
            env=outside,
            capture_output=True,
            text=True,
        )
        assert outside_reply.returncode == 1, outside_reply
        status = json.loads(run([*golf, "live", "status"], cwd=project, env=session))
        assert status["running"] and status["unanswered"] == [] and status["same_session"], status
        assert status["agent"]["confirmed"] is True, status
        # Stopped as the agent stops it: on Windows the launcher cannot hand its process to golf,
        # so ending the launcher would leave the page server running.
        stopped = json.loads(run([*golf, "live", "stop"], cwd=project, env=session))
        # golf setup has not run for this session; setup is optional, so the reply does not ask for it.
        assert stopped == {"stopped": True}, stopped
        server.wait(timeout=30)
    finally:
        try:
            if server.poll() is None:
                # The Windows launcher owns a child server; stop that child before killing the launcher.
                run([*golf, "live", "stop"], cwd=project, env=session)
                server.wait(timeout=30)
        finally:
            if server.poll() is None:
                server.kill()
                server.wait(timeout=30)
            server.stdout.close()
    assert run_hook("wheel-test") == (0, "")
    stopped = json.loads(run([*golf, "live", "status"], cwd=project, env=session))
    assert stopped["running"] is False, stopped
    # With no page, CAD commands give their files, as before.
    measured = cli("analyse", analysis)
    assert json.loads(Path(measured["report"]).read_bytes()) == measured["result"]
    removed = json.loads(run([*golf, "live", "hook", "--remove"], cwd=project, env=session))
    assert removed["changed"] is True and not (project / ".claude/settings.local.json").exists(), removed


def setup_check(binary, root, environment):
    """Installed setup: plain setup, optional diagnostics, page preparation and recording,
    remote Claude routing, and unsupported hosts."""
    project = root / "setup project"
    project.mkdir()
    outside = {key: value for key, value in environment.items() if not key.startswith(("CLAUDE", "CODEX"))}
    outside["GOLF_SETUP_CACHE"] = str(root / "setup cache")
    claude = root / ("claude.cmd" if sys.platform == "win32" else "claude.sh")
    claude.write_text(
        "@echo 2.1.325 (Claude Code)\n" if sys.platform == "win32" else "#!/bin/sh\necho '2.1.325 (Claude Code)'\n"
    )
    claude.chmod(0o755)

    def session(name):
        return {
            **outside,
            "CLAUDE_CODE_SESSION_ID": name,
            "CLAUDE_CODE_ENTRYPOINT": "cli",
            "CLAUDE_CODE_EXECPATH": str(claude),
        }

    def setup(env, *args):
        done = subprocess.run(
            list(map(str, [binary, "--project", project, "--renderer", "cpu", "setup", *args])),
            cwd=project,
            env=env,
            capture_output=True,
            text=True,
            timeout=300,
        )
        reply = json.loads(done.stdout)
        assert done.returncode == (1 if reply.get("error") or reply.get("stop") else 0), (done, reply)
        return reply

    skills = project / ".claude/skills"
    fresh = setup(session("first"))
    assert fresh["step"] == "artifact" and not fresh["complete"], fresh
    assert "run" not in fresh["checks"] and "live" not in fresh["checks"], fresh
    assert not (project / ".claude/settings.local.json").exists(), fresh
    assert not (project / "golf_out/setup-check").exists(), fresh
    assert not (project / ".golf/pages/prepare.py").exists(), fresh
    assert "publish" not in fresh and "golf page prepare --out" in fresh["next"], fresh
    # Diagnostics remain opt-in; they still exercise the scratch check and hook probe.
    diagnostic = setup(session("first"), "--check")
    assert diagnostic["complete"] and diagnostic["profile"] == "claude-live", diagnostic
    assert diagnostic["checks"]["run"]["result"] == "passed", diagnostic
    assert diagnostic["checks"]["live"]["result"] == "candidate", diagnostic
    assert "settings.local.json" in diagnostic["tell_user"], diagnostic
    fresh = diagnostic
    read = {"claude_code_version": "2.1.325", "claude_code_binary_from": "CLAUDE_CODE_EXECPATH"}
    found = fresh["checks"]["live"]["found"]
    assert found.pop("page_access") in ("local-only", "unavailable", "unknown"), fresh
    assert found.pop("hook_settings") == str(project / ".claude/settings.local.json"), fresh
    assert found == read, fresh
    # The table for the user, built from the checks.
    assert fresh["summary"].startswith("| Feature | This session | Notes |\n| --- | --- | --- |\n"), fresh
    assert "starts the agent's next turn) | yes | Not confirmed yet: its checks passed" in fresh["summary"], fresh
    assert "golf live open" in fresh["next"], fresh
    hooks = json.loads((project / ".claude/settings.local.json").read_text())["hooks"]["Stop"]
    assert hooks[0]["hooks"][0]["args"][:2] == ["live", "hook"], hooks
    assert not skills.exists(), fresh
    # golf live takes the hook setup wrote, with the same project path (no \\?\ on Windows).
    checked = subprocess.run(
        list(map(str, [binary, "--project", project, "live", "check"])),
        cwd=project,
        env=session("first"),
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert checked.stdout, (checked.returncode, checked.stderr)
    checked = json.loads(checked.stdout)
    missing = checked["missing"]
    assert not any("Stop hook" in line for line in missing), missing
    assert read.items() <= checked["found"].items(), checked
    status = json.loads(run([binary, "--project", project, "live", "status"], cwd=project, env=session("first")))
    assert "setup" not in status, status
    assert "claude-code" in json.loads((project / ".golf/setup/record.json").read_text())["harnesses"]
    assert not (project / "golf_project.json").exists()
    if sys.platform == "win32":
        # Keep .cmd failures and process lookup, leave page publishing and routing to Linux.
        check_setup_processes(root, setup, session, outside)
        return
    again = setup(session("first"))
    assert again["complete"], again
    renewed = setup(session("second"))
    assert renewed["step"] == "artifact" and "live" not in renewed["checks"], renewed

    # When the live page fails, Claude publishes the renderer stage instead of a check page.
    moved = setup(session("second"), "--check", "live=failed")
    assert moved["step"] == "artifact" and not moved["complete"], moved
    assert "publish" not in moved and "golf page prepare --out" in moved["next"], moved
    assert not (project / "golf_out/setup-check").exists(), moved
    homepage = project / "pages/index.html"
    homepage.parent.mkdir()
    homepage.write_text("<!doctype html><title>Wheel setup report</title>")
    prepared = json.loads(
        run([binary, "--project", project, "page", "prepare", "--out", "stage"], cwd=project, env=session("second"))
    )
    assert prepared["publish"]["entry"] == "index.html", prepared
    assert Path(prepared["publish"]["file_path"]).samefile(homepage), prepared
    assert (project / "stage/state.json").is_file(), prepared
    assert (project / ".golf/pages/prepare.py").is_file(), prepared
    assert (project / ".golf/pages/.golf-build.json").is_file(), prepared
    snapshot = setup(session("second"), "--page", "https://claude.ai/artifact/wheel", "--audience", "private")
    assert "golf_context/runtime" in snapshot["acknowledgement"]["read"], snapshot
    assert not skills.exists(), snapshot
    assert setup(session("second"))["profile"] == "claude-artifact"
    docs = json.loads(run([binary, "--project", project, "docs", "--json"], cwd=project, env=session("second")))
    assert {skill["section"] for skill in docs["skills"]} == {
        "golf",
        "design-once",
        "golf-cad",
        "golf-review",
        "golf-pages",
    }, docs

    # Setup can be repeated without installing any project skills.
    upgraded = setup(session("second"))
    assert upgraded["complete"] and not skills.exists(), upgraded

    # The Claude app can choose the remote harness without Claude Code session variables.
    remote = setup(outside, "--harness", "claude-remote")
    assert remote["step"] == "artifact" and remote["harness"] == "claude-remote", remote
    assert "publish" not in remote and "golf page prepare --out" in remote["next"], remote
    assert "image" not in remote and "tell_user" not in remote, remote
    remote_page = setup(
        outside,
        "--harness",
        "claude-remote",
        "--page",
        "https://claude.ai/artifact/remote-wheel",
        "--audience",
        "private",
        "--replace-other-session",
        "--confirmed-by-user",
    )
    assert "golf_context/runtime" in remote_page["acknowledgement"]["read"], remote_page
    checked = setup(outside, "--harness", "claude-remote")
    assert checked["complete"] and checked["profile"] == "claude-artifact", checked
    detected = setup({**outside, "CLAUDE_CODE_REMOTE": "true"})
    assert detected["harness"] == "claude-remote" and detected["profile"] == "claude-artifact", detected

    # Other hosts have no supported profile.
    other = setup(outside, "--harness", "other")
    assert not other["complete"] and "profile" not in other and "error" in other, other
    assert not skills.exists() and not (project / ".agents/skills").exists()
    asked = setup(outside)
    assert "--harness" in asked["next"], asked

    # golf setup diagnose: the page with the runtime, the model as it is and as base64 text.
    diagnose = setup(session("second"), "diagnose")
    assert diagnose["step"] == "diagnose" and re.fullmatch(r"[0-9]{6}", diagnose["expected_code"]), diagnose
    files = diagnose["publish"]["files"]
    assert RUNTIME <= set(files) and {"data.js", "model.golf-transfer.b64.txt"} <= set(files), files
    assert files["model.golf-transfer"]["contentType"] == "application/wasm", files
    transfer = Path(files["model.golf-transfer"]["from"]).read_bytes()
    assert base64.b64decode(Path(files["model.golf-transfer.b64.txt"]).read_text()) == transfer

    # golf context says when a newer golf is out on the project's channel, from the kept answer.
    cache = Path(outside["GOLF_SETUP_CACHE"])
    (cache / "newest-full.json").write_text(json.dumps({"checked": int(time.time()), "version": "99.0.0"}))
    context = json.loads(run([binary, "--project", project, "context"], cwd=project, env=outside))
    assert "99.0.0" in context["setup"]["newer"], context
    redone = setup(session("second"), "--redo")
    assert (redone.get("step") == "artifact" or redone.get("profile") == "claude-artifact") and not skills.exists(), (
        redone
    )

    check_setup_processes(root, setup, session, outside)


def check_setup_processes(root, setup, session, outside):
    # A Claude Code that does not start: golf did not read a version, which is not an old version.
    broken = root / ("broken.cmd" if sys.platform == "win32" else "broken.sh")
    broken.write_text(
        "@echo Error: broken installation\n@exit 1\n"
        if sys.platform == "win32"
        else "#!/bin/sh\necho 'Error: broken installation'\nexit 1\n"
    )
    broken.chmod(0o755)
    unstarted = setup({**session("third"), "CLAUDE_CODE_EXECPATH": str(broken)}, "--check")
    assert unstarted["checks"]["live"]["result"] == "unchecked", unstarted
    assert "Error: broken installation" in unstarted["checks"]["live"]["reason"], unstarted

    # As the Claude desktop app's Code tab, which sets no CLAUDE_CODE_EXECPATH, with no process for
    # golf to ask: the live check is not finished, and setup says so with the step that follows.
    desktop = {**outside, "CLAUDE_CODE_SESSION_ID": "desktop", "CLAUDE_CODE_ENTRYPOINT": "claude-desktop"}
    unread = setup(desktop, "--check")
    assert unread["checks"]["live"]["result"] == "unchecked", unread
    assert "neither CLAUDE_CODE_EXECPATH nor CLAUDE_PID is set" in unread["checks"]["live"]["reason"], unread
    assert "I could not check whether the live page works" in unread["tell_user"], unread

    # A process golf can ask: this test's Python, which prints no Claude Code version. golf read its
    # executable, so the reason is what that printed, not a process golf could not read.
    python = setup({**desktop, "CLAUDE_CODE_SESSION_ID": "desktop-python", "CLAUDE_PID": str(os.getpid())}, "--check")
    reason = python["checks"]["live"]["reason"]
    assert python["checks"]["live"]["result"] == "unchecked", python
    assert "Python 3" in reason and "which is not a version" in reason, python

    # Claude Code started in another folder than the project: golf reads the folder from the
    # CLAUDE_PID process, and writes the hook there.
    elsewhere = root / "started here"
    elsewhere.mkdir()
    waiting = subprocess.Popen(
        [sys.executable, "-c", "import sys; print('started', flush=True); sys.stdin.read()"],
        cwd=elsewhere,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    )
    try:
        # The process has started, so the system has its folder.
        assert waiting.stdout.readline().strip() == b"started"
        started = setup({**session("fourth"), "CLAUDE_PID": str(waiting.pid)}, "--check")
    finally:
        waiting.communicate()
    assert started["checks"]["live"]["result"] == "candidate", started
    assert Path(started["checks"]["live"]["found"]["claude_code_started_in"]) == elsewhere.resolve(), started
    settings = elsewhere / ".claude/settings.local.json"
    assert started["checks"]["live"]["found"]["hook_settings"] == str(settings), started
    assert f"Claude Code started in {elsewhere.resolve()}" in " ".join(started["notes"]), started
    assert str(settings) in " ".join(started["notes"]) and str(settings) in started["tell_user"], started
    hooks = json.loads(settings.read_text())["hooks"]["Stop"]
    assert hooks[0]["hooks"][0]["args"][:2] == ["live", "hook"], hooks


def isolated_environment(root):
    environment = {
        key: value for key, value in os.environ.items() if not key.startswith(("PYTHON", "GOLF_", "PIP_", "UV_"))
    }
    # A Buck scratch folder can sit inside the source checkout.
    environment["GIT_CEILING_DIRECTORIES"] = str(root.resolve())
    # `golf render --cpu-fallback` draws with golf_render, whatever browser the host has.
    environment["GOLF_RENDER_BROWSER"] = "none"
    for key, name in {
        "HOME": "home",
        "USERPROFILE": "home",
        "XDG_CACHE_HOME": "cache",
        "LOCALAPPDATA": "cache",
        "UV_TOOL_DIR": "uv tools",
        "UV_TOOL_BIN_DIR": "uv bin",
        "UV_CACHE_DIR": "uv cache",
        "TMPDIR": "tmp",
        "TEMP": "tmp",
        "TMP": "tmp",
    }.items():
        path = root / name
        path.mkdir(parents=True, exist_ok=True)
        environment[key] = str(path)
    environment.update(
        PYTHONNOUSERSITE="1",
        PIP_CONFIG_FILE=os.devnull,
        PIP_NO_CACHE_DIR="1",
        PIP_DISABLE_PIP_VERSION_CHECK="1",
        UV_NO_CONFIG="1",
        UV_PYTHON_DOWNLOADS="never",
    )
    # Release wheels have no runtime files. Seed only verified bytes from this build, so the
    # installed CLI exercises its offline cache without depending on unpublished npm packages.
    fixture = os.environ.get("GOLF_RUNTIME_FIXTURE")
    if fixture:
        for wheel in Path(os.environ["GOLF_WHEEL_PYPI"]).glob("*.whl"):
            with zipfile.ZipFile(wheel) as archive:
                name = "design_once/live/runtime.json"
                if name not in archive.namelist():
                    continue
                manifest = json.loads(archive.read(name))
                cache = Path(environment["XDG_CACHE_HOME"]) / "design-once/runtime" / manifest["version"]
                for name, digest in manifest["sha256"].items():
                    assert hashlib.sha256((Path(fixture) / name).read_bytes()).hexdigest() == digest
                shutil.copytree(fixture, cache, dirs_exist_ok=True)
    return environment


def check_interrupted_init_lock(binary, root, environment, wheel, uv):
    project = root / "locked project"
    project.mkdir()
    config = project / "pyproject.toml"
    config.write_text(
        '[project]\nname="lock-test"\nversion="1"\nrequires-python=">=3.11"\ndependencies=[]\n'
        '[tool.uv.sources]\npytest={path="../local-pytest"}\n'
    )
    env = dict(environment, UV_CACHE_DIR=str(root / "lock cache"), UV_NO_CONFIG="1")
    run([uv, "lock"], cwd=project, env=env)
    previous = (project / "uv.lock").read_bytes()
    failed = subprocess.run([binary, "init"], cwd=project, env=env, capture_output=True)
    assert failed.returncode and (project / ".golf/init-lock-pending").exists(), failed.stderr
    assert previous == (project / "uv.lock").read_bytes()
    assert not (project / ".venv/bin/golf").exists()
    dependency = root / "local-pytest"
    dependency.mkdir()
    (dependency / "pyproject.toml").write_text('[project]\nname="pytest"\nversion="8"\n')
    with serve_simple_index(wheel.parent, root / "lock index") as (index, _):
        env.update(UV_DEFAULT_INDEX=index, UV_OFFLINE="false", UV_INDEX_URL=index)
        run([binary, "init"], cwd=project, env=env)
    assert not (project / ".golf/init-lock-pending").exists()
    locked = tomllib.loads((project / "uv.lock").read_text())
    assert {"design-once", "pytest"} <= {package["name"] for package in locked["package"]}
    built = json.loads(run([binary, "build"], cwd=project, env=env))
    assert Path(built["model"]).is_dir()


def init_project(binary, root, environment, wheel, *, current=False, scaffold_only=False):
    project = root / "fresh stand"
    uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
    env = dict(
        environment,
        GOLF_DEV_WHEEL=str(wheel),
        UV_OFFLINE="true",
        GOLF_DEV_WHEEL_SHA256=wheel_info(wheel.parent, layout="single")[1][wheel.name],
        PATH=os.pathsep.join([str(uv.parent), environment["PATH"]]),
    )
    if sys.platform == "linux" and not current:
        check_interrupted_init_lock(binary, root, env, wheel, uv)
    project.mkdir()
    comment = "# Déjà conçu — 模型\r\n".encode()
    (project / "pyproject.toml").write_bytes(comment + b'[dependency-groups]\r\ndev = ["ruff"]\r\n')
    (project / ".gitignore").write_bytes(comment)
    reply = json.loads(run([binary, "init", project], cwd=root, env=env))
    for name in ("pyproject.toml", ".gitignore"):
        content = (project / name).read_bytes()
        assert content.startswith(comment), name
        assert b"\n" not in content.replace(b"\r\n", b""), name
    config = tomllib.loads((project / "pyproject.toml").read_bytes().decode())
    assert config["dependency-groups"]["dev"] == ["pytest", "ruff"]
    golf = config["tool"]["golf"]
    assert golf["schema"] == 2 and golf["default"] == "fresh_stand"
    assert golf["models"] == {"fresh_stand": {"entry": "fresh_stand.model:build"}}
    assert golf["analyses"]["visibility"]["inputs"] == {"model": "fresh_stand"}
    python = Path(reply["python"])
    assert python.parent.parent.samefile(project / ".venv")
    assert (project / ".git").is_dir() and (project / ".gitignore").is_file()
    homepage = project / "pages/index.html"
    assert "data-golf-project" in homepage.read_text()
    built = json.loads(run([binary, "build"], cwd=project / "src", env=env))
    assert Path(built["model"]).samefile(project / "build/fresh_stand")
    lock_probe = """
import subprocess, sys
from pathlib import Path
from golf_live_worker.artifact import _locked
folder = Path(sys.argv[1])
reader = "from pathlib import Path; import sys; from golf_live_worker.artifact import _locked; lock=_locked(Path(sys.argv[1]), shared=True, blocking=False); lock.__enter__(); lock.__exit__(None,None,None)"
writer = reader.replace("shared=True", "shared=False")
with _locked(folder, shared=True):
    subprocess.run([sys.executable, "-I", "-c", reader, str(folder)], check=True, timeout=10)
    conflict = subprocess.run([sys.executable, "-I", "-c", writer, str(folder)], capture_output=True, timeout=10)
    assert conflict.returncode and b"BlockingIOError" in conflict.stderr, conflict.stderr
"""
    run([python, "-I", "-c", lock_probe, built["model"]], cwd=project, env=env)
    context = json.loads(run([binary, "context"], cwd=project / "src", env=env))
    assert Path(context["runtime"]["python"]).parent.parent.samefile(project / ".venv")
    assert context["invoker"]["python"] != context["runtime"]["python"]
    assert context["invoker"]["protocol"] == context["runtime"]["protocol"]
    assert context["invoker"]["id"] == context["runtime"]["id"] == context["build"]["id"]
    catalog = context["catalog"]
    assert catalog["models"][catalog["default"]]["fingerprint"] == built["fingerprint"]
    measured = json.loads(run([binary, "analyse", "visibility"], cwd=project / "src", env=env))
    assert set(measured["result"]) == {"volume"} and math.isclose(measured["result"]["volume"], 400), measured
    assert not list(project.glob("build/**/*.step"))
    run(
        [python, "-I", "-c", "from fresh_stand.model import build; assert build().material == 'aluminium'"],
        cwd=root,
        env=env,
    )
    homepage.write_text("<main>authored change</main>")
    # Observe which interpreter actually executes the scaffold after launcher dispatch.
    site = Path(
        run([python, "-I", "-c", "import sysconfig;print(sysconfig.get_path('purelib'))"], cwd=root, env=env).strip()
    )
    marker = root / "scaffold interpreter"
    hook = site / "golf_init_probe.pth"
    hook.write_text(
        "import atexit, sys; atexit.register(lambda: "
        f"__import__('pathlib').Path({str(marker)!r}).write_text(sys.prefix) "
        "if getattr(getattr(sys.modules['__main__'], '__spec__', None), 'name', '') "
        "== 'golf_live_worker.scaffold' else None)\n"
    )
    run([binary, "init", project], cwd=root, env=env)
    assert homepage.read_text() == "<main>authored change</main>"
    assert Path(marker.read_text()).samefile(project / ".venv")
    hook.unlink()
    if scaffold_only:
        return project, python
    version = config["project"]["dependencies"][-1].split("==")[1]
    prefix = str(python.parent.parent)
    # Split the expensive scenarios after both interpreters have exercised init and reinit.
    if current:
        check_step_project(binary, root, env, python)
        check_frozen_inputs(binary, root / "frozen project", env, version, prefix)
        return
    check_named_builds(binary, root / "named project", env, version, prefix)
    check_legacy_builds(binary, root / "legacy model project", env, version, prefix)

    nested = project / "pages" / "measurements"
    nested.mkdir()
    (nested / "index.html").write_text('<script src="./plot.js"></script>')
    script = nested / "plot.js"
    script.write_text("const measured = 400;")
    site = project / "dist"
    site.mkdir()
    run([binary, "site", "init", project, "--snapshot"], cwd=project, env=env)
    assert (site / "index.html").read_bytes() == homepage.read_bytes()
    assert (site / "measurements/plot.js").read_bytes() == script.read_bytes()
    assert (site / "stage.js").is_file()
    assert json.loads((site / "golf-host.json").read_bytes())["golf_host"] == "site"
    hosted = json.loads((site / "golf/project.json").read_bytes())
    assert hosted == json.loads(run([binary, "context"], cwd=project, env=env))["catalog"]
    transfer = hosted["models"][hosted["default"]]["geometry"].lstrip("/")
    assert Path(transfer).name == f"{built['fingerprint']}.golf-index"
    page_files = json.loads(run([binary, "page", "files", hosted["default"]], cwd=project, env=env))
    assert page_files["fingerprint"] == built["fingerprint"]
    assert (site / transfer).read_bytes() == (project / ".golf/page-files" / page_files["index"]).read_bytes()
    assert page_files["parts"]
    for part_sha in page_files["parts"]:
        assert (site / "files" / part_sha).read_bytes() == (project / ".golf/page-files" / part_sha).read_bytes()
    exported = json.loads(
        run([binary, "export", "transfer", "--out", "build/exports/expected.golf-transfer"], cwd=project, env=env)
    )
    assert exported["fingerprint"] == built["fingerprint"]
    assert not list(site.rglob("*.pickle"))
    (site / "index.html").write_text("separately edited site home")
    refused = subprocess.run([binary, "site", "init", project], cwd=project, env=env, capture_output=True)
    assert refused.returncode and (site / "index.html").read_text() == "separately edited site home"
    env["GOLF_PAGE_SESSION_ID"] = "wheel-artifact"

    def page(*args):
        return json.loads(run([binary, "page", *args], cwd=project, env=env))

    if os.name != "nt":
        outside = root / "unrelated folder"
        outside.mkdir()
        (project / "redirect").symlink_to(outside, target_is_directory=True)
        refused = subprocess.run(
            [binary, "page", "prepare", "--out", "redirect/new"], cwd=project, env=env, text=True, capture_output=True
        )
        assert refused.returncode and not (outside / "new").exists()
    prepared = page("prepare")
    manifest = prepared["publish"]
    assert Path(manifest["file_path"]).samefile(homepage)
    assert Path(manifest["files"]["measurements/index.html"]).samefile(nested / "index.html")
    assert Path(manifest["files"]["measurements/plot.js"]).samefile(script)
    stage_source = Path(manifest["files"]["stage.js"]).resolve()
    assert stage_source.samefile(project / ".golf/publish/runtime/stage.js"), stage_source
    assert stage_source.stat().st_nlink == 1, stage_source
    assert {p.name for p in (project / ".golf/publish").iterdir()} == {
        "state.json",
        "publish.json",
        "runtime",
        "stills",
    }
    # Still images are for the agent's chat: the reply gives their paths, and the page does not get them.
    assert not any(name.startswith("stills/") for name in manifest["files"]), manifest["files"]
    stills = json.loads(Path(prepared["stills"]["manifest"]).read_text())
    assert stills["schema"] == 1
    assert stills["models"][catalog["default"]]["fingerprint"] == built["fingerprint"]
    [image] = prepared["stills"]["images"]
    assert image["model"] == catalog["default"], image
    png = Path(image["path"]).read_bytes()
    assert png.startswith(b"\x89PNG\r\n\x1a\n")
    assert png[12:16] == b"IHDR" and all(int.from_bytes(png[i : i + 4], "big") > 0 for i in (16, 20))
    assert png.endswith(b"IEND\xaeB`\x82")
    assert prepared["stills"]["count"] == 1, prepared["stills"]
    assert prepared["stills"]["omitted"] == [], prepared["stills"]
    assert not any("pickle" in path for path in manifest["files"].values())
    assert "page" not in prepared
    chosen = nested / "view #1.html"
    chosen.write_text('<script src="./plot.js"></script>')
    selected = page("prepare", "--entry", "measurements/view #1.html")["publish"]
    launcher = Path(selected["file_path"]).read_text()
    assert 'href="./measurements/view%20%231.html"' in launcher, launcher
    assert Path(selected["files"]["measurements/view #1.html"]).samefile(chosen)
    assert Path(selected["files"]["measurements/plot.js"]).samefile(script)
    for invalid in ("../stand.py", "measurements/plot.js", "missing.html"):
        refused = subprocess.run(
            [binary, "page", "prepare", "--entry", invalid], cwd=project, env=env, text=True, capture_output=True
        )
        assert refused.returncode and "Expected an HTML file in pages/" in refused.stderr, refused
    script.write_text("const measured = 401;")
    assert Path(page("prepare")["publish"]["files"]["measurements/plot.js"]).read_text() == "const measured = 401;"
    assert homepage.read_text() == "<main>authored change</main>"

    def deliver(step, prefix):
        if step["next"] == "write":
            return step, []
        assert step["next"] == "upload", step
        assets = []
        uploaded_bytes = []
        pending_id = None
        for entry in step["upload"]:
            then = entry["then"]
            pending_id = then.removeprefix("golf page deliver --pending ").removesuffix(" --uploaded -")
            for item in entry["input"]["files"]:
                assert item["name"] == "golf.b64.txt"
                path = Path(item["path"])
                assert path.is_absolute(), path
                raw_text = path.read_bytes()
                uploaded_bytes.append(base64.b64decode(raw_text))
                sha = hashlib.sha256(raw_text).hexdigest()
                oid = f"{prefix}{len(assets):04d}"
                assets.append({"opaque_id": oid, "sha256": sha, "size_bytes": len(raw_text)})
        reply = subprocess.run(
            [binary, "page", "deliver", "--pending", pending_id, "--uploaded", "-"],
            input=json.dumps({"assets": assets}),
            cwd=project,
            env=env,
            text=True,
            capture_output=True,
            check=True,
        )
        delivered = json.loads(reply.stdout)
        assert delivered["unmapped"] == 0, delivered
        return delivered["page"], uploaded_bytes

    def read_records(write_step):
        assert write_step["next"] == "write", write_step
        records = []
        for call in write_step["write"]:
            for item in call["input"]["files"]:
                path = Path(item["file_path"])
                assert path.is_absolute(), path
                records.extend(json.loads(path.read_text())["records"])
        return records

    recorded = page(
        "record", "--url", "https://claude.ai/artifacts/wheel", "--slug", "wheel-slug", "--audience", "private"
    )
    write_step, uploaded = deliver(recorded["page"], "init")
    assert len(uploaded) == 1
    records = read_records(write_step)
    checkpoint = next(r["data"] for r in records if r["type"] == "state_changed")
    assert checkpoint["catalog"]["models"][catalog["default"]]["fingerprint"] == built["fingerprint"]
    pack = next(r["data"] for r in records if r["type"] == "blob_registered" and r["data"]["kind"] == "pack")
    assert pack["asset"] == "init0000"
    assert hashlib.sha256(uploaded[0]).hexdigest() == pack["sha256"]
    geom = next(
        r["data"] for r in records if r["type"] == "blob_registered" and r["data"]["kind"] == "project_geometry"
    )
    assert any(member[0] == geom["sha256"] for member in pack["members"]), (geom, pack)
    expected = page("status")["acknowledgement"]
    assert expected["catalog_id"] == checkpoint["catalog_id"]
    assert expected["models"] == {
        entry: value["fingerprint"] for entry, value in checkpoint["catalog"]["models"].items()
    }
    assert page("send") == {"page": None}
    model_source = project / "src/fresh_stand/model.py"
    model_source.write_text(model_source.read_text().replace("def build(height=4)", "def build(height=9)"))
    changed_model = json.loads(run([binary, "build"], cwd=project, env=env))
    assert changed_model["page"]["next"] == "upload"
    assert page("status")["catalog_changed"]
    revised_write, _ = deliver(changed_model["page"], "rev")
    assert not page("status")["catalog_changed"]
    newer = next(r["data"] for r in read_records(revised_write) if r["type"] == "state_changed")
    assert newer["catalog_id"] != checkpoint["catalog_id"]
    assert newer["catalog"]["models"][catalog["default"]]["fingerprint"] == changed_model["fingerprint"]
    (project / "large.py").write_text('def analyse(model):\n    return {"content": "x" * 240000}\n')
    analysed = json.loads(run([binary, "analyse", "large.py:analyse"], cwd=project, env=env))
    assert analysed["page"]["next"] == "upload"
    large_write, large_uploads = deliver(analysed["page"], "cat")
    # Only the oversized catalog file uploads; the unchanged model is already mapped.
    assert len(large_uploads) == 1
    records = read_records(large_write)
    checkpoint = next(r["data"] for r in records if r["type"] == "state_changed")
    assert checkpoint["catalog_file"] == checkpoint["catalog_id"] and "catalog" not in checkpoint
    asset = next(r["data"] for r in records if r["type"] == "blob_registered" and r["data"]["kind"] == "file")
    assert asset["asset"] == "cat0000"
    assert hashlib.sha256(large_uploads[0]).hexdigest() == checkpoint["catalog_id"]
    assert json.loads(large_uploads[0])["reports"]["large/analyse"]["summary"] == {"content": "x" * 240000}
    legacy = root / "previous project"
    legacy.mkdir()
    old = {
        "next": 7,
        "settings": {"timeout-script": 37},
        "artifact_page_session": "previous-session",
        "artifact_page": {"url": "https://claude.ai/artifacts/old", "audience": "private"},
        "chatgpt_site": {"project_id": "old-site", "name": "existing"},
    }
    descriptor = legacy / "golf_project.json"
    descriptor.write_text(json.dumps(old))
    history = legacy / "golf_out/v0006/source.py"
    history.parent.mkdir(parents=True)
    history.write_text("# historical source")
    for _ in range(2):
        run([binary, "init", legacy], cwd=root, env=env)
    assert tomllib.loads((legacy / "pyproject.toml").read_text())["tool"]["golf"]["settings"] == old["settings"]
    assert json.loads(run([binary, "site"], cwd=legacy, env=env))["chatgpt_site"] == old["chatgpt_site"]
    assert json.loads(run([binary, "page", "status"], cwd=legacy, env=env))["artifact_page"] == old["artifact_page"]
    run([binary, "site", "--record", "old-site", "--name", "renamed"], cwd=legacy, env=env)
    assert json.loads((legacy / "golf-site.json").read_text())["name"] == "renamed"
    assert descriptor.read_text() == json.dumps(old) and history.read_text() == "# historical source"
    assert {path.name for path in history.parent.parent.iterdir()} == {"v0006"}


def check_step_project(binary, root, env, python):
    first = root / "left" / "visibility.STP"
    other = root / "right" / "visibility.STP"
    for file in (first, other):
        file.parent.mkdir()
    run(
        [
            python,
            "-I",
            "-c",
            """
import sys
from pathlib import Path
import golf_py as g

block = g.Part.cuboid(10, 10, 10)
block.set_name("drilled")
pilot = g.Part.cylinder(1, 4, at=g.Location.translation(0, 0, 3))
entry = g.Part.cylinder(2, 2, at=g.Location.translation(0, 0, 4))
block.cut_all([pilot, entry])
g.export_step_file(block, sys.argv[1])

part = g.Part.cuboid(1, 2, 3)
part.set_name("bracket")
frame, sub = g.Assembly("frame"), g.Assembly("sub")
sub.place(part)
sub.place(part, "other", g.Location.translation(5, 0, 0))
frame.place(sub)
data = g.export_step(frame)
# Reach the scaffold's gzip threshold without increasing the geometry size.
padding = b"/*" + b" " * (32 * 1024 * 1024) + b"*/\\n"
Path(sys.argv[2]).write_bytes(data.replace(b"END-ISO-10303-21;", padding + b"END-ISO-10303-21;"))
""",
            first,
            other,
        ],
        cwd=root,
        env=env,
    )
    project = root / "comparison"
    args = [binary, "init", "--directory", project, first, other]
    initialized = json.loads(run(args, cwd=root, env=env))

    def cli(*args):
        return json.loads(run([binary, *args], cwd=project, env=env))

    config = project / "pyproject.toml"
    targets = tomllib.loads(config.read_text())["tool"]["golf"]["models"]
    default, alternate = targets
    assert initialized["default"] == default
    assert len({target["entry"] for target in targets.values()}) == 2
    assert all(target["params"] == {"occlusion": False, "whitelist": []} for target in targets.values())
    assets = sorted((project / "assets").iterdir(), key=lambda path: path.suffix == ".gz")
    assert [path.suffix for path in assets] == [".STP", ".gz"]

    cold = cli("analyse", "visibility")
    assert cold["result"] == {"parts": 1} and cold["targets"][default]["status"] == "built", cold
    warm = cli("analyse", "visibility")
    assert warm["result"] == cold["result"] and warm["inputs"] == cold["inputs"], warm
    assert all(target["status"] == "hit" for target in warm["targets"].values()), warm

    builds = {}
    for name, original, asset, count in zip(targets, (first, other), assets, (1, 2), strict=True):
        built = cli("build", name)
        builds[name] = built
        model = project / "build" / name
        assert Path(built["model"]).samefile(model)
        manifest = json.loads((model / "manifest.json").read_bytes())
        (record,) = manifest["provenance"]["cad_imports"]
        asset_path = asset.relative_to(project).as_posix()
        assert record["file"] == asset_path and record["parts"] == count and record["complete"], record
        with original.open("rb") as stream:
            assert record["sha256"] == hashlib.file_digest(stream, "sha256").hexdigest(), record
        observed = manifest["build_record"]["observed"]["assets"]
        assert observed == {asset_path: hashlib.sha256(asset.read_bytes()).hexdigest()}, observed
        report = cli("analyse", "comparison.visibility:analyse", "--model", built["model"])
        assert report["result"] == {"parts": 1}, report

    # The installed environment is offline. Run the generated test function with the same
    # saved value the pytest fixture loads, without making the check depend on fetching pytest.
    run(
        [
            initialized["python"],
            "-I",
            "-c",
            """
import runpy
import sys
import golf_py as g
from golf_live_worker.project import Project

project = Project(".")
model = project.load_model(project.models[project.default]).load()
runpy.run_path("tests/test_visibility.py")["test_parts"](model)
for name in (project.default, sys.argv[1]):
    model = project.load_model(project.models[name]).load()
    (part,) = model.assembly.iter_unique_parts()
    try:
        model.report.for_part(part)
    except g.NotFoundError:
        pass
    else:
        raise AssertionError("default STEP build must not run feature recognition")
""",
            alternate,
        ],
        cwd=project,
        env=env,
    )

    inspected = cli("inspect", "drilled", "--summary")
    assert inspected["model_fingerprint"] == builds[default]["fingerprint"], inspected
    assert inspected["entities"]["solids"] == 1, inspected
    native = cli("features", "drilled")
    (hole,) = native["holes"]
    radii = [step["max_radius_mm"] for step in hole["steps"] if "max_radius_mm" in step]
    assert math.isclose(max(radii), 2), native

    config.write_text(
        config.read_text().replace(
            "params = { occlusion = false, whitelist = [] }",
            'params = { occlusion = true, whitelist = ["drilled"] }',
            1,
        )
    )
    rebuilt = cli("build", default)
    assert rebuilt["targets"][default]["status"] == "built", rebuilt
    assert rebuilt["fingerprint"] != builds[default]["fingerprint"], rebuilt
    untouched = cli("build", alternate)
    assert untouched["targets"][alternate]["status"] == "hit", untouched
    assert untouched["fingerprint"] == builds[alternate]["fingerprint"], untouched

    edited = project / "src/comparison/visibility.py"
    edited.write_text("# user-edited analysis")
    run(args, cwd=root, env=env)
    assert edited.read_text() == "# user-edited analysis"
    assert tomllib.loads(config.read_text())["tool"]["golf"]["models"][default]["params"] == {
        "occlusion": True,
        "whitelist": ["drilled"],
    }
    check_imported_component(cli, project, default)

    # Adding a named whitelist enables recognition for the gzip target too.
    config.write_text(config.read_text().replace("whitelist = []", 'whitelist = ["bracket"]', 1))
    filtered = cli("build", alternate)
    assert filtered["targets"][alternate]["status"] == "built", filtered
    run(
        [
            initialized["python"],
            "-I",
            "-c",
            """
import sys
import golf_py as g
from golf_live_worker.project import Project

project = Project(".")
model = project.load_model(project.models[sys.argv[1]]).load()
(part,) = model.assembly.iter_unique_parts()
assert model.report.for_part(part).is_current(part)
""",
            alternate,
        ],
        cwd=project,
        env=env,
    )


def check_imported_component(cli, project, original):
    src = project / "src/comparison"
    (src / "component.py").write_text(
        """from dataclasses import dataclass
from math import isclose

import golf_py as g


@dataclass
class Component:
    part: g.Part
    features: g.Features
    pilot: g.HoleStep
    counterbore: g.HoleStep


def select_bore(features):
    (bore,) = features.holes()
    (pilot,) = [step for step in bore.steps() if step.kind() == "Cylinder" and isclose(step.max_radius(), 1)]
    (counterbore,) = [step for step in bore.steps() if step.kind() == "Counterbore"]
    return pilot, counterbore


def extract(model):
    (part,) = model.assembly.iter_unique_parts()
    features = model.report.for_part(part)
    assert features.occlusion_enabled()
    assert features.is_current(part)
    pilot, counterbore = select_bore(features)
    assert isclose(counterbore.max_radius(), 2)
    return Component(part, features, pilot, counterbore)


def enlarge(component):
    assert component.features.is_current(component.part)
    assert component.pilot.is_current(component.part) and component.counterbore.is_current(component.part)
    cutter = g.Part.cylinder(2.5, 3, at=g.Location.translation(0, 0, 4))
    component.part.cut(cutter)
    return component


def reassemble(model, component):
    # This fixture has exactly one placement. Match by the saved placement path
    # when replacing one occurrence in an assembly with more than one component.
    (placement,) = model.assembly.placements
    placement.target = component.part
    report = g.FeatureReport()
    report.add(component.features)
    return type(model)(model.assembly, report, model.evidence)


def verify(model):
    import warnings

    (part,) = model.assembly.iter_unique_parts()
    with warnings.catch_warnings(record=True) as messages:
        warnings.simplefilter("always", g.StaleFeatureWarning)
        original = model.report.for_part(part)
    assert len(messages) == 1 and messages[0].category is g.StaleFeatureWarning
    assert not original.is_current(part)
    pilot, counterbore = select_bore(original)
    assert any(piece.area(part) > 0 for face in pilot.faces() for piece in face.resolve(part))
    return {"historical_radius": counterbore.max_radius()}
""",
        encoding="utf-8",
    )
    config = project / "pyproject.toml"
    with config.open("a", encoding="utf-8") as stream:
        stream.write(
            f"""
[tool.golf.models.extracted]
entry = "comparison.component:extract"
inputs = {{ model = "{original}" }}

[tool.golf.models.enlarged]
entry = "comparison.component:enlarge"
inputs = {{ component = "extracted" }}

[tool.golf.models.reassembled]
entry = "comparison.component:reassemble"
inputs = {{ model = "{original}", component = "enlarged" }}

[tool.golf.analyses.saved_bore]
entry = "comparison.component:verify"
inputs = {{ model = "reassembled" }}
"""
        )
    analysed = cli("analyse", "saved_bore")
    assert math.isclose(analysed["result"]["historical_radius"], 2), analysed
    native = cli("features", "drilled", "--model", "reassembled")
    (hole,) = native["holes"]
    radii = [step["max_radius_mm"] for step in hole["steps"] if "max_radius_mm" in step]
    assert math.isclose(max(radii), 2.5), native
    warm = cli("analyse", "saved_bore")
    assert warm["inputs"] == analysed["inputs"] and warm["result"] == analysed["result"], warm
    assert all(target["status"] == "hit" for target in warm["targets"].values()), warm


def check_legacy_builds(binary, project, environment, version, prefix):
    project.mkdir()
    (project / ".golf").mkdir()
    (project / ".golf/environment.json").write_text(json.dumps({"schema": 1, "venv": prefix}))
    config = project / "pyproject.toml"
    config.write_text(
        f'[project]\nname = "legacy-builds"\nversion = "0.1.0"\ndependencies = ["design-once=={version}"]\n'
        '[tool.golf]\nschema = 1\ndefault = "stand.py:build"\n[tool.golf.models]\n"stand.py:build" = "saved/model"\n'
    )
    (project / "stand.py").write_text(
        "from pathlib import Path\nfrom golf_py import Part\nfrom sizes import WIDTH\n"
        'def build():\n    with Path("calls").open("a") as log: log.write("build\\n")\n'
        "    return Part.cuboid(WIDTH, 1, 1)\n"
    )
    helper = project / "sizes.py"
    helper.write_text("WIDTH = 2\n")

    def build():
        result = json.loads(run([binary, "--project", project, "build"], cwd=project.parent, env=environment))
        assert Path(result["model"]).samefile(project / "saved/model")
        return result["fingerprint"]

    config_before = config.read_bytes()
    first = build()
    helper.write_text("WIDTH = 3\n")
    edited = build()
    assert first != edited
    # A schema-1 project runs its script on every build, and each run makes its parts in a build
    # of its own, so the same shapes saved again have a new fingerprint.
    assert edited != build()
    assert (project / "calls").read_text() == "build\nbuild\nbuild\n"
    assert config.read_bytes() == config_before


def check_warm_handoff(binary, project, env, site, previous_fingerprint):
    # The probe has emitted its sample when it reads the next native request.
    marker = project / "probe-ready"
    release = project / "probe-release"
    hook = site / "golf_warm_handoff.pth"
    module = site / "golf_warm_handoff.py"
    hook.write_text(
        "import sys; __import__('golf_warm_handoff') if 'golf_live_worker.targets' in sys.orig_argv else None\n"
    )
    module.write_text(
        f"""
import os
from pathlib import Path
import sys
import time
from types import SimpleNamespace

readline = sys.stdin.readline

def blocked():
    marker = Path({str(marker)!r})
    ready = marker.with_suffix(".temp")
    ready.write_text(str(os.getpid()))
    ready.replace(marker)
    while not Path({str(release)!r}).exists():
        time.sleep(0.01)
    return readline()

sys.stdin = SimpleNamespace(readline=blocked)
"""
    )

    @contextmanager
    def gated():
        marker.unlink(missing_ok=True)
        release.unlink(missing_ok=True)
        args = [str(binary), "--project", str(project), "build", "machine"]
        with subprocess.Popen(
            args, cwd=project.parent, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
        ) as process:
            try:
                deadline = time.monotonic() + 15
                while not marker.exists():
                    assert process.poll() is None, process.communicate()
                    assert time.monotonic() < deadline, "Warm probe did not reach its recheck barrier"
                    time.sleep(0.01)
                yield process, int(marker.read_text())
            finally:
                release.touch()
                if process.poll() is None:
                    process.kill()
                    process.wait()

    try:
        with gated() as (process, _):
            (project / "frame.dim").write_text("11")
            release.touch()
            out, err = process.communicate(timeout=30)
            assert process.returncode == 0, err
            rebuilt = json.loads(out)
            assert rebuilt["targets"]["frame"]["status"] == "built"
            assert rebuilt["fingerprint"] != previous_fingerprint

        with gated() as (process, probe_pid):
            process.kill()
            process.wait(timeout=15)
            stat = Path(f"/proc/{probe_pid}/stat")
            deadline = time.monotonic() + 10
            while True:
                try:
                    state = stat.read_text().rsplit(")", 1)[1].split()[0]
                except FileNotFoundError:
                    break
                if state == "Z":
                    break
                assert time.monotonic() < deadline, "Warm probe outlived its terminated CLI"
                time.sleep(0.01)
    finally:
        hook.unlink()
        module.unlink()


def check_named_builds(binary, project, environment, version, prefix):
    """Each invocation starts in the external installer environment, outside the project."""
    project.mkdir()
    (project / ".golf").mkdir()
    (project / ".golf/environment.json").write_text(json.dumps({"schema": 1, "venv": prefix}))
    (project / "pyproject.toml").write_text(
        f'[project]\nname = "named-builds"\nversion = "0.1.0"\ndependencies = ["design-once=={version}"]\n'
        """
[tool.golf]
schema = 2
default = "machine"

[tool.golf.models.frame]
entry = "machine.py:frame"
optional_files = ["*.dim"]

[tool.golf.models.bracket]
entry = "machine.py:bracket"
params = { width = 3 }

[tool.golf.models.machine]
entry = "machine.py:machine"
inputs = { frame = "frame", bracket = "bracket" }

[tool.golf.analyses.clearance]
entry = "checks.py:analyse"
inputs = { model = "machine" }
output = "build/reports/checks/analyse"
"""
    )
    (project / "machine.py").write_text(
        """
from pathlib import Path
from golf_py import Assembly, Location, Part

def record(name):
    with Path("calls.log").open("a") as log:
        log.write(name + "\\n")

def frame():
    record("frame")
    size = Path("frame.dim")
    return Part.cuboid(int(size.read_text()) if size.is_file() else 10, 10, 1)

def bracket(width):
    from heights import HEIGHT
    record("bracket")
    return Part.cuboid(width, 1, HEIGHT)

def machine(frame, bracket):
    record("machine")
    result = Assembly("machine")
    result.place(frame, "frame")
    result.place(bracket, "bracket", Location.translation(0, 0, 1))
    return result
"""
    )
    helper = project / "heights.py"
    helper.write_text("HEIGHT = 2\n")
    checks = project / "checks.py"
    checks.write_text(
        """
from machine import record
from golf_live_worker.report import Overlay, Report

def analyse(model):
    record("clearance")
    part = min(model.iter_unique_parts(), key=lambda item: item.volume())
    return Report({"volume": round(part.volume())}, {"bracket": Overlay(part)})
"""
    )
    (project / "trial.py").write_text(
        'from machine import record\n\ndef build(model):\n    record("trial")\n    return model\n'
    )

    def cli(*args):
        return json.loads(run([binary, "--project", project, *args], cwd=project.parent, env=environment))

    def refused(*args, message="--out"):
        result = subprocess.run(
            list(map(str, [binary, "--project", project, *args])),
            cwd=project.parent,
            env=environment,
            capture_output=True,
            text=True,
            timeout=30,
        )
        assert result.returncode and message in result.stderr, result

    def calls(*expected):
        log = project / "calls.log"
        assert sorted(log.read_text().splitlines()) == sorted(expected), log.read_text()
        log.write_text("")

    cold = cli("build")
    calls("frame", "bracket", "machine")
    if sys.platform == "linux":
        site_path = run(
            [Path(prefix) / "bin/python", "-I", "-c", "import sysconfig; print(sysconfig.get_path('purelib'))"],
            cwd=project.parent,
            env=environment,
        ).strip()
        hook = Path(site_path) / "golf_warm_probe.pth"
        marker = project / "planner-started"
        hook.write_text(
            "import sys; "
            f"__import__('pathlib').Path({str(marker)!r}).touch() "
            "if 'golf_live_worker.project' in sys.orig_argv else None\n"
        )
        try:
            warm = cli("build", "machine")
            assert not marker.exists()
        finally:
            hook.unlink()
    else:
        warm = cli("build", "machine")
    assert warm["fingerprint"] == cold["fingerprint"]
    assert all(result["status"] == "hit" for result in warm["targets"].values())
    assert warm["planner"] == "native"
    calls()

    before = cli("analyse", "clearance")
    assert before["result"] == {"volume": 6}
    calls("clearance")
    warm_report = cli("analyse", "clearance")
    assert warm_report["result"] == before["result"] and warm_report["planner"] == "native"
    calls()

    if sys.platform == "linux":
        check_warm_handoff(binary, project, environment, Path(site_path), cold["fingerprint"])
        calls("frame", "machine")

    helper.write_text("HEIGHT = 4\n")
    saved = cli("analyse", "checks.py:analyse", "--out", "build/saved-clearance")
    assert saved["result"] == {"volume": 6}
    calls("clearance")
    after = cli("analyse", "clearance")
    assert after["result"] == {"volume": 12}
    calls("bracket", "machine", "clearance")
    checks.write_text(checks.read_text().replace('"volume":', '"bracket_volume":'))
    assert cli("analyse", "clearance")["result"] == {"bracket_volume": 12}
    calls("clearance")

    # The entry names the clearance target, which is current: Golf reuses it and runs nothing.
    assert cli("analyse", "checks.py:analyse")["result"] == {"bracket_volume": 12}
    calls()
    report = Path(after["report"]).parent
    published = {p.relative_to(report): p.read_bytes() for p in report.rglob("*") if p.is_file()}
    if os.name != "nt":
        (project / "alias").symlink_to(report.parent, target_is_directory=True)
        refused("analyse", "checks.py:analyse", "--out", "alias/analyse")
    assert published == {p.relative_to(report): p.read_bytes() for p in report.rglob("*") if p.is_file()}
    calls()

    bracket = cli("build", "bracket")
    accepted = cli("snapshot", "bracket", "--as", "accepted")
    assert accepted["fingerprint"] == bracket["fingerprint"]
    state = Path(bracket["model"]) / "manifest.json"
    original = state.read_bytes()
    refused("build", "bracket", "--param", "width=5")
    refused("build", "bracket", "--param", "width=5", "--out", bracket["model"])
    variant = cli("build", "bracket", "--param", "width=5", "--out", "build/bracket-5mm")
    assert variant["fingerprint"] != bracket["fingerprint"]
    variant_state = json.loads((Path(variant["model"]) / "manifest.json").read_bytes())
    assert variant_state["provenance"]["params"] == {"width": 5}
    calls("bracket")
    for _ in range(2):
        cli("build", "trial.py:build", "--model", bracket["model"], "--out", "build/trial")
    calls("trial", "trial")
    assert state.read_bytes() == original

    expected_recovery_calls = ("clearance",)
    if os.name != "nt":
        payloads = state.parent / "payloads"
        external = project / "saved-payloads"
        payloads.rename(external)
        payloads.symlink_to(external, target_is_directory=True)
        refused("build", "bracket", message="linked payload directory")
        payloads.unlink()
        payloads.mkdir()
        (original_payload,) = external.iterdir()
        link = payloads / original_payload.name
        link.symlink_to(original_payload)
        # A linked payload is not reused: the bracket is built again, in a build of its own.
        assert cli("build", "bracket")["fingerprint"] != bracket["fingerprint"]
        assert [path.is_symlink() for path in payloads.iterdir()] == [False]
        calls("bracket")
        # The repaired bracket has a new fingerprint. Its assembly must rebuild on the next analysis.
        expected_recovery_calls = ("machine", "clearance")

    helper.write_text("raise RuntimeError('broken bracket')\n")
    refused("analyse", "clearance", message="broken bracket")
    failed = json.loads((report / "manifest.json").read_bytes())
    assert failed["attempt"]["status"] == "failed" and failed["published"]["id"]
    assert json.loads((report / "report.json").read_bytes()) == {"bracket_volume": 12}
    helper.write_text("HEIGHT = 4\n")
    assert cli("analyse", "clearance")["result"] == {"bracket_volume": 12}
    calls(*expected_recovery_calls)

    config = project / "pyproject.toml"
    valid = config.read_bytes()
    for altered, error in (
        (
            valid.replace(b'inputs = { model = "machine" }', b'inputs = { model = "removed" }'),
            "clearance -> removed",
        ),
        (
            valid.replace(b"params = { width = 3 }", b'params = { width = 3 }\nfiles = "bracket.step"'),
            "clearance -> machine -> bracket: files must contain file paths or patterns",
        ),
    ):
        before_failure = cli("context")["catalog"]["reports"]["clearance"]
        assert "bracket" in before_failure["overlays"], before_failure
        config.write_bytes(altered)
        refused("analyse", "clearance", message=error)
        after_failure = cli("context")["catalog"]["reports"]["clearance"]
        assert after_failure["status"] == "failed" and error in after_failure["error"], after_failure
        assert after_failure["summary"] == before_failure["summary"] == {"bracket_volume": 12}
        assert not after_failure["overlays"]
        calls()
        config.write_bytes(valid)
        assert cli("analyse", "clearance")["result"] == {"bracket_volume": 12}
        calls("clearance")

    cache = cli("cache", "status")["targets"]
    assert cache["frame"]["reclaimable"] > 0 and cache["bracket"]["reclaimable"] == 0
    cli("cache", "prune")
    assert cli("snapshot", "list")["snapshots"] == ["accepted"]
    assert cli("build", "machine")["targets"]["machine"]["status"] == "hit"
    calls()


def check_frozen_inputs(binary, project, env, version, prefix):
    project.mkdir()
    (project / ".golf").mkdir()
    (project / ".golf/environment.json").write_text(json.dumps({"schema": 1, "venv": prefix}))
    config = project / "pyproject.toml"
    config.write_text(
        f'[project]\nname = "frozen-inputs"\nversion = "0.1.0"\ndependencies = ["design-once=={version}"]\n'
        """
[tool.golf]
schema = 2
default = "machine"

[tool.golf.models.reading]
entry = "diamond.py:reading"
files = ["width"]
cache = false

[tool.golf.models.left]
entry = "diamond.py:left"
inputs = { source = "reading", alias = "reading" }

[tool.golf.models.right]
entry = "diamond.py:right"
inputs = { source = "reading" }

[tool.golf.models.frame]
entry = "diamond.py:frame"

[tool.golf.models.machine]
entry = "diamond.py:machine"
inputs = { left = "left", right = "right", frame = "frame" }

[tool.golf.models.gauge]
entry = "gauge:build"

[tool.golf.analyses.review]
entry = "diamond.py:review"
inputs = { model = "machine" }

[tool.golf.analyses.frozen]
entry = "diamond.py:frozen"
inputs = { source = "snapshot:reading" }

[tool.golf.analyses.mixed]
entry = "diamond.py:mixed"
inputs = { frozen = "snapshot:reading", live = "reading" }

[tool.golf.analyses.calibrate]
entry = "diamond.py:calibrate"
inputs = { gauge = "snapshot:gauge" }
"""
    )
    width = project / "width"
    width.write_text("2")
    (project / "diamond.py").write_text(
        """
from pathlib import Path
from golf_py import Part

def record(name):
    with Path("calls").open("a") as log:
        log.write(name + "\\n")

def reading():
    record("reading")
    plate = Part.cuboid(int(Path("width").read_text()), 1, 1)
    return {"plate": plate, "alias": plate, "notes": []}

def left(source, alias):
    record("left")
    assert source is alias and source["plate"] is source["alias"]
    assert source["notes"] == []
    source["notes"].append("left")
    return source["plate"]

def right(source):
    record("right")
    assert source["plate"] is source["alias"]
    assert source["notes"] == []
    return source["plate"]

def frame():
    record("frame")
    return Part.cuboid(10, 1, 1)

def machine(left, right, frame):
    record("machine")
    return {"left": left, "right": right, "frame": frame}

def review(model):
    record("review")
    return round(sum(part.volume() for part in model.values()))

def frozen(source):
    record("frozen")
    return round(source["plate"].volume())

def mixed(frozen, live):
    record("mixed")
    return [round(model["plate"].volume()) for model in (frozen, live)]

def calibrate(gauge):
    record("calibrate")
    return gauge.measure()
"""
    )
    gauge = project / "gauge.py"
    gauge_source = """
from dataclasses import dataclass
from golf_py import Part

@dataclass
class Gauge:
    plate: Part

    def measure(self):
        return round(self.plate.volume()) + 2

def build():
    return Gauge(Part.cuboid(3, 1, 1))
"""
    gauge.write_text(gauge_source)
    command = [binary, "--project", project]

    def cli(*args):
        return json.loads(run([*command, *args], cwd=project.parent, env=env))

    def calls(*expected):
        log = project / "calls"
        assert sorted(log.read_text().splitlines()) == sorted(expected)
        log.write_text("")

    assert cli("analyse", "review")["result"] == 14
    calls("reading", "left", "right", "frame", "machine", "review")
    assert cli("analyse", "review")["result"] == 14
    calls()

    config.write_text(config.read_text().replace("cache = false", 'cache = "volatile"'))
    for _ in range(2):
        review = cli("analyse", "review")
        assert review["result"] == 14
        assert "reading" in review["targets"]["review"]["reason"]
        calls("reading", "left", "right", "machine", "review")

    cli("build", "reading")
    calls("reading")
    frozen = cli("snapshot", "reading", "--as", "reading")
    calls()
    assert cli("analyse", "frozen")["result"] == 2
    calls("frozen")
    for _ in range(2):
        assert cli("analyse", "frozen")["inputs"]["source"] == frozen["fingerprint"]
        calls()
        assert cli("analyse", "mixed")["result"] == [2, 2]
        calls("reading", "mixed")

    width.write_text("3")
    assert cli("analyse", "mixed")["result"] == [2, 3]
    calls("reading", "mixed")
    replacement = cli("snapshot", "reading", "--as", "reading", "--replace")
    calls()
    assert replacement["fingerprint"] != frozen["fingerprint"]
    assert cli("analyse", "frozen")["result"] == 3
    calls("frozen")

    cli("build", "gauge")
    saved = cli("snapshot", "gauge", "--as", "gauge")
    first = cli("analyse", "calibrate")
    assert first["result"] == 5 and first["inputs"]["gauge"] == saved["fingerprint"]
    calls("calibrate")
    gauge.write_text(gauge_source.replace("+ 2", "+ 3"))
    amended = cli("analyse", "calibrate")
    assert amended["result"] == 6 and amended["inputs"] == first["inputs"]
    calls("calibrate")
    gauge.write_text(gauge_source.replace("Gauge", "RenamedGauge"))
    broken = subprocess.run(
        list(map(str, [*command, "analyse", "calibrate"])),
        cwd=project.parent,
        env=env,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert broken.returncode and "Gauge" in broken.stderr and "gauge" in broken.stderr, broken
    inspected = cli("inspect", "plate", "--model", "snapshot:gauge", "--summary")
    assert inspected["model_fingerprint"] == saved["fingerprint"]
    assert inspected["entities"]["solids"] == 1
    calls()


def check_installed_package(installed_python, binary, project, environment, version, found):
    package = Path(found["package"]).resolve()
    assert package.is_relative_to(installed_python.parent.parent.resolve()), found
    assert package.name == "design_once" and found["distributions"] == {"design-once": version}, found
    assert all(
        Path(found[key]).resolve().is_relative_to(package) for key in ["module", "extension", "worker", "executable"]
    ), found
    assert Path(found["executable"]).is_file(), found
    live = package / "live"
    if (live / "runtime.json").is_file():
        manifest = json.loads((live / "runtime.json").read_text())
        assert not (RUNTIME - {"golf-feed.js"}) & {p.name for p in live.iterdir()}
        live = Path(environment["XDG_CACHE_HOME"]) / "design-once/runtime" / manifest["version"]
    assert RUNTIME <= {p.name for p in live.iterdir()}
    assert (live / "history.js").is_file()
    module = [installed_python, "-m", "design_once"]
    semver = re.sub(r"rc([0-9]+)$", r"-rc.\1", version)
    build = (package / "build-id").read_text().strip()
    for command in [[binary], module]:
        printed = run([*command, "--version"], cwd=project, env=environment)
        assert semver in printed and f"build {build}" in printed, (printed, build)
        assert "run" in run([*command, "--help"], cwd=project, env=environment)
    return live


def exercise_install(installed_python, binary, root, environment, provenance, output, *, full_workflow):
    version = provenance["version"]
    project = root / "project with spaces"
    project.mkdir()
    found = installed_modules(installed_python, project, environment)
    if full_workflow:
        exercise_project_assembly(binary, installed_python, root, environment, version, found["prefix"], run)
    live = check_installed_package(installed_python, binary, project, environment, version, found)

    def cli(*args):
        # These fixtures explicitly test portable HTTP-served bundles on every channel.
        if args[0] == "bundle":
            args = (*args, "--runtime", "bundled")
        value = json.loads(
            run([binary, "--project", project, "--renderer", "cpu", *args], cwd=project, env=environment)
        )
        assert not value.get("error"), value
        return value

    (project / "pyproject.toml").write_text(
        f'[project]\nname="stand"\nversion="0.1.0"\ndependencies=["design-once=={version}"]\n'
        '[tool.golf]\nschema = 1\ndefault = "stand.py:build"\n[tool.golf.models]\n"stand.py:build" = "build/stand"\n'
    )
    (project / ".golf").mkdir(exist_ok=True)
    (project / ".golf/environment.json").write_text(json.dumps({"schema": 1, "venv": found["prefix"]}))
    (project / "stand.py").write_text(
        "from dataclasses import dataclass\n"
        "from pathlib import Path\n"
        "import golf_py as g\n"
        "@dataclass\nclass Stand:\n    base: g.Part\n    material: str\n"
        "def build(height=4):\n"
        "    marker = Path('builder-calls')\n"
        "    with marker.open('a') as stream: stream.write('1')\n"
        "    return Stand(g.Part.cuboid(2, 3, height), '6061')\n"
    )
    (project / "visibility.py").write_text(
        "def analyse(model):\n    return {'volume': round(model.base.volume()), 'material': model.material}\n"
    )
    initial = cli("build")
    measured = cli("analyse", "visibility.py:analyse")
    assert measured["result"] == {"volume": 24, "material": "6061"}
    assert json.loads(Path(measured["report"]).read_bytes()) == measured["result"]
    assert (project / "builder-calls").read_text() == "1"
    # Every installer/interpreter pair must load the extension and run a real worker.
    if not full_workflow:
        return
    changed = cli("build", "--param", "height=5")
    assert initial["fingerprint"] != changed["fingerprint"]
    assert cli("analyse", "visibility.py:analyse")["result"]["volume"] == 30
    assert (project / "builder-calls").read_text() == "11"
    (project / "marker.py").write_text(
        "from golf_live_worker.report import Overlay, Report\n"
        "def analyse(model):\n"
        "    return Report({'volume': 30}, {'marker': Overlay(model.base)}, private='local payload')\n"
    )
    cli("analyse", "marker.py:analyse")

    (project / "probe.py").write_text(
        "import sys\nfrom golf_py import Location, Part\n"
        "def analyse(model):\n"
        f"    assert sys.prefix == {found['prefix']!r}\n"
        "    a = Part.cuboid(4, 4, 4)\n"
        "    b = a.placed_at([Location.translation(2, 0, 0)])[0]\n"
        "    return {'overlap': a.overlap(b).volume(), 'volume': model.base.volume()}\n"
    )
    probe = cli("analyse", "probe.py:analyse")
    assert math.isclose(probe["result"]["overlap"], 32), probe
    assert math.isclose(probe["result"]["volume"], 30), probe
    for command in ("run", "test", "recover"):
        refused = subprocess.run([binary, command], cwd=project, env=environment, capture_output=True, text=True)
        assert refused.returncode != 0 and "unrecognized subcommand" in refused.stderr, refused
    assert not list((project / "build").rglob("*.step"))
    exported = cli("export", "transfer")
    manifest = json.loads((project / "build/stand/manifest.json").read_bytes())
    assert exported["fingerprint"] == manifest["fingerprint"]
    assert Path(exported["file"]).read_bytes().startswith(b"GOLFTRNS")
    counterbore_source = project / "drill.py"
    counterbore_source.write_text(
        "import json\nfrom pathlib import Path\nimport golf_py as g\n"
        "def build():\n"
        "    block = g.Part.cuboid(10, 10, 10)\n"
        "    cutters = [g.Part.cylinder(r, h, at=g.Location.translation(0, 0, z)) "
        "for r, h, z in [(1, 4, 3), (2, 2, 4)]]\n"
        "    part = g.Part.difference(block, cutters)\n"
        "    part.set_name('drilled')\n"
        "    Path(__file__).with_suffix('.json').write_text(json.dumps([f.stable_id() for f in part.faces()]))\n"
        "    return part\n"
    )
    saved_drill = project / "saved-drill"
    cli("build", "drill.py:build", "--out", str(saved_drill))
    counterbore_source.unlink()
    expected_ids = json.loads(counterbore_source.with_suffix(".json").read_text())
    selected = cli("inspect", "drilled", "--model", str(saved_drill), "--id", expected_ids[-1])
    assert [face["id"] for face in selected["entities"]["faces"]] == [expected_ids[-1]]
    record = selected["entities"]["faces"][0]["debug_record"]
    debug = cli("inspect", "drilled", "--model", str(saved_drill), "--debug-record-key", record)
    assert debug["entities"]["faces"][0]["id"] == expected_ids[-1]
    assert debug["entities"]["faces"][0]["selection"]["id"] == expected_ids[-1]
    listing = cli("inspect", "drilled", "--model", str(saved_drill))
    assert {face["id"] for face in listing["entities"]["faces"]} == set(expected_ids)
    (project / "assembly.py").write_text(
        "import golf_py as g\n"
        "def build():\n"
        "    p = g.Part.cuboid(2, 3, 5)\n"
        "    p.set_name('plate')\n"
        "    frame, bracket = g.Assembly('frame'), g.Assembly('bracket')\n"
        "    bracket.place(p)\n"
        "    frame.place(bracket, location=g.Location.translation(12, 0, 0))\n"
        "    return frame\n"
    )
    built_assembly = cli("build", "assembly.py:build", "--out", "build/assembly")
    (project / "assembly.py").unlink()
    for command in ("inspect", "validate", "features", "contacts"):
        arguments = ["--part", "plate"] if command == "contacts" else ["plate"]
        measured = cli(command, *arguments, "--model", "build/assembly")
        assert measured["model_fingerprint"] == built_assembly["fingerprint"]

    rendered = cli(
        "render", "--cpu-fallback", "--model", "build/assembly", "--part", "plate", "--view", "iso", "--size", "320x240"
    )
    assert rendered["model_fingerprint"] == built_assembly["fingerprint"]
    image = Path(next(iter(rendered["paths"].values())))
    assert image.parent == project / "build/renders/assembly"
    assert image.read_bytes()[:8] == bytes.fromhex("89504e470d0a1a0a")
    assembly = cli("export", "step", "--model", "build/assembly")
    selected = cli(
        "export", "step", "--model", "build/assembly", "--part", "plate", "--out", "build/exports/plate.step"
    )
    run(
        [
            installed_python,
            "-I",
            "-c",
            """
import sys
import golf_py
def names(group):
    return [group.name, *(name for child in group.placements if isinstance(child.target, golf_py.Assembly) for name in names(child.target))]
for path in sys.argv[1:]:
    model = golf_py.import_step_file(path)
    (placed,) = model.assembly.iter_placed_parts()
    part = placed.part.fork()
    part.move_by(placed.location)
    assert abs(part.volume() - 30) < 1e-6 and abs(part.centre()[0] - 12) < 1e-6
frame = golf_py.import_step_file(sys.argv[1]).assembly
assert {'frame', 'bracket'} <= set(names(frame))
pair = golf_py.Assembly("pair")
pair.place(frame)
pair.place(frame, location=golf_py.Location.translation(9, 0, 0))
source_faces = set([key.text() for key in next(frame.iter_unique_parts()).faces().debug_record_keys()])
for preserve_ids in (False, True):
    restored = golf_py.import_transfer(golf_py.export_transfer(pair, preserve_ids=preserve_ids))
    left, right = restored.assembly.iter_placed_parts()
    assert left.part is right.part and left.path != right.path
    centres = [use.location.point(use.part.centre())[0] for use in (left, right)]
    assert all(abs(x - expected) < 1e-6 for x, expected in zip(centres, (12, 21)))
    face_ids = set([key.text() for key in left.part.faces().debug_record_keys()])
    mappings = [
        {file_id: handle.debug_record_key().text() for file_id, handle in restored.entity_rows(use.path)}
        for use in (left, right)
    ]
    assert mappings[0] == mappings[1] and face_ids <= set(mappings[0].values())
    if preserve_ids:
        assert face_ids == source_faces
""",
            assembly["file"],
            selected["file"],
        ],
        cwd=project,
        env=environment,
    )
    for fmt in ("glb", "stl"):
        output_file = cli("export", fmt, "--part", "base")["file"]
        assert Path(output_file).stat().st_size > 0
    live_check(binary, Path(found["executable"]).resolve(), project, environment, cli)
    setup_check(binary, root, environment)
    docs = cli("docs", "api", "--json")
    assert "a.overlap(b)" in docs["text"]
    pages = output or root / "pages"
    pages.mkdir(exist_ok=True, parents=True)
    prepare_examples(cli, project, pages, str(installed_python), environment)
    skill = project / ".golf/pages"
    components = skill / "components"
    expected_components = {
        "viewer.js",
        "revisions.js",
        "assembly-comparison.js",
        "findings.js",
        "system-playback.js",
        "selection.js",
        "example.html",
        "example.js",
        "components.css",
    }
    assert expected_components <= {p.name for p in components.iterdir()}
    shutil.copytree(components, pages / "review/components", dirs_exist_ok=True)
    # Retain the spin build while rebuilding the default model.
    spin_model = project / "build/spin"
    spin_manifest = json.loads((spin_model / "manifest.json").read_bytes())
    source_path = Path(cli("export", "transfer", "--model", str(spin_model))["file"])
    source = source_path.read_bytes()
    cli("build")
    bundle = pages / "installed-models"
    bundle_reply = cli("bundle", "--out", str(bundle), "--model", str(spin_model))
    inventory = tuple(
        line.strip()
        for line in (skill / "runtime-files.txt").read_text().splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    )
    assert inventory == RUNTIME_ORDER
    assert (skill / "bundle.py").is_file()
    files = {p.relative_to(bundle).as_posix() for p in bundle.rglob("*") if p.is_file()}
    assert files == set(bundle_reply["files"]), (files, bundle_reply)
    assert files == {
        "bundle.json",
        *inventory,
        f"models/{hashlib.sha256(source).hexdigest()}.golf-transfer.b64.txt",
    }
    assert RUNTIME <= files
    assert all((bundle / name).read_bytes() == (live / name).read_bytes() for name in inventory)
    descriptor = json.loads((bundle / "bundle.json").read_text())
    selected = descriptor["model"]
    assert selected["fingerprint"] == spin_manifest["fingerprint"]
    assert selected["sha256"] == hashlib.sha256(source).hexdigest()
    assert base64.b64decode((bundle / selected["path"]).read_text(), validate=True) == source
    assert bundle_reply["bundle"] == "bundle.json"
    prepared = pages / "installed-spin"
    run(
        [
            installed_python,
            skill / "prepare.py",
            "spin",
            project / "spin-analysis.json",
            "--model",
            spin_model,
            bundle,
            project / "spin.json",
            prepared,
        ],
        cwd=project,
        env=environment,
    )
    prepared_data = json.loads((prepared / "spin.json").read_text())
    assert prepared_data["model"] == selected["path"]
    assert prepared_data["model"].startswith("models/")
    assert (prepared / prepared_data["model"]).read_bytes() == (bundle / selected["path"]).read_bytes()
    assert json.loads((prepared / "bundle.json").read_text())["model"] == selected
    assert all((prepared / name).read_bytes() == (bundle / name).read_bytes() for name in inventory)
    prepared_publish = json.loads((prepared / "publish.json").read_text())
    assert prepared_publish["entry"] == "artifact.html" and "artifact.html" not in prepared_publish["files"]
    assert prepared_publish["seed"] == "seed.json" and (prepared / "seed.json").is_file()
    assert "sample" in prepared_publish["capabilities"]
    assert "sample" not in json.loads((pages / "review/publish.json").read_text())["capabilities"]
    assert {prepared_data["model"], "bundle.json", *inventory} <= set(prepared_publish["files"])
    assert source_path.read_bytes() == source
    assert not list(skill.glob("*/SKILL.md"))
    for workflow in ["review", "spin"]:
        for name in RUNTIME:
            assert (pages / workflow / name).read_bytes() == (live / name).read_bytes(), (workflow, name)
    write_page_provenance(pages, skill, live, installed_python, project, environment, found, provenance)


def installed_modules(installed_python, project, environment):
    return json.loads(
        run(
            [
                installed_python,
                "-I",
                "-c",
                """
import importlib.metadata, json, pathlib, re, sys
import design_once
package = pathlib.Path(design_once.__file__).resolve().parent
executable = package / "bin" / ("golf.exe" if sys.platform == "win32" else "golf")
assert (package / "python/golf_py.pyi").is_file()
import golf_py, golf_live_worker
print(json.dumps({"package": str(package), "module": design_once.__file__, "executable": str(executable),
                  "extension": golf_py.__file__, "worker": golf_live_worker.__file__, "prefix": sys.prefix,
                  "distributions": {re.sub(r"[-_.]+", "-", d.metadata["Name"]).lower(): d.version
                                    for d in importlib.metadata.distributions()}}))
""",
            ],
            cwd=project,
            env=environment,
        )
    )


def write_page_provenance(pages, skill, live, installed_python, project, environment, found, provenance):
    scripts = {}
    for destination, source in {
        "page.js": "shared/page.js",
        "layout.css": "shared/layout.css",
        "style.css": "style.css",
        "review.js": "review/review.js",
        "spin.js": "spin/spin.js",
    }.items():
        data = (skill / source).read_bytes()
        workflow = "spin" if destination == "spin.js" else "review"
        assert (pages / workflow / destination).read_bytes() == data, destination
        scripts[destination] = hashlib.sha256(data).hexdigest()
    provenance = {
        **provenance,
        "python": run([installed_python, "--version"], cwd=project, env=environment).strip(),
        "installed": found,
        "scripts": scripts,
        "assets": {name: hashlib.sha256((live / name).read_bytes()).hexdigest() for name in RUNTIME},
    }
    (pages / "wheel-provenance.json").write_text(json.dumps(provenance, indent=2))
    print(json.dumps(provenance), flush=True)


def build_browser_pages(pages):
    pages.mkdir(parents=True, exist_ok=True)
    scratch = os.environ.get("GOLF_WHEEL_TEST_SCRATCH") or None
    if scratch:
        Path(scratch).mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as folder:
        root = Path(folder).resolve()
        env = isolated_environment(root)
        python, golf, provenance = index_install(
            Path(os.environ["GOLF_WHEEL_PYPI"]).resolve(),
            Path(sys.executable),
            Path(os.environ["GOLF_WHEEL_PYTHON311"]).resolve() / "bin/python3.11",
            root,
            env,
            "pip",
        )
        project = root / "project"
        project.mkdir()
        found = installed_modules(python, project, env)
        (project / ".golf").mkdir()
        (project / ".golf/environment.json").write_text(json.dumps({"schema": 1, "venv": found["prefix"]}))
        env.update(PIP_NO_INDEX="1", UV_OFFLINE="true")

        def cli(*args):
            return json.loads(run([golf, "--project", project, *args], cwd=project, env=env))

        prepare_examples(cli, project, pages, str(python), env)
        skill = project / ".golf/pages"
        shutil.copytree(skill / "components", pages / "review/components", dirs_exist_ok=True)
        write_page_provenance(pages, skill, Path(found["package"]) / "live", python, project, env, found, provenance)


def backup_resolution(python, root, wheels, served, installer):
    """The separate direct-URL backup still resolves only the matching platform dependency."""
    version, _ = wheel_info(wheels)
    environment = isolated_environment(root)
    launcher = next(path for path in wheels.glob("*.whl") if path.name.endswith("-any.whl"))
    platform_wheel = next(
        path
        for path in wheels.glob("*.whl")
        if path.name.endswith("-win_amd64.whl" if sys.platform == "win32" else "-manylinux_2_34_x86_64.whl")
    )
    requests = []

    class Handler(http.server.SimpleHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            return super().do_GET()

        def log_message(self, *args):
            pass

    server_root = root / "wheel server"
    server_root.mkdir()
    for path in wheels.glob("*.whl"):
        if path != launcher:
            other = served / path.name
            assert other.read_bytes() == path.read_bytes(), path
            stage_wheel(other, server_root / path.name)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), partial(Handler, directory=str(server_root)))
    local_launcher(served / launcher.name, server_root / launcher.name, server.server_port)
    thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
    thread.start()
    try:
        venv = root / "resolver environment"
        run([python, "-m", "venv", "--without-pip", venv], cwd=root, env=environment)
        resolved_python = venv / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
        run(
            [
                installer,
                "-m",
                "pip",
                "--python",
                resolved_python,
                "install",
                "--no-index",
                f"http://127.0.0.1:{server.server_port}/{launcher.name}",
            ],
            cwd=root,
            env=environment,
        )
        run(
            [resolved_python, "-I", "-c", "import golf_py; assert golf_py.Part.cuboid(1, 2, 3).volume() > 5.99"],
            cwd=root,
            env=environment,
        )
        assert "/" + platform_wheel.name in requests, requests
        wrong = next(path.name for path in wheels.glob("*.whl") if path not in {launcher, platform_wheel})
        assert "/" + wrong not in requests, requests
        semver = re.sub(r"rc([0-9]+)$", r"-rc.\1", version)
        assert semver in run([resolved_python, "-m", "design_once", "--version"], cwd=root, env=environment)
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


def index_install(pypi, python, installer, root, environment, tool):
    """Install an exact version from a simple index, never a wheel path or find-links listing."""
    version, hashes = wheel_info(pypi, layout="single")
    platform = "win_amd64" if sys.platform == "win32" else "manylinux_2_34_x86_64"
    expected = f"/files/design_once-{version}-cp311-abi3-{platform}.whl"
    with serve_simple_index(pypi, root / "simple index") as (index, requests):
        if tool == "pip":
            venv = root / "index environment"
            run([python, "-m", "venv", "--without-pip", venv], cwd=root, env=environment)
            target = venv / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
            binary = target.parent / ("golf.exe" if sys.platform == "win32" else "golf")
            run(
                [
                    installer,
                    "-m",
                    "pip",
                    "--python",
                    target,
                    "install",
                    "--index-url",
                    index,
                    f"design-once=={version}",
                ],
                cwd=root,
                env=environment,
            )
        else:
            uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
            run(
                [uv, "tool", "install", "--force", "--index-url", index, "--python", python, f"design-once=={version}"],
                cwd=root,
                env=environment,
            )
            target = Path(environment["UV_TOOL_DIR"]) / "design-once/bin/python"
            binary = Path(environment["UV_TOOL_BIN_DIR"]) / "golf"
        assert "/branch-test/simple/design-once/" in requests, requests
        assert {path for path in requests if path.startswith("/files/")} == {expected}, requests
    assert run([target, "--version"], cwd=root, env=environment) == run(
        [python, "--version"], cwd=root, env=environment
    )
    return (
        target,
        binary,
        {"version": version, "wheels": hashes, "installer": tool, "index": index, "requests": requests},
    )


class SimpleIndexFixtureTest(unittest.TestCase):
    def test_served_pages_match_production_renderer(self):
        version = "0.2.0.dev20261203000000"
        names = [
            f"design_once-{version}-cp311-abi3-{platform}.whl" for platform in ("win_amd64", "manylinux_2_34_x86_64")
        ]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wheels = root / "wheels"
            wheels.mkdir()
            hashes = {}
            for name in names:
                content = name.encode()
                (wheels / name).write_bytes(content)
                hashes[name] = hashlib.sha256(content).hexdigest()
            with patch.object(sys.modules[__name__], "wheel_info", return_value=(version, hashes)):
                with serve_simple_index(wheels, root / "index") as (index, requests):
                    base = index.removesuffix("branch-test/simple/")
                    links = [WheelLink(name, f"{base}files/{name}", hashes[name], ">=3.11") for name in names]
                    pages = render_channel("branch-test", links)
                    for path, html in pages.items():
                        with urllib.request.urlopen(base + path) as response:
                            self.assertEqual(response.read(), html.encode())
                    self.assertEqual(
                        requests, ["/branch-test/simple/index.html", "/branch-test/simple/design-once/index.html"]
                    )


class InstalledWheelFixture(unittest.TestCase):
    def setUp(self):
        here = Path(__file__).resolve().parent
        if sys.platform == "win32":
            self.enterContext(
                patch.dict(
                    os.environ,
                    {
                        "PATH": os.pathsep.join([str(here / "git/cmd"), os.environ["PATH"]]),
                        "GOLF_PLUGIN_INSTALLER": str(here / "wheel_cache.py"),
                        "GOLF_WHEEL_UV": str(here / "uv/uv.exe"),
                    },
                )
            )
        self.wheels = Path(os.environ.get("GOLF_WHEEL_ROOT", here / "wheels")).resolve()
        self.served = Path(os.environ.get("GOLF_WHEEL_SERVE", here / "serve")).resolve()
        self.pypi = Path(os.environ.get("GOLF_WHEEL_PYPI", here / "pypi")).resolve()
        minimum = Path(os.environ.get("GOLF_WHEEL_PYTHON311", here / "python311"))
        self.minimum = (minimum / ("python.exe" if sys.platform == "win32" else "bin/python3.11")).resolve()
        self.pythons = [self.minimum, Path(sys.executable)]
        scratch = os.environ.get("GOLF_WHEEL_TEST_SCRATCH") or None
        if scratch:
            Path(scratch).mkdir(parents=True, exist_ok=True)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="golf-wheel-", dir=scratch)))

    def exercise_python(self, python, output=None, *, current=False):
        for tool in ["pip", "uv"] if sys.platform == "linux" else ["pip"]:
            root = self.root / "installed package" / tool
            environment = isolated_environment(root)
            installed, binary, provenance = index_install(self.pypi, python, self.minimum, root, environment, tool)
            exercise_install(
                installed,
                binary,
                root,
                environment,
                provenance,
                output if tool == "pip" else None,
                full_workflow=current and tool == "pip",
            )


@unittest.skipUnless(sys.platform == "win32", "requires Windows")
class WindowsWheelTest(InstalledWheelFixture):
    def install_and_build(self, python, version):
        root = self.root / "installed package"
        env = isolated_environment(root)
        self.assertEqual(run([python, "--version"], cwd=root, env=env).strip(), version)
        installed, binary, provenance = index_install(self.pypi, python, self.minimum, root, env, "pip")
        found = installed_modules(installed, root, env)
        check_installed_package(installed, binary, root, env, provenance["version"], found)
        wheel = next(self.pypi.glob("*win_amd64.whl"))
        project, project_python = init_project(binary, root, env, wheel, scaffold_only=True)
        return binary, project_python, project, env

    def test_minimum_python(self):
        binary, _, _, env = self.install_and_build(self.minimum, "Python 3.11.13")
        setup_check(binary, self.root, env)

    def test_current_python(self):
        binary, project_python, project, env = self.install_and_build(Path(sys.executable), "Python 3.13.6")
        # The launcher dispatches to the project's environment. Its executable must own the hooks.
        executable = Path(installed_modules(project_python, project, env)["executable"]).resolve()

        def cli(*args):
            return json.loads(run([binary, "--project", project, "--renderer", "cpu", *args], cwd=project, env=env))

        live_check(binary, executable, project, env, cli, scaffold=True)


class ProjectWheelTest(InstalledWheelFixture):
    def exercise_project(self, python, *, current=False):
        root = self.root / "installed package"
        environment = isolated_environment(root)
        _, binary, _ = index_install(self.pypi, python, self.minimum, root, environment, "pip")
        wheel = next(self.pypi.glob("*win_amd64.whl" if sys.platform == "win32" else "*manylinux*.whl"))
        init_project(binary, root, environment, wheel, current=current)

    def test_minimum_python(self):
        self.exercise_project(self.minimum)

    def test_current_python(self):
        self.exercise_project(Path(sys.executable), current=True)


class CurrentPythonWheelTest(InstalledWheelFixture):
    def test_install(self):
        if sys.platform == "win32":
            environment = isolated_environment(self.root / "interpreter check")
            self.assertEqual(
                run([sys.executable, "--version"], cwd=self.root, env=environment).strip(), "Python 3.13.6"
            )
        output = os.environ.get("GOLF_WHEEL_PAGES")
        self.exercise_python(Path(sys.executable), Path(output).resolve() if output else None, current=True)


class InstalledWheelTest(InstalledWheelFixture):
    def test_install_on_minimum_python(self):
        environment = isolated_environment(self.root / "interpreter check")
        self.assertEqual(run([self.minimum, "--version"], cwd=self.root, env=environment).strip(), "Python 3.11.13")
        self.exercise_python(self.minimum)

    def test_branch_plugin_fallback_caches_and_installs_exact_pair_offline(self):
        installer = Path(os.environ["GOLF_PLUGIN_INSTALLER"])
        cache = runpy.run_path(str(installer))
        version, hashes = wheel_info(self.wheels)
        channel = "https://designonce.github.io/golf-live/branch-test/simple"
        tag = "branch-test"
        names = cache["split_names"](version)
        assets = {}
        for name in names:
            assets[name] = {
                "name": name,
                "digest": "sha256:" + hashes[name],
                "browser_download_url": f"https://github.com/designonce/golf-live/releases/download/{tag}/{name}",
            }
        calls = []

        def fetch(request, **kwargs):
            url = request.full_url if isinstance(request, urllib.request.Request) else request
            calls.append(url)
            if url == channel + "/design-once/":
                raise urllib.error.URLError("index unavailable")
            if url == f"https://api.github.com/repos/designonce/golf-live/releases/tags/{tag}":
                return io.BytesIO(json.dumps({"tag_name": tag, "assets": list(assets.values())}).encode())
            name = url.rsplit("/", 1)[1]
            self.assertEqual(url, assets[name]["browser_download_url"])
            return (self.wheels / name).open("rb")

        env = isolated_environment(self.root / "plugin")
        env["GOLF_WHEEL_CACHE"] = str(self.root / "wheel cache")
        with patch.dict(os.environ, env), patch.object(urllib.request, "urlopen", side_effect=fetch):
            wheels = cache["obtain_wheels"](version, channel)
            self.assertEqual([p.name for p in wheels], list(names))
            self.assertEqual(cache["obtain_wheels"](version, channel, offline=True), wheels)
            self.assertEqual(len(calls), 4)
        uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
        env.update(PATH=os.pathsep.join([str(uv.parent), env["PATH"]]), UV_OFFLINE="true", UV_PYTHON=str(self.minimum))
        run([self.minimum, installer, version, "--index", channel, "--install"], cwd=self.root, env=env)
        golf = Path(env["UV_TOOL_BIN_DIR"]) / ("golf.exe" if os.name == "nt" else "golf")
        self.assertIn(version, run([golf, "--version"], cwd=self.root, env=env))
        fresh = self.root / "fresh clone"
        fresh.mkdir()
        build = fresh / "stand.py"
        build.write_text("import golf_py\ndef build():\n    return golf_py.Part.cuboid(1, 2, 3)\n")
        (fresh / "pyproject.toml").write_text(
            f'[project]\nname="stand"\nversion="1"\ndependencies=["design-once=={version}"]\n'
            '[tool.golf]\ndefault="stand.py:build"\n[tool.golf.models]\n"stand.py:build"="build/stand"\n'
            '[tool.uv.sources]\ndesign-once={index="beta"}\n'
            f'[[tool.uv.index]]\nname="beta"\nurl="{channel}"\nexplicit=true\n'
        )
        lock = fresh / "uv.lock"
        lock.write_text(
            "".join(
                f'[[package]]\nname="{n.split("-")[0].replace("_", "-")}"\nversion="{version}"\n'
                f'wheels=[{{hash="{assets[n]["digest"]}"}}]\n'
                for n in names
            )
        )
        original_lock = lock.read_bytes()
        # Ordinary pip restores a project even when uv and the original index are unavailable.
        pip_env = dict(
            env,
            PIP_NO_INDEX="1",
            PATH=os.pathsep.join(
                folder for folder in env["PATH"].split(os.pathsep) if not shutil.which("uv", path=folder)
            ),
        )
        initialized = json.loads(run([golf, "init"], cwd=fresh, env=pip_env))
        self.assertEqual(Path(initialized["project"]), fresh)
        self.assertEqual(lock.read_bytes(), original_lock)
        result = json.loads(run([golf, "build"], cwd=fresh, env=pip_env))
        folder = Path(result["model"])
        manifest = json.loads((folder / "manifest.json").read_bytes())
        self.assertEqual(manifest["payloads"], {"python": result["fingerprint"]})
        self.assertFalse(list(folder.rglob("*.golf-transfer")))
        build.unlink()
        exported = json.loads(run([golf, "export", "transfer"], cwd=fresh, env=pip_env))
        source = Path(exported["file"]).read_bytes()
        digest = hashlib.sha256(source).hexdigest()
        for name, args in [("default-bundle", []), ("named-bundle", ["--model", str(folder)])]:
            reply = json.loads(run([golf, "bundle", "--out", name, *args], cwd=fresh, env=pip_env))
            descriptor = json.loads((fresh / name / "bundle.json").read_bytes())
            self.assertEqual(descriptor["schema"], 2)
            self.assertEqual(reply["model_fingerprint"], result["fingerprint"])
            self.assertEqual(descriptor["model"]["fingerprint"], result["fingerprint"])
            self.assertEqual(descriptor["model"]["sha256"], digest)
            payload = (fresh / name / descriptor["model"]["path"]).read_bytes()
            self.assertEqual(base64.b64decode(payload, validate=True), source)
            self.assertEqual(set(reply["files"]), {"bundle.json", descriptor["model"]["path"], *RUNTIME_ORDER})
        with patch.dict(os.environ, env):
            wheels[1].write_bytes(b"damaged archive")
            with self.assertRaisesRegex(ValueError, "expected digest"):
                cache["obtain_wheels"](version, channel, offline=True)

    def test_beta_plugin_uses_hashed_pypi_wheel_and_offline_cache(self):
        installer = Path(os.environ["GOLF_PLUGIN_INSTALLER"])
        cache = runpy.run_path(str(installer))
        version, _ = wheel_info(self.pypi, layout="single")
        env = isolated_environment(self.root / "beta plugin")
        env["GOLF_WHEEL_CACHE"] = str(self.root / "beta wheel cache")
        with serve_simple_index(self.pypi, self.root / "beta index") as (index, requests):
            with patch.dict(os.environ, env):
                wheel = cache["obtain_wheels"](version, index)
                self.assertEqual(len(wheel), 1)
                self.assertEqual(wheel[0].name, cache["wheel_name"](version))
                self.assertEqual(cache["obtain_wheels"](version, index, offline=True), wheel)
            uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
            env.update(PATH=os.pathsep.join([str(uv.parent), env["PATH"]]), UV_OFFLINE="true")
            run([self.minimum, installer, version, "--index", index, "--install"], cwd=self.root, env=env)
            golf = Path(env["UV_TOOL_BIN_DIR"]) / ("golf.exe" if os.name == "nt" else "golf")
            self.assertIn(version, run([golf, "--version"], cwd=self.root, env=env))
            self.assertIn("/branch-test/simple/design-once/", requests)
            self.assertFalse(any("github.com" in url for url in requests))

    def test_direct_url_backup_platform_resolution(self):
        for index, python in enumerate(self.pythons):
            with self.subTest(python=str(python)):
                backup_resolution(python, self.root / f"backup {index}", self.wheels, self.served, self.minimum)

    def test_unsupported_host_fails_during_resolution(self):
        version, _ = wheel_info(self.pypi, layout="single")
        environment = isolated_environment(self.root / "resolution")
        with serve_simple_index(self.pypi, self.root / "index") as (index, requests):
            for platform, python_version in [
                ("macosx_11_0_arm64", "3.11"),
                ("win_amd64" if sys.platform == "win32" else "manylinux_2_34_x86_64", "3.10"),
            ]:
                with self.subTest(platform=platform, python=python_version):
                    requests.clear()
                    downloads = self.root / python_version
                    downloads.mkdir()
                    rejected = subprocess.run(
                        list(
                            map(
                                str,
                                [
                                    self.minimum,
                                    "-m",
                                    "pip",
                                    "download",
                                    "--only-binary=:all:",
                                    "--no-deps",
                                    "--platform",
                                    platform,
                                    "--implementation",
                                    "cp",
                                    "--python-version",
                                    python_version,
                                    "--abi",
                                    "abi3",
                                    "--index-url",
                                    index,
                                    "--dest",
                                    downloads,
                                    f"design-once=={version}",
                                ],
                            )
                        ),
                        cwd=self.root,
                        env=environment,
                        capture_output=True,
                        text=True,
                        timeout=180,
                    )
                    self.assertNotEqual(rejected.returncode, 0, rejected)
                    self.assertIn("No matching distribution found", rejected.stderr)
                    self.assertEqual(list(downloads.iterdir()), [])
                    self.assertIn("/branch-test/simple/design-once/", requests)
                    # Binary-only resolution cannot execute package code without fetching a wheel.
                    self.assertFalse(any(path.startswith("/files/") for path in requests), requests)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--write-pages":
        build_browser_pages(Path(sys.argv[2]).resolve())
    else:
        unittest.main()
