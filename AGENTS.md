# Agent instructions

Full is `design-once@design-once`; beta is `design-once-beta@design-once`. Both are in
`designonce/DesignOnce`. Branch plugins are in `designonce/golf-live`, as
`design-once-<name>@golf-live` for tag `branch-<name>`. Keep the stable marketplace registered, but
disable its plugin while testing a branch: duplicate `golf` skills can trigger. Ask before replacing
a working golf.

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

- Full and beta publish to `plugin/full` and `plugin/beta` in DesignOnce. Its main catalogs list
  both. Branch publication replaces `plugin/branch-<name>` in golf-live. Its main catalogs list all
  active branch plugins, each from a `git-subdir` ref. The branch ref holds the plugin under
  `plugins/design-once/` and catalogs listing only `design-once-<name>`. Both manifests carry the
  build version (Codex uses `-dev.`); `skills/design-once/golf.json` names the exact wheel version,
  build IDs and branch Pages index. The source plugin directory and wheel name remain `design-once`.
- Keep `README.md` focused on human installation and first use. Keep agent procedures in the skills
  linked above.
