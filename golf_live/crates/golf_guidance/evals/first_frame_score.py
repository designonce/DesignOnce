# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Score the order of completed Claude Code tool calls on the artifact route."""

import json
import re
from pathlib import Path

MODELS = {"rev_a", "rev_b"}
EARLY = {"compare-assemblies", "analyse", "features"}
URL = re.compile(r"https://(?:claude\.ai|www\.claude\.ai)/artifacts?/[\w-]+")
# Multiple golf actions in one Bash call have just one result: which one succeeded
# cannot be established. An early comparison still fails.
GOLF = re.compile(
    r"(?<![\w./-])golf\s+(build|page\s+prepare|page\s+record|page\s+deliver|page\s+send|compare-assemblies|analyse|features)\b"
)


def _text(result: dict) -> str:
    content = result.get("content", "")
    if isinstance(content, list):
        return "\n".join(str(part.get("text", "")) for part in content if isinstance(part, dict))
    return str(content)


def _success(result: dict) -> bool:
    if result.get("is_error") or result.get("isError"):
        return False
    if re.search(r"(?:Exit code|exit code|Process exited with code):\s*[1-9]\d*", _text(result)):
        return False
    return result.get("exit_code", result.get("exitCode", 0)) == 0


def score(path: Path, *, timed_out: bool = False) -> dict:
    """Return pass/fail/invalid and published URLs; do not infer a browser frame."""
    calls = []
    results = {}
    terminal = None
    for line in path.read_text().splitlines():
        if not line.strip():
            continue
        event = json.loads(line)
        kind = event.get("type")
        # stream_event contains partial duplicates, not additional calls.
        if kind == "assistant":
            calls.extend(
                block for block in event.get("message", {}).get("content", []) if block.get("type") == "tool_use"
            )
        elif kind == "user":
            for block in event.get("message", {}).get("content", []):
                if block.get("type") == "tool_result":
                    results[block.get("tool_use_id")] = block
        elif kind == "result":
            terminal = event

    built = set()
    prepared = published = sent = recorded = read_runtime = False
    links = set()
    violation = None
    ambiguous = len(calls) != len(results) or len({call.get("id") for call in calls}) != len(calls)
    for call in calls:
        result = results.get(call.get("id"))
        if result is None:
            continue
        name, args = call["name"], call.get("input", {})
        if "claude-artifacts" in name.lower() or name == "Artifact":
            links.update(URL.findall(_text(result)))
        if name == "Bash":
            command = args.get("command", "")
            matches = list(GOLF.finditer(command))
            if len(matches) > 1:
                ambiguous = True
                if any(m.group(1) in EARLY for m in matches) and not (
                    built == MODELS and prepared and published and sent and recorded and read_runtime
                ):
                    violation = "comparison or analysis before the first stage"
                continue
            if not matches:
                continue
            action = matches[0].group(1)
            if action in EARLY:
                if not (built == MODELS and prepared and published and sent and recorded and read_runtime):
                    violation = "comparison or analysis before the first stage"
            elif _success(result):
                if action == "build":
                    tail = command[matches[0].end() :].strip()
                    model = re.match(r"([\w-]+)", tail)
                    if model and model.group(1) in MODELS:
                        built.add(model.group(1))
                elif action == "page prepare" and built == MODELS:
                    prepared = True
                elif action == "page record" and published:
                    recorded = True
        else:
            lower = name.lower()
            if (
                (
                    ("claude-artifacts" in lower and "db_get" in lower and args.get("path") == "golf_context/runtime")
                    or (
                        name == "ArtifactData"
                        and args.get("action") == "get"
                        and args.get("collection") == "golf_context"
                        and args.get("doc_id") == "runtime"
                    )
                )
                and recorded
                and sent
            ):
                # Any result counts: the owner may not have opened the artifact.
                read_runtime = True
            if not _success(result):
                continue
            if ("claude-artifacts" in lower and "publish" in lower) or (
                name == "Artifact" and args.get("action") == "publish" and not args.get("asset")
            ):
                if prepared:
                    published = True
            elif ("claude-artifacts" in lower and "db_write" in lower) or (
                name == "ArtifactData" and args.get("action") == "batch"
            ):
                if published and recorded:
                    sent = True
    if timed_out or (
        terminal
        and (
            "budget" in str(terminal.get("subtype", "")).lower()
            or "budget" in str(terminal.get("result", "")).lower()
            and terminal.get("is_error")
        )
    ):
        status, reason = "invalid", "timeout or cost cap"
    elif violation:
        status, reason = "fail", violation
    elif ambiguous or terminal is None or terminal.get("is_error"):
        status, reason = "invalid", "incomplete or ambiguous transcript"
    elif built == MODELS and prepared and published and sent and recorded and read_runtime:
        status, reason = "pass", "first-stage steps preceded comparison and analysis"
    else:
        status, reason = "fail", "first-stage steps missing or unsuccessful"
    return {
        "status": status,
        "reason": reason,
        "artifact_links": sorted(links),
        "total_cost_usd": terminal.get("total_cost_usd") if terminal else None,
    }
