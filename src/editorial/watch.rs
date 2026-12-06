use super::{
    commands::now,
    documents::{download, extension, parallel, visible_text},
    read_json,
    validation::{DOCUMENTS, HTML_DIGESTS, encode, hash, normalized, save},
};
use crate::files::atomic_write;
use anyhow::{Context, Result, ensure};
use chrono::Local;
use regex::Regex;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    path::Path,
    sync::LazyLock,
};

static ACT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/eli/acts/(DU/\d+/\d+)/").unwrap());

fn act_snapshot(raw: &[u8]) -> Result<Value> {
    let source: Value = serde_json::from_slice(raw)?;
    let references = source["references"]
        .as_object()
        .context("missing ELI references")?;
    let today = Local::now().date_naive().to_string();
    let mut changes = Vec::new();
    for kind in [
        "Akty zmieniające",
        "Akty uchylające",
        "Tekst jednolity dla aktu",
    ] {
        if let Some(items) = references.get(kind) {
            for item in items.as_array().context("invalid ELI references")? {
                let id = item["id"]
                    .as_str()
                    .context("missing ELI change identifier")?;
                let date = item["date"].as_str().unwrap_or("");
                changes.push((kind, id, date, date <= today.as_str()));
            }
        }
    }
    changes.sort_unstable();
    Ok(json!({"changes":changes,"inForce":source["inForce"]}))
}

pub(super) fn check(db: &mut Connection, data: &Path) -> Result<Value> {
    check_with(db, data, download)
}

fn check_with(
    db: &mut Connection,
    data: &Path,
    fetch: impl Fn(&str) -> Result<Vec<u8>> + Sync,
) -> Result<Value> {
    let lock = OpenOptions::new()
        .append(true)
        .create(true)
        .open(data.join("law-check.lock"))?;
    lock.lock()?;
    let state_path = data.join("law-check.json");
    let previous = read_json(&state_path)?;
    let keys: BTreeMap<_, _> = DOCUMENTS
        .iter()
        .map(|(key, doc)| (doc[1].as_str(), key.as_str()))
        .collect();
    let mut records = BTreeMap::new();
    let mut watched: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
    let mut acts: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    {
        let mut stmt=db.prepare("SELECT h.payload,h.seq FROM editorial_history h JOIN questions q ON q.id=h.id AND q.rev=h.rev AND q.active
            WHERE h.seq=(SELECT max(seq) FROM editorial_history e WHERE e.id=h.id AND e.rev=h.rev)")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let item: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let id = item["id"].as_i64().context("missing ID")?;
            if !matches!(
                item["status"].as_str(),
                Some("human_reviewed" | "source_checked")
            ) {
                continue;
            }
            for reference in
                std::iter::once(&item).chain(item["references"].as_array().into_iter().flatten())
            {
                let url = reference["url"].as_str().context("missing source URL")?;
                let Some(&key) = keys.get(url) else { continue };
                let digest = reference["source_sha256"]
                    .as_str()
                    .context("missing source hash")?;
                watched
                    .entry(url.to_owned())
                    .or_default()
                    .push((id, digest.to_owned()));
                if let Some(captures) = ACT.captures(url) {
                    let original = match key {
                        "znaki" => "DU/2002/1393",
                        "techniczne" => "DU/2003/262",
                        _ => &captures[1],
                    };
                    acts.entry(format!("https://api.sejm.gov.pl/eli/acts/{original}"))
                        .or_default()
                        .insert(id);
                }
            }
            records.insert(id, (item, row.get::<_, i64>(1)?));
        }
    }
    let urls: Vec<_> = watched.keys().chain(acts.keys()).collect();
    let events = parallel(&urls, |&url| {
        let inspect = || -> Result<Value> {
            let raw = fetch(url)?;
            if acts.contains_key(url) {
                let mut event = act_snapshot(&raw)?;
                event["url"] = json!(url);
                return Ok(event);
            }
            let key = keys[url.as_str()];
            let ext = extension(key, url);
            ensure!(
                ext != "pdf" || raw.starts_with(b"%PDF"),
                "Serwis zwrócił inny materiał niż dokument PDF."
            );
            let digest = hash(&raw);
            let mut event = json!({"url":url,"sha256":digest});
            if ext == "html" && watched[url].iter().any(|(_, sha)| *sha != digest) {
                let local = fs::read(data.join("sources").join(format!("{key}.html")))?;
                let text = normalized(&visible_text(&raw)?);
                event["examined_text_unchanged"] =
                    json!(text == normalized(&visible_text(&local)?));
                event["local_sha256"] = json!(hash(local));
                event["visible_text_sha256"] = json!(hash(text));
            }
            Ok(event)
        };
        inspect().unwrap_or_else(|e| json!({"url":url,"error":format!("{e:#}")}))
    });
    let mut current_acts = previous["acts"].as_object().cloned().unwrap_or_default();
    let mut reasons = BTreeMap::new();
    for event in &events {
        if event.get("error").is_some() {
            continue;
        }
        let url = event["url"].as_str().unwrap();
        if let Some(ids) = acts.get(url) {
            let snapshot = encode(&json!([event["changes"], event["inForce"]]));
            if current_acts
                .get(url)
                .is_some_and(|s| s.as_str() != Some(&snapshot))
            {
                for id in ids {
                    reasons.insert(*id,"ELI zmieniło wykaz nowelizacji, ich obowiązywanie lub status aktu. Sprawdź wpływ na wskazany przepis.");
                }
            }
            current_acts.insert(url.to_owned(), json!(snapshot));
        } else {
            for (id, expected) in &watched[url] {
                let approved = &HTML_DIGESTS[url];
                let visible = event["visible_text_sha256"].as_str();
                let normalized_match = (event["examined_text_unchanged"] == true
                    && event["local_sha256"] == expected.as_str())
                    || (approved["html_sha256"] == expected.as_str()
                        && visible.is_some()
                        && approved["visible_text_sha256"].as_str() == visible);
                if event["sha256"] != expected.as_str() && !normalized_match {
                    reasons.insert(*id,"Zmieniono dokument źródłowy. Konieczna ponowna kontrola wskazanej jednostki.");
                }
            }
        }
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut marked = Vec::new();
    for (id, reason) in reasons {
        let (record, seq) = records.get_mut(&id).unwrap();
        let same_version: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM questions q WHERE q.id=? AND q.rev=? AND q.active
            AND (SELECT max(h.seq) FROM editorial_history h WHERE h.id=q.id AND h.rev=q.rev)=?)",
            params![id, record["rev"].as_str(), *seq],
            |r| r.get(0),
        )?;
        if same_version {
            record["status"] = json!("stale");
            record["reason"] = json!(reason);
            save(&tx, data, record)?;
            marked.push(id);
        }
    }
    tx.commit()?;
    let stamp = now();
    let success = if events.iter().any(|e| e.get("error").is_some()) {
        previous["last_success"].clone()
    } else {
        json!(stamp)
    };
    let report = json!({"attempted_at":stamp,"last_success":success,"sources":events,"acts":current_acts,"marked_stale":marked});
    atomic_write(&state_path, &serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_source_preserves_last_review_and_successful_check() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        let mut db = Connection::open_in_memory()?;
        super::super::init(&db)?;
        db.execute_batch(
            "CREATE TABLE questions(id,rev,active); INSERT INTO questions VALUES(42,'v1',1)",
        )?;
        let item = json!({"id":42,"rev":"v1","status":"source_checked","url":DOCUMENTS["PoRD"][1],"source_sha256":"old"});
        db.execute("INSERT INTO editorial_history(id,rev,payload,digest,saved_at) VALUES(42,'v1',?,?,'now')",params![item.to_string(),hash("test")])?;
        atomic_write(
            &dir.join("law-check.json"),
            br#"{"last_success":"yesterday"}"#,
        )?;
        let report = check_with(&mut db, &dir, |url| {
            Ok(if url.ends_with("pdf") {
                b"verify you are human".to_vec()
            } else {
                br#"{"references":{},"inForce":"yes"}"#.to_vec()
            })
        })?;
        assert_eq!(report["last_success"], "yesterday");
        assert_eq!(report["marked_stale"], json!([]));
        assert!(
            report["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.get("error").is_some())
        );
        assert_eq!(
            super::super::explanation(&db, 42, "v1")?["status"],
            "source_checked"
        );
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
