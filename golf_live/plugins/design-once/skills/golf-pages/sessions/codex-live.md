# Composed local page in Codex

Start `golf live open` in the golf project as a background command. It shares the token-free
renderer-only stage URL (`http://127.0.0.1:PORT/`) by default; `golf live open --full` shares the
token-free full page (`http://127.0.0.1:PORT/live.html`) with saved models and local interactions.
Page assets reload automatically when HTML, JS or CSS changes; temporary viewer state resets, while
the server and model worker continue. For a local session with `browser_reachable: true`, give the
stage URL immediately and say “Open it.” This probes the server, not the user's browser; if they
cannot open it, use images. Never give a loopback URL to remote users or as a team link. A remote
workspace may require renders, files or an approved [ChatGPT Site](codex-artifact.md) instead.

For a composed page, write an entry that subscribes to golf's live feed
([feed and components](../reference/feed-and-components.md)). Post checked findings with
`printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings` and checked files with
`golf live post simulation --file build/sim/run.json`; the page receives updates without
republishing. A separately served HTTP folder needs a working connection to the golf feed on a
permitted origin. `python3 -m http.server` alone has **no** feed or agent wake route; offer an
[optional offline page](../reference/offline-review-spin.md) if that is all the user can open.

Ask and answer in chat unless `golf live status` confirms `agent.confirmed == true` for local page
questions/wake. A custom page's comments do not automatically wake Codex. For a local geometry
selection, use the verified live event route and
[golf-cad's live commands](../../golf-cad/reference/live-commands.md); if unavailable, request a
description in chat. Check the current version and IDs before changing a model. Offline review/spin
starters are [optional](../reference/offline-review-spin.md), not the default for a composed page.
