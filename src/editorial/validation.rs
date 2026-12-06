use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::LazyLock,
};

use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{STATUSES, citations};

static DOCUMENTS: LazyLock<HashMap<String, [String; 2]>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../redakcja/dokumenty.json"))
        .expect("registry of editorial documents")
});
static HTML_DIGESTS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../redakcja/odciski-html.json"))
        .expect("registered HTML snapshots")
});

fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn validate_reference(data: &Path, record: &Value) -> Result<()> {
    let url = record["url"].as_str().unwrap_or("");
    let (key, _) = DOCUMENTS
        .iter()
        .find(|(_, doc)| doc[1] == url)
        .context("Dodaj źródło pierwotne do rejestru dokumentów redakcji.")?;
    let pdf = url.ends_with("pdf") || key == "onz-oswietlenie";
    let path = data
        .join("sources")
        .join(key)
        .with_extension(if pdf { "pdf" } else { "html" });
    ensure!(
        path.is_file() && path.with_extension("txt").is_file(),
        "Pobierz dokument źródłowy i jego tekst przed zatwierdzeniem."
    );
    let raw = fs::read(&path).context("Pobierz dokument źródłowy przed zatwierdzeniem.")?;
    let text = fs::read_to_string(path.with_extension("txt"))
        .context("Brakuje tekstu dokumentu źródłowego.")?
        .replace('\u{a0}', " ");
    let expected = record["source_sha256"]
        .as_str()
        .context("Brak sumy dokumentu źródłowego.")?;
    let known = &HTML_DIGESTS[url];
    ensure!(
        hash(raw) == expected
            || (!pdf
                && known["html_sha256"].as_str() == Some(expected)
                && known["visible_text_sha256"].as_str() == Some(hash(normalized(&text)).as_str())),
        "Suma dokumentu źródłowego nie odpowiada sprawdzonemu plikowi."
    );
    let unit = record["unit"]
        .as_str()
        .context("Brak jednostki lub nagłówka w źródle.")?;
    if pdf && url.contains("/eli/acts/") {
        citations::validate(&text, unit)?;
    } else {
        let unit = normalized(&unit.to_lowercase());
        ensure!(
            !unit.is_empty() && normalized(&text.to_lowercase()).contains(&unit),
            "Nie odnaleziono nagłówka w źródle merytorycznym."
        );
    }
    Ok(())
}

fn validate_complete(
    db: &Connection,
    data: &Path,
    record: &Value,
    official_options: &Value,
    media: Option<&str>,
) -> Result<()> {
    let reviewer = record["reviewer_type"].as_str();
    ensure!(
        matches!(reviewer, Some("human" | "ai")),
        "Określ rodzaj recenzenta opracowania."
    );
    ensure!(
        record["status"] != "human_reviewed" || reviewer == Some("human"),
        "Status recenzji ludzkiej wymaga potwierdzenia przez człowieka."
    );
    for key in [
        "summary",
        "source",
        "url",
        "unit",
        "verified_on",
        "source_as_of",
        "reviewer",
        "source_sha256",
    ] {
        ensure!(
            record[key].as_str().is_some_and(|s| !s.trim().is_empty()),
            "Niekompletna dokumentacja źródła: {key}"
        );
    }
    let sha = record["source_sha256"].as_str().unwrap();
    ensure!(
        record["url"].as_str().unwrap().starts_with("https://")
            && sha.len() == 64
            && sha.bytes().all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f')),
        "Niepoprawny URL lub odcisk dokumentu źródłowego."
    );
    for k in ["verified_on", "source_as_of"] {
        NaiveDate::parse_from_str(record[k].as_str().unwrap(), "%Y-%m-%d")
            .context("Nieprawidłowa data źródła.")?;
    }
    let options = record["options"]
        .as_object()
        .context("Potrzebne uzasadnienie każdej opcji.")?;
    let expected = official_options
        .as_object()
        .context("Nieprawidłowe warianty pytania w bazie.")?;
    ensure!(
        options.len() == expected.len() && expected.keys().all(|k| options.contains_key(k)),
        "Potrzebne uzasadnienie każdej opcji."
    );
    let mut explanations = HashSet::new();
    for v in options.values() {
        let text = v.as_str().unwrap_or("");
        ensure!(
            text.split_whitespace().count() >= 2 && explanations.insert(text),
            "Każdy wariant wymaga osobnego uzasadnienia."
        );
    }
    validate_reference(data, record)?;
    if let Some(refs) = record.get("references") {
        for r in refs.as_array().context("Nieprawidłowa lista źródeł.")? {
            validate_reference(data, r)?;
        }
    }
    if let Some(name) = media.filter(|n| !n.is_empty()) {
        let digest: Option<String> = db
            .query_row(
                "SELECT sha256 FROM assets WHERE name=? AND status='ready'",
                [name],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        ensure!(
            record["media_evidence"]
                .as_str()
                .is_some_and(|v| v.split_whitespace().count() >= 3)
                && digest
                    .as_deref()
                    .is_some_and(|s| !s.is_empty() && Some(s) == record["media_sha256"].as_str()),
            "Udokumentuj oględziny i sumę przypisanego materiału."
        );
    }
    Ok(())
}

// The offline editorial tools calculate digests over sorted JSON with a space after
// each separator (Python json.dumps). Keep that historical byte representation.
fn encode(value: &Value) -> String {
    match value {
        Value::Array(values) => format!(
            "[{}]",
            values.iter().map(encode).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(obj) => {
            let mut keys: Vec<_> = obj.keys().collect();
            keys.sort_unstable();
            format!(
                "{{{}}}",
                keys.iter()
                    .map(|k| format!(
                        "{}: {}",
                        serde_json::to_string(k).unwrap(),
                        encode(&obj[*k])
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        Value::Number(n) if n.is_f64() => {
            let n = n.as_f64().unwrap();
            let raw = if n != 0.0 && !(1e-4..1e16).contains(&n.abs()) {
                format!("{n:e}")
            } else {
                format!("{n:?}")
            };
            if let Some((mantissa, exponent)) = raw.split_once('e') {
                format!("{}e{:+03}", mantissa, exponent.parse::<i32>().unwrap())
            } else {
                raw
            }
        }
        _ => value.to_string(),
    }
}

pub(super) fn save(db: &Connection, data: &Path, record: &Value) -> Result<()> {
    let id = record["id"].as_i64().context("Wymagany numer pytania.")?;
    let rev = record["rev"]
        .as_str()
        .context("Wymagana aktualna rewizja pytania.")?;
    let (answer, options, media): (String, String, Option<String>) = db
        .query_row(
            "SELECT answer,options,media FROM questions WHERE id=? AND rev=? AND active=1",
            params![id, rev],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .with_context(|| format!("{id}: wymagana aktualna rewizja pytania"))?;
    let status = record["status"].as_str().unwrap_or("");
    ensure!(
        status != "missing" && STATUSES.contains(&status),
        "Nieznany status opracowania."
    );
    ensure!(
        record["answer"].as_str() == Some(answer.as_str()),
        "{id}: rozbieżność z kluczem MI"
    );
    if matches!(status, "source_checked" | "human_reviewed") {
        validate_complete(
            db,
            data,
            record,
            &serde_json::from_str(&options)?,
            media.as_deref(),
        )?;
    }
    let raw = encode(record);
    let digest = hash(&raw);
    let latest: Option<String> = db
        .query_row(
            "SELECT digest FROM editorial_history WHERE id=? AND rev=? ORDER BY seq DESC LIMIT 1",
            params![id, rev],
            |r| r.get(0),
        )
        .optional()?;
    if latest.as_deref() != Some(&digest) {
        db.execute(
            "INSERT INTO editorial_history(id,rev,payload,digest,saved_at) VALUES(?,?,?,?,?)",
            params![
                id,
                rev,
                raw,
                digest,
                Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_digest_format_matches_existing_database() {
        let input: Value =
            serde_json::from_str(r#"{"y":0.00001,"ż":true,"x":[4,{"z":true,"a":"ą"}]}"#).unwrap();
        assert_eq!(
            encode(&input),
            r#"{"x": [4, {"a": "ą", "z": true}], "y": 1e-05, "ż": true}"#
        );
    }

    #[test]
    fn checks_evidence_before_saving_and_keeps_reverted_versions() {
        let db = Connection::open_in_memory().unwrap();
        super::super::init(&db).unwrap();
        db.execute_batch(r#"CREATE TABLE questions(id INTEGER,rev TEXT,answer TEXT,options TEXT,media TEXT,active INT);
            CREATE TABLE assets(name TEXT,status TEXT,sha256 TEXT);
            INSERT INTO questions VALUES(42,'v1','N','{"T":"Tak","N":"Nie"}','film.wmv',1);
            INSERT INTO assets VALUES('film.wmv','ready','hash');"#).unwrap();
        let data = std::env::temp_dir().join(format!("prawko-editorial-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(data.join("sources")).unwrap();
        fs::write(data.join("sources/PoRD.pdf"), b"fixture").unwrap();
        fs::write(
            data.join("sources/PoRD.txt"),
            "Art. 19. 1. Kierujący pojazdem...",
        )
        .unwrap();
        let record = serde_json::json!({"id":42,"rev":"v1","answer":"N","status":"source_checked",
            "source":"PoRD","url":DOCUMENTS["PoRD"][1],"unit":"art. 19 ust. 1","source_sha256":hash(b"fixture"),
            "verified_on":"2026-12-06","source_as_of":"2026-12-06","reviewer":"redakcja","reviewer_type":"ai",
            "summary":"Opis wyniku.","options":{"T":"Powód odrzucenia.","N":"Powód wyboru."},"media_evidence":"Szczegół materiału wideo.","media_sha256":"hash"});
        save(&db, &data, &record).unwrap();
        for (k, v) in [
            ("source_sha256", "000000"),
            ("unit", "art. 19 ust. 999"),
            ("media_sha256", "inna"),
            ("status", "human_reviewed"),
        ] {
            let mut invalid = record.clone();
            invalid[k] = v.into();
            assert!(save(&db, &data, &invalid).is_err());
        }
        let mut human = record.clone();
        human["status"] = "human_reviewed".into();
        human["reviewer_type"] = "human".into();
        for version in [&human, &human, &record, &record] {
            save(&db, &data, version).unwrap();
        }
        let count: i64 = db
            .query_row("SELECT COUNT(*) FROM editorial_history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
        fs::remove_dir_all(&data).unwrap();
    }
}
