"""Przygotuj pakiety dowodowe całej bazy i odtwarzalne, prywatne szkice AI."""

import argparse
import base64
from collections import Counter, defaultdict
import json
import math
import re
import sqlite3
import subprocess
import time
import urllib.request

from editorial import DATA, encode, now, COMPLETE, explanation

MODEL = "qwen3-vl:4b-instruct"
ENDPOINT = "http://127.0.0.1:11765/api/chat"
STOPS = set(
    "jest czy tym tej mogą może jeżeli masz sytuacji kierującego kierujący kierując pojazdu pojazdem samochodem osobowym powinieneś wymienionych poniższych postąpić odpowiedź prawo prawo jazdy droga drodze".split()
)
SCHEMA = """CREATE TABLE IF NOT EXISTS editorial_work(
 id INTEGER, rev TEXT, evidence TEXT NOT NULL, candidate TEXT, state TEXT DEFAULT 'awaiting',
 reason TEXT DEFAULT '', seconds REAL DEFAULT 0, model TEXT, processed TEXT, PRIMARY KEY(id,rev))"""


def init_work(db):
    db.execute(SCHEMA)
    db.execute("""CREATE TABLE IF NOT EXISTS editorial_trials(
        seq INTEGER PRIMARY KEY, id INTEGER NOT NULL, rev TEXT NOT NULL, model TEXT,
        processed TEXT NOT NULL, seconds REAL NOT NULL, evidence TEXT,
        candidate TEXT, state TEXT NOT NULL, reason TEXT NOT NULL)""")
    # Stare próby poprzedzały zamrażanie zestawu źródeł. Zostaw ich oryginalną
    # odpowiedź i rzeczywisty czas, bez przypisywania im późniejszych fragmentów.
    db.execute("""INSERT INTO editorial_trials(id,rev,model,processed,seconds,evidence,candidate,state,reason)
        SELECT w.id,w.rev,w.model,w.processed,w.seconds,NULL,w.candidate,w.state,w.reason
        FROM editorial_work w WHERE w.processed IS NOT NULL AND NOT EXISTS
        (SELECT 1 FROM editorial_trials t WHERE t.id=w.id AND t.rev=w.rev)""")
    db.commit()


def words(text):
    return {s[:5] for s in re.findall(r"[^\W\d_]{3,}", text.lower()) if s not in STOPS}


def prepare(db):
    blocks = json.loads((DATA / "sources/extracts.json").read_text())
    index = defaultdict(list)
    for i, block in enumerate(blocks):
        for word in words(block["text"]):
            index[word].append(i)
    db.execute(SCHEMA)
    for q in db.execute(
        "SELECT id,rev,text,options,media FROM questions WHERE active=1"
    ):
        scores = Counter()
        for word in words(
            q["text"] + " " + " ".join(json.loads(q["options"]).values())
        ):
            matches = index.get(word, [])
            weight = math.log((1 + len(blocks)) / (1 + len(matches)))
            for ix in matches:
                scores[ix] += weight
        picks = []
        for ix, score in scores.most_common(45):
            b = blocks[ix]
            if any(j["key"] == b["key"] and j["unit"] == b["unit"] for j in picks):
                continue
            picks.append(b)
            if len(picks) == 5:
                break
        db.execute(
            """INSERT INTO editorial_work(id,rev,evidence) VALUES(?,?,?)
         ON CONFLICT(id,rev) DO UPDATE SET evidence=excluded.evidence WHERE editorial_work.processed IS NULL""",
            (q["id"], q["rev"], encode(picks)),
        )
    db.commit()


def preview_image(path):
    if path.suffix == ".mp4":
        # Próbki obejmują cały przedział filmu. Decyzję o publikacji materiału
        # filmowego podejmuje recenzent po obejrzeniu oryginalnego przebiegu.
        duration = float(
            subprocess.check_output(
                [
                    "ffprobe",
                    "-v",
                    "error",
                    "-show_entries",
                    "format=duration",
                    "-of",
                    "csv=p=0",
                    str(path),
                ]
            )
        )
        interval = max(duration / 12, 0.04)
        scale = f"fps=1/{interval},scale=360:-2,tile=3x4"
    else:
        scale = "scale='min(iw,960)':-2"
    data = subprocess.check_output(
        [
            "ffmpeg",
            "-v",
            "error",
            "-threads",
            "1",
            "-i",
            str(path),
            "-filter_threads",
            "1",
            "-vf",
            scale,
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "image2pipe",
            "-",
        ],
        timeout=45,
    )
    if not data:
        raise ValueError("Brak obrazu do oględzin.")
    return base64.b64encode(data).decode()


def draft(q, sources, model):
    options = json.loads(q["options"])
    refs = "\n".join(
        f"{i + 1}. {r['title']}, {r['unit']}. {r['text']}"
        for i, r in enumerate(sources)
    )
    prompt = (
        "Oceń zadanie na polskie prawo jazdy. Rozwiąż je samodzielnie po polsku na podstawie materiału i fragmentów niżej. "
        "Jeśli nie widać istotnego szczegółu lub żaden fragment nie uzasadnia odpowiedzi, wybierz ?. "
        "Podaj konkret obserwowany na materiale, numer użytego źródła i krótki dosłowny fragment źródła jako dowód. "
        "Uzasadnij każdą opcję jednym zdaniem. Film przedstawiono na kolejnych kadrach, od lewej do prawej.\n"
        + q["text"]
        + "\n"
        + encode(options)
        + "\n"
        + refs
    )
    fields = {
        "choice": {"type": "string", "enum": list(options) + ["?"]},
        "source": {"type": "integer"},
        "quote": {"type": "string"},
        "observation": {"type": "string"},
        "summary": {"type": "string"},
        "options": {
            "type": "object",
            "properties": {k: {"type": "string"} for k in options},
            "required": list(options),
        },
    }
    msg = {"role": "user", "content": prompt}
    if q["media"]:
        msg["images"] = [preview_image(DATA / q["path"])]
    payload = {
        "model": model,
        "messages": [msg],
        "stream": False,
        "format": {"type": "object", "properties": fields, "required": list(fields)},
        "options": {"temperature": 0, "seed": 7, "num_ctx": 8192, "num_predict": 550},
        "keep_alive": "5m",
    }
    if not model or "cloud" in model.lower():
        raise ValueError("Wymagany jest model lokalny.")
    request = urllib.request.Request(
        ENDPOINT,
        data=encode(payload).encode(),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=240) as response:
        result = json.load(response)
    candidate = json.loads(result["message"]["content"])
    i = candidate["source"] - 1
    if candidate["choice"] != q["answer"]:
        return (
            candidate,
            "needs_review",
            "Niezależna odpowiedź modelu różni się od klucza lub materiał był niejednoznaczny.",
        )
    quote = candidate["quote"].strip()
    if (
        not 0 <= i < len(sources)
        or len(quote) < 12
        or quote.casefold() not in sources[i]["text"].casefold()
    ):
        return (
            candidate,
            "needs_review",
            "Nie potwierdzono cytatu w materiale źródłowym.",
        )
    if set(candidate["options"]) != set(options) or any(
        not v.strip() for v in candidate["options"].values()
    ):
        return candidate, "needs_review", "Brak uzasadnienia wszystkich opcji."
    return (
        candidate,
        "draft",
        "Szkic do niezależnego sprawdzenia źródła oraz zgodności z obrazem.",
    )


def process(db, limit, model, ids, retry):
    sql = """SELECT q.*,w.evidence,w.state,a.path,a.status FROM editorial_work w JOIN questions q USING(id,rev)
           LEFT JOIN assets a ON a.name=q.media WHERE q.active=1"""
    if not retry:
        sql += " AND w.state='awaiting'"
    if ids:
        sql += " AND q.id IN (" + ",".join("?" for _ in ids) + ")"
    sql += " ORDER BY q.id"
    count = 0
    for q in db.execute(sql, ids).fetchall():
        if limit and count >= limit:
            break
        if (
            explanation(db, q["id"], q["rev"])["status"] in COMPLETE | {"disputed"}
            and not ids
        ):
            continue
        if q["media"] and (q["status"] != "ready" or not q["path"]):
            continue
        start = time.monotonic()
        sources = json.loads(q["evidence"])
        try:
            candidate, state, reason = draft(q, sources, model)
        except (ValueError, KeyError, TypeError, subprocess.SubprocessError) as err:
            candidate, state, reason = None, "needs_review", str(err)
        elapsed = time.monotonic() - start
        timestamp = now()
        output = encode(candidate)
        db.execute(
            """INSERT INTO editorial_trials
                      (id,rev,model,processed,seconds,evidence,candidate,state,reason)
                      VALUES(?,?,?,?,?,?,?,?,?)""",
            (
                q["id"],
                q["rev"],
                model,
                timestamp,
                elapsed,
                q["evidence"],
                output,
                state,
                reason,
            ),
        )
        db.execute(
            """UPDATE editorial_work SET candidate=?,state=?,reason=?,seconds=?,
                      model=?,processed=? WHERE id=? AND rev=?""",
            (output, state, reason, elapsed, model, timestamp, q["id"], q["rev"]),
        )
        db.commit()
        count += 1
        print(q["id"], state, reason, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("prepare", "draft", "report", "export"))
    parser.add_argument("--limit", type=int)
    parser.add_argument("--ids", nargs="*", type=int, default=[])
    parser.add_argument("--retry", action="store_true")
    parser.add_argument("--model", default=MODEL)
    args = parser.parse_args()
    with sqlite3.connect(DATA / "prawko.sqlite", timeout=60) as db:
        db.row_factory = sqlite3.Row
        init_work(db)
        if args.action == "prepare":
            prepare(db)
        if args.action == "draft":
            process(db, args.limit, args.model, args.ids, args.retry)
        if args.action == "export":
            for row in db.execute(
                "SELECT w.*,q.text,q.options,q.answer,q.media FROM editorial_work w JOIN questions q USING(id,rev) WHERE q.active"
            ):
                print(encode(dict(row)))
            return
        statuses = dict(
            db.execute("""SELECT state,count(*) FROM editorial_work
                                      JOIN questions USING(id,rev) WHERE active GROUP BY state""")
        )
        trials, seconds = db.execute(
            "SELECT COUNT(*),COALESCE(SUM(seconds),0) FROM editorial_trials"
        ).fetchone()
        print(
            encode(
                {
                    "questions": sum(statuses.values()),
                    "states": statuses,
                    "model_trials": trials,
                    "model_seconds": round(seconds, 2),
                    "paid_cost_pln": 0,
                }
            )
        )


if __name__ == "__main__":
    main()
