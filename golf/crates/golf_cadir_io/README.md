# golf_cadir_io

Golf reads a self-contained CADIR v11 JSON file. The person with the source file runs the converter
separately, with access to any companion parts.

```sh
cadmpeg dump part.CATPart -o part.cadir.json
```

Check the converter's diagnostics and fidelity report before passing the JSON on. Check that
`ir_version` is `"11"`. The published 0.6.12 binary produced version 10 in our tests. We used
[revision 47e9620](https://github.com/cadmpeg/cadmpeg/tree/47e96208289bb0ef42d7f1a12f6adc7c61c5c818)
for the v11 examples. Only the producer needs Cadmpeg.

```python
import golf_py

result = golf_py.import_cad_file("part.cadir.json")
for warning in result.warnings():
    print(warning)
if result.is_complete():
    assembly = result.assembly
```

Use `golf_py.import_cadir_file(path)` for another filename or `golf_py.import_cadir(data)` for
bytes. Rust callers can use `read_path` or `read`. Golf reads only the JSON. Completeness covers the
visible geometry supplied in that document. Golf cannot detect losses that happened during
conversion. See the [reader contract](CONTRACT.md) for supported geometry and limits.

## Fixtures

The two JSON fixtures are dumps of the project's own STEP inputs in `golf_test_data/data/admix`,
under the same MIT OR Apache-2.0 terms. From that directory run
`cadmpeg dump cube_block.step -o cube.cadir.json` and
`cadmpeg dump csink_thru.step -o csink_thru.cadir.json` at the revision above. The tests modify
copies in memory to exercise cavities, placements and design records.

The 256 MiB limit leaves room for native data in larger assemblies. A 2 MB boiler STEP file produced
8 MB of JSON, and the 66 KB SolidWorks gear plate produced almost 1 MB. We tested the full gear
plate and boiler dumps locally. The committed fixtures use only project-owned inputs and omit those
third-party files and their embedded native data.
