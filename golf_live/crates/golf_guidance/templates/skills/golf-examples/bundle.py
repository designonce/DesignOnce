# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check a Golf bundle against a transfer exported by the native CLI."""

import base64
import binascii
from dataclasses import dataclass
import hashlib
from importlib.machinery import PathFinder
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tempfile

MAX_FILE_BYTES = 16 * 1024 * 1024
WARN_FILE_BYTES = 12 * 1024 * 1024


@dataclass(frozen=True)
class Bundle:
    root: Path
    fingerprint: str
    model: str
    model_size: int
    transfer_size: int
    parts: tuple[str, ...]
    files: tuple[str, ...]
    manifest: dict


def _inside(root: Path, value: Path, label: str) -> Path:
    resolved = value.resolve()
    if not resolved.is_relative_to(root.resolve()):
        raise ValueError(f"Unsafe {label} path: {value}")
    return resolved


def _relative_name(name: str) -> tuple[str, ...]:
    if not isinstance(name, str) or not name or "\\" in name:
        raise ValueError(f"Unsafe bundle path: {name!r}")
    parts = PurePosixPath(name).parts
    if any(part in {".", "..", ""} for part in name.split("/")) or not parts or name.startswith("/"):
        raise ValueError(f"Unsafe bundle path: {name!r}")
    return parts


def _relative_file(root: Path, name: str) -> Path:
    path = _inside(root, root.joinpath(*_relative_name(name)), "bundle")
    if not path.is_file():
        raise ValueError(f"Missing bundle file: {name}")
    return path


def exported_transfer(model_folder: Path) -> tuple[str, str]:
    # Match the child interpreter's safe path, including user-site installs.
    search = sys.path if sys.flags.safe_path else sys.path[1:]
    package = PathFinder.find_spec("design_once", search)
    locations = package.submodule_search_locations if package else None
    command = (
        [sys.executable, "-P", "-m", "design_once"]
        if locations and PathFinder.find_spec("design_once.__main__", locations)
        else ["golf"]
    )
    with tempfile.TemporaryDirectory() as folder:
        target = Path(folder) / "model.golf-transfer"
        try:
            result = subprocess.run(
                [*command, "export", "transfer", "--model", str(model_folder), "--out", str(target)],
                capture_output=True,
                text=True,
                check=True,
            )
        except FileNotFoundError as error:
            raise ValueError("Golf is required on PATH to check the bundled transfer") from error
        except subprocess.CalledProcessError as error:
            raise ValueError(
                f"Cannot check the bundled transfer against the saved model. {error.stderr.strip()}"
            ) from error
        reply = json.loads(result.stdout)
        if not isinstance(reply, dict) or not isinstance(reply.get("fingerprint"), str):
            raise ValueError("Golf export did not report a model fingerprint")
        with target.open("rb") as transfer:
            return reply["fingerprint"], hashlib.file_digest(transfer, "sha256").hexdigest()


def load_bundle(bundle_path: Path, inputs: dict, model_folder: Path) -> Bundle:
    """Check the bundle and analysis against the same saved model."""
    root = bundle_path.resolve()
    if bundle_path.is_symlink() or not root.is_dir():
        raise ValueError("Bundle path must be a directory, not a symlink")
    descriptor = json.loads(_relative_file(root, "bundle.json").read_bytes())
    if (
        not isinstance(descriptor, dict)
        or descriptor.get("schema") != 2
        or type(descriptor.get("transfer_version")) is not int
        or descriptor["transfer_version"] != 14
    ):
        raise ValueError("Unsupported bundle schema or transfer version")
    selected = descriptor.get("model")
    if not isinstance(selected, dict):
        raise ValueError("Missing saved model in bundle")
    fingerprint = selected.get("fingerprint")
    source_folder = model_folder.resolve()
    manifest = json.loads(_relative_file(source_folder, "manifest.json").read_bytes())
    if (
        not isinstance(fingerprint, str)
        or not re.fullmatch(r"[0-9a-f]{64}", fingerprint)
        or manifest.get("schema") != 3
        or manifest.get("fingerprint") != fingerprint
        or inputs != {"model": fingerprint}
    ):
        raise ValueError("Analysis, bundle and saved model fingerprints must match")
    parts = selected.get("parts")
    if not isinstance(parts, list) or any(not isinstance(part, str) or not part for part in parts):
        raise ValueError("Invalid bundle parts")
    expected_hash = selected.get("sha256")
    if not isinstance(expected_hash, str) or not re.fullmatch(r"[0-9a-f]{64}", expected_hash):
        raise ValueError("Invalid bundle hash")
    model = selected.get("path")
    model_file = _relative_file(root, model)
    if manifest.get("payloads") != {"python": fingerprint}:
        raise ValueError("Invalid saved model manifest")
    _relative_file(source_folder, f"payloads/{fingerprint}.pickle")
    if model_file.stat().st_size > MAX_FILE_BYTES:
        raise ValueError("The transfer text is over the 16 MiB host file limit")
    text = model_file.read_bytes()
    if len(text) > WARN_FILE_BYTES:
        print(f"warning: transfer text is near the 16 MiB file limit ({len(text) // 2**20} MiB)", file=sys.stderr)
    try:
        decoded = base64.b64decode(text, validate=True)
    except (binascii.Error, ValueError) as error:
        raise ValueError(f"Invalid bundle base64: {error}") from error
    if base64.b64encode(decoded) != text or hashlib.sha256(decoded).hexdigest() != expected_hash:
        raise ValueError("Bundle model hash or base64 text does not match the descriptor")
    names = tuple(
        line.strip()
        for line in Path(__file__).with_name("runtime-files.txt").read_text().splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    )
    wasm = descriptor.get("wasm", "both")
    if wasm not in {"both", "binary", "base64"}:
        raise ValueError(f"Invalid bundle wasm choice: {wasm!r}")
    runtime = descriptor.get("runtime", {"mode": "bundled"})
    if not isinstance(runtime, dict) or runtime.get("mode") not in {"bundled", "npm"}:
        raise ValueError("Invalid bundle runtime")
    if runtime["mode"] == "npm":
        version = runtime.get("version")
        number = r"(?:0|[1-9][0-9]*)"
        if not isinstance(version, str) or not re.fullmatch(
            rf"{number}\.{number}\.{number}(?:-dev\.{number})?", version
        ):
            raise ValueError("Invalid exact npm runtime version")
        base = "https://cdn.jsdelivr.net/npm/@design-once"
        if (
            runtime.get("cinema_url") != f"{base}/cinema-js@{version}/cinema.js"
            or runtime.get("kernel_url") != f"{base}/golf-js@{version}/golf_js.js"
        ):
            raise ValueError("Runtime URLs must match the exact npm version")
        names = ("cinema.js", "golf-feed.js", "golf_js.js")
    omitted = {"binary": "golf_js_wasm.js", "base64": "golf_js_bg.wasm"}.get(wasm)
    files = (model, *(name for name in names if name != omitted))
    for name in files:
        _relative_file(root, name)
    source_fingerprint, source_hash = exported_transfer(source_folder)
    if source_fingerprint != fingerprint:
        raise ValueError("The saved model fingerprint changed during the check")
    if source_hash != expected_hash:
        raise ValueError("The bundled transfer differs from the saved model. Run golf bundle again.")
    return Bundle(
        root=root,
        fingerprint=fingerprint,
        model=model,
        model_size=len(text),
        transfer_size=len(decoded),
        parts=tuple(parts),
        files=files,
        manifest=descriptor,
    )
