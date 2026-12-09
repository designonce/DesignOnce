<!-- Copyright (C) 2026 Admix Pty. Ltd. -->

<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Design once

Design once provides skills for CAD modelling, STEP import, measurement, review, and live 3D views
with golf. The skills route modelling to golf, with focused guidance for CAD work, reviews, and
interactive pages. The plugin runs nothing when a session starts; commands run only when a skill is
used.

When a CAD task needs golf, the installer skill downloads the exact `design-once` wheel with its
bundled `scripts/wheel_cache.py`. Full releases use PyPI; nightly and branch releases use the Design
Once package index and can fall back to the matching GitHub release. The installer verifies wheel
hashes before installing the `golf` CLI with `uv`.

In Claude Code, install from the marketplace:

```text
/plugin marketplace add designonce/golf-live
/plugin install design-once@golf-live
```

For nightly, install `/plugin install design-once-nightly@golf-live` from the registered `golf-live`
marketplace. If it does not list nightly, replace its registration with
`designonce/golf-live#nightly` in Claude Code or `designonce/golf-live@nightly` in Codex; that
registration lists only nightly. Uninstall the other plugin first: both provide a `golf` skill. On
an old nightly registration, uninstall `design-once`, refresh the marketplace, and install
`design-once-nightly@golf-live` from that registration. Moving to the default marketplace is
optional once it lists both plugins.

A CAD request, `/design-once`, or “use golf” installs missing golf after a one-line notice;
replacing a working golf or changing its channel needs the user's choice.

To update, refresh the `golf-live` marketplace and update this plugin in the host's plugin manager.
To remove it, remove the selected plugin in that manager; remove the CLI separately with
`uv tool uninstall design-once` if it is no longer needed. See the
[marketplace README](../../README.md) for human installation and first-use instructions. The plugin
is licensed under MIT OR Apache-2.0.
