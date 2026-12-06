use std::{collections::HashMap, fs, io::ErrorKind, path::Path};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

mod batch;
mod citations;
mod commands;
mod documents;
mod watch;
pub use commands::cli;
mod validation;

const STATUSES: [&str; 6] = [
    "missing",
    "draft",
    "source_checked",
    "human_reviewed",
    "disputed",
    "stale",
];

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS editorial_seed_state(
           id INTEGER, rev TEXT, digest TEXT NOT NULL, PRIMARY KEY(id,rev));
         CREATE TABLE IF NOT EXISTS editorial_history(
           seq INTEGER PRIMARY KEY, id INTEGER NOT NULL, rev TEXT NOT NULL,
           payload TEXT NOT NULL, digest TEXT NOT NULL, saved_at TEXT NOT NULL,
           CHECK(length(digest)=64));
         CREATE TABLE IF NOT EXISTS topic_assignments(
           id INTEGER PRIMARY KEY, rev TEXT NOT NULL, topic TEXT NOT NULL, origin TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS editorial_runs(
           run_id INTEGER PRIMARY KEY, started TEXT, seconds REAL, processed INTEGER, paid_cost REAL);",
    )?;
    let ddl: String = db.query_row(
        "SELECT sql FROM sqlite_master WHERE name='editorial_history'",
        [],
        |r| r.get(0),
    )?;
    if ddl.contains("UNIQUE(id,rev,digest)") {
        db.execute_batch("ALTER TABLE editorial_history RENAME TO editorial_history_old")?;
        db.execute_batch(&ddl.replace("UNIQUE(id,rev,digest)", "CHECK(length(digest)=64)"))?;
        db.execute_batch(
            "INSERT INTO editorial_history SELECT * FROM editorial_history_old;
                          DROP TABLE editorial_history_old;",
        )?;
    }
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS editorial_latest ON editorial_history(id, rev, seq DESC)",
    )?;
    Ok(())
}

pub fn explanation(db: &Connection, qid: i64, rev: &str) -> Result<Value> {
    let payload = db
        .query_row(
            "SELECT payload FROM editorial_history WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",
            params![qid, rev],
            |r| r.get::<_, String>(0),
        )
        .optional();
    let previous: bool = match payload {
        Ok(Some(payload)) => return Ok(serde_json::from_str(&payload)?),
        Ok(None) => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM editorial_history WHERE id=?)",
            [qid],
            |r| r.get(0),
        )?,
        Err(_) if !table_exists(db, "editorial_history")? => false,
        Err(error) => return Err(error.into()),
    };
    Ok(
        json!({"status":if previous {"stale"} else {"missing"}, "summary":"","options":{},"source":"","url":""}),
    )
}

pub fn hint_reference(record: &Value) -> Option<String> {
    static SHORT_UNIT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:art\. |§ )[0-9]{1,3}[a-z]?(?: ust\. [0-9]{1,3}[a-z]?)?(?: pkt [0-9]{1,3}[a-z]?)?(?: lit\. [a-z])?$").unwrap()
    });
    let unit = record["unit"].as_str()?;
    let url = record["url"].as_str()?;
    if !url.contains("/eli/acts/") || !SHORT_UNIT.is_match(unit) {
        return None;
    }
    let [title, _] = validation::DOCUMENTS.values().find(|doc| doc[1] == url)?;
    let title = title.split(',').next()?;
    (title.chars().count() <= 45).then(|| format!("Sprawdź {unit} ({title})."))
}

fn table_exists(db: &Connection, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?)",
        [name],
        |r| r.get(0),
    )?)
}

fn coverage(db: &Connection, detailed: bool) -> Result<Value> {
    let mut statuses: HashMap<String, u64> = STATUSES.iter().map(|s| (s.to_string(), 0)).collect();
    let mut queue = Vec::new();
    let mut unassigned = 0;
    let mut total = 0;
    let with_work = detailed && table_exists(db, "editorial_work")?;
    let mut statement = db.prepare(&format!(
        "SELECT q.id,q.rev,q.media,q.topic,
          COALESCE(json_extract(h.payload,'$.status'), CASE WHEN EXISTS(
            SELECT 1 FROM editorial_history WHERE id=q.id
          ) THEN 'stale' ELSE 'missing' END),
          json_extract(h.payload,'$.reason'), {}
         FROM questions q
         LEFT JOIN editorial_history h ON h.seq=(
           SELECT seq FROM editorial_history WHERE id=q.id AND rev=q.rev ORDER BY seq DESC LIMIT 1
         ) {} WHERE q.active=1 ORDER BY q.id",
        if with_work {
            "w.evidence,w.state,w.reason"
        } else {
            "NULL,NULL,NULL"
        },
        if with_work {
            "LEFT JOIN editorial_work w ON w.id=q.id AND w.rev=q.rev"
        } else {
            ""
        }
    ))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        total += 1;
        if matches!(
            row.get::<_, Option<String>>(3)?.as_deref(),
            None | Some("") | Some("Do przypisania")
        ) {
            unassigned += 1;
        }
        let status: String = row.get(4)?;
        *statuses.entry(status.clone()).or_default() += 1;
        if detailed && !matches!(status.as_str(), "source_checked" | "human_reviewed") {
            let media: Option<String> = row.get(2)?;
            let fallback = match media.as_deref() {
                Some(name) if name.to_lowercase().ends_with(".wmv") => {
                    "Sprawdź przebieg filmu i podstawę odpowiedzi."
                }
                Some(name) if !name.is_empty() => "Sprawdź zdjęcie i podstawę odpowiedzi.",
                _ => "Potrzebne źródło i uzasadnienia poszczególnych odpowiedzi.",
            };
            let reason = row.get::<_, Option<String>>(5)?.filter(|s| !s.is_empty());
            let mut item = json!({
                "id":row.get::<_,i64>(0)?, "rev":row.get::<_,String>(1)?,
                "media":media, "status":status, "reason":reason.as_deref().unwrap_or(fallback)
            });
            if let Some(raw) = row.get::<_, Option<String>>(6)? {
                let evidence: Vec<Value> = serde_json::from_str(&raw)?;
                item["candidate_sources"] = evidence
                    .iter()
                    .map(|r| json!({"document":r["title"],"unit":r["unit"],"url":r["url"]}))
                    .collect();
                item["draft_state"] = json!(row.get::<_, Option<String>>(7)?);
                item["draft_note"] = json!(row.get::<_, Option<String>>(8)?);
            }
            queue.push(item);
        }
    }
    let mut result = json!({
        "total":total,"topics_assigned":total-unassigned,"topics_pending":unassigned,
        "statuses":statuses,"content_complete":total>0 && statuses["source_checked"]+statuses["human_reviewed"]==total,
        "human_reviewed_count":statuses["human_reviewed"]
    });
    if detailed {
        result["queue"] = Value::Array(queue);
    }
    Ok(result)
}

fn read_json(path: &Path) -> Result<Value> {
    match fs::read(path) {
        Ok(contents) => Ok(serde_json::from_slice(&contents)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.into()),
    }
}

fn read_report(db: &Connection, data: &Path) -> Result<Value> {
    let raw: Option<String> = db
        .query_row(
            "SELECT report FROM source_releases JOIN catalog_state USING(stamp)",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let published: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}"))?;
    let local = read_json(&data.join("import-report.json"))?;
    if local.get("catalog_sha").is_some()
        && local["catalog_sha"] == published["catalog_sha"]
        && local["imported_at"] == published["imported_at"]
    {
        Ok(local)
    } else {
        Ok(published)
    }
}

fn info(db: &Connection, data: &Path, report: &Value) -> Result<Value> {
    let (ready, total): (i64, i64) = db.query_row(
        "SELECT COUNT(CASE WHEN status='ready' THEN 1 END),COUNT(*)
        FROM assets WHERE name IN (SELECT media FROM questions WHERE active AND media!='')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut checked = read_json(&data.join("source-check.json"))?["checked_at"].clone();
    if checked.is_null() || checked.as_str() == Some("") {
        checked = report["source"]["checked_at"].clone();
        if let Some(seconds) = checked.as_f64()
            && let Some(date) =
                DateTime::<Utc>::from_timestamp_micros((seconds * 1e6).round() as i64)
        {
            checked = json!(date.to_rfc3339_opts(SecondsFormat::AutoSi, false));
        }
    }
    Ok(json!({
        "release":report["source"]["release_label"], "checkedAt":checked,
        "source":"https://www.gov.pl/web/infrastruktura/prawo-jazdy",
        "attribution":concat!("Pytania, odpowiedzi i przypisane materiały: Ministerstwo Infrastruktury, gov.pl. ",
        "Zmiany techniczne obejmują wybór kategorii B, normalizację pól oraz konwersję filmów do MP4. ",
        "Tematy i wyjaśnienia pochodzą od redakcji Prawko B."),
        "total":report["active"].as_i64().unwrap_or(0),"mediaReady":ready,"mediaTotal":total,"content":coverage(db,false)?
    }))
}

fn report(db: &Connection, data: &Path) -> Result<Value> {
    let report = read_report(db, data)?;
    let mut stmt = db.prepare("SELECT qid,rev,message,at FROM study_problem ORDER BY at DESC")?;
    let problems = stmt.query_map([], |r|Ok(json!({
        "qid":r.get::<_,i64>(0)?, "rev":r.get::<_,String>(1)?, "message":r.get::<_,String>(2)?, "at":r.get::<_,i64>(3)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({
        "publication":info(db,data,&report)?, "import": report,
        "updates":read_json(&data.join("source-check.json"))?,
        "media":report.get("media_readiness").cloned().unwrap_or(json!({})),
        "law":read_json(&data.join("law-check.json"))?, "problems":problems
    }))
}

fn review_question(db: &Connection, id: i64) -> Result<Value> {
    let raw: String = db
        .query_row(
            "SELECT json_object(
        'id',q.id,'rev',q.rev,'topic',q.topic,'text',q.text,'options',q.options,'scope',q.scope,
        'kind',q.kind,'points',q.points,'answer',q.answer,'media',q.media,'issue',q.issue,
        'asset_version',a.fingerprint,'media_hash',a.sha256)
        FROM questions q LEFT JOIN assets a ON a.name=q.media WHERE id=? AND active=1",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| crate::not_found("Nie znaleziono aktywnego pytania o tym numerze."))?;
    let record: Value = serde_json::from_str(&raw)?;
    let rev = record["rev"].as_str().context("Brak rewizji")?;
    let mut question = crate::sessions::public_question(db, &record, false)?;
    question["answer"] = record["answer"].clone();
    question["mediaSha256"] = record["media_hash"].clone();
    let mut work = json!({"state":"awaiting","reason":"","candidate":null,"evidence":[]});
    if table_exists(db, "editorial_work")? {
        let checkpoint: Option<String> = db
            .query_row(
                "SELECT json_object('state',state,'reason',reason,
            'candidate',json(COALESCE(NULLIF(candidate,''),'null')),'evidence',json(evidence))
            FROM editorial_work WHERE id=? AND rev=?",
                params![id, rev],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(raw) = checkpoint {
            work = serde_json::from_str(&raw)?;
        }
    }
    if work["candidate"].as_object().is_some_and(|m| !m.is_empty())
        && table_exists(db, "editorial_trials")?
    {
        let archived:Option<Option<String>>=db.query_row("SELECT evidence FROM editorial_trials WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",
            params![id,rev], |r|r.get(0)).optional()?;
        if let Some(raw) = archived.flatten().filter(|s| !s.is_empty()) {
            work["evidence"] = serde_json::from_str(&raw)?;
        } else {
            work["reason"] = json!(format!(
                "{} Archiwalna próba bez zapisanej listy źródeł. Sprawdź propozycje źródeł od początku.",
                work["reason"].as_str().unwrap_or("")
            ));
        }
    }
    Ok(json!({"question":question,"explanation":explanation(db,id,rev)?,"work":work}))
}

fn set_topic(db: &Connection, body: &Value, origin: &str) -> Result<()> {
    let id = body["id"].as_i64().context("Podaj numer pytania.")?;
    let topic = body["topic"].as_str().unwrap_or("").trim();
    ensure!(
        (1..=120).contains(&topic.chars().count()),
        "Podaj nazwę tematu (1–120 znaków)."
    );
    let rev = body["rev"].as_str().unwrap_or("");
    let n = db.execute(
        "UPDATE questions SET topic=? WHERE id=? AND rev=? AND active=1",
        params![topic, id, rev],
    )?;
    ensure!(n == 1, "Pytanie ma inną rewizję.");
    db.execute(
        "INSERT OR REPLACE INTO topic_assignments VALUES(?,?,?,?)",
        params![id, rev, topic, origin],
    )?;
    Ok(())
}

pub fn handle(
    db: &Connection,
    data: &Path,
    method: &str,
    path: &str,
    body: &Value,
    query: &HashMap<String, String>,
) -> Result<Value> {
    match (method, path) {
        ("GET", "/api/info") => info(db, data, &read_report(db, data)?),
        ("GET", "/api/admin/report") => report(db, data),
        ("GET", "/api/admin/queue") => coverage(db, true),
        ("GET", "/api/admin/question") => review_question(
            db,
            query
                .get("id")
                .and_then(|id| id.parse().ok())
                .context("Podaj numer pytania.")?,
        ),
        ("POST", "/api/admin/topic") => {
            set_topic(db, body, "korekta właściciela")?;
            Ok(json!({"ok":true}))
        }
        ("POST", "/api/admin/explanation") => {
            validation::save(db, data, body)?;
            Ok(json!({"ok":true}))
        }
        _ => bail!(crate::not_found("Nieznana ścieżka.")),
    }
}
