# Working on a model with the user

The live stage shows the model; the full page shows history and selection. A composed page can
subscribe to the same feed; publish structure changes, post findings and files as data. Ask for
answers in chat. See [golf-pages](../../golf-pages/SKILL.md) for page composition.

- [Open and diagnose the page](#1-open-and-diagnose-the-page)
- [Work in threads](#2-work-in-threads)
- [Keep the user informed](#keep-the-user-informed)
- [Ask in the model](#3-ask-in-the-model)
- [Rules](#rules)

## 1. Open and diagnose the page

- Work from the main session, never a subagent: a click wakes only the main session.
- `golf live status` shows `command_routes` and `route_used` for commands, `page_access` for the
  browser, and `wake` for replies separately. `hook_error`, when present, is the last failed Stop
  hook wait; a successful wait clears it. It also says whether the live process runs, whether it can
  wake this session and whether that is confirmed (`agent`), whether the user has the page open, the
  active thread, and the events not yet delivered or answered. Models and history are kept per
  project across sessions. Resume a thread only if it belongs to this task.
- `golf live status` also gives `last_displayed_models`: each model entry the user's stage or full
  page loaded, with its fingerprint, as `golf build` reports it. A matching fingerprint confirms
  loading, not current visibility or renderer health (a hidden model or lost context can retain it).
  Check current-generation `renderer_stage.status: ready` before claiming the stage works.
  `renderer_stage: null` is unknown, not failure; `failed` includes the reason in `error`. A changed
  failure is delivered once by the prompt hook, separately from selection; follow its failure output
  to repair the stage. `null` models means the user has not opened a page yet.
- `golf live selection` prints the latest format 5 selection as `{ "golf_selection": ... }`. Run it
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
  the page rather than convert a record. Copy selection includes readable section lines with name,
  owner, on/off and plane followed by the full format 5 JSON record; an artifact can attach it to
  chat instead. Offline bundles have the Section toolbar but do not share or copy a selection. It
  prints null when there is no selection or section state. A stale generation prints null with
  `stale: true`.
- `golf live hook --prompt` is the Claude Code `UserPromptSubmit` hook command. It reads hook JSON
  from standard input. It adds a changed format-5 record and readable section lines (name, on/off
  state and plane) to the prompt context. Do not run it in normal agent work.
  `golf live hook --install` and `--remove` manage both this hook and Stop.
- `golf live open` starts command routes, then the page. Its reply includes `stage_url` (default
  `url`), `full_page_url` (`--full` selects this as `url`), `browser_reachable`, `profile`,
  `hook_setup` when applicable, `command_routes`, `page_access`, `wake` and `next`. The local
  `stage_url` is `http://127.0.0.1:PORT/`, and `full_page_url` is `http://127.0.0.1:PORT/live.html`;
  neither contains a token. Old token URLs still work. The browser reloads either page when its
  HTML, JS or CSS changes (checks once a second); the server and model worker remain running, but
  temporary viewer state resets. Follow the session file for background execution and host-specific
  wake. If the process stops between turns, start it again.
- If the browser cannot reach the page (including in a container or private network), tell the user,
  offer another page route and use `golf live status` to see whether commands still reach the
  process. Do not send screenshots in place of the viewer. If the stage fails, repair or restart it
  and follow the failure output; do not give a local URL to someone who cannot reach it.
- Until `golf live status` reports `agent.confirmed: true`, do not promise the user live replies.
  The page server confirms the wake from what it sees: the user's browser loaded the page, and a
  test event reached this session and was answered with its `reply_with` command. The first turn the
  page starts is that test event.
- If the page does not load for the user, or no event comes after they open it, continue in chat and
  fix the page. Use `golf live status` to check whether commands still reach the process, and ask
  for replies in chat until the wake route is confirmed. Send images only if the user asks for them.
- If the open threads are another task's, tell the user, and start a new thread for this task.
- One agent session has a project's page. If `golf live open` says another session has it, tell the
  user; do not take it over. `golf live message`, `close`, `reply` and `stop` work only from the
  session that has the page.
- `golf live stop` stops the page server. Where the page server cannot see the agent's process (as
  in Codex), it stops after 2 hours with no command, no request and no browser on the page. If the
  session that has the page has ended and the page server still runs, a new session cannot attach:
  tell the user, and offer `golf live stop --force`, which stops it from any session, then
  `golf live open`. Agent commands use a private token file or private folders. The browser has only
  the token-free page URL. It can answer questions and submit captures. Only the agent can attach,
  reply to events or stop the process.
- If golf reports a live process from a different golf, stop that process outside golf (for example,
  stop its background job). `golf live stop --force` cannot stop it. Then start `golf live open`
  with this build.
- The file queue needs write access to `.golf/live/live-queue/`. Read-only access cannot send
  commands or wake the agent.

## 2. Work in threads

- Use `golf live message` to open a thread for progress after the first frame; give it a short
  `title` and a line about the work. Keep the thread open across related chat turns.
- `golf live message` replies with the thread number and whether it added a note; a new thread reply
  also includes `viewer_connected`. `golf live close` replies with the closed thread number,
  question indexes, `viewer_connected` and warnings. `viewer_connected` is true only for a page in a
  browser the user sees, never a headless one. Use `golf live status` for the full history.
- `golf live message` and `golf live close` read JSON from a file (`golf live message note.json`) or
  from standard input, never from shell arguments. `message` requires `message` (text); optional
  fields are `title` (when opening or first naming a thread golf opened as "Commands"),
  `presentation` (view), and `links` (named views). Example:
  `{"message":"Checking the plate","title":"Plate"}`. Set `ask_in_chat` to true for a question. When
  you move to a different topic, you can close this thread with a short summary, for example
  `{"summary":"The plate has four 4 mm holes."}`.
- A STEP comparison reports `worker: "held"` when the page worker runs it. It reports
  `worker: "local"` when a separate worker runs it.
- Run `golf build` to update the saved model. Run `golf analyse <name>` to update a named report.
  Local Live reads published model fingerprints and report inputs from the project catalog. Use
  `golf live message` to tell the user what changed. The saved outputs remain available after the
  viewer closes.
- Name faces and features with links, `[bore 6](geometry:bore)`, and give each name a presentation
  in `links`:
  - `parts`, and `faces` of exactly one part, with ids from `golf inspect` on the saved model. The
    other parts are drawn see-through; with `faces`, so is that part, and the faces solid, so faces
    inside it show. A diff's regions are parts with their full names, such as `diff/removed[0]`; the
    shorter names `render` takes do not work here;
  - `view` (`front`, `back`, `left`, `right`, `top`, `bottom`, `iso`);
  - `show_features: [{"part":"plate","id":"Hole(1v3)"}]` shows a hole or thin wall from
    `golf features` in a section view. Copy the feature ID from the result for that saved model.
    Golf sets the section plane, view and highlight.
  - `sections`, named cuts such as
    `[{"name":"cut-a","plane":[0,0,1,2],"handle":"both","show":true,"hatch":true,"ghost":true}]`.
    The plane keeps points where `n·p >= d` (CAD mm). Use `{"name":"cut-a","remove":true}` to remove
    one; omitted agent cuts go away on the next presentation. `user` names the toolbar plane:
    omitting it leaves the user's cut alone, naming it updates it, and
    `{"name":"user","remove":true}` turns it off. For a cutaway made from several planes, set
    `union:true` on each plane. An ordinary `user` plane still applies. `models` lists shown viewer
    model names, not CAD part names. At most eight entries are allowed, with distinct nonempty names
    of at most 64 UTF-8 bytes that do not begin `__`. `handle` is `false`, `true` (translation),
    `'translate'`, `'rotate'` or `'both'`; `show`, `ghost`, `hatch` and `union` default to false, as
    does the handle. Omit `models` to cut all shown models. Cuts change only the picture;
  - `annotation`, a note at the faces;
  - `artifact` and `fingerprint` identify the saved model. Copy both values from the build result
    into each geometry link. If the fingerprint changes, inspect the new model and create a new
    link.
  - `measurement`, one or two `{part, face}` surfaces and an optional `field` (`Diameter`,
    `PlaneSeparation`, `MinimumDistance`); the page shows golf's value at the faces.
- PNG `golf render` and script display still take `section` (up to three planes) and
  `section_ghost`; those are not stage presentation fields. Automatic stage views for PNG renders
  use named `render-1` through `render-3` cuts with `union:true`.
- Messages are short Markdown: the action or finding first, no private reasoning. Presentation
  errors show in `golf live status`.

## Keep the user informed

Use chat for the conversation. Use the root to show the face, section, measurement or change you are
discussing.

- While a thread is open, `golf live message` adds a progress note to it. Send a note before a long
  step, after each run with what it showed, when a check finds something, when the plan changes, and
  when research gives a result. Keep each note to one to three lines.
- Give every message, note and close something to look at: a `presentation`, or links on the parts
  and faces it is about. A finding without a view makes the user search the model for it.
- In Activity, the user can replay a note that has a model view. Give the note a short first line
  that names the inspection.
- The user can change the page theme with the control beside the view cube.
- `golf render` returns image paths. Run it to look at the model yourself, or for a PDF or other
  static file the user asked for; never to show geometry to the user in place of the viewer. It
  needs no page and no flag. Cinema JS draws every render, `--model` included, with the script's
  display settings and part styles: on a page the user has open (out of sight; their view does not
  change), else in golf's headless browser. `golf live open` keeps one running; without it,
  `golf render` starts one for the render. Which one drew the images does not matter: do not check,
  report it, or ask the user to open a page for renders. A headless page never counts as the user
  watching.
- Only where no browser can run, `golf render` fails and says why and how to fix it; that error
  offers `--cpu-fallback` (golf_render on the CPU, whose images differ). Use it only after that
  error. `golf live open --no-browser` or `GOLF_RENDER_BROWSER=none` turns golf's headless browser
  off; `GOLF_RENDER_BROWSER` can also name the browser to use.

## 3. Ask in the model

When the next step depends on the user, ask one question in the main chat. Show the same question on
the live root with `golf live message`. Set `ask_in_chat` and frame the relevant geometry. Use face
IDs from the saved model. This note asks about a hole in the part `plate`. Copy `artifact` and
`fingerprint` from the `golf build` result, and the hole's `id` from `golf features plate`. Write
the note to `note.json`, then run `golf live message note.json`.

```json
{
  "message": "Should I widen [this hole](geometry:hole)?",
  "ask_in_chat": true,
  "links": {
    "hole": {
      "artifact": "<artifact from golf build>",
      "fingerprint": "<fingerprint from golf build>",
      "show_features": [{ "part": "plate", "id": "<hole id from golf features plate>" }]
    }
  }
}
```

The link shows the selected hole. On a hosted Site, only the main chat delivers their reply. When
they answer, post a progress note showing how their decision changes the model or the next check.

## Rules

- Use face IDs from the saved model that the link identifies.
- Answer from the geometry (`golf inspect`, `golf contacts`), with every number's basis.
- If `golf live open` says the page's files are missing, tell the user the URL, folder and missing
  files it names. Work in chat until the page loads; run `golf live status`, repair or restart the
  stage, and follow the failure output. Send images only if the user asks for them.

`golf live close` also takes an optional `history_summary`, `presentation` or `links` alongside its
JSON `summary`.
