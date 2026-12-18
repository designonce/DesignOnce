# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
import contextlib
import hashlib
import importlib
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

TEMPLATE = (
    '<!DOCTYPE html><html lang="en"><head><title>Review</title><link rel="stylesheet" href="style.css">'
    '<link rel="stylesheet" href="layout.css"></head><body>{workflow}</body></html>'
)
NAMES = ["cinema.js", "worker.js", "golf_js.js", "golf_js_bg.wasm", "golf_js_wasm.js"]
# The user's request; the read can be inferred without asking them before the page.
BRIEF = {"read": "Both", "said": "Is the new boss strong enough?", "answers": []}


def load_prepare():
    source = Path(os.environ["GOLF_EXAMPLE_PREPARE"])
    spec = importlib.util.spec_from_file_location("example_prepare", source)
    module = importlib.util.module_from_spec(spec)
    sys.path.insert(0, str(source.parent))
    try:
        spec.loader.exec_module(module)
        module.load_bundle = importlib.import_module("bundle").load_bundle
    finally:
        sys.path.remove(str(source.parent))
    return module


PRIVATE_MODEL = b"trusted model pickle fixture"
FINGERPRINT = hashlib.sha256(PRIVATE_MODEL).hexdigest()
NPM_RUNTIME = {
    "mode": "npm",
    "version": "1.2.3-dev.123",
    "cinema_url": "https://cdn.jsdelivr.net/npm/@design-once/cinema-js@1.2.3-dev.123/cinema.js",
    "kernel_url": "https://cdn.jsdelivr.net/npm/@design-once/golf-js@1.2.3-dev.123/golf_js.js",
}


def save_fixture(folder):
    source = folder / "payloads" / f"{FINGERPRINT}.pickle"
    source.parent.mkdir(parents=True, exist_ok=True)
    source.write_bytes(PRIVATE_MODEL)
    (folder / "manifest.json").write_text(
        json.dumps(
            {
                "schema": 3,
                "fingerprint": FINGERPRINT,
                "payloads": {"python": FINGERPRINT},
            }
        )
    )
    return source


def stub_native_transfer(test, model_folder, read_bytes):
    def export(source_folder):
        test.assertEqual(source_folder, model_folder.resolve())
        saved = source_folder / "payloads" / f"{FINGERPRINT}.pickle"
        if hashlib.sha256(saved.read_bytes()).hexdigest() != FINGERPRINT:
            raise ValueError("Saved model hash does not match its manifest")
        return FINGERPRINT, hashlib.sha256(read_bytes()).hexdigest()

    mock = patch.object(importlib.import_module("bundle"), "exported_transfer", side_effect=export)
    test.addCleanup(mock.stop)
    return mock.start()


class BundleTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.project = Path(self.scratch.name)
        self.bundle = self.project / "bundle"
        self.bundle.mkdir()
        self.folder = self.project / "build/review"
        self.source = save_fixture(self.folder)
        self.inputs = {"model": FINGERPRINT}
        path = "models/review.golf-transfer.b64.txt"
        self.model = self.bundle / path
        self.model.parent.mkdir()
        self.transfer = b"original transfer"
        self.model.write_bytes(base64.b64encode(self.transfer))
        self.descriptor = {
            "schema": 2,
            "transfer_version": 23,
            "model": {
                "path": path,
                "fingerprint": FINGERPRINT,
                "parts": ["bodyB", "bodyB_2"],
                "sha256": hashlib.sha256(b"original transfer").hexdigest(),
            },
        }
        self.names = [
            line
            for line in (Path(os.environ["GOLF_RUNTIME_INVENTORY"])).read_text().splitlines()
            if line and not line.startswith("#")
        ]
        for name in self.names:
            (self.bundle / name).write_bytes(name.encode())
        self.save()
        self.module = load_prepare()
        self.native_export = stub_native_transfer(self, self.folder, lambda: self.transfer)

    def save(self):
        (self.bundle / "bundle.json").write_text(json.dumps(self.descriptor))

    def load(self, run=None):
        self.save()
        try:
            return self.module.load_bundle(self.bundle, self.inputs if run is None else run, self.folder)
        finally:
            self.assertFalse((self.project / "destination").exists())

    def test_bundle_matches_analysis_fingerprint(self):
        bundle = self.load()
        self.assertEqual(
            (bundle.fingerprint, bundle.model, bundle.parts),
            (FINGERPRINT, "models/review.golf-transfer.b64.txt", ("bodyB", "bodyB_2")),
        )
        self.assertEqual(bundle.files, (bundle.model, *self.names))
        self.assertEqual(bundle.manifest, self.descriptor)
        self.native_export.assert_called_once_with(self.folder.resolve())

    def test_bundle_rejects_a_transfer_with_a_self_consistent_but_wrong_hash(self):
        different = b"other geometry"
        self.model.write_bytes(base64.b64encode(different))
        self.descriptor["model"]["sha256"] = hashlib.sha256(different).hexdigest()
        with self.assertRaisesRegex(ValueError, "bundled transfer differs from the saved model"):
            self.load()
        self.assertEqual(self.model.read_bytes(), base64.b64encode(different))

    def test_bundle_rejects_model_changed_during_native_export(self):
        self.native_export.side_effect = None
        self.native_export.return_value = "b" * 64, self.descriptor["model"]["sha256"]
        with self.assertRaisesRegex(ValueError, "fingerprint changed"):
            self.load()

    def test_npm_bundle_validates_exact_version_urls_and_local_files(self):
        self.descriptor["runtime"] = dict(NPM_RUNTIME)
        for name in self.names:
            if name not in {"cinema.js", "golf-feed.js", "golf_js.js"}:
                (self.bundle / name).unlink()
        loaded = self.load()
        self.assertEqual(loaded.files, (loaded.model, "cinema.js", "golf-feed.js", "golf_js.js"))
        for field, value in [
            ("version", "latest"),
            ("version", "01.2.3"),
            ("cinema_url", "https://example.com/cinema.js"),
            ("kernel_url", NPM_RUNTIME["kernel_url"].replace("123", "124")),
            ("mode", "unknown"),
        ]:
            self.descriptor["runtime"] = {**NPM_RUNTIME, field: value}
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                self.load()
        self.descriptor["runtime"] = dict(NPM_RUNTIME)
        (self.bundle / "cinema.js").unlink()
        with self.assertRaisesRegex(ValueError, "cinema"):
            self.load()

    def test_bundle_accepts_one_declared_wasm_copy(self):
        for wasm, omitted in [("binary", "golf_js_wasm.js"), ("base64", "golf_js_bg.wasm")]:
            with self.subTest(wasm=wasm):
                self.descriptor["wasm"] = wasm
                (self.bundle / omitted).unlink()
                loaded = self.load()
                self.assertNotIn(omitted, loaded.files)
                self.descriptor["wasm"] = "both"
                with self.assertRaisesRegex(ValueError, omitted.replace(".", r"\.")):
                    self.load()
                (self.bundle / omitted).write_bytes(omitted.encode())
        self.descriptor["wasm"] = "unknown"
        with self.assertRaisesRegex(ValueError, "wasm choice"):
            self.load()

    def test_bundle_requires_matching_source(self):
        with self.assertRaisesRegex(ValueError, "fingerprint"):
            self.load({"model": "b" * 64})
        self.model.write_bytes(base64.b64encode(b"other geometry"))
        with self.assertRaisesRegex(ValueError, "hash"):
            self.load()
        self.model.write_bytes(base64.b64encode(b"original transfer"))
        self.source.write_bytes(b"different source")
        with self.assertRaisesRegex(ValueError, "hash"):
            self.load()

    def test_bundle_refuses_unsafe_paths(self):
        selected = self.descriptor["model"]
        for path in ["../outside", "/etc/passwd", "models/../review"]:
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, "path"):
                selected["path"] = path
                self.load()
        selected["path"] = self.model.relative_to(self.bundle).as_posix()
        for file in [self.model, self.bundle / "worker.js"]:
            original = file.read_bytes()
            file.unlink()
            file.symlink_to(self.source)
            with self.assertRaisesRegex(ValueError, "path"):
                self.load()
            file.unlink()
            file.write_bytes(original)
        alias = self.project / "alias"
        alias.symlink_to(self.bundle, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "symlink"):
            self.module.load_bundle(alias, self.inputs, self.folder)
        self.source.unlink()
        self.source.symlink_to(self.model)
        with self.assertRaisesRegex(ValueError, "path"):
            self.load()

    def test_bundle_requires_complete_runtime(self):
        for name in self.names:
            with self.subTest(name=name):
                (self.bundle / name).unlink()
                with self.assertRaisesRegex(ValueError, name.replace(".", r"\.")):
                    self.load()
                (self.bundle / name).write_bytes(name.encode())

    def test_bundle_refuses_an_older_transfer_version(self):
        for old in [8, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21]:
            with self.subTest(old=old):
                self.descriptor["transfer_version"] = old
                with self.assertRaisesRegex(ValueError, "transfer version"):
                    self.load()

    def test_bundle_requires_models_only_input(self):
        for key, value in [("schema", 1), ("transfer_version", 4), ("model", [])]:
            old = self.descriptor[key]
            self.descriptor[key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.load()
            self.descriptor[key] = old

    def test_bundle_refuses_malformed_base64(self):
        path = self.model
        for text in [b"%%%", b"b3JpZ2luYWwgdHJhbnNmZXI=\n", b"b3JpZ2luYWwgdHJhbnNmZXI"]:
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, "base64"):
                path.write_bytes(text)
                self.load()

    def test_bundle_text_limits(self):
        path = self.model
        for size in [12 * 1024 * 1024, 12 * 1024 * 1024 + 4, 16 * 1024 * 1024, 16 * 1024 * 1024 + 4]:
            raw = b"x" * (size * 3 // 4)
            self.transfer = raw
            self.descriptor["model"]["sha256"] = hashlib.sha256(raw).hexdigest()
            path.write_bytes(base64.b64encode(raw))
            if size > 16 * 1024 * 1024:
                with self.assertRaisesRegex(ValueError, "16 MiB"):
                    self.load()
            elif size > 12 * 1024 * 1024:
                with contextlib.redirect_stderr(io.StringIO()) as warning:
                    self.load()
                self.assertIn("warning", warning.getvalue())
            else:
                self.load()


class PreparationTest(unittest.TestCase):
    def setUp(self):
        self.module = load_prepare()
        self.scratch = tempfile.TemporaryDirectory()
        root = self.root = Path(self.scratch.name)
        skill = root / "skill"
        for folder in ["shared", "review", "spin"]:
            (skill / folder).mkdir(parents=True)
        (skill / "shared/page.js").write_text("page.js")
        (skill / "components").mkdir()
        for name in ["viewer.js", "revisions.js", "assembly-comparison.js", "selection.js"]:
            (skill / "components" / name).write_text(name)
        (skill / "shared/layout.css").write_text("layout")
        (skill / "style.css").write_text(":root {--paper: white;}")
        for workflow in ["review", "spin"]:
            (skill / workflow / f"{workflow}.js").write_text(f"{workflow}.js")
            (skill / workflow / "index.html").write_text(TEMPLATE.format(workflow=workflow))
        runtime = root / "runtime"
        runtime.mkdir()
        for name in NAMES:
            (runtime / name).write_text(name)
        self.model_folder = root / "build/review"
        self.source = save_fixture(self.model_folder)
        stub_native_transfer(self, self.model_folder, lambda: b"saved transfer")
        self.run = root / "analysis.json"
        self.write_run()
        self.export = root / "export.json"  # Legacy input only for the migration-error test.
        self.export.write_text('{"paths": {"assembly.golf-transfer": "old"}}')
        self.bundle = root / "bundle"
        self.bundle.mkdir()
        self.names = [
            line
            for line in Path(os.environ["GOLF_RUNTIME_INVENTORY"]).read_text().splitlines()
            if line and not line.startswith("#")
        ]
        for name in self.names:
            (self.bundle / name).write_bytes(name.encode())
        self.parts = ["bodyB"]
        self.save_bundle()
        self.data = root / "review.json"
        (root / "original.step").write_text("STEP data")
        patcher = patch.object(self.module, "__file__", str(skill / "prepare.py"))
        patcher.start()
        self.addCleanup(patcher.stop)
        self.addCleanup(self.scratch.cleanup)

    def write_run(self, **extra):
        self.run.write_text(json.dumps({"inputs": {"model": FINGERPRINT}, "result": {"evidence": extra}}))

    def save_bundle(self):
        model = "models/1.golf-transfer.b64.txt"
        source = b"saved transfer"
        target = self.bundle / model
        target.parent.mkdir(exist_ok=True)
        target.write_bytes(base64.b64encode(source))
        (self.bundle / "bundle.json").write_text(
            json.dumps(
                {
                    "schema": 2,
                    "transfer_version": 23,
                    "wasm": getattr(self, "wasm", "both"),
                    "runtime": getattr(self, "runtime", {"mode": "bundled"}),
                    "model": {
                        "fingerprint": FINGERPRINT,
                        "path": model,
                        "parts": self.parts,
                        "sha256": hashlib.sha256(source).hexdigest(),
                    },
                }
            )
        )

    def prepare(self, workflow, data, name, *, entry="fragment", wasm=None):
        self.data.write_text(json.dumps({"brief": BRIEF, **data}))
        self.save_bundle()
        with contextlib.chdir(self.root):
            self.module.prepare(
                workflow,
                self.run,
                self.bundle,
                self.data,
                self.root / name,
                model_folder=self.model_folder,
                entry=entry,
                wasm=wasm,
            )
        return self.root / name

    def review(self, **extra):
        return {
            "id": "test",
            "title": "Plate <A>",
            "questions": [],
            "findings": [],
            "downloads": {"before": "original.step"},
            **extra,
        }

    def test_export_uses_the_installed_module_when_the_project_has_a_design_once_file(self):
        import bundle

        helper = self.root / "helpers"
        helper.mkdir()
        shutil.copyfile(bundle.__file__, helper / "bundle.py")
        (helper / "check.py").write_text(
            "from pathlib import Path\nfrom bundle import exported_transfer\n"
            "assert exported_transfer(Path.cwd())[0] == 'installed'\n"
        )
        package = self.root / "packages" / "design_once"
        package.mkdir(parents=True)
        (package / "__init__.py").touch()
        (package / "__main__.py").write_text(
            "import sys\nfrom pathlib import Path\n"
            "Path(sys.argv[-1]).write_bytes(b'transfer')\n"
            'print(\'{"fingerprint": "installed"}\')\n'
        )
        (self.root / "design_once.py").write_text("raise RuntimeError('loaded the project file')\n")
        subprocess.run(
            [sys.executable, str(helper / "check.py")],
            cwd=self.root,
            env={**os.environ, "PYTHONPATH": str(package.parent), "PATH": ""},
            check=True,
        )

    def test_prepare_consumes_models_only_bundle(self):
        page = self.prepare("review", self.review(), "bundled")
        model = "models/1.golf-transfer.b64.txt"
        self.assertEqual((page / model).read_bytes(), (self.bundle / model).read_bytes())
        self.assertEqual(json.loads((page / "review.json").read_text())["model"], model)
        self.assertEqual(json.loads((page / "bundle.json").read_text())["model"]["fingerprint"], FINGERPRINT)
        self.assertFalse((page / "assembly.golf-transfer.b64.txt").exists())
        for name in self.names:
            self.assertEqual((page / name).read_bytes(), (self.bundle / name).read_bytes())
        published = json.loads((page / "publish.json").read_text())["files"]
        for name in ["viewer.js", "revisions.js", "assembly-comparison.js", "selection.js"]:
            self.assertEqual((page / "components" / name).read_text(), name)
            self.assertIn(f"components/{name}", published)
        self.assertEqual(
            set(json.loads((page / "publish.json").read_text())), {"entry", "files", "capabilities", "seed"}
        )

    def test_npm_prepare_keeps_shims_version_and_model_without_wasm_for_both_entries(self):
        self.runtime = dict(NPM_RUNTIME)
        for name in self.names:
            if name not in {"cinema.js", "golf-feed.js", "golf_js.js"}:
                (self.bundle / name).unlink()
        for entry in ["fragment", "document"]:
            for wasm in ["both", "binary", "base64"]:
                page = self.prepare("review", self.review(), f"npm-{entry}-{wasm}", entry=entry, wasm=wasm)
                descriptor = json.loads((page / "bundle.json").read_text())
                self.assertEqual(descriptor["runtime"], NPM_RUNTIME)
                self.assertEqual(descriptor["model"]["fingerprint"], FINGERPRINT)
                published = json.loads((page / "publish.json").read_text())["files"]
                self.assertIn("cinema.js", published)
                self.assertIn("golf_js.js", published)
                self.assertNotIn("worker.js", published)
                self.assertNotIn("golf_js_bg.wasm", published)
                self.assertFalse((page / "golf_js_wasm.js").exists())

    def test_prepare_selects_wasm_and_refuses_missing_copy(self):
        for wasm, omitted in [("binary", "golf_js_wasm.js"), ("base64", "golf_js_bg.wasm")]:
            with self.subTest(wasm=wasm):
                page = self.prepare("review", self.review(), wasm, wasm=wasm)
                self.assertFalse((page / omitted).exists())
                publish = json.loads((page / "publish.json").read_text())
                self.assertNotIn(omitted, publish["files"])
                self.assertEqual(json.loads((page / "bundle.json").read_text())["wasm"], wasm)
        (self.bundle / "golf_js_wasm.js").unlink()
        # The bundle must declare its choice; a missing file is not silently accepted.
        with self.assertRaisesRegex(ValueError, "golf_js_wasm"):
            self.prepare("review", self.review(), "missing")
        self.wasm = "binary"
        self.prepare("review", self.review(), "binary-only")
        self.assertFalse((self.root / "binary-only/golf_js_wasm.js").exists())
        with contextlib.chdir(self.root), self.assertRaisesRegex(ValueError, "both WASM copies"):
            self.module.prepare(
                "review",
                self.run,
                self.bundle,
                self.data,
                self.root / "needs-both",
                model_folder=self.model_folder,
                wasm="both",
            )

    def test_prepare_refuses_model_changed_after_bundle_validation(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        checked_load = self.module.load_bundle

        def change_after_validation(*args):
            checked = checked_load(*args)
            (self.bundle / checked.model).write_bytes(base64.b64encode(b"another transfer"))
            return checked

        with patch.object(self.module, "load_bundle", side_effect=change_after_validation):
            with contextlib.chdir(self.root), self.assertRaisesRegex(ValueError, "Copied bundle model"):
                self.module.prepare(
                    "review",
                    self.run,
                    self.bundle,
                    self.data,
                    self.root / "changed-model",
                    model_folder=self.model_folder,
                )
        self.assertFalse((self.root / "changed-model").exists())

    def test_prepare_fallback_without_dir_fd_copies_files_and_refuses_swapped_symlink(self):
        # Simulate Windows: no descriptor walk and no no-follow open flag.
        flags = {name: getattr(os, name) for name in ("O_NOFOLLOW", "O_DIRECTORY") if hasattr(os, name)}
        try:
            for name in flags:
                delattr(os, name)
            with patch.object(os, "supports_dir_fd", set()):
                page = self.prepare("review", self.review(), "fallback")
                self.assertEqual((page / "worker.js").read_bytes(), (self.bundle / "worker.js").read_bytes())

                self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
                self.save_bundle()
                source = self.bundle / "worker.js"
                outside = self.root / "private.js"
                outside.write_text("private")
                opened = os.open
                swapped = False

                def swap_on_open(path, *args, **kwargs):
                    nonlocal swapped
                    if path == source and (self.root / "fallback-symlink").exists() and not swapped:
                        source.unlink()
                        source.symlink_to(outside)
                        swapped = True
                    return opened(path, *args, **kwargs)

                with patch.object(os, "open", side_effect=swap_on_open):
                    with contextlib.chdir(self.root), self.assertRaisesRegex(ValueError, "regular bundle file"):
                        self.module.prepare(
                            "review",
                            self.run,
                            self.bundle,
                            self.data,
                            self.root / "fallback-symlink",
                            model_folder=self.model_folder,
                        )
                self.assertTrue(swapped)
                self.assertFalse((self.root / "fallback-symlink").exists())
        finally:
            for name, value in flags.items():
                setattr(os, name, value)

    def test_prepare_refuses_runtime_symlink_after_bundle_validation(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        checked_load = self.module.load_bundle
        outside = self.root / "private.js"
        outside.write_text("private")

        def change_after_validation(*args):
            checked = checked_load(*args)
            source = self.bundle / "worker.js"
            source.unlink()
            source.symlink_to(outside)
            return checked

        with patch.object(self.module, "load_bundle", side_effect=change_after_validation):
            with contextlib.chdir(self.root), self.assertRaisesRegex(ValueError, "regular bundle file"):
                self.module.prepare(
                    "review",
                    self.run,
                    self.bundle,
                    self.data,
                    self.root / "changed-runtime",
                    model_folder=self.model_folder,
                )
        self.assertFalse((self.root / "changed-runtime").exists())

    def test_prepare_refuses_runtime_swapped_after_pre_copy_check(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        self.save_bundle()
        source = self.bundle / "worker.js"
        outside = self.root / "private.js"
        outside.write_text("private")
        resolve = Path.resolve
        swapped = False

        def swap_after_check(path, *args, **kwargs):
            nonlocal swapped
            result = resolve(path, *args, **kwargs)
            if path == source and (self.root / "swapped-runtime").exists() and not swapped:
                source.unlink()
                source.symlink_to(outside)
                swapped = True
            return result

        with patch.object(Path, "resolve", swap_after_check):
            with contextlib.chdir(self.root), self.assertRaisesRegex(ValueError, "regular bundle file"):
                self.module.prepare(
                    "review",
                    self.run,
                    self.bundle,
                    self.data,
                    self.root / "swapped-runtime",
                    model_folder=self.model_folder,
                )
        self.assertTrue(swapped)
        self.assertFalse((self.root / "swapped-runtime").exists())

    def test_prepare_rejects_bundle_for_different_model(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        self.save_bundle()
        descriptor = json.loads((self.bundle / "bundle.json").read_text())
        descriptor["model"]["fingerprint"] = "b" * 64
        (self.bundle / "bundle.json").write_text(json.dumps(descriptor))
        with self.assertRaisesRegex(ValueError, "fingerprint"):
            self.module.prepare(
                "review", self.run, self.bundle, self.data, self.root / "wrong", model_folder=self.model_folder
            )
        self.assertFalse((self.root / "wrong").exists())

    def test_prepare_refuses_same_or_symlink_destination(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        link = self.root / "link"
        link.symlink_to(self.root / "new", target_is_directory=True)
        with contextlib.chdir(self.root):
            for destination in (self.bundle, link):
                with self.subTest(destination=destination), self.assertRaisesRegex(ValueError, "new directory"):
                    self.module.prepare(
                        "review", self.run, self.bundle, self.data, destination, model_folder=self.model_folder
                    )
        self.assertFalse((self.root / "new").exists())

    def test_prepare_refuses_invalid_run_despite_valid_bundle(self):
        self.run.write_text(json.dumps({"error": "analysis failed"}))
        with self.assertRaisesRegex(ValueError, "successful|ok"):
            self.prepare("review", self.review(), "invalid-run")
        self.assertFalse((self.root / "invalid-run").exists())

    def test_prepare_requires_brief_and_native_evidence(self):
        with self.assertRaisesRegex(ValueError, "Write your guess of the user's aim from their request"):
            self.prepare("review", self.review(brief=None), "missing-brief")
        with self.assertRaisesRegex(ValueError, "must be shown"):
            self.prepare(
                "review",
                self.review(
                    diff={"name": "invented"},
                    parts={"before": "bodyB", "after": "bodyB"},
                    sweep={"checks": ["changes", "walls", "holes"], "reach": 1, "entries": []},
                ),
                "missing-native",
            )
        self.assertFalse((self.root / "missing-brief").exists())
        self.assertFalse((self.root / "missing-native").exists())

    def test_prepare_rejects_legacy_export_input(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        with self.assertRaisesRegex(
            ValueError,
            "prepare takes a golf bundle; run golf bundle --out <new-folder> and pass that folder instead of export.json",
        ):
            with contextlib.chdir(self.root):
                self.module.prepare(
                    "review", self.run, self.export, self.data, self.root / "legacy", model_folder=self.model_folder
                )
        self.assertFalse((self.root / "legacy").exists())

    def test_assembly_lists_nested_model_paths(self):
        model = "models/1.golf-transfer.b64.txt"
        source = self.root / "encoded.txt"
        source.write_text("ZXhwb3J0")
        data = self.review()
        data["brief"] = BRIEF
        page = self.root / "nested"
        self.module.assemble(
            "review",
            {"version": 1},
            data,
            self.data,
            page,
            model,
            {model: source, **{name: self.root / "runtime" / name for name in NAMES}},
            {"schema": 2, "model": {"path": model, "fingerprint": FINGERPRINT}},
        )
        self.assertEqual((page / model).read_text(), "ZXhwb3J0")
        self.assertEqual(json.loads((page / "bundle.json").read_text())["model"]["path"], model)
        page_data = json.loads((page / "review.json").read_text())
        self.assertEqual((page_data["model"], page_data["downloads"]["before"]), (model, "before.step.txt"))
        self.assertEqual((page / "before.step.txt").read_text(), "STEP data")
        self.assertEqual(json.loads((page / "seed.json").read_text())[0]["path"], "reviews/test")
        publish = json.loads((page / "publish.json").read_text())
        self.assertEqual(set(publish), {"entry", "files", "capabilities", "seed"})
        self.assertEqual(publish["entry"], "artifact.html")
        self.assertEqual(publish["seed"], "seed.json")
        self.assertEqual(publish["capabilities"]["db"]["rules"][0]["path"], "reviews")
        self.assertIn(model, publish["files"])
        self.assertIn("bundle.json", publish["files"])
        self.assertIn("before.step.txt", publish["files"])
        self.assertEqual(publish["files"], sorted(set(publish["files"])))
        for excluded in ["artifact.html", "index.html", "seed.json", "publish.json", "agent-context.json"]:
            self.assertNotIn(excluded, publish["files"])
        self.assertFalse(any(name.startswith("agent-context/") for name in publish["files"]))

    def test_a_review_page_holds_its_runtime_data_and_publishing_files(self):
        page = self.prepare("review", self.review(), "page")
        self.assertEqual((page / "golf_js_wasm.js").read_text(), "golf_js_wasm.js")
        self.assertEqual((page / "review.js").read_text(), "review.js")
        self.assertEqual((page / "page.js").read_text(), "page.js")
        self.assertEqual((page / "before.step.txt").read_text(), "STEP data")
        self.assertEqual(
            (page / "models/1.golf-transfer.b64.txt").read_bytes(),
            (self.bundle / "models/1.golf-transfer.b64.txt").read_bytes(),
        )
        data = json.loads((page / "review.json").read_text())
        self.assertEqual((data["fingerprint"], data["downloads"]["before"]), (FINGERPRINT, "before.step.txt"))
        fragment = (page / "artifact.html").read_text()
        self.assertNotIn("<!doctype", fragment)
        self.assertNotIn("<html", fragment)
        self.assertIn("<title>Plate &lt;A&gt;</title>", fragment)
        self.assertIn("<style>:root {--paper: white;}</style>", fragment)
        publish = json.loads((page / "publish.json").read_text())
        self.assertEqual(publish["entry"], "artifact.html")
        self.assertNotIn("sample", publish["capabilities"])
        self.assertEqual(
            publish["capabilities"]["db"]["rules"], [{"path": "reviews", "read": "view", "write": "owner"}]
        )
        self.assertIn("before.step.txt", publish["files"])
        self.assertNotIn("seed.json", publish["files"])
        seed = json.loads((page / "seed.json").read_text())
        self.assertEqual(seed[0]["path"], "reviews/test")
        self.assertEqual(seed[0]["data"]["context"]["chunks"], len(seed) - 1)
        with self.assertRaises(FileExistsError):
            self.prepare("review", self.review(), "page")

    def test_document_entry_uses_the_same_files_and_capabilities(self):
        spin = {
            "id": "spin-test",
            "pool": [{"id": "q", "kind": "question", "part": "bodyB", "sentence": "Is this strong enough?"}],
        }
        # Use the actual HTML templates and page script, not only the small test fixtures.
        skill = self.root / "skill"
        for workflow in ["review", "spin"]:
            shutil.copyfile(os.environ[f"GOLF_EXAMPLE_{workflow.upper()}_HTML"], skill / workflow / "index.html")
        shutil.copyfile(os.environ["GOLF_EXAMPLE_PAGE_JS"], skill / "shared/page.js")
        for workflow, data in [("review", self.review()), ("spin", spin)]:
            with self.subTest(workflow=workflow):
                fragment = self.prepare(workflow, data, f"{workflow}-fragment")
                document = self.prepare(workflow, data, f"{workflow}-document", entry="document")
                plain = json.loads((fragment / "publish.json").read_text())
                full = json.loads((document / "publish.json").read_text())
                self.assertEqual(plain["entry"], "artifact.html")
                self.assertEqual(full["entry"], "index.html")
                self.assertEqual(
                    {k: v for k, v in plain.items() if k != "entry"},
                    {k: v for k, v in full.items() if k != "entry"},
                )
                self.assertEqual((fragment / "seed.json").read_bytes(), (document / "seed.json").read_bytes())
                self.assertFalse((fragment / "artifact.html").read_text().startswith("<!DOCTYPE html>"))
                for name in full["files"]:
                    self.assertEqual((fragment / name).read_bytes(), (document / name).read_bytes(), name)
                html = (document / "index.html").read_text()
                self.assertTrue(html.startswith("<!DOCTYPE html>"))
                self.assertIn('<html lang="en">', html)
                self.assertIn("<head>", html)
                self.assertIn("<body>", html)
                self.assertIn(f"await import('./{workflow}.js')", html)
                self.assertIn("await import('./page.js')", html)
                self.assertIn(f"fetch('./{workflow}.json')", html)
                for css in ["style.css", "layout.css"]:
                    self.assertIn(f'href="{css}"', html)
                    self.assertIn(css, full["files"])
                self.assertIn("globalThis.claude", (document / "page.js").read_text())
                for entry_file in ["index.html", "artifact.html"]:
                    self.assertEqual((fragment / entry_file).read_bytes(), (document / entry_file).read_bytes())

    def test_unknown_entry_is_refused_before_writing(self):
        with self.assertRaisesRegex(ValueError, "Entry is fragment or document"):
            self.prepare("review", self.review(), "bad-entry", entry="invalid")
        self.assertFalse((self.root / "bad-entry").exists())

    def test_document_entry_cli(self):
        self.data.write_text(json.dumps({"brief": BRIEF, **self.review()}))
        self.save_bundle()
        skill = self.root / "skill"
        preparer = Path(os.environ["GOLF_EXAMPLE_PREPARE"])
        for name in ["prepare.py", "bundle.py"]:
            shutil.copyfile(preparer.parent / name, skill / name)
        shutil.copyfile(os.environ["GOLF_RUNTIME_INVENTORY"], skill / "runtime-files.txt")
        shutil.copyfile(os.environ["GOLF_EXAMPLE_REVIEW_HTML"], skill / "review/index.html")
        golf = self.root / "golf"
        golf.write_text(
            f"#!{sys.executable}\n"
            "import json, sys\n"
            "from pathlib import Path\n"
            f"assert sys.argv[1:5] == ['export', 'transfer', '--model', {str(self.model_folder.resolve())!r}]\n"
            "assert sys.argv[5] == '--out'\n"
            "Path(sys.argv[6]).write_bytes(b'saved transfer')\n"
            f"print(json.dumps({{'fingerprint': {FINGERPRINT!r}}}))\n"
        )
        golf.chmod(0o755)
        subprocess.run(
            [
                sys.executable,
                str(skill / "prepare.py"),
                "review",
                str(self.run),
                "--model",
                str(self.model_folder),
                str(self.bundle),
                str(self.data),
                str(self.root / "cli-document"),
                "--entry",
                "document",
            ],
            cwd=self.root,
            env={**os.environ, "PATH": os.pathsep.join((str(self.root), os.environ.get("PATH", "")))},
            check=True,
        )
        publish = json.loads((self.root / "cli-document/publish.json").read_text())
        self.assertEqual(publish["entry"], "index.html")

    def test_the_evidence_is_split_into_documents_that_each_fit_and_join_back(self):
        large = {
            "parts": [{"name": f"part-{i}", "faces": list(range(50))} for i in range(300)],
            "output": '\x00"\\😀' * 10000,
        }
        self.write_run(**large)
        page = self.prepare("review", self.review(), "page")
        manifest = json.loads((page / "agent-context.json").read_text())
        chunks = sorted((page / "agent-context").glob("*.json"))
        self.assertEqual(manifest["context"]["collection"], "reviews/test/context")
        self.assertEqual(manifest["context"]["chunks"], len(chunks))
        seed = json.loads((page / "seed.json").read_text())
        for entry in seed:
            self.assertLessEqual(len(json.dumps(entry["data"], ensure_ascii=False).encode()), 7 * 1024)
        restored = json.loads("".join(entry["data"]["text"] for entry in seed[1:]))
        self.assertEqual(restored["run"]["parts"], large["parts"])
        self.assertEqual(restored["run"]["output"], large["output"])
        self.assertEqual((restored["title"], restored["workflow"]), ("Plate <A>", "review"))
        whole = len(json.dumps(restored, ensure_ascii=False, separators=(",", ":")).encode())
        self.assertLess(len(chunks), whole // 2048, "documents are filled, not cut at a fixed small size")

    def test_a_review_keeps_eight_opening_questions_and_complete_findings(self):
        questions = [{"id": str(i), "part": "bodyB"} for i in range(9)]
        self.prepare("review", self.review(questions=questions[:8]), "eight")
        with self.assertRaisesRegex(ValueError, "at most eight"):
            self.prepare("review", self.review(questions=questions), "nine")
        self.assertFalse((self.root / "nine").exists())
        with self.assertRaisesRegex(ValueError, "tier"):
            self.prepare("review", self.review(findings=[{"id": "f", "tier": "stop", "part": "bodyB"}]), "no-settle")
        with self.assertRaisesRegex(ValueError, "needs the `part`"):
            self.prepare("review", self.review(questions=[{"id": "q"}]), "no-part")

    def test_review_choices_replace_typed_answers(self):
        question = {
            "id": "carried",
            "part": "bodyB",
            "text": "Is it still used?",
            "choices": ["Still used", "Recut", "Removed"],
        }
        page = self.prepare("review", self.review(questions=[question]), "carried-choice")
        self.assertEqual(json.loads((page / "review.json").read_text())["questions"][0]["choices"], question["choices"])
        with self.assertRaisesRegex(ValueError, 'in place of a text answer; drop "input"'):
            self.prepare("review", self.review(questions=[{**question, "input": "text"}]), "mixed-input")
        with self.assertRaisesRegex(ValueError, "choices"):
            self.prepare(
                "review", self.review(questions=[{**question, "choices": ["Recut", "Recut"]}]), "duplicate-choice"
            )

    def test_a_diff_takes_its_regions_from_the_run_and_the_exact_volume_change(self):
        sweep = {"checks": ["changes", "walls", "holes"], "reach": 10.0, "entries": [], "notes": []}
        data = self.review(diff={"name": "delta"}, parts={"before": "bodyA", "after": "bodyB"}, sweep=sweep)
        with self.assertRaisesRegex(ValueError, "missing: bodyA$"):
            self.prepare("review", data, "unexported-parts")
        self.parts = ["bodyA", "bodyB"]
        with self.assertRaisesRegex(ValueError, "must be shown"):
            self.prepare("review", data, "invented-diff")
        native = {
            "name": "delta",
            "method": "mesh",
            "fallback": "exact failed",
            "totals": {"common": 0.0, "removed": 30.5, "added": 4.5, "net": -26.0},
            "deviation": 0.05,
            "ignored": 3,
            "summary": "no numeric measurements in this summary",
            "parts": ["delta/removed[0]", "delta/removed[1]", "delta/added[0]"],
        }
        parts = [
            {"name": "bodyA", "metrics": {"volume": 100.0}},
            {"name": "bodyB", "metrics": {"volume": 80.0}},
        ]
        self.write_run(diffs=[native], parts=parts)
        with self.assertRaisesRegex(ValueError, "Bundle needs every diff region"):
            self.prepare("review", data, "missing-regions")
        self.parts = ["bodyA", "bodyB", *native["parts"]]
        # A sweep that leaves out a region of the run's diff with volume is from another run.
        self.write_run(diffs=[native], parts=[*parts, {"name": "delta/added[0]", "metrics": {"volume": 4.5}}])
        with self.assertRaisesRegex(ValueError, r"leaves out delta/added\[0\]"):
            self.prepare("review", data, "stale-sweep")
        # Another diff the run shows, such as one for context, is not the sweep's.
        other = {**native, "name": "context", "parts": ["context/added[0]"]}
        self.write_run(diffs=[native, other], parts=[*parts, {"name": "context/added[0]", "metrics": {"volume": 1.0}}])
        self.parts = ["bodyA", "bodyB", *native["parts"], "context/added[0]"]
        self.prepare("review", data, "two-diffs")
        self.write_run(diffs=[native], parts=parts)
        page = self.prepare("review", data, "diff")
        diff = json.loads((page / "review.json").read_text())["diff"]
        self.assertEqual(diff["regions"]["removed"], native["parts"][:2])
        self.assertEqual((diff["method"], diff["fallback"]), ("mesh", "exact failed"))
        self.assertEqual(diff["volumes"], {"before": 100.0, "after": 80.0, "net": -20.0})
        self.assertEqual(diff["totals"], native["totals"])
        self.assertEqual(diff["meshNet"], -26.0)
        self.assertEqual((diff["deviation"], diff["ignored"]), (0.05, 3))

    def test_each_sweep_entry_is_raised_or_noted_and_each_check_leads_the_coverage(self):
        self.parts = ["bodyA", "bodyB", "foam", "delta/removed[0]", "clash-foam[0]"]
        self.write_run(
            diffs=[{"name": "delta", "parts": ["delta/removed[0]"]}],
            clashes=[{"name": "clash-foam", "parts": ["clash-foam[0]"], "volume": 2.0, "uncertainty": 0.0}],
        )
        entries = [
            {
                "id": ["region", "delta/removed[0]"],
                "check": "changes",
                "what": "1 removed region",
                "regions": ["delta/removed[0]"],
                "faces": {"bodyA": ["Face(1v1)"], "bodyB": ["Face(2v1)"]},
                "wall": [0.5, "Face(2v1)", "Face(9v1)"],
            },
            {
                "id": ["face", "bodyB", "Face(3v1)"],
                "check": "changes",
                "what": "1 reshaped face",
                "regions": [],
                "faces": {"bodyA": [], "bodyB": ["Face(3v1)"]},
                "wall": [1.25, "Face(3v1)", "Face(8v1)"],
            },
            {
                "id": ["bore", "bodyB", "Face(4v1)"],
                "check": "holes",
                "what": "added bore",
                "faces": {"bodyB": ["Face(4v1)"]},
            },
            {
                "id": ["contact", "bodyB", "foam"],
                "check": "contacts",
                "what": "overlap between bodyB and foam, new",
                "between": ["bodyB", "foam"],
                "clash": "clash-foam",
                "after": {"volume": 2.0, "uncertainty": 0.0},
            },
        ]
        sweep = {
            "checks": ["changes", "walls", "holes", "contacts"],
            "reach": 10.0,
            "bores": 3,
            "parts": ["bodyB", "foam"],
            "entries": entries,
            "notes": [],
        }
        with self.assertRaisesRegex(ValueError, "Keep the starter's sweep"):
            self.prepare("review", self.review(sweep={}), "no-sweep")
        with self.assertRaisesRegex(ValueError, "Raise each sweep entry") as refused:
            self.prepare("review", self.review(sweep=sweep), "unraised")
        self.assertTrue(
            str(refused.exception).endswith(
                '["region", "delta/removed[0]"] (1 removed region); ["face", "bodyB", "Face(3v1)"] (1 reshaped face); '
                '["bore", "bodyB", "Face(4v1)"] (added bore); ["contact", "bodyB", "foam"] (overlap between bodyB and foam, new)'
            )
        )
        with self.assertRaisesRegex(ValueError, "names entries the sweep does not have") as refused:
            self.prepare(
                "review",
                self.review(sweep={**sweep, "notes": [{"entries": [["face", "bodyB", "Face(5v1)"]], "note": "x"}]}),
                "unknown",
            )
        self.assertIn('["face", "bodyB", "Face(5v1)"]', str(refused.exception))
        with self.assertRaisesRegex(ValueError, "Each of sweep.notes"):
            self.prepare(
                "review",
                self.review(sweep={**sweep, "notes": [{"entries": [["contact", "bodyB", "foam"]]}]}),
                "no-note",
            )
        finding = {"tier": "mention", "settle": "Is it meant?", "part": "bodyB"}
        findings = [
            {
                **finding,
                "id": "wall",
                "visual": {"kind": "measure", "faces": ["Face(2v1)", "Face(9v1)"], "field": "minimumDistance"},
            },
            {
                **finding,
                "id": "bore",
                "visual": {
                    "kind": "axis",
                    "axes": [{"from": [0, 0, 0], "to": [0, 0, 1], "label": "drill exit"}],
                    "measure": {"faces": ["Face(4v1)"], "field": "radius"},
                },
            },
            {**finding, "id": "foam", "visual": {"kind": "volume", "regions": ["clash-foam[0]"]}},
        ]
        notes = [{"entries": [["face", "bodyB", "Face(3v1)"]], "note": "Only its trim moved with the removed region."}]
        page = self.prepare(
            "review",
            self.review(
                findings=findings,
                sweep={**sweep, "notes": notes},
                labels={"before": "2023", "after": "Rev 008"},
                coverage={"checked": ["STEP import"], "notChecked": ["Loads"]},
            ),
            "raised",
        )
        coverage = json.loads((page / "review.json").read_text())["coverage"]
        self.assertEqual(
            coverage,
            {
                "checked": [
                    "Every change: 1 diff region and 1 group of changed faces on none",
                    "Walls within 10 mm of each change on Rev 008: thinnest 0.5 mm",
                    "Bores by axis, radius and length: 3 on Rev 008, 1 changed",
                    "Overlaps between every pair of the 2 parts, in each revision: 1 found",
                    "STEP import",
                ],
                "notChecked": ["Loads"],
            },
        )
        alone = {**sweep, "checks": ["changes", "walls", "holes"], "entries": entries[:3], "parts": ["bodyB"]}
        page = self.prepare("review", self.review(findings=findings[:2], sweep={**alone, "notes": notes}), "alone")
        coverage = json.loads((page / "review.json").read_text())["coverage"]
        self.assertEqual(coverage["notChecked"], ["Overlaps with other parts: the file has no other part"])

    def test_an_assembly_sweep_raises_overlaps_of_other_parts_and_lists_carried_and_reshaped_parts(self):
        self.parts = ["bodyB", "cap", "shaft", "foam (Rev A, carried)", "clash-cap-shaft[0]"]
        between = {"id": ["contact", "cap", "shaft"], "check": "contacts", "what": "overlap between cap and shaft"}
        entry = {
            **between,
            "between": ["cap", "shaft"],
            "clash": "clash-cap-shaft",
            "after": {"volume": 2.0, "uncertainty": 0.0},
        }
        self.write_run(
            clashes=[{"name": "clash-cap-shaft", "parts": ["clash-cap-shaft[0]"], "volume": 2.0, "uncertainty": 0.0}]
        )
        sweep = {
            "checks": ["changes", "walls", "holes", "contacts"],
            "reach": 10.0,
            "revisions": 1,
            "bores": 2,
            "parts": ["bodyB", "cap", "shaft", "foam (Rev A, carried)"],
            "carried": ["foam (Rev A, carried)"],
            "notChecked": ["cap"],
            "entries": [
                entry,
                {
                    "id": ["wall", "cap"],
                    "check": "walls",
                    "what": "thinnest wall of cap",
                    "wall": [1.5, "Face(1v1)", "Face(2v1)"],
                    "faces": {"cap": ["Face(1v1)", "Face(2v1)"]},
                },
            ],
            "notes": [{"entries": [["wall", "cap"]], "note": "A cap this thin is usual."}],
        }
        about = {"id": "q", "kind": "feature", "text": "Is it meant?", "faces": []}
        # An item about the part under review alone does not raise an overlap between two others.
        with self.assertRaisesRegex(ValueError, "overlap between cap and shaft"):
            self.prepare("review", self.review(questions=[{**about, "part": "bodyB"}], sweep=sweep), "unraised")
        for question in [
            {**about, "part": "shaft"},
            {
                **about,
                "part": "bodyB",
                "visual": {"kind": "clash", "name": "clash-cap-shaft", "between": ["shaft", "cap"]},
            },
        ]:
            page = self.prepare("review", self.review(questions=[question], sweep=sweep), f"raised-{question['part']}")
        coverage = json.loads((page / "review.json").read_text())["coverage"]
        self.assertEqual(
            coverage,
            {
                "checked": [
                    "Every change: none, Rev B reviewed as it stands",
                    "Walls of every part up to 10 mm: thinnest 1.5 mm",
                    "Bores by axis and radius: 2 across every part",
                    "Overlaps between every pair of the 4 parts: 1 found; carried forward: foam (Rev A, carried)",
                ],
                "notChecked": ["Changes to the other matched parts, which are not diffed: cap"],
            },
        )

    def test_a_spin_checks_its_pool_and_asks_for_sample(self):
        item = {"id": "function", "kind": "question", "sentence": "What does it do?", "part": "bodyB"}
        spin = {"id": "spin", "title": "Spin", "pool": [item]}
        page = self.prepare("spin", spin, "spin")
        self.assertEqual((page / "spin.js").read_text(), "spin.js")
        self.assertTrue((page / "spin.json").is_file())
        self.assertEqual(json.loads((page / "publish.json").read_text())["capabilities"]["sample"], {})
        for sentence in [
            "What does it do",
            "Is the wall 1.25 mm?",
            "What?\nWhy?",
            "Good, that matches my read. What does it do?",
            "No problem, what does it do?",
        ]:
            with self.assertRaisesRegex(ValueError, "no digits"):
                self.prepare("spin", {**spin, "pool": [{**item, "sentence": sentence}]}, "bad")
        for visual in [
            {"kind": "spin"},
            {"kind": "edge", "label": "lip", "paths": [[[0, 0, 0]]]},
            {"kind": "axis", "axes": [{"from": [0, 0, 0], "label": "drill"}]},
            {"kind": "edge", "label": "lip", "paths": [[[0, 0, 0], [1, 0, 0]]], "measure": {"faces": []}},
            {"kind": "clash", "between": ["block"]},
            {"kind": "volume", "regions": []},
        ]:
            with self.assertRaisesRegex(ValueError, "visual"):
                self.prepare("spin", {**spin, "pool": [{**item, "visual": visual}]}, "bad-visual")
        many = {**item, "faces": [f"Face({i}v1)" for i in range(11)]}
        with contextlib.redirect_stderr(io.StringIO()) as warned:
            self.prepare("spin", {**spin, "pool": [many]}, "many-faces")
        self.assertIn("lights 11 faces", warned.getvalue())
        # The brief can be inferred from the request; a page without it is refused.
        for brief in [
            None,
            {"read": "Both", "said": ""},
            {"read": "Everything", "said": "x"},
            {**BRIEF, "answers": [{}]},
            {**BRIEF, "answers": None},
            {**BRIEF, "said": None},
            {**BRIEF, "said": 42},
            {**BRIEF, "answers": [{"question": 42, "answer": "yes"}]},
            {**BRIEF, "answers": [{"question": "Material?", "answer": {"steel": True}}]},
        ]:
            with self.assertRaisesRegex(ValueError, "Write your guess of the user's aim from their request"):
                self.prepare("spin", {**spin, "brief": brief}, "no-brief")
        with self.assertRaisesRegex(ValueError, "No pool item is for the DFMA read"):
            self.prepare(
                "spin",
                {**spin, "brief": {**BRIEF, "read": "DFMA"}, "pool": [{**item, "reads": ["Mechanical"]}]},
                "no-items",
            )
        for invalid_id in ["a b", "", 42, None, {"id": "one"}]:
            with self.subTest(id=invalid_id), self.assertRaisesRegex(ValueError, "Pool ids are letters, digits"):
                self.prepare("spin", {**spin, "pool": [{**item, "id": invalid_id}]}, "bad-id")
        raised = {**spin, "threads": [{"item": "function", "text": "The run found this first."}]}
        seed = json.loads((self.prepare("spin", raised, "raised") / "seed.json").read_text())
        thread = next(w for w in seed if w["path"] == "threads/agent-spin-function")
        first = next(w for w in seed if w["path"] == "threads/agent-spin-function/entries/001")
        self.assertEqual((thread["data"]["kind"], thread["data"]["item"]), ("agent", "function"))
        self.assertEqual((first["data"]["by"], first["data"]["text"]), ("claude", "The run found this first."))
        with self.assertRaisesRegex(ValueError, "names a pool item"):
            self.prepare("spin", {**spin, "threads": [{"item": "missing", "text": "x"}]}, "bad-thread")
        self.prepare("spin", {**spin, "labels": {"before": "2023", "after": "Rev 008"}}, "labels")
        for labels in [{"before": ""}, {"first": "A"}, {"after": "a name far longer than any revision label"}]:
            with self.assertRaisesRegex(ValueError, "labels"):
                self.prepare("spin", {**spin, "labels": labels}, "bad-labels")

    def test_a_clash_visual_needs_its_parts_and_regions_in_the_bundle(self):
        clash = {"kind": "clash", "name": "clash", "between": ["bodyB", "foam"]}
        item = {
            "id": "f",
            "kind": "finding",
            "sentence": "Does the foam fit?",
            "part": "bodyB",
            "visual": clash,
        }
        spin = {"id": "spin", "title": "Spin", "pool": [item]}
        self.parts = ["bodyB"]
        with self.assertRaisesRegex(ValueError, "missing: foam"):
            self.prepare("spin", spin, "unexported-foam")
        self.parts = ["bodyB", "foam"]
        with self.assertRaisesRegex(ValueError, "Bundle needs the clash clash"):
            self.prepare("spin", spin, "unexported-clash")
        self.parts = ["bodyB", "foam", "clash[0]"]
        with self.assertRaisesRegex(ValueError, "must be shown by this golf run"):
            self.prepare("spin", spin, "forged-clash")
        shown = [{"name": "clash", "method": "exact", "volume": 2.0, "uncertainty": 0.0, "parts": ["clash[0]"]}]
        self.write_run(clashes=shown)
        page = self.prepare("spin", spin, "clash")
        self.assertEqual(json.loads((page / "spin.json").read_text())["clashes"], shown)
        whole = {**item, "id": "v", "visual": {"kind": "volume", "regions": ["clash[1]"]}}
        with self.assertRaisesRegex(ValueError, "missing: clash\\[1\\]"):
            self.prepare("spin", {**spin, "pool": [item, whole]}, "unexported-volume")

    def test_sweep_rejects_invented_ids_checks_regions_and_measurements(self):
        entry = {
            "id": ["contact", "bodyB", "foam"],
            "check": "contacts",
            "what": "overlap",
            "between": ["bodyB", "foam"],
            "clash": "clash",
            "after": {"volume": 2.0, "uncertainty": 0.0},
        }
        sweep = {
            "checks": ["changes", "walls", "holes", "contacts"],
            "reach": 10,
            "parts": ["bodyB", "foam"],
            "entries": [entry],
        }
        native = {"clashes": [{"name": "clash", "parts": ["clash[0]"], "volume": 2.0, "uncertainty": 0.0}]}
        cases = [
            ({"id": "contact/bodyB/foam"}, "ids are tuples"),
            ({"id": ["invented", "foam"]}, "ids are tuples"),
            ({"check": "invented"}, "inconsistent sweep check"),
            ({"between": ["foam", "bodyB"]}, "distinct parts in order"),
            ({"regions": ["delta/added[999]"]}, "regions must be shown"),
            ({"clash": "invented"}, "clash must be shown"),
            ({"after": {"volume": 3.0, "uncertainty": 0.0}}, "measurements must match"),
            ({"clash": None}, "later overlap must name"),
            ({"after": None}, "earlier or later overlap"),
        ]
        for change, message in cases:
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, message):
                self.module.check_sweep({"sweep": {**sweep, "entries": [{**entry, **change}]}}, native)
        with self.assertRaisesRegex(ValueError, "ids must be unique"):
            self.module.check_sweep({"sweep": {**sweep, "entries": [entry, entry]}}, native)
        with self.assertRaisesRegex(ValueError, "checks must be unique"):
            self.module.check_sweep({"sweep": {**sweep, "checks": [*sweep["checks"], "contacts"]}}, native)
        forged = {
            "id": ["wall", "invented"],
            "check": "walls",
            "what": "thin wall",
            "faces": {"invented": ["Face(1v1)"]},
        }
        with self.assertRaisesRegex(ValueError, "missing: invented"):
            self.prepare("review", self.review(sweep={**sweep, "parts": ["bodyB"], "entries": [forged]}), "forged-part")

    def test_a_bundle_from_another_run_or_without_the_runtime_is_refused(self):
        (self.bundle / "worker.js").unlink()
        with self.assertRaisesRegex(ValueError, "worker.js"):
            self.prepare("review", self.review(), "incomplete")
        self.assertFalse((self.root / "incomplete").exists())
        (self.bundle / "worker.js").write_text("worker")
        self.run.write_text(json.dumps({"inputs": {"model": "b" * 64}, "result": {"evidence": {}}}))
        with self.assertRaisesRegex(ValueError, "fingerprint"):
            self.prepare("review", self.review(), "wrong-model")
        self.assertFalse((self.root / "wrong-model").exists())
