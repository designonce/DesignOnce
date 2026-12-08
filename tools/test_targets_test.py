# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from ci_tests import test_arguments
from test_targets import AUTO_UNITTEST, deduplicate, duplicate_sources, may_have_tests, resolve_alias, unit_test_edits


class RustSources(unittest.TestCase):
    def test_comments_literals_and_runtime_macros_do_not_create_tests(self):
        source = """
// #[test] fn fake() {}
/* outer /* #[test] */ still a comment */
const TEXT: &str = r###"#[test] custom!()"###;
fn main() { println!("#[test]"); let c = '\\''; }
fn condition(x: bool, y: u64) { if !(x) && y != 0 { return; } }
#[derive(Debug, thiserror::Error)]
enum Error { #[error("message")] Message }
"""
        self.assertFalse(may_have_tests(source))

    def test_tests_and_unknown_expansion_retain_the_harness(self):
        for source in [
            "#[test] fn example() {}",
            "#[tokio::test] async fn example() {}",
            "#[cfg(test)] mod tests;",
            '#[cfg_attr(feature="tests", test)] fn example() {}',
            'include!(concat!(env!("OUT_DIR"), "/tests.rs"));',
            "test_cases!();",
            "macro_rules! cases { () => {} }",
            "#[custom] fn example() {}",
            "#[derive(CustomTests)] struct Example;",
            "/* unterminated",
        ]:
            with self.subTest(source=source):
                self.assertTrue(may_have_tests(source))

    def test_managed_settings_follow_added_and_removed_tests_without_touching_overrides(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "lib.rs"
            source.write_text("pub fn answer() -> u32 { 42 }")
            graph = {"oss//example:example": {"srcs": ["oss//lib.rs"]}}
            text = 'load("@oss//build/ainc/build_defs:rust_library.bzl", "rust_library")\nrust_library(\n    name = "example",\n    srcs = ["lib.rs"],\n)\n'
            empty = unit_test_edits(text, "oss//example", graph, {"oss": root})
            self.assertIn(f"unittest = False,  {AUTO_UNITTEST}", empty)
            public = {"root//example:example": {"srcs": ["root///lib.rs"]}}
            self.assertEqual(unit_test_edits(text, "root//example", public, {"root": root}), empty)
            self.assertEqual(unit_test_edits(empty, "oss//example", graph, {"oss": root}), empty)
            source.write_text("#[test] fn example() {}")
            self.assertEqual(unit_test_edits(empty, "oss//example", graph, {"oss": root}), text)
            explicit = text.replace("    srcs", "    unittest = False,\n    srcs")
            self.assertEqual(unit_test_edits(explicit, "oss//example", graph, {"oss": root}), explicit)

    def test_generated_missing_and_conditional_sources_cannot_disable_tests(self):
        text = 'load("@oss//build/ainc/build_defs:rust_library.bzl", "rust_library")\nrust_library(\n    name = "example",\n)\n'
        for target in [
            {"srcs": ["oss//:generated"]},
            {"srcs": ["oss//missing.rs"]},
            {"srcs": {"__type": "selector", "entries": {"DEFAULT": []}}},
            {"srcs": ["oss//missing.rs"], "mapped_srcs": {"oss//:generated": "tests.rs"}},
        ]:
            with self.subTest(target=target):
                graph = {"oss//example:example": target}
                self.assertEqual(unit_test_edits(text, "oss//example", graph, {}), text)
                managed = text.replace(
                    '    name = "example",', f'    name = "example",\n    unittest = False,  {AUTO_UNITTEST}'
                )
                self.assertEqual(unit_test_edits(managed, "oss//example", graph, {}), text)

    def test_native_buck_rules_do_not_accept_the_wrapper_unittest_setting(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "main.rs").write_text("fn main() {}")
            text = 'rust_binary(\n    name = "example",\n    srcs = ["main.rs"],\n)\n'
            graph = {"oss//example:example": {"srcs": ["oss//main.rs"]}}
            self.assertEqual(unit_test_edits(text, "oss//example", graph, {"oss": root}), text)

    def test_wasm_only_wrappers_are_skipped_in_both_checkout_layouts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "lib.rs").write_text("pub fn example() {}")
            text = 'load("@oss//build/ainc/build_defs:rust_library.bzl", "rust_library")\nrust_library(\n    name = "example",\n)\n'
            for cell in ("oss", "root"):
                with self.subTest(cell=cell):
                    graph = {
                        f"{cell}//example:example": {
                            "srcs": [f"{cell}//lib.rs"],
                            "default_target_platform": f"{cell}//build/platforms:wasm32",
                        }
                    }
                    self.assertEqual(unit_test_edits(text, f"{cell}//example", graph, {cell: root}), text)


class DuplicateTargets(unittest.TestCase):
    def test_alias_chains_are_selected_once_but_modified_aliases_are_distinct(self):
        graph = {
            "oss//:alias": {"buck.type": "alias", "actual": "oss//:second"},
            "oss//:second": {"buck.type": "alias", "actual": "oss//:test"},
            "oss//:test": {"buck.type": "rust_test"},
            "oss//:modified": {"buck.type": "alias", "actual": "oss//:test", "modifiers": ["oss//:wasm"]},
        }
        with patch("test_targets.query", return_value=graph):
            targets, warnings = deduplicate(["oss//:"])
        self.assertEqual(targets, ["oss//:modified", "oss//:test"])
        self.assertEqual(len(warnings), 1)
        self.assertIn("oss//:alias", warnings[0])
        self.assertIn("oss//:second", warnings[0])

    def test_scoped_alias_does_not_select_its_destination_dependencies(self):
        with patch(
            "test_targets.query",
            side_effect=[
                {"oss//:alias": {"buck.type": "alias", "actual": "oss//:test"}},
                {"oss//:test": {"buck.type": "rust_test"}},
            ],
        ):
            self.assertEqual(deduplicate(["oss//:alias"]), (["oss//:test"], []))

    def test_alias_cycles_are_errors(self):
        with self.assertRaisesRegex(ValueError, "alias cycle"):
            resolve_alias("oss//:alias", {"oss//:alias": {"buck.type": "alias", "actual": "oss//:alias"}})

    def test_inherited_configuration_changes_keep_the_alias_distinct(self):
        graph = {
            "oss//:alias": {"buck.type": "alias", "actual": "oss//:test", "buck.tree_modifiers": ["wasm"]},
            "oss//:test": {"buck.type": "rust_test", "buck.tree_modifiers": ["native"]},
        }
        self.assertEqual(resolve_alias("oss//:alias", graph), "oss//:alias")

    def test_conditional_alias_destinations_are_left_for_buck_to_configure(self):
        for actual in [{"__type": "selector", "entries": {}}, "oss//:library[doc]"]:
            graph = {"oss//:alias": {"buck.type": "alias", "actual": actual}}
            with self.subTest(actual=actual), patch("test_targets.query", return_value=graph):
                self.assertEqual(deduplicate(["oss//:alias"]), (["oss//:alias"], []))

    def test_unresolved_alias_destination_fails_instead_of_looping(self):
        with patch(
            "test_targets.query",
            side_effect=[
                {"oss//:alias": {"buck.type": "alias", "actual": "oss//:missing"}},
                {},
            ],
        ):
            with self.assertRaisesRegex(ValueError, "did not resolve"):
                deduplicate(["oss//:alias"])

    def test_duplicate_sources_require_matching_features_but_extra_dependencies_do_not_hide_them(self):
        common = {"buck.type": "rust_test", "crate_root": "tests/contract.rs", "srcs": ["contract.rs"], "deps": []}
        graph = {"oss//example:first": common, "oss//example:second": dict(common)}
        self.assertEqual(len(duplicate_sources(graph)), 1)
        graph["oss//example:second"] = common | {"features": ["wasm"]}
        self.assertEqual(duplicate_sources(graph), [])
        graph["oss//example:second"] = common | {"deps": ["oss//:other"]}
        self.assertEqual(len(duplicate_sources(graph)), 1)

    def test_ci_preserves_flags_and_test_arguments_with_target_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "selected.args"
            source.write_text("oss//:alias\noss//:test\n")
            with patch("ci_tests.deduplicate", return_value=(["oss//:test"], ["duplicate selection"])) as select:
                arguments = test_arguments(
                    ["--skip-incompatible-targets", "-m", "test", f"@{source}", "--", "--test-arg=filter"],
                    root,
                )
            select.assert_called_once_with(["oss//:alias", "oss//:test"])
            self.assertEqual(
                arguments,
                [f"@{root / 'targets.args'}", "--skip-incompatible-targets", "-m", "test", "--", "--test-arg=filter"],
            )
            self.assertEqual((root / "targets.args").read_text(), "oss//:test\n")

    def test_ci_does_not_consume_option_values_or_test_runner_arguments(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch("ci_tests.deduplicate", return_value=(["oss//:test"], [])) as select:
                result = test_arguments(
                    ["//...", "oss//...", "-m", "test", "--exclude", "local", "--", "@unchanged"], root
                )
            select.assert_called_once_with(["//...", "oss//..."])
            self.assertEqual(
                result[1:], ["--skip-incompatible-targets", "-m", "test", "--exclude", "local", "--", "@unchanged"]
            )
