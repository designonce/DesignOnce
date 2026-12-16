# Composed local page in Codex

Start `golf live open` in the golf project as a background command, outside Codex's sandbox (an
escalated command); see [the CAD session](../../golf-cad/sessions/codex-live.md) for commands that
run in the sandbox. It shares the token-free stage URL (`http://127.0.0.1:PORT/`), golf live's only
page. Page assets reload automatically when HTML, JS or CSS changes; temporary viewer state resets,
while the server and model worker continue. For a local session with `browser_reachable: true`, give
the stage URL immediately and say “Open it.” This probes the server, not the user's browser; if they
cannot open it, find out why and offer another page route rather than images. If the stage fails,
use `golf live status`, repair or restart it, and follow the failure output. Never give a loopback
URL to remote users or as a team link. A remote workspace needs an approved
[ChatGPT Site](codex-artifact.md) for a page the user can reach.

For a composed page, write an entry that subscribes to golf's live feed
([feed and components](../reference/feed-and-components.md)). Post checked findings with
`printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings` and checked files with
`golf live post simulation --file build/sim/run.json`; the page receives updates without
republishing. A separately served HTTP folder needs a working connection to the golf feed on a
permitted origin. `python3 -m http.server` alone has **no** feed or agent wake route; offer an
[optional offline page](../reference/offline-review-spin.md) if that is all the user can open.

Ask and answer in chat. The page wakes Codex only for its test event, and a custom page's comments
do not wake Codex. For a local geometry selection or assembly tree change, run `golf live selection`
when the user refers to the page or its geometry. Format 4 includes `tree.selected` and explicitly
hidden `tree.hidden` targets, even when no face is selected. If it gives no current record, request
a description in chat. Check the current version and IDs before changing a model. Offline
review/spin starters are [optional](../reference/offline-review-spin.md), not the default for a
composed page.
