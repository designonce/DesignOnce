# golf_kernel_tests contract

- Small files of the corpus import without warnings, validate without issues, give every face a
  domain, mesh closed, and survive being written and read again with the same parts, instances (by
  part and placement), records and tolerances (to a millionth, as reading measures again an edge
  looser than its file says), and with each face's area the same to 1e-9 and its integrals
  converged.
- On any file, `check` compares areas face by face, and counts in `areas_over` the faces whose area
  changes by more than the largest tolerance of the face and its edges, before or after, times the
  face's perimeter, plus both areas' estimated errors.
- The parts of `comparisons/fixtures.py`, written with the modelling API (`tests/fixtures.rs`),
  match build123d's measurements on OCCT in `comparisons/reference.json` as `compare.py` judges
  them, apart from the ones listed there as known to differ.
- Parts built as an agent builds them (`tests/workflows.rs`): from sketches, primitives and
  patterns, selecting entities and finding them again by id in the next run, match build123d's
  volume and area, mesh within the chord, and survive being written to STEP and read back.
- The CAD model scripts of build123d, written with the modelling API (`tests/models/`): a smoke
  test, the electric toothbrush, the robot vacuum and the mechanical pencil. Each part is valid, has
  a positive volume, is the number of solids the script gives, and meshes closed with triangles on
  every face, as the scripts' runner checks; the toothbrush has its 28 parts, the vacuum its 52 and
  the pencil its 16. The ports leave out the fillet of the vacuum swing arm's outer face, and the
  pencil's engraved text and its clip's rounded end; the pencil's spring is checked but not meshed.
  Ignored for now: the whole toothbrush and its front shell, which fails a cut; its rear shell and
  button membrane, which take over a minute unoptimised; and the whole vacuum, its body and the
  pencil, which do not finish.
- Parts of the corpus built again through the modelling API (`tests/rebuilt.rs`) match the file's
  part: the same faces of each kind, and the same volume, area, centre and box.
- `examples/sweep.rs` runs the same workflow on the whole corpus and writes `corpus.tsv`, committed
  so that a change shows as a diff. The committed file has counts and failures only; `--full` adds
  `tolerances_changed`, `area_change` and the timings, which are never asserted. `areas_s` is the
  cost of the area check, measuring every face twice, not of the workflow.
- `examples/facet_booleans.rs` meshes each part in the corpus into a `golf_facets` body, runs
  Booleans of it with moved copies and of bad input, and writes `facet_booleans.tsv`, committed in
  the same way. `volumes_off` counts the volume checks off by more than 1e-9 of the part's volume;
  `--full` adds triangle counts, the time, the worst volume check, the volumes in refusals and the
  worst bad input accepted.
