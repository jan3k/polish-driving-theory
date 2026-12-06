use std::{
    env, fs,
    fs::OpenOptions,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

use crate::files::atomic_write;
use anyhow::{Context, Result, bail, ensure};
use chrono::{SecondsFormat, Utc};
use regex::RegexBuilder;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use super::{
    batch, coverage, documents, init, set_topic,
    validation::{encode, hash, save},
    watch,
};

#[path = "topics.rs"]
mod topics;

static TOPICS: LazyLock<Vec<(&str, regex::Regex)>> = LazyLock::new(|| {
    topics::RULES
        .iter()
        .map(|(topic, pattern)| {
            (
                *topic,
                RegexBuilder::new(pattern)
                    .case_insensitive(true)
                    .build()
                    .expect("topic pattern"),
            )
        })
        .collect()
});

pub(super) fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn classify(db: &Connection) -> Result<()> {
    let mut statement = db.prepare(
        "SELECT q.id,q.rev,q.text,a.topic,a.origin FROM questions q
        LEFT JOIN topic_assignments a ON a.id=q.id AND a.rev=q.rev WHERE q.active=1",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let rev: String = row.get(1)?;
        let origin: Option<String> = row.get(4)?;
        if let Some(origin) = origin
            && !matches!(
                origin.as_str(),
                "reguła tekstowa v1" | "oczekuje na analizę"
            )
        {
            let topic: String = row.get(3)?;
            db.execute(
                "UPDATE questions SET topic=? WHERE id=? AND topic IS NOT ?",
                params![topic, id, topic],
            )?;
        } else {
            let text: String = row.get(2)?;
            let topic = TOPICS
                .iter()
                .find(|(_, rx)| rx.is_match(&text))
                .map(|(name, _)| *name);
            set_topic(
                db,
                &json!({"id":id,"rev":rev,"topic":topic.unwrap_or("Do przypisania")}),
                if topic.is_some() {
                    "reguła tekstowa v2"
                } else {
                    "oczekuje na analizę"
                },
            )?;
        }
    }
    Ok(())
}

fn apply_topic(db: &Connection, item: &Value, origin: &str) -> Result<()> {
    if item["topic"].as_str().is_none_or(|v| v.is_empty()) {
        return Ok(());
    }
    let can_update: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM questions q LEFT JOIN topic_assignments a ON a.id=q.id
        WHERE q.id=? AND q.rev=? AND q.active=1 AND a.origin IS NOT 'korekta właściciela')",
        params![item["id"].as_i64(), item["rev"].as_str()],
        |r| r.get(0),
    )?;
    if can_update {
        set_topic(db, item, origin)?;
    }
    Ok(())
}

fn import_record(db: &Connection, data: &Path, item: &Value) -> Result<()> {
    ensure!(
        !(matches!(
            item["status"].as_str(),
            Some("human_reviewed" | "source_checked")
        ) && item["reviewer_type"] == "human"),
        "Potwierdzenie recenzji ludzkiej wymaga uwierzytelnienia właściciela."
    );
    save(db, data, item)
}

fn record_run(db: &Connection, stamp: &str, start: Instant, count: i64) -> Result<()> {
    db.execute(
        "INSERT INTO editorial_runs(started,seconds,processed,paid_cost) VALUES(?,?,?,0)",
        params![stamp, start.elapsed().as_secs_f64(), count],
    )?;
    Ok(())
}

fn resume_record(db: &Connection, data: &Path, item: &Value) -> Result<()> {
    let id = item["id"].as_i64().context("missing seed ID")?;
    let rev = item["rev"].as_str().context("missing seed revision")?;
    let answer: Option<String> = db
        .query_row(
            "SELECT answer FROM questions WHERE id=? AND rev=? AND active",
            params![id, rev],
            |r| r.get(0),
        )
        .optional()?;
    let Some(answer) = answer else {
        return Ok(());
    };
    let latest:Option<(String,String)>=db.query_row("SELECT digest,payload FROM editorial_history WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",params![id,rev],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let seed: Option<String> = db
        .query_row(
            "SELECT digest FROM editorial_seed_state WHERE id=? AND rev=?",
            params![id, rev],
            |r| r.get(0),
        )
        .optional()?;
    let incoming = hash(encode(item));
    let current = latest.as_ref().map(|(digest, _)| digest);
    let mut accepted = current == Some(&incoming);
    if !accepted
        && (latest.is_none()
            || current == seed.as_ref()
            || latest
                .as_ref()
                .map(|(_, raw)| serde_json::from_str::<Value>(raw))
                .transpose()?
                .is_some_and(|v| v["awaiting_seed_validation"] == true))
    {
        let start = Instant::now();
        match import_record(db, data, item) {
            Ok(()) => {
                record_run(db, &now(), start, 1)?;
                accepted = true;
            }
            Err(e) if e.downcast_ref::<rusqlite::Error>().is_none() => {
                eprintln!("Pytanie {id} czeka na weryfikację: {e}");
                if item["answer"] == answer {
                    let mut stale = item.clone();
                    stale["status"] = json!("stale");
                    stale["reason"] = json!(e.to_string());
                    stale["awaiting_seed_validation"] = json!(true);
                    save(db, data, &stale)?;
                }
            }
            Err(e) => return Err(e),
        }
    }
    if accepted {
        db.execute(
            "INSERT OR REPLACE INTO editorial_seed_state VALUES(?,?,?)",
            params![id, rev, incoming],
        )?;
    }
    apply_topic(db, item, "oględziny materiału i redakcja Codex")
}

fn content_dir() -> PathBuf {
    env::var_os("PRAWKO_CONTENT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let relative = PathBuf::from("content");
            if relative.is_dir() {
                relative
            } else {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("content")
            }
        })
}

fn for_records(path: &Path, mut apply: impl FnMut(Value) -> Result<()>) -> Result<i64> {
    let mut count = 0;
    for (index, line) in BufReader::new(fs::File::open(path)?).lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let record = serde_json::from_str(&line)
            .with_context(|| format!("{}:{}", path.display(), index + 1))?;
        apply(record)?;
        count += 1;
    }
    Ok(count)
}

fn resume(db: &Connection, data: &Path, content: &Path) -> Result<()> {
    classify(db)?;
    let assignments = content.join("topic-assignments.json");
    if assignments.try_exists()? {
        for item in serde_json::from_slice::<Vec<Value>>(&fs::read(assignments)?)? {
            apply_topic(
                db,
                &item,
                item["origin"].as_str().context("missing topic origin")?,
            )?;
        }
    }
    let mut files = fs::read_dir(content)?
        .map(|e| Ok(e?.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.sort();
    for file in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
    {
        for_records(file, |record| resume_record(db, data, &record))?;
    }
    Ok(())
}

fn manage(db: &mut Connection, data: &Path, args: &[String]) -> Result<()> {
    let action = args
        .first()
        .context("expected resume, report, queue, import, export, or watch-sources")?
        .as_str();
    let file = args.get(1).map(Path::new);
    ensure!(
        args.len()
            <= (if matches!(action, "queue" | "import" | "export") {
                2
            } else {
                1
            }),
        "unexpected arguments"
    );
    if action == "watch-sources" {
        watch::check(db, data)?;
    } else {
        let tx = db.transaction_with_behavior(if matches!(action, "resume" | "import") {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        match action {
            "resume" => resume(&tx, data, &content_dir())?,
            "report" | "queue" => {}
            "import" => {
                let start = Instant::now();
                let stamp = now();
                let count = for_records(file.context("expected an input JSONL file")?, |item| {
                    import_record(&tx, data, &item)
                })?;
                record_run(&tx, &stamp, start, count)?;
            }
            "export" => {
                let path = file.context("expected an output JSONL file")?;
                let mut out = OpenOptions::new().create_new(true).write(true).open(path)?;
                let written = (|| -> Result<()> {
                    let mut stmt =
                        tx.prepare("SELECT payload FROM editorial_history ORDER BY seq")?;
                    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                        writeln!(out, "{}", row?)?;
                    }
                    out.sync_all()?;
                    Ok(())
                })();
                if written.is_err() {
                    let _ = fs::remove_file(path);
                }
                written?;
            }
            _ => bail!("unknown editorial action {action}"),
        }
        tx.commit()?;
    }
    let detailed = matches!(action, "queue" | "resume");
    let mut report = coverage(db, detailed)?;
    if detailed {
        let default_path = data.join("editorial-queue.json");
        atomic_write(file.unwrap_or(&default_path), &serde_json::to_vec(&report)?)?;
        report.as_object_mut().unwrap().remove("queue");
    }
    println!("{}", report);
    Ok(())
}

pub fn cli(data: &Path, command: &str, args: &[String]) -> Result<()> {
    if matches!(args.first().map(String::as_str), Some("--help" | "-h")) {
        println!(
            "{}",
            match command {
                "sources" => "prawko sources [index] [--refresh]",
                "batch" =>
                    "prawko batch prepare|report|export\nprawko batch draft [--limit N] [--ids ID ...] [--model NAME] [--retry]",
                "check-law" => "prawko check-law",
                _ =>
                    "prawko editorial resume|report|watch-sources\nprawko editorial queue [FILE]\nprawko editorial import|export FILE",
            }
        );
        return Ok(());
    }
    if command == "sources" {
        return documents::run(data, args);
    }
    let mut db = Connection::open_with_flags(
        data.join("prawko.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .context("open an imported catalog before running editorial commands")?;
    db.busy_timeout(Duration::from_secs(60))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    init(&tx)?;
    tx.commit()?;
    match command {
        "editorial" => manage(&mut db, data, args),
        "check-law" => {
            ensure!(args.is_empty(), "unexpected arguments");
            println!("{}", watch::check(&mut db, data)?);
            Ok(())
        }
        "batch" => batch::run(&mut db, data, args),
        _ => bail!("unknown editorial command {command}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seed_updates_are_idempotent_and_preserve_owner_edits() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        db.execute_batch("CREATE TABLE questions(id INTEGER PRIMARY KEY, rev TEXT, text TEXT,answer TEXT,options TEXT,media TEXT, active INTEGER,topic TEXT);
                          INSERT INTO questions VALUES(8,'v1','Czy widzisz przejazd kolejowy?','N','{\"T\":\"Tak\",\"N\":\"Nie\"}',NULL,1,NULL);")?;
        let data = Path::new(".");
        let mut seed = json!({"id":8,"rev":"v1","answer":"N","status":"draft","summary":"A","topic":"Tramwaje"});
        classify(&db)?;
        assert_eq!(
            db.query_row("SELECT topic FROM questions", [], |row| row
                .get::<_, String>(0))?,
            "Przejazdy kolejowe"
        );
        resume_record(&db, data, &seed)?;
        seed["summary"] = json!("B");
        resume_record(&db, data, &seed)?;
        resume_record(&db, data, &seed)?;
        let mut owner = seed.clone();
        owner["summary"] = json!("Owner edit");
        owner["topic"] = json!("Manewry");
        save(&db, data, &owner)?;
        set_topic(&db, &owner, "korekta właściciela")?;
        seed["summary"] = json!("C");
        resume_record(&db, data, &seed)?;
        classify(&db)?;
        assert_eq!(super::super::explanation(&db, 8, "v1")?, owner);
        assert_eq!(
            db.query_row("SELECT count(*) FROM editorial_history", [], |row| row
                .get::<_, i64>(0))?,
            3
        );
        assert_eq!(
            db.query_row("SELECT topic FROM questions", [], |row| row
                .get::<_, String>(0))?,
            "Manewry"
        );
        owner["reviewer_type"] = json!("human");
        owner["status"] = json!("human_reviewed");
        assert!(
            import_record(&db, data, &owner)
                .unwrap_err()
                .to_string()
                .contains("uwierzytelnienia")
        );
        Ok(())
    }
}
