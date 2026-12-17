# CAD work on a ChatGPT Site

If the user wants a Site, obtain its Git checkout before the first Golf command. Run `golf init`
there, or `golf init <input.step>` to start with an existing assembly. Use `golf build` to save
geometry and `golf analyse <name>` to update a named report. Edit `pages/index.html` for the
homepage. Put an additional report in `pages/<name>/index.html` and link to it from the homepage.
`golf render` draws images here too, in golf's headless browser, for your own checks or a static
file the user asked for; show geometry to the user on the Site.

When a prepare or send reply contains `page`, follow the shared
[upload procedure](claude-artifact.md#upload-sets) for its uploads and documents. Use the Site's own
connection and delivery tools below, not Claude artifact tools.

Prepare the Site with `golf site init .`. Connect the project's live process to its Worker. The Site
receives new builds and reports on that connection. Deploy again after changes to authored HTML or
JavaScript. For connection, static snapshots and readback, follow the
[Site page instructions](../../golf-pages/sessions/codex-artifact.md). If the Site stage shows a
renderer failure, ask the user to report it to the agent. The Site advice suggests a browser with
WebGL 2; a saved Site cannot restart a server. Do not use local `golf live status` as proof that the
user's browser can draw the page.

When the user refers to the Site page or its geometry, run `golf live selection`. It reads the
format 5 record through `golf live site-connect`. Copy selection has readable group and section
lines (name, owner, on/off and plane) followed by the full JSON record with `golf_selection.groups`
and the required `golf_selection.sections` list. Use a pasted copy only if the user message is about
the model or page. Each group has faces and references. Each `faces` entry identifies the logical
artifact, fingerprint, occurrence path and part once, and its `ids` lists the picked faces. Check
the generation when available. Match each artifact and fingerprint against `golf context`. Before
editing, identify the occurrence and each selected entity. If the fingerprint changed or the
selection is incomplete, ask for a fresh pick.
