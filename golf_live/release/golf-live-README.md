# golf-live

Create and edit CAD models with Claude or Codex. Add the **design-once** plugin, then describe the
part you want or attach a STEP file to review.

## Setup

### Anthropic

#### Claude CLI

```sh
claude plugin install design-once --marketplace designonce/golf-live
```

#### Claude Web/Desktop

1. Open **Plugins** (or **Customize → Plugins** in older versions).
2. Select **Add → Add marketplace → Add from a repository**.
3. Paste this repo's url.
   ```
   https://github.com/designonce/golf-live
   ```
4. **Sync automatically**
5. Open **design-once** and select **Add** (or click the + icon)

______________________________________________________________________

### OpenAI

#### Codex CLI

```sh
codex plugin marketplace add designonce/golf-live && codex plugin add design-once@golf-live
```

#### ChatGPT Desktop

> If your organization restricts marketplace sources, ask your admin to allow this repository.

1. Open **Plugins**.
2. Select **Add** -> **Add a marketplace**.
3. Paste this repo's url and click **Add marketplace**.
   ```
   https://github.com/designonce/golf-live.git
   ```
4. **design-once** -> **Install plugin** (or click the + icon)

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

With the plugin installed, a CAD request, `/design-once`, or “use golf” installs missing golf after
a one-line notice. The agent asks for your choice before replacing a working golf or changing its
channel.

For local use, golf runs on Linux x86_64 and Windows x64. On other computers, use a hosted
workspace.

______________________________________________________________________

## Updates

Open your app's plugin manager, refresh the **golf-live** marketplace, and update **design-once**.
Then start a new chat and ask: “Update golf.”

[Agent instructions](AGENTS.md)
