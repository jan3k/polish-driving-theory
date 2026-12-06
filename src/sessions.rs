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

fn playback_rate(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|rate| (0.25..=2.0).contains(rate) && (rate * 4.0).fract() == 0.0)
}

fn playback_wall_ms(media_ms: i64, rate: f64) -> i64 {
    (media_ms as f64 / rate).round() as i64
}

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

pub fn study_hint(q: &Value, explanation: &Value) -> String {
    let topic = topic_hint(q);
    if explanation["rev"] != q["rev"]
        || !matches!(
            explanation["status"].as_str(),
            Some("source_checked" | "human_reviewed")
        )
    {
        return topic.to_owned();
    }
    let mut parts = Vec::new();
    if media_type(q["media"].as_str().unwrap_or_default()) == "video"
        && let Some(seconds) = explanation["timestamp_seconds"].as_f64()
        && seconds >= 0.0
        && seconds * 1000.0 < q["durationMs"].as_f64().unwrap_or_default()
    {
        let tenth = (seconds * 10.0).round() as u64;
        let mut stamp = format!("{}:{:02}", tenth / 600, tenth / 10 % 60);
        if !tenth.is_multiple_of(10) {
            stamp.push_str(&format!(",{}", tenth % 10));
        }
        parts.push(format!("Przyjrzyj się sytuacji w chwili {stamp} nagrania."));
    }
    parts.push(topic.to_owned());
    if let Some(reference) = crate::editorial::hint_reference(explanation) {
        parts.push(reference);
    }
    parts.join(" ")
}

fn topic_hint(q: &Value) -> &'static str {
    match q["topic"].as_str().unwrap_or_default() {
        "Manewry" => {
            "Nazwij dokładnie wykonywany manewr. Sprawdź, kto zmienia kierunek lub pas ruchu i gdzie znajdują się pozostali uczestnicy."
        }
        "Skrzyżowania i pierwszeństwo" => {
            "Prześledź tor jazdy każdego uczestnika. Sprawdź, co reguluje ruch w miejscu, w którym ich drogi się przecinają."
        }
        "Piesi i rowerzyści" => {
            "Ustal, gdzie znajduje się pieszy lub rowerzysta względem jezdni i w którą stronę się porusza."
        }
        "Znaki drogowe" => {
            "Przyjrzyj się kształtowi znaku, symbolowi i ewentualnej tabliczce. Kogo i jakiego odcinka drogi dotyczy oznaczenie?"
        }
        "Prędkość, odstęp i hamowanie" => {
            "Czy pytanie dotyczy prędkości, odstępu czy drogi zatrzymania? Sprawdź, jakie warunki jazdy podano."
        }
        "Zatrzymanie i postój" => {
            "Ustal miejsce i przyczynę unieruchomienia pojazdu. Czy wynika ono z sytuacji w ruchu, czy z decyzji kierowcy?"
        }
        "Przejazdy kolejowe" => {
            "Sprawdź oznakowanie przejazdu, widoczność torów oraz położenie pojazdu względem przejazdu."
        }
        "Oznakowanie poziome" => {
            "Prześledź linie i strzałki na pasie kierowcy. Sprawdź, którą stroną linii przebiega planowany tor jazdy."
        }
        "Stan techniczny i wyposażenie" => {
            "Ustal, którego elementu pojazdu dotyczy pytanie. Przypomnij sobie jego funkcję i warunki jego działania."
        }
        "Światła i widoczność" => {
            "Sprawdź porę dnia, przejrzystość powietrza i położenie innych uczestników. Których świateł dotyczy pytanie?"
        }
        "Sygnalizacja i kierowanie ruchem" => {
            "Ustal, do którego kierunku ruchu odnosi się sygnał. Zwróć uwagę na kształt sygnalizatora lub gest osoby kierującej ruchem."
        }
        "Pierwsza pomoc i zdarzenia" => {
            "Wskaż informacje o miejscu zdarzenia i stanie poszkodowanego. O który etap udzielania pomocy pyta zadanie?"
        }
        "Pasażerowie i ładunek" => {
            "Ustal, kogo lub co przewozi pojazd. Sprawdź miejsce przewozu i sposób zabezpieczenia opisany w pytaniu."
        }
        "Obowiązki i uprawnienia kierowcy" => {
            "Ustal, czy pytanie dotyczy kierowcy, właściciela pojazdu czy organu kontroli. Zwróć uwagę na moment powstania obowiązku."
        }
        "Ostrożność i sygnały ostrzegawcze" => {
            "Wskaż źródło zagrożenia i uczestnika, którego dotyczy. Jakie ostrzeżenie rozważa kierowca?"
        }
        "Pogoda i przyczepność" => {
            "Zwróć uwagę na stan nawierzchni. Jak podane warunki zmieniają przyczepność i widoczność?"
        }
        "Zajmowanie pasa ruchu" => {
            "Prześledź od początku pas, którym jedzie pojazd. Gdzie prowadzą jego linie i strzałki?"
        }
        "Tramwaje" => {
            "Prześledź przebieg torów i tor jazdy samochodu. Sprawdź, czy w sytuacji opisano również przystanek lub pasażerów."
        }
        "Autostrady i tunele" => {
            "Sprawdź, jaki odcinek drogi wskazano i gdzie dokładnie znajduje się pojazd. Którego zachowania dotyczy pytanie?"
        }
        "Technika kierowania" => {
            "Rozbij opisaną czynność na etapy. Ustal, jaki ma być efekt działania kierowcy na tym etapie."
        }
        "Pojazdy uprzywilejowane" => {
            "Sprawdź sygnały wysyłane przez pojazd i kierunek, z którego nadjeżdża. Gdzie jest względem pozostałych uczestników?"
        }
        "Kondycja i koncentracja kierowcy" => {
            "Który czynnik opisany w pytaniu wpływa na uwagę, ocenę sytuacji lub czas reakcji kierowcy?"
        }
        "Holowanie i przyczepy" => {
            "Rozróżnij pojazd ciągnący od ciągniętego. Sprawdź, którego z nich oraz jakiego połączenia dotyczy pytanie."
        }
        "Autobus na przystanku" => {
            "Zwróć uwagę na położenie autobusu i jego sygnały. Gdzie znajduje się przystanek względem jezdni?"
        }
        "Ekonomiczna jazda" => {
            "Porównaj opisane sposoby jazdy pod kątem zmian prędkości, obrotów silnika i potrzeby hamowania."
        }
        _ => match media_type(q["media"].as_str().unwrap_or_default()) {
            "video" => {
                "Porównaj początek i koniec nagrania. Która zmiana w sytuacji na drodze ma znaczenie dla pytania?"
            }
            "image" => {
                "Odszukaj na zdjęciu element wymieniony w pytaniu. Sprawdź jego położenie względem pojazdu."
            }
            _ if q["kind"] == "ABC" => {
                "Porównaj warunki podane w każdej odpowiedzi z treścią pytania. Który szczegół odróżnia te sytuacje?"
            }
            _ => {
                "Wyodrębnij czynność i warunek wskazany w pytaniu. Czy chodzi o obowiązek, możliwość czy zakaz?"
            }
        },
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
    config: Value,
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
    hinted: i64,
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
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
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
                json!(mode).as_str(),
                self.hinted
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
        let mut row = rows(
            db,
            "SELECT * FROM study_session WHERE id=? AND status!='cleared'",
            [id],
        )?
        .into_iter()
        .next()
        .ok_or_else(|| crate::not_found("Nie znaleziono rekordu."))?;
        row["config"] =
            serde_json::from_str(row["config"].as_str().context("Brak konfiguracji sesji.")?)?;
        Ok(serde_json::from_value(row)?)
    }

    fn create(db: &Connection, body: &Value, now: i64) -> Result<Self> {
        let mut c = config(body)?;
        c["playbackRate"] = json!(1.0);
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
            media_started=?,finished=?,score=?,config=?,updated=MAX(updated+1,?) WHERE id=?",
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
                self.config.to_string(),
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

    fn open_question(&mut self, db: &Connection, q: &Value, now: i64) -> Result<()> {
        let exam = self.mode == Mode::Exam;
        ensure!(
            public_question(db, q, false)?["mediaReady"] == true,
            "Wymagany materiał nie jest gotowy."
        );
        ensure!(
            !(self.phase == Phase::Technical && exam),
            "Przerwany egzamin nie podlega ocenie. Rozpocznij nową symulację."
        );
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
        self.deadline = (exam || self.config["timed"] == true).then_some(now + limit);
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
        Ok(())
    }

    fn playback_rate(&self) -> f64 {
        playback_rate(&self.config["playbackRate"]).unwrap_or(1.0)
    }

    fn hints_enabled(&self) -> bool {
        self.mode != Mode::Exam && self.config["autoHints"] == true
    }

    fn set_video_clock(&mut self, q: &Value, start: i64, rate: f64) {
        let duration = q["durationMs"]
            .as_i64()
            .filter(|&v| v > 0)
            .unwrap_or(60_000);
        self.media_started = Some(start);
        self.deadline = Some(
            start
                .saturating_add(playback_wall_ms(duration, rate))
                .saturating_add(VIDEO_GRACE_MS),
        );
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
        if self.phase == Phase::Loading
            && !exam
            && matches!(b["action"].as_str(), Some("select" | "submit"))
            && b["beforeVideo"] == true
            && media_type(q["media"].as_str().unwrap_or_default()) == "video"
        {
            self.open_question(db, &q, now)?;
        }
        match (b["action"].as_str(), self.phase) {
            (Some("hintShown"), phase) => {
                if !self.hints_enabled() || i.hinted != 0 || self.status != Status::Active {
                    return Ok(false);
                }
                if phase != Phase::Answer
                    && !(phase == Phase::Loading
                        && b["beforeVideo"] == true
                        && media_type(q["media"].as_str().unwrap_or_default()) == "video"
                        && public_question(db, &q, false)?["mediaReady"] == true)
                {
                    return Ok(false);
                }
                db.execute(
                    "UPDATE study_item SET hinted=1 WHERE sid=? AND round=? AND pos=?",
                    params![self.id, self.round, self.pos],
                )?;
            }
            (Some("playbackRate"), _) => {
                if self.status != Status::Active
                    || media_type(q["media"].as_str().unwrap_or_default()) != "video"
                {
                    return Ok(false);
                }
                let rate =
                    playback_rate(&b["playbackRate"]).context("Nieprawidłowa prędkość filmu.")?;
                let previous_rate = self.playback_rate();
                if rate == previous_rate {
                    return Ok(false);
                }
                if self.phase == Phase::Media
                    && let Some(start) = self.media_started
                {
                    let elapsed_at_new_rate =
                        (now.saturating_sub(start).max(0) as f64 * previous_rate / rate).round()
                            as i64;
                    let grace_deadline = self
                        .deadline
                        .filter(|&end| now >= end.saturating_sub(VIDEO_GRACE_MS));
                    self.set_video_clock(&q, now.saturating_sub(elapsed_at_new_rate), rate);
                    if grace_deadline.is_some() {
                        self.deadline = grace_deadline;
                    }
                }
                self.config["playbackRate"] = json!(rate);
            }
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
                self.open_question(db, &q, now)?;
            }
            (Some("start"), Phase::Read) => self.show_material(&q, now),
            (Some("videoPlaying"), Phase::Media) if self.media_started.is_none() => {
                self.set_video_clock(&q, now, self.playback_rate());
            }
            (Some("videoEnded"), Phase::Media) => {
                let duration = q["durationMs"].as_i64().unwrap_or_default();
                let wall_ms = playback_wall_ms(duration, self.playback_rate());
                if !self
                    .media_started
                    .is_some_and(|at| now >= at.saturating_add(wall_ms).saturating_sub(1500))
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
                let hinted = self.hints_enabled() && action == "submit" && b["hinted"] == true;
                db.execute("UPDATE study_item SET selected=?,confidence=?,hinted=MAX(hinted,?) WHERE sid=? AND round=? AND pos=?",
                    params![selected.as_str(),if exam {""} else {confidence},hinted,self.id,self.round,self.pos])?;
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
            "round":self.round,"phase":self.phase,"deadline":self.deadline,"examDeadline":self.exam_end,"serverNow":now,"playbackRate":self.playback_rate(),
            "question":null,"selected":null,"feedback":null,"result":null});
        if self.status == Status::Finished {
            v["result"] = self.result(db)?;
        } else {
            let i = self.item(db)?;
            let q = i.question()?;
            v["question"] = public_question(db, &q, self.mode == Mode::Exam)?;
            let editorial = if self.hints_enabled() || self.phase == Phase::Feedback {
                explanation(db, &q)?
            } else {
                Value::Null
            };
            if self.hints_enabled() {
                v["question"]["hint"] = json!(study_hint(&q, &editorial));
                v["hinted"] = json!(i.hinted != 0);
            }
            v["selected"] = json!(i.selected);
            if self.phase == Phase::Media {
                v["mediaStartedAt"] = json!(self.media_started);
            }
            if self.phase == Phase::Feedback {
                v["feedback"] = json!({"selected":i.selected,"answer":q["answer"],"correct":i.correct(&q),
                    "explanation":editorial});
            }
        }
        Ok(v)
    }
}

pub fn handle(db: &Connection, method: &str, path: &str, body: &Value) -> Result<Value> {
    handle_at(db, method, path, body, now_ms())
}

pub fn remove_cleared_queue_items(db: &Connection) -> Result<()> {
    db.execute(
        "DELETE FROM study_item WHERE submitted IS NULL AND sid IN
         (SELECT id FROM study_session WHERE status='cleared')",
        [],
    )?;
    Ok(())
}

fn handle_at(db: &Connection, method: &str, path: &str, body: &Value, now: i64) -> Result<Value> {
    if method == "POST" && path == "/api/sessions" {
        return Session::create(db, body, now)?.view(db, now);
    }
    if method == "POST" && path == "/api/sessions/clear" {
        let ids = body["ids"]
            .as_array()
            .context("Podaj listę sesji do wyczyszczenia.")?;
        ensure!(
            ids.iter()
                .all(|id| id.as_str().is_some_and(|s| !s.is_empty())),
            "Nieprawidłowy identyfikator sesji."
        );
        let cleared = db.execute(
            "UPDATE study_session SET status='cleared', deadline=NULL, exam_end=NULL,
             media_started=NULL, updated=MAX(updated+1,?)
             WHERE status IN ('active','technical') AND id IN (SELECT value FROM json_each(?))",
            params![now, body["ids"].to_string()],
        )?;
        if cleared > 0 {
            remove_cleared_queue_items(db)?;
        }
        return Ok(json!({"cleared":cleared}));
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
mod tests;
