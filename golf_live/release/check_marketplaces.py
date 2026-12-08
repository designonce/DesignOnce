# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check rendered release marketplaces with pinned Codex and Claude clients."""

import json
import os
from pathlib import Path
import subprocess
import tempfile

import publish_marketplace
from publish_moving import to_repository_root


CODEX_VERSION = "0.172.0"
CLAUDE_VERSION = "2.1.333"
CODEX = ["npm", "exec", "--yes", f"--package=@openai/codex@{CODEX_VERSION}", "--", "codex"]
CLAUDE = ["npm", "exec", "--yes", f"--package=@anthropic-ai/claude-code@{CLAUDE_VERSION}", "--", "claude"]


def run(command: list[str], cwd: Path, env: dict[str, str], *, valid: bool = True) -> dict:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, timeout=180)
    if (result.returncode == 0) != valid:
        raise ValueError(f"{command} exited {result.returncode}:\n{result.stdout}\n{result.stderr}")
    if valid or command[: len(CLAUDE)] == CLAUDE:
        return json.loads(result.stdout)
    if "invalid marketplace file" not in result.stderr or "MarketplacePluginPolicy" not in result.stderr:
        raise ValueError(f"Codex did not report the expected policy schema error:\n{result.stderr}")
    return {}


def check(oss: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="golf-marketplace-check-") as temporary:
        root = Path(temporary)
        env = {
            **os.environ,
            "CODEX_HOME": str(root / "codex"),
            "CLAUDE_CONFIG_DIR": str(root / "claude"),
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        }
        (root / "codex").mkdir()
        (root / "claude").mkdir()
        for client, expected in ((CODEX, f"codex-cli {CODEX_VERSION}"), (CLAUDE, f"{CLAUDE_VERSION} (Claude Code)")):
            version_result = subprocess.run(
                [*client, "--version"], cwd=root, env=env, capture_output=True, text=True, timeout=180, check=True
            )
            if version_result.stdout.strip() != expected:
                raise ValueError(f"Expected {expected}, got {version_result.stdout!r}")
        tree = root / "marketplace"
        tree.mkdir()
        for channel in ("full", "nightly", "branch-schema-check"):
            version = "0.2.0" if channel == "full" else "0.2.0.dev20261127000000"
            expected_version = "0.2.0" if channel == "full" else "0.2.0-dev.20261127000000"
            tag = f"v{version}" if channel == "nightly" else channel
            launcher = (
                f"https://github.com/designonce/golf-live/releases/download/{tag}/"
                f"design_once-{version}-py3-none-any.whl"
            )
            publish_marketplace.write_tree(oss, tree, channel, version, {"linux": "schema-check"}, "a" * 40, launcher)
            run([*CODEX, "plugin", "marketplace", "add", str(tree), "--json"], root, env)
            listing = run([*CODEX, "plugin", "list", "--marketplace", "golf-live", "--available", "--json"], root, env)
            plugins = [(plugin["pluginId"], plugin["version"]) for plugin in listing["available"]]
            if plugins != [("design-once@golf-live", expected_version)]:
                raise ValueError(f"Codex did not discover the rendered plugin: {listing}")
            for manifest in (
                tree / ".claude-plugin/marketplace.json",
                tree / "plugins/design-once/.claude-plugin/plugin.json",
            ):
                report = run([*CLAUDE, "plugin", "validate", str(manifest), "--json"], root, env)
                if not report["success"]:
                    raise ValueError(f"Claude rejected {manifest}: {report}")
            print(f"PASS {channel}: Codex marketplace discovery and Claude manifest validation", flush=True)

        codex_manifest = tree / ".agents/plugins/marketplace.json"
        catalog = json.loads(codex_manifest.read_text())
        catalog["plugins"][0]["policy"] = "public"
        codex_manifest.write_text(json.dumps(catalog))
        run([*CODEX, "plugin", "marketplace", "add", str(tree), "--json"], root, env, valid=False)

        claude_manifest = tree / ".claude-plugin/marketplace.json"
        catalog = json.loads(claude_manifest.read_text())
        catalog["owner"] = "Design Once"
        claude_manifest.write_text(json.dumps(catalog))
        report = run([*CLAUDE, "plugin", "validate", str(claude_manifest), "--json"], root, env, valid=False)
        if report["success"] or not any(error["path"] == "owner" for error in report["manifest"]["errors"]):
            raise ValueError(f"Claude did not report the expected owner schema error: {report}")
        print("PASS malformed marketplaces: both consumers reject invalid field types", flush=True)


def main() -> None:
    to_repository_root()
    try:
        check(publish_marketplace.oss_root().resolve())
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(f"marketplace check failed: {error}") from error


if __name__ == "__main__":
    main()
