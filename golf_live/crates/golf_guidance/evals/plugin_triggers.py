# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare first-turn CAD skill activation in isolated Claude Code sessions.

Adapted from skill-creator/scripts/run_eval.py (Copyright Anthropic, PBC; Apache-2.0,
https://github.com/anthropics/skills): the read loop over the process output, --include-partial-messages,
stream_event content_block_start/input_json_delta/content_block_stop, kill before
executing the first tool call by default. In --follow-to-golf mode, allow earlier
non-golf tools and kill before the first golf-related call.
"""

import argparse
import json
import os
import re
import select
import signal
import subprocess
import time
from pathlib import Path

DEFAULT_SCRATCH = Path.home() / ".cache/golf-scratch/golf-triggers"


def classify(tool: str, tool_input: dict) -> str:
    if tool == "Skill":
        skill = tool_input.get("skill", "")
        if re.search(r"(?:^|:)golf$", skill):
            return "golf-skill"
        if re.search(r"(?:^|:)design-once$", skill):
            return "design-once-skill"
    if tool == "Bash" and re.search(r"(?:^|[;&|\n]\s*)golf(?:\s|$)", tool_input.get("command", "")):
        return "golf-command"
    return "other"


def make_step_files(cwd: Path, files: dict) -> None:
    """Place small STEP point fixtures in each independent throwaway project."""
    cwd.mkdir(parents=True, exist_ok=True)
    for filename, (x, y, z) in files.items():
        if Path(filename).name != filename or not filename.endswith(".step"):
            raise ValueError(f"invalid STEP fixture name: {filename}")
        (cwd / filename).write_text(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('fixture'),'2;1');\n"
            f"FILE_NAME('{filename}','2026-12-02T00:00:00',('eval'),('eval'),'','','');\n"
            "FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n"
            f"#1=CARTESIAN_POINT('fixture',({x}.,{y}.,{z}.));\n"
            "ENDSEC;\nEND-ISO-10303-21;\n"
        )


def run(query: str, plugin: Path, cwd: Path, timeout: int, model: str, follow_to_golf: bool = False) -> dict:
    """Stop before the first tool, or follow calls until the first golf action."""
    cwd.mkdir(parents=True, exist_ok=True)
    cmd = [
        "claude",
        "-p",
        query,
        "--model",
        model,
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--max-turns",
        "4" if follow_to_golf else "1",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--tools",
        "Skill,Bash",
        "--permission-mode",
        "dontAsk",
        "--permission-prompts",
        "none",
    ]
    cmd += ["--plugin-dir", str(plugin.resolve())]
    env = {k: v for k, v in os.environ.items() if k != "CLAUDECODE"}
    # A private, empty cwd prevents reading the repository. Keep Claude's auth
    # in its normal location; --setting-sources excludes user/project plugins.
    proc = subprocess.Popen(
        cmd,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
    )
    outcome = {"decision": "error", "tool": None, "input": None, "tools_before_golf": None}
    prior_tools = 0
    pending = None
    partial = ""
    buffer = b""
    deadline = time.monotonic() + timeout
    try:
        while time.monotonic() < deadline:
            ready, _, _ = select.select([proc.stdout], [], [], min(1, max(0, deadline - time.monotonic())))
            if not ready:
                if proc.poll() is not None:
                    break
                continue
            chunk = os.read(proc.stdout.fileno(), 8192)
            if not chunk:
                break
            buffer += chunk
            while b"\n" in buffer:
                line, buffer = buffer.split(b"\n", 1)
                try:
                    event = json.loads(line)
                except (ValueError, UnicodeDecodeError):
                    continue
                if event.get("type") == "stream_event":
                    se = event.get("event", {})
                    kind = se.get("type")
                    if kind == "content_block_start":
                        block = se.get("content_block", {})
                        if block.get("type") == "tool_use":
                            pending = block.get("name")
                            partial = ""
                            # The runner only exposes Skill and Bash.
                            if pending not in ("Skill", "Bash"):
                                outcome = {
                                    "decision": "other",
                                    "tool": pending,
                                    "input": None,
                                    "tools_before_golf": None,
                                }
                                return outcome
                    elif kind == "content_block_delta" and pending:
                        delta = se.get("delta", {})
                        if delta.get("type") == "input_json_delta":
                            partial += delta.get("partial_json", "")
                            try:
                                tool_input = json.loads(partial)
                            except ValueError:
                                continue
                            decision = classify(pending, tool_input)
                            if decision != "other":
                                return {
                                    "decision": decision,
                                    "tool": pending,
                                    "input": tool_input,
                                    "tools_before_golf": prior_tools,
                                }  # Before golf executes.
                            if not follow_to_golf:
                                return {
                                    "decision": decision,
                                    "tool": pending,
                                    "input": tool_input,
                                    "tools_before_golf": None,
                                }
                    elif kind == "content_block_stop" and pending:
                        try:
                            tool_input = json.loads(partial)
                        except ValueError:
                            tool_input = {}
                        decision = classify(pending, tool_input)
                        if decision != "other" or not follow_to_golf:
                            return {
                                "decision": decision,
                                "tool": pending,
                                "input": tool_input,
                                "tools_before_golf": prior_tools if decision != "other" else None,
                            }
                        prior_tools += 1
                        pending = None
                    elif kind == "message_stop" and not follow_to_golf:
                        outcome = {"decision": "none", "tool": None, "input": None, "tools_before_golf": None}
                        return outcome
                elif event.get("type") == "assistant":
                    # Some versions emit the full assistant message without a
                    # content_block_stop. A partial tool start must precede it.
                    blocks = event.get("message", {}).get("content", [])
                    for block in blocks:
                        if block.get("type") == "tool_use" and not follow_to_golf:
                            if pending != block.get("name"):
                                outcome = {
                                    "decision": "error",
                                    "tool": "late-tool-event",
                                    "input": None,
                                    "tools_before_golf": None,
                                }
                            else:
                                tool_input = block.get("input", {})
                                decision = classify(pending, tool_input)
                                outcome = {
                                    "decision": decision,
                                    "tool": pending,
                                    "input": tool_input,
                                    "tools_before_golf": 0 if decision != "other" else None,
                                }
                            return outcome
                    if not follow_to_golf and not any(b.get("type") == "tool_use" for b in blocks):
                        return {"decision": "none", "tool": None, "input": None, "tools_before_golf": None}
                elif event.get("type") == "result":
                    return {
                        "decision": "none",
                        "tool": None,
                        "input": None,
                        "tools_before_golf": None,
                        "observed_tools": prior_tools,
                    }
        outcome["error"] = "timeout" if proc.poll() is None else f"exit {proc.returncode}"
        return outcome
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGKILL)
        _, stderr = proc.communicate()
        if outcome["decision"] == "error":
            outcome["stderr"] = stderr.decode(errors="replace")[-1500:]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--main-plugin", type=Path, required=True)
    parser.add_argument("--final-plugin", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, default=DEFAULT_SCRATCH)
    parser.add_argument("--eval-set", type=Path, default=Path(__file__).with_name("triggers.json"))
    parser.add_argument("--runs", type=int, default=2)
    parser.add_argument("--timeout", type=int, default=75)
    parser.add_argument("--model", default="claude-sonnet-5-5")
    parser.add_argument("--ids", nargs="*", help="Optional subset of request IDs")
    parser.add_argument(
        "--follow-to-golf",
        action="store_true",
        help="Allow non-golf tools, count them, stop before the first golf action",
    )
    args = parser.parse_args()
    scratch = args.scratch.resolve()
    if not scratch.is_relative_to(DEFAULT_SCRATCH.resolve()):
        parser.error(f"scratch must be under {DEFAULT_SCRATCH}")
    configs = [("main", args.main_plugin), ("final", args.final_plugin)]
    for _, plugin in configs:
        if not (plugin / ".claude-plugin/plugin.json").is_file():
            parser.error(f"not a plugin folder: {plugin}")
        if not plugin.resolve().is_relative_to(scratch):
            parser.error(f"plugin must be copied under {scratch}: {plugin}")
    items = json.loads(args.eval_set.read_text())
    if args.ids:
        items = [item for item in items if item["id"] in args.ids]
    if not items or args.runs < 1:
        parser.error("no requests or runs")
    results = []
    for name, plugin in configs:
        for item in items:
            for index in range(args.runs):
                # Isolated cwd and new process/session for every trial.
                cwd = scratch / "working" / name / item["id"] / str(index)
                record = {
                    "config": name,
                    "id": item["id"],
                    "should_trigger": item["should_trigger"],
                    "query": item["query"],
                    "run": index,
                }
                make_step_files(cwd, item.get("files", {}))
                record.update(run(item["query"], plugin, cwd, args.timeout, args.model, args.follow_to_golf))
                results.append(record)
                with (scratch / "progress.jsonl").open("a") as progress:
                    progress.write(json.dumps(record) + "\n")
                print(f"{name:11} {item['id']:16} {index}: {record['decision']}", flush=True)
    output = scratch / "results.json"
    output.write_text(json.dumps(results, indent=2) + "\n")
    print(f"Results: {output}")
    print("| Configuration | CAD requests | Near misses | Invalid |")
    print("| --- | ---: | ---: | ---: |")
    for name, _ in configs:
        group = [r for r in results if r["config"] == name]
        # Switching channels correctly activates design-once; only golf task
        # activation is a false positive for that one negative case.
        positive = [r for r in group if r["should_trigger"] and r["decision"] != "error"]
        negative = [r for r in group if not r["should_trigger"] and r["decision"] != "error"]
        activated = lambda r: r["decision"] in ("golf-skill", "design-once-skill", "golf-command")
        false_positive = lambda r: (
            r["decision"] in ("golf-skill", "golf-command") if r["id"] == "channel" else activated(r)
        )
        print(
            f"| {name} | {sum(map(activated, positive))}/{len(positive)} | "
            f"{sum(map(false_positive, negative))}/{len(negative)} | "
            f"{sum(r['decision'] == 'error' for r in group)} |"
        )
        channel = [r["decision"] for r in group if r["id"] == "channel"]
        if channel:
            print(f"  Channel-only: {channel}")


if __name__ == "__main__":
    main()
