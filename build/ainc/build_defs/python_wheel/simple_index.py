# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Render channel-specific simple index pages from current GitHub release assets."""

from dataclasses import dataclass
import hashlib
from html import escape
from html.parser import HTMLParser
import json
import re
import subprocess
import time
import urllib.error
import urllib.request
from urllib.parse import quote, urlsplit

PLATFORMS = ("manylinux_2_34_x86_64", "win_amd64")
VERSION = r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.dev(0|[1-9][0-9]*)"
RENDER_VERSION = r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:\.dev(0|[1-9][0-9]*))?"
WHEEL = re.compile(rf"design_once-({RENDER_VERSION})-cp311-abi3-({'|'.join(PLATFORMS)})\.whl")
SHA256 = re.compile(r"[0-9a-f]{64}")
COMMIT = re.compile(r"[0-9a-f]{40}")
CHANNEL = re.compile(r"beta|branch-[A-Za-z0-9._-]+")
PAGES_ATTEMPTS = 3
DEPLOY_INTERVAL_SECONDS = 15
DEPLOY_TIMEOUT_SECONDS = 600


@dataclass(frozen=True)
class WheelLink:
    filename: str
    url: str
    sha256: str
    requires_python: str


def _version_key(version):
    match = re.fullmatch(RENDER_VERSION, version)
    if not match:
        raise ValueError(f"invalid wheel version: {version}")
    major, minor, patch, dev = match.groups()
    return (int(major), int(minor), int(patch), 0 if dev is not None else 1, int(dev or 0))


def _checked_links(links):
    by_platform = {}
    for link in links:
        match = WHEEL.fullmatch(link.filename)
        if not match or not SHA256.fullmatch(link.sha256) or link.requires_python != ">=3.11":
            raise ValueError(f"invalid wheel link: {link.filename}")
        url = urlsplit(link.url)
        if url.scheme not in ("http", "https") or not url.netloc or "#" in link.url:
            raise ValueError(f"invalid wheel URL: {link.url}")
        key = match.group(1), match.group(6)
        previous = by_platform.get(key)
        if previous and (previous.sha256 != link.sha256 or previous.requires_python != link.requires_python):
            raise ValueError(f"conflicting wheels for {key}")
        if not previous or link.url < previous.url:
            by_platform[key] = link
    return sorted(
        by_platform.values(), key=lambda link: (_version_key(WHEEL.fullmatch(link.filename).group(1)), link.filename)
    )


def render_channel(channel: str, links: list[WheelLink]) -> dict[str, str]:
    """Render only the PEP 503 root and normalized project page for one channel."""
    if not CHANNEL.fullmatch(channel):
        raise ValueError(f"invalid channel: {channel}")
    ordered = _checked_links(links)
    root = '<!DOCTYPE html>\n<html><body><a href="design-once/">design-once</a></body></html>\n'
    items = "".join(
        f'<a href="{escape(link.url, quote=True)}#sha256={link.sha256}" '
        f'data-requires-python="{escape(link.requires_python, quote=True)}">'
        f"{escape(link.filename)}</a>\n"
        for link in ordered
    )
    project = f"<!DOCTYPE html>\n<html><body>\n{items}</body></html>\n"
    return {f"{channel}/simple/index.html": root, f"{channel}/simple/design-once/index.html": project}


class _IndexLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.hrefs = set()

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            self.hrefs.update(value for key, value in attrs if key == "href")


def wait_for_pages(
    index_base: str, channel: str, links: list[WheelLink], sleep=time.sleep, clock=time.monotonic
) -> None:
    """Wait until the public project page serves every new wheel with its hash."""
    if not CHANNEL.fullmatch(channel):
        raise ValueError(f"invalid channel: {channel}")
    expected = {f"{link.url}#sha256={link.sha256}" for link in _checked_links(links)}
    if not expected:
        raise ValueError("no wheels to verify on Pages")
    url = f"{index_base.rstrip('/')}/{channel}/simple/design-once/"
    deadline = clock() + DEPLOY_TIMEOUT_SECONDS
    problem = ""
    while True:
        try:
            with urllib.request.urlopen(url, timeout=30) as response:
                if response.status != 200:
                    raise OSError(f"HTTP {response.status}")
                page = _IndexLinks()
                page.feed(response.read().decode("utf-8"))
            missing = expected - page.hrefs
            if not missing:
                return
            problem = f"missing links: {', '.join(sorted(missing))}"
        except (OSError, UnicodeError) as error:
            problem = f"{error}; missing links: {', '.join(sorted(expected))}"
        remaining = deadline - clock()
        if remaining <= 0:
            break
        sleep(min(DEPLOY_INTERVAL_SECONDS, remaining))
    raise RuntimeError(f"Pages index {url} did not serve the new wheels after {DEPLOY_TIMEOUT_SECONDS}s: {problem}")


def plugin_install_command(index_base, channel, version):
    """Run from the installed plugin's design-once skill directory."""
    if channel == "full":
        _version_key(version)
        return f"uv tool install --force 'design-once=={version}'"
    command = f"python scripts/wheel_cache.py {version} --install"
    if channel == "beta":
        _version_key(version)
        return command
    if not CHANNEL.fullmatch(channel):
        raise ValueError(f"invalid channel: {channel}")
    _version_key(version)
    return f"{command} --index {index_base.rstrip('/')}/{channel}/simple/"


def install_command(index_base: str, channel: str, version: str) -> str:
    if not CHANNEL.fullmatch(channel):
        raise ValueError(f"invalid channel: {channel}")
    _version_key(version)
    return f"uv tool install --force --index-url {index_base.rstrip('/')}/{channel}/simple/ 'design-once=={version}'"


class _GitApiError(RuntimeError):
    def __init__(self, status, message):
        super().__init__(f"GitHub Git Data API: {status}: {message}")
        self.status = status
        self.message = message


def _git_api(repo, path, method="GET", data=None):
    command = ["gh", "api", f"repos/{repo}/{path}".rstrip("/"), "--method", method]
    if data is not None:
        command.extend(["--input", "-"])
    result = subprocess.run(
        command, input=json.dumps(data) if data is not None else None, capture_output=True, text=True
    )
    response = json.loads(result.stdout)
    if not isinstance(response, dict):
        raise ValueError("invalid GitHub Git Data API response")
    if result.returncode:
        status = re.search(r"\(HTTP (\d+)\)", result.stderr)
        raise _GitApiError(int(status.group(1)) if status else None, response.get("message", result.stderr))
    return response


def _git_sha(value):
    if not isinstance(value, str) or not COMMIT.fullmatch(value):
        raise ValueError("invalid Pages SHA")
    return value


def _blob_sha(content):
    data = content.encode("utf-8")
    return hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()


def update_pages(repo: str, pages_branch: str, channel: str) -> bool:
    """Replace one channel using a fresh release collection on each ref-update attempt."""
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo) or not CHANNEL.fullmatch(channel):
        raise ValueError("invalid repository or channel")
    if not pages_branch or pages_branch.startswith("-"):
        raise ValueError("invalid Pages branch")
    branch = quote(pages_branch, safe="")
    for _ in range(PAGES_ATTEMPTS):
        try:
            head = _git_sha(_git_api(repo, f"git/ref/heads/{branch}")["object"]["sha"])
        except _GitApiError as error:
            if error.status != 404:
                raise
            # Do not mistake an inaccessible repository for an absent branch.
            repository = _git_api(repo, "")
            if repository.get("full_name", "").lower() != repo.lower():
                raise ValueError("invalid Pages repository response")
            head = None
        entries = []
        if head is not None:
            tree = _git_sha(_git_api(repo, f"git/commits/{head}")["tree"]["sha"])
            response = _git_api(repo, f"git/trees/{tree}?recursive=1")
            if response["truncated"] is not False:
                raise ValueError("truncated Pages tree")
            seen = set()
            modes = {"blob": {"100644", "100755", "120000"}, "tree": {"040000"}, "commit": {"160000"}}
            for entry in response["tree"]:
                path = entry["path"]
                if (
                    not isinstance(path, str)
                    or any(part in ("", ".", "..") for part in path.split("/"))
                    or path in seen
                    or entry["mode"] not in modes.get(entry["type"], set())
                ):
                    raise ValueError("invalid Pages tree entry")
                _git_sha(entry["sha"])
                seen.add(path)
                if entry["type"] != "tree":
                    entries.append({key: entry[key] for key in ("path", "mode", "type", "sha")})
        links = collect_channel(repo, channel)
        pages = {} if channel.startswith("branch-") and not links else render_channel(channel, links)
        prefix = channel + "/"
        existing = {
            entry["path"]: entry for entry in entries if entry["path"] == channel or entry["path"].startswith(prefix)
        }
        desired = {
            path: {"path": path, "mode": "100644", "type": "blob", "sha": _blob_sha(content)}
            for path, content in pages.items()
        }
        if existing == desired:
            return False
        updated = [entry for entry in entries if entry["path"] not in existing]
        updated.extend(
            {"path": path, "mode": "100644", "type": "blob", "content": content} for path, content in pages.items()
        )
        tree = _git_sha(_git_api(repo, "git/trees", "POST", {"tree": updated})["sha"])
        commit = _git_sha(
            _git_api(
                repo,
                "git/commits",
                "POST",
                {
                    "message": f"Update {channel} simple index",
                    "tree": tree,
                    "parents": [head] if head is not None else [],
                },
            )["sha"]
        )
        try:
            if head is None:
                result = _git_api(repo, "git/refs", "POST", {"ref": f"refs/heads/{pages_branch}", "sha": commit})
            else:
                result = _git_api(repo, f"git/refs/heads/{branch}", "PATCH", {"sha": commit, "force": False})
            if result["object"]["sha"] != commit:
                raise ValueError("Pages ref update returned a different commit")
        except _GitApiError as error:
            expected = "Reference already exists" if head is None else "Update is not a fast forward"
            if error.status not in (409, 422) or error.message != expected:
                raise
            continue
        return True
    raise RuntimeError(f"Pages update rejected after {PAGES_ATTEMPTS} attempts")


class _ReleaseApiError(RuntimeError):
    def __init__(self, status, message):
        super().__init__(f"GitHub release API HTTP {status}: {message}")
        self.status = status


def _get_json(url):
    if url.startswith("https://api.github.com/"):
        endpoint = url.removeprefix("https://api.github.com/")
        result = subprocess.run(["gh", "api", endpoint], capture_output=True, text=True)
        if result.returncode:
            status = re.search(r"\(HTTP (\d+)\)", result.stderr)
            code = int(status.group(1)) if status else None
            try:
                message = json.loads(result.stdout).get("message", result.stderr)
            except (ValueError, AttributeError):
                message = result.stderr
            if code in (403, 429) and "rate limit" in (message + result.stderr).lower():
                raise RuntimeError(f"GitHub release API rate limit exceeded (HTTP {code}): {message}")
            raise _ReleaseApiError(code, message)
        try:
            return json.loads(result.stdout)
        except ValueError as error:
            raise ValueError(f"invalid GitHub release API response: {endpoint}") from error
    with urllib.request.urlopen(url, timeout=30) as response:
        return json.load(response)


def _pages(url):
    page = 1
    while True:
        batch = _get_json(f"{url}{'&' if '?' in url else '?'}per_page=100&page={page}")
        if not isinstance(batch, list):
            raise ValueError(f"invalid GitHub API page: {url}")
        yield from batch
        if len(batch) < 100:
            break
        page += 1


def _digest(asset):
    digest = asset.get("digest")
    if digest is not None:
        if not isinstance(digest, str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
            raise ValueError(f"invalid GitHub asset digest: {asset['name']}")
        return digest[7:]
    sha = hashlib.sha256()
    with urllib.request.urlopen(asset["browser_download_url"], timeout=30) as response:
        while block := response.read(1024 * 1024):
            sha.update(block)
    return sha.hexdigest()


def _release_links(repo, release, channel, assets):
    tag = release["tag_name"]
    selected = [
        asset for asset in assets if (match := WHEEL.fullmatch(asset["name"])) and re.fullmatch(VERSION, match.group(1))
    ]
    if not selected:
        return []
    metadata = next((asset for asset in assets if asset["name"] == "release.json"), None)
    if metadata is None:
        raise ValueError(f"{tag} has wheels but no release.json")
    index = _get_json(metadata["browser_download_url"])
    version = index.get("version", "")
    if index.get("tag") != tag or not COMMIT.fullmatch(index.get("commit", "")):
        raise ValueError(f"invalid release.json for {tag}")
    if channel == "beta":
        if tag != f"v{version}" or not re.fullmatch(VERSION, version):
            raise ValueError(f"invalid main release: {tag}")
    elif tag != channel:
        raise ValueError(f"wrong branch release: {tag}")
    if channel != "beta" and not re.fullmatch(VERSION, version):
        raise ValueError(f"invalid branch release version: {tag}")
    links = []
    for asset in selected:
        name = asset["name"]
        if WHEEL.fullmatch(name).group(1) != version and channel == "beta":
            raise ValueError(f"wheel version differs from release: {name}")
        url = asset["browser_download_url"]
        expected = f"https://github.com/{repo}/releases/download/{quote(tag, safe='')}/{quote(name)}"
        if url != expected:
            raise ValueError(f"unexpected asset URL: {url}")
        links.append(WheelLink(name, url, _digest(asset), ">=3.11"))
    checked = _checked_links(links)
    versions = {}
    for link in checked:
        match = WHEEL.fullmatch(link.filename)
        versions.setdefault(match.group(1), set()).add(match.group(6))
    if any(platforms != set(PLATFORMS) for platforms in versions.values()):
        raise ValueError(f"incomplete wheel pair in {tag}")
    if channel != "beta" and version not in versions:
        raise ValueError(f"current branch build is missing from {tag}")
    return checked


def _channel_releases(api, channel):
    if channel == "beta":
        return [release for release in _pages(api) if re.fullmatch(rf"v{VERSION}", release["tag_name"])]
    try:
        return [_get_json(f"{api}/tags/{quote(channel)}")]
    except _ReleaseApiError as error:
        if error.status == 404:
            return []
        raise


def _release_assets(api, release):
    assets = release["assets"]
    if not isinstance(assets, list):
        raise ValueError("invalid GitHub release assets")
    # GitHub includes at most 100 assets in a release response. Fetch the full
    # list when the embedded array could be truncated.
    if len(assets) >= 100:
        return list(_pages(f"{api}/{release['id']}/assets"))
    return assets


def _identities(release, assets):
    tag, release_id = release["tag_name"], release["id"]
    return {(tag, release_id, None, None)} | {(tag, release_id, asset["id"], asset["name"]) for asset in assets}


def collect_channel(repo: str, channel: str) -> list[WheelLink]:
    """Read fresh release assets; retry if release or asset identities change."""
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo) or not CHANNEL.fullmatch(channel):
        raise ValueError("invalid repository or channel")
    api = f"https://api.github.com/repos/{repo}/releases"
    for _ in range(3):
        links = []
        before = set()
        for release in _channel_releases(api, channel):
            assets = _release_assets(api, release)
            before.update(_identities(release, assets))
            links.extend(_release_links(repo, release, channel, assets))
        after = set()
        for release in _channel_releases(api, channel):
            after.update(_identities(release, _release_assets(api, release)))
        if before == after:
            return _checked_links(links)
    raise ValueError(f"{channel} release set kept changing")
