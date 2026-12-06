use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Europe::Warsaw;
use rusqlite::{Connection, OptionalExtension, Params, params, params_from_iter, types::ValueRef};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::sessions::{explanation, media_type, public_question, queue, snapshot};

const DAY: i64 = 86_400_000;
const TABLES: [&str; 9] = [
    "study_setting",
    "study_mark",
    "study_problem",
    "study_preset",
    "study_session",
    "study_item",
    "study_attempt",
    "study_seen",
    "study_pack_item",
];

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(r#"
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
        hinted INTEGER NOT NULL DEFAULT 0,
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
"#)?;
    let has_media_started: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('study_session') WHERE name='media_started')",
        [], |r| r.get(0))?;
    if !has_media_started {
        db.execute(
            "ALTER TABLE study_session ADD COLUMN media_started INTEGER",
            [],
        )?;
    }
    let has_item_hint: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('study_item') WHERE name='hinted')",
        [],
        |r| r.get(0),
    )?;
    if !has_item_hint {
        db.execute(
            "ALTER TABLE study_item ADD COLUMN hinted INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

pub fn rows(db: &Connection, sql: &str, args: impl Params) -> Result<Vec<Value>> {
    let mut statement = db.prepare_cached(sql)?;
    let names: Vec<String> = statement
        .column_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut cursor = statement.query(args)?;
    let mut result = Vec::new();
    while let Some(row) = cursor.next()? {
        let mut object = Map::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            let value = match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => Value::from(n),
                ValueRef::Real(f) => Value::from(f),
                ValueRef::Text(s) => Value::from(std::str::from_utf8(s)?),
                ValueRef::Blob(_) => bail!("Nieobsługiwane dane binarne w tabeli."),
            };
            object.insert(name.clone(), value);
        }
        result.push(Value::Object(object));
    }
    Ok(result)
}

pub fn one(db: &Connection, sql: &str, args: impl Params) -> Result<Value> {
    rows(db, sql, args)?
        .into_iter()
        .next()
        .ok_or_else(|| crate::not_found("Nie znaleziono rekordu."))
}

fn day(at: i64) -> Result<NaiveDate> {
    DateTime::from_timestamp_millis(at)
        .map(|t| t.with_timezone(&Warsaw).date_naive())
        .context("Nieprawidłowa data próby.")
}

fn integer(v: &Value) -> Result<i64> {
    v.as_i64()
        .ok_or_else(|| anyhow!("Oczekiwano liczby całkowitej."))
}

fn parse_number(v: &Value) -> Result<i64> {
    match v.as_str() {
        Some(s) => Ok(s.trim().parse()?),
        None => integer(v),
    }
}

fn string(v: &Value) -> Result<&str> {
    v.as_str().context("Oczekiwano tekstu.")
}

fn text<'a>(q: &'a Value, k: &str) -> &'a str {
    q[k].as_str().unwrap_or("")
}

fn topic(q: &Value) -> &str {
    match text(q, "topic") {
        "" => "Do opracowania",
        t => t,
    }
}

pub fn eligible(q: &Value) -> bool {
    text(q, "media").is_empty()
        || (q["asset_status"] == "ready" && !text(q, "asset_path").is_empty())
}

fn catalogue(db: &Connection) -> Result<Vec<Value>> {
    rows(db, "SELECT q.*, a.path AS asset_path, a.status AS asset_status, a.fingerprint AS asset_version,
        a.details AS asset_details, COALESCE(m.bookmarked,0) AS bookmarked, COALESCE(m.review,0) AS review,
        COALESCE(m.note,'') AS note FROM questions q LEFT JOIN assets a ON a.name=q.media
        LEFT JOIN study_mark m ON m.qid=q.id WHERE q.active=1 ORDER BY q.id", [])
}

type Revision = (i64, String);
#[derive(Default)]
struct Knowledge {
    first_correct: bool,
    count: i64,
    correct_count: i64,
    high_errors: i64,
    correct: bool,
    confidence: String,
    streak: usize,
    streak_day: Option<NaiveDate>,
    due_at: i64,
}

#[derive(Default)]
struct Stats {
    current: HashMap<Revision, Knowledge>,
    attempted_ids: HashSet<i64>,
}

fn stats(db: &Connection) -> Result<Stats> {
    let mut result = Stats::default();
    let mut stmt = db
        .prepare("SELECT qid,rev,correct,confidence,hinted,at FROM study_attempt ORDER BY at,id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let correct: bool = row.get(2)?;
        let confidence: String = row.get(3)?;
        let hinted: bool = row.get(4)?;
        let at: i64 = row.get(5)?;
        result.attempted_ids.insert(id);
        let s = result.current.entry((id, row.get(1)?)).or_default();
        if s.count == 0 {
            s.first_correct = correct;
        }
        let good = correct && !hinted && !matches!(confidence.as_str(), "uncertain" | "guess");
        if good {
            let date = day(at)?;
            if s.streak_day != Some(date) {
                s.streak += 1;
                s.streak_day = Some(date);
            }
        } else {
            s.streak = 0;
            s.streak_day = None;
        }
        s.count += 1;
        s.high_errors += i64::from(!correct && confidence == "sure");
        s.correct_count += i64::from(correct);
        s.correct = correct;
        s.confidence = confidence;
        s.due_at = at.saturating_add([1, 3, 7, 14, 30][s.streak.clamp(1, 5) - 1] * DAY);
    }
    Ok(result)
}

fn revision(q: &Value) -> Result<Revision> {
    Ok((integer(&q["id"])?, string(&q["rev"])?.to_owned()))
}

impl Stats {
    fn flags(&self, q: &Value, key: &Revision, clock: i64) -> Vec<&'static str> {
        let mut flags = Vec::new();
        let review = q["review"].as_i64().unwrap_or(0) != 0;
        if let Some(s) = self.current.get(key) {
            if !s.correct {
                flags.push("wrong");
            }
            match s.confidence.as_str() {
                "guess" => flags.push("guessed"),
                "uncertain" => flags.push("uncertain"),
                _ => (),
            }
            if s.due_at <= clock && !review {
                flags.push("due");
            }
        } else {
            flags.push("new");
            if self.attempted_ids.contains(&key.0) {
                flags.push("changed");
            }
        }
        if q["bookmarked"].as_i64().unwrap_or(0) != 0 {
            flags.push("bookmarked");
        }
        if review {
            flags.extend(["review", "due"]);
        }
        flags
    }
}

pub fn config(body: &Value) -> Result<Value> {
    let mut c = body
        .as_object()
        .context("Oczekiwano konfiguracji zestawu.")?
        .clone();
    c.retain(|_, v| {
        !v.is_null() && v != "" && v != "any" && !v.as_array().is_some_and(Vec::is_empty)
    });
    c.entry("mode").or_insert(json!("study"));
    c.entry("order").or_insert(json!("ordered"));
    c.entry("count").or_insert(json!("all"));
    let enums: &[(&str, &[&str])] = &[
        ("mode", &["study", "exam", "mastery"]),
        ("order", &["ordered", "random", "balanced"]),
        ("kind", &["TN", "ABC"]),
        ("media", &["image", "video", "none"]),
        (
            "state",
            &[
                "new",
                "wrong",
                "uncertain",
                "guessed",
                "bookmarked",
                "due",
                "review",
                "changed",
            ],
        ),
    ];
    for &(k, choices) in enums {
        if let Some(v) = c.get(k) {
            ensure!(
                v.as_str().is_some_and(|s| choices.contains(&s)),
                "Nieprawidłowa wartość filtra {k}"
            );
        }
    }
    if c["count"] != "all" {
        let n = parse_number(&c["count"])?;
        ensure!((1..=100_000).contains(&n), "Nieprawidłowa liczba pytań.");
        c.insert("count".into(), n.into());
    }
    if let Some(points) = c.get_mut("points") {
        let n = parse_number(points)?;
        ensure!((1..=3).contains(&n), "Nieprawidłowy filtr punktów.");
        *points = n.into();
    }
    if let Some(v) = c.get("topics") {
        ensure!(
            v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            "Podaj listę tematów."
        );
    }
    if let Some(v) = c.get("ids") {
        ensure!(
            v.as_array()
                .is_some_and(|a| a.iter().all(|n| n.as_i64().is_some())),
            "Podaj listę numerów pytań."
        );
    }
    if let Some(v) = c.get("timed") {
        ensure!(v.is_boolean(), "Nieprawidłowa opcja czasu.");
    }
    if let Some(v) = c.get("autoHints") {
        ensure!(v.is_boolean(), "Nieprawidłowa opcja podpowiedzi.");
    }
    Ok(Value::Object(c))
}

pub fn pool(db: &Connection, c: &Value) -> Result<Vec<Value>> {
    let mut qs = catalogue(db)?;
    if c["mode"] == "exam" {
        qs.retain(|q| {
            text(q, "issue").is_empty()
                && eligible(q)
                && matches!(
                    (text(q, "scope"), text(q, "kind")),
                    ("basic", "TN") | ("special", "ABC")
                )
        });
        return Ok(qs);
    }
    let ids = c["ids"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect::<HashSet<_>>());
    let topics = c["topics"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect::<HashSet<_>>());
    let progress = if c.get("state").is_some() {
        Some(stats(db)?)
    } else {
        None
    };
    let now = now_ms();
    let mut result = Vec::new();
    for q in qs {
        if ids
            .as_ref()
            .is_some_and(|ids| !q["id"].as_i64().is_some_and(|id| ids.contains(&id)))
            || topics
                .as_ref()
                .is_some_and(|topics| !topics.contains(topic(&q)))
            || c.get("kind").is_some_and(|k| k != &q["kind"])
            || c.get("points").is_some_and(|k| k != &q["points"])
            || c.get("media")
                .is_some_and(|k| k != media_type(text(&q, "media")))
        {
            continue;
        }
        if let Some(p) = &progress {
            if !p.flags(&q, &revision(&q)?, now).contains(&text(c, "state")) {
                continue;
            }
        }
        result.push(q);
    }
    Ok(result)
}

fn dashboard(db: &Connection) -> Result<Value> {
    let qs = catalogue(db)?;
    let stats = stats(db)?;
    let clock = now_ms();
    let mut totals: BTreeMap<&str, i64> = [
        "seen",
        "solved",
        "firstCorrect",
        "mastered",
        "due",
        "new",
        "bookmarked",
        "wrong",
        "uncertain",
        "guessed",
        "highConfidenceErrors",
        "changed",
        "added",
        "excluded",
        "missingMedia",
        "changedSinceStudy",
    ]
    .into_iter()
    .map(|key| (key, 0))
    .collect();
    let seen: HashSet<Revision> = db
        .prepare("SELECT qid,rev FROM study_seen")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    #[derive(Default)]
    struct Topic {
        total: i64,
        solved: i64,
        correct: i64,
        attempts: i64,
    }
    let mut topics: BTreeMap<&str, Topic> = BTreeMap::new();
    for q in &qs {
        let key = revision(q)?;
        for flag in stats.flags(q, &key, clock) {
            if flag != "review" {
                *totals.entry(flag).or_default() += 1;
            }
        }
        *totals.entry("seen").or_default() += i64::from(seen.contains(&key));
        *totals.entry("missingMedia").or_default() += i64::from(!eligible(q));
        *totals.entry("excluded").or_default() += i64::from(!text(q, "issue").is_empty());
        let t = topics.entry(topic(q)).or_default();
        t.total += 1;
        if let Some(s) = stats.current.get(&key) {
            *totals.entry("solved").or_default() += 1;
            *totals.entry("firstCorrect").or_default() += i64::from(s.first_correct);
            *totals.entry("mastered").or_default() += i64::from(s.streak >= 3);
            *totals.entry("highConfidenceErrors").or_default() += s.high_errors;
            t.solved += 1;
            t.correct += s.correct_count;
            t.attempts += s.count;
        }
    }
    let last: Option<i64> = db.query_row("SELECT MAX(at) FROM study_attempt", [], |r| r.get(0))?;
    if let Some(last) = last {
        let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='source_releases')",[],|r|r.get(0))?;
        if exists {
            let mut added = HashSet::new();
            let mut changed = HashSet::new();
            let mut stmt =
                db.prepare("SELECT report FROM source_releases WHERE stamp>? ORDER BY stamp")?;
            for raw in stmt.query_map([last.saturating_mul(1000)], |r| r.get::<_, String>(0))? {
                let report: Value = serde_json::from_str(&raw?)?;
                for (k, set) in [("added", &mut added), ("changed", &mut changed)] {
                    if let Some(ids) = report["diff"][k].as_array() {
                        set.extend(ids.iter().filter_map(Value::as_i64));
                    }
                }
            }
            totals.insert("added", added.len() as i64);
            totals.insert("changedSinceStudy", changed.len() as i64);
        }
    }
    let active = rows(
        db,
        "SELECT id,mode,pos AS position,total,status FROM study_session WHERE status='active' OR (status='technical' AND mode!='exam') ORDER BY updated DESC LIMIT 20",
        [],
    )?;
    let mut exams = rows(
        db,
        "SELECT id,score,finished AS finishedAt FROM study_session WHERE mode='exam' AND status='finished' ORDER BY finished DESC",
        [],
    )?;
    for e in &mut exams {
        e["passed"] = json!(integer(&e["score"])? >= 68);
    }
    let exam_date: String = db
        .query_row("SELECT v FROM study_setting WHERE k='examDate'", [], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or_default();
    let mut goal = None;
    if !exam_date.is_empty() {
        let days = ((parse_date(&exam_date)? - day(clock)?).num_days() + 1).max(1);
        goal = Some((totals["new"] + totals["due"] + days - 1) / days);
    }
    let mut out = json!(totals);
    out["total"] = json!(qs.len());
    out["topics"]=Value::Array(topics.into_iter().map(|(name,t)| json!({"name":name,"total":t.total,"solved":t.solved,"correct":t.correct,"attempts":t.attempts})).collect());
    out["activeSession"] = json!(active.first());
    out["openSessions"] = Value::Array(active);
    let clearable = db
        .prepare_cached(
            "SELECT id FROM study_session WHERE status IN ('active','technical') ORDER BY id",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    out["clearableSessionIds"] = json!(clearable);
    out["exams"] = Value::Array(exams);
    out["examDate"] = json!(exam_date);
    out["dailyGoal"] = json!(goal);
    Ok(out)
}

fn parse_date(s: &str) -> Result<NaiveDate> {
    let date = NaiveDate::parse_from_str(s, "%Y-%m-%d").context("Nieprawidłowa data egzaminu.")?;
    ensure!(
        s.len() == 10
            && s.as_bytes()[4] == b'-'
            && s.as_bytes()[7] == b'-'
            && !s.starts_with("0000"),
        "Nieprawidłowa data egzaminu."
    );
    Ok(date)
}

fn mark(db: &Connection, qid: i64, body: &Value) -> Result<Value> {
    let q = one(
        db,
        "SELECT id,rev FROM questions WHERE id=? AND active=1",
        [qid],
    )?;
    if ["bookmarked", "review", "note"]
        .iter()
        .any(|k| body.get(*k).is_some())
    {
        db.execute("INSERT OR IGNORE INTO study_mark(qid) VALUES(?)", [qid])?;
        for key in ["bookmarked", "review"] {
            if let Some(value) = body.get(key) {
                let checked = value.as_bool().context("Oczekiwano wartości logicznej.")?;
                db.execute(
                    &format!("UPDATE study_mark SET {key}=? WHERE qid=?"),
                    params![checked, qid],
                )?;
            }
        }
        if let Some(note) = body.get("note") {
            let note = string(note)?;
            ensure!(
                note.chars().count() <= 20000,
                "Notatka ma limit 20 000 znaków."
            );
            db.execute(
                "UPDATE study_mark SET note=? WHERE qid=?",
                params![note, qid],
            )?;
        }
    }
    if let Some(problem) = body.get("problem") {
        let msg = string(problem)?;
        ensure!(
            !msg.trim().is_empty() && msg.chars().count() <= 4000,
            "Podaj opis zgłoszenia (do 4000 znaków)."
        );
        db.execute(
            "INSERT INTO study_problem VALUES(?,?,?,?,?)",
            params![
                Uuid::new_v4().to_string(),
                qid,
                string(&q["rev"])?,
                msg.trim(),
                now_ms()
            ],
        )?;
    }
    Ok(json!({"ok":true}))
}

fn explanation_version(expl: &Value) -> Result<String> {
    let mut sorted = expl.clone();
    sorted.sort_all_objects();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&sorted)?)
    ))
}

fn offline_pack(db: &Connection, c: &Value) -> Result<Value> {
    ensure!(c["mode"] != "exam", "Offline działa w trybach nauki.");
    let mut assets = HashSet::new();
    let mut missing = HashSet::new();
    let mut items = Vec::new();
    for q in queue(c, pool(db, c)?)? {
        let obj = snapshot(&q)?;
        db.execute(
            "INSERT OR IGNORE INTO study_pack_item VALUES(?,?,?)",
            params![
                integer(&q["id"])?,
                string(&q["rev"])?,
                serde_json::to_string(&obj)?
            ],
        )?;
        let media = text(&q, "media");
        if !media.is_empty() {
            if eligible(&q) {
                assets.insert(media.to_owned());
            } else {
                missing.insert(media.to_owned());
            }
        }
        let expl = explanation(db, &q)?;
        let mut question = public_question(db, &q, false)?;
        if c["autoHints"] == true {
            question["hint"] = json!(crate::sessions::study_hint(&obj, &expl));
        }
        items.push(json!({"question":question,"answer":q["answer"],
            "explanationVersion":explanation_version(&expl)?,"explanation":expl}));
    }
    let mut size = serde_json::to_vec(&items)?.len() as i64;
    let mut stmt = db.prepare_cached("SELECT COALESCE(bytes,0) FROM assets WHERE name=?")?;
    for asset in assets {
        size += stmt.query_row([asset], |r| r.get::<_, i64>(0))?;
    }
    Ok(json!({"createdAt":now_ms(),"items":items,"bytes":size,"missingMedia":missing.len()}))
}

fn offline_status(db: &Connection, items: &Value) -> Result<Value> {
    let items = items
        .as_array()
        .filter(|a| a.len() <= 10000)
        .context("Nieprawidłowa lista rewizji pakietu.")?;
    let mut stale = Vec::new();
    for i in items {
        let id = i["id"]
            .as_i64()
            .context("Nieprawidłowy identyfikator pytania w pakiecie.")?;
        let rev: Option<String> = db
            .prepare_cached("SELECT rev FROM questions WHERE id=? AND active=1")?
            .query_row([id], |r| r.get(0))
            .optional()?;
        let fresh = if let Some(rev) = rev {
            i["rev"] == rev
                && i["explanationVersion"]
                    == explanation_version(&explanation(db, &json!({"id":id,"rev":rev}))?)?
        } else {
            false
        };
        if !fresh {
            stale.push(id);
        }
    }
    Ok(json!({"stale":stale}))
}

fn confidence(v: &str) -> bool {
    matches!(v, "" | "sure" | "uncertain" | "guess")
}

fn offline_sync(db: &Connection, items: &Value) -> Result<Value> {
    let items = items
        .as_array()
        .filter(|a| a.len() <= 10000)
        .context("Nieprawidłowa partia prób offline.")?;
    let mut accepted = Vec::new();
    let mut stale = Vec::new();
    for a in items {
        ensure!(a.is_object(), "Nieprawidłowa próba offline.");
        let id = Uuid::parse_str(string(&a["id"])?)?.to_string();
        let qid = integer(&a["questionId"])?;
        let rev = string(&a["rev"])?;
        let raw: String = db
            .prepare_cached("SELECT snapshot FROM study_pack_item WHERE qid=? AND rev=?")?
            .query_row(params![qid, rev], |r| r.get(0))
            .optional()?
            .context("Brak zapisanej rewizji pakietu offline.")?;
        let q: Value = serde_json::from_str(&raw)?;
        ensure!(
            text(&q, "media").is_empty() || !text(&q, "asset_path").is_empty(),
            "Brak materiału w pakiecie. Próba nie została zapisana."
        );
        let choice = string(&a["choice"])?;
        let hinted = a
            .get("hinted")
            .map(|v| {
                v.as_bool()
                    .context("Nieprawidłowa informacja o podpowiedzi.")
            })
            .transpose()?
            .unwrap_or(false);
        let conf = if a["confidence"].is_null() {
            ""
        } else {
            string(&a["confidence"])?
        };
        let opts = match q["options"].as_str() {
            Some(s) => serde_json::from_str(s)?,
            None => q["options"].clone(),
        };
        ensure!(
            opts.get(choice).is_some() && confidence(conf),
            "Nieprawidłowa odpowiedź offline."
        );
        let clock = now_ms();
        let at = a.get("at").map(integer).transpose()?.unwrap_or(clock);
        let duration = a.get("timeMs").map(integer).transpose()?.unwrap_or(0);
        ensure!(
            at > 0 && at <= clock + DAY && (0..=365 * DAY).contains(&duration),
            "Nieprawidłowy czas próby offline."
        );
        let prev: Option<(i64, String, Option<String>)> = db
            .prepare_cached("SELECT qid,rev,choice FROM study_attempt WHERE id=?")?
            .query_row([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        if let Some((old_id, old_rev, old_choice)) = prev {
            ensure!(
                old_id == qid && old_rev == rev && old_choice.as_deref() == Some(choice),
                "Ten identyfikator próby wskazuje inną odpowiedź."
            );
        }
        db.execute("INSERT OR IGNORE INTO study_attempt(id,qid,rev,choice,correct,at,time_ms,confidence,mode,hinted)
            VALUES(?,?,?,?,?,?,?,?,'offline',?)",params![id,qid,rev,choice,q["answer"]==choice,at,duration,conf,hinted])?;
        db.execute(
            "INSERT OR IGNORE INTO study_seen VALUES(?,?,?)",
            params![qid, rev, at],
        )?;
        let current: bool = db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM questions WHERE id=? AND rev=? AND active=1)",
            )?
            .query_row(params![qid, rev], |r| r.get(0))?;
        if !current {
            stale.push(id.clone());
        }
        accepted.push(id);
    }
    Ok(json!({"accepted":accepted,"stale":stale}))
}

fn backup(db: &Connection) -> Result<Value> {
    let mut tables = Map::new();
    for name in TABLES {
        tables.insert(
            name.into(),
            Value::Array(rows(db, &format!("SELECT * FROM {name}"), [])?),
        );
    }
    Ok(json!({"format":"prawko-progress-v1","createdAt":now_ms(),"tables":tables}))
}

fn backup_scalar(v: &Value) -> Result<rusqlite::types::Value> {
    use rusqlite::types::Value as Sql;
    Ok(match v {
        Value::Null => Sql::Null,
        Value::String(s) => Sql::Text(s.clone()),
        Value::Bool(v) => Sql::Integer(i64::from(*v)),
        Value::Number(n) if n.is_i64() => Sql::Integer(n.as_i64().unwrap()),
        Value::Number(n) if n.is_f64() => Sql::Real(n.as_f64().unwrap()),
        _ => bail!("Nieprawidłowe dane w kopii zapasowej."),
    })
}

fn restore(db: &Connection, data: &Value) -> Result<Value> {
    let tables = data["tables"]
        .as_object()
        .context("Nieobsługiwany format kopii postępu.")?;
    ensure!(
        data["format"] == "prawko-progress-v1",
        "Nieobsługiwany format kopii postępu."
    );
    ensure!(
        tables.len() == TABLES.len() && TABLES.iter().all(|t| tables.contains_key(*t)),
        "Brak tabel lub nieznane tabele w kopii."
    );

    let mut skip_sessions = HashSet::new();
    for s in tables["study_session"]
        .as_array()
        .context("Nieprawidłowy format tabel w kopii.")?
    {
        let id = string(&s["id"])?;
        let version = integer(&s["updated"])?;
        let prev: Option<i64> = db
            .prepare_cached("SELECT updated FROM study_session WHERE id=?")?
            .query_row([id], |r| r.get(0))
            .optional()?;
        if prev.is_some_and(|v| v >= version) {
            skip_sessions.insert(id);
        }
    }
    for name in TABLES {
        let columns: Vec<String> = db
            .prepare(&format!("PRAGMA table_info({name})"))?
            .query_map([], |r| r.get(1))?
            .collect::<rusqlite::Result<_>>()?;
        let op = if matches!(
            name,
            "study_attempt" | "study_seen" | "study_problem" | "study_pack_item"
        ) {
            "IGNORE"
        } else {
            "REPLACE"
        };
        let placeholders = vec!["?"; columns.len()].join(",");
        let mut stmt = db.prepare(&format!(
            "INSERT OR {op} INTO {name} VALUES({placeholders})"
        ))?;
        for entry in tables[name]
            .as_array()
            .context("Nieprawidłowy format tabel w kopii.")?
        {
            let row = entry
                .as_object()
                .context("Nieprawidłowe kolumny w kopii.")?;
            let legacy_column = match name {
                "study_session" => Some("media_started"),
                "study_item" => Some("hinted"),
                _ => None,
            }
            .filter(|c| !row.contains_key(*c));
            ensure!(
                row.len() + usize::from(legacy_column.is_some()) == columns.len()
                    && columns
                        .iter()
                        .all(|c| row.contains_key(c) || legacy_column == Some(c.as_str())),
                "Nieprawidłowe kolumny w kopii."
            );
            if (name == "study_session" && skip_sessions.contains(text(entry, "id")))
                || (name == "study_item" && skip_sessions.contains(text(entry, "sid")))
            {
                continue;
            }
            if matches!(name, "study_item" | "study_pack_item") {
                let q: Value = serde_json::from_str(string(&entry["snapshot"])?)?;
                ensure!(
                    [
                        "id", "rev", "options", "text", "answer", "media", "topic", "scope",
                        "kind", "points", "issue"
                    ]
                    .iter()
                    .all(|k| q.get(*k).is_some()),
                    "Nieprawidłowa rewizja w kopii."
                );
            }
            if name == "study_setting" && entry["k"] == "examDate" && entry["v"] != "" {
                parse_date(string(&entry["v"])?)?;
            }
            if name == "study_attempt" {
                day(integer(&entry["at"])?)?;
                ensure!(
                    integer(&entry["time_ms"])? >= 0
                        && matches!(entry["correct"].as_i64(), Some(0 | 1))
                        && confidence(string(&entry["confidence"])?),
                    "Nieprawidłowa próba w kopii."
                );
            }
            let values = columns
                .iter()
                .map(|k| match row.get(k) {
                    None if name == "study_item" && k == "hinted" => Ok(0.into()),
                    value => backup_scalar(value.unwrap_or(&Value::Null)),
                })
                .collect::<Result<Vec<_>>>()?;
            stmt.execute(params_from_iter(values))
                .map_err(|_| anyhow!("Nieprawidłowe dane w kopii zapasowej."))?;
        }
    }
    crate::sessions::remove_cleared_queue_items(db)?;
    Ok(json!({"ok":true}))
}

fn questions(db: &Connection, query: &HashMap<String, String>) -> Result<Value> {
    let selected_topic = query
        .get("topic")
        .filter(|s| !s.is_empty())
        .into_iter()
        .collect::<Vec<_>>();
    let c = config(&json!({"topics":selected_topic,"state":query.get("state")}))?;
    let mut qs = pool(db, &c)?;
    if let Some(search) = query.get("q") {
        let term = search.trim().to_lowercase();
        if !term.is_empty() {
            qs.retain(|q| {
                q["id"].to_string() == term || text(q, "text").to_lowercase().contains(&term)
            });
        }
    }
    let offset = query
        .get("offset")
        .map(|s| s.parse::<i64>())
        .transpose()?
        .unwrap_or(0)
        .max(0) as usize;
    let limit = query
        .get("limit")
        .map(|s| s.parse::<i64>())
        .transpose()?
        .unwrap_or(30)
        .clamp(1, 300) as usize;
    let items = qs
        .iter()
        .skip(offset)
        .take(limit)
        .map(|q| public_question(db, q, false))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"total":qs.len(),"items":items}))
}

pub fn handle(
    db: &Connection,
    method: &str,
    path: &str,
    body: &Value,
    query: &HashMap<String, String>,
) -> Result<Value> {
    ensure!(body.is_object(), "Oczekiwano obiektu JSON.");
    if path == "/api/sessions" || path.starts_with("/api/sessions/") {
        return crate::sessions::handle(db, method, path, body);
    }
    match (method, path) {
        ("GET", "/api/dashboard") => dashboard(db),
        ("GET", "/api/topics") => Ok(json!({"topics":dashboard(db)?["topics"]})),
        ("POST", "/api/pool") => Ok(json!({"available":pool(db,&config(body)?)?.len()})),
        ("GET", "/api/questions") => questions(db, query),
        ("POST", s) if s.starts_with("/api/question/") => {
            let suffix = s.trim_start_matches("/api/question/");
            let id = suffix
                .parse::<i64>()
                .ok()
                .filter(|_| suffix.bytes().all(|c| c.is_ascii_digit()))
                .ok_or_else(|| crate::not_found("Nieznany adres API."))?;
            mark(db, id, body)
        }
        ("GET", "/api/presets") => {
            let mut items = rows(db, "SELECT * FROM study_preset ORDER BY name,id", [])?;
            for p in &mut items {
                p["config"] = serde_json::from_str(string(&p["config"])?)?;
            }
            Ok(json!({"items":items}))
        }
        ("POST", "/api/presets") => {
            let name = string(&body["name"])?;
            ensure!(
                !name.trim().is_empty() && name.chars().count() <= 200,
                "Podaj nazwę zestawu (do 200 znaków)."
            );
            let id = Uuid::new_v4().to_string();
            db.execute(
                "INSERT INTO study_preset VALUES(?,?,?)",
                params![id, name.trim(), config(&body["config"])?.to_string()],
            )?;
            Ok(json!({"id":id}))
        }
        ("DELETE", s) if s.starts_with("/api/presets/") => {
            db.execute(
                "DELETE FROM study_preset WHERE id=?",
                [s.rsplit('/').next().unwrap_or("")],
            )?;
            Ok(json!({"ok":true}))
        }
        ("POST", "/api/settings") => {
            let d = body.get("examDate").map(string).transpose()?.unwrap_or("");
            if !d.is_empty() {
                parse_date(d)?;
            }
            db.execute(
                "INSERT OR REPLACE INTO study_setting VALUES('examDate',?)",
                [d],
            )?;
            Ok(json!({"ok":true}))
        }
        ("POST", "/api/offline/pack") => offline_pack(db, &config(body)?),
        ("POST", "/api/offline/status") => offline_status(db, &body["items"]),
        ("POST", "/api/offline/sync") => offline_sync(db, &body["attempts"]),
        ("GET", "/api/backup") => backup(db),
        ("POST", "/api/restore") => restore(db, body),
        _ => Err(crate::not_found("Nieznany adres API.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE questions(id INTEGER PRIMARY KEY, rev TEXT, text TEXT, options TEXT,
                       answer TEXT, scope TEXT, kind TEXT, points INTEGER, media TEXT, topic TEXT, issue TEXT, active INTEGER);
            CREATE TABLE assets(name TEXT PRIMARY KEY, path TEXT, status TEXT, bytes INTEGER, fingerprint TEXT, details TEXT);
            CREATE TABLE asset_versions(name TEXT, fingerprint TEXT, path TEXT);
            INSERT INTO questions VALUES(42,'r1','Czy możesz skręcić?', '{\"T\":\"Tak\",\"N\":\"Nie\"}',
                 'T','basic','TN',3,'','Manewry','',1);")?;
        init(&db)?;
        crate::editorial::init(&db)?;
        Ok(db)
    }

    #[test]
    fn offline_retries_and_revision_changes() -> Result<()> {
        let db = fixture()?;
        let pack = offline_pack(&db, &config(&json!({"ids":[42]}))?)?;
        let item = &pack["items"][0];
        assert_eq!(item["answer"], "T");
        assert!(item["question"].get("hint").is_none());
        let hinted_pack = offline_pack(&db, &config(&json!({"ids":[42],"autoHints":true}))?)?;
        assert!(hinted_pack["items"][0]["question"]["hint"].is_string());
        let versions =
            json!([{"id":42,"rev":"r1","explanationVersion":item["explanationVersion"]}]);
        assert_eq!(offline_status(&db, &versions)?, json!({"stale":[]}));
        let id = "ef91055c-1598-43df-ae1d-061c89b2ea2a";
        let mut batch =
            json!([{"id":id,"questionId":42,"rev":"r1","choice":"T","confidence":"sure"}]);
        assert_eq!(
            offline_sync(&db, &batch)?,
            json!({"accepted":[id],"stale":[]})
        );
        assert_eq!(dashboard(&db)?["solved"], 1);
        db.execute("UPDATE questions SET rev='r2', answer='N'", [])?;
        assert_eq!(offline_status(&db, &versions)?, json!({"stale":[42]}));
        assert_eq!(
            offline_sync(&db, &batch)?,
            json!({"accepted":[id],"stale":[id]})
        );
        let progress = dashboard(&db)?;
        assert_eq!(progress["solved"], 0);
        assert_eq!(progress["changed"], 1);
        let late_id = "bf3f594f-7cbf-4105-908d-41dd45f37541";
        let mut late_upload = batch.clone();
        late_upload[0]["id"] = json!(late_id);
        late_upload[0]["hinted"] = json!(true);
        assert_eq!(
            offline_sync(&db, &late_upload)?,
            json!({"accepted":[late_id],"stale":[late_id]})
        );
        let correct: bool = db.query_row(
            "SELECT correct FROM study_attempt WHERE id=?",
            [late_id],
            |r| r.get(0),
        )?;
        assert!(correct, "An old pack must be graded with its original key");
        let hinted: bool = db.query_row(
            "SELECT hinted FROM study_attempt WHERE id=?",
            [late_id],
            |r| r.get(0),
        )?;
        assert!(hinted);
        batch[0]["choice"] = json!("N");
        assert!(offline_sync(&db, &batch).is_err());
        let count: i64 =
            db.query_row("SELECT count(*) FROM study_attempt", [], |row| row.get(0))?;
        assert_eq!(count, 2);
        Ok(())
    }

    #[test]
    fn progress_round_trip_and_legacy_cursor_merge() -> Result<()> {
        let db = fixture()?;
        let mark_body = json!({"note":"Łuk \"A\"\nB","bookmarked":true,"problem":"Treść uwagi"});
        mark(&db, 42, &mark_body)?;
        offline_pack(&db, &config(&json!({"ids":[42]}))?)?;
        crate::sessions::handle(&db, "POST", "/api/sessions", &json!({"ids":[42]}))?;
        let original = backup(&db)?;
        let mut older = original.clone();
        let session = &mut older["tables"]["study_session"][0];
        session.as_object_mut().unwrap().remove("media_started");
        older["tables"]["study_item"][0]
            .as_object_mut()
            .unwrap()
            .remove("hinted");
        let target = fixture()?;
        restore(&target, &older)?;
        assert_eq!(backup(&target)?["tables"], original["tables"]);
        target.execute("UPDATE study_session SET updated=updated+1", [])?;
        target.execute("UPDATE study_item SET selected='T'", [])?;
        restore(&target, &older)?;
        assert_eq!(backup(&target)?["tables"]["study_item"][0]["selected"], "T");
        Ok(())
    }
}
