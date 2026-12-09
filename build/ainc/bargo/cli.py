# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from io import TextIOWrapper
import os
import sys
import json
import subprocess
import shutil
import tomllib
from subprocess import PIPE, Popen
from pathlib import Path
from typing import Any, Optional

from buck2.ainc.bargo.fix_deps import run_buck2_check
from buck2.ainc.bargo.fix import cmd_fix
from buck2.ainc.bargo import codemod, buck
from buck2.ainc.bargo.args import Args, EXAMPLES
from buck2.ainc.bargo import tty
from buck2.ainc.bargo.test import cmd_test
from buck2.ainc.bargo import cells
from buck2.ainc.bargo import chores
from buck2.ainc.bargo import lint


def execv(program: str, args, **kwargs):
    prog = shutil.which(program)
    if not prog:
        raise FileNotFoundError(f"Could not find {program}")
    os.execv(prog, [program] + args, **kwargs)


def cmd_fetch(args: Args):
    execv("cargo", ["fetch"] + args.rest)


def cmd_check(args: Args):
    execv("buck2", ["run", "oss//build/ainc/tools:check", "--console=none", "-v0"] + args.rest)


def maybe_run_cargo_fetch(args: Args):
    """
    Maybe == unless --no-fetch is passed.
    Runs cargo fetch with the -q flag, prints tiny messages. Less logspam.
    """
    if args.no_fetch:
        return
    print("Running cargo fetch... ", end="", file=sys.stderr, flush=True)
    root = cells.project_root()
    # the open-source workspace, and the third-party set reindeer reads (the same file in the public
    # repo)
    with open(root / "reindeer.toml", "rb") as f:
        third_party = root / tomllib.load(f)["manifest_path"]
    manifests = list(dict.fromkeys([cells.oss_root() / "Cargo.toml", third_party]))
    # capture stderr
    try:
        for manifest in manifests:
            subprocess.run(["cargo", "fetch", "-q", "--manifest-path", str(manifest)], stderr=PIPE, check=True)
        tty.ok("ok", end="", flush=True)
    except subprocess.CalledProcessError:
        tty.pwarn("failed. Run `cargo fetch` to see what's wrong.", end="", flush=True)
    finally:
        print(file=sys.stderr)


def cmd_ensure(args: Args) -> bool:
    return codemod.ensure(args)


def cmd_add(args: Args) -> bool:
    if args.interactive or not args.deps:
        ideps, success = buck.uquery_targets_add(args)
        if not success:
            print("No targets found", file=sys.stderr)
            return False
        deps = list(set((args.deps or []) + ideps))
    else:
        deps = args.deps
    return codemod.add(args, deps)


def cmd_remove(args: Args):
    if args.interactive or not args.deps:
        ideps, success = buck.uquery_targets_remove(args)
        if not success:
            if args.query:
                print(f"No dependencies matched query '{args.query}'", file=sys.stderr)
            else:
                print("No dependencies found", file=sys.stderr)
            return False
        deps = list(set((args.deps or []) + ideps))
    else:
        deps = args.deps
    if not deps:
        print("No dependencies to remove", file=sys.stderr)
        return False
    for target in deps:
        print(f"Removing {target}", file=sys.stderr)
    return codemod.remove(args, deps)


def check_package(args: Args):
    if not args.cmd == "gen":
        buckfile = (args.package / "BUCK").resolve()
        if not buckfile.is_file():
            print(
                f"Path {args.package} does not contain a BUCK file. Use `-p PACKAGE` to specify another package.",
                file=sys.stderr,
            )
            sys.exit(1)


def cmd_help():
    gum_format = Popen(["gum", "format", "--language", "bash", "-t", "code"], stdin=PIPE)
    assert gum_format.stdin
    with gum_format.stdin as stdin:
        stdin.write(EXAMPLES.encode("utf-8"))
    gum_format.wait()


def add_copyright_headers(files: list[Path]) -> None:
    """Runs the copyright header tool on new files."""
    tool = chores.header_tool()
    if tool:
        subprocess.run([sys.executable, str(tool), *map(str, files)], check=True)
    else:
        tty.pwarn("add_copyright_header.py not found; add copyright headers to the new files yourself.")


def cmd_new(args: Args):
    package = args.package
    package.mkdir(parents=True, exist_ok=False)
    buckfile = package / "BUCK"
    name = args.name or package.name
    (package / "src").mkdir()
    if args.bin:
        with open(package / "src" / "main.rs", "w+") as lib_rs:
            lib_rs.write("""fn main() {
    println!("Hello, world!");
}
""")
    else:
        with open(package / "src" / "lib.rs", "w+") as lib_rs:
            lib_rs.write("""pub fn add(left: u64, right: u64) -> u64 {
    left + right
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }
}
""")
    with open(buckfile, "w+") as output:
        rule = "rust_binary" if args.bin else "rust_library"
        output.write(f"""load("@oss//build/ainc/build_defs:rust_library.bzl", "{rule}")

{rule}(
    name = "{name}",
    srcs = glob(["src/**/*.rs"]),
    features = [],
    deps = [
        # keep sorted
    ],
    test_deps = [],
    examples = [],
    tests = [],
    visibility = ["PUBLIC"],
)
""")

    add_copyright_headers([buckfile, *(package / "src").iterdir()])

    root = cells.project_root()
    rel = package.resolve().relative_to(root)
    target = cells.local_label(f"{cells.package_label(package)}:{name}")
    kind = "binary" if args.bin else "library"
    print(f"Created rust {kind} {target}", file=sys.stderr)
    # Only open-source crates have a Cargo.toml, so only they need a [workspace.dependencies] entry.
    if not args.bin and cells.is_open_source_package(package):
        # In the private repo, the Cargo workspace is oss/.
        oss = not cells.is_public_repo()
        workspace = "oss/Cargo.toml" if oss else "Cargo.toml"
        workspace_rel = rel.relative_to("oss") if oss else rel
        print(f"YOU WILL NEED TO ADD THIS TO {workspace}:", file=sys.stderr)
        print(file=sys.stderr)
        print("    [workspace.dependencies]", file=sys.stderr)
        print("    # ... in the relevant section", file=sys.stderr)
        print(file=sys.stderr)
        print(f'    {name} = {{ path = "{workspace_rel}" }}', file=sys.stderr)
        print(file=sys.stderr)


class GenArgument:
    def __init__(self, package: Path, specific_file: Optional[Path] = None):
        self.package = package
        self.specific_file = specific_file

    def __str__(self) -> str:
        return f"GenArgument({self.package}, specific_file={self.specific_file})"

    def is_nonbuck_file(self) -> bool:
        return self.specific_file is not None and self.specific_file.name != "BUCK"

    # if we were asked to build a specific file, then build that only.
    def should_generate(self, output_path: Path) -> bool:
        if not self.specific_file:
            return True
        return not self.is_nonbuck_file() or output_path.resolve() == self.specific_file.resolve()


class GeneratedFile:
    target: buck.BuckTarget
    to_path: Path
    formatter: Optional[list[str]]

    def __init__(self, target: buck.BuckTarget, to_path: Path, formatter: Optional[list[str]] = None):
        self.target = target
        self.to_path = to_path
        self.formatter = formatter


def _uquery(args: list[str], default) -> tuple[list[str] | dict[str, Any], str]:
    uquery = Popen(
        ["buck2", "uquery", "--console=simple", "-v0", "--json"] + args,
        stdout=PIPE,
        stderr=PIPE,
    )
    assert uquery.stdout and uquery.stderr
    with uquery.stdout as stdout:
        try:
            meta = json.load(stdout)
        except ValueError:
            meta = default
    with uquery.stderr as stderr:
        _stderr = stderr.read().decode("utf-8")
    uquery.wait()
    return meta, _stderr


def main():
    args = Args.parse()

    if args.cmd == "help":
        cmd_help()
        return

    if args.cmd == "fetch":
        cmd_fetch(args)
        return

    if args.cmd == "check":
        cmd_check(args)
        return

    if args.cmd == "lint":
        sys.exit(0 if lint.run(args.rest) else 1)

    if args.cmd == "chores":
        level = chores.Level.CHECK if args.chores_check else chores.Level.FIX if args.chores_fix else chores.Level.SAFE
        sys.exit(0 if chores.run(level) else 1)

    if args.cmd == "fix":
        if args.fix_targets:
            targets = args.fix_targets
        else:
            targets = ["..."]
        cmd_fix(args, targets)
        return

    if args.cmd == "fixdeps":
        if args.fix_targets:
            targets = args.fix_targets
        else:
            targets = ["..."]
        run_buck2_check(targets)
        maybe_run_cargo_fetch(args)
        return

    if args.cmd == "test":
        return cmd_test(args, args.rest)

    if args.cmd != "new" and args.cmd != "gen":
        check_package(args)

    if args.cmd == "ensure":
        cmd_ensure(args)
        maybe_run_cargo_fetch(args)
        return
    elif args.cmd == "add":
        modified = cmd_add(args)
    elif args.cmd == "remove":
        modified = cmd_remove(args)
    elif args.cmd == "new":
        cmd_new(args)
        modified = True
    else:
        modified = True

    if not modified:
        print("No changes made, regenerating Cargo.toml anyway", file=sys.stderr)

    status = 0

    if args.recursive:
        # BUCK files that are not ours, or have no Cargo.toml: the prelude, the third-party sets and
        # the private repo's own Buck code
        root = cells.project_root()
        excludes = [
            cells.cells()[cell].relative_to(root)
            for cell in ["prelude", "third_party", "oss_third_party"]
            if cell in cells.cells() and cells.cells()[cell].is_relative_to(root)
        ] + [p for p in [Path("buck2")] if (root / p).is_dir()]
        gen_packages = args.gen_packages or [Path(".")]
        files = [d for d in gen_packages if d.is_file()]
        dirs = [d for d in gen_packages if d.is_dir()]

        if not dirs:
            gen_files = files
        else:
            any_contains = lambda needle, haystack: next(filter(lambda a: needle.is_relative_to(a.resolve()), haystack))

            def filt(e):
                eabs = args.cell_root / e
                if _ := any_contains(eabs, dirs):
                    return e
                return None

            excludes = filter(lambda x: x, map(filt, excludes))
            excludes = [f"--exclude={excl}" for excl in excludes]
            cmd = (
                [
                    "fd",
                    "-tf",
                    "BUCK",
                    # HACK, we should be able to ignore any BUCK file a separate cell.
                    # maybe we should not use fd, but rather buck2 uquery
                ]
                + excludes
                + dirs
            )
            gen_files = sorted(
                list(
                    set(
                        [
                            Path(target.strip())
                            for target in (Popen(cmd, stdout=PIPE).communicate()[0].decode("utf-8").splitlines())
                        ]
                        + files,
                    )
                )
            )

    else:
        gen_files = args.gen_packages

    if args.gen:
        gen_list: list[GeneratedFile] = []

        packages: list[GenArgument] = []

        for file in gen_files:
            if file.is_file():
                package = file.parent
                while not (package / "BUCK").exists():
                    package = package.parent
                packages.append(GenArgument(package, specific_file=file))
            else:
                package = file
                packages.append(GenArgument(package))

        # keyed by folder relative to the project root, which is how a target's package is found below
        root = cells.project_root()
        packages_dict = {arg.package.resolve().relative_to(root): arg for arg in packages}

        def package_folder(target: buck.BuckTarget) -> Path:
            """A target's package folder, relative to the project root (its package is relative to
            its cell, which may be oss/ or oss/build/ainc/)."""
            return (cells.cells()[target.cell] / target.package).relative_to(root)

        packages_list = [arg.package for arg in packages]

        gen_targets = buck.find_cargo_targets_multi(args, packages_list)

        cargo_targets = {k: v for k, v in gen_targets.items() if v.manifest_path}
        lib_rs_targets = {k: v for k, v in gen_targets.items() if not v.manifest_path}

        for target, meta in cargo_targets.items():
            manifest_path = meta.manifest_path or Path("___wrong_path___")
            gen_arg = packages_dict[package_folder(target)]
            output_path = root / package_folder(target) / manifest_path
            if gen_arg.should_generate(output_path):
                gen_list.append(GeneratedFile(target, output_path, formatter=None))

        for target, meta in lib_rs_targets.items():
            gen_arg = packages_dict[package_folder(target)]
            output_path = root / package_folder(target) / "src" / "lib.rs"
            if gen_arg.should_generate(output_path):
                gen_list.append(GeneratedFile(target, output_path, formatter=["rustfmt", "--edition=2024"]))

        buck2_build_all = Popen(
            [
                "buck2",
                "build",
                "-m",
                "oss//build/ainc/bargo:generating",
                "--verbose=0,full_failed_command",
                "--console=super",
                "--show-full-json-output",
            ]
            + [str(gen.target) for gen in gen_list],
            stdout=PIPE,
            # stderr=PIPE,
        )
        # assert buck2_build_all.stderr
        assert buck2_build_all.stdout

        out: dict[str, str] = json.load(buck2_build_all.stdout)

        # with buck2_build_all.stderr:
        #     stderr = buck2_build_all.stderr.read()
        buck2_build_all.wait()

        if buck2_build_all.returncode != 0:
            status = 1

        to_close: list[TextIOWrapper] = []
        formatters: list[tuple[Popen, Path]] = []
        for gen in gen_list:
            generated = out.get(str(gen.target))
            if not generated:
                status = 1
                continue
            if gen.formatter:
                fmt_in = open(generated)
                fmt_out = open(gen.to_path, "w+")
                to_close.append(fmt_in)
                to_close.append(fmt_out)
                sp = Popen(gen.formatter, stdin=fmt_in, stdout=fmt_out)
                formatters.append((sp, gen.to_path))
            else:
                print(f"Wrote {gen.to_path}", file=sys.stderr)
                shutil.copy2(generated, gen.to_path)

        for fmt, fmt_out in formatters:
            fmt.wait()
            print(f"Wrote {fmt_out}", file=sys.stderr)
            if fmt.returncode != 0:
                tty.pwarn(f"Failed to format {fmt_out}")
                status = 1

        for f in to_close:
            f.close()

    maybe_run_cargo_fetch(args)

    sys.exit(status)


if __name__ == "__main__":
    main()
