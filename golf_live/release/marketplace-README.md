# design-once

Create and edit CAD models with Claude or Codex. The **design-once** marketplace in
[designonce/DesignOnce](https://github.com/designonce/DesignOnce) offers **design-once** (full) and
**design-once-beta**. Install only one: both provide a `golf` skill. Then describe the part you want
or attach a STEP file to review.

## Setup

### Anthropic

#### Claude CLI

```sh
claude plugin marketplace add designonce/DesignOnce && claude plugin install design-once@design-once
```

For beta, install `design-once-beta@design-once` instead. Uninstall the other plugin first.

#### Claude Web/Desktop

1. Open **Plugins** (or **Customize → Plugins** in older versions).
2. Select **Add → Add marketplace → Add from a repository**.
3. Paste the repository URL.
   ```
   https://github.com/designonce/DesignOnce
   ```
4. **Sync automatically**
5. Open **design-once** for full or **design-once-beta** for beta and select **Add**. Remove the
   other plugin first.

______________________________________________________________________

### OpenAI

#### Codex CLI

```sh
codex plugin marketplace add designonce/DesignOnce && codex plugin add design-once@design-once
```

For beta, install `design-once-beta@design-once` instead. Remove the other plugin first.

#### ChatGPT Desktop

> If your organization restricts marketplace sources, ask your admin to allow this repository.

1. Open **Plugins**.
2. Select **Add** -> **Add a marketplace**.
3. Paste the repository URL and click **Add marketplace**.
   ```
   https://github.com/designonce/DesignOnce.git
   ```
4. Install **design-once** for full or **design-once-beta** for beta. Remove the other plugin first.

Use the plugin in **Work** or **Codex** mode.

#### ChatGPT Web

Ask the agent:

```
Using the plugin creator could you build me a plugin from https://github.com/designonce/DesignOnce/tree/plugin/full
```

### Test a developer branch

Use the complete sanitized suffix of the published tag. For `branch-foo`, the plugin is
`design-once-foo@golf-live`. Keep the stable marketplace registered. Disable or uninstall
`design-once@design-once` or `design-once-beta@design-once` during testing: duplicate `golf` skills
can trigger. Start a new session after disabling the stable plugin. Ask before replacing a working
golf.

```sh
claude plugin marketplace add designonce/golf-live
claude plugin install design-once-foo@golf-live
codex plugin marketplace add designonce/golf-live
codex plugin add design-once-foo@golf-live
```

In Claude Code, the in-session commands are `/plugin marketplace add designonce/golf-live` and
`/plugin install design-once-foo@golf-live`. In the Claude app, add
`https://github.com/designonce/golf-live` and select `design-once-foo`. Claude Chat loads the skills
but cannot run golf. A cloud session with a limited network must allow `designonce.github.io`. The
plugin and golf wheels come from GitHub; project dependencies still come from a package registry.

______________________________________________________________________

## Make your first model

Start a new chat or CLI session and try:

> Use golf to make a mounting plate, 100 × 60 × 5 mm, with a screw hole in each corner.

Or attach a STEP file:

> Use golf to show this part and measure its mounting holes.

With the selected plugin installed, a CAD request, its `design-once` skill, or “use golf” sets up
golf. On your own computer, the agent first asks you once. It names each lasting change: installing
the `golf` command-line tool with uv, running `golf init` in the project, which creates or updates
`pyproject.toml`, `.gitignore`, `src/` and `.venv/`, and, in Claude Code, adding the live page's
`Stop` and `UserPromptSubmit` hooks to `.claude/settings.local.json`. In a hosted workspace, it
gives a one-line notice instead. The agent asks for your choice before replacing a working golf or
changing its channel, and installs plugins and marketplaces only when you ask.

For local use, golf runs on Linux x86_64 and Windows x64. On other computers, use a hosted
workspace.

______________________________________________________________________

## Updates

Refresh the **design-once** marketplace and update the selected plugin. In Claude Code, run
`/plugin marketplace update design-once`, then `/plugin update design-once@design-once` or
`/plugin update design-once-beta@design-once`. In Codex, run
`codex plugin marketplace upgrade design-once`, then repeat `codex plugin add` for the selected
plugin. In the Claude app, use the marketplace and plugin update controls. Then start a new chat and
ask: “Update golf.” Ask before replacing a working golf.

To switch full and beta, uninstall the current plugin first, then install the other one from the
same marketplace. For a republished `branch-foo`, refresh and update the branch plugin:

```sh
claude plugin marketplace update golf-live
claude plugin update design-once-foo@golf-live
codex plugin marketplace upgrade golf-live
codex plugin add design-once-foo@golf-live
```

In Claude Code, use `/plugin marketplace update golf-live` and
`/plugin update design-once-foo@golf-live`. When leaving, disable or uninstall the branch plugin and
re-enable or install the stable plugin. Keep the installed golf CLI until you choose another build.
If the branch ref disappears, an installed copy may remain cached but updates fail. Choose a live
branch or the stable plugin.

[Agent instructions](AGENTS.md)

The project-wide [Privacy Policy] and [Terms of Use] apply to all Design Once plugins and skills.

[privacy policy]: https://github.com/designonce/DesignOnce/blob/main/PRIVACY.md
[terms of use]: https://github.com/designonce/DesignOnce/blob/main/TERMS.md
