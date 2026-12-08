# Public API docs of published crates

The rules for docs on the public items of crates with `cargo_publish = True` in BUCK. They add to
[SKILL.md § Documentation](SKILL.md#documentation), [docs.md](docs.md) and
[epsilons.md](epsilons.md), and to `../../AGENTS.md` "Language".

1. [Every public item gets a doc](#every-public-item-gets-a-doc)
2. [The summary line](#the-summary-line)
3. [Each kind of item](#each-kind-of-item)
4. [Sections](#sections)
5. [Intra-doc links](#intra-doc-links)
6. [Units, tolerances and geometry terms](#units-tolerances-and-geometry-terms)
7. [Good examples from the code](#good-examples-from-the-code)
8. [Checks](#checks)

## Every public item gets a doc

"The default is no doc" is for private code. In a published crate every public item gets a doc:
`#![deny(missing_docs)]` requires it, and a docs.rs reader cannot see the body. The other rules
stay: the contract only (no steps, callers, fixtures or history); a summary paragraph of one or two
sentences (sections and lists after it may be longer); simple present, active voice, at most 25
words a sentence; no metaphors or invented compound nouns; no internal stage names ("level 3a",
"cache owner", "candidate") unless defined.

- If no other crate uses a public item (`rg` all of `oss/`), make it `pub(crate)` instead of
  documenting it, and check the dependents. Never use `#[doc(hidden)]` to skip a doc.
- Define a term once, on the item that owns it, and link there. The one list of terms is the
  `# Terms` section of the `golf_core::part` module page (`golf_core/src/part/mod.rs`): add a new
  term there, never list the terms anywhere else, and link to it (see
  [Intra-doc links](#intra-doc-links)).

## The summary line

The first sentence shows in module lists and search. It says what the item is or does, in words a
Rust user who knows CAD knows, without repeating the name.

- Type: a noun phrase. "A bound on how far a value lies from what it stands for, in millimetres."
- Function returning a value: what it returns. "The parameter of the nearest point to `p`, ..."
- Function that changes `self`: a verb that says so. "Replaces this part with the space inside
  either part.", not "The space inside either part." on `fn fuse(&mut self, ...)`.
- Never define an item only by pointing at another ("\[`Self::extrude_entities`\], with each turned
  ..."): say what it does, then link the related item. Split long sentences into a line and a list.

## Each kind of item

- **Crate root (`//!` in `lib.rs`)**: What the crate does; its main types and entry points, linked;
  units; limits; an example if it has an entry point. Never "see the README": docs.rs does not show
  it. `golf`'s root is the front page of the whole kernel.
- **Module**: One sentence on what it holds, then its main items and submodules, linked.
- **Struct**: One line saying what a value is. Each `pub` field: meaning, unit, invariant ("The
  largest angle, in radians, a tangent or normal turns along one chord or across a facet."). An
  obvious `pub` field still gets a few words, such as its unit. Private fields follow
  [SKILL.md](SKILL.md#documentation).
- **Enum**: What a value chooses between; each variant says when it applies; struct-variant fields
  are documented as fields.
- **Error enum**: The type names the operation that fails; each variant says when, in the caller's
  terms. The `#[error("...")]` text is not a doc. An `#[error(transparent)]` variant links the
  type it wraps and says which of that type's cases this operation can give.
- **Function**: Summary line; conditions on arguments (units, ranges); the result in edge cases.
- **Constructor** (`new`, `from_*`, `with_*`): what the value is made from and the conditions on
  the arguments, not "Creates a new `X`.": "The whole circle, turning from the first axis towards
  the second." (`Circle::full`). A constructor that only checks its input says what it checks:
  "Checks that `part` is committed and complete." (`CommittedPart::new`).
- **Getter**: what the name does not say: the unit, when it is `None`, or one more fact. "The
  [`PartKey`] that names this version; each edit gives a new one.", not "The key of this version."
- **`bool` method**: starts "Whether …" and says what `true` means.
- **Type alias**: what the alias is for, and the type it names, linked.
- **Re-export** (`pub use`): no doc; the item's own doc shows. A crate re-exported as a module
  (`pub use golf_ops as ops`) shows its root doc there, so write that doc to read well on both
  pages.
- **Trait impl**: no doc on the impl or its methods, unless it does something the trait's name does
  not say (a `Default` that is not empty, a `PartialEq` that ignores a field); then the impl's doc
  says so.
- **`From` impl**: no doc when the conversion keeps everything (`#[from]` on an error variant); a
  doc when it chooses or loses something (a variant, a unit, a precision).
- **Trait**: What an implementation gives and must guarantee; each required method says what it
  returns.
- **Constant**: What the value means and its unit. A design value says it is not rounding.
- **Feature flags**: In BUCK `cargo_feature_docs`, shown by `document-features` (as `golf_slotmap`
  does).

## Sections

- `# Errors`: on a public function returning `Result`, unless the summary states its one failure.
  List each variant the caller can get, linked, with its condition.
- `# Panics`: on any public function that can panic on the caller's input, with the condition.
- `# Examples`: on crate roots with an entry point, the central types (`golf_core::part::Part` and
  `Operation`, the modelling API's `Part`, readers and writers), and where call order is unclear.
  Not on every item.
  - Examples compile and run: no `ignore`; `no_run` only for file paths. Hide setup with `# ` lines;
    end with `# Ok::<(), Box<dyn std::error::Error>>(())` when using `?`.
  - Take code from `golf/examples/`, the root README's example and the crates' `tests/`. Never read
    `golf_test_data` files: the libraries do not depend on it.
  - The crate's BUCK `rust_library` then needs `doctests = True` and `doc_link_style = "static"`, as
    `golf_core` has. Mark a block that is not Rust `text`: the public repo's CI runs every crate's
    doctests with Cargo, whatever BUCK says.

## Intra-doc links

Link every item a doc names.

- Link text is the item's name in backticks, never a path: `` [`Part`] ``, `` [`Part::edit`] ``,
  `` [`edit`](Self::edit) ``, `` [`Unsupported`](OpError::Unsupported) ``. A plain word links only
  to a term (below), never to an item: `` [`snapshot`](Part::snapshot) ``, not
  `[snapshot](Part::snapshot)`.
- Name in scope where the doc is (or `Self::`): `` [`Name`] ``. Otherwise give the path, which in
  the same crate always starts `crate::` (never `super::` or a path relative to the module):
  `` [`Part`](crate::part::Part) ``; in a dependency it starts with the crate:
  `` [`Curve`](golf_core::geometry::Curve) ``. Use the home crate's path, not `golf::...`; rustdoc
  rewrites it to the `golf` page when `golf` shows the item.
- A term links to its definition on the module page by the section's anchor, with the term as
  plain text: `[history](crate::part#terms)` in `golf_core`,
  `[history](golf_core::part#terms)` in a crate that depends on it.
- Two items with the same name on one page (the modelling API's `Part` and
  `golf_core::part::Part` on `golf`'s front page): add words that tell them apart and link each by
  its path, "the kernel's lower-level [`Part`](crate::part::Part)".
- No `use` only for a doc link (rustc warns it is unused). Rewrite `` [`crate::a::B`] `` as
  `` [`B`](crate::a::B) `` in files you touch.
- A crate cannot link crates it does not depend on (`golf_core` cannot link `golf_ops`): name the
  item in words there, or link from the other side.

rustdoc runs with `-Dwarnings`, so an unresolved link, or a link from a public doc to a private
item, fails the `[doc]` build and CI.

## Units, tolerances and geometry terms

- Lengths are millimetres: say "in millimetres" on each length field, argument and constant.
- Every angle says "in radians" or "in degrees": the modelling API uses degrees (except feature
  section fields named in radians), kernel crates mostly radians.
- Curve parameters are [`Umm`](golf_core::geometry::Umm), surface parameters
  [`UVmm`](golf_core::geometry::UVmm): one unit is about a millimetre. Link them.
- Tolerance, precision and rounding differ (`golf_core/src/geometry/precision.md`,
  [epsilons.md](epsilons.md)): a record's tolerance is how far its geometry may be from where it
  should be; precision is what was measured between two named things; a rounding bound is
  floating-point error. Link [`BASE_TOLERANCE`](golf_core::geometry::BASE_TOLERANCE) or
  [`ROUNDING`](golf_spaces::rounding::ROUNDING) where the value matters.
- Use the standard term (NURBS, pcurve, coedge, isometry) and link its golf type; cite a standard
  once by number: "a STEP physical file (ISO 10303-21)".

## Good examples from the code

```rust
//! Reading and writing STEP physical files (ISO 10303-21, "Part 21") as generic entities.
//!
//! A [`StepData`] holds the header and every entity instance by its id, each an [`Entity`]: ...
//! An instance that can't be parsed is skipped, with a [`ParseIssue`] saying where, rather than
//! failing the file.                                      (golf_step/src/lib.rs, crate root)

/// How closely a mesh must follow the shape. A limit of zero is not applied.
pub struct MeshTolerance {
    /// The largest angle, in radians, a tangent or normal turns along one chord or across a facet.
    pub angle: f64,                           // (golf_spaces::tolerance::MeshTolerance)

/// The parameter of the nearest point to `p`, on the whole curve this one is part of. On a
/// periodic curve it is in the period nearest the hint, or without one in `[0, period)`.
pub fn project(&self, p: &V, hint: Option<Umm>) -> Result<Umm, ProjectError>
                                    // (golf_core::geometry::Curve; would add `# Errors`)
```

## Checks

- Broken links and rustdoc warnings: `buck2 build "$T[doc]"`, and
  `buck2 build 'oss//golf:golf[doc]'` for the items `golf` shows.
- Missing docs: put `#![warn(missing_docs)]` in `lib.rs` while you work, and read the `missing_docs`
  warnings in `buck2 build "$T[diag.json]" --out -`.
- One crate's doctests: `buck2 test --ignore-tests-attribute "$T[doc]"`.

Use the `missing_docs` lint, not `[doc-coverage]`: rustdoc's coverage leaves out items re-exported
from private modules. Do not commit `warn(missing_docs)` on a crate that still has missing docs:
`[doc]` runs with `-Dwarnings` and fails.
