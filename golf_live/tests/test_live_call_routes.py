# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Live command routes, tokens, sandboxing, page ownership and stop hooks."""

import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest

from live_call_support import DIST, GOLF, HELD, OWN, LiveCallBase, environment, opens_own_live


class LiveCallRoutes(LiveCallBase):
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

    def test_file_queue_runs_status_and_local_cad_when_sockets_fail(self):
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
                    response = folder / f"done-{record['id']}.json"
                    temporary = folder / f".{response.name}.tmp"
                    temporary.write_text(json.dumps(reply))
                    temporary.chmod(0o600)
                    path.unlink(missing_ok=True)
                    temporary.rename(response)
                time.sleep(0.01)

        worker = threading.Thread(target=answer, daemon=True)
        worker.start()
        try:
            done = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "reply", "ev-1", "Not", "queued"],
                capture_output=True,
                text=True,
                timeout=60,
                env=HELD,
            )
            self.assertEqual(done.returncode, 1, done.stderr)
            self.assertEqual(done.stderr, "golf: queue busy\n")
            self.assertEqual(seen.count("reply"), 0)
            busy_status.clear()
            done = subprocess.run(
                [GOLF, "--project", str(self.root), "live", "reply", "ev-1", "Not", "queued"],
                capture_output=True,
                text=True,
                timeout=60,
                env=HELD,
            )
            self.assertEqual(done.stderr, "golf: queue busy\n")
            self.assertEqual(seen.count("reply"), 1)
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

    @opens_own_live
    def test_stop_hook_reconnects_after_live_process_restart(self):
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
            self.event({"action": "ready", "page": "stage", "hidden": False})
            hook.wait(timeout=30)
            self.assertEqual(hook.returncode, 2, hook.stderr.read())
            self.assertNotIn("hook_error", self.golf("live", "status", env=env)[0])
        finally:
            if hook.poll() is None:
                hook.kill()
                hook.wait(timeout=10)
            hook.stdout.close()
            hook.stderr.close()

    @opens_own_live
    def test_stop_hook_wait_delivers_page_event_over_file_queue(self):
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
                {"action": "ready", "page": "stage", "hidden": False},
                {"Origin": f"http://127.0.0.1:{self.endpoint()['port']}"},
                "event",
                tcp=True,
            )
            self.assertEqual(status, 200, lines)
            hook.wait(timeout=90)
            woken = hook.stderr.read()
            self.assertEqual(hook.returncode, 2, woken)
            events = [json.loads(line) for line in woken.splitlines()[1:]]
            self.assertIn("viewer_opened", [e["kind"] for e in events])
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
        proxy = self.proxy(tcp=True, reply=["busy", "busy_agent"])
        for reason in ("request line capacity reached", "agent capacity reached"):
            with self.subTest(reason=reason):
                done = subprocess.run(
                    [GOLF, "--project", str(self.root), "live", "reply", "ev-1", "Not", "accepted"],
                    capture_output=True,
                    text=True,
                    timeout=60,
                    env=HELD,
                )
                self.assertEqual(done.returncode, 1, done.stderr)
                self.assertEqual(done.stderr, f"golf: {reason}\n")
                self.assertEqual(proxy.seen.count("reply"), 1 if reason.startswith("request") else 2)

    def test_busy_tcp_route_reports_the_capacity_reason(self):
        proxy = self.proxy(tcp=True, status=["busy"] * 4)
        done = subprocess.run(
            [GOLF, "--project", str(self.root), "live", "reply", "ev-1", "Cannot", "route"],
            capture_output=True,
            text=True,
            timeout=60,
            env=HELD,
        )
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("request line capacity reached", done.stderr)
        self.assertEqual(proxy.seen.count("reply"), 0)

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

    @opens_own_live
    def test_missing_page_files_leave_a_command_route_running(self):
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
            result, code, stderr = self.golf("build", env=OWN)
            self.assertEqual((code, result["route_used"]), (0, "queue"), stderr)
            self.assertEqual(self.state()["activities"][-1]["tool"], "build")
        finally:
            route_status.write_text(json.dumps(published))
        stopped, code, stderr = self.golf("live", "stop", env=OWN)
        self.assertEqual((code, stopped["stopped"]), (0, True), stderr)

    @opens_own_live
    def test_open_without_tcp_serves_queue_and_check_separates_transport_page_and_wake(self):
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

    @opens_own_live
    def test_private_network_open_uses_shared_command_route(self):
        if subprocess.run(["unshare", "-rn", "true"], capture_output=True).returncode != 0:
            self.skipTest("unshare -rn is unavailable")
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

    @opens_own_live
    def test_codex_commands_in_separate_networks_do_not_call_the_page_broken(self):
        if subprocess.run(["unshare", "-rn", "true"], capture_output=True).returncode != 0:
            self.skipTest("unshare -rn is unavailable")
        if Path("/.dockerenv").exists():
            self.skipTest("golf names the container first")
        home = self.root / "codex-home"
        home.mkdir()
        env = {
            **environment(CODEX_THREAD_ID="thread", CODEX_HOME=str(home)),
            "GOLF_SETUP_CACHE": str(self.root / "setup-cache"),
        }
        # golf names an SSH session first.
        env.pop("SSH_CONNECTION", None)
        golf = [GOLF, "--project", str(self.root)]

        def status(*wrap):
            done = subprocess.run([*wrap, *golf, "live", "status"], env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(done.returncode, 0, done.stderr)
            return json.loads(done.stdout)

        stopped = status()
        self.assertFalse(stopped["running"])
        self.assertIn("live=remote", stopped["next"])
        self.assertNotIn("is running", stopped["next"])
        self.live = subprocess.Popen(
            [*golf, "live", "open", "--no-browser"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            start_new_session=True,
        )
        # With no route to the thread, golf cannot tell whose computer this is.
        for reply in (self.read_status(self.live), status()):
            self.assertIsNone(reply["browser_reachable"], reply)
            self.assertIn("live=remote", reply["next"])
        apart = status("unshare", "-rn")
        self.assertTrue(apart["running"])
        self.assertIsNone(apart["browser_reachable"], apart)
        self.assertIn("another network namespace", apart["browser_reachability"])
        self.assertNotIn("repair", apart["next"])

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

    def test_a_public_url_admits_the_forwarded_browser_and_is_reported_as_the_page(self):
        public, origin = "https://xyz.preview.example/", "https://xyz.preview.example"
        local = self.opened["url"]
        # golf live open again, on the running process, takes the forwarding URL.
        opened, code, error = self.golf("live", "open", "--public-url", "https://XYZ.preview.example")
        self.assertEqual(code, 0, error)
        self.assertEqual(
            (opened["url"], opened["local_url"], opened["public_url"], opened["page_access"]),
            (public, local, public, "local-and-public-url"),
        )
        self.assertIsNone(opened["browser_reachable"], opened)
        self.assertIn("cannot check the public URL", opened["browser_reachability"])
        status, code, error = self.golf("live", "status")
        self.assertEqual((code, status["url"], status["local_url"]), (0, public, local), error)
        published = json.loads((self.root / ".golf/live/live-status.json").read_text())
        self.assertEqual((published["url"], published["public_url"]), (local, public))
        # Another open without the flag keeps it.
        again, code, error = self.golf("live", "open")
        self.assertEqual((code, again["url"]), (0, public), error)

        port = self.endpoint()["port"]

        def browser(method, path, host, origin, body=None):
            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
            try:
                connection.request(method, path, body, {"Host": host, "Origin": origin})
                reply = connection.getresponse()
                return reply.status, reply.read()
            finally:
                connection.close()

        # The forwarder may pass the browser's Host on or give its own.
        hosts = ("xyz.preview.example", f"127.0.0.1:{port}")
        streams = []
        for host in hosts:
            status, page = browser("GET", "/", host, origin)
            self.assertEqual(status, 200, page)
            self.assertIn(b"<html", page.lower())
            status, state = browser("GET", "/state", host, origin)
            self.assertEqual(status, 200, state)
            start = json.loads(state)["progress_id"]
            stream = self.open_events(start, {"Host": host, "Origin": origin})
            self.assertEqual((stream.status, stream.getheader("Content-Type")), (200, "text/event-stream"))
            stream.fp.readline()  # retry
            stream.fp.readline()
            streams.append(stream)
        status, lines = self.agent({"action": "ready"}, {"Host": hosts[0], "Origin": origin}, "event")
        self.assertEqual(status, 200, lines)
        for stream in streams:
            record = self.next_event(stream)
            self.assertEqual((record["event"], int(record["id"])), ("progress", start + 1), record)
        for host, other in (("evil.example", origin), ("xyz.preview.example", "https://evil.example")):
            status, reply = browser("GET", "/state", host, other)
            self.assertEqual((status, json.loads(reply)["error"]), (400, "foreign origin"))
        # Agent requests never come from a browser page, the public one included.
        status, lines = self.agent_status_with({"Host": "xyz.preview.example", "Origin": origin})
        self.assertEqual((status, lines[0]["error"]), (400, "foreign origin"))
        # A URL with a path is refused before anything changes.
        refused, code, error = self.golf_text("live", "open", "--public-url", "https://xyz.preview.example/golf/")
        self.assertNotEqual(code, 0, refused)
        self.assertIn("must be the root of its host", error)

    def test_a_caller_without_claude_pid_reports_its_build(self):
        ran, code, stderr = self.golf("build", env=OWN)
        self.assertEqual(code, 0, ran)
        self.assert_saved_model(ran)
        self.assertNotIn("worker_warning", ran)
        self.assert_build_activity(ran)

    @opens_own_live
    def test_a_live_process_in_a_sandbox_offers_no_calls(self):
        self.assertFalse((self.root / ".golf/live/live-call-token").exists())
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

    def test_open_starts_a_server_when_the_old_one_exits_during_attach(self):
        # A killed server leaves its status behind. Another process holds the lock until open tries
        # to attach, then releases it so open finds the lock free and starts its own server.
        self.stop_live()
        saw_attach = threading.Event()
        probe = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(probe.close)
        probe_port = probe.getsockname()[1]

        def wait_for_probe():
            try:
                conn, _ = probe.accept()
            except OSError:
                return
            saw_attach.set()
            conn.close()

        threading.Thread(target=wait_for_probe, daemon=True).start()
        status_path = self.root / ".golf/live/live-status.json"
        published = json.loads(status_path.read_text())
        published["routes"] = {"tcp": probe_port, "unix": None, "queue": None}
        status_path.write_text(json.dumps(published))
        gate = self.gate()
        release = gate / "release"
        holder = subprocess.Popen(
            [
                sys.executable,
                "-c",
                "import fcntl, pathlib, sys, time\n"
                "lock = open(sys.argv[1], 'a')\n"
                "fcntl.flock(lock, fcntl.LOCK_EX)\n"
                "print(flush=True)\n"
                "gate = pathlib.Path(sys.argv[2])\n"
                "while not gate.exists():\n"
                "    time.sleep(0.02)\n",
                str(self.root / ".golf/live/.live.lock"),
                str(release),
            ],
            stdout=subprocess.PIPE,
            text=True,
        )
        self.addCleanup(holder.stdout.close)
        self.addCleanup(holder.wait, timeout=10)
        self.addCleanup(release.touch)
        holder.stdout.readline()
        log = tempfile.TemporaryFile(mode="w+")
        self.addCleanup(log.close)
        self.live = subprocess.Popen(
            [GOLF, "--project", str(self.root), "live", "open"],
            env=HELD,
            stdout=subprocess.PIPE,
            stderr=log,
            text=True,
            start_new_session=True,
        )
        self.assertTrue(saw_attach.wait(30), "golf live open did not try to attach")
        release.touch()
        holder.wait(timeout=10)
        self.opened = self.read_status(self.live, log)
        self.assertTrue(self.opened["url"], self.opened)
        self.assertNotEqual(self.opened.get("already_running"), True, self.opened)
        self.assertEqual(holder.poll(), 0)

    @opens_own_live
    def test_a_command_from_another_session_runs_and_says_so(self):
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

    def test_a_command_golf_finds_in_a_sandbox_sends_no_call(self):
        # CLAUDE_PID names no process: golf takes the command to be in a sandbox.
        proxy = self.proxy()
        sandboxed = {**HELD, "CLAUDE_PID": "999999999"}
        ran, code, _ = self.golf("build", env=sandboxed)
        self.assertEqual(code, 0, ran)
        self.assert_saved_model(ran)
        self.assertEqual(proxy.seen.count("call"), 0)
        self.assert_build_activity(ran)

    @opens_own_live
    def test_a_page_nothing_uses_stops_where_no_claude_code_process_owns_it(self):
        loop_base = self.gate() / "loop"
        self.live = self.open_live(
            {
                **OWN,
                "GOLF_LIVE_TEST_LIVE_UNUSED": "1",
                "GOLF_LIVE_TEST_OWNER_POLL": "0.05",
                "GOLF_LIVE_TEST_LOOP_FILE": str(loop_base),
            }
        )
        # Requests every 0.1 s keep it up past the 1 s unused limit.
        self.wait_loop_past(loop_base, "owner", 1.5, each_pass=self.agent_status, interval=0.1)
        self.assertIsNone(self.live.poll())
        self.wait_until_stopped(15)

    @opens_own_live
    def test_a_command_in_its_own_process_keeps_an_unused_page_up_until_it_finishes(self):
        gate = self.gate()
        loop_base = gate / "loop"
        self.write(
            "slow.py",
            "import time\nfrom pathlib import Path\nfrom golf_py import Part\n"
            f"GATE = Path({str(gate)!r})\n"
            "def build():\n"
            "    (GATE / 'started').touch()\n"
            "    while not (GATE / 'release').exists():\n"
            "        time.sleep(0.02)\n"
            "    return Part.cuboid(1, 2, 3)\n",
        )
        self.live = self.open_live(
            {
                **OWN,
                "GOLF_LIVE_TEST_LIVE_UNUSED": "2",
                "GOLF_LIVE_TEST_OWNER_POLL": "0.05",
                "GOLF_LIVE_TEST_LOOP_FILE": str(loop_base),
            }
        )
        # Requests keep the page up until the build reaches its gate and after it is released, so the
        # short limit is tested only while the build alone keeps the page in use.
        with self.page_in_use():
            run = self.start("build", "slow.py:build", "--out", "build/slow", env=OWN)
            self.wait_for(gate / "started", run)
        try:
            self.wait_loop_past(loop_base, "owner", 2)
            self.assertIsNone(self.live.poll())
        except BaseException:
            (gate / "release").touch()
            raise
        with self.page_in_use():
            (gate / "release").touch()
            out, err = run.communicate(timeout=60)
            self.assertEqual(run.returncode, 0, out + err)
            built = json.loads(out)
            self.assertNotIn("live_warning", built)
            self.assert_saved_model(built)
            self.assert_build_activity(built)
        self.wait_until_stopped(15)

    @opens_own_live
    def test_the_page_stops_when_its_claude_code_process_ends(self):
        claude = subprocess.Popen(["sleep", "600"])
        self.addCleanup(lambda: claude.poll() is None and claude.kill())
        loop_base = self.gate() / "loop"
        self.live = self.open_live(
            {
                **HELD,
                "CLAUDE_PID": str(claude.pid),
                "GOLF_LIVE_TEST_LIVE_UNUSED": "0.3",
                "GOLF_LIVE_TEST_OWNER_POLL": "0.05",
                "GOLF_LIVE_TEST_LOOP_FILE": str(loop_base),
            }
        )
        # Claude Code's process is the signal, so an unused page stays up.
        self.wait_loop_past(loop_base, "owner", 0.3)
        self.assertIsNone(self.live.poll())
        claude.kill()
        claude.wait()
        self.wait_until_stopped(15)

    @opens_own_live
    def test_another_session_stops_the_page_only_with_force(self):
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
