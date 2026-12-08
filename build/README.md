# Build

Buck2 build code shared by this repo and the public repo. The root `.buckconfig` points its cells
here.

- `prelude/`: cell `prelude`, a copy of the `prelude/` folder of
  [buck2](https://github.com/facebook/buck2) plus local patches. See below.
- `ainc/`: `oss//build/ainc`: rule macros, build modes, bargo, and in `ainc/toolchains/` the
  toolchain definitions both repos use.
- `toolchains/`: cell `toolchains`, which calls the functions in `ainc/toolchains/toolchains.bzl`.
- `platforms/`: execution and target platforms, `oss//build/platforms:host` and so on.
- `shared.buckconfig`: the buckconfig settings both repos use. Each repo's `.buckconfig` includes it
  and adds its own cells and settings.
- `shim/`: cell `shim`.

## Build modes

The default mode is `debug`. Use `-m release` for release builds, or `-m test` for release
optimization with debug assertions and overflow checks enabled in our Rust crates and dependencies.
`test` enables both `cfg(debug_assertions)` and `debug_assert!`, and retains change detection
tracking. CI runs the Buck test suite once with `-m test`.

```sh
buck2 test -m test oss//path/to/crate:test-contract
```

## The prelude

`prelude/` is a plain copy of the `prelude/` folder of buck2 at commit `287c3b8b`, the buck2
revision in `../nix/buck2.nix`, with `LICENSE-APACHE` and `LICENSE-MIT` from the root of that repo.
Each local change to it is its own commit after the copy, with a title starting `Prelude:`. To list
them (in the private repo the path is `oss/build/prelude`):

```sh
git log --oneline -- build/prelude
```

Two upstream folders are left out, as no target this repository builds uses them: they hold the
sources of Buck's own Android and Java tools, with test JARs under other licences (JUnit is under
the Eclipse Public License), and a Visual Studio project generator with a Windows executable. Rules
that would use them (`java_*`, `kotlin_*`, `android_*`) are still defined but cannot build here.

- `prelude/toolchains/android/` (about 10.5 MB)
- `prelude/ide_integrations/visual_studio/` (about 3.5 MB)

Prelude upgrades are made only in the private repo, where `prelude/` is at `oss/build/prelude`.
Copybara exports the result to the public repo.

To move to a newer upstream prelude:

1. Download the buck2 commit that matches the new buck2 revision, for example the tarball
   `https://github.com/facebook/buck2/archive/<commit>.tar.gz`, into a folder outside the repo.
2. Replace `oss/build/prelude` with its `prelude/` folder and copy in its `LICENSE-APACHE` and
   `LICENSE-MIT`. Commit only that, titled `Prelude: update to buck2 <commit>`.
3. Delete the folders listed above, in a commit titled `Prelude: remove unused folders`.
4. Apply each local `Prelude:` change again, one commit each. Drop a change that upstream now makes.
5. Change the commit named in this file.

Do not run formatters such as buildifier on `prelude/`, so the local patches stay small.
