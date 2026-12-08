# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Mirror site.rs's stage and full-page HTML rewrites in the browser Site fixture."""

import sys
from pathlib import Path

mode, source, output = sys.argv[1:]
html = Path(source).read_text()
if mode == "stage":
    html = (
        html.replace('<html lang="en">', '<html lang="en" data-live-mode="site">', 1)
        .replace('src="./stage.js"', 'src="./viewer/stage.js"')
        .replace("</body>", '  <a id="full-page" href="./live.html">Full live page</a>\n  </body>')
    )
elif mode == "live":
    html = (
        html.replace('<html lang="en">', '<html lang="en" data-live-mode="site">', 1)
        .replace('href="report-style.css"', 'href="viewer/report-style.css"')
        .replace('href="live.css"', 'href="viewer/live.css"')
        .replace('src="live.js"', 'src="viewer/live.js"')
    )
else:
    raise ValueError(f"unknown Site page: {mode}")
Path(output).write_text(html)
