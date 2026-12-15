# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check rendered release marketplaces with pinned Codex and Claude clients."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import publish_marketplace


CODEX_VERSION = "0.172.0"
CLAUDE_VERSION = "2.1.333"
GIT_IDENTITY = {
    "GIT_AUTHOR_NAME": "Marketplace check",
    "GIT_COMMITTER_NAME": "Marketplace check",
    "GIT_AUTHOR_EMAIL": "check@example.invalid",
    "GIT_COMMITTER_EMAIL": "check@example.invalid",
}


def resolve_client(package: str, binary: str, expected: str, root: Path, env: dict[str, str]) -> str:
    """Use a provisioned client when configured, otherwise resolve the pinned npm package."""
    executable = env.get(f"GOLF_MARKETPLACE_{binary.upper()}")
    if executable is not None and Path(executable).is_absolute() and not os.access(executable, os.X_OK):
        print(f"Marketplace client {executable} unavailable, using npm for {package}", file=sys.stderr)
        executable = None
    if executable is None:
        result = subprocess.run(
            ["npm", "exec", "--yes", f"--package={package}", "--", "sh", "-c", 'command -v "$1"', "sh", binary],
            cwd=root,
            env=env,
            stdout=subprocess.PIPE,
            text=True,
            timeout=180,
            check=True,
        )
        executable = result.stdout.strip()
    if not Path(executable).is_absolute():
        raise ValueError(f"Expected an absolute path to {binary}, got {executable!r}")
    version = subprocess.run(
        [executable, "--version"], cwd=root, env=env, stdout=subprocess.PIPE, text=True, timeout=180, check=True
    ).stdout.strip()
    if version != expected:
        raise ValueError(f"Expected {expected}, got {version!r}")
    return executable


def run(command: list[str], cwd: Path, env: dict[str, str], *, valid: bool = True) -> dict:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, timeout=180)
    if (result.returncode == 0) != valid:
        raise ValueError(f"{command} exited {result.returncode}:\n{result.stdout}\n{result.stderr}")
    if valid or Path(command[0]).name == "claude":
        return json.loads(result.stdout)
    if "invalid marketplace file" not in result.stderr or "MarketplacePluginPolicy" not in result.stderr:
        raise ValueError(f"Codex did not report the expected policy schema error:\n{result.stderr}")
    return {}


def render(oss: Path, tree: Path, channel: str) -> tuple[str, str]:
    version = "0.2.0" if channel == "full" else "0.2.0.dev20261127000000"
    launcher = (
        (
            f"https://github.com/{publish_marketplace.RELEASE_REPO}/releases/download/{channel}/"
            f"design_once-{version}-py3-none-any.whl"
        )
        if channel.startswith("branch-")
        else None
    )
    tree.mkdir(exist_ok=True)
    publish_marketplace.write_tree(
        oss, tree, channel, version, {"linux": "schema-check", "windows": "schema-check"}, "a" * 40, launcher
    )
    golf = json.loads((tree / "plugins/design-once/skills/design-once/golf.json").read_text())
    if channel == "beta" and ("--index" in golf["install"] or "fallback_release" in golf):
        raise ValueError("beta must install from PyPI without a fallback release")
    return version, publish_marketplace.codex_version(version)


def git(folder: Path, env: dict[str, str], *args: str) -> None:
    subprocess.run(["git", "-C", str(folder), *args], check=True, env=env, capture_output=True)


def commit_all(folder: Path, env: dict[str, str], branch: str, message: str) -> None:
    git(folder, env, "init", "--initial-branch", branch)
    git(folder, env, "add", "--all")
    git(folder, env, "commit", "-m", message)


def check_main_catalogs(oss: Path) -> None:
    """The default branch's checked-in catalogs must be what the publisher expects."""
    for relative, expected in publish_marketplace.main_catalogs(oss).items():
        path = oss / relative
        if not path.is_file() or json.loads(path.read_text()) != expected:
            raise ValueError(
                f"{path} differs from publish_marketplace.main_catalogs(); write its output there:\n"
                + json.dumps(expected, indent=2)
            )


def validate_claude(claude: str, paths: list[Path], root: Path, env: dict[str, str]) -> None:
    for manifest in paths:
        report = run([claude, "plugin", "validate", str(manifest), "--json"], root, env)
        if not report["success"]:
            raise ValueError(f"Claude rejected {manifest}: {report}")


def check_names(folder: Path, channel: str, expected_name: str) -> None:
    for kind in (".claude-plugin", ".codex-plugin"):
        manifest = json.loads((folder / "plugins/design-once" / kind / "plugin.json").read_text())
        if manifest["name"] != expected_name:
            raise ValueError(f"{channel} {kind} manifest has the wrong name")
        if channel == "beta" or channel.startswith("branch-"):
            label = (
                manifest.get("interface", {}).get("displayName")
                if kind == ".codex-plugin"
                else manifest.get("displayName")
            )
            expected_label = "beta" if channel == "beta" else channel.removeprefix("branch-")
            if label != f"Design once ({expected_label})":
                raise ValueError(f"{channel} {kind} manifest has the wrong display name")
    for kind, catalog_path in (
        ("claude", folder / ".claude-plugin/marketplace.json"),
        ("codex", folder / ".agents/plugins/marketplace.json"),
    ):
        catalog = json.loads(catalog_path.read_text())
        expected_market = (
            publish_marketplace.BRANCH_MARKETPLACE if channel.startswith("branch-") else publish_marketplace.MARKETPLACE
        )
        if catalog["name"] != expected_market or [p["name"] for p in catalog["plugins"]] != [expected_name]:
            raise ValueError(f"{channel} {kind} branch catalog does not list only {expected_name}: {catalog}")


def npm_cache_dir() -> str:
    return os.environ.get("npm_config_cache") or os.environ.get("NPM_CONFIG_CACHE") or str(Path.home() / ".npm")


def check(oss: Path) -> None:
    check_main_catalogs(oss)
    market = publish_marketplace.MARKETPLACE
    npm_cache = npm_cache_dir()
    with tempfile.TemporaryDirectory(prefix="golf-marketplace-check-") as temporary:
        root = Path(temporary)
        env = {
            **{key: value for key, value in os.environ.items() if key not in ("GH_TOKEN", "GITHUB_TOKEN")},
            **GIT_IDENTITY,
            "npm_config_cache": npm_cache,
            "HOME": str(root / "home"),
            "XDG_CONFIG_HOME": str(root / "config"),
            "CODEX_HOME": str(root / "codex"),
            "CLAUDE_CONFIG_DIR": str(root / "claude"),
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        }
        for folder in ("home", "config", "codex", "claude"):
            (root / folder).mkdir()
        codex = resolve_client(f"@openai/codex@{CODEX_VERSION}", "codex", f"codex-cli {CODEX_VERSION}", root, env)
        claude = resolve_client(
            f"@anthropic-ai/claude-code@{CLAUDE_VERSION}", "claude", f"{CLAUDE_VERSION} (Claude Code)", root, env
        )

        # A local repository stands in for designonce/DesignOnce: its main branch has the checked-in
        # catalogs, pointed at itself, and plugin/full and plugin/beta have rendered plugins.
        channels = {"full": root / "full", "beta": root / "beta"}
        versions = {}
        for channel, folder in channels.items():
            _, versions[channel] = render(oss, folder, channel)
            check_names(folder, channel, publish_marketplace.plugin_name(channel))
            validate_claude(
                claude,
                [folder / ".claude-plugin/marketplace.json", folder / "plugins/design-once/.claude-plugin/plugin.json"],
                root,
                env,
            )
            commit_all(folder, env, publish_marketplace.branch_for(channel), f"{channel} fixture")
        repo = root / "repo"
        for relative in publish_marketplace.MAIN_CATALOGS:
            catalog = json.loads((oss / relative).read_text())
            for entry in catalog["plugins"]:
                entry["source"]["url"] = repo.as_uri()
            (repo / relative).parent.mkdir(parents=True, exist_ok=True)
            (repo / relative).write_text(json.dumps(catalog))
        commit_all(repo, env, "main", "main fixture")
        for channel, folder in channels.items():
            branch = publish_marketplace.branch_for(channel)
            git(repo, env, "fetch", str(folder), f"{branch}:{branch}")
        validate_claude(claude, [repo / ".claude-plugin/marketplace.json"], root, env)

        # Claude installs each channel's plugin from the default branch's catalog.
        run([claude, "plugin", "marketplace", "add", str(repo), "--json"], root, env)
        for channel in channels:
            name = publish_marketplace.plugin_name(channel)
            run([claude, "plugin", "install", f"{name}@{market}", "--json"], root, env)
        installed = run([claude, "plugin", "list", "--json"], root, env)
        found = {(p["id"], p["version"]) for p in installed if p["id"].endswith(f"@{market}")}
        expected = {
            (f"{publish_marketplace.plugin_name(channel)}@{market}", version)
            for channel, version in (("full", "0.2.0"), ("beta", "0.2.0.dev20261127000000"))
        }
        if found != expected:
            raise ValueError(f"Claude installed {found}, not {expected}")

        # Codex lists both entries from the default branch and resolves each version on install.
        run([codex, "plugin", "marketplace", "add", str(repo), "--json"], root, env)
        listing = run([codex, "plugin", "list", "--marketplace", market, "--available", "--json"], root, env)
        expected_listing = [
            (
                f"{publish_marketplace.plugin_name(channel)}@{market}",
                None,
                {**publish_marketplace.branch_source(channel), "url": repo.as_uri()},
            )
            for channel in channels
        ]
        if [(p["pluginId"], p["version"], p["source"]) for p in listing["available"]] != expected_listing:
            raise ValueError(f"Codex did not discover both entries: {listing}")
        for channel in channels:
            name = publish_marketplace.plugin_name(channel)
            installed = run([codex, "plugin", "add", f"{name}@{market}", "--json"], root, env)
            if installed["version"] != versions[channel] or installed["pluginId"] != f"{name}@{market}":
                raise ValueError(f"Codex installed the wrong {channel} plugin: {installed}")
        installed_path = Path(installed["installedPath"])
        if (
            json.loads((installed_path / ".codex-plugin/plugin.json").read_text())["interface"]["displayName"]
            != "Design once (beta)"
        ):
            raise ValueError("Codex did not install the beta display name")
        print("PASS default branch: Claude and Codex install full and beta from their branches", flush=True)

        # A channel branch registered on its own lists only its plugin.
        for channel, folder in channels.items():
            home = root / f"codex-{channel}"
            home.mkdir()
            channel_env = {**env, "CODEX_HOME": str(home)}
            run([codex, "plugin", "marketplace", "add", str(folder), "--json"], root, channel_env)
            listing = run(
                [codex, "plugin", "list", "--marketplace", market, "--available", "--json"], root, channel_env
            )
            if [(p["pluginId"], p["version"]) for p in listing["available"]] != [
                (f"{publish_marketplace.plugin_name(channel)}@{market}", versions[channel])
            ]:
                raise ValueError(f"Codex did not discover the {channel} branch catalog: {listing}")
        print("PASS full and beta branches", flush=True)

        # A separate initialized golf-live main lists two moving plugin refs.
        tags = ["branch-schema-check", "branch-second"]
        branch_repo = root / "golf-live"
        for tag in tags:
            folder = root / tag
            render(oss, folder, tag)
            check_names(folder, tag, publish_marketplace.branch_plugin_name(tag))
            validate_claude(
                claude,
                [folder / ".claude-plugin/marketplace.json", folder / "plugins/design-once/.claude-plugin/plugin.json"],
                root,
                env,
            )
            commit_all(folder, env, publish_marketplace.branch_for(tag), f"{tag} fixture")
        catalogs = publish_marketplace.branch_catalogs(tags)
        publish_marketplace.validate_branch_catalogs(catalogs)
        for relative, catalog in catalogs.items():
            for entry in catalog["plugins"]:
                entry["source"]["url"] = branch_repo.as_uri()
            path = branch_repo / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(catalog))
        commit_all(branch_repo, env, "main", "golf-live main fixture")
        for tag in tags:
            git(
                branch_repo,
                env,
                "fetch",
                str(root / tag),
                f"{publish_marketplace.branch_for(tag)}:{publish_marketplace.branch_for(tag)}",
            )
        validate_claude(claude, [branch_repo / ".claude-plugin/marketplace.json"], root, env)
        run([claude, "plugin", "marketplace", "add", str(branch_repo), "--json"], root, env)
        for tag in tags:
            name = publish_marketplace.branch_plugin_name(tag)
            run([claude, "plugin", "install", f"{name}@golf-live", "--json"], root, env)
        found = {
            (p["id"], p["version"])
            for p in run([claude, "plugin", "list", "--json"], root, env)
            if p["id"].endswith("@golf-live")
        }
        if found != {
            (f"{publish_marketplace.branch_plugin_name(tag)}@golf-live", "0.2.0.dev20261127000000") for tag in tags
        }:
            raise ValueError(f"Claude did not install both branch plugins: {found}")
        run([codex, "plugin", "marketplace", "add", str(branch_repo), "--json"], root, env)
        listing = run([codex, "plugin", "list", "--marketplace", "golf-live", "--available", "--json"], root, env)
        if {p["pluginId"] for p in listing["available"]} != {
            f"{publish_marketplace.branch_plugin_name(tag)}@golf-live" for tag in tags
        }:
            raise ValueError(f"Codex did not discover both branches: {listing}")
        for tag in tags:
            installed = run(
                [codex, "plugin", "add", f"{publish_marketplace.branch_plugin_name(tag)}@golf-live", "--json"],
                root,
                env,
            )
            if installed["version"] != "0.2.0-dev.20261127000000":
                raise ValueError(f"Codex installed wrong branch version: {installed}")

        branch = root / tags[0]
        codex_manifest = branch / ".agents/plugins/marketplace.json"
        catalog = json.loads(codex_manifest.read_text())
        catalog["plugins"][0]["policy"] = "public"
        codex_manifest.write_text(json.dumps(catalog))
        bad_env = {**env, "CODEX_HOME": str(root / "codex-invalid")}
        (root / "codex-invalid").mkdir()
        run([codex, "plugin", "marketplace", "add", str(branch), "--json"], root, bad_env, valid=False)

        claude_manifest = branch / ".claude-plugin/marketplace.json"
        catalog = json.loads(claude_manifest.read_text())
        catalog["owner"] = "Design Once"
        claude_manifest.write_text(json.dumps(catalog))
        report = run([claude, "plugin", "validate", str(claude_manifest), "--json"], root, env, valid=False)
        if report["success"] or not any(error["path"] == "owner" for error in report["manifest"]["errors"]):
            raise ValueError(f"Claude did not report the expected owner schema error: {report}")
        # Republish with a new version, then refresh both clients from the same main catalog.
        tag = tags[0]
        version = "0.2.0.dev20261128000000"
        publish_marketplace.write_tree(
            oss,
            branch,
            tag,
            version,
            {"linux": "schema-check"},
            "b" * 40,
            f"https://github.com/{publish_marketplace.RELEASE_REPO}/releases/download/{tag}/"
            f"design_once-{version}-py3-none-any.whl",
        )
        git(branch, env, "add", "--all")
        git(branch, env, "commit", "-m", "second publish")
        git(
            branch_repo,
            env,
            "fetch",
            str(branch),
            f"+{publish_marketplace.branch_for(tag)}:{publish_marketplace.branch_for(tag)}",
        )
        name = publish_marketplace.branch_plugin_name(tag)
        run([claude, "plugin", "marketplace", "update", "golf-live", "--json"], root, env)
        run([claude, "plugin", "update", f"{name}@golf-live", "--json"], root, env)
        updated = run([claude, "plugin", "list", "--json"], root, env)
        if (f"{name}@golf-live", version) not in {(p["id"], p["version"]) for p in updated}:
            raise ValueError(f"Claude did not refresh the branch: {updated}")
        # Local paths cannot use `upgrade` (it requires a Git marketplace); a real
        # designonce/golf-live registration uses `codex plugin marketplace upgrade golf-live`.
        updated = run([codex, "plugin", "add", f"{name}@golf-live", "--json"], root, env)
        if updated["version"] != publish_marketplace.codex_version(version):
            raise ValueError(f"Codex did not refresh the branch: {updated}")
        print("PASS two branch plugins, refresh, and malformed marketplaces", flush=True)


def main() -> None:
    try:
        check(publish_marketplace.oss_root().resolve())
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(f"marketplace check failed: {error}") from error


if __name__ == "__main__":
    main()
