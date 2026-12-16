# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Exact build observations and validation without importing builder code."""

import contextlib
import gzip
import hashlib
import importlib
import json
import os
import py_compile
import shutil
import sys
import tempfile
import tomllib
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import golf_py
from golf_live_worker.cad_imports import read_step_asset, recording_step_imports
from golf_live_worker.project import Project, _observe_project_sources, _read_project_source
from golf_live_worker.targets import environment, file_hash, verify_search
from test_worker import STEP_WITH_A_NARROW_WALL


STL = b"""solid one
facet normal 0 0 1
outer loop
vertex 0 0 0
vertex 1 0 0
vertex 0 1 0
endloop
endfacet
endsolid one
"""


class Dependencies(unittest.TestCase):
    def setUp(self):
        self.temp = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(self.temp).resolve() / "original"
        self.root.mkdir()
        (self.root / "src").mkdir()
        (self.root / "pyproject.toml").write_text(
            '[tool.golf]\nschema = 2\ndefault = "piece"\n'
            '[tool.golf.models.piece]\nentry = "builder:build"\n'
            'files = ["inputs/*.dat"]\noptional_files = ["inputs/*.extra"]\noutput = "out/piece"\n',
            encoding="utf-8",
        )
        self.project = Project(self.root)
        self.observed = dict(root=str(self.root), sources={}, assets={})

    def put(self, path, value):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(value)
        return file

    def test_config_identity_matches_bytes_that_were_parsed(self):
        config = self.root / "pyproject.toml"
        seen = config.read_bytes()
        parse = tomllib.loads

        def replace_config(text):
            config.write_bytes(seen.replace(b"builder:build", b"other:build"))
            return parse(text)

        with patch("golf_live_worker.project.tomllib.loads", side_effect=replace_config):
            project = Project(self.root)
        self.assertEqual(project.targets.specs["piece"]["entry"], "builder:build")
        self.assertEqual(project.config_hash, hashlib.sha256(seen).hexdigest())
        self.assertNotEqual(project.config_hash, file_hash(config))

    def test_dependency_validation_allows_analyses_to_open_an_attempt_first(self):
        config = self.root / "pyproject.toml"
        config.write_bytes(
            config.read_bytes()
            + (
                b'inputs = { part = "absent" }\n'
                b'[tool.golf.analyses.audit]\nentry = "builder:analyse"\ninputs = { part = "piece" }\n'
            )
        )
        project = Project(self.root)
        self.assertEqual(project.targets.outputs["audit"], self.root / "build/reports/audit")
        with self.assertRaisesRegex(ValueError, "audit -> piece -> absent"):
            project.targets.validate_graph("audit")

    def test_recipe_validation_allows_analyses_to_open_an_attempt_first(self):
        config = self.root / "pyproject.toml"
        original = config.read_bytes()
        invalid = original.replace(b'files = ["inputs/*.dat"]', b'files = "inputs/*.dat"')
        invalid += b'[tool.golf.analyses.audit]\nentry = "builder:analyse"\ninputs = { part = "piece" }\n'
        config.write_bytes(invalid)
        project = Project(self.root)
        self.assertEqual(project.targets.outputs["audit"], self.root / "build/reports/audit")
        with self.assertRaisesRegex(ValueError, "audit -> piece: files must contain file paths or patterns"):
            project.targets.validate_graph("audit")
        config.write_bytes(invalid + b'output = "out/piece"\n')
        with self.assertRaisesRegex(ValueError, "audit: overlapping"):
            Project(self.root)

    @contextlib.contextmanager
    def importing(self):
        current = list(sys.path)
        before = set(sys.modules)
        try:
            with (
                contextlib.chdir(self.root),
                _observe_project_sources(self.observed),
                _read_project_source(self.root, self.project.src),
            ):
                sys.path[:0] = [str(self.project.src), str(self.root)]
                yield
        finally:
            sys.path[:] = current
            for name in sys.modules.keys() - before:
                del sys.modules[name]

    def test_observed_source_and_missing_earlier_candidate(self):
        self.put("src/builder.py", b"def build():\n import golf_test_helper\n return golf_test_helper.value\n")
        self.put("golf_test_helper/__init__.py", b"from .values import value\n")
        values = self.put("golf_test_helper/values.py", b"value = 1\n")
        with self.importing():
            self.assertEqual(self.project.entry("src/builder.py:build")(), 1)
        self.assertNotIn("volatile", self.observed)
        self.assertEqual(set(self.observed["sources"]), {"builder", "golf_test_helper", "golf_test_helper.values"})
        for path, expected in self.observed["sources"].values():
            self.assertEqual(file_hash(self.root / path), expected)
        self.assertIsNone(verify_search(self.root, self.observed))
        stamp = values.stat()
        py_compile.compile(str(values), doraise=True)
        values.write_bytes(b"value = 2\n")
        os.utime(values, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
        self.assertNotEqual(file_hash(values), self.observed["sources"]["golf_test_helper.values"][1])
        with self.importing():
            self.observed["sources"].clear()
            self.assertEqual(self.project.entry("src/builder.py:build")(), 2)
        self.put("src/golf_test_helper.py", b"value = 3\n")
        self.assertIn("src/golf_test_helper.py", verify_search(self.root, self.observed))

    def test_dynamic_search_path_used_then_restored(self):
        directory = self.root / "other"
        self.put("other/golf_dynamic.py", b"value = 1\n")
        with self.importing():
            sys.path.insert(0, str(directory))
            try:
                importlib.import_module("golf_dynamic")
            finally:
                sys.path.pop(0)
        self.assertIn("import search path", self.observed["volatile"])

    def test_import_on_a_thread_with_a_finder_appended_remains_trackable(self):
        source = self.put("src/golf_threaded.py", b"value = 1\n")
        finder = SimpleNamespace(find_spec=lambda *args: None)
        with self.importing(), ThreadPoolExecutor(max_workers=1) as thread:
            sys.meta_path.append(finder)
            try:
                imported = thread.submit(importlib.import_module, "golf_threaded").result()
                self.assertEqual(imported.value, 1)
            finally:
                sys.meta_path.remove(finder)
        self.assertEqual(self.observed["sources"]["golf_threaded"], ["src/golf_threaded.py", file_hash(source)])
        self.assertNotIn("volatile", self.observed)

    def test_inventory_ignores_outputs_and_detects_additions_through_links(self):
        inventory = self.project.targets.inventory
        self.put("src/stable.py", b"v = 1\n")
        original = inventory()
        self.put("src/stable.py", b"v = 2\n")
        self.put("out/piece/generated.py", b"")
        self.put(".golf/generated.py", b"")
        self.put("alt-env/site/generated.py", b"")
        self.put(".golf/environment.json", b'{"schema":1,"venv":"alt-env"}')
        self.assertEqual(original, inventory())
        outside = Path(self.temp) / "outside"
        outside.mkdir()
        (self.root / "alias").symlink_to(outside, target_is_directory=True)
        (outside / "cycle").symlink_to(outside, target_is_directory=True)
        self.assertEqual(original, inventory())
        (outside / "golf_optional.py").touch()
        self.assertNotEqual(original, inventory())

    def test_required_and_optional_file_membership(self):
        with self.assertRaisesRegex(ValueError, "piece: no file matches"):
            self.project.targets.files("piece")
        self.put("inputs/a.dat", b"a")
        before = self.project.targets.files("piece")
        self.put("inputs/b.extra", b"b")
        self.assertEqual(set(self.project.targets.files("piece")) - before.keys(), {"inputs/b.extra"})

    def test_globs_keep_the_project_location_literal(self):
        self.put("inputs/a.dat", b"contents")
        destination = self.root.with_name("project[copy]")
        self.root.rename(destination)
        self.assertEqual(
            Project(destination).targets.files("piece"), {"inputs/a.dat": file_hash(destination / "inputs/a.dat")}
        )

    def test_cadir_records_the_exact_single_file_and_reports_changes(self):
        data = Path(os.environ["CADIR_CUBE"]).read_bytes()
        path = self.put("part.CADIR.JSON", data)
        imports = []
        with recording_step_imports(imports, self.observed, self.root):
            golf_py.import_cad_file(str(path))
            golf_py.import_cadir_file(path=str(path))
            self.assertEqual(self.observed["assets"], {path.name: file_hash(path)})
            self.assertNotIn("volatile", self.observed)
            self.assertEqual([r["sha256"] for r in imports], [file_hash(path)] * 2)
            path.write_bytes(data + b" ")
            with self.assertRaisesRegex(ValueError, "changed during execution"):
                golf_py.import_cadir_file(str(path))
            golf_py.import_cadir(data)
            self.assertIn("volatile", self.observed)
            self.assertIsNone(imports[-1]["file"])
            path.write_bytes(b"bad")
            for name in ("import_cad_file", "import_cadir_file"):
                with self.assertRaises(golf_py.GolfError) as error:
                    getattr(golf_py, name)(str(path))
                self.assertEqual(error.exception.operation, name)

    def test_cad_logical_paths_are_relative_and_follow_current_links(self):
        first = self.put("assets/first/wall.step", STEP_WITH_A_NARROW_WALL.encode())
        second = self.put("assets/second/wall.step", first.read_bytes().replace(b"10.", b"20."))
        link = self.root / "asset-link"
        link.symlink_to(first.parent.relative_to(self.root), target_is_directory=True)
        (self.root / "wall.step").symlink_to(link.relative_to(self.root) / first.name)
        with recording_step_imports([], self.observed, self.root):
            golf_py.import_step_file(str(self.root / "wall.step"))
        self.assertEqual(self.observed["assets"], {"wall.step": file_hash(first)})
        copy = Path(self.temp) / "copy"
        shutil.copytree(self.root, copy, symlinks=True)
        self.assertEqual(file_hash(copy / "wall.step"), self.observed["assets"]["wall.step"])
        (copy / "asset-link").unlink()
        (copy / "asset-link").symlink_to(second.parent.relative_to(self.root), target_is_directory=True)
        self.assertNotEqual(file_hash(copy / "wall.step"), self.observed["assets"]["wall.step"])
        self.assertEqual(file_hash(self.root / "wall.step"), self.observed["assets"]["wall.step"])
        with recording_step_imports([], self.observed, copy):
            with self.assertRaisesRegex(ValueError, "changed during execution"):
                golf_py.import_step_file(str(copy / "wall.step"))
        (copy / "asset-link").unlink()
        with self.assertRaises(FileNotFoundError):
            file_hash(copy / "wall.step")

    def test_generic_cad_import_rejects_a_changed_root_file(self):
        cad = self.put("part.x_t", STEP_WITH_A_NARROW_WALL.encode())
        native_step = golf_py.import_step

        def read_frozen(path):
            self.assertEqual(Path(path), cad)
            data = Path(path).read_bytes()
            cad.write_bytes(b"changed")
            return native_step(data)

        with patch.object(golf_py, "import_cad_file", read_frozen):
            with recording_step_imports([], self.observed, self.root):
                with self.assertRaisesRegex(ValueError, "CAD input changed"):
                    golf_py.import_cad_file(str(cad))

    def test_gzip_hashes_compressed_bytes_and_stl_preserves_angle(self):
        compressed = self.put("wall.step.gz", gzip.compress(STEP_WITH_A_NARROW_WALL.encode()))
        stl = self.put("one.stl", STL)
        with recording_step_imports([], self.observed, self.root):
            read_step_asset(compressed)
            result = golf_py.import_stl_file(str(stl), angle=19.0)
        self.assertIsInstance(result, golf_py.Part)
        self.assertNotIn("volatile", self.observed)
        self.assertEqual(self.observed["assets"], {f.name: file_hash(f) for f in [compressed, stl]})

    def test_pathless_data_is_volatile_even_if_it_matches_declared_file(self):
        self.put("inputs/equal.dat", STL)
        self.assertEqual(self.project.targets.files("piece")["inputs/equal.dat"], hashlib.sha256(STL).hexdigest())
        with recording_step_imports([], self.observed, self.root):
            golf_py.import_stl(STL)
        self.assertIn("without a source path", self.observed["volatile"])
        self.assertEqual(self.observed["assets"], {})

    def test_pathless_step_provides_diagnostics_without_a_dependency(self):
        imports = []
        with recording_step_imports(imports, self.observed, self.root):
            golf_py.import_step(STEP_WITH_A_NARROW_WALL.encode())
        self.assertIn("without a source path", self.observed["volatile"])
        self.assertEqual(self.observed["assets"], {})
        self.assertIsNone(imports[0]["file"])
        self.assertTrue(imports[0]["warnings"])

    def test_environment_distinguishes_installations_without_lock(self):
        distribution = SimpleNamespace(metadata={"Name": "sample"}, version="1")

        def identity(record, url=None):
            distribution.read_text = dict(RECORD=record, **{"direct_url.json": url}).get
            with patch("importlib.metadata.distributions", return_value=[distribution]):
                return environment(self.project, "build", "protocol")

        installed = identity("file,sha256=first,10")
        self.assertNotEqual(installed, identity("file,sha256=second,10"))
        self.assertIsNone(installed["lock"])
        self.assertEqual(installed["untracked"], [])
        self.assertEqual(identity(None)["untracked"], ["sample"])

        def editable(path):
            return identity("metadata", json.dumps({"dir_info": {"editable": True}, "url": path.as_uri()}))

        self.assertEqual(editable(self.root)["editable"], [])
        self.assertEqual(editable(self.root.parent)["editable"], ["sample"])
        distribution.metadata["Name"] = None
        self.assertEqual(identity(None)["untracked"], ["<distribution without a name>"])
        distribution.metadata["Name"] = "sample"
        self.put("uv.lock", b"locked")
        self.assertNotEqual(installed, identity("file,sha256=first,10"))
