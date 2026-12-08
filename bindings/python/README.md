# Python bindings

Python bindings (pyo3), built into wheels for each platform.

- `golf_py`: the modelling API (`golf::modelling_api`) in Python, written by `bindings/golf_bind`
  from its descriptions, `golf_py.compat`, build123d's names over it (`golf_py/compat.py`), and
  `golf_py.system`, which builds and runs system models (`golf_py/system.py`).
- `golf_py.pyi`: its stub, written by `buck2 run oss//bindings/golf_bind:stub`.
- `golf_py.so` is built by `golf/comparisons/build_golf_py.sh` into this folder and not committed.
