<!-- Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 -->

[![Golf by DesignOnce · A parametric stand](https://raw.githubusercontent.com/designonce/DesignOnce/main/docs/brand/python-v1.png)](https://www.designonce.ai/golf/)

# Golf · CAD in Python

Need a taller stand? Change one number in a Python function. The `design-once` package installs the
`golf` command to build parts, inspect them in 3D and export STEP files.

[Golf website](https://www.designonce.ai/golf/) ·
[Command guide](https://github.com/designonce/DesignOnce/tree/main/golf_live) ·
[DesignOnce](https://www.designonce.ai/)

## Install Golf

You need Git, [uv](https://docs.astral.sh/uv/) and Python 3.11 or later. Golf runs on Linux x86-64
(glibc 2.34+), Windows x64 and macOS 11+ on Apple silicon.

```sh
uv tool install design-once
```

Use `uv tool install` to make `golf` available across projects. You can also use
`pip install design-once` inside a virtual environment.

## Build a stand

```sh
golf init --directory stand
cd stand
golf build
golf live open
```

`golf init` sets up the
[Python bindings](https://github.com/designonce/DesignOnce/tree/main/bindings/python/golf_py) in
your project. The browser shows a 10 × 10 × 4 mm block. Open `src/stand/model.py` to see how the
`build` function sets its height.

```python
def build(height=4):
    return Stand(golf_py.Part.cuboid(10, 10, height), "aluminium")
```

Try a 6 mm version in a separate folder. Run the starter analysis to measure its volume.

```sh
golf build --param height=6 --out build/stand-6mm
golf analyse stand.visibility:analyse --model build/stand-6mm
```

The result shows a volume of **600 mm³**. To export the original 4 mm model, run `golf export step`.
Look for `build/exports/stand.step`.

## Start from your own design

In a new directory, run `golf init path/to/assembly.step` with the path to your file. Then run
`golf build` and `golf live open` to inspect the assembly.

To work with Claude or Codex, install the
[design-once plugin](https://github.com/designonce/DesignOnce/blob/main/golf_live/release/marketplace-README.md).
You can ask it to measure a part or change a mounting pattern.

Golf is open source under the MIT or Apache-2.0 license. Its APIs change often.
[Report a problem](https://github.com/designonce/DesignOnce/issues).
