"""Discover official catalogue links, inspect the candidate and persist check results."""

import fcntl
import hashlib
import json
import re
import tempfile
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from html.parser import HTMLParser
from pathlib import Path
from .catalog import database, prepare, sha, workbook
from .download import metadata

PAGES = [
    "https://www.gov.pl/web/infrastruktura/prawo-jazdy",
    "https://www.gov.pl/web/infrastruktura/jak-uzyskac-prawo-jazdy",
]


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.anchor = None

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            attrs = dict(attrs)
            self.anchor = [attrs.get("href", ""), attrs.get("aria-label", "")]

    def handle_data(self, data):
        if self.anchor is not None:
            self.anchor[1] += data

    def handle_endtag(self, tag):
        if tag == "a" and self.anchor is not None:
            self.links.append(self.anchor)
            self.anchor = None


def discover(page):
    with urllib.request.urlopen(page, timeout=30) as resp:
        parser = Links()
        parser.feed(resp.read().decode("utf-8"))
    result = {}
    for href, text in parser.links:
        label = " ".join(text.replace("\u200b", "").split()).lower()
        kind = None
        if "xlsx" in label and ("katalog" in label or "baza pytań" in label):
            kind = "catalog"
        elif "multimedia do pytań" in label:
            kind = "part2" if re.search(r"cz\.?\s*2", label) else "part1"
        if kind:
            url = urllib.parse.urljoin(page, href)
            if urllib.parse.urlsplit(url).hostname not in (
                "gov.pl",
                "www.gov.pl",
            ) or not url.startswith("https://"):
                raise ValueError(f"Nieoczekiwany adres MI: {url}")
            if kind in result and result[kind] != url:
                raise ValueError(f"Niejednoznaczne źródło {kind} na {page}")
            result[kind] = url
    if set(result) != {"catalog", "part1", "part2"}:
        raise ValueError(f"Brak oczekiwanych odsyłaczy na {page}")
    return result


def timestamp():
    return datetime.now(timezone.utc).isoformat()


def catalog_path(folder, digest):
    return Path(folder) / "cache" / (digest + ".xlsx")


def check(folder="data"):
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    with (folder / "source-check.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        return _check(folder)


def _check(folder):
    cache = folder / "cache"
    cache.mkdir(exist_ok=True)
    state_file = folder / "source-check.json"
    state = (
        json.loads(state_file.read_text())
        if state_file.exists()
        else {"checked_at": None}
    )
    state.update(attempted_at=timestamp(), error=None)
    try:
        pages = {page: discover(page) for page in PAGES}
        first, second = pages.values()
        if first["catalog"] != second["catalog"]:
            raise ValueError(
                "Strony MI podają odmienne odsyłacze XLSX. Wymagana weryfikacja wydania."
            )
        catalog = metadata(first["catalog"])
        with urllib.request.urlopen(first["catalog"], timeout=45) as response:
            payload = response.read(32 * 1024 * 1024 + 1)
        if len(payload) != catalog["bytes"] or len(payload) > 32 * 1024 * 1024:
            raise ValueError("Nieoczekiwany rozmiar katalogu XLSX")
        digest = hashlib.sha256(payload).hexdigest()
        candidate = catalog_path(folder, digest)
        if not candidate.exists() or sha(candidate) != digest:
            with tempfile.NamedTemporaryFile(dir=cache, delete=False) as f:
                f.write(payload)
            Path(f.name).replace(candidate)
        version = re.search(
            r"(0[1-9]|1[0-2])(20\d\d)\.xlsx$", catalog["filename"] or "", re.I
        )
        catalog.update(
            sha256=digest, release_label="/".join(version.groups()) if version else None
        )
        db = database(folder)
        try:
            old = db.execute(
                "SELECT catalog_sha,meta FROM source_releases JOIN catalog_state USING(stamp)"
            ).fetchone()
            old_meta = json.loads(old["meta"]) if old else {}
            catalog["changed"] = not old or old["catalog_sha"] != digest
            active = {
                r["id"]: r for r in db.execute("SELECT id,rev,active FROM questions")
            }
            refs = {
                r["name"]: {"fingerprint": r["fingerprint"]}
                for r in db.execute("SELECT name,fingerprint FROM assets")
            }
            _, parsed, _ = prepare(workbook(candidate), refs)
            diff = {"added": [], "restored": [], "changed": [], "removed": []}
            for i, q in parsed.items():
                status = (
                    "added"
                    if i not in active
                    else "restored"
                    if not active[i]["active"]
                    else "changed"
                    if active[i]["rev"] != q["rev"]
                    else None
                )
                if status:
                    diff[status].append(i)
            diff["removed"] = [
                i for i, row in active.items() if row["active"] and i not in parsed
            ]
        finally:
            db.close()
        archives = [metadata(first[k]) for k in ("part1", "part2")]
        for i, arch in enumerate(archives):
            prev = old_meta.get("archives", [])
            arch["changed"] = not (
                len(prev) > i
                and all(
                    arch[k] == prev[i].get(k)
                    for k in ("url", "bytes", "etag", "modified")
                )
            )
        state.update(
            pages=pages,
            catalog=catalog,
            archives=archives,
            diff=diff,
            checked_at=timestamp(),
        )
    except Exception as err:
        state["error"] = str(err)
        raise
    finally:
        tmp = state_file.with_suffix(".tmp")
        tmp.write_text(json.dumps(state, ensure_ascii=False, indent=2))
        tmp.replace(state_file)
    return state
