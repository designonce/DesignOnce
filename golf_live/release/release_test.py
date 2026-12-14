# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
import subprocess
import sys
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import patch
from zipfile import ZipFile

import io
import json
import tempfile

import check_marketplaces
import check_wheels
import package_chatgpt
import publish_branch
import publish_marketplace
import publish_moving
import publish_pypi
import zipfile
import delete_branch_release


DESCRIPTION = "CAD modelling, STEP import, measurement, review, and live 3D views with golf."


def make_oss(oss: Path) -> Path:
    """A minimal oss/ tree with the plugin and the files the publisher copies. Returns the plugin."""
    plugin = oss / "golf_live" / "plugins" / "design-once"
    (plugin / ".claude-plugin").mkdir(parents=True)
    (plugin / ".codex-plugin").mkdir()
    (plugin / ".codex-plugin/plugin.json").write_text(
        json.dumps(
            {
                "name": "design-once",
                "description": DESCRIPTION,
                "skills": "./skills/",
                "interface": {"defaultPrompt": "Make a model"},
            }
        )
    )
    (plugin / "skills" / "design-once").mkdir(parents=True)
    (plugin / "skills" / "design-once" / "SKILL.md").write_text("skill")
    (plugin / "skills" / "design-once" / "scripts").mkdir()
    (plugin / "skills" / "design-once" / "scripts" / "wheel_cache.py").write_text("installer")
    (plugin / "README.md").write_text("plugin readme")
    (plugin / ".claude-plugin" / "plugin.json").write_text(
        json.dumps({"name": "design-once", "description": DESCRIPTION, "displayName": "Design once"})
    )
    (oss / "golf_live" / "release").mkdir(parents=True)
    (oss / "golf_live" / "release" / "marketplace-README.md").write_text("readme")
    (oss / "golf_live" / "release" / "marketplace-AGENTS.md").write_text("agent instructions")
    (oss / "LICENSE-MIT").write_text("mit")
    (oss / "LICENSE-APACHE").write_text("apache")
    protocol_file = oss / "golf_live/crates/golf_live_protocol/src/protocol_version.txt"
    protocol_file.parent.mkdir(parents=True)
    protocol_file.write_text("7\n")
    return plugin


class ReleaseTest(unittest.TestCase):
    def test_dev_version_uses_the_utc_second(self):
        moment = datetime.fromisoformat("2026-11-26T11:12:13+02:00")
        self.assertEqual(publish_moving.dev_version("0.1.0", moment), "0.1.0.dev20261126091213")

    def test_a_planned_version_must_be_a_dev_version_of_the_base(self):
        self.assertEqual(
            publish_moving.checked_dev_version("0.1.0.dev20261126091213", "0.1.0"), "0.1.0.dev20261126091213"
        )
        for version in ("0.2.0.dev20261126091213", "0.1.0", "0.1.0.dev2026", "0.1.0.dev20261126091213x"):
            with self.assertRaises(ValueError):
                publish_moving.checked_dev_version(version, "0.1.0")

    def test_branch_tag_sanitizes_every_unsupported_character(self):
        self.assertRegex(publish_branch.tag_for("feature/a b@c"), r"^branch-feature-a-b-c-[0-9a-f]{8}$")
        self.assertEqual(publish_branch.tag_for("foo._-"), "branch-foo._-")
        # Two branches that sanitise to the same name never share a release.
        self.assertNotEqual(publish_branch.tag_for("feature/foo"), publish_branch.tag_for("feature-foo"))
        self.assertEqual(publish_branch.tag_for("feature-foo"), "branch-feature-foo")

    def test_a_release_from_another_branch_is_not_deleted(self):
        found = subprocess.CompletedProcess([], 0, "", "")
        with (
            patch.object(subprocess, "run", return_value=found) as run,
            patch.object(delete_branch_release, "recorded_branch", return_value="feature/other"),
            patch.object(delete_branch_release, "update_pages") as pages,
        ):
            delete_branch_release.delete("feature-foo")
        self.assertEqual(run.call_count, 1)
        pages.assert_not_called()

    def test_the_branch_publish_records_its_branch_and_the_publish_time(self):
        moment = datetime(2026, 11, 26, 9, 12, 13, tzinfo=timezone.utc)
        with (
            patch.object(publish_moving, "commit_info", return_value=("a" * 40, moment)),
            patch.object(publish_moving, "base_version", return_value="0.1.0"),
            patch.object(publish_moving.subprocess, "run") as run,
        ):
            version = publish_moving.publish(
                "branch-feature-foo", branch="feature-foo", now=datetime(2026, 11, 27, tzinfo=timezone.utc)
            )
        self.assertEqual(version, "0.1.0.dev20261127000000")
        command = run.call_args_list[-1].args[0]
        self.assertEqual(command[command.index("--branch") + 1], "feature-foo")
        self.assertIn("golf_live.channel=branch-feature-foo", command)
        self.assertIn("golf_live.channel=branch-feature-foo", run.call_args_list[0].args[0])
        for call in run.call_args_list:
            self.assertIn("golf.cadmpeg=false", call.args[0])

    def test_beta_plan_uses_pypi_final_and_refuses_stale_dev(self):
        moment = datetime(2026, 12, 9, tzinfo=timezone.utc)

        def fetch(releases):
            return lambda url, timeout: io.StringIO(json.dumps({"releases": {v: [] for v in releases}}))

        with patch.object(publish_moving, "base_version", return_value="0.1.0"):
            version = publish_moving.beta_version(moment, fetch(["0.3.1", "0.3.0", "0.3.1.dev2"]))
            self.assertEqual(version, "0.3.2.dev20261209000000")
            self.assertLess(publish_marketplace.version_key("0.3.1"), publish_marketplace.version_key(version))
            with self.assertRaisesRegex(ValueError, "equal or higher"):
                publish_moving.beta_version(moment, fetch(["0.3.1", version]))
            with self.assertRaises(OSError):
                publish_moving.beta_version(moment, lambda *_args, **_kwargs: (_ for _ in ()).throw(OSError("offline")))
        with (
            patch.object(publish_moving, "commit_info") as commit,
            patch.object(publish_moving.subprocess, "run") as run,
        ):
            with self.assertRaisesRegex(SystemExit, "release.yml"):
                publish_moving.publish("beta", now=moment)
        commit.assert_not_called()
        run.assert_not_called()

    def test_wheel_pair_checks_version_channel_and_metadata(self):
        def write_pair(directory: Path, version: str, channel: str, **changes):
            for tag, ident in (("manylinux_2_34_x86_64", "a" * 32), ("win_amd64", "b" * 32)):
                info = f"design_once-{version}.dist-info"
                files = {
                    "design_once/build-id": ident,
                    "design_once/channel": channel + "\n",
                    "design_once/live/runtime.json": "{}",
                    f"{info}/METADATA": f"Name: design-once\nVersion: {version}\nRequires-Python: >=3.11\n",
                    f"{info}/WHEEL": f"Wheel-Version: 1.0\nTag: cp311-abi3-{tag}\n",
                    **changes,
                }
                with zipfile.ZipFile(directory / f"design_once-{version}-cp311-abi3-{tag}.whl", "w") as archive:
                    for name, text in files.items():
                        if text is not None:
                            archive.writestr(name.format(info=info), text)

        builds = {"linux": "a" * 32, "windows": "b" * 32}
        for version, channel in (("0.3.2.dev20261209000000", "beta"), ("0.3.2", "full")):
            with self.subTest(channel=channel), tempfile.TemporaryDirectory() as temp:
                write_pair(Path(temp), version, channel)
                self.assertEqual(check_wheels.check(Path(temp), version, channel), builds)
                other = "full" if channel == "beta" else "beta"
                with self.assertRaisesRegex(ValueError, f"not a {other} version"):
                    check_wheels.check(Path(temp), version, other)
                with patch.object(check_wheels, "wheel_build_ids", return_value={**builds, "linux": "a" * 64}):
                    with self.assertRaisesRegex(ValueError, "32 lowercase hex digits"):
                        check_wheels.check(Path(temp), version, channel)
                path = next(Path(temp).iterdir())
                with zipfile.ZipFile(path, "a") as archive:
                    archive.writestr("design_once/channel", other)
                with self.assertRaisesRegex(ValueError, "duplicate"):
                    check_wheels.check(Path(temp), version, channel)

        version = "0.3.2"
        info = f"design_once-{version}.dist-info"
        for changes, error in (
            ({"design_once/channel": "beta\n"}, "channel is not full"),
            ({"design_once/live/runtime.json": None}, "runtime from npm"),
            ({f"{info}/METADATA": f"Name: design-once\nVersion: {version}\nRequires-Python: >=3.10\n"}, "metadata"),
            (
                {
                    f"{info}/METADATA": f"Name: design-once\nVersion: {version}\nRequires-Python: >=3.11\nRequires-Dist: numpy\n"
                },
                "unexpected dependency",
            ),
            ({f"{info}/WHEEL": "Wheel-Version: 1.0\nTag: py3-none-any\n"}, "wheel tag"),
            ({f"{info}/WHEEL": None}, "missing"),
        ):
            with self.subTest(error=error), tempfile.TemporaryDirectory() as temp:
                write_pair(Path(temp), version, "full", **changes)
                with self.assertRaisesRegex(ValueError, error):
                    check_wheels.check(Path(temp), version, "full")
        with tempfile.TemporaryDirectory() as temp:
            write_pair(Path(temp), version, "full")
            with patch.object(check_wheels, "MAX_WHEEL_BYTES", 10):
                with self.assertRaisesRegex(ValueError, "compressed bytes"):
                    check_wheels.check(Path(temp), version, "full")

    def test_jj_bookmark_and_git_fallback(self):
        with (
            patch.object(Path, "exists", return_value=True),
            patch.object(subprocess, "check_output", return_value="topic/foo: abc123\n") as run,
        ):
            self.assertEqual(publish_branch.discover_branch(), "topic/foo")
            run.assert_called_once_with(["jj", "bookmark", "list", "-r", "@-"], text=True)
        with (
            patch.object(Path, "exists", return_value=False),
            patch.object(subprocess, "check_output", return_value="topic/git\n") as run,
        ):
            self.assertEqual(publish_branch.discover_branch(), "topic/git")
            run.assert_called_once_with(["git", "branch", "--show-current"], text=True)

    def test_branch_publish_refuses_a_dirty_source_checkout(self):
        with (
            patch.object(Path, "exists", return_value=True),
            patch.object(
                subprocess,
                "check_output",
                return_value="M oss/golf_live/plugins/design-once/.codex-plugin/plugin.json\n",
            ),
        ):
            with self.assertRaisesRegex(SystemExit, "differs from the release commit"):
                publish_branch.check_source_commit("a" * 40)

    def test_branch_plugin_publish_waits_for_the_matching_index(self):
        sha, version = "b" * 40, "0.2.0.dev20261127000000"
        index = {
            "commit": sha,
            "version": version,
            "builds": {"linux": "id"},
            "install": "uv tool install --force --index-url https://designonce.github.io/golf-live/branch-foo/simple/ 'design-once==0.2.0.dev20261127000000'",
            "launcher": f"https://github.com/designonce/golf-live/releases/download/branch-foo/"
            f"design_once-{version}-py3-none-any.whl",
        }
        with (
            patch.object(sys, "argv", ["publish-branch", "--branch", "foo"]),
            patch.object(publish_moving, "to_repository_root"),
            patch.object(publish_moving, "commit_info", return_value=(sha, None)),
            patch.object(publish_branch, "check_source_commit"),
            patch.object(publish_moving, "publish", return_value=version) as wheels,
            patch("builtins.print") as output,
            patch.object(publish_branch.urllib.request, "urlopen", return_value=io.StringIO(json.dumps(index))),
            patch.object(publish_marketplace, "publish") as plugin,
        ):
            publish_branch.main()
        output.assert_any_call(index["install"])
        wheels.assert_called_once_with("branch-foo", commit=sha, branch="foo")
        plugin.assert_called_once_with("branch-foo", version, index["builds"], sha, launcher_url=index["launcher"])
        index["commit"] = "c" * 40
        with (
            patch.object(sys, "argv", ["publish-branch", "--branch", "foo"]),
            patch.object(publish_moving, "to_repository_root"),
            patch.object(publish_moving, "commit_info", return_value=(sha, None)),
            patch.object(publish_branch, "check_source_commit"),
            patch.object(publish_moving, "publish", return_value=version),
            patch.object(publish_branch.urllib.request, "urlopen", return_value=io.StringIO(json.dumps(index))),
            patch.object(publish_marketplace, "publish") as plugin,
        ):
            with self.assertRaisesRegex(SystemExit, "index changed"):
                publish_branch.main()
        plugin.assert_not_called()

    def test_commit_time_from_jj(self):
        with (
            patch.object(Path, "exists", return_value=True),
            patch.object(publish_moving, "run", side_effect=["a" * 40, "2026-11-26 20:12:13.000 +11:00"]),
        ):
            sha, moment = publish_moving.commit_info()
        self.assertEqual(sha, "a" * 40)
        self.assertEqual(moment, datetime(2026, 11, 26, 9, 12, 13, tzinfo=timezone.utc))

    def test_absent_branch_release_and_tag_are_noop(self):
        missing = subprocess.CompletedProcess([], 1, "", "release not found")
        missing_ref = subprocess.CompletedProcess([], 1, "", "HTTP 404 Not Found")
        with (
            patch.object(subprocess, "run", side_effect=[missing, missing_ref, missing, missing_ref]) as run,
            patch.object(delete_branch_release, "update_pages", return_value=False) as pages,
            patch.object(delete_branch_release, "delete_marketplace_branch") as branches,
        ):
            delete_branch_release.delete("topic/foo")
            delete_branch_release.delete("topic/foo")
        branches.assert_called_with(publish_branch.tag_for("topic/foo"))
        self.assertEqual(run.call_count, 4)
        self.assertEqual(pages.call_count, 2)
        pages.assert_called_with("designonce/golf-live", "gh-pages", publish_branch.tag_for("topic/foo"))

    def test_cleanup_updates_pages_only_after_release_and_tag_deletion(self):
        calls = []

        def run(command, **kwargs):
            calls.append(command)
            return subprocess.CompletedProcess(command, 0, "", "")

        def pages(*args):
            self.assertEqual(len(calls), 4)
            self.assertIn("delete", calls[1])
            self.assertIn("DELETE", calls[3])

        with (
            patch.object(subprocess, "run", side_effect=run),
            patch.object(delete_branch_release, "recorded_branch", return_value="foo"),
            patch.object(delete_branch_release, "update_pages", side_effect=pages) as update,
            patch.object(delete_branch_release, "delete_marketplace_branch") as branch,
        ):
            delete_branch_release.delete("foo")
        branch.assert_called_once_with("branch-foo")
        update.assert_called_once_with("designonce/golf-live", "gh-pages", "branch-foo")

    def test_cleanup_deletes_the_plugin_branch_only_if_present(self):
        found = subprocess.CompletedProcess([], 0, "", "")
        missing = subprocess.CompletedProcess([], 1, "", "HTTP 404 Not Found")
        failed = subprocess.CompletedProcess([], 1, "", "HTTP 403 Forbidden")
        repo = "repos/designonce/DesignOnce/git"
        with patch.object(subprocess, "run", side_effect=[found, found]) as run:
            delete_branch_release.delete_marketplace_branch("branch-foo")
        self.assertEqual(run.call_args_list[0].args[0], ["gh", "api", f"{repo}/ref/heads/plugin/branch-foo"])
        self.assertEqual(
            run.call_args_list[1].args[0], ["gh", "api", "-X", "DELETE", f"{repo}/refs/heads/plugin/branch-foo"]
        )
        with patch.object(subprocess, "run", side_effect=[missing]) as run:
            delete_branch_release.delete_marketplace_branch("branch-foo")
        self.assertEqual(run.call_count, 1)
        with patch.object(subprocess, "run", side_effect=[failed]), self.assertRaisesRegex(RuntimeError, "403"):
            delete_branch_release.delete_marketplace_branch("branch-foo")

    def test_cleanup_api_errors_leave_pages_untouched(self):
        found = subprocess.CompletedProcess([], 0, "", "")
        failed = subprocess.CompletedProcess([], 1, "", "HTTP 403 Forbidden")
        for results in ([failed], [found, found, failed]):
            with (
                self.subTest(results=results),
                patch.object(subprocess, "run", side_effect=results),
                patch.object(delete_branch_release, "recorded_branch", return_value="foo"),
                patch.object(delete_branch_release, "update_pages") as pages,
                self.assertRaises(RuntimeError),
            ):
                delete_branch_release.delete("foo")
            pages.assert_not_called()
        with (
            patch.object(subprocess, "run", side_effect=[found, failed]),
            patch.object(delete_branch_release, "update_pages") as pages,
            self.assertRaisesRegex(RuntimeError, "403"),
        ):
            delete_branch_release.delete("foo")
        pages.assert_not_called()

    def test_failed_pages_publish_blocks_branch_plugin(self):
        with (
            patch.object(sys, "argv", ["publish-branch", "--branch", "foo"]),
            patch.object(publish_moving, "to_repository_root"),
            patch.object(publish_moving, "commit_info", return_value=("a" * 40, None)),
            patch.object(publish_branch, "check_source_commit"),
            patch.object(publish_moving, "publish", side_effect=RuntimeError("Pages failed")),
            patch.object(publish_marketplace, "publish") as plugin,
            self.assertRaisesRegex(RuntimeError, "Pages failed"),
        ):
            publish_branch.main()
        plugin.assert_not_called()

    def test_the_marketplace_copy_has_channel_version_and_build(self):
        with tempfile.TemporaryDirectory() as temp:
            oss, clone = Path(temp, "oss"), Path(temp, "clone")
            plugin = make_oss(oss)
            description = DESCRIPTION
            (clone / "plugins" / "design-once" / "old").mkdir(parents=True)
            commit = "a" * 40
            builds = {"linux": "linux-id", "windows": "windows-id"}
            beta_version = "0.2.0.dev20261126091213"
            publish_marketplace.write_tree(oss, clone, "beta", beta_version, builds, commit)
            self.assertEqual((clone / "README.md").read_text(), "readme")
            self.assertEqual((clone / "AGENTS.md").read_text(), "agent instructions")
            self.assertEqual((clone / "LICENSE-MIT").read_text(), "mit")
            self.assertEqual((clone / "LICENSE-APACHE").read_text(), "apache")
            self.assertEqual((clone / "plugins/design-once/skills/design-once/SKILL.md").read_text(), "skill")
            self.assertEqual((clone / "plugins/design-once/README.md").read_text(), "plugin readme")
            self.assertFalse((clone / "plugins/design-once/old").exists())
            manifest = json.loads((clone / "plugins/design-once/.claude-plugin/plugin.json").read_text())
            self.assertEqual(manifest["version"], "0.2.0.dev20261126091213")
            self.assertEqual(manifest["name"], "design-once-beta")
            self.assertEqual(manifest["displayName"], "Design once (beta)")
            self.assertEqual(manifest["description"], description)
            codex = json.loads((clone / "plugins/design-once/.codex-plugin/plugin.json").read_text())
            self.assertEqual(codex["version"], "0.2.0-dev.20261126091213")
            self.assertEqual(codex["name"], "design-once-beta")
            self.assertEqual(codex["interface"], {"defaultPrompt": "Make a model", "displayName": "Design once (beta)"})
            self.assertEqual(codex["description"], description)
            self.assertEqual(codex["skills"], "./skills/")
            self.assertNotIn("hooks", codex)
            golf = json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())
            self.assertEqual(golf["version"], manifest["version"])
            self.assertEqual(golf["build_id"], builds)
            self.assertEqual(golf["channel"], "beta")
            self.assertTrue((clone / "plugins/design-once/skills/design-once/scripts/wheel_cache.py").is_file())
            self.assertEqual(golf["protocol"], "7")
            self.assertEqual(golf["commit"], commit)
            self.assertEqual(
                golf["install"],
                "python scripts/wheel_cache.py 0.2.0.dev20261126091213 --install",
            )
            self.assertNotIn("fallback_release", golf)
            self.assertEqual(golf["source_repository"], "designonce/DesignOnce")
            self.assertFalse((plugin / "skills/design-once/golf.json").exists())
            market = json.loads((clone / ".claude-plugin/marketplace.json").read_text())
            self.assertEqual(market["name"], "design-once")
            self.assertEqual(
                market["plugins"],
                [{"name": "design-once-beta", "source": "./plugins/design-once", "description": description}],
            )
            codex_market = json.loads((clone / ".agents/plugins/marketplace.json").read_text())
            entry = codex_market["plugins"][0]
            self.assertEqual(entry["name"], "design-once-beta")
            self.assertEqual(entry["source"], {"source": "local", "path": "./plugins/design-once"})
            self.assertTrue((clone / entry["source"]["path"] / ".codex-plugin/plugin.json").is_file())
            self.assertEqual(entry["policy"], {"installation": "AVAILABLE", "authentication": "ON_INSTALL"})
            self.assertEqual(entry["category"], "Productivity")
            branch_version = "0.2.0.dev20261127000000"
            branch_url = (
                "https://github.com/designonce/golf-live/releases/download/branch-feature-foo/"
                f"design_once-{branch_version}-py3-none-any.whl"
            )
            publish_marketplace.write_tree(oss, clone, "branch-feature-foo", branch_version, builds, commit, branch_url)
            branch_golf = json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())
            self.assertEqual(
                branch_golf["install"],
                "python scripts/wheel_cache.py 0.2.0.dev20261127000000 --install --index https://designonce.github.io/golf-live/branch-feature-foo/simple/",
            )
            self.assertEqual(
                branch_golf["fallback_release"],
                "https://api.github.com/repos/designonce/golf-live/releases/tags/branch-feature-foo",
            )
            self.assertEqual(branch_golf["channel"], "branch-feature-foo")
            self.assertEqual(branch_golf["source_repository"], publish_marketplace.BUILD_REPO)
            self.assertEqual(
                json.loads((clone / ".claude-plugin/marketplace.json").read_text())["plugins"],
                [{"name": "design-once", "source": "./plugins/design-once", "description": description}],
            )
            self.assertEqual(
                [p["name"] for p in json.loads((clone / ".agents/plugins/marketplace.json").read_text())["plugins"]],
                ["design-once"],
            )
            for kind in (".claude-plugin", ".codex-plugin"):
                self.assertEqual(
                    json.loads((clone / "plugins/design-once" / kind / "plugin.json").read_text())["name"],
                    "design-once",
                )
            self.assertEqual(branch_golf["protocol"], "7")
            publish_marketplace.write_tree(oss, clone, "full", "0.2.0", builds, commit, npm_published=True)
            full_golf = json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())
            self.assertEqual(full_golf["install"], "uv tool install --force 'design-once==0.2.0'")
            self.assertFalse((clone / "plugins/design-once/skills/design-once/scripts").exists())
            self.assertNotIn("fallback_release", full_golf)
            self.assertEqual(full_golf["channel"], "full")
            self.assertEqual(full_golf["source_repository"], "designonce/DesignOnce")
            # Each channel's branch lists only its own plugin; the default branch lists both.
            self.assertEqual(
                json.loads((clone / ".claude-plugin/marketplace.json").read_text())["plugins"],
                [{"name": "design-once", "source": "./plugins/design-once", "description": description}],
            )
            self.assertEqual(
                json.loads((clone / ".agents/plugins/marketplace.json").read_text())["plugins"],
                [
                    {
                        "name": "design-once",
                        "source": {"source": "local", "path": "./plugins/design-once"},
                        "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
                        "category": "Productivity",
                    }
                ],
            )
            for kind in (".claude-plugin", ".codex-plugin"):
                full_manifest = json.loads((clone / "plugins/design-once" / kind / "plugin.json").read_text())
                self.assertEqual(full_manifest["name"], "design-once")
                if kind == ".claude-plugin":
                    self.assertEqual(full_manifest["displayName"], "Design once")
                else:
                    self.assertEqual(full_manifest["interface"], {"defaultPrompt": "Make a model"})
            self.assertEqual(full_golf["protocol"], "7")
            self.assertEqual(
                full_golf["npm"],
                {
                    "version": "0.2.0",
                    "cinema": "@design-once/cinema-js@0.2.0",
                    "kernel": "@design-once/golf-js@0.2.0",
                },
            )
            self.assertNotIn("npm", branch_golf)
            publish_marketplace.write_tree(oss, clone, "beta", beta_version, builds, commit, npm_published=True)
            beta_golf = json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())
            self.assertEqual(beta_golf["npm"]["version"], "0.2.0-dev.20261126091213")
            second_version = "0.2.0.dev20261127091213"
            publish_marketplace.write_tree(oss, clone, "beta", second_version, builds, commit)
            self.assertEqual(
                json.loads((clone / "plugins/design-once/.claude-plugin/plugin.json").read_text())["version"],
                second_version,
            )
            self.assertEqual(
                json.loads((clone / "plugins/design-once/.codex-plugin/plugin.json").read_text())["version"],
                "0.2.0-dev.20261127091213",
            )
            self.assertEqual(
                json.loads((clone / ".claude-plugin/marketplace.json").read_text())["plugins"][0]["name"],
                "design-once-beta",
            )
            self.assertEqual(
                json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())["version"],
                second_version,
            )
            self.assertEqual(
                json.loads((plugin / ".claude-plugin/plugin.json").read_text())["displayName"], "Design once"
            )
            self.assertEqual(
                json.loads((plugin / ".codex-plugin/plugin.json").read_text())["interface"],
                {"defaultPrompt": "Make a model"},
            )

    def test_the_default_branch_lists_full_and_beta_from_their_branches(self):
        with tempfile.TemporaryDirectory() as temp:
            oss = Path(temp)
            manifest = oss / "golf_live/plugins/design-once/.claude-plugin/plugin.json"
            manifest.parent.mkdir(parents=True)
            manifest.write_text(json.dumps({"description": "CAD"}))
            catalogs = publish_marketplace.main_catalogs(oss)
        sources = [
            {
                "source": "git-subdir",
                "url": "https://github.com/designonce/DesignOnce.git",
                "path": "plugins/design-once",
                "ref": ref,
            }
            for ref in ("plugin/full", "plugin/beta")
        ]
        claude = catalogs[".claude-plugin/marketplace.json"]
        self.assertEqual(claude["name"], "design-once")
        self.assertEqual(
            [(p["name"], p["source"], p["description"]) for p in claude["plugins"]],
            [("design-once", sources[0], "CAD"), ("design-once-beta", sources[1], "CAD")],
        )
        codex = catalogs[".agents/plugins/marketplace.json"]
        self.assertEqual(codex["name"], "design-once")
        self.assertEqual(
            [(p["name"], p["source"]) for p in codex["plugins"]],
            [("design-once", sources[0]), ("design-once-beta", sources[1])],
        )

    def test_a_new_channel_branch_holds_only_the_plugin(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            oss = root / "oss"
            make_oss(oss)
            remote = root / "remote.git"
            subprocess.run(["git", "init", "--quiet", "--bare", "--initial-branch", "main", str(remote)], check=True)
            env = {
                **os.environ,
                "GIT_AUTHOR_NAME": "t",
                "GIT_AUTHOR_EMAIL": "t@example.invalid",
                "GIT_COMMITTER_NAME": "t",
                "GIT_COMMITTER_EMAIL": "t@example.invalid",
            }
            # The default branch holds the source, which a channel branch must not inherit.
            source = root / "source"
            subprocess.run(["git", "init", "--quiet", "--initial-branch", "main", str(source)], check=True)
            (source / "Cargo.toml").write_text("[workspace]")
            subprocess.run(["git", "-C", str(source), "add", "--all"], check=True)
            subprocess.run(["git", "-C", str(source), "commit", "--quiet", "-m", "source"], check=True, env=env)
            subprocess.run(["git", "-C", str(source), "push", "--quiet", str(remote), "main"], check=True)

            def git(*args):
                return subprocess.check_output(["git", "-C", str(remote), *args], text=True)

            builds = {"linux": "linux-id"}
            with patch.object(publish_marketplace, "oss_root", return_value=oss):
                self.assertTrue(
                    publish_marketplace.push_channel(remote.as_uri(), env, "full", "0.2.0", builds, "a" * 40)
                )
                self.assertEqual(git("rev-list", "--count", "plugin/full").strip(), "1")
                files = git("ls-tree", "-r", "--name-only", "plugin/full").split()
                self.assertNotIn("Cargo.toml", files)
                self.assertIn("plugins/design-once/skills/design-once/golf.json", files)
                self.assertIn(".claude-plugin/marketplace.json", files)
                # The same release again changes nothing; a newer one adds a commit on the branch.
                self.assertFalse(
                    publish_marketplace.push_channel(remote.as_uri(), env, "full", "0.2.0", builds, "a" * 40)
                )
                self.assertTrue(
                    publish_marketplace.push_channel(remote.as_uri(), env, "full", "0.2.1", builds, "b" * 40)
                )
                self.assertEqual(git("rev-list", "--count", "plugin/full").strip(), "2")
                with self.assertRaisesRegex(SystemExit, "newer marketplace version"):
                    publish_marketplace.push_channel(remote.as_uri(), env, "full", "0.2.0", builds, "c" * 40)
            self.assertEqual(git("rev-list", "--count", "main").strip(), "1")

    def test_beta_dry_run_checks_clients_without_publishing_tokens(self):
        with tempfile.TemporaryDirectory() as temp:
            oss = Path(temp)
            make_oss(oss)
            with (
                patch.object(publish_marketplace, "oss_root", return_value=oss),
                patch.dict(os.environ, {"GH_TOKEN": "secret", "GITHUB_TOKEN": "secret"}),
                patch.object(check_marketplaces, "check") as client,
                patch.object(publish_marketplace, "push_channel") as push,
            ):
                self.assertTrue(
                    publish_marketplace.publish(
                        "beta",
                        "0.3.2.dev20261209000000",
                        {"linux": "a" * 32, "windows": "b" * 32},
                        "a" * 40,
                        push=False,
                        npm_published=True,
                    )
                )
            client.assert_called_once_with(oss)
            push.assert_not_called()
            with self.assertRaisesRegex(SystemExit, "32 lowercase hex digits"):
                publish_marketplace.publish(
                    "beta",
                    "0.3.2.dev20261209000000",
                    {"linux": "a" * 64, "windows": "b" * 32},
                    "a" * 40,
                    push=False,
                    npm_published=True,
                )

    def test_channel_branches_and_version_order(self):
        self.assertEqual(publish_marketplace.branch_for("full"), "plugin/full")
        self.assertEqual(publish_marketplace.branch_for("beta"), "plugin/beta")
        self.assertEqual(publish_marketplace.branch_for("branch-feature-foo"), "plugin/branch-feature-foo")
        for channel in ["branch-a/b", "branch-", "latest"]:
            with self.assertRaisesRegex(SystemExit, "invalid channel"):
                publish_marketplace.branch_for(channel)
        with tempfile.TemporaryDirectory() as temp:
            clone = Path(temp)
            manifest = clone / "plugins/design-once/.claude-plugin/plugin.json"
            manifest.parent.mkdir(parents=True)
            manifest.write_text(json.dumps({"version": "0.2.0.dev20261127000000"}))
            golf = clone / "plugins/design-once/skills/design-once/golf.json"
            golf.parent.mkdir(parents=True)
            golf.write_text("{}")
            with self.assertRaisesRegex(SystemExit, "newer marketplace version"):
                publish_marketplace.check_version(clone, "0.2.0.dev20261126000000")
            publish_marketplace.check_version(clone, "0.2.0.dev20261128000000")
            with self.assertRaisesRegex(SystemExit, "newer marketplace version"):
                publish_marketplace.check_version(clone, "0.1.9")
            golf.unlink()
            publish_marketplace.check_version(clone, "0.1.0")  # Legacy source version.

    def test_pypi_watches_the_dispatched_run_and_links_its_zip(self):
        version = "0.2.0"
        repo = publish_pypi.REPO
        self.assertEqual(repo, "designonce/DesignOnce")
        run = {"workflow_run_id": 12, "html_url": f"https://github.com/{repo}/actions/runs/12"}
        dispatch = subprocess.CompletedProcess([], 0, stdout=json.dumps(run))
        artifact = {"id": 34, "name": "design-once-chatgpt-0.2.0.zip", "expired": False}
        with (
            patch.object(subprocess, "run", side_effect=[dispatch, subprocess.CompletedProcess([], 0)]) as gh,
            patch.object(subprocess, "check_output", return_value=json.dumps({"artifacts": [artifact]})) as api,
        ):
            self.assertEqual(publish_pypi.start("a" * 40, version), 12)
            self.assertEqual(
                json.loads(gh.call_args_list[0].kwargs["input"]),
                {
                    "ref": "main",
                    "inputs": {"channel": "full", "commit": "a" * 40, "version": version},
                },
            )
            self.assertEqual(gh.call_args.args[0], ["gh", "run", "watch", "12", "--repo", repo, "--exit-status"])
            self.assertEqual(publish_pypi.chatgpt_zip_url(12, version), f"{run['html_url']}/artifacts/34")
            api.assert_called_once_with(
                ["gh", "api", f"repos/{repo}/actions/runs/12/artifacts?name={artifact['name']}"], text=True
            )

        with patch.object(subprocess, "check_output", return_value='{"artifacts": []}'):
            self.assertIsNone(publish_pypi.chatgpt_zip_url(12, version))

    def test_chatgpt_package_keeps_the_full_release_skills_and_omits_marketplace_metadata(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            oss, stage, dist = root / "oss", root / "stage", root / "dist"
            make_oss(oss)
            icon = root / "icon.png"
            icon.write_bytes(b"test icon")
            publish_marketplace.write_tree(oss, stage, "full", "0.2.0", {"linux": "id"}, "a" * 40)
            plugin = stage / "plugins/design-once"
            output = package_chatgpt.package(plugin, dist, icon=icon)
            self.assertEqual(output.name, "design-once-chatgpt-0.2.0.zip")
            with ZipFile(output) as archive:
                self.assertIsNone(archive.testzip())
                self.assertCountEqual(
                    archive.namelist(),
                    [
                        "plugin.json",
                        "assets/icon.png",
                        "skills/design-once/SKILL.md",
                        "skills/design-once/golf.json",
                        "LICENSE-MIT",
                        "LICENSE-APACHE",
                    ],
                )
                self.assertEqual(archive.read("LICENSE-MIT"), b"mit")
                self.assertEqual(archive.read("LICENSE-APACHE"), b"apache")
                manifest = json.loads(archive.read("plugin.json"))
                self.assertEqual(manifest["$schema"], package_chatgpt.SCHEMA)
                self.assertEqual((manifest["name"], manifest["version"]), ("design-once", "0.2.0"))
                interface = manifest["extensions"]["com.openai"]["interface"]
                self.assertEqual(interface["category"], "Productivity")
                self.assertEqual(
                    interface["privacyPolicyURL"], "https://github.com/designonce/DesignOnce/blob/main/PRIVACY.md"
                )
                self.assertEqual(
                    interface["termsOfServiceURL"], "https://github.com/designonce/DesignOnce/blob/main/TERMS.md"
                )
                self.assertEqual(archive.read(interface["logo"].removeprefix("./")), b"test icon")
                self.assertEqual(interface["logo"], interface["composerIcon"])
                golf = archive.read("skills/design-once/golf.json")
                self.assertEqual(golf, (plugin / "skills/design-once/golf.json").read_bytes())
                self.assertEqual(json.loads(golf)["build_id"], {"linux": "id"})

            output = package_chatgpt.package(plugin, dist, terms_of_service_url="https://example.com/terms", icon=icon)
            with ZipFile(output) as archive:
                interface = json.loads(archive.read("plugin.json"))["extensions"]["com.openai"]["interface"]
                self.assertEqual(interface["termsOfServiceURL"], "https://example.com/terms")
                self.assertEqual(interface["privacyPolicyURL"], package_chatgpt.PRIVACY_POLICY_URL)

            with self.assertRaisesRegex(ValueError, "https|HTTPS"):
                package_chatgpt.package(plugin, dist, privacy_policy_url="http://example.com/privacy", icon=icon)
            for change in ({"channel": "beta"}, {"version": "0.2.1"}):
                (plugin / "skills/design-once/golf.json").write_text(json.dumps({**json.loads(golf), **change}))
                with self.assertRaisesRegex(ValueError, "match the full release version"):
                    package_chatgpt.package(plugin, dist, icon=icon)
            (plugin / ".codex-plugin/plugin.json").write_text(
                json.dumps({"name": "design-once-beta", "version": "0.2.0-dev.20261127000000"})
            )
            with self.assertRaisesRegex(ValueError, "final design-once plugin"):
                package_chatgpt.package(plugin, dist, icon=icon)

    def test_chatgpt_package_ships_a_png_icon(self):
        self.assertTrue(package_chatgpt.SOURCE_ICON.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"))

    def test_chatgpt_package_adds_its_icon_to_a_script_free_full_release(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            oss, stage, dist = root / "oss", root / "stage", root / "dist"
            make_oss(oss)
            icon = root / "icon.png"
            icon.write_bytes(b"listing icon")
            publish_marketplace.write_tree(oss, stage, "full", "0.2.0", {"linux": "id"}, "a" * 40)
            plugin = stage / "plugins/design-once"
            self.assertEqual([path for path in plugin.rglob("*.png")], [])
            with ZipFile(package_chatgpt.package(plugin, dist, icon=icon)) as archive:
                self.assertEqual(archive.read("assets/icon.png"), b"listing icon")
                self.assertNotIn("skills/design-once/scripts/wheel_cache.py", archive.namelist())
                golf = json.loads(archive.read("skills/design-once/golf.json"))
                self.assertEqual(golf["install"], "uv tool install --force 'design-once==0.2.0'")

    def test_the_merge_title_names_the_branch_and_pull_request(self):
        self.assertEqual(
            publish_moving.merge_label("Merge pull request #214 from designonce/golf-live-beta"),
            ("golf-live-beta", "214"),
        )
        self.assertEqual(publish_moving.merge_label("Fix a typo"), (None, None))

    def test_the_marketplace_copy_refuses_a_link(self):
        with tempfile.TemporaryDirectory() as temp:
            oss, clone = Path(temp, "oss"), Path(temp, "clone")
            plugin = oss / "golf_live" / "plugins" / "design-once"
            (plugin / ".claude-plugin").mkdir(parents=True)
            (plugin / ".claude-plugin" / "plugin.json").write_text(
                json.dumps({"name": "design-once", "description": "d"})
            )
            Path(temp, "private.txt").write_text("secret")
            (plugin / "leak.txt").symlink_to(Path(temp, "private.txt"))
            with self.assertRaisesRegex(SystemExit, "link"):
                publish_marketplace.write_tree(oss, clone, "full", "0.2.0", {"linux": "id"}, "a" * 40)
            self.assertFalse((clone / "plugins" / "design-once" / "leak.txt").exists())


if __name__ == "__main__":
    unittest.main()
