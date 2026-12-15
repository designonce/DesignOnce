# Local page in Codex

Run `golf live open` as a persistent background command where CAD commands run. Its reply gives
`url` (`http://127.0.0.1:PORT/`, the stage: saved models, selection and a history of your commands),
`browser_reachable`, `profile: "codex-live"`, and, when applicable, `hook_setup`. When
`browser_reachable` is true in a local session, give the stage URL immediately and say “Open it.”
This checks the server, not the user's browser. If they cannot open the page, find out why and offer
another page route rather than images. If the stage fails, run `golf live status`, repair or restart
it, and follow the failure output. The URL contains no token. Never give a loopback URL to a remote
user. Read [live commands](../reference/live-commands.md) for status, questions and the wake.

The local page starts a turn in this Codex thread only for its test event, which confirms the wake
(`agent.confirmed: true` in `golf live status`). The user answers questions in chat. When the user
refers to the page or its geometry, run `golf live selection` to read its format 5 selection record,
including its named `sections` list. Wake uses Codex's internal protocol and may break with a Codex
update.
