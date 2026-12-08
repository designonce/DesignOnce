# Copyright (C) 2025 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs `xwin splat` with both VS manifests supplied, so it downloads only
payloads whose sha256 the package manifest lists."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys


def flatten_winsysroot(root: Path, version: str) -> None:
    versions = list((root / "VC/Tools/MSVC").iterdir())
    if len(versions) != 1:
        raise ValueError(f"Expected one MSVC version in the xwin layout, found {len(versions)}")
    [crt] = versions
    crt.rename(root / "crt")
    sdk = root / "sdk"
    sdk.mkdir()
    for kind in ("Include", "Lib"):
        directory = sdk / kind.lower()
        (root / "Windows Kits/10" / kind / version).rename(directory)
        children = list(directory.iterdir())
        alias = directory / version
        alias.mkdir()
        for child in children:
            (alias / child.name).symlink_to(Path("..") / child.name)
        (sdk / kind).symlink_to(kind.lower())
    gl = sdk / "include/um/gl"
    if gl.is_dir() and not (gl.parent / "GL").exists():
        (gl.parent / "GL").symlink_to("gl")
    shutil.rmtree(root / "VC")
    shutil.rmtree(root / "Windows Kits")


LICENSE_MESSAGE = """\
The Windows cross toolchain downloads the MSVC CRT and the Windows SDK from Microsoft with xwin.
They are under Microsoft's licence terms for the Visual Studio build tools and the Windows SDK,
which xwin names (https://github.com/Jake-Shadle/xwin). To accept those terms, add this to
.buckconfig.local:

[licenses]
accept_msvc_license = true

See build/windows/README.md."""


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--xwin", required=True)
    parser.add_argument("--channel-manifest", required=True)
    parser.add_argument("--package-manifest", required=True)
    parser.add_argument("--package-manifest-listed-sha256", required=True)
    parser.add_argument("--crt-version", required=True)
    parser.add_argument("--sdk-version", required=True)
    parser.add_argument("--ca-bundle", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--accept-msvc-license", action="store_true")
    args = parser.parse_args()
    if not args.accept_msvc_license:
        print(LICENSE_MESSAGE, file=sys.stderr)
        return 1

    cache = os.path.join(os.environ["BUCK_SCRATCH_PATH"], "xwin-cache")
    dl = os.path.join(cache, "dl")
    os.makedirs(dl, exist_ok=True)
    # xwin reads the package manifest from this cache path, by the sha256 the
    # channel manifest lists, without checking the hash of the file.
    shutil.copyfile(
        args.package_manifest,
        os.path.join(dl, f"pkg_manifest_{args.package_manifest_listed_sha256}.vsman"),
    )

    env = dict(os.environ, SSL_CERT_FILE=args.ca_bundle)
    result = subprocess.call(
        [
            args.xwin,
            "--accept-license",
            "--cache-dir",
            cache,
            "--manifest",
            args.channel_manifest,
            "--arch",
            "x86_64",
            "--variant",
            "desktop",
            "--crt-version",
            args.crt_version,
            "--sdk-version",
            args.sdk_version,
            "splat",
            # The default layout creates version -> . loops even with --disable-symlinks.
            # Removing them afterwards is too late for Buck's notify watcher.
            "--use-winsysroot-style",
            "--output",
            args.out,
        ],
        env=env,
    )
    if result == 0:
        flatten_winsysroot(Path(args.out), args.sdk_version)
    return result


if __name__ == "__main__":
    sys.exit(main())
