# Config Modifiers RFC implementation

[The RFC][rfc] is implemented by buck2 and the prelude (`@prelude//cfg/modifier`). PACKAGE files
call the prelude's `set_cfg_modifiers`. `set_cfg_constructor.bzl` here gives the prelude's
constructor to buck2, with our modifier aliases such as `-m release`; the repository root PACKAGE
calls it through `oss//build/ainc:root_package.bzl`.

Config Modifiers generates new configurations on the fly. A configuration consists of things like

- "what OS am I building for?";
- "what CPU architecture?"; and
- "am I building in release mode?"

You want every different answer to these questions to build things in a different output folder.
Those folders are in `buck-out/v2/gen/root/*` for the root cell. If they build in different folders,
then they don't clobber each other. It means buck can cache the release mode artifacts, and also the
debug mode artifacts, at the same time. Much like you can do `cargo run` and then
`cargo run --release` and then both of those commands will be quick next time.

It is easy to write down all combinations of the first two questions. That's just a list of
platforms you support. But each time you add another question, you multiply the number of
configurations. It is too annoying to write another platform with a release mode constraint. So the
Buck people decided to generate configurations on-the-fly. This is that feature.

### What was used before config modifiers?

Before config modifiers, people used command line args to override values in the .buckconfig file.
They collected these in modefiles, i.e. a file called "release" that contains `-cainc.mode=release`
and maybe more on subsequent lines. This was fairly bad because if you ran `buck2 build` and then
`buck2 build @release`, then it would overwrite the debug mode artefacts with release mode ones. And
then the next `buck2 build` would be slow.

This was pretty annoying but tolerable for Facebook because at worst you would be downloading
pre-built artefacts again over your high speed internet. Apparently they have 10,000 separate
modefiles in their repo.

### Example: release mode

```sh
buck2 build oss//golf:golf -m release
```

Modifiers lets you pass in "configure this build with release mode" on the command line. Which is a
simple modification, with the effect of adding a release mode constraint. There are more complicated
ones, like conditional modifiers -- "if X is set, also set Y".

See the file `PACKAGE` in the root of the repo for our use of them. Our first config modifier is
that if you haven't otherwise set it, it defaults to debug mode.

### What about `oss//build/platforms:wasm32` etc?

Platforms are just configurations you have enumerated by hand. They're deprecated by config
modifiers, but you still need to use them day to day until that changeover is done.

It is very useful to say `default_target_platform = "oss//build/platforms:wasm32"` so that a target
is built for wasm by default. When you build such a target, the config modifiers start with whatever
that target platform contains, rather than an empty configuration.

[rfc]: https://github.com/facebook/buck2/blob/main/docs/rfcs/cfg-modifiers/api.md
