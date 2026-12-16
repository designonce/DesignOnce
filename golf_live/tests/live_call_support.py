# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""`golf live open` runs CAD commands on the worker it holds: `oss//golf_live:dist`, with its build
id, as tools/golf-live runs it. CLAUDE_PID names this test's process, which shares its network, so
golf takes each command to run outside a sandbox."""

import contextlib
import hashlib
import http.client
import re
import json
import os
import shutil
import signal
import socket
import subprocess
import tempfile
import sys
import threading
import time
import unittest
from pathlib import Path

DIST = Path(os.environ["GOLF_DIST"])
GOLF = str(DIST / "bin/golf-live")
# Another build of the same executable: only its `build-id` differs.
OTHER_BUILD = "0" * 32


def environment(**extra):
    """This process's environment without any agent session's, with the dist's worker."""
    kept = {
        k: v for k, v in os.environ.items() if not k.startswith(("GOLF_", "CLAUDE", "CODEX_")) and k != "PYTHONPATH"
    }
    return {
        **kept,
        "PYTHONPATH": str(DIST / "python"),
        "GOLF_LIVE_RENDERER": "cpu",
        # `golf render --cpu-fallback` draws with golf_render, whatever browser the host has.
        "GOLF_RENDER_BROWSER": "none",
        # The worker runs from a Buck output; it must write no bytecode there.
        "PYTHONDONTWRITEBYTECODE": "1",
        # Buck's temporary folder can sit inside the source checkout, whose repository other tools
        # rewrite while tests run. Git and golf init look for a repository only in the test's folder.
        "GIT_CEILING_DIRECTORIES": str(Path(tempfile.gettempdir()).resolve()),
        **extra,
    }


# Starts the worker as golf does, after what the variables below ask: write a line to
# GOLF_TEST_LAUNCHES, fail where this is launch number GOLF_TEST_FAIL_LAUNCH, wait for the file
# GOLF_TEST_START_GATE, and fail where GOLF_TEST_FAIL_FIRST does not exist yet, making it.
WORKER_WRAPPER = """import os, sys, time
from pathlib import Path

launches = os.environ.get("GOLF_TEST_LAUNCHES")
if launches:
    with open(launches, "a") as file:
        file.write("start\\n")
    if Path(launches).read_text().count("start") == int(os.environ.get("GOLF_TEST_FAIL_LAUNCH", "0")):
        sys.exit("this launch fails")
pid_file = os.environ.get("GOLF_TEST_WORKER_PID")
if pid_file:
    with open(pid_file, "a") as file:
        file.write(f"{os.getpid()}\\n")
gate = os.environ.get("GOLF_TEST_START_GATE")
while gate and not Path(gate).exists():
    time.sleep(0.05)
fail = os.environ.get("GOLF_TEST_FAIL_FIRST")
if fail and not Path(fail).exists():
    Path(fail).write_text("failed")
    sys.exit("the first start fails")
compare_gate = os.environ.get("GOLF_TEST_COMPARE_GATE")
if compare_gate:
    from golf_live_worker import __main__ as worker
    class GatedComparison(worker.Worker):
        def progress(self, phase):
            super().progress(phase)
            if phase == "compare":
                if (Path(compare_gate) / "out-of-memory").exists():
                    raise MemoryError()
                (Path(compare_gate) / "started").touch()
                while not (Path(compare_gate) / "release").exists():
                    time.sleep(0.05)
    worker.Worker = GatedComparison
    worker.main()
else:
    os.execv(sys.executable, [sys.executable, "-m", "golf_live_worker", *sys.argv[1:]])
"""

# Commands outside a sandbox: their network is this process's.
HELD = environment(CLAUDE_PID=str(os.getpid()))
# Commands golf cannot place: no CLAUDE_PID.
OWN = environment()


class Proxy:
    """Stands between golf commands and the live process, as the endpoint file's port, and breaks
    the connections its rules name. `tcp=True` proxies TCP instead of Unix. `rules` maps a request
    kind (`call`, `lookup`) to how many of them to break and how: `busy` and `busy_agent` send JSON
    503 replies, `reply` ends the connection when the reply starts, `error` gives an
    error reply of its own in its place, `outcome` before the outcome line, `stall` answers
    nothing, `id` gives the call the id `CLASH`, `accepted`
    after the `accepted` line, `delay` waits `DELAY` seconds before sending the request on,
    `phase_stall` stops reading the upstream after forwarding a phase until released."""

    DELAY = 2.5
    # The id the rule `id` gives a call in place of its own.
    CLASH = "c1a5c1a5c1a5c1a5"

    # The fields each request of the released golf's page server (10eb1c007) takes; it refuses
    # others. Its status offers no calls and names no fields it takes.
    RELEASED = {
        "status": {"request", "session"},
        "begin": {"request", "tool", "arguments", "session"},
        "finish": {"request", "entry", "outcome"},
        "stop": {"request", "session"},
        "message": {"request", "session", "arguments"},
        "close": {"request", "session", "arguments"},
    }

    def __init__(self, root, rules, released=False, tcp=False):
        self.released = released
        self.tcp = tcp
        self.endpoint = root / ".golf/live/live-endpoint.json"
        self.status = root / ".golf/live/live-status.json"
        self.real_status = json.loads(self.status.read_text())
        self.real = json.loads(self.endpoint.read_text())
        self.rules = {kind: list(how) for kind, how in rules.items()}
        self.seen = []
        # Set when a rule has broken a connection.
        self.broke = threading.Event()
        self.lookup_replied = threading.Event()
        self.closed = threading.Event()
        self.phase_seen = threading.Event()
        self.release_phase = threading.Event()
        if released or tcp:
            self.listener = socket.create_server(("127.0.0.1", 0))
            port = self.listener.getsockname()[1]
            self.endpoint.write_text(json.dumps({**self.real, "port": port}))
            routes = {"tcp": port} if released else {"tcp": port, "unix": None, "queue": None}
        else:
            self.proxy_path = Path(self.real_status["routes"]["unix"]).with_name("proxy.sock")
            self.proxy_path.unlink(missing_ok=True)
            self.listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.listener.bind(str(self.proxy_path))
            self.listener.listen()
            routes = {**self.real_status["routes"], "unix": str(self.proxy_path)}
        self.status.write_text(json.dumps({**self.real_status, "routes": routes}))
        threading.Thread(target=self.serve, daemon=True).start()

    def close(self):
        self.closed.set()
        self.endpoint.write_text(json.dumps(self.real))
        self.status.write_text(json.dumps(self.real_status))
        self.listener.close()
        if not (self.released or self.tcp):
            self.proxy_path.unlink(missing_ok=True)

    def serve(self):
        while True:
            try:
                client, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self.forward, args=(client,), daemon=True).start()

    def forward(self, client):
        request = b""
        while b"\r\n\r\n" not in request:
            chunk = client.recv(65536)
            if not chunk:
                client.close()
                return
            request += chunk
        head, body = request.split(b"\r\n\r\n", 1)
        lengths = [line.split(b":")[1] for line in head.split(b"\r\n") if line.lower().startswith(b"content-length")]
        length = int(lengths[0]) if lengths else 0
        while len(body) < length:
            chunk = client.recv(65536)
            if not chunk:
                client.close()
                return
            body += chunk
        fields = json.loads(body) if body else {}
        kind = fields.get("request")
        self.seen.append(kind)
        if self.released and kind and (kind not in self.RELEASED or set(fields) - self.RELEASED[kind]):
            refusal = json.dumps({"error": f"unknown field in {sorted(set(fields))}"}).encode()
            client.sendall(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s"
                % (len(refusal), refusal)
            )
            client.close()
            return
        if self.released and kind == "status":
            upstream = socket.create_connection(("127.0.0.1", self.real["port"]))
            mine = f"127.0.0.1:{self.listener.getsockname()[1]}".encode()
            upstream.sendall(head.replace(mine, f"127.0.0.1:{self.real['port']}".encode()) + b"\r\n\r\n" + body)
            reply = b""
            while chunk := upstream.recv(65536):
                reply += chunk
            upstream.close()
            status = json.loads(reply.split(b"\r\n\r\n", 1)[1])
            for newer in ("takes", "call", "build", "generation"):
                status.pop(newer, None)
            text = json.dumps(status).encode()
            client.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s" % (len(text), text))
            client.close()
            return
        how = self.rules.get(kind, []).pop(0) if self.rules.get(kind) else None
        if how in ("busy", "busy_agent"):
            reason = "request line capacity reached" if how == "busy" else "agent capacity reached"
            refusal = json.dumps({"error": reason, "kind": "busy"}).encode()
            client.sendall(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\n"
                b"Content-Length: %d\r\nConnection: close\r\n\r\n%s" % (len(refusal), refusal)
            )
            client.close()
            return
        if how in ("wait_error", "wait_stop"):
            refusal = (
                b'{"error":"the Stop hook wait request failed"}'
                if how == "wait_error"
                else b'{"stop":"a newer hook is waiting"}'
            )
            response = b"HTTP/1.1 200 OK" if how == "wait_stop" else b"HTTP/1.1 502 Bad Gateway"
            client.sendall(
                response + b"\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s" % (len(refusal), refusal)
            )
            client.close()
            return
        if how == "delay":
            time.sleep(self.DELAY)
        if how == "stall":
            # Takes the request and answers nothing.
            self.closed.wait(20)
            client.close()
            return
        if how == "id":
            body = re.sub(rb'"id":"[0-9a-f]+"', b'"id":"' + self.CLASH.encode() + b'"', body)
        if self.released or self.tcp:
            upstream = socket.create_connection(("127.0.0.1", self.real["port"]))
            mine = f"127.0.0.1:{self.listener.getsockname()[1]}".encode()
            head = head.replace(mine, f"127.0.0.1:{self.real['port']}".encode())
        else:
            upstream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            upstream.connect(self.real_status["routes"]["unix"])
        upstream.sendall(head + b"\r\n\r\n" + body)
        if how == "error":
            # An error reply the live process did not send, once it has the request.
            upstream.recv(1)
            client.sendall(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            upstream.close()
            client.close()
            return
        if how == "reply":
            # The live process has the request once it starts its reply; none of it is sent on.
            upstream.recv(1)
            upstream.close()
            client.close()
            return
        reply, sent = b"", 0
        try:
            while chunk := upstream.recv(65536):
                reply += chunk
                cut = None
                if how == "outcome" and b'"outcome"' in reply:
                    cut = reply.rfind(b"\n", 0, reply.index(b'"outcome"')) + 1
                    client.sendall(reply[sent:cut])
                    break
                if how == "accepted" and b'"accepted"' in reply:
                    end = reply.find(b"\n", reply.index(b'"accepted"'))
                    if end < 0:
                        continue
                    cut = end + 1
                client.sendall(reply[sent:cut])
                if kind == "lookup" and b'"running"' in reply:
                    self.lookup_replied.set()
                if cut is not None:
                    break
                sent = len(reply)
                if how == "phase_stall" and b'"phase"' in reply:
                    self.phase_seen.set()
                    self.release_phase.wait(60)
                    how = None
        finally:
            upstream.close()
            client.close()
            if how in ("outcome", "accepted"):
                self.broke.set()


class UnixHTTPConnection(http.client.HTTPConnection):
    def __init__(self, path, port):
        super().__init__("127.0.0.1", port, timeout=60)
        self.path = path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(60)
        self.sock.connect(self.path)


def opens_own_live(test):
    """This test starts its own server with custom settings or competing open calls."""
    test.opens_own_live = True
    return test


class LiveCallBase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # The native source distribution needs an explicit SDK wheel for project initialization.
        scratch = Path(cls.enterClassContext(tempfile.TemporaryDirectory()))
        wheel = next(Path(os.environ["GOLF_WHEEL_PYPI"]).glob("*manylinux*.whl")).resolve()
        uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
        cls.step_files = scratch / "assemblies"
        subprocess.run([os.environ["GOLF_COMPARE_INPUTS"], str(cls.step_files)], check=True)
        venv = scratch / "venv"
        subprocess.run([sys.executable, "-m", "venv", "--without-pip", venv], check=True)
        with wheel.open("rb") as src:
            digest = hashlib.file_digest(src, "sha256").hexdigest()
        cls.template = scratch / "fixture"
        cls.template.mkdir()
        subprocess.run(
            [GOLF, "--project", str(cls.template), "init", "--venv", str(venv)],
            env=dict(
                OWN,
                GOLF_DEV_WHEEL=str(wheel),
                GOLF_DEV_WHEEL_SHA256=digest,
                UV_OFFLINE="true",
                XDG_CACHE_HOME=str(scratch / "cache"),
                PATH=os.pathsep.join([str(uv.parent), OWN["PATH"]]),
            ),
            stdout=subprocess.DEVNULL,
            check=True,
            timeout=300,
        )
        (cls.project_src,) = venv.rglob("golf_project_src.pth")
        if Path(cls.project_src.read_text().strip()) != (cls.template / "src").resolve():
            raise AssertionError("golf init did not register the template sources")

    def setUp(self):
        # The folder name determines the package name. Only the venv is shared within
        # this class, whose tests run sequentially. Point it at each fresh source tree.
        parent = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.root = Path(shutil.copytree(self.template, parent / self.template.name, symlinks=True))
        self.project_src.write_text(str((self.root / "src").resolve()) + "\n")
        self.live = None
        self.addCleanup(self.stop_live)
        if not getattr(getattr(self, self._testMethodName), "opens_own_live", False):
            self.live = self.open_live(HELD)

    def open_live(self, env, golf=GOLF):
        """A `golf live open` that serves the page, once it has printed its status."""
        log = tempfile.TemporaryFile(mode="w+")
        self.addCleanup(log.close)
        live = subprocess.Popen(
            [golf, "--project", str(self.root), "live", "open"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=log,
            text=True,
            start_new_session=True,
        )
        self.opened = self.read_status(live, log)
        self.assertTrue(self.opened["url"], self.opened)
        return live

    def read_status(self, live, log=None):
        """`golf live open`'s JSON, which it prints before serving."""
        text = ""
        while True:
            line = live.stdout.readline()
            if not line:
                stderr = ""
                if log is not None:
                    live.wait(timeout=10)
                    log.seek(0)
                    stderr = log.read()
                self.fail(f"golf live open stopped ({live.poll()}): {text}\nstderr:\n{stderr}")
            text += line
            try:
                return json.loads(text)
            except ValueError:
                continue

    def stop_live(self):
        if self.live is None:
            return
        if self.live.poll() is None:
            os.killpg(self.live.pid, signal.SIGKILL)
        self.live.wait(timeout=10)
        self.live.stdout.close()

    def golf(self, *args, env=HELD, golf=GOLF):
        """The command's JSON, exit code and standard error."""
        done = subprocess.run(
            [golf, "--project", str(self.root), *args],
            capture_output=True,
            text=True,
            timeout=300,
            env=env,
        )
        try:
            return json.loads(done.stdout), done.returncode, done.stderr
        except ValueError:
            raise AssertionError(f"not JSON: {done.stdout!r}, stderr: {done.stderr}") from None

    def endpoint(self):
        return json.loads((self.root / ".golf/live/live-endpoint.json").read_text())

    def agent(self, body, headers=None, path="agent", tcp=False):
        """A request to the page server, as another golf process sends it: the status and JSON."""
        endpoint = self.endpoint()
        if headers or tcp:
            connection = http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=60)
        else:
            unix = json.loads((self.root / ".golf/live/live-status.json").read_text())["routes"]["unix"]
            connection = UnixHTTPConnection(unix, endpoint["port"])
        try:
            connection.request(
                "POST",
                f"/{endpoint['token']}/{path}",
                json.dumps(body),
                {"Content-Type": "application/json", **(headers or {})},
            )
            reply = connection.getresponse()
            text = reply.read().decode()
            lines = [json.loads(line) for line in text.splitlines() if line.strip()]
            return reply.status, lines
        finally:
            connection.close()

    def agent_status(self):
        token = (self.root / ".golf/live/live-call-token").read_text()
        return self.agent({"request": "status", "session": None, "token": token})

    def agent_status_with(self, headers):
        token = (self.root / ".golf/live/live-call-token").read_text()
        return self.agent({"request": "status", "session": None, "token": token}, headers)

    def golf_text(self, *args, env=HELD):
        """The command's standard output, exit code and standard error, for a command that fails."""
        done = subprocess.run(
            [GOLF, "--project", str(self.root), *args], capture_output=True, text=True, timeout=300, env=env
        )
        return done.stdout, done.returncode, done.stderr

    def event(self, body):
        """An event from the page in the user's browser, which sends its origin."""
        status, lines = self.agent(body, {"Origin": f"http://127.0.0.1:{self.endpoint()['port']}"}, "event")
        self.assertEqual(status, 200, lines)

    def state(self):
        """What the page shows."""
        endpoint = self.endpoint()
        connection = http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=60)
        try:
            connection.request("GET", f"/{endpoint['token']}/state")
            return json.loads(connection.getresponse().read())
        finally:
            connection.close()

    def activity(self):
        """The command names recorded on the page."""
        return [a["tool"] for a in self.state()["activities"]]

    def assert_saved_model(self, reply):
        manifest = json.loads((Path(reply["model"]) / "manifest.json").read_bytes())
        self.assertEqual(reply["fingerprint"], manifest["fingerprint"])

    def assert_build_activity(self, *replies):
        builds = [a["result"] for a in self.state()["activities"] if a["tool"] == "build"]
        self.assertEqual(builds, [{k: reply[k] for k in ("artifact", "fingerprint")} for reply in replies])

    def progress(self):
        return [json.loads(line) for line in (self.root / ".golf/live/live.jsonl").read_text().splitlines()]

    def assert_recorded_outcome(self, outcome):
        records = self.progress()
        starts = [r for r in records if r.get("type") == "activity_started"]
        finishes = [r for r in records if r.get("type") == "activity_finished"]
        self.assertEqual(len(starts), 1, records)
        self.assertEqual(len(finishes), 1, records)
        self.assertNotIn("thread", starts[0]["data"])
        self.assertEqual(starts[0]["data"]["activity"]["id"], finishes[0]["data"]["activity"]["id"])
        self.assertIsNone(starts[0]["data"]["activity"]["finished"])
        result = finishes[0]["data"]["activity"]["result"]
        self.assertTrue(result)
        self.assertEqual(result, {key: outcome[key] for key in result})
        self.assertEqual(outcome["worker"], "held")
        self.assertFalse(finishes[0]["data"]["activity"]["error"])
        self.assertIsNotNone(finishes[0]["data"]["activity"]["finished"])

    def open_events(self, after, headers=None):
        endpoint = self.endpoint()
        connection = http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=5)
        connection.request("GET", f"/{endpoint['token']}/events?after={after}", headers=headers or {})
        reply = connection.getresponse()
        self.addCleanup(connection.close)
        return reply

    def next_event(self, reply):
        lines = []
        while line := reply.fp.readline().decode():
            if line == "\n":
                if lines:
                    return dict(part.split(": ", 1) for part in lines if not part.startswith(": "))
                continue
            lines.append(line.rstrip("\n"))
        self.fail("stream ended before an event")

    def call_body(self, **fields):
        """A call with the call token, as a golf command sends it, with other settings."""
        token = (self.root / ".golf/live/live-call-token").read_text().strip()
        return {
            "request": "call",
            "token": token,
            "id": "0123456789abcdef",
            "tool": "context",
            "arguments": {},
            "session": None,
            "settings": {},
            "environment": {},
            "build": (DIST / "build-id").read_text().strip(),
            **fields,
        }

    def other_cli_build(self):
        other = self.root / "other"
        (other / "bin").mkdir(parents=True)
        binary = other / "bin/golf-live"
        shutil.copy(GOLF, binary)
        (other / "build-id").write_text(OTHER_BUILD + "\n")
        return str(binary)

    def assert_comparison_activity(self, count):
        entries = self.state()["activities"]
        self.assertEqual([(a["tool"], a["error"]) for a in entries], [("compare_assemblies", False)] * count)

    def proxy(self, released=False, tcp=False, **rules):
        proxy = Proxy(self.root, rules, released, tcp)
        self.addCleanup(proxy.close)
        return proxy

    def wrapper(self, *variables):
        """`HELD` with a worker started through `WORKER_WRAPPER`, each of `variables` naming a file
        in the folder also given."""
        folder = self.gate()
        (folder / "worker.py").write_text(WORKER_WRAPPER)
        env = {**HELD, "GOLF_LIVE_WORKER": f"python3 {folder / 'worker.py'}"}
        return {**env, **{name: str(folder / name.lower()) for name in variables}}, folder

    def gate(self):
        # A gate outside the project survives page restarts.
        gate = Path(tempfile.mkdtemp(dir=os.environ.get("TMPDIR")))
        self.addCleanup(shutil.rmtree, gate, ignore_errors=True)
        return gate

    def wait_for(self, path, process):
        deadline = time.monotonic() + 60
        while not path.exists():
            self.assertLess(time.monotonic(), deadline, f"{path} did not appear")
            self.assertIsNone(process.poll(), "the command ended first")
            time.sleep(0.05)

    def start(self, *args, env=HELD):
        process = subprocess.Popen(
            [GOLF, "--project", str(self.root), *args],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        self.addCleanup(lambda: process.poll() is None and process.kill())
        return process

    def read_loop(self, loop_base, suffix):
        path = Path(f"{loop_base}.{suffix}")
        try:
            return json.loads(path.read_text())
        except FileNotFoundError:
            return None

    @contextlib.contextmanager
    def page_in_use(self):
        """Send a status request now and every 0.1 s until the block ends, so a short unused limit
        cannot stop the page while a test starts or finishes the command it is checking."""
        self.agent_status()
        stop = threading.Event()
        errors = []

        def requests():
            while not stop.wait(0.1):
                try:
                    self.agent_status()
                except OSError as error:
                    errors.append(error)
                    return

        thread = threading.Thread(target=requests)
        thread.start()
        try:
            yield
        finally:
            stop.set()
            thread.join()
        self.assertEqual(errors, [], "the page stopped while a test kept it in use")

    def wait_loop_past(self, loop_base, suffix, limit, timeout=30, each_pass=None, interval=0.02):
        """Wait until loop `<suffix>` has evaluated at or after `event + limit`, plus two passes.
        `each_pass`, when given, is called before each read of the loop file."""
        deadline = time.monotonic() + timeout
        initial = self.read_loop(loop_base, suffix)
        base_target = (initial["passes"] if initial else 0) + 2
        event_at = None
        qual_passes = None
        while True:
            self.assertIsNone(self.live.poll(), "golf live open exited while waiting for loop")
            self.assertLess(time.monotonic(), deadline, f"loop {suffix} did not advance in time")
            if each_pass:
                each_pass()
            entry = self.read_loop(loop_base, suffix)
            if entry is not None:
                if event_at is None and entry["passes"] >= base_target:
                    event_at = entry["at"]
                if event_at is not None and qual_passes is None and entry["at"] >= event_at + limit:
                    qual_passes = entry["passes"]
                if qual_passes is not None and entry["passes"] >= qual_passes + 2:
                    return entry
            time.sleep(interval)

    def gated_comparison(self, **extra):
        env, folder = self.wrapper()
        env["GOLF_TEST_COMPARE_GATE"] = str(folder)
        env.update(extra)
        self.stop_live()
        self.live = self.open_live(env)
        return self.comparison_args(), env, folder

    def comparison_args(self):
        names = ("identical-old.step", "identical-new.step")
        for name in names:
            shutil.copyfile(self.step_files / name, self.root / name)
        return ("compare-assemblies", *names)

    def assert_one_held_comparison(self):
        reply, code, stderr = self.golf(*self.comparison_args())
        self.assertEqual(code, 0, (reply, stderr))
        self.assertEqual(reply["worker"], "held")
        activities = [a for a in self.state()["activities"] if a["tool"] == "compare_assemblies"]
        self.assertEqual(len(activities), 1)
        self.assertFalse(activities[0]["error"])
        self.assertIsNotNone(activities[0]["finished"])

    def assert_worker_restarts(self, changes):
        env, folder = self.wrapper("GOLF_TEST_LAUNCHES")
        self.stop_live()
        self.live = self.open_live(env)
        args = self.comparison_args()
        launches = folder / "golf_test_launches"
        for expected, (overrides, options) in enumerate(changes, start=1):
            for _ in range(2):
                reply, code, stderr = self.golf(*args, *options, env={**env, **overrides})
                self.assertEqual(code, 0, (reply, stderr))
                self.assertEqual(reply["worker"], "held", reply)
                self.assertEqual(launches.read_text().splitlines(), ["start"] * expected)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def worker_copy(self, build):
        """A `python` folder with a copy of the worker, and golf_py beside it where `build` is an id;
        with no id, golf_py comes from the distribution, so the worker reports none."""
        other = Path(tempfile.mkdtemp(dir=os.environ.get("TMPDIR")))
        self.addCleanup(shutil.rmtree, other, ignore_errors=True)
        python = other / "python"
        shutil.copytree(DIST / "python/golf_live_worker", python / "golf_live_worker")
        if build is None:
            return f"{python}{os.pathsep}{DIST / 'python'}"
        try:
            os.link(DIST / "python/golf_py.so", python / "golf_py.so")
        except OSError:
            shutil.copy(DIST / "python/golf_py.so", python / "golf_py.so")
        (other / "build-id").write_text(build + "\n")
        return str(python)

    def wait_until_stopped(self, seconds):
        try:
            self.live.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            self.fail(f"golf live open still runs after {seconds} s")
