# One live page on a Claude artifact

Use one page URL per session. Publish the stage (`pages/index.html`) first; when the user requests a
composed page, keep the same feed and URL. Publish again only to change page structure; model
versions, command history and files arrive as data. Ask questions in chat, never with questions or
reply boxes on the artifact. The artifact stage shows assembly comparisons on the revision slider,
not in an Overview / Details / Off panel. It does not list analysis reports or show the run card,
history or phone sheet by default. For different assembly poses, use `matches.report` with the
original models; the slider aligns matched parts between stops. Never upload repositioned model
copies for a comparison: they remain as duplicates when comparison is off. Add `data-run-card` to
`#stage` in `pages/index.html` when the user requests run or exploration history. This enables
replay of browser picks. Report other findings in chat. For a composed page, read
[golf-pages](../../golf-pages/SKILL.md).

## First frame

For supplied models, publish and check this stage before running a comparison, analysis or feature
check.

After `golf build`, or after init when no model exists yet, run `golf page prepare` and edit the
homepage in `pages/index.html`. If the user's client cannot load jsDelivr, run
`golf page prepare --bundled --out .golf/publish-bundled` instead. A blocked workspace does not
prove that the user's client is blocked. A developer branch build always bundles (it has no
published npm package), so plain `golf page prepare` returns `runtime.mode: "bundled"`. The bundled
runtime adds about 13 MB (more for a developer build) before models: `cinema.js`, `golf_js.js`, and
base64 WASM text files of at most 8 MiB. Use a new output folder when changing runtime mode; prepare
refuses a mismatch. Bundling does not fix missing WebGL. Publish exactly the files in
`publish.files` and check them as the Read back row says. Do not publish the local still images or
add runtime files by hand. Prepare returns absolute paths to 800×600 model and revision-stop images
in `stills.images`, with their model or report and stop. `stills.manifest` is also local. Prepare
lists images it cannot make in `stills.omitted` and `warnings`; it does not stop the stage. An
invalid page file still stops prepare with an error naming the file the host would refuse. If the
host refuses one, do not drop or replace it: the page needs every file, so report the refusal. For
an existing URL, check its actual audience before publishing or uploading. Follow
[audience and acknowledgement](#audience-and-acknowledgement) for the checks that apply to every
send.

All tool names in `page` replies (`upload_asset`, `db_write_files`, `db_get`, `list_assets`) belong
to the `mcp__claude-artifacts__*` server. Every path golf returns in `page` is already absolute.

| Step                 | Tool calls (`mcp__claude-artifacts__*`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Publish              | `mcp__claude-artifacts__publish_files {title:"Golf model", icon:"cube", files:[{as:"index.html", path:<publish.file_path>}, {as:"<served path>", path:"<source path>"}, ...]}` using `publish.files`. Keep its `slug` (UUID) and `url`. Then `mcp__claude-artifacts__read_declaration {slug}` and `mcp__claude-artifacts__declare_capabilities {slug, base_version:<publish result.version>, capabilities:<publish.capabilities>}`; keep its new version.                                                                                                                                                                                                                      |
| Read back            | `mcp__claude-artifacts__list_files {slug}`: every file in `publish.files` is listed, and each runtime file's hash matches `publish.runtime_hashes`. `read_file` reads at most 4 MiB per file, so read only `index.html` (the host sets its `<title>` to the artifact title, so its hash differs from the local file), never the runtime files. Check `read` and `title` from `mcp__claude-artifacts__get_artifact {slug}` (or `read_declaration`), and the owner-only `golf_context` rule with `mcp__claude-artifacts__db_rules_get {slug}`.                                                                                                                                   |
| Record               | Run `golf page record --url <url> --slug <uuid> --audience private` (for `org`, `users` or `public`, add `--confirmed-by-user`, and for `public` also `--title <artifact title>`). `golf setup --page <url>` takes the same flags.                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Act on `page.next`   | When `page.next` is `"upload"`: each `page.upload` entry has `about` (for example `"312 new parts, 2 model indexes"`), and one `upload_asset` call typically carries a send's new files (up to 48 MB). Call `mcp__claude-artifacts__upload_asset` with the first entry's `input`, then run its `then` (`golf page deliver --pending <id> --uploaded -`) at once with that call's JSON reply unchanged on standard input. Each `deliver` reply has a new `page`: act on that one, not on the rest of the earlier upload list. When `page.next` is `"write"`: call `mcp__claude-artifacts__db_write_files` with each `page.write` entry's `input`, in order, one call at a time. |
| Acknowledge as owner | `mcp__claude-artifacts__db_get {slug, path:"golf_context/runtime"}` and a second get with `path:"golf_context/runtime_failure"`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |

`golf page prepare` makes no data send. Follow the sequence in the table above: prepare, publish,
declare capabilities, check the files and actual audience, record the URL and slug, act on the
`page` reply that `golf page record` returns, then read the acknowledgement before claiming a frame.
If the empty stage has not been opened, keep modelling and check the model acknowledgement when the
owner opens it.

If the session has `mcp__claude-artifacts__db_write` but no `db_write_files`, make **one**
`db_write` call per `page.write` entry, reading every file of that entry into one `set` op in the
same `ops` array (`{op:"set", path:<file.path>, data:<parsed object>}`) with the entry's `slug`,
`idempotencyKey`, and `shared_live` (when present). Never split one entry into separate calls with
the same `idempotencyKey`, because the host writes only the first call. If a document is larger than
about 30 KB, report that the session lacks `db_write_files` instead of copying it.

## Audience and acknowledgement

`publish.json` declares `golf_context` read/write `owner`, so only the owner's view can write its
acknowledgement. On a public page, anyone signed in with the link can read `golf_sends` (models,
history, posts), while `golf_context` stays owner-only. For a new page, read the actual audience
before recording or uploading geometry. For an existing URL, read it **before publishing or
uploading**. A private page reports `read: "owner"`; shared pages report `org`, `users`, or
`public`. These checks do not change sharing: the user shares in claude.ai.

If the audience is wider than owner-only and the user did not choose it, stop sending, name who can
see the page and ask before continuing. For an `org`, `users`, or `public` audience chosen by the
user, pass `--audience org|users|public --confirmed-by-user` (and `--title <artifact title>` for
`public`) to `golf page record`. Golf includes `shared_live` (and `artifact_title` for `public`) in
the returned tool inputs. Ask before replacing another session's recorded URL
(`--replace-other-session` on record or send).

If a check before an upload shows a `read` value other than the recorded audience, do not make the
upload: tell the user who can now see the page and re-record as below first. If the user shares or
renames the page after `golf page record` without a check, the host refuses the next upload with
HTTP 422 naming the new `read` value (or title mismatch). Tell the user once who can now see the
page; if the user confirms, run
`golf page record --url <same-url> --slug <uuid> --audience <new> --confirmed-by-user` (plus
`--title <title>` for `public`). On the same URL and session, golf keeps the generation, asset map
and any pending upload, so nothing is uploaded again. If a `db_write_files` call was refused for the
same reason, also run `golf page send --full` after re-recording. Going back to `private` works the
same way. On any host refusal (JSON `{"error": ...}` or a plain sentence), report the refusal text
unchanged and do not guess or lower the audience.

Without a host session id, automatic sends and `golf page send` refuse to reuse a stored URL. Ask
the user to work in a session with an id, or run `golf page record --url <url> --slug <uuid> ...`
again after each change (re-recording on the same URL keeps mapped assets and makes a full
checkpoint without uploading unchanged files again).

Read `golf_context/runtime` and `golf_context/runtime_failure` after a write, retrying for at most
30 seconds, and compare `golf_runtime` against the `page.acknowledgement` (`generation`,
`catalog_id`, `models`) returned with that `next: "write"` reply (not an earlier pending upload
reply). A refused read looks like a missing document. Only `model_shown` with `loaded: true`,
matching generation, catalog ID and model fingerprints, and `golf_runtime.renderer.status: ready`
confirm the stage drew the loaded model. For `partial`, report only entries whose fingerprints match
in `golf_runtime.models`. A fingerprint alone confirms loading, not current visibility (the tree or
slider may hide it). `ready_no_model` with ready renderer confirms an empty drawn stage. A missing
acknowledgement or null renderer status is unknown, not failure. Golf cannot read this DB itself. A
failure without `recovered_at` is open. A success from a different `viewer_id` does not close it.
The failure document holds only the latest failure: do not assume only one client failed. Report
each open failure (`viewer_id`, `failed_at`) once; do not ask again on later reads. After the user
answers, treat it as closed. The artifact stage does not poll: a reload creates a new viewer.
Storage errors are not renderer failures. For an open failure, tell the user in chat which `client`
and `phase` failed. Show the prepared `stills.images` in chat as fixed images, not an interactive
view; the page shows neither errors nor still images. A `draw_timeout` means the first frame took
over 15 seconds while visible, not a failed view. The finished frame clears it with `recovered_at`.
If it stays open, say the 3D view is slow and offer to send less geometry. Suggest a browser with
WebGL 2 for other renderer failures. Do not treat `renderer_message` as repair steps or run
`golf live` commands or `golf setup diagnose` for this client failure.

## Post and send changes

- `golf analyse --scratch NAME` reads the analysis's saved inputs with its TOML parameters, without
  rebuilding or sending page activity. Scratch blocks golf publication functions but is not a
  sandbox. `golf report list` inventories published reports without sending activity.

- To retire a report, run `golf report remove NAME`. Local removal keeps its TOML declaration;
  retirement on the page is complete only after its returned page step and matching runtime
  acknowledgement. A `cleanup_warning` means local removal succeeded but a stale output registration
  remains: remove that registration and still follow the returned page step. A failed send leaves
  the local removal done: fix the `page_warning`, run `golf page send --full`, follow its page step,
  and check acknowledgement. If the warning asks to republish the stage, follow the page-format
  steps below first.

- Each model's index and part files cannot exceed 48 MiB together; a part file counts again for each
  separate part that uses it, but not for placements of one part. The distinct index and part files
  of all models plus overlays cannot exceed 64 MiB, counting files already uploaded. Each overlay is
  limited to 32 MiB; all overlays to 64 MiB. For a refusal, place one shared `Part` at several
  locations instead of moved copies, reduce overlays and rerun the analysis, remove unneeded reports
  with `golf report remove NAME`, or split the assembly. These limits lower the risk of a stalled
  load but do not guarantee a successful load.

- Each write call allows at most 50 files and 960 KiB including serialized tool input, document
  bytes and a 16 KiB margin. A document cannot exceed 256 KiB. Split a document named by a size
  refusal rather than dropping it or manually combining calls.

Finish each browser exploration batch with `await window.golf.flush()`. This confirms local
recording. Then run `golf page send` once, even for several picks in one script. Follow `page.next`
through `upload_asset` and `golf page deliver` as needed. Pass each `page.write` input in order to
`db_write_files`. After a failed or partial write, use `golf page retry` before another send to get
the same inputs and idempotency keys. A CLI `golf pick` already returns its page step unless you
used `--no-record`. A zero pending count does not confirm the database write. Do not send it twice.
Distinguish a prepared write from a successful tool write. A geometry acknowledgement does not
confirm pick display. Report display as unconfirmed unless observed in the viewer.

- Every command that records activity (`golf build`, `golf analyse`, `golf inspect`,
  `golf features`, `golf validate`, `golf contacts`, `golf render`, `golf pick`, `golf export`,
  `golf live post`, `golf report remove`) attaches `page` to its JSON reply automatically, including
  on failure when activity was recorded. Do not run `golf page send` after them unless repairing a
  failed write. Inspect the reply and act on `page.next` before the next command. An absent `page`
  means nothing to send only when there is no `page_warning`; if `page_warning` is present, report
  the warning, fix its cause (for example overlay limits), and act on the repair command's `page`
  (or `golf page send`).

- When an artifact page is recorded, each build (or analysis that rebuilds an input model) compares
  its changed parts before returning, waiting up to 30 s after the build ends (45 s when a live
  server also runs) and reporting `comparisons_cut_off` if the limit stopped some; `golf page send`
  does not compare. Wait for the command to return before starting the next build.

- A model's page geometry is a small `.golf-index` file plus one file per part, shared by every
  model that uses the part. An unchanged part is not uploaded again, a shared part's change is
  compared and uploaded once across part and assembly targets, and a new part has no change file; a
  moved (`move_by`) or recoloured part is a new part file. Sends are not faster, but uploads are
  smaller.

- Always pass the `upload_asset` (or `list_assets`) reply JSON to `golf page deliver` unchanged (no
  summary or reformatting). To type less, you may pass only
  `{"assets":[{"opaque_id", "sha256", "size_bytes"}, ...]}` with those three values copied exactly
  for every asset. Golf matches uploads by SHA-256 of the base64 file and never uploads a mapped
  file again. A returned `next: "write"` always comes first: act on it. Only when the step is still
  `next: "upload"` and `ignored` is non-empty after an `upload_asset` reply (not a `list_assets`
  reply), copy the reply carefully once more and rerun `deliver` rather than uploading again; if
  `ignored` is still non-empty after that second copy, act on the `page` that `deliver` returned.

- If `deliver` replies `already_delivered` with a write `page`, make that write if you have not; it
  is safe to make again. With `page: null`, a later send replaced it: act on the latest reply.

- `golf page status` shows the recorded URL, pending records, `last_send`, open `pending_send`
  unmapped files, mapped asset count and bytes beside the host's 5000-file / 1 GiB allowance, and
  acknowledgement instructions. `golf page files [model]` prints `{"fingerprint", "index", "parts"}`
  for a saved model. Asset uploads and database writes do not publish a new page version.

- `printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings` posts JSON content.
  `golf live post <name> [--clear]` uses `[a-z0-9][a-z0-9._-]{0,63}`; clear removes the post. Render
  post text as text, not HTML; exclude secrets. To post a file, use
  `golf live post simulation --file build/sim/run.json`. Split large content across posts, not model
  bytes inside post JSON. The stage (`pages/index.html`) does not show posts; they reach composed
  pages. See [golf-pages](../../golf-pages/SKILL.md).

- `golf render` draws images here too, in golf's headless browser, for your own checks or a static
  file the user asked for; show geometry to the user on the page.

- `page.warnings` and prepare's `warnings` name each stale or incomplete report and the command that
  updates it. For comparisons, follow the
  [last-analysis and stale-report checks](../../golf-review/reference/compare.md#check-the-page-report)
  before prepare and before acting on a `page` reply.

- After each new revision analysis, run `golf page prepare` again for local revision-stop images.
  Republish only if page structure or runtime files changed. Data sends update the analysis without
  publishing new page files.

- **Failed uploads, lost replies and golf updates:**

  - After a golf update that changes the page format (currently format 24), sends to an older page
    fail with `` republish the stage (`golf page prepare`, then publish to the same URL) ``; an old
    page shows no part changes, `"Project geometry asset is not available"`, or
    `"transfer: version 23; this viewer reads version 22"`. When a send is refused with that
    message, run `golf page prepare`, publish every returned file to the same URL (checking audience
    first), then run a full send (`golf page send --full`).
  - If an `upload_asset` call fails or is refused, report the tool error unchanged and call the same
    upload entry again. The pending send stays open and `golf page status` lists the unmapped files.
  - If an `upload_asset` reply was lost, call
    `mcp__claude-artifacts__list_assets {slug, limit: 5000}` and pipe its reply unchanged to the
    same `golf page deliver --pending <id> --uploaded -` command.
  - If a `db_write_files` reply was lost or unclear, call the same write entry again; its
    `idempotencyKey` makes the retry safe.
  - If a write failed outright or a send was skipped, do not claim the page is current: run
    `golf page send --full`, act on its `page` reply, and check the acknowledgement again. Do not
    republish just to repair data.
  - If the host lost an asset (the page or `golf_context/runtime_failure` reports a missing asset),
    run `golf page send --full --reupload` to start a new generation and upload every file again.

## Selection, sharing and resets

- Use a selection only for a message about the page or geometry. Read it with
  `mcp__claude-artifacts__db_get {slug, path:"golf_context/selection"}`. The document holds
  `{ golf_selection: <format 6 record> }`. Read `golf_selection` for its required `sections` list
  (including the remembered, possibly off `user` plane and active agent planes), and face/reference
  groups (`faces` entries identify the model, occurrence and part; their `ids` list selected faces)
  and the independently selected or explicitly hidden tree targets. Match each artifact or report
  overlay and fingerprint against the catalog; ask for a fresh selection after geometry changes. If
  the message includes a selection, use that instead. A refused read looks like a missing document.
  Check generation, artifact and fingerprint against the catalog. State occurrence path and entity
  IDs before editing; for stale, omitted or unsupported picks ask for a fresh selection. Read each
  saved `groups[].entities[].ids[].selection` as a complete `golf.selection.v1` value. Pass the JSON
  to `golf inspect <part> --id`. Keep local entries in the page. If sharing fails, ask for a new
  pick or a description in chat. A page without selection support needs one structural republish
  with all capabilities, not a republish for every selection.
- Everyone with access to a shared page sees the whole run and posts. Signed-out visitors see saved
  state from the last publish, not a model, live DB changes or playable recordings. Show the
  snapshot time if available; refresh it by publishing only on request.
- After a remote Claude reset, restore golf and project/page source files as needed. Without a host
  session ID, publish a new page unless the user supplies a URL. For a supplied URL, check its
  audience and slug (`get_artifact`) before writing, then run
  `golf page record --url <same-url> --slug <uuid> --audience private|org|users|public`, with
  `--confirmed-by-user` for shared audiences, `--title <title>` for `public`, and
  `--replace-other-session` only after approval. `golf setup --page <same-url>` is an alias
  accepting those flags. Recording does not publish a check page. Act on the returned `page.next`; a
  new generation does not recover older models.
