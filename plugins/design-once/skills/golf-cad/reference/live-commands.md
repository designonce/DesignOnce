# Working on a model with the user

The live stage is golf live's one page: it shows the model, the user's selection and a history of
the commands you ran, and nothing else. golf records the commands by itself. A composed page can
subscribe to the same feed; `golf live post` sends it data and files. Ask questions in chat. See
[golf-pages](../../golf-pages/SKILL.md) for page composition.

- [Open and diagnose the page](#1-open-and-diagnose-the-page)
- [Show the user a view](#2-show-the-user-a-view)
- [What the page shows by itself](#what-the-page-shows-by-itself)
- [Ask with a script](#3-ask-with-a-script)
- [Rules](#rules)

## 1. Open and diagnose the page

- Work from the main session, never a subagent: the page's test event wakes only the main session.
- `golf live status` shows `command_routes` and `route_used` for commands, `page_access` for the
  browser, and `wake` for replies separately. `hook_error`, when present, is the last failed Stop
  hook wait; a successful wait clears it. It also says whether the live process runs, whether it can
  wake this session and whether that is confirmed (`agent`), whether the user has the page open, and
  the events not yet delivered. Models and history are kept per project across sessions.
- `golf live status` also gives `last_displayed_models`: each model entry the user's stage loaded,
  with its fingerprint, as `golf build` reports it. A matching fingerprint confirms loading, not
  current visibility or renderer health (a hidden model or lost context can retain it). Check
  current-generation `renderer_stage.status: ready` before claiming the stage works.
  `renderer_stage: null` is unknown, not failure; `failed` includes the reason in `error`. A changed
  failure is delivered once by the prompt hook, separately from selection; follow its failure output
  to repair the stage. `null` models means the user has not opened a page yet.
- `golf live selection` prints the latest format 6 selection as `{ "golf_selection": ... }`. Run it
  when the user refers to the live page or its geometry. It reads a connected Site through
  `golf live site-connect`. The record includes `tree.selected` and explicit `tree.hidden` targets
  (model name and optional node path, or report and overlay), alongside face groups. Transfer-group
  keys and owner tokens are not serialized. Inherited hides are not listed. `revisions` is null
  until the user commits a slider position. A commit carries `{report, from, to, fraction}`: at a
  stop `from` equals `to` and `fraction` is zero; between stops the keys name adjacent report
  inputs. The last commit remains while dragging. An absent catalog source at a fallback stop adds
  `faceSharing: "unsupported"`; do not use its faces as source identities. For each face set, check
  `artifact`, `fingerprint` and `occurrence` against the catalog, then read its `ids` for individual
  faces. The required `sections` array reports up to eight unique named planes as
  `{name, plane: [nx, ny, nz, d], by: "user" | "agent", on: boolean}`. Names contain 1–64 UTF-8
  bytes and cannot start with `__`; planes are finite with unit normals. `user` has `by: "user"`
  even when an agent moved it, and can be off with its last plane remembered. Other names have
  `by: "agent"` and are on. These are the current presenter's agent planes, not page-made or feature
  cuts. The record includes `sections: []` when none exist. Sections count toward the shared
  4096-entry/1 MiB limit. Extra fields and older formats, including format 4, are refused; reload
  the page rather than convert a record. For one saved pick with no other state, Copy selection
  gives the placement name and the exact `golf.selection.v1` JSON to pass to
  `golf inspect <placement> --id`. For other selections it includes readable group and section lines
  and the full format 6 record; an artifact can attach it to chat instead. Offline bundles have the
  Section toolbar but do not share or copy a selection. It prints null when there is no selection or
  section state. A stale generation prints null with `stale: true`.
- `golf live hook --prompt` is the Claude Code `UserPromptSubmit` hook command. It reads hook JSON
  from standard input. It adds a changed format-6 record and readable section lines (name, on/off
  state and plane) to the prompt context. Do not run it in normal agent work.
  `golf live hook --install` and `--remove` manage both this hook and Stop.
- `golf live open` starts command routes, then the page. Its reply includes `url`,
  `browser_reachable`, `profile`, `hook_setup` when applicable, `command_routes`, `page_access`,
  `wake` and `next`. The local `url` is `http://127.0.0.1:PORT/`, the stage; it contains no token.
  Old token URLs still work. Where a forwarder gives the user another address, pass it with
  `golf live open --public-url URL` (again on a running process to change it): the page then also
  accepts that host and origin, `url` is that address, `local_url` the loopback one, and
  `browser_reachable` is `null` because golf cannot check it. `browser_reachable` is also `null`
  where this command has another network than the live process, or where golf cannot tell whether a
  Codex session runs on the user's computer. `null` means not known, never broken: follow `next`,
  and do not stop CAD work for it. The address lasts until the process stops. The browser reloads
  the page when its HTML, JS or CSS changes (checks once a second); the server and model worker
  remain running, but temporary viewer state resets. Follow the session file for background
  execution and host-specific wake. If the process stops between turns, start it again.
- If the browser cannot reach the page (including in a container or private network), tell the user,
  offer another page route and use `golf live status` to see whether commands still reach the
  process. Do not send screenshots in place of the viewer. If the stage fails, repair or restart it
  and follow the failure output; do not give a local URL to someone who cannot reach it.
- Until `golf live status` reports `agent.confirmed: true`, the page cannot wake this session. The
  user answers in chat either way. The page server confirms the wake from what it sees: the user's
  browser loaded the page, and a test event reached this session and was answered with its
  `reply_with` command. The first turn the page starts is that test event. `golf live reply` answers
  only this test event; the page sends no other events.
- If the page does not load for the user, or no event comes after they open it, continue in chat and
  fix the page. Use `golf live status` to check whether commands still reach the process, and ask
  for replies in chat until the wake route is confirmed. Send images only if the user asks for them.
- One agent session has a project's page. If `golf live open` says another session has it, tell the
  user; do not take it over. `golf live reply` and `stop` work only from the session that has the
  page.
- `golf live stop` stops the page server. Where the page server cannot see the agent's process (as
  in Codex), it stops after 2 hours with no command, no request and no browser on the page. If the
  session that has the page has ended and the page server still runs, a new session cannot attach:
  tell the user, and offer `golf live stop --force`, which stops it from any session, then
  `golf live open`. Agent commands use a private token file or private folders. The browser has only
  the token-free page URL. Only the agent can attach, reply to events or stop the process.
- If golf reports a live process from a different golf, stop that process outside golf (for example,
  stop its background job). `golf live stop --force` cannot stop it. Then start `golf live open`
  with this build.
- The file queue needs write access to `.golf/live/live-queue/`. Read-only access cannot send
  commands or wake the agent. It works on Linux and Windows. Where a sandbox refuses a command's
  sockets, commands use it (`route_used: "queue"`) and say so in `route_note`; the page still gets
  their runs, parts and queries.

## 2. Show the user a view

Use chat for the conversation. The page never shows text you write; it shows the model and the
commands you run.

- Run `golf build` to update the saved model. Run `golf analyse <name>` to update a named report.
  Local Live reads published model fingerprints and report inputs from the project catalog. Tell the
  user in chat what changed. The saved outputs remain available after the viewer closes.
- `golf analyse --scratch NAME` inspects a configured analysis's saved inputs without rebuilding or
  page activity; TOML supplies its inputs and parameters. An explicit Python entry instead needs
  `--model`. Scratch blocks golf publication functions but is not a sandbox.
- `golf report list` lists published reports; `golf report remove NAME` retires one while keeping
  its declaration. On an artifact page, complete its returned page step and matching runtime
  acknowledgement before claiming retirement. See [saved models](saved-models.md) for size limits
  and remedies.
- A STEP comparison reports `worker: "held"` when the page worker runs it. It reports
  `worker: "local"` when a separate worker runs it.
- To point the user at a view, a section, or faint or hidden parts, run `golf render` with that
  view. If history is enabled, tell the user which render to click.
- The user can change the page theme with the control beside the view cube.
- `golf render` returns image paths. Run it to look at the model yourself, or for a PDF or other
  static file the user asked for; never to show geometry to the user in place of the viewer. It
  needs no page and no flag. Cinema JS draws every render, `--model` included, with the script's
  display settings and part styles: on a page the user has open (out of sight, in a second viewer),
  else in golf's headless browser. `golf live open` keeps one running; without it, `golf render`
  starts one for the render. Which one drew the images does not matter: do not check, report it, or
  ask the user to open a page for renders. A headless page never counts as the user watching.
- Only where no browser can run, `golf render` fails and says why and how to fix it; that error
  offers `--cpu-fallback` (golf_render on the CPU, whose images differ). Use it only after that
  error. `golf live open --no-browser` or `GOLF_RENDER_BROWSER=none` turns golf's headless browser
  off. For an explicit CPU check use
  `GOLF_RENDER_BROWSER=none golf render --renderer cpu --cpu-fallback --model plate --view top`.

## Pick from a render

For searches, use `--no-record` to get the same hits and preview files without adding Live history
or preparing a page send. Pass up to 256 points per call. Record the chosen pick normally. A
fingerprint identifies a saved build. A fresh build can invalidate a selection even if it produces
the same shape. Pick again against the new revision.

```sh
golf render --model plate --view iso --size 1200x900
# Use the original PNG path in the reply.
golf pick "$png" --at 642,318 --at 610,296 > picks.json
golf pick "$png" --at 642,318 --kind edge --tolerance 6
golf pick "$png" --at 642,318 --radius 8
golf pick "$png" --box 600,300,670,345
golf pick "$png" --at 642,318 --all
golf pick "$png" --at 642,318 --no-record
```

- Use zero-based pixels from the top left. If a preview scaled the image, multiply each coordinate
  by the original dimension divided by the displayed dimension. Round down. Use the full image
  coordinates on a sheet.
- Each point gives one group in order. Background or padding gives `hits: []`. Check `preview`
  against the intended face. One colour identifies one entity in one placement in that result.
- A point selects the front face. `--kind edge` and `--kind vertex` snap within six pixels.
  `--tolerance` finds one nearest match. `--radius` and `--box` collect visible matches. The box
  excludes its right and bottom edges. A request can cover 4,194,304 samples. Cinema can use four
  per pixel. Split a 1200×900 image into two 600×900 boxes if needed. Cosmetic thread lines are not
  physical edges.
- `--all` lists face crossings front to back. Use `through_tiles` to read the `through` image. The
  list includes hits beyond the preview limit. Treat `point_mm` as an approximate position on the
  mesh in world coordinates. Use the entity measurements for dimensions.
- Picking needs the saved model. It works offline after the browser closes. If `historical` is true,
  the CLI used an exact snapshot. Use the returned model name for later commands. If no saved
  revision matches or the PNG changed, render again. For sharing, render with `--no-pick-metadata`.

For a named placement, `golf contacts --between "plate:$face_id" --between clamp` accepts the stable
face ID from inspection. Its `faces` follow the order of the two parts. The `debug_records` array
gives their volatile record keys in the same order.

For saved features, inspection and validation, use the placement's `selection_context` with one
stable ID. See [the example](ids.md#pick-one-placement). Contacts have `selection_contexts` in parts
order. A null entity in an error or issue has no reliable handle. Keep its position when reading
`debug_record_keys` and the error's zero-based `operand_indices`.

Pass the complete selection when a definition appears more than once. The placement path
distinguishes the copies. An ID alone works where only one part matches. Use `debug_record` only to
debug that exact revision. Inspect a thread to find its cylinder faces, or a cylinder to find its
cosmetic threads.

```python
import json
import subprocess
from pathlib import Path

picked = json.loads(Path("picks.json").read_text())
hits = picked["groups"][0]["hits"]
if hits:
    hit = hits[0]
    ref = json.dumps(hit["selection"], separators=(",", ":"))
    model = picked["model"]
    subprocess.run(["golf", "inspect", hit["part"], "--model", model, "--id", ref], check=True)
    subprocess.run(["golf", "render", "--model", model, "--highlight", ref], check=True)
```

## What the page shows by itself

The stage follows your commands; you do nothing to make them show. The run card, history and phone
sheet below appear by default only on golf-live's local page. On an artifact or Site, add
`data-run-card` to `#stage` in `pages/index.html` only when the user asks for a run history. Do not
add it for a comparison or review by default. On artifacts and Sites, comparisons use the revision
slider; report other findings in chat. The stage does not list analysis reports there. For assembly
reports, the slider aligns matched parts with reliable fits at every position, including changes in
joint pose. Use the original models; do not upload repositioned copies. At **After**, parts stay
aligned. Turn Compare off to see the after assembly in its own pose. Do not measure between moved
parts mid-slide.

- A run card at the top left, to the right of the assembly tree, says "Connected" until you run
  something, then shows the latest run: its command and script, such as "build drill" or "analyse
  clearance" (a build with no script takes its target, "build frame"), with a spinner, a check or a
  cross, then the script's module docstring. Start every script with one or two lines that say what
  it does. A run whose docstring ends with `?` is marked "Answer in chat". Commands that run no
  script (`golf contacts`, `render`, `inspect`, `features`, `validate`, `export`) one after another
  count as one run, titled by the commands and then what the latest worked on, such as "contacts,
  render stand", until a script runs.
- After the run the card keeps its results until the next run: a "Changes" toggle for a build that
  changed parts (the changes, and the revision slider at the top centre, or the bottom centre in a
  narrow view), a button for each geometry query an analysis script made, each command of a series
  as a button that shows it again, or the error of a failed run. Last, it lists the targets the run
  builds in the order they build, each queued, building, reused, built, failed or skipped, folded to
  one line unless the user opens the list.
- The card's history button opens the history under it: each command you run, newest first. A folded
  row shows only the run's title. A `golf build` or `golf analyse` row shows the script's docstring,
  its target, time and outcome and the parts and queries it sent; opening it shows the error,
  checks, output and the targets it resolved. Only the newest render row shows a small picture, and
  the history keeps at most 20 renders. Render and query rows show their render or faces again.
- On a phone the model fills the screen with one line for the run at the top. Tapping it opens a
  sheet with the tabs Run, History and Tree (the assembly tree).
- When a page was open as a build began, each part the build places in an assembly appears as it is
  made, up to 256 per build. A local or Site page opened during that build shows the parts made so
  far. Without a page open as the build began, pages show the saved model when the build ends. When
  a live server runs or an artifact page is recorded, a build (or an analysis that rebuilds an input
  model) compares each changed part with the part it replaces in a separate process;
  `golf page send` does not compare. On a live page, a change appears when its target is saved (up
  to 30 s after the build ends), not while parts stream. On an artifact page, the build waits up to
  30 s for comparisons (45 s when a live server also runs) and reports `comparisons_cut_off` when
  the limit stops some. Added material shows solid green, removed material see-through red and kept
  material mostly transparent, drawn at every placement of the part, until the next run of that
  model or until the user turns changes off; a part shared by a part target and its assemblies is
  compared and uploaded once, and a new part has no change file. Once the build ends, the revision
  slider shows changed parts between Before and After; unchanged parts are hidden in the assembly
  tree only after the target's comparison ends, until changes go off. A moved part shows a dashed
  outline where it was. A failed or timed-out comparison (over 15 s) outlines the part, or the whole
  target when it failed before pairing. Clicks on a changed part select the saved part, which keeps
  its own colours under the change.
- Renders add a history entry. Inspections can colour queried faces. Neither moves the user's camera
  or plays a scan. Clicking a history entry can replay its view. **Back to model** or Escape
  restores the previous view.
- `golf live open` watches the files each saved model's build read (its Python sources, declared
  files and CAD assets). While you edit one, the models built from it pulse and the view says "Agent
  Editing Geometry". When the edit stops, they are drawn faint and grey and marked "Out of date", in
  the view and on their latest build in the history, until `golf build` saves them again. A model
  whose input target is out of date, or whose last build failed or was not valid, is out of date
  too. A volatile build is marked "May be out of date" and keeps its look. Rebuild what you changed
  before you ask the user to look at it.
- Moving the view or selecting leaves **Follow agent** on. Turning it off clears the exploration
  overlays. Turning it back on shows the latest view indicator at the user's current zoom.

A page open as a build begins can be a local page or a page of the Site connected with
`golf live site-connect`. A Site gets the rest as it happens. The local page shows each target's
state while a build runs; the Site shows it only with `data-run-card`. A Claude artifact page
changes only when you act on the `page` reply returned by each command (or `golf page send`). Its
feed records each run's targets as they ended, not their states while the build runs. The artifact
stage shows that history only with `data-run-card` on `#stage`. `golf live post` sends data and
files to custom pages under `pages/`; the stage does not show them.

## 3. Ask with a script

When the next step depends on the user's view of the geometry, ask one question at a time. Write a
script whose module docstring is the question, ending with `?`, and that returns the model the
question is about. Run it with `golf build` or `golf analyse`; the page marks that run "Answer in
chat". Ask the same question in the main chat; the user answers there. Replace `plate` with the name
of the saved model.

```python
# ask_hole.py
"""Should I widen the 6 mm hole in the plate to 8 mm?"""

def build(plate):
    return plate
```

```sh
golf build ask_hole.py:build --model build/plate --out build/ask-hole
```

To point at the hole, follow with a `golf render` of a section through it and point the user to its
history entry (see [the section view example](workflow.md#show-the-inside-with-a-section-view)).
When the user answers, change the model and tell them in chat what changed.

## Rules

- Use face IDs from the saved model of the latest build.
- Answer from the geometry (`golf inspect`, `golf contacts`), with every number's basis.
- If `golf live open` says the page's files are missing, tell the user the URL, folder and missing
  files it names. Work in chat until the page loads; run `golf live status`, repair or restart the
  stage, and follow the failure output. Send images only if the user asks for them.

## Interactive inspection

For interactive inspection of a saved model, run `golf explore plate` with the model alias. Open its
private URL in an agent browser on the same machine. Keep the URL out of shared pages, screenshots
and chat. If loopback or WebGL2 is unavailable, use `golf render` and `golf pick`.

Read the JSON directly from the command's captured stdout. Never print it or log the URL. Each link
opens one tab and the page removes the credential from the address bar. Keep that tab alive between
calls. After reload, expiry or closing it, run `golf explore plate` again for a fresh link. Leave
Live running. With Playwright you can reconnect to the same tab over CDP. The browser needs WebGL2.
For software rendering, try Chromium with
`--use-gl=angle --use-angle=swiftshader --enable-unsafe-swiftshader` in an isolated agent browser.
In Playwright, keep live objects in the page and return plain data to the tool.

```js
await page.goto(reply.url);
const image = await page.evaluate(async () => {
  const {viewer} = await window.golf.ready;
  window.frame = await viewer.captureFrame();
  await window.golf.flush();
  return Array.from(new Uint8Array(await frame.image.arrayBuffer()));
});
// Inspect the PNG and choose a pixel in the original image.
const result = await page.evaluate(async ([x, y]) => {
  const {viewer, model} = await window.golf.ready;
  const hits = frame.pick(x, y);
  if (hits.length) {
    const saved = model.resolveSelection(hits[0].selection);
    viewer.select(saved);
    await viewer.inspect(hits[0]);
  }
  await window.golf.flush();
  return hits.map(hit => hit.selection);
}, [642, 318]);
```

For pixel searches, use `frame.pick(x, y, {record: false})` or pass the same option to `pickBox`.
Record the chosen pick normally. A synchronous burst records the first eight picks and the last.
`await window.golf.flush()` returns `skippedPicks` when it dropped intermediate picks. Capture again
after `viewer.select()`. Use the placement name (for example `spacer_2`) for `golf inspect` even if
both instances have the same part name (`spacer`).

The page stays on the loaded build. Flush before rebuilding. Old views cannot be recorded once the
saved build changes. When `window.golf.newerFingerprint` appears, use
`const model = await (await window.golf.ready).model.refresh()` and capture again. A failed refresh
leaves the previous model open. A new load invalidates old hits. Keep the full `golf.selection.v1`
object for CLI inspection or Python resolution. See the
[frame options](../../golf-pages/reference/cinema-api.md#saved-selections-and-image-pixels).

Follow agent draws the exploration camera, cast and picked geometry. Turning it off clears those
overlays. The user can replay picks in either mode. Exploration leaves the user's camera and
selection groups alone. On artifacts and Sites, add `data-run-card` to `#stage` when the user
requests exploration history. On Claude, after each browser batch, follow the
[artifact send steps](../sessions/claude-artifact.md#post-and-send-changes).
