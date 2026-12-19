# Feed and page components

- [Assembly comparisons](#assembly-comparisons)
- [Viewer and revisions](#viewer-and-revisions)
- [System recordings](#system-recordings)
- [Selection sharing](#selection-sharing)

Edit the page under `pages/` in the project that `golf init` created. Keep its HTML, CSS and scripts
together. Import from the same relative paths as the generated stage; `golf page prepare` supplies
those modules. On a custom page under `pages/`, display the saved project models and reports with
this code:

```js
import { openFeed } from './golf-feed.js';
import { openProjectViewer } from './components/viewer.js';
const feed = await openFeed();
const stop = openProjectViewer(document.querySelector('#stage'), feed);
window.addEventListener('pagehide', () => {
  stop();
  feed.close();
}, { once: true });
```

Give the stage an explicit height. The project viewer follows the catalog and loads each named model
(including split `.golf-index` models on every host) in its authored placement. On golf-live's local
page, it lists analysis reports with their summaries and changed inputs. Artifacts and Sites show
comparisons in the revision slider, not a report list; report other findings in chat. A complete,
current revision report adds Cinema's slider; the local page then omits that report from its list.
Pass `{ revisions: false }` as the third argument to suppress the slider. Multiple reports get a
picker (newest publication first). The slider names each revision above its node on the track; a
click on a node or a label moves to that revision. Its Added, Removed and Shared badges turn the
surfaces of each kind of region on and off for that viewer; read the settings from
`viewer.revisionRegionState` and change one with `viewer.setRevisionRegion(region, on)`. The slider
draws through `viewer.setDisplayLayer(name, entries)`, whose layers appear in captures by default;
pass `{ capture: false }` as the third argument for a layer excluded from captures. Clear a layer
with `viewer.setDisplayLayer(name, null)`. At a stop the slider shows only that revision, and
between stops only the pair's revisions and regions: it masks every other model with that temporary
layer, not in the user's model state. Inactive report helpers use a separate temporary layer. The
Compare toggle at the right end of the badges turns the comparison off: the slider disappears and
the badges stay, the regions stay hidden and the tree controls which models show. Read it from
`viewer.revisionsShown` and change it with `viewer.setRevisionsShown(on)`. A model loaded again
after a build keeps the model and node hides of the one it replaces, by path. The badge state is not
part of the selection record. The two-argument helper also starts selection sharing and stage
acknowledgement; supplied callbacks customize these.

The generated stage also follows the agent: parts as a build makes them (pulsing and drawn over
everything while they are being built: a part an unchanged input gave does not pulse, and a streamed
part stops when its saved model loads or the build ends), the material each changed part added and
removed once its target is saved (added green, removed red, kept faint, drawn at every placement of
the part; a failed comparison outlines the part, or the whole target when it failed before pairing;
unchanged parts hide in the tree only after the target's comparison ends), and the agent's camera
and picks as overlays while **Follow agent** is on. Renders and queries leave the user's camera
alone. On golf-live's local page, a run card at the top left, right of the assembly tree, names the
latest run with its state and shows its docstring, once it ends its results (a Changes toggle that
shows the changes with the revision slider at the top centre, query buttons, or its error), and last
its targets in build order, folded to one line. Its history, which the run card's history button
opens under it, lists each command the agent ran, newest first; each finished row but the newest is
one line, the run's title such as `build drill`, until the user opens it. On a phone the model fills
the screen, the run card shows as one line at the top, and a sheet from the bottom holds the run
card, the history and the assembly tree under tabs. Only when the user asks for a run history, add
`data-run-card` to `#stage` in `pages/index.html` on an artifact or Site to show the run card,
history and phone sheet. Do not add these for a comparison or review by default. Without that
attribute, the stage does not create them. Only when the user asks for a run history on a custom
page, import `createFollow` from `./follow.js`, pass
`follow: createFollow({ feed, element: stage })` to `openProjectViewer`, and call its `dispose()` on
teardown. For the history, import `createHistory` and `createRunCards` from `./history.js`, call
`createHistory({ feed, element, follow })` with an element inside the stage, where it floats under
the run card, then `createRunCards({ feed, element: stage, history, follow })`, and for the phone
layout `createPhoneSheet({ element: stage, cards, history })` with those cards; pass
`presented: () => history.presented()` to `openProjectViewer` so render pictures draw once their
model shows, and call `dispose()` on each on teardown. `runEntries(rows)` groups the history's rows
into runs (a script, or a series of other commands) as the run card shows them. To mark the saved
models the agent is editing (they pulse, and the view says "Agent Editing Geometry") and those out
of date (drawn faint and grey under everything else with `depthMode: 'underlay'`), part by part
where golf knows which parts are affected, import `createModelStates` from `./model-state.js`, call
`createModelStates({ feed, onChange })`, call its `attach(viewer)` once the viewer exists, call its
`presented(catalog, visible, findModel)` from `openProjectViewer`'s `presented`, and call its
`dispose()` on teardown. Its `treeMarks({ target })` gives the marks of saved model `target`'s row
("Out of date", or "2 parts out of date" where only some parts are), and
`treeMarks({ target, path })` those of the row of its part at node `path` (pass them to
`viewer.tree.setMarks`, keyed by `treeKey({ model: model.name, path })`); `historyMarks` gives those
of a history row (pass it in `createHistory`'s `marks`). `onChange` is called when they change, so
set the tree's marks and call `history.redraw()` then. It reads the `model_state` records golf live
sends: `model`, `state` (`editing`, `out_of_date`, `maybe_out_of_date` or `current`, the most urgent
of the model's parts), `fingerprint`, `reason`, `files` and `parts`; `feed.state.model_states` holds
the latest of each model that is not current. `parts`, when present, lists the parts that are not
current as groups `{ state, reason, nodes }`, `nodes` runs `[first, count]` of the saved model's
drawn nodes (`/0`, `/1` and on); parts it does not list are current. Without `parts`, the state is
the whole model's. A part placed from an input target's saved model takes that input's state for the
part; the parts the model's own script makes take the state of its own files. `files` names only
files inside the project; `reason` counts those outside it.

`feed.state.activities` is the history as a list of the commands the agent ran, oldest first. Each
has `id`, `tool`, `started`, `finished`, `phase`, `about` (the script's docstring, cut to two lines
and 200 characters), `asks`, `arguments`, `result`, `error`, `presentation` and `targets`. `asks` is
true when the script's whole docstring ends with `?`: mark a question with `asks`, not `about`. A
build's or analysis's `arguments` hold its `entry` as typed and its `script`, the file it runs,
relative to the project. Its `targets` list the targets it resolves in the order they build, the
target asked for last; they change while it runs, through `activity_targets` records, only on a page
served by `golf live open` or a connected Site; an artifact page gets each run's targets as they
ended.

`feed.state.part_diffs` holds the latest `part_diff` records of each target's latest run, and
`feed.state.part_diffs_done` holds the latest non-cut `part_diff_done` record per target (the older
`part_change` record type and `part_changes` snapshot field are gone). Each `part_diff` record has
`activity`, `target`, `fingerprint`, `change` (`changed`, `new`, `removed`, `moved` or `failed`),
optional `old`/`new` part SHA-256s (`old` absent for `new`, `new` absent for `removed`), optional
`name` (display name only, not for matching), and:

- `uses`: `[[row, use], ...]` in the new split index (for `changed`, `new`, `moved` and per-part
  `failed`; absent for `removed` and target-level `failed`). On a custom page, call
  `model.partUses(row)[use]` to get `{ matrix, instances }` for each placement of that part.
- `placements`: old part-to-world 4×4 matrices in column order for `removed`, `moved`, and a
  `failed` record of a removed or moved pair (up to 256, then `more`).
- `blob` and `files`: split change index SHA-256 and `[[sha, bytes], ...]` for the index and every
  part file it names (for `changed`, `moved` and `removed`; `new` has no change file). Pass
  `{ parts: (sha, opts) => feed.partBlob(sha, opts) }` when loading `blob`.
- For `changed`: `method` (`exact` or `mesh`), `added_mm3`, `removed_mm3`, `ignored`, and optional
  `hidden` and `fallback`. For `failed`: `reason`.

Each `part_diff_done` record has `activity`, `target`, `fingerprint` and `cut` (boolean). Treat
saved instances without a `part_diff` record as unchanged only after a `part_diff_done` with
`cut: false` arrives for the loaded `fingerprint`; `cut: true` means a newer run superseded the
comparison and is not kept in `part_diffs_done`.

A signed-out artifact viewer sees saved state but no model, live DB changes or playable recording.
Do not show this snapshot as current: show its `snapshotMadeAt` date when available and ask the user
to sign in. Show loading until the model succeeds. The stage shows no renderer error or still image.
For a local stage failure, run `golf live status`, repair or restart it, and report the failure in
chat. For an artifact, read both owner-only records `golf_context/runtime` (latest viewer state) and
`golf_context/runtime_failure` (latest failure); follow the
[artifact session](../sessions/claude-artifact.md) to report the client and phase in chat and show
prepared still images there as fixed images. For a Site failure, tell the user in chat what failed.
Avoid concurrent presentations when updates arrive during model loading; dispose on a generation
change. For selection, dispose its handle **before** the viewer.

| Feed API                     | Meaning                                                                                                                                                                                                    |
| ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `feed.state`                 | `catalog` (hosted model and report manifest), `posts` (`Map`), `generation`, `progress_id`, `activities`, `part_diffs`, `part_diffs_done`                                                                  |
| `feed.status`                | `kind`: `connecting`, `live`, `catching-up`, `not-live`, `signed-out`; `missing` flags a gap; `snapshotMadeAt` is milliseconds when known                                                                  |
| `feed.projectGeometry(path)` | Loads public geometry (`.golf-index` or overlay) from the hosted project catalog                                                                                                                           |
| `feed.partBlob(sha, opts?)`  | Loads a part file by SHA-256 (accepting `{ signal, progress }`), cached across generations and models; pass `parts: (sha, opts) => feed.partBlob(sha, opts)` when calling `viewer.load` on a `.golf-index` |
| `feed.subscribe(fn)`         | Calls `fn(feed, change)` on updates; returns an unsubscribe function                                                                                                                                       |
| `feed.close()`               | Stops polling/subscriptions; call on teardown                                                                                                                                                              |

- Read a named post with `feed.state.posts.get(name)?.value`. Use
  `printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings` or run
  `golf live post findings --clear` to remove it. Render **all post text as text**, never HTML
  (`textContent`, not `innerHTML`): posted data is untrusted, and shared readers see it.
- File posts: `golf live post simulation --file build/sim/run.json` copies the file and posts
  `{file: {sha256, bytes, format?}}`. `await feed.file('simulation')` returns bytes after size and
  SHA-256 checks, or rejects missing/bad data. A Site snapshot includes file blobs; an artifact
  uploads unmapped files by hash before ordered `db_write_files` calls, splitting raw files over 12
  MiB into pieces. Act on each command's `page` reply per
  [the artifact session](../sessions/claude-artifact.md).
- Local progress IDs detect gaps and reload; Sites use cursors and restart at a snapshot after a
  gap; artifacts apply ordered documents and checkpoints. Show “Missing update” on `status.missing`,
  not “Current”. Site push needs a running process; posts made offline arrive on its next start.
  Signed-out visitors see saved state (dated if available), not a model or live updates. A new
  `generation` invalidates selections from the previous session.

## Assembly comparisons

`openProjectViewer` loads a current `assembly_comparison` from
[`matches.report`](../../golf-review/reference/compare.md#assembly-identity-and-movement). Keep both
source models, the report and its overlay in the catalog. If either source changes, rerun the
analysis. `assembly_comparison` schema 1 is refused; rerun `golf analyse NAME` for schema 2. On
golf-live's local page, the comparison has an **Overview / Details / Off** panel. On an artifact or
Site, it appears in the revision slider instead. Pass `{ comparisons: false }` to suppress it on any
host. On an artifact or Site, `{ revisions: false }` also suppresses it.

On the local page, start in **Overview**. Select a row to locate its occurrences. Purple outlines
indicate proposed groups. In **Details**, the viewer replaces only the requested occurrences with
the prepared regions. Switch between the original and revised assembly to inspect the change in
place. The buttons use assembly names, or **Before** and **After** when those names coincide. A
hidden source hides its detail. **Off** releases the view to the revision slider or model tree. Let
the viewer apply the placement transforms once. For custom picks use
[Cinema selections](cinema-api.md) and keep the occurrence separate from the face handle.

On an artifact or Site, the slider has two stops: the before and after assemblies. It uses the
assembly names, or **Before** and **After** when the names are the same. At every slider position,
the slider moves each matched after part onto its before counterpart when its `after_to_before` fit
is reliable; prepared shape details show removed, added and common regions. Unmatched parts and
matches without a reliable fit stay in the whole-assembly frame and appear as whole parts removed or
added. At **After**, matched parts stay aligned. Turn Compare off to see the after assembly in its
own pose. The frame or anchor sets the overall view and positions unmatched parts. These transforms
apply only while the comparison is shown, on the models already on the page. Do not upload
repositioned copies: they remain as duplicates when comparison is off. Distances measured between
moved parts mid-slide may exist in neither assembly. The badges and Compare toggle work as for a
revision report. If the slider can show several reports, the picker lists them all, newest first.

## Viewer and revisions

| Module from `.golf/pages/components/` | Use                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `viewer.js`                           | `openProjectViewer(stage, feed, options)` displays project models with a built-in assembly tree and revision slider and returns a cleanup function. Its two-argument form shares selection and renderer health automatically. For an offline bundle, use `loadViewer({stage, message})`. Pass `{revisions: false}` to opt out of the slider.                                                                                              |
| `revisions.js`                        | `createRevisions({viewer, stage, catalog, findOverlay, findSource, comparisons: false})` binds revision reports to Cinema's slider. Set `comparisons: true` to include assembly comparison reports. `openProjectViewer` uses it automatically on artifacts and Sites. Its `update(catalog)` preserves an unchanged slider; `setSuspended('playback', true)` suspends it during playback and `setSuspended('playback', false)` resumes it. |
| `system-playback.js`                  | `createSystemPlayback({feed, viewer, container, controls?, panels?, onShow?, onHide?, partModels?})` uses the **same** viewer; see below.                                                                                                                                                                                                                                                                                                 |
| `selection.js`                        | `shareSelection({feed, viewer, presenter, status})` adds a status line and Ctrl+C hint to the share `loadViewer` starts; keep it beside `viewer.js`; see below.                                                                                                                                                                                                                                                                           |

For sections, measurements, overlays and offline bundle loading, read
[Cinema JS API](cinema-api.md). `components/example.js` is an optional **offline** bundle example,
not the hosted page workflow.

## System recordings

In a modelling script, construct a `golf_py.system.Model`, call `model.run()` and then
`run.export(path=..., parts=..., bodies=...)` (see
[System models](../../golf-cad/reference/api.md#system-models)), then post the file as above.
`golf-system-recording` versions 1 and 2 are checked; `feed.file` checks bytes before playback. In a
custom page:

```js
import { createSystemPlayback } from './components/system-playback.js';
const system = createSystemPlayback({ feed, viewer: page.viewer,
  container: document.querySelector('#simulation'),
  onShow: () => { /* suspend the revision view */ }, onHide: () => { /* resume it */ } });
const stopSystem = feed.subscribe(() => system.render());
await system.select();
system.playback?.play();
// On teardown: stopSystem(); await system.dispose();
```

`hide()` pauses and restores the CAD view; `dispose()` cleans up. `playback` supports `play`,
`pause`, `seek(seconds)`, `value`, `poses` and `onChange`. Optional `panels` names: `inspector`,
`diagram`, `scopes`, `events`, `measures`. Include inline `transfer` parts in the recording. Feed
playback does not fetch `transfer_url` parts. Signed-out artifact visitors cannot play feed-backed
recordings.

## Selection sharing

The user selects faces and assembly tree targets independently. The built-in tree lists models,
their nodes and part occurrences, and report overlays. Clicking a row highlights it without changing
a face group; its eye toggles an explicit hide. Children of hidden parents are dimmed, but only
explicit hides appear in `tree.hidden`. Pointing at a face shows it in a light version of the
current group colour. Click selects a face. Shift-click adds or removes faces in the current group.
A left drag selects fully enclosed visible faces by default. Ctrl takes faces the box touches; Alt
includes hidden faces. Both modes work together. Sections, hidden models and faces styled invisible
stay excluded. Shift held during a drag adds to the current group. Each key reverses its option
until released, and the controls hint lists these keys while the box is drawn. Set
`viewer.inclusiveSelect` or `viewer.xraySelect` from code. Right drag orbits. Middle drag pans.
Selected face edges use the group colour and a wider line. A key change updates a stationary box.
The box uses the resolved binding holds, so a remapped hold can replace Alt or Ctrl. The hint shows
active bindings and updates when the page changes `viewer.bindings`; `viewer.addHint` lines stay
until removed. See [controls and bindings](cinema-api.md#controls-and-bindings) before changing page
input. On touch, one finger orbits, two fingers pan, pinch zooms and twist rolls. Orbit and roll
ease with motion smoothing; pan follows the pointer.

The groups are orange, green and blue. Orange is the default. `viewer.selectionGroups` returns all
three groups, including empty groups. `viewer.selectionGroup` names the active group.
`viewer.select(face)` replaces every group. Use `{ group: 'green', add: true }` to retain other
groups without changing the active group. The selection component reads `selectionGroups` for
sharing; wire records still use `groups` and `colour`. After the first selection or reference, the
dots at the bottom select a group. A ring marks the current group. New selections and references use
that group. The component reads the public `viewer.references` handle snapshot and subscribes to
`referencechange` and `modelvisibilitychange`. The latter carries `{ model, paths, revision }` for
stored `hidden` or `shown` changes and attached references whose effective visibility changes
through styles. The viewer's private store supplies badge counts and removal by kind;
`viewer.references` has no collection methods. A committed model removal drops its handles in every
viewer before the model change event. A rebuild drops unattached references and any attached
reference without proof that the same face survives. Lines with removed points also go away. A
removed handle keeps its options but rejects changes.

The reference tool is beside measurement and Section on the view-cube wheel. Its outer ring offers
Point, Axis and Plane. Every activation starts at Point; the choice then stays until the tool
closes. A point click starts a chain; Shift-click connects to the previous point. Axis and Plane
ignore Shift. Ctrl snaps to an edge or vertex; on macOS, Cmd also snaps. Alt is for box selection,
not reference placement. The cursor previews the chosen kind. Escape ends a chain without changing
that choice. Axis and plane gizmos change their direction or position. Badges under the cube count
each group and reference kind. Their X removes that kind and group. The faint bottom-left hint lists
the current controls. A badge uses a colored edge instead of a color name. The badges hide while the
inspection panel is open. The measure and reference tools turn each other off. Measurement uses the
same shared selection, model colours, hover and outlines as select mode. An unmodified click retains
up to two selected entities in the active group, dropping the older one on a third click.
Shift-click and box drag keep their normal selection behaviour; the measure binding owns the click
and then updates the selection, including clearing that group on a miss. The hint lists the measure
actions.

The project stage writes
`{ "golf_selection": { "format": 6, "generation": "…", "version": null, "at": 1760000000000, "groups": [ … ], "tree": { "selected": null, "hidden": [] }, "revisions": null, "sections": [{ "name": "user", "plane": [0, 0, 1, 2], "by": "user", "on": false }], "omitted": 0, "unsupported": 0 } }`.
`sections` is required, even when empty. It reports the toolbar's remembered `user` plane first
(including when off), then active presenter-owned agent planes, not cuts made by page code or
feature views. Each name is unique, 1–64 UTF-8 bytes and not prefixed with `__`; planes have finite
unit normals. Only `user` can be off. Section changes publish only when `sectionchange.final` is
true. Sections count toward the shared entry and byte limits before faces, references and tree
entries. Each group has `colour`, `entities` and `references`. Each entity set has `part` and
`ids: [{ id, instance?, selection?, scope? }]`. A saved pick carries the full `golf.selection.v1` in
`selection`. Only use entries with that field for saved inspection. Project entries also have
`artifact`, `fingerprint` and `occurrence` once per model, occurrence and part. References have
model-space coordinates, a kind and a name. Sharing copies each checked handle's options to plain
data, not the token or wrapper. It checks the current owner and attachment before adding an artifact
identity. A hidden, missing or mismatched attachment counts as unsupported. The component listens
for `modelvisibilitychange` to refresh without a new selection or reference write. The `on` field
identifies a verified face and its instance. When there is a selection, reference or section, the
highlighted Copy selection hint shows Ctrl+C (Cmd+C on macOS). In an artifact open beside a
conversation, the shortcut adds the selection to the chat box as one attachment: its readable lines,
and the JSON record when it fits in 4 KiB. For a single saved pick without other state, the
clipboard holds the placement name and the reusable `golf.selection.v1` JSON. Other copies include
readable group and section lines (name, owner, on/off and plane) followed by the complete format 6
JSON record. The page claims copy through `viewer.onAction('copySelection', handler)`, returning
`true` only when it has a record. Canvas keys go through the input router; outside a focused canvas
one page listener chooses the active share. Editable controls and selected text keep the browser's
copy action. Disposal removes the claim and, after the last share, the page listener. Older formats,
including format 4, are refused with a reload message. Tree-only and revision-only changes also
write records. On slider release, node or label click or keyboard commit, `revisions` becomes
`{ "report": "bracket-history", "from": "accepted", "to": "working", "fraction": 0.4 }`. At an exact
stop, `from` and `to` are the same input key and `fraction` is zero. A face or tree edit while
dragging retains the last committed revision, not the live position. A fallback stop with no source
model adds `faceSharing: "unsupported"` and increments `unsupported`; changing or removing its
report clears the committed state. The selected target, revision, hidden targets, sections, faces
and references share a 4096-entry/1 MiB limit (256 entries or 3072 bytes in an artifact). Tree
targets identify the artifact or report/overlay, fingerprint, runtime model name and optional node
path (`occurrence`). They never contain transfer-group keys or owner tokens. Check the catalog and
request a fresh selection after geometry changes.

`components/selection.js` must be beside `components/viewer.js`. A viewer made with `createViewer`
shares nothing until the page calls `shareSelection`. Pass the current presenter so its named
sections can be shared. A second `shareSelection` call adds a status line. Offline bundles have the
Section toolbar and dialog but do not share or copy a selection. A pick names the logical artifact,
fingerprint, occurrence path and part. Two copies can have the same name and ID. Use the occurrence
path to distinguish them.

| Host                      | Delivery                                                                                                                        |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Claude artifact           | The artifact store at `golf_context/selection` and presence hold `{ golf_selection: ... }`.                                     |
| Claude Code live page     | The page posts the record. The installed `UserPromptSubmit` hook adds a changed record to the next prompt.                      |
| Codex or a fallback agent | Run `golf live selection` when the user refers to the page or its geometry.                                                     |
| Site                      | The page posts to its Worker. `golf live selection` reads it through `golf live site-connect`. Static snapshots have copy only. |

For a geometry request, match each face set's artifact and fingerprint against `golf context`, then
use its `ids` for individual faces. Check the page generation, `omitted` and `unsupported` before
editing. If a selected model changed, ask for a fresh selection.
