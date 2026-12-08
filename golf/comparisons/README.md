# Comparisons with build123d

The same build123d scripts run on OCCT and on this kernel.

| File               | What                                                                                            |
| ------------------ | ----------------------------------------------------------------------------------------------- |
| `fixtures.py`      | Parts in build123d's algebra mode, each taking the API module (`build123d` or `golf_py.compat`) |
| `measure.py`       | What is compared: volume, area, centre, box, faces and edges by geometry type                   |
| `reference.py`     | Runs the fixtures on OCCT; writes `reference.json` and `reference/<fixture>.step`               |
| `requirements.txt` | The pinned Python packages, build123d 0.13.0                                                    |
| `build_golf_py.sh` | Builds `golf_py` in release and puts it in `bindings/python`                                    |
| `compare.py`       | Runs the fixtures on this kernel through `golf_py.compat`; writes `comparison.json`             |
| `python_api.py`    | Checks `golf_py` and `golf_py.compat`: colours, errors, ids, selections, reports, against OCCT  |
| `performance.py`   | Times a few small workloads and prints JSON; run by hand, one build per process                 |
| `profile/`         | `sweep.sh` records the corpus sweep with `perf`; see its README                                 |

```bash
golf/comparisons/setup.sh                              # once: the venv and system libraries
golf/comparisons/run.sh golf/comparisons/reference.py
golf/comparisons/build_golf_py.sh
golf/comparisons/run.sh golf/comparisons/compare.py
golf/comparisons/run.sh golf/comparisons/python_api.py
```

A fixture matches when:

- volume and area are within 1e-9 of build123d's, relative to the larger of its value and 1 (so
  within 1e-9 mm³ or mm² below 1), the centre within 1e-8 mm and the box within 1e-6 mm (OCCT pads
  its boxes by about 1e-7 mm);
- the counts of faces and edges by geometry type are equal (OCCT's seam edges are counted apart, as
  this kernel has none);
- `validate` reports no issues and the mesh uses every edge once each way;
- golf's STEP file, read back by OCCT, measures the same within 1e-7 relative and 1e-6 mm, and
  neither it nor the reference has more than 1e-7 of the volume outside the other. The looser bound
  is because golf writes no pcurves, which OCCT then builds by projection.

`compare.py` exits with 1 if any fixture fails, except those in its `KNOWN` list, each with the
reason it fails; a fixture in `KNOWN` that matches also fails the run, so the list stays current.

`run.sh` unsets `PYTHONPATH`, so the Nix shell's Python packages do not replace the venv's, and puts
the system libraries OCCT's wheel loads on the library path. The reference and comparison results
are committed: a change shows as a diff to review. `comparison.json` keeps each fixture's status,
differences and counts of faces and edges by type; `compare.py --full PATH` also writes the
measurements and times to PATH.

## Generated models

More coverage could come from generated models: a seeded grammar of primitives, transforms,
Booleans, sketch extrusions, fillets, chamfers, shells and drafts, with sizes and places on a coarse
grid so that faces coincide and edges are tangent, keeping only the cases OCCT builds validly. They
would be stored as data, one file each, and compared as `compare.py` compares the fixtures.

## Triangle counts against other meshers

Some meshers allow more than the angle asked for where the radius of curvature is large, for example
twice the angle where it is at least eight chord tolerances. This kernel holds the angle asked for
everywhere, so the same request is a stricter limit here and gives more triangles. A torus of radii
10 and 2 mm at a chord of 0.05 mm gives 7,702 triangles at 0.2 radians and 2,422 at 0.4, where a
mesher with that allowance gave 1,858 at 0.2. `performance.py` measures the angles and the distance
from the torus these meshes reach, and the `body_mesh` module's contract test
`a_torus_meets_the_angle_asked_for_on_every_triangle_and_side` holds them to the limits asked for.
Compare counts only at the same effective limits.
