//! Question snapshots, exam selection and the persisted study-session state machine.
//! The caller owns a single transaction for each request, including timed reads.
use std::collections::{HashMap, VecDeque};

use anyhow::{Context, Result, bail, ensure};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rand::seq::SliceRandom;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::learning::{config, eligible, now_ms, one, pool, rows};

const URL_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');
const VIDEO_START_MS: i64 = 20_000;
const VIDEO_GRACE_MS: i64 = 5_000;

pub fn media_type(name: &str) -> &'static str {
    if name.is_empty() {
        "none"
    } else if name
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("wmv") || ext.eq_ignore_ascii_case("mp4"))
    {
        "video"
    } else {
        "image"
    }
}

fn options(q: &Value) -> Result<Value> {
    match &q["options"] {
        Value::String(raw) => Ok(serde_json::from_str(raw)?),
        other => Ok(other.clone()),
    }
}

pub fn snapshot(q: &Value) -> Result<Value> {
    let mut result = json!({});
    for k in [
        "id",
        "rev",
        "text",
        "options",
        "answer",
        "scope",
        "kind",
        "points",
        "media",
        "topic",
        "issue",
        "asset_path",
        "asset_version",
    ] {
        result[k] = q[k].clone();
    }
    let raw = q["asset_details"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("{}");
    let details: Value = serde_json::from_str(raw)?;
    result["durationMs"] = json!(
        (details["web"]["duration"].as_f64().unwrap_or_default() * 1000.).round_ties_even() as i64
    );
    Ok(result)
}

pub fn public_question(db: &Connection, q: &Value, exam: bool) -> Result<Value> {
    let qid = q["id"]
        .as_i64()
        .context("Nieprawidłowy identyfikator pytania.")?;
    let media = q["media"].as_str().unwrap_or_default();
    let version = q["asset_version"].as_str().filter(|v| !v.is_empty());
    let (bookmarked, note) = if exam {
        (false, String::new())
    } else if q.get("bookmarked").is_some() {
        (
            q["bookmarked"].as_i64().unwrap_or_default() != 0,
            q["note"].as_str().unwrap_or_default().into(),
        )
    } else {
        db.query_row(
            "SELECT bookmarked,note FROM study_mark WHERE qid=?",
            [qid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_default()
    };
    let ready = if q.get("asset_status").is_some() {
        eligible(q)
    } else if media.is_empty() {
        true
    } else if let Some(v) = version {
        db.query_row("SELECT EXISTS(SELECT 1 FROM asset_versions WHERE name=? AND fingerprint=? AND path<>'')",
            [media,v], |r| r.get(0))?
    } else {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM assets WHERE name=? AND status='ready' AND path<>'')",
            [media],
            |r| r.get(0),
        )?
    };
    let mut url = String::new();
    if !media.is_empty() {
        url = format!("/media/{}", utf8_percent_encode(media, URL_COMPONENT));
        if let Some(v) = version {
            url.push_str("?v=");
            url.push_str(&utf8_percent_encode(v, URL_COMPONENT).to_string());
        }
    }
    Ok(json!({
        "id":qid,"rev":q["rev"],"text":q["text"],"scope":q["scope"],"kind":q["kind"],
        "points":q["points"],"topic":q["topic"].as_str().filter(|t| !t.is_empty()).unwrap_or("Do opracowania"),
        "issue":q["issue"],"options":options(q)?,"media":media,"mediaType":media_type(media),
        "mediaReady":ready,"mediaUrl":url,"bookmarked":bookmarked,"note":note
    }))
}

pub fn explanation(db: &Connection, q: &Value) -> Result<Value> {
    crate::editorial::explanation(
        db,
        q["id"].as_i64().context("Brak numeru pytania.")?,
        q["rev"].as_str().context("Brak rewizji pytania.")?,
    )
}

pub fn queue(c: &Value, mut candidates: Vec<Value>) -> Result<Vec<Value>> {
    let mut rng = rand::thread_rng();
    if c["mode"] == "exam" {
        let mut exam = Vec::with_capacity(32);
        for (scope, quotas) in [
            ("basic", [(3, 10), (2, 6), (1, 4)]),
            ("special", [(3, 6), (2, 4), (1, 2)]),
        ] {
            let mut section = Vec::new();
            for (points, count) in quotas {
                let choices: Vec<_> = candidates
                    .iter()
                    .filter(|q| q["scope"] == scope && q["points"] == points)
                    .collect();
                ensure!(
                    choices.len() >= count,
                    "Za mało gotowych pytań, aby zbudować pełny egzamin."
                );
                section.extend(choices.choose_multiple(&mut rng, count).map(|&q| q.clone()));
            }
            section.shuffle(&mut rng);
            exam.extend(section);
        }
        return Ok(exam);
    }
    ensure!(
        !candidates.is_empty(),
        "Żadne pytanie nie spełnia wybranych kryteriów."
    );
    let count = c["count"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or(candidates.len());
    ensure!(
        count <= candidates.len(),
        "Dostępne pytania: {}. Zmniejsz liczebność zestawu.",
        candidates.len()
    );
    if c["order"] == "random" || c["order"] == "balanced" {
        candidates.shuffle(&mut rng);
    }
    if c["order"] == "balanced" {
        let mut by_topic: HashMap<String, Vec<Value>> = HashMap::new();
        for q in candidates {
            by_topic
                .entry(q["topic"].as_str().unwrap_or_default().into())
                .or_default()
                .push(q);
        }
        let mut ring: VecDeque<_> = by_topic.into_values().collect();
        let mut result = Vec::with_capacity(count);
        while result.len() < count {
            let Some(mut group) = ring.pop_front() else {
                break;
            };
            if let Some(q) = group.pop() {
                result.push(q);
            }
            if !group.is_empty() {
                ring.push_back(group);
            }
        }
        return Ok(result);
    }
    candidates.truncate(count);
    Ok(candidates)
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Study,
    Mastery,
    Exam,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Active,
    Technical,
    Finished,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Loading,
    Read,
    Media,
    Answer,
    Feedback,
    Technical,
    Finished,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    mode: Mode,
    status: Status,
    phase: Phase,
    config: String,
    pos: i64,
    round: i64,
    total: i64,
    deadline: Option<i64>,
    exam_end: Option<i64>,
    media_started: Option<i64>,
    finished: Option<i64>,
    score: Option<i64>,
}

#[derive(Deserialize)]
struct Item {
    sid: String,
    round: i64,
    pos: i64,
    snapshot: String,
    selected: Option<String>,
    confidence: String,
    opened: Option<i64>,
    submitted: Option<i64>,
}

impl Item {
    fn question(&self) -> Result<Value> {
        Ok(serde_json::from_str(&self.snapshot)?)
    }

    fn correct(&self, q: &Value) -> bool {
        self.selected
            .as_deref()
            .is_some_and(|choice| q["answer"] == choice)
    }

    fn save_attempt(&self, db: &Connection, q: &Value, mode: Mode) -> Result<()> {
        let at = self
            .submitted
            .context("Brak czasu zatwierdzenia odpowiedzi.")?;
        db.execute(
            "INSERT OR IGNORE INTO study_attempt
            (id,sid,round,pos,qid,rev,choice,correct,at,time_ms,confidence,mode,hinted)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,0)",
            params![
                format!("{}/{}/{}", self.sid, self.round, self.pos),
                self.sid,
                self.round,
                self.pos,
                q["id"].as_i64(),
                q["rev"].as_str(),
                self.selected,
                self.correct(q),
                at,
                at.saturating_sub(self.opened.unwrap_or(at)).max(0),
                self.confidence,
                json!(mode).as_str()
            ],
        )?;
        Ok(())
    }
}

fn make_items(
    db: &Connection,
    sid: &str,
    round: i64,
    snapshots: impl IntoIterator<Item = Value>,
) -> Result<()> {
    let mut insert =
        db.prepare_cached("INSERT INTO study_item(sid,round,pos,snapshot) VALUES(?,?,?,?)")?;
    for (i, q) in snapshots.into_iter().enumerate() {
        insert.execute(params![sid, round, (i + 1) as i64, q.to_string()])?;
    }
    Ok(())
}

impl Session {
    fn load(db: &Connection, id: &str) -> Result<Self> {
        let row = rows(db, "SELECT * FROM study_session WHERE id=?", [id])?
            .into_iter()
            .next()
            .ok_or_else(|| crate::not_found("Nie znaleziono rekordu."))?;
        Ok(serde_json::from_value(row)?)
    }

    fn create(db: &Connection, body: &Value, now: i64) -> Result<Self> {
        let c = config(body)?;
        let selected = queue(&c, pool(db, &c)?)?;
        let sid = Uuid::new_v4().to_string();
        db.execute(
            "INSERT INTO study_session(id,mode,config,status,round,pos,total,phase,started,updated)
                  VALUES(?,?,?,'active',1,1,?,'loading',?,?)",
            params![
                sid,
                c["mode"].as_str(),
                c.to_string(),
                selected.len() as i64,
                now,
                now
            ],
        )?;
        let snapshots = selected.iter().map(snapshot).collect::<Result<Vec<_>>>()?;
        make_items(db, &sid, 1, snapshots)?;
        Self::load(db, &sid)
    }

    fn item(&self, db: &Connection) -> Result<Item> {
        Ok(serde_json::from_value(one(
            db,
            "SELECT * FROM study_item WHERE sid=? AND round=? AND pos=?",
            params![self.id, self.round, self.pos],
        )?)?)
    }

    fn all_items(&self, db: &Connection) -> Result<Vec<Item>> {
        rows(
            db,
            "SELECT * FROM study_item WHERE sid=? ORDER BY round,pos",
            [&self.id],
        )?
        .into_iter()
        .map(|r| Ok(serde_json::from_value(r)?))
        .collect()
    }

    fn persist(&self, db: &Connection, now: i64) -> Result<()> {
        db.execute(
            "UPDATE study_session SET status=?,phase=?,pos=?,round=?,total=?,deadline=?,exam_end=?,
            media_started=?,finished=?,score=?,updated=MAX(updated+1,?) WHERE id=?",
            params![
                json!(self.status).as_str(),
                json!(self.phase).as_str(),
                self.pos,
                self.round,
                self.total,
                self.deadline,
                self.exam_end,
                self.media_started,
                self.finished,
                self.score,
                now,
                self.id
            ],
        )?;
        Ok(())
    }

    fn technical(&mut self) {
        self.phase = Phase::Technical;
        self.status = Status::Technical;
        self.deadline = None;
        self.exam_end = None;
    }

    fn finish(&mut self, db: &Connection, now: i64) -> Result<()> {
        let mut score = 0;
        for i in self.all_items(db)? {
            if i.submitted.is_none() {
                continue;
            }
            let q = i.question()?;
            if self.mode == Mode::Exam {
                i.save_attempt(db, &q, self.mode)?;
            }
            if i.correct(&q) {
                score += q["points"].as_i64().unwrap_or_default();
            }
        }
        self.phase = Phase::Finished;
        self.status = Status::Finished;
        self.deadline = None;
        self.finished = Some(now);
        self.score = Some(score);
        Ok(())
    }

    fn advance(&mut self, db: &Connection, now: i64) -> Result<()> {
        self.deadline = None;
        if self.pos < self.total {
            self.pos += 1;
            self.phase = Phase::Loading;
            return Ok(());
        }
        if self.mode == Mode::Mastery {
            let mut repeat = Vec::new();
            for row in rows(
                db,
                "SELECT * FROM study_item WHERE sid=? AND round=? AND submitted IS NOT NULL ORDER BY pos",
                params![self.id, self.round],
            )? {
                let i: Item = serde_json::from_value(row)?;
                let q = i.question()?;
                if !i.correct(&q) || matches!(i.confidence.as_str(), "uncertain" | "guess") {
                    repeat.push(q);
                }
            }
            if !repeat.is_empty() {
                self.round += 1;
                self.pos = 1;
                self.total = repeat.len() as i64;
                self.phase = Phase::Loading;
                return make_items(db, &self.id, self.round, repeat);
            }
        }
        self.finish(db, now)
    }

    fn mark_submitted(&self, db: &Connection, now: i64) -> Result<()> {
        db.execute("UPDATE study_item SET submitted=? WHERE sid=? AND round=? AND pos=? AND submitted IS NULL",
            params![now,self.id,self.round,self.pos])?;
        Ok(())
    }

    fn submit(&mut self, db: &Connection, now: i64) -> Result<()> {
        self.mark_submitted(db, now)?;
        if self.mode == Mode::Exam {
            self.advance(db, now)
        } else {
            let i = self.item(db)?;
            i.save_attempt(db, &i.question()?, self.mode)?;
            self.phase = Phase::Feedback;
            self.deadline = None;
            Ok(())
        }
    }

    fn show_material(&mut self, q: &Value, now: i64) {
        if media_type(q["media"].as_str().unwrap_or_default()) == "video" {
            self.phase = Phase::Media;
            self.media_started = None;
            self.deadline = Some(now + VIDEO_START_MS);
        } else {
            self.phase = Phase::Answer;
            self.deadline = Some(now + 15_000);
        }
    }

    fn tick(&mut self, db: &Connection, now: i64) -> Result<bool> {
        if self.status != Status::Active {
            return Ok(false);
        }
        if let Some(end) = self.exam_end.filter(|&d| now >= d) {
            if self.phase == Phase::Media {
                self.technical();
            } else {
                if self.phase == Phase::Answer {
                    self.mark_submitted(db, self.deadline.unwrap_or(now).min(end))?;
                }
                self.finish(db, end)?;
            }
            return Ok(true);
        }
        let mut changed = false;
        while let Some(deadline) = self.deadline.filter(|&d| now >= d) {
            match self.phase {
                Phase::Read => self.show_material(&self.item(db)?.question()?, deadline),
                Phase::Media => self.technical(),
                Phase::Answer => self.submit(db, deadline)?,
                Phase::Loading | Phase::Feedback | Phase::Technical | Phase::Finished => break,
            }
            changed = true;
        }
        Ok(changed)
    }

    fn event(&mut self, db: &Connection, b: &Value, now: i64) -> Result<bool> {
        if self.status == Status::Finished
            || b["position"].as_i64() != Some(self.pos)
            || b["round"].as_i64() != Some(self.round)
        {
            return Ok(false);
        }
        let i = self.item(db)?;
        let q = i.question()?;
        let exam = self.mode == Mode::Exam;
        match (b["action"].as_str(), self.phase) {
            (Some("mediaError"), phase) => {
                if q["media"].as_str().unwrap_or_default().is_empty()
                    || matches!(phase, Phase::Feedback | Phase::Technical)
                {
                    return Ok(false);
                }
                self.technical();
            }
            (Some("skip"), Phase::Technical) if !exam => {
                self.status = Status::Active;
                self.advance(db, now)?;
            }
            (Some("finish"), phase) => {
                ensure!(
                    !(phase == Phase::Technical && exam),
                    "Błąd techniczny materiału. Wznów albo rozpocznij nowy egzamin."
                );
                if phase == Phase::Answer && exam {
                    self.mark_submitted(db, now)?;
                }
                self.finish(db, now)?;
            }
            (Some("ready"), Phase::Loading | Phase::Technical) => {
                ensure!(
                    public_question(db, &q, false)?["mediaReady"] == true,
                    "Wymagany materiał nie jest gotowy."
                );
                ensure!(
                    !(self.phase == Phase::Technical && exam),
                    "Przerwany egzamin nie podlega ocenie. Rozpocznij nową symulację."
                );
                let config: Value = serde_json::from_str(&self.config)?;
                self.status = Status::Active;
                self.phase = if exam && q["scope"] == "basic" {
                    Phase::Read
                } else {
                    Phase::Answer
                };
                let limit = if self.phase == Phase::Read {
                    20_000
                } else {
                    50_000
                };
                self.deadline = (exam || config["timed"] == true).then_some(now + limit);
                if exam {
                    self.exam_end.get_or_insert(now + 25 * 60_000);
                }
                db.execute(
                    "UPDATE study_item SET opened=? WHERE sid=? AND round=? AND pos=?",
                    params![now, self.id, self.round, self.pos],
                )?;
                db.execute(
                    "INSERT OR IGNORE INTO study_seen VALUES(?,?,?)",
                    params![q["id"].as_i64(), q["rev"].as_str(), now],
                )?;
            }
            (Some("start"), Phase::Read) => self.show_material(&q, now),
            (Some("videoPlaying"), Phase::Media) if self.media_started.is_none() => {
                self.media_started = Some(now);
                let duration = q["durationMs"]
                    .as_i64()
                    .filter(|&v| v > 0)
                    .unwrap_or(60_000);
                self.deadline = Some(now.saturating_add(duration).saturating_add(VIDEO_GRACE_MS));
            }
            (Some("videoEnded"), Phase::Media) => {
                let duration = q["durationMs"].as_i64().unwrap_or_default();
                if !self
                    .media_started
                    .is_some_and(|at| now >= at.saturating_add(duration).saturating_sub(1500))
                {
                    return Ok(false);
                }
                self.phase = Phase::Answer;
                self.deadline = Some(now + 15_000);
            }
            (Some(action @ ("select" | "submit")), Phase::Answer) => {
                let selected = b
                    .get("choice")
                    .cloned()
                    .unwrap_or_else(|| json!(i.selected));
                let options = options(&q)?;
                ensure!(
                    selected.as_str().is_some_and(|k| options.get(k).is_some())
                        || (exam && selected.is_null()),
                    "Wybierz jedną z dostępnych odpowiedzi."
                );
                let confidence = match b.get("confidence") {
                    None => i.confidence.as_str(),
                    Some(Value::Null) => "",
                    Some(v) => v.as_str().context("Nieprawidłowa ocena pewności.")?,
                };
                ensure!(
                    matches!(confidence, "" | "sure" | "uncertain" | "guess"),
                    "Nieprawidłowa ocena pewności."
                );
                db.execute("UPDATE study_item SET selected=?,confidence=? WHERE sid=? AND round=? AND pos=?",
                    params![selected.as_str(),if exam {""} else {confidence},self.id,self.round,self.pos])?;
                if action == "submit" {
                    self.submit(db, now)?;
                }
            }
            (Some("next"), Phase::Feedback) => self.advance(db, now)?,
            (
                Some(
                    "ready" | "start" | "videoPlaying" | "videoEnded" | "select" | "submit"
                    | "next",
                ),
                _,
            ) => return Ok(false),
            _ => bail!("Nieznane zdarzenie sesji."),
        }
        Ok(true)
    }

    fn result(&self, db: &Connection) -> Result<Value> {
        let mut items = Vec::new();
        let (mut correct, mut score, mut possible, mut first_total, mut first_correct) =
            (0, 0, 0, 0, 0);
        for i in self.all_items(db)? {
            let answered = i.submitted.is_some();
            if !answered && self.mode != Mode::Exam {
                continue;
            }
            let q = i.question()?;
            let points = q["points"]
                .as_i64()
                .context("Nieprawidłowa liczba punktów.")?;
            possible += points;
            let hit = answered && i.correct(&q);
            if hit {
                correct += 1;
                score += points;
            }
            if i.round == 1 {
                first_total += 1;
                first_correct += i64::from(hit);
            }
            items.push(json!({"question":public_question(db,&q,false)?,"answer":q["answer"],
                "selected":if answered {i.selected} else {None},"correct":hit,"round":i.round,"explanation":explanation(db,&q)?}));
        }
        Ok(
            json!({"correct":correct,"total":items.len(),"score":score,"maxScore":possible,
            "passed":(self.mode==Mode::Exam).then_some(score>=68),
            "firstRound":{"correct":first_correct,"total":first_total},"items":items}),
        )
    }

    fn view(&self, db: &Connection, now: i64) -> Result<Value> {
        let mut v = json!({"id":self.id,"mode":self.mode,"status":self.status,"position":self.pos,"total":self.total,
            "round":self.round,"phase":self.phase,"deadline":self.deadline,"examDeadline":self.exam_end,"serverNow":now,
            "question":null,"selected":null,"feedback":null,"result":null});
        if self.status == Status::Finished {
            v["result"] = self.result(db)?;
        } else {
            let i = self.item(db)?;
            let q = i.question()?;
            v["question"] = public_question(db, &q, self.mode == Mode::Exam)?;
            v["selected"] = json!(i.selected);
            if self.phase == Phase::Media {
                v["mediaStartedAt"] = json!(self.media_started);
            }
            if self.phase == Phase::Feedback {
                v["feedback"] = json!({"selected":i.selected,"answer":q["answer"],"correct":i.correct(&q),
                    "explanation":explanation(db,&q)?});
            }
        }
        Ok(v)
    }
}

/// Keep time advancement, idempotent answer recording and rendering in the caller's transaction.
pub fn handle(db: &Connection, method: &str, path: &str, body: &Value) -> Result<Value> {
    handle_at(db, method, path, body, now_ms())
}

fn handle_at(db: &Connection, method: &str, path: &str, body: &Value, now: i64) -> Result<Value> {
    if method == "POST" && path == "/api/sessions" {
        return Session::create(db, body, now)?.view(db, now);
    }
    let rest = path
        .strip_prefix("/api/sessions/")
        .ok_or_else(|| crate::not_found("Nieznany adres sesji."))?;
    let (id, suffix) = rest
        .split_once('/')
        .map_or((rest, None), |(id, s)| (id, Some(s)));
    let post_event = method == "POST" && suffix == Some("event");
    if !(post_event || method == "GET" && suffix.is_none())
        || id.len() != 36
        || !id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c) || c == b'-')
    {
        return Err(crate::not_found("Nieznany adres sesji."));
    }
    let mut session = Session::load(db, id)?;
    // A genuine delivery error can reach the server after the question's timer expires.
    let tick_changed = if post_event && body["action"] == "mediaError" {
        false
    } else {
        session.tick(db, now)?
    };
    let event_changed = post_event && session.event(db, body, now)?;
    if tick_changed || event_changed {
        session.persist(db, now)?;
    }
    session.view(db, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    const START: i64 = 1_796_500_000_000;

    fn database() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE questions(id INTEGER PRIMARY KEY, rev TEXT, text TEXT, options TEXT,
             answer TEXT, scope TEXT, kind TEXT, points INTEGER, media TEXT, topic TEXT, issue TEXT, active INTEGER);
             CREATE TABLE assets(name TEXT PRIMARY KEY, path TEXT, status TEXT, bytes INTEGER, fingerprint TEXT, details TEXT);
             CREATE TABLE asset_versions(name TEXT, fingerprint TEXT, path TEXT);")?;
        crate::learning::init(&db)?;
        crate::editorial::init(&db)?;
        let mut id = 0;
        for (scope, quotas) in [
            ("basic", [(3, 10), (2, 6), (1, 4)]),
            ("special", [(3, 6), (2, 4), (1, 2)]),
        ] {
            for (p, n) in quotas {
                for _ in 0..n + 1 {
                    id += 1;
                    let (kind, options, answer) = if scope == "basic" {
                        ("TN", json!({"T":"Tak","N":"Nie"}), "T")
                    } else {
                        ("ABC", json!({"A":"a","B":"b","C":"c"}), "A")
                    };
                    db.execute(
                        "INSERT INTO questions VALUES(?,'v1','Treść',?,?,?,?,?,'','Temat','',1)",
                        params![id, options.to_string(), answer, scope, kind, p],
                    )?;
                }
            }
        }
        Ok(db)
    }

    fn create(db: &Connection, c: Value) -> Result<Value> {
        handle_at(db, "POST", "/api/sessions", &c, START)
    }

    fn read(db: &Connection, s: &Value, now: i64) -> Result<Value> {
        handle_at(
            db,
            "GET",
            &format!("/api/sessions/{}", s["id"].as_str().unwrap()),
            &json!({}),
            now,
        )
    }

    fn send(db: &Connection, s: &Value, mut body: Value, now: i64) -> Result<Value> {
        body["position"] = s["position"].clone();
        body["round"] = s["round"].clone();
        handle_at(
            db,
            "POST",
            &format!("/api/sessions/{}/event", s["id"].as_str().unwrap()),
            &body,
            now,
        )
    }

    fn event(db: &Connection, s: &Value, action: &str, now: i64) -> Result<Value> {
        send(db, s, json!({"action":action}), now)
    }

    #[test]
    fn exam_has_official_quotas_and_68_point_pass_threshold() -> Result<()> {
        for target in [67, 68] {
            let db = database()?;
            let mut s = create(&db, json!({"mode":"exam"}))?;
            let mut lose = 74 - target;
            let mut counts = HashMap::<(String, i64), usize>::new();
            for index in 0..32 {
                let q = s["question"].clone();
                let basic = index < 20;
                let scope = if basic { "basic" } else { "special" };
                let points = q["points"].as_i64().unwrap();
                assert_eq!(q["scope"], scope);
                *counts.entry((scope.to_owned(), points)).or_default() += 1;
                assert!(q.get("answer").is_none());
                assert!(s["feedback"].is_null());
                s = event(&db, &s, "ready", START)?;
                if basic {
                    assert_eq!(s["phase"], "read");
                    s = event(&db, &s, "start", START)?;
                }
                let choice = if points <= lose {
                    lose -= points;
                    if basic { "N" } else { "C" }
                } else if basic {
                    "T"
                } else {
                    "A"
                };
                s = send(&db, &s, json!({"action":"submit","choice":choice}), START)?;
            }
            assert_eq!(counts[&("basic".to_owned(), 3)], 10);
            assert_eq!(counts[&("basic".to_owned(), 2)], 6);
            assert_eq!(counts[&("basic".to_owned(), 1)], 4);
            assert_eq!(counts[&("special".to_owned(), 3)], 6);
            assert_eq!(counts[&("special".to_owned(), 2)], 4);
            assert_eq!(counts[&("special".to_owned(), 1)], 2);
            assert_eq!(s["status"], "finished");
            assert_eq!(s["result"]["maxScore"], 74);
            assert_eq!(s["result"]["score"], target);
            assert_eq!(s["result"]["passed"], target == 68);
        }
        Ok(())
    }

    #[test]
    fn exam_timeouts_and_media_failures_do_not_grade_undelivered_video() -> Result<()> {
        let db = database()?;
        let s = create(&db, json!({"mode":"exam"}))?;
        let s = event(&db, &s, "ready", START)?;
        let s = read(&db, &s, START + 35_000)?;
        assert_eq!(s["phase"], "loading");
        assert_eq!(s["position"], 2);
        let done = read(&db, &s, START + 25 * 60_000)?;
        assert_eq!(done["result"]["maxScore"], 74);
        assert_eq!(done["result"]["score"], 0);
        db.execute("DELETE FROM study_attempt", [])?;
        db.execute_batch(r#"INSERT INTO assets VALUES ('a b.wmv','video.mp4','ready',10,'v','{"web":{"duration":12}}');
              INSERT INTO asset_versions VALUES ('a b.wmv','v','video.mp4'); UPDATE questions SET media='a b.wmv';"#)?;
        for scenario in ["never_started", "stalled", "late_error"] {
            let mut s = create(&db, json!({"mode":"exam"}))?;
            assert_eq!(s["question"]["mediaUrl"], "/media/a%20b.wmv?v=v");
            s = event(&db, &s, "ready", START)?;
            s = event(&db, &s, "start", START)?;
            assert_eq!(event(&db, &s, "videoEnded", START)?["phase"], "media");
            if scenario != "never_started" {
                s = event(&db, &s, "videoPlaying", START)?;
            }
            if scenario == "late_error" {
                s = event(&db, &s, "videoEnded", START + 12_000)?;
                assert_eq!(s["phase"], "answer");
                s = event(&db, &s, "mediaError", START + 45_000)?;
            } else {
                s = read(&db, &s, START + 30_000)?;
            }
            assert_eq!(s["status"], "technical");
            assert!(s["result"].is_null() && s["examDeadline"].is_null());
            assert!(event(&db, &s, "finish", START + 46_000).is_err());
        }
        let attempts: i64 = db.query_row("SELECT COUNT(*) FROM study_attempt", [], |r| r.get(0))?;
        assert_eq!(attempts, 0);
        Ok(())
    }

    #[test]
    fn mastery_repeats_uncertain_and_incorrect_answers_and_preserves_first_round() -> Result<()> {
        let db = database()?;
        let mut s = create(&db, json!({"mode":"mastery","ids":[1,2]}))?;
        for (round, choice, confidence) in [
            (1, "T", "uncertain"),
            (1, "N", "sure"),
            (2, "T", "sure"),
            (2, "T", "sure"),
        ] {
            assert_eq!(s["round"], round);
            s = event(&db, &s, "ready", START)?;
            let answered = send(
                &db,
                &s,
                json!({"action":"submit","choice":choice,"confidence":confidence}),
                START,
            )?;
            assert_eq!(answered["phase"], "feedback");
            s = event(&db, &answered, "next", START)?;
            assert_eq!(
                event(&db, &answered, "next", START)?["position"],
                s["position"]
            );
        }
        assert_eq!(s["result"]["firstRound"], json!({"correct":1,"total":2}));
        assert_eq!(s["result"]["correct"], 3);
        assert_eq!(s["result"]["total"], 4);
        Ok(())
    }
}
