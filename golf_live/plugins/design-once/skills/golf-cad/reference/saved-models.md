# Saved models

`golf build` publishes a model in its configured directory or the directory given by `--out`. The
manifest identifies one private pickle by its SHA-256. The pickle contains the model and its
populated caches. A rebuild publishes to the same directory. A failed build preserves the last
successful publication.

Use `--model` to select a saved model for analysis, inspection, rendering or export. To keep two
alternatives, give them different output directories. Commands can read either model after a live
worker or page server restarts.

Geometry queries read the native geometry in the pickle. Python analyses load the complete model
value. Use `golf export transfer --out build/exports/model.golf-transfer` to write a viewer file.
Viewing or publishing the model also generates the transfer when needed. Keep data needed to
interpret the geometry on the returned model.

Use `pickle.load` only with a trusted model. To use it directly, make the matching Golf runtime and
the model's Python modules importable. The runtime supplies `golf_live_worker` and `golf_py`. If
Golf loaded a class by file path under a private module name, use `golf analyse` or the pytest
`model` fixture instead. They load these files from the project.

Each saved report records the fingerprints of its inputs. When a referenced model changes, the
project catalog marks the report stale and stops serving its overlays. Run the analysis again to
update the report. Use Git to review changes to builders, analyses and authored pages.

A native snapshot can hold up to 2 GiB before and after compression. Rebuild the model after
changing Golf builds.
