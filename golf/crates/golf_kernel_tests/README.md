# golf_kernel_tests

Kernel end-to-end tests: whole workflows on real files.

## Pcurve fitting benchmark

`example-pcurve_fits` compares least squares and Hermite fitting with uniform sampling and marching.
It checks each result against independently projected points and records errors, spline size and
per-fit timings. Pass STEP paths to restrict the input; otherwise it uses the STEP corpus.

```sh
buck2 run -m release oss//golf/crates/golf_kernel_tests:example-pcurve_fits -- \
  --input-tolerances --tolerance 1e-9 --max-spans 16384 --repeats 3 \
  --out /tmp/pcurve-fits.tsv
```

`--limit` selects at most that many numerical fits per file (64 by default). `--cases FILE` replays
the file/part/face/edge identifiers from a previous TSV. `--strict-target`, with
`--input-tolerances`, uses the same preferred targets without accepting results within input
uncertainty.
