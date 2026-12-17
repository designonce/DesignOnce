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

    def test_cadir_warning_is_in_the_build_and_provenance(self):
        doc = json.loads(Path(os.environ["CADIR_CUBE"]).read_bytes())
        doc["design"]["features"] = [
            {"id": "missing-note", "definition": {"operation": {"kind": "unresolved", "value": {"family": "thread"}}}}
        ]
        (self.root / "cube.cadir.json").write_text(json.dumps(doc))
        run = self.build(
            "import golf_py as g\ndef build():\n    return g.import_cad_file('cube.cadir.json').assembly\n"
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        (record,) = json.loads(self.manifest.read_bytes())["provenance"]["cad_imports"]
        self.assertTrue(record["complete"])
        self.assertIn("missing-note", record["warnings"][0])
        self.assertIn(record["warnings"][0], run.stderr)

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


class PlacedPartStream(unittest.TestCase):
    """A build sends each part it places to golf-live only while golf-live asks for them."""

    SOURCE = (
        "import golf_py as g\n"
        "def build():\n"
        "    machine = g.Assembly('machine')\n"
        "    machine.place(g.Part.cuboid(1, 2, 3), 'frame', g.Location.translation(5, 0, 0), (1, 0, 0))\n"
        "    carrier = g.Assembly()\n"
        "    carrier.place(g.Part.cuboid(2, 2, 2), 'bracket')\n"
        "    machine.place(carrier, name='carrier')\n"
        "    return machine\n"
    )

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "pyproject.toml").write_text(
            "[tool.golf]\ndefault='model.py:build'\n[tool.golf.models]\nmachine='build/model'\n"
            "'model.py:build'='build/model'\n"
        )
        (self.root / "model.py").write_text(self.SOURCE)
        self.files = self.root / ".golf/live/files"

    def build(self, stream):
        environment = dict(os.environ)
        environment.pop("GOLF_LIVE_STREAM", None)
        if stream:
            environment["GOLF_LIVE_STREAM"] = str(self.files)
        run = subprocess.run(
            [
                sys.executable,
                "-c",
                "import json, golf_live_worker.project as p\n"
                "p._send = lambda message: print(json.dumps(message), flush=True)\n"
                "p.execute(p.Project('.'), 'build', None, [], [], None)\n",
            ],
            cwd=self.root,
            env=environment,
            text=True,
            capture_output=True,
            timeout=60,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        return [json.loads(line) for line in run.stdout.splitlines()]

    def test_each_placed_part_is_sent_in_order_with_its_transfer(self):
        import golf_py as g
        from golf_live_worker import stream

        lines = self.build(stream=True)
        self.assertEqual([line["progress"] for line in lines if "progress" in line], ["prepare", "script", "export"])
        parts = [line["part"] for line in lines if "part" in line]
        self.assertEqual(
            [(part["path"], part.get("replaces")) for part in parts],
            [("machine.frame", None), ("bracket", None), ("machine.carrier.bracket", "bracket")],
        )
        self.assertEqual({part["target"] for part in parts}, {"machine"})
        self.assertEqual(parts[0]["location"], stream.matrix(g.Location.translation(5, 0, 0)))
        self.assertEqual(parts[0]["location"][12:], [5, 0, 0, 1])
        # Sent again inside `machine`, the bracket keeps its transfer.
        self.assertEqual(parts[2]["blob"], parts[1]["blob"])
        for part in parts:
            data = (self.files / part["blob"]).read_bytes()
            self.assertEqual(len(data), part["bytes"])
            self.assertEqual(hashlib.sha256(data).hexdigest(), part["blob"])
        # The transfer holds the part without its placement.
        frame = g.import_transfer((self.files / parts[0]["blob"]).read_bytes())
        (placed,) = frame.assembly.iter_placed_parts()
        self.assertAlmostEqual(placed.part.volume(), 6)
        self.assertEqual(placed.location.point((0, 0, 0)), (0, 0, 0))
        self.assertEqual(len(list(self.files.iterdir())), 2)
        # Each build makes its parts with ids of its own, so their transfers differ; a second build
        # sends the same parts again.
        again = [line["part"] for line in self.build(stream=True) if "part" in line]
        self.assertEqual([part["path"] for part in again], [part["path"] for part in parts])

    def test_a_nested_assembly_sends_its_parts_again_with_the_whole_path_and_location(self):
        import golf_py as g
        from golf_live_worker import stream

        sent = []
        with stream.streaming(self.files, "machine", sent.append):
            bolt = g.Part.cuboid(1, 1, 4)
            head = g.Assembly("head")
            head.place(bolt, "bolt", g.Location.translation(0, 0, 1))
            gantry = g.Assembly("gantry")
            gantry.place(head, "head", g.Location.translation(10, 0, 0))
            machine = g.Assembly("machine")
            machine.place(gantry, "gantry", g.Location.translation(0, 20, 0))
            # A part placed into an assembly already inside another gets the whole path at once.
            head.place(bolt, "spare", g.Location.translation(0, 0, 2))
        parts = [line["part"] for line in sent]
        self.assertEqual(
            [(part["path"], part.get("replaces")) for part in parts],
            [
                ("head.bolt", None),
                ("gantry.head.bolt", "head.bolt"),
                ("machine.gantry.head.bolt", "gantry.head.bolt"),
                ("machine.gantry.head.spare", None),
            ],
        )
        self.assertEqual([part["location"][12:15] for part in parts], [[0, 0, 1], [10, 0, 1], [10, 20, 1], [10, 20, 2]])
        self.assertEqual(len({part["blob"] for part in parts}), 1)

    def test_one_part_placed_many_times_has_one_transfer(self):
        import golf_py as g
        from golf_live_worker import stream

        sent = []
        written = []
        export = g.export_transfer
        with (
            patch.object(g, "export_transfer", lambda *args: written.append(1) or export(*args)),
            stream.streaming(self.files, "machine", sent.append),
        ):
            bolt = g.Part.cuboid(1, 1, 4)
            machine = g.Assembly("machine")
            for index in range(5):
                machine.place(bolt, f"bolt{index}", g.Location.translation(index, 0, 0))
        parts = [line["part"] for line in sent]
        self.assertEqual(len(parts), 5)
        self.assertEqual(len(written), 1)
        self.assertEqual(len({part["blob"] for part in parts}), 1)
        self.assertEqual([part["location"][12] for part in parts], [0, 1, 2, 3, 4])
        self.assertEqual(len(list(self.files.iterdir())), 1)

    def test_parts_stop_at_the_limit(self):
        import golf_py as g
        from golf_live_worker import stream

        sent = []
        with patch.object(stream, "MAX_PARTS", 3), stream.streaming(self.files, "machine", sent.append):
            bolt = g.Part.cuboid(1, 1, 1)
            machine = g.Assembly("machine")
            for index in range(5):
                machine.place(bolt, f"bolt{index}")
        self.assertEqual([line["part"]["path"] for line in sent], ["machine.bolt0", "machine.bolt1", "machine.bolt2"])

    def test_threads_placing_parts_at_once_write_whole_lines(self):
        import threading
        import golf_py as g
        from golf_live_worker import project, stream

        reply = io.StringIO()
        write = project.line_writer(reply)
        threads = 8
        each = 6
        barrier = threading.Barrier(threads)

        def place(index):
            barrier.wait()
            assembly = g.Assembly(f"a{index}")
            for part in range(each):
                box = g.Part.cuboid(1 + index, 1 + part, 1)
                box.volume()
                assembly.place(box, f"p{part}")

        with stream.streaming(self.files, "machine", write, self.root):
            workers = [threading.Thread(target=place, args=(index,)) for index in range(threads)]
            for worker in workers:
                worker.start()
            for worker in workers:
                worker.join()
        lines = [json.loads(line) for line in reply.getvalue().splitlines()]
        parts = [line["part"]["path"] for line in lines if "part" in line]
        self.assertEqual(sorted(parts), sorted(f"a{i}.p{p}" for i in range(threads) for p in range(each)))
        queries = [line["query"] for line in lines if "query" in line]
        self.assertEqual(len(queries), threads * each)
        # A query follows the part it is about.
        for index, line in enumerate(lines):
            if "query" in line:
                path = line["query"]["part"]
                self.assertIn(path, [earlier["part"]["path"] for earlier in lines[:index] if "part" in earlier])

    def test_no_part_is_sent_when_no_page_watches(self):
        lines = self.build(stream=False)
        self.assertEqual(lines, [])
        self.assertFalse(self.files.exists())

    def test_a_part_over_the_limit_is_skipped_without_its_transfer(self):
        import golf_py as g
        from golf_live_worker import stream

        original = g.Assembly.place
        with patch.object(stream, "MAX_BYTES", 10):
            sent = []
            with stream.streaming(self.files, "machine", sent.append):
                g.Assembly("machine").place(g.Part.cuboid(1, 1, 1), "frame")
            ((_, part),) = [next(iter(message.items())) for message in sent]
        self.assertEqual(part["skipped"], "too large")
        self.assertNotIn("blob", part)
        self.assertGreater(part["bytes"], 10)
        self.assertEqual(len(part["location"]), 16)
        self.assertFalse(self.files.exists())
        self.assertEqual(g.Assembly.place, original)


class InputPartStream(unittest.TestCase):
    """A part a build places as an unchanged input target's saved model gave it is sent with that
    target, so the page draws it as the saved part and does not show it as being built."""

    SOURCE = PlacedPartStream.SOURCE
    setUp = PlacedPartStream.setUp

    def test_a_part_an_input_gave_names_its_target_and_one_the_script_made_does_not(self):
        import golf_py as g
        from golf_live_worker import stream

        wheel = g.Part.cuboid(1, 1, 1)
        sent = []
        with stream.streaming(self.files, "machine", sent.append, sources={id(wheel): "wheel"}):
            carrier = g.Assembly("carrier")
            carrier.place(wheel, "wheel_1", g.Location.translation(2, 0, 0))
            carrier.place(wheel, "wheel_2", g.Location.translation(4, 0, 0))
            carrier.place(g.Part.cuboid(2, 1, 1), "frame")
            g.Assembly("machine").place(carrier, "carrier")
        parts = [message["part"] for message in sent if "part" in message]
        self.assertEqual(
            [(part["path"], part.get("input")) for part in parts],
            [
                ("carrier.wheel_1", "wheel"),
                ("carrier.wheel_2", "wheel"),
                ("carrier.frame", None),
                # Sent again inside `machine`, each keeps the target that gave it.
                ("machine.carrier.wheel_1", "wheel"),
                ("machine.carrier.wheel_2", "wheel"),
                ("machine.carrier.frame", None),
            ],
        )

    def test_a_build_job_sends_the_input_targets_of_the_parts_it_places(self):
        (self.root / "pyproject.toml").write_text(
            "[tool.golf]\ndefault='machine'\n[tool.golf.models]\nwheel='build/wheel'\nmachine='build/machine'\n"
        )
        (self.root / "model.py").write_text(
            "import golf_py as g\n"
            "def wheel():\n"
            "    return g.Part.cuboid(1, 1, 1)\n"
            "def machine(wheel):\n"
            "    m = g.Assembly('machine')\n"
            "    m.place(wheel, 'wheel_1', g.Location.translation(2, 0, 0))\n"
            "    m.place(g.Part.cuboid(2, 1, 1), 'frame')\n"
            "    return m\n"
        )
        environment = dict(os.environ, GOLF_LIVE_STREAM=str(self.files))
        job = {
            "operation": "build",
            "entry": "model.py:machine",
            "models": ["wheel=build/wheel"],
            "params": [],
            "output": "build/machine",
            "command": "golf build machine",
            "input_paths": {"wheel": "build/wheel"},
            "unchanged_inputs": {"wheel": "wheel"},
            "target": "machine",
            "observed": {"root": ".", "sources": {}, "assets": {}, "load_seconds": {}},
        }
        run = subprocess.run(
            [
                sys.executable,
                "-c",
                "import json, sys, golf_live_worker.project as p\n"
                "p.execute(p.Project('.'), 'build', 'model.py:wheel', [], [], 'build/wheel')\n"
                "p._send = lambda message: print(json.dumps(message), flush=True)\n"
                "job = json.loads(sys.argv[1])\n"
                "p.execute(p.Project('.'), 'build', job['entry'], job['models'], [], job['output'], job=job)\n",
                json.dumps(job),
            ],
            cwd=self.root,
            env=environment,
            text=True,
            capture_output=True,
            timeout=60,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        lines = [json.loads(line) for line in run.stdout.splitlines()]
        parts = [line["part"] for line in lines if "part" in line]
        self.assertEqual(
            [(part["path"], part.get("input")) for part in parts],
            [("machine.wheel_1", "wheel"), ("machine.frame", None)],
        )


class QueryStream(unittest.TestCase):
    """A watched build sends its geometry queries, one record per script line, after the part
    they are about is placed."""

    setUp = PlacedPartStream.setUp
    build = PlacedPartStream.build

    SOURCE = (
        "import golf_py as g\n"
        "def build():\n"
        "    machine = g.Assembly('machine')\n"
        "    box = g.Part.cuboid(1, 2, 3)\n"
        "    box.volume()\n"
        "    top = box.faces().of_kind(box, g.SurfaceKind.Plane).highest(box, g.Axis.Z)\n"
        "    for face in top:\n"
        "        face.area(box); face.centre(box)\n"
        "    machine.place(box, 'frame')\n"
        "    loose = g.Part.cuboid(1, 1, 1)\n"
        "    loose.set_name('loose')\n"
        "    loose.area()\n"
        "    return machine\n"
    )

    def test_queries_are_sent_in_order_one_per_line(self):
        import golf_py as g

        box = g.Part.cuboid(1, 2, 3)
        (top,) = [key.text() for key in box.faces().highest(box, g.Axis.Z).debug_record_keys()]
        lines = [next(iter(line)) + ":" + str(line.get("query", {}).get("line")) for line in self.build(stream=True)]
        self.assertEqual(
            [line for line in lines if not line.startswith("progress")],
            [
                "part:None",
                "query:model.py:5",
                "query:model.py:6",
                "query:model.py:8",
                "query:model.py:12",
            ],
        )
        queries = [line["query"] for line in self.build(stream=True) if "query" in line]
        self.assertEqual(
            queries,
            [
                {
                    "target": "machine",
                    "part": "machine.frame",
                    "faces": [],
                    "call": "Part.volume",
                    "line": "model.py:5",
                },
                {
                    "target": "machine",
                    "part": "machine.frame",
                    "faces": [top],
                    "call": "FaceList.highest",
                    "line": "model.py:6",
                },
                {
                    "target": "machine",
                    "part": "machine.frame",
                    "faces": [top],
                    "call": "Face.centre",
                    "line": "model.py:8",
                },
                {"target": "machine", "part": "loose", "faces": [], "call": "Part.area", "line": "model.py:12"},
            ],
        )

    def test_no_query_is_sent_when_no_page_watches(self):
        self.assertEqual(self.build(stream=False), [])

    def test_records_stop_at_the_limit_and_the_methods_are_restored(self):
        import golf_py as g
        from golf_live_worker import queries, stream

        volume = g.Part.volume
        script = self.root / "limit.py"
        script.write_text("def run(part):\n    part.volume()\n    part.area()\n    part.centre()\n")
        code = compile(script.read_text(), str(script), "exec")
        scope = {}
        exec(code, scope)
        sent = []
        with patch.object(queries, "MAX_RECORDS", 2):
            with stream.streaming(self.files, "machine", sent.append, self.root):
                scope["run"](g.Part.cuboid(1, 1, 1))
        self.assertEqual(
            [(line["query"]["call"], line["query"]["line"]) for line in sent],
            [("Part.volume", "limit.py:2"), ("Part.area", "limit.py:3")],
        )
        self.assertEqual(g.Part.volume, volume)
        self.assertNotIn("recorded", repr(g.FaceList.highest))

    def test_the_last_record_at_the_limit_still_narrows(self):
        import golf_py as g
        from golf_live_worker import queries, stream

        box = g.Part.cuboid(1, 2, 3)
        (top,) = [key.text() for key in box.faces().highest(box, g.Axis.Z).debug_record_keys()]
        script = self.root / "narrow.py"
        script.write_text(
            "import golf_py as g\n"
            "def run(part):\n"
            "    part.volume()\n"
            "    part.faces().of_kind(part, g.SurfaceKind.Plane).highest(part, g.Axis.Z)\n"
            "    part.area()\n"
        )
        code = compile(script.read_text(), str(script), "exec")
        scope = {}
        exec(code, scope)
        sent = []
        with patch.object(queries, "MAX_RECORDS", 2):
            with stream.streaming(self.files, "machine", sent.append, self.root):
                scope["run"](box)
        self.assertEqual(
            [(line["query"]["call"], line["query"]["line"], line["query"]["faces"]) for line in sent],
            [("Part.volume", "narrow.py:3", []), ("FaceList.highest", "narrow.py:4", [top])],
        )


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


class GolfErrorDetail(unittest.TestCase):
    def test_a_foreign_handle_keeps_its_stable_id_record_key_and_operand(self):
        import golf_py
        from golf_live_worker import golf_errors

        a = golf_py.Part.cuboid(6, 6, 6)
        b = golf_py.Part.cuboid(6, 6, 6)
        top = a.faces()[0]
        with self.assertRaises(golf_py.WrongPartError) as caught:
            top.plane(b)
        self.assertEqual(
            golf_errors.detail(caught.exception),
            {
                "kind": "WrongPart",
                "operation": caught.exception.operation,
                "entities": [top.stable_id()],
                "debug_record_keys": [top.debug_record_key().text()],
                "operand_indices": [0],
            },
        )

    def test_slots_keep_order_duplicates_and_unknown_entries(self):
        import golf_py
        from golf_live_worker import golf_errors

        part = golf_py.Part.cuboid(6, 6, 6)
        first, second = part.faces()[0], part.faces()[1]
        error = golf_py.GolfError("fillet: failed")
        error.kind = "Failed"
        error.operation = "fillet"
        error.entities = [first, None, first, second]
        error.debug_record_keys = [
            first.debug_record_key(),
            second.debug_record_key(),
            first.debug_record_key(),
            second.debug_record_key(),
        ]
        error.operand_indices = [0, None, 0]
        self.assertTrue(golf_errors.is_golf_error(error))
        self.assertEqual(
            golf_errors.detail(error),
            {
                "kind": "Failed",
                "operation": "fillet",
                "entities": [first.stable_id(), None, first.stable_id(), second.stable_id()],
                "debug_record_keys": [
                    first.debug_record_key().text(),
                    second.debug_record_key().text(),
                    first.debug_record_key().text(),
                    second.debug_record_key().text(),
                ],
                "operand_indices": [0, None, 0, None],
            },
        )

    def test_compare_assemblies_replies_with_the_structured_detail(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        part = golf_py.Part.cuboid(6, 6, 6)
        face = part.faces()[2]
        error = golf_py.GolfError("compare_assemblies: failed")
        error.kind = "Failed"
        error.operation = "compare_assemblies"
        error.entities = [None, face]
        error.debug_record_keys = [face.debug_record_key(), face.debug_record_key()]
        error.operand_indices = [None, 1]
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory)
            path = root / "input.step"
            path.write_bytes(b"STEP")
            with (root / "traceback").open("w") as traceback, context_cwd(root):
                worker = RealWorker(io.BytesIO(), io.BytesIO(), traceback, golf_py.Renderer.unavailable(), None)
                with patch.object(golf_py, "compare_assemblies_json", side_effect=error):
                    reply = worker.handle("compare_assemblies", {"old": str(path), "new": str(path)})
                invalid = golf_py.InvalidArgumentError("bad corrections")
                invalid.kind = "InvalidArgument"
                invalid.operation = "compare_assemblies"
                invalid.entities = []
                invalid.debug_record_keys = []
                invalid.operand_indices = []
                with patch.object(golf_py, "compare_assemblies_json", side_effect=invalid):
                    bad = worker.handle("compare_assemblies", {"old": str(path), "new": str(path)})
                self.assertEqual(bad["error"]["kind"], "bad_request")
                self.assertEqual(bad["error"]["golf"]["entities"], [])
        key = face.debug_record_key().text()
        self.assertEqual(
            reply["error"],
            {
                "kind": "golf",
                "message": "compare_assemblies: failed",
                "golf": {
                    "kind": "Failed",
                    "operation": "compare_assemblies",
                    "entities": [None, face.stable_id()],
                    "debug_record_keys": [key, key],
                    "operand_indices": [None, 1],
                },
            },
        )


class AssemblyComparison(unittest.TestCase):
    def test_compare_assemblies_accepts_schema_version_two(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory)
            path = root / "input.step"
            path.write_bytes(b"STEP")
            with (root / "traceback").open("w") as traceback, context_cwd(root):
                worker = RealWorker(io.BytesIO(), io.BytesIO(), traceback, golf_py.Renderer.unavailable(), None)
                with patch.object(golf_py, "compare_assemblies_json", return_value='{"schema_version": 2}'):
                    reply = worker.handle("compare_assemblies", {"old": str(path), "new": str(path)})
        self.assertEqual(reply, {"ok": {"schema_version": 2}})

    def test_compare_assemblies_refuses_schema_version_one(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory)
            path = root / "input.step"
            path.write_bytes(b"STEP")
            with (root / "traceback").open("w") as traceback, context_cwd(root):
                worker = RealWorker(io.BytesIO(), io.BytesIO(), traceback, golf_py.Renderer.unavailable(), None)
                with patch.object(golf_py, "compare_assemblies_json", return_value='{"schema_version": 1}'):
                    reply = worker.handle("compare_assemblies", {"old": str(path), "new": str(path)})
        self.assertEqual(reply["error"]["kind"], "golf")
        self.assertEqual(
            reply["error"]["message"],
            "compare-assemblies report schema version 1 is no longer supported; expected version 2",
        )

    def test_compare_assemblies_refuses_unknown_schema_versions(self):
        import golf_py
        from golf_live_worker.__main__ import Worker as RealWorker

        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as directory:
            root = Path(directory)
            path = root / "input.step"
            path.write_bytes(b"STEP")
            with (root / "traceback").open("w") as traceback, context_cwd(root):
                worker = RealWorker(io.BytesIO(), io.BytesIO(), traceback, golf_py.Renderer.unavailable(), None)
                with patch.object(golf_py, "compare_assemblies_json", return_value='{"schema_version": 3}'):
                    reply = worker.handle("compare_assemblies", {"old": str(path), "new": str(path)})
        self.assertEqual(reply["error"]["kind"], "golf")
        self.assertEqual(
            reply["error"]["message"], "unknown compare-assemblies report schema version 3; expected version 2"
        )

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
        namespace["read_step_asset"] = lambda path: SimpleNamespace(
            assembly=assembly, evidence=lambda: g.ImportEvidence(["NotPlaced"])
        )
        with patch("sys.stderr", new_callable=io.StringIO) as log, self.assertWarns(g.IncompleteFeatureWarning):
            model = namespace["build"](occlusion=True)
        self.assertEqual(log.getvalue().count("Definition 1 (ball)"), 1)
        self.assertIs(model.assembly, assembly)
        self.assertEqual(model.evidence.warnings, ["NotPlaced"])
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
        namespace["read_step_asset"] = lambda path: SimpleNamespace(
            assembly=assembly, evidence=lambda: g.ImportEvidence(["NotPlaced"])
        )
        for filters, included in [
            ({"whitelist": ["Plate"]}, {0, 1}),
            ({"blacklist": ["Plate"]}, {2, 3}),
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
        with self.assertRaisesRegex(ValueError, "whitelist and blacklist are mutually exclusive"):
            namespace["build"](whitelist=[], blacklist=["Plate"])

    def test_generated_step_params_control_saved_report(self):
        from types import SimpleNamespace

        import golf_py as g

        scaffold = self.scaffold()
        source, params = scaffold.step_module("example.step")
        config = scaffold.project_text(
            "",
            "stand",
            "0.3.2.dev1",
            "beta",
            {"example": "stand.example:build"},
            "example",
            params={"example": params},
        )
        import tomllib

        emitted = tomllib.loads(config)["tool"]["golf"]["models"]["example"]["params"]
        namespace = {"__file__": __file__}
        exec(source, namespace)
        assembly = g.Assembly()
        bracket, axle = g.Part.cuboid(2, 2, 2), g.Part.cuboid(1, 1, 1)
        bracket.set_name("Bracket")
        axle.set_name("Axle")
        assembly.place(bracket)
        assembly.place(axle)
        namespace["read_step_asset"] = lambda path: SimpleNamespace(
            assembly=assembly, evidence=lambda: g.ImportEvidence([])
        )
        for settings, selected in ((emitted, ()), ({**emitted, "whitelist": ["Bracket"]}, (bracket,))):
            with self.subTest(settings=settings):
                report = namespace["build"](**settings).report
                for part in (bracket, axle):
                    if part in selected:
                        self.assertTrue(report.for_part(part).is_current(part))
                    else:
                        with self.assertRaises(g.NotFoundError):
                            report.for_part(part)
        with self.assertRaisesRegex(ValueError, "remove whitelist to use blacklist"):
            namespace["build"](**{**emitted, "blacklist": ["Axle"]})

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
        namespace["read_step_asset"] = lambda path: SimpleNamespace(
            assembly=assembly, evidence=lambda: g.ImportEvidence(["NotPlaced"])
        )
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
        self.assertEqual(models["first"]["params"], {"occlusion": False, "whitelist": []})
        self.assertEqual(models["other"]["params"], {"occlusion": True, "whitelist": []})
        self.assertNotIn("params", models["model"])

    def test_a_step_module_names_its_asset_in_its_docstring_whatever_the_name(self):
        import ast

        step_module = self.scaffold().step_module
        for asset in ("frame.step", 'a """quoted\\ name.stp', "é'.step"):
            with self.subTest(asset=asset):
                source, _ = step_module(asset)
                docstring = ast.get_docstring(ast.parse(source))
                self.assertEqual(
                    docstring, f"Reads the STEP file {asset}; feature recognition is opt-in via whitelist."
                )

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


class ScriptAbout(unittest.TestCase):
    """golf_live_worker.about finds an entry's file and reads its docstring without running it."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR"))
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "src/parts").mkdir(parents=True)

    def about(self, entry=None):
        reply = subprocess.run(
            [
                sys.executable,
                "-m",
                "golf_live_worker.about",
                "--project",
                str(self.root / "src"),
                *filter(None, [entry]),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        return json.loads(reply.stdout)

    def test_named_targets_modules_and_files(self):
        (self.root / "pyproject.toml").write_text(
            "[tool.golf]\nschema=2\ndefault='plate'\n"
            "[tool.golf.models.plate]\nentry='parts.plate:build'\n"
            "[tool.golf.analyses.mass]\nentry='checks.py:mass'\n"
        )
        (self.root / "src/parts/__init__.py").write_text("")
        (self.root / "src/parts/plate.py").write_text(
            '#!/usr/bin/env python\n# A comment.\n"""\n    A plate with four holes.\n\n    Details.\n    """\n'
            "raise SystemExit('the script ran')\n"
        )
        (self.root / "checks.py").write_text("import golf\n\ndef mass(model):\n    return 1\n")
        written = {
            "path": "src/parts/plate.py",
            "about": "A plate with four holes.\n\nDetails.",
            "parsed": True,
            "string": None,
        }
        self.assertEqual(self.about(), written)
        self.assertEqual(self.about("plate"), written)
        self.assertEqual(self.about("parts.plate:build"), written)
        self.assertEqual(self.about("mass"), {"path": "checks.py", "about": None, "parsed": True, "string": None})
        self.assertIsNone(self.about("missing"))
        self.assertIsNone(self.about("parts.absent:build"))

    def test_a_file_outside_the_project_is_not_read(self):
        (self.root / "pyproject.toml").write_text("[tool.golf]\n")
        outside = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR"))
        self.addCleanup(outside.cleanup)
        script = Path(outside.name) / "outside.py"
        script.write_text('"""Not in the project."""\n')
        (self.root / "linked.py").symlink_to(script)
        self.assertIsNone(self.about(f"{os.path.relpath(script, self.root)}:build"))
        self.assertIsNone(self.about("linked.py:build"), "a link out of the project is not followed")

    def test_only_the_first_statement_is_read(self):
        (self.root / "pyproject.toml").write_text("[tool.golf]\ndefault='long.py:build'\n")
        long = "\n".join(f"Line {n} " + "word " * 60 for n in range(5))
        (self.root / "long.py").write_text(f'"""{long}"""\n')
        # A syntax error after the docstring does not hide it.
        (self.root / "broken.py").write_text('"""A docstring."""\ndef build(:\n')
        (self.root / "unclosed.py").write_text('"""A docstring\ndef build():\n')
        (self.root / "empty.py").write_text('"""   """\nx = 1\n')
        (self.root / "code.py").write_text('import golf\n"""Too late to be a docstring."""\n')
        (self.root / "formatted.py").write_text('f"""Builds {1} plate."""\n')
        (self.root / "data.py").write_text('b"""Builds a plate."""\n')

        def read(name, about=None, parsed=True, string=None):
            return {"path": name, "about": about, "parsed": parsed, "string": string}

        self.assertEqual(self.about(), read("long.py", long.strip()))
        self.assertEqual(self.about("broken.py:build"), read("broken.py", "A docstring."))
        self.assertEqual(self.about("unclosed.py:build"), read("unclosed.py", parsed=False))
        self.assertEqual(self.about("empty.py:build"), read("empty.py"))
        self.assertEqual(self.about("code.py:build"), read("code.py"))
        self.assertEqual(self.about("formatted.py:build"), read("formatted.py", string="f-string"))
        self.assertEqual(self.about("data.py:build"), read("data.py", string="bytes"))

    def test_no_project_gives_null(self):
        self.assertIsNone(self.about("model.py:build"))


if __name__ == "__main__":
    unittest.main()
