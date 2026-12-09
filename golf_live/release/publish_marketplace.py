# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publish the design-once plugin for a golf release to its channel's marketplace branch.

GH_TOKEN must be able to push to designonce/golf-live. Source files must come from the exact
build commit (the workflows check it out before invoking this command).
"""

import argparse
import base64
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from simple_index import plugin_install_command
from npm_version import codex_version

INDEX_BASE = "https://designonce.github.io/golf-live"

try:
    from .publish_moving import to_repository_root
except ImportError:
    from publish_moving import to_repository_root

REPO = "designonce/golf-live"
PLUGIN = "design-once"
NIGHTLY_PLUGIN = "design-once-nightly"
NIGHTLY_SOURCE = {"source": "git-subdir", "url": REPO, "path": f"plugins/{PLUGIN}", "ref": "nightly"}
VERSION = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:(a|b|rc|\.dev)(0|[1-9]\d*))?$")


def oss_root() -> Path:
    root = Path.cwd()
    return root / "oss" if (root / "oss" / "golf_live").is_dir() else root


def branch_for(channel: str) -> str | None:
    if channel == "full":
        return None
    if channel == "nightly":
        return "nightly"
    if re.fullmatch(r"branch-[A-Za-z0-9._-]+", channel):
        return "plugin/" + channel
    raise SystemExit(f"invalid channel: {channel}")


def version_key(version: str) -> tuple:
    match = VERSION.fullmatch(version)
    if not match:
        raise SystemExit(f"unsupported golf version: {version}")
    major, minor, patch, phase, number = match.groups()
    order = {"a": 0, "b": 1, "rc": 2, None: 3, ".dev": -1}
    return (int(major), int(minor), int(patch), order[phase], int(number or 0))


def marketplace(plugin: Path, channel: str) -> dict:
    manifest = json.loads((plugin / ".claude-plugin" / "plugin.json").read_text())
    name = NIGHTLY_PLUGIN if channel == "nightly" else PLUGIN
    plugins = [{"name": name, "source": f"./plugins/{PLUGIN}", "description": manifest["description"]}]
    if channel == "full":
        plugins.append({"name": NIGHTLY_PLUGIN, "source": NIGHTLY_SOURCE, "description": manifest["description"]})
    return {"name": "golf-live", "owner": {"name": "Design Once"}, "plugins": plugins}


def codex_marketplace(channel: str) -> dict:
    name = NIGHTLY_PLUGIN if channel == "nightly" else PLUGIN
    plugins = [
        {
            "name": name,
            "source": {"source": "local", "path": f"./plugins/{PLUGIN}"},
            "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
            "category": "Productivity",
        }
    ]
    if channel == "full":
        plugins.append({**plugins[0], "name": NIGHTLY_PLUGIN, "source": NIGHTLY_SOURCE})
    return {"name": "golf-live", "plugins": plugins}


def plugin_files(plugin: Path) -> list[Path]:
    """Reject links and special files before copying anything into the public repository."""
    files = []
    for path in sorted(plugin.rglob("*")):
        if path.is_symlink() or not (path.is_file() or path.is_dir()):
            raise SystemExit(f"{path} is a link or a special file; the public plugin holds only regular files")
        if path.is_file():
            files.append(path)
    return files


def write_tree(
    oss: Path,
    clone: Path,
    channel: str,
    version: str,
    build_id: dict,
    commit: str,
    launcher_url: str | None = None,
    npm_published: bool = False,
) -> None:
    """Replace the plugin in the clone; never alter the checked-in source plugin."""
    plugin = oss / "golf_live" / "plugins" / PLUGIN
    files = plugin_files(plugin)
    target = clone / "plugins" / PLUGIN
    if target.exists():
        shutil.rmtree(target)
    for path in files:
        destination = target / path.relative_to(plugin)
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, destination)
    for manifest_path in [target / ".claude-plugin/plugin.json", target / ".codex-plugin/plugin.json"]:
        manifest = json.loads(manifest_path.read_text())
        manifest["version"] = codex_version(version) if manifest_path.parent.name == ".codex-plugin" else version
        if channel == "nightly":
            manifest["name"] = NIGHTLY_PLUGIN
            if manifest_path.parent.name == ".codex-plugin":
                manifest.setdefault("interface", {})["displayName"] = "Design once (nightly)"
            else:
                manifest["displayName"] = "Design once (nightly)"
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    install = plugin_install_command(INDEX_BASE, channel, version)
    fallback = {}
    if channel != "full":
        # Preserve the exact launcher named by the release index as the Pages backup.
        prefix = f"https://github.com/{REPO}/releases/download/"
        tag = f"v{version}" if channel == "nightly" else channel
        if (
            not launcher_url
            or not launcher_url.startswith(prefix + tag + "/")
            or not launcher_url.endswith(".whl")
            or f"-{version}-" not in launcher_url
        ):
            raise SystemExit("moving channels require the exact launcher URL from their release index")
        fallback = {"fallback_release": f"https://api.github.com/repos/{REPO}/releases/tags/{tag}"}
    protocol = (oss / "golf_live/crates/golf_live_protocol/src/protocol_version.txt").read_text().strip()
    (target / "skills/design-once/golf.json").write_text(
        json.dumps(
            {
                "version": version,
                "build_id": build_id,
                "channel": channel,
                "protocol": protocol,
                "install": install,
                **fallback,
                "commit": commit,
                **(
                    {
                        "npm": {
                            "version": codex_version(version),
                            "cinema": f"@design-once/cinema-js@{codex_version(version)}",
                            "kernel": f"@design-once/golf-js@{codex_version(version)}",
                        }
                    }
                    if npm_published
                    else {}
                ),
            },
            indent=2,
        )
        + "\n"
    )
    (clone / ".claude-plugin").mkdir(exist_ok=True)
    (clone / ".claude-plugin/marketplace.json").write_text(json.dumps(marketplace(plugin, channel), indent=2) + "\n")
    (clone / ".agents/plugins").mkdir(parents=True, exist_ok=True)
    (clone / ".agents/plugins/marketplace.json").write_text(json.dumps(codex_marketplace(channel), indent=2) + "\n")
    shutil.copyfile(oss / "golf_live/release/golf-live-README.md", clone / "README.md")
    shutil.copyfile(oss / "golf_live/release/golf-live-AGENTS.md", clone / "AGENTS.md")
    for licence in ["LICENSE-MIT", "LICENSE-APACHE"]:
        shutil.copyfile(oss / licence, clone / licence)


def git(clone: Path, *args: str, env: dict | None = None) -> str:
    return subprocess.check_output(["git", "-C", str(clone), *args], text=True, env=env)


def auth_env(token: str) -> dict:
    basic = base64.b64encode(f"x-access-token:{token}".encode()).decode()
    return {
        **os.environ,
        "GIT_CONFIG_COUNT": "1",
        "GIT_CONFIG_KEY_0": "http.https://github.com/.extraheader",
        "GIT_CONFIG_VALUE_0": f"AUTHORIZATION: basic {basic}",
    }


def existing_version(clone: Path) -> str | None:
    manifest = clone / "plugins/design-once/.claude-plugin/plugin.json"
    if not manifest.exists():
        return None
    return json.loads(manifest.read_text()).get("version")


def check_version(clone: Path, version: str) -> None:
    current = existing_version(clone)
    # The old source-versioned marketplace (0.1.x) predates channel publishing.
    if not (clone / "plugins/design-once/skills/design-once/golf.json").exists():
        return
    if current and version_key(current) > version_key(version):
        raise SystemExit(f"refusing to replace newer marketplace version {current} with {version}")


def publish(
    channel: str,
    version: str,
    build_id: dict,
    commit: str,
    push: bool = True,
    launcher_url: str | None = None,
    npm_published: bool = False,
) -> bool:
    """Return whether a commit was made. A concurrent push retries against its new head."""
    branch = branch_for(channel)
    version_key(version)
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise SystemExit("commit must be a full SHA")
    if (
        not isinstance(build_id, dict)
        or not build_id
        or any(
            key not in ("linux", "windows") or not isinstance(value, str) or not value
            for key, value in build_id.items()
        )
    ):
        raise SystemExit("build id must contain platform build ids")
    if not push:
        # A dry run is offline: it checks the source and renders a fresh published copy, but
        # cannot check the remote version or push. Tests exercise the version check separately.
        with tempfile.TemporaryDirectory() as tmp:
            clone = Path(tmp) / "preview"
            clone.mkdir()
            write_tree(oss_root(), clone, channel, version, build_id, commit, launcher_url, npm_published)
            print(f"dry run: rendered {channel} {version} from {commit}; no remote version checked")
        return True
    token = os.environ.get("GH_TOKEN")
    if not token:
        raise SystemExit("GH_TOKEN is not set")
    subprocess.run(["buck2", "run", "oss//golf_live/release:check-marketplaces"], check=True)
    env = auth_env(token)
    for attempt in range(3):
        with tempfile.TemporaryDirectory() as tmp:
            clone = Path(tmp) / "golf-live"
            command = ["git", "clone", "--depth", "1"]
            if branch:
                command += ["--branch", branch]
            command += [f"https://github.com/{REPO}.git", str(clone)]
            result = subprocess.run(command, env=env, capture_output=True, text=True)
            new_branch = bool(result.returncode and branch and "not found in upstream" in result.stderr)
            if new_branch:
                # Create this channel's marketplace from the repository's default branch.
                subprocess.run(
                    ["git", "clone", "--depth", "1", f"https://github.com/{REPO}.git", str(clone)],
                    check=True,
                    env=env,
                )
                git(clone, "checkout", "-b", branch)
            elif result.returncode:
                raise SystemExit(f"could not clone {REPO}: {result.stderr}")
            if not new_branch:
                check_version(clone, version)
            write_tree(oss_root(), clone, channel, version, build_id, commit, launcher_url, npm_published)
            git(clone, "add", "--all")
            if not git(clone, "status", "--porcelain").strip():
                print(f"{REPO} already has this plugin")
                return False
            git(
                clone,
                "-c",
                "user.name=golf-live release",
                "-c",
                "user.email=noreply@designonce.com",
                "commit",
                "-m",
                f"Sync the design-once plugin ({commit[:12]})",
            )
            destination = f"HEAD:refs/heads/{branch}" if branch else "HEAD"
            if subprocess.run(["git", "-C", str(clone), "push", "origin", destination], env=env).returncode == 0:
                print(f"pushed the design-once plugin to {REPO} ({branch or 'default'})")
                return True
        print(f"the push to {REPO} was refused; trying again from its new head")
    raise SystemExit(f"could not push to {REPO} after 3 attempts")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", required=True, help="full, nightly or branch-<name>")
    parser.add_argument("--golf-version", required=True)
    parser.add_argument("--build-id", required=True, help="JSON map of platform to build id")
    parser.add_argument("--commit", required=True, help="Exact build source commit")
    parser.add_argument("--launcher-url", help="Launcher wheel URL from the moving release index")
    parser.add_argument("--dry-run", action="store_true", help="Render locally without contacting GitHub")
    parser.add_argument("--npm-published", action="store_true", help="Both npm packages were verified by the workflow")
    args = parser.parse_args()
    to_repository_root()
    try:
        builds = json.loads(args.build_id)
    except json.JSONDecodeError as error:
        raise SystemExit(f"invalid build id JSON: {error}") from error
    publish(
        args.channel,
        args.golf_version,
        builds,
        args.commit,
        push=not args.dry_run,
        launcher_url=args.launcher_url,
        npm_published=args.npm_published,
    )


if __name__ == "__main__":
    main()
