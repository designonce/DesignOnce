# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Held worker lifecycle, saved models, and live page events."""

from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import subprocess
import time
import unittest

from live_call_support import GOLF, HELD, OTHER_BUILD, OWN, LiveCallBase, opens_own_live


class LiveCallWorker(LiveCallBase):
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

    @opens_own_live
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

    @opens_own_live
    def test_another_home_folder_gets_a_new_worker(self):
        self.assert_worker_restarts([({}, ()), ({"HOME": str(self.gate())}, ())])

    @opens_own_live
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

    @opens_own_live
    def test_changed_settings_can_start_a_worker_after_failed_warmup(self):
        env, gate = self.wrapper("GOLF_TEST_FAIL_FIRST", "GOLF_TEST_LAUNCHES")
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

    @opens_own_live
    def test_fresh_worker_compares_files_without_rebuilding_saved_models(self):
        env, gate = self.wrapper("GOLF_TEST_LAUNCHES")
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

    @opens_own_live
    def test_idle_worker_is_replaced_before_the_next_comparison(self):
        env, folder = self.wrapper("GOLF_TEST_LAUNCHES", "GOLF_TEST_WORKER_PID")
        env["GOLF_LIVE_TEST_WORKER_IDLE"] = "0.5"
        self.live = self.open_live(env)
        args = self.comparison_args()
        first, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(first["worker"], "held")
        launches = folder / "golf_test_launches"
        first_count = len(launches.read_text().splitlines())
        old_pid = int((folder / "golf_test_worker_pid").read_text().splitlines()[-1])
        deadline = time.monotonic() + 15
        while True:
            try:
                os.kill(old_pid, 0)
            except ProcessLookupError:
                break
            self.assertLess(time.monotonic(), deadline, f"idle worker {old_pid} did not exit")
            time.sleep(0.05)
        self.assertIsNone(self.live.poll())
        second, code, err = self.golf(*args, env=env)
        self.assertEqual(code, 0, err)
        self.assertEqual(second["worker"], "held")
        self.assertEqual(len(launches.read_text().splitlines()), first_count + 1)
        self.assert_comparison_activity(2)

    @opens_own_live
    def test_a_call_that_waits_for_the_start_keeps_its_worker_past_the_idle_time(self):
        env, gate = self.wrapper("GOLF_TEST_START_GATE", "GOLF_TEST_LAUNCHES")
        loop_base = gate / "loop"
        env.update(
            GOLF_LIVE_TEST_WORKER_IDLE="0.5",
            GOLF_TEST_COMPARE_GATE=str(gate),
            GOLF_LIVE_TEST_LOOP_FILE=str(loop_base),
        )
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
        try:
            # The call loop has run past the idle limit while the call holds the worker, and
            # scheduled no stop. A stop would only queue behind the call, so a check after it ends
            # could not tell a correct idle stop from one scheduled too early.
            passed = self.wait_loop_past(loop_base, "call", 0.5)
            self.assertEqual(passed["stops"], 0)
            self.assertEqual((gate / "golf_test_launches").read_text().splitlines(), ["start"])
        finally:
            (gate / "release").touch()
        out, err = run.communicate(timeout=120)
        self.assertEqual(run.returncode, 0, out + err)
        self.assertEqual(json.loads(out)["worker"], "held")

    @opens_own_live
    def test_a_worker_that_fails_to_start_is_reported_and_the_next_command_starts_one(self):
        env, _ = self.wrapper("GOLF_TEST_FAIL_FIRST")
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

    @opens_own_live
    def test_a_fresh_worker_does_not_take_the_failed_start(self):
        env, _ = self.wrapper("GOLF_TEST_FAIL_FIRST")
        self.live = self.open_live(env)
        compared, code, stderr = self.golf(*self.comparison_args(), "--fresh-worker", env=env)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(compared["worker"], "held")
        self.assertNotIn("worker_warning", compared)


if __name__ == "__main__":
    unittest.main()
