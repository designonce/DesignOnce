---
name: design-once
description: Installs, updates or switches the channel of golf. Load when golf is missing for a CAD task, for an install, update or channel request, or for /design-once; not for modelling with a working golf (use golf), 2D drawings, PCB layout, game meshes or generic 3D art.
---

# design-once

The plugin supplies the skills. Use [golf](../golf/SKILL.md) for the model and first frame;
`golf setup --check` checks page capabilities on request or after failure. Run installation in the
main session, not a subagent. A CAD task, a golf request or `/design-once` is the signal to install
if golf is missing. On the user's own computer, install only after they agree to golf's setup
question ([golf](../golf/SKILL.md) step 2); in a hosted workspace, say in one line that you are
installing the golf CAD command-line tool and continue. Ask before replacing or changing the channel
of a working golf. ChatGPT Chat cannot install golf: suggest Codex or ChatGPT Work.

1. Run `golf --version` if available. It prints
   `<version> (build <id>, protocol <n>, channel <channel>)`; an unpackaged build may print
   `build none`. If missing, go to step 3 for a requested channel, step 4 for a requested plugin
   update, or step 5 to install this plugin's golf. Read `golf.json` **next to this SKILL.md** if
   present. Published JSON contains `version`, `build_id` (`linux` and/or `windows`), `channel`,
   `protocol`, `install` (the exact install command), `commit`, and, on branch channels only,
   `fallback_release` (the GitHub release metadata URL). `golf context` also reports `channel`.
   Select the current platform's build id; do not infer it from the version.

2. For a working golf, if the version line lacks channel or protocol (older golf), stop. Otherwise
   compare the platform build id, channel and protocol with `golf.json`:

   | Installed golf                                                                           | Action                                                                                                                                                                                                                            |
   | ---------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | Same build id, channel and protocol                                                      | Continue.                                                                                                                                                                                                                         |
   | Different id, same channel and protocol                                                  | For an update request, go to step 4. Otherwise say in one line that the build differs; continue, using `golf docs` for version-specific references.                                                                               |
   | Different channel or protocol; or no channel or protocol in an older golf's version line | Stop. Offer: install the **exact** golf from this plugin's `golf.json`; switch the plugin to the channel matching installed golf; or continue with `golf docs` only for modelling and review (page work needs a matching plugin). |

   Never change a working golf without the user's choice. If JSON is present but the platform id is
   missing, or golf reports `build none`, do not claim a match: offer the same choices.

3. Plugins and marketplaces change only by the user's choice. In Claude Code and the Claude app,
   give the user the commands or controls below for them to run; in Codex, show the commands and run
   them only after the user agrees. Each plugin's `golf.json` names its own channel's build, so the
   installed plugin needs no channel argument. A requested channel (`full`, `beta`, or
   `branch-<name>`) only changes which plugin is installed: select the matching plugin before
   changing golf. Full is `design-once@design-once`; beta is `design-once-beta@design-once`. Both
   are in the `design-once` marketplace, registered from `designonce/DesignOnce`. Uninstall the
   other plugin first: both provide a `golf` skill. In Claude Code, use `/plugin` → Installed to
   uninstall, `/plugin marketplace add designonce/DesignOnce` if it is not registered, then
   `/plugin install design-once-beta@design-once` or `/plugin install design-once@design-once`. In
   the Claude app, use Customize → Plugins to remove the other plugin and add the selected one. In
   Codex, use `codex plugin marketplace add designonce/DesignOnce`, then
   `codex plugin add design-once-beta@design-once` or `codex plugin add design-once@design-once`.
   For a branch release, register `designonce/golf-live` without removing the stable marketplace.
   Install `design-once-<name>@golf-live`, where `<name>` is the complete sanitized branch suffix
   (including its hash). Disable the stable or beta plugin while testing: both provide a `golf`
   skill. On exit, disable or uninstall the branch plugin and re-enable the stable one. Keep the
   working golf until the user chooses a replacement. Read **the selected installed plugin's**
   adjacent `golf.json`; install its build if golf is missing. Ask before replacing a working golf.
   If the channel already matches, keep the plugin and golf unless the user requests an update.

4. Marketplace auto-update is off by default. For a same-channel update the user requested, refresh
   the selected marketplace first, by the same rule as step 3. For full or beta, use
   `/plugin marketplace update design-once`, then `/plugin update design-once@design-once` or
   `/plugin update design-once-beta@design-once` in Claude Code. For a branch, use
   `/plugin marketplace update golf-live`, then `/plugin update design-once-<name>@golf-live`. In
   the Claude app, use the marketplace and plugin update controls. In Codex, run
   `codex plugin marketplace upgrade design-once` (or `golf-live` for a branch), then repeat
   `codex plugin add` for the selected plugin. Read its updated `golf.json`. Install golf if
   missing; ask before replacing a working golf. If a branch ref disappears, an installed copy may
   remain cached, but updates fail. Offer a live branch or stable plugin; do not choose for the
   user.

5. When golf is missing, install the exact build in this plugin's `golf.json` once the user has
   agreed to the setup question, or after the one-line notice in a hosted workspace. For a working
   golf, ask before replacement or a channel change. Then run the `install` command from the
   directory containing this skill's `golf.json`; it needs uv. A full release installs from PyPI
   with `uv tool install`. Beta and branch releases run their bundled installer script with CPython
   3.11 or newer: it checks the SHA-256 digest from PyPI for beta or from the golf-live Pages index
   for a branch, retains the original wheel for project environments and installs it. Verify
   `golf --version` against the recorded platform build ID. Linux x86_64 requires glibc 2.34 or
   newer. Windows x64 and macOS 11 or newer on Apple silicon are also supported; branch releases
   have no macOS wheel.

   If DNS, a connection failure or a host block prevents access to the golf-live Pages index, the
   branch installer tries the branch channel's exact GitHub release. It verifies both the launcher
   and the platform wheel. Report when this fallback runs. A reachable 404, missing version,
   incompatible wheel, bad hash or invalid metadata stops installation. Beta has no GitHub fallback;
   report a PyPI failure instead.

6. If called by [golf](../golf/SKILL.md), return to its next step after installation. If called
   directly, read golf for the first-model steps. Read
   [install failures](reference/install-failures.md) only after an install failure.
