# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The full release's checks of its version and the helper's choice of commit."""

import io
import json
import subprocess
import unittest
import urllib.error
from unittest.mock import patch

import final_release as f
import publish_pypi as p

PUBLIC = "a" * 40
HOTEL = "b" * 40
HEAD = (PUBLIC, f"Newest\n\nGitOrigin-RevId: {HOTEL}\n")
LINUX = "design_once-0.3.3-cp311-abi3-manylinux_2_34_x86_64.whl"
WINDOWS = "design_once-0.3.3-cp311-abi3-win_amd64.whl"
MACOS = "design_once-0.3.3-cp311-abi3-macosx_11_0_arm64.whl"


class FinalReleaseTest(unittest.TestCase):
    def test_final_version_is_above_every_final(self):
        releases = {"0.3.1": [], "0.3.2.dev20261208000000": [], "0.1.0": []}
        self.assertEqual(f.final_version("0.3.2", releases), "0.3.2")
        with self.assertRaisesRegex(ValueError, "above the highest"):
            f.final_version("0.3.2", {**releases, "0.3.2": []})
        with self.assertRaisesRegex(ValueError, "above the highest"):
            f.final_version("0.3.0", releases)
        for version in ("0.3.2.dev20261209000000", "0.3", "v0.3.2"):
            with self.subTest(version=version), self.assertRaisesRegex(ValueError, "three numeric parts"):
                f.final_version(version, releases)

    def test_unused_names_the_files_of_a_partial_release(self):
        f.unused("0.3.3", [])
        with self.assertRaisesRegex(ValueError, "on PyPI already"):
            f.unused("0.3.3", [MACOS, WINDOWS, LINUX])
        for existing, missing in (
            (LINUX, f"{WINDOWS}, {MACOS}"),
            (WINDOWS, f"{LINUX}, {MACOS}"),
            (MACOS, f"{LINUX}, {WINDOWS}"),
        ):
            with self.subTest(existing=existing), self.assertRaises(ValueError) as raised:
                f.unused("0.3.3", [existing])
            self.assertIn(f"partial release on PyPI; existing: {existing}; missing: {missing}", str(raised.exception))
        with self.assertRaisesRegex(ValueError, f"existing: {LINUX}, unknown.whl; missing: {WINDOWS}, {MACOS}"):
            f.unused("0.3.3", [LINUX, "unknown.whl"])

    def test_check_reads_both_pypi_answers(self):
        def fetch(project, release):
            def answer(url, timeout):
                body = release if url.endswith("/0.3.3/json") else project
                if body is None:
                    raise urllib.error.HTTPError(url, 404, "Not Found", {}, None)
                return io.StringIO(body if isinstance(body, str) else json.dumps(body))

            return answer

        project = {"releases": {"0.3.2": []}}
        self.assertEqual(f.check("0.3.3", fetch(project, None)), "0.3.3")
        self.assertEqual(f.check("0.3.3", fetch(project, {"urls": []})), "0.3.3")
        with self.assertRaisesRegex(ValueError, "partial release"):
            f.check("0.3.3", fetch(project, {"urls": [{"filename": LINUX}]}))
        with self.assertRaisesRegex(ValueError, "invalid JSON"):
            f.check("0.3.3", fetch(project, {"urls": [{"name": LINUX}]}))
        with self.assertRaisesRegex(ValueError, "releases map"):
            f.check("0.3.3", fetch({"info": {}}, None))
        with self.assertRaisesRegex(ValueError, "above the highest"):
            f.check("0.3.2", fetch(project, None))


class ReleaseCommitTest(unittest.TestCase):
    def test_default_is_the_head_of_main(self):
        self.assertEqual(p.release_commit(None, HEAD), (PUBLIC, HOTEL))
        self.assertEqual(p.release_commit(None, (PUBLIC, "Made in the public repository")), (PUBLIC, None))

    def test_a_requested_commit_must_be_the_head(self):
        self.assertEqual(p.release_commit(PUBLIC, HEAD), (PUBLIC, HOTEL))
        self.assertEqual(p.release_commit(HOTEL, HEAD), (PUBLIC, HOTEL))
        with self.assertRaisesRegex(ValueError, "full SHA"):
            p.release_commit("abc", HEAD)
        with self.assertRaises(ValueError) as raised:
            p.release_commit("f" * 40, HEAD)
        self.assertIn(f"not the head of {p.REPO} main, which is {PUBLIC} (hotel {HOTEL})", str(raised.exception))

    def test_main_head_reads_the_head_commit(self):
        with patch.object(subprocess, "check_output", return_value=json.dumps(list(HEAD)) + "\n") as gh:
            self.assertEqual(p.main_head(), HEAD)
        gh.assert_called_once_with(
            ["gh", "api", f"repos/{p.REPO}/commits/main", "--jq", "[.sha, .commit.message]"], text=True
        )


if __name__ == "__main__":
    unittest.main()
