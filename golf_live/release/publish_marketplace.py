# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Publish the design-once plugin for a golf release to its channel's marketplace branch.

Full and beta plugin branches live in designonce/DesignOnce; branch plugins live in
designonce/golf-live. Copybara owns DesignOnce's default-branch catalogs; the golf-live
catalogs are updated together with the Git Data API. Releases and branch Pages indexes
are in golf-live. GH_TOKEN needs write access to the destination repository. Source files
must come from the exact build commit (the workflows check it out before publishing).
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

# Direct Python entry points run without Buck's import paths in both repository layouts.
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "build/ainc/build_defs/python_wheel"))
from simple_index import _git_api, _git_sha, _GitApiError, plugin_install_command
from npm_version import codex_version

INDEX_BASE = "https://designonce.github.io/golf-live"

# The releases and the Pages index that the published plugins install golf from.
RELEASE_REPO = "designonce/golf-live"
# The repository whose `plugin/<channel>` branches hold the published plugins.
MARKETPLACE_REPO = "designonce/DesignOnce"
BRANCH_MARKETPLACE_REPO = RELEASE_REPO
BRANCH_MARKETPLACE = "golf-live"
# The source repository that `commit` in golf.json names for branch releases.
# Beta and full releases build in MARKETPLACE_REPO.
BUILD_REPO = MARKETPLACE_REPO
MARKETPLACE = "design-once"
PLUGIN = "design-once"
BETA_PLUGIN = "design-once-beta"
# The catalogs on MARKETPLACE_REPO's default branch, relative to oss/.
MAIN_CATALOGS = (".claude-plugin/marketplace.json", ".agents/plugins/marketplace.json")
VERSION = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:(a|b|rc|\.dev)(0|[1-9]\d*))?$")


def oss_root() -> Path:
    return Path(__file__).resolve().parents[2]


def branch_for(channel: str) -> str:
    if channel in ("full", "beta") or re.fullmatch(r"branch-[A-Za-z0-9._-]+", channel):
        return "plugin/" + channel
    raise SystemExit(f"invalid channel: {channel}")


def branch_plugin_name(tag: str) -> str:
    if not tag.startswith("branch-"):
        raise SystemExit(f"invalid branch channel: {tag}")
    branch_for(tag)
    return "design-once-" + tag.removeprefix("branch-")


def repository_for(channel: str) -> str:
    return BRANCH_MARKETPLACE_REPO if channel.startswith("branch-") else MARKETPLACE_REPO


def version_key(version: str) -> tuple:
    match = VERSION.fullmatch(version)
    if not match:
        raise SystemExit(f"unsupported golf version: {version}")
    major, minor, patch, phase, number = match.groups()
    order = {"a": 0, "b": 1, "rc": 2, None: 3, ".dev": -1}
    return (int(major), int(minor), int(patch), order[phase], int(number or 0))


def plugin_name(channel: str) -> str:
    return (
        BETA_PLUGIN if channel == "beta" else branch_plugin_name(channel) if channel.startswith("branch-") else PLUGIN
    )


def branch_source(channel: str) -> dict:
    """The catalog source of a channel's published plugin, read from its branch."""
    # A full HTTPS URL: Claude Code clones an `owner/repo` url over SSH, which needs a GitHub key.
    url = f"https://github.com/{repository_for(channel)}.git"
    return {"source": "git-subdir", "url": url, "path": f"plugins/{PLUGIN}", "ref": branch_for(channel)}


def codex_entry(name: str, source: dict) -> dict:
    return {
        "name": name,
        "source": source,
        "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
        "category": "Productivity",
    }


def marketplace(plugin: Path, channel: str) -> dict:
    """The Claude catalog on a channel's branch: that channel's plugin only."""
    manifest = json.loads((plugin / ".claude-plugin" / "plugin.json").read_text())
    entry = {"name": plugin_name(channel), "source": f"./plugins/{PLUGIN}", "description": manifest["description"]}
    return {
        "name": BRANCH_MARKETPLACE if channel.startswith("branch-") else MARKETPLACE,
        "owner": {"name": "Design Once"},
        "plugins": [entry],
    }


def codex_marketplace(channel: str) -> dict:
    """The Codex catalog on a channel's branch: that channel's plugin only."""
    source = {"source": "local", "path": f"./plugins/{PLUGIN}"}
    return {
        "name": BRANCH_MARKETPLACE if channel.startswith("branch-") else MARKETPLACE,
        "plugins": [codex_entry(plugin_name(channel), source)],
    }


def main_marketplace(plugin: Path) -> dict:
    """The Claude catalog on the default branch: full and beta, each from its branch."""
    manifest = json.loads((plugin / ".claude-plugin" / "plugin.json").read_text())
    return {
        "name": MARKETPLACE,
        "owner": {"name": "Design Once"},
        "metadata": {
            "description": "CAD with golf for Claude: design-once is the full release, design-once-beta the beta."
        },
        "plugins": [
            {"name": plugin_name(channel), "source": branch_source(channel), "description": manifest["description"]}
            for channel in ("full", "beta")
        ],
    }


def main_codex_marketplace() -> dict:
    """The Codex catalog on the default branch: full and beta, each from its branch."""
    return {
        "name": MARKETPLACE,
        "plugins": [codex_entry(plugin_name(channel), branch_source(channel)) for channel in ("full", "beta")],
    }


def main_catalogs(oss: Path) -> dict[str, dict]:
    """The default branch's catalogs, by path relative to oss/, as the publisher expects them."""
    plugin = oss / "golf_live" / "plugins" / PLUGIN
    return dict(zip(MAIN_CATALOGS, (main_marketplace(plugin), main_codex_marketplace())))


def branch_catalogs(tags: list[str]) -> dict[str, dict]:
    """Catalogs for a golf-live main fixture or an empty initialized main."""
    tags = sorted(tags)
    entries = [(branch_plugin_name(tag), branch_source(tag)) for tag in tags]
    return dict(
        zip(
            MAIN_CATALOGS,
            (
                {
                    "name": BRANCH_MARKETPLACE,
                    "owner": {"name": "Design Once"},
                    "metadata": {"description": "Temporary golf branch plugins."},
                    "plugins": [
                        {
                            "name": name,
                            "source": source,
                            "description": "CAD modelling, STEP import, measurement, review, and live 3D views with golf.",
                        }
                        for name, source in entries
                    ],
                },
                {"name": BRANCH_MARKETPLACE, "plugins": [codex_entry(name, source) for name, source in entries]},
            ),
        )
    )


def validate_branch_catalogs(catalogs: dict[str, dict]) -> set[str]:
    """Refuse mismatched, altered or duplicate entries rather than overwriting main."""
    tags = []
    for path in MAIN_CATALOGS:
        catalog = catalogs[path]
        if not isinstance(catalog, dict) or not isinstance(catalog.get("plugins"), list):
            raise ValueError(f"malformed golf-live catalog: {path}")
        found = []
        for entry in catalog["plugins"]:
            if not isinstance(entry, dict) or not isinstance(entry.get("source"), dict):
                raise ValueError(f"malformed golf-live entry: {path}")
            ref = entry["source"].get("ref")
            if not isinstance(ref, str) or not ref.startswith("plugin/branch-"):
                raise ValueError(f"invalid golf-live ref: {ref}")
            tag = ref.removeprefix("plugin/")
            branch_plugin_name(tag)
            found.append(tag)
            expected = branch_catalogs([tag])[path]["plugins"][0]
            if entry != expected:
                raise ValueError(f"invalid golf-live entry for {tag}: {path}")
        if len(set(found)) != len(found) or found != sorted(found):
            raise ValueError(f"duplicate or unsorted golf-live entries: {path}")
        if path == MAIN_CATALOGS[0]:
            tags = found
        elif found != tags:
            raise ValueError("golf-live catalogs have different branches")
        if {**catalog, "plugins": []} != branch_catalogs([])[path]:
            raise ValueError(f"invalid golf-live catalog header: {path}")
    return set(tags)


def update_branch_catalog(tag: str, remove: bool = False) -> bool:
    """Edit both golf-live main catalogs in one non-forced commit, retrying changed heads."""
    branch_plugin_name(tag)
    repo = BRANCH_MARKETPLACE_REPO
    if not remove:
        _git_sha(_git_api(repo, f"git/ref/heads/{branch_for(tag)}")["object"]["sha"])
    for _ in range(3):
        head = _git_sha(_git_api(repo, "git/ref/heads/main")["object"]["sha"])
        tree_sha = _git_sha(_git_api(repo, f"git/commits/{head}")["tree"]["sha"])
        tree = _git_api(repo, f"git/trees/{tree_sha}?recursive=1")
        if tree.get("truncated") is not False or not isinstance(tree.get("tree"), list):
            raise ValueError("truncated or invalid golf-live main tree")
        entries = {}
        allowed = set(MAIN_CATALOGS) | {"README.md", "AGENTS.md", "LICENSE-MIT", "LICENSE-APACHE", "LICENSE"}
        for item in tree["tree"]:
            path = item["path"]
            if (
                path == "plugins"
                or path.startswith("plugins/")
                or (item["type"] == "tree" and path not in {".claude-plugin", ".agents", ".agents/plugins"})
                or (item["type"] != "tree" and path not in allowed)
            ):
                raise ValueError(f"unexpected golf-live main path: {path}")
            if path in entries or item["mode"] not in ({"040000"} if item["type"] == "tree" else {"100644"}):
                raise ValueError(f"invalid golf-live main tree entry: {path}")
            _git_sha(item["sha"])
            if item["type"] != "tree":
                entries[path] = item
        if not set(MAIN_CATALOGS) <= entries.keys() or "README.md" not in entries:
            raise ValueError("golf-live main has no initialized catalogs or README")
        catalogs = {}
        for path in MAIN_CATALOGS:
            blob = _git_api(repo, f"git/blobs/{entries[path]['sha']}")
            if blob.get("encoding") != "base64":
                raise ValueError(f"invalid catalog blob encoding: {path}")
            try:
                catalogs[path] = json.loads(base64.b64decode("".join(blob["content"].split()), validate=True))
            except (ValueError, KeyError) as error:
                raise ValueError(f"malformed golf-live catalog: {path}") from error
        tags = validate_branch_catalogs(catalogs)
        desired = branch_catalogs(sorted((tags - {tag}) if remove else (tags | {tag})))
        if desired == catalogs:
            return False
        updated = [
            {key: item[key] for key in ("path", "mode", "type", "sha")}
            for path, item in entries.items()
            if path not in MAIN_CATALOGS
        ]
        updated += [
            {"path": path, "mode": "100644", "type": "blob", "content": json.dumps(value, indent=2) + "\n"}
            for path, value in desired.items()
        ]
        new_tree = _git_sha(_git_api(repo, "git/trees", "POST", {"tree": updated})["sha"])
        new_head = _git_sha(
            _git_api(
                repo,
                "git/commits",
                "POST",
                {"message": f"{'Remove' if remove else 'Update'} {tag} plugin", "tree": new_tree, "parents": [head]},
            )["sha"]
        )
        try:
            _git_api(repo, "git/refs/heads/main", "PATCH", {"sha": new_head, "force": False})
            return True
        except _GitApiError as error:
            if error.status not in (409, 422) or error.message != "Update is not a fast forward":
                raise
    raise RuntimeError("golf-live main changed during three catalog update attempts")


# Only moving channels ship the installer script. The full plugin installs from PyPI with uv, because
# the Anthropic directory accepts programs only from Verified organizations.
INSTALLER_SCRIPTS = Path("skills/design-once/scripts")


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
        if channel == "full" and path.relative_to(plugin).is_relative_to(INSTALLER_SCRIPTS):
            continue
        destination = target / path.relative_to(plugin)
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, destination)
    for manifest_path in [target / ".claude-plugin/plugin.json", target / ".codex-plugin/plugin.json"]:
        manifest = json.loads(manifest_path.read_text())
        manifest["version"] = codex_version(version) if manifest_path.parent.name == ".codex-plugin" else version
        if channel == "beta" or channel.startswith("branch-"):
            manifest["name"] = plugin_name(channel)
            label = "beta" if channel == "beta" else channel.removeprefix("branch-")
            if manifest_path.parent.name == ".codex-plugin":
                manifest.setdefault("interface", {})["displayName"] = f"Design once ({label})"
            else:
                manifest["displayName"] = f"Design once ({label})"
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    if channel.startswith("branch-"):
        render_branch_text(target, channel)
    install = plugin_install_command(INDEX_BASE, channel, version)
    fallback = {}
    if channel.startswith("branch-"):
        # Preserve the exact launcher named by the release index as the Pages backup.
        prefix = f"https://github.com/{RELEASE_REPO}/releases/download/"
        tag = channel
        if (
            not launcher_url
            or not launcher_url.startswith(prefix + tag + "/")
            or not launcher_url.endswith(".whl")
            or f"-{version}-" not in launcher_url
        ):
            raise SystemExit("branch channels require the exact launcher URL from their release index")
        fallback = {"fallback_release": f"https://api.github.com/repos/{RELEASE_REPO}/releases/tags/{tag}"}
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
                "source_repository": MARKETPLACE_REPO if channel in ("beta", "full") else BUILD_REPO,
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
    shutil.copyfile(oss / "golf_live/release/marketplace-README.md", clone / "README.md")
    shutil.copyfile(oss / "golf_live/release/marketplace-AGENTS.md", clone / "AGENTS.md")
    if channel.startswith("branch-"):
        render_branch_text(clone, channel, root=True)
    for licence in ["LICENSE-MIT", "LICENSE-APACHE"]:
        shutil.copyfile(oss / licence, clone / licence)


def render_branch_text(folder: Path, channel: str, root: bool = False) -> None:
    """Substitute branch installation and invocation guidance in the published copy."""
    name = plugin_name(channel)
    files = (
        [folder / "README.md", folder / "AGENTS.md"] if root else [folder / "README.md", *folder.glob("skills/**/*.md")]
    )
    for path in files:
        if not path.exists():
            continue
        text = path.read_text()
        if root and path.name == "README.md":
            text = re.sub(
                r"^.*?(?=## Make your first model)",
                f"# {name} on golf-live\n\n" + branch_instructions(name) + "\n\n",
                text,
                flags=re.S,
            )
            text = re.sub(r"## Updates\n.*?(?=\[Agent instructions\])", "", text, flags=re.S)
            text = text.replace("its `design-once` skill", f"its `{name}:design-once` skill")
        elif root and path.name == "AGENTS.md":
            text = re.sub(r"^.*?(?=## Using golf)", branch_instructions(name) + "\n\n", text, flags=re.S)
            text = re.sub(
                r"- Publication replaces.*?(?=- Keep `README.md`)",
                f"- Publication replaces the plugin on plugin/{channel} in designonce/golf-live. "
                "Main lists each active branch in both catalogs; this branch lists only "
                f"{name}. The source plugin stays at plugins/design-once/.\n",
                text,
                flags=re.S,
            )
        elif path == folder / "README.md":
            text = re.sub(
                r"In Claude Code, install.*?(?=A CAD request,)", branch_instructions(name) + "\n\n", text, flags=re.S
            )
            text = text.replace("refresh the `design-once` marketplace", "refresh the `golf-live` marketplace")
        elif path.name == "saved-models.md":
            text = text.replace(
                "Install the full or beta plugin\nfrom the `designonce/DesignOnce` marketplace.",
                f"Install {name}@golf-live from designonce/golf-live after disabling the stable plugin.",
            )
        elif path.name == "SKILL.md" and path.parent.name == "design-once":
            text = re.sub(
                r"For a branch release, register.*?(?=Keep\n   the working golf)",
                f"For this branch, register designonce/golf-live without removing the "
                f"stable marketplace. Install {name}@golf-live after disabling the stable "
                "plugin: duplicate golf skills can trigger. On exit, disable this branch "
                "plugin and re-enable the stable one. ",
                text,
                flags=re.S,
            )
            text = re.sub(
                r"4\. Marketplace auto-update.*?(?=5\. When golf is missing)",
                f"4. For an approved update, refresh golf-live with "
                "`/plugin marketplace update golf-live`, then "
                f"`/plugin update {name}@golf-live` in Claude Code; in Codex run "
                "`codex plugin marketplace upgrade golf-live`, then "
                f"`codex plugin add {name}@golf-live`. In the Claude app, use the "
                "marketplace and plugin update controls. Read the refreshed golf.json; "
                "ask before replacing a working golf. If this branch ref disappears, "
                "choose a live branch or stable plugin.\n\n",
                text,
                flags=re.S,
            )
            text = text.replace("/design-once", f"/{name}")
            text += f"\nFor this branch, invoke `/{name}:design-once update` after refreshing the plugin.\n"
        path.write_text(text)


def branch_instructions(name: str) -> str:
    return (
        f"Install {name}@golf-live from designonce/golf-live. Ask before replacing a working golf. "
        "Keep the stable marketplace registered, but disable design-once@design-once or "
        "design-once-beta@design-once while testing (both have a golf skill).\n\n"
        "Claude Code: `claude plugin marketplace add designonce/golf-live`; "
        f"`claude plugin install {name}@golf-live`. In session: "
        "`/plugin marketplace add designonce/golf-live`; "
        f"`/plugin install {name}@golf-live`. After publishing again: "
        "`claude plugin marketplace update golf-live`; "
        f"`claude plugin update {name}@golf-live` (in session: "
        "`/plugin marketplace update golf-live`; "
        f"`/plugin update {name}@golf-live`). In the Claude app add "
        f"https://github.com/designonce/golf-live and select {name}.\n\n"
        "Codex: `codex plugin marketplace add designonce/golf-live`; "
        f"`codex plugin add {name}@golf-live`. After publishing again: "
        "`codex plugin marketplace upgrade golf-live`; "
        f"`codex plugin add {name}@golf-live`.\n\n"
        f"On exit uninstall or disable {name}@golf-live and re-enable the stable plugin. "
        "Keep the installed golf CLI until you choose another build. A removed branch ref "
        "may leave an installed copy cached, but updates fail; choose a live branch or stable plugin."
    )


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
    branch_for(channel)
    version_key(version)
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise SystemExit("commit must be a full SHA")
    if (
        not isinstance(build_id, dict)
        or not build_id
        or any(
            key not in ("linux", "windows", "macos") or not isinstance(value, str) or not value
            for key, value in build_id.items()
        )
    ):
        raise SystemExit("build id must contain platform build ids")
    if channel == "beta" and (set(build_id) != {"linux", "windows", "macos"} or not npm_published):
        raise SystemExit("beta requires every platform's build id and published npm packages")
    if channel == "beta" and any(not re.fullmatch(r"[0-9a-f]{32}", value) for value in build_id.values()):
        raise SystemExit("beta build ids must be 32 lowercase hex digits")
    if channel == "full" and launcher_url:
        raise SystemExit("full does not use a launcher URL")
    with tempfile.TemporaryDirectory() as tmp:
        preview = Path(tmp) / "preview"
        preview.mkdir()
        write_tree(oss_root(), preview, channel, version, build_id, commit, launcher_url, npm_published)
    # The client check installs real plugins. Never pass publishing tokens to npm or the clients.
    import check_marketplaces

    check_marketplaces.check(oss_root())
    if not push:
        print(f"dry run: rendered and checked {channel} {version}; no push")
        return True
    token = os.environ.get("GH_TOKEN")
    if not token:
        raise SystemExit("GH_TOKEN is not set")
    url = f"https://github.com/{repository_for(channel)}.git"
    changed = push_channel(url, auth_env(token), channel, version, build_id, commit, launcher_url, npm_published)
    if channel.startswith("branch-"):
        update_branch_catalog(channel)
    return changed


def push_channel(
    url: str,
    env: dict,
    channel: str,
    version: str,
    build_id: dict,
    commit: str,
    launcher_url: str | None = None,
    npm_published: bool = False,
) -> bool:
    """Commit the rendered plugin to the channel's branch at url. Return whether a commit was made."""
    branch = branch_for(channel)
    for attempt in range(3):
        with tempfile.TemporaryDirectory() as tmp:
            clone = Path(tmp) / "marketplace"
            result = subprocess.run(
                ["git", "clone", "--depth", "1", "--branch", branch, url, str(clone)],
                env=env,
                capture_output=True,
                text=True,
            )
            new_branch = bool(result.returncode and "not found in upstream" in result.stderr)
            if new_branch:
                # A channel branch holds only the plugin: start it with no parent, never from the
                # default branch, which holds the source.
                clone.mkdir()
                git(clone, "init", "--quiet", "--initial-branch", branch)
                git(clone, "remote", "add", "origin", url)
            elif result.returncode:
                raise SystemExit(f"could not clone {branch} of {url}: {result.stderr}")
            else:
                check_version(clone, version)
                old_version = existing_version(clone)
                golf_path = clone / "plugins/design-once/skills/design-once/golf.json"
                if golf_path.exists() and existing_version(clone) == version:
                    previous = json.loads(golf_path.read_text())
                    if previous.get("commit") != commit or previous.get("build_id") != build_id:
                        raise SystemExit(
                            f"version {version} already published with different build bytes; retry with a new version"
                        )
            write_tree(oss_root(), clone, channel, version, build_id, commit, launcher_url, npm_published)
            git(clone, "add", "--all")
            if not git(clone, "status", "--porcelain").strip():
                print(f"{branch} already has this plugin")
                return False
            if not new_branch and channel.startswith("branch-") and old_version == version:
                raise SystemExit(f"version {version} already published with different bytes; retry with a new version")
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
            push = ["git", "-C", str(clone), "push", "origin", f"HEAD:refs/heads/{branch}"]
            if subprocess.run(push, env=env).returncode == 0:
                print(f"pushed the design-once plugin to {branch}")
                return True
        print(f"the push to {branch} was refused; trying again from its new head")
    raise SystemExit(f"could not push to {branch} after 3 attempts")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", required=True, help="full, beta or branch-<name>")
    parser.add_argument("--golf-version", required=True)
    parser.add_argument("--build-id", required=True, help="JSON map of platform to build id")
    parser.add_argument("--commit", required=True, help="Exact build source commit")
    parser.add_argument("--launcher-url", help="Launcher wheel URL from the moving release index")
    parser.add_argument("--dry-run", action="store_true", help="Render and run the client check without pushing")
    parser.add_argument("--npm-published", action="store_true", help="Both npm packages were verified by the workflow")
    args = parser.parse_args()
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
