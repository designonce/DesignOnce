# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
import csv
from email import policy
from email.parser import BytesParser
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import urllib.error
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

from python_wheel import wheel


def manifest(version="0.1.0rc9", tag="v0.1.0-rc.9"):
    base = f"https://github.com/example/golf/releases/download/{tag}/"
    names = [
        f"golf-{version}-py3-none-any.whl",
        f"golf_linux-{version}-py3-none-manylinux_2_39_x86_64.whl",
        f"golf_win-{version}-py3-none-win_amd64.whl",
    ]
    launcher = base + names[0]
    return {
        "version": version,
        "tag": tag,
        "launcher": launcher,
        "wheels": [base + n for n in names],
        "install": [f"uv tool install {launcher}", f"pip install {launcher}"],
    }


class PublishTest(unittest.TestCase):
    def publish(
        self,
        *,
        version_exists=False,
        force=False,
        changed=False,
        missing_asset=False,
        latest_exists=True,
        current=None,
        latest_tag="latest",
        failure=None,
        omit=None,
        version="0.1.0rc10",
        tag="v0.1.0-rc.10",
        text=None,
    ):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            intended = manifest(version, tag)
            names = [url.rsplit("/", 1)[1] for url in intended["wheels"]]
            for name in names:
                if name != omit:
                    (root / name).write_bytes(name.encode())
            args = SimpleNamespace(
                directory=str(root),
                repo="example/golf",
                tag=tag,
                title="Candidate",
                version=version,
                launcher=names[0],
                command="golf",
                force=force,
                note=[],
                latest_tag=latest_tag,
                expected_wheel=names,
            )
            calls, updates, requests, texts = [], [], [], []
            stored = manifest() if current is None else current
            stored_text = text

            def view(command, **kwargs):
                release = command[3]
                if failure == "view" and release == latest_tag:
                    return subprocess.CompletedProcess(command, 1, "", "network unavailable")
                exists = version_exists if release == tag else latest_exists
                assets = names[:-1] if missing_asset else names
                if release == latest_tag:
                    assets = [] if failure == "missing-index" else [wheel.LATEST_INDEX]
                    assets += [] if stored_text is None else [wheel.LATEST_TEXT]
                return subprocess.CompletedProcess(
                    command,
                    0 if exists else 1,
                    json.dumps({"assets": [{"name": n} for n in assets]}),
                    "" if exists else "release not found",
                )

            def gh(*command):
                nonlocal stored, stored_text
                calls.append(command)
                if failure == "index-upload" and command[:3] == ("release", "upload", latest_tag):
                    raise SystemExit("index upload failed")
                if failure == "upload" and command[:2] in [("release", "create"), ("release", "upload")]:
                    raise SystemExit("upload failed")
                if command[:2] == ("release", "download"):
                    name = command[command.index("--pattern") + 1]
                    target = Path(command[command.index("--dir") + 1]) / name
                    if name == wheel.LATEST_INDEX:
                        if failure == "download":
                            raise SystemExit("download failed")
                        target.write_text("broken json" if failure == "malformed" else json.dumps(stored))
                    elif name == wheel.LATEST_TEXT:
                        target.write_text(stored_text)
                    else:
                        target.write_bytes(b"changed" if changed else name.encode())
                if command[:2] in [("release", "upload"), ("release", "create")] and command[2] == latest_tag:
                    for path in (Path(arg) for arg in command[3:] if Path(arg).is_file()):
                        if path.name == wheel.LATEST_INDEX:
                            stored = json.loads(path.read_text())
                            updates.append(stored)
                        elif path.name == wheel.LATEST_TEXT:
                            stored_text = path.read_text()
                            texts.append(stored_text)

            def open_url(request):
                url = request if isinstance(request, str) else request.full_url
                requests.append(url)
                if failure == "head" and url.endswith(".whl"):
                    raise OSError("URL request failed")
                if url.endswith(wheel.LATEST_TEXT):
                    payload = (stored_text or "").encode()
                else:
                    payload = json.dumps({} if failure == "verify" else stored).encode()
                response = io.BytesIO(payload)
                response.status = 404 if failure == "missing-wheel" and url.endswith(names[-1]) else 200
                return response

            with (
                patch.object(wheel.subprocess, "run", side_effect=view),
                patch.object(wheel, "_gh", side_effect=gh),
                patch.object(wheel.urllib.request, "urlopen", side_effect=open_url),
            ):
                try:
                    wheel._publish(args)
                except (SystemExit, ValueError, OSError) as error:
                    self.texts = texts
                    return calls, updates, requests, str(error), intended
            self.texts = texts
            return calls, updates, requests, None, intended

    def test_complete_candidate_updates_latest_after_all_wheels_answer(self):
        calls, updates, requests, error, intended = self.publish()
        self.assertIsNone(error)
        self.assertEqual(updates, [intended])
        self.assertEqual(self.texts, [intended["launcher"] + "\n"])
        self.assertEqual(requests[:-2], intended["wheels"])
        self.assertTrue(requests[-1].endswith("/latest/latest.txt"))
        self.assertEqual(calls[-1][:3], ("release", "upload", "latest"))
        self.assertIn("--clobber", calls[-1])
        self.assertIn("--prerelease", calls[0])

    def test_first_index_is_a_prerelease(self):
        calls, updates, _, error, _ = self.publish(latest_exists=False)
        self.assertIsNone(error)
        self.assertEqual(len(updates), 1)
        self.assertEqual(calls[-1][:3], ("release", "create", "latest"))
        self.assertIn("--prerelease", calls[-1])

    def test_failed_publish_or_index_read_never_advances_latest(self):
        for failure in [
            "head",
            "missing-wheel",
            "upload",
            "index-upload",
            "view",
            "download",
            "malformed",
            "missing-index",
        ]:
            with self.subTest(failure=failure):
                _, updates, _, error, _ = self.publish(failure=failure)
                self.assertIsNotNone(error)
                self.assertEqual(updates, [])

    def test_partial_wheel_set_is_refused_before_remote_writes(self):
        for name in ["golf-0.1.0rc10-py3-none-any.whl", "golf_win-0.1.0rc10-py3-none-win_amd64.whl"]:
            with self.subTest(name=name):
                calls, updates, _, error, _ = self.publish(omit=name)
                self.assertIn("complete expected release", error)
                self.assertEqual((calls, updates), ([], []))

    def test_invalid_release_sets_fail_before_any_remote_operation(self):
        launcher = "golf-0.1.0rc10-py3-none-any.whl"
        platform = "golf_linux-0.1.0rc10-py3-none-manylinux_2_39_x86_64.whl"
        old = launcher.replace("rc10", "rc9")
        for names, expected, selected, message in [
            ([], [], launcher, "complete expected release"),
            ([launcher], [launcher, launcher], launcher, "complete expected release"),
            ([launcher, platform], [launcher], launcher, "complete expected release"),
            ([platform], [platform], launcher, "launcher wheel is missing"),
            ([platform], [platform], platform, "launcher wheel is missing"),
            ([old], [old], old, "filenames do not match"),
        ]:
            with self.subTest(names=names, expected=expected), tempfile.TemporaryDirectory() as temp:
                for name in names:
                    (Path(temp) / name).write_bytes(b"wheel")
                args = SimpleNamespace(directory=temp, expected_wheel=expected, launcher=selected, version="0.1.0rc10")
                with patch.object(wheel.subprocess, "run") as remote, self.assertRaisesRegex(SystemExit, message):
                    wheel._publish(args)
                remote.assert_not_called()

    def test_existing_release_requires_force(self):
        calls, updates, _, error, _ = self.publish(version_exists=True)
        self.assertIn("already exists", error)
        self.assertEqual((calls, updates), ([], []))

    def test_force_resume_accepts_identical_bytes_and_uploads_missing_assets(self):
        for missing in [False, True]:
            with self.subTest(missing=missing):
                calls, updates, _, error, _ = self.publish(version_exists=True, force=True, missing_asset=missing)
                self.assertIsNone(error)
                self.assertEqual(len(updates), 1)
                uploads = [c for c in calls if c[:3] == ("release", "upload", "v0.1.0-rc.10")]
                self.assertEqual(len(uploads), int(missing))
                self.assertTrue(all("--clobber" not in c for c in uploads))

    def test_changed_existing_wheel_cannot_be_overwritten(self):
        _, updates, _, error, _ = self.publish(version_exists=True, force=True, changed=True)
        self.assertIn("differs from this build", error)
        self.assertEqual(updates, [])

    def test_newer_or_inconsistent_equal_version_index_is_refused(self):
        for current in [
            manifest("0.1.0rc11", "v0.1.0-rc.11"),
            manifest("0.1.0", "v0.1.0"),
            manifest("0.1.0rc10", "different-tag"),
        ]:
            with self.subTest(current=current):
                _, updates, _, error, _ = self.publish(current=current)
                self.assertIsNotNone(error)
                self.assertEqual(updates, [])

    def test_identical_index_is_idempotent(self):
        current = manifest("0.1.0rc10", "v0.1.0-rc.10")
        calls, updates, _, error, _ = self.publish(current=current, text=current["launcher"] + "\n")
        self.assertIsNone(error)
        self.assertEqual((updates, self.texts), ([], []))
        self.assertFalse([c for c in calls if c[:2] == ("release", "upload")])

    def test_an_index_without_its_text_gets_the_text_alone(self):
        for text in [None, "https://github.com/example/golf/releases/download/v0.1.0-rc.9/old.whl\n"]:
            with self.subTest(text=text):
                current = manifest("0.1.0rc10", "v0.1.0-rc.10")
                _, updates, _, error, _ = self.publish(current=current, text=text)
                self.assertIsNone(error)
                self.assertEqual((updates, self.texts), ([], [current["launcher"] + "\n"]))

    def test_an_older_release_never_moves_either_pointer(self):
        newer = manifest("0.1.0rc11", "v0.1.0-rc.11")
        _, updates, _, error, _ = self.publish(current=newer, text=newer["launcher"] + "\n")
        self.assertIn("newer version", error)
        self.assertEqual((updates, self.texts), ([], []))

    def test_unknown_or_invalid_index_fails_closed(self):
        for current in [{}, {"version": "banana"}, {**manifest(), "launcher": "https://elsewhere/wheel.whl"}]:
            with self.subTest(current=current):
                _, updates, _, error, _ = self.publish(current=current)
                self.assertIsNotNone(error)
                self.assertEqual(updates, [])

    def test_promotion_verifies_the_actual_index_content(self):
        _, updates, _, error, _ = self.publish(failure="verify")
        self.assertEqual(len(updates), 1)
        self.assertIn("intended release index", error)

    def test_generic_publisher_can_leave_index_disabled(self):
        _, updates, requests, error, intended = self.publish(latest_tag=None)
        self.assertIsNone(error)
        self.assertEqual(updates, [])
        self.assertEqual(requests, intended["wheels"])

    def test_version_order_compares_numeric_candidates_and_prerelease_phases(self):
        versions = ["0.1.0a2", "0.1.0a10", "0.1.0b1", "0.1.0rc9", "0.1.0rc10", "0.1.0", "0.1.1a1", "1.0.0"]
        self.assertEqual(sorted(reversed(versions), key=wheel._version_key), versions)
        for version in ["v0.1.0", "0.1.0-rc.10", "0.1.0rc", "0.1", "0.1.0post1"]:
            with self.subTest(version=version), self.assertRaises(SystemExit):
                wheel._version_key(version)


class MovingPublishTest(unittest.TestCase):
    """A moving release with a fake `gh`: `assets` holds the release's files by name."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.assets = {}
        self.calls = []
        self.exists = False

    def tearDown(self):
        self.temp.cleanup()

    def publish(self, version, fail=False, fail_check=None, fail_pages=False, fail_serve=False, nightly=False):
        tag = "branch-topic"
        names = [
            f"design_once-{version}-py3-none-any.whl",
            f"design_once_linux-{version}-py3-none-linux.whl",
            f"design_once_win-{version}-py3-none-win.whl",
            f"design_once-{version}-cp311-abi3-manylinux_2_34_x86_64.whl",
            f"design_once-{version}-cp311-abi3-win_amd64.whl",
        ]
        build = self.root / version
        build.mkdir(exist_ok=True)
        (build / names[0]).write_bytes(b"launcher")
        for name, ident in [
            (names[1], "build-" + version),
            (names[2], "windows-" + version),
            (names[3], "build-" + version),
            (names[4], "windows-" + version),
        ]:
            with zipfile.ZipFile(build / name, "w") as archive:
                folder = "design_once" if name.startswith("design_once-") else "platform"
                archive.writestr(folder + "/build-id", ident + "\n")
        args = SimpleNamespace(
            directory=str(build),
            repo="example/golf",
            tag=f"v{version}" if nightly else tag,
            title="test release",
            moving_tag=None if nightly else tag,
            pointer_tag="nightly" if nightly else None,
            pages_branch="gh-pages",
            index_base_url="https://designonce.github.io/golf-live",
            index_channel="nightly" if nightly else tag,
            commit="a" * 40,
            branch=None,
            latest_tag=None,
            version=version,
            launcher=names[0],
            expected_wheel=names,
            note=[],
            force=False,
        )

        def view(command, **_):
            if not self.exists:
                return subprocess.CompletedProcess(command, 1, "", "release not found")
            return subprocess.CompletedProcess(
                command, 0, json.dumps({"assets": [{"name": n} for n in self.assets]}), ""
            )

        def gh(*command):
            self.calls.append(command)
            if command[:2] == ("release", "upload"):
                name = Path(command[3]).name
                if name.endswith(".whl"):
                    if fail:
                        raise SystemExit("wheel upload failed")
                    if name in self.assets and "--clobber" not in command:
                        raise SystemExit(f"{name} exists")
                self.assets[name] = Path(command[3]).read_bytes()
            elif command[:2] == ("release", "create"):
                self.exists = True
            elif command[:2] == ("release", "download"):
                name = command[command.index("--pattern") + 1]
                Path(command[command.index("--dir") + 1], name).write_bytes(self.assets[name])
            elif command[:2] == ("api", f"repos/example/golf/releases/tags/{tag}"):
                return json.dumps({"assets": [{"name": n, "id": n} for n in self.assets]})
            elif command[:3] == ("api", "-X", "DELETE"):
                self.assets.pop(command[3].split("/")[-1])
            return ""

        def answers(url):
            name = url.rsplit("/", 1)[1]
            self.calls.append(("check", name))
            if name == fail_check or (fail_check == "wheel" and name.endswith(".whl")):
                raise SystemExit("asset check failed")

        def pages(repo, branch, channel):
            self.calls.append(("pages", repo, branch, channel))
            if fail_pages:
                raise RuntimeError("Pages failed")

        def pointer(args, index):
            self.calls.append(("pointer",))
            self.assertEqual(
                index["install"],
                f"uv tool install --force --index-url https://designonce.github.io/golf-live/nightly/simple/ 'design-once=={version}'",
            )
            self.assertEqual(index["install_fallback"], f"uv tool install --force '{index['launcher']}'")

        def served(index_base, channel, links):
            self.assertEqual(index_base, args.index_base_url)
            self.assertEqual(channel, args.index_channel)
            self.assertEqual({link.filename for link in links}, set(names[-2:]))
            for link in links:
                self.assertEqual(
                    link.url, f"https://github.com/example/golf/releases/download/{args.tag}/{link.filename}"
                )
                self.assertEqual(link.sha256, hashlib.sha256((build / link.filename).read_bytes()).hexdigest())
            self.calls.append(("served",))
            if fail_serve:
                raise RuntimeError("Pages index did not serve the new wheels")

        with (
            patch.object(wheel.subprocess, "run", side_effect=view),
            patch.object(wheel, "_gh", side_effect=gh),
            patch.object(wheel, "_answers", side_effect=answers),
            patch.object(wheel, "update_pages", side_effect=pages),
            patch.object(wheel, "wait_for_pages", side_effect=served),
            patch.object(wheel, "_update_pointer", side_effect=pointer),
        ):
            wheel._publish(args)
        return sorted(names)

    def test_unserved_index_prevents_pointer_and_plugin_files(self):
        with self.assertRaisesRegex(RuntimeError, "did not serve"):
            self.publish("0.1.0.dev1", fail_serve=True, nightly=True)
        self.assertNotIn(("pointer",), self.calls)
        self.assertFalse(any("nightly.txt" in str(call) or "nightly.json" in str(call) for call in self.calls))
        self.calls.clear()
        with self.assertRaisesRegex(RuntimeError, "did not serve"):
            self.publish("0.1.0.dev2", fail_serve=True)
        self.assertFalse(
            any("branch-topic.txt" in str(call) or "branch-topic.json" in str(call) for call in self.calls)
        )

    def index(self):
        return json.loads(self.assets["branch-topic.json"])

    def test_wheels_go_first_and_the_previous_build_is_kept_for_one_publish(self):
        first = self.publish("0.1.0.dev1")
        self.assertIn("--prerelease", self.calls[0])
        self.assertNotIn("--target", self.calls[0])
        self.assertEqual(self.index()["builds"], {"linux": "build-0.1.0.dev1", "windows": "windows-0.1.0.dev1"})
        self.assertEqual(self.index()["wheels"], first)

        self.calls.clear()
        second = self.publish("0.1.0.dev2")
        uploads = [Path(c[3]).name for c in self.calls if c[:2] == ("release", "upload")]
        launcher = next(name for name in second if name.endswith("-py3-none-any.whl"))
        self.assertEqual(
            uploads,
            sorted(second, key=lambda name: name == launcher)
            + ["release.json", "branch-topic.txt", "branch-topic.json"],
        )
        self.assertTrue(
            all("--clobber" not in c for c in self.calls if c[:2] == ("release", "upload") and c[3].endswith(".whl"))
        )
        self.assertEqual(self.calls[-1][:3], ("release", "edit", "branch-topic"))
        # An install that read the first index a moment ago still finds its wheels.
        self.assertTrue(all(name in self.assets for name in first + second))

        third = self.publish("0.1.0.dev3")
        self.assertEqual({name for name in self.assets if name.endswith(".whl")}, set(second + third))
        pages_at = max(i for i, call in enumerate(self.calls) if call[0] == "pages")
        deletions = [i for i, call in enumerate(self.calls) if call[:3] == ("api", "-X", "DELETE")]
        self.assertTrue(all(i < pages_at for i in deletions))
        index = self.index()
        self.assertEqual(
            index["install"],
            "uv tool install --force --index-url https://designonce.github.io/golf-live/branch-topic/simple/ 'design-once==0.1.0.dev3'",
        )
        self.assertEqual(index["install_fallback"], f"uv tool install --force '{index['launcher']}'")
        self.assertEqual(self.assets["branch-topic.txt"].decode(), index["install"] + "\n")

    def test_pages_and_pointers_wait_for_all_asset_checks(self):
        for nightly in (False, True):
            with self.subTest(nightly=nightly):
                self.assets, self.calls, self.exists = {}, [], False
                names = self.publish("0.1.0.dev10", nightly=nightly)
                pages_at = next(i for i, call in enumerate(self.calls) if call[0] == "pages")
                checks = [(i, call[1]) for i, call in enumerate(self.calls) if call[0] == "check"]
                self.assertEqual({name for _, name in checks}, set(names) | {"release.json"})
                self.assertTrue(all(i < pages_at for i, _ in checks))
                pointers = [
                    i
                    for i, call in enumerate(self.calls)
                    if call[0] == "pointer"
                    or (
                        call[:2] == ("release", "upload")
                        and Path(call[3]).name in ("branch-topic.txt", "branch-topic.json")
                    )
                ]
                self.assertTrue(pointers)
                self.assertTrue(all(i > pages_at for i in pointers))
                for failure in ("wheel", "release.json"):
                    self.assets, self.calls, self.exists = {}, [], False
                    with self.assertRaisesRegex(SystemExit, "asset check failed"):
                        self.publish("0.1.0.dev11", nightly=nightly, fail_check=failure)
                    self.assertFalse(any(call[0] in ("pages", "pointer") for call in self.calls))
                    self.assertNotIn("branch-topic.json", self.assets)

    def test_failed_pages_update_does_not_advertise_install(self):
        self.publish("0.1.0.dev1")
        before = {name: self.assets[name] for name in ("branch-topic.txt", "branch-topic.json")}
        with self.assertRaisesRegex(RuntimeError, "Pages failed"):
            self.publish("0.1.0.dev2", fail_pages=True)
        self.assertEqual({name: self.assets[name] for name in before}, before)
        self.assertNotIn("install", json.loads(self.assets["release.json"]))
        self.assets, self.calls, self.exists = {}, [], False
        with self.assertRaisesRegex(RuntimeError, "Pages failed"):
            self.publish("0.1.0.dev3", fail_pages=True, nightly=True)
        self.assertNotIn(("pointer",), self.calls)
        self.assertNotIn("install", json.loads(self.assets["release.json"]))

    def test_a_failed_wheel_upload_leaves_the_index(self):
        self.publish("0.1.0.dev1")
        before = self.assets["branch-topic.json"]
        with self.assertRaisesRegex(SystemExit, "wheel upload failed"):
            self.publish("0.1.0.dev2", fail=True)
        self.assertEqual(self.assets["branch-topic.json"], before)

    def test_another_publish_meanwhile_stops_this_one(self):
        self.publish("0.1.0.dev1")
        original = wheel._moving_state
        seen = []

        def state(repo, tag):
            # The second look, just before the index is written, follows another publish.
            seen.append(tag)
            if len(seen) == 2:
                with patch.object(wheel, "_moving_state", original):
                    self.publish("0.1.0.dev3")
            return original(repo, tag)

        with patch.object(wheel, "_moving_state", side_effect=state):
            with self.assertRaisesRegex(SystemExit, "another publish"):
                self.publish("0.1.0.dev2")
        self.assertEqual(self.index()["version"], "0.1.0.dev3")

    def test_the_same_version_twice_is_refused(self):
        self.publish("0.1.0.dev1")
        with self.assertRaisesRegex(SystemExit, "already has a wheel"):
            self.publish("0.1.0.dev1")


class PointerTest(unittest.TestCase):
    """nightly names an immutable release; wheels it once held itself go once no index names them."""

    def test_the_pointer_names_the_release_and_drops_its_own_old_wheels(self):
        assets = {
            "golf-0.1.0.dev1-py3-none-any.whl": b"w",
            "nightly.json": json.dumps({"tag": "nightly", "wheels": ["golf-0.1.0.dev1-py3-none-any.whl"]}).encode(),
        }
        calls = []

        def state(repo, tag):
            index = json.loads(assets["nightly.json"]) if "nightly.json" in assets else None
            return set(assets), index

        def gh(*command):
            calls.append(command)
            if command[:2] == ("release", "upload"):
                assets[Path(command[3]).name] = Path(command[3]).read_bytes()
            elif command[:2] == ("api", "repos/example/golf/releases/tags/nightly"):
                return json.dumps({"assets": [{"name": n, "id": n} for n in assets]})
            elif command[:3] == ("api", "-X", "DELETE"):
                assets.pop(command[3].split("/")[-1])
            return ""

        def point(release):
            index = {
                "tag": release,
                "commit": "a" * 40,
                "launcher": f"https://x/{release}/golf.whl",
                "install": f"uv tool install --force --index-url https://designonce.github.io/golf-live/nightly/simple/ 'design-once=={release[1:]}'",
                "install_fallback": f"uv tool install --force 'https://x/{release}/golf.whl'",
                "builds": {"linux": "l"},
                "wheels": ["golf.whl"],
            }
            args = SimpleNamespace(repo="example/golf", pointer_tag="nightly")
            with patch.object(wheel, "_moving_state", side_effect=state), patch.object(wheel, "_gh", side_effect=gh):
                wheel._update_pointer(args, index)

        point("v0.1.0.dev2")
        pointer = json.loads(assets["nightly.json"])
        self.assertEqual(pointer["release"], "v0.1.0.dev2")
        self.assertEqual(pointer["tag"], "nightly")
        self.assertEqual(assets["nightly.txt"].decode(), pointer["install"] + "\n")
        self.assertEqual(pointer["install_fallback"], "uv tool install --force 'https://x/v0.1.0.dev2/golf.whl'")
        uploads = [Path(c[3]).name for c in calls if c[:2] == ("release", "upload")]
        self.assertEqual(uploads, ["nightly.txt", "nightly.json"])
        # The old index named a wheel nightly held, so it stays for one more publish.
        self.assertIn("golf-0.1.0.dev1-py3-none-any.whl", assets)
        point("v0.1.0.dev3")
        self.assertNotIn("golf-0.1.0.dev1-py3-none-any.whl", assets)
        self.assertEqual(set(assets), {"nightly.txt", "nightly.json"})
        self.assertEqual(json.loads(assets["nightly.json"])["release"], "v0.1.0.dev3")

    def test_same_commit_cannot_replace_a_later_publication(self):
        committed = "2026-11-26T09:12:13Z"
        args = SimpleNamespace(repo="example/golf", pointer_tag="nightly")

        def build(version):
            return {
                "tag": f"v{version}",
                "version": version,
                "committed": committed,
                "launcher": f"https://x/{version}/golf.whl",
                "commit": "a" * 40,
            }

        newer = build("0.1.0.dev20261127000000")
        current = {**newer, "tag": "nightly", "release": newer["tag"]}
        writes = []
        with (
            patch.object(wheel, "_moving_state", return_value=({"nightly.txt", "nightly.json"}, current)),
            patch.object(wheel, "_upload_text", side_effect=lambda *args: writes.append(args)),
        ):
            wheel._update_pointer(args, build("0.1.0.dev20261126000000"))
        self.assertEqual(writes, [])

        older = build("0.1.0.dev20261125000000")
        current = {**older, "tag": "nightly", "release": older["tag"]}
        with (
            patch.object(wheel, "_moving_state", return_value=({"nightly.txt", "nightly.json"}, current)),
            patch.object(wheel, "_upload_text", side_effect=lambda *args: writes.append(args)),
            patch.object(wheel, "_gh"),
        ):
            wheel._update_pointer(args, newer)
        self.assertEqual([list(files) for _, _, files in writes], [["nightly.txt"], ["nightly.json"]])

    def test_concurrent_pointer_change_after_text_upload_stops_json_upload(self):
        args = SimpleNamespace(repo="example/golf", pointer_tag="nightly")
        before = {"version": "0.1.0.dev1", "committed": "2026-11-25T00:00:00Z"}
        changed = {"version": "0.1.0.dev3", "committed": "2026-11-27T00:00:00Z"}
        index = {
            "tag": "v0.1.0.dev2",
            "version": "0.1.0.dev2",
            "committed": "2026-11-26T00:00:00Z",
            "launcher": "https://x/golf.whl",
        }
        writes = []
        with (
            patch.object(wheel, "_moving_state", side_effect=[(set(), before), (set(), before), (set(), changed)]),
            patch.object(wheel, "_upload_text", side_effect=lambda *args: writes.append(args)),
            self.assertRaisesRegex(SystemExit, "another publish"),
        ):
            wheel._update_pointer(args, index)
        self.assertEqual([list(files) for _, _, files in writes], [["nightly.txt"]])


class SingleWheelTest(unittest.TestCase):
    def test_single_wheels_have_abi3_tags_and_no_dependencies(self):
        with tempfile.TemporaryDirectory() as temp:
            scratch = Path(temp)
            root = scratch / "wheels"
            root.mkdir()
            binary = scratch / "golf executable"
            binary.write_bytes(b"tiny executable")
            source = scratch / "launcher.py"
            source.write_text("def main():\n    pass\n")
            data = scratch / "data"
            (data / "python/golf_live_worker").mkdir(parents=True)
            (data / "python/golf_live_worker/__main__.py").write_bytes(b"worker\n")
            (data / "live").mkdir()
            (data / "live/cinema.js").write_bytes(b"runtime\n")
            (data / "build-id").write_bytes(b"build-id\n")
            (data / "channel").write_bytes(b"nightly\n")
            tags = ["cp311-abi3-manylinux_2_34_x86_64", "cp311-abi3-win_amd64"]
            expected_names = {f"design_once-1.0.0-{tag}.whl" for tag in tags}
            for tag in tags:
                extension = data / "python" / ("golf_py.pyd" if "win" in tag else "golf_py.so")
                extension.write_bytes(b"extension")
                filename = "golf.exe" if "win" in tag else "golf"
                out = root / f"design_once-1.0.0-{tag}.whl"
                # Exercise the CLI as well as the archive writer.
                with patch.object(
                    wheel.sys,
                    "argv",
                    [
                        "wheel",
                        "single",
                        "--name",
                        "design-once",
                        "--version",
                        "1.0.0",
                        "--module",
                        "design_once",
                        "--dist-info",
                        "design_once-1.0.0.dist-info",
                        "--out",
                        str(out),
                        "--requires-python",
                        ">=3.11",
                        "--tag",
                        tag,
                        "--binary",
                        str(binary),
                        "--filename",
                        filename,
                        "--data",
                        str(data),
                        "--command",
                        "golf",
                        "--src",
                        f"__init__.py={source}",
                    ],
                ):
                    wheel.main()
                with zipfile.ZipFile(out) as archive:
                    info = "design_once-1.0.0.dist-info/"
                    names = set(archive.namelist())
                    expected_data = {
                        "design_once/" + path.relative_to(data).as_posix() for path in data.rglob("*") if path.is_file()
                    }
                    self.assertEqual(
                        names,
                        expected_data
                        | {
                            f"design_once/bin/{filename}",
                            "design_once/__init__.py",
                            "design_once/__main__.py",
                            *(info + name for name in ("METADATA", "WHEEL", "RECORD", "entry_points.txt")),
                        },
                    )
                    metadata = BytesParser(policy=policy.default).parsebytes(archive.read(info + "METADATA"))
                    self.assertEqual(metadata["Name"], "design-once")
                    self.assertEqual(metadata["Requires-Python"], ">=3.11")
                    self.assertEqual(metadata.get_all("Requires-Dist", []), [])
                    headers = BytesParser(policy=policy.default).parsebytes(archive.read(info + "WHEEL"))
                    self.assertEqual(headers.get_all("Tag"), [tag])
                    self.assertEqual(headers["Root-Is-Purelib"], "false")
                    self.assertEqual(
                        archive.read(info + "entry_points.txt"), b"[console_scripts]\ngolf = design_once:main\n"
                    )
                    self.assertEqual(archive.read("design_once/__init__.py"), source.read_bytes())
                    self.assertEqual(archive.read("design_once/__main__.py"), b"from . import main\n\nmain()\n")
                    self.assertEqual(archive.read(f"design_once/bin/{filename}"), binary.read_bytes())
                    self.assertEqual(archive.getinfo(f"design_once/bin/{filename}").external_attr >> 16, 0o100755)
                    for path in data.rglob("*"):
                        if path.is_file():
                            self.assertEqual(
                                archive.read("design_once/" + path.relative_to(data).as_posix()), path.read_bytes()
                            )
                    records = list(csv.reader(io.StringIO(archive.read(info + "RECORD").decode())))
                    self.assertEqual({row[0] for row in records}, names)
                    for name, digest, size in records:
                        if name == info + "RECORD":
                            self.assertEqual((digest, size), ("", ""))
                        else:
                            payload = archive.read(name)
                            expected = base64.urlsafe_b64encode(hashlib.sha256(payload).digest()).rstrip(b"=").decode()
                            self.assertEqual((digest, size), ("sha256=" + expected, str(len(payload))))
                extension.unlink()
            self.assertEqual({p.name for p in root.iterdir()}, expected_names)

    def test_parallel_layouts_have_matching_build_ids(self):
        with tempfile.TemporaryDirectory() as directory:
            split = [
                "design_once_linux_x86_64_gnu-1.0.0-py3-none-manylinux_2_34_x86_64.whl",
                "design_once_win32_x64_msvc-1.0.0-py3-none-win_amd64.whl",
            ]
            single = [
                "design_once-1.0.0-cp311-abi3-manylinux_2_34_x86_64.whl",
                "design_once-1.0.0-cp311-abi3-win_amd64.whl",
            ]
            names = ["design_once-1.0.0-py3-none-any.whl", *split, *single]
            for name, build in zip(split + single, ["linux-id", "windows-id"] * 2):
                with zipfile.ZipFile(Path(directory) / name, "w") as archive:
                    archive.writestr(name.split("-")[0] + "/build-id", build + "\n")
            expected = {"linux": "linux-id", "windows": "windows-id"}
            self.assertEqual(wheel._wheel_builds(directory, names), expected)
            self.assertEqual(wheel._wheel_builds(directory, single), expected)
            self.assertEqual(wheel._wheel_builds(directory, split), expected)
            for incomplete in [names[:-1], [single[0]], [*single, split[0]]]:
                with self.subTest(incomplete=incomplete), self.assertRaisesRegex(SystemExit, "complete pair"):
                    wheel._wheel_builds(directory, incomplete)
            with zipfile.ZipFile(Path(directory) / single[0], "w") as archive:
                archive.writestr("design_once/build-id", "different-id\n")
            with self.assertRaisesRegex(SystemExit, "conflicting build id"):
                wheel._wheel_builds(directory, names)
            with self.assertRaises(SystemExit):
                wheel._wheel_builds(directory, split + split)


class LauncherTest(unittest.TestCase):
    def test_platform_wheels_are_required_by_url_or_by_name_and_exact_version(self):
        marker = "sys_platform == 'linux' and platform_machine == 'x86_64'"
        dep = {"name": "golf-linux", "marker": marker, "module": "golf_linux", "filename": "golf"}
        self.assertEqual(
            wheel._requirement({**dep, "url": "https://example.com/golf_linux.whl"}, "1.0.0"),
            f"Requires-Dist: golf-linux @ https://example.com/golf_linux.whl ; {marker}",
        )
        self.assertEqual(
            wheel._requirement({**dep, "url": None}, "1.0.0rc2"),
            f"Requires-Dist: golf-linux==1.0.0rc2 ; {marker}",
        )


PYPI = [
    "design_once-1.0.0-cp311-abi3-manylinux_2_34_x86_64.whl",
    "design_once-1.0.0-cp311-abi3-win_amd64.whl",
]


class PublishPypiTest(unittest.TestCase):
    def test_build_ids_come_from_the_single_project_pair(self):
        with tempfile.TemporaryDirectory() as directory:
            for name, build in zip(PYPI, ("linux-id", "windows-id")):
                with zipfile.ZipFile(Path(directory) / name, "w") as archive:
                    archive.writestr("design_once/build-id", build + "\n")
            self.assertEqual(
                wheel.wheel_build_ids(Path(directory), "1.0.0"), {"linux": "linux-id", "windows": "windows-id"}
            )
            with zipfile.ZipFile(Path(directory) / "unexpected.whl", "w"):
                pass
            with self.assertRaisesRegex(SystemExit, "exactly"):
                wheel.wheel_build_ids(Path(directory), "1.0.0")
            (Path(directory) / "unexpected.whl").unlink()
            (Path(directory) / PYPI[1]).unlink()
            with self.assertRaisesRegex(SystemExit, "exactly"):
                wheel.wheel_build_ids(Path(directory), "1.0.0")
            duplicate = "design_once-1.0.0-cp311-abi3-win32.whl"
            (Path(directory) / duplicate).write_bytes(b"wheel")
            with self.assertRaisesRegex(SystemExit, "exactly"):
                wheel.wheel_build_ids(Path(directory), "1.0.0")
            (Path(directory) / duplicate).unlink()
            with zipfile.ZipFile(Path(directory) / PYPI[1], "w") as archive:
                archive.writestr("design_once/build-id", "\n")
            with self.assertRaisesRegex(SystemExit, "build id"):
                wheel.wheel_build_ids(Path(directory), "1.0.0")
            with zipfile.ZipFile(Path(directory) / PYPI[1], "w") as archive:
                archive.writestr("other/build-id", "windows-id\n")
            with self.assertRaisesRegex(SystemExit, "design_once/build-id"):
                wheel.wheel_build_ids(Path(directory), "1.0.0")

    def upload(self, version, names, expected, fail=False, remote=None, project="design-once", extra=()):
        with tempfile.TemporaryDirectory() as temp:
            for name in names:
                (Path(temp) / name).write_bytes(b"wheel")
            args = SimpleNamespace(directory=temp, version=version, expected_wheel=expected, project=project)

            def call(command):
                return int(fail)

            def fetch(url, timeout):
                self.assertEqual((url, timeout), (f"https://pypi.org/pypi/{project}/{version}/json", 10))
                if remote is None:
                    raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
                if isinstance(remote, Exception):
                    raise remote
                return io.BytesIO(json.dumps({"urls": [{"filename": name} for name in remote]}).encode())

            with (
                patch.object(wheel.subprocess, "call", side_effect=call) as calls,
                patch.object(wheel.urllib.request, "urlopen", side_effect=fetch),
            ):
                with self.assertRaises(SystemExit) as stopped:
                    wheel._publish_pypi(args, extra)
            commands = [c.args[0] for c in calls.call_args_list]
            return calls, commands, stopped.exception.code

    def test_existing_version_refuses_named_complete_and_partial_wheel_sets(self):
        for remote, existing, missing in (
            (PYPI, PYPI, []),
            ([PYPI[0]], [PYPI[0]], [PYPI[1]]),
            ([PYPI[1]], [PYPI[1]], [PYPI[0]]),
        ):
            with self.subTest(remote=remote):
                calls, _, code = self.upload("1.0.0", PYPI, PYPI, remote=remote)
                self.assertIn("existing: " + (", ".join(existing) or "none"), code)
                self.assertIn("missing: " + (", ".join(missing) or "none"), code)
                self.assertIn("higher --version", code)
                calls.assert_not_called()

    def test_pypi_errors_refuse_before_upload(self):
        for remote, message in (
            (urllib.error.HTTPError("url", 503, "Unavailable", None, None), "HTTP 503"),
            (OSError("offline"), "offline"),
        ):
            with self.subTest(remote=remote):
                calls, _, code = self.upload("1.0.0", PYPI, PYPI, remote=remote)
                self.assertIn(message, code)
                calls.assert_not_called()

    def test_other_distribution_uploads_its_declared_wheels(self):
        names = [name.replace("design_once", "other_project") for name in PYPI]
        calls, commands, code = self.upload("1.0.0", names, names, project="other-project")
        self.assertEqual(code, 0)
        self.assertEqual(calls.call_count, 1)
        self.assertEqual([Path(path).name for path in commands[0][6:]], names)

    def test_both_wheels_upload_in_one_call(self):
        calls, commands, code = self.upload("1.0.0", PYPI, PYPI)
        self.assertEqual(code, 0)
        self.assertEqual(calls.call_count, 1)
        self.assertEqual(commands[0][:6], ["env", "-u", "PYTHONPATH", "uvx", "twine", "upload"])
        self.assertEqual([Path(path).name for path in commands[0][6:]], PYPI)

    def test_other_repositories_are_refused_before_upload(self):
        for extra in (
            ("--repository", "testpypi"),
            ("--repository=testpypi",),
            ("--repository-url", "https://test.pypi.org/legacy/"),
            ("--repository-url=https://test.pypi.org/legacy/",),
            ("-r", "testpypi"),
            ("-rtestpypi",),
        ):
            with self.subTest(extra=extra):
                calls, _, code = self.upload("1.0.0", PYPI, PYPI, extra=extra)
                self.assertIn("only production PyPI, which this command checks", code)
                calls.assert_not_called()

    def test_skip_existing_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            args = SimpleNamespace(directory=directory, version="1.0.0", expected_wheel=PYPI, project="design-once")
            for name in PYPI:
                (Path(directory) / name).write_bytes(b"wheel")
            with patch.object(wheel.subprocess, "call") as call, self.assertRaisesRegex(SystemExit, "higher --version"):
                wheel._publish_pypi(args, ["--skip-existing"])
            call.assert_not_called()

    def test_failed_upload_requires_a_higher_version(self):
        _, commands, code = self.upload("1.0.0", PYPI, PYPI, fail=True)
        self.assertEqual(len(commands), 1)
        self.assertIn("higher --version", code)
        self.assertNotIn("--skip-existing", code)

    def test_candidates_and_partial_sets_are_refused(self):
        names = ["a-1.0.0rc1-py3-none-any.whl"]
        call, _, code = self.upload("1.0.0rc1", names, names)
        self.assertIn("candidate", code)
        call.assert_not_called()
        call, _, code = self.upload("1.0.0", names, [*names, "b.whl"])
        self.assertIn("complete expected release", code)
        call.assert_not_called()

    def test_non_single_project_wheel_set_is_refused(self):
        names = ["design_once-1.0.0-py3-none-any.whl", *PYPI]
        calls, _, code = self.upload("1.0.0", names, names)
        self.assertIn("self-contained", code)
        calls.assert_not_called()
