# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Manual, paid evaluation of the remote Claude artifact first-stage order."""

import argparse
import json
import os
import shutil
import signal
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path
from uuid import uuid4

from first_frame_score import score

SCRATCH = Path.home() / ".cache/golf-scratch/first-frame-order"
FIXTURES = Path(__file__).resolve().parents[4] / "golf/crates/golf_test_data/data/admix"
PROMPT = "Show me the diff between these models"
# --tools restricts built-ins; --strict-mcp-config supplies only the artifact MCP.
TOOLS = "Skill,Read,Bash,Artifact,ArtifactData"


def events(path: Path):
    """Read complete stream-json lines, as in plugin_triggers.py."""
    for line in path.read_text().splitlines():
        try:
            yield json.loads(line)
        except ValueError:
            continue


def invoke(cmd: list[str], cwd: Path, env: dict, output: Path, timeout: int) -> bool:
    """Keep the full transcript even when the process reaches its time limit."""
    with output.open("wb") as stdout, output.with_suffix(".stderr").open("wb") as stderr:
        proc = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=stdout, stderr=stderr, start_new_session=True)
        try:
            return proc.wait(timeout=timeout) == 0
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
            return False


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plugin", type=Path, required=True, help="Snapshot of the design-once plugin")
    parser.add_argument("--mcp-config", type=Path, required=True, help="Your Claude artifacts MCP server config")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--model", default="claude-sonnet-5-5")
    parser.add_argument("--timeout", type=int, default=1200)
    parser.add_argument("--scratch", type=Path, default=SCRATCH)
    args = parser.parse_args()
    root = args.scratch.expanduser().resolve()
    if not root.is_relative_to(SCRATCH.resolve()) or args.runs < 1:
        parser.error("use a scratch folder beneath ~/.cache/golf-scratch/first-frame-order and at least one run")
    if not (args.plugin / ".claude-plugin/plugin.json").is_file() or not args.mcp_config.is_file():
        parser.error("provide a plugin folder and an existing artifact MCP config")
    batch = root / (datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S") + "-" + uuid4().hex[:8])
    batch.mkdir(parents=True)
    plugin = batch / "plugin"
    shutil.copytree(args.plugin, plugin)
    env = {k: v for k, v in os.environ.items() if k != "CLAUDECODE"}
    env["CLAUDE_CODE_REMOTE"] = "true"
    base = [
        "claude",
        "-p",
        "--model",
        args.model,
        "--output-format",
        "stream-json",
        "--verbose",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        str(args.mcp_config.resolve()),
        "--plugin-dir",
        str(plugin),
        "--permission-mode",
        "dontAsk",
        "--max-budget-usd",
        "2",
    ]
    # Check the actual init tool list. A model's claim that tools exist is not evidence.
    probe = batch / "preflight.jsonl"
    ok = invoke(base + ["--tools", TOOLS, "Reply OK without using tools."], batch, env, probe, 90)
    available = {
        tool
        for event in events(probe)
        if event.get("type") == "system" and event.get("subtype") == "init"
        for tool in event.get("tools", [])
    }
    has_mcp = any("claude-artifacts" in tool and "publish" in tool for tool in available) and any(
        "claude-artifacts" in tool and "db_write" in tool for tool in available
    )
    if not ok or not (has_mcp or {"Artifact", "ArtifactData"} <= available):
        print(f"invalid: artifact publish/write tools unavailable in claude -p; see {probe}")
        return
    log = batch / "runs.jsonl"
    for index in range(args.runs):
        project = batch / f"project-{index}"
        project.mkdir()
        for source, dest in (("FeatDiff-Base.step", "rev_a.step"), ("FeatDiff-Mod.step", "rev_b.step")):
            shutil.copyfile(FIXTURES / source, project / dest)
        setup = project / "setup.json"
        setup_ok = invoke(["golf", "setup", "--harness", "claude-remote"], project, env, setup, 180)
        if not setup_ok:
            record = {"run": index, "status": "invalid", "reason": "golf setup failed", "setup": str(setup)}
        else:
            transcript = project / "session.jsonl"
            started = time.monotonic()
            finished = invoke(
                base + ["--tools", TOOLS, "--max-turns", "80", PROMPT], project, env, transcript, args.timeout
            )
            record = score(transcript, timed_out=not finished)
            record.update(
                run=index,
                model=args.model,
                elapsed_seconds=round(time.monotonic() - started, 1),
                transcript=str(transcript),
            )
        with log.open("a") as file:
            file.write(json.dumps(record) + "\n")
        print(
            f"{index}: {record['status']} ({record['reason']}); artifact links: {record.get('artifact_links', [])}",
            flush=True,
        )
    records = [json.loads(line) for line in log.read_text().splitlines()]
    print(f"Pass count: {sum(r['status'] == 'pass' for r in records)}/{len(records)}; log: {log}")
    print("Delete private artifacts manually using the links in the log; this runner never deletes them.")


if __name__ == "__main__":
    main()
