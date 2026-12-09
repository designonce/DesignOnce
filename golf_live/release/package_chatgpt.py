# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Package a rendered full marketplace plugin for the OpenAI Plugins Directory."""

import argparse
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit
from zipfile import ZIP_DEFLATED, ZipFile


REPO = "https://github.com/designonce/DesignOnce"
PRIVACY_POLICY_URL = f"{REPO}/blob/main/PRIVACY.md"
TERMS_OF_SERVICE_URL = f"{REPO}/blob/main/TERMS.md"
SCHEMA = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json"
ICON = "assets/icon.png"
SOURCE_ICONS = (".claude-plugin/icon.png", ICON)
LICENSES = ("LICENSE-MIT", "LICENSE-APACHE")


def artifact_name(version: str) -> str:
    return f"design-once-chatgpt-{version}.zip"


def read_file(path: Path) -> bytes:
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"{path} must be a regular file")
    return path.read_bytes()


def read_icon(plugin: Path) -> bytes:
    for location in SOURCE_ICONS:
        path = plugin / location
        if path.parent.is_symlink():
            raise ValueError(f"{path.parent} must be a directory, not a link")
        if path.exists() or path.is_symlink():
            return read_file(path)
    raise ValueError(f"{plugin} is missing an icon. Expected {' or '.join(SOURCE_ICONS)}")


def listing(version: str, privacy_policy_url: str, terms_of_service_url: str) -> dict:
    interface = {
        "displayName": "Design Once",
        "developerName": "Design Once",
        "shortDescription": "CAD for mechanical design",
        "longDescription": (
            "Design mechanical parts with golf, an open-source CAD tool. "
            "Create parametric models from Python, inspect and measure STEP files, "
            "and compare part revisions in 3D. The skills run the golf command in your working environment."
        ),
        "category": "Productivity",
        "websiteURL": REPO,
        "supportURL": f"{REPO}/issues",
        "logo": f"./{ICON}",
        "composerIcon": f"./{ICON}",
    }
    for field, url in (("privacyPolicyURL", privacy_policy_url), ("termsOfServiceURL", terms_of_service_url)):
        parts = urlsplit(url)
        if parts.scheme != "https" or not parts.hostname or parts.username is not None or len(url) > 1024:
            raise ValueError(f"{field} must be an HTTPS URL without credentials")
        if any(char.isspace() or ord(char) < 32 for char in url):
            raise ValueError(f"{field} must not contain whitespace or control characters")
        interface[field] = url
    return {
        "$schema": SCHEMA,
        "name": "design-once",
        "version": version,
        "description": "Mechanical CAD modelling, STEP inspection, measurement, and design review with golf.",
        "author": {"name": "Design Once"},
        "homepage": REPO,
        "repository": REPO,
        "license": "MIT OR Apache-2.0",
        "extensions": {
            "com.openai": {
                "interface": interface,
                "review": {
                    "prompts": [
                        "Model a 100 by 60 by 5 mm mounting plate with a hole in each corner.",
                        "Open this STEP file and measure its mounting holes.",
                    ]
                },
            }
        },
    }


def package(
    plugin: Path,
    output_dir: Path,
    privacy_policy_url: str = PRIVACY_POLICY_URL,
    terms_of_service_url: str = TERMS_OF_SERVICE_URL,
) -> Path:
    plugin = plugin.resolve()
    output_dir = output_dir.resolve()
    if output_dir.is_relative_to(plugin):
        raise ValueError("The ZIP output directory must be outside the plugin directory")
    for directory in (".codex-plugin", "skills"):
        path = plugin / directory
        if path.is_symlink() or not path.is_dir():
            raise ValueError(f"{path} must be a directory, not a link")
    manifest = json.loads(read_file(plugin / ".codex-plugin/plugin.json"))
    version = manifest["version"]
    if manifest["name"] != "design-once" or not re.fullmatch(
        r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version
    ):
        raise ValueError("Use a final design-once plugin from the full release")

    marketplace = plugin.parent.parent
    files = {name: read_file(marketplace / name) for name in LICENSES}
    files[ICON] = read_icon(plugin)
    skills = plugin / "skills"
    for path in sorted(skills.rglob("*")):
        if path.is_dir() and not path.is_symlink():
            continue
        files[path.relative_to(plugin).as_posix()] = read_file(path)
    golf = json.loads(files["skills/design-once/golf.json"])
    if golf.get("channel") != "full" or golf.get("version") != version:
        raise ValueError("golf.json must match the full release version")
    if "skills/design-once/SKILL.md" not in files:
        raise ValueError("The plugin is missing its design-once skill")
    manifest = listing(version, privacy_policy_url, terms_of_service_url)
    files["plugin.json"] = (json.dumps(manifest, indent=2) + "\n").encode()

    output_dir.mkdir(parents=True, exist_ok=True)
    output = output_dir / artifact_name(version)
    with TemporaryDirectory(dir=output_dir) as temp:
        draft = Path(temp) / output.name
        with ZipFile(draft, "w", compression=ZIP_DEFLATED) as archive:
            for name, contents in sorted(files.items()):
                archive.writestr(name, contents)
        draft.replace(output)
    return output


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--plugin-dir", type=Path, required=True, help="plugins/design-once in a checkout of plugin/full"
    )
    parser.add_argument("--out-dir", type=Path, required=True, help="Directory for the submission ZIP")
    parser.add_argument("--privacy-policy-url", default=PRIVACY_POLICY_URL, help="Override the project privacy URL")
    parser.add_argument("--terms-of-service-url", default=TERMS_OF_SERVICE_URL, help="Override the project terms URL")
    args = parser.parse_args()
    try:
        output = package(args.plugin_dir, args.out_dir, args.privacy_policy_url, args.terms_of_service_url)
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.exit(1, f"Could not package the ChatGPT plugin: {error}\n")
    print(output)


if __name__ == "__main__":
    main()
