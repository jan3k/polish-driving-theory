use super::{database, hash_value, lock};
use crate::files::atomic_write;
use crate::source_check::workbook::{Catalog, differences};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) fn write_report(folder: &Path, db: &Connection) -> Result<()> {
    let _guard = lock(&folder.join("import-report.lock"))?;
    let tx = db.unchecked_transaction()?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT report FROM source_releases JOIN catalog_state USING(stamp)",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(previous) = previous else {
        return Ok(());
    };
    let mut report: Value = serde_json::from_str(&previous)?;
    let grouped = |query: &str| -> Result<Value> {
        let items = tx
            .prepare(query)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        Ok(json!(items))
    };
    report["media_readiness"] = grouped(
        "SELECT status,count(*) FROM assets WHERE name IN (SELECT media FROM questions WHERE active=1 AND media!='') GROUP BY status",
    )?;
    report["video_decoder_counts"] = grouped(
        "SELECT COALESCE(json_extract(a.details,'$.web.decoder'),'FFmpeg/libavcodec'),count(*) FROM assets a WHERE a.status='ready' AND lower(a.name) LIKE '%.wmv' AND EXISTS (SELECT 1 FROM questions q WHERE q.active=1 AND q.media=a.name) GROUP BY 1",
    )?;
    let mut types = json!({});
    let mut stmt=tx.prepare("SELECT CASE WHEN lower(a.name) LIKE '%.wmv' THEN 'video' ELSE 'photo' END,count(*),sum(a.status='ready'),sum(CASE WHEN a.status='ready' THEN a.bytes ELSE 0 END) FROM assets a WHERE EXISTS(SELECT 1 FROM questions q WHERE q.active=1 AND q.media=a.name) GROUP BY 1")?;
    let mut cursor = stmt.query([])?;
    while let Some(row) = cursor.next()? {
        let name: String = row.get(0)?;
        types[name] = json!({"expected":row.get::<_,i64>(1)?,"ready":row.get::<_,i64>(2)?,"web_bytes":row.get::<_,Option<i64>>(3)?});
    }
    report["distinct_media_by_type"] = types;
    let mut notes = Vec::new();
    let mut errors = Vec::new();
    let mut stmt=tx.prepare("SELECT a.name,COALESCE(a.details,'{}'),a.status,group_concat(q.id) FROM assets a JOIN questions q ON q.media=a.name AND q.active=1 GROUP BY a.name")?;
    let mut cursor = stmt.query([])?;
    while let Some(row) = cursor.next()? {
        let name: String = row.get(0)?;
        let details: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
        let ids = row
            .get::<_, String>(3)?
            .split(',')
            .map(str::parse)
            .collect::<std::result::Result<Vec<i64>, _>>()?;
        if ["change", "note"]
            .iter()
            .any(|k| details[*k].as_str().is_some_and(|s| !s.is_empty()))
        {
            notes.push(
                json!({"name":name,"ids":ids,"change":details["change"],"note":details["note"]}),
            );
        }
        if row.get::<_, String>(2)? == "error" {
            errors.push(json!({"name":name,"ids":ids,"reason":details["error"]}));
        }
    }
    report["media_notes"] = json!(notes);
    report["media_errors"] = json!(errors);
    atomic_write(
        &folder.join("import-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )
}

fn copy_versions(tx: &Transaction, source: &Connection) -> Result<()> {
    let mut stmt=source.prepare("SELECT name,fingerprint,sha256,web_sha256,bytes,original_path,path,details FROM asset_versions")?;
    let mut cursor = stmt.query([])?;
    let mut insert=tx.prepare("INSERT OR REPLACE INTO asset_versions(name,fingerprint,sha256,web_sha256,bytes,original_path,path,details) VALUES(?,?,?,?,?,?,?,?)")?;
    while let Some(row) = cursor.next()? {
        let values = (0..8)
            .map(|i| row.get::<_, rusqlite::types::Value>(i))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        insert.execute(rusqlite::params_from_iter(values))?;
    }
    Ok(())
}

pub(super) struct Release<'a> {
    pub catalog: &'a Catalog,
    pub digest: &'a str,
    pub meta: Value,
    pub sizes: Vec<usize>,
    pub missing: Vec<String>,
}

fn record_questions(
    db: &Transaction,
    catalog: &Catalog,
    digest: &str,
    delta: &Value,
) -> Result<()> {
    let mut revision =
        db.prepare("INSERT OR IGNORE INTO revisions(id,rev,record) VALUES(?,?,?)")?;
    let mut current=db.prepare("INSERT INTO questions(id,rev,text,options,answer,scope,kind,points,media,issue,active) VALUES(?,?,?,?,?,?,?,?,?,?,1) ON CONFLICT(id) DO UPDATE SET rev=excluded.rev,text=excluded.text,options=excluded.options,answer=excluded.answer,scope=excluded.scope,kind=excluded.kind,points=excluded.points,media=excluded.media,issue=excluded.issue,active=1,topic=CASE WHEN excluded.rev=questions.rev THEN questions.topic ELSE '' END")?;
    let mut asset=db.prepare("INSERT INTO assets(name,fingerprint) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET path='',status='missing',sha256=NULL,web_sha256=NULL,bytes=NULL,original_path=NULL,details=NULL,fingerprint=excluded.fingerprint WHERE assets.fingerprint!=excluded.fingerprint")?;
    for (id, q) in &catalog.questions {
        let field = |k: &str| q[k].as_str().unwrap();
        let mut snapshot = q.clone();
        snapshot.sort_all_objects();
        revision.execute(params![id, field("rev"), serde_json::to_string(&snapshot)?])?;
        current.execute(params![
            id,
            field("rev"),
            field("text"),
            serde_json::to_string(&q["options"])?,
            field("answer"),
            field("scope"),
            field("kind"),
            q["points"].as_i64().unwrap(),
            field("media"),
            field("issue")
        ])?;
        if !field("media").is_empty() {
            asset.execute(params![field("media"), field("mediaFingerprint")])?;
        }
    }
    for id in delta["removed"].as_array().unwrap() {
        db.execute(
            "UPDATE questions SET active=0 WHERE id=?",
            params![id.as_i64().unwrap()],
        )?;
    }
    let mut source_row = db.prepare("INSERT OR IGNORE INTO source_rows VALUES(?,?,?,?)")?;
    for (sheet, id, raw) in &catalog.rows {
        source_row.execute(params![digest, sheet, id, serde_json::to_string(raw)?])?;
    }
    Ok(())
}

fn count(items: impl Iterator<Item = String>) -> Value {
    let mut counts = BTreeMap::new();
    for item in items {
        *counts.entry(item).or_insert(0_u32) += 1;
    }
    json!(counts)
}

fn merge_metadata(mut prior: Value, latest: &Value) -> Value {
    let originals = prior["archives"].as_array().cloned().unwrap_or_default();
    for (key, value) in latest.as_object().unwrap() {
        if !value.is_null() {
            prior[key] = value.clone();
        }
    }
    if let Some(archives) = prior["archives"].as_array_mut() {
        for archive in archives {
            if let Some(old) = originals
                .iter()
                .find(|old| !archive["sha256"].is_null() && old["sha256"] == archive["sha256"])
            {
                let mut merged = old.clone();
                merged
                    .as_object_mut()
                    .unwrap()
                    .extend(archive.as_object().unwrap().clone());
                *archive = merged;
            }
        }
    }
    prior
}

impl Release<'_> {
    pub fn publish(
        &self,
        folder: &Path,
        source_versions: &Connection,
        require_ready: bool,
    ) -> Result<Value> {
        let mut db = database(folder)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        copy_versions(&tx, source_versions)?;
        let active = self.catalog.revisions();
        let signature = hash_value(&json!([self.digest, active.iter().collect::<Vec<_>>()]))?;
        let previous=tx.query_row("SELECT stamp,signature,meta,report FROM source_releases JOIN catalog_state USING(stamp)",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))).optional()?;
        ensure!(
            self.missing.is_empty() || previous.is_none(),
            "Incomplete archive manifest: {} missing names",
            self.missing.len()
        );
        let report = if let Some((stamp, _, meta, report)) =
            previous.filter(|(_, sig, _, _)| sig == &signature)
        {
            let merged = merge_metadata(serde_json::from_str(&meta)?, &self.meta);
            let mut r: Value = serde_json::from_str(&report)?;
            r["source"] = merged.clone();
            tx.execute(
                "UPDATE source_releases SET meta=?,report=? WHERE stamp=?",
                params![merged.to_string(), r.to_string(), stamp],
            )?;
            r
        } else {
            let previous = tx
                .prepare("SELECT id,rev,active FROM questions")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        (r.get::<_, String>(1)?, r.get::<_, bool>(2)?),
                    ))
                })?
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
            let delta = differences(&previous, &active);
            record_questions(&tx, self.catalog, self.digest, &delta)?;
            let questions = &self.catalog.questions;
            let unique = questions
                .values()
                .filter_map(|q| q["media"].as_str().filter(|s| !s.is_empty()))
                .collect::<BTreeSet<_>>();
            let stamp = Utc::now().timestamp_micros().max(tx.query_row(
                "SELECT coalesce(max(stamp),0)+1 FROM source_releases",
                [],
                |r| r.get(0),
            )?);
            let report = json!({"catalog_sha":self.digest,"source":self.meta,"imported_at":stamp as f64/1e6,
                "active":questions.len(),"sheets":self.catalog.counts,"diff":delta,"archive_members":self.sizes,
                "format":count(questions.values().map(|q|q["kind"].as_str().unwrap().to_owned())),
                "scope":count(questions.values().map(|q|q["scope"].as_str().unwrap().to_owned())),
                "media_types":count(questions.values().map(|q|Path::new(q["media"].as_str().unwrap()).extension().and_then(|x|x.to_str()).map(|x|format!(".{}",x.to_lowercase())).unwrap_or_else(||"none".into()))),
                "unique_media":unique.len(),"missing_from_archive":self.missing,
                "scope_issues":questions.iter().filter(|(_,q)|q["issue"]!="").map(|(id,_)|id).collect::<Vec<_>>(),
                "transformations":["Kategorie: tokeny oddzielone przecinkiem, średnikiem lub białym znakiem","ID, punkty: liczby całkowite","Zakres: małe litery, jawna mapa PODSTAWOWY / SPECJALISTYCZNY / Specajlistyczny","Klucz: wielkie litery; T i N wyświetlane jako Tak i Nie","Brak medium: null lub pusty tekst"]});
            tx.execute(
                "INSERT INTO source_releases VALUES(?,?,?,?,?)",
                params![
                    stamp,
                    signature,
                    self.digest,
                    self.meta.to_string(),
                    report.to_string()
                ],
            )?;
            tx.execute("INSERT OR REPLACE INTO catalog_state VALUES(1,?)", [stamp])?;
            report
        };
        tx.execute("UPDATE assets AS a SET (sha256,web_sha256,bytes,original_path,path,details)=(SELECT v.sha256,v.web_sha256,v.bytes,v.original_path,v.path,v.details FROM asset_versions v WHERE v.name=a.name AND v.fingerprint=a.fingerprint),status='ready' WHERE EXISTS (SELECT 1 FROM asset_versions v WHERE v.name=a.name AND v.fingerprint=a.fingerprint) AND EXISTS(SELECT 1 FROM questions q WHERE q.active=1 AND q.media=a.name)",[])?;
        if let Some(archives) = self.meta["archives"].as_array().filter(|a| !a.is_empty()) {
            let digests = archives
                .iter()
                .map(|a| a["sha256"].as_str().context("Missing archive hash"))
                .collect::<Result<Vec<_>>>()?;
            let key = hash_value(&json!([self.digest, digests]))?;
            let now = Utc::now().timestamp();
            tx.execute("INSERT INTO source_material_history VALUES(?,?,?,?,?) ON CONFLICT(signature) DO UPDATE SET latest_seen=excluded.latest_seen,evidence=excluded.evidence", params![key,self.digest,now,now,report["source"].to_string()])?;
        }
        if require_ready {
            let missing:i64=tx.query_row("SELECT count(*) FROM questions q LEFT JOIN assets a ON a.name=q.media WHERE q.active=1 AND q.media!='' AND COALESCE(a.status,'missing')!='ready'",[],|r|r.get(0))?;
            ensure!(missing == 0, "Media are not ready for {missing} questions");
        }
        tx.commit()?;
        write_report(folder, &db)?;
        Ok(report)
    }
}
