# Optional offline review and spin starters

For a normal comparison, publish `golf_live_worker.revisions:compare` and use the renderer stage's
slider. Use this static procedure only when the user explicitly asks for a static page.

Use this path only when a **static** review/spin page or an offline handoff is required. For a
session page, compose on the feed and post findings instead: [golf-pages](../SKILL.md). For
engineering conclusions and uncertainty use [golf-review](../../golf-review/SKILL.md).

The installed `.golf/pages/review/` and `.golf/pages/spin/` examples each have a starter script,
page data and `prepare.py` validator. `golf page prepare` (or `golf setup`) writes `.golf/pages/`
helpers when missing or from another build. If needed, run `golf page prepare --out offline-stage`
with a new folder; it also writes the artifact stage there. There is no setup gate. Check
`.golf/pages/.golf-build.json` against the installed `golf --version` build before running the
helpers. Run from the project root, changing the starter's STEP paths and `review_part` to match the
user's files. For a single model set `before_file = None`. For assemblies, map renamed/reordered
parts with `matches`; use `--timeout-script 600` when an import needs it. Set `brief` from the
user's request and identify any guessed scope: `prepare.py` refuses an empty brief.

```sh
cp .golf/pages/review/review.py review.py  # or .golf/pages/spin/spin.py spin.py
golf build review.py:build --out build/review
golf analyse review.py:analyse --model build/review > review-analysis.json
python3 -c 'import json; print(json.dumps(json.load(open("review-analysis.json"))["result"]["page"], indent=2))' > review.json
golf bundle --model build/review --out review-models
python3 .golf/pages/prepare.py review review-analysis.json review-models review.json page --model build/review
```

For a handoff that must work without internet access, add `--runtime bundled` to `golf bundle`; golf
may download and check the files the first time. Publish exactly the files preparation returns.

Edit `review.json` to record findings against the measured geometry. For a spin, substitute `spin`
for `review` in the commands. Use a new bundle and page folder when rerunning. Preparation uses
`golf export transfer` to check the bundled transfer against the analysis model. Keep `golf` on
PATH. Preparation also checks the face IDs and page data. It writes `index.html`, `publish.json`,
runtime and model files. For a static handoff, zip the prepared folder before sharing it. Serve the
page over HTTP. The models do not always load when you open `index.html` as a local file. Check the
first view, highlights, the built-in assembly tree, revision slider (when a diff exists) and
downloads in a browser; report if that check was unavailable. The tree replaces the older
review/spin Parts panel: its row highlights a target, its eye hides it, and hidden descendants
remain dimmed until the parent is shown. If the stage fails, run `golf live status`, repair or
restart it, and follow the failure output. `python3 -m http.server` serves files but provides **no
live feed**. On hosted pages keep questions and answers in chat, not the offline example's thread
UI.

## Sweep and evidence specific to these starters

- Both starters call `diff(a, b)` and write `sweep`. Keep diff method and uncertainty beside each
  geometric claim. `sweep` covers changed regions/faces, local wall thickness, changed bores and
  every part-pair overlap (including carried parts). For a first diff-only page, explain unraised
  checks as “pending review” in `sweep.notes`; `prepare.py` rejects entries neither raised by an
  item nor explained in notes. Use the tuple IDs in `sweep.entries` rather than inventing them.
- Name the part under review in each file; a carried earlier part is not automatically removed. Ask
  in chat whether it remains in use. Matched parts other than the reviewed part may not have been
  diffed: report that limit. A mesh diff can miss small changes; quote exact volume for totals and
  distinguish it from the approximate mesh-region volume.
- Build findings from this run's measured results, not an assumed face ID from another run. Use
  visual measurements for numbers, and separate proposed fixes from confirmed issues. For a
  proposal, rerun geometry and tests, account for touched faces and show the result as a proposal,
  not as an unrequested change to the user's CAD. When using `review.json` findings or `spin.json`
  pool items, leave `questions` empty on hosted pages and ask each decision in chat.
- `review/review.py` writes a verdict and findings in `review.json`; `spin/spin.py` writes ordered
  items in `spin.json`. Their schema and visual examples are in those scripts and page assets. Do
  not treat their older `seed.json` or thread UI as the hosted conversation or a prerequisite for a
  feed-backed page.
