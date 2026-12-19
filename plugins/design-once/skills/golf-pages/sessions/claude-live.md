# Composed local page in Claude Code

The stage is at `http://127.0.0.1:PORT/`; the URL contains no token. It is golf live's only page.
Local page assets reload automatically when HTML, JS or CSS changes; temporary viewer state resets,
while the server and model worker continue. For reachability, the background server and Stop hook,
follow [golf-cad's Claude Code live instructions](../../golf-cad/sessions/claude-live.md). If the
stage fails, run `golf live status`, repair or restart the stage, and follow the failure output.

For a composed page, build an entry around golf's live feed using
[feed and components](../reference/feed-and-components.md), rather than preparing an offline
review/spin as the default. Subscribe to the feed for versions, checked file posts and findings;
after a checked run post findings with
`printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings`, and files with
`golf live post simulation --file build/sim/run.json`. Updates do not require rebuilding the page.
If serving a separate folder over HTTP, it **must** have access to the live feed on a permitted
origin; `python3 -m http.server` by itself serves static files, not golf's feed. If that route is
unavailable, offer an [optional offline page](../reference/offline-review-spin.md) if requested, not
a purported live link.

Ask and answer in chat. The page wakes this session only for its test event; a message in a custom
page does not start a turn. For geometry selections, the page posts format 6 records with a required
`sections` list. The installed `UserPromptSubmit` hook adds each changed record to the next Claude
Code prompt. If the hook is unavailable, run `golf live selection` when the user refers to the page
or its geometry. Check the current version and IDs before editing. For optional static review/spin
pages, see [offline examples](../reference/offline-review-spin.md).
