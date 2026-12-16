# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Held call streaming, lost replies, reconnects, quiet phases and caller cancellation."""

import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import ssl
import subprocess
import tempfile
import threading
import time
import unittest

from live_call_support import DIST, GOLF, HELD, OTHER_BUILD, OWN, LiveCallBase, Proxy, environment, opens_own_live


class LiveCallReconnect(LiveCallBase):
    @opens_own_live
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

    @opens_own_live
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

    @opens_own_live
    def test_hosted_codex_restart_reuses_key_for_authenticated_probe(self):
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

    @opens_own_live
    def test_an_owner_that_exits_while_the_caller_reconnects_keeps_the_page_until_it_has_the_outcome(self):
        claude = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: claude.poll() is None and claude.kill())
        env = {**HELD, "CLAUDE_PID": str(claude.pid), "GOLF_LIVE_TEST_OWNER_POLL": "0.05"}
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
        ran, code, _ = self.golf(*self.comparison_args(), env={**HELD, "GOLF_LIVE_TEST_RECONNECT": "0.5"})
        self.assertEqual((code, ran["error"]["kind"]), (1, "outcome_unknown"), ran)
        # Well below QUIET (15 s) and the proxy's 20 s stall, with room for a loaded CI node.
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

    @opens_own_live
    def test_two_opens_at_once_leave_the_serving_ones_token_and_start_one_worker(self):
        self.assertFalse((self.root / ".golf/live/live-call-token").exists())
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

    @opens_own_live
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

    @opens_own_live
    def test_a_quiet_phase_longer_than_the_silence_limit_keeps_the_call(self):
        args, env, gate = self.gated_comparison(GOLF_LIVE_TEST_HEARTBEAT="0.25")
        proxy = self.proxy()
        run = self.start(*args, env={**env, "GOLF_LIVE_TEST_QUIET": "3"})
        self.wait_for(gate / "started", run)
        try:
            # Hold for two silence limits (6 s) while heartbeats arrive every 0.25 s.
            until = time.monotonic() + 6
            while time.monotonic() < until:
                self.assertIsNone(run.poll())
                time.sleep(0.1)
            self.assertIsNone(run.poll())
        finally:
            (gate / "release").touch()
        out, err = run.communicate(timeout=60)
        self.assertEqual(run.returncode, 0, err)
        self.assert_recorded_outcome(json.loads(out))
        self.assertEqual([proxy.seen.count(k) for k in ("call", "lookup", "begin")], [1, 0, 0])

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

    @opens_own_live
    def test_a_reconnect_within_five_seconds_keeps_the_call(self):
        args, env, gate = self.gated_comparison()
        proxy = self.proxy(call=["accepted"], lookup=["delay"])
        run = self.start(*args, env=env)
        self.wait_for(gate / "started", run)
        # Wait for the connection to break and the live process to reply to the delayed lookup.
        self.assertTrue(proxy.broke.wait(60), "the call connection did not break")
        self.assertTrue(proxy.lookup_replied.wait(60), "the live process did not answer the lookup")
        (gate / "release").touch()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        self.assert_recorded_outcome(json.loads(out))
        self.assertEqual(proxy.seen.count("lookup"), 1)

    @opens_own_live
    def test_a_caller_gone_past_the_grace_period_cancels_the_call_and_keeps_what_was_saved(self):
        args, env, gate = self.gated_comparison(GOLF_LIVE_TEST_GONE="1")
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
            time.sleep(0.05)
        self.assertEqual(len(entries), 1)
        self.assertEqual(entries[0]["tool"], "compare_assemblies")
        self.assertTrue(entries[0]["error"])
        self.assertEqual(entries[0]["result"]["error"]["kind"], "cancelled")
        self.assertFalse(list((self.root / "build").rglob("manifest.json")))

    @opens_own_live
    def test_a_live_process_that_stops_leaves_the_outcome_unknown(self):
        args, env, gate = self.gated_comparison()
        run = self.start(*args, env={**env, "GOLF_LIVE_TEST_RECONNECT": "0.5"})
        self.wait_for(gate / "started", run)
        os.killpg(self.live.pid, signal.SIGKILL)
        out, err = run.communicate(timeout=60)
        self.assertEqual(run.returncode, 1, err)
        error = json.loads(out)["error"]
        self.assertEqual(error["kind"], "outcome_unknown")
        self.assertIn("(call ", error["message"])
        self.assertIn("live activity", error["message"])

    @opens_own_live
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

    def test_owner_exit_during_a_comparison_lets_the_call_finish(self):
        claude = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: claude.poll() is None and claude.kill())
        env, gate = self.wrapper("GOLF_TEST_COMPARE_GATE")
        loop_base = gate / "loop"
        env.update(
            CLAUDE_PID=str(claude.pid),
            GOLF_TEST_COMPARE_GATE=str(gate),
            GOLF_LIVE_TEST_OWNER_POLL="0.05",
            GOLF_LIVE_TEST_LOOP_FILE=str(loop_base),
        )
        self.stop_live()
        self.live = self.open_live(env)
        comparison = self.start(*self.comparison_args(), env=env)
        self.wait_for(gate / "started", comparison)
        try:
            claude.kill()
            claude.wait()
            self.wait_loop_past(loop_base, "owner", 0.0)
            self.assertIsNone(self.live.poll())
        finally:
            (gate / "release").touch()
        out, err = comparison.communicate(timeout=60)
        self.assertEqual(comparison.returncode, 0, out + err)
        self.assertEqual(json.loads(out)["worker"], "held")
        self.wait_until_stopped(15)


if __name__ == "__main__":
    unittest.main()
