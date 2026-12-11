# Feed and page components

- [Viewer and diff](#viewer-and-diff)
- [System recordings](#system-recordings)
- [Selection sharing](#selection-sharing)

Edit the page under `pages/` in the project that `golf init` created. Keep its HTML, CSS and scripts
together. Import from the same relative paths as the generated stage; `golf page prepare` supplies
those modules. On a custom page under `pages/`, display the saved project models and reports with
this code:

```js
import { openFeed } from './golf-feed.js';
import { openProjectViewer } from './components/viewer.js';
import { runtimeAcknowledgement } from './selection.js';

const feed = await openFeed();
const stop = openProjectViewer(document.querySelector('#stage'), feed, {
  acknowledge: runtimeAcknowledgement(feed),
});
window.addEventListener('pagehide', () => {
  stop();
  feed.close();
}, { once: true });
```

Give the stage an explicit height. The project viewer follows the catalog and loads each named model
in its authored placement. It displays analysis reports and identifies changed inputs.

A signed-out artifact viewer sees saved state but no model, live DB changes or playable recording.
Do not show this snapshot as current: show its `snapshotMadeAt` date when available and ask the user
to sign in. Show loading/errors and a render fallback until the model succeeds. Avoid concurrent
presentations when updates arrive during model loading; dispose on a generation change. For
selection, dispose its handle **before** the viewer.

| Feed API                     | Meaning                                                                                                                                   |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `feed.state`                 | `catalog` (hosted model and report manifest), `posts` (`Map`), `generation`, `progress_id`, `threads`                                     |
| `feed.status`                | `kind`: `connecting`, `live`, `catching-up`, `not-live`, `signed-out`; `missing` flags a gap; `snapshotMadeAt` is milliseconds when known |
| `feed.projectGeometry(path)` | Loads public geometry from the hosted project catalog                                                                                     |
| `feed.subscribe(fn)`         | Calls `fn(feed, change)` on updates; returns an unsubscribe function                                                                      |
| `feed.close()`               | Stops polling/subscriptions; call on teardown                                                                                             |

- Read a named post with `feed.state.posts.get(name)?.value`. Use
  `printf '%s\n' '{"finding":"Check this bore"}' | golf live post findings` or run
  `golf live post findings --clear` to remove it. Render **all post text as text**, never HTML
  (`textContent`, not `innerHTML`): posted data is untrusted, and shared readers see it.
- File posts: `golf live post simulation --file build/sim/run.json` copies the file and posts
  `{file: {sha256, bytes, format?}}`. `await feed.file('simulation')` returns bytes after size and
  SHA-256 checks, or rejects missing/bad data. A Site snapshot includes file blobs; an artifact
  uploads files before ordered documents, splitting raw files over 12 MiB into pieces. Deliver each
  artifact `page` send per [the artifact session](../sessions/claude-artifact.md).
- Local progress IDs detect gaps and reload; Sites use cursors and restart at a snapshot after a
  gap; artifacts apply ordered documents and checkpoints. Show “Missing update” on `status.missing`,
  not “Current”. Site push needs a running process; posts made offline arrive on its next start.
  Signed-out visitors see saved state (dated if available), not a model or live updates. A new
  `generation` invalidates selections from the previous session.

## Viewer and diff

| Module from `.golf/pages/components/` | Use                                                                                                                                                                                                                                                                           |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `viewer.js`                           | `openProjectViewer(stage, feed, options)` displays project models and returns a cleanup function. For an offline bundle, use `loadViewer({stage, message, fallback})`.                                                                                                        |
| `diff.js`                             | `hasDiff(model)` tests for diff regions. `createDiff({viewer, model, presenter, controls, legend, before, after, prefix})` switches `show(mode)`, where mode is `'changes'`, `'before'` or `'after'`; controls have `data-mode`. Call `dispose()` before replacing the model. |
| `system-playback.js`                  | `createSystemPlayback({feed, viewer, container, controls?, panels?, onShow?, onHide?, partModels?})` uses the **same** viewer; see below.                                                                                                                                     |
| `selection.js`                        | `shareSelection({feed, viewer, presenter, status})` adds a status line and Ctrl+C hint to the share `loadViewer` starts; keep it beside `viewer.js`; see below.                                                                                                               |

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
  onShow: () => { /* hide CAD/diff */ }, onHide: () => { /* restore CAD/diff */ } });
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

The user selects faces only. Pointing at a face shows it in a light version of the current group
colour. Click selects a face. Shift-click adds or removes faces in the current group. A left drag
selects fully enclosed visible faces by default. Ctrl takes faces the box touches; Alt includes
hidden faces. Both modes work together. Sections, hidden models and faces styled invisible stay
excluded. Shift held during a drag adds to the current group. Each key reverses its option until
released, and the controls hint lists these keys while the box is drawn. A key change updates a
stationary box. The box uses the resolved binding holds, so a remapped hold can replace Alt or Ctrl.
The hint lists the active bindings and updates when the page changes `viewer.bindings`. Page-owned
`viewer.addHint` lines remain until their handles are removed. The highlighted Copy selection hint
exists only while there is a record to copy. See
[controls and bindings](cinema-api.md#controls-and-bindings) before remapping page input. Set
`viewer.inclusiveSelect` or `viewer.xraySelect` from code. Right drag orbits. Middle drag pans. On
touch, one finger orbits, two fingers pan, pinch zooms, and twist rolls. Orbit and roll ease with
motion smoothing. Pan follows the pointer directly. Selected face edges use the group colour and a
wider line.

The groups are orange, green and blue. Orange is the default. `viewer.selectionGroups` returns all
three groups, including empty groups. `viewer.selectionGroup` names the active group.
`viewer.select(face)` replaces every group. Use `{ group: 'green', add: true }` to retain other
groups without changing the active group. The selection component reads `selectionGroups` for
sharing; wire records still use `groups` and `colour`. After the first selection or reference, the
dots at the bottom select a group. A ring marks the current group. New selections and references use
that group. The component reads the public `viewer.references` handle snapshot and subscribes to
`referencechange` and `modelvisibilitychange`. The latter carries a visibility revision for attached
occurrences. The viewer's private store supplies badge counts and removal by kind;
`viewer.references` has no collection methods. A committed model removal drops its handles in every
viewer before the model change event. A rebuild drops unattached references and any attached
reference without proof that the same face survives. Lines with removed points also go away. A
removed handle keeps its options but rejects changes.

The reference tool is beside theme, hidden edges and measurement on the view-cube wheel. Click
places a point that can start a chain. Shift-click connects the new point to the last point. A plain
click starts a new chain without a line. Ctrl snaps to an edge or vertex. On macOS, Cmd also snaps.
Alt-click places a surface-normal axis. Alt-Shift-click places a plane normal to the surface. The
resolved modes control both placement and preview: plane takes priority over axis and chain, and
axis takes priority over chain. A remapped axis action can place an axis without Alt. The cursor
previews the point or datum. Escape ends a chain. Axis and plane gizmos change their direction or
position. Badges under the cube count each group and reference kind. Their X removes that kind and
group. The faint bottom-left hint lists the current controls. A badge uses a colored edge instead of
a color name. The badges hide while the inspection panel is open. The measure and reference tools
turn each other off. Measurement keeps the selection for sharing but hides its model colors and
hover. Clicks and box drags do not select while measuring. The hint lists the measure actions.

The project stage and full page write
`{ "golf_selection": { "format": 2, "generation": "…", "groups": [ … ], "omitted": 0, "unsupported": 0 } }`.
Each group has `colour`, `faces` and `references`. Faces include `part` and `id`. Project faces also
include `artifact`, `fingerprint` and `occurrence`. References have model-space coordinates, a kind
and a name. The component copies each handle's options into plain format 2 fields. It validates its
current owner and the attached occurrence and face before sharing it. An `on` field identifies a
verified face and its instance. A hidden or stale reference, or one with a missing face, is omitted
and counted as `unsupported`. Showing the same model name again does not restore the old owner's
identity. A visible occurrence remains shareable when another occurrence is hidden. When there is a
selection or reference, the highlighted Copy selection hint shows Ctrl+C (Cmd+C on macOS). The page
claims this action through `viewer.onAction('copySelection', handler)`. The handler returns `true`
only when it has a record to copy. A second share of the same viewer reuses its claim. Dispose the
share to remove its claim and hint.

A canvas owns its focused copy key. Outside the canvas, focus or a pointer press on a viewer or its
associated controls chooses that viewer's share. The page routes copy to that one viewer. Inputs,
textareas, selects, editable content and selected page text retain native copy. The page prevents
the browser default only when a share claims copy. In an artifact open beside a conversation, the
shortcut adds the selection to the chat box as one attachment: its readable lines, and the JSON
record when it fits in 4 KiB. Elsewhere it copies the readable lines followed by the complete JSON
record. The page refuses format 1 and asks for a reload.

`components/selection.js` must be beside `components/viewer.js`. A viewer made with `createViewer`
shares nothing until the page calls `shareSelection`. A second `shareSelection` call adds a status
line. A pick names the logical artifact, fingerprint, occurrence path and part. Two copies can have
the same name and ID. Use the occurrence path to distinguish them.

| Host                      | Delivery                                                                                                                        |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Claude artifact           | The artifact store at `golf_context/selection` and presence hold `{ golf_selection: ... }`.                                     |
| Claude Code live page     | The page posts the record. The installed `UserPromptSubmit` hook adds a changed record to the next prompt.                      |
| Codex or a fallback agent | Run `golf live selection` when the user refers to the page or its geometry.                                                     |
| Site                      | The page posts to its Worker. `golf live selection` reads it through `golf live site-connect`. Static snapshots have copy only. |

For a geometry request, match each pick's artifact and fingerprint against `golf context`. Check the
page generation, `omitted` and `unsupported` before editing. If a selected model changed, ask for a
fresh selection.
