# Composed page on a Claude artifact

Keep the page from this session and its URL; without a host session id, do not reuse a stored URL
unless the user supplies it. Before republishing to an existing URL, follow
[the audience rules](../../golf-cad/sessions/claude-artifact.md#audience-and-acknowledgement). Edit
the entry in `pages/index.html`. Keep nested pages and scripts under `pages/`. Run
`golf page prepare` for the homepage. To open a different page, run
`golf page prepare --entry measurements/index.html`. The entry path is relative to `pages/`.
Republish to the same URL using
`mcp__claude-artifacts__publish_files {slug:<recorded slug>, base_version:<current version>, files:[{as:"index.html", path:<publish.file_path>}, {as:"<changed served path>", path:"<source path>"}, ...]}`
with **exactly** the files `golf page prepare` returns; do not add runtime files by hand. Patch mode
keeps unchanged files and capabilities. Include `shared_live` for an approved shared page; if
changing capabilities, call
`mcp__claude-artifacts__declare_capabilities {slug, base_version:<latest version>, capabilities:<whole publish.capabilities>}`
first, and use its returned version for the publish. Check the files and audience again after
publishing using the
[first-frame readback calls](../../golf-cad/sessions/claude-artifact.md#first-frame). A publish
reloads open copies.

Commands that record activity (`golf build`, `golf analyse`, `golf live post`, and the geometry
commands) attach `page` to their JSON replies automatically. Act on each returned `page.next` using
the [first-frame tool calls](../../golf-cad/sessions/claude-artifact.md#first-frame) (`upload_asset`
followed by `golf page deliver`, or `db_write_files`). A model's page geometry is a `.golf-index`
plus shared per-part files (unchanged parts are not uploaded again; a moved `move_by` or recoloured
part is a new part file; uploads are smaller, not faster). Each model's index and part files cannot
exceed 48 MiB together; a part file counts again for each separate part that uses it, but not for
placements of one part. The distinct index and part files of all models plus overlays cannot exceed
64 MiB, even when already uploaded. Overlays also have limits of 32 MiB each and 64 MiB together.
For a refusal, reuse one `Part` at multiple placements instead of moved copies, reduce overlays and
rerun the analysis, retire unneeded reports with `golf report remove NAME`, or split the assembly.
These limits reduce the risk of a stalled load but do not guarantee a successful load. Split
documents named by write-size errors; do not combine the returned calls. When a send is refused with
`` republish the stage (`golf page prepare`, then publish to the same URL) `` (after a golf update
that changes the page format, currently format 24), run `golf page prepare`, republish to the same
URL, and run a full send (`golf page send --full`). Do not start with an offline review/spin
template unless a static handoff is requested.

Use `golf report list` to find published reports. After `golf report remove NAME`, retirement on the
page is complete only after its returned page step and matching runtime acknowledgement. A
`cleanup_warning` leaves local removal done with a stale registration: remove that registration and
follow the returned page step. A `page_warning` leaves local removal done; repair it with
`golf page send --full` and complete that page step. The warning can be the republish refusal above;
republish first. Use `golf analyse --scratch NAME` for private inspection of saved inputs without
rebuilding or page activity. Scratch blocks golf publication functions but is not a sandbox.

For the first publication, record and acknowledgement, follow
[the artifact first-frame order](../../golf-cad/sessions/claude-artifact.md#first-frame): prepare,
publish, declare capabilities, check the audience, record the URL and slug with `golf page record`,
act on its `page` reply, then read the acknowledgement. For later updates, repair and reset, follow
the [golf-cad artifact procedure](../../golf-cad/sessions/claude-artifact.md). Apply it to every
`page` reply returned by a command, including `golf live post`. Do not claim a page is current until
its writes and readback succeed. Read both `golf_context/runtime` and `golf_context/runtime_failure`
as the owner with `mcp__claude-artifacts__db_get` as described in the
[golf-cad artifact procedure](../../golf-cad/sessions/claude-artifact.md#audience-and-acknowledgement).
A failure without `recovered_at` is open; a success from another `viewer_id` does not close it. The
failure document holds only the latest failure. Report each (`viewer_id`, `failed_at`) once; do not
ask again on later reads. After the user answers, treat it as closed. A reload creates a new viewer,
since an artifact stage does not poll. For an open failure, name its `client` and `phase` in chat.
Show prepared still images there as fixed images, not an interactive view. A `draw_timeout` is a
slow frame, not a failed view: if it stays open, say the 3D view is slow and offer to send less
geometry. The page shows neither errors nor still images. Suggest a browser with WebGL 2 for other
renderer failures. Do not treat `renderer_message` as agent repair steps or run `golf live` or
`golf setup diagnose` for a client failure.

Post checked findings as JSON and file data using
[posts and file posts](../reference/feed-and-components.md). Render post text as text, never HTML,
and exclude secrets. Hosted questions and answers belong in chat, not on the artifact. The stage and
any page that loads its viewer with `loadViewer` share the user's format 6 face/reference groups,
the named `sections` list and assembly tree targets automatically; follow the
[host-specific selection transport](../../golf-cad/sessions/claude-artifact.md#selection-sharing-and-resets)
and [selection rules](../reference/feed-and-components.md#selection-sharing); an ordinary page
comment is not an agent message.

## Exploration batches

Finish each browser exploration batch with `await window.golf.flush()`. This confirms local
recording. Then run `golf page send` once, even for several picks in one script. Follow `page.next`
through `upload_asset` and `golf page deliver` as needed. Pass each `page.write` input in order to
`db_write_files`. After a failed or partial write, use `golf page retry` before another send to get
the same inputs and idempotency keys. A CLI `golf pick` already returns its page step. Do not send
it twice. Distinguish a prepared write from a successful tool write. A geometry acknowledgement does
not confirm pick display. Report display as unconfirmed unless observed in the viewer.
