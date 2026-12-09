# golf-live

Create and edit CAD models with Claude or Codex. The **golf-live** marketplace offers
**design-once** (full) and **design-once-nightly**. Install only one: both provide a `golf` skill.
Then describe the part you want or attach a STEP file to review.

## Setup

### Anthropic

#### Claude CLI

```sh
claude plugin install design-once --marketplace designonce/golf-live
```

For nightly, install `design-once-nightly@golf-live` from the registered marketplace. If it does not
list nightly, replace its registration with `designonce/golf-live#nightly`; it lists only nightly.
Uninstall the other plugin first.

#### Claude Web/Desktop

1. Open **Plugins** (or **Customize → Plugins** in older versions).
2. Select **Add → Add marketplace → Add from a repository**.
3. Paste this repo's url.
   ```
   https://github.com/designonce/golf-live
   ```
4. **Sync automatically**
5. Open **design-once** for full or **design-once-nightly** for nightly and select **Add**. Remove
   the other plugin first.

______________________________________________________________________

### OpenAI

#### Codex CLI

```sh
codex plugin marketplace add designonce/golf-live && codex plugin add design-once@golf-live
```

For nightly, install `design-once-nightly@golf-live` from the registered marketplace. If it does not
list nightly, replace its registration with `designonce/golf-live@nightly`; it lists only nightly.
Remove the other plugin first.

#### ChatGPT Desktop

> If your organization restricts marketplace sources, ask your admin to allow this repository.

1. Open **Plugins**.
2. Select **Add** -> **Add a marketplace**.
3. Paste this repo's url and click **Add marketplace**.
   ```
   https://github.com/designonce/golf-live.git
   ```
4. Install **design-once** for full or **design-once-nightly** for nightly. Remove the other plugin
   first.

Use the plugin in **Work** or **Codex** mode.

#### ChatGPT Web

Ask the agent:

```
Using the plugin creator could you build me a plugin from https://github.com/designonce/golf-live
```

______________________________________________________________________

## Make your first model

Start a new chat or CLI session and try:

> Use golf to make a mounting plate, 100 × 60 × 5 mm, with a screw hole in each corner.

Or attach a STEP file:

> Use golf to show this part and measure its mounting holes.

With the selected plugin installed, a CAD request, its `design-once` skill, or “use golf” installs
missing golf after a one-line notice. The agent asks for your choice before replacing a working golf
or changing its channel.

For local use, golf runs on Linux x86_64 and Windows x64. On other computers, use a hosted
workspace.

______________________________________________________________________

## Updates

Refresh the **golf-live** marketplace and update the selected plugin. In Claude Code, run
`/plugin marketplace update golf-live`, then `/plugin update design-once@golf-live` or
`/plugin update design-once-nightly@golf-live`. In Codex, run
`codex plugin marketplace upgrade golf-live`, then repeat `codex plugin add` for the selected
plugin. In the Claude app, use the marketplace and plugin update controls. Then start a new chat and
ask: “Update golf.” Ask before replacing a working golf.

To switch full and nightly, uninstall the current plugin first. Install the selected plugin from the
registered `golf-live` marketplace. If it does not list nightly, replace its registration with
`designonce/golf-live#nightly` in Claude Code or `designonce/golf-live@nightly` in Codex; that
registration lists only nightly. If you installed `design-once` from the old nightly registration,
uninstall it, refresh the marketplace, then install `design-once-nightly@golf-live` from the same
registration. Moving to the default marketplace is optional once it lists both plugins. Keep the
working golf unless you choose a new build. For branch releases, replace the marketplace
registration: Claude uses `designonce/golf-live#plugin/branch-<name>` and Codex uses
`designonce/golf-live@plugin/branch-<name>`. That branch lists `design-once` only. Replace its
marketplace with the default one when you leave the branch.

[Agent instructions](AGENTS.md)
