# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import subprocess
import sys
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import patch

import io
import json
import tempfile

import publish_branch
import publish_marketplace
import publish_moving
import publish_pypi
import urllib.error
import delete_branch_release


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

    def test_nightly_wheels_receive_the_channel(self):
        moment = datetime(2026, 11, 26, tzinfo=timezone.utc)
        with (
            patch.object(publish_moving, "commit_info", return_value=("a" * 40, moment)),
            patch.object(publish_moving, "base_version", return_value="0.1.0"),
            patch.object(publish_moving, "subject", return_value="ordinary commit"),
            patch.object(publish_moving.subprocess, "run") as run,
        ):
            publish_moving.publish("nightly", now=moment)
        self.assertEqual(run.call_count, 2)
        for call in run.call_args_list:
            self.assertIn("golf_live.channel=nightly", call.args[0])
            self.assertIn("golf.cadmpeg=false", call.args[0])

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
        ):
            delete_branch_release.delete("topic/foo")
            delete_branch_release.delete("topic/foo")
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
        ):
            delete_branch_release.delete("foo")
        update.assert_called_once_with("designonce/golf-live", "gh-pages", "branch-foo")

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
            plugin = oss / "golf_live" / "plugins" / "design-once"
            (plugin / ".claude-plugin").mkdir(parents=True)
            (plugin / ".codex-plugin").mkdir()
            description = "CAD modelling, STEP import, measurement, review, and live 3D views with golf."
            (plugin / ".codex-plugin/plugin.json").write_text(
                json.dumps(
                    {
                        "name": "design-once",
                        "version": "0.1.4",
                        "description": description,
                        "skills": "./skills/",
                        "interface": {"defaultPrompt": "Make a model"},
                    }
                )
            )
            (plugin / "skills" / "design-once").mkdir(parents=True)
            (plugin / "skills" / "design-once" / "SKILL.md").write_text("skill")
            (plugin / "README.md").write_text("plugin readme")
            (plugin / ".claude-plugin" / "plugin.json").write_text(
                json.dumps(
                    {
                        "name": "design-once",
                        "version": "0.1.4",
                        "description": description,
                        "displayName": "Design once",
                    }
                )
            )
            (oss / "golf_live" / "release").mkdir(parents=True)
            (oss / "golf_live" / "release" / "golf-live-README.md").write_text("readme")
            (oss / "golf_live" / "release" / "golf-live-AGENTS.md").write_text("agent instructions")
            (oss / "LICENSE-MIT").write_text("mit")
            (oss / "LICENSE-APACHE").write_text("apache")
            protocol_file = oss / "golf_live/crates/golf_live_protocol/src/protocol_version.txt"
            protocol_file.parent.mkdir(parents=True)
            protocol_file.write_text("7\n")
            (clone / "plugins" / "design-once" / "old").mkdir(parents=True)
            commit = "a" * 40
            builds = {"linux": "linux-id", "windows": "windows-id"}
            nightly_version = "0.2.0.dev20261126091213"
            nightly_url = (
                f"https://github.com/designonce/golf-live/releases/download/v{nightly_version}/"
                f"design_once-{nightly_version}-py3-none-any.whl"
            )
            publish_marketplace.write_tree(oss, clone, "nightly", nightly_version, builds, commit, nightly_url)
            self.assertEqual((clone / "README.md").read_text(), "readme")
            self.assertEqual((clone / "AGENTS.md").read_text(), "agent instructions")
            self.assertEqual((clone / "LICENSE-MIT").read_text(), "mit")
            self.assertEqual((clone / "LICENSE-APACHE").read_text(), "apache")
            self.assertEqual((clone / "plugins/design-once/skills/design-once/SKILL.md").read_text(), "skill")
            self.assertEqual((clone / "plugins/design-once/README.md").read_text(), "plugin readme")
            self.assertFalse((clone / "plugins/design-once/old").exists())
            manifest = json.loads((clone / "plugins/design-once/.claude-plugin/plugin.json").read_text())
            self.assertEqual(manifest["version"], "0.2.0.dev20261126091213")
            self.assertEqual(manifest["name"], "design-once-nightly")
            self.assertEqual(manifest["displayName"], "Design once (nightly)")
            self.assertEqual(manifest["description"], description)
            codex = json.loads((clone / "plugins/design-once/.codex-plugin/plugin.json").read_text())
            self.assertEqual(codex["version"], "0.2.0-dev.20261126091213")
            self.assertEqual(codex["name"], "design-once-nightly")
            self.assertEqual(
                codex["interface"], {"defaultPrompt": "Make a model", "displayName": "Design once (nightly)"}
            )
            self.assertEqual(codex["description"], description)
            self.assertEqual(codex["skills"], "./skills/")
            self.assertNotIn("hooks", codex)
            golf = json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())
            self.assertEqual(golf["version"], manifest["version"])
            self.assertEqual(golf["build_id"], builds)
            self.assertEqual(golf["channel"], "nightly")
            self.assertEqual(golf["protocol"], "7")
            self.assertEqual(golf["commit"], commit)
            self.assertEqual(
                golf["install"],
                "python scripts/wheel_cache.py 0.2.0.dev20261126091213 --install --index https://designonce.github.io/golf-live/nightly/simple/",
            )
            self.assertEqual(
                golf["fallback_release"],
                f"https://api.github.com/repos/designonce/golf-live/releases/tags/v{nightly_version}",
            )
            self.assertFalse((plugin / "skills/design-once/golf.json").exists())
            market = json.loads((clone / ".claude-plugin/marketplace.json").read_text())
            self.assertEqual(market["name"], "golf-live")
            self.assertEqual(
                market["plugins"],
                [{"name": "design-once-nightly", "source": "./plugins/design-once", "description": description}],
            )
            codex_market = json.loads((clone / ".agents/plugins/marketplace.json").read_text())
            entry = codex_market["plugins"][0]
            self.assertEqual(entry["name"], "design-once-nightly")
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
            self.assertEqual(full_golf["install"], "python scripts/wheel_cache.py 0.2.0 --install")
            self.assertNotIn("fallback_release", full_golf)
            self.assertEqual(full_golf["channel"], "full")
            self.assertEqual(
                json.loads((clone / ".claude-plugin/marketplace.json").read_text())["plugins"],
                [
                    {"name": "design-once", "source": "./plugins/design-once", "description": description},
                    {
                        "name": "design-once-nightly",
                        "source": {
                            "source": "git-subdir",
                            "url": "designonce/golf-live",
                            "path": "plugins/design-once",
                            "ref": "nightly",
                        },
                        "description": description,
                    },
                ],
            )
            self.assertEqual(
                json.loads((clone / ".agents/plugins/marketplace.json").read_text())["plugins"],
                [
                    {
                        "name": name,
                        "source": source,
                        "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
                        "category": "Productivity",
                    }
                    for name, source in (
                        ("design-once", {"source": "local", "path": "./plugins/design-once"}),
                        (
                            "design-once-nightly",
                            {
                                "source": "git-subdir",
                                "url": "designonce/golf-live",
                                "path": "plugins/design-once",
                                "ref": "nightly",
                            },
                        ),
                    )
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
            publish_marketplace.write_tree(oss, clone, "nightly", nightly_version, builds, commit, nightly_url, True)
            nightly_golf = json.loads((clone / "plugins/design-once/skills/design-once/golf.json").read_text())
            self.assertEqual(nightly_golf["npm"]["version"], "0.2.0-dev.20261126091213")
            second_version = "0.2.0.dev20261127091213"
            second_url = f"https://github.com/designonce/golf-live/releases/download/v{second_version}/design_once-{second_version}-py3-none-any.whl"
            publish_marketplace.write_tree(oss, clone, "nightly", second_version, builds, commit, second_url)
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
                "design-once-nightly",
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

    def test_channel_branches_and_version_order(self):
        self.assertIsNone(publish_marketplace.branch_for("full"))
        self.assertEqual(publish_marketplace.branch_for("nightly"), "nightly")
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

    def pypi_fetch(self, names=None, status=200, text=None):
        expected_url = "https://pypi.org/pypi/design-once/0.1.0/json"

        def fetch(url, timeout):
            self.assertEqual((url, timeout), (expected_url, 10))
            if status != 200:
                raise urllib.error.HTTPError(url, status, "error", None, None)
            return io.StringIO(text if text is not None else json.dumps({"urls": [{"filename": n} for n in names]}))

        return fetch

    def test_pypi_absent_or_empty_files_allow_a_final_version(self):
        linux, windows = publish_pypi.expected_wheels("0.1.0")
        self.assertEqual(
            {linux, windows},
            {"design_once-0.1.0-cp311-abi3-manylinux_2_34_x86_64.whl", "design_once-0.1.0-cp311-abi3-win_amd64.whl"},
        )
        for fetch in (self.pypi_fetch(status=404), self.pypi_fetch([])):
            self.assertEqual(publish_pypi.on_pypi("0.1.0", fetch), set())
            publish_pypi.check("0.1.0", fetch)
        for version in ["0.1.0rc1", "0.1.0.dev20261126000000", "0.1.0-rc.1"]:
            with self.assertRaisesRegex(SystemExit, "not a final version"):
                publish_pypi.check(version, self.pypi_fetch([]))

    def test_pypi_complete_files_refuse_reuse(self):
        names = publish_pypi.expected_wheels("0.1.0")
        self.assertEqual(publish_pypi.on_pypi("0.1.0", self.pypi_fetch(names)), names)
        with self.assertRaisesRegex(SystemExit, "higher --version"):
            publish_pypi.check("0.1.0", self.pypi_fetch(names))

    def test_pypi_partial_or_unexpected_files_require_a_higher_version(self):
        names = publish_pypi.expected_wheels("0.1.0")
        for found in [{name} for name in names] + [{"other-0.1.0.whl"}]:
            with self.subTest(found=found), self.assertRaises(SystemExit) as error:
                publish_pypi.check("0.1.0", self.pypi_fetch(found))
            message = str(error.exception)
            self.assertIn("higher --version", message)
            for missing in names - found:
                self.assertIn(missing, message)
            for unexpected in found - names:
                self.assertIn(unexpected, message)

    def test_pypi_errors_fail_closed(self):
        for status in (403, 500):
            with self.assertRaises(urllib.error.HTTPError):
                publish_pypi.check("0.1.0", self.pypi_fetch(status=status))
        for text in ("{", "{}", '{"urls": null}', '{"urls": [null]}'):
            with self.subTest(text=text), self.assertRaises((ValueError, TypeError)):
                publish_pypi.check("0.1.0", self.pypi_fetch(text=text))

    def test_a_pypi_release_comes_from_one_build_of_main(self):
        self.assertEqual(publish_pypi.pypi_version("0.1.0.dev20261127031500"), "0.1.0")
        for tag in ["nightly", "latest", "branch-foo"]:
            with self.assertRaisesRegex(SystemExit, "moves"):
                publish_pypi.release_index(tag)
        index = {"version": "0.1.0.dev1", "commit": "b" * 40}

        class Response:
            def __enter__(self):
                return io.StringIO(json.dumps(index))

            def __exit__(self, *_):
                return False

        self.assertEqual(publish_pypi.release_index("v0.1.0.dev1", lambda url, timeout: Response()), index)

    def test_the_merge_title_names_the_branch_and_pull_request(self):
        self.assertEqual(
            publish_moving.merge_label("Merge pull request #214 from designonce/golf-live-nightly"),
            ("golf-live-nightly", "214"),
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
