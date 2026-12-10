# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""`golf live open` runs CAD commands on the worker it holds: `oss//golf_live:dist`, with its build
id, as tools/golf-live runs it. CLAUDE_PID names this test's process, which shares its network, so
golf takes each command to run outside a sandbox."""

from contextlib import closing
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import re
import json
import os
import shutil
import signal
import socket
import ssl
import stat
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
            time.sleep(20)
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


class LiveCall(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # The native source distribution needs an explicit SDK wheel for project initialization.
        scratch = Path(cls.enterClassContext(tempfile.TemporaryDirectory()))
        wheel = next(Path(os.environ["GOLF_WHEEL_PYPI"]).glob("*manylinux*.whl")).resolve()
        uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
        cls.step_files = scratch / "assemblies"
        subprocess.run([os.environ["GOLF_COMPARE_INPUTS"], str(cls.step_files)], check=True)
        cls.project_venv = scratch / "venv"
        subprocess.run([sys.executable, "-m", "venv", "--without-pip", cls.project_venv], check=True)
        with wheel.open("rb") as src:
            digest = hashlib.file_digest(src, "sha256").hexdigest()
        cls.init_env = dict(
            OWN,
            GOLF_DEV_WHEEL=str(wheel),
            GOLF_DEV_WHEEL_SHA256=digest,
            UV_OFFLINE="true",
            XDG_CACHE_HOME=str(scratch / "cache"),
            PATH=os.pathsep.join([str(uv.parent), OWN["PATH"]]),
        )

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(dir=os.environ.get("TMPDIR")))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        _, code, _ = self.golf("init", "--venv", str(self.project_venv), env=self.init_env)
        self.assertEqual(code, 0)
        self.live = self.open_live(HELD)
        self.addCleanup(self.stop_live)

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
        return [a["tool"] for t in self.state()["threads"] for a in t["activity"] if a["tool"] != "note"]

    def assert_saved_model(self, reply):
        manifest = json.loads((Path(reply["model"]) / "manifest.json").read_bytes())
        self.assertEqual(reply["fingerprint"], manifest["fingerprint"])

    def assert_build_activity(self, *replies):
        builds = [a["result"] for t in self.state()["threads"] for a in t["activity"] if a["tool"] == "build"]
        self.assertEqual(builds, [{k: reply[k] for k in ("artifact", "fingerprint")} for reply in replies])

    def progress(self):
        return [json.loads(line) for line in (self.root / ".golf/live/live.jsonl").read_text().splitlines()]

    def assert_recorded_outcome(self, outcome):
        records = self.progress()
        starts = [r for r in records if r.get("type") == "activity_started"]
        finishes = [r for r in records if r.get("type") == "activity_finished"]
        self.assertEqual(len(starts), 1, records)
        self.assertEqual(len(finishes), 1, records)
        self.assertEqual(starts[0]["data"]["thread"], finishes[0]["data"]["thread"])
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

    def test_events_resume_in_order_and_reset_old_future_and_invalid_cursors(self):
        outcome, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.assert_saved_model(outcome)
        start = self.state()["progress_id"]
        stream = self.open_events(start)
        self.assertEqual(stream.status, 200)
        self.assertEqual(stream.getheader("Content-Type"), "text/event-stream")
        self.assertIsNone(stream.getheader("Content-Length"))
        self.assertEqual(stream.fp.readline(), b"retry: 1000\n")
        self.assertEqual(stream.fp.readline(), b"\n")
        self.event({"action": "ready"})
        record = self.next_event(stream)
        self.assertEqual(record["event"], "progress")
        self.assertEqual(int(record["id"]), start + 1, record)
        self.assertEqual(json.loads(record["data"])["id"], start + 1)
        rebuilt, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(rebuilt["fingerprint"], outcome["fingerprint"])
        later = [item["id"] for item in self.progress() if item.get("kind") == "event" and item["id"] > start + 1]
        self.assertEqual([int(self.next_event(stream)["id"]) for _ in later], later)
        resumed = self.open_events("invalid", {"Last-Event-ID": str(start)})
        resumed.fp.readline()  # retry
        resumed.fp.readline()
        self.assertEqual(self.next_event(resumed)["id"], str(start + 1))
        for bad, headers in (("invalid", {}), (str(start + 10000), {}), (str(start), {"Last-Event-ID": "x" * 100})):
            reset = self.open_events(bad, headers)
            reset.fp.readline()
            reset.fp.readline()
            self.assertEqual(self.next_event(reset)["event"], "reset")
            self.assertEqual(reset.fp.readline(), b"")
        old = self.open_events("0")
        old.fp.readline()
        old.fp.readline()
        self.assertEqual(self.next_event(old)["event"], "reset")

    def test_ninth_stream_is_refused_without_delaying_agent_or_held_call(self):
        cursor = self.state()["progress_id"]
        streams = [self.open_events(cursor) for _ in range(8)]
        self.assertEqual([stream.status for stream in streams], [200] * 8)
        ninth = self.open_events(cursor)
        self.assertEqual(ninth.status, 503)
        self.assertEqual(self.agent_status()[0], 200)
        context, code, stderr = self.golf("context")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(context["catalog"]["models"], {})
        self.assertNotIn("current", context)

    def test_a_held_call_publishes_its_start_phases_and_result(self):
        args, env, gate = self.gated_comparison()
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        records = self.progress()
        phases = [r for r in records if r.get("type") == "activity_phase"]
        self.assertTrue(phases, records)
        (gate / "release").touch()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        outcome = json.loads(out)
        self.assert_recorded_outcome(outcome)
        records = self.progress()
        kinds = [r.get("type") for r in records]
        self.assertLess(kinds.index("activity_started"), kinds.index("activity_phase"))
        self.assertLess(kinds.index("activity_phase"), kinds.index("activity_finished"))
        self.assertEqual([r["id"] for r in records], list(range(1, len(records) + 1)))
        start = next(r for r in records if r.get("type") == "activity_started")
        self.assertTrue(
            all(
                r["data"]["thread"] == start["data"]["thread"]
                and r["data"]["activity"] == start["data"]["activity"]["id"]
                and len(r["data"]["phase"]) <= 120
                for r in phases
            )
        )
        self.assertNotIn("phase", self.state()["threads"][0]["activity"][0])

    def test_a_slow_cli_phase_reader_does_not_delay_the_result(self):
        args, env, gate = self.gated_comparison()
        proxy = self.proxy(call=["phase_stall"])
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        self.assertTrue(proxy.phase_seen.wait(60), "CLI phase never reached the proxy")
        (gate / "release").touch()
        deadline = time.monotonic() + 60
        while not any(r.get("type") == "activity_finished" for r in self.progress()):
            self.assertLess(time.monotonic(), deadline, "the slow CLI delayed the result")
            time.sleep(0.05)
        proxy.release_phase.set()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        self.assert_recorded_outcome(json.loads(out))

    def test_message_and_close_help_name_their_json_fields(self):
        fields = {
            "message": ("message", "title", "presentation", "links"),
            "close": ("summary", "history_summary", "presentation", "links", "questions", "text", "options"),
        }
        for command, names in fields.items():
            with self.subTest(command=command):
                done = subprocess.run([GOLF, "live", command, "--help"], capture_output=True, text=True, timeout=30)
                self.assertEqual(done.returncode, 0, done.stderr)
                for name in names:
                    self.assertIn(name, done.stdout)
                self.assertIn("Example:", done.stdout)
                if command == "message":
                    self.assertIn("Commands", done.stdout)

    def test_hosted_codex_restart_reuses_key_for_authenticated_probe(self):
        self.stop_live()
        cert = self.root / "ca.pem"
        tls_key = self.root / "ca.key"
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=DNS:localhost",
                "-keyout",
                str(tls_key),
                "-out",
                str(cert),
            ],
            check=True,
            capture_output=True,
        )
        state_dir = Path(self.enterContext(tempfile.TemporaryDirectory()))
        env = environment(
            XDG_STATE_HOME=str(state_dir),
            CODEX_THREAD_ID="restart",
            CURL_CA_BUNDLE=str(cert),
            NO_PROXY="localhost",
            GOLF_SETUP_CACHE=str(self.root / "cache"),
        )
        setup = self.root / ".golf/setup/record.json"
        setup.parent.mkdir(parents=True, exist_ok=True)
        setup.write_text(
            json.dumps({"channel": "branch", "harnesses": {"codex": {"profile": "codex-artifact", "golf": "test"}}})
        )
        descriptor = self.root / "golf-site.json"

        def cli(*args):
            value, code, stderr = self.golf(*args, env=env)
            self.assertEqual(code, 0, (value, stderr))
            return value

        def connect(**fields):
            reply = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "site-connect"],
                input=json.dumps(fields),
                env=env,
                text=True,
                capture_output=True,
                timeout=15,
            )
            self.assertEqual(reply.returncode, 0, reply.stderr)
            return json.loads(reply.stdout)

        cli("site", "--record", "first", "--name", "first")
        self.live = self.open_live(env)
        first = connect()
        self.assertEqual(first["write_key_source"], "created")
        expected = first["write_key_sha256"]
        self.assertEqual(connect(write_key="explicit-override")["write_key_source"], "explicit")
        self.assertEqual(connect()["write_key_sha256"], expected)
        initial = threading.Event()
        probe = threading.Event()

        class Site(BaseHTTPRequestHandler):
            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"]))
                key = self.headers.get("X-Golf-Write-Key", "").encode()
                access = self.headers.get("OAI-Sites-Authorization")
                valid = hashlib.sha256(key).hexdigest() == expected and access in {
                    "Bearer first-access",
                    "Bearer fresh-access",
                }
                self.send_response(200 if valid else 403)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b"{}" if valid else b'{"error":"invalid write key"}')
                if valid and self.path == "/api/events":
                    if access == "Bearer first-access":
                        initial.set()
                    elif b"post-restart probe" in body:
                        probe.set()

            def log_message(self, *args):
                pass

        with ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
            tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            tls.load_cert_chain(cert, tls_key)
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                cli("site", "--record", "first", "--name", "first", "--url", f"https://localhost:{server.server_port}")
                self.assertEqual(connect(bearer_token="first-access")["write_key_sha256"], expected)
                self.assertTrue(initial.wait(15), "The Site did not accept the first connection")
                self.assertFalse((self.root / ".golf-private").exists())
                private = state_dir / "golf-site-credentials"
                (credential,) = (path for path in private.iterdir() if path.name != ".gitignore")
                saved_text = credential.read_text()
                saved_key = json.loads(saved_text)["key"]
                self.assertFalse("first-access" in saved_text or saved_key in descriptor.read_text())
                self.assertFalse(saved_key in json.dumps(first))
                self.stop_live()
                self.live = self.open_live(env)
                resumed = connect(bearer_token="fresh-access")
                self.assertEqual(resumed["write_key_source"], "reused")
                self.assertEqual(resumed["write_key_sha256"], expected)
                note = self.root / "note.json"
                note.write_text(json.dumps({"message": "post-restart probe"}))
                cli("live", "message", str(note))
                self.assertTrue(probe.wait(15), "The Site did not accept the post-restart probe")
            finally:
                server.shutdown()

    def test_title_on_an_open_thread_is_reported_by_message(self):
        note = self.root / "note.json"
        note.write_text(json.dumps({"message": "First", "title": "Original"}))
        opened, code, stderr = self.golf("live", "message", str(note))
        self.assertEqual(code, 0, (opened, stderr))
        self.assertEqual(opened, {"thread": 0, "note": False, "viewer_connected": False})
        note.write_text(json.dumps({"message": "Next", "title": "Replacement"}))
        reply, code, stderr = self.golf("live", "message", str(note))
        self.assertEqual(code, 0, (reply, stderr))
        self.assertEqual(reply["warnings"], ["the thread is already open; title ignored"])
        self.assertEqual(self.state()["threads"][0]["title"], "Original")

    def test_first_title_after_a_command_names_the_thread_on_the_page(self):
        outcome, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(outcome["live"]["thread"], 0)
        self.assertIn("golf live message", outcome["live"]["reminder"])
        self.assertIn("Commands", outcome["live"]["reminder"])
        self.assertEqual(self.state()["threads"][0]["title"], "Commands")
        note = self.root / "note.json"
        note.write_text(json.dumps({"message": "Checking the plate", "title": "Plate"}))
        reply, code, stderr = self.golf("live", "message", str(note))
        self.assertEqual(code, 0, stderr)
        self.assertEqual(reply, {"thread": 0, "note": True})
        thread = self.state()["threads"][0]
        self.assertEqual(thread["title"], "Plate")
        self.assertEqual(thread["activity"][0]["tool"], "build")
        self.assertEqual(thread["activity"][1]["arguments"]["message"], "Checking the plate")
        self.assertIn("thread_updated", [event.get("type") for event in self.progress()])
        note.write_text(json.dumps({"message": "Again", "title": "Ignored"}))
        reply, code, stderr = self.golf("live", "message", str(note))
        self.assertEqual(code, 0, stderr)
        self.assertEqual(reply["warnings"], ["the thread is already open; title ignored"])

    def test_close_reply_does_not_include_run_history(self):
        outcome, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        summary = self.root / "close.json"
        summary.write_text(json.dumps({"summary": "Done", "questions": [{"text": "Keep it?"}]}))
        reply, code, stderr = self.golf("live", "close", str(summary))
        self.assertEqual(code, 0, stderr)
        self.assertEqual(reply, {"thread": 0, "questions": [0], "viewer_connected": False, "warnings": []})
        self.assertEqual(self.state()["threads"][0]["activity"][0]["tool"], "build")

    def test_page_uses_the_root_url_and_keeps_existing_links(self):
        endpoint = self.endpoint()
        authority = f"127.0.0.1:{endpoint['port']}"
        self.assertEqual(self.opened["url"], f"http://{authority}/")
        self.assertEqual(self.opened["full_page_url"], f"http://{authority}/live.html")
        for path in ("/", "/live.html", f"/{endpoint['token']}/live.html"):
            with closing(http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=5)) as connection:
                connection.request("GET", path)
                response = connection.getresponse()
                self.assertEqual(response.status, 200, path)
                self.assertIn(b"stage.js" if path == "/" else b'src="live.js"', response.read())
        for path in ("/live.js", "/live.css", "/golf-feed.js", "/state"):
            with closing(http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=5)) as connection:
                connection.request("GET", path)
                response = connection.getresponse()
                self.assertEqual(response.status, 200, path)
                self.assertTrue(response.read(), path)
        for headers in ({"Host": "foreign.example"}, {"Origin": "http://foreign.example"}):
            with closing(http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=5)) as connection:
                connection.request("GET", "/state", headers=headers)
                response = connection.getresponse()
                self.assertEqual(response.status, 400)
                self.assertEqual(json.loads(response.read())["error"], "foreign origin")

    def test_page_and_event_stream_allow_the_blob_worker(self):
        endpoint = self.endpoint()
        connection = http.client.HTTPConnection("127.0.0.1", endpoint["port"], timeout=5)
        self.addCleanup(connection.close)
        connection.request("GET", f"/{endpoint['token']}/state")
        page = connection.getresponse()
        self.assertEqual(page.status, 200)
        header = page.getheader("Content-Security-Policy")
        self.assertIn("worker-src 'self' blob:", header)
        page.read()
        events = self.open_events(0)
        self.assertEqual(events.getheader("Content-Security-Policy"), header)
        events.close()

    def test_status_offers_calls_with_its_build_and_the_token_is_private(self):
        build = {"build": (DIST / "build-id").read_text().strip()}
        # The first status already offers calls, with the token written.
        self.assertEqual(self.opened["call"], build)
        _, (status,) = self.agent_status()
        self.assertEqual(status["call"], build)
        token = self.root / ".golf/live/live-call-token"
        self.assertEqual(stat.S_IMODE(token.stat().st_mode), 0o600)
        endpoint = json.loads((self.root / ".golf/live/live-endpoint.json").read_text())
        self.assertNotEqual(token.read_text().strip(), endpoint["token"])

    def test_failed_stop_hook_wait_appears_in_live_status(self):
        status, code, stderr = self.golf("live", "status", env=OWN)
        self.assertEqual(code, 0, stderr)
        self.assertNotIn("hook_error", status)
        self.proxy(wait=["wait_error", "wait_stop"])
        done = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "hook"],
            input=json.dumps({"session_id": "hook-test", "hook_event_name": "Stop"}),
            capture_output=True,
            text=True,
            timeout=90,
            env={**OWN, "GOLF_LIVE_HOOK_SECONDS": "60"},
        )
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""))
        recorded = self.root / ".golf/live/live-hook-error.json"
        self.assertEqual(stat.S_IMODE(recorded.stat().st_mode), 0o600)
        error = json.loads(recorded.read_text())
        self.assertEqual(error["error"], "the Stop hook wait request failed")
        status, code, stderr = self.golf("live", "status", env=OWN)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(status["hook_error"], error)
        done = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "hook"],
            input=json.dumps({"session_id": "hook-test", "hook_event_name": "Stop"}),
            capture_output=True,
            text=True,
            timeout=90,
            env={**OWN, "GOLF_LIVE_HOOK_SECONDS": "60"},
        )
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""))
        self.assertFalse(recorded.exists())
        status, code, stderr = self.golf("live", "status", env=OWN)
        self.assertEqual(code, 0, stderr)
        self.assertNotIn("hook_error", status)

    def test_status_is_published_whole_and_a_stale_file_does_not_claim_an_owner(self):
        path = self.root / ".golf/live/live-status.json"
        published = json.loads(path.read_text())
        self.assertEqual(published["format"], 1)
        self.assertEqual(
            published["routes"],
            {"tcp": self.endpoint()["port"], "unix": str(self.root / ".golf/live/live.sock"), "queue": True},
        )
        self.assertEqual(stat.S_IMODE(Path(published["routes"]["unix"]).stat().st_mode), 0o600)
        self.assertEqual(published["generation"], self.opened["generation"])
        self.assertEqual(published["page_access"], "local-only")
        self.assertEqual(published["worker"], True)
        self.assertFalse(path.with_name(".live-status.json.tmp").exists())
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        self.stop_live()
        path.write_text(json.dumps(published))
        status, code, stderr = self.golf("live", "status")
        self.assertEqual((code, status["running"]), (0, False), stderr)

    def test_file_queue_runs_status_message_and_local_cad_when_sockets_fail(self):
        path = self.root / ".golf/live/live-status.json"
        status = json.loads(path.read_text())
        status["routes"]["unix"] = str(self.root / ".golf/live/absent.sock")
        status["routes"]["tcp"] = 1
        path.write_text(json.dumps(status))
        (self.root / ".golf/live/live-call-token").unlink()
        try:
            reply, code, stderr = self.golf("live", "status")
            self.assertEqual((code, reply["route_used"]), (0, "queue"), stderr)
            self.assertEqual(len(reply["route_failures"]), 2)
            self.assertIn("live-call-token is missing", str(reply["route_failures"]))
            done = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "message"],
                input=json.dumps({"message": "Via queue"}),
                capture_output=True,
                text=True,
                timeout=60,
                env=OWN,
            )
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIn("Via queue", json.dumps(self.state()))
            result, code, stderr = self.golf("build", env=HELD)
            self.assertEqual(code, 0, stderr)
            self.assertNotIn("live_warning", result)
            self.assertEqual(result["route_used"], "queue")
            self.assertIn("build", self.activity())
        finally:
            path.write_text(
                json.dumps(
                    {
                        **status,
                        "routes": {
                            **status["routes"],
                            "unix": str(self.root / ".golf/live/live.sock"),
                            "tcp": self.endpoint()["port"],
                        },
                    }
                )
            )

    def test_queue_busy_reports_error_without_resend(self):
        status_path = self.root / ".golf/live/live-status.json"
        status = json.loads(status_path.read_text())
        _, (status_reply,) = self.agent_status()
        status_path.write_text(json.dumps({**status, "routes": {"tcp": None, "unix": None, "queue": True}}))
        queued, code, stderr = self.golf("live", "status")
        self.assertEqual((code, queued["route_used"]), (0, "queue"), stderr)
        folder = self.root / ".golf/live/live-queue"
        folder.rename(folder.with_name("old-live-queue"))
        folder.mkdir(mode=0o700)
        seen = []
        stop = threading.Event()
        busy_status = threading.Event()
        busy_status.set()

        def answer():
            while not stop.is_set():
                for path in folder.glob("req-*.json"):
                    record = json.loads(path.read_text())
                    kind = record["body"]["request"]
                    seen.append(kind)
                    accepted = kind == "status" and not busy_status.is_set()
                    result = status_reply if accepted else {"error": "queue busy", "kind": "busy"}
                    reply = {key: record[key] for key in ("generation", "id", "deadline")}
                    reply.update(ok=accepted, result=result)
                    response = folder / f"resp-{record['id']}.json"
                    temporary = folder / f".{response.name}.tmp"
                    temporary.write_text(json.dumps(reply))
                    temporary.chmod(0o600)
                    path.unlink(missing_ok=True)
                    temporary.rename(response)
                time.sleep(0.01)

        worker = threading.Thread(target=answer, daemon=True)
        worker.start()
        try:
            note = self.root / "note.json"
            note.write_text(json.dumps({"message": "Not queued"}))
            done = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "message", str(note)],
                capture_output=True,
                text=True,
                timeout=60,
                env=HELD,
            )
            self.assertEqual(done.returncode, 1, done.stderr)
            self.assertEqual(done.stderr, "golf: queue busy\n")
            self.assertEqual(seen.count("message"), 0)
            busy_status.clear()
            done = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "message", str(note)],
                capture_output=True,
                text=True,
                timeout=60,
                env=HELD,
            )
            self.assertEqual(done.stderr, "golf: queue busy\n")
            self.assertEqual(seen.count("message"), 1)
            self.assertNotIn("Not queued", json.dumps(self.state()))
            result, code, stderr = self.golf("build")
            self.assertEqual(code, 0, stderr)
            self.assert_saved_model(result)
            self.assertIn("queue busy", result["live_warning"])
            self.assertEqual(seen.count("begin"), 1)
        finally:
            stop.set()
            worker.join(timeout=5)
            status_path.write_text(json.dumps(status))

    def test_build_reports_its_saved_model_over_tcp(self):
        proxy = self.proxy(tcp=True)
        status, code, stderr = self.golf("live", "status")
        self.assertEqual((code, status["route_used"]), (0, "tcp"), stderr)
        built, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.assert_saved_model(built)
        self.assertEqual(proxy.seen.count("begin"), 1)
        self.assertEqual(proxy.seen.count("finish"), 1)
        self.assertNotIn("live_warning", built)
        self.assert_build_activity(built)

    def test_stop_hook_reconnects_after_live_process_restart(self):
        self.stop_live()
        claude = self.root / "claude.sh"
        claude.write_text("#!/bin/sh\necho '2.1.325 (Claude Code)'\n")
        claude.chmod(0o755)
        session = "restarted-hook"
        env = environment(
            CLAUDE_CODE_SESSION_ID=session, CLAUDE_CODE_ENTRYPOINT="cli", CLAUDE_CODE_EXECPATH=str(claude)
        )
        installed, code, stderr = self.golf("live", "hook", "--install", env=env)
        self.assertEqual(code, 0, (installed, stderr))
        self.live = self.open_live(env)
        hook = subprocess.Popen(
            [GOLF, "live", "hook", "--project", str(self.root)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=environment(GOLF_LIVE_HOOK_SECONDS="60"),
        )
        try:
            hook.stdin.write(json.dumps({"session_id": session, "hook_event_name": "Stop"}))
            hook.stdin.close()
            until = time.monotonic() + 30
            while time.monotonic() < until and self.state()["agent"]["hook_waits"] == 0:
                self.assertIsNone(hook.poll(), "hook exited before waiting")
                time.sleep(0.05)
            self.assertGreater(self.state()["agent"]["hook_waits"], 0)
            old_token = (self.root / ".golf/live/live-call-token").read_text()
            self.stop_live()
            # Keep the replacement server reachable during its Claude version check, before it attaches the session.
            claude.write_text("#!/bin/sh\nsleep 1\necho '2.1.325 (Claude Code)'\n")
            self.live = self.open_live(env)
            self.assertNotEqual((self.root / ".golf/live/live-call-token").read_text(), old_token)
            until = time.monotonic() + 30
            while time.monotonic() < until and self.state()["agent"]["hook_waits"] == 0:
                self.assertIsNone(hook.poll(), "hook exited after restart")
                time.sleep(0.05)
            self.assertGreater(self.state()["agent"]["hook_waits"], 0)
            self.event({"action": "message", "text": "After restart"})
            hook.wait(timeout=30)
            self.assertEqual(hook.returncode, 2, hook.stderr.read())
            self.assertNotIn("hook_error", self.golf("live", "status", env=env)[0])
        finally:
            if hook.poll() is None:
                hook.kill()
                hook.wait(timeout=10)
            hook.stdout.close()
            hook.stderr.close()

    def test_stop_hook_wait_delivers_page_event_over_file_queue(self):
        self.stop_live()
        claude = self.root / "claude.sh"
        claude.write_text("#!/bin/sh\necho '2.1.325 (Claude Code)'\n")
        claude.chmod(0o755)
        session = "queue-hook-test"
        env = environment(
            CLAUDE_CODE_SESSION_ID=session,
            CLAUDE_CODE_ENTRYPOINT="cli",
            CLAUDE_CODE_EXECPATH=str(claude),
        )
        installed, code, stderr = self.golf("live", "hook", "--install", env=env)
        self.assertEqual(code, 0, (installed, stderr))
        self.live = self.open_live(env)
        self.assertEqual(self.opened["agent"]["route"], "claude-hook", self.opened)
        path = self.root / ".golf/live/live-status.json"
        published = json.loads(path.read_text())
        path.write_text(json.dumps({**published, "routes": {"tcp": None, "unix": None, "queue": True}}))
        hook = subprocess.Popen(
            [GOLF, "live", "hook", "--project", str(self.root)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=environment(GOLF_LIVE_HOOK_SECONDS="60"),
        )
        try:
            hook.stdin.write(json.dumps({"session_id": session, "hook_event_name": "Stop"}))
            hook.stdin.close()
            until = time.monotonic() + 60
            while time.monotonic() < until and self.state()["agent"]["hook_waits"] == 0:
                self.assertIsNone(hook.poll(), "the hook exited before waiting")
                time.sleep(0.05)
            self.assertGreater(self.state()["agent"]["hook_waits"], 0, "hook did not wait over the queue")
            status, lines = self.agent(
                {"action": "message", "text": "From the queue"},
                {"Origin": f"http://127.0.0.1:{self.endpoint()['port']}"},
                "event",
                tcp=True,
            )
            self.assertEqual(status, 200, lines)
            hook.wait(timeout=90)
            woken = hook.stderr.read()
            self.assertEqual(hook.returncode, 2, woken)
            events = [json.loads(line) for line in woken.splitlines()[1:]]
            self.assertIn(("message", "From the queue"), [(e["kind"], e["text"]) for e in events])
        finally:
            if hook.poll() is None:
                hook.kill()
                hook.wait(timeout=10)
            hook.stdout.close()
            hook.stderr.close()
            path.write_text(json.dumps(published))

    def test_unreachable_unix_route_uses_tcp_and_reports_why(self):
        path = self.root / ".golf/live/live-status.json"
        status = json.loads(path.read_text())
        status["routes"]["unix"] = str(self.root / ".golf/live/absent.sock")
        path.write_text(json.dumps(status))
        try:
            reply, code, stderr = self.golf("live", "status")
            self.assertEqual((code, reply["route_used"]), (0, "tcp"), stderr)
            self.assertTrue(reply["route_failures"][0].startswith("unix "), reply)
            self.assertIn("absent.sock", reply["route_failures"][0])
        finally:
            status["routes"]["unix"] = str(self.root / ".golf/live/live.sock")
            path.write_text(json.dumps(status))

    def test_unix_capacity_uses_next_route(self):
        proxy = self.proxy(status=["busy"] * 8)
        reply, code, stderr = self.golf("live", "status")
        self.assertEqual((code, reply["route_used"]), (0, "tcp"), stderr)
        self.assertIn("request line capacity reached", reply["route_failures"][0])
        result, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.assert_saved_model(result)
        self.assertEqual(result["route_used"], "tcp")
        self.assertIn("status", proxy.seen)

    def test_tcp_capacity_reports_error_without_resend(self):
        proxy = self.proxy(tcp=True, message=["busy", "busy_agent"])
        note = self.root / "note.json"
        note.write_text(json.dumps({"message": "Not accepted"}))
        for reason in ("request line capacity reached", "agent capacity reached"):
            with self.subTest(reason=reason):
                done = subprocess.run(
                    [GOLF, "--project", str(self.root), "live", "message", str(note)],
                    capture_output=True,
                    text=True,
                    timeout=60,
                    env=HELD,
                )
                self.assertEqual(done.returncode, 1, done.stderr)
                self.assertEqual(done.stderr, f"golf: {reason}\n")
                self.assertEqual(proxy.seen.count("message"), 1 if reason.startswith("request") else 2)
                self.assertNotIn("Not accepted", json.dumps(self.state()))

    def test_busy_tcp_route_reports_the_capacity_reason(self):
        proxy = self.proxy(tcp=True, status=["busy"] * 4)
        done = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "message", "-"],
            input=json.dumps({"message": "Cannot route"}),
            capture_output=True,
            text=True,
            timeout=60,
            env=HELD,
        )
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("request line capacity reached", done.stderr)
        self.assertNotIn("Cannot route", json.dumps(self.state()))
        self.assertEqual(proxy.seen.count("message"), 0)

    @unittest.skipIf(os.geteuid() == 0, "root ignores folder permissions, so the socket cannot be denied")
    def test_unix_permission_denied_uses_tcp(self):
        blocked = self.root / "blocked"
        blocked.mkdir(mode=0o700)
        path = self.root / ".golf/live/live-status.json"
        status = json.loads(path.read_text())
        status["routes"]["unix"] = str(blocked / "live.sock")
        path.write_text(json.dumps(status))
        blocked.chmod(0)
        try:
            reply, code, stderr = self.golf("live", "status")
            self.assertEqual((code, reply["route_used"]), (0, "tcp"), stderr)
            self.assertIn("Permission denied", reply["route_failures"][0])
        finally:
            blocked.chmod(0o700)
            status["routes"]["unix"] = str(self.root / ".golf/live/live.sock")
            path.write_text(json.dumps(status))

    def test_tcp_refuses_held_call_even_with_its_token(self):
        status, lines = self.agent(self.call_body(), tcp=True)
        self.assertEqual((status, lines[0]["kind"]), (400, "refused"))
        self.assertIn("Unix peer", lines[0]["error"])
        self.assertFalse(list((self.root / "build").rglob("manifest.json")))

    def test_an_old_client_endpoint_still_works_without_route_status(self):
        (self.root / ".golf/live/live-status.json").unlink()
        reply, code, stderr = self.golf("live", "status")
        self.assertEqual((code, reply["running"], reply["generation"]), (0, True, self.opened["generation"]), stderr)

    def test_a_different_generation_is_not_accepted(self):
        path = self.root / ".golf/live/live-status.json"
        status = json.loads(path.read_text())
        path.write_text(json.dumps({**status, "generation": "0" * 32}))
        done = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "status"], env=HELD, capture_output=True, text=True, timeout=30
        )
        self.assertEqual(done.returncode, 1)
        self.assertIn("stale route status", done.stderr)
        path.write_text(json.dumps(status))
        reply, code, stderr = self.golf("live", "status")
        self.assertEqual((code, reply["generation"]), (0, status["generation"]), stderr)

    def test_missing_page_files_leave_a_command_route_running(self):
        self.stop_live()
        binary = self.root / "bin" / "golf-live"
        binary.parent.mkdir()
        shutil.copy2(GOLF, binary)
        shutil.copy2(DIST / "build-id", self.root / "build-id")
        live = subprocess.Popen(
            [str(binary), "--project", str(self.root), "live", "open"],
            env=environment(GOLF_LIVE_ASSETS=str(self.root / "absent")),
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            start_new_session=True,
        )
        self.live = live
        opened = self.read_status(live)
        self.assertIsNone(opened["url"])
        self.assertEqual(opened["page_access"], "unavailable")
        self.assertIn("missing", opened["page_error"])
        status, code, stderr = self.golf("live", "status", env=OWN)
        self.assertEqual(
            (code, status["running"], status["command_routes"], status["url"]),
            (0, True, opened["command_routes"], None),
            stderr,
        )
        self.assertEqual(status["generation"], opened["generation"])
        route_status = self.root / ".golf/live/live-status.json"
        published = json.loads(route_status.read_text())
        route_status.write_text(json.dumps({**published, "routes": {"tcp": None, "unix": None, "queue": True}}))
        try:
            message = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "message"],
                input=json.dumps({"message": "No page, queue works"}),
                capture_output=True,
                text=True,
                timeout=60,
                env=OWN,
            )
            self.assertEqual(message.returncode, 0, message.stderr)
            result, code, stderr = self.golf("build", env=OWN)
            self.assertEqual((code, result["route_used"]), (0, "queue"), stderr)
            closed = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "close"],
                input=json.dumps({"summary": "Recorded without a page"}),
                capture_output=True,
                text=True,
                timeout=60,
                env=OWN,
            )
            self.assertEqual(closed.returncode, 0, closed.stderr)
            threads = self.state()["threads"]
            self.assertEqual(threads[-1]["message"], "No page, queue works")
            self.assertEqual(threads[-1]["activity"][0]["tool"], "build")
            self.assertEqual(threads[-1]["summary"], "Recorded without a page")
        finally:
            route_status.write_text(json.dumps(published))
        stopped, code, stderr = self.golf("live", "stop", env=OWN)
        self.assertEqual((code, stopped["stopped"]), (0, True), stderr)

    def test_open_without_tcp_serves_queue_and_check_separates_transport_page_and_wake(self):
        self.stop_live()
        self.live = subprocess.Popen(
            [GOLF, "--project", str(self.root), "live", "open"],
            env=environment(GOLF_LIVE_TEST_NO_TCP="1"),
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            start_new_session=True,
        )
        opened = self.read_status(self.live)
        self.assertIsNone(opened["url"])
        self.assertEqual(opened["page_access"], "unavailable")
        self.assertIsNone(opened["command_routes"]["tcp"])
        self.assertTrue(opened["command_routes"]["queue"])
        path = self.root / ".golf/live/live-status.json"
        status = json.loads(path.read_text())
        status["routes"]["unix"] = None
        path.write_text(json.dumps(status))
        reply, code, stderr = self.golf("live", "status", env=OWN)
        self.assertEqual((code, reply["route_used"], reply["page_access"]), (0, "queue", "unavailable"), stderr)
        checked, _, _ = self.golf("live", "check", env=OWN)
        self.assertEqual(checked["command_transport"], "reached")
        self.assertEqual(checked["page_access"], "unavailable")
        self.assertIn("wake", checked)
        result, code, stderr = self.golf("build", env=OWN)
        self.assertEqual((code, result["route_used"]), (0, "queue"), stderr)

    def test_check_fails_if_the_lock_is_held_but_all_command_routes_fail(self):
        path = self.root / ".golf/live/live-status.json"
        status = json.loads(path.read_text())
        status["routes"] = {"tcp": 1, "unix": str(self.root / "absent.sock"), "queue": True}
        status["generation"] = "0" * 32
        path.write_text(json.dumps(status))
        checked, code, stderr = self.golf("live", "check", env=OWN)
        self.assertEqual(code, 1, stderr)
        self.assertFalse(checked["ok"])
        self.assertEqual(checked["command_transport"], "unreachable")
        self.assertIn("unix", checked["missing"][0])
        self.assertIn("tcp", checked["missing"][0])
        self.assertIn("queue", checked["missing"][0])
        self.assertEqual(len(checked["found"]["route_failures"]), 3)

    def test_other_project_start_folder_reports_where_the_hook_goes(self):
        other = self.root.parent / (self.root.name + "-other")
        other.mkdir()
        self.addCleanup(shutil.rmtree, other, ignore_errors=True)
        claude = subprocess.Popen(["sleep", "600"], cwd=other)
        self.addCleanup(claude.wait)
        self.addCleanup(claude.kill)
        env = environment(CLAUDE_PID=str(claude.pid), CLAUDE_CODE_SESSION_ID="nested")
        checked, _, _ = self.golf("live", "check", env=env)
        self.assertEqual(checked["found"]["hook_settings"], str(other / ".claude/settings.local.json"))
        self.assertIn("outside this golf project", json.dumps(checked["warnings"]))
        self.stop_live()
        self.live = self.open_live(env)
        status, code, stderr = self.golf("live", "status", env=env)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(status["hook_settings"], str(other / ".claude/settings.local.json"))
        self.assertIn("outside this golf project", status["hook_note"])

    def test_private_network_open_uses_shared_command_route(self):
        if subprocess.run(["unshare", "-rn", "true"], capture_output=True).returncode != 0:
            self.skipTest("unshare -rn is unavailable")
        self.stop_live()
        self.live = subprocess.Popen(
            ["unshare", "-rn", GOLF, "--project", str(self.root), "live", "open"],
            env=environment(CLAUDE_PID=str(os.getpid()), CLAUDE_CODE_REMOTE="true", CLAUDE_CODE_SESSION_ID="cloud"),
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            start_new_session=True,
        )
        opened = self.read_status(self.live)
        self.assertEqual(opened["page_access"], "local-only")
        self.assertIn("do not share this loopback page", opened["next"])
        status = subprocess.run(
            ["unshare", "-rn", GOLF, "--project", str(self.root), "live", "status"],
            env=OWN,
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(status.returncode, 0, status.stderr)
        self.assertTrue(json.loads(status.stdout)["running"])

    def test_inspect_reads_saved_geometry_after_live_restart(self):
        self.write(
            "plate.py",
            "from golf_py import Part\ndef build():\n    p = Part.cuboid(2, 3, 4)\n    p.set_name('plate')\n    return p\n",
        )
        built, code, stderr = self.golf("build", "plate.py:build", "--out", "build/plate")
        self.assertEqual(code, 0, stderr)
        (self.root / "plate.py").unlink()
        self.stop_live()
        self.live = self.open_live(HELD)
        inspected, code, stderr = self.golf("inspect", "plate", "--model", "build/plate", "--summary")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(inspected["model_fingerprint"], built["fingerprint"])

        self.assertIn("live", inspected, inspected)
        thread = self.state()["threads"][inspected["live"]["thread"]]
        entry = thread["activity"][-1]
        self.assertEqual(entry["tool"], "inspect", thread)
        self.assertEqual(
            entry["result"],
            {
                "artifact": built["artifact"],
                "model_fingerprint": built["fingerprint"],
            },
        )
        self.assertNotIn("entities", entry["result"])

    def test_export_shares_the_model_identity_and_keeps_the_output_path_local(self):
        built, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        output = self.root / "private export" / "plate.step"
        exported, code, stderr = self.golf("export", "step", "--model", built["model"], "--out", str(output))
        self.assertEqual(code, 0, stderr)
        self.assertTrue(output.is_file())
        entry = self.state()["threads"][exported["live"]["thread"]]["activity"][-1]
        self.assertEqual(entry["tool"], "export")
        self.assertEqual(entry["result"], {"artifact": built["artifact"], "fingerprint": built["fingerprint"]})
        self.assertEqual(entry["arguments"]["format"], "step")
        self.assertNotIn(str(output), json.dumps(entry))

    def test_render_names_the_saved_model_and_records_missing_inputs(self):
        original, code, stderr = self.golf("build", "--out", "build/original")
        self.assertEqual(code, 0, stderr)
        changed, code, stderr = self.golf("build", "--param", "height=5", "--out", "build/changed")
        self.assertEqual(code, 0, stderr)
        self.assertNotEqual(original["fingerprint"], changed["fingerprint"])
        rendered, code, stderr = self.golf("render", "--cpu-fallback", "--model", "build/original", "--size", "64x64")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(rendered["model_fingerprint"], original["fingerprint"])
        self.assertTrue(all(Path(path).is_file() for path in rendered["paths"].values()))
        missing = subprocess.run(
            [GOLF, "--project", str(self.root), "render", "--model", "build/absent"],
            env=HELD,
            text=True,
            capture_output=True,
            timeout=60,
        )
        self.assertNotEqual(missing.returncode, 0)
        renders = [a for t in self.state()["threads"] for a in t["activity"] if a["tool"] == "render"]
        self.assertEqual([a["error"] for a in renders], [False, True])
        self.assertEqual(
            renders[0]["result"],
            {
                "artifact": original["artifact"],
                "model_fingerprint": original["fingerprint"],
                "resolved_render": rendered["resolved_render"],
            },
        )
        self.assertNotIn("model_fingerprint", renders[1]["result"])

    def test_an_owner_that_exits_while_the_caller_reconnects_keeps_the_page_until_it_has_the_outcome(self):
        claude = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: claude.poll() is None and claude.kill())
        env = {**HELD, "CLAUDE_PID": str(claude.pid)}
        self.stop_live()
        self.live = self.open_live(env)
        # The caller's connection ends once the call is accepted, and its lookup comes 2.5 s
        # later: the comparison ends meanwhile with no caller to give its outcome to.
        proxy = self.proxy(call=["accepted"], lookup=["delay"])
        run = self.start(*self.comparison_args(), env=env)
        self.assertTrue(proxy.broke.wait(60), "the call was not accepted")
        claude.kill()
        claude.wait()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        self.assertEqual(json.loads(out)["worker"], "held")
        self.assertEqual(proxy.seen.count("lookup"), 1)
        self.wait_until_stopped(15)

    def test_a_page_of_an_older_golf_is_refused_and_commands_run_locally(self):
        self.proxy(released=True)
        done = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "status"], env=HELD, capture_output=True, text=True, timeout=60
        )
        self.assertEqual(done.returncode, 1, done.stdout)
        self.assertIn("unknown field", done.stderr)
        opened = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "open"],
            env=HELD,
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(opened.returncode, 1, opened.stdout)
        self.assertIn("unknown field", opened.stderr)
        ran, code, stderr = self.golf("build")
        self.assertEqual(code, 0, ran)
        self.assert_saved_model(ran)
        self.assertIn("unknown field", ran["live_warning"])
        self.assertEqual(self.activity(), [])

    def test_unix_commands_work_without_the_tcp_agent_token(self):
        (self.root / ".golf/live/live-call-token").unlink()
        status, code, error = self.golf("live", "status")
        self.assertEqual((code, status["route_used"]), (0, "unix"), error)
        stopped, code, error = self.golf("live", "stop", "--force")
        self.assertEqual(code, 0, (stopped, error))

    def test_a_wrong_token_and_a_browser_are_refused(self):
        endpoint = self.endpoint()
        call = {
            "request": "call",
            "token": endpoint["token"],
            "id": "0123456789abcdef",
            "tool": "compare_assemblies",
            "arguments": {},
            "session": None,
            "settings": {},
            "environment": {},
            "build": None,
        }
        wrong = "the call token is not this live process's"
        # The legacy endpoint token, and another one, cannot authenticate a held call.
        for token in (endpoint["token"], "0" * 32):
            status, lines = self.agent({**call, "token": token})
            self.assertEqual((status, lines[0]["error"]), (400, wrong))
        status, lines = self.agent({"request": "lookup", "token": endpoint["token"], "id": call["id"]})
        self.assertEqual((status, lines[0]["error"]), (400, wrong))
        # A browser sends its page's origin, so it cannot call even with the token.
        token = (self.root / ".golf/live/live-call-token").read_text().strip()
        origin = {"Origin": f"http://127.0.0.1:{endpoint['port']}"}
        for body in ({**call, "token": token}, {"request": "lookup", "token": token, "id": call["id"]}):
            status, lines = self.agent(body, origin)
            self.assertEqual((status, lines[0]["error"]), (400, "foreign origin"))
        self.assertFalse(list((self.root / "build").rglob("manifest.json")))
        self.assertEqual(self.activity(), [])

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

    def test_saved_model_and_retired_commands_do_not_start_a_live_worker(self):
        commands = (
            "run",
            "test",
            "recover",
            "build",
            "analyse",
            "inspect",
            "features",
            "validate",
            "contacts",
            "render",
            "export",
        )
        for number, tool in enumerate(commands):
            with self.subTest(tool=tool):
                status, lines = self.agent(self.call_body(id=f"{number:016x}", tool=tool))
                self.assertEqual(status, 200)
                self.assertEqual([line.get("refused") for line in lines], ["tool"])
        self.assertEqual(self.activity(), [])

    def test_a_call_id_refused_before_registration_is_an_explicit_refusal(self):
        status, lines = self.agent(self.call_body(id="abcd"))
        self.assertEqual((status, lines[0]["kind"], lines[0]["id_in_use"]), (400, "refused", None))
        status, lines = self.agent(self.call_body())
        self.assertEqual((status, lines[0]["refused"]), (200, "settings"))
        status, lines = self.agent(self.call_body())
        self.assertEqual((status, lines[0]["kind"], lines[0]["id_in_use"]), (400, "refused", "0123456789abcdef"))
        # A call that says another build is refused as one.
        status, lines = self.agent(self.call_body(id="1123456789abcdef", build=OTHER_BUILD))
        self.assertEqual((status, lines[0]["refused"]), (200, "build"))

    def test_a_command_whose_id_is_in_use_does_not_run(self):
        status, lines = self.agent(self.call_body(id=Proxy.CLASH))
        self.assertEqual((status, lines[0]["refused"]), (200, "settings"))
        self.proxy(call=["id"])
        ran, code, _ = self.golf(*self.comparison_args())
        self.assertEqual((code, ran["error"]["kind"]), (1, "bad_request"), ran)
        self.assertIn(f"another call with the id {Proxy.CLASH}", ran["error"]["message"])
        self.assertEqual(self.activity(), [])
        self.assertFalse(list((self.root / "build").rglob("manifest.json")))

    def test_an_error_reply_to_a_lookup_is_asked_again(self):
        proxy = self.proxy(call=["accepted"], lookup=["error"])
        self.assert_one_held_comparison()
        self.assertEqual(proxy.seen.count("lookup"), 2)

    def test_a_stalled_lookup_ends_within_the_reconnect_window(self):
        self.proxy(call=["accepted"], lookup=["stall"] * 10)
        began = time.monotonic()
        ran, code, _ = self.golf(*self.comparison_args())
        self.assertEqual((code, ran["error"]["kind"]), (1, "outcome_unknown"), ran)
        self.assertLess(time.monotonic() - began, 10)

    def test_stale_runtime_refuses_commands_and_open_replaces_the_server(self):
        binary = self.other_cli_build()
        for env in (HELD, OWN):
            result, code, _ = self.golf(*self.comparison_args(), golf=binary, env=env)
            self.assertEqual(code, 1)
            self.assertIn("golf live open", result["error"]["message"])
        self.assert_comparison_activity(0)
        previous = self.live
        generation = self.opened["generation"]
        self.live = self.open_live({**HELD, "GOLF_LIVE_ASSETS": str(DIST / "live")}, golf=binary)
        previous.wait(timeout=10)
        previous.stdout.close()
        self.assertNotEqual(self.opened["generation"], generation)
        self.assertEqual(self.opened["build"], OTHER_BUILD)

    def other_cli_build(self):
        other = self.root / "other"
        (other / "bin").mkdir(parents=True)
        binary = other / "bin/golf-live"
        shutil.copy(GOLF, binary)
        (other / "build-id").write_text(OTHER_BUILD + "\n")
        return str(binary)

    def assert_comparison_activity(self, count):
        entries = [a for thread in self.state()["threads"] for a in thread["activity"] if a["tool"] != "note"]
        self.assertEqual([(a["tool"], a["error"]) for a in entries], [("compare_assemblies", False)] * count)

    def test_a_caller_without_claude_pid_reports_its_build(self):
        ran, code, stderr = self.golf("build", env=OWN)
        self.assertEqual(code, 0, ran)
        self.assert_saved_model(ran)
        self.assertNotIn("worker_warning", ran)
        self.assert_build_activity(ran)

    def test_a_live_process_in_a_sandbox_offers_no_calls(self):
        self.stop_live()
        (self.root / ".golf/live/live-call-token").unlink()
        self.live = self.open_live(OWN)
        _, (status,) = self.agent_status()
        self.assertEqual(status["call"], None)
        self.assertEqual(status["build"], (DIST / "build-id").read_text().strip())
        ran, code, _ = self.golf("build")
        self.assertEqual(code, 0, ran)
        self.assert_saved_model(ran)
        self.assertNotIn("build_warning", ran)
        self.assertNotIn("worker_reason", ran)
        self.assert_build_activity(ran)

    def test_two_opens_at_once_leave_the_serving_ones_token_and_start_one_worker(self):
        self.stop_live()
        (self.root / ".golf/live/live-call-token").unlink()
        env, folder = self.wrapper("GOLF_TEST_LAUNCHES")
        opens = [
            subprocess.Popen(
                [GOLF, "--project", str(self.root), "live", "open"],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                start_new_session=True,
            )
            for _ in range(2)
        ]
        statuses = [self.read_status(live) for live in opens]
        self.assertEqual(sorted(bool(s.get("already_running")) for s in statuses), [False, True])
        self.live = next(live for live, s in zip(opens, statuses) if not s.get("already_running"))
        loser = next(live for live in opens if live is not self.live)
        loser.wait(timeout=30)
        loser.stdout.close()
        launches = folder / "golf_test_launches"
        deadline = time.monotonic() + 60
        while not launches.exists():
            self.assertLess(time.monotonic(), deadline, "no worker started")
            time.sleep(0.05)
        args = self.comparison_args()
        compared, code, stderr = self.golf(*args, env=env)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(compared["worker"], "held")
        self.assertEqual(launches.read_text().splitlines(), ["start"])

    def test_export_uses_a_stable_default_and_preserves_separately_named_files(self):
        built, code, stderr = self.golf("build", "--out", "build/base")
        self.assertEqual(code, 0, stderr)
        first, code, stderr = self.golf("export", "transfer", "--model", built["model"])
        self.assertEqual(code, 0, stderr)
        first_path = Path(first["file"])
        geometry = first_path.read_bytes()
        self.assertEqual(first_path, self.root / "build/exports/base.golf-transfer")
        requested = self.root / "build/exports/baseline.golf-transfer"
        second, code, stderr = self.golf(
            "export", "transfer", "--model", built["model"], "--out", str(requested), env=OWN
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(Path(second["file"]), requested)
        changed, code, stderr = self.golf("build", "--param", "height=5", "--out", "build/base")
        self.assertEqual(code, 0, stderr)
        update, code, stderr = self.golf("export", "transfer", "--model", changed["model"])
        self.assertEqual(code, 0, stderr)
        self.assertEqual(Path(update["file"]), first_path)
        self.assertNotEqual(first_path.read_bytes(), geometry)
        self.assertEqual(requested.read_bytes(), geometry)

    def test_build_and_export_while_the_held_worker_compares_other_files(self):
        args, env, gate = self.gated_comparison()
        compare = self.start(*args, env=env)
        self.wait_for(gate / "started", compare)
        try:
            original, code, err = self.golf("build", "--out", "build/base")
            self.assertEqual(code, 0, err)
            changed, code, err = self.golf("build", "--param", "height=7", "--out", "build/changed")
            self.assertEqual(code, 0, err)
            exported, code, err = self.golf("export", "step", "--model", original["model"])
            self.assertEqual(code, 0, err)
            self.assertEqual(exported["fingerprint"], original["fingerprint"])
            self.assertNotEqual(original["fingerprint"], changed["fingerprint"])
            self.assertIsNone(compare.poll())
        finally:
            (gate / "release").touch()
        out, err = compare.communicate(timeout=60)
        self.assertEqual(compare.returncode, 0, err)
        self.assertEqual(json.loads(out)["worker"], "held")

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

    def test_a_quiet_90_second_phase_keeps_the_call(self):
        args, env, gate = self.gated_comparison()
        proxy = self.proxy()
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        try:
            time.sleep(90)
            self.assertIsNone(run.poll())
        finally:
            (gate / "release").touch()
        out, err = run.communicate(timeout=60)
        self.assertEqual(run.returncode, 0, err)
        self.assert_recorded_outcome(json.loads(out))
        self.assertEqual([proxy.seen.count(k) for k in ("call", "lookup", "begin")], [1, 0, 0])

    def gated_comparison(self):
        env, folder = self.wrapper()
        env["GOLF_TEST_COMPARE_GATE"] = str(folder)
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
        activities = [a for t in self.state()["threads"] for a in t["activity"] if a["tool"] == "compare_assemblies"]
        self.assertEqual(len(activities), 1)
        self.assertFalse(activities[0]["error"])
        self.assertIsNotNone(activities[0]["finished"])

    def test_a_lost_first_reply_is_followed_by_the_calls_id(self):
        proxy = self.proxy(call=["reply"])
        self.assert_one_held_comparison()
        self.assertEqual(proxy.seen.count("lookup"), 1)

    def test_an_error_reply_the_live_process_did_not_send_is_followed_by_the_calls_id(self):
        proxy = self.proxy(call=["error"])
        self.assert_one_held_comparison()
        self.assertEqual(proxy.seen.count("lookup"), 1)

    def test_a_lost_lookup_reply_is_asked_for_again(self):
        proxy = self.proxy(call=["accepted"], lookup=["reply"])
        self.assert_one_held_comparison()
        self.assertEqual(proxy.seen.count("lookup"), 2)

    def test_a_reply_lost_after_acceptance_is_read_again(self):
        proxy = self.proxy(call=["accepted"])
        self.assert_one_held_comparison()
        self.assertEqual(proxy.seen.count("lookup"), 1)

    def test_a_completed_comparison_with_a_lost_reply_is_read_again(self):
        proxy = self.proxy(call=["outcome"])
        self.assert_one_held_comparison()
        self.assertEqual(proxy.seen.count("lookup"), 1)

    def test_a_message_whose_reply_is_lost_is_resent_and_shown_once(self):
        proxy = self.proxy(message=["reply"])
        note = self.root / "note.json"
        note.write_text(json.dumps({"message": "Sent once"}))
        reply, code, stderr = self.golf("live", "message", str(note))
        self.assertEqual(code, 0, (reply, stderr))
        self.assertEqual(proxy.seen.count("message"), 2)
        self.assertEqual(json.dumps(self.state()).count("Sent once"), 1, self.state())

    def test_a_reconnect_within_five_seconds_keeps_the_call(self):
        args, env, gate = self.gated_comparison()
        proxy = self.proxy(call=["accepted"], lookup=["delay"])
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        # The lookup reaches the live process 2.5 seconds after the connection broke.
        time.sleep(Proxy.DELAY + 2)
        (gate / "release").touch()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        self.assert_recorded_outcome(json.loads(out))
        self.assertEqual(proxy.seen.count("lookup"), 1)

    def test_a_caller_gone_for_five_seconds_cancels_the_call_and_keeps_what_was_saved(self):
        args, env, gate = self.gated_comparison()
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        run.kill()
        run.communicate()
        deadline = time.monotonic() + 30
        while True:
            entries = [a for t in self.state()["threads"] for a in t["activity"]]
            if entries and entries[0]["finished"]:
                break
            self.assertLess(time.monotonic(), deadline, "the call was not cancelled")
            time.sleep(0.2)
        self.assertEqual(len(entries), 1)
        self.assertEqual(entries[0]["tool"], "compare_assemblies")
        self.assertTrue(entries[0]["error"])
        self.assertEqual(entries[0]["result"]["error"]["kind"], "cancelled")
        self.assertFalse(list((self.root / "build").rglob("manifest.json")))

    def test_a_live_process_that_stops_leaves_the_outcome_unknown(self):
        args, env, gate = self.gated_comparison()
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        os.killpg(self.live.pid, signal.SIGKILL)
        out, err = run.communicate(timeout=60)
        self.assertEqual(run.returncode, 1, err)
        error = json.loads(out)["error"]
        self.assertEqual(error["kind"], "outcome_unknown")
        self.assertIn("(call ", error["message"])
        self.assertIn("live activity", error["message"])

    def test_feature_link_uses_saved_geometry_while_the_worker_is_busy(self):
        args, env, gate = self.gated_comparison()
        compare = self.start(*args, env=env)
        self.wait_for(gate / "started", compare)
        self.write(
            "drill.py",
            "import golf_py as g\ndef build(width=30):\n"
            "    plate = g.Part.cuboid(width, 30, 5)\n"
            "    plate.hole([g.Location.translation(0, 0, 2.5)], 2)\n"
            "    plate.set_name('plate')\n    return plate\n",
        )
        try:
            built, code, err = self.golf("build", "drill.py:build", "--out", "build/drilled")
            self.assertEqual(code, 0, err)
            features, code, err = self.golf("features", "plate", "--model", built["model"])
            self.assertEqual(code, 0, err)
            note = self.root / "note.json"
            note.write_text(
                json.dumps(
                    {
                        "message": "A [hole](geometry:hole).",
                        "links": {
                            "hole": {
                                "artifact": built["artifact"],
                                "fingerprint": built["fingerprint"],
                                "show_features": [{"part": "plate", "id": features["holes"][0]["id"]}],
                            }
                        },
                    }
                )
            )
            sent, code, err = self.golf("live", "message", str(note), "--renderer", "cpu")
            self.assertEqual(code, 0, err)
            self.assertIsNone(compare.poll())
            notes = [a for t in self.state()["threads"] for a in t["activity"] if a["tool"] == "note"]
            self.assertEqual(len(notes), 1, sent)
            link = notes[0]["arguments"]["links"]["hole"]
            self.assertEqual((link["artifact"], link["fingerprint"]), (built["artifact"], built["fingerprint"]))
            self.assertEqual(len(link["resolved_view"]), 3)
            self.assertTrue(link["highlights"]["plate"])
            changed, code, err = self.golf("build", "drill.py:build", "--param", "width=40", "--out", "build/drilled")
            self.assertEqual(code, 0, err)
            self.assertNotEqual(changed["fingerprint"], built["fingerprint"])
            stale = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "message", str(note), "--renderer", "cpu"],
                env=HELD,
                text=True,
                capture_output=True,
                timeout=60,
            )
            self.assertNotEqual(stale.returncode, 0)
            self.assertEqual(sum(a["tool"] == "note" for t in self.state()["threads"] for a in t["activity"]), 1)
        finally:
            (gate / "release").touch()
        out, err = compare.communicate(timeout=60)
        self.assertEqual(compare.returncode, 0, out + err)

    def test_failed_build_is_reported_and_preserves_the_saved_model(self):
        built, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        # Fail the configured builder in place. A schema-2 one-off cannot use its destination.
        next((self.root / "src").glob("*/model.py")).write_text(
            "def build():\n    raise RuntimeError('missing geometry')\n"
        )
        for env in (HELD, OWN):
            missing = subprocess.run(
                [GOLF, "--project", str(self.root), "build"],
                env=env,
                text=True,
                capture_output=True,
                timeout=60,
            )
            self.assertNotEqual(missing.returncode, 0)
            self.assertIn("missing", missing.stderr)
            self.assert_saved_model(built)
        entries = [entry for thread in self.state()["threads"] for entry in thread["activity"]]
        self.assertEqual(
            [(e["tool"], e["error"]) for e in entries], [("build", False), ("build", True), ("build", True)]
        )
        for entry in entries[1:]:
            self.assertNotIn("fingerprint", entry["result"])
            self.assertNotIn(str(self.root), json.dumps(entry["result"]))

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

    def test_a_command_with_another_worker_environment_or_setting_gets_a_new_worker(self):
        path = {"PATH": HELD["PATH"] + os.pathsep + str(self.root)}
        self.assert_worker_restarts(
            [
                ({}, ()),
                (path, ()),
                (path, ("--renderer", "none")),
                (path, ("--renderer", "none", "--timeout-script", "50")),
            ]
        )

    def test_each_analysis_reads_its_callers_environment(self):
        built, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        self.write("probe.py", "import os\ndef analyse(model):\n    return {'value': os.getenv('GOLF_PROBE_VALUE')}\n")
        for expected in ("one", "two", None):
            env = dict(HELD)
            if expected:
                env["GOLF_PROBE_VALUE"] = expected
            reply, code, err = self.golf("analyse", "probe.py:analyse", env=env)
            self.assertEqual(code, 0, err)
            self.assertEqual(reply["inputs"], {"model": built["fingerprint"]})
            self.assertEqual(reply["result"], {"value": expected})

    def test_builder_process_changes_do_not_reach_the_analysis_process(self):
        self.write(
            "isolated.py",
            "import os\nfrom golf_py import Part\n"
            "def build():\n    os.environ['GOLF_BUILD_ONLY'] = '1'\n"
            "    return Part.cuboid(2, 3, 4)\n",
        )
        built, code, err = self.golf("build", "isolated.py:build", "--out", "build/isolated")
        self.assertEqual(code, 0, err)
        self.write("isolated.py", "raise RuntimeError('the builder ran again')\n")
        self.write(
            "probe.py",
            "import os\ndef analyse(model):\n"
            "    return {'volume': model.volume(), 'builder_env': os.getenv('GOLF_BUILD_ONLY')}\n",
        )
        result, code, err = self.golf("analyse", "probe.py:analyse", "--model", built["model"])
        self.assertEqual(code, 0, err)
        self.assertEqual(result["inputs"], {"model": built["fingerprint"]})
        self.assertAlmostEqual(result["result"]["volume"], 24)
        self.assertIsNone(result["result"]["builder_env"])

    def test_failed_analysis_does_not_leak_environment_to_the_next_analysis(self):
        built, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        self.write(
            "probe.py",
            "import os\ndef analyse(model):\n"
            "    os.environ['GOLF_FAILED_ANALYSIS'] = '1'\n    raise ValueError('failed probe')\n",
        )
        failed = subprocess.run(
            [GOLF, "--project", str(self.root), "analyse", "probe.py:analyse"],
            env=HELD,
            text=True,
            capture_output=True,
            timeout=60,
        )
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("failed probe", failed.stderr)
        self.write(
            "probe.py", "import os\ndef analyse(model):\n    return {'value': os.getenv('GOLF_FAILED_ANALYSIS')}\n"
        )
        result, code, err = self.golf("analyse", "probe.py:analyse")
        self.assertEqual(code, 0, err)
        self.assertEqual(result["result"], {"value": None})
        self.assertEqual(result["inputs"], {"model": built["fingerprint"]})
        self.assert_saved_model(built)

    def test_another_home_folder_gets_a_new_worker(self):
        self.assert_worker_restarts([({}, ()), ({"HOME": str(self.gate())}, ())])

    def test_a_python_startup_variable_gets_a_new_worker(self):
        self.assert_worker_restarts([({}, ()), ({"PYTHONOPTIMIZE": "1"}, ()), ({}, ())])

    def test_reading_a_named_model_does_not_change_the_default_model(self):
        initial, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        alternate, code, err = self.golf("build", "--param", "height=8", "--out", "build/alternate")
        self.assertEqual(code, 0, err)
        self.assertNotEqual(initial["fingerprint"], alternate["fingerprint"])
        for options, expected in [(("--model", alternate["model"]), alternate), ((), initial)]:
            rendered, code, err = self.golf("render", "--size", "64x64", "--cpu-fallback", *options)
            self.assertEqual(code, 0, err)
            self.assertEqual(rendered["model_fingerprint"], expected["fingerprint"])

    def test_saved_dimensions_are_independent_of_the_readers_environment(self):
        self.write(
            "dimensions.py",
            "import os\nfrom golf_py import Part\n"
            "def build():\n    return Part.cuboid(int(os.environ['WIDTH']), 2, 3)\n",
        )
        env = {**HELD, "WIDTH": "11"}
        built, code, err = self.golf("build", "dimensions.py:build", "--out", "build/box", env=env)
        self.assertEqual(code, 0, err)
        self.write("measure.py", "def analyse(model):\n    return {'volume': model.volume()}\n")
        for width in ("13", "invalid"):
            measured, code, err = self.golf(
                "analyse", "measure.py:analyse", "--model", built["model"], env={**HELD, "WIDTH": width}
            )
            self.assertEqual(code, 0, err)
            self.assertAlmostEqual(measured["result"]["volume"], 66)

    def test_comparison_timeout_restarts_worker_and_leaves_saved_model_readable(self):
        built, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        args, env, gate = self.gated_comparison()
        limited = (*args, "--timeout-compare", "2")
        reply, code, err = self.golf(*limited, env=env)
        self.assertEqual(code, 1, (reply, err))
        self.assertEqual(reply["error"]["kind"], "timeout")
        self.assertTrue((gate / "started").exists())
        (gate / "release").touch()
        self.assert_saved_model(built)
        self.write("measure.py", "def analyse(model):\n    return {'material': model.material}\n")
        read, code, err = self.golf("analyse", "measure.py:analyse")
        self.assertEqual(code, 0, err)
        self.assertEqual(read["inputs"], {"model": built["fingerprint"]})
        retry, code, err = self.golf(*limited, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(retry["worker"], "held")

    def test_changed_settings_can_start_a_worker_after_failed_warmup(self):
        env, gate = self.wrapper("GOLF_TEST_FAIL_FIRST", "GOLF_TEST_LAUNCHES")
        self.stop_live()
        self.live = self.open_live(env)
        deadline = time.monotonic() + 30
        while not Path(env["GOLF_TEST_FAIL_FIRST"]).exists():
            self.assertLess(time.monotonic(), deadline, "the warmup worker did not start")
            time.sleep(0.05)
        reply, code, err = self.golf(*self.comparison_args(), "--timeout-compare", "10", env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(reply["worker"], "held")
        self.assertNotIn("worker_warning", reply)
        self.assertEqual((gate / "golf_test_launches").read_text().splitlines(), ["start", "start"])

    def test_fresh_worker_compares_files_without_rebuilding_saved_models(self):
        env, gate = self.wrapper("GOLF_TEST_LAUNCHES")
        self.stop_live()
        self.live = self.open_live(env)
        built, code, err = self.golf("build", env=env)
        self.assertEqual(code, 0, err)
        args = self.comparison_args()
        first, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(first["worker"], "held")
        launches = gate / "golf_test_launches"
        before = launches.read_text().splitlines()
        fresh, code, err = self.golf(*args, "--fresh-worker", env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(fresh["worker"], "held")
        self.assertEqual(launches.read_text().splitlines(), before + ["start"])
        self.assert_saved_model(built)
        self.assert_build_activity(built)

    def test_open_starts_a_server_when_the_old_one_exits_during_attach(self):
        # A killed server leaves its status behind. Another process holds the lock for 2 s, so open
        # first tries to attach, then finds the lock free and must start its own server.
        self.stop_live()
        holder = subprocess.Popen(
            [
                sys.executable,
                "-c",
                "import fcntl, sys, time\n"
                "lock = open(sys.argv[1], 'a')\n"
                "fcntl.flock(lock, fcntl.LOCK_EX)\n"
                "print(flush=True)\n"
                "time.sleep(2)\n",
                str(self.root / ".golf/live/.live.lock"),
            ],
            stdout=subprocess.PIPE,
            text=True,
        )
        self.addCleanup(holder.wait, timeout=10)
        self.addCleanup(holder.stdout.close)
        holder.stdout.readline()
        self.live = self.open_live(HELD)
        self.assertNotEqual(self.opened.get("already_running"), True, self.opened)
        self.assertEqual(holder.poll(), 0)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def test_modifier_and_analysis_use_two_saved_models_after_live_restart(self):
        base, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.write("finish.py", "def modify(model):\n    model.material = 'steel'\n    return model\n")
        other, code, stderr = self.golf("build", "finish.py:modify", "--model", base["model"], "--out", "build/steel")
        self.assertEqual(code, 0, stderr)
        self.assertNotEqual(other["fingerprint"], base["fingerprint"])
        (self.root / "finish.py").unlink()
        self.stop_live()
        self.live = self.open_live(HELD)
        self.write("compare.py", "def analyse(before, after):\n    return [before.material, after.material]\n")
        comparison, code, stderr = self.golf(
            "analyse", "compare.py:analyse", "--model", f"before={base['model']}", "--model", f"after={other['model']}"
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(comparison["result"], ["aluminium", "steel"])
        self.assertEqual(comparison["inputs"], {"before": base["fingerprint"], "after": other["fingerprint"]})
        context, code, stderr = self.golf("context")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(context["catalog"]["reports"]["compare/analyse"]["stale_inputs"], [])
        self.write("finish.py", "def modify(model):\n    model.material = 'brass'\n    return model\n")
        self.golf("build", "finish.py:modify", "--model", base["model"], "--out", "build/steel")
        context, _, _ = self.golf("context")
        self.assertEqual(context["catalog"]["reports"]["compare/analyse"]["stale_inputs"], ["after"])

    def test_a_comparison_that_runs_out_of_memory_leaves_saved_models_readable(self):
        built, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        args, env, gate = self.gated_comparison()
        (gate / "out-of-memory").touch()
        failure, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 1, (failure, err))
        self.assertEqual(failure["error"]["kind"], "out_of_memory")
        (gate / "out-of-memory").unlink()
        (gate / "release").touch()
        retry, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(retry["worker"], "held")
        self.assert_saved_model(built)
        result, code, err = self.golf("render", "--model", built["model"], "--size", "64x64", "--cpu-fallback")
        self.assertEqual(code, 0, err)
        self.assertEqual(result["model_fingerprint"], built["fingerprint"])

    def test_live_page_serves_current_overlays_and_retires_stale_geometry(self):
        built, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        self.write(
            "marked.py",
            "from golf_live_worker.report import Overlay, Report\n"
            "def analyse(model):\n    return Report({'count': 1}, {'marker': Overlay(model.base)})\n",
        )
        analysed, code, err = self.golf("analyse", "marked.py:analyse")
        self.assertEqual(code, 0, err)
        self.assertEqual(analysed["inputs"], {"model": built["fingerprint"]})

        def get(path):
            connection = http.client.HTTPConnection("127.0.0.1", self.endpoint()["port"], timeout=10)
            try:
                connection.request("GET", "/" + path.lstrip("/"))
                response = connection.getresponse()
                return response.status, response.read()
            finally:
                connection.close()

        def report():
            status, catalog = get("golf/project.json")
            self.assertEqual(status, 200, catalog)
            return json.loads(catalog)["reports"]["marked/analyse"]

        fresh = report()
        self.assertEqual(fresh["summary"], {"count": 1})
        url = fresh["overlays"]["marker"]["geometry"]
        status, geometry = get(url)
        self.assertEqual(status, 200)
        (overlay,) = Path(analysed["report"]).parent.rglob("overlay-*.golf-transfer")
        self.assertEqual(geometry, overlay.read_bytes())
        source = next((self.root / "src").glob("*/model.py"))
        source.write_text(source.read_text().replace("def build(height=4)", "def build(height=8)"))
        changed, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        self.assertNotEqual(changed["fingerprint"], built["fingerprint"])
        stale = report()
        self.assertEqual(stale["stale_inputs"], ["model"])
        self.assertEqual(stale["overlays"], {})
        self.assertEqual(get(url)[0], 404)

    def test_each_analysis_runs_again_and_replaces_its_report(self):
        built, code, stderr = self.golf("build")
        self.assertEqual(code, 0, stderr)
        self.write("marked.py", "def analyse(model, note):\n    return {'note': note, 'material': model.material}\n")
        paths = []
        for note in ("first", "second"):
            reply, code, stderr = self.golf("analyse", "marked.py:analyse", "--param", f"note={note}")
            self.assertEqual(code, 0, stderr)
            paths.append(Path(reply["report"]))
            self.assertEqual(json.loads(paths[-1].read_bytes()), {"note": note, "material": "aluminium"})
        self.assertEqual(paths[0], paths[1])
        entries = [a for t in self.state()["threads"] for a in t["activity"] if a["tool"] == "analyse"]
        self.assertEqual([a["result"] for a in entries], [{"inputs": {"model": built["fingerprint"]}}] * 2)

    def test_named_models_remain_independently_readable_after_rebuild_and_restart(self):
        outputs = []
        for height in range(1, 5):
            built, code, stderr = self.golf("build", "--param", f"height={height}", "--out", f"build/model-{height}")
            self.assertEqual(code, 0, stderr)
            outputs.append(built)
        self.assertEqual(len({result["fingerprint"] for result in outputs}), 4)
        self.stop_live()
        self.live = self.open_live(HELD)
        latest, code, stderr = self.golf("build", "--param", "height=5", "--out", "build/model-4")
        self.assertEqual(code, 0, stderr)
        self.assertNotEqual(latest["fingerprint"], outputs[-1]["fingerprint"])
        self.write("measure.py", "def analyse(model):\n    return {'volume': model.base.volume()}\n")
        for height, result in zip((1, 2, 3, 5), [*outputs[:-1], latest]):
            self.assert_saved_model(result)
            measured, code, stderr = self.golf("analyse", "measure.py:analyse", "--model", result["model"])
            self.assertEqual(code, 0, stderr)
            self.assertEqual(measured["inputs"], {"model": result["fingerprint"]})
            self.assertAlmostEqual(measured["result"]["volume"], height * 100)

    def test_a_command_from_another_session_runs_and_says_so(self):
        self.stop_live()
        self.live = self.open_live({**HELD, "CLAUDE_CODE_SESSION_ID": "a"})
        other = {**HELD, "CLAUDE_CODE_SESSION_ID": "b"}
        note = "not shown on the live page: it belongs to another agent session"
        args = self.comparison_args()
        result, code, err = self.golf(*args, env=other)
        self.assertEqual(code, 0, (result, err))
        self.assertEqual(result["live_warning"], note)
        self.assertEqual(result["worker"], "held")
        stale, code, _ = self.golf(*args, env=other, golf=self.other_cli_build())
        self.assertEqual(code, 1)
        self.assertIn("golf live open", stale["error"]["message"])
        self.assert_comparison_activity(0)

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

    def test_a_worker_of_another_build_or_none_sends_the_command_to_its_own_process(self):
        args = self.comparison_args()
        for build in (OTHER_BUILD, None):
            env = {**HELD, "PYTHONPATH": self.worker_copy(build)}
            self.stop_live()
            self.live = self.open_live(env)
            result, code, err = self.golf(*args, env=env)
            self.assertEqual(code, 0, (result, err))
            self.assertEqual(result["worker"], "local")
            self.assertIn("another golf build", result["build_warning"])
        self.assert_comparison_activity(2)

    def test_a_command_golf_finds_in_a_sandbox_sends_no_call(self):
        # CLAUDE_PID names no process: golf takes the command to be in a sandbox.
        proxy = self.proxy()
        sandboxed = {**HELD, "CLAUDE_PID": "999999999"}
        ran, code, _ = self.golf("build", env=sandboxed)
        self.assertEqual(code, 0, ran)
        self.assert_saved_model(ran)
        self.assertEqual(proxy.seen.count("call"), 0)
        self.assert_build_activity(ran)

    def test_native_render_finishes_while_a_comparison_owns_the_held_worker(self):
        built, code, err = self.golf("build")
        self.assertEqual(code, 0, err)
        args, env, gate = self.gated_comparison()
        comparison = self.start(*args, env=env)
        self.wait_for(gate / "started", comparison)
        try:
            self.event({"action": "ready"})
            rendered, code, err = self.golf("render", "--model", built["model"], "--cpu-fallback", "--size", "64x64")
            self.assertEqual(code, 0, err)
            self.assertEqual(rendered["model_fingerprint"], built["fingerprint"])
            self.assertIsNone(comparison.poll())
        finally:
            (gate / "release").touch()
        out, err = comparison.communicate(timeout=60)
        self.assertEqual(comparison.returncode, 0, out + err)

    def test_idle_worker_is_replaced_before_the_next_comparison(self):
        env, folder = self.wrapper("GOLF_TEST_LAUNCHES")
        env["GOLF_LIVE_TEST_WORKER_IDLE"] = "1"
        self.stop_live()
        self.live = self.open_live(env)
        args = self.comparison_args()
        first, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(first["worker"], "held")
        launches = folder / "golf_test_launches"
        first_count = len(launches.read_text().splitlines())
        time.sleep(4)
        self.assertIsNone(self.live.poll())
        second, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(second["worker"], "held")
        self.assertEqual(len(launches.read_text().splitlines()), first_count + 1)
        self.assert_comparison_activity(2)

    def wait_until_stopped(self, seconds):
        try:
            self.live.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            self.fail(f"golf live open still runs after {seconds} s")

    def test_a_page_nothing_uses_stops_where_no_claude_code_process_owns_it(self):
        self.stop_live()
        self.live = self.open_live({**OWN, "GOLF_LIVE_TEST_LIVE_UNUSED": "10"})
        # Requests keep it up.
        until = time.monotonic() + 12
        while time.monotonic() < until:
            self.agent_status()
            time.sleep(0.5)
        self.assertIsNone(self.live.poll())
        self.wait_until_stopped(30)

    def test_a_command_in_its_own_process_keeps_an_unused_page_up_until_it_finishes(self):
        self.stop_live()
        self.live = self.open_live({**OWN, "GOLF_LIVE_TEST_LIVE_UNUSED": "6"})
        self.write(
            "slow.py",
            "import time\nfrom golf_py import Part\n"
            "def build():\n    time.sleep(14)\n    return Part.cuboid(1, 2, 3)\n",
        )
        built, code, err = self.golf("build", "slow.py:build", "--out", "build/slow", env=OWN)
        self.assertEqual(code, 0, err)
        self.assertNotIn("live_warning", built)
        self.assert_saved_model(built)
        self.assert_build_activity(built)
        self.assertIsNone(self.live.poll())
        self.wait_until_stopped(30)

    def test_owner_exit_during_a_comparison_lets_the_call_finish(self):
        claude = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: claude.poll() is None and claude.kill())
        env, gate = self.wrapper("GOLF_TEST_COMPARE_GATE")
        env.update(CLAUDE_PID=str(claude.pid), GOLF_TEST_COMPARE_GATE=str(gate))
        self.stop_live()
        self.live = self.open_live(env)
        comparison = self.start(*self.comparison_args(), env=env)
        self.wait_for(gate / "started", comparison)
        try:
            claude.kill()
            claude.wait()
            time.sleep(5)
            self.assertIsNone(self.live.poll())
        finally:
            (gate / "release").touch()
        out, err = comparison.communicate(timeout=60)
        self.assertEqual(comparison.returncode, 0, out + err)
        self.assertEqual(json.loads(out)["worker"], "held")
        self.wait_until_stopped(15)

    def test_a_call_that_waits_for_the_start_keeps_its_worker_past_the_idle_time(self):
        env, gate = self.wrapper("GOLF_TEST_START_GATE", "GOLF_TEST_LAUNCHES")
        env.update(GOLF_LIVE_TEST_WORKER_IDLE="8", GOLF_TEST_COMPARE_GATE=str(gate))
        self.stop_live()
        self.live = self.open_live(env)
        proxy = self.proxy()
        args = self.comparison_args()
        run = self.start(*args, env=env)
        deadline = time.monotonic() + 60
        while "call" not in proxy.seen:
            self.assertLess(time.monotonic(), deadline, "the command sent no call")
            time.sleep(0.05)
        (gate / "golf_test_start_gate").touch()
        self.wait_for(gate / "started", run)
        time.sleep(10)
        (gate / "release").touch()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        again, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(again["worker"], "held")
        self.assertEqual((gate / "golf_test_launches").read_text().splitlines(), ["start"])

    def test_a_worker_that_fails_to_start_is_reported_and_the_next_command_starts_one(self):
        env, _ = self.wrapper("GOLF_TEST_FAIL_FIRST")
        self.stop_live()
        self.live = self.open_live(env)
        args = self.comparison_args()
        compared, code, stderr = self.golf(*args, env=env)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(compared["worker"], "local")
        self.assertIn("worker did not start", compared["worker_warning"])
        _, (status,) = self.agent_status()
        self.assertTrue(status["running"])
        retry, code, stderr = self.golf(*args, env=env)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(retry["worker"], "held")
        self.assertNotIn("worker_warning", retry)

    def test_a_fresh_worker_does_not_take_the_failed_start(self):
        env, _ = self.wrapper("GOLF_TEST_FAIL_FIRST")
        self.stop_live()
        self.live = self.open_live(env)
        compared, code, stderr = self.golf(*self.comparison_args(), "--fresh-worker", env=env)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(compared["worker"], "held")
        self.assertNotIn("worker_warning", compared)

    def test_the_page_stops_when_its_claude_code_process_ends(self):
        claude = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: claude.poll() is None and claude.kill())
        self.stop_live()
        self.live = self.open_live({**HELD, "CLAUDE_PID": str(claude.pid), "GOLF_LIVE_TEST_LIVE_UNUSED": "1"})
        # Claude Code's process is the signal, so an unused page stays up.
        time.sleep(4)
        self.assertIsNone(self.live.poll())
        claude.kill()
        claude.wait()
        self.wait_until_stopped(15)

    def test_another_session_stops_the_page_only_with_force(self):
        self.stop_live()
        self.live = self.open_live({**HELD, "CLAUDE_CODE_SESSION_ID": "a"})
        other = {**HELD, "CLAUDE_CODE_SESSION_ID": "b", "CLAUDE_PID": str(os.getppid())}
        opened = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "open"],
            env=other,
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertEqual(opened.returncode, 1, opened.stdout)
        self.assertIn("If that session has ended", opened.stderr)
        self.assertIn("golf live stop --force", opened.stderr)
        stop = [GOLF, "--project", str(self.root), "live", "stop"]
        refused = subprocess.run(stop, env=other, capture_output=True, text=True, timeout=60)
        self.assertEqual(refused.returncode, 1, refused.stdout)
        self.assertIn("belongs to another agent session", refused.stderr)
        self.assertIsNone(self.live.poll())
        forced = subprocess.run([*stop, "--force"], env=other, capture_output=True, text=True, timeout=60)
        self.assertEqual(forced.returncode, 0, forced.stderr)
        self.assertEqual(json.loads(forced.stdout)["stopped"], True)
        self.wait_until_stopped(15)


if __name__ == "__main__":
    unittest.main()
