---
name: design-once
description: Installs, updates or switches the channel of golf. Load when golf is missing for a CAD task, for an install, update or channel request, or for /design-once; not for modelling with a working golf (use golf), 2D drawings, PCB layout, game meshes or generic 3D art.
---

# design-once

The plugin supplies the skills. Use [golf](../golf/SKILL.md) for the model and first frame;
`golf setup --check` checks page capabilities on request or after failure. Run installation in the
main session, not a subagent. A CAD task, a golf request or `/design-once` is the signal to install
if golf is missing: say in one line that you are installing the golf CAD command-line tool and
proceed without asking again. Ask before replacing or changing the channel of a working golf.
ChatGPT Chat cannot install golf: suggest Codex or ChatGPT Work.

1. Run `golf --version` if available. It prints
   `<version> (build <id>, protocol <n>, channel <channel>)`; an unpackaged build may print
   `build none`. If missing, go to step 3 for a requested channel, step 4 for a requested plugin
   update, or step 5 to install this plugin's golf. Read `golf.json` **next to this SKILL.md** if
   present. Published JSON contains `version`, `build_id` (`linux` and/or `windows`), `channel`,
   `protocol`, `install` (the exact install command), `commit`, and, on moving channels,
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

3. Each plugin's `golf.json` names its own channel's build, so the installed plugin needs no channel
   argument. A requested channel (`full`, `nightly`, or `branch-<name>`) only changes which plugin
   is installed: select the matching plugin before changing golf. Full is `design-once@golf-live`;
   nightly is `design-once-nightly@golf-live`. Install from the registered `golf-live` marketplace.
   If it does not list nightly, replace its registration with `designonce/golf-live#nightly` in
   Claude Code or `designonce/golf-live@nightly` in Codex; that registration lists only nightly.
   Uninstall the other plugin first: both provide a `golf` skill. In Claude Code, use `/plugin` →
   Installed to uninstall, `/plugin marketplace add` to register the source, then
   `/plugin install design-once-nightly@golf-live` or `/plugin install design-once@golf-live`. In
   the Claude app, use Customize → Plugins to remove the other plugin and add the selected one. In
   Codex, use `codex plugin marketplace add` to register the source, then
   `codex plugin add design-once-nightly@golf-live` or `codex plugin add design-once@golf-live`. For
   an old nightly registration with `design-once`, uninstall `design-once`, refresh the marketplace,
   then install `design-once-nightly@golf-live` from the same registration. Moving to the default
   marketplace is optional and works only once it lists both plugins. Keep the working golf until
   the user chooses a replacement. For a branch release, replace the `golf-live` marketplace with
   `designonce/golf-live#plugin/branch-<name>` in Claude or
   `designonce/golf-live@plugin/branch-<name>` in Codex, and install `design-once@golf-live`.
   Replace that marketplace with the default one when leaving the branch. Read **the selected
   installed plugin's** adjacent `golf.json`; install its build without asking only if golf is
   missing. Ask before replacing a working golf. If the channel already matches, keep the plugin and
   golf unless the user requests an update.

4. Marketplace auto-update is off by default. For a same-channel update, refresh the `golf-live`
   marketplace first. In Claude Code, use `/plugin marketplace update golf-live`, then
   `/plugin update design-once-nightly@golf-live` or `/plugin update design-once@golf-live` for the
   selected plugin. In the Claude app, use the marketplace and plugin update controls. In Codex, run
   `codex plugin marketplace upgrade golf-live` for a Git marketplace, then repeat
   `codex plugin add` for the selected plugin. Read its updated `golf.json`. Install golf without
   asking if missing; ask before replacing a working golf. If an exact branch build is unavailable,
   say so and offer a plugin update or a switch to nightly. Do not install another branch pointer
   without the user's choice.

5. When golf is missing, install the exact build in this plugin's `golf.json` without another
   question. For a working golf, ask before replacement or a channel change. Then run the `install`
   command from the directory containing this skill's `golf.json`. Use a CPython 3.11 or newer
   interpreter and uv. The bundled `scripts/wheel_cache.py` checks the registry's SHA-256 digest,
   retains the original wheel for project environments and installs it. Verify `golf --version`
   against the recorded platform build ID. Linux x86_64 requires glibc 2.34 or newer. Windows x64 is
   also supported.

   If DNS, a connection failure or a host block prevents access to designonce.github.io, the
   installer tries the moving channel's exact GitHub release. It verifies both the launcher and the
   platform wheel. Report when this fallback runs. A reachable 404, missing version, incompatible
   wheel, bad hash or invalid metadata stops installation.

6. If called by [golf](../golf/SKILL.md), return to its next step after installation. If called
   directly, read golf for the first-model steps. Read
   [install failures](reference/install-failures.md) only after an install failure.
