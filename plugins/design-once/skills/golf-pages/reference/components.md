# Offline component example

For a standalone **static** demo (no session feed), run `golf bundle --out app`, copy
`.golf/pages/components/` into `app/components/`, and copy `.golf/pages/style.css` into
`app/style.css`. Replace the hard-coded part names and findings in `app/components/example.js`;
render fallback images into `app/images/`. Serve `app/` over HTTP and open
`components/example.html`. Check that its model, colour and mode controls, face highlights, fallback
images and downloads work. State if no browser was available.

The example reads `../bundle.json` and its saved model fingerprint and geometry path. Diff region
names look like `delta/added[0]`; for separate revision parts supply their saved part names as
`before` and `after`. Use face IDs from the selected version, not from an earlier run. This example
cannot receive posts, selections or live updates. For a session page use
[feed and components](feed-and-components.md), not this bundle example; for the viewer's lower-level
methods use [Cinema JS API](cinema-api.md).
