# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
import os
import subprocess
import sys
import unittest
import urllib.error
from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import Mock, patch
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
    def test_marketplace_client_requires_an_absolute_path_and_exact_version(self):
        def result(text):
            return subprocess.CompletedProcess([], 0, stdout=text)

        with patch.object(subprocess, "run") as run:
            run.side_effect = [result("/tools/codex\n"), result("codex-cli 1\n")]
            path = check_marketplaces.resolve_client("@openai/codex@1", "codex", "codex-cli 1", Path("."), {})
            self.assertEqual(path, "/tools/codex")
            self.assertIn("--package=@openai/codex@1", run.call_args_list[0].args[0])
            self.assertEqual(run.call_args.args[0], [path, "--version"])
            for replies in ([result("codex")], [result(path), result("codex-cli 2")]):
                run.side_effect = replies
                with self.assertRaises(ValueError):
                    check_marketplaces.resolve_client("@openai/codex@1", "codex", "codex-cli 1", Path("."), {})

    def test_provisioned_marketplace_clients_bypass_npm_and_require_the_pinned_version(self):
        for binary in ("codex", "claude"):
            with (
                self.subTest(binary=binary),
                patch.object(os, "access", return_value=True),
                patch.object(subprocess, "run") as run,
            ):
                key = f"GOLF_MARKETPLACE_{binary.upper()}"
                path = f"/tools/{binary}"
                env = {key: path}
                run.return_value = subprocess.CompletedProcess([], 0, stdout="version 1\n")
                self.assertEqual(check_marketplaces.resolve_client("pkg@1", binary, "version 1", Path("."), env), path)
                run.assert_called_once()
                self.assertEqual(run.call_args.args[0], [path, "--version"])
                with self.assertRaisesRegex(ValueError, "Expected version 2"):
                    check_marketplaces.resolve_client("pkg@2", binary, "version 2", Path("."), env)
                with self.assertRaisesRegex(ValueError, "absolute path"):
                    check_marketplaces.resolve_client("pkg@1", binary, "version 1", Path("."), {key: binary})

    def test_missing_marketplace_client_uses_pinned_npm_package(self):
        env = {"GOLF_MARKETPLACE_CODEX": "/unavailable/codex"}
        with patch.object(os, "access", return_value=False), patch.object(subprocess, "run") as run:
            run.side_effect = [
                subprocess.CompletedProcess([], 0, stdout="/npm/codex\n"),
                subprocess.CompletedProcess([], 0, stdout="codex-cli 1\n"),
            ]
            path = check_marketplaces.resolve_client("@openai/codex@1", "codex", "codex-cli 1", Path("."), env)
            self.assertIn("--package=@openai/codex@1", run.call_args_list[0].args[0])
            self.assertEqual(path, "/npm/codex")
            self.assertEqual(run.call_args.args[0], [path, "--version"])

    def test_dev_version_uses_the_utc_second(self):
        moment = datetime.fromisoformat("2026-11-26T11:12:13+02:00")
        self.assertEqual(publish_moving.dev_version("0.1.0", moment), "0.1.0.dev20261126091213")

    def test_same_second_branch_version_uses_next_second(self):
        moment = datetime(2026, 12, 15, 1, 2, 3, tzinfo=timezone.utc)
        with (
            patch.object(publish_branch, "datetime") as clock,
            patch.object(publish_moving, "base_version", return_value="0.2.0"),
            patch.object(
                publish_branch.urllib.request,
                "urlopen",
                return_value=io.StringIO(json.dumps({"version": "0.2.0.dev20261215010203"})),
            ),
        ):
            clock.now.return_value = moment
            self.assertEqual(publish_branch.next_version("branch-foo"), "0.2.0.dev20261215010204")

    def test_a_planned_version_must_be_a_dev_version_of_the_base(self):
        self.assertEqual(
            publish_moving.checked_dev_version("0.1.0.dev20261126091213", "0.1.0"), "0.1.0.dev20261126091213"
        )
        for version in ("0.2.0.dev20261126091213", "0.1.0", "0.1.0.dev2026", "0.1.0.dev20261126091213x"):
            with self.assertRaises(ValueError):
                publish_moving.checked_dev_version(version, "0.1.0")

    def test_branch_tag_sanitizes_every_unsupported_character(self):
        self.assertRegex(publish_branch.tag_for("feature/a b@c"), r"^branch-feature-a-b-c-[0-9a-f]{8}$")
        self.assertRegex(publish_branch.tag_for("foo._-"), r"^branch-foo----[0-9a-f]{8}$")
        self.assertRegex(publish_branch.tag_for("Foo"), r"^branch-foo-[0-9a-f]{8}$")
        self.assertNotEqual(publish_branch.tag_for("Foo"), publish_branch.tag_for("foo"))
        # Two branches that sanitise to the same name never share a release.
        self.assertNotEqual(publish_branch.tag_for("feature/foo"), publish_branch.tag_for("feature-foo"))
        self.assertEqual(publish_branch.tag_for("feature-foo"), "branch-feature-foo")

    def test_a_release_from_another_branch_is_not_deleted(self):
        with (
            patch.object(delete_branch_release, "identity", return_value=(123, "a" * 40)),
            patch.object(delete_branch_release, "recorded_branch", return_value="feature/other"),
            patch.object(delete_branch_release, "optional_api", return_value=None),
            patch.object(delete_branch_release, "update_pages") as pages,
            self.assertRaisesRegex(RuntimeError, "not feature-foo"),
        ):
            delete_branch_release.delete("feature-foo")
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
        build, check, _ = run.call_args_list
        self.assertIn("golf_live.channel=branch-feature-foo", build.args[0])
        self.assertEqual(build.args[0][:2], ["buck2", "build"])
        self.assertEqual(check.args[0], ["buck2", "test", *build.args[0][2:-1], "oss//cinema_js:shipping_test"])
        self.assertTrue(check.kwargs["check"])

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
            for tag, ident in (
                ("manylinux_2_34_x86_64", "a" * 32),
                ("win_amd64", "b" * 32),
                ("macosx_11_0_arm64", "c" * 32),
            ):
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

        builds = {"linux": "a" * 32, "windows": "b" * 32, "macos": "c" * 32}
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
            patch.object(publish_branch, "next_version", return_value=version),
            patch("builtins.print") as output,
            patch.object(publish_branch.urllib.request, "urlopen", return_value=io.StringIO(json.dumps(index))),
            patch.object(publish_marketplace, "publish") as plugin,
        ):
            publish_branch.main()
        output.assert_any_call("             claude plugin install design-once-foo@golf-live")
        output.assert_any_call("       codex plugin add design-once-foo@golf-live")
        wheels.assert_called_once_with("branch-foo", commit=sha, branch="foo", version=version)
        plugin.assert_called_once_with("branch-foo", version, index["builds"], sha, launcher_url=index["launcher"])
        index["commit"] = "c" * 40
        with (
            patch.object(sys, "argv", ["publish-branch", "--branch", "foo"]),
            patch.object(publish_moving, "to_repository_root"),
            patch.object(publish_moving, "commit_info", return_value=(sha, None)),
            patch.object(publish_branch, "check_source_commit"),
            patch.object(publish_moving, "publish", return_value=version),
            patch.object(publish_branch, "next_version", return_value=version),
            patch.object(publish_branch.urllib.request, "urlopen", return_value=io.StringIO(json.dumps(index))),
            patch.object(publish_marketplace, "publish") as plugin,
        ):
            with self.assertRaisesRegex(SystemExit, "index changed"):
                publish_branch.main()
        plugin.assert_not_called()

    def test_branch_index_retries_a_404_until_it_is_available(self):
        sha, version = "b" * 40, "0.2.0.dev20261127000000"
        index = {"commit": sha, "version": version}
        fetch = Mock(
            side_effect=[
                urllib.error.HTTPError("index", 404, "Not Found", None, None),
                io.StringIO(json.dumps(index)),
            ]
        )
        sleeps = []
        self.assertEqual(
            publish_branch.wait_for_index(
                "branch-foo", sha, version, fetch=fetch, sleep=sleeps.append, clock=lambda: 0
            ),
            index,
        )
        self.assertEqual(sleeps, [1])

    def test_branch_index_retries_a_stale_version_until_it_is_current(self):
        sha, version = "b" * 40, "0.2.0.dev20261127000000"
        index = {"commit": sha, "version": version}
        fetch = Mock(
            side_effect=[
                io.StringIO(json.dumps({"commit": "a" * 40, "version": "0.2.0.dev20261126000000"})),
                io.StringIO(json.dumps(index)),
            ]
        )
        sleeps = []
        self.assertEqual(
            publish_branch.wait_for_index(
                "branch-foo", sha, version, fetch=fetch, sleep=sleeps.append, clock=lambda: 0
            ),
            index,
        )
        self.assertEqual(sleeps, [1])

    def test_branch_index_deadline_leaves_the_plugin_unpublished(self):
        sha, version = "b" * 40, "0.2.0.dev20261127000000"
        fetch = Mock(side_effect=urllib.error.HTTPError("index", 404, "Not Found", None, None))
        now = [0]

        def sleep(seconds):
            now[0] += seconds

        with self.assertRaisesRegex(
            SystemExit, r"branch-foo release was uploaded but its index could not be read.*plugin was not published"
        ):
            publish_branch.wait_for_index(
                "branch-foo", sha, version, fetch=fetch, sleep=sleep, clock=lambda: now[0], wait_seconds=2
            )
        self.assertEqual(fetch.call_count, 3)

    def test_branch_index_does_not_retry_other_http_errors(self):
        error = urllib.error.HTTPError("index", 500, "Server Error", None, None)
        fetch = Mock(side_effect=error)
        sleeps = []
        with self.assertRaises(urllib.error.HTTPError):
            publish_branch.wait_for_index(
                "branch-foo", "b" * 40, "0.2.0.dev20261127000000", fetch=fetch, sleep=sleeps.append, clock=lambda: 0
            )
        fetch.assert_called_once()
        self.assertEqual(sleeps, [])

    def test_commit_time_from_jj(self):
        with (
            patch.object(Path, "exists", return_value=True),
            patch.object(publish_moving, "run", side_effect=["a" * 40, "2026-11-26 20:12:13.000 +11:00"]),
        ):
            sha, moment = publish_moving.commit_info()
        self.assertEqual(sha, "a" * 40)
        self.assertEqual(moment, datetime(2026, 11, 26, 9, 12, 13, tzinfo=timezone.utc))

    def test_absent_branch_release_and_tag_are_noop(self):
        with (
            patch.object(delete_branch_release, "identity", return_value=(None, None)),
            patch.object(delete_branch_release, "catalog_tags", return_value=set()),
            patch.object(delete_branch_release, "optional_api", return_value=None),
            patch.object(publish_marketplace, "update_branch_catalog") as catalog,
            patch.object(delete_branch_release, "catalog_still_absent"),
            patch.object(delete_branch_release, "update_pages", return_value=False) as pages,
        ):
            delete_branch_release.delete("topic/foo")
            delete_branch_release.delete("topic/foo")
        catalog.assert_called_with(publish_branch.tag_for("topic/foo"), remove=True)
        self.assertEqual(pages.call_count, 2)

    def test_cleanup_updates_pages_only_after_release_and_tag_deletion(self):
        order = []
        with (
            patch.object(delete_branch_release, "identity", return_value=(123, "a" * 40)),
            patch.object(delete_branch_release, "recorded_branch", return_value="foo"),
            patch.object(
                publish_marketplace, "update_branch_catalog", side_effect=lambda *a, **k: order.append("catalog")
            ),
            patch.object(delete_branch_release, "optional_api", return_value=None),
            patch.object(
                subprocess,
                "run",
                side_effect=lambda *a, **k: order.append(a[0]) or subprocess.CompletedProcess(a[0], 0),
            ),
            patch.object(delete_branch_release, "catalog_still_absent", side_effect=lambda *a: order.append("absent")),
            patch.object(delete_branch_release, "update_pages", side_effect=lambda *a: order.append("pages")),
        ):
            delete_branch_release.delete("foo")
        self.assertEqual(
            order,
            [
                "catalog",
                "absent",
                ["gh", "api", "-X", "DELETE", "repos/designonce/golf-live/git/refs/heads/plugin/branch-foo"],
                ["gh", "release", "delete", "branch-foo", "--repo", "designonce/golf-live", "--cleanup-tag", "--yes"],
                "pages",
            ],
        )

    def test_cleanup_completes_after_pages_failure_on_first_run(self):
        with (
            patch.object(
                delete_branch_release,
                "identity",
                side_effect=[
                    (123, "a" * 40),
                    (123, "a" * 40),
                    (None, None),
                    (None, None),
                ],
            ),
            patch.object(delete_branch_release, "recorded_branch", return_value="foo") as recorded,
            patch.object(delete_branch_release, "optional_api", return_value=None),
            patch.object(delete_branch_release, "catalog_tags", return_value=set()),
            patch.object(publish_marketplace, "update_branch_catalog") as catalog,
            patch.object(delete_branch_release, "catalog_still_absent"),
            patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0)) as gh,
            patch.object(
                delete_branch_release, "update_pages", side_effect=[RuntimeError("Pages failed"), False]
            ) as pages,
        ):
            with self.assertRaisesRegex(RuntimeError, "Pages failed"):
                delete_branch_release.delete("foo")
            delete_branch_release.delete("foo")
        self.assertEqual(catalog.call_count, 2)
        recorded.assert_called_once_with("branch-foo")
        self.assertEqual(gh.call_count, 2)
        self.assertEqual(pages.call_count, 2)

    def test_cleanup_refuses_moved_release_or_ref(self):
        for changed in ((124, "a" * 40), (123, "b" * 40)):
            with (
                self.subTest(changed=changed),
                patch.object(delete_branch_release, "identity", side_effect=[(123, "a" * 40), changed]),
                patch.object(delete_branch_release, "recorded_branch", return_value="foo"),
                patch.object(delete_branch_release, "optional_api", return_value=None),
                patch.object(publish_marketplace, "update_branch_catalog"),
                patch.object(subprocess, "run") as gh,
                patch.object(delete_branch_release, "update_pages") as pages,
                self.assertRaisesRegex(RuntimeError, "changed during cleanup"),
            ):
                delete_branch_release.delete("foo")
            gh.assert_not_called()
            pages.assert_not_called()

    def test_cleanup_api_errors_leave_pages_untouched(self):
        with (
            patch.object(delete_branch_release, "identity", return_value=(None, None)),
            patch.object(delete_branch_release, "catalog_tags", return_value=set()),
            patch.object(delete_branch_release, "optional_api", return_value=None),
            patch.object(publish_marketplace, "update_branch_catalog", side_effect=RuntimeError("403")),
            patch.object(delete_branch_release, "update_pages") as pages,
            self.assertRaisesRegex(RuntimeError, "403"),
        ):
            delete_branch_release.delete("foo")
        pages.assert_not_called()
        with (
            patch.object(delete_branch_release, "identity", return_value=(123, "a" * 40)),
            patch.object(delete_branch_release, "recorded_branch", return_value="other"),
            patch.object(delete_branch_release, "optional_api", return_value=None),
            patch.object(publish_marketplace, "update_branch_catalog") as catalog,
            self.assertRaisesRegex(RuntimeError, "not foo"),
        ):
            delete_branch_release.delete("foo")
        catalog.assert_not_called()

    def test_failed_pages_publish_blocks_branch_plugin(self):
        with (
            patch.object(sys, "argv", ["publish-branch", "--branch", "foo"]),
            patch.object(publish_moving, "to_repository_root"),
            patch.object(publish_moving, "commit_info", return_value=("a" * 40, None)),
            patch.object(publish_branch, "check_source_commit"),
            patch.object(publish_moving, "publish", side_effect=RuntimeError("Pages failed")),
            patch.object(publish_branch, "next_version", return_value="0.2.0.dev20261127000000"),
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
                [{"name": "design-once-feature-foo", "source": "./plugins/design-once", "description": description}],
            )
            self.assertEqual(
                [p["name"] for p in json.loads((clone / ".agents/plugins/marketplace.json").read_text())["plugins"]],
                ["design-once-feature-foo"],
            )
            for kind in (".claude-plugin", ".codex-plugin"):
                self.assertEqual(
                    json.loads((clone / "plugins/design-once" / kind / "plugin.json").read_text())["name"],
                    "design-once-feature-foo",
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
                        {"linux": "a" * 32, "windows": "b" * 32, "macos": "c" * 32},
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
                    {"linux": "a" * 64, "windows": "b" * 32, "macos": "c" * 32},
                    "a" * 40,
                    push=False,
                    npm_published=True,
                )

    def test_golf_live_catalog_updates_are_atomic_and_preserve_other_branches(self):
        sha = "a" * 40
        tree_sha = "b" * 40
        tags = set()
        calls = []
        conflict = [True]

        def api(repo, path, method="GET", data=None):
            self.assertEqual(repo, "designonce/golf-live")
            calls.append((path, method, data))
            if path.startswith("git/ref/heads/plugin/"):
                return {"object": {"sha": sha}}
            if path == "git/ref/heads/main":
                return {"object": {"sha": sha}}
            if path == f"git/commits/{sha}":
                return {"tree": {"sha": tree_sha}}
            if path.startswith("git/trees/") and method == "GET":
                return {
                    "truncated": False,
                    "tree": [
                        {"path": name, "mode": "100644", "type": "blob", "sha": str(i + 1) * 40}
                        for i, name in enumerate(publish_marketplace.MAIN_CATALOGS)
                    ]
                    + [{"path": "README.md", "mode": "100644", "type": "blob", "sha": "3" * 40}],
                }
            if path.startswith("git/blobs/"):
                idx = 0 if path.endswith("1" * 40) else 1
                catalog = publish_marketplace.branch_catalogs(sorted(tags))[publish_marketplace.MAIN_CATALOGS[idx]]
                encoded = base64.b64encode(json.dumps(catalog).encode()).decode()
                return {
                    "encoding": "base64",
                    "content": "\n".join(encoded[i : i + 60] for i in range(0, len(encoded), 60)),
                }
            if path == "git/trees":
                self.assertEqual(len([e for e in data["tree"] if e["path"] in publish_marketplace.MAIN_CATALOGS]), 2)
                self.assertIn("README.md", [e["path"] for e in data["tree"]])
                return {"sha": tree_sha}
            if path == "git/commits":
                self.assertEqual(data["parents"], [sha])
                return {"sha": sha}
            if path == "git/refs/heads/main":
                self.assertIs(data["force"], False)
                if conflict[0]:
                    conflict[0] = False
                    raise publish_marketplace._GitApiError(409, "Update is not a fast forward")
                return {"object": {"sha": sha}}
            raise AssertionError((path, method))

        # Record the desired catalog at tree creation; the fake advances its observed main head.
        def fake(repo, path, method="GET", data=None):
            if path == "git/trees" and method == "POST":
                fake.desired = json.loads(
                    next(e["content"] for e in data["tree"] if e["path"] == publish_marketplace.MAIN_CATALOGS[0])
                )
            if path == "git/refs/heads/main" and method == "PATCH" and not conflict[0]:
                tags.clear()
                tags.update(e["source"]["ref"].removeprefix("plugin/") for e in fake.desired["plugins"])
                return {"object": {"sha": sha}}
            return api(repo, path, method, data)

        with patch.object(publish_marketplace, "_git_api", side_effect=fake):
            self.assertTrue(publish_marketplace.update_branch_catalog("branch-a"))
            self.assertFalse(publish_marketplace.update_branch_catalog("branch-a"))
            self.assertTrue(publish_marketplace.update_branch_catalog("branch-b"))
            self.assertTrue(publish_marketplace.update_branch_catalog("branch-a", remove=True))
            self.assertEqual(tags, {"branch-b"})
        self.assertGreaterEqual(sum(path == "git/ref/heads/main" for path, _, _ in calls), 4)

    def test_golf_live_catalog_validation(self):
        catalogs = publish_marketplace.branch_catalogs(["branch-a", "branch-b"])
        self.assertEqual(publish_marketplace.validate_branch_catalogs(catalogs), {"branch-a", "branch-b"})
        catalogs[publish_marketplace.MAIN_CATALOGS[1]]["plugins"][0]["source"]["url"] = "other"
        with self.assertRaisesRegex(ValueError, "invalid golf-live entry"):
            publish_marketplace.validate_branch_catalogs(catalogs)
        self.assertEqual(
            publish_marketplace.branch_plugin_name(publish_branch.tag_for("feature/foo")),
            "design-once-feature-foo-" + publish_branch.tag_for("feature/foo").split("-")[-1],
        )

    def test_golf_live_refuses_uninitialized_or_truncated_main(self):
        def api(repo, path, method="GET", data=None):
            if path.startswith("git/ref/heads/plugin/"):
                return {"object": {"sha": "a" * 40}}
            if path == "git/ref/heads/main":
                return {"object": {"sha": "a" * 40}}
            if path.startswith("git/commits/"):
                return {"tree": {"sha": "b" * 40}}
            return {"truncated": True, "tree": []}

        with patch.object(publish_marketplace, "_git_api", side_effect=api):
            with self.assertRaisesRegex(ValueError, "truncated"):
                publish_marketplace.update_branch_catalog("branch-foo")
        with patch.object(
            publish_marketplace,
            "_git_api",
            side_effect=lambda r, p, *a: (
                {"truncated": False, "tree": []} if p.startswith("git/trees/") else api(r, p, *a)
            ),
        ):
            with self.assertRaisesRegex(ValueError, "initialized catalogs"):
                publish_marketplace.update_branch_catalog("branch-foo")

    def test_catalog_conflicts_are_bounded(self):
        sha = "a" * 40
        paths = publish_marketplace.MAIN_CATALOGS
        catalogs = publish_marketplace.branch_catalogs([])
        attempts = []

        def api(repo, path, method="GET", data=None):
            if path.startswith("git/ref/heads/"):
                return {"object": {"sha": sha}}
            if path.startswith("git/commits/"):
                return {"tree": {"sha": sha}}
            if path.startswith("git/trees/") and method == "GET":
                return {
                    "truncated": False,
                    "tree": [
                        {"path": name, "mode": "100644", "type": "blob", "sha": str(i + 1) * 40}
                        for i, name in enumerate(paths)
                    ]
                    + [{"path": "README.md", "mode": "100644", "type": "blob", "sha": "3" * 40}],
                }
            if path.startswith("git/blobs/"):
                idx = 0 if path.endswith("1" * 40) else 1
                return {
                    "encoding": "base64",
                    "content": base64.b64encode(json.dumps(catalogs[paths[idx]]).encode()).decode(),
                }
            if path in ("git/trees", "git/commits"):
                return {"sha": sha}
            if path == "git/refs/heads/main":
                attempts.append(data)
                raise publish_marketplace._GitApiError(422, "Update is not a fast forward")
            raise AssertionError(path)

        with patch.object(publish_marketplace, "_git_api", side_effect=api):
            with self.assertRaisesRegex(RuntimeError, "three catalog update attempts"):
                publish_marketplace.update_branch_catalog("branch-a")
        self.assertEqual(len(attempts), 3)

    def test_catalog_does_not_retry_other_422_errors(self):
        sha = "a" * 40
        paths = publish_marketplace.MAIN_CATALOGS
        catalogs = publish_marketplace.branch_catalogs([])
        attempts = []

        def api(repo, path, method="GET", data=None):
            if path.startswith("git/ref/heads/"):
                return {"object": {"sha": sha}}
            if path.startswith("git/commits/"):
                return {"tree": {"sha": sha}}
            if path.startswith("git/trees/") and method == "GET":
                return {
                    "truncated": False,
                    "tree": [
                        {"path": name, "mode": "100644", "type": "blob", "sha": str(i + 1) * 40}
                        for i, name in enumerate(paths)
                    ]
                    + [{"path": "README.md", "mode": "100644", "type": "blob", "sha": "3" * 40}],
                }
            if path.startswith("git/blobs/"):
                idx = 0 if path.endswith("1" * 40) else 1
                return {
                    "encoding": "base64",
                    "content": base64.b64encode(json.dumps(catalogs[paths[idx]]).encode()).decode(),
                }
            if path in ("git/trees", "git/commits"):
                return {"sha": sha}
            if path == "git/refs/heads/main":
                attempts.append(data)
                raise publish_marketplace._GitApiError(422, "Validation Failed")
            raise AssertionError(path)

        with patch.object(publish_marketplace, "_git_api", side_effect=api):
            with self.assertRaisesRegex(publish_marketplace._GitApiError, "Validation Failed"):
                publish_marketplace.update_branch_catalog("branch-a")
        self.assertEqual(len(attempts), 1)

    def test_catalog_retries_only_conflicting_main_updates(self):
        def fail(repo, path, method="GET", data=None):
            raise publish_marketplace._GitApiError(403, "permission denied")

        # The fake API in the atomic update test covers 409 and the fresh-head retry.
        # Authentication and other errors must not be mistaken for a conflict.
        with patch.object(publish_marketplace, "_git_api", side_effect=fail):
            with self.assertRaises(publish_marketplace._GitApiError):
                publish_marketplace.update_branch_catalog("branch-foo")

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
