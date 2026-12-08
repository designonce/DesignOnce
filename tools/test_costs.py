#!/usr/bin/env python3
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Report test and build costs from Buck's existing JSON event log."""

import argparse
import csv
import gzip
import json
from pathlib import Path


def target_name(owner):
    label = owner.get("label", {})
    return f"{label['package']}:{label['name']}" if label else "anonymous action"


def seconds(value):
    return value / 1_000_000 if value is not None else None


class Costs:
    def __init__(self):
        self.actions = []
        self.tests = []
        self.configurations = {}
        self.ended = False

    def event(self, record):
        data = record.get("Event", {}).get("data", {})
        instant = data.get("Instant", {}).get("data", {})
        if "EndOfTestResults" in instant:
            self.ended = True
        configuration = instant.get("ConfigurationCreated", {}).get("cfg")
        if configuration:
            self.configurations[configuration["full_name"]] = configuration.get("constraint", [])
        result = instant.get("TestResult")
        if result and result["status"] != 9:
            self.tests.append(
                {
                    "test": result["name"],
                    "configuration": result.get("target_label", {}).get("configuration", {}).get("full_name", ""),
                    "status": result["status"],
                    "duration_s": seconds(result.get("duration_us")),
                }
            )
        action = data.get("SpanEnd", {}).get("data", {}).get("ActionExecution", {})
        commands = action.get("commands", [])
        if not commands:
            return
        owner = action.get("key", {}).get("owner", {}).get("TargetLabel", {})
        row = {
            "target": target_name(owner),
            "configuration": owner.get("configuration", {}).get("full_name", ""),
            "category": action.get("name", {}).get("category", ""),
            "identifier": action.get("name", {}).get("identifier", ""),
            "failed": action.get("failed", False),
            "action_wall_s": seconds(action.get("wall_time_us")),
            "commands": len(commands),
            "cache_hits": 0,
            "execution_s": None,
            "queue_s": None,
            "input_materialization_s": None,
        }
        for command in commands:
            details = command.get("details") or {}
            remote = details.get("command_kind", {}).get("command", {}).get("RemoteCommand", {})
            if remote.get("cache_hit", False):
                # Cache hits carry execution metadata from the original build, not this run.
                row["cache_hits"] += 1
                continue
            metadata = details.get("metadata") or {}
            for field, key in (
                ("execution_s", "execution_time_us"),
                ("queue_s", "queue_duration_us"),
                ("input_materialization_s", "input_materialization_duration_us"),
            ):
                value = seconds(metadata.get(key))
                if value is not None:
                    row[field] = (row[field] or 0) + value
        self.actions.append(row)

    def matrix(self):
        groups = {}
        for action in self.actions:
            key = action["target"], action["configuration"]
            row = groups.setdefault(
                key,
                {
                    "target": key[0],
                    "configuration": key[1],
                    "actions": 0,
                    "commands": 0,
                    "cache_hits": 0,
                    "execution_s": None,
                    "queue_s": None,
                    "constraints": json.dumps(self.configurations.get(key[1]), sort_keys=True),
                },
            )
            row["actions"] += 1
            for field in ("commands", "cache_hits", "execution_s", "queue_s"):
                if action[field] is not None:
                    row[field] = (row[field] or 0) + action[field]
        return [groups[key] for key in sorted(groups)]

    def write(self, directory):
        directory.mkdir(parents=True, exist_ok=True)
        for name, rows, fields in (
            ("test-costs.csv", self.tests, ["test", "configuration", "status", "duration_s"]),
            (
                "build-costs.csv",
                self.actions,
                [
                    "target",
                    "configuration",
                    "category",
                    "identifier",
                    "failed",
                    "action_wall_s",
                    "commands",
                    "cache_hits",
                    "execution_s",
                    "queue_s",
                    "input_materialization_s",
                ],
            ),
            (
                "build-configurations.csv",
                self.matrix(),
                [
                    "target",
                    "configuration",
                    "actions",
                    "commands",
                    "cache_hits",
                    "execution_s",
                    "queue_s",
                    "constraints",
                ],
            ),
        ):
            with (directory / name).open("w", newline="") as output:
                writer = csv.DictWriter(output, fieldnames=fields)
                writer.writeheader()
                writer.writerows(rows)
        (directory / "costs-summary.txt").write_text("\n".join(self.summary()) + "\n")

    def summary(self):
        yield f"Cost report: {len(self.tests)} test results, {len(self.actions)} command actions; test results ended: {self.ended}"
        yield "Durations below are sums of overlapping work, not elapsed time or predicted savings."
        yield "Build execution excludes remote cache hits; blank CSV durations mean unavailable metadata."
        yield "Slowest tests (reported duration):"
        for test in sorted(self.tests, key=lambda row: row["duration_s"] or 0, reverse=True)[:5]:
            duration = test["duration_s"]
            yield f"  {duration:.3f}s {test['test']}" if duration is not None else f"  unknown {test['test']}"
        yield "Largest build costs (execution / queue seconds, summed per target and configuration):"
        matrix = self.matrix()
        for row in sorted(matrix, key=lambda row: row["execution_s"] or 0, reverse=True)[:5]:
            execution = f"{row['execution_s']:.3f}" if row["execution_s"] is not None else "unknown"
            queue = f"{row['queue_s']:.3f}" if row["queue_s"] is not None else "unknown"
            yield f"  {execution} / {queue} {row['target']} {row['configuration']}"
        counts = {}
        for action in self.actions:
            if action["category"] == "rustc":
                counts.setdefault(action["target"], set()).add(action["configuration"])
        counts = {target: len(configurations) for target, configurations in counts.items()}
        yield "Most Rust compile configurations observed (including cache hits):"
        for target, count in sorted(counts.items(), key=lambda item: (-item[1], item[0]))[:5]:
            yield f"  {count} {target}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("events", type=Path, help="Buck JSON or gzip JSON log; use buck2 log show for binary logs")
    parser.add_argument("--output-dir", type=Path, default=Path("test-costs"))
    arguments = parser.parse_args()
    costs = Costs()
    opener = gzip.open if arguments.events.suffix == ".gz" else open
    with opener(arguments.events, "rt") as stream:
        for line in stream:
            if line.strip():
                costs.event(json.loads(line))
    costs.write(arguments.output_dir)
    print("\n".join(costs.summary()))


if __name__ == "__main__":
    main()
