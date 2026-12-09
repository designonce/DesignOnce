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
NIGHTLY_SOURCE = {
    "source": "git-subdir",
    "url": "designonce/golf-live",
    "path": "plugins/design-once",
    "ref": "nightly",
}


def run(command: list[str], cwd: Path, env: dict[str, str], *, valid: bool = True) -> dict:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, timeout=180)
    if (result.returncode == 0) != valid:
        raise ValueError(f"{command} exited {result.returncode}:\n{result.stdout}\n{result.stderr}")
    if valid or command[: len(CLAUDE)] == CLAUDE:
        return json.loads(result.stdout)
    if "invalid marketplace file" not in result.stderr or "MarketplacePluginPolicy" not in result.stderr:
        raise ValueError(f"Codex did not report the expected policy schema error:\n{result.stderr}")
    return {}


def render(oss: Path, tree: Path, channel: str) -> tuple[str, str]:
    version = "0.2.0" if channel == "full" else "0.2.0.dev20261127000000"
    tag = f"v{version}" if channel == "nightly" else channel
    launcher = f"https://github.com/designonce/golf-live/releases/download/{tag}/design_once-{version}-py3-none-any.whl"
    tree.mkdir(exist_ok=True)
    publish_marketplace.write_tree(oss, tree, channel, version, {"linux": "schema-check"}, "a" * 40, launcher)
    return version, publish_marketplace.codex_version(version)


def check(oss: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="golf-marketplace-check-") as temporary:
        root = Path(temporary)
        env = {
            **os.environ,
            "HOME": str(root / "home"),
            "XDG_CONFIG_HOME": str(root / "config"),
            "CODEX_HOME": str(root / "codex"),
            "CLAUDE_CONFIG_DIR": str(root / "claude"),
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        }
        for folder in ("home", "config", "codex", "claude"):
            (root / folder).mkdir()
        for client, expected in ((CODEX, f"codex-cli {CODEX_VERSION}"), (CLAUDE, f"{CLAUDE_VERSION} (Claude Code)")):
            result = subprocess.run(
                [*client, "--version"], cwd=root, env=env, capture_output=True, text=True, timeout=180, check=True
            )
            if result.stdout.strip() != expected:
                raise ValueError(f"Expected {expected}, got {result.stdout!r}")

        # The fixture uses a local git repository only. The publisher still writes the production URL.
        tree = root / "marketplace"
        nightly = root / "nightly"
        nightly_version, nightly_codex = render(oss, nightly, "nightly")
        subprocess.run(["git", "-C", str(nightly), "init", "-b", "nightly"], check=True, capture_output=True)
        git_env = {
            **env,
            "GIT_AUTHOR_NAME": "Marketplace check",
            "GIT_COMMITTER_NAME": "Marketplace check",
            "GIT_AUTHOR_EMAIL": "check@example.invalid",
            "GIT_COMMITTER_EMAIL": "check@example.invalid",
        }
        subprocess.run(["git", "-C", str(nightly), "add", "--all"], check=True, env=git_env, capture_output=True)
        subprocess.run(
            ["git", "-C", str(nightly), "commit", "-m", "Nightly fixture"], check=True, env=git_env, capture_output=True
        )
        _, full_codex = render(oss, tree, "full")
        for path in (tree / ".claude-plugin/marketplace.json", tree / ".agents/plugins/marketplace.json"):
            catalog = json.loads(path.read_text())
            entries = catalog["plugins"]
            if [entry["name"] for entry in entries] != ["design-once", "design-once-nightly"] or entries[1][
                "source"
            ] != NIGHTLY_SOURCE:
                raise ValueError(f"Incorrect production nightly source in {path}: {entries}")
        # The main working tree is the marketplace source; nightly is a ref in the same repository.
        subprocess.run(["git", "-C", str(tree), "init", "-b", "main"], check=True, capture_output=True)
        subprocess.run(
            ["git", "-C", str(tree), "remote", "add", "fixture", str(nightly)], check=True, capture_output=True
        )
        subprocess.run(
            ["git", "-C", str(tree), "fetch", "fixture", "nightly:nightly"],
            check=True,
            env=git_env,
            capture_output=True,
        )
        # Point the fixture at its own repository, not the separate nightly working tree.
        for path in (tree / ".claude-plugin/marketplace.json", tree / ".agents/plugins/marketplace.json"):
            catalog = json.loads(path.read_text())
            catalog["plugins"][1]["source"]["url"] = tree.as_uri()
            path.write_text(json.dumps(catalog))
        subprocess.run(["git", "-C", str(tree), "add", "--all"], check=True, env=git_env, capture_output=True)
        subprocess.run(
            ["git", "-C", str(tree), "commit", "-m", "Full fixture"], check=True, env=git_env, capture_output=True
        )

        for channel, folder, expected_name in (
            ("full", tree, "design-once"),
            ("nightly", nightly, "design-once-nightly"),
        ):
            for kind in (".claude-plugin", ".codex-plugin"):
                manifest = json.loads((folder / "plugins/design-once" / kind / "plugin.json").read_text())
                if manifest["name"] != expected_name:
                    raise ValueError(f"{channel} {kind} manifest has the wrong name")
                if channel == "nightly":
                    label = (
                        manifest.get("interface", {}).get("displayName")
                        if kind == ".codex-plugin"
                        else manifest.get("displayName")
                    )
                    if label != "Design once (nightly)":
                        raise ValueError(f"{channel} {kind} manifest has the wrong display name")
            for manifest in (
                folder / ".claude-plugin/marketplace.json",
                folder / "plugins/design-once/.claude-plugin/plugin.json",
            ):
                report = run([*CLAUDE, "plugin", "validate", str(manifest), "--json"], root, env)
                if not report["success"]:
                    raise ValueError(f"Claude rejected {manifest}: {report}")

        run([*CODEX, "plugin", "marketplace", "add", str(tree), "--json"], root, env)
        listing = run([*CODEX, "plugin", "list", "--marketplace", "golf-live", "--available", "--json"], root, env)
        if [(p["pluginId"], p["version"]) for p in listing["available"]] != [
            ("design-once@golf-live", full_codex),
            ("design-once-nightly@golf-live", None),
        ] or listing["available"][1]["source"] != {**NIGHTLY_SOURCE, "url": tree.as_uri()}:
            raise ValueError(f"Codex did not discover both entries: {listing}")
        installed = run([*CODEX, "plugin", "add", "design-once-nightly@golf-live", "--json"], root, env)
        if installed["version"] != nightly_codex or installed["pluginId"] != "design-once-nightly@golf-live":
            raise ValueError(f"Codex installed the wrong nightly plugin: {installed}")
        installed_path = Path(installed["installedPath"])
        if (
            json.loads((installed_path / ".codex-plugin/plugin.json").read_text())["interface"]["displayName"]
            != "Design once (nightly)"
        ):
            raise ValueError("Codex did not install the nightly display name")
        print("PASS full: both entries; nightly: installed Codex version; Claude manifests", flush=True)

        (root / "codex-nightly").mkdir()
        nightly_env = {**env, "CODEX_HOME": str(root / "codex-nightly")}
        run([*CODEX, "plugin", "marketplace", "add", str(nightly), "--json"], root, nightly_env)
        listing = run(
            [*CODEX, "plugin", "list", "--marketplace", "golf-live", "--available", "--json"], root, nightly_env
        )
        if [(p["pluginId"], p["version"]) for p in listing["available"]] != [
            ("design-once-nightly@golf-live", nightly_codex)
        ]:
            raise ValueError(f"Codex did not discover the nightly catalog: {listing}")

        branch = root / "branch"
        render(oss, branch, "branch-schema-check")
        for kind in (".claude-plugin", ".codex-plugin"):
            if json.loads((branch / "plugins/design-once" / kind / "plugin.json").read_text())["name"] != "design-once":
                raise ValueError(f"Branch {kind} manifest has the wrong name")
        for kind, catalog_path in (
            ("claude", branch / ".claude-plugin/marketplace.json"),
            ("codex", branch / ".agents/plugins/marketplace.json"),
        ):
            catalog = json.loads(catalog_path.read_text())
            if [p["name"] for p in catalog["plugins"]] != ["design-once"]:
                raise ValueError(f"{kind} branch catalog is not single-entry")
        for manifest in (
            branch / ".claude-plugin/marketplace.json",
            branch / "plugins/design-once/.claude-plugin/plugin.json",
        ):
            report = run([*CLAUDE, "plugin", "validate", str(manifest), "--json"], root, env)
            if not report["success"]:
                raise ValueError(f"Claude rejected {manifest}: {report}")
        (root / "codex-branch").mkdir()
        branch_env = {**env, "CODEX_HOME": str(root / "codex-branch")}
        run([*CODEX, "plugin", "marketplace", "add", str(branch), "--json"], root, branch_env)
        listing = run(
            [*CODEX, "plugin", "list", "--marketplace", "golf-live", "--available", "--json"], root, branch_env
        )
        if [(p["pluginId"], p["version"]) for p in listing["available"]] != [
            ("design-once@golf-live", "0.2.0-dev.20261127000000")
        ]:
            raise ValueError(f"Codex did not discover the branch plugin: {listing}")

        codex_manifest = branch / ".agents/plugins/marketplace.json"
        catalog = json.loads(codex_manifest.read_text())
        catalog["plugins"][0]["policy"] = "public"
        codex_manifest.write_text(json.dumps(catalog))
        bad_env = {**env, "CODEX_HOME": str(root / "codex-invalid")}
        (root / "codex-invalid").mkdir()
        run([*CODEX, "plugin", "marketplace", "add", str(branch), "--json"], root, bad_env, valid=False)

        claude_manifest = branch / ".claude-plugin/marketplace.json"
        catalog = json.loads(claude_manifest.read_text())
        catalog["owner"] = "Design Once"
        claude_manifest.write_text(json.dumps(catalog))
        report = run([*CLAUDE, "plugin", "validate", str(claude_manifest), "--json"], root, env, valid=False)
        if report["success"] or not any(error["path"] == "owner" for error in report["manifest"]["errors"]):
            raise ValueError(f"Claude did not report the expected owner schema error: {report}")
        print("PASS branch and malformed marketplaces", flush=True)


def main() -> None:
    to_repository_root()
    try:
        check(publish_marketplace.oss_root().resolve())
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(f"marketplace check failed: {error}") from error


if __name__ == "__main__":
    main()
