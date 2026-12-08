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
   | Different id, same channel and protocol                                                  | Say in one line that the build differs; continue, using `golf docs` for version-specific references.                                                                                                                              |
   | Different channel or protocol; or no channel or protocol in an older golf's version line | Stop. Offer: install the **exact** golf from this plugin's `golf.json`; switch the plugin to the channel matching installed golf; or continue with `golf docs` only for modelling and review (page work needs a matching plugin). |

   Never change a working golf without the user's choice. If JSON is present but the platform id is
   missing, or golf reports `build none`, do not claim a match: offer the same choices.

3. For a requested channel (`full`, `nightly`, or `branch-<name>`), **switch the plugin marketplace
   first**; do not install nightly golf under a full plugin. Each channel has its own branch of
   `designonce/golf-live`: default branch for full, `nightly` for nightly, `plugin/branch-<name>`
   for branch releases. Remove the old `design-once` plugin first so two copies cannot compete; then
   add/select the new marketplace branch and install its `design-once` plugin. In Claude Code, use
   `/plugin` → Installed to uninstall, `/plugin marketplace add` with the chosen repository/ref,
   then `/plugin install design-once@golf-live`. In the Claude app use Customize → Plugins → Add
   marketplace; in Codex use that branch's plugin marketplace. Read **the new plugin's**
   `golf.json`. If golf is missing, install that build without asking; ask before replacing a
   working golf. If the channel already matches, keep the plugin and installed golf unless the user
   asked to update or replace them.

4. Marketplace auto-update is off by default. For an update on the same channel, in Claude Code run
   `/plugin marketplace update golf-live` (or use `/plugin`'s update control), then update/reinstall
   `design-once`; in the Claude app or Codex use the marketplace update control and update the
   plugin. Read its updated `golf.json`. Install it without asking if golf is missing; ask before
   replacing a working golf. An expired branch build or an unavailable/different exact branch build
   cannot be installed: say the build is no longer available and offer updating the branch plugin or
   switching to nightly; do not silently install the current branch pointer.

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
