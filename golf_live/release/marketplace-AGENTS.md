# Agent instructions

Full is `design-once@design-once`; beta is `design-once-beta@design-once`. Both are in the
`design-once` marketplace registered from `designonce/DesignOnce`. Install only one plugin: both
contain a `golf` skill. A plugin from the old `golf-live` marketplace gets no updates: uninstall it,
remove that marketplace, and register `designonce/DesignOnce`. Ask before replacing a working golf.
Branch releases use the marketplace registration `designonce/DesignOnce#plugin/branch-<name>`
(Claude Code) or `designonce/DesignOnce@plugin/branch-<name>` (Codex), with the `design-once` ID.

## Using golf

- Start with the selected installed plugin's golf skill for a CAD task or supplied model. It covers
  the first frame, project directory, renderer, and host-specific workflow.
- For installation, updates, or channel changes, read the selected installed plugin's
  `skills/design-once/SKILL.md`. Its adjacent `golf.json` identifies the exact build and channel.
  Ask before replacing a working golf. On this branch, the source files are
  [design-once](plugins/design-once/skills/design-once/SKILL.md) and
  [golf.json](plugins/design-once/skills/design-once/golf.json).
- Follow the entry skill's links to `golf-cad`, `golf-review`, or `golf-pages` for the task. Do not
  load every skill before opening a supplied model.

## Maintaining this marketplace

- Publication replaces the plugin and documentation on this branch, one of the `plugin/<channel>`
  branches of designonce/DesignOnce. The default branch lists both plugin IDs, each from its branch:
  `plugin/full` and `plugin/beta` list only their own plugin, and branch releases list only
  `design-once`.
- Keep `README.md` focused on human installation and first use. Keep agent procedures in the skills
  linked above.
