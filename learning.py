"""Logika nauki dla jednego właściciela. Transakcję utrzymuje wywołujący HTTP."""
from collections import defaultdict, deque
from datetime import date, datetime
from pathlib import Path
from urllib.parse import quote
from uuid import UUID, uuid4
from zoneinfo import ZoneInfo
import hashlib
import json
import math
import random
import re
import sqlite3
import time

DAY = 86400000
PLAY_GRACE_MS = 5000
PLAY_START_TIMEOUT_MS = 20000
WARSAW = ZoneInfo("Europe/Warsaw")
INTERVALS = (1, 3, 7, 14, 30)
EXAM_PLAN = {"basic": {3: 10, 2: 6, 1: 4}, "special": {3: 6, 2: 4, 1: 2}}
CONFIDENCES = {"sure", "uncertain", "guess", ""}
STUDY_TABLES = ("study_setting", "study_mark", "study_problem", "study_preset",
                "study_session", "study_item", "study_attempt", "study_seen", "study_pack_item")


def now_ms():
    return time.time_ns() // 1000000


def dump(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def init(db):
    db.row_factory = sqlite3.Row
    db.executescript("""
    CREATE TABLE IF NOT EXISTS study_setting(k TEXT PRIMARY KEY, v TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS study_mark(
        qid INTEGER PRIMARY KEY, bookmarked INTEGER NOT NULL DEFAULT 0,
        note TEXT NOT NULL DEFAULT '', review INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS study_problem(
        id TEXT PRIMARY KEY, qid INTEGER NOT NULL, rev TEXT NOT NULL,
        message TEXT NOT NULL, at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS study_preset(id TEXT PRIMARY KEY,name TEXT NOT NULL,config TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS study_session(
        id TEXT PRIMARY KEY, mode TEXT NOT NULL, config TEXT NOT NULL, status TEXT NOT NULL,
        round INTEGER NOT NULL, pos INTEGER NOT NULL, total INTEGER NOT NULL, phase TEXT NOT NULL,
        deadline INTEGER, exam_end INTEGER, started INTEGER NOT NULL, updated INTEGER NOT NULL,
        finished INTEGER, score INTEGER, media_started INTEGER);
    CREATE TABLE IF NOT EXISTS study_item(
        sid TEXT NOT NULL, round INTEGER NOT NULL, pos INTEGER NOT NULL, snapshot TEXT NOT NULL,
        selected TEXT, confidence TEXT NOT NULL DEFAULT '', opened INTEGER, submitted INTEGER,
        PRIMARY KEY(sid,round,pos));
    CREATE TABLE IF NOT EXISTS study_attempt(
        id TEXT PRIMARY KEY, sid TEXT, round INTEGER, pos INTEGER, qid INTEGER NOT NULL,
        rev TEXT NOT NULL, choice TEXT, correct INTEGER NOT NULL, at INTEGER NOT NULL,
        time_ms INTEGER NOT NULL, confidence TEXT NOT NULL, mode TEXT NOT NULL, hinted INTEGER NOT NULL DEFAULT 0,
        UNIQUE(sid,round,pos));
    CREATE INDEX IF NOT EXISTS idx_study_attempt_q ON study_attempt(qid,rev,at);
    CREATE TABLE IF NOT EXISTS study_seen(qid INTEGER NOT NULL,rev TEXT NOT NULL,at INTEGER NOT NULL,
        PRIMARY KEY(qid,rev));
    CREATE TABLE IF NOT EXISTS study_pack_item(qid INTEGER NOT NULL,rev TEXT NOT NULL,snapshot TEXT NOT NULL,
        PRIMARY KEY(qid,rev));
    """)
    if "media_started" not in {row["name"] for row in db.execute("PRAGMA table_info(study_session)")}:
        db.execute("ALTER TABLE study_session ADD COLUMN media_started INTEGER")



def rows(db, sql, args=()):
    return [dict(row) for row in db.execute(sql, args)]


def one(db, sql, args=()):
    row = db.execute(sql, args).fetchone()
    if row is None:
        raise LookupError("Nie znaleziono rekordu.")
    return dict(row)


def day(at):
    return datetime.fromtimestamp(at / 1000, WARSAW).date()


def media_type(name):
    if not name:
        return "none"
    return "video" if Path(name).suffix.lower() in {".wmv", ".mp4"} else "image"


def catalogue(db):
    return rows(db, """
        SELECT q.*, a.path AS asset_path, a.status AS asset_status, a.fingerprint AS asset_version, a.details AS asset_details,
               COALESCE(m.bookmarked,0) AS bookmarked, COALESCE(m.review,0) AS review,
               COALESCE(m.note,'') AS note
        FROM questions q LEFT JOIN assets a ON a.name=q.media
        LEFT JOIN study_mark m ON m.qid=q.id WHERE q.active=1 ORDER BY q.id
    """)


def eligible(q):
    return not q["media"] or q.get("asset_status") == "ready" and bool(q.get("asset_path"))


def snapshot(q):
    keys = ("id","rev","text","options","answer","scope","kind","points","media","topic","issue","asset_path","asset_version")
    obj = {key: q.get(key) for key in keys}
    details = json.loads(q.get("asset_details") or "{}")
    obj["durationMs"] = round(details.get("web",{}).get("duration",0) * 1000)
    return obj


def public_question(db, q, *, exam=False):
    media = q["media"] or ""
    if "bookmarked" not in q:
        mark = db.execute("SELECT bookmarked,note FROM study_mark WHERE qid=?", (q["id"],)).fetchone()
        bookmarked, note = mark if mark else (0, "")
    else:
        bookmarked, note = q["bookmarked"], q["note"]
    if "asset_status" in q:
        ready = bool(eligible(q))
    elif media:
        version = q.get("asset_version")
        if version:
            ready = bool(db.execute("SELECT 1 FROM asset_versions WHERE name=? AND fingerprint=? AND path<>''",
                                    (media,version)).fetchone())
        else:
            asset = db.execute("SELECT status,path FROM assets WHERE name=?", (media,)).fetchone()
            ready = bool(asset and asset["status"] == "ready" and asset["path"])
    else:
        ready = True
    result = {key: q[key] for key in ("id","rev","text","scope","kind","points","topic","issue")}
    result["topic"] = result["topic"] or "Do opracowania"
    url = "/media/" + quote(media, safe="") if media else ""
    if media and q.get("asset_version"):
        url += "?v=" + quote(q["asset_version"],safe="")
    result.update(options=json.loads(q["options"]) if isinstance(q["options"], str) else q["options"],
                  media=media, mediaType=media_type(media), mediaReady=ready,
                  mediaUrl=url,
                  bookmarked=False if exam else bool(bookmarked), note="" if exam else note)
    return result


def explanation(db, q):
    from editorial import explanation as get_explanation
    return get_explanation(db, q["id"], q["rev"])


def stats(db):
    current = {}
    attempted_ids = set()
    for a in db.execute("SELECT * FROM study_attempt ORDER BY at,id"):
        key = (a["qid"], a["rev"])
        attempted_ids.add(a["qid"])
        s = current.setdefault(key, {"first": bool(a["correct"]), "count": 0, "correctCount": 0,
                                     "streak": 0, "streakDay": None, "highErrors": 0})
        good = a["correct"] and a["confidence"] not in ("uncertain", "guess") and not a["hinted"]
        d = day(a["at"])
        if good and d != s["streakDay"]:
            s["streak"] += 1
            s["streakDay"] = d
        if not good:
            s.update(streak=0, streakDay=None)
        s["count"] += 1
        s["correctCount"] += a["correct"]
        s["highErrors"] += int(not a["correct"] and a["confidence"] == "sure")
        days = INTERVALS[max(0, min(len(INTERVALS), s["streak"]) - 1)]
        s.update(correct=bool(a["correct"]), confidence=a["confidence"], dueAt=a["at"] + days * DAY)
    return current, attempted_ids


def flags(q, s, attempted, clock):
    flags_ = set()
    if not s:
        flags_.add("new")
        if q["id"] in attempted:
            flags_.add("changed")
    else:
        if not s["correct"]:
            flags_.add("wrong")
        if s["confidence"] == "uncertain":
            flags_.add("uncertain")
        if s["confidence"] == "guess":
            flags_.add("guessed")
        if s["dueAt"] <= clock:
            flags_.add("due")
    if q["bookmarked"]:
        flags_.add("bookmarked")
    if q["review"]:
        flags_.update(("review", "due"))
    return flags_


def config(body):
    if not isinstance(body, dict):
        raise ValueError("Oczekiwano konfiguracji zestawu.")
    c = {k:v for k,v in body.items() if v not in (None, "", [], "any")}
    c.setdefault("mode", "study")
    c.setdefault("order", "ordered")
    c.setdefault("count", "all")
    enums = {"mode": ("study","exam","mastery"), "order": ("ordered","random","balanced"),
             "kind": ("TN","ABC"), "media": ("image","video","none"),
             "state": ("new","wrong","uncertain","guessed","bookmarked","due","review","changed")}
    for k, allowed in enums.items():
        if k in c and c[k] not in allowed:
            raise ValueError("Nieprawidłowa wartość filtra " + k)
    if c["count"] != "all":
        c["count"] = int(c["count"])
        if not 1 <= c["count"] <= 100000:
            raise ValueError("Nieprawidłowa liczba pytań.")
    if "points" in c:
        c["points"] = int(c["points"])
        if c["points"] not in (1,2,3):
            raise ValueError("Nieprawidłowy filtr punktów.")
    if "topics" in c and (not isinstance(c["topics"], list) or not all(isinstance(t,str) for t in c["topics"])):
        raise ValueError("Podaj listę tematów.")
    if "ids" in c and (not isinstance(c["ids"], list) or not all(type(t) is int for t in c["ids"])):
        raise ValueError("Podaj listę numerów pytań.")
    if "timed" in c and not isinstance(c["timed"], bool):
        raise ValueError("Nieprawidłowa opcja czasu.")
    return c


def pool(db, c):
    candidates = catalogue(db)
    if c["mode"] == "exam":
        return [q for q in candidates if not q["issue"] and eligible(q)
                and (q["scope"], q["kind"]) in (("basic","TN"),("special","ABC"))]
    topics = set(c.get("topics", []))
    ids = set(c.get("ids", []))
    current, attempted = stats(db) if "state" in c else ({}, set())
    clock = now_ms()
    return [q for q in candidates
            if (not topics or (q["topic"] or "Do opracowania") in topics)
            and ("ids" not in c or q["id"] in ids)
            and ("kind" not in c or c["kind"] == q["kind"])
            and ("points" not in c or c["points"] == q["points"])
            and ("media" not in c or c["media"] == media_type(q["media"]))
            and ("state" not in c or c["state"] in flags(q,current.get((q["id"],q["rev"])),attempted,clock))]


def queue(c, candidates):
    if c["mode"] == "exam":
        result = []
        for scope, quotas in EXAM_PLAN.items():
            group = []
            for points, required in quotas.items():
                choices = [q for q in candidates if q["scope"] == scope and q["points"] == points]
                if len(choices) < required:
                    raise ValueError("Za mało gotowych pytań, aby zbudować pełny egzamin.")
                group.extend(random.sample(choices, required))
            random.shuffle(group)
            result += group
        return result
    if not candidates:
        raise ValueError("Żadne pytanie nie spełnia wybranych kryteriów.")
    count = len(candidates) if c["count"] == "all" else c["count"]
    if count > len(candidates):
        raise ValueError(f"Dostępne pytania: {len(candidates)}. Zmniejsz liczebność zestawu.")
    if c["order"] == "random":
        return random.sample(candidates, count)
    if c["order"] == "balanced":
        groups = defaultdict(list)
        for q in random.sample(candidates, len(candidates)):
            groups[q["topic"]].append(q)
        ring = deque(groups.values())
        result = []
        while ring and len(result) < count:
            group = ring.popleft()
            result.append(group.pop())
            if group:
                ring.append(group)
        return result
    return candidates[:count]


def session(db, sid):
    return one(db, "SELECT * FROM study_session WHERE id=?", (sid,))


def item(db, s):
    return one(db, "SELECT * FROM study_item WHERE sid=? AND round=? AND pos=?",
               (s["id"],s["round"],s["pos"]))


def update(db, sid, **fields):
    # All field names are private constants at the call sites.
    # A millisecond timestamp alone can tie when two requests complete quickly.
    assignments = [k + "=?" for k in fields] + ["updated=MAX(updated+1,?)"]
    db.execute("UPDATE study_session SET " + ",".join(assignments) + " WHERE id=?",
               (*fields.values(),now_ms(),sid))



def make_items(db, sid, number, snapshots):
    db.executemany("INSERT INTO study_item(sid,round,pos,snapshot) VALUES(?,?,?,?)",
                   ((sid,number,i,dump(q)) for i,q in enumerate(snapshots,1)))


def create_session(db, c):
    selected = queue(c, pool(db, c))
    clock = now_ms()
    sid = str(uuid4())
    db.execute("""INSERT INTO study_session(id,mode,config,status,round,pos,total,phase,started,updated)
                  VALUES(?,?,?,'active',1,1,?,'loading',?,?)""",
               (sid,c["mode"],dump(c),len(selected),clock,clock))
    make_items(db, sid, 1, (snapshot(q) for q in selected))
    return sid


def save_attempt(db, i, mode):
    q = json.loads(i["snapshot"])
    db.execute("""INSERT OR IGNORE INTO study_attempt
        (id,sid,round,pos,qid,rev,choice,correct,at,time_ms,confidence,mode,hinted)
        VALUES(?,?,?,?,?,?,?,?,?,?,?,?,0)""",
        (f"{i['sid']}/{i['round']}/{i['pos']}",i["sid"],i["round"],i["pos"],q["id"],q["rev"],
         i["selected"],int(i["selected"] == q["answer"]),i["submitted"],
         max(0,i["submitted"] - (i["opened"] or i["submitted"])),i["confidence"],mode))


def finish_session(db, s, clock):
    items = rows(db,"SELECT * FROM study_item WHERE sid=? ORDER BY round,pos",(s["id"],))
    score = 0
    for i in items:
        if i["submitted"] is None:
            continue
        if s["mode"] == "exam":
            save_attempt(db, i, "exam")
        q = json.loads(i["snapshot"])
        if q["answer"] == i["selected"]:
            score += q["points"]
    update(db,s["id"],status="finished",phase="finished",deadline=None,finished=clock,score=score)


def advance(db, s, clock):
    if s["pos"] < s["total"]:
        update(db,s["id"],pos=s["pos"]+1,phase="loading",deadline=None)
        return
    if s["mode"] == "mastery":
        repeat = []
        for i in db.execute("SELECT * FROM study_item WHERE sid=? AND round=? ORDER BY pos",(s["id"],s["round"])):
            q = json.loads(i["snapshot"])
            if i["submitted"] is not None and (q["answer"] != i["selected"] or i["confidence"] in ("uncertain","guess")):
                repeat.append(q)
        if repeat:
            make_items(db,s["id"],s["round"]+1,repeat)
            update(db,s["id"],round=s["round"]+1,pos=1,total=len(repeat),phase="loading",deadline=None)
            return
    finish_session(db,s,clock)


def submit(db, s, clock):
    db.execute("""UPDATE study_item SET submitted=? WHERE sid=? AND round=? AND pos=? AND submitted IS NULL""",
               (clock,s["id"],s["round"],s["pos"]))
    if s["mode"] == "exam":
        advance(db,s,clock)
    else:
        save_attempt(db,item(db,s),s["mode"])
        update(db,s["id"],phase="feedback",deadline=None)


def show_material(db, s, q, clock):
    if media_type(q["media"]) == "video":
        update(db,s["id"],phase="media",media_started=None,deadline=clock + PLAY_START_TIMEOUT_MS)
    else:
        update(db,s["id"],phase="answer",deadline=clock + 15000)


def tick(db, s, clock):
    if s["status"] != "active":
        return s
    if s["exam_end"] and clock >= s["exam_end"]:
        if s["phase"] == "media":
            update(db,s["id"],phase="technical",status="technical",deadline=None,exam_end=None)
            return session(db,s["id"])
        if s["phase"] == "answer":
            db.execute("UPDATE study_item SET submitted=? WHERE sid=? AND round=? AND pos=?",
                       (min(s["deadline"] or clock,s["exam_end"]),s["id"],s["round"],s["pos"]))
        finish_session(db,s,s["exam_end"])
    elif s["deadline"] and clock >= s["deadline"]:
        if s["phase"] == "read":
            show_material(db,s,json.loads(item(db,s)["snapshot"]),s["deadline"])
            return tick(db,session(db,s["id"]),clock)
        if s["phase"] == "media":
            update(db,s["id"],phase="technical",status="technical",deadline=None,exam_end=None)
            return session(db,s["id"])
        if s["phase"] == "answer":
            submit(db,s,s["deadline"])
    return session(db,s["id"])


def show_result(db, s):
    items = []
    first = {"correct": 0, "total": 0}
    score = possible = correct = 0
    for i in db.execute("SELECT * FROM study_item WHERE sid=? ORDER BY round,pos",(s["id"],)):
        q = json.loads(i["snapshot"])
        answered = i["submitted"] is not None
        if not answered and s["mode"] != "exam":
            continue
        hit = answered and q["answer"] == i["selected"]
        correct += int(hit)
        score += q["points"] if hit else 0
        possible += q["points"]
        if i["round"] == 1:
            first["total"] += 1
            first["correct"] += int(hit)
        items.append({"question":public_question(db,q),"answer":q["answer"],
                      "selected":i["selected"] if answered else None,"correct":hit,
                      "round":i["round"],"explanation":explanation(db,q)})
    return {"correct":correct,"total":len(items),"score":score,"maxScore":possible,
            "passed":score >= 68 if s["mode"] == "exam" else None,"firstRound":first,"items":items}


def view(db, s, clock):
    result = {"id":s["id"],"mode":s["mode"],"status":s["status"],"position":s["pos"],"total":s["total"],
              "round":s["round"],"phase":s["phase"],"deadline":s["deadline"],"examDeadline":s["exam_end"],
              "serverNow":clock,"question":None,"selected":None,"feedback":None,"result":None}
    if s["status"] == "finished":
        result["result"] = show_result(db,s)
        return result
    i = item(db,s)
    q = json.loads(i["snapshot"])
    result.update(question=public_question(db,q,exam=s["mode"] == "exam"),selected=i["selected"])
    if s["phase"] == "media":
        result["mediaStartedAt"] = s["media_started"]
    if s["phase"] == "feedback":
        result["feedback"] = {"selected":i["selected"],"answer":q["answer"],"correct":q["answer"] == i["selected"],
                              "explanation":explanation(db,q)}
    return result


def event(db, s, b, clock):
    if s["status"] == "finished" or (s["pos"],s["round"]) != (b.get("position"),b.get("round")):
        return
    action, phase = b.get("action"), s["phase"]
    i = item(db,s)
    q = json.loads(i["snapshot"])
    exam = s["mode"] == "exam"
    if action == "mediaError":
        if q["media"] and phase not in ("feedback","technical"):
            update(db,s["id"],phase="technical",status="technical",deadline=None,exam_end=None)
        return
    if action == "skip" and phase == "technical" and not exam:
        update(db,s["id"],status="active")
        advance(db,s,clock)
        return
    if action == "finish":
        if phase == "technical" and exam:
            raise ValueError("Błąd techniczny materiału. Wznów albo rozpocznij nowy egzamin.")
        if phase == "answer" and exam:
            db.execute("UPDATE study_item SET submitted=? WHERE sid=? AND round=? AND pos=?",
                       (clock,s["id"],s["round"],s["pos"]))
        finish_session(db,s,clock)
        return
    if action == "ready":
        if phase not in ("loading","technical"):
            return
        if not public_question(db,q)["mediaReady"]:
            raise ValueError("Wymagany materiał nie jest gotowy.")
        if phase == "technical" and exam:
            raise ValueError("Przerwany egzamin nie podlega ocenie. Rozpocznij nową symulację.")
        timed = json.loads(s["config"]).get("timed",False)
        next_phase = "read" if exam and q["scope"] == "basic" else "answer"
        duration = (20000 if next_phase == "read" else 50000) if exam or timed else None
        update(db,s["id"],status="active",phase=next_phase,deadline=clock+duration if duration else None,
               exam_end=(s["exam_end"] or clock+25*60000) if exam else None)
        db.execute("UPDATE study_item SET opened=? WHERE sid=? AND round=? AND pos=?",
                   (clock,s["id"],s["round"],s["pos"]))
        db.execute("INSERT OR IGNORE INTO study_seen VALUES(?,?,?)",(q["id"],q["rev"],clock))
        return
    if action == "start" and phase == "read":
        show_material(db,s,q,clock)
    elif action == "videoPlaying" and phase == "media":
        if not s["media_started"]:
            update(db,s["id"],media_started=clock,deadline=clock + (q.get("durationMs") or 60000) + PLAY_GRACE_MS)
    elif action == "videoEnded" and phase == "media":
        if s["media_started"] and clock >= s["media_started"] + (q.get("durationMs") or 0) - 1500:
            update(db,s["id"],phase="answer",deadline=clock+15000)
    elif action in ("select","submit") and phase == "answer":
        choice = b.get("choice", i["selected"])
        opts = json.loads(q["options"]) if isinstance(q["options"],str) else q["options"]
        if choice not in opts and not (exam and choice is None):
            raise ValueError("Wybierz jedną z dostępnych odpowiedzi.")
        confidence = b.get("confidence",i["confidence"]) or ""
        if confidence not in CONFIDENCES:
            raise ValueError("Nieprawidłowa ocena pewności.")
        db.execute("UPDATE study_item SET selected=?,confidence=? WHERE sid=? AND round=? AND pos=?",
                   (choice,"" if exam else confidence,s["id"],s["round"],s["pos"]))
        if action == "submit":
            submit(db,s,clock)
        else:
            update(db,s["id"])
    elif action == "next" and phase == "feedback":
        advance(db,s,clock)
    elif action not in ("ready","start","videoPlaying","videoEnded","select","submit","next","mediaError","finish"):
        raise ValueError("Nieznane zdarzenie sesji.")


def dashboard(db):
    qs = catalogue(db)
    current, attempted = stats(db)
    clock = now_ms()
    totals = dict.fromkeys(("seen","solved","firstCorrect","mastered","due","new","bookmarked","wrong","uncertain",
                            "guessed","highConfidenceErrors","changed","added","excluded","missingMedia"),0)
    seen = {tuple(r) for r in db.execute("SELECT qid,rev FROM study_seen")}
    topics = {}
    for q in qs:
        key = (q["id"],q["rev"])
        s = current.get(key)
        for flag in flags(q,s,attempted,clock) - {"review"}:
            totals[flag] += 1
        totals["seen"] += int(key in seen)
        totals["missingMedia"] += int(not eligible(q))
        totals["excluded"] += int(bool(q["issue"]))
        name = q["topic"] or "Do opracowania"
        t = topics.setdefault(name,{"name":name,"total":0,"solved":0,"correct":0,"attempts":0})
        t["total"] += 1
        if s:
            totals["solved"] += 1
            totals["firstCorrect"] += int(s["first"])
            totals["mastered"] += int(s["streak"] >= 3)
            totals["highConfidenceErrors"] += s["highErrors"]
            t["solved"] += 1
            t["correct"] += s["correctCount"]
            t["attempts"] += s["count"]
    last = db.execute("SELECT MAX(at) FROM study_attempt").fetchone()[0]
    totals["changedSinceStudy"] = 0
    if last and db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='source_releases'").fetchone():
        added, changed = set(), set()
        for release in db.execute("SELECT report FROM source_releases WHERE stamp>? ORDER BY stamp",(last*1000,)):
            diff = json.loads(release[0]).get("diff",{})
            added.update(diff.get("added",[]))
            changed.update(diff.get("changed",[]))
        totals.update(added=len(added),changedSinceStudy=len(changed))
    active = rows(db,"""SELECT id,mode,pos AS position,total,status FROM study_session
                        WHERE status='active' OR (status='technical' AND mode!='exam')
                        ORDER BY updated DESC LIMIT 20""")
    exams = rows(db,"SELECT id,score,finished AS finishedAt FROM study_session WHERE mode='exam' AND status='finished' ORDER BY finished DESC")
    for e in exams:
        e["passed"] = e["score"] >= 68
    exam_date = db.execute("SELECT v FROM study_setting WHERE k='examDate'").fetchone()
    exam_date = exam_date[0] if exam_date else ""
    target = totals["new"] + totals["due"]
    goal = None
    if exam_date:
        days = max(1, (date.fromisoformat(exam_date) - day(clock)).days + 1)
        goal = math.ceil(target / days)
    totals.update(total=len(qs),topics=sorted(topics.values(),key=lambda t:t["name"]),
                  activeSession=active[0] if active else None,openSessions=active,exams=exams,examDate=exam_date,dailyGoal=goal)
    return totals


def mark(db, qid, body):
    q = one(db,"SELECT id,rev FROM questions WHERE id=? AND active=1",(qid,))
    updates = {}
    for k in ("bookmarked","review"):
        if k in body:
            if not isinstance(body[k],bool):
                raise ValueError("Oczekiwano wartości logicznej.")
            updates[k] = int(body[k])
    if "note" in body:
        if not isinstance(body["note"],str) or len(body["note"]) > 20000:
            raise ValueError("Notatka ma limit 20 000 znaków.")
        updates["note"] = body["note"]
    if updates:
        db.execute("INSERT OR IGNORE INTO study_mark(qid) VALUES(?)",(qid,))
        db.execute("UPDATE study_mark SET " + ",".join(k + "=?" for k in updates) + " WHERE qid=?",
                   (*updates.values(),qid))
    if "problem" in body:
        msg = body["problem"]
        if not isinstance(msg,str) or not msg.strip() or len(msg)>4000:
            raise ValueError("Podaj opis zgłoszenia (do 4000 znaków).")
        db.execute("INSERT INTO study_problem VALUES(?,?,?,?,?)",(str(uuid4()),qid,q["rev"],msg.strip(),now_ms()))
    return {"ok":True}


def offline_pack(db, c):
    if c["mode"] == "exam":
        raise ValueError("Offline działa w trybach nauki.")
    items, missing, assets = [], set(), set()
    for q in queue(c,pool(db,c)):
        obj = snapshot(q)
        db.execute("INSERT OR IGNORE INTO study_pack_item VALUES(?,?,?)",(q["id"],q["rev"],dump(obj)))
        if q["media"]:
            if eligible(q):
                assets.add(q["media"])
            else:
                missing.add(q["media"])
        expl = explanation(db,q)
        items.append({"question":public_question(db,q),"answer":q["answer"],"explanation":expl,
                      "explanationVersion":explanation_version(expl)})
    size = len(dump(items).encode("utf-8"))
    size += sum(r["bytes"] or 0 for r in db.execute("SELECT name,bytes FROM assets") if r["name"] in assets)
    return {"createdAt":now_ms(),"items":items,"bytes":size,"missingMedia":len(missing)}


def explanation_version(expl):
    canonical = json.dumps(expl, ensure_ascii=False, sort_keys=True, separators=(",",":"))
    return hashlib.sha256(canonical.encode()).hexdigest()


def offline_status(db, items):
    if not isinstance(items,list) or len(items)>10000:
        raise ValueError("Nieprawidłowa lista rewizji pakietu.")
    stale = []
    for i in items:
        if not isinstance(i,dict) or type(i.get("id")) is not int:
            raise ValueError("Nieprawidłowy identyfikator pytania w pakiecie.")
        q = db.execute("SELECT id,rev FROM questions WHERE id=? AND active=1",(i["id"],)).fetchone()
        if not q or q["rev"] != i.get("rev") or explanation_version(explanation(db,q)) != i.get("explanationVersion"):
            stale.append(i["id"])
    return {"stale":stale}


def offline_sync(db, items):
    if not isinstance(items,list) or len(items)>10000:
        raise ValueError("Nieprawidłowa partia prób offline.")
    accepted, stale = [], []
    for a in items:
        if not isinstance(a,dict):
            raise ValueError("Nieprawidłowa próba offline.")
        attempt_id = str(UUID(str(a.get("id",""))))
        qid, rev = a.get("questionId"), a.get("rev")
        if type(qid) is not int or not isinstance(rev,str):
            raise ValueError("Nieprawidłowa rewizja pytania.")
        packed = db.execute("SELECT snapshot FROM study_pack_item WHERE qid=? AND rev=?",(qid,rev)).fetchone()
        if not packed:
            raise ValueError("Brak zapisanej rewizji pakietu offline.")
        q = json.loads(packed[0])
        if q["media"] and not q.get("asset_path"):
            raise ValueError("Brak materiału w pakiecie. Próba nie została zapisana.")
        choice, confidence = a.get("choice"), a.get("confidence") or ""
        opts = json.loads(q["options"]) if isinstance(q["options"],str) else q["options"]
        if choice not in opts or confidence not in CONFIDENCES:
            raise ValueError("Nieprawidłowa odpowiedź offline.")
        clock = now_ms()
        at, duration = a.get("at",clock), a.get("timeMs",0)
        if type(at) is not int or not 0 < at <= clock + DAY or type(duration) is not int or not 0 <= duration <= 365*DAY:
            raise ValueError("Nieprawidłowy czas próby offline.")
        prev = db.execute("SELECT qid,rev,choice FROM study_attempt WHERE id=?",(attempt_id,)).fetchone()
        if prev and tuple(prev) != (qid,rev,choice):
            raise ValueError("Ten identyfikator próby wskazuje inną odpowiedź.")
        db.execute("""INSERT OR IGNORE INTO study_attempt
                   (id,qid,rev,choice,correct,at,time_ms,confidence,mode,hinted)
                   VALUES(?,?,?,?,?,?,?,?,'offline',0)""",
                   (attempt_id,qid,rev,choice,int(choice == q["answer"]),at,duration,confidence))
        db.execute("INSERT OR IGNORE INTO study_seen VALUES(?,?,?)",(qid,rev,at))
        accepted.append(attempt_id)
        if not db.execute("SELECT 1 FROM questions WHERE id=? AND rev=? AND active=1",(qid,rev)).fetchone():
            stale.append(attempt_id)
    return {"accepted":accepted,"stale":stale}


def backup(db):
    return {"format":"prawko-progress-v1","createdAt":now_ms(),
            "tables":{name:rows(db,"SELECT * FROM " + name) for name in STUDY_TABLES}}


def restore(db, data):
    if data.get("format") != "prawko-progress-v1" or not isinstance(data.get("tables"),dict):
        raise ValueError("Nieobsługiwany format kopii postępu.")
    tables = data["tables"]
    if set(tables) != set(STUDY_TABLES):
        raise ValueError("Brak tabel lub nieznane tabele w kopii.")
    # Merge sessions as a unit. Mixing queues or cursor positions from two snapshots
    # would break resume and duplicate-submit protection.
    skip_sessions = set()
    for s in tables["study_session"]:
        old = db.execute("SELECT updated FROM study_session WHERE id=?",(s["id"],)).fetchone()
        if old and old[0] >= s["updated"]:
            skip_sessions.add(s["id"])
    try:
        for name in STUDY_TABLES:
            columns = [r["name"] for r in db.execute("PRAGMA table_info(" + name + ")")]
            records = tables[name]
            if not isinstance(records,list):
                raise ValueError("Nieprawidłowy format tabel w kopii.")
            for r in records:
                if isinstance(r,dict) and name == "study_session" and "media_started" not in r:
                    r = dict(r,media_started=None)
                if not isinstance(r,dict) or set(r) != set(columns):
                    raise ValueError("Nieprawidłowe kolumny w kopii.")
                if name == "study_session" and r["id"] in skip_sessions:
                    continue
                if name == "study_item" and r["sid"] in skip_sessions:
                    continue
                if name == "study_item" or name == "study_pack_item":
                    q = json.loads(r["snapshot"])
                    if not {"id","rev","options","text","answer","media","topic","scope","kind","points","issue"} <= q.keys():
                        raise ValueError("Nieprawidłowa rewizja w kopii.")
                if name == "study_setting" and r["k"] == "examDate" and r["v"]:
                    date.fromisoformat(r["v"])
                if name == "study_attempt":
                    day(r["at"])
                    if r["time_ms"] < 0 or r["correct"] not in (0,1) or r["confidence"] not in CONFIDENCES:
                        raise ValueError("Nieprawidłowa próba w kopii.")
                op = "IGNORE" if name in ("study_attempt","study_seen","study_problem","study_pack_item") else "REPLACE"
                db.execute("INSERT OR " + op + " INTO " + name + " VALUES(" + ",".join("?" for _ in columns) + ")",
                           tuple(r[k] for k in columns))
    except (sqlite3.Error,TypeError,KeyError,OverflowError,OSError) as exc:
        raise ValueError("Nieprawidłowe dane w kopii zapasowej.") from exc
    return {"ok":True}


def handle(db, method, path, body, query):
    db.row_factory = sqlite3.Row
    clock = now_ms()
    if not isinstance(body,dict):
        raise ValueError("Oczekiwano obiektu JSON.")
    if method == "GET" and path in ("/api/dashboard","/api/topics"):
        data = dashboard(db)
        return data if path.endswith("dashboard") else {"topics":data["topics"]}
    if method == "POST" and path == "/api/pool":
        c = config(body)
        return {"available":len(pool(db,c))}
    if method == "POST" and path == "/api/sessions":
        sid = create_session(db,config(body))
        return view(db,session(db,sid),clock)
    match = re.fullmatch(r"/api/sessions/([a-f0-9-]{36})(/event)?",path)
    if match:
        sid, suffix = match.groups()
        s = session(db,sid)
        # A media error must take precedence over a delayed timeout from a hidden tab.
        if not (method == "POST" and suffix and body.get("action") == "mediaError"):
            s = tick(db,s,clock)
        if method == "POST" and suffix:
            event(db,s,body,clock)
        elif method != "GET" or suffix:
            raise LookupError("Nieznany adres sesji.")
        return view(db,session(db,sid),clock)
    if method == "GET" and path == "/api/questions":
        c = config({"topics":[query["topic"]] if query.get("topic") else [],"state":query.get("state")})
        qs = pool(db,c)
        term = query.get("q","").strip().casefold()
        if term:
            qs = [q for q in qs if term == str(q["id"]) or term in q["text"].casefold()]
        offset = max(0,int(query.get("offset",0)))
        limit = min(300,max(1,int(query.get("limit",30))))
        return {"total":len(qs),"items":[public_question(db,q) for q in qs[offset:offset+limit]]}
    match = re.fullmatch(r"/api/question/([0-9]+)",path)
    if method == "POST" and match:
        return mark(db,int(match.group(1)),body)
    if path == "/api/presets" and method == "GET":
        items = rows(db,"SELECT * FROM study_preset ORDER BY name,id")
        for p in items:
            p["config"] = json.loads(p["config"])
        return {"items":items}
    if path == "/api/presets" and method == "POST":
        name = body.get("name")
        if not isinstance(name,str) or not name.strip() or len(name)>200:
            raise ValueError("Podaj nazwę zestawu (do 200 znaków).")
        sid = str(uuid4())
        db.execute("INSERT INTO study_preset VALUES(?,?,?)",(sid,name.strip(),dump(config(body.get("config")))))
        return {"id":sid}
    if path.startswith("/api/presets/") and method == "DELETE":
        db.execute("DELETE FROM study_preset WHERE id=?",(path.rsplit("/",1)[1],))
        return {"ok":True}
    if path == "/api/settings" and method == "POST":
        d = body.get("examDate","")
        if not isinstance(d,str):
            raise ValueError("Nieprawidłowa data egzaminu.")
        if d:
            d = date.fromisoformat(d).isoformat()
        db.execute("INSERT OR REPLACE INTO study_setting VALUES('examDate',?)",(d,))
        return {"ok":True}
    if path == "/api/offline/pack" and method == "POST":
        return offline_pack(db,config(body))
    if path == "/api/offline/status" and method == "POST":
        return offline_status(db,body.get("items"))
    if path == "/api/offline/sync" and method == "POST":
        return offline_sync(db,body.get("attempts"))
    if path == "/api/backup" and method == "GET":
        return backup(db)
    if path == "/api/restore" and method == "POST":
        return restore(db,body)
    raise LookupError("Nieznany adres API.")
