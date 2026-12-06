"""Lokalny serwer Prawko B. Bez zewnętrznych usług i kont."""

import argparse
import contextlib
import hmac
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import mimetypes
import os
from pathlib import Path
import re
import secrets
import sqlite3
import sys
import traceback
from urllib.parse import parse_qs, unquote, urlsplit

import editorial

ROOT = Path(__file__).resolve().parent
DATA = editorial.DATA
WEB = ROOT / "web"
ORIGIN = os.getenv("PRAWKO_ORIGIN", "").rstrip("/")
ALLOWED_HOSTS = {"localhost", "127.0.0.1", "::1"}
if ORIGIN:
    ALLOWED_HOSTS.add(urlsplit(ORIGIN).hostname)
MAX_BODY = 48 * 1024 * 1024
ATTRIBUTION = (
    "Pytania, odpowiedzi i przypisane materiały: Ministerstwo Infrastruktury, gov.pl. "
    "Zmiany techniczne obejmują wybór kategorii B, normalizację pól oraz konwersję filmów do MP4. "
    "Tematy i wyjaśnienia pochodzą od redakcji Prawko B."
)
SOURCE_URL = "https://www.gov.pl/web/infrastruktura/prawo-jazdy"


def connect():
    db = sqlite3.connect(DATA / "prawko.sqlite", timeout=30)
    db.row_factory = sqlite3.Row
    db.execute("PRAGMA foreign_keys=ON")
    return db


def token():
    value = os.getenv("PRAWKO_ADMIN_TOKEN")
    if value:
        return value
    path = DATA / ".admin-token"
    if not path.exists():
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except FileExistsError:
            pass
        else:
            with os.fdopen(fd, "w") as file:
                file.write(secrets.token_urlsafe(32))
    return path.read_text().strip()


def read_report(db):
    value = db.execute(
        "SELECT report FROM source_releases JOIN catalog_state USING(stamp)"
    ).fetchone()
    report = json.loads(value[0]) if value else {}
    path = DATA / "import-report.json"
    if path.exists():
        detailed = json.loads(path.read_text())
        if detailed.get("catalog_sha") == report.get("catalog_sha") and detailed.get(
            "imported_at"
        ) == report.get("imported_at"):
            return detailed
    return report


def info(db, report):
    source = report.get("source", {})
    counts = dict(
        db.execute("""SELECT status,COUNT(*) FROM assets WHERE name IN
        (SELECT media FROM questions WHERE active AND media!='') GROUP BY status""")
    )
    checked = DATA / "source-check.json"
    state = json.loads(checked.read_text()) if checked.exists() else {}
    return {
        "release": source.get("release_label"),
        "checkedAt": state.get("checked_at")
        or (
            editorial.dt.datetime.fromtimestamp(
                source["checked_at"], editorial.dt.timezone.utc
            ).isoformat()
            if isinstance(source.get("checked_at"), (float, int))
            else source.get("checked_at")
        ),
        "source": SOURCE_URL,
        "attribution": ATTRIBUTION,
        "total": report.get("active", 0),
        "mediaReady": counts.get("ready", 0),
        "mediaTotal": sum(counts.values()),
        "content": editorial.coverage(db),
    }


def review_question(db, qid):
    from learning import public_question

    row = db.execute(
        """SELECT q.*, a.fingerprint AS asset_version, a.sha256 AS media_hash
                        FROM questions q LEFT JOIN assets a ON a.name=q.media
                        WHERE q.id=? AND q.active=1""",
        (qid,),
    ).fetchone()
    if not row:
        raise LookupError("Nie znaleziono aktywnego pytania o tym numerze.")
    record = dict(row)
    q = public_question(db, record)
    q.update(answer=record["answer"], mediaSha256=record["media_hash"])
    work = {"state": "awaiting", "reason": "", "candidate": None, "evidence": []}
    if db.execute("SELECT 1 FROM sqlite_master WHERE name='editorial_work'").fetchone():
        checkpoint = db.execute(
            """SELECT state,reason,candidate,evidence FROM editorial_work
                                   WHERE id=? AND rev=?""",
            (qid, record["rev"]),
        ).fetchone()
        if checkpoint:
            work.update(
                state=checkpoint["state"],
                reason=checkpoint["reason"],
                candidate=json.loads(checkpoint["candidate"] or "null"),
                evidence=json.loads(checkpoint["evidence"]),
            )
    if (
        work["candidate"]
        and db.execute(
            "SELECT 1 FROM sqlite_master WHERE name='editorial_trials'"
        ).fetchone()
    ):
        attempt = db.execute(
            """SELECT evidence FROM editorial_trials WHERE id=? AND rev=?
                                ORDER BY seq DESC LIMIT 1""",
            (qid, record["rev"]),
        ).fetchone()
        if attempt and attempt[0]:
            work["evidence"] = json.loads(attempt[0])
        else:
            work["reason"] += (
                " Archiwalna próba bez zapisanej listy źródeł. Sprawdź propozycje źródeł od początku."
            )
    return {
        "question": q,
        "explanation": editorial.explanation(db, qid, record["rev"]),
        "work": work,
    }


def byte_range(header, size):
    if not header:
        return 0, size - 1
    match = re.fullmatch(r"bytes=(\d*)-(\d*)", header.strip())
    if not match or not any(match.groups()):
        raise ValueError
    start, end = match.groups()
    if start:
        first = int(start)
        last = min(int(end), size - 1) if end else size - 1
    else:
        first, last = max(0, size - int(end)), size - 1
    if first > last or first >= size:
        raise ValueError
    return first, last


class PrawkoServer(ThreadingHTTPServer):
    # Browsers open parallel connections for the modules and styles on a cold load.
    request_queue_size = 64


class Handler(BaseHTTPRequestHandler):
    server_version = "PrawkoB"

    def end_headers(self):
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "same-origin")
        self.send_header(
            "Content-Security-Policy",
            "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        )
        super().end_headers()

    def send_json(self, obj, status=200):
        data = json.dumps(obj, ensure_ascii=False, allow_nan=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    def serve_file(self, path, *, media=False):
        if not path.is_file():
            raise LookupError("Plik jest niedostępny.")
        with path.open("rb") as file:
            size = os.fstat(file.fileno()).st_size
            header = self.headers.get("Range") if media else None
            try:
                first, last = byte_range(header, size)
            except ValueError:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.end_headers()
                return
            self.send_response(206 if header else 200)
            self.send_header(
                "Content-Type",
                mimetypes.guess_type(str(path))[0] or "application/octet-stream",
            )
            self.send_header("Content-Length", str(last - first + 1))
            self.send_header("Cache-Control", "no-cache")
            if media:
                self.send_header("Accept-Ranges", "bytes")
            if header:
                self.send_header("Content-Range", f"bytes {first}-{last}/{size}")
            self.end_headers()
            if self.command == "HEAD":
                return
            file.seek(first)
            left = last - first + 1
            while left > 0:
                chunk = file.read(min(128 * 1024, left))
                if not chunk:
                    break
                self.wfile.write(chunk)
                left -= len(chunk)

    def process(self):
        from learning import handle

        url = urlsplit(self.path)
        path = unquote(url.path)
        query = {key: values[-1] for key, values in parse_qs(url.query).items()}
        host = self.headers.get("Host", "")
        if urlsplit("//" + host).hostname not in ALLOWED_HOSTS:
            raise PermissionError("Nieznany host.")
        method = self.command
        body = {}
        if method not in ("GET", "HEAD"):
            if self.headers.get("Origin") not in (
                None,
                "http://" + host,
                "https://" + host,
                ORIGIN,
            ):
                raise PermissionError("Niedozwolone pochodzenie żądania.")
            if method == "POST":
                if self.headers.get_content_type() != "application/json":
                    return self.send_json({"error": "Wymagany JSON."}, 415)
                length = int(self.headers.get("Content-Length", 0))
                if not 0 <= length <= MAX_BODY:
                    return self.send_json(
                        {"error": "Przekroczono limit rozmiaru danych."}, 413
                    )
                body = json.loads(self.rfile.read(length) or b"{}")
                if not isinstance(body, dict):
                    raise ValueError("Oczekiwano obiektu JSON.")
        if path.startswith("/api/admin/"):
            supplied = self.headers.get("X-Admin-Token", "").encode()
            if not hmac.compare_digest(supplied, self.server.admin_token.encode()):
                raise PermissionError("Wprowadź poprawny token administratora.")
        if path.startswith("/api/"):
            with contextlib.closing(connect()) as db, db:
                if path == "/api/health" and method == "GET":
                    return self.send_json(
                        {
                            "ok": bool(
                                db.execute(
                                    "SELECT 1 FROM questions WHERE active LIMIT 1"
                                ).fetchone()
                            )
                        }
                    )
                if path == "/api/info" and method == "GET":
                    result = info(db, read_report(db))
                elif path == "/api/admin/report" and method == "GET":
                    report = read_report(db)
                    result = {
                        "publication": info(db, report),
                        "import": report,
                        "updates": json.loads((DATA / "source-check.json").read_text())
                        if (DATA / "source-check.json").exists()
                        else {},
                        "media": report.get("media_readiness", {}),
                        "law": json.loads((DATA / "law-check.json").read_text())
                        if (DATA / "law-check.json").exists()
                        else {},
                        "problems": [
                            dict(row)
                            for row in db.execute(
                                "SELECT qid,rev,message,at FROM study_problem ORDER BY at DESC"
                            )
                        ],
                    }
                elif path == "/api/admin/question" and method == "GET":
                    result = review_question(db, int(query.get("id", "")))
                elif path == "/api/admin/queue" and method == "GET":
                    result = editorial.coverage(db, detailed=True)
                elif path == "/api/admin/check" and method == "POST":
                    from source_check import check

                    result = check(DATA)
                elif path == "/api/admin/topic" and method == "POST":
                    editorial.set_topic(
                        db,
                        body.get("id"),
                        body.get("rev"),
                        body.get("topic"),
                        "korekta właściciela",
                    )
                    result = {"ok": True}
                elif path == "/api/admin/explanation" and method == "POST":
                    editorial.save(db, body, allow_human=True)
                    result = {"ok": True}
                else:
                    db.execute("BEGIN IMMEDIATE")
                    result = handle(db, method, path, body, query)
                db.commit()
            return self.send_json(result)
        if method not in ("GET", "HEAD"):
            raise LookupError("Nieznana ścieżka.")
        if path.startswith("/media/"):
            name = path.removeprefix("/media/")
            with contextlib.closing(connect()) as db:
                if "v" in query:
                    row = db.execute(
                        "SELECT path FROM asset_versions WHERE name=? AND fingerprint=?",
                        (name, query["v"]),
                    ).fetchone()
                else:
                    row = db.execute(
                        "SELECT path FROM assets WHERE name=? AND status='ready'",
                        (name,),
                    ).fetchone()
            if not row:
                raise LookupError("Materiał oczekuje na przygotowanie.")
            file = (DATA / row[0]).resolve()
            if DATA.resolve() not in file.parents:
                raise PermissionError("Nieprawidłowa ścieżka.")
            return self.serve_file(file, media=True)
        file = (WEB / (path.strip("/") or "index.html")).resolve()
        if WEB not in file.parents or any(
            s.startswith(".") for s in file.relative_to(WEB).parts
        ):
            raise LookupError("Nieznany zasób.")
        return self.serve_file(file)

    def dispatch(self):
        try:
            self.process()
        except (BrokenPipeError, ConnectionResetError):
            pass
        except (
            PermissionError,
            LookupError,
            ValueError,
            TypeError,
            sqlite3.IntegrityError,
        ) as err:
            self.send_json(
                {"error": str(err)},
                403
                if isinstance(err, PermissionError)
                else 404
                if isinstance(err, LookupError)
                else 400,
            )
        except Exception:
            traceback.print_exc()
            self.send_json(
                {
                    "error": "Operacja nie powiodła się. Szczegóły zapisano w logu serwera."
                },
                500,
            )

    do_GET = do_HEAD = do_POST = do_DELETE = dispatch


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--port", type=int, default=int(os.getenv("PRAWKO_PORT", "8765"))
    )
    parser.add_argument("--host", default=os.getenv("PRAWKO_HOST", "127.0.0.1"))
    args = parser.parse_args()
    if not (DATA / "prawko.sqlite").exists():
        sys.exit("Najpierw zaimportuj katalog zgodnie z instrukcją README.md.")
    import learning

    with contextlib.closing(connect()) as db, db:
        editorial.init(db)
        learning.init(db)
    with PrawkoServer((args.host, args.port), Handler) as server:
        server.admin_token = token()
        print(
            f"Prawko B działa pod adresem http://{args.host}:{args.port}/", flush=True
        )
        server.serve_forever()


if __name__ == "__main__":
    main()
