---
name: golf-pages
description: Builds an interactive page for an initialized golf model. Load after golf only when the user requests a live page, Claude artifact or ChatGPT Site for CAD review or sections; not for 2D drawings, PCB layout, game meshes, generic 3D art or ordinary websites.
---

# Interactive CAD pages

If golf is not installed or the project is not initialized, follow [golf](../golf/SKILL.md)'s first
steps first.

Follow golf's first-frame route before composing a page. For a page request without new model files,
use the current model and a page this session can reuse; ask for files only if there is no usable
model. With no host session id, use a new page unless the user supplies a URL. Ask who can see a
requested team page before sharing. The stage, with its history of the agent's commands, is golf
live's only page; `golf page prepare` publishes `pages/index.html`, the stage `golf init` writes.

After the first stage has been shown, build the named model and run the named analysis before
updating the page with findings or a slider. For assemblies, use `compare_parts` and
`matches.report`. Include both source models and the comparison report in the catalog. The stage
shows the overview and prepared material details in a panel on golf-live's local page. On an
artifact or Site, its slider moves matched after parts onto their before counterparts at every
position when the report has reliable fits. Turn Compare off to see the after model in its own pose.
Do not build or upload repositioned model copies for this: they remain as duplicates when comparison
is off. For source picks keep the occurrence and face together. See
[assembly views](reference/feed-and-components.md#assembly-comparisons). For aligned part revisions
use `golf_live_worker.revisions:compare`; the renderer stage shows its slider. See
[feed and components](reference/feed-and-components.md). Select the model and report in the project
catalog. Publish only the selected geometry and public report data. Keep private model pickles and
cached prerequisites out of page assets.

## Add what the task needs

1. Use the existing session feed for models, versions and posts. When the user needs more than the
   stage (findings or custom playback), compose an entry for **this task** on that feed rather than
   filling in a review template. A named revision analysis needs no custom page: the existing stage
   shows the slider. See [feed and components](reference/feed-and-components.md) for `openFeed`, the
   viewer, revision slider, the history, file posts, selection and cleanup.

2. After checking the saved model, post findings as JSON data, for example:

   ```sh
   printf '%s\n' '{"finding":"Check the bore at the rear"}' | golf live post findings
   golf live post simulation --file build/sim/run.json
   ```

   Use `golf live post findings --clear` to withdraw the named post. A post updates the same page,
   including an artifact's `page` send; **do not republish for new findings or files** for signed-in
   readers. To change markup, scripts or layout on an artifact, or when a send is refused with the
   republish message after a golf update that changes the page format, edit `pages/` as needed, run
   `golf page prepare` and publish a new version to this session's existing URL after reading its
   actual audience; keep its feed and capabilities (after a page-format republish, follow with a
   full send). Without a host session id, do not reuse a stored URL unless the user supplies it.
   Open copies reload. A signed-out artifact snapshot refresh requires a requested republish. Do not
   put secrets in posts: everyone with page access can read them. Handle artifact sends as directed
   by its session file.

3. After each structural publish, and again after several live model/report replacements, inspect
   the *rendered page in the actual host* at the current URL: verify visible models, aligned
   geometry, panel coverage, slider stops, empty/error states and selection. Confirm fresh
   generation/catalog acknowledgement, but do not treat it as visual proof. If the host offers an
   artifact preview, screenshot or browser/emulator tool, use it to inspect what is drawn; do not
   send that image instead of the interactive page. If no page-view tool is available, say
   explicitly that you could not inspect the rendered page and ask the user to confirm its
   appearance. `golf render` draws a model, not the composed artifact page; `golf page prepare`
   produces local stills, not an emulated screenshot. If the local stage fails, run
   `golf live status`, repair or restart it, and report the failure in chat. For an open artifact
   failure, name the client and phase in chat and show prepared still images there as fixed images,
   not an interactive view. If a `draw_timeout` stays open, say the 3D view is slow and offer to
   send less geometry. Neither page shows errors or still images. A static HTTP server alone does
   not supply a live feed.

If a full or beta local stage cannot download its runtime, check the registry in
`NPM_CONFIG_REGISTRY` or `npm_config_registry` and whether npm is available. Golf tries
`npm pack --ignore-scripts` automatically after a failed direct download. A verified cache works
offline. Report a hash mismatch and stop. Published page imports still use jsDelivr.

Keep the homepage in `pages/index.html`. Put additional pages in `pages/<name>/index.html`. For an
artifact client that cannot load jsDelivr, use the bundled preparation instructions in the
[artifact session](../golf-cad/sessions/claude-artifact.md). Run `golf page prepare` after an edit.
Publish exactly the files it returns; do not add runtime files by hand. Its manifest maps each
served path to its source file. Copy any additional components from `.golf/pages/components/` into
the authored page directory. For static reports, see
[offline starters](reference/offline-review-spin.md).

## Evidence and conversation

For modelling and geometry commands read [golf-cad](../golf-cad/SKILL.md); for comparisons,
engineering conclusions and what remains unchecked read [golf-review](../golf-review/SKILL.md). For
review evidence use golf-review. Turn a current Cinema hit into a selection with
`viewer.selectionFromHit(hit)`. Keep its `occurrenceRef` for repeated parts. Re-pick after a model
commit. Use Python feature handles for edits and
[Cinema selections](reference/cinema-api.md#parts-and-faces) for display and measurement. Pages show
the feature, but questions and answers belong in **chat**, never in page forms; golf's pages never
show text the agent writes. Before acting on “this face”, read the
[selection rules](reference/feed-and-components.md#selection-sharing).

## Deliver for this session

Use the working route/profile, not a previous project's record. `golf context` reports a profile
when confirmed; `golf live open` and `golf page prepare` return the provisional profile of their
route. Read only the corresponding delivery instructions:

| Route                                         | Session instructions                           |
| --------------------------------------------- | ---------------------------------------------- |
| Claude Code local                             | [claude-live](sessions/claude-live.md)         |
| Remote Claude (Claude Code or the Claude app) | [claude-artifact](sessions/claude-artifact.md) |
| Codex local                                   | [codex-live](sessions/codex-live.md)           |
| ChatGPT Site                                  | [codex-artifact](sessions/codex-artifact.md)   |

Before customizing page input or reference controls, read the
[Cinema JS controls and references](reference/cinema-api.md#controls-and-bindings). For advanced
viewer calls, read [Cinema JS API](reference/cinema-api.md). For appearance changes, read the short
[style guide](reference/style-guide.md). For face bounds and CAD curve styles, read
[the Cinema JS API](reference/cinema-api.md#curve-styles). If a **static** review or spin page is
explicitly needed, use the optional
[offline review/spin starters](reference/offline-review-spin.md); `golf bundle` and `prepare.py` are
not prerequisites for a live custom page.
