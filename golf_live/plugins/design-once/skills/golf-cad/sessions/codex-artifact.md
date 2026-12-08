# CAD work on a ChatGPT Site

If the user wants a Site, obtain its Git checkout before the first Golf command. Run `golf init`
there, or `golf init <input.step>` to start with an existing assembly. Use `golf build` to save
geometry and `golf analyse module:function` to examine the saved model. Edit `pages/index.html` for
the homepage. Put an additional report in `pages/<name>/index.html` and link to it from the
homepage. `golf render` draws images here too, in golf's headless browser.

Prepare the Site with `golf site init .`. Connect the project's live process to its Worker. The Site
receives new builds and reports on that connection. Deploy again after changes to authored HTML or
JavaScript. For connection, static snapshots and readback, follow the
[Site page instructions](../../golf-pages/sessions/codex-artifact.md).

When the user pastes a Site selection line, use it only if their message is about the model or page.
The copied JSON contains `golf_selection.selection`. Each entry identifies the logical artifact,
fingerprint, occurrence path and part. A selected face or edge also has an entity ID. Check the
generation when available. Match each artifact and fingerprint against `golf context`. Before
editing, identify the occurrence and each selected entity. If the fingerprint changed or the
selection is incomplete, ask for a fresh pick.
