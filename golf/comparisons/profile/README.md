# Profiling

`sweep.sh` builds the corpus sweep in release and records it on some files of `golf_test_data` with
`perf`. It copies the binary next to the output, so a later build does not change what `perf report`
reads.

```bash
golf/comparisons/profile/sweep.sh /tmp/multifeature2.data admix/multifeature2.step
# functions by the time spent in themselves
perf report -i /tmp/multifeature2.data --stdio --no-children --no-inline -g none -F overhead,sym --percent-limit 1
# the same, only in stacks through a function, as shares of those stacks
perf report -i /tmp/multifeature2.data --stdio --no-children --no-inline -g none -F overhead,sym \
  --parent=face_meshes -x --percentage relative --percent-limit 1
```

A Python script is recorded through `run.sh`. `-X perf` names the Python functions in the stacks;
libpython has no frame pointers, so the stacks need `--call-graph dwarf`:

```bash
perf record --call-graph dwarf -o /tmp/py.data -- golf/comparisons/run.sh -X perf script.py
```

`heaptrack` records only the process it starts, so it is given the interpreter itself, with
`run.sh`'s environment:

```bash
cd golf/comparisons
env -u PYTHONPATH LD_LIBRARY_PATH="$(dirname "$(gcc -print-file-name=libstdc++.so.6)"):$PWD/.libs" \
  PYTHONPATH="$PWD:$PWD/../../bindings/python" \
  heaptrack --record-only -o /tmp/py "$(readlink -f .venv/bin/python)" script.py
heaptrack_print -f /tmp/py.zst -n 10
```

- `perf` records only user space when `kernel.perf_event_paranoid` is 2, which is enough here.
- Release builds keep function names but inline small functions into their callers, so time "in
  itself" can include work done by inlined callees. `--no-inline` keeps `perf report` fast;
  `perf annotate` shows the instructions inside one function.
- The sweep runs its stages on rayon's threads, so the shares including callees are mostly rayon
  frames. Read the list by time in itself first.
