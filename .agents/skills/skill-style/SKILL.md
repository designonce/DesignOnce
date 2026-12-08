---
name: skill-style
description: Guides writing and editing SKILL.md and AGENTS.md files, including concise instructions and supporting references. Load before editing these files.
---

# skill-style

Style guide for files agents read but humans rarely do: skills under `.agents/skills/**/SKILL.md`
and `AGENTS.md` files anywhere in the tree. Every line is loaded into context, so cut hard.

______________________________________________________________________

## Hard limits

| File            | Cap           | Over the cap                                      |
| --------------- | ------------- | ------------------------------------------------- |
| `SKILL.md` body | **500 lines** | split into reference files linked from `SKILL.md` |
| `AGENTS.md`     | **150 lines** | split into nested `AGENTS.md` in subdirectories   |

Non-negotiable. If content can't fit, it doesn't belong in the top-level file.

______________________________________________________________________

## Cut general knowledge, keep codebase-specific gotchas

For every line, ask: *"Would a competent engineer who's never seen this repo know this from general
knowledge?"* If yes, delete it.

```markdown
# DELETE — general knowledge
A HashMap stores key-value pairs. To insert, use `.insert(k, v)`.
Use `.collect::<Vec<_>>()` to gather an iterator into a vector.

# KEEP — codebase-specific
BUCK files use `oss//` labels when referring to other code in this repo.
After changing dependencies, run `bargo gen -r`, then `reindeer buckify`.
```

The bar for "codebase-specific" is *behaviour the model wouldn't already produce*, not just "topic
relates to the project."

______________________________________________________________________

## WRONG/CORRECT contrasts: only when overriding defaults

Use them to override a default behaviour the model would otherwise produce. If the model would
already pick the right answer, the contrast is wasted tokens — state the rule once.

```markdown
# JUSTIFIED — generated crate manifests must not be edited directly
WRONG: Add a dependency to a generated per-crate Cargo.toml.
CORRECT: Update its BUCK file and workspace dependencies, then regenerate.

# UNJUSTIFIED — model already prefers .any()
// WRONG
let mut found = false;
for x in xs { if cond(x) { found = true; } }
// CORRECT
let found = xs.iter().any(cond);
```

If you can't name the default the contrast overrides, replace it with a single declarative sentence:
*"Use `.any()` for boolean checks over collections."*

______________________________________________________________________

## Format: bullets and tables, not paragraphs

- Dotpoints by default. Very short paragraphs (2–3 sentences) only when reasoning is needed.
- Tables for any list of >3 items with parallel structure (file → purpose, store → role, element →
  meaning).
- Code blocks are the highest-value tokens — show, don't describe.
- No "Summary", "Overview", or "Conclusion" sections that restate the skill's purpose — the
  frontmatter `description` already does that.

______________________________________________________________________

## The `description` frontmatter field

The `description` helps agents select the skill before reading its body. State its scope clearly.

- **Third person.** "Processes…", not "I can help…" or "You can use…".
- **Both what AND when.** What the skill covers and the contexts that should load it.
- **1–2 sentences max.** The description sits in every conversation's skill index — every char is
  paid for forever. A topic line plus load triggers, not a TOC of section headings.
- **Don't enumerate sub-topics.** Pick the few keywords that drive discovery; everything else
  belongs in the body.
- **Skip implicit scope.** "in this repository" / "in this codebase" wastes tokens — the skill only
  loads here.
- **When folding a sub-topic into an existing skill, don't expand the description.** Link from the
  body — existing triggers already load the skill.
- **Name codebase-specific terms.** "oss//", "reindeer fixups", "bargo" are the keywords that fire
  discovery.
- **Cross-link related skills.** Use a relative link to the relevant `SKILL.md`.

```yaml
# GOOD
description: Rust dependency management — Cargo.toml, reindeer fixups, and regenerating third_party/rust/. Load before editing rust BUCK files, any Cargo.toml, or third_party/rust/fixups/.

# BAD — vague, first person, no triggers
description: I can help you with Rust dependencies in this project.

# BAD — too long, content TOC, implicit scope qualifier
description: Rust dependency management in this Buck2 repository. Source-of-truth split (Cargo.toml + per-target BUCK file deps), the regeneration order (`bargo gen -r`, then `reindeer buckify` — Cargo.toml first because reindeer reads them), per-crate Cargo.toml is `@generated`, and authoring third_party/rust/fixups/. Load before editing...
```

______________________________________________________________________

## Frontmatter schema

- Include `name` and `description` in YAML frontmatter.
- Use a lowercase, hyphenated name of at most 64 characters.
- Keep `description` to one or two sentences that say what the skill does and when it applies.
- Keep shared instructions independent of a particular agent's tools, argument substitution, or
  invocation syntax. Use relative links when referring to other skills.
- Add optional metadata only when needed and supported by the agents using the skill.

Open the body with one short scope sentence, then the instructions. No "Introduction" heading.

______________________________________________________________________

## Cross-link, don't duplicate

If two skills overlap, reference one from the other. Duplication drifts.

```markdown
# rust-deps/SKILL.md
For general Rust style, read [rust-style](../rust-style/SKILL.md).

# nested AGENTS.md
Repository-wide rules are in the parent `AGENTS.md`; link to its actual relative path.
```

______________________________________________________________________

## Progressive disclosure (skills only)

Skills approaching the 500-line cap split into reference files linked **directly** from `SKILL.md` —
not through intermediate files. State when each reference is needed so agents can read it
selectively.

```
my-skill/
├── SKILL.md          # overview + common patterns; links below
├── advanced.md       # linked from SKILL.md
└── reference.md      # linked from SKILL.md
```

- One level deep only.
- Reference files >100 lines need a table of contents at the top.
- Use forward slashes in all paths (`scripts/foo.py`, never `scripts\foo.py`).

______________________________________________________________________

## Consistent terminology

Pick one term per concept and use it throughout. Mixing synonyms makes instructions harder to
follow.

| Pick one   | Don't mix with                 |
| ---------- | ------------------------------ |
| `instance` | `node`, `element`, `object`    |
| `field`    | `property`, `attribute`, `key` |
| `endpoint` | `URL`, `route`, `path`         |

______________________________________________________________________

## Anti-patterns — never do these

- **Never** include general programming knowledge (what a HashMap is, what `useState` does, what a
  PDF is).
- **Never** add WRONG/CORRECT contrasts the model would already get right by default.
- **Never** write "Summary" / "Overview" / "Conclusion" sections that restate the skill's purpose.
- **Never** include time-sensitive phrasing (`"before August 2025"`, `"as of last quarter"`) — it
  rots silently.
- **Never** use Windows-style paths (`scripts\foo.py`); always forward slashes.
- **Never** mix terminology mid-skill — one concept, one term.
- **Never** explain *why a pattern exists in general programming*. "Why" earns its tokens only when
  the reason is codebase-specific: a past bug, a constraint, an incident.
- **Never** duplicate content from another skill or a parent `AGENTS.md`. Link instead.
- **Never** use first person ("I", "you") in frontmatter `description` — third person only.
- **Never** stuff the `description` with a TOC of section headings or sub-topic keywords for content
  already covered by existing triggers — it's a load trigger, not a summary.
