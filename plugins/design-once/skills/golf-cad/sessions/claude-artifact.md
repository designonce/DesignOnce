# One live page on a Claude artifact

Use one page URL per session. Publish the stage (`pages/index.html`) first; when the user requests a
composed page, keep the same feed and URL. Publish again only to change page structure; model
versions, command history and files arrive as data. Ask questions in chat, never with questions or
reply boxes on the artifact. The artifact stage shows assembly comparisons on the revision slider,
not in an Overview / Details / Off panel. It does not list analysis reports or show the run card,
history or phone sheet by default. For different assembly poses, use `matches.report` with the
original models; the slider aligns matched parts between stops. Never upload repositioned model
copies for a comparison: they remain as duplicates when comparison is off. Add `data-run-card` to
`#stage` in `pages/index.html` only when the user asks for a run history, not for a comparison or
review. Report other findings in chat. For a composed page, read
[golf-pages](../../golf-pages/SKILL.md).

## First frame

For supplied models, publish and check this stage before running a comparison, analysis or feature
check.

After `golf build`, or after init when no model exists yet, run `golf page prepare` and edit the
homepage in `pages/index.html`. If the user's client cannot load jsDelivr, run
`golf page prepare --bundled --out .golf/publish-bundled` instead. A blocked workspace does not
prove that the user's client is blocked. The bundled runtime adds about 13 MB before models and
stills: `cinema.js`, `golf_js.js`, and base64 WASM text files of at most 8 MiB. Use a new output
folder when changing runtime mode; prepare refuses a mismatch. Bundling does not fix missing WebGL.
Use the **tools present**, not the environment, to choose one recipe below. Resolve document `file`
and upload `path` to absolute local paths for tool calls; keep served paths relative. Publish
exactly the files `golf page prepare` returned, including `stills/manifest.json` and its PNG files,
and read them back. Do not add runtime files by hand. Prepare lists stills it cannot make in
`stills.omitted` and `warnings`; it does not stop the stage. An invalid page file still stops
prepare with an error naming the file the host would refuse. If the host refuses one, do not drop or
replace it: the page needs every file, so report the refusal. For an existing URL, check its actual
audience before publishing or uploading. Follow
[audience and acknowledgement](#audience-and-acknowledgement) for the checks that apply to every
send.

| Step                              | Claude Code (CLI or Code tab, local or cloud)                                                                                                                                                                                                                                 | Claude chat (web or desktop)                                                                                                                                                                                                                                                                                                                                                               |
| --------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Publish                           | First `Artifact {action:"quickstart", intent:"other", design_systems:false}`; then `Artifact {action:"publish", file_path:<publish.file_path>, root:<publish.root>, files:<publish.files>, capabilities:<publish.capabilities>, icon:"cube"}`. Use its URL.                   | `mcp__claude-artifacts__publish_files {title:"Golf model", icon:"cube", files:[{as:"index.html", path:<publish.file_path>}, {as:"<served path>", path:"<source path>"}, ...]}` using `publish.files`. Then `mcp__claude-artifacts__declare_capabilities {slug, base_version:<publish result.version>, capabilities:<publish.capabilities>}`; retain its new version.                       |
| Read back                         | `Artifact {action:"list", url, scope:"files"}` then `Artifact {action:"read", url, paths:["index.html", ...]}`; check entry and supporting files. Read the actual audience from `Artifact {action:"read", url}`'s header or publish response.                                 | `mcp__claude-artifacts__list_files {slug}` and `mcp__claude-artifacts__read_file {slug, paths:["index.html", ...]}` (at most 32 paths per call). Check `read` from `mcp__claude-artifacts__get_artifact {slug}` or `mcp__claude-artifacts__read_declaration {slug}` and the owner-only `golf_context` rule with `mcp__claude-artifacts__db_rules_get {slug}`.                              |
| Upload `page.uploads[]`           | `Artifact {action:"publish", url, asset:true, file_paths:[<upload paths>]}` (at most 25 paths); associate returned asset IDs with upload indices.                                                                                                                             | `mcp__claude-artifacts__upload_asset {slug, files:[{name:<upload.name>, path:<upload.path>}, ...]}` (at most 25 paths); associate each returned `opaque_id` with its upload index.                                                                                                                                                                                                         |
| Write `page.documents[]` in order | Replace `@upload:<n>` with the asset ID in each document's JSON `file`; use `ArtifactData {action:"batch", url, writes:[{op:"set", collection:<document.collection>, doc_id:<document.id>, file_path:<document.file>}, ...]}` (at most 50 ops and 1 MiB total body per call). | Replace placeholders in each document's `content`. For large documents, load the deferred `mcp__claude-artifacts__db_write_files` via ToolSearch and write substituted JSON files. For small documents use `mcp__claude-artifacts__db_write {slug, ops:[{op:"set", path:"<document.collection>/<document.id>", data:<document.content>}, ...]}` (at most 50 per call, one call at a time). |
| Acknowledge as owner              | `ArtifactData {action:"get", url, collection:"golf_context", doc_id:"runtime"}` and a second get with `doc_id:"runtime_failure"`.                                                                                                                                             | `mcp__claude-artifacts__db_get {slug, path:"golf_context/runtime"}` and a second get with `path:"golf_context/runtime_failure"`.                                                                                                                                                                                                                                                           |

### Upload sets

Upload every path in the newest reply's `page.uploads[]` under its returned name, unchanged; split
pieces end in `.partNNNN.txt`. Do not rename or omit pieces. Each `@upload:n` in `page.documents[]`
refers to `page.uploads[n]` from that same reply. A newer prepare or send supersedes uncommitted
sets: use only its uploads and documents, identified by `page.send_id` and `page.upload_set` (check
`golf page status` for the latest set). Never mix replies. If delivery was partial, use
`golf page send --full` and deliver its entire returned set.

Deliver prepare's full `page` send (uploads, then ordered documents), **then** run
`golf page record --url <url> --audience private`. Deliver record's repair send only if returned.
Verify the acknowledgement before claiming a frame. If the empty stage has not been opened, keep
modelling and check the model acknowledgement when the owner opens it.

## Audience and acknowledgement

`publish.json` declares `golf_context` read/write `owner`, so only the owner's view can write its
acknowledgement. For a new page, read the actual audience before uploading geometry. For an existing
URL, read it **before publishing or uploading**. Code's publish/read response says whether it is
private; chat's `read` must be `owner`. These checks do not change sharing: the user shares in
claude.ai. If the audience is wider than owner-only and the user did not choose it, stop sending,
name who can see the page and ask before continuing. For an org or public audience chosen by the
user, run `golf page record --url <url> --audience org --confirmed-by-user` (or
`--audience public`). Ask before replacing another session's recorded URL (`--replace-other-session`
on record/send). With no host session id, publish a new page rather than reusing a stored URL unless
the user supplies it; check a supplied URL's audience before publishing. One approval covers later
changes in that session. If a send or the user reports a wider audience, say once that later
versions go to that audience; check the actual audience again before sends to an existing or reset
URL.

Replace **every** upload placeholder before writing. For an existing document supply `if_version`
(Code) or `ifVersion` (chat). Read `acknowledgement.read` after a successful send, retrying for at
most 30 seconds. A refused read looks like a missing document. Only `model_shown` with
`loaded: true`, matching generation, catalog ID and model fingerprints, and
`golf_runtime.renderer.status: ready` confirm the stage drew the loaded model. For `partial`, report
only entries whose fingerprints match in `golf_runtime.models`. A fingerprint alone confirms
loading, not current visibility (the tree or slider may hide it). `ready_no_model` with ready
renderer confirms an empty drawn stage. A missing acknowledgement or null renderer status is
unknown, not failure. Golf cannot read this DB itself. Read both `golf_context/runtime` and
`golf_context/runtime_failure`. A failure without `recovered_at` is open. A success from a different
`viewer_id` does not close it. The failure document holds only the latest failure: do not assume
only one client failed. Report each open failure (`viewer_id`, `failed_at`) once; do not ask again
on later reads. After the user answers, treat it as closed. The artifact stage does not poll: a
reload creates a new viewer. Storage errors are not renderer failures. For an open artifact failure,
tell the user that the named `client` cannot show the 3D view. If the page has still images, say
that they are on the page. Describe them as fixed still images, not an interactive slider or proof
that the 3D model loaded. Model and revision-stop stills are available; changed-region stills are
not yet supported. Suggest opening the page in a browser with WebGL 2. Do not treat
`renderer_message` as repair steps, run `golf live` commands or `golf setup diagnose` for this
client failure.

## Post and send changes

- `golf page status` shows the recorded URL, pending records, `last_send` and acknowledgement
  instructions. Asset uploads and database writes do not publish a new page version. Use the tool
  set present and the [first-frame recipe](#first-frame) for each later send.
- `printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings` posts JSON content.
  `golf live post <name> [--clear]` uses `[a-z0-9][a-z0-9._-]{0,63}`; clear removes the post. Render
  post text as text, not HTML; exclude secrets. To post a file, use
  `golf live post simulation --file build/sim/run.json`. Split large content across posts, not model
  bytes inside post JSON. See [golf-pages](../../golf-pages/SKILL.md).
- `golf render` draws images here too, in golf's headless browser, for your own checks or a static
  file the user asked for; show geometry to the user on the page.
- For comparisons, follow the
  [last-analysis and stale-report checks](../../golf-review/reference/compare.md#check-the-page-report)
  before prepare and send.
- After each new revision analysis, run `golf page prepare` again and republish every returned file
  to the same URL after checking its audience. This adds revision-stop stills to the page;
  `golf page send` alone cannot publish new page files. Changed-region stills are not yet made.
- After a build, analysis, geometry query, render or export, run `golf page send`. A send after a
  build compares its changed parts first, for up to 45 s; run the next build after the send returns,
  because a build started during the comparison is not recorded for the page. After a send or post,
  inspect the reply. If it has `page`, deliver it before the next command, even after an error or no
  model change. With no `page` field there is nothing to send.
- If an upload or write fails or a send was skipped, do not claim the page is current. Run
  `golf page send --full`, upload and write its checkpoint in order; check `golf page status` and
  the acknowledgement again. Do not republish just to repair data.

## Selection, sharing and resets

- Use a selection only for a message about the page or geometry. Claude Code tools read it with
  `ArtifactData {action:"get", url, collection:"golf_context", doc_id:"selection"}`; Claude chat
  uses `mcp__claude-artifacts__db_get {slug, path:"golf_context/selection"}`. The document holds
  `{ golf_selection: <format 5 record> }`. Read `golf_selection` for its required `sections` list
  (including the remembered, possibly off `user` plane and active agent planes), and face/reference
  groups (`faces` entries identify the model, occurrence and part; their `ids` list selected faces)
  and the independently selected or explicitly hidden tree targets. Match each artifact or report
  overlay and fingerprint against the catalog; ask for a fresh selection after geometry changes. If
  the message includes a selection, use that instead. A refused read looks like a missing document.
  Check generation, artifact and fingerprint against the catalog. State occurrence path and entity
  IDs before editing; for stale, omitted or unsupported picks ask for a fresh selection. Inspect
  with `golf inspect --model build/stand base --id 'Face(3v1)'`. If sharing fails, ask for a new
  pick or a description in chat. A page without selection support needs one structural republish
  with all capabilities, not a republish for every selection.
- Everyone with access to a shared page sees the whole run and posts. For chat updates to an
  approved shared artifact, pass its actual audience as `shared_live` where accepted. On refusal,
  stop; do not lower the audience or bypass it. Signed-out visitors see saved state from the last
  publish, not a model, live DB changes or playable recordings. Show the snapshot time if available;
  refresh it by publishing only on request.
- After a remote Claude reset, restore golf and project/page source files as needed. Without a host
  session ID, publish a new page unless the user supplies a URL. For a supplied URL, check its
  audience before writing, then use
  `golf page record --url <same-url> --audience private|org|public`, with `--confirmed-by-user` for
  shared audiences and `--replace-other-session` only after approval. `golf setup --page <same-url>`
  is a legacy alias accepting those flags. Recording does not publish a check page. Deliver a full
  send if its feed is behind; a new generation does not recover older models.
