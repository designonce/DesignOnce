# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check the real plugin's skill files, links and manifests."""

import json
import os
from pathlib import Path
import re
import string
import unittest
from urllib.parse import unquote, urlsplit


def check_skill(text: str) -> None:
    parts = text.split("---\n", 2)
    if len(parts) != 3 or parts[0]:
        raise ValueError("missing YAML frontmatter")
    fields = {}
    for line in parts[1].splitlines():
        if ":" in line:
            key, _, value = line.partition(":")
            fields[key.strip()] = value.strip().strip("\"'")
    if not fields.get("name") or not fields.get("description"):
        raise ValueError("frontmatter needs name and description")
    if "when_to_use" in fields:
        raise ValueError("frontmatter must not have when_to_use")
    if "paths" in fields:
        raise ValueError("frontmatter must not have paths")
    if len(fields["description"]) > 1024:
        raise ValueError("description exceeds 1024 characters")


def heading_slugs(text: str) -> set[str]:
    """GitHub-style heading IDs, including duplicate-heading suffixes."""
    slugs = set()
    counts = {}
    for line in text.splitlines():
        match = re.match(r"^ {0,3}#{1,6}\s+(.+?)\s*#*\s*$", line)
        if not match:
            continue
        heading = re.sub(r"<[^>]+>", "", match[1])
        heading = re.sub(r"!?\[([^]]+)\]\([^)]+\)", r"\1", heading)
        heading = re.sub(r"[`*_~]", "", heading).lower()
        slug = "".join(c for c in heading if c not in string.punctuation or c in "-_ ").replace(" ", "-")
        count = counts.get(slug, 0)
        counts[slug] = count + 1
        slugs.add(f"{slug}-{count}" if count else slug)
    return slugs


class PluginSkillsTest(unittest.TestCase):
    def test_shipped_skills(self):
        root = Path(os.environ["PLUGIN_SKILLS"])
        skills = root / "plugins/design-once/skills"
        if not skills.is_dir():
            skills = root
        files = sorted(skills.rglob("SKILL.md"))
        self.assertTrue(files, f"no SKILL.md files under {skills}")
        for path in files:
            with self.subTest(path=path):
                check_skill(path.read_text())

    def test_links_and_manifests_in_shipped_plugin(self):
        root = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once"
        skills = root / "skills"
        expected = {"golf", "design-once", "golf-cad", "golf-review", "golf-pages"}
        self.assertEqual({path.name for path in skills.iterdir() if path.is_dir()}, expected)
        self.assertEqual({path.parent.name for path in skills.rglob("SKILL.md")}, expected)
        for source in skills.rglob("*.md"):
            for destination in re.findall(r"!?\[[^\]\n]*\]\(([^)\s]+)(?:\s+[^)]*)?\)", source.read_text()):
                parsed = urlsplit(destination)
                if parsed.scheme or parsed.netloc or parsed.path.startswith("/"):
                    continue
                if not parsed.path and not parsed.fragment:
                    continue
                target = source.parent / unquote(parsed.path) if parsed.path else source
                with self.subTest(source=source.relative_to(root), destination=destination):
                    self.assertTrue(target.is_file(), f"missing link target: {target}")
                    self.assertTrue(target.resolve().is_relative_to(skills.resolve()), f"link leaves skills: {target}")
                    if parsed.fragment:
                        self.assertIn(
                            unquote(parsed.fragment),
                            heading_slugs(target.read_text()),
                            f"missing heading fragment in {target}: {parsed.fragment}",
                        )
        claude = json.loads((root / ".claude-plugin/plugin.json").read_text())
        codex = json.loads((root / ".codex-plugin/plugin.json").read_text())
        # The publisher sets the version to golf's release version; the organisation's library takes
        # a commit-based one.
        self.assertNotIn("version", claude)
        self.assertNotIn("version", codex)
        self.assertEqual(claude["description"], codex["description"])
        self.assertIn("golf", claude["description"])
        self.assertEqual(codex["skills"], "./skills/")
        # Both directories list these links; the policy pages are on the public repo's main branch.
        for claude_field, codex_field in (
            ("supportUrl", "supportURL"),
            ("privacyPolicyUrl", "privacyPolicyURL"),
            ("termsOfServiceUrl", "termsOfServiceURL"),
        ):
            self.assertEqual(claude[claude_field], codex["interface"][codex_field])
            self.assertTrue(claude[claude_field].startswith("https://github.com/designonce/DesignOnce/"))
        self.assertNotIn("hooks", codex)
        for name in expected:
            self.assertTrue((root / codex["skills"] / name / "SKILL.md").is_file())

    def test_cad_guidance_matches_default_import(self):
        skills = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once/skills"
        api = (skills / "golf-cad/reference/api.md").read_text()
        for suffix in (".x_t", ".x_b", ".xmt_txt", ".xmt_bin", ".sldprt", ".par", ".psm", ".prt", ".sldasm"):
            self.assertIn(suffix, api)
        for relative in (
            "golf/SKILL.md",
            "golf-cad/SKILL.md",
            "golf-cad/reference/api.md",
            "golf-cad/reference/workflow.md",
        ):
            text = (skills / relative).read_text()
            with self.subTest(path=relative):
                self.assertNotIn("parasolid_importer", text)
                self.assertNotIn("cadmpeg", text)

    def test_install_guidance_limits_fallback_to_pages_reachability(self):
        skill = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once/skills/design-once/SKILL.md"
        guidance = " ".join(skill.read_text().split())
        self.assertIn("A full release installs from PyPI with `uv tool install`", guidance)
        self.assertNotIn("scripts/", guidance)
        self.assertIn("branch channels only, `fallback_release`", guidance)
        self.assertIn("from PyPI for beta", guidance)
        self.assertIn("Beta has no GitHub fallback", guidance)
        self.assertIn("DNS, a connection failure or a host block", guidance)
        self.assertIn("prevents access to the golf-live Pages index", guidance)
        self.assertIn("Report when this fallback runs", guidance)
        self.assertIn(
            "A reachable 404, missing version, incompatible wheel, bad hash or invalid metadata stops installation",
            guidance,
        )

    def test_setup_asks_once_and_the_listing_names_its_changes(self):
        # The plugin directories refuse a plugin that changes the user's files or hooks unasked or
        # unlisted.
        plugin = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once"
        golf = " ".join((plugin / "skills/golf/SKILL.md").read_text().split())
        design_once = " ".join((plugin / "skills/design-once/SKILL.md").read_text().split())
        readme = " ".join((plugin / "README.md").read_text().split())
        self.assertIn("first ask one question that names each change that applies", golf)
        for change in ("uv", "`golf init`", "`.claude/settings.local.json`", "`Stop`", "`UserPromptSubmit`"):
            with self.subTest(change=change):
                self.assertIn(change, golf)
                self.assertIn(change, readme)
        self.assertIn("`golf live hook --remove`", readme)
        self.assertIn("`uv tool uninstall design-once`", readme)
        self.assertIn("Plugins and marketplaces change only by the user's choice", design_once)
        for text in (golf, design_once):
            self.assertNotIn("without asking", text)
            self.assertNotIn("without another question", text)

    def test_supplied_models_are_shown_before_comparison_guidance(self):
        skills = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once/skills"
        for relative, rule in (
            ("golf-review/SKILL.md", "finish [golf](../golf/SKILL.md)'s first-frame steps before any comparison"),
            (
                "golf-review/reference/compare.md",
                "build and show both on the initial stage, and check the host's acknowledgement "
                "when available, before `golf compare-assemblies`",
            ),
            (
                "golf-pages/SKILL.md",
                "After the first stage has been shown, build the named model and run the named analysis",
            ),
            ("golf-cad/sessions/claude-artifact.md", "publish and check this stage before running a comparison"),
        ):
            with self.subTest(path=relative):
                self.assertIn(rule, " ".join((skills / relative).read_text().split()))

    def test_visual_results_use_the_viewer_and_render_fallback_stays_in_the_error(self):
        skills = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once/skills"
        rule = (
            "Show visual results on the renderer stage when it works. For an open renderer failure, show "
            "prepared still images in chat as fixed images, not an interactive view. Neither the artifact nor "
            "the local page shows errors or still images. If the user explicitly asks for an image file, "
            "`golf render --out DIR` can make one. "
            "After the first frame, compare assemblies with `compare_parts`"
        )
        self.assertIn(rule, " ".join((skills / "golf/SKILL.md").read_text().split()))
        for name in ("golf", "golf-review", "golf-pages"):
            with self.subTest(skill=name):
                guidance = (skills / name / "SKILL.md").read_text()
                self.assertIn("golf_live_worker.revisions:compare", guidance)
                self.assertIn("compare_parts", guidance)
                self.assertIn("matches.report", guidance)

        for path in skills.rglob("*.md"):
            text = path.read_text()
            with self.subTest(path=path.relative_to(skills)):
                if path == skills / "golf-cad/reference/live-commands.md":
                    self.assertIn("Use it only after that error", " ".join(text.split()))
                else:
                    self.assertNotRegex(text, r"(?i)cpu[- ]fallback")
                if path == skills / "golf-cad/reference/api.md":
                    self.assertIn("`Image.png`", text)
                    self.assertIn("`rendered.sheet_png()`", text)
                    self.assertNotIn("show_features=[", text)
                for retired in ("show `golf render` images in chat", "continue CAD work in chat with screenshots"):
                    self.assertNotIn(retired, text)

    def test_retired_display_advice(self):
        guide = (Path(os.environ["AGENT_GUIDE"]) / "index.html").read_text()
        for phrase in (
            "give an image first",
            "continue in chat with screenshots",
            "Capture images",
        ):
            with self.subTest(phrase=phrase):
                self.assertNotIn(phrase, guide)
        self.assertIn(
            "If the user explicitly asks for an image file, <code>golf render --out DIR</code> can make one.", guide
        )
        self.assertIn("Only if stage repair fails and golf reports that no renderer can run", guide)
        templates = Path(os.environ["GUIDANCE_TEMPLATES"])
        for path in templates.rglob("*.md"):
            with self.subTest(template=path.relative_to(templates)):
                self.assertNotRegex(path.read_text(), r"(?i)\b(?:screenshots?|fallback images?)\b|`golf render`")

    def test_other_docs_leave_cpu_fallback_to_the_render_reference(self):
        # The CLI's help names the flag; the docs agents and developers read link the reference.
        for variable in ["CINEMA_DOCS", "GOLF_LIVE_README", "GUIDANCE_TEMPLATES"]:
            folder = Path(os.environ[variable])
            files = [path for path in folder.rglob("*") if path.is_file()] if folder.is_dir() else [folder]
            # Browser runtime failures may give the agent repair advice; guidance must not.
            if variable == "GUIDANCE_TEMPLATES":
                files = [path for path in files if path.suffix == ".md"]
            mentions = [str(path) for path in files if "--cpu-fallback" in path.read_text(errors="replace")]
            self.assertEqual(mentions, [], variable)

    def test_pages_guidance_covers_bindings_and_reference_lifetime(self):
        skills = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once/skills/golf-pages"
        api = (skills / "reference/cinema-api.md").read_text()
        sharing = (skills / "reference/feed-and-components.md").read_text()
        guide = (Path(os.environ["AGENT_GUIDE"]) / "index.html").read_text()
        docs = Path(os.environ["CINEMA_DOCS"])
        for name, text in {
            "cinema API": api,
            "selection sharing": sharing,
            "agent guide": guide,
            "Cinema README": (docs / "README.md").read_text(),
            "Cinema design": (docs / "DESIGN.md").read_text(),
        }.items():
            with self.subTest(document=name):
                for term in ("addHint", "copySelection", "selectionGroups", "referencechange"):
                    self.assertIn(term, text)
                self.assertIn("rebuild", text.lower())
                self.assertIn("reference", text.lower())
        for name, text in {
            "cinema API": api,
            "selection sharing": sharing,
            "agent guide": guide,
            "Cinema README": (docs / "README.md").read_text(),
            "Cinema design": (docs / "DESIGN.md").read_text(),
        }.items():
            with self.subTest(document=name):
                self.assertIn("effectiveBindings" if name != "selection sharing" else "viewer.bindings", text)
                if name != "selection sharing":
                    self.assertIn("addReference", text)
                    self.assertIn("kernel rebuild", text.lower())
        for name, text in {
            "cinema API": api,
            "agent guide": guide,
            "Cinema README": (docs / "README.md").read_text(),
            "Cinema design": (docs / "DESIGN.md").read_text(),
        }.items():
            with self.subTest(document=name):
                for term in ("borderCurves", "curveShape", "tubeRadius"):
                    self.assertIn(term, text)
        comparison = (docs / "THREE-COMPARISON.md").read_text()
        for term in (
            "effectiveBindings",
            "selectionGroups",
            "addReference",
            "referencechange",
            "borderCurves",
            "curveShape",
            "tubeRadius",
        ):
            with self.subTest(document="Three.js comparison", term=term):
                self.assertIn(term, comparison)
        self.assertIn("referencechange", sharing)
        self.assertIn("copySelection", sharing)

    def test_pages_describe_current_controls_without_legacy_capture(self):
        skills = Path(os.environ["PLUGIN_SKILLS"]) / "plugins/design-once/skills"
        for path in skills.rglob("*.md"):
            with self.subTest(path=path.relative_to(skills)):
                self.assertNotRegex(path.read_text(), r"\bviewer\.capture\b")
        pages = skills / "golf-pages"
        for relative in ("SKILL.md", "reference/cinema-api.md", "reference/feed-and-components.md"):
            text = (pages / relative).read_text()
            with self.subTest(path=relative):
                self.assertNotRegex(text, r"(?i)(?:\b(?:scheme|long.press|box select)\b|bindings\.touches|`touches`)")
        api = " ".join((pages / "reference/cinema-api.md").read_text().split())
        self.assertIn("viewer.captureFrame()", api)
        self.assertIn("one finger orbits, two fingers pan, pinch zooms, and twist rolls", api)
        self.assertIn("only the first volume along the view ray", api)

    def test_heading_slugs(self):
        self.assertEqual(
            heading_slugs("# First frame\n## A `model` & view!\n## First frame\n"),
            {"first-frame", "a-model--view", "first-frame-1"},
        )

    def test_frontmatter_limits(self):
        valid = "name: golf\ndescription: ok"
        for head in [
            "description: ok",
            "name: golf",
            "name: golf\ndescription: ",
            valid + "\npaths: *.step",
            valid + "\npaths:",
            valid + "\nwhen_to_use: CAD work",
            valid + "\nwhen_to_use:",
            "name: golf\ndescription: " + "x" * 1025,
        ]:
            with self.subTest(head=head[:40]), self.assertRaises(ValueError):
                check_skill(f"---\n{head}\n---\nBody\n")
        check_skill(f"---\n{valid}\n---\nBody\n")
        check_skill("---\nname: golf\ndescription: " + "x" * 1024 + "\n---\nBody\n")


if __name__ == "__main__":
    unittest.main()
