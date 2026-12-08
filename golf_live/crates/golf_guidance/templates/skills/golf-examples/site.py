# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Manage sub-pages on the project's ChatGPT Site; run from the golf project root.

`add PAGE --site CHECKOUT` adds a prepared or custom HTML page folder as a managed subfolder under
the Site's static root (`CHECKOUT/public/` for a Vinext Worker Site, or `CHECKOUT/dist/` / `CHECKOUT`
for a static Site), pulls any sub-pages already on the Site into `build/site/dist`, and atomically
updates `pages.json` so the live root viewer's top bar links to every page.

`pull CHECKOUT` brings sub-pages from the Site into `build/site/dist`.
`remove ID --site CHECKOUT` removes one managed sub-page when the user asks.

Only validated managed sub-page folders and `pages.json` are modified inside CHECKOUT: the root live
viewer (`index.html`, `viewer/`), Worker routes (`app/`, `worker/`, `db/`, `drizzle/`), static
snapshots (`state.json`, `models/`, `analyses/`), `setup-check/`, starter config and `.git` are
never overwritten or deleted.
"""

import argparse
import datetime
import filecmp
import html
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import sys

PAGES = Path("build/site/dist")
LIST = "pages.json"
ID = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
# Folders owned by golf setup, the live root viewer or the Worker API — never managed sub-pages.
SETUP = frozenset({"setup-check", "setup-diagnose"})
RESERVED = frozenset({"api", "viewer", "golf", "files", "models", "analyses", "setup-check", "setup-diagnose"})
KEPT = "setup-check"
DIAGNOSE = "setup-diagnose"


def resolve_site_root(site: Path) -> Path:
    """Locate the same asset folder as golf site init and golf site snapshot."""
    if site.name in ("public", "dist"):
        return site
    if (site / "public").is_dir() or (site / "worker").is_dir() or (site / "vite.config.ts").is_file():
        return site / "public"
    return site / "dist"


def page_folders(root: Path) -> list[str]:
    if not root.is_dir():
        return []
    return sorted(
        p.name
        for p in root.iterdir()
        if p.is_dir()
        and not p.is_symlink()
        and p.name not in RESERVED
        and ID.fullmatch(p.name)
        and not (p / "index.html").is_symlink()
        and (p / "index.html").is_file()
    )


def private_entries(folder: str, names: list[str]) -> list[str]:
    return [name for name in names if name == ".golf-private" or (Path(folder) / name).is_symlink()]


def keep_check_page(dist: Path, site_root: Path) -> None:
    """Keeps a copy of golf setup's check page in `dist` when present on the Site."""
    if (site_root / KEPT).is_dir() and not (site_root / KEPT).is_symlink():
        shutil.rmtree(dist / KEPT, ignore_errors=True)
        shutil.copytree(site_root / KEPT, dist / KEPT, ignore=private_entries)


def read_list(root: Path) -> list[dict]:
    try:
        entries = json.loads((root / LIST).read_text())
    except (OSError, ValueError):
        return []
    return [
        e
        for e in entries
        if isinstance(e, dict) and isinstance(e.get("id"), str) and e["id"] not in RESERVED and ID.fullmatch(e["id"])
    ]


def title_of(page: Path) -> str:
    found = re.search(r"<title>(.*?)</title>", (page / "index.html").read_text(errors="replace"), re.S | re.I)
    return html.unescape(found.group(1).strip()) if found else page.name


def free_id(dist: Path, wanted: str, taken: set[str] = frozenset()) -> str:
    base = wanted if wanted not in RESERVED else f"page-{wanted}"
    number, candidate = 1, base
    while (dist / candidate).exists() or candidate in taken or candidate in RESERVED:
        number += 1
        candidate = f"{base}-{number}"
    return candidate


def same_files(a: Path, b: Path) -> bool:
    """Whether every file in `a` is in `b` with the same bytes."""
    return all(
        (b / f.relative_to(a)).is_file() and filecmp.cmp(f, b / f.relative_to(a), shallow=False)
        for f in a.rglob("*")
        if f.is_file()
    )


def atomic_write_text(path: Path, text: str) -> None:
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    tmp.write_text(text)
    os.replace(tmp, path)


def normalize_entries(root: Path, entries: list[dict]) -> list[dict]:
    known = {
        e["id"]: e
        for e in entries
        if e["id"] not in RESERVED and ID.fullmatch(e["id"]) and (root / e["id"] / "index.html").is_file()
    }
    for name in page_folders(root):
        known.setdefault(name, {"id": name, "title": title_of(root / name), "added": ""})
    return sorted(known.values(), key=lambda e: (e.get("added") or "", e["id"]), reverse=True)


def write_pages_list(root: Path, entries: list[dict]) -> list[dict]:
    pages = normalize_entries(root, entries)
    atomic_write_text(root / LIST, json.dumps(pages, indent=2) + "\n")
    return pages


def sync_managed_pages(dist: Path, site_root: Path, *, remove_id: str | None = None) -> list[dict]:
    """Synchronizes only validated managed sub-page folders and `pages.json` into `site_root`.

    Never modifies or deletes root viewer files (`index.html`, `viewer/`, `state.json`, `models/`,
    `analyses/`), `setup-check/`, API routes, or unrelated Site files. Cleans up transient
    `setup-diagnose/` if present.
    """
    site_root.mkdir(parents=True, exist_ok=True)
    if remove_id and remove_id not in RESERVED and ID.fullmatch(remove_id):
        target = site_root / remove_id
        if target.is_dir():
            shutil.rmtree(target)
    if (site_root / DIAGNOSE).is_dir():
        shutil.rmtree(site_root / DIAGNOSE)
    for name in page_folders(dist):
        dst = site_root / name
        if not dst.exists() or not same_files(dist / name, dst) or not same_files(dst, dist / name):
            if dst.exists():
                shutil.rmtree(dst)
            shutil.copytree(dist / name, dst, ignore=private_entries)
    entries = read_list(dist)
    return write_pages_list(site_root, entries)


def pull(dist: Path, site_root: Path) -> dict:
    """Copies into `dist` each managed sub-page of `site` it lacks. A page of the same id whose
    files differ keeps its id on the Site; the local copy moves to a new id."""
    brought, renamed = [], {}
    keep_check_page(dist, site_root)
    entries = {e["id"]: e for e in read_list(dist)}
    site_entries = {e["id"]: e for e in read_list(site_root)}
    for name in page_folders(site_root):
        here = dist / name
        if here.exists() and not same_files(site_root / name, here):
            if same_files(here, site_root / name):
                shutil.rmtree(here)
            else:
                moved = free_id(dist, name, set(page_folders(site_root)))
                here.rename(dist / moved)
                renamed[name] = moved
                if name in entries:
                    entries[moved] = {**entries.pop(name), "id": moved}
        if not here.exists():
            shutil.copytree(site_root / name, here, ignore=private_entries)
            brought.append(name)
        entries[name] = (
            site_entries.get(name) or entries.get(name) or {"id": name, "title": title_of(here), "added": ""}
        )
    write_pages_list(dist, list(entries.values()))
    return {"brought_back": brought, "renamed": renamed, "site_root": str(site_root)}


def remove(dist: Path, page_id: str, site: Path) -> dict:
    site_root = resolve_site_root(site)
    pulled = pull(dist, site_root)
    if page_id in RESERVED or not ID.fullmatch(page_id) or not (dist / page_id).is_dir():
        raise ValueError(f"no managed page {page_id!r} in {dist} or on the Site")
    shutil.rmtree(dist / page_id)
    write_pages_list(dist, read_list(dist))
    sync_managed_pages(dist, site_root, remove_id=page_id)
    return {"removed": page_id, "pages": len(page_folders(dist)), **pulled}


def page_files(page: Path) -> list[str]:
    """Files to copy for a page folder: `index.html` plus `publish.json`'s `files` when present,
    or every regular file under `page` for custom HTML pages without `publish.json`."""
    if (
        ".golf-private" in page.resolve().parts
        or (page / "index.html").is_symlink()
        or not (page / "index.html").is_file()
    ):
        raise ValueError(f"{page} has no index.html")
    manifest = page / "publish.json"
    if manifest.is_file():
        files = json.loads(manifest.read_text())["files"]
        for name in files:
            path = PurePosixPath(name)
            resolved = (page / name).resolve()
            if (
                path.is_absolute()
                or ".." in path.parts
                or ".golf-private" in resolved.parts
                or not resolved.is_relative_to(page.resolve())
                or not resolved.is_file()
            ):
                raise ValueError(f"publish.json lists {name!r}, which is not a file inside {page}")
        return ["index.html", *files]
    root_real = page.resolve()
    collected = []
    for item in sorted(page.rglob("*")):
        if not item.is_file() or item.is_symlink():
            continue
        rel = item.relative_to(page)
        if any(part.startswith(".") for part in rel.parts):
            continue
        if rel.as_posix() in ("artifact.html", "publish.json"):
            continue
        if not item.resolve().is_relative_to(root_real):
            raise ValueError(f"{rel} escapes {page}")
        collected.append(rel.as_posix())
    return collected


def page_id(page: Path, files: list[str], today: str, custom_id: str | None = None) -> str:
    """`<date>-<slug>`, from `--id`, `review.json`, `spin.json`, the folder name or `<title>`."""
    data_id = custom_id
    if not data_id:
        for name in ("review.json", "spin.json"):
            if name in files:
                data = json.loads((page / name).read_text())
                data_id = str(data.get("id") or name.removesuffix(".json"))
                break
    if not data_id:
        data_id = page.name if page.name not in ("", ".", "page", "dist") else title_of(page)
    slug = "-".join(re.findall(r"[a-z0-9]+", data_id.lower()))[:40].strip("-") or "page"
    return f"{today}-{slug}"


def add(
    dist: Path,
    page: Path,
    site: Path | None,
    now: datetime.datetime,
    *,
    custom_id: str | None = None,
    custom_title: str | None = None,
) -> dict:
    files = page_files(page)
    dist.mkdir(parents=True, exist_ok=True)
    site_root = resolve_site_root(site) if site else None
    if site_root:
        site_root.mkdir(parents=True, exist_ok=True)
    pulled = pull(dist, site_root) if site_root else {"brought_back": [], "renamed": {}}
    taken = set(page_folders(site_root)) if site_root else set()
    new = free_id(dist, page_id(page, files, now.date().isoformat(), custom_id), taken)
    for name in files:
        target = dist / new / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(page / name, target)
    title = (custom_title or "").strip() or title_of(dist / new)
    entries = read_list(dist) + [{"id": new, "title": title, "added": now.isoformat(timespec="seconds")}]
    write_pages_list(dist, entries)
    if site_root:
        sync_managed_pages(dist, site_root)
    return {"page": new, "path": f"{new}/", "title": title, "pages": len(page_folders(dist)), **pulled}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    adding = commands.add_parser("add", help="add a prepared or custom HTML page folder")
    adding.add_argument("page", type=Path)
    adding.add_argument(
        "--site",
        type=Path,
        help="the Site's checkout folder (uses public/ for Vinext Sites, or dist/ for static Sites)",
    )
    adding.add_argument("--id", dest="custom_id", help="optional short slug for a custom page")
    adding.add_argument("--title", dest="custom_title", help="optional link title for the Site's top pages bar")
    pulling = commands.add_parser("pull", help="bring back the managed sub-pages of a Site checkout")
    pulling.add_argument("site", type=Path)
    removing = commands.add_parser("remove", help="take a managed sub-page off, when the user asks")
    removing.add_argument("page_id")
    removing.add_argument("--site", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "add":
            reply = add(
                PAGES,
                args.page,
                args.site,
                datetime.datetime.now(datetime.timezone.utc),
                custom_id=args.custom_id,
                custom_title=args.custom_title,
            )
        elif args.command == "remove":
            reply = remove(PAGES, args.page_id, args.site)
        else:
            PAGES.mkdir(parents=True, exist_ok=True)
            reply = pull(PAGES, resolve_site_root(args.site))
    except (OSError, ValueError, KeyError) as error:
        print(json.dumps({"error": str(error)}))
        sys.exit(1)
    print(json.dumps(reply, indent=2))
