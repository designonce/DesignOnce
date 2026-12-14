# Local page in Claude Code

Run `golf live open` where CAD commands run, with `run_in_background`. Its reply gives `stage_url`
(`http://127.0.0.1:PORT/`, default `url`, renderer-only), `full_page_url`
(`http://127.0.0.1:PORT/live.html`, activity, versions and selection), `browser_reachable`,
`profile: "claude-live"`, and `hook_setup` (Stop hook install/check or reason unavailable). When
`browser_reachable` is true in a local session, give the stage URL immediately and say “Open it.”
This checks the server, not the user's browser. If they cannot open the page, find out why and offer
another page route rather than images. If the stage fails, run `golf live status`, repair or restart
it, and follow the failure output. Neither URL contains a token. Never give a loopback URL to a
remote user. Open the full page when the user asks for history, simulation or selection. Read
[live commands](../reference/live-commands.md) for status, messages, replies and recovery.

After the page server starts, `golf live open` installs or checks the Stop and `UserPromptSubmit`
hooks in the Claude Code start folder's `.claude/settings.local.json`, scoped to this golf project.
Read `hook_setup` for the result, tell the user in one line if installed, and remove it on request
with `golf live hook --remove`. The `UserPromptSubmit` hook adds a changed format 5 selection,
including section lines to the next prompt. `golf live check` or `golf live status` reports hook
health. The Stop hook may wait after a turn for a page event, but **do not promise page replies**
until `golf live status` reports `agent.confirmed: true`. Otherwise ask for replies in chat. In
Claude Code print or SDK mode, read `golf live status` or chat rather than waiting for page events.
Remote Claude Code (`CLAUDE_CODE_REMOTE`) cannot use the Stop hook for page events; ask in chat and
show geometry on [a Claude artifact](claude-artifact.md) if the page cannot be opened.

On Linux, a STEP comparison can use the page worker. Its reply reports `worker: "held"` or
`worker: "local"`. A `build_warning` can indicate a different Golf build. Check `golf live status`
before restarting the page. For `outcome_unknown`, check live activity and saved outputs before
retrying. See [Saved models](../reference/saved-models.md).
