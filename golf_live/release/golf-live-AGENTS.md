# Agent instructions

This repository distributes the design-once plugin.

## Using golf

- Start with the [golf skill](plugins/design-once/skills/golf/SKILL.md) for a CAD task or supplied
  model. It covers the first frame, project directory, renderer, and host-specific workflow.
- For installation, updates, or channel changes, read the
  [design-once skill](plugins/design-once/skills/design-once/SKILL.md). It covers build
  compatibility, user approval, marketplace changes, and installation failures.
- The installed plugin's [golf.json](plugins/design-once/skills/design-once/golf.json) identifies
  its release, platform build IDs, channel, protocol, and exact install command. Use it with the
  installation skill rather than selecting a build from the release list.
- Follow the entry skill's links to `golf-cad`, `golf-review`, or `golf-pages` for the task. Do not
  load every skill before opening a supplied model.

## Maintaining this marketplace

- Publication replaces the plugin and documentation in this repository.
- Keep `README.md` focused on human installation and first use. Keep agent procedures in the skills
  linked above.
