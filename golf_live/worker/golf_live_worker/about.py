# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Find the file a build or analysis entry runs and read its module docstring, without running it
or importing golf. Prints one JSON line: {"path", "about", "parsed", "string"}, or null where the
entry names no file in the project. Only the file's first statement is read."""

import argparse
import ast
import json
import tokenize
import tomllib
from pathlib import Path

# The tokens a string starts with; Python 3.12 gives f-strings tokens of their own.
_STRING_STARTS = {tokenize.STRING, getattr(tokenize, "FSTRING_START", tokenize.STRING)}


def _config(directory):
    for folder in (directory, *directory.parents):
        path = folder / "pyproject.toml"
        if path.is_file():
            config = tomllib.loads(path.read_text(encoding="utf-8")).get("tool", {}).get("golf")
            if config is not None:
                return folder, config
    return None, None


def entry_file(directory, entry):
    """The project file that `entry` (a target name, module:function or file.py:function, or None
    for the default) runs, or None."""
    root, config = _config(Path(directory).resolve())
    if config is None:
        return None
    entry = entry or config.get("default")
    if isinstance(entry, str) and ":" not in entry and config.get("schema", 1) == 2:
        specs = [config.get(table, {}).get(entry) for table in ("models", "analyses")]
        entry = next((spec.get("entry") for spec in specs if isinstance(spec, dict)), None)
    if not isinstance(entry, str):
        return None
    module, separator, _ = entry.rpartition(":")
    if not separator or not module:
        return None
    if module.endswith(".py"):
        candidates = [root / module]
    else:
        parts = module.split(".")
        if not all(part.isidentifier() for part in parts):
            return None
        # The worker puts the source folder, then the project folder, first on the search path.
        candidates = [
            base.joinpath(*parts, "__init__.py") if package else base.joinpath(*parts[:-1], parts[-1] + ".py")
            for base in (root / config.get("src", "src"), root)
            for package in (True, False)
        ]
    for path in candidates:
        if path.is_file() and path.resolve().is_relative_to(root):
            return root, path
    return None


def _first_statement(path):
    """The source of the file's first statement where it may be a module docstring (it starts with a
    string or a parenthesis), else an empty string. Reads no further than that statement."""
    lines = []
    with tokenize.open(path) as file:

        def readline():
            lines.append(file.readline())
            return lines[-1]

        first = True
        for token in tokenize.generate_tokens(readline):
            if token.type in (tokenize.COMMENT, tokenize.NL):
                continue
            if first and token.type not in _STRING_STARTS and token.string != "(":
                return ""
            first = False
            if token.type in (tokenize.NEWLINE, tokenize.ENDMARKER):
                return "".join(lines[: token.end[0]])
    return "".join(lines)


def _string_kind(tree):
    """What the first statement is where it is a string Python keeps no docstring for: "f-string"
    or "bytes"; else None."""
    first = tree.body[0].value if tree.body and isinstance(tree.body[0], ast.Expr) else None
    if isinstance(first, ast.JoinedStr):
        return "f-string"
    if isinstance(first, ast.Constant) and isinstance(first.value, bytes):
        return "bytes"
    return None


def read(directory, entry):
    found = entry_file(directory, entry)
    if found is None:
        return None
    root, path = found
    relative = path.relative_to(root).as_posix()
    try:
        tree = ast.parse(_first_statement(path), filename=str(path))
    except (OSError, SyntaxError, ValueError, tokenize.TokenError, RecursionError, MemoryError):
        return {"path": relative, "about": None, "parsed": False, "string": None}
    about = (ast.get_docstring(tree) or "").strip() or None
    return {"path": relative, "about": about, "parsed": True, "string": _string_kind(tree)}


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", type=Path, default=Path.cwd())
    parser.add_argument("entry", nargs="?")
    args = parser.parse_args(argv)
    try:
        result = read(args.project, args.entry)
    except (OSError, ValueError, tomllib.TOMLDecodeError):
        result = None
    print(json.dumps(result))


if __name__ == "__main__":
    main()
