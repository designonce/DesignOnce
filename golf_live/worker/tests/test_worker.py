# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Drives the worker through pipes, as golf-live does."""

import io
import gzip
import hashlib
from unittest.mock import patch
from contextlib import chdir as context_cwd
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LIMITS = {
    "prepare": 10,
    "script": 60,
    "validate": 60,
    "measure": 60,
    "mesh": 60,
    "step": 60,
    "render": 60,
    "export": 60,
}


# Two 10 by 10 squares in an open shell, at z = 0 and z = 0.01, joined by `#101`, a wall 0.01 high
# whose uncertainty is 0.02: reading it collapses the wall to an edge, with one warning.
STEP_WITH_A_NARROW_WALL = """ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(10.,0.,0.));
#3=CARTESIAN_POINT('',(10.,0.,0.01));
#4=DIRECTION('',(0.,0.,1.));
#5=DIRECTION('',(-1.,0.,0.));
#6=DIRECTION('',(0.,1.,0.));
#7=AXIS2_PLACEMENT_3D('',#1,#4,$);
#8=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#3,#4,$);
#10=PLANE('',#7);
#11=PLANE('',#8);
#12=PLANE('',#9);
#20=CARTESIAN_POINT('',(0.,0.,0.));
#21=CARTESIAN_POINT('',(10.,0.,0.));
#22=CARTESIAN_POINT('',(10.,10.,0.));
#23=CARTESIAN_POINT('',(0.,10.,0.));
#24=CARTESIAN_POINT('',(10.,0.,0.01));
#25=CARTESIAN_POINT('',(20.,0.,0.01));
#26=CARTESIAN_POINT('',(20.,10.,0.01));
#27=CARTESIAN_POINT('',(10.,10.,0.01));
#30=VERTEX_POINT('',#20);
#31=VERTEX_POINT('',#21);
#32=VERTEX_POINT('',#22);
#33=VERTEX_POINT('',#23);
#34=VERTEX_POINT('',#24);
#35=VERTEX_POINT('',#25);
#36=VERTEX_POINT('',#26);
#37=VERTEX_POINT('',#27);
#38=VECTOR('',#5,1.);
#39=VECTOR('',#6,1.);
#40=VECTOR('',#4,1.);
#41=LINE('',#20,#38);
#42=LINE('',#21,#39);
#43=LINE('',#23,#38);
#44=LINE('',#20,#39);
#45=LINE('',#22,#40);
#46=LINE('',#24,#39);
#47=LINE('',#21,#40);
#48=LINE('',#24,#38);
#49=LINE('',#25,#39);
#50=LINE('',#27,#38);
#60=EDGE_CURVE('',#30,#31,#41,.F.);
#61=EDGE_CURVE('',#31,#32,#42,.T.);
#62=EDGE_CURVE('',#33,#32,#43,.F.);
#63=EDGE_CURVE('',#30,#33,#44,.T.);
#64=EDGE_CURVE('',#32,#37,#45,.T.);
#65=EDGE_CURVE('',#34,#37,#46,.T.);
#66=EDGE_CURVE('',#31,#34,#47,.T.);
#67=EDGE_CURVE('',#34,#35,#48,.F.);
#68=EDGE_CURVE('',#35,#36,#49,.T.);
#69=EDGE_CURVE('',#37,#36,#50,.F.);
#70=ORIENTED_EDGE('',*,*,#60,.T.);
#71=ORIENTED_EDGE('',*,*,#61,.T.);
#72=ORIENTED_EDGE('',*,*,#62,.F.);
#73=ORIENTED_EDGE('',*,*,#63,.F.);
#74=ORIENTED_EDGE('',*,*,#61,.F.);
#75=ORIENTED_EDGE('',*,*,#66,.T.);
#76=ORIENTED_EDGE('',*,*,#65,.T.);
#77=ORIENTED_EDGE('',*,*,#64,.F.);
#78=ORIENTED_EDGE('',*,*,#67,.T.);
#79=ORIENTED_EDGE('',*,*,#68,.T.);
#80=ORIENTED_EDGE('',*,*,#69,.F.);
#81=ORIENTED_EDGE('',*,*,#65,.F.);
#90=EDGE_LOOP('',(#70,#71,#72,#73));
#91=EDGE_LOOP('',(#74,#75,#76,#77));
#92=EDGE_LOOP('',(#78,#79,#80,#81));
#93=FACE_OUTER_BOUND('',#90,.T.);
#94=FACE_OUTER_BOUND('',#91,.T.);
#95=FACE_OUTER_BOUND('',#92,.T.);
#100=ADVANCED_FACE('',(#93),#10,.T.);
#101=ADVANCED_FACE('',(#94),#11,.T.);
#102=ADVANCED_FACE('',(#95),#12,.T.);
#110=OPEN_SHELL('',(#100,#101,#102));
#111=SHELL_BASED_SURFACE_MODEL('',(#110));
#112=CARTESIAN_POINT('',(0.,0.,0.));
#113=AXIS2_PLACEMENT_3D('',#112,$,$);
#114=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#115=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.02),#114,'distance_accuracy_value','');
#116=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#115))
GLOBAL_UNIT_ASSIGNED_CONTEXT((#114))REPRESENTATION_CONTEXT('',''));
#117=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#113,#111),#116);
ENDSEC;
END-ISO-10303-21;
"""
# The warning collapsing that wall gives, without its width.
COLLAPSED = "the face is no wider than the file's tolerance, so it is collapsed to one of its sides"


# golf_test_data's sheet annulus (golf_test_data/src/sheet_annulus.rs), with a null surface
# pointer on its only face.
INCOMPLETE_ANNULUS = (
    "T51 : TRANSMIT FILE created by modeller version 120000017 SCH_1200000_120060 "
    "12 1 12 0 11 0 0 0 0 1e3 1e-8 0 0 0 1 0 3 1 3 10 9 0 2 8 0 "
    "19 2 2 0 1 0 0 3 V"
    "13 3 3 0 1 0 4 0 0 2 4 "
    "14 4 4 13 ?0 0 5 3 0 +0 0 0 0 3 "
    "15 5 5 0 6 4 17 "
    "17 6 0 5 6 6 0 7 8 0 0 +"
    "17 7 0 0 0 0 0 6 8 0 0 -"
    "16 8 6 0 ?6 0 18 9 0 0 1 "
    "31 9 7 0 8 19 0 0 +1 2 0 0 0 1 1 0 0 3 "
    "50 10 8 0 4 0 0 0 +1 2 0 0 0 1 1 0 0 "
    "70 11 0 1 0 0 4 1 20 8 12 12 1 T"
    "74 20 12 1 0 13 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 "
    "15 17 10 0 20 4 0 "
    "16 18 11 0 ?20 8 0 19 0 0 1 "
    "31 19 12 0 18 0 9 0 +1 2 0 0 0 1 1 0 0 1 "
    "17 20 0 17 20 20 0 21 18 0 0 -"
    "17 21 0 0 0 0 0 20 18 0 0 +"
    "81 1 13 9 15 4 0 0 0 0 16 "
    "79 15 14 SDL/TYSA_COLOUR"
    "80 1 15 0 14 8001 0 0 0 0 3 5 0 0 FFFFTFTFFFFFFF2 "
    "83 3 16 0.25 0.75 0.5 "
    "1 0 "
)


class Worker:
    def __init__(self, folder, env=None, cwd=None):
        self.traceback = folder / "traceback.txt"
        self.process = subprocess.Popen(
            [sys.executable, "-m", "golf_live_worker", "--traceback", str(self.traceback)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env={**os.environ, "GOLF_LIVE_RENDERER": "cpu", **(env or {})},
            cwd=cwd,
        )
        self.next = 0

    def ask(self, method, params=None):
        """The reply's body, and the phases its progress lines named, in order."""
        self.next += 1
        request = {"id": self.next, "method": method}
        if params is not None:
            request["params"] = params
        self.process.stdin.write(json.dumps(request).encode() + b"\n")
        self.process.stdin.flush()
        phases = []
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise AssertionError(f"the worker stopped: {self.process.stderr.read().decode()}")
            message = json.loads(line)
            assert message["id"] == self.next, message
            if "progress" in message:
                phases.append(message["progress"])
            else:
                return message, phases

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=30)
        self.process.stdout.close()
        self.process.stderr.close()


IDENT = "0123456789abcdef0123456789abcdef"


class PartBuild(unittest.TestCase):
    """The worker makes parts in the build golf-live reserved for it, given in GOLF_PART_BUILD."""

    BUILD = "0123456789abcdef0123456789abcdef0000000000000007"

    def run_python(self, code, build):
        environment = {key: value for key, value in os.environ.items() if key != "GOLF_PART_BUILD"}
        if build is not None:
            environment["GOLF_PART_BUILD"] = build
        return subprocess.run(
            [sys.executable, "-c", code], env=environment, capture_output=True, text=True, check=False
        )

    def test_parts_made_after_the_imports_carry_the_reserved_build(self):
        code = (
            "from golf_live_worker.__main__ import load_modules\n"
            "load_modules()\n"
            "import golf_py\n"
            "print(golf_py.Part.cuboid(1, 1, 1).revision_id())\n"
        )
        done = self.run_python(code, self.BUILD)
        self.assertEqual(done.returncode, 0, done.stderr)
        build, part, version = done.stdout.strip().split(".")
        self.assertEqual(build, self.BUILD)
        self.assertEqual((len(part), len(version)), (16, 16))

    def test_a_build_set_after_a_part_is_made_is_refused(self):
        code = f"import golf_py\ngolf_py.Part.cuboid(1, 1, 1)\ngolf_py._install_part_build({self.BUILD!r})\n"
        done = self.run_python(code, None)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("RuntimeError: the process already has a build", done.stderr)


class BuildId(unittest.TestCase):
    """The worker reports the `build-id` of the distribution that holds both it and golf_py."""

    def setUp(self):
        # Resolved, as the worker resolves its own paths, for a TMPDIR behind a symbolic link.
        self.folder = Path(tempfile.mkdtemp(dir=os.environ.get("TMPDIR"))).resolve()

    def tearDown(self):
        shutil.rmtree(self.folder)

    def distribution(self, name, ident):
        """A distribution's folder with `build-id` holding `ident`, and its worker package."""
        dist = self.folder / name
        package = dist / "python/golf_live_worker"
        package.mkdir(parents=True)
        (dist / "python/golf_py.so").touch()
        (dist / "build-id").write_bytes(ident)
        return dist, package

    def test_the_id_needs_golf_py_and_the_worker_in_its_python_folder(self):
        from golf_live_worker.__main__ import loaded_build_id

        dist, package = self.distribution("dist", IDENT.encode() + b"\n")
        self.assertEqual(loaded_build_id(package, lambda: dist / "python/golf_py.so"), IDENT)
        # golf_py from somewhere else.
        other = self.folder / "other/golf_py.so"
        other.parent.mkdir()
        other.touch()
        self.assertIsNone(loaded_build_id(package, lambda: other))
        # Another extension in the same python folder.
        (dist / "python/other.so").touch()
        self.assertIsNone(loaded_build_id(package, lambda: dist / "python/other.so"))
        # Both in a sibling folder of `python`, beneath a folder that has a build-id.
        sibling = dist / "previous/golf_live_worker"
        sibling.mkdir(parents=True)
        (dist / "previous/golf_py.so").touch()
        self.assertIsNone(loaded_build_id(sibling, lambda: dist / "previous/golf_py.so"))

    def test_a_missing_or_malformed_file_gives_no_id(self):
        from golf_live_worker.__main__ import loaded_build_id

        for data in [b"\xff", b"not an id\n", IDENT.upper().encode()]:
            dist, package = self.distribution(f"dist-{len(list(self.folder.iterdir()))}", data)
            self.assertIsNone(loaded_build_id(package, lambda dist=dist: dist / "python/golf_py.so"), data)
        (dist / "build-id").unlink()
        self.assertIsNone(loaded_build_id(package, lambda: dist / "python/golf_py.so"))

    def test_a_file_replaced_during_the_imports_gives_no_id(self):
        from golf_live_worker.__main__ import loaded_build_id

        dist, package = self.distribution("dist", IDENT.encode())

        def rebuilt():
            (dist / "build-id").write_text("fedcba9876543210fedcba9876543210\n")
            return dist / "python/golf_py.so"

        self.assertIsNone(loaded_build_id(package, rebuilt))

    def test_configure_reports_the_id_of_a_distribution(self):
        import golf_py

        worker_sources = Path(__file__).resolve().parent.parent / "golf_live_worker"
        for data, expected in [(IDENT.encode() + b"\n", IDENT), (b"\xff", None)]:
            with self.subTest(data=data):
                dist = self.folder / f"dist-{expected}"
                shutil.copytree(
                    worker_sources, dist / "python/golf_live_worker", ignore=shutil.ignore_patterns("__pycache__")
                )
                shutil.copy(golf_py.__file__, dist / "python/golf_py.so")
                (dist / "build-id").write_bytes(data)
                worker = Worker(self.folder, env={"PYTHONPATH": str(dist / "python")})
                try:
                    reply, _ = worker.ask("configure", {"limits": LIMITS, "memory_limit": None})
                    self.assertEqual(reply["ok"]["build"], expected, reply)
                finally:
                    worker.close()


class ProjectCadImports(unittest.TestCase):
    def test_independent_step_product_graph(self):
        import golf_py as g

        # Two representation items in one component. The two usages of its parent module
        # have distinct names and transforms. The STEP writer is not involved in this fixture.
        extra = [
            "#118=SHELL_BASED_SURFACE_MODEL('second sheet',(#110));",
            "#120=APPLICATION_CONTEXT('mechanical design');",
            "#121=PRODUCT_CONTEXT('',#120,'mechanical');",
            "#122=PRODUCT_DEFINITION_CONTEXT('',#120,'design');",
            "#123=CARTESIAN_POINT('',(40.,0.,0.));",
            "#124=AXIS2_PLACEMENT_3D('',#123,$,$);",
            "#125=DIRECTION('',(0.,1.,0.));",
            "#126=AXIS2_PLACEMENT_3D('',#112,$,#125);",
            "#127=CARTESIAN_POINT('',(8.,0.,0.));",
            "#128=AXIS2_PLACEMENT_3D('',#127,$,$);",
        ]
        for n, name, rep in [(200, "pair", 117), (300, "module", 350), (400, "frame", 450)]:
            extra.extend(
                [
                    f"#{n}=PRODUCT('{name}','{name}','',(#121));",
                    f"#{n + 1}=PRODUCT_DEFINITION_FORMATION('','',#{n});",
                    f"#{n + 2}=PRODUCT_DEFINITION('design','',#{n + 1},#122);",
                    f"#{n + 3}=PRODUCT_DEFINITION_SHAPE('','',#{n + 2});",
                    f"#{n + 4}=SHAPE_DEFINITION_REPRESENTATION(#{n + 3},#{rep});",
                ]
            )
        extra.extend(
            [
                "#350=SHAPE_REPRESENTATION('',(#113,#128),#116);",
                "#450=SHAPE_REPRESENTATION('',(#113,#124,#126),#116);",
            ]
        )
        for n, name, parent, child, representation, target, origin in [
            (500, "pair", 302, 202, 117, 350, 128),
            (510, "left", 402, 302, 350, 450, 126),
            (520, "right", 402, 302, 350, 450, 124),
        ]:
            extra.extend(
                [
                    f"#{n}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','{name}','',#{parent},#{child},$);",
                    f"#{n + 1}=PRODUCT_DEFINITION_SHAPE('','',#{n});",
                    f"#{n + 2}=ITEM_DEFINED_TRANSFORMATION('','',#113,#{origin});",
                    f"#{n + 3}=(REPRESENTATION_RELATIONSHIP('','',#{representation},#{target})"
                    f"REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{n + 2})SHAPE_REPRESENTATION_RELATIONSHIP());",
                    f"#{n + 4}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{n + 3},#{n + 1});",
                ]
            )
        fixture = STEP_WITH_A_NARROW_WALL.replace("(#113,#111)", "(#113,#111,#118)").replace(
            "ENDSEC;\nEND-ISO", "\n".join(extra) + "\nENDSEC;\nEND-ISO"
        )
        root = g.import_step(fixture.encode()).assembly
        left, right = root.placements
        self.assertEqual([left.name, right.name], ["left", "right"])
        self.assertIs(left.target, right.target)
        a, b = root.iter_placed_parts()
        self.assertIs(a.part, b.part)
        self.assertEqual(a.part.num_sheets(), 2)
        for actual, expected in zip(a.location.point((0, 0, 0)), (0, 8, 0), strict=True):
            self.assertAlmostEqual(actual, expected)
        self.assertEqual(b.location.point((0, 0, 0)), (48, 0, 0))

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "pyproject.toml").write_text(
            "[tool.golf]\ndefault='model.py:build'\n[tool.golf.models]\n'model.py:build'='build/model'\n"
        )
        self.manifest = self.root / "build/model/manifest.json"

    def build(self, source):
        (self.root / "model.py").write_text(source)
        return subprocess.run(
            [
                sys.executable,
                "-c",
                "from golf_live_worker.project import Project, execute; "
                "execute(Project('.'), 'build', None, [], [], None)",
            ],
            cwd=self.root,
            text=True,
            capture_output=True,
            timeout=30,
        )

    def test_file_and_byte_imports_record_repairs_in_the_saved_manifest(self):
        (self.root / "wall.step").write_text(STEP_WITH_A_NARROW_WALL)
        data = (self.root / "wall.step").read_bytes()
        (self.root / "wall.step.gz").write_bytes(gzip.compress(data))
        run = self.build(
            "from pathlib import Path\nimport golf_py as golf\n"
            "from golf_live_worker.cad_imports import read_step_asset\n"
            "def build():\n    read_step_asset('wall.step.gz')\n    golf.import_step_file('wall.step')\n"
            "    golf.import_step(Path('wall.step').read_bytes())\n    return golf.Part.cuboid(1, 1, 1)\n"
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        imports = json.loads(self.manifest.read_bytes())["provenance"]["cad_imports"]
        self.assertEqual([record["file"] for record in imports], ["wall.step.gz", "wall.step", None])
        self.assertEqual({record["sha256"] for record in imports}, {hashlib.sha256(data).hexdigest()})
        for record in imports:
            self.assertEqual(record["kinds"], {COLLAPSED: 1})
            self.assertEqual(record["report"]["slivers_collapsed"], 1)
            (warning,) = record["warnings"]
            self.assertIn(warning, run.stderr)

    def test_omitted_parasolid_geometry_preserves_the_previous_build(self):
        baseline = self.build("import golf_py as g\ndef build():\n    return g.Part.cuboid(1, 2, 3)\n")
        self.assertEqual(baseline.returncode, 0, baseline.stderr)
        before = self.manifest.read_bytes()
        (self.root / "annulus.x_t").write_text(INCOMPLETE_ANNULUS)
        incomplete = self.build(
            "import golf_py as g\ndef build():\n    g.import_cad_file('annulus.x_t')\n    return g.Part.cuboid(5, 6, 7)\n"
        )
        self.assertNotEqual(incomplete.returncode, 0, incomplete.stderr)
        self.assertIn("Parasolid faces left out", incomplete.stderr)
        self.assertEqual(self.manifest.read_bytes(), before)


class SavedModelWorker(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.worker = Worker(self.folder, cwd=self.folder)
        self.addCleanup(self.worker.close)

    def test_retired_requests_cannot_execute_scripts_or_create_outputs(self):
        marker = self.folder / "side-effect"
        params = {
            "script": "builder.py",
            "source": f"open({str(marker)!r}, 'w').close()",
            "folder": str(self.folder / "output"),
            "version": 1,
        }
        for method in (
            "classify",
            "prepare",
            "run",
            "restore",
            "commit",
            "select",
            "release",
            "discard",
            "analyse",
            "inspect",
            "features",
            "validate",
            "contacts",
            "render",
            "export",
            "describe",
        ):
            with self.subTest(method=method):
                reply, phases = self.worker.ask(method, params)
                self.assertEqual(reply["error"]["kind"], "bad_request")
                self.assertIn(method, reply["error"]["message"])
                self.assertFalse(phases)
        self.assertFalse(marker.exists())
        self.assertFalse((self.folder / "output").exists())
        reply, _ = self.worker.ask("configure", {"limits": {}})
        self.assertIn("renderer", reply["ok"])

    def test_render_reads_each_saved_model_and_returns_its_fingerprint(self):
        import golf_py
        from golf_live_worker.artifact import save_model

        for side in (2, 5):
            folder = self.folder / f"model-{side}"
            part = golf_py.Part.cuboid(side, 3, 4)
            assembly = golf_py.Assembly("frame")
            assembly.place(part, "bolt")
            assembly.place(part, "bolt", golf_py.Location.translation(10, 0, 0))
            manifest = save_model(folder, {"frame": assembly, "bolt": part}, {})
            reply, phases = self.worker.ask(
                "render_model",
                {
                    "model": str(folder),
                    "render": {"folder": str(folder / "images"), "size": [64, 64]},
                },
            )
            self.assertIn("ok", reply)
            self.assertIn("render", phases)
            self.assertEqual(reply["ok"]["model_fingerprint"], manifest["fingerprint"])
            self.assertTrue(
                any(Path(path).read_bytes().startswith(b"\x89PNG") for path in reply["ok"]["paths"].values())
            )

    def test_render_still_reads_model_and_report_overlay(self):
        import golf_py
        from golf_live_worker.artifact import save_model

        part = golf_py.Part.cuboid(2, 3, 4)
        part.fuse(golf_py.Part.cuboid(1, 1, 1, at=golf_py.Location.translation(8, 0, 0)))
        first, second = part.bodies()
        assembly = golf_py.Assembly("frame")
        assembly.place(part, bodies=[first])
        assembly.place(part, location=golf_py.Location.translation(0, 6, 0), bodies=[second])
        folder = self.folder / "saved"
        manifest = save_model(folder, {"frame": assembly}, {})
        image = self.folder / "stills" / "model.png"
        reply, phases = self.worker.ask(
            "render_still",
            {"source": str(folder), "overlay": False, "fingerprint": manifest["fingerprint"], "image": str(image)},
        )
        self.assertIn("ok", reply, reply)
        self.assertEqual(reply["ok"]["image"], str(image))
        self.assertIn("render", phases)
        self.assertTrue(image.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"))
        wrong, _ = self.worker.ask(
            "render_still", {"source": str(folder), "overlay": False, "fingerprint": "0" * 64, "image": str(image)}
        )
        self.assertIn("fingerprint changed", wrong["error"]["message"])

        overlay = self.folder / "original.golf-transfer"
        overlay.write_bytes(golf_py.export_transfer(assembly))
        stop = self.folder / "stills" / "stop.png"
        reply, _ = self.worker.ask(
            "render_still",
            {"source": str(overlay), "overlay": True, "fingerprint": manifest["fingerprint"], "image": str(stop)},
        )
        self.assertEqual(reply["ok"]["image"], str(stop))
        self.assertTrue(stop.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"))


class AssemblyComparison(unittest.TestCase):
    def test_compare_paths_are_project_relative_and_contained(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory).resolve()
            project = root / "project"
            project.mkdir()
            path = project / "pièce with spaces.step"
            path.write_bytes(golf_py.export_step([golf_py.Part.cuboid(2, 3, 4)]))
            outside = root / "outside.step"
            outside.write_bytes(path.read_bytes())
            (project / "inside.step").symlink_to(path)
            (project / "escape.step").symlink_to(outside)
            with (root / "traceback").open("w") as traceback, context_cwd(project):
                worker = RealWorker(io.BytesIO(), io.BytesIO(), traceback, golf_py.Renderer.unavailable(), None)
                expected = json.loads(golf_py.compare_assemblies_json(path.read_bytes(), path.read_bytes()))
                with context_cwd(root):
                    for old in (path, project / "inside.step"):
                        result = worker.handle("compare_assemblies", {"old": str(old), "new": str(path)})
                        self.assertEqual(
                            result["ok"]["snapshots"][0]["id"]["sha256"],
                            bytes(expected["snapshots"][0]["id"]["sha256"]).hex(),
                        )
                        self.assertEqual(
                            result["ok"]["automatic"]["candidates"][0]["context"]["new_occurrence"]["snapshot"][
                                "sha256"
                            ],
                            bytes(
                                expected["automatic"]["candidates"][0]["context"]["new_occurrence"]["snapshot"][
                                    "sha256"
                                ]
                            ).hex(),
                        )
                        self.assertEqual(result["ok"]["automatic"]["summary"], expected["automatic"]["summary"])

                        def hashes_are_hex(value):
                            if isinstance(value, dict):
                                for key, item in value.items():
                                    if key == "sha256":
                                        self.assertRegex(item, r"^[0-9a-f]{64}$")
                                    else:
                                        hashes_are_hex(item)
                            elif isinstance(value, list):
                                for item in value:
                                    hashes_are_hex(item)

                        hashes_are_hex(result["ok"])
                    for old in (outside, project / ".." / "outside.step", project / "escape.step", Path(path.name)):
                        reply = worker.handle("compare_assemblies", {"old": str(old), "new": str(path)})
                        self.assertEqual(reply["error"]["kind"], "bad_request")
                self.assertEqual(worker.project_root, project)

    def test_report_corrections_can_be_sent_back_with_hex_or_byte_hashes(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory).resolve()
            path = root / "part.step"
            path.write_bytes(golf_py.export_step([golf_py.Part.cuboid(2, 3, 4)]))
            with (root / "traceback").open("w") as traceback, context_cwd(root):
                worker = RealWorker(io.BytesIO(), io.BytesIO(), traceback, golf_py.Renderer.unavailable(), None)
                inputs = {"old": str(path), "new": str(path)}
                report = worker.handle("compare_assemblies", inputs)["ok"]
                # The example in golf-review/reference/compare.md uses these exact report fields.
                corrections = {
                    "version": 1,
                    "old_snapshot": report["snapshots"][0]["id"],
                    "new_snapshot": report["snapshots"][1]["id"],
                    "corrections": [{"kind": "mark_new", "new": report["definitions"][1][0]["reference"]}],
                }
                self.assertIsInstance(corrections["corrections"][0]["new"]["snapshot"]["sha256"], str)
                reply = worker.handle(
                    "compare_assemblies", {**inputs, "corrections": json.loads(json.dumps(corrections))}
                )
                self.assertEqual(reply["ok"]["corrections"], corrections["corrections"])
                self.assertEqual(reply["ok"]["snapshots"], report["snapshots"])

                # Existing callers that use the raw Python API's byte arrays still work, even
                # when mixed with report-derived hex hashes in the same correction set.
                raw = json.loads(golf_py.compare_assemblies_json(path.read_bytes(), path.read_bytes()))
                mixed = {
                    **corrections,
                    "old_snapshot": raw["snapshots"][0]["id"],
                    "corrections": [{"kind": "mark_new", "new": raw["definitions"][1][0]["reference"]}],
                }
                reply = worker.handle("compare_assemblies", {**inputs, "corrections": mixed})
                self.assertEqual(reply["ok"]["corrections"], corrections["corrections"])
                empty_set = {**corrections, "corrections": []}
                reply = worker.handle("compare_assemblies", {**inputs, "corrections": empty_set})
                self.assertEqual(reply["ok"]["corrections"], [])
                invalid = {**corrections, "old_snapshot": {**corrections["old_snapshot"], "sha256": "not hex"}}
                reply = worker.handle("compare_assemblies", {**inputs, "corrections": invalid})
                self.assertEqual(reply["error"]["kind"], "bad_request")

    def test_compare_assemblies_memory_error_restarts_worker(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory)
            path = root / "input.step"
            path.write_bytes(b"STEP")
            request = {"id": 1, "method": "compare_assemblies", "params": {"old": str(path), "new": str(path)}}
            reader = io.BytesIO(
                (json.dumps(request) + "\n" + json.dumps({"id": 2, "method": "describe"}) + "\n").encode()
            )
            writer = io.BytesIO()
            with (root / "traceback").open("w") as traceback, context_cwd(root):
                worker = RealWorker(reader, writer, traceback, golf_py.Renderer.unavailable(), None)
                with patch.object(golf_py, "compare_assemblies_json", side_effect=MemoryError):
                    worker.serve()
            messages = [json.loads(line) for line in writer.getvalue().splitlines()]
            self.assertEqual(messages[0], {"id": 1, "progress": "compare"})
            self.assertEqual(messages[1]["error"]["kind"], "out_of_memory")
            self.assertNotIn("ok", messages[1])
            self.assertEqual(len(messages), 2)
            self.assertTrue(worker.restart)


class ScaffoldIndexTest(unittest.TestCase):
    @staticmethod
    def scaffold():
        import types
        from importlib import import_module

        project_env = types.ModuleType("design_once.project_env")
        project_env.finish_init_lock = lambda root: None
        project_env.selected_venv = lambda root, venv: None
        environment = types.ModuleType("golf_live_worker.environment")
        environment.invoking_release = lambda: ("0.3.2.dev1", "beta")
        environment.provision = lambda *args, **kwargs: None
        with patch.dict(
            sys.modules,
            {
                "design_once": types.ModuleType("design_once"),
                "design_once.project_env": project_env,
                "golf_live_worker.environment": environment,
            },
        ):
            return import_module("golf_live_worker.scaffold")

    def test_beta_uses_pypi_and_branch_keeps_its_index(self):
        project_text = self.scaffold().project_text
        import tomllib

        for channel in ("beta", "full", "branch-test"):
            with self.subTest(channel=channel):
                config = tomllib.loads(
                    project_text("", "stand", "0.3.2.dev1", channel, {"stand": "stand.model:build"}, "stand")
                )
                uv = config.get("tool", {}).get("uv", {})
                self.assertEqual(bool(uv.get("index")), channel == "branch-test")
                self.assertEqual(bool(uv.get("sources")), channel == "branch-test")
                self.assertNotIn("params", config["tool"]["golf"]["models"]["stand"])

    def test_step_search_identifies_incomplete_definitions_and_continues(self):
        from types import SimpleNamespace

        import golf_py as g

        source, _ = self.scaffold().step_module("example.step")
        namespace = {"__file__": __file__}
        exec(source, namespace)
        assembly = g.Assembly()
        sphere = g.Part.sphere(2)
        sphere.set_name("ball")
        block = g.Part.cuboid(10, 10, 10)
        assembly.place(sphere)
        assembly.place(sphere)
        assembly.place(block)
        namespace["read_step_asset"] = lambda path: SimpleNamespace(assembly=assembly)
        with patch("sys.stderr", new_callable=io.StringIO) as log, self.assertWarns(g.IncompleteFeatureWarning):
            model = namespace["build"](occlusion=True)
        self.assertEqual(log.getvalue().count("Definition 1 (ball)"), 1)
        self.assertIs(model.assembly, assembly)
        self.assertEqual(model.report.for_part(sphere).status(), g.FeatureStatus.Partial)
        self.assertEqual(model.report.for_part(block).status(), g.FeatureStatus.Complete)

    def test_step_filters_select_definitions_without_changing_the_assembly(self):
        from types import SimpleNamespace

        import golf_py as g

        namespace = {"__file__": __file__}
        exec(self.scaffold().step_module("example.step")[0], namespace)
        assembly = g.Assembly()
        parts = [g.Part.cuboid(1, 1, 1) for _ in range(4)]
        for part, name in zip(parts, ("Plate", "Plate", "plate", None), strict=True):
            if name:
                part.set_name(name)
            assembly.place(part)
        assembly.place(parts[0])
        namespace["read_step_asset"] = lambda path: SimpleNamespace(assembly=assembly)
        for filters, included in [
            ({"whitelist": ["Plate"]}, {0, 1}),
            ({"blacklist": ["Plate"]}, {2, 3}),
            ({"whitelist": ["Plate", "plate"], "blacklist": ["Plate"]}, {2}),
            ({"whitelist": []}, set()),
            ({"blacklist": []}, {0, 1, 2, 3}),
        ]:
            with self.subTest(filters=filters):
                model = namespace["build"](**filters)
                self.assertIs(model.assembly, assembly)
                self.assertEqual(len(list(assembly.iter_placed_parts())), 5)
                for index, part in enumerate(parts):
                    if index in included:
                        self.assertTrue(model.report.for_part(part).is_current(part))
                    else:
                        with self.assertRaises(g.NotFoundError):
                            model.report.for_part(part)
        with patch("sys.stderr", new_callable=io.StringIO) as log:
            namespace["build"](whitelist=["missing"])
        self.assertIn("missing", log.getvalue())
        for filters in ({"whitelist": "Plate"}, {"blacklist": [1]}):
            with self.assertRaisesRegex(ValueError, "list of part names"):
                namespace["build"](**filters)

    def test_large_step_warns_before_first_search_and_only_for_selected_definitions(self):
        from types import SimpleNamespace

        import golf_py as g

        namespace = {"__file__": __file__}
        exec(self.scaffold().step_module("example.step")[0], namespace)
        block = g.Part.cuboid(1, 1, 1)
        result = block.features(occlusion=False)

        def search(occlusion):
            print("search", file=sys.stderr)
            return result

        def definition(name):
            return SimpleNamespace(name=lambda: name, features=search)

        parts = [definition(str(i)) for i in range(100)]
        assembly = SimpleNamespace(iter_unique_parts=lambda: iter(parts))
        namespace["read_step_asset"] = lambda path: SimpleNamespace(assembly=assembly)
        namespace["g"] = SimpleNamespace(
            FeatureReport=lambda: SimpleNamespace(add=lambda features: None), FeatureStatus=g.FeatureStatus
        )
        with patch("sys.stderr", new_callable=io.StringIO) as log:
            namespace["build"]()
        text = log.getvalue()
        self.assertEqual(text.count("100 unique STEP definitions"), 1)
        self.assertLess(text.index("whitelist"), text.index("search"))
        with patch("sys.stderr", new_callable=io.StringIO) as log:
            namespace["build"](blacklist=["0"])
        self.assertNotIn("Warning", log.getvalue())
        self.assertEqual(log.getvalue().count("search"), 99)

    def test_step_parameters_are_written_per_target(self):
        import tomllib

        scaffold = self.scaffold()
        _, original = scaffold.step_module("first.step")
        _, other = scaffold.step_module("other.step.gz")
        other["occlusion"] = True
        entries = {name: f"stand.{name}:build" for name in ("first", "other", "model")}
        params = {"first": original, "other": other}
        config = tomllib.loads(
            scaffold.project_text("", "stand", "0.3.2.dev1", "beta", entries, "first", params=params)
        )
        models = config["tool"]["golf"]["models"]
        self.assertEqual(models["first"]["params"], {"occlusion": False})
        self.assertEqual(models["other"]["params"], {"occlusion": True})
        self.assertNotIn("params", models["model"])

    def test_old_beta_source_is_removed_without_changing_other_sources(self):
        remove_old_beta_index = self.scaffold().remove_old_beta_index
        import tomllib

        for channel in ("beta",):
            with self.subTest(channel=channel):
                original = (
                    '[project]\nname="stand"\n[tool.uv.sources]\n'
                    'design-once = {index = "golf-channel"}\n'
                    'pytest = {path = "../local-pytest"}\n'
                    '[[tool.uv.index]]\nname = "golf-channel"\n'
                    f'url = "https://designonce.github.io/golf-live/{channel}/simple/"\n'
                    'explicit = true\n[[tool.uv.index]]\nname = "user-index"\n'
                    'url = "https://example.com/simple/"\n'
                )
                result = remove_old_beta_index(original)
                uv = tomllib.loads(result)["tool"]["uv"]
                self.assertEqual(uv["sources"], {"pytest": {"path": "../local-pytest"}})
                self.assertEqual(uv["index"], [{"name": "user-index", "url": "https://example.com/simple/"}])
                self.assertEqual(remove_old_beta_index(result), result)
                self.assertEqual(
                    remove_old_beta_index(original.replace(f"/{channel}/", "/branch-test/")),
                    original.replace(f"/{channel}/", "/branch-test/"),
                )


if __name__ == "__main__":
    unittest.main()
