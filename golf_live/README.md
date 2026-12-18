# golf_live

Golf builds CAD models from Python functions and runs analyses on saved models. Its wheels install
the `golf` command. Buck builds the source executable as `golf-live`.

Agents start with the plugin's [golf entry skill](plugins/design-once/skills/golf/SKILL.md). Its
five skills cover installation, CAD, reviews and pages. With the plugin installed, a CAD request,
`/design-once`, or “use golf” sets up golf through
[design-once](plugins/design-once/skills/design-once/SKILL.md). On the user's own computer the agent
first asks one question naming the install, `golf init`'s project files and, in Claude Code, the
live page's `Stop` and `UserPromptSubmit` hooks; in a hosted workspace it gives a one-line notice.
Full is `design-once@design-once`; beta is `design-once-beta@design-once`, both from the
`design-once` marketplace registered from `designonce/DesignOnce`. Install only one plugin at a
time. Replacing a working golf or changing its channel (full, beta or a developer branch) needs the
user's choice. When given a model, the agent shows it in the renderer before reviewing it.
`golf setup --check` is optional session diagnostics. The plugin supplies the skills. Run
`golf init` in the project repository.

| Session                                          | What golf gives                                            |
| ------------------------------------------------ | ---------------------------------------------------------- |
| Local Claude Code (desktop or CLI)               | Local live page: the stage, with a history of the commands |
| Remote Claude (Claude app or remote Claude Code) | Artifact page; chat and Cowork use the same route          |
| Codex on the user's computer (app or CLI)        | Local live page on Linux                                   |
| Codex on a remote workspace                      | A Site after user approval, or rendered images in chat     |
| ChatGPT Chat                                     | Unsupported: it cannot run golf; use Codex or ChatGPT Work |

| Path                         | What                                                                                            |
| ---------------------------- | ----------------------------------------------------------------------------------------------- |
| `crates/golf_live_protocol/` | Requests and replies as Rust types, the phases and their time limits, error kinds               |
| `crates/golf_session/`       | Sessions, runs, metrics, validation reports, topology listings, STL and GLB files, the renderer |
| `crates/golf_live/`          | The `golf-live` binary: the command line, the worker's supervision, the project folder          |
| `crates/golf_guidance/`      | The plugin skills and references served by `docs`, and the page assets and `AGENTS.md` section  |
| `plugins/design-once/`       | Five plugin skills: `golf` routes tasks and `design-once` manages installation and channels     |
| `worker/golf_live_worker/`   | The worker, in Python: runs scripts with `golf_py` and answers requests with its `Session`      |
| `tests/`                     | The CLI and saved-project tests and the scripts they run, including ones that fail on purpose   |

## Build a project

Run `golf init` in the repository that will hold the project. To start from a STEP assembly, run
`golf init path/to/assembly.step`. A second STEP argument creates a second named model. For a hosted
ChatGPT project, obtain the Site checkout first.

A generated STEP model has an `assembly`, a `FeatureReport` and import `evidence` for
`Assembly.compare_parts`. After naming definitions for recognition and rebuilding, an analysis can
read saved findings with `model.report.for_part(part)` for those parts from
`model.assembly.iter_unique_parts()`. The default report is empty, and `for_part` raises
`NotFoundError` for unrecognised definitions; `golf features` searches on demand without updating
the saved report. Each definition's report covers its selected product in local coordinates. The
generated target sets `params = { occlusion = false, whitelist = [] }` to skip feature recognition
and region occlusion meshing, so imported assemblies build promptly. Set `whitelist` to exact
definition names to enable recognition for those definitions, or replace the generated params with
`params = { occlusion = false, blacklist = ["Controller board"] }` (remove `whitelist`) to search
all but named definitions. Set `occlusion` to `true` with a named whitelist to enable the region
check for selected definitions. The two filters cannot be combined. The full assembly remains
available. See the
[STEP builder and analysis example](plugins/design-once/skills/golf-cad/reference/workflow.md#use-features-from-a-step-import).

| Path               | Contents                                                |
| ------------------ | ------------------------------------------------------- |
| `pyproject.toml`   | Python dependency pin, named targets and their inputs   |
| `src/`             | Python build, modifier and analysis functions           |
| `assets/`          | Project inputs, including supplied STEP files           |
| `tests/`           | Pytest assertions                                       |
| `pages/index.html` | Authored homepage, served at the local live URL         |
| `build/`           | Generated models, analysis reports and explicit exports |
| `.golf/`           | Local environment, diagnostics and publication state    |

A builder is an ordinary Python function. It imports `golf_py` and returns parts, assemblies and any
Python data needed by its consumers. Give independent components named models. Bind them to the
argument names of a consumer. Use `golf build <name>` or `golf analyse <name>` to update a model or
report and its prerequisites. `golf build` selects the default model.

Golf reuses valid named results across commands in the same checkout. It records observed local
Python imports and CAD files read through its path-based importers. Declare other file inputs.
Inspect retention and disk use with `golf cache status`. Use `golf cache prune` to remove
rebuildable intermediates, unreferenced `.golf/page-files/` entries (reporting `page_files` with
`removed_entries`, `removed_files` and `removed_bytes`), and expired part-comparison files in
`.golf/part-changes/` and `.golf/compare/` (reporting `part_changes` with `removed_pair_results`,
`removed_bytes`, `removed_snapshots` and `removed_before`). Use
`golf snapshot <name> --as <baseline>` to keep the last successful result as a comparison baseline.
An upgrade does not migrate a schema-1 project.

Read the [runnable machine example](plugins/design-once/skills/golf-cad/reference/saved-models.md)
for the target schema, retention, migration, model edits and contextual overlays. The installed CLI
supplies the same guide with `golf docs saved-models`.

A manifest identifies the private model pickle by SHA-256. The pickle holds geometry, Python data
and caches for mesh or query results. The worker pickles the returned value once, so each custom
`__reduce__` runs once and the model shows the parts the value pickled with. A detached placement
retains its target privately. Handles save only IDs. The worker binds each handle to its part when
the model includes that definition, even inside an assembly. A failed rebuild keeps the last
successful publication. Only open Python model data from trusted sources. Use the matching Golf
runtime and source modules. The pytest `model` fixture loads the saved model and gives each test an
independent value.

Use `golf analyse <module>:<function> --model build/<name>` for a one-off against a saved
publication. This form does not rebuild inputs. An explicit build entry or parameter override needs
a separate `--out` in schema 2. Without `--model` or `--out`, an entry that exactly one target
declares builds or analyses that target, as its name does; an entry several targets declare is
refused with their names. For multiple saved inputs, pass the argument names, such as
`--model before=build/a --model after=build/b`.

## Inspect and export

- `golf context` identifies the invoking and selected Golf runtimes and lists published models and
  reports.

- `golf targets` lists the project's build targets, analysis targets and snapshots, one table each,
  with each target's entry, output, parameters and inputs, and `(*default)` after the default. `+`
  marks a target never built and `~` one whose entry, parameters, inputs, declared files or recorded
  Python sources and CAD assets changed since its last build. It reads `pyproject.toml` and the
  outputs' build records without running Python, so it does not check the installed packages or the
  project's file inventory as a build does. `--tree` shows each analysis and each top-level build
  target with its inputs below it. `--json` gives the listing as JSON.

- `golf inspect`, `features`, `validate`, `contacts` and `render` open the saved geometry. The CLI
  and `show_features` use IDs for the displayed revision. Inspect again after a model fingerprint
  changes. In Python, resolve historical handles on the current part to find corresponding geometry.

- `golf render --part <name> --view iso` writes PNGs. Use `--out <directory>` to choose their
  destination. Each PNG carries the fitted cameras, visibility and model fingerprint in a private
  chunk. Use `--no-pick-metadata` to omit it. Site and Artifact strip it from published page images.

- For interactive inspection of a saved model, run `golf explore plate` with the model alias. Open
  its private URL in an agent browser on the same machine. Keep the URL out of shared pages,
  screenshots and chat. If loopback or WebGL2 is unavailable, use `golf render` and `golf pick`. See
  [interactive inspection](plugins/design-once/skills/golf-cad/reference/live-commands.md#interactive-inspection).

- `golf pick build/renders/bracket/view_1_iso.png --at 642,318` reads native pixels from the top
  left and writes a separate preview. The command works offline and never rebuilds. A historical
  result names the matching snapshot. Reuse a hit's JSON selection with `inspect --id`,
  `render --highlight` or `contacts --between`. See the
  [pick examples](plugins/design-once/skills/golf-cad/reference/live-commands.md#pick-from-a-render).

- Analysis inputs keep the saved revision. Use `part.fork()` for temporary edits and resolve saved
  handles on the fork. Builder inputs remain editable.

- `golf export transfer --out build/exports/model.golf-transfer` creates a viewer file on request.
  Viewing or publishing a model generates split page files (a `.golf-index` plus one file per part,
  shared by every model that uses the part) in `.golf/page-files/` on first need; unchanged parts
  are not uploaded again, though a moved (`move_by`) or recoloured part is a new part file (sends
  are not faster, uploads are smaller). `golf page files [model]` prints a saved model's
  `fingerprint`, `index` and `parts` SHAs as JSON.

- `golf export step` writes one assembly with its hierarchy and placements. Use `--part <name>` to
  export a selected part. Other formats include transfer, GLB and STL. Build and analysis do not
  generate STEP. STEP writes cosmetic threads as notes on plain cylinders, and STL and GLB as plain
  cylinders (`--threads cosmetic`, the default); `--threads modelled` cuts them.

- The generated STEP builder preserves the imported assembly. The manifest records import details
  and warnings. A skipped face during STEP import fails the build before publication. Partial or
  failed feature recognition keeps the imported geometry and records diagnostics in the report.

- `golf_py.import_cad_file(path)` reads Parasolid, SolidWorks, Solid Edge and NX inputs. Review
  import warnings before making claims about the source geometry.

- `contacts` lists each pair of parts whose meshes come within its `within` of each other, grown by
  the meshes' deviations, and whose faces are then that near, or that overlap, as
  `golf_modelling_api::contacts_within` finds them: at most eight pairs of faces each, leaving out
  those that meet only at an edge, which `edge_contacts` counts, and the nearest points of pairs
  that touch or overlap. With `all`, or with `between`, which gives two parts, or some of their
  faces, however far apart, every pair of faces and the nearest points are listed. Where the parts'
  intersection failed, the overlap is the meshes' volume and box, with `estimated` and the
  `uncertainty`, and the error. Lengths and points are rounded to six decimals.

- Every error has a kind and the commands to try next (`golf_live_protocol::ErrorKind`).

- Settings come from a command-line option, an environment variable (`GOLF_LIVE_MEMORY_LIMIT`,
  `GOLF_LIVE_TIMEOUT_SCRIPT`, ...), `[tool.golf.settings]` in `pyproject.toml`, or the default, in
  that order.

- Memory is read from `/proc` on Linux only; elsewhere there is no memory limit yet.

- `render` draws with Cinema JS, with the script's display record and part styles. The worker only
  resolves the request and names the images (the renderer `none`, which gives `resolved_render` and
  no PNG). Where the images come from, in order (`renderer.source`):

  1. `live page`: a page the user has open and in front: the stage (`pages/index.html`, which runs
     `stage.js`). It reads the render's model from the server
     (`render-models/<activity>.golf-transfer`) while the render waits, `--model` included, and
     draws it in a second viewer out of sight. (While the page follows the agent, its visible camera
     also moves to the render's view; see `cinema_js/examples/follow.js`.) A page counts as open
     while it says so every 2 seconds. It must say it draws the render within 3 seconds and send the
     images within 25; if it does not, closes, is hidden or fails, the render goes on to the next
     source with no error.
  2. `headless live page`: a page in a headless or automated browser (`navigator.webdriver`, or
     `HeadlessChrome` in its user agent). `golf live open` starts one in the background on its own
     page (`golf-headless.html`), unless `--no-browser` is given, and starts it once more if it
     exits. Headless pages draw only renders no user page drew (`headless_capture` on the activity).
     They never count as the user watching: `viewer_connected` stays false, and they neither open
     nor confirm the agent's wake.
  3. `headless browser`: where `golf live open` is not running, `golf render` starts a one-off
     headless browser on a page golf serves on 127.0.0.1 for that render.
  4. golf_render on the CPU (`renderer` `{"name": "golf_render"}`, with a `note` on what its images
     lack), only with the CPU fallback flag, and unless the `renderer` setting is `none`. Without
     the flag, a render no browser drew is an error that says why, how to install a browser, and
     which flag gives golf_render's images. Agents learn of the flag only from that error; see
     [live-commands.md](plugins/design-once/skills/golf-cad/reference/live-commands.md).

  `renderer.skipped` lists each source not used and why; `renderer.gpu` says whether a headless
  browser's WebGL ran on the GPU (`hardware`) or on the CPU (`swiftshader`). Headless browsers are
  Chrome, Chromium or Edge, found on `PATH` or in their usual install folder, or named by
  `GOLF_RENDER_BROWSER` (`none` for no browser). Chrome chooses the GPU where it can, else
  SwiftShader. The browser runs as root with `--no-sandbox`. On Linux and macOS it exits when golf
  does, however golf ends; on Windows its page closes it once golf stops answering. The `renderer`
  setting (`cpu`, the default, or `none`) is also what scripts' `render()` draw with.

## Comparing STEP assemblies

```sh
golf compare-assemblies old.step new.step
golf compare-assemblies old.step new.step --corrections corrections.json --pair-options pair.json
golf compare-assemblies old.step new.step --max-part-pairs 0 --max-candidate-details 0
```

`golf compare-assemblies` takes two STEP paths and optional JSON files for corrections and pair
options. It returns the entire `golf_matching` report unchanged: manifests, definitions,
occurrences, automatic and effective decisions, alternatives, work, omissions and warnings. Each
request reads both STEP files and returns its report on stdout. Definitions and candidates list
limits responsible for `truncated_search` in `truncated_by` (for example
`configuration.pair.max_verifications (--pair-options)`). Start a complete pair-options JSON file
from `configuration.pair` and increase only the named key. `context_limited` reports an exhausted
context-check budget, not indexed occurrences skipped without using that budget.

STEP paths and the CLI's corrections/pair-options JSON files resolve from `--project`. Absolute
paths and symlinks are accepted only when their resolved inputs remain inside the canonical project
root. The worker checks STEP paths again against its launch project, even after a script changes
CWD. Missing files and invalid JSON are errors. The project's output folder remains unrestricted.
These checks are not an OS sandbox against concurrent filesystem replacement.

Options use the source `golf-compare` command's names, with hyphens on the CLI. Omitted values use
the matching library's defaults; explicit zero budgets are preserved:

- `default_tolerance`: reader tolerance; changing it invalidates prior snapshot references.
- `pair_options`: complete `MatchOptions` object, not a partial merge. On the CLI, pass a JSON file
  to `--pair-options` (start from the report's `configuration.pair`).
- `exhaustive_pair_limit`, `max_posting_visits`, `max_candidates`, `max_part_pairs`,
  `max_reuse_checks`, `max_geometry_groups`, `max_group_members`, `max_group_details`,
  `max_group_checks`, `max_classifications`, `max_context_checks`, `max_occurrence_checks`:
  nonnegative geometry work limits.
- `position_tolerance`: millimetres; `angle_tolerance`: **radians**.
- `max_candidate_details`, `max_alternatives`, `max_group_diagnostics`, `max_parent_entity_details`:
  nonnegative report detail limits.

Supplied corrections are validated against both imported snapshots before matching. Omission means a
fresh empty set; supplying a complete empty set clears all choices. Stale, malformed or conflicting
corrections fail rather than becoming empty results.

One `compare` phase covers file reads, both imports, matching and report serialization, with a
**120-second default**. Set `--timeout-compare`, `GOLF_LIVE_TIMEOUT_COMPARE`, or project setting
`timeout-compare`, in that precedence order. Existing worker memory supervision and cancellation
apply. The saved model remains available after the worker stops. Validation failures are
`bad_request`, import/matching failures are `golf`, and file failures are `io`.

Comparison runs in the Python worker through `golf_py`, not an installed `golf-compare` binary. The
live page records its activity without adding live metadata to the report.

## The live page

The local live page reloads automatically when its HTML, page JS, or CSS files change. The browser
checks every second. The server and model worker stay running; temporary viewer state resets. The
checkout's `tools/golf-live` serves page sources directly, with the compiled runtime from its build.
Installed `golf` watches its installed page files. To select another source folder, use
`golf live --dev-assets <checkout>/cinema_js/examples` or set `GOLF_LIVE_DEV_ASSETS`. Stop an
existing server before selecting a different folder. Missing page files come from the bundled
assets. Rust and compiled viewer changes still require a rebuild.

After `golf build`, start `golf live open` (or bare `golf live`) in the project as a background
command. It serves `pages/index.html` at the URL it prints: the stage, golf live's only page. It
starts Unix, TCP and file-queue command routes where available, then offers the page if TCP and its
assets work. It prints `command_routes`, `page_access`, `wake`, `worker`, and `url` (possibly null);
a second open attaches to the same process. Commands choose an available route. The homepage opens
at `http://127.0.0.1:PORT/`. Old token URLs still work. The server accepts only its own Host and
Origin. Where a forwarder gives the user another address, `golf live open --public-url URL` makes it
also accept that URL's host and origin (an http or https URL at the root of its host); run it again
on a running process to change the address, which lasts until the process stops. Then `url` is that
address, `local_url` the loopback one, `page_access` is `local-and-public-url`, and
`browser_reachable` is `null`: golf cannot check the forwarded address. Agent commands never accept
a browser Origin. The private token in `.golf/live/live-call-token` authorizes TCP agent commands.
Unix socket and file-queue commands use private folders instead. The file queue needs write access
to `.golf/live/`; it works on Linux and Windows, and carries commands that a sandbox refuses
sockets, as Codex's does, with a `route_note` that says so. From such a command `browser_reachable`
is `null`: golf could not check the page. `golf live open` itself must run outside the sandbox to
serve the page; `page_error` says so where the sandbox refused it. `browser_reachable` is also
`null` where the command runs in another network namespace than the live process
(`network_namespace`), and, on Linux, in a Codex session with no route to its thread, which can run
on the user's computer or on a remote workspace. If golf reports a live process from a different
golf, stop that process outside golf: `golf live stop --force` cannot stop it. Then start
`golf live open` again. If the token file is missing and only TCP is available, stop the process
outside golf and open again. A container or private network may serve a page the user's browser
cannot reach: check `browser_reachable` and have the user confirm access before giving a local URL.
Use `golf live status` to read command route, page and wake separately, and show rendered images in
chat if the page does not load. A local-only URL can work on the same computer. If the background
process stops between turns, restart it.

The stage shows the model and, beside it, a history of the commands the agent ran, and nothing else:
no text the agent writes. golf records the history by itself. It lists each build and analysis with
its script's docstring, outcome, the parts and queries it sent and the other targets it reused or
built, each render, and each query. Only the newest render has a small picture, and the page keeps
at most 20 renders. A run whose script's whole module docstring ends with `?` is marked "Answer in
chat" (`asks: true`). To ask the user about geometry, the agent runs a script that shows only the
subject, with the question as its docstring, and asks the same question in the main chat; the user
answers there. Publish requested in-depth analyses on named project pages linked from the root.

- `.golf/live/live.jsonl` is format 2: a flat list of activities, one for each command. golf sets a
  log written by an older golf aside (renamed `live.jsonl.<time>.<n>.set-aside`) with an error that
  says so; nothing converts it. Records name their run by `activity` id. An `activity_targets`
  record carries the targets of a run that changed state. When a live server runs or an artifact
  page is recorded, builds (and analyses that rebuild input models) compare each rebuilt target's
  changed parts against the parts they replace in a child process (15 s per part, 30 s per run after
  the build ends); `golf page send` does not compare. On an artifact page the build waits up to 30 s
  for comparisons (45 s when a live server also runs) and reports `comparisons_cut_off` if the limit
  stopped some. On a live page, changes appear after their target is saved, not while parts stream.
  A part shared by a part target and its assemblies is compared and uploaded once, a new part has no
  change file, and a failed comparison outlines the part (or the whole target when it failed before
  pairing). Checkpoints, `/state`, and Site or artifact checkpoints keep `part_diffs` (the latest
  `part_diff` records of each target's latest run) and `part_diffs_done` (the latest non-cut
  `part_diff_done` per target, after which unchanged parts hide in the tree), until a newer run
  builds that target; legacy `part_change` records in older logs are skipped. Change files live in
  `.golf/page-files/` and stay while referenced by the latest `part_diffs`; cached pair results live
  in `.golf/part-changes/` and comparison snapshots in `.golf/compare/` (pruned under `part_changes`
  by `golf cache prune`).
- Only a page served by `golf live open`, and a connected Site, get each target's state while a
  build runs. An artifact page (`golf page send`) gets each run's targets as they ended.
- On a locally connected page, the only event is the test event the page sends when the user first
  opens it, until the wake is confirmed. It has an id and starts the agent's next turn: in Claude
  Code through a Stop hook with `asyncRewake` that runs `golf live hook` (installed after
  `golf live open`, or by `golf live hook --install`, to `.claude/settings.local.json` of the folder
  Claude Code started in, in exec form); in Codex on Linux through `turn/start` to the app server
  daemon, or to the thread's owner over Codex's IPC socket (experimental: it uses Codex's internal
  protocols). A Codex version the route was not tested with is used where its probe passes;
  `golf setup` and `golf live check` say that it was not tested. The agent answers it with
  `golf live reply ID TEXT`, and the page confirms that it reaches the session.
- One agent session per page; `golf live status` shows `route_used`, `command_routes`, `page_access`
  and `wake` independently, as well as the session and whether a delivered event was answered
  (`confirmed`). `golf live check` reports command transport, page access and wake separately. A
  missing page does not disable command reporting. Cloud wake stays disabled.
- One page server runs per project: it holds `.golf/live/.live.lock` while it runs. A second
  `golf live open` finds it there. `golf live stop` stops it; it also stops when the Claude Code
  process that started it has gone (Linux). A later session of that Claude Code process (after
  `/clear`) takes the page over.
- The wake counts as confirmed only when an event delivered through the route is answered with the
  code the delivery carried, within five minutes, after the user's browser opened the page (page
  events need the page's `Origin`), on this run of the page server.
- Exit status 2 means "wake the agent" to Claude Code's hook, so golf exits 64, not 2, on a command
  line it does not take.
- golf reads Claude Code's version from the binary in `CLAUDE_CODE_EXECPATH`. Where that is not set,
  as in the Claude desktop app, it uses the executable of the `CLAUDE_PID` process.
  `golf live check` and `golf setup` (`checks.live.found`) name which one was used. Only an entry
  point that starts with `sdk-` (print or SDK mode) has no session to wake; the desktop app's
  `claude-desktop` has one.
- golf reads the `CLAUDE_PID` process's executable and current folder with the `sysinfo` crate, on
  Linux and Windows alike. It takes the current folder for the folder Claude Code started in, puts
  the hook there, and gives it as `claude_code_started_in`. Where it cannot read the folder, it uses
  the project folder and says so. If that folder belongs to another project, it does not advise
  installing a Stop hook there; use commands without wake or start the main session in this project.
  It does not run an executable whose path Windows may have cut (260 characters or more).
- On Windows, golf cannot tell whether a sandbox is on. The page and the wake through the hook were
  tested by hand once, in the Claude desktop app on Windows 11, with `CLAUDE_CODE_EXECPATH` set by
  hand and the hook in the project folder; reading the process there has only run under Wine.
- Codex's folder is `CODEX_HOME`, else `.codex` in the home folder: `HOME`, or on Windows
  `USERPROFILE` (then `HOME`). Where a sandbox refuses Codex's sockets to `golf live open`, the live
  process, outside the sandbox, looks for the route to the thread itself. The wake route is Linux
  only; on Windows `golf live status` says so in `agent.reason`.
- On Linux, golf takes a Codex session with no Codex folder on the machine (`CODEX_HOME`, else
  `~/.codex`) to run on a remote workspace, as ChatGPT Cowork does: Codex runs elsewhere and only
  its commands run there. Both routes to a thread are sockets in that folder, so no route can be
  there. The live check fails with that reason (`checks.live.found.remote_workspace`), the agent can
  ask permission for a Site or show images in chat. Where a workspace has the folder, golf cannot
  tell: after a failed live check in Codex, setup asks the agent to report it with
  `golf setup --check live=remote`. From then on `golf live open`, `status` and `check` take the
  session as remote, also while setup waits for the user to approve a Site.

## `golf setup`: optional session checks

CAD commands do not require setup. `golf setup --check` prints optional diagnostics.
`golf setup --check --no-page` returns non-interactive JSON without publishing a page or installing
hooks. For a page route that requires it, `golf setup` detects the harness from the environment, or
accepts `--harness claude-remote` when detection is unavailable. Its optional checks can test a
script and page capabilities. A supplied model should already be visible before those checks. On
remote Claude, run `golf page prepare`. The command writes `.golf/publish/publish.json` and
`state.json` without creating a data send. The manifest maps served names to the tracked HTML,
nested page files and runtime dependencies. Publish the entry and its file map with `publish_files`,
call `declare_capabilities`, check the actual audience, then run
`golf page record --url <url> --slug <uuid> --audience <audience>` (with `--confirmed-by-user` for
`org`, `users`, or `public`, plus `--title <title>` for `public`). Every recording command (`build`,
`analyse`, `inspect`, `features`, `validate`, `contacts`, `render`, `export`, `live post`,
`report remove`) and `golf page record`/`send`/`deliver` attaches `page` to its JSON reply with
ready-made `mcp__claude-artifacts__*` tool inputs: when `page.next` is `"upload"`, each
`page.upload[]` entry has `about` (for example `"312 new parts, 2 model indexes"`) and one
`upload_asset` call typically carries a send's new files (up to 48 MB); call `upload_asset` for one
entry, run its `then` (`golf page deliver --pending <id> --uploaded -`) at once with the reply JSON
unchanged, and act on the `page` that `deliver` returns (not the rest of the earlier upload list);
when `page.next` is `"write"`, call `db_write_files` and check the owner's acknowledgement against
the `generation`, `catalog_id`, and `models` in `page.acknowledgement`. After a golf update that
changes the page format (currently format 24), republish an older artifact page with
`golf page prepare` and publish to the same URL, then send a full checkpoint
(`golf page send --full`); until then sends fail with
`` republish the stage (`golf page prepare`, then publish to the same URL) ``, and older pages show
no part changes, `"Project geometry asset is not available"`, or
`"transfer: version 23; this viewer reads version 22"`. A Site published before such an update shows
no part changes until it is republished (`golf site init .` and deploy).

- Run installation and any optional setup in the sandbox first. Installing golf needs network access
  to PyPI or GitHub. Leave the sandbox only after an install or setup write or network failure, or
  when setup tells you to. Results are kept per project and harness in the user's cache folder
  (`GOLF_SETUP_CACHE`, else `~/.cache/golf/setup/` or `%LOCALAPPDATA%\golf\setup\`). If that folder
  cannot be written, setup uses `.golf/setup/` in the project instead; this keeps setup data with
  golf's other project output, outside script scans. The same holds where the diagnostic script may
  not write its build there (a Python `PermissionError`, such as Windows' `WinError 5`); where
  neither folder can be written, setup says to run it outside the sandbox and does not report golf
  as unable to run. Setup reads saved results from either place. The local session record includes
  its profile and build.
- On completion, setup reports a confirmed profile; a new session or golf build may need fresh
  checks. `--redo` repeats them; `--check live=failed` moves on from a live page that did not work,
  and in Codex `--check live=remote` from a session whose commands run on a remote workspace.
- `golf setup --check` gives `summary`, a Markdown table of session capabilities on request or after
  a failure: running scripts, the live page, artifact or Site pages and the sandbox, each `yes`,
  `no` or `not checked`. A row the session lacks says why and which kind of session has it; those
  words are kept for each harness in `setup/table.rs`.
- Every remote Claude session uses an artifact page when publication and readback succeed, through
  the `mcp__claude-artifacts__*` server tools (`publish_files`, `declare_capabilities`,
  `upload_asset`, `list_assets`, `db_write_files`, `db_get`, `get_artifact`). The same audience
  approval, selection and reset rules apply. ChatGPT Chat remains unsupported.
- A live check golf could not finish, as when it cannot read Claude Code's version or write the
  settings file, is `unchecked`, not `failed`: the session may be able to have the live page. Setup
  gives the words for the user with the next step, and again when it completes.
- Earlier golf-owned skill sets in `.agents/skills/` and `.claude/skills/` are retired once per
  project. Edited files are archived under `.agents/retired-golf-skills/`; unrelated skills stay.
- The installed plugin supplies the agent skills and their references.
- `golf setup diagnose` writes a page for when a page does not load or the host is one golf does not
  know: the real runtime, the worker, the WebAssembly, the model as a binary file and as base64
  text, and a database write, one row each with its error. Setup never runs it on its own.
- Keep the Site checkout and Golf project together. Edit `pages/index.html` and its supporting
  files. Run `golf site init .` to assemble the deployment. Record the Site with
  `golf site --record <project_id> --name <slug>`. Commit the resulting `golf-site.json` with the
  page sources. The live connection sends verified geometry and report summaries to the Site Worker.
  Use `golf site snapshot .` to refresh a static deployment. Store the write key in private user
  state outside the checkout. `golf site --forget` clears a deleted Site's identity.
- An earlier golf kept one Site for its checks on each computer, `golf-setup-check`, recorded in
  `sites-check.json` in setup's cache folder. golf no longer uses it: setup removes the record and
  tells the user once that the Site still exists in their account.
- Read the plugin skills directly. `golf docs` looks up those same skills and references without
  profile prefixes; `golf context` and the `golf live` commands say when the session differs from
  the one set up, and `golf context` when a newer golf is out on the channel. To find out,
  `golf context` sends one GET request a day to PyPI for full, to the beta plugin's `golf.json` for
  beta, or to `designonce/golf-live` GitHub releases for a branch. Set `GOLF_NO_UPDATE_CHECK=1` to
  turn this check off.

## Using it

```sh
golf init --directory stand
cd stand
golf build
golf analyse visibility
golf build --param height=6 --out build/stand-6mm
golf live open                              # open the authored homepage
golf setup --check                          # optional session diagnostics
golf docs workflow                          # reference lookup; --json for JSON
```

The worker needs `golf_py` and `golf_live_worker` importable by `python3`. `oss//golf_live:dist`
puts `bin/golf-live` and, for `PYTHONPATH`, `python/` with both:

```sh
dist=$(buck2 build oss//golf_live:dist --show-full-output | awk '{print $2}')
PYTHONPATH="$dist/python" "$dist/bin/golf-live" --help
```

Everything under `golf_live/` builds in release mode (`PACKAGE`): a debug `golf_py` is too slow to
model with. `golf-live` and `dist` refuse `-m debug`.

## Tests

| Target or command                     | What                                                                                                  |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| `crates/golf_live_protocol:`          | Each message reads back what it writes                                                                |
| `crates/golf_session:`                | Runs, reports by layer, listings, exports read back, the CPU renderer's pixels, and session snapshots |
| `crates/golf_live:golf-live-unittest` | Settings, the project file and its lock, the guidance                                                 |
| `bargo lint api_documentation`        | `golf docs api` mentions each class, method and function of `golf_py.pyi` scripts use                 |
| `worker:test-worker`                  | Model and report publication, and worker requests through pipes                                       |
| `tests:test-server`                   | The command line, local hosting, publication and project pytest integration                           |
| `tests:test-saved-comparisons`        | Published assembly comparisons and the comparison recipes in the skills                               |
| `tests:test-saved-inputs`             | Saved CAD inputs, assembly queries and exports                                                        |
| `tests:test-saved-analyses`           | Analysis reports, failures, limits and rendering                                                      |
| `tests:test-saved-publications`       | Saved revisions, project moves, rebuilds and recovery                                                 |
| `oss//bindings/parity:test-parity`    | The same session through `golf_py` and `golf_js` gives the same replies                               |

## Example workflows

The plugin provides `golf-cad` for modelling, `golf-review` for engineering judgement, and
`golf-pages` for interactive pages. `golf page prepare` writes page helpers in `.golf/pages/` when
needed. The optional starters include shared styles, a preparation script, a structured review
(`review/`) and a CAD spin (`spin/`), whose items are persistent threads with the reviewing agent.
Back and Next move through the items; `sample` replies where the reviewing agent cannot be reached.
Both workflows require the user's brief and selected read from the chat before preparation. The
plugin's `golf-pages` skill gives the page guidance; `golf docs golf-pages` is a reference lookup.

Earlier `golf-discuss`, `golf-review` and `golf-report` folders are archived under
`.agents/retired-golf-skills/` on the first project command, preserving local edits. Managed Claude
links to those archived folders are removed; unrelated skills and external links are kept.

The page uses the Cinema JS shipped by that installation; it never fetches an older renderer from a
CDN. Use user-supplied STEP revisions for the review.

When used, the review starter uses golf's native B-rep diff with automatic mesh fallback and carries
all regions and approximation metadata into the page. Its preparation writes a static entry point,
an artifact fragment, report styles, an `agent-context.json` manifest and numbered context documents
of at most 7 KiB each. Artifact pages keep their evidence, answers and threads in the database; the
review's opening answers send one batched notice, and other messages one notice each, through a
shared comment thread. The publishing agent must read the database and write panel replies itself.

## The design-once plugin

`plugins/design-once/` provides five skills for Claude and Codex, including the `golf` entry skill.
Anyone can install it from the `design-once` marketplace in the public `designonce/DesignOnce`
repository:

| Branch                           | What it has                                                                                    | Written by                                       |
| -------------------------------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------ |
| default (`main`)                 | `.claude-plugin/marketplace.json` and `.agents/plugins/marketplace.json`, listing both plugins | the Copybara export of `oss/`                    |
| `plugin/full`                    | the full plugin, as `design-once`, and catalogs that list only it                              | `publish-marketplace` in the release workflow    |
| `plugin/beta`                    | the beta plugin, as `design-once-beta`, and catalogs that list only it                         | `publish-marketplace` in the beta workflow       |
| golf-live `main`                 | catalogs listing all active `design-once-<name>` branch plugins                                | `publish-branch` and merged-PR cleanup           |
| golf-live `plugin/branch-<name>` | one developer branch plugin, as `design-once-<name>`                                           | `publish-branch`; deleted when the branch merges |

DesignOnce `main` catalogs install full and beta from their `git-subdir` refs. golf-live `main` has
only Claude and Codex catalogs and a README; it lists all active branch plugins, each from a
`git-subdir` ref. It has no plugin source directory. The `plugin/*` refs hold the published plugin
and channel catalogs, with no history in common with `main`. Each plugin has a `golf.json` naming
its exact build. Full and beta install from PyPI. Branch plugins install from the golf-live Pages
index backed by GitHub release wheels. Beta also uses `golf.json` as its update notice.

To switch full and beta, uninstall the other plugin first. To test a branch, add the golf-live
marketplace without removing DesignOnce. Disable the stable or beta plugin while testing: both
provide a `golf` skill. Start a new session after disabling the stable plugin. Install
`design-once-<name>@golf-live`, using the complete sanitized suffix (including its hash). A cloud
session with a limited network must allow `designonce.github.io`. Claude Chat loads the skills but
cannot run golf. The plugin and golf wheels come from GitHub; project dependencies still come from a
package registry. On exit, disable the branch plugin and re-enable stable. Ask before replacing a
working golf. Refresh the marketplace and plugin after another publish. See the
[published README](release/marketplace-README.md) for installation steps.

`publish_marketplace.main_catalogs()` defines the default branch's catalogs. Change it and the files
in `oss/` together; the marketplace check fails if they differ.

The source plugin's manifests have no version. The publisher sets each channel's to the golf release
it installs.

`bargo chores`, CI, and the marketplace publisher check the generated files with pinned Codex and
Claude CLI versions. The check renders full and beta into a local DesignOnce fixture and two branch
plugins into a separate initialized golf-live `main` fixture. Claude and Codex install both branch
names from one registration, check updated manifest versions, and reject malformed catalogs. No
GitHub writes are made. The branch publisher checks the clients before pushing the ref and updating
both main catalogs; it refuses uninitialized golf-live main.

To run this check alone:

```sh
buck2 run oss//golf_live/release:check-marketplaces
```

The check needs Node.js and npm, which the dev shell supplies. npm downloads the pinned clients into
its cache on first use. Each check resolves each executable once, verifies its version and runs it
directly. The clients use temporary configuration directories and need no account login.
`release/check_marketplaces.py` holds the version pins. Update these pins to check compatibility
with newer clients. The check covers the
[Codex marketplace format](https://developers.openai.com/plugins/build/plugins#marketplace-metadata)
and uses [Claude's manifest validator](https://code.claude.com/docs/en/plugins/create-marketplace).

## Release wheels

`oss//golf_live:wheels` produces a launcher and two platform wheels for GitHub releases, and two
self-contained `design-once` wheels for PyPI: Linux x86_64 with glibc 2.34 or later, and Windows
x64. Both layouts require Python 3.11 or later. The self-contained wheels include their own
launcher, executable and Python worker; the GitHub launcher selects a platform wheel through
dependency markers. The live viewer ships matching optimized WASM, JS glue, worker, base64 fallback
and licences.

Build the release artifacts, then validate their layout and installation:

```sh
buck2 build -m release oss//golf_live:wheels
buck2 test oss//golf_live/tests:test-wheel-layout oss//golf_live/tests:test-installed-wheel
buck2 test oss//build/windows:golf-live-installed-wheel-wine oss//build/windows:golf-live-installed-wheel-current-python-wine
buck2 test oss//build/windows:golf-live-wheel-resolution-wine
buck2 test oss//cinema_js:browser_installed_wheel
```

The installation gates run the exact wheel bytes on minimum and current Python, then test normal
platform dependency selection using the local launcher. Native checks exercise the CLI, restoration,
overlaps and installed review/spin preparation outside the checkout, including paths with spaces.
The browser gate uses only those installed files and verifies their hashes, forced base64 fallback
and lazy loading. It is `cinema_local` and must be run locally. The Windows job runs three wheel
tests under Wine. Both Python versions install the wheel, run the launchers and build a project.
Minimum Python also checks setup and process discovery. Current Python checks Live over TCP, hooks
and server shutdown. The third test covers wheel selection and offline installation. Linux runs the
full CAD, project and page workflows.

PyPI releases go to one project, `design-once`, with three wheels per version:
`design_once-<version>-cp311-abi3-manylinux_2_34_x86_64.whl`,
`design_once-<version>-cp311-abi3-win_amd64.whl` and
`design_once-<version>-cp311-abi3-macosx_11_0_arm64.whl`. A beta version has the form
`0.3.2.devYYYYMMDDHHMMSS`. On each push to `designonce/DesignOnce` `main`, `release.yml` builds and
publishes the three wheels and the matching npm packages. It builds the macOS wheel on a
GitHub-hosted Mac, with its Xcode's SDK. It then publishes the beta plugin. The plugin installs its
exact beta version from PyPI. Beta has no GitHub release, Pages index, `beta.json`, or fallback
release.

A full release has a final version, such as `0.4.0`. A maintainer runs `release.yml` in
`designonce/DesignOnce` with channel `full`, the head of `main` and the version; it builds only that
commit. It runs the same jobs as a beta: the npm packages with dist-tag `latest`, the three wheels,
then `plugin/full`, then a ChatGPT plugin ZIP. Every release comes from this one workflow in
`designonce/DesignOnce`, so PyPI and npm name the same source for each version.

GitHub releases in `designonce/golf-live` are for developer branches:

| Release         | What                                                                                       |
| --------------- | ------------------------------------------------------------------------------------------ |
| `branch-<name>` | A developer build: its wheels and the previous build, `<tag>.txt`, and `<tag>.json` files. |

Run `buck2 run oss//golf_live/release:publish-branch` to publish a branch release and its
`design-once-<name>@golf-live` plugin. Testers register `designonce/golf-live` and install that
plugin; the published [README](release/marketplace-README.md) lists the exact Claude and Codex
commands. A branch release has five wheels, a `release.json`, and a Pages simple index at
`https://designonce.github.io/golf-live/branch-<name>/simple/`. The index is HTML that links to
hashed GitHub release wheel assets. The branch `.json` file gives the version, platform build IDs,
and install command. Its `.txt` file contains that command and one newline.

For a manual branch install, fetch `<tag>.json` and `<tag>.txt` from
`https://github.com/designonce/golf-live/releases/download/branch-<name>/` with `curl -fsSL` or
PowerShell `irm`. Check that the JSON `tag` is the requested branch and that the `.txt` command
matches its `install` and exact `version`. Run that command directly, not through `eval`,
`Invoke-Expression`, or another install wrapper. Use `install_fallback` only when the Pages index is
unreachable because of DNS, a connection failure, or an explicit block. Stop on a reachable 404,
missing version, incompatible wheel, bad hash, or invalid metadata.

### macOS wheel

`oss//golf_live:macos-wheels[pypi]` is a self-contained wheel for macOS 11 or later on arm64. It
needs Apple's SDK ([build/macos/README.md](../build/macos/README.md)), so `release.yml` builds it on
a GitHub-hosted Mac and publishes it to PyPI with the other two. Branch releases do not include it,
and its own publish commands refuse to run. `oss//golf_live/tests:test-macos-wheel` checks the CPU,
macOS version, libraries and signature of its native files. It does not run them. On a Mac,
`python tests/try_wheel.py <wheel>` installs the wheel and uses it: it makes a project, builds,
renders, opens the live page, and checks that a builder stops when `golf` is killed.

### npm packages

For local use, Golf downloads both exact package archives over HTTPS from the registry in
`NPM_CONFIG_REGISTRY` or `npm_config_registry`, defaulting to `https://registry.npmjs.org`. If the
direct download fails, Golf tries `npm pack --ignore-scripts` for the same version when npm is
available. Both routes verify the runtime files against the wheel's SHA-256 hashes before caching
them. A verified cache works offline. Published page imports still use jsDelivr.

Full and beta wheels carry the npm version and SHA-256 hashes in `live/runtime.json`. The release
build hashes the optimized files before removing them from the wheel. Branch wheels keep those files
so they work without a matching npm publication. Dev wheels, including the ones built by ordinary CI
tests, keep the wasm-bindgen output and its inline fallback and skip wasm-opt.

The same optimized `oss//cinema_js:shipping_dist` build stages two public packages:
`@design-once/golf-js` contains `golf_js.js`, `golf_js_bg.wasm` and the base64 fallback
`golf_js_wasm.js`; `@design-once/cinema-js` contains `cinema.js`, `worker.js` and the bundled
Three.js licence, **not** the kernel. Both include the Golf licences, and golf-js the licences of
the third-party crates in its WebAssembly, `THIRD_PARTY_LICENSES.txt`. Full releases use the same
final version as the PyPI wheels and the `latest` npm dist-tag. Each beta publish uses its matching
PyPI dev version as npm `x.y.z-dev.<UTC time>` with the `beta` dist-tag. Branch releases are not
published to npm. Exact-version jsDelivr URLs include
`https://cdn.jsdelivr.net/npm/@design-once/cinema-js@0.2.0/cinema.js` and
`https://cdn.jsdelivr.net/npm/@design-once/golf-js@0.2.0/golf_js.js`; replace `0.2.0` with the
published version. The viewer loads the matching kernel package at the same version.
