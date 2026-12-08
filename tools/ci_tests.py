#!/usr/bin/env python3
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Quiet Buck test runner. Arguments are forwarded to buck2 test."""

import json
import os
from pathlib import Path
import re
import shlex
import signal
import subprocess
import sys
import time
import uuid
import zlib

from test_targets import deduplicate
from test_costs import Costs


def test_arguments(arguments, directory):
    """Canonicalize leading targets and CI target files, preserving Buck options and test arguments."""
    boundary = arguments.index("--") if "--" in arguments else len(arguments)
    indices = set()
    patterns = []
    for i, argument in enumerate(arguments[:boundary]):
        if argument.startswith("@"):
            targets = shlex.split(Path(argument[1:]).read_text())
            if targets and all(not target.startswith(("-", "@")) for target in targets):
                indices.add(i)
                patterns.extend(targets)
        elif i == len(indices) and not argument.startswith("-"):
            indices.add(i)
            patterns.append(argument)
    if not patterns:
        return arguments
    targets, warnings = deduplicate(patterns)
    for warning in warnings:
        print(f"warning: {warning}", file=sys.stderr)
    target_file = directory / "targets.args"
    target_file.write_text("\n".join(targets) + "\n")
    remaining = [argument for i, argument in enumerate(arguments) if i not in indices]
    # Buck skips incompatible targets in package/directory patterns, but explicit labels need
    # this flag to preserve that behavior after expansion.
    if any(pattern.endswith(("...", ":")) for pattern in patterns) and "--skip-incompatible-targets" not in remaining:
        remaining.insert(0, "--skip-incompatible-targets")
    return [f"@{target_file}", *remaining]


class Reporter:
    def __init__(self):
        self.started_at = time.monotonic()
        self.results = []
        self.running = {}
        self.discovered = set()
        self.building = {}
        self.build_actions = 0
        self.built = 0
        self.ended = False
        self.tty = sys.stdout.isatty()
        self.costs = Costs()

    def line(self, text, progress=False):
        if self.tty:
            print("\r\033[2K", end="")
        print(text, end="\r" if progress and self.tty else "\n", flush=True)

    def event(self, record):
        self.costs.event(record)
        event = record.get("Event", {})
        data = event.get("data", {})
        starts = data.get("SpanStart", {}).get("data", {})
        ends = data.get("SpanEnd", {}).get("data", {})
        action = starts.get("ActionExecution")
        if action:
            owner = action["key"].get("owner", {}).get("TargetLabel", {})
            label = owner.get("label")
            name = f"{label['package']}:{label['name']}" if label else "anonymous action"
            self.building[event["span_id"]] = name
            self.build_actions += 1
        if "ActionExecution" in ends:
            self.building.pop(event["span_id"], None)
            if not ends["ActionExecution"].get("failed", False):
                self.built += 1
        start = starts.get("TestStart") or starts.get("TestRun")
        if start:
            suite = start["suite"]
            label = suite["target_label"]["label"]
            self.running[event["span_id"]] = f"{label['package']}:{label['name']}"
            self.discovered.add(self.running[event["span_id"]])
        if "TestEnd" in ends or "TestRun" in ends:
            self.running.pop(event["span_id"], None)
        instant = data.get("Instant", {}).get("data", {})
        if "EndOfTestResults" in instant:
            self.ended = True
        discovery = instant.get("TestDiscovery", {}).get("data", {}).get("Tests")
        if discovery:
            label = discovery["target_label"]["label"]
            self.discovered.add(f"{label['package']}:{label['name']}")
        result = instant.get("TestResult")
        if result and result["status"] != 9:  # Listing success is not a test.
            self.discovered.add(result["name"])
            self.results.append(result)
            if re.search(r"test result: ok\. 0 passed; 0 failed; 0 ignored;", result.get("details") or ""):
                self.line(f"[WARN] {result['name']} ran no Rust tests; check its unit-test setting or platform runner")
            if result["status"] not in (1, 3, 4):
                self.line(f"[FAIL] {result['name']}")

    @staticmethod
    def compact_targets(entries, limit):
        groups = {}
        ancestors = set()
        for name in sorted(set(entries)):
            package, separator, _ = name.rpartition(":")
            key = package + ":" if separator else name
            groups.setdefault(key, set()).add(name)
            cell, separator, path = package.partition("//")
            if separator:
                ancestors.add(cell + "//")
                parts = path.split("/")
                for depth in range(1, len(parts)):
                    ancestors.add(cell + "//" + "/".join(parts[:depth]) + "/")
        while len(groups) > limit:
            candidates = []
            for parent in ancestors:
                children = [key for key in groups if key.startswith(parent)]
                if len(children) > 1:
                    candidates.append((parent, children))
            if not candidates:
                # Different cells (or unlabelled actions) have no shared path.
                groups = {"All targets": set().union(*groups.values())}
                break
            parent, children = min(candidates, key=lambda item: (-item[0].count("/"), len(item[1]), item[0]))
            targets = set()
            for child in children:
                targets.update(groups.pop(child))
            groups[parent] = targets
        return [
            next(iter(targets)) if len(targets) == 1 else f"{path} ({len(targets)} Targets)"
            for path, targets in sorted(groups.items())
        ]

    def elapsed(self):
        seconds = int(time.monotonic() - self.started_at)
        hours, seconds = divmod(seconds, 3600)
        minutes, seconds = divmod(seconds, 60)
        return f"{hours:02}:{minutes:02}:{seconds:02}"

    def progress(self):
        passed = sum(r["status"] == 1 for r in self.results)
        failed = sum(r["status"] not in (1, 3, 4) for r in self.results)
        self.line(f" Progress · elapsed {self.elapsed()} ".center(80, "-"))
        self.line(
            f"  Tests   {len(self.discovered):>5} discovered  {passed:>5} passed  "
            f"{len(self.running):>5} running  {failed:>5} failed"
        )
        self.line(
            f"  Builds  {self.build_actions:>5} discovered  {self.built:>5} built   "
            f"{len(self.building):>5} active   (actions)"
        )
        self.line("")
        for title, entries in (("Building", self.building), ("Running", self.running)):
            names = self.compact_targets(entries.values(), 5)
            self.line(f"  {title}:" + ("" if names else " none"))
            for name in names:
                self.line(f"    {name}")

        self.line("")

    def finish(self, code, log, error=None):
        failures = [r for r in self.results if r["status"] not in (1, 3, 4)]
        self.line("\n" + f" Job Finished · elapsed {self.elapsed()} ".center(80, "-"))
        self.line("\n  Failed tests\n  " + "-" * 12 + "\n")
        for result in failures:
            self.line(f"[FAIL] {result['name']}")
            details = result.get("details") or (result.get("msg") or {}).get("msg")
            for line in (details or "No failure output provided.").splitlines():
                self.line("  " + line)
            self.line("")
        if error or (code and not failures) or not self.ended:
            self.line("[ERROR] " + (error or f"Buck exited with status {code}; test run may be incomplete."))
            self.line("Last 80 lines of Buck output (full output in artifact):")
            for line in log.read_text(errors="replace").splitlines()[-80:]:
                self.line("  " + line)
        elif not failures:
            self.line("  No failed tests.")
        self.line("\n  Test overview\n  " + "-" * 13)
        passed = sum(r["status"] == 1 for r in self.results)
        skipped = sum(r["status"] in (3, 4) for r in self.results)
        self.line(f"  Passed    {passed}/{len(self.results)} (Buck test results)")
        self.line(f"  Failed    {len(failures)}")
        if skipped:
            self.line(f"  Skipped   {skipped}")
        if failures:
            self.line("\n  Failures:")
            for result in failures:
                self.line(f"    - {result['name']}")
        self.line(f"\n  Full log  {log}")
        self.costs.write(log.parent)
        self.line("")
        for line in self.costs.summary():
            self.line("  " + line)
        self.line(f"  Cost artifacts  {log.parent}")
        self.line("-" * 80)
        return code or int(bool(failures) or not self.ended or bool(error))


class Events:
    """Read Buck's gzip JSON event log while it is being appended."""

    def __init__(self, path):
        self.path = path
        self.offset = 0
        self.decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
        self.pending = b""

    def read(self, reporter):
        if not self.path.exists():
            return
        with self.path.open("rb") as stream:
            stream.seek(self.offset)
            while chunk := stream.read(65536):
                self.offset += len(chunk)
                self.pending += self.decoder.decompress(chunk)
                while b"\n" in self.pending:
                    line, self.pending = self.pending.split(b"\n", 1)
                    reporter.event(json.loads(line))


def main():
    directory = Path(os.environ.get("CI_TEST_LOG_DIR", "ci-test-logs"))
    directory.mkdir(parents=True, exist_ok=True)
    log = directory / "buck.log"
    events = Events(directory / "events.json.gz")
    events.path.unlink(missing_ok=True)
    reporter = Reporter()
    arguments = test_arguments(sys.argv[1:], directory)
    command = ["buck2", "test", "--console", "simple", "--event-log", str(events.path), *arguments]
    # Captured test output must never execute GitHub workflow commands.
    token = uuid.uuid4().hex
    if os.environ.get("GITHUB_ACTIONS") == "true":
        print(f"::stop-commands::{token}", flush=True)
    error = None
    code = 1
    try:
        with log.open("w") as output:
            with subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT) as child:
                previous = signal.signal(signal.SIGTERM, lambda *_: child.send_signal(signal.SIGTERM))
                try:
                    next_progress = 0
                    while True:
                        events.read(reporter)
                        if child.poll() is not None:
                            events.read(reporter)
                            break
                        if time.monotonic() >= next_progress:
                            reporter.progress()
                            next_progress = time.monotonic() + 10
                        time.sleep(0.1)
                    code = child.returncode
                except (KeyboardInterrupt, Exception) as exc:
                    child.terminate()
                    try:
                        child.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait()
                    error = f"Runner interrupted or could not read Buck events: {exc}"
                finally:
                    signal.signal(signal.SIGTERM, previous)
    except OSError as exc:
        error = str(exc)
    try:
        return reporter.finish(code, log, error)
    finally:
        if os.environ.get("GITHUB_ACTIONS") == "true":
            print(f"::{token}::", flush=True)


if __name__ == "__main__":
    sys.exit(main())
