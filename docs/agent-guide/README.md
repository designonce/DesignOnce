<!-- Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Agent guide

This static page explains golf_live and Cinema JS for agents using the full or nightly plugin. The
source links point to public main. The publishing job stamps the published page with its source
revision. The local source shows a preview label. Keep the two `data-publication` markers for the
publisher.

From the repository root, serve only this folder:

```sh
python3 -m http.server 8765 --bind 127.0.0.1 --directory docs/agent-guide
```

Open <http://127.0.0.1:8765/>. No build, JavaScript, external fonts, or package installation is
necessary. The page remains readable without network access. Source links need network access.

The content comes from `golf_live/README.md`, the design-once entry skill, the rendered live and
artifact skills, and `cinema_js/README.md`. Those paths are relative to the repository root. This
page is an overview. The installed skills and `golf docs` supply the detailed command contract. For
changes that affect this guide, update it in the same change as the code, as `AGENTS.md` requires.
