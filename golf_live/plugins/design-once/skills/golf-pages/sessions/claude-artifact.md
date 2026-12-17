# Composed page on a Claude artifact

Keep the page from this session and its URL; without a host session id, do not reuse a stored URL
unless the user supplies it. Before republishing to an existing URL, follow
[the audience rules](../../golf-cad/sessions/claude-artifact.md#audience-and-acknowledgement). Edit
the entry in `pages/index.html`. Keep nested pages and scripts under `pages/`. Run
`golf page prepare` for the homepage. To open a different page, run
`golf page prepare --entry measurements/index.html`. The entry path is relative to `pages/`.
Republish to the same URL. With Claude Code tools, use
`Artifact {action:"publish", url:<recorded URL>, file_path:<publish.file_path>, root:<publish.root>, files:<publish.files>, capabilities:<publish.capabilities>}`
with **exactly** the supporting files prepare returns; do not add runtime files by hand. Publishing
only a non-HTML support file is refused. With Claude chat tools, use
`mcp__claude-artifacts__publish_files {slug:<recorded slug>, base_version:<current version>, files:[{as:"index.html", path:<publish.file_path>}, {as:"<changed served path>", path:"<source path>"}, ...]}`;
patch mode keeps unchanged files and capabilities. Include `shared_live` for an approved shared
page; if changing capabilities, call
`mcp__claude-artifacts__declare_capabilities {slug, base_version:<latest version>, capabilities:<whole publish.capabilities>}`
first, and use its returned version for the publish. For both sets, check the files and audience
again after publishing using the
[first-frame readback calls](../../golf-cad/sessions/claude-artifact.md#first-frame). A publish
reloads open copies. After a new build or analysis, run `golf page send`. Deliver its uploads and
documents to update the model and reports. Follow the shared
[upload procedure](../../golf-cad/sessions/claude-artifact.md#upload-sets) for each `page` reply.
Use the Claude Code or Claude chat tool calls in that procedure. Reports with overlays above 32 MiB
each or 64 MiB combined cannot be sent. Reuse one Part at multiple placements instead of creating
separate copies where the geometry really is the same. Do not start with an offline review/spin
template unless a static handoff is requested.

For the first publication, record and acknowledgement, follow
[the artifact first-frame order](../../golf-cad/sessions/claude-artifact.md#first-frame): deliver
prepare's initial send, record the URL, then deliver record's repair send only if returned. For
later updates, repair and reset, follow the
[golf-cad artifact procedure](../../golf-cad/sessions/claude-artifact.md). Apply it to every `page`
send returned by a command, including `golf live post`. Do not claim a page is current until its
send and readback succeed. Read both `golf_context/runtime` and `golf_context/runtime_failure` as
the owner, using `ArtifactData` gets or `mcp__claude-artifacts__db_get` as described in the
[golf-cad artifact procedure](../../golf-cad/sessions/claude-artifact.md#audience-and-acknowledgement).
A failure without `recovered_at` is open; a success from another `viewer_id` does not close it. The
failure document holds only the latest failure. Report each (`viewer_id`, `failed_at`) once; do not
ask again on later reads. After the user answers, treat it as closed. A reload creates a new viewer,
since an artifact stage does not poll. Tell the user that the named `client` cannot show the 3D view
and mention still images if the page has them. Suggest opening the page in a browser with WebGL 2.
Do not treat `renderer_message` as agent repair steps or run `golf live` or `golf setup diagnose`
for an artifact client failure.

Post checked findings as JSON and file data using
[posts and file posts](../reference/feed-and-components.md). Render post text as text, never HTML,
and exclude secrets. Hosted questions and answers belong in chat, not on the artifact. The stage and
any page that loads its viewer with `loadViewer` share the user's format 5 face/reference groups,
the named `sections` list and assembly tree targets automatically; follow the
[host-specific selection transport](../../golf-cad/sessions/claude-artifact.md#selection-sharing-and-resets)
and [selection rules](../reference/feed-and-components.md#selection-sharing); an ordinary page
comment is not an agent message.
