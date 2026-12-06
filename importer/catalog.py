"""Transactional import of the MI catalogue, using only the Python standard library."""

import collections
import fcntl
import hashlib
import json
import re
import sqlite3
import time
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path, PurePosixPath

NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
RID = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
REQUIRED = {
    "Numer pytania",
    "Pytanie",
    "Odpowiedź A",
    "Odpowiedź B",
    "Odpowiedź C",
    "Poprawna odp",
    "Media",
    "Zakres struktury",
    "Liczba punktów",
    "Kategorie",
}
SCOPES = {
    "podstawowy": "basic",
    "specjalistyczny": "special",
    "specajlistyczny": "special",
}
SCHEMA = """
CREATE TABLE IF NOT EXISTS questions(id INTEGER PRIMARY KEY, rev TEXT NOT NULL, text TEXT NOT NULL,
 options TEXT NOT NULL, answer TEXT NOT NULL, scope TEXT NOT NULL, kind TEXT NOT NULL, points INTEGER NOT NULL,
 media TEXT NOT NULL, topic TEXT NOT NULL DEFAULT '', issue TEXT NOT NULL, active INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS question_pool ON questions(active,scope,points);
CREATE INDEX IF NOT EXISTS questions_media ON questions(media,active);
CREATE TABLE IF NOT EXISTS revisions(id INTEGER,rev TEXT,record TEXT NOT NULL,PRIMARY KEY(id,rev));
CREATE TABLE IF NOT EXISTS assets(name TEXT PRIMARY KEY,path TEXT NOT NULL DEFAULT '',status TEXT NOT NULL DEFAULT 'missing',
 sha256 TEXT, web_sha256 TEXT, bytes INTEGER, original_path TEXT, fingerprint TEXT NOT NULL DEFAULT '', details TEXT);
CREATE TABLE IF NOT EXISTS asset_versions(name TEXT, fingerprint TEXT,sha256 TEXT,web_sha256 TEXT,bytes INTEGER,
 original_path TEXT,path TEXT,details TEXT,PRIMARY KEY(name,fingerprint));
CREATE TABLE IF NOT EXISTS source_releases(stamp INTEGER PRIMARY KEY, signature TEXT NOT NULL, catalog_sha TEXT NOT NULL,
 meta TEXT NOT NULL, report TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS source_material_history(signature TEXT PRIMARY KEY, catalog_sha TEXT NOT NULL,
 first_seen INTEGER NOT NULL, latest_seen INTEGER NOT NULL, evidence TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS catalog_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1), stamp INTEGER);
CREATE TABLE IF NOT EXISTS source_rows(catalog_sha TEXT,sheet TEXT,id INTEGER,record TEXT NOT NULL,
 PRIMARY KEY(catalog_sha,sheet,id));
"""


def js(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":"), sort_keys=True)


def sha(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(2**20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def database(folder):
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    db = sqlite3.connect(folder / "prawko.sqlite", timeout=60)
    db.row_factory = sqlite3.Row
    db.execute("PRAGMA journal_mode=WAL")
    db.executescript(SCHEMA)
    return db


def unpack_sheet(archive, target, strings):
    headers = None
    with archive.open(target) as f:
        for _, row in ET.iterparse(f, events=("end",)):
            if row.tag != NS + "row":
                continue
            cells = {}
            for cell in row.findall(NS + "c"):
                column = re.match("[A-Z]+", cell.attrib["r"]).group()
                value = cell.findtext(NS + "v")
                kind = cell.get("t")
                if kind == "s":
                    value = strings[int(value)]
                elif kind == "inlineStr":
                    value = "".join(el.text or "" for el in cell.iter(NS + "t"))
                elif kind in (None, "n") and value:
                    value = float(value) if "." in value else int(value)
                cells[column] = value
            if headers is None:
                headers = {k: v for k, v in cells.items() if v}
                if len(set(headers.values())) != len(headers) or REQUIRED - set(
                    headers.values()
                ):
                    raise ValueError(f"Niepoprawne kolumny w {target}")
            else:
                yield {name: cells.get(col) for col, name in headers.items()}
            row.clear()
    if headers is None:
        raise ValueError(f"Pusty arkusz {target}")


def workbook(path):
    with zipfile.ZipFile(path) as book:
        strings = []
        if "xl/sharedStrings.xml" in book.namelist():
            root = ET.fromstring(book.read("xl/sharedStrings.xml"))
            strings = ["".join(t.text or "" for t in s.iter(NS + "t")) for s in root]
        rels = {
            el.get("Id"): el.get("Target")
            for el in ET.fromstring(book.read("xl/_rels/workbook.xml.rels"))
        }
        sheet_rows = {}
        for sheet in ET.fromstring(book.read("xl/workbook.xml")).iter(NS + "sheet"):
            name = sheet.get("name")
            if name in ("katalog", "W trakcie weryfikacji"):
                target = rels[sheet.get(RID)]
                target = (
                    target.lstrip("/") if target.startswith("/") else "xl/" + target
                )
                sheet_rows[name] = list(unpack_sheet(book, target, strings))
        if "katalog" not in sheet_rows:
            raise ValueError("Brak arkusza katalog")
        return sheet_rows


def members(zips):
    refs, sizes = {}, []
    for path in zips:
        count = 0
        with zipfile.ZipFile(path) as z:
            for info in z.infolist():
                if info.is_dir():
                    continue
                count += 1
                name = PurePosixPath(info.filename).name
                fingerprint = f"{info.CRC:08x}-{info.file_size}"
                if name in refs:
                    raise ValueError(f"Kolizja dokładnej nazwy medium: {name}")
                refs[name] = {
                    "fingerprint": fingerprint,
                    "archive": str(path),
                    "member": info.filename,
                }
        sizes.append(count)
    return refs, sizes


def parse(record, index):
    key = str(record["Poprawna odp"]).strip().upper()
    if key not in ("T", "N", "A", "B", "C"):
        raise ValueError("Nieznany klucz")
    kind = "TN" if key in ("T", "N") else "ABC"
    alternatives = {k: record["Odpowiedź " + k] or "" for k in "ABC"}
    if kind == "ABC" and any(not o.strip() for o in alternatives.values()):
        raise ValueError("Brak wariantu ABC")
    if kind == "TN" and any(o.strip() for o in alternatives.values()):
        raise ValueError("Warianty ABC z kluczem binarnym")
    options = alternatives if kind == "ABC" else {"T": "Tak", "N": "Nie"}
    scope_raw = record["Zakres struktury"]
    scope = SCOPES[scope_raw.strip().lower()]
    points = int(record["Liczba punktów"])
    if points not in (1, 2, 3) or str(points) != str(record["Liczba punktów"]).strip():
        raise ValueError("Niepoprawna liczba punktów")
    media = record["Media"] or ""
    if media and (
        PurePosixPath(media).name != media or "\\" in media or "\x00" in media
    ):
        raise ValueError("Nieprawidłowa nazwa medium")
    fingerprint = index.get(media, {}).get("fingerprint", "")
    q = {
        "id": int(record["Numer pytania"]),
        "text": record["Pytanie"],
        "options": options,
        "answer": key,
        "scope": scope,
        "points": points,
        "kind": kind,
        "media": media,
        "mediaFingerprint": fingerprint,
    }
    rev = hashlib.sha256(js(q).encode()).hexdigest()
    q.update(
        {
            "issue": "Niespójność zakresu i formatu odpowiedzi w katalogu MI."
            if (scope == "basic") != (kind == "TN")
            else "",
            "officialScopeRaw": scope_raw,
            "raw": record,
            "rev": rev,
        }
    )
    return q


def prepare(rows, index):
    source, active, counts = [], {}, collections.Counter()
    for sheet, records in rows.items():
        seen = set()
        for raw in records:
            number, wording = raw["Numer pytania"], raw["Pytanie"]
            if not number and not wording:
                if any(v not in (None, "") for k, v in raw.items() if k != "Lp"):
                    raise ValueError(f"Niekompletny wiersz w {sheet}")
                counts[sheet + "_empty"] += 1
                continue
            if not number or not wording or not wording.strip():
                raise ValueError(f"Niekompletny wiersz w {sheet}, nr {number}")
            i = int(number)
            if i < 1 or str(i) != str(number).strip():
                raise ValueError(f"Niepoprawny numer pytania {number}")
            if i in seen:
                raise ValueError(f"Powtórzony numer {i} w {sheet}")
            seen.add(i)
            source.append((sheet, i, js(raw)))
            counts[sheet] += 1
            if "B" not in re.split(r"[,;\s]+", str(raw["Kategorie"]).strip().upper()):
                continue
            counts[sheet + "_B"] += 1
            if sheet == "katalog":
                try:
                    active[i] = parse(raw, index)
                except (KeyError, ValueError) as err:
                    raise ValueError(f"ID {i}: {err}") from err
    if not active:
        raise ValueError("Brak aktywnych pytań B")
    return source, active, counts


def differences(published, incoming):
    delta = {"added": [], "changed": [], "restored": [], "removed": []}
    for number in sorted(incoming):
        if number not in published:
            delta["added"].append(number)
        elif not published[number]["active"]:
            delta["restored"].append(number)
        elif published[number]["rev"] != incoming[number]["rev"]:
            delta["changed"].append(number)
    delta["removed"] = sorted(
        i for i, row in published.items() if row["active"] and i not in incoming
    )
    return delta


def import_catalog(
    folder, path, zips=(), meta=None, verified_versions=(), require_ready=True
):
    folder, path = Path(folder), Path(path)
    index, sizes = members(zips)
    source, active, counts = prepare(workbook(path), index)
    digest = sha(path)
    db = database(folder)
    try:
        db.execute("BEGIN IMMEDIATE")
        for record in verified_versions:
            db.execute(
                "INSERT OR REPLACE INTO asset_versions VALUES(?,?,?,?,?,?,?,?)",
                tuple(record),
            )
        if not zips:
            # Local XLSX-only operation preserves already established media identities.
            existing = {
                r["name"]: {"fingerprint": r["fingerprint"]}
                for r in db.execute("SELECT name,fingerprint FROM assets")
            }
            for i, q in list(active.items()):
                active[i] = parse(q["raw"], existing)
        signature = hashlib.sha256(
            js([digest, sorted((i, q["rev"]) for i, q in active.items())]).encode()
        ).hexdigest()
        previous = db.execute(
            "SELECT r.* FROM source_releases r JOIN catalog_state s ON s.stamp=r.stamp"
        ).fetchone()
        absent = sorted(
            {
                q["media"]
                for q in active.values()
                if q["media"] and q["media"] not in index
            }
        )
        if previous and zips and absent:
            raise ValueError(
                f"Niekompletny manifest archiwów: brakuje {len(absent)} wymaganych nazw"
            )
        if previous and previous["signature"] == signature:
            report = json.loads(previous["report"])
            for record in verified_versions:
                name, fp, original_sha, web_sha, size, original, web, details = tuple(
                    record
                )
                db.execute(
                    """UPDATE assets SET path=?,status='ready',sha256=?,web_sha256=?,bytes=?,original_path=?,details=?
                    WHERE name=? AND fingerprint=?""",
                    (web, original_sha, web_sha, size, original, details, name, fp),
                )
            if meta:
                old_meta = json.loads(previous["meta"])
                old_archives = {
                    a.get("sha256"): a
                    for a in old_meta.get("archives", [])
                    if a.get("sha256")
                }
                meta = {**old_meta, **{k: v for k, v in meta.items() if v is not None}}
                if meta.get("archives"):
                    meta["archives"] = [
                        {**old_archives.get(a.get("sha256"), {}), **a}
                        for a in meta["archives"]
                    ]
                report["source"] = meta
                db.execute(
                    "UPDATE source_releases SET meta=?,report=? WHERE stamp=?",
                    (js(meta), js(report), previous["stamp"]),
                )
        else:
            old = {
                r["id"]: r for r in db.execute("SELECT id,rev,active FROM questions")
            }
            delta = differences(old, active)
            for i, q in active.items():
                db.execute(
                    "INSERT OR IGNORE INTO revisions(id,rev,record) VALUES(?,?,?)",
                    (i, q["rev"], js(q)),
                )
                db.execute(
                    """INSERT INTO questions(id,rev,text,options,answer,scope,kind,points,media,issue,active)
                    VALUES(?,?,?,?,?,?,?,?,?,?,1) ON CONFLICT(id) DO UPDATE SET rev=excluded.rev,text=excluded.text,
                    options=excluded.options,answer=excluded.answer,scope=excluded.scope,kind=excluded.kind,points=excluded.points,
                    media=excluded.media,issue=excluded.issue,active=1,
                    topic=CASE WHEN excluded.rev=questions.rev THEN questions.topic ELSE '' END""",
                    (
                        i,
                        q["rev"],
                        q["text"],
                        json.dumps(q["options"], ensure_ascii=False),
                        q["answer"],
                        q["scope"],
                        q["kind"],
                        q["points"],
                        q["media"],
                        q["issue"],
                    ),
                )
            db.executemany(
                "UPDATE questions SET active=0 WHERE id=?",
                ((i,) for i in delta["removed"]),
            )
            refs = {
                q["media"]: q["mediaFingerprint"] for q in active.values() if q["media"]
            }
            for name, fp in refs.items():
                db.execute(
                    """INSERT INTO assets(name,fingerprint) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET
                 path='',status='missing',sha256=NULL,web_sha256=NULL,bytes=NULL,original_path=NULL,details=NULL,fingerprint=excluded.fingerprint
                 WHERE assets.fingerprint!=excluded.fingerprint""",
                    (name, fp),
                )
                version = db.execute(
                    "SELECT * FROM asset_versions WHERE name=? AND fingerprint=?",
                    (name, fp),
                ).fetchone()
                if version:
                    db.execute(
                        """UPDATE assets SET path=?,status='ready',sha256=?,web_sha256=?,bytes=?,original_path=?,details=? WHERE name=?""",
                        (
                            version["path"],
                            version["sha256"],
                            version["web_sha256"],
                            version["bytes"],
                            version["original_path"],
                            version["details"],
                            name,
                        ),
                    )
            db.executemany(
                "INSERT OR IGNORE INTO source_rows VALUES(?,?,?,?)",
                ((digest,) + row for row in source),
            )
            stamp = int(time.time() * 1000000)
            report = {
                "catalog_sha": digest,
                "source": meta or {"local": path.name},
                "imported_at": stamp / 1000000,
                "active": len(active),
                "sheets": dict(counts),
                "diff": delta,
                "archive_members": sizes,
                "format": dict(collections.Counter(q["kind"] for q in active.values())),
                "scope": dict(collections.Counter(q["scope"] for q in active.values())),
                "media_types": dict(
                    collections.Counter(
                        Path(q["media"]).suffix.lower() or "none"
                        for q in active.values()
                    )
                ),
                "unique_media": len(refs),
                "missing_from_archive": sorted(set(refs) - set(index))
                if zips
                else None,
                "scope_issues": sorted(i for i, q in active.items() if q["issue"]),
                "transformations": [
                    "Kategorie: tokeny oddzielone przecinkiem, średnikiem lub białym znakiem",
                    "ID, punkty: liczby całkowite",
                    "Zakres: małe litery, jawna mapa PODSTAWOWY / SPECJALISTYCZNY / Specajlistyczny",
                    "Klucz: wielkie litery; T i N wyświetlane jako Tak i Nie",
                    "Brak medium: null lub pusty tekst",
                ],
            }
            db.execute(
                "INSERT INTO source_releases VALUES(?,?,?,?,?)",
                (stamp, signature, digest, js(meta or {}), js(report)),
            )
            db.execute("INSERT OR REPLACE INTO catalog_state VALUES(1,?)", (stamp,))
        observed = meta or report["source"]
        release_archives = observed.get("archives", [])
        if release_archives and all(a.get("sha256") for a in release_archives):
            file_signature = hashlib.sha256(
                js([digest, [a["sha256"] for a in release_archives]]).encode()
            ).hexdigest()
            observed_at = int(time.time())
            db.execute(
                """INSERT INTO source_material_history VALUES(?,?,?,?,?)
                ON CONFLICT(signature) DO UPDATE SET latest_seen=excluded.latest_seen,evidence=excluded.evidence""",
                (file_signature, digest, observed_at, observed_at, js(observed)),
            )
        if require_ready:
            missing = db.execute("""SELECT count(*) FROM questions q LEFT JOIN assets a ON a.name=q.media
                WHERE q.active=1 AND q.media!='' AND COALESCE(a.status,'missing')!='ready'""").fetchone()[
                0
            ]
            if missing:
                raise ValueError(
                    f"Nie przygotowano wymaganych multimediów dla {missing} pytań"
                )
        db.commit()
        write_report(folder, db)
        return report
    finally:
        db.close()


def write_report(folder, db):
    # Readers always see a complete document, generated from one SQLite snapshot.
    with (Path(folder) / "import-report.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        db.execute("BEGIN")
        try:
            _write_report(folder, db)
        finally:
            db.rollback()


def _write_report(folder, db):
    row = db.execute(
        "SELECT report FROM source_releases JOIN catalog_state USING(stamp)"
    ).fetchone()
    if not row:
        return
    report = json.loads(row[0])
    report["media_readiness"] = dict(
        db.execute("""SELECT status,COUNT(*) FROM assets WHERE name IN
       (SELECT media FROM questions WHERE active=1 AND media!='') GROUP BY status""").fetchall()
    )
    report["distinct_media_by_type"] = {}
    for (
        kind,
        total,
        ready,
        size,
    ) in db.execute("""SELECT CASE WHEN lower(a.name) LIKE '%.wmv' THEN 'video' ELSE 'photo' END AS kind,
        count(*),sum(a.status='ready'),sum(CASE WHEN a.status='ready' THEN a.bytes ELSE 0 END)
        FROM assets a WHERE EXISTS(SELECT 1 FROM questions q WHERE q.active=1 AND q.media=a.name)
        GROUP BY kind"""):
        report["distinct_media_by_type"][kind] = {
            "expected": total,
            "ready": ready,
            "web_bytes": size,
        }
    report["video_decoder_counts"] = dict(
        db.execute("""SELECT COALESCE(json_extract(a.details,'$.web.decoder'),'FFmpeg/libavcodec'),count(*)
        FROM assets a WHERE a.status='ready' AND lower(a.name) LIKE '%.wmv'
        AND EXISTS(SELECT 1 FROM questions q WHERE q.active=1 AND q.media=a.name)
        GROUP BY 1""")
    )
    report["media_notes"] = []
    report["media_errors"] = []
    for media in db.execute("""SELECT a.name,a.details,a.status,group_concat(q.id) AS ids FROM assets a
        JOIN questions q ON q.media=a.name AND q.active=1 GROUP BY a.name"""):
        details = json.loads(media["details"] or "{}")
        if details.get("change") or details.get("note"):
            report["media_notes"].append(
                {
                    "name": media["name"],
                    "ids": [int(v) for v in media["ids"].split(",")],
                    "change": details.get("change"),
                    "note": details.get("note"),
                }
            )
        if media["status"] == "error":
            report["media_errors"].append(
                {
                    "name": media["name"],
                    "ids": [int(v) for v in media["ids"].split(",")],
                    "reason": details.get("error"),
                }
            )
    path = Path(folder) / "import-report.json"
    tmp = path.with_suffix(f".{time.time_ns()}.tmp")
    tmp.write_text(json.dumps(report, ensure_ascii=False, indent=2))
    tmp.replace(path)
