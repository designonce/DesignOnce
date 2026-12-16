<!-- Copyright (C) 2026 Admix Pty. Ltd. -->

<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Design once

Design once provides skills for CAD modelling, STEP import, measurement, review, and live 3D views
with golf. The skills route modelling to golf, with focused guidance for CAD work, reviews, and
interactive pages. The plugin runs nothing when a session starts; commands run only when a skill is
used.

When a CAD task needs golf, the installer skill installs the exact `design-once` release named in
its `golf.json` as the `golf` CLI with `uv`. Full releases install from PyPI with `uv tool install`.
Beta and branch releases run the bundled `scripts/wheel_cache.py`, which verifies wheel hashes
before installing. Beta downloads from PyPI. Branch releases download from the Design Once package
index and can fall back to the matching GitHub release. The full plugin ships no scripts.

In Claude Code, install from the `design-once` marketplace in `designonce/DesignOnce`:

```text
/plugin marketplace add designonce/DesignOnce
/plugin install design-once@design-once
```

For beta, install `design-once-beta@design-once` instead. In Codex, run
`codex plugin marketplace add designonce/DesignOnce`, then `codex plugin add` with the same ID. For
a branch `branch-foo`, keep the DesignOnce marketplace registered and add `designonce/golf-live`. In
Claude Code run `/plugin marketplace add designonce/golf-live`, then
`/plugin install design-once-foo@golf-live`. In Codex run
`codex plugin marketplace add designonce/golf-live`, then
`codex plugin add design-once-foo@golf-live`. Use the complete sanitized suffix, including its hash.
Disable the stable or beta plugin while testing: duplicate `golf` skills can trigger. Start a new
session after disabling the stable plugin. A cloud session with a limited network must allow
`designonce.github.io`. Claude Chat loads the skills but cannot run golf. The plugin and golf wheels
come from GitHub; project dependencies still come from a package registry.

A CAD request, `/design-once`, or “use golf” starts golf's setup; see
[Changes to your computer and project](#changes-to-your-computer-and-project). Replacing a working
golf or changing its channel needs the user's choice.

## Changes to your computer and project

When you use golf, the plugin makes lasting changes. On your own computer, the agent asks you once
before it makes them, the first time it sets up golf in a project. If you agree, it:

- installs the `golf` command-line tool with `uv tool install`. `uv tool uninstall design-once`
  removes it.
- runs `golf init` in the project. This creates or updates `pyproject.toml`, `.gitignore`, `src/`
  and a `.venv/` folder.
- in Claude Code, adds two hooks to `.claude/settings.local.json` in the folder where Claude Code
  started, when the live page opens. The `Stop` hook lets the page confirm that it reaches the agent
  when you first open it. The `UserPromptSubmit` hook adds what you selected on the page to your
  next message. `golf live hook --remove` removes both.

In a hosted workspace, such as remote Claude Code, Claude chat or ChatGPT Work, the agent makes the
same changes after a one-line notice. The agent installs or removes plugins and marketplaces only
when you ask for a channel change or an update.

To update full or beta, refresh `design-once` and update the selected plugin. For `branch-foo`, run
`/plugin marketplace update golf-live`, then `/plugin update design-once-foo@golf-live` in Claude
Code. In Codex run `codex plugin marketplace upgrade golf-live`, then
`codex plugin add design-once-foo@golf-live`. If a branch ref disappears, an installed copy may stay
cached, but updates fail. On exit, disable the branch plugin and re-enable the stable one. Keep the
installed CLI until you choose a different build. To remove a plugin, use the host's plugin manager;
remove the CLI separately with `uv tool uninstall design-once` if it is no longer needed. See the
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
