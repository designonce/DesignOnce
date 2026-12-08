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
| `selection.js`                        | `shareSelection({feed, viewer, presenter, status, button})` adds a status line and button to the share `loadViewer` starts; keep it beside `viewer.js`; see below.                                                                                                            |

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

The user clicks a face to select it, Shift-clicks to add or remove faces, or drags a box with the
left button to select every face fully inside it, hidden faces included. Right drag orbits, middle
drag pans.

The project stage and full page share picks from the displayed saved models. In a Claude artifact,
`loadViewer` with a `feed` also shares the selection without more code, and `viewer.dispose()` ends
the share. `components/selection.js` must be beside `components/viewer.js`. A second
`shareSelection` call for the same viewer adds a status line and button to that share. A viewer made
with `createViewer` shares nothing until the page calls `shareSelection` for it. A pick names the
logical artifact, fingerprint, occurrence path and part. A face or edge pick also has an entity ID.
Two copies of a part can have the same name and ID. Use the occurrence path to distinguish them.

Claude chat includes `golf_selection` with the next message. In Claude Code, read the owner's
`golf_context/selection` document. On a Site, the user copies the selection into chat.

For a geometry request, match each pick's artifact and fingerprint against `golf context` and check
the page generation when available. Check `omitted` and `unsupported` before editing. If a selected
model has changed, ask for a fresh pick. Rebuilding a different model preserves the selection on an
unchanged model.
