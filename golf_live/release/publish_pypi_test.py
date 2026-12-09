# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Offline samples of the PyPI integrity API's PEP 740 provenance shape."""

import base64
import io
import json
import unittest

import publish_pypi as p

BETA = "0.3.2.dev20261209000000"
PUBLIC = "a" * 40
HOTEL = "b" * 40


def sample(filename, digest, publisher=None):
    statement = {
        "_type": "https://in-toto.io/Statement/v1",
        "subject": [{"name": filename, "digest": {"sha256": digest}}],
        "predicateType": "https://docs.pypi.org/attestations/publish/v1",
        "predicate": None,
    }
    return {
        "version": 1,
        "attestation_bundles": [
            {
                "publisher": publisher
                or {
                    "kind": "GitHub",
                    "repository": "designonce/DesignOnce",
                    "workflow": "beta.yml",
                    "environment": "pypi",
                },
                "attestations": [
                    {
                        "version": 1,
                        "envelope": {
                            "statement": base64.b64encode(json.dumps(statement).encode()).decode(),
                            "signature": "sample-signature",
                        },
                        "verification_material": {"certificate": "sample-certificate"},
                    }
                ],
            }
        ],
    }


class PublishPypiTest(unittest.TestCase):
    def test_trailer_exactly_one_full_sha(self):
        self.assertEqual(p.origin_trailer(f"Export\n\nGitOrigin-RevId: {HOTEL}\n"), HOTEL)
        for text in ("none", "GitOrigin-RevId: abc", f"GitOrigin-RevId: {HOTEL}\nGitOrigin-RevId: {HOTEL}"):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, "exactly one"):
                p.origin_trailer(text)

    def test_attestation_matches_both_pypi_files(self):
        files = {name: format(i + 1, "064x") for i, name in enumerate(sorted(p.expected_wheels(BETA)))}

        def fetch(url, timeout):
            if url.endswith("/json"):
                return io.StringIO(
                    json.dumps(
                        {"urls": [{"filename": name, "digests": {"sha256": digest}} for name, digest in files.items()]}
                    )
                )
            name = url.split("/")[-2]
            return io.StringIO(json.dumps(sample(name, files[name])))

        p.validate_beta(BETA, fetch)
        name, digest = next(iter(files.items()))
        with self.assertRaisesRegex(ValueError, "attestation"):
            p.check_attestation(sample(name, "f" * 64), name, digest)
        with self.assertRaisesRegex(ValueError, "attestation"):
            p.check_attestation(
                sample(name, digest, {"kind": "GitHub", "repository": "designonce/other"}), name, digest
            )
        with self.assertRaisesRegex(ValueError, "two PyPI wheel"):
            p.beta_files(BETA, lambda url, timeout: io.StringIO(json.dumps({"urls": []})))

    def test_final_default_and_refusal(self):
        releases = {"0.3.1": [], "0.3.2.dev20261208000000": [], "0.1.0": []}
        self.assertEqual(p.final_version(BETA, None, releases), "0.3.2")
        with self.assertRaisesRegex(ValueError, "above the highest"):
            p.final_version(BETA, None, {**releases, "0.3.2": []})
        with self.assertRaisesRegex(ValueError, "above the highest"):
            p.final_version(BETA, "0.3.0", releases)
        self.assertEqual(p.final_version(BETA, "0.3.3", releases), "0.3.3")
        with self.assertRaisesRegex(ValueError, "invalid beta"):
            p.final_version("0.3.2", None, releases)


if __name__ == "__main__":
    unittest.main()
