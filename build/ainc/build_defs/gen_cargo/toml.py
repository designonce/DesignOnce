#!/usr/bin/env python3

# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import argparse
import io
import json
from os.path import relpath
import re
from pathlib import Path
from typing import NamedTuple, List, Optional
import subprocess

# For crates in the open-source code (see --open-source).
open_source_copyright = """# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
"""

# For private crates (without --open-source). The public repo has none.
copyright = open_source_copyright


class BinaryTarget(NamedTuple):
    name: str
    path: str

    def __str__(self) -> str:
        return f"""
[[bin]]
name = "{self.name}"
path = "{self.path}"
"""


class BenchTarget(NamedTuple):
    name: str

    def __str__(self) -> str:
        # NOTE: buck2 does not have rules to build with rustc's default bench harness. So all will be harness = false.
        return f"""
[[bench]]
harness = false
name = "{self.name}"
"""


class Dep:
    name: Optional[str]
    label: str

    def __init__(self, dep: str):
        if "=" in dep:
            name, _, label = dep.partition("=")
            self.name = name
            self.label = label
        else:
            self.name = None
            self.label = dep

    def is_named(self) -> bool:
        return self.name is not None

    def cargo_name(self) -> str:
        if self.name:
            return self.name
        return self.buck_name()

    def buck_name(self) -> str:
        return self.label.partition(":")[2]

    def __str__(self) -> str:
        maybe_name = f"{self.name}=" if self.name else ""
        return f"{maybe_name}{self.label}"


def parse_os_dep_features(odfs: list[str]) -> dict[str, dict[str, list[str]]]:
    output = {}
    for odf in odfs:
        os, _, dfs = odf.partition("->")
        dfs2 = {}
        for df in dfs.split(";"):
            dep, _, feats = df.partition("=")
            feats = feats.split(",")
            dfs2[dep] = list(filter(lambda f: f != "", feats))
        output[os] = dfs2
    return output


class Args(NamedTuple):
    name: str
    edition: str
    description: Optional[str]
    authors: List[str]
    features: List[str]
    bin: List[str]
    bench: List[str]
    deps: List[Dep]
    no_default_features_deps: List[str]
    dep_features: dict[str, list[str]]
    test_deps: List[Dep]
    test_dep_features: dict[str, list[str]]
    build_deps: List[Dep]
    proc_macro: bool
    publish: bool
    readme: Optional[str]
    homepage: Optional[str]
    documentation: Optional[str]
    keywords: List[str]
    categories: List[str]
    include: List[str]
    feature_docs: dict[str, str]
    crate_type: List[str]
    os_dep_features: dict[str, dict[str, list[str]]]
    output: Path
    open_source: bool
    oss_repo: bool
    version: Optional[str]
    license: Optional[str]
    repository: Optional[str]
    taplo: str
    taplo_config: Path
    cell: str
    package: str

    def split_bins(self) -> List[BinaryTarget]:
        return [BinaryTarget(*bin.split(":", 1)) for bin in self.bin]

    def benches(self) -> List[BenchTarget]:
        return [BenchTarget(name=b) for b in self.bench]

    def split_features(self) -> dict[str, list[str]]:
        def splitfeature(feature: str) -> tuple[str, list[str]]:
            a, _, b = feature.partition("=")
            return (a, b.split(",") if b else [])

        return {k: v for k, v in map(splitfeature, self.features) if not k.startswith("dep:")}

    @staticmethod
    def parse() -> "Args":
        parser = argparse.ArgumentParser(
            prog="generate_cargo", description="Generate a Cargo.toml file from rust_library parameters."
        )
        parser.add_argument("--name", type=str, required=True)
        parser.add_argument("--edition", type=str, required=False, default="2024")
        parser.add_argument("--authors", type=str, nargs="*", required=False, default=[])
        parser.add_argument(
            "--features",
            type=str,
            nargs="*",
            default=[],
            help="These will all be enabled by default. --features one two three ...",
        )
        parser.add_argument("--deps", type=str, nargs="*", default=[])
        parser.add_argument("--no_default_features_deps", type=str, nargs="*", default=[])
        parser.add_argument("--dep_features", type=str, nargs="*", default=[])
        parser.add_argument(
            "--bin",
            type=str,
            nargs="*",
            default=[],
            help="Extra binaries (src/main.rs is implicit); --bin name:path/to/bin.rs other:other.rs ...",
        )
        parser.add_argument(
            "--bench",
            type=str,
            nargs="*",
            default=[],
            help="Bench binaries (buck2 can't build harness = true, so all are explicit); --bench name name2 name3 ...",
        )
        parser.add_argument("--test_deps", type=str, nargs="*", default=[])
        parser.add_argument("--test_dep_features", type=str, nargs="*", default=[])
        parser.add_argument("--build_deps", type=str, nargs="*", default=[])
        parser.add_argument("--proc_macro", action="store_true")
        parser.add_argument("--crate_type", type=str, nargs="*", default=[])
        parser.add_argument("--os_dep_features", type=str, nargs="*", default=[])
        parser.add_argument("--description", type=str, default=None)
        parser.add_argument("--output", type=Path, required=True, help="Output file for the Cargo.toml.")
        parser.add_argument("--cell", type=str, default="root", help="The cell of the crate's BUCK package.")
        parser.add_argument(
            "--package",
            type=str,
            default="",
            help="The crate's BUCK package, the folder of its Cargo.toml: dev-dependency paths start there.",
        )
        parser.add_argument("--taplo", required=True)
        parser.add_argument("--taplo-config", type=Path, required=True)
        parser.add_argument(
            "--version",
            type=str,
            default=None,
            help="The crate's own version. Without it, the crate takes [workspace.package]'s version.",
        )
        parser.add_argument(
            "--publish",
            action="store_true",
            help="The crate may be published to crates.io. Without it, the manifest says publish = false.",
        )
        parser.add_argument("--readme", type=str, default=None)
        parser.add_argument("--homepage", type=str, default=None)
        parser.add_argument("--documentation", type=str, default=None)
        parser.add_argument("--keywords", type=str, nargs="*", default=[])
        parser.add_argument("--categories", type=str, nargs="*", default=[])
        parser.add_argument(
            "--include",
            type=str,
            nargs="*",
            default=[],
            help="The files the published package holds (Cargo's include); written for published crates only.",
        )
        parser.add_argument(
            "--feature_docs",
            type=str,
            nargs="*",
            default=[],
            help="name=text: the text is written as a `## ` comment above the feature, for document-features.",
        )
        parser.add_argument(
            "--oss-repo",
            dest="oss_repo",
            action="store_true",
            help="The root cell is the open-source code (the public repo): write root// labels as oss//.",
        )
        parser.add_argument("--license", type=str, default=None)
        parser.add_argument("--repository", type=str, default=None)
        parser.add_argument(
            "--open-source",
            dest="open_source",
            action="store_true",
            help="Write the open-source header instead of the private one.",
        )
        p = parser.parse_args()
        p.os_dep_features = parse_os_dep_features(p.os_dep_features)
        p.deps = [Dep(d) for d in p.deps]

        def parse_dep_features(flag: str, items: list[str]) -> dict[str, list[str]]:
            parsed = [item.partition("=") for item in items]
            if any(not name or not separator or not all(features.split(",")) for name, separator, features in parsed):
                parser.error(f"{flag} must contain name=feature[,feature...]")
            if len({name for name, _, _ in parsed}) != len(parsed):
                parser.error(f"duplicate {flag} entry")
            return {name: features.split(",") for name, _, features in parsed}

        p.dep_features = parse_dep_features("dep_features", p.dep_features)
        p.test_dep_features = parse_dep_features("test_dep_features", p.test_dep_features)
        p.test_deps = [Dep(d) for d in p.test_deps]
        p.build_deps = [Dep(d) for d in p.build_deps]
        feature_docs = [item.partition("=") for item in p.feature_docs]
        if any(not name or not separator or not text.strip() for name, separator, text in feature_docs):
            parser.error("feature_docs must contain name=text")
        p.feature_docs = {name: text for name, _, text in feature_docs}
        args = Args(**vars(p))
        features = args.split_features()
        unknown = set(args.feature_docs) - features.keys()
        if unknown:
            parser.error(f"feature_docs not in features: {sorted(unknown)}")
        if args.publish:
            undocumented = [name for name in features if name != "default" and name not in args.feature_docs]
            if undocumented:
                parser.error(f"a published crate documents each feature; no feature_docs for {undocumented}")
        if len(args.keywords) > 5 or any(not KEYWORD.fullmatch(k) for k in args.keywords):
            parser.error(
                f"crates.io takes at most 5 keywords of 1 to 20 ASCII letters, digits, - or _: {args.keywords}"
            )
        if len(args.categories) > 5:
            parser.error(f"crates.io takes at most 5 categories: {args.categories}")
        unknown = [c for c in args.categories if c not in CATEGORY_SLUGS]
        if unknown:
            parser.error(f"not crates.io category slugs: {unknown}")
        dep_names = {dep.cargo_name() for dep in args.deps} | {
            Dep(label).cargo_name() for dfs in args.os_dep_features.values() for label in dfs
        }
        unknown = set(args.no_default_features_deps) - dep_names
        if unknown:
            parser.error(f"no_default_features_deps not in deps: {sorted(unknown)}")
        unknown = set(args.dep_features) - dep_names
        if unknown:
            parser.error(f"dep_features not in deps: {sorted(unknown)}")
        unknown = set(args.test_dep_features) - {dep.cargo_name() for dep in args.test_deps}
        if unknown:
            parser.error(f"test_dep_features not in test_deps: {sorted(unknown)}")
        return args


# A crates.io keyword: up to 20 characters, starting with a letter.
KEYWORD = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,19}")

# The category slugs crates.io accepts, from https://crates.io/api/v1/category_slugs (fetched 2026-12-10).
# crates.io only warns about an unknown slug and drops it, so gen_cargo checks them here.
CATEGORY_SLUGS = frozenset(
    [
        "accessibility",
        "aerospace",
        "aerospace::drones",
        "aerospace::protocols",
        "aerospace::simulation",
        "aerospace::space-protocols",
        "aerospace::unmanned-aerial-vehicles",
        "algorithms",
        "api-bindings",
        "artificial-intelligence",
        "asynchronous",
        "authentication",
        "automotive",
        "caching",
        "command-line-interface",
        "command-line-utilities",
        "compilers",
        "compression",
        "computer-vision",
        "concurrency",
        "config",
        "cryptography",
        "cryptography::cryptocurrencies",
        "data-structures",
        "database",
        "database-implementations",
        "date-and-time",
        "development-tools",
        "development-tools::build-utils",
        "development-tools::cargo-plugins",
        "development-tools::debugging",
        "development-tools::ffi",
        "development-tools::procedural-macro-helpers",
        "development-tools::profiling",
        "development-tools::testing",
        "email",
        "embedded",
        "emulators",
        "encoding",
        "external-ffi-bindings",
        "filesystem",
        "finance",
        "game-development",
        "game-engines",
        "games",
        "graphics",
        "gui",
        "hardware-support",
        "internationalization",
        "localization",
        "mathematics",
        "memory-management",
        "multimedia",
        "multimedia::audio",
        "multimedia::encoding",
        "multimedia::images",
        "multimedia::video",
        "network-programming",
        "no-std",
        "no-std::no-alloc",
        "os",
        "os::android-apis",
        "os::freebsd-apis",
        "os::linux-apis",
        "os::macos-apis",
        "os::unix-apis",
        "os::windows-apis",
        "parser-implementations",
        "parsing",
        "rendering",
        "rendering::data-formats",
        "rendering::engine",
        "rendering::graphics-api",
        "rust-patterns",
        "science",
        "science::bioinformatics",
        "science::bioinformatics::genomics",
        "science::bioinformatics::proteomics",
        "science::bioinformatics::sequence-analysis",
        "science::computational-biology",
        "science::computational-biology::structural-modeling",
        "science::computational-biology::systems-biology",
        "science::computational-chemistry",
        "science::computational-chemistry::cheminformatics",
        "science::computational-chemistry::electronic-structure",
        "science::computational-chemistry::molecular-simulation",
        "science::geo",
        "science::materials",
        "science::neuroscience",
        "science::quantum-computing",
        "science::robotics",
        "security",
        "simulation",
        "template-engine",
        "text-editors",
        "text-processing",
        "value-formatting",
        "virtualization",
        "visualization",
        "wasm",
        "web-programming",
        "web-programming::http-client",
        "web-programming::http-server",
        "web-programming::websocket",
    ]
)


def toml_string(value: str) -> str:
    """A TOML basic string. JSON's escapes are valid in TOML."""
    return json.dumps(value, ensure_ascii=False)


def toml_strings(values: list[str]) -> str:
    return "[" + ", ".join(toml_string(v) for v in values) + "]"


def normalise_label(label: str, oss_repo: bool) -> str:
    """root// as //, or as oss// in the public repo, so a label is written the same in both repos."""
    if label.startswith("root//"):
        return ("oss" if oss_repo else "") + label.removeprefix("root")
    return label


def label_cell_and_package(label: str, oss_repo: bool) -> tuple[str, str]:
    cell, _, rest = normalise_label(label, oss_repo).partition("//")
    return cell, rest.partition(":")[0]


def dev_dependency_path(args: Args, dep: Dep) -> str:
    """The path from this crate's folder to the folder of `dep`, a crate in this workspace. Each
    crate's Cargo.toml is in its BUCK package's folder."""
    own_cell, own_package = label_cell_and_package(f"{args.cell}//{args.package}", args.oss_repo)
    dep_cell, dep_package = label_cell_and_package(dep.label, args.oss_repo)
    if dep_cell != own_cell:
        raise ValueError(f"{dep.label}: a test dependency must be in this crate's cell, {own_cell or 'root'}")
    return relpath(dep_package or ".", own_package or ".")


def hack_comment_version(dep: Dep, oss_repo: bool) -> tuple[str, str, str]:
    norm = normalise_label(dep.label, oss_repo)

    version = "workspace = true"
    comment = "" if norm.startswith("third_party//") else f"# {norm}\n"

    package = ""
    # XXX: Cargo actually doesn't even support renaming workspace dependencies.
    # The best you can do is rename them in [workspace.dependencies] in the root Cargo.toml.
    # https://github.com/rust-lang/cargo/issues/12546
    #
    # if dep.is_named():
    #     package = f', package = "{dep.buck_name()}"'

    return comment, version, package


def format_dep(
    args: Args,
    dep: Dep,
    dev: bool,
    dep_features: dict[str, list[str]],
    extra_features: list[str] = [],
    path_only: bool = False,
) -> str:
    """One dependency line. `extra_features` are added to the dependency's `dep_features`; a target
    table passes the features its `os_deps` entry names. With `path_only`, a crate of this
    workspace is named by its path alone, without the version [workspace.dependencies] gives it."""
    cargo_name = dep.cargo_name()

    optional = not dev and any([(f"dep:{cargo_name}" in v) for v in args.split_features().values()])
    optional = ", optional = true" if optional else ""
    no_default = ", default-features = false" if not dev and cargo_name in args.no_default_features_deps else ""
    features = list(dict.fromkeys(dep_features.get(cargo_name, []) + extra_features))
    forwarded = f", features = {json.dumps(features)}" if features else ""

    comment, version, package = hack_comment_version(dep, args.oss_repo)
    if path_only and not dep.label.startswith("third_party//"):
        version = f"path = {toml_string(dev_dependency_path(args, dep))}"
    return f"{comment}{cargo_name} = {{ {version}{package}{optional}{no_default}{forwarded} }}"


def partitioned_dep_list(
    args: Args, deps: list[Dep], dep_features: dict[str, list[str]], dev=False, path_only=False
) -> str:
    third = [dep for dep in deps if dep.label.startswith("third_party//")]
    local = [dep for dep in deps if not dep.label.startswith("third_party//")]

    newline = "\n"
    third = (
        f"""
# Third party
{newline.join([format_dep(args, dep, dev, dep_features) for dep in third])}
"""
        if third
        else ""
    )

    local = (
        f"""
# This repo
{newline.join([format_dep(args, dep, dev, dep_features, path_only=path_only) for dep in local])}
"""
        if local
        else ""
    )

    return f"""{third}{local}"""


NEWLINE = "\n"


# The cfg of each `os_deps` key. `wasm` and `not_wasm` match Buck's `config//cpu:wasm32`.
OS_CFGS = {
    "not_wasm": 'not(target_arch = "wasm32")',
    "wasm": 'target_arch = "wasm32"',
    "macos": 'target_os = "macos"',
    "linux": 'target_os = "linux"',
    "windows": 'target_os = "windows"',
}


def render_os_dep_features(args: Args, odfs: dict[str, dict[str, list[str]]]) -> str:
    """The `[target.'cfg(...)'.dependencies]` tables. Each dependency is written only in its target
    table, with the same optional, default-features and feature settings as in `[dependencies]`."""
    output = ""
    for os, dfs in odfs.items():
        cfg = OS_CFGS.get(os)
        if cfg is None:
            raise Exception(f"Unknown os name {os}")
        deps = [format_dep(args, Dep(label), False, args.dep_features, fs) for label, fs in dfs.items()]
        output += f"""
[target.'cfg({cfg})'.dependencies]
{NEWLINE.join(deps)}
"""
    return output


def generate_cargo_toml(args: Args, output):
    newline = "\n"

    def format_feature(feature: str, values: list[str]) -> str:
        requires = ", ".join([f'"{z}"' for z in values])
        doc = args.feature_docs.get(feature)
        doc = "".join(f"## {line}".rstrip() + "\n" for line in doc.splitlines()) if doc else ""
        return f"{doc}{feature} = [{requires}]"

    # Sorted, as taplo would sort them: taplo leaves a comment where it was when it moves a key, and
    # each feature's doc comment must stay above it.
    each_feat = [
        format_feature(k, v) for k, v in sorted(args.split_features().items()) if not (k == "default" and not v)
    ]
    features = (
        f"""
[features]
{newline.join(each_feat)}
"""
        if each_feat
        else ""
    )

    dependencies = (
        f"""
[dependencies]{partitioned_dep_list(args, args.deps, args.dep_features)}"""
        if args.deps
        else ""
    )

    # A dev-dependency on a crate of this workspace has a path and no version, so `cargo publish`
    # drops it from the published manifest. With a version, crates.io would need that crate published
    # first, and a test of golf_core that uses golf_ops (which depends on golf_core) could never be.
    dev_dependencies = (
        f"""
[dev-dependencies]{partitioned_dep_list(args, args.test_deps, args.test_dep_features, dev=True, path_only=True)}
"""
        if args.test_deps
        else ""
    )

    build_dependencies = (
        f"""
[build-dependencies]{partitioned_dep_list(args, args.build_deps, {}, dev=True)}
"""
        if args.build_deps
        else ""
    )

    proc_macro = "proc-macro = true\n" if args.proc_macro else ""
    ctype = lambda ct: f'"{ct}"'
    ctypes = lambda cts: ", ".join([ctype(ct) for ct in cts])
    crate_type = f"crate-type = [{ctypes(args.crate_type)}]\n" if args.crate_type else ""
    lib = (
        f"""
[lib]
{proc_macro}{crate_type}"""
        if args.proc_macro or args.crate_type
        else ""
    )

    bins = "\n".join([str(bin) for bin in args.split_bins()])
    benches = "\n".join([str(bench) for bench in args.benches()])

    def field(key: str, value: Optional[str]) -> str:
        return f"{key} = {toml_string(value)}\n" if value else ""

    def list_field(key: str, values: list[str]) -> str:
        return f"{key} = {toml_strings(values)}\n" if values else ""

    version = field("version", args.version) if args.version else "version.workspace = true\n"
    publish_fields = (
        list_field("categories", args.categories)
        + field("documentation", args.documentation)
        + field("homepage", args.homepage)
        + list_field("include", args.include)
        + list_field("keywords", args.keywords)
        + field("readme", args.readme)
        if args.publish
        else "publish = false\n"
    )
    package_fields = (
        list_field("authors", args.authors)
        + field("description", args.description)
        + field("edition", args.edition)
        + field("license", args.license)
        + field("name", args.name)
        + field("repository", args.repository)
        + "rust-version.workspace = true\n"
        + version
        + publish_fields
    )
    docs_rs = (
        """
[package.metadata.docs.rs]
all-features = true
"""
        if args.publish and args.split_features().keys() - {"default"}
        else ""
    )
    package = f"""
[package]
{package_fields}{docs_rs}
[package.metadata.buckify_crate]
cargo_autogenerated = true
ignore = true

[lints.rust]
unexpected_cfgs = {{ level = "warn", check-cfg = ['cfg(buck_build)'] }}
"""

    odf = render_os_dep_features(args, args.os_dep_features)

    header = open_source_copyright
    if not args.open_source:
        header = copyright
    cargo_toml_content = (
        f"""{header}{package}{lib}{features}{bins}{benches}{dependencies}{dev_dependencies}{build_dependencies}{odf}"""
    )

    # Each section starts with a blank line; one that follows a section ending in one would add a
    # second.
    output.write(re.sub(r"\n{3,}", "\n\n", cargo_toml_content))


def main():
    args = Args.parse()
    content = io.StringIO()
    generate_cargo_toml(args, content)
    with open(args.output, "w" if args.output.is_relative_to("/dev") else "w+") as output:
        subprocess.run(
            [args.taplo, "format", "--config", str(args.taplo_config), "-"],
            input=content.getvalue(),
            stdout=output,
            encoding="utf-8",
            check=True,
        )


if __name__ == "__main__":
    main()
