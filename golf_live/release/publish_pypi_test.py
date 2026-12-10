# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The full release helper's checks of its version and commit."""

import subprocess
import unittest
from unittest.mock import patch

import publish_pypi as p

HOTEL = "b" * 40


class PublishPypiTest(unittest.TestCase):
    def test_final_version_is_above_every_final(self):
        releases = {"0.3.1": [], "0.3.2.dev20261208000000": [], "0.1.0": []}
        self.assertEqual(p.final_version("0.3.2", releases), "0.3.2")
        with self.assertRaisesRegex(ValueError, "above the highest"):
            p.final_version("0.3.2", {**releases, "0.3.2": []})
        with self.assertRaisesRegex(ValueError, "above the highest"):
            p.final_version("0.3.0", releases)
        for version in ("0.3.2.dev20261209000000", "0.3", "v0.3.2"):
            with self.subTest(version=version), self.assertRaisesRegex(ValueError, "three numeric parts"):
                p.final_version(version, releases)

    def test_commit_is_a_full_sha_or_the_head_of_main(self):
        self.assertEqual(p.main_commit(HOTEL), HOTEL)
        with self.assertRaisesRegex(ValueError, "full SHA"):
            p.main_commit("abc")
        with patch.object(subprocess, "check_output", return_value=HOTEL + "\n") as gh:
            self.assertEqual(p.main_commit(None), HOTEL)
        gh.assert_called_once_with(["gh", "api", f"repos/{p.REPO}/commits/main", "--jq", ".sha"], text=True)


if __name__ == "__main__":
    unittest.main()
