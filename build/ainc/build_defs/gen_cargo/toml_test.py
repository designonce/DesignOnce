# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from gen_cargo import toml


def generate(*argv: str) -> str:
    """The Cargo.toml that gen_cargo writes for these arguments (without taplo formatting)."""
    with mock.patch.object(sys, "argv", ["toml.py", "--output", "/dev/null", *formatter_args(), *argv]):
        args = toml.Args.parse()
    out = io.StringIO()
    toml.generate_cargo_toml(args, out)
    return out.getvalue()


def formatter_args() -> list[str]:
    return ["--taplo", os.environ["TAPLO"], "--taplo-config", os.environ["TAPLO_CONFIG"]]


GOLF = [
    "--name",
    "golf",
    "--edition",
    "2024",
    "--deps",
    "oss//golf/crates/golf_internal:golf_internal",
    "third_party//rust:serde",
]


class Header(unittest.TestCase):
    def test_open_source_crates_get_the_open_source_header(self):
        self.assertTrue(generate(*GOLF, "--open-source").startswith(toml.open_source_copyright))

    def test_private_crates_get_the_private_header(self):
        self.assertTrue(generate(*GOLF).startswith(toml.copyright))


class Package(unittest.TestCase):
    def test_publishing_fields(self):
        out = generate(*GOLF, "--version", "1.2.3", "--license", "MIT OR Apache-2.0", "--repository", "https://x/y")
        self.assertIn('version = "1.2.3"\n', out)
        self.assertIn('license = "MIT OR Apache-2.0"\n', out)
        self.assertIn('repository = "https://x/y"\n', out)
        self.assertIn('edition = "2024"\n', out)

    def test_no_license_or_repository_unless_given(self):
        out = generate(*GOLF)
        self.assertNotIn("license =", out)
        self.assertNotIn("repository =", out)

    def test_the_version_comes_from_the_workspace_unless_given(self):
        out = generate(*GOLF)
        self.assertIn("version.workspace = true\n", out)
        self.assertIn("rust-version.workspace = true\n", out)
        self.assertNotIn('version = "', out)

    def test_crates_are_not_published_unless_asked(self):
        out = generate(*GOLF, "--keywords", "cad", "--include", "src/**")
        self.assertIn("publish = false\n", out)
        self.assertNotIn("keywords", out)
        self.assertNotIn("include", out)

    def test_published_crates_get_their_crates_io_fields(self):
        out = generate(
            *GOLF,
            "--publish",
            "--description",
            'A "quoted" kernel',
            "--readme",
            "README.md",
            "--homepage",
            "https://h/",
            "--documentation",
            "https://d/",
            "--keywords",
            "cad",
            "geometry",
            "--categories",
            "graphics",
            "--include",
            "src/**",
            "README.md",
        )
        self.assertNotIn("publish", out)
        self.assertIn('description = "A \\"quoted\\" kernel"\n', out)
        self.assertIn('readme = "README.md"\n', out)
        self.assertIn('homepage = "https://h/"\n', out)
        self.assertIn('documentation = "https://d/"\n', out)
        self.assertIn('keywords = ["cad", "geometry"]\n', out)
        self.assertIn('categories = ["graphics"]\n', out)
        self.assertIn('include = ["src/**", "README.md"]\n', out)

    def test_invalid_keywords_are_rejected(self):
        for keywords in [["1cad"], ["a" * 21], ["a", "b", "c", "d", "e", "f"]]:
            with self.assertRaises(SystemExit):
                generate(*GOLF, "--publish", "--keywords", *keywords)

    def test_unknown_categories_are_rejected(self):
        for categories in [["graphic"], ["graphics", "not-a-category"]]:
            with self.assertRaises(SystemExit):
                generate(*GOLF, "--publish", "--categories", *categories)

    def test_nested_categories_are_accepted(self):
        out = generate(*GOLF, "--publish", "--categories", "rendering::data-formats", "science")
        self.assertIn('categories = ["rendering::data-formats", "science"]\n', out)


class Features(unittest.TestCase):
    FEATURES = [*GOLF, "--features", "default=serde", "serde=dep:serde"]

    def test_feature_docs_are_written_above_each_feature(self):
        out = generate(*self.FEATURES, "--feature_docs", "serde=Serialize maps.\nSecond line.")
        self.assertIn('## Serialize maps.\n## Second line.\nserde = ["dep:serde"]', out)

    def test_published_crates_document_each_feature(self):
        with self.assertRaises(SystemExit):
            generate(*self.FEATURES, "--publish")
        generate(*self.FEATURES, "--publish", "--feature_docs", "serde=Serialize maps.")

    def test_a_feature_doc_names_a_feature(self):
        with self.assertRaises(SystemExit):
            generate(*self.FEATURES, "--feature_docs", "bevy=Bevy.")

    def test_published_crates_with_features_get_every_feature_on_docs_rs(self):
        out = generate(*self.FEATURES, "--publish", "--feature_docs", "serde=Serialize maps.")
        self.assertIn("[package.metadata.docs.rs]\nall-features = true\n", out)
        self.assertNotIn("docs.rs", generate(*GOLF, "--publish"))
        self.assertNotIn("docs.rs", generate(*GOLF, "--publish", "--features", "default="))


class Dependencies(unittest.TestCase):
    def test_every_dependency_comes_from_the_workspace(self):
        out = generate(*GOLF)
        self.assertIn("golf_internal = { workspace = true }", out)
        self.assertIn("serde = { workspace = true }", out)

    def test_one_dependency_can_disable_defaults_without_changing_others(self):
        out = generate(*GOLF, "--no_default_features_deps", "golf_internal")
        self.assertIn("golf_internal = { workspace = true, default-features = false }", out)
        self.assertIn("serde = { workspace = true }", out)

    def test_one_dependency_can_enable_a_feature_without_changing_others(self):
        out = generate(*GOLF, "--dep_features", "golf_internal=serde")
        self.assertIn('golf_internal = { workspace = true, features = ["serde"] }', out)
        self.assertIn("serde = { workspace = true }", out)

    def test_one_test_dependency_can_enable_a_feature(self):
        out = generate(
            *GOLF,
            "--cell",
            "oss",
            "--package",
            "x",
            "--test_deps",
            "oss//golf:golf",
            "--test_dep_features",
            "golf=serde",
        )
        self.assertIn('golf = { path = "../golf", features = ["serde"] }', out)
        self.assertIn("golf_internal = { workspace = true }", out)

    def test_a_test_dependency_in_this_workspace_has_a_path_and_no_version(self):
        out = generate(
            *GOLF,
            "--cell",
            "oss",
            "--package",
            "golf/crates/golf_core",
            "--test_deps",
            "oss//golf/crates/golf_ops:golf_ops",
            "oss//golf:golf",
            "third_party//rust:serde_json",
            "--test_dep_features",
            "golf=serde",
        )
        dev = out.split("[dev-dependencies]", 1)[1]
        self.assertIn('golf_ops = { path = "../golf_ops" }', dev)
        self.assertIn('golf = { path = "../..", features = ["serde"] }', dev)
        self.assertIn("serde_json = { workspace = true }", dev)
        self.assertIn("golf_internal = { workspace = true }", out.split("[dev-dependencies]", 1)[0])

    def test_test_dependency_paths_are_the_same_in_both_repos(self):
        private = generate("--name", "a", "--cell", "oss", "--package", "a", "--test_deps", "oss//b:b")
        public = generate("--name", "a", "--package", "a", "--test_deps", "root//b:b", "--oss-repo")
        self.assertIn('b = { path = "../b" }', private)
        self.assertIn('b = { path = "../b" }', public)

    def test_a_build_dependency_keeps_its_workspace_version(self):
        out = generate(
            *GOLF, "--cell", "oss", "--package", "golf", "--build_deps", "oss//golf/crates/golf_bvh:golf_bvh"
        )
        self.assertIn("golf_bvh = { workspace = true }", out)

    def test_unknown_test_dependency_cannot_enable_a_feature(self):
        with self.assertRaises(SystemExit):
            generate(*GOLF, "--test_dep_features", "golf_internal=serde")

    def test_unknown_dependency_cannot_enable_a_feature(self):
        with self.assertRaises(SystemExit):
            generate(*GOLF, "--dep_features", "missing=bevy")

    def test_invalid_dependency_feature_is_rejected(self):
        with self.assertRaises(SystemExit):
            generate(*GOLF, "--dep_features", "golf_internal=")

    def test_unknown_dependency_cannot_disable_defaults(self):
        with self.assertRaises(SystemExit):
            generate(*GOLF, "--no_default_features_deps", "missing")

    def test_our_own_dependencies_are_labelled_with_a_comment(self):
        out = generate(*GOLF)
        self.assertIn("# oss//golf/crates/golf_internal:golf_internal\n", out)
        self.assertNotIn("# third_party//", out)

    def test_root_cell_labels_are_the_same_in_both_repos(self):
        # In the private repo root//x is written //x; in the public repo the root cell is the
        # open-source code, so root//x is written oss//x, as the private repo writes it.
        private = generate("--name", "hello", "--deps", "root//golf:golf")
        public = generate("--name", "hello", "--deps", "root//golf:golf", "--oss-repo")
        self.assertIn("# //golf:golf\n", private)
        self.assertIn("# oss//golf:golf\n", public)


class TargetDependencies(unittest.TestCase):
    NATIVE_ONLY = [
        *GOLF,
        "--features",
        "default=render",
        "render=dep:golf_render",
        "--os_dep_features",
        "not_wasm->oss//golf_render:golf_render=png",
        "linux->third_party//rust:rustix=",
    ]

    @staticmethod
    def tables(out: str) -> dict[str, str]:
        """Each table's header and its text up to the next header."""
        parts = out.split("\n[")
        return {part.split("]", 1)[0].lstrip("["): part for part in parts[1:]}

    def test_a_target_dependency_is_only_in_its_target_table(self):
        tables = self.tables(generate(*self.NATIVE_ONLY))
        native = tables["target.'cfg(not(target_arch = \"wasm32\"))'.dependencies"]
        self.assertIn("golf_render = { workspace = true", native)
        self.assertNotIn("golf_render", tables["dependencies"])
        self.assertIn("serde = { workspace = true }", tables["dependencies"])
        self.assertNotIn("serde", native)
        self.assertNotIn("rustix", tables["dependencies"])
        self.assertIn("rustix = { workspace = true }", tables["target.'cfg(target_os = \"linux\")'.dependencies"])

    def test_a_target_dependency_keeps_its_optional_and_feature_settings(self):
        out = generate(
            *self.NATIVE_ONLY,
            "--no_default_features_deps",
            "golf_render",
            "--dep_features",
            "golf_render=serde",
        )
        self.assertIn(
            'golf_render = { workspace = true, optional = true, default-features = false, features = ["serde", "png"] }',
            out,
        )

    def test_a_target_table_after_test_dependencies_follows_one_blank_line(self):
        out = generate(*self.NATIVE_ONLY, "--test_deps", "third_party//rust:serde_json")
        self.assertNotIn("\n\n\n", out)
        self.assertIn("serde_json = { workspace = true }\n\n[target.", out)

    def test_a_target_dependency_can_disable_defaults(self):
        out = generate(*self.NATIVE_ONLY, "--no_default_features_deps", "rustix")
        self.assertIn("rustix = { workspace = true, default-features = false }", out)


class Formatting(unittest.TestCase):
    def test_generation_without_path_matches_repository_formatting(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "Cargo.toml"
            features = "z=" + ",".join(f"dependency_{i}/feature" for i in range(12))
            argv = [
                "toml.py",
                *GOLF,
                "--features",
                features,
                "a=",
                "--feature_docs",
                "z=The z feature.",
                "--output",
                str(output),
                *formatter_args(),
            ]
            with mock.patch.object(sys, "argv", argv), mock.patch.dict(os.environ, PATH=""):
                toml.main()
            generated = output.read_text()
            self.assertIn("a = []\n## The z feature.\nz = [\n", generated)
            self.assertTrue(generated.endswith("\n"))
            self.assertFalse(generated.endswith("\n\n"))
            formatted = subprocess.run(
                [os.environ["TAPLO"], "format", "--config", os.environ["TAPLO_CONFIG"], "-"],
                input=generated,
                capture_output=True,
                text=True,
                check=True,
            )
            self.assertEqual(generated, formatted.stdout)

    def test_a_missing_formatter_fails_generation(self):
        with tempfile.TemporaryDirectory() as directory:
            argv = [
                "toml.py",
                *GOLF,
                "--output",
                str(Path(directory) / "Cargo.toml"),
                *formatter_args(),
                "--taplo",
                str(Path(directory) / "missing-taplo"),
            ]
            with mock.patch.object(sys, "argv", argv), self.assertRaises(FileNotFoundError):
                toml.main()

    def test_a_formatter_error_fails_generation(self):
        with tempfile.TemporaryDirectory() as directory:
            argv = [
                "toml.py",
                *GOLF,
                "--output",
                str(Path(directory) / "Cargo.toml"),
                *formatter_args(),
                "--taplo",
                sys.executable,
            ]
            with mock.patch.object(sys, "argv", argv), self.assertRaises(subprocess.CalledProcessError):
                toml.main()


if __name__ == "__main__":
    unittest.main()
