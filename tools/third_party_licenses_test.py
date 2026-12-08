# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from pathlib import Path
import tempfile
import unittest

from third_party_licenses import Artifact, Crate, alternatives, listed_crates, render, standard_text

ARTIFACT = Artifact(path="x/THIRD_PARTY_LICENSES.txt", title="a test", targets=[], buck_args=[])
MIT = "MIT License\n\nCopyright (c) someone\n"


class ThirdPartyLicensesTest(unittest.TestCase):
    def test_alternatives(self) -> None:
        self.assertEqual(alternatives("MIT OR Apache-2.0"), ["MIT", "Apache-2.0"])
        self.assertEqual(alternatives("MIT/Apache-2.0"), ["MIT", "Apache-2.0"])
        self.assertEqual(alternatives("(MIT OR Apache-2.0) AND Unicode-3.0"), ["(MIT OR Apache-2.0) AND Unicode-3.0"])

    def test_render_lists_each_crate_and_each_text_once(self) -> None:
        crates = [
            Crate("a", "1.0.0", "MIT OR Apache-2.0", "MIT", "https://crates.io/crates/a/1.0.0", {"LICENSE-MIT": MIT}),
            Crate("b", "2.0.0+x", "MIT", "", "https://crates.io/crates/b/2.0.0+x", {"LICENSE": MIT + "  \n"}),
            Crate("c", "0.1.0", "MPL-2.0", "", "https://example.com/vendor/c", {"LICENSE": "MPL text"}),
        ]
        text = render(ARTIFACT, crates)
        self.assertEqual(listed_crates(text), {("a", "1.0.0"), ("b", "2.0.0+x"), ("c", "0.1.0")})
        self.assertEqual(text.count("Copyright (c) someone"), 1)
        self.assertIn("Included in: a 1.0.0 (LICENSE-MIT), b 2.0.0+x (LICENSE)", text)
        self.assertIn("- c 0.1.0: https://example.com/vendor/c", text)
        self.assertIn("MIT OR Apache-2.0 (used under MIT)", text)

    def test_a_crate_without_licence_files_gets_its_fields_and_no_made_up_copyright(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "LICENSE-MIT").write_text(
                "MIT License\n\nCopyright (c) 2026 Admix Pty. Ltd.\n\nPermission is granted.\n"
            )
            package = {"license": "MIT", "authors": ["Someone <someone@example.com>"]}
            chosen, texts = standard_text(["MIT"], package, root)
        self.assertEqual(chosen, "MIT")
        fields = texts["no licence file in the crate"]
        self.assertIn('license = "MIT"', fields)
        self.assertIn('authors = ["Someone <someone@example.com>"]', fields)
        self.assertEqual(texts["standard MIT text"], "MIT License\n\nPermission is granted.\n")


if __name__ == "__main__":
    unittest.main()
