# Offline component example

For a normal comparison, publish `golf_live_worker.revisions:compare` and use the renderer stage's
slider. Use this static procedure only when the user explicitly asks for a static page.

For a standalone **static** demo (no session feed), run `golf bundle --out app`, copy
`.golf/pages/components/` into `app/components/`, and copy `.golf/pages/style.css` into
`app/style.css`. Replace the findings in `app/components/example.js`. To show a revision slider, put
explicit packed object names and measured numeric pair data in `bundle.json` under `revisions`:
`stops: [{key, label, object}, ...]` and
`pairs: [{common: [object names], removed: [...], added: [...], method, fallback, deviation, ignored, totals: {common, removed, added, net}}, ...]`.
Objects must already be present in the packed model. Do not invent volume totals from names. Serve
`app/` over HTTP and check the model, slider stops, findings and face highlights in a browser. The
example reads `../bundle.json` and its saved model fingerprint and geometry path. Without
`revisions`, it shows the packed model without a slider. Use face IDs from the selected version, not
from an earlier run. This example cannot receive posts, selections or live updates. For a session
page use [feed and components](feed-and-components.md), not this bundle example; for the viewer's
lower-level methods use [Cinema JS API](cinema-api.md).
