# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Tests of declarations.py on small declarations: python3 test_declarations.py"""

import unittest

from declarations import differences

PYI = """
class Axis:
    @property
    def origin(self) -> tuple[float, float, float]: ...
    def moved(self, location: Location) -> Axis: ...
"""


def d_ts(members):
    return "export class Axis {\n" + "".join(f"  {m}\n" for m in members) + "}\n"


class Differences(unittest.TestCase):
    def test_assembly_comparison_is_explicitly_python_only(self):
        declaration = "def compare_assemblies_json(old: bytes, new: bytes, corrections: str | None = None, options: str | None = None) -> str: ..."
        self.assertEqual(differences(declaration, ""), [])
        self.assertEqual(
            differences(declaration.replace("compare_assemblies_json", "compare"), ""),
            ["function compare: only in Python"],
        )

    def test_the_same_declarations_agree(self):
        same = d_ts(["get origin(): Float64Array;", "moved(location: Location): Axis;"])
        self.assertEqual(differences(PYI, same), [])

    def test_a_property_that_is_a_method_in_javascript_is_found(self):
        method = d_ts(["origin(unexpected: number): Float64Array;", "moved(location: Location): Axis;"])
        self.assertEqual(differences(PYI, method), ["Axis.origin: a property in Python, a method in JavaScript"])

    def test_different_arguments_are_found(self):
        renamed = d_ts(["get origin(): Float64Array;", "moved(place: Location): Axis;"])
        self.assertEqual(
            differences(PYI, renamed), ["Axis.moved: arguments ['location'] in Python, ['place'] in JavaScript"]
        )

    def test_a_member_only_one_has_is_found(self):
        fewer = d_ts(["get origin(): Float64Array;"])
        self.assertEqual(differences(PYI, fewer), ["Axis.moved: only in Python"])

    def test_the_renderer_and_its_images_are_python_only(self):
        pyi = SESSION_PYI + "class Renderer:\n    def describe(self) -> str: ...\n"
        self.assertEqual(differences(pyi, SESSION_D_TS), [])
        self.assertEqual(
            differences(pyi, SESSION_D_TS + "export class Renderer {\n  describe(): string;\n}\n"),
            ["Renderer: only in JavaScript"],
        )

    def test_run_render_is_python_only(self):
        with_render = SESSION_D_TS.replace(
            "  names(): string[];\n", "  render(request: string): Rendered;\n  names(): string[];\n"
        )
        self.assertEqual(differences(SESSION_PYI, with_render), ["Run.render: only in JavaScript"])

    def test_the_session_methods_take_a_renderer_in_python_only(self):
        with_renderer = SESSION_D_TS.replace(
            "check_run(run: Run, events", "check_run(run: Run, renderer: Renderer, events"
        )
        self.assertEqual(
            differences(SESSION_PYI, with_renderer),
            ["Session.check_run: arguments ['run', 'renderer', 'events'] in JavaScript, not ['run', 'events']"],
        )
        without = SESSION_PYI.replace("request: str, renderer: Renderer, ", "request: str, ")
        self.assertEqual(
            differences(without, SESSION_D_TS),
            ["Session.handle: arguments ['request', 'events'] in Python, not ['request', 'renderer', 'events']"],
        )

    def test_a_missing_session_method_is_found(self):
        missing = SESSION_D_TS.replace("  handle(request: string, events?: Function | null): Reply;\n", "")
        self.assertEqual(differences(SESSION_PYI, missing), ["Session.handle: only in Python"])


SESSION_PYI = """
class Session:
    def check_run(self, run: Run, renderer: Renderer, preview: bool = True, events: Callable[[str], object] | None = None) -> Reply: ...
    def handle(self, request: str, renderer: Renderer, events: Callable[[str], object] | None = None) -> Reply: ...
class Run:
    def render(self, request: str, renderer: Renderer) -> Rendered: ...
    def render_with_features(self, request: str, renderer: Renderer, holes: Hole, walls: ThinWall, order: str) -> Rendered: ...
    def names(self) -> list[str]: ...
"""

SESSION_D_TS = """export class Session {
  check_run(run: Run, events?: Function | null): Reply;
  handle(request: string, events?: Function | null): Reply;
}
export class Run {
  names(): string[];
}
"""


if __name__ == "__main__":
    unittest.main()
