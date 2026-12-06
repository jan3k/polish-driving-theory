"""Rewizje opracowań, kolejka dowodów i klasyfikacja autorska."""

import argparse
from collections import Counter
import datetime as dt
from functools import lru_cache
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import time
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
DATA = Path(os.environ.get("PRAWKO_DATA", ROOT / "data"))
SOURCE = "https://api.sejm.gov.pl/eli/acts/DU/1997/602/text/U/D19970602Lj.pdf"
STATUSES = ("missing", "draft", "source_checked", "human_reviewed", "disputed", "stale")
COMPLETE = {"source_checked", "human_reviewed"}
UNSORTED = "Do przypisania"

# Reguły wskazują wyłącznie temat poruszony w treści. Opisują pochodzenie
# przypisania i nie zastępują recenzji sytuacji widocznej w materiale.
TOPICS = {
    "Pierwsza pomoc i zdarzenia": r"wyziębion|krwawi|oparze|defibryl|pogotow|udzielić pomocy|poszkodowan|pierwszej pomocy|ratowni|ratunkow|resuscyt|oddech|krwot|opatrun|wypadku|rany|reanim|nieprzytom|reaguje na głos",
    "Przejazdy kolejowe": r"kolejow|zapór|półzap|pociąg|rogatk",
    "Pasażerowie i ładunek": r"ładun|pasażer|fotelik|dziec|bagaż|urządzeni[eu] przytrzymuj|pasów bezpieczeństwa|pasy bezpieczeństwa",
    "Światła i widoczność": r"pole widzenia|pola widzenia|ostrość widzenia|świat[łel].*(drogow|mijania|przeciwmg|pozycyjn|awaryjn|dziennej)|mgł|widocznoś|oślep|reflektor",
    "Manewry": r"skrę[ct]|zmien.{1,14}pas ruchu|zajmowa.{1,12}pas|wyprzedz|wymija|omija|cofa|zawra|zawró|zmian.{1,4} pasa|zmienić pas|włącz[aeć].{0,6}się do ruchu",
    "Piesi i rowerzyści": r"piesz|piesi|rower|hulajnog|białą lask|urządzeni.{1,3} transportu osobistego",
    "Skrzyżowania i pierwszeństwo": r"pierwszeństw|skrzyżowani|rondzie|rondo|drog.{1,3} podporządkowan",
    "Sygnalizacja i kierowanie ruchem": r"sygnał.{0,24}(zielon|czerwon|żółt)|sygnalizator|sygnalizac|sygnał.{0,12}świetl|kierując.{1,4} ruchem|policjant.{0,25}ruchem",
    "Zatrzymanie i postój": r"zatrzymać się na|zatrzymać pojazd na|zatrzymać samochód na|postój|postoju|postoj|parkow|zatrzyman.{0,14}pojazdu|unieruchomi",
    "Prędkość, odstęp i hamowanie": r"prędkoś|odstęp|hamowa|zaham|drog.{1,3} zatrzymania",
    "Oznakowanie poziome": r"lini[aeięą].{0,20}(ciągł|przerywan|warunkow)|oznakowani.{0,4}poziom|znak.{0,4}poziom|strzałk.{0,15}pasie",
    "Znaki drogowe": r"znak.{0,18}(drogow|ostrzeg|inform|nakaz|zakaz)|tym znakiem|ten znak|znakiem|znaku|tabliczk",
    "Autostrady i tunele": r"autostrad|ekspresow|tunel",
    "Tramwaje": r"tramwaj|szynow",
    "Stan techniczny i wyposażenie": r"usterk|awari|wyposażeni|kontrolka|lampk.{1,12}kontroln|lusterk|technicz|kierunkowskaz|olej|ogumieni|bieżnik|opon|abs\b|asr\b|esp\b|poduszk|sprzęgł|hamulc|gaśnic|silnik|płynu|amortyzator",
    "Pogoda i przyczepność": r"deszcz|śnieg|śnież|ślisk|poślizg|oblodz|gołoled|kałuż|kolein|łańcuch.{1,10}przeciwślizg",
    "Technika kierowania": r"ruszy[ćł]|rusza[nć]|rozpędz|bieg.{0,20}jazd|fotel kier|obserwować drogę",
    "Holowanie i przyczepy": r"holowa|przyczep[ęay]|ciągnięci|ciągnąć",
    "Ekonomiczna jazda": r"ekonom|ekolog|zużyci.{0,8}paliwa",
    "Obowiązki i uprawnienia kierowcy": r"właściciel|właściciela|ewidencji pojazd|dokument|praw[oa] jazdy|alkohol|nietrzeź|narkoty|kontrol.{1,3} drogow|uprawnie|rejestracyjn|policjant|kierowania pojazdami|ubezpieczen",
}


def init(db):
    db.execute("""CREATE TABLE IF NOT EXISTS editorial_seed_state(
                  id INTEGER,rev TEXT,digest TEXT NOT NULL, PRIMARY KEY(id,rev))""")
    db.execute("""CREATE TABLE IF NOT EXISTS editorial_history(
        seq INTEGER PRIMARY KEY, id INTEGER NOT NULL, rev TEXT NOT NULL,
        payload TEXT NOT NULL, digest TEXT NOT NULL, saved_at TEXT NOT NULL,
        CHECK (length(digest)=64))""")
    # Migracja pierwotnego ograniczenia, które odrzucało legalne przywrócenie
    # wcześniejszej wersji w historii A → B → A.
    schema = db.execute(
        "SELECT sql FROM sqlite_master WHERE name='editorial_history'"
    ).fetchone()[0]
    if "UNIQUE(id,rev,digest)" in schema:
        db.execute("ALTER TABLE editorial_history RENAME TO editorial_history_old")
        db.execute(schema.replace("UNIQUE(id,rev,digest)", "CHECK (length(digest)=64)"))
        db.execute("INSERT INTO editorial_history SELECT * FROM editorial_history_old")
        db.execute("DROP TABLE editorial_history_old")
    db.execute(
        "CREATE INDEX IF NOT EXISTS editorial_latest ON editorial_history(id,rev,seq DESC)"
    )
    db.execute("""CREATE TABLE IF NOT EXISTS topic_assignments(
        id INTEGER PRIMARY KEY, rev TEXT NOT NULL, topic TEXT NOT NULL, origin TEXT NOT NULL)""")
    db.execute("""CREATE TABLE IF NOT EXISTS editorial_runs(
        run_id INTEGER PRIMARY KEY, started TEXT, seconds REAL, processed INTEGER, paid_cost REAL)""")


def now():
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds")


def encode(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True)


def classify(db):
    for qid, rev, text in db.execute(
        "SELECT id,rev,text FROM questions WHERE active=1"
    ).fetchall():
        old = db.execute(
            "SELECT rev,topic,origin FROM topic_assignments WHERE id=?", (qid,)
        ).fetchone()
        if (
            old
            and old[0] == rev
            and old[2] not in ("reguła tekstowa v1", "oczekuje na analizę")
        ):
            topic = old[1]
        else:
            topic = next(
                (name for name, rx in TOPICS.items() if re.search(rx, text, re.I)),
                UNSORTED,
            )
            set_topic(
                db,
                qid,
                rev,
                topic,
                "reguła tekstowa v2" if topic != UNSORTED else "oczekuje na analizę",
            )
        db.execute(
            "UPDATE questions SET topic=? WHERE id=? AND topic IS NOT ?",
            (topic, qid, topic),
        )


def set_topic(db, qid, rev, topic, origin):
    if not isinstance(topic, str) or not 1 <= len(topic.strip()) <= 120:
        raise ValueError("Podaj nazwę tematu (1–120 znaków).")
    if not db.execute(
        "SELECT 1 FROM questions WHERE id=? AND rev=? AND active=1", (qid, rev)
    ).fetchone():
        raise ValueError("Pytanie ma inną rewizję.")
    db.execute(
        "INSERT OR REPLACE INTO topic_assignments VALUES(?,?,?,?)",
        (qid, rev, topic.strip(), origin),
    )
    db.execute("UPDATE questions SET topic=? WHERE id=?", (topic.strip(), qid))


def explanation(db, qid, rev):
    row = db.execute(
        "SELECT payload FROM editorial_history WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",
        (qid, rev),
    ).fetchone()
    if row:
        return json.loads(row[0])
    previous = db.execute(
        "SELECT 1 FROM editorial_history WHERE id=? LIMIT 1", (qid,)
    ).fetchone()
    return {
        "status": "stale" if previous else "missing",
        "summary": "",
        "options": {},
        "source": "",
        "url": "",
    }


@lru_cache(maxsize=32)
def source_snapshot(path, mtime_ns, txt_mtime):
    return hashlib.sha256(path.read_bytes()).hexdigest(), path.with_suffix(
        ".txt"
    ).read_text().replace("\xa0", " ")


def validate_reference(item):
    from redakcja.sources import (
        DOCUMENTS,
        document_extension,
        visible_digest,
        matches_visible_snapshot,
    )

    key = next((k for k, (_, url) in DOCUMENTS.items() if url == item.get("url")), None)
    if not key:
        raise ValueError("Dodaj źródło pierwotne do rejestru dokumentów redakcji.")
    ext = document_extension(item["url"])
    path = DATA / "sources" / (key + "." + ext)
    if not path.is_file() or not path.with_suffix(".txt").is_file():
        raise ValueError("Pobierz dokument źródłowy i jego tekst przed zatwierdzeniem.")
    digest, text = source_snapshot(
        path, path.stat().st_mtime_ns, path.with_suffix(".txt").stat().st_mtime_ns
    )
    expected = item.get("source_sha256")
    if digest != expected and not (
        ext == "html"
        and matches_visible_snapshot(item["url"], expected, visible_digest(text))
    ):
        raise ValueError(
            "Suma dokumentu źródłowego nie odpowiada sprawdzonemu plikowi."
        )
    unit = item.get("unit", "")
    if ext == "pdf" and "/eli/acts/" in item["url"]:
        from redakcja.jednostki import validate

        validate(text, unit)
    elif not unit or " ".join(unit.casefold().split()) not in " ".join(
        text.casefold().split()
    ):
        raise ValueError("Nie odnaleziono nagłówka w źródle merytorycznym.")


def save(db, data, *, allow_human=False):
    if not isinstance(data, dict):
        raise ValueError("Oczekiwano rekordu JSON.")
    item = dict(data)
    qid, rev = item.get("id"), item.get("rev")
    row = db.execute(
        "SELECT answer,options,media FROM questions WHERE active=1 AND id=? AND rev=?",
        (qid, rev),
    ).fetchone()
    if not row:
        raise ValueError(f"{qid}: wymagana aktualna rewizja pytania")
    status = item.get("status")
    if status not in STATUSES or status == "missing":
        raise ValueError("Nieznany status opracowania.")
    if item.get("answer") != row[0]:
        raise ValueError(f"{qid}: rozbieżność z kluczem MI")
    if status in COMPLETE:
        reviewer_type = item.get("reviewer_type")
        if reviewer_type not in {"ai", "human"}:
            raise ValueError("Określ rodzaj recenzenta opracowania.")
        if reviewer_type == "human" and not allow_human:
            raise ValueError(
                "Potwierdzenie recenzji ludzkiej wymaga uwierzytelnienia właściciela."
            )
        if status == "human_reviewed" and reviewer_type != "human":
            raise ValueError(
                "Status recenzji ludzkiej wymaga potwierdzenia przez człowieka."
            )
        required = (
            "summary",
            "source",
            "url",
            "unit",
            "verified_on",
            "source_as_of",
            "reviewer",
            "source_sha256",
        )
        if any(
            not isinstance(item.get(k), str) or not item[k].strip() for k in required
        ):
            raise ValueError(f"{qid}: niekompletna dokumentacja źródła")
        if not item["url"].startswith("https://") or not re.fullmatch(
            r"[a-f0-9]{64}", item["source_sha256"]
        ):
            raise ValueError("Niepoprawny URL lub odcisk dokumentu źródłowego.")
        dt.date.fromisoformat(item["verified_on"])
        dt.date.fromisoformat(item["source_as_of"])
        options = item.get("options")
        if (
            not isinstance(options, dict)
            or set(options) != set(json.loads(row[1]))
            or not all(isinstance(v, str) and v.strip() for v in options.values())
        ):
            raise ValueError(f"{qid}: potrzebne uzasadnienie każdej opcji")
        validate_reference(item)
        for ref in item.get("references", []):
            validate_reference(ref)
        if row[2]:
            asset = db.execute(
                "SELECT sha256 FROM assets WHERE name=? AND status='ready'", (row[2],)
            ).fetchone()
            observed = item.get("media_evidence")
            if (
                not isinstance(observed, str)
                or len(observed.split()) < 3
                or not asset
                or not asset[0]
                or item.get("media_sha256") != asset[0]
            ):
                raise ValueError(
                    f"{qid}: udokumentuj oględziny i sumę przypisanego materiału"
                )
        if any(len(v.split()) < 2 for v in options.values()) or len(
            set(options.values())
        ) != len(options):
            raise ValueError("Każdy wariant wymaga osobnego uzasadnienia.")
    raw = encode(item)
    digest = hashlib.sha256(raw.encode()).hexdigest()
    previous = db.execute(
        "SELECT digest FROM editorial_history WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",
        (qid, rev),
    ).fetchone()
    if previous and previous[0] == digest:
        return
    db.execute(
        "INSERT INTO editorial_history(id,rev,payload,digest,saved_at) VALUES(?,?,?,?,?)",
        (qid, rev, raw, digest, now()),
    )


def coverage(db, detailed=False):
    totals = Counter(dict.fromkeys(STATUSES, 0))
    waiting = []
    unassigned = 0
    work = {}
    if (
        detailed
        and db.execute(
            "SELECT 1 FROM sqlite_master WHERE name='editorial_work'"
        ).fetchone()
    ):
        for qid, rev, evidence, state, reason in db.execute(
            "SELECT id,rev,evidence,state,reason FROM editorial_work"
        ):
            candidates = [
                {"document": ref["title"], "unit": ref["unit"], "url": ref["url"]}
                for ref in json.loads(evidence)
            ]
            work[qid, rev] = {
                "candidate_sources": candidates,
                "draft_state": state,
                "draft_note": reason,
            }
    for qid, rev, media, topic in db.execute(
        "SELECT id,rev,media,topic FROM questions WHERE active=1 ORDER BY id"
    ):
        item = explanation(db, qid, rev)
        status = item["status"]
        totals[status] += 1
        unassigned += topic in ("", None, UNSORTED)
        if detailed and status not in COMPLETE:
            reason = item.get("reason") or (
                "Sprawdź przebieg filmu i podstawę odpowiedzi."
                if (media or "").lower().endswith(".wmv")
                else "Sprawdź zdjęcie i podstawę odpowiedzi."
                if media
                else "Potrzebne źródło i uzasadnienia poszczególnych odpowiedzi."
            )
            waiting.append(
                {
                    "id": qid,
                    "rev": rev,
                    "media": media,
                    "status": status,
                    "reason": reason,
                    **work.get((qid, rev), {}),
                }
            )
    total = sum(totals.values())
    result = {
        "total": total,
        "topics_assigned": total - unassigned,
        "topics_pending": unassigned,
        "statuses": dict(totals),
        "content_complete": total > 0
        and totals["source_checked"] + totals["human_reviewed"] == total,
        "human_reviewed_count": totals["human_reviewed"],
    }
    if detailed:
        result["queue"] = waiting
    return result


def import_records(db, records, allow_human=False):
    start = time.monotonic()
    stamp = now()
    count = 0
    for item in records:
        save(db, item, allow_human=allow_human)
        count += 1
    db.execute(
        "INSERT INTO editorial_runs(started,seconds,processed,paid_cost) VALUES(?,?,?,0)",
        (stamp, time.monotonic() - start, count),
    )


def apply_reviewed_topic(db, record, origin):
    if not record.get("topic"):
        return
    row = db.execute(
        """SELECT a.origin FROM questions q LEFT JOIN topic_assignments a ON a.id=q.id
                        WHERE q.id=? AND q.rev=? AND q.active=1""",
        (record["id"], record["rev"]),
    ).fetchone()
    if row and row[0] != "korekta właściciela":
        set_topic(db, record["id"], record["rev"], record["topic"], origin)


def resume_record(db, record):
    qid, rev = record["id"], record["rev"]
    row = db.execute(
        "SELECT answer FROM questions WHERE id=? AND rev=? AND active", (qid, rev)
    ).fetchone()
    if not row:
        return
    latest = db.execute(
        "SELECT digest,payload FROM editorial_history WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",
        (qid, rev),
    ).fetchone()
    bundled = db.execute(
        "SELECT digest FROM editorial_seed_state WHERE id=? AND rev=?", (qid, rev)
    ).fetchone()
    incoming = hashlib.sha256(encode(record).encode()).hexdigest()
    is_bundled = latest and bundled and latest[0] == bundled[0]
    if latest and latest[0] == incoming:
        db.execute(
            "INSERT OR REPLACE INTO editorial_seed_state VALUES(?,?,?)",
            (qid, rev, incoming),
        )
    elif (
        not latest
        or is_bundled
        or json.loads(latest[1]).get("awaiting_seed_validation")
    ):
        try:
            import_records(db, [record])
            db.execute(
                "INSERT OR REPLACE INTO editorial_seed_state VALUES(?,?,?)",
                (qid, rev, incoming),
            )
        except ValueError as err:
            print(f"Pytanie {qid} czeka na weryfikację: {err}", file=sys.stderr)
            if row[0] == record.get("answer"):
                save(
                    db,
                    dict(
                        record,
                        status="stale",
                        reason=str(err),
                        awaiting_seed_validation=True,
                    ),
                )
    apply_reviewed_topic(db, record, "oględziny materiału i redakcja Codex")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "action",
        choices=["resume", "report", "queue", "import", "export", "watch-sources"],
    )
    parser.add_argument("file", nargs="?")
    args = parser.parse_args()
    with sqlite3.connect(DATA / "prawko.sqlite", timeout=60) as db:
        init(db)
        if args.action == "resume":
            classify(db)
            topics = ROOT / "content" / "topic-assignments.json"
            if topics.exists():
                for assignment in json.loads(topics.read_text()):
                    apply_reviewed_topic(db, assignment, assignment["origin"])
            for seed in sorted((ROOT / "content").glob("*.jsonl")):
                for raw in seed.read_text().splitlines():
                    record = json.loads(raw)
                    resume_record(db, record)
        if args.action == "import":
            with open(args.file, encoding="utf-8") as f:
                import_records(db, (json.loads(line) for line in f if line.strip()))
        if args.action == "export":
            with open(args.file, "x", encoding="utf-8") as f:
                for row in db.execute(
                    "SELECT payload FROM editorial_history ORDER BY seq"
                ):
                    f.write(row[0] + "\n")
        if args.action == "watch-sources":
            from source_check import check_law_sources

            check_law_sources(db)
        report = coverage(db, detailed=args.action in ("queue", "resume"))
        if args.action in ("queue", "resume"):
            target = (
                Path(args.file)
                if args.file and args.action == "queue"
                else DATA / "editorial-queue.json"
            )
            with tempfile.NamedTemporaryFile(
                mode="w", dir=target.parent, delete=False, encoding="utf-8"
            ) as tmp:
                tmp.write(encode(report))
            Path(tmp.name).replace(target)
        print(encode({k: v for k, v in report.items() if k != "queue"}))


if __name__ == "__main__":
    main()
