# Local page in Codex

Run `golf live open` as a persistent background command where CAD commands run. Its reply gives
`stage_url` (`http://127.0.0.1:PORT/`, default `url`, renderer-only), `full_page_url`
(`http://127.0.0.1:PORT/live.html`, saved models, activity and selection), `browser_reachable`,
`profile: "codex-live"`, and, when applicable, `hook_setup`. When `browser_reachable` is true in a
local session, give the stage URL immediately and say “Open it.” This checks the server, not the
user's browser. If they cannot open the page, find out why and offer another page route rather than
images. If the stage fails, run `golf live status`, repair or restart it, and follow the failure
output. Neither URL contains a token. Never give a loopback URL to a remote user. Use the full page
when they ask for history, playback or selection. Read
[live commands](../reference/live-commands.md) for message, status and reply schemas.

The local page can start a turn in this Codex thread **only after** `golf live status` reports
`agent.confirmed: true`. Until then, ask for replies in chat. When the user refers to the page or
its geometry, run `golf live selection` to read its format 5 selection record, including its named
`sections` list. Wake uses Codex's internal protocol and may break with a Codex update.
