# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Stage the two npm packages from Cinema's optimized shipping distribution."""

import argparse
import json
from pathlib import Path
import shutil

from npm_version import codex_version

PUBLIC_REPO = "https://github.com/designonce/DesignOnce"


def expected_repository(package: str) -> dict[str, str]:
    """The package's sources in the public repository, which both repositories publish as."""
    directory = "bindings/wasm/golf_js" if package == "golf-js" else "cinema_js"
    return {"type": "git", "url": f"git+{PUBLIC_REPO}.git", "directory": directory}


KERNEL = ("golf_js.js", "golf_js_bg.wasm", "golf_js_wasm.js")
VIEWER = ("cinema.js", "worker.js")
LICENSES = ("LICENSE-golf-MIT.txt", "LICENSE-golf-APACHE.txt")
THREE_LICENSE = "LICENSE-three.txt"
# The licences of the third-party crates in golf_js_bg.wasm.
KERNEL_NOTICES = "THIRD_PARTY_LICENSES.txt"


def package_files(package: str) -> tuple[str, ...]:
    """The files `package` takes from the shipping distribution."""
    if package == "golf-js":
        return (*KERNEL, *LICENSES, KERNEL_NOTICES)
    return (*VIEWER, *LICENSES, THREE_LICENSE)


def stage(shipping: Path, out: Path, version: str, types_dir: Path | None = None) -> None:
    npm_version = codex_version(version)
    if npm_version != version and not npm_version.startswith(version.split(".dev")[0] + "-dev."):
        raise ValueError("npm supports only final and beta versions")
    if out.exists():
        if any(out.iterdir()):
            raise ValueError(f"output directory is not empty: {out}")
    else:
        out.mkdir(parents=True)
    available = {p.name for p in shipping.iterdir()}
    expected = set(package_files("golf-js") + package_files("cinema-js"))
    # Future shipping outputs must be reviewed rather than silently excluded.
    if available != expected:
        raise ValueError(f"shipping_dist files differ: missing {expected - available}; extra {available - expected}")
    for package, runtime, entry, description in (
        ("golf-js", KERNEL, "golf_js.js", "Golf's browser WebAssembly kernel"),
        ("cinema-js", VIEWER, "cinema.js", "Cinema JS browser viewer for Golf models"),
    ):
        directory = out / package
        directory.mkdir()
        files = package_files(package)
        for name in files:
            if not (shipping / name).is_file() or (shipping / name).is_symlink():
                raise ValueError(f"invalid shipping file: {name}")
            shutil.copyfile(shipping / name, directory / name)
        types = (
            "golf_js.d.ts" if package == "golf-js" and types_dir and (types_dir / "golf_js.d.ts").is_file() else None
        )
        if types:
            shutil.copyfile(types_dir / types, directory / types)
        manifest = {
            "name": f"@design-once/{package}",
            "version": npm_version,
            "description": description,
            "license": "MIT OR Apache-2.0",
            "repository": expected_repository(package),
            "homepage": PUBLIC_REPO,
            "type": "module",
            "exports": {
                ".": {"import": f"./{entry}", **({"types": f"./{types}"} if types else {})},
                **{f"./{name}": f"./{name}" for name in runtime},
            },
            "module": f"./{entry}",
            "main": f"./{entry}",
            "jsdelivr": f"./{entry}",
            "unpkg": f"./{entry}",
            **({"types": f"./{types}"} if types else {}),
            "files": sorted([*files, *([types] if types else []), "README.md"]),
            # Public trusted publishing automatically adds provenance; hotel remains private.
            "publishConfig": {"access": "public"},
        }
        (directory / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        url = f"https://cdn.jsdelivr.net/npm/@design-once/{package}@{npm_version}/{entry}"
        (directory / "README.md").write_text(
            f"# @design-once/{package}\n\n{description}.\n\n"
            f"## CDN\n\nLoad cinema.js from jsDelivr at an exact version:\n\n```js\n"
            f"import {{ createViewer }} from '{url}';\n```\n\n"
            f"The kernel comes from @design-once/golf-js@{npm_version}, the same exact version. "
            "Automatic matching requires the cinema.js URL path to contain "
            f"`@design-once/cinema-js@{npm_version}/`; otherwise the kernel is sought beside cinema.js. "
            "For a mirror or another kernel host, set "
            f"`assets: {{ kernelBaseUrl: 'https://cdn.jsdelivr.net/npm/@design-once/golf-js@{npm_version}/' }}` "
            "when creating the viewer. That directory must contain golf_js.js, golf_js_bg.wasm, "
            "and golf_js_wasm.js. Relative kernelBaseUrl values resolve against the cinema.js module "
            "URL, not the page URL; for a page-relative path, resolve it first with "
            "`new URL('./kernel/', document.baseURI).href`. The base64 module is used when binary "
            "WASM fetch is blocked. "
            "TypeScript types are not shipped yet.\n"
            if package == "cinema-js"
            else f"# @design-once/{package}\n\n{description}.\n\n"
            f"## CDN\n\nImport the exact version in a browser module:\n\n```js\nimport init from '{url}';\n```\n\n"
            f"Use the same exact version ({npm_version}) as @design-once/cinema-js. "
            "Initialize the kernel before using its exports; golf_js_bg.wasm and golf_js_wasm.js "
            "are available beside this module. TypeScript types are not guaranteed to be shipped yet.\n"
        )
    print(f"Staged @design-once/golf-js and @design-once/cinema-js {npm_version} in {out}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--shipping", type=Path, required=True)
    parser.add_argument("--types-dir", type=Path, help="optimized golf_shipping wasm-bindgen output")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--version", required=True, help="golf_live.version (PEP 440)")
    args = parser.parse_args()
    stage(args.shipping, args.out, args.version, args.types_dir)
    from check_npm import check

    check(args.out, pack=False)  # Build actions must not rely on npm being installed on the executor.


if __name__ == "__main__":
    main()
