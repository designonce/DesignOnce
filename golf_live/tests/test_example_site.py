# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The Codex skill's site.py: managed sub-pages and atomic pages.json without touching root viewer or Worker files."""

from contextlib import ExitStack
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import shutil
import ssl
import subprocess
import sys
import tempfile
from threading import Thread
import unittest
from unittest.mock import patch
from urllib.parse import urlsplit

SITE = os.environ["GOLF_EXAMPLE_SITE"]
SITE_STAGE = (
    '<html lang="en" data-live-mode="site"><div id="stage"></div><script src="./viewer/stage.js"></script></html>\n'
)


def page(folder: Path, title: str, data_id: str, model: str) -> Path:
    (folder / "models").mkdir(parents=True)
    (folder / "index.html").write_text(f"<!doctype html><title>{title}</title><script src=page.js></script>")
    (folder / "artifact.html").write_text("for Claude")
    (folder / "page.js").write_text("// the page")
    (folder / "models" / "part.golf-transfer.b64.txt").write_text(model)
    (folder / "review.json").write_text(json.dumps({"id": data_id, "title": title}))
    files = ["models/part.golf-transfer.b64.txt", "page.js", "review.json"]
    (folder / "publish.json").write_text(json.dumps({"entry": "artifact.html", "files": files}))
    return folder


def custom_page(folder: Path, title: str) -> Path:
    folder.mkdir(parents=True)
    (folder / "index.html").write_text(f"<!doctype html><title>{title}</title><h1>{title}</h1>")
    (folder / "style.css").write_text("body { margin: 0; }")
    return folder


def tree(folder: Path) -> dict[str, str]:
    return {str(f.relative_to(folder)): f.read_text() for f in sorted(folder.rglob("*")) if f.is_file()}


class SiteTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.project = Path(self.scratch.name) / "project"
        self.project.mkdir()
        self.pages = self.project / "build" / "site" / "dist"

    def test_published_pages_exclude_workspace_credentials(self):
        helper = runpy.run_path(SITE)
        folder = custom_page(self.project / "custom", "Page")
        private = folder / ".golf-private"
        private.mkdir()
        (private / "key").write_text("private fixture")
        (folder / "alias").symlink_to(private / "key")
        self.assertEqual(helper["page_files"](folder), ["index.html", "style.css"])
        for name in ["alias", ".golf-private/key"]:
            (folder / "publish.json").write_text(json.dumps({"files": [name]}))
            with self.assertRaises(ValueError):
                helper["page_files"](folder)

    def test_npm_page_copies_exactly_manifest_files_not_obsolete_runtime(self):
        helper = runpy.run_path(SITE)
        folder = page(self.project / "npm-page", "Review", "review", "model")
        publish = json.loads((folder / "publish.json").read_text())
        shim = "export * from 'https://cdn.jsdelivr.net/npm/@design-once/cinema-js@1.2.3/cinema.js';\n"
        (folder / "cinema.js").write_text(shim)
        (folder / "worker.js").write_text("obsolete runtime not published")
        publish["files"].append("cinema.js")
        (folder / "publish.json").write_text(json.dumps(publish))
        self.assertEqual(set(helper["page_files"](folder)), {"index.html", *publish["files"]})

    def test_verify_feed_model_paths_use_configured_schema(self):
        model_folder = runpy.run_path(os.environ["GOLF_VERIFY_FEED"])["model_folder"]
        config = self.project / "pyproject.toml"
        config.write_text(
            '[tool.golf]\nschema = 2\n[tool.golf.models.stand]\nentry = "stand.py:build"\n'
            '[tool.golf.models.frame]\nentry = "frame.py:build"\noutput = "saved/frame"\n'
        )
        self.assertEqual(model_folder(self.project, "stand"), self.project / "build/stand")
        self.assertEqual(model_folder(self.project, "frame"), self.project / "saved/frame")
        with self.assertRaisesRegex(ValueError, "Unknown project model"):
            model_folder(self.project, "absent")
        config.write_text('[tool.golf.models]\n"stand.py:build" = "saved/stand"\n')
        self.assertEqual(model_folder(self.project, "stand.py:build"), self.project / "saved/stand")

    def test_hosted_feed_matches_activity_and_model_across_pages(self):
        verify = runpy.run_path(os.environ["GOLF_VERIFY_FEED"])["verify"]
        index_bytes = b"native CAD index"
        part_bytes = b"native CAD part"
        index_sha = hashlib.sha256(index_bytes).hexdigest()
        part_sha = hashlib.sha256(part_bytes).hexdigest()
        fingerprint = hashlib.sha256(b"saved stand").hexdigest()
        geometry = f"/golf/models/{fingerprint}.golf-index"
        manifest = {"fingerprint": fingerprint, "payloads": {"python": fingerprint}}
        catalog = {"models": {"stand": {"fingerprint": fingerprint, "geometry": geometry}}}
        checkpoint = json.dumps(
            {"activities": [{"about": "unique probe"}], "catalog": catalog, "project_files": {geometry: index_sha}}
        ).encode()
        checkpoint_id = hashlib.sha256(checkpoint).hexdigest()
        events = {
            "/api/events?from=latest_snapshot": json.dumps(
                {
                    "events": [{"type": "state_changed", "data": {"event_data_sha256": checkpoint_id}}],
                    "cursor": 9,
                    "has_more": True,
                }
            ),
            "/api/events?after=9": json.dumps(
                {
                    "events": [{"type": "activity_started", "data": {"activity": {"about": "second activity"}}}],
                    "has_more": False,
                }
            ),
            "/api/blobs/" + checkpoint_id: checkpoint,
            "/api/blobs/" + index_sha: index_bytes,
            "/api/blobs/" + part_sha: part_bytes,
            "/state.json": checkpoint,
            "/golf/project.json": json.dumps(catalog).encode(),
            geometry: index_bytes,
            "/files/" + part_sha: part_bytes,
        }
        for snapshot in (True, False):
            verify(events.__getitem__, "unique probe", snapshot, "stand", manifest, index_sha, [part_sha])
            with self.assertRaisesRegex(ValueError, "has not received"):
                verify(events.__getitem__, "stale probe", snapshot, None, None)
        # Missing hosted part fails on both snapshot and live Site.
        saved_part = events.pop("/files/" + part_sha)
        with self.assertRaisesRegex(ValueError, "missing hosted part"):
            verify(events.__getitem__, None, True, "stand", manifest, index_sha, [part_sha])
        events["/files/" + part_sha] = saved_part
        live_part = events.pop("/api/blobs/" + part_sha)
        with self.assertRaisesRegex(ValueError, "missing hosted part"):
            verify(events.__getitem__, None, False, "stand", manifest, index_sha, [part_sha])
        events["/api/blobs/" + part_sha] = live_part
        # Corrupt part bytes fail.
        events["/files/" + part_sha] = b"corrupt part"
        with self.assertRaisesRegex(ValueError, "different part bytes"):
            verify(events.__getitem__, None, True, "stand", manifest, index_sha, [part_sha])
        events["/files/" + part_sha] = part_bytes

        events["/golf/project.json"] = json.dumps({"models": {}})
        with self.assertRaisesRegex(ValueError, "matching saved model fingerprint"):
            verify(events.__getitem__, None, True, "stand", manifest, index_sha, [part_sha])
        events["/api/blobs/" + index_sha] = b"wrong revision"
        with self.assertRaisesRegex(ValueError, "different model bytes"):
            verify(events.__getitem__, None, False, "stand", manifest, index_sha, [part_sha])

    def test_private_https_readback_direct_and_through_proxy(self):
        helper = runpy.run_path(os.environ["GOLF_VERIFY_FEED"])
        cert, key = self.project / "cert.pem", self.project / "key.pem"
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=DNS:localhost,DNS:site.invalid",
                "-keyout",
                str(key),
                "-out",
                str(cert),
            ],
            check=True,
            capture_output=True,
        )
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert, key)
        index_bytes = b"native model index\n"
        part_bytes = b"native model part\n"
        index_sha = hashlib.sha256(index_bytes).hexdigest()
        part_sha = hashlib.sha256(part_bytes).hexdigest()
        fingerprint = hashlib.sha256(b"saved stand").hexdigest()
        geometry = f"/golf/models/{fingerprint}.golf-index"
        manifest = {"fingerprint": fingerprint, "payloads": {"python": fingerprint}}
        catalog = {"models": {"stand": {"fingerprint": fingerprint, "geometry": geometry}}}
        state = {"activities": [{"about": "probe"}], "catalog": catalog, "project_files": {geometry: index_sha}}
        resources = {
            "/api/events?from=latest_snapshot": json.dumps(
                {"events": [{"type": "state_changed", "data": state}], "has_more": False}
            ).encode(),
            "/api/blobs/" + index_sha: index_bytes,
            "/api/blobs/" + part_sha: part_bytes,
            "/state.json": json.dumps(state).encode(),
            "/golf/project.json": json.dumps(catalog).encode(),
            geometry: index_bytes,
            "/files/" + part_sha: part_bytes,
        }
        requests, tunnels = [], []

        class Site(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                requests.append((self.path, self.headers.get("OAI-Sites-Authorization")))
                if self.path == "/redirect":
                    self.send_response(302)
                    self.send_header("Location", redirect_url)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                else:
                    body = resources.get(self.path, b"")
                    self.send_response(200)
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

        class Proxy(Site):
            def do_CONNECT(self):
                tunnels.append((self.path, self.headers.get("OAI-Sites-Authorization")))
                self.send_response(200)
                self.end_headers()
                with tls.wrap_socket(self.connection, server_side=True) as stream:
                    Site(stream, self.client_address, self.server)

        with ExitStack() as stack:

            def serve(handler, https):
                server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), handler))
                if https:
                    server.socket = tls.wrap_socket(server.socket, server_side=True)
                thread = Thread(target=server.serve_forever)
                thread.start()
                stack.callback(thread.join)
                stack.callback(server.shutdown)
                return server.server_port

            site_port = serve(Site, True)
            redirect_url = f"https://localhost:{serve(Site, True)}/redirect-target"
            proxy = f"http://127.0.0.1:{serve(Proxy, False)}"
            for host, bypass, variable in [
                ("localhost", "localhost", "HTTPS_PROXY"),
                ("site.invalid", "", "https_proxy"),
            ]:
                with (
                    self.subTest(host=host),
                    patch.dict(
                        os.environ,
                        {"PATH": os.environ["PATH"], variable: proxy, "NO_PROXY": bypass, "CURL_CA_BUNDLE": str(cert)},
                        clear=True,
                    ),
                ):
                    origin = urlsplit(f"https://{host}:{site_port}")
                    get = helper["site_reader"](origin, "test-token")
                    requests.clear()
                    tunnels.clear()
                    for snapshot in [False, True]:
                        helper["verify"](get, "probe", snapshot, "stand", manifest, index_sha, [part_sha])
                    with self.assertRaisesRegex(ValueError, "HTTP 302"):
                        get("/redirect")
                    self.assertEqual(requests, [(p, "Bearer test-token") for p in [*resources, "/redirect"]])
                    expected = [] if bypass else [(origin.netloc, None)] * len(requests)
                    self.assertEqual(tunnels, expected)
                    if bypass:
                        del os.environ["CURL_CA_BUNDLE"]
                        with self.assertRaisesRegex(ValueError, "curl exit 60"):
                            get("/state.json")

    def tearDown(self):
        self.scratch.cleanup()

    def site(self, *args: str, ok: bool = True) -> dict:
        done = subprocess.run(
            [sys.executable, SITE, *args], cwd=self.project, capture_output=True, text=True, check=False
        )
        self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
        return json.loads(done.stdout)

    def vinext_checkout(self, name: str) -> Path:
        root = Path(self.scratch.name) / name
        (root / "public" / "viewer").mkdir(parents=True)
        (root / "app" / "api" / "events").mkdir(parents=True)
        (root / "package.json").write_text('{"name":"starter"}\n')
        (root / "app" / "api" / "events" / "route.ts").write_text("// worker route\n")
        (root / "public" / "index.html").write_text(SITE_STAGE)
        (root / "public" / "viewer" / "stage.js").write_text("// stage js\n")
        return root

    def static_checkout(self, name: str) -> Path:
        dist = Path(self.scratch.name) / name / "dist"
        dist.mkdir(parents=True)
        return dist

    def test_vinext_checkout_preserves_root_viewer_and_worker_files(self):
        first = page(self.project / "page", "Bracket review", "Bracket Rev B", "one")
        checkout = self.vinext_checkout("vinext")
        reply = self.site("add", str(first), "--site", str(checkout))
        first_id = reply["page"]
        self.assertRegex(first_id, r"^\d{4}-\d{2}-\d{2}-bracket-rev-b$")
        self.assertEqual(reply["path"], f"{first_id}/")
        self.assertNotIn(f"{first_id}/artifact.html", tree(self.pages))
        self.assertNotIn(f"{first_id}/publish.json", tree(self.pages))

        # Root live viewer, viewer assets and Worker routes remain completely untouched.
        public = checkout / "public"
        self.assertEqual((public / "index.html").read_text(), SITE_STAGE)
        self.assertEqual((public / "viewer" / "stage.js").read_text(), "// stage js\n")
        self.assertEqual((checkout / "app" / "api" / "events" / "route.ts").read_text(), "// worker route\n")
        self.assertTrue((public / first_id / "index.html").is_file())
        listed = json.loads((public / "pages.json").read_text())
        self.assertEqual([(e["id"], e["title"]) for e in listed], [(first_id, "Bracket review")])

        # Adding the same page again gets a fresh folder and keeps the first in newest-first order.
        second = self.site("add", str(first), "--site", str(checkout))
        self.assertEqual(second["page"], f"{first_id}-2")
        self.assertEqual(second["pages"], 2)
        listed = json.loads((public / "pages.json").read_text())
        self.assertEqual([e["id"] for e in listed], [f"{first_id}-2", first_id])

    def test_empty_static_and_worker_checkouts_use_the_cli_asset_root(self):
        report = custom_page(self.project / "report", "Stock")
        for name, assets in [("empty", "dist"), ("worker", "public")]:
            with self.subTest(name):
                checkout = Path(self.scratch.name) / name
                checkout.mkdir()
                if name == "worker":
                    (checkout / "worker").mkdir()
                reply = self.site("add", str(report), "--site", str(checkout))
                self.assertEqual(reply["site_root"], str(checkout / assets))
                self.assertTrue((checkout / assets / reply["page"] / "index.html").is_file())
                self.assertFalse((checkout / "pages.json").exists())

    def test_custom_html_page_without_publish_json_is_added_and_listed(self):
        custom = custom_page(self.project / "thermal-report", "Thermal Study")
        checkout = self.vinext_checkout("custom")
        reply = self.site("add", str(custom), "--site", str(checkout), "--id", "thermal-study")
        page_id = reply["page"]
        self.assertRegex(page_id, r"^\d{4}-\d{2}-\d{2}-thermal-study$")
        self.assertEqual(reply["title"], "Thermal Study")
        self.assertTrue((checkout / "public" / page_id / "index.html").is_file())
        self.assertTrue((checkout / "public" / page_id / "style.css").is_file())
        listed = json.loads((checkout / "public" / "pages.json").read_text())
        self.assertEqual(listed[0]["id"], page_id)
        self.assertEqual(listed[0]["title"], "Thermal Study")

    def test_pages_only_on_the_site_are_brought_back_before_the_id_is_chosen(self):
        old = page(self.project / "old", "Old review", "bracket", "old model")
        opened = self.static_checkout("opened")
        self.site("add", str(old), "--site", str(opened))
        old_id = json.loads((self.pages / "pages.json").read_text())[0]["id"]
        old_files = tree(self.pages / old_id)

        # Build output deleted: the new page of the same data id must not take the Site's folder.
        shutil.rmtree(self.project / "build")
        new = page(self.project / "new", "New review", "bracket", "new model")
        reply = self.site("add", str(new), "--site", str(opened))
        self.assertEqual(reply["brought_back"], [old_id])
        self.assertEqual(reply["page"], f"{old_id}-2")
        self.assertEqual(tree(opened / old_id), old_files)
        self.assertEqual(tree(opened), tree(self.pages))

    def test_a_page_that_differs_from_the_sites_copy_moves_to_a_new_id(self):
        first = page(self.project / "page", "Review", "bracket", "site model")
        opened = self.static_checkout("opened")
        page_id = self.site("add", str(first), "--site", str(opened))["page"]
        (self.pages / page_id / "models" / "part.golf-transfer.b64.txt").write_text("changed here")
        reply = self.site("pull", str(opened))
        self.assertEqual(reply["renamed"], {page_id: f"{page_id}-2"})
        self.assertEqual(tree(self.pages / page_id), tree(opened / page_id))
        self.assertEqual(
            (self.pages / f"{page_id}-2" / "models" / "part.golf-transfer.b64.txt").read_text(), "changed here"
        )

    def test_a_page_missing_files_here_is_taken_from_the_site(self):
        first = page(self.project / "page", "Review", "bracket", "model")
        opened = self.static_checkout("opened")
        page_id = self.site("add", str(first), "--site", str(opened))["page"]
        (self.pages / page_id / "page.js").unlink()
        reply = self.site("pull", str(opened))
        self.assertEqual((reply["brought_back"], reply["renamed"]), ([page_id], {}))
        self.assertEqual(tree(self.pages / page_id), tree(opened / page_id))

    def test_a_page_is_removed_here_and_from_the_site_without_touching_root_viewer(self):
        checkout = self.vinext_checkout("remove")
        public = checkout / "public"
        kept = self.site("add", str(page(self.project / "a", "Kept", "a", "a")), "--site", str(checkout))["page"]
        gone = self.site("add", str(page(self.project / "b", "Gone", "b", "b")), "--site", str(checkout))["page"]
        reply = self.site("remove", gone, "--site", str(checkout))
        self.assertEqual((reply["removed"], reply["pages"]), (gone, 1))
        self.assertTrue((public / kept).is_dir())
        self.assertFalse((public / gone).exists())
        self.assertEqual((public / "index.html").read_text(), SITE_STAGE)
        self.assertEqual([e["id"] for e in json.loads((public / "pages.json").read_text())], [kept])

    def test_reserved_and_setup_folders_are_kept_and_not_listed_as_pages(self):
        checkout = self.vinext_checkout("setup")
        public = checkout / "public"
        (public / "setup-check").mkdir()
        (public / "setup-check" / "index.html").write_text("<!doctype html><title>golf setup check</title>")
        (public / "setup-check" / "check-0123456789abcdef.js").write_text("window.GOLF_SETUP_CHECK = {};")
        (public / "setup-diagnose").mkdir()
        (public / "setup-diagnose" / "index.html").write_text("<!doctype html><title>golf setup diagnose</title>")
        check = tree(public / "setup-check")
        first = page(self.project / "page", "Bracket review", "bracket", "one")
        reply = self.site("add", str(first), "--site", str(checkout))
        self.assertEqual((reply["pages"], reply["brought_back"]), (1, []))
        self.assertEqual(tree(public / "setup-check"), check)
        self.assertEqual([e["id"] for e in json.loads((public / "pages.json").read_text())], [reply["page"]])
        self.assertFalse((public / "setup-diagnose").exists())

        for reserved in ("setup-check", "viewer", "api", "models", "analyses"):
            refused = self.site("remove", reserved, "--site", str(checkout), ok=False)
            self.assertIn(reserved, refused["error"])
        self.assertEqual(tree(public / "setup-check"), check)

    def test_a_file_outside_the_page_is_refused(self):
        bad = page(self.project / "page", "Review", "bracket", "model")
        (bad / "publish.json").write_text(json.dumps({"files": ["../golf_project.json"]}))
        reply = self.site("add", str(bad), ok=False)
        self.assertIn("../golf_project.json", reply["error"])
        self.assertFalse((self.pages / "pages.json").exists())


if __name__ == "__main__":
    unittest.main()
