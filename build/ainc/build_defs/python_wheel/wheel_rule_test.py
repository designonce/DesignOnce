# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from email import policy
from email.parser import BytesParser
import os
from pathlib import Path
import unittest
import zipfile


class BinaryWheelsRuleTest(unittest.TestCase):
    def test_directories_and_single_wheel_subtargets(self):
        launcher = "design_once-1.0.0-py3-none-any.whl"
        split = {
            "LINUX": "design_once_linux_x86_64_gnu-1.0.0-py3-none-manylinux_2_34_x86_64.whl",
            "WINDOWS": "design_once_win32_x64_msvc-1.0.0-py3-none-win_amd64.whl",
        }
        single = {
            "SINGLE_LINUX": "design_once-1.0.0-cp311-abi3-manylinux_2_34_x86_64.whl",
            "SINGLE_WINDOWS": "design_once-1.0.0-cp311-abi3-win_amd64.whl",
        }
        backup = {launcher, *split.values()}
        combined = backup | set(single.values())
        for key, expected in {
            "ALL": combined,
            "GENERIC": backup,
            "GENERIC_PYPI": backup,
            "PUBLISH": combined,
            "SPLIT": backup,
            "SERVE": backup,
            "SINGLE": set(single.values()),
            "PYPI": set(single.values()),
        }.items():
            self.assertEqual({path.name for path in Path(os.environ[key]).iterdir()}, expected, key)
        for key, name in {"LAUNCHER": launcher, **split, **single}.items():
            path = Path(os.environ[key])
            self.assertEqual(path.name, name)
            self.assertEqual(path.read_bytes(), (Path(os.environ["ALL"]) / name).read_bytes())
        for name in single.values():
            self.assertEqual(
                (Path(os.environ["SINGLE"]) / name).read_bytes(), (Path(os.environ["PYPI"]) / name).read_bytes()
            )
        for name in split.values():
            self.assertEqual(
                (Path(os.environ["SPLIT"]) / name).read_bytes(), (Path(os.environ["SERVE"]) / name).read_bytes()
            )

    def test_pypi_description_and_links(self):
        for path in Path(os.environ["PYPI"]).glob("*.whl"):
            with zipfile.ZipFile(path) as archive:
                metadata = BytesParser(policy=policy.default).parsebytes(
                    archive.read("design_once-1.0.0.dist-info/METADATA")
                )
                self.assertEqual(metadata["Description-Content-Type"], "text/markdown")
                self.assertEqual(metadata.get_payload(), "# Golf\n")
                self.assertEqual(metadata["Project-URL"], "Homepage, https://example.org/golf/")

    def test_linked_layouts_match_the_standalone_wheels(self):
        for key in ("ALL", "SPLIT", "PYPI", "SERVE"):
            copied = Path(os.environ[key])
            linked = Path(os.environ["LINKED_" + key])
            self.assertEqual({p.name for p in linked.iterdir()}, {p.name for p in copied.iterdir()})
            for wheel in linked.iterdir():
                self.assertTrue(wheel.is_symlink(), wheel)
                self.assertFalse((copied / wheel.name).is_symlink(), wheel.name)
                self.assertEqual(wheel.read_bytes(), (copied / wheel.name).read_bytes())

    def test_licence_files_and_metadata(self):
        # The launcher holds no third-party code; the wheels with the executable do.
        for name, third_party in [
            ("design_once-1.0.0-py3-none-any.whl", False),
            ("design_once_linux_x86_64_gnu-1.0.0-py3-none-manylinux_2_34_x86_64.whl", True),
            ("design_once-1.0.0-cp311-abi3-win_amd64.whl", True),
        ]:
            with zipfile.ZipFile(Path(os.environ["ALL"]) / name) as archive:
                dist_info = next(n for n in archive.namelist() if n.endswith(".dist-info/METADATA")).rsplit("/", 1)[0]
                metadata = BytesParser(policy=policy.default).parsebytes(archive.read(f"{dist_info}/METADATA"))
                expected = ["LICENSE-MIT"] + (["THIRD_PARTY_LICENSES.txt"] if third_party else [])
                self.assertEqual(metadata["Metadata-Version"], "2.4", name)
                self.assertEqual(metadata["License-Expression"], "MIT OR Apache-2.0", name)
                self.assertEqual(metadata.get_all("License-File"), expected, name)
                licences = sorted(
                    n.rsplit("/", 1)[1] for n in archive.namelist() if n.startswith(f"{dist_info}/licenses/")
                )
                self.assertEqual(licences, expected, name)

    def test_single_project_is_off_by_default(self):
        split = Path(os.environ["SPLIT"])
        for path in Path(os.environ["GENERIC"]).iterdir():
            self.assertEqual(path.read_bytes(), (split / path.name).read_bytes())
        path = Path(os.environ["GENERIC_PYPI"]) / "design_once-1.0.0-py3-none-any.whl"
        with zipfile.ZipFile(path) as archive:
            metadata = BytesParser(policy=policy.default).parsebytes(
                archive.read("design_once-1.0.0.dist-info/METADATA")
            )
            self.assertEqual(
                metadata.get_all("Requires-Dist"),
                [
                    "design-once-linux-x86_64-gnu==1.0.0 ; sys_platform == 'linux' and platform_machine == 'x86_64'",
                    "design-once-win32-x64-msvc==1.0.0 ; sys_platform == 'win32' and platform_machine == 'AMD64'",
                ],
            )

    def test_backup_launchers_keep_release_and_local_dependencies(self):
        for key, prefix in [
            ("SPLIT", "https://github.com/example/golf/releases/download/v1.0.0/"),
            ("SERVE", "http://127.0.0.1:8765/"),
        ]:
            path = Path(os.environ[key]) / "design_once-1.0.0-py3-none-any.whl"
            with zipfile.ZipFile(path) as archive:
                metadata = BytesParser(policy=policy.default).parsebytes(
                    archive.read("design_once-1.0.0.dist-info/METADATA")
                )
                requirements = metadata.get_all("Requires-Dist")
                self.assertEqual(len(requirements), 2)
                self.assertTrue(all(prefix in requirement for requirement in requirements), requirements)
                self.assertIn("design_once/_platform.py", archive.namelist())
        for key in ["SINGLE_LINUX", "SINGLE_WINDOWS"]:
            with zipfile.ZipFile(os.environ[key]) as archive:
                self.assertNotIn("design_once/_platform.py", archive.namelist())
                source = archive.read("design_once/__init__.py").decode()
                self.assertIn("os.path.dirname(__file__)", source)
                self.assertNotIn("._platform", source)
