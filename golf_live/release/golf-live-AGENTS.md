# Agent instructions

Full is `design-once@golf-live`; nightly is `design-once-nightly@golf-live`. Install from the
registered `golf-live` marketplace. If it does not list nightly, replace its registration with
`designonce/golf-live#nightly` in Claude Code or `designonce/golf-live@nightly` in Codex; that
registration lists only nightly. Install only one plugin: both contain a `golf` skill. On an old
nightly registration, uninstall `design-once`, refresh the marketplace, then install
`design-once-nightly@golf-live` from the same registration. Moving to the default marketplace is
optional once it lists both. Ask before replacing a working golf. Branch releases use a separate
marketplace branch with the `design-once` ID.

## Using golf

- Start with the selected installed plugin's golf skill for a CAD task or supplied model. It covers
  the first frame, project directory, renderer, and host-specific workflow.
- For installation, updates, or channel changes, read the selected installed plugin's
  `skills/design-once/SKILL.md`. Its adjacent `golf.json` identifies the exact build and channel.
  Ask before replacing a working golf. On this repository branch, the source files are
  [design-once](plugins/design-once/skills/design-once/SKILL.md) and
  [golf.json](plugins/design-once/skills/design-once/golf.json). Main's links describe full, not an
  installed nightly plugin.
- Follow the entry skill's links to `golf-cad`, `golf-review`, or `golf-pages` for the task. Do not
  load every skill before opening a supplied model.

## Maintaining this marketplace

- Publication replaces the plugin and documentation in this repository. Main lists both plugin IDs;
  the nightly branch lists only `design-once-nightly`. Branch releases list only `design-once`.
- Keep `README.md` focused on human installation and first use. Keep agent procedures in the skills
  linked above.
