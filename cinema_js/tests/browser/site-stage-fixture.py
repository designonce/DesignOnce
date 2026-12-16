# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Mirror site.rs's rewrite of the stage HTML in the browser Site fixture."""

import sys
from pathlib import Path

source, output = sys.argv[1:]
html = Path(source).read_text()
html = html.replace('<html lang="en">', '<html lang="en" data-live-mode="site">', 1).replace(
    'src="./stage.js"', 'src="./viewer/stage.js"'
)
Path(output).write_text(html)
