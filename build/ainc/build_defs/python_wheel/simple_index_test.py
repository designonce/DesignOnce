# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import hashlib
import io
import json
import subprocess
import unittest
from unittest.mock import patch
import urllib.error

import simple_index
from publish_branch import tag_for

SHA = "a" * 64
OTHER = "b" * 64
COMMIT = "c" * 40


def wheel(version, platform, sha=SHA, url=None):
    name = f"design_once-{version}-cp311-abi3-{platform}.whl"
    return simple_index.WheelLink(name, url or f"https://example.org/{name}", sha, ">=3.11")


LINUX = "manylinux_2_34_x86_64"
WINDOWS = "win_amd64"


class Response(io.BytesIO):
    status = 200

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


class Github:
    def __init__(self, releases, assets, metadata=None):
        self.releases = releases
        self.assets = assets
        self.metadata = metadata
        self.calls = []
        self.commands = []

    def _release(self, item):
        return item | {"assets": self.assets.get((item["id"], 1), [])[:100]}

    def run(self, command, **kwargs):
        self.commands.append(command)
        assert command[:2] == ["gh", "api"], command
        url = "https://api.github.com/" + command[2]
        try:
            with self(url) as response:
                return subprocess.CompletedProcess(command, 0, response.read().decode(), "")
        except urllib.error.HTTPError as error:
            return subprocess.CompletedProcess(
                command, 1, json.dumps({"message": "Not Found"}), f"gh: error (HTTP {error.code})"
            )

    def __call__(self, request, timeout=30):
        url = request.full_url if hasattr(request, "full_url") else request
        self.calls.append(url)
        if url.startswith("https://api.github.com/repos/designonce/golf-live/releases?"):
            page = int(url.split("page=")[-1])
            return Response(json.dumps([self._release(item) for item in self.releases.get(page, [])]).encode())
        if "/releases/tags/" in url:
            tag = url.split("/tags/")[1]
            for batch in self.releases.values():
                for item in batch:
                    if item["tag_name"] == tag:
                        return Response(json.dumps(self._release(item)).encode())
            raise urllib.error.HTTPError(url, 404, "missing", {}, None)
        if "/assets?" in url:
            release_id = int(url.split("/releases/")[1].split("/")[0])
            page = int(url.split("page=")[-1])
            return Response(json.dumps(self.assets.get((release_id, page), [])).encode())
        if url.endswith("/release.json"):
            tag = url.split("/download/")[1].split("/")[0]
            version = tag[1:] if tag.startswith("v") else "0.2.0.dev10"
            return Response(
                json.dumps(
                    self.metadata or {"tag": tag, "version": version, "commit": COMMIT, "branch": "feature/foo"}
                ).encode()
            )
        if url.endswith(".whl"):
            return Response(b"wheel bytes")
        raise AssertionError(url)


def release(tag, number):
    return {"id": number, "tag_name": tag}


def assets(tag, version, sha=SHA, platforms=(LINUX, WINDOWS)):
    names = [f"design_once-{version}-cp311-abi3-{platform}.whl" for platform in platforms]
    names += [f"design_once-{version}-py3-none-any.whl", "release.json"]
    return [
        {
            "id": index + 1,
            "name": name,
            "browser_download_url": f"https://github.com/designonce/golf-live/releases/download/{tag}/{name}",
            "digest": f"sha256:{sha}" if name.endswith(".whl") else None,
        }
        for index, name in enumerate(names)
    ]


class SimpleIndexTest(unittest.TestCase):
    def setUp(self):
        def run(command, **kwargs):
            url = "https://api.github.com/" + command[2]
            try:
                with simple_index.urllib.request.urlopen(url) as response:
                    return subprocess.CompletedProcess(command, 0, response.read().decode(), "")
            except urllib.error.HTTPError as error:
                return subprocess.CompletedProcess(
                    command, 1, json.dumps({"message": "Not Found"}), f"gh: error (HTTP {error.code})"
                )

        mocked = patch.object(simple_index.subprocess, "run", run)
        mocked.start()
        self.addCleanup(mocked.stop)

    def test_simple_pages_have_hashes_python_requirement_and_stable_order(self):
        links = [wheel("0.2.0.dev10", WINDOWS), wheel("0.2.0.dev2", LINUX), wheel("0.2.0.dev2", WINDOWS)]
        pages = simple_index.render_channel("beta", links)
        self.assertEqual(set(pages), {"beta/simple/index.html", "beta/simple/design-once/index.html"})
        self.assertIn('href="design-once/"', pages["beta/simple/index.html"])
        html = pages["beta/simple/design-once/index.html"]
        self.assertIn(f'#sha256={SHA}"', html)
        self.assertIn('data-requires-python="&gt;=3.11"', html)
        self.assertLess(html.index("dev2"), html.index("dev10"))
        self.assertEqual(pages, simple_index.render_channel("beta", list(reversed(links))))
        escaped = simple_index.render_channel(
            "beta", [wheel("0.2.0.dev2", LINUX, url="https://example.org/wheel?x=1&y=2")]
        )
        self.assertIn(
            'href="https://example.org/wheel?x=1&amp;y=2#sha256=', escaped["beta/simple/design-once/index.html"]
        )
        self.assertNotIn("py3-none-any.whl", html)
        self.assertEqual(
            simple_index.plugin_install_command("https://designonce.github.io/golf-live", "beta", "0.3.2.dev2"),
            "python scripts/wheel_cache.py 0.3.2.dev2 --install",
        )
        self.assertEqual(
            simple_index.install_command("https://designonce.github.io/golf-live", "branch-topic", "0.2.0.dev2"),
            "uv tool install --force --index-url https://designonce.github.io/golf-live/branch-topic/simple/ 'design-once==0.2.0.dev2'",
        )

    def test_final_wheel_renders_but_release_collection_selects_only_dev(self):
        final = wheel("0.2.0", LINUX)
        html = simple_index.render_channel("beta", [final])["beta/simple/design-once/index.html"]
        self.assertIn(final.url + "#sha256=" + final.sha256, html)
        tag = "v0.2.0.dev2"
        release_assets = assets(tag, tag[1:])
        release_assets.append({"name": final.filename, "id": 999})
        github = Github({1: [release(tag, 1)]}, {(1, 1): release_assets})
        with (
            patch.object(simple_index.subprocess, "run", github.run),
            patch.object(simple_index.urllib.request, "urlopen", github),
        ):
            self.assertTrue(
                all(".dev" in link.filename for link in simple_index.collect_channel("designonce/golf-live", "beta"))
            )

    def test_wait_for_public_pages(self):
        links = [wheel("0.2.0.dev2", LINUX), wheel("0.2.0.dev2", WINDOWS)]
        url = "https://designonce.github.io/golf-live/beta/simple/design-once/"
        page = simple_index.render_channel("beta", links)["beta/simple/design-once/index.html"]
        waits = []

        def fetch(request, timeout):
            self.assertEqual((request, timeout), (url, 30))
            return Response(("<html></html>" if len(waits) == 0 else page).encode())

        with patch.object(simple_index.urllib.request, "urlopen", side_effect=fetch):
            simple_index.wait_for_pages(
                "https://designonce.github.io/golf-live", "beta", links, waits.append, clock=lambda: sum(waits)
            )
        self.assertEqual(waits, [15])
        with patch.object(simple_index.urllib.request, "urlopen", return_value=Response(page.encode())):
            simple_index.wait_for_pages(
                "https://designonce.github.io/golf-live", "beta", links, waits.append, clock=lambda: sum(waits)
            )
        self.assertEqual(waits, [15])

    def test_wait_rejects_missing_or_wrong_hash_without_real_sleep(self):
        link = wheel("0.2.0.dev2", LINUX)
        url = "https://designonce.github.io/golf-live/beta/simple/design-once/"
        for html in (
            "<html></html>",
            simple_index.render_channel("beta", [wheel("0.2.0.dev2", LINUX, OTHER)])[
                "beta/simple/design-once/index.html"
            ],
        ):
            waits = []
            with (
                self.subTest(html=html),
                patch.object(
                    simple_index.urllib.request, "urlopen", side_effect=lambda *_args, **_kw: Response(html.encode())
                ),
                self.assertRaisesRegex(RuntimeError, "missing links") as failed,
            ):
                simple_index.wait_for_pages(
                    "https://designonce.github.io/golf-live",
                    "beta",
                    [link],
                    waits.append,
                    clock=lambda: sum(waits),
                )
            self.assertIn(url, str(failed.exception))
            self.assertIn(link.url + "#sha256=" + SHA, str(failed.exception))
            self.assertEqual(waits, [15] * 40)
        waits = []
        with (
            patch.object(
                simple_index.urllib.request,
                "urlopen",
                side_effect=urllib.error.HTTPError(url, 404, "Not Found", None, None),
            ),
            self.assertRaisesRegex(RuntimeError, "HTTP Error 404.*missing links"),
        ):
            simple_index.wait_for_pages(
                "https://designonce.github.io/golf-live",
                "beta",
                [link],
                waits.append,
                clock=lambda: sum(waits),
            )
        self.assertEqual(waits, [15] * 40)

    def test_url_with_fragment_is_refused(self):
        with self.assertRaisesRegex(ValueError, "invalid wheel URL"):
            simple_index.render_channel("beta", [wheel("0.2.0.dev2", LINUX, url="https://example.org/a#old")])

    def test_same_version_with_other_bytes_is_refused(self):
        links = [wheel("0.2.0.dev2", LINUX), wheel("0.2.0.dev2", LINUX, OTHER)]
        with self.assertRaises(ValueError):
            simple_index.render_channel("beta", links)
        self.assertEqual(
            simple_index.render_channel(
                "beta", [wheel("0.2.0.dev2", LINUX, url="https://b"), wheel("0.2.0.dev2", LINUX, url="https://a")]
            ),
            simple_index.render_channel("beta", [wheel("0.2.0.dev2", LINUX, url="https://a")]),
        )

    def test_collector_uses_gh_auth_and_embedded_assets(self):
        tag = "v0.2.0.dev2"
        github = Github({1: [release(tag, 1)]}, {(1, 1): assets(tag, tag[1:])})
        with (
            patch.object(simple_index.subprocess, "run", github.run),
            patch.object(simple_index.urllib.request, "urlopen", github),
        ):
            self.assertEqual(len(simple_index.collect_channel("designonce/golf-live", "beta")), 2)
        self.assertEqual(len(github.commands), 2)
        self.assertTrue(all(command[:2] == ["gh", "api"] for command in github.commands))
        self.assertFalse(any("/assets?" in url for url in github.calls))

    def test_rate_limit_stops_without_partial_pages_or_pages_commit(self):
        tag = "v0.2.0.dev2"
        github = Github({1: [release(tag, 1)]}, {(1, 1): assets(tag, tag[1:])})
        pages = PagesGithub()

        def limited(command, **kwargs):
            if "releases?" in command[2]:
                return subprocess.CompletedProcess(
                    command, 1, '{"message":"API rate limit exceeded"}', "gh: API rate limit exceeded (HTTP 403)"
                )
            return pages(command, **kwargs)

        with (
            patch.object(simple_index.subprocess, "run", limited),
            patch.object(simple_index.urllib.request, "urlopen", github),
        ):
            with self.assertRaisesRegex(RuntimeError, "rate limit.*403"):
                simple_index.update_pages("designonce/golf-live", "gh-pages", "beta")
        self.assertEqual(pages.commits, [])
        for status in (403, 429):
            with self.subTest(status=status):

                def fail(command, **kwargs):
                    return subprocess.CompletedProcess(
                        command, 1, '{"message":"rate limit exceeded"}', f"gh: rate limit exceeded (HTTP {status})"
                    )

                with patch.object(simple_index.subprocess, "run", fail):
                    with self.assertRaisesRegex(RuntimeError, f"rate limit.*{status}"):
                        simple_index.collect_channel("designonce/golf-live", "beta")

    def test_rate_limited_later_page_does_not_return_partial_history(self):
        tag = "v0.2.0.dev2"
        github = Github(
            {1: [release(tag, 1)] + [release("beta", i) for i in range(99)]}, {(1, 1): assets(tag, tag[1:])}
        )

        def limited(command, **kwargs):
            if "page=2" in command[2]:
                return subprocess.CompletedProcess(
                    command, 1, '{"message":"secondary rate limit"}', "gh: secondary rate limit (HTTP 429)"
                )
            return github.run(command, **kwargs)

        with (
            patch.object(simple_index.subprocess, "run", limited),
            patch.object(simple_index.urllib.request, "urlopen", github),
        ):
            with self.assertRaisesRegex(RuntimeError, "rate limit.*429"):
                simple_index.collect_channel("designonce/golf-live", "beta")
        self.assertEqual(sum("page=1" in command[2] for command in github.commands), 1)

    def test_beta_lists_all_immutable_main_builds(self):
        first, second = "v0.2.0.dev2", "v0.2.0.dev10"
        github = Github(
            {1: [release(first, 1)] + [release("beta", i) for i in range(99)], 2: [release(second, 2)]},
            {
                (1, 1): [assets(first, first[1:])[0]] + [{"id": i + 10, "name": f"unrelated-{i}"} for i in range(99)],
                (1, 2): assets(first, first[1:])[1:],
                (2, 1): assets(second, second[1:]),
            },
        )
        with patch.object(simple_index.urllib.request, "urlopen", github):
            links = simple_index.collect_channel("designonce/golf-live", "beta")
        self.assertEqual(len(links), 4)
        self.assertEqual({"0.2.0.dev2", "0.2.0.dev10"}, {link.filename.split("-")[1] for link in links})
        self.assertIn("page=2", " ".join(github.calls))
        # Exactly 100 embedded assets may be truncated; only that release needs extra requests.
        self.assertEqual(sum("/assets?" in url for url in github.calls), 4)

    def test_new_release_between_pages_is_collected_on_retry(self):
        old, new = "v0.2.0.dev2", "v0.2.0.dev10"
        filler = [release("beta", i + 10) for i in range(99)]

        class ChangingGithub(Github):
            def __call__(self, request, timeout=30):
                url = request.full_url if hasattr(request, "full_url") else request
                if "/releases?" in url and "&page=2" in url and not self.releases[2]:
                    # The new release was inserted ahead of page 1 before page 2 was fetched.
                    self.releases[1] = [release(new, 2), release(old, 1)] + filler[:98]
                    self.releases[2] = [filler[-1]]
                return super().__call__(request, timeout)

        github = ChangingGithub(
            {1: [release(old, 1)] + filler, 2: []},
            {(1, 1): assets(old, old[1:]), (2, 1): assets(new, new[1:])},
        )
        with patch.object(simple_index.urllib.request, "urlopen", github):
            links = simple_index.collect_channel("designonce/golf-live", "beta")
        self.assertEqual({old[1:], new[1:]}, {link.filename.split("-")[1] for link in links})
        self.assertEqual(sum("/releases?" in url and "&page=1" in url for url in github.calls), 4)

    def test_branch_asset_deleted_after_listing_is_not_linked(self):
        tag = tag_for("feature/foo")

        class ChangingGithub(Github):
            def __call__(self, request, timeout=30):
                url = request.full_url if hasattr(request, "full_url") else request
                if "/releases/tags/" in url and any("/releases/tags/" in call for call in self.calls):
                    self.assets[(3, 1)] = []
                return super().__call__(request, timeout)

        github = ChangingGithub({1: [release(tag, 3)]}, {(3, 1): assets(tag, "0.2.0.dev10")})
        with patch.object(simple_index.urllib.request, "urlopen", github):
            self.assertEqual(simple_index.collect_channel("designonce/golf-live", tag), [])
        self.assertEqual(sum("/releases/tags/" in url for url in github.calls), 4)

    def test_three_changing_attempts_raise(self):
        tag = tag_for("feature/foo")

        class ChangingGithub(Github):
            def __call__(self, request, timeout=30):
                url = request.full_url if hasattr(request, "full_url") else request
                if "/releases/tags/" in url:
                    self.assets[(3, 1)][0]["id"] = sum("/releases/tags/" in call for call in self.calls) + 1
                return super().__call__(request, timeout)

        github = ChangingGithub({1: [release(tag, 3)]}, {(3, 1): assets(tag, "0.2.0.dev10")})
        with patch.object(simple_index.urllib.request, "urlopen", github):
            with self.assertRaisesRegex(ValueError, "release set kept changing"):
                simple_index.collect_channel("designonce/golf-live", tag)
        self.assertEqual(sum("/releases/tags/" in url for url in github.calls), 6)

    def test_branch_lists_only_its_retained_assets(self):
        tag = tag_for("feature/foo")
        github = Github(
            {1: [release(tag, 3), release("branch-other", 4)]},
            {(3, 1): assets(tag, "0.2.0.dev10") + assets(tag, "0.2.0.dev2")},
        )
        with patch.object(simple_index.urllib.request, "urlopen", github):
            links = simple_index.collect_channel("designonce/golf-live", tag)
        self.assertEqual(len(links), 4)
        self.assertNotIn("branch-other", " ".join(github.calls))
        self.assertEqual(
            set(simple_index.render_channel(tag, links)),
            {f"{tag}/simple/index.html", f"{tag}/simple/design-once/index.html"},
        )
        self.assertEqual(len([url for url in github.calls if "/releases/tags/" in url]), 2)

    def test_incomplete_pair_is_not_advertised(self):
        tag = "v0.2.0.dev2"
        github = Github({1: [release(tag, 1)]}, {(1, 1): assets(tag, tag[1:], platforms=(LINUX,))})
        with patch.object(simple_index.urllib.request, "urlopen", github):
            with self.assertRaises(ValueError):
                simple_index.collect_channel("designonce/golf-live", "beta")

    def test_release_metadata_must_match_tag_version_and_commit(self):
        tag = "v0.2.0.dev2"
        for metadata in (
            {"tag": "v0.2.0.dev3", "version": tag[1:], "commit": COMMIT},
            {"tag": tag, "version": "0.2.0.dev3", "commit": COMMIT},
            {"tag": tag, "version": tag[1:], "commit": "short"},
        ):
            with self.subTest(metadata=metadata):
                github = Github({1: [release(tag, 1)]}, {(1, 1): assets(tag, tag[1:])}, metadata)
                with patch.object(simple_index.urllib.request, "urlopen", github):
                    with self.assertRaises(ValueError):
                        simple_index.collect_channel("designonce/golf-live", "beta")

    def test_branch_missing_current_build_is_refused(self):
        tag = tag_for("feature/foo")
        github = Github({1: [release(tag, 3)]}, {(3, 1): assets(tag, "0.2.0.dev2")})
        with patch.object(simple_index.urllib.request, "urlopen", github):
            with self.assertRaisesRegex(ValueError, "current branch build is missing"):
                simple_index.collect_channel("designonce/golf-live", tag)

    def test_missing_branch_and_api_errors(self):
        tag = tag_for("feature/foo")

        def missing(request, timeout=30):
            raise urllib.error.HTTPError(str(request), 404, "missing", {}, None)

        with patch.object(simple_index.urllib.request, "urlopen", missing):
            self.assertEqual(simple_index.collect_channel("designonce/golf-live", tag), [])
        with patch.object(
            simple_index.urllib.request,
            "urlopen",
            lambda request, timeout=30: (_ for _ in ()).throw(
                urllib.error.HTTPError(str(request), 500, "error", {}, None)
            ),
        ):
            with self.assertRaises(simple_index._ReleaseApiError):
                simple_index.collect_channel("designonce/golf-live", tag)

    def test_hash_fallback_and_invalid_digest(self):
        tag = "v0.2.0.dev2"
        pair = assets(tag, tag[1:])
        pair[0]["digest"] = None
        github = Github({1: [release(tag, 1)]}, {(1, 1): pair})
        with patch.object(simple_index.urllib.request, "urlopen", github):
            links = simple_index.collect_channel("designonce/golf-live", "beta")
        self.assertEqual(links[0].sha256, hashlib.sha256(b"wheel bytes").hexdigest())
        pair[1]["digest"] = "sha256:bad"
        with patch.object(simple_index.urllib.request, "urlopen", github):
            with self.assertRaises(ValueError):
                simple_index.collect_channel("designonce/golf-live", "beta")


def git_sha(label):
    return hashlib.sha1(label.encode()).hexdigest()


class PagesGithub:
    """In-memory Git Data API; every subprocess call is intercepted."""

    def __init__(self, files=None, exists=True, reject=0, on_reject=None):
        self.files = dict(files or {})
        self.exists = exists
        self.head = git_sha("head-0")
        self.reject = reject
        self.on_reject = on_reject
        self.commits = []
        self.updates = []
        self.reads = []
        self.trees = {}

    def __call__(self, command, **kwargs):
        assert command[:2] == ["gh", "api"], command
        endpoint = command[2].split("/git/")[-1]
        data = json.loads(kwargs["input"]) if kwargs.get("input") else None
        status, result = 0, {}
        if endpoint.startswith("ref/heads/"):
            self.reads.append(self.head)
            if self.exists:
                result = {"object": {"sha": self.head}}
            else:
                status, result = 404, {"message": "Not Found"}
        elif endpoint.startswith("commits/"):
            result = {"tree": {"sha": self.head}}
        elif endpoint.startswith("trees/"):
            result = {
                "truncated": False,
                "tree": [
                    {"path": path, "mode": "100644", "type": "blob", "sha": simple_index._blob_sha(content)}
                    for path, content in self.files.items()
                ],
            }
        elif endpoint == "trees":
            # The implementation sends a complete tree, with existing blobs by SHA.
            known = {simple_index._blob_sha(content): content for content in self.files.values()}
            tree = {item["path"]: item.get("content", known.get(item.get("sha"))) for item in data["tree"]}
            name = git_sha(f"tree-{len(self.trees)}")
            self.trees[name] = tree
            result = {"sha": name}
        elif endpoint == "commits":
            self.commits.append(data)
            result = {"sha": git_sha(f"commit-{len(self.commits)}")}
        elif endpoint.startswith("refs"):
            self.updates.append(data)
            if self.reject:
                self.reject -= 1
                self.head = git_sha(f"concurrent-{len(self.updates)}")
                self.exists = True
                if self.on_reject:
                    self.on_reject(self)
                status = 422
                result = {
                    "message": "Reference already exists" if endpoint == "refs" else "Update is not a fast forward"
                }
            else:
                assert data.get("force", False) is False
                self.files = self.trees[self.commits[-1]["tree"]]
                self.head = data["sha"]
                self.exists = True
                result = {"object": {"sha": self.head}}
        else:
            assert endpoint == "repos/designonce/golf-live", endpoint
            result = {"full_name": "designonce/golf-live"}
        return subprocess.CompletedProcess(
            command, 1 if status else 0, json.dumps(result), f"gh: error (HTTP {status})" if status else ""
        )


class PagesUpdateTest(unittest.TestCase):
    def update(self, github, channel="beta", links=None):
        with (
            patch.object(simple_index.subprocess, "run", github),
            patch.object(
                simple_index,
                "collect_channel",
                return_value=links if links is not None else [wheel("0.2.0.dev2", LINUX)],
            ),
        ):
            return simple_index.update_pages("designonce/golf-live", "gh-pages", channel)

    def test_rejected_pages_update_refetches_and_regenerates(self):
        tag = "branch-topic"
        releases = Github(
            {1: [release(tag, 1)]},
            {(1, 1): assets(tag, "0.2.0.dev2")},
            {"tag": tag, "version": "0.2.0.dev2", "commit": COMMIT},
        )

        def concurrent(github):
            releases.assets[(1, 1)] = assets(tag, "0.2.0.dev10")
            releases.metadata["version"] = "0.2.0.dev10"
            github.files["branch-other/simple/index.html"] = "concurrent channel"

        github = PagesGithub(reject=1, on_reject=concurrent)
        with (
            patch.object(
                simple_index.subprocess,
                "run",
                lambda command, **kwargs: (
                    releases.run(command, **kwargs) if "/releases" in command[2] else github(command, **kwargs)
                ),
            ),
            patch.object(simple_index.urllib.request, "urlopen", releases),
        ):
            self.assertTrue(simple_index.update_pages("designonce/golf-live", "gh-pages", tag))
        self.assertEqual(github.reads, [git_sha("head-0"), git_sha("concurrent-1")])
        self.assertEqual(github.commits[-1]["parents"], [git_sha("concurrent-1")])
        self.assertIn("dev10", github.files[f"{tag}/simple/design-once/index.html"])
        self.assertNotIn("dev2", github.files[f"{tag}/simple/design-once/index.html"])
        self.assertEqual(github.files["branch-other/simple/index.html"], "concurrent channel")
        self.assertEqual(sum("/releases/tags/" in call for call in releases.calls), 4)

    def test_pages_retry_is_bounded(self):
        github = PagesGithub(reject=3)
        with self.assertRaisesRegex(RuntimeError, "3 attempts"):
            self.update(github)
        self.assertEqual(len(github.updates), 3)
        self.assertEqual(simple_index.PAGES_ATTEMPTS, 3)

    def test_idempotent_pages_update_makes_no_commit(self):
        github = PagesGithub(simple_index.render_channel("beta", [wheel("0.2.0.dev2", LINUX)]))
        self.assertFalse(self.update(github))
        self.assertEqual(github.commits, [])
        self.assertEqual(github.updates, [])

    def test_pages_update_preserves_other_channels(self):
        other = {"branch-other/simple/index.html": "other", "CNAME": "custom.example"}
        github = PagesGithub(other | {"beta/stale.html": "stale"})
        self.assertTrue(self.update(github))
        self.assertEqual(github.files, other | simple_index.render_channel("beta", [wheel("0.2.0.dev2", LINUX)]))

    def test_missing_branch_removes_only_its_index(self):
        other = {"beta/simple/index.html": "beta", "branch-other/simple/index.html": "other"}
        github = PagesGithub(other | {"branch-gone/simple/index.html": "gone"})
        self.assertTrue(self.update(github, "branch-gone", []))
        self.assertEqual(github.files, other)
        self.assertFalse(self.update(github, "branch-gone", []))
        missing = PagesGithub(exists=False)
        self.assertFalse(self.update(missing, "branch-gone", []))
        self.assertEqual(missing.commits, [])

    def test_bootstrap_and_concurrent_creation(self):
        for reject in (0, 1):
            with self.subTest(reject=reject):
                github = PagesGithub(exists=False, reject=reject)
                self.assertTrue(self.update(github))
                self.assertEqual(github.commits[0]["parents"], [])
                self.assertEqual(github.updates[0]["ref"], "refs/heads/gh-pages")
                self.assertEqual(len(github.updates), reject + 1)

    def test_null_head_and_malformed_tree_stop_before_writes(self):
        with (
            patch.object(
                simple_index.subprocess,
                "run",
                return_value=subprocess.CompletedProcess([], 0, '{"object":{"sha":null}}', ""),
            ) as run,
            patch.object(simple_index, "collect_channel", return_value=[]),
        ):
            with self.assertRaisesRegex(ValueError, "invalid.*SHA"):
                simple_index.update_pages("designonce/golf-live", "gh-pages", "branch-topic")
            self.assertEqual(run.call_count, 1)
        for replacement in ({"sha": None}, {"mode": "bad"}, {"path": "../escape"}):
            with self.subTest(replacement=replacement):
                github = PagesGithub({"branch-other/simple/index.html": "preserve"})

                def malformed(command, **kwargs):
                    result = github(command, **kwargs)
                    if "/git/trees/" in command[2]:
                        data = json.loads(result.stdout)
                        data["tree"][0].update(replacement)
                        result.stdout = json.dumps(data)
                    return result

                with self.assertRaisesRegex(ValueError, "invalid Pages"):
                    self.update(malformed)
                self.assertEqual(github.commits, [])

    def test_permission_or_validation_failure_updating_ref_is_not_retried(self):
        for status, message in ((403, "Forbidden"), (422, "Validation Failed")):
            with self.subTest(status=status):
                github = PagesGithub()

                def denied(command, **kwargs):
                    if "/git/refs/" in command[2]:
                        return subprocess.CompletedProcess(
                            command, 1, json.dumps({"message": message}), f"gh: error (HTTP {status})"
                        )
                    return github(command, **kwargs)

                with self.assertRaises(RuntimeError):
                    self.update(denied)
                self.assertEqual(len(github.commits), 1)
                self.assertEqual(github.reads, [git_sha("head-0")])

    def test_auth_permission_and_malformed_responses_stop_immediately(self):
        for response in (
            subprocess.CompletedProcess([], 1, '{"message":"Bad credentials"}', "gh: error (HTTP 401)"),
            subprocess.CompletedProcess([], 1, '{"message":"Forbidden"}', "gh: error (HTTP 403)"),
            subprocess.CompletedProcess([], 0, '{"unexpected":true}', ""),
            subprocess.CompletedProcess([], 0, "not json", ""),
        ):
            with (
                self.subTest(response=response),
                patch.object(simple_index.subprocess, "run", return_value=response) as run,
            ):
                with self.assertRaises((RuntimeError, ValueError, KeyError)):
                    simple_index.update_pages("designonce/golf-live", "gh-pages", "beta")
                self.assertEqual(run.call_count, 1)


if __name__ == "__main__":
    unittest.main()
