<!-- Copyright (C) 2026 Admix Pty. Ltd. -->

<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Design once

Design once provides skills for CAD modelling, STEP import, measurement, review, and live 3D views
with golf. The skills route modelling to golf, with focused guidance for CAD work, reviews, and
interactive pages. The plugin runs nothing when a session starts; commands run only when a skill is
used.

When a CAD task needs golf, the installer skill installs the exact `design-once` release named in
its `golf.json` as the `golf` CLI with `uv`. Full releases install from PyPI with `uv tool install`.
Beta and branch releases run the bundled `scripts/wheel_cache.py`, which downloads from the Design
Once package index, can fall back to the matching GitHub release, and verifies wheel hashes before
installing. The full plugin ships no scripts.

In Claude Code, install from the `design-once` marketplace in `designonce/DesignOnce`:

```text
/plugin marketplace add designonce/DesignOnce
/plugin install design-once@design-once
```

For beta, install `design-once-beta@design-once` instead. In Codex, run
`codex plugin marketplace add designonce/DesignOnce`, then `codex plugin add` with the same ID.
Uninstall the other plugin first: both provide a `golf` skill. A plugin from the old `golf-live`
marketplace gets no updates: uninstall it and remove that marketplace first.

A CAD request, `/design-once`, or “use golf” installs missing golf after a one-line notice;
replacing a working golf or changing its channel needs the user's choice.

To update, refresh the `design-once` marketplace and update this plugin in the host's plugin
manager. To remove it, remove the selected plugin in that manager; remove the CLI separately with
`uv tool uninstall design-once` if it is no longer needed. See the
[marketplace README](../../README.md) for human installation and first-use instructions. The plugin
is licensed under MIT OR Apache-2.0.

## Privacy, terms and support

The plugin and golf collect no telemetry. The [Privacy Policy] and [Terms of Use] apply to this
plugin. For questions and bug reports, use the [issue tracker]; for security reports, follow the
[private reporting instructions].

[issue tracker]: https://github.com/designonce/DesignOnce/issues
[privacy policy]: https://github.com/designonce/DesignOnce/blob/main/PRIVACY.md
[private reporting instructions]: https://github.com/designonce/DesignOnce/blob/main/SECURITY.md
[terms of use]: https://github.com/designonce/DesignOnce/blob/main/TERMS.md
