pub(crate) mod workbook;

use crate::files::atomic_write;

use anyhow::{Context, Result, bail, ensure};
use chrono::{SecondsFormat, Utc};
use percent_encoding::percent_decode_str;
use regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::Path,
    process::Command,
    sync::LazyLock,
    time::Duration,
};
use url::Url;
#[cfg(test)]
use uuid::Uuid;

const PAGES: [&str; 2] = [
    "https://www.gov.pl/web/infrastruktura/prawo-jazdy",
    "https://www.gov.pl/web/infrastruktura/jak-uzyskac-prawo-jazdy",
];
const MAX_XLSX: usize = 32 * 1024 * 1024;
static PART_TWO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"cz\.?\s*2").unwrap());
static RELEASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(0[1-9]|1[0-2])(20\d\d)\.xlsx$").unwrap());

#[derive(Clone, Copy)]
pub(crate) enum ArchiveOrigin {
    Ministry,
    UserProvided,
}

impl ArchiveOrigin {
    fn check(self, url: &Url) -> Result<()> {
        match self {
            Self::Ministry => approved_url(url),
            Self::UserProvided => {
                ensure!(
                    matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
                    "Expected an HTTP(S) archive URL"
                );
                Ok(())
            }
        }
    }

    fn protocols(self) -> &'static str {
        match self {
            Self::Ministry => "=https",
            Self::UserProvided => "=http,https",
        }
    }
}

fn approved_url(url: &Url) -> Result<()> {
    ensure!(
        url.scheme() == "https"
            && matches!(url.host_str(), Some("gov.pl" | "www.gov.pl"))
            && url.username().is_empty()
            && url.password().is_none()
            && url.port_or_known_default() == Some(443),
        "Nieoczekiwany adres MI: {url}"
    );
    Ok(())
}

struct Response {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}
fn fetch(url: &str, head: bool, max: usize) -> Result<Response> {
    fetch_headers(url, head, max, &[], ArchiveOrigin::Ministry)
}

pub(crate) fn fetch_range(
    url: &str,
    low: u64,
    high: u64,
    total: u64,
    validator: Option<&str>,
    origin: ArchiveOrigin,
) -> Result<Vec<u8>> {
    let count = usize::try_from(high - low + 1)?;
    let mut headers = vec![
        format!("Range: bytes={low}-{high}"),
        "Accept-Encoding: identity".to_owned(),
    ];
    if let Some(value) = validator {
        ensure!(!value.contains(['\n', '\r']), "Invalid archive validator");
        headers.push(format!("If-Range: {value}"));
    }
    fetch_headers(url, false, count, &headers, origin)?.range_body(low, high, total)
}

impl Response {
    fn range_body(self, low: u64, high: u64, total: u64) -> Result<Vec<u8>> {
        ensure!(
            self.status == 206
                && self.headers.get("content-range")
                    == Some(&format!("bytes {low}-{high}/{total}")),
            "Unexpected archive byte range"
        );
        ensure!(
            self.body.len() as u64 == high - low + 1,
            "Incomplete archive byte range"
        );
        Ok(self.body)
    }
}

fn fetch_headers(
    url: &str,
    head: bool,
    max: usize,
    headers: &[String],
    origin: ArchiveOrigin,
) -> Result<Response> {
    let mut address = Url::parse(url)?;
    for _ in 0..6 {
        origin.check(&address)?;
        let mut cmd = Command::new("curl");
        cmd.args([
            "--disable",
            "--silent",
            "--show-error",
            "--include",
            "--suppress-connect-headers",
            "--proto",
            origin.protocols(),
            "--connect-timeout",
            "15",
        ]);
        if headers.is_empty() {
            cmd.args(["--max-time", if head { "30" } else { "45" }]);
        } else {
            cmd.args(["--speed-limit", "1", "--speed-time", "80"]);
        }
        for header in headers {
            cmd.arg("--header").arg(header);
        }
        if head {
            cmd.arg("--head");
        } else {
            cmd.arg("--max-filesize").arg(max.to_string());
        }
        let output = cmd
            .arg(address.as_str())
            .output()
            .context("Nie można uruchomić curl.")?;
        ensure!(
            output.status.success(),
            "Nie udało się pobrać {address}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let mut wire = output.stdout.as_slice();
        loop {
            let end = wire
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .context("Brak poprawnego nagłówka HTTP.")?;
            let first = String::from_utf8_lossy(&wire[..end]);
            let mut lines = first.lines();
            let code = lines
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse::<u16>().ok())
                .context("Brak statusu HTTP.")?;
            let headers: HashMap<_, _> = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
                .collect();
            wire = &wire[end + 4..];
            if (100..200).contains(&code) {
                continue;
            }
            if matches!(code, 301 | 302 | 303 | 307 | 308) {
                address = address.join(
                    headers
                        .get("location")
                        .context("Brak adresu przekierowania MI.")?,
                )?;
                break;
            }
            ensure!(
                (200..300).contains(&code),
                "Serwer MI zwrócił HTTP {code} dla {address}"
            );
            ensure!(wire.len() <= max, "Zbyt duża odpowiedź z serwera MI.");
            return Ok(Response {
                status: code,
                headers,
                body: wire.to_vec(),
            });
        }
    }
    bail!("Zbyt wiele przekierowań na stronie MI.")
}

fn discover(page: &str, markup: &str) -> Result<Value> {
    let doc = Html::parse_document(markup);
    let links = Selector::parse("a[href]").expect("static selector");
    let base = Url::parse(page)?;
    let mut result = json!({});
    for a in doc.select(&links) {
        let text = format!(
            "{}{}",
            a.value().attr("aria-label").unwrap_or(""),
            a.text().collect::<String>()
        );
        let label = text
            .replace('\u{200b}', "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let key = if label.contains("xlsx")
            && (label.contains("katalog") || label.contains("baza pytań"))
        {
            "catalog"
        } else if label.contains("multimedia do pytań") {
            if PART_TWO.is_match(&label) {
                "part2"
            } else {
                "part1"
            }
        } else {
            continue;
        };
        let address = base.join(a.value().attr("href").unwrap())?;
        approved_url(&address)?;
        ensure!(
            result[key].is_null() || result[key].as_str() == Some(address.as_str()),
            "Niejednoznaczne źródło {key} na {page}"
        );
        result[key] = json!(address.as_str());
    }
    ensure!(
        ["catalog", "part1", "part2"]
            .iter()
            .all(|k| result[*k].is_string()),
        "Brak oczekiwanych odsyłaczy na {page}"
    );
    Ok(result)
}

fn filename(disposition: &str) -> Option<String> {
    let mut fallback = None;
    for part in disposition.split(';').skip(1) {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if name.eq_ignore_ascii_case("filename*") {
            let fields: Vec<_> = value.splitn(3, '\'').collect();
            if fields.len() == 3 && fields[0].eq_ignore_ascii_case("utf-8") {
                return percent_decode_str(fields[2])
                    .decode_utf8()
                    .ok()
                    .map(|s| s.into_owned());
            }
        } else if name.eq_ignore_ascii_case("filename") {
            fallback = Some(value.to_owned());
        }
    }
    fallback
}
fn metadata(url: &str) -> Result<Value> {
    archive_metadata(url, ArchiveOrigin::Ministry)
}
pub(crate) fn archive_metadata(url: &str, origin: ArchiveOrigin) -> Result<Value> {
    let h = fetch_headers(url, true, 0, &[], origin)?.headers;
    let size = h
        .get("content-length")
        .context("Brak długości pliku MI.")?
        .parse::<u64>()?;
    Ok(
        json!({"url":url,"bytes":size,"etag":h.get("etag"),"modified":h.get("last-modified"),"filename":h.get("content-disposition").and_then(|v|filename(v))}),
    )
}
fn stamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)
}

#[derive(Default)]
struct Publication {
    sha: Option<String>,
    meta: Value,
    questions: BTreeMap<i64, (String, bool)>,
    assets: HashMap<String, String>,
}
fn publication(data: &Path) -> Result<Publication> {
    let path = data.join("prawko.sqlite");
    if !path.try_exists()? {
        return Ok(Publication::default());
    }
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(30))?;
    let tx = db.transaction()?;
    let has_catalog: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='catalog_state' AND type='table')",
        [],
        |r| r.get(0),
    )?;
    if !has_catalog {
        return Ok(Publication::default());
    }
    let release: Option<(String, String)> = tx
        .query_row(
            "SELECT catalog_sha,meta FROM source_releases JOIN catalog_state USING(stamp)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let mut state = Publication::default();
    if let Some((sha, meta)) = release {
        state.sha = Some(sha);
        state.meta = serde_json::from_str(&meta)?;
    }
    state.questions = tx
        .prepare("SELECT id,rev,active FROM questions")?
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<rusqlite::Result<_>>()?;
    state.assets = tx
        .prepare("SELECT name,fingerprint FROM assets")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    tx.commit()?;
    Ok(state)
}

fn inspect(data: &Path, state: &mut Value) -> Result<()> {
    let mut pages = json!({});
    for page in PAGES {
        let response = fetch(page, false, 8 * 1024 * 1024)?;
        pages[page] = discover(page, std::str::from_utf8(&response.body)?)?;
    }
    state["observed_pages"] = pages.clone();
    let first = &pages[PAGES[0]];
    let second = &pages[PAGES[1]];
    ensure!(
        first["catalog"] == second["catalog"],
        "Strony MI podają odmienne odsyłacze XLSX. Wymagana weryfikacja wydania."
    );
    let url = first["catalog"].as_str().unwrap();
    let mut catalog = metadata(url)?;
    ensure!(
        catalog["bytes"].as_u64().unwrap() <= MAX_XLSX as u64,
        "Nieoczekiwany rozmiar katalogu XLSX"
    );
    let payload = fetch(url, false, MAX_XLSX)?.body;
    ensure!(
        Some(payload.len() as u64) == catalog["bytes"].as_u64(),
        "Nieoczekiwany rozmiar katalogu XLSX"
    );
    let digest = format!("{:x}", Sha256::digest(&payload));
    let path = data.join("cache").join(format!("{digest}.xlsx"));
    match fs::read(&path) {
        Ok(bytes) if bytes == payload => {}
        Ok(_) => atomic_write(&path, &payload)?,
        Err(e) if e.kind() == ErrorKind::NotFound => atomic_write(&path, &payload)?,
        Err(e) => return Err(e.into()),
    }
    catalog["release_label"] = json!(
        catalog["filename"]
            .as_str()
            .and_then(|name| RELEASE.captures(name))
            .map(|m| format!("{}/{}", &m[1], &m[2]))
    );
    let published = publication(data)?;
    catalog["changed"] = json!(published.sha.as_deref() != Some(&digest));
    catalog["sha256"] = json!(digest);
    let incoming = workbook::read(&payload, &published.assets)?.revisions();
    let diff = workbook::differences(&published.questions, &incoming);
    let mut archives = Vec::new();
    let mut alternatives = Vec::new();
    for (i, key) in ["part1", "part2"].into_iter().enumerate() {
        let mut meta = metadata(first[key].as_str().unwrap())?;
        let previous = &published.meta["archives"][i];
        meta["changed"] = json!(
            ["url", "bytes", "etag", "modified"]
                .iter()
                .any(|k| meta[*k] != previous[*k])
        );
        archives.push(meta);
        if first[key] != second[key] {
            let url = second[key].as_str().unwrap();
            let mut detail =
                metadata(url).unwrap_or_else(|e| json!({"url":url,"error":e.to_string()}));
            detail["page"] = json!(PAGES[1]);
            detail["kind"] = json!(key);
            alternatives.push(detail);
        }
    }
    state["catalog"] = catalog;
    state["archives"] = json!(archives);
    state["alternative_archives"] = json!(alternatives);
    state["diff"] = diff;
    state["pages"] = pages;
    state["checked_at"] = json!(stamp());
    Ok(())
}

pub fn check(data: &Path) -> Result<Value> {
    check_with(data, inspect)
}

fn check_with(data: &Path, inspect: impl FnOnce(&Path, &mut Value) -> Result<()>) -> Result<Value> {
    fs::create_dir_all(data.join("cache"))?;
    let lock = OpenOptions::new()
        .append(true)
        .create(true)
        .open(data.join("source-check.lock"))?;
    lock.lock()?;
    let path = data.join("source-check.json");
    let mut state: Value = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == ErrorKind::NotFound => json!({"checked_at":null}),
        Err(e) => return Err(e.into()),
    };
    ensure!(state.is_object(), "Nieprawidłowy stan kontroli katalogu.");
    state["attempted_at"] = json!(stamp());
    state["error"] = Value::Null;
    let result = inspect(data, &mut state);
    if let Err(e) = &result {
        state["error"] = json!(format!("{e:#}"));
    }
    atomic_write(&path, &serde_json::to_vec_pretty(&state)?)?;
    result?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_official_links_and_requires_one_distinct_file_per_kind() {
        let markup = r#"<a href="/cat" aria-label="Katalog pytań">072026.<span>xlsx</span></a>
            <a href="/one">Multi&#8203;media do pytań</a>
            <a href="/two"><span>Multimedia do pytań cz.</span> 2</a>"#;
        let page = PAGES[0];
        let links = discover(page, markup).unwrap();
        assert_eq!(links["part2"], "https://www.gov.pl/two");
        assert!(discover(page, &markup.replace("/cat", "https://example.com/cat")).is_err());
        assert!(discover(page, &format!("{markup}<a href='/other'>Katalog xlsx</a>")).is_err());
        assert!(discover(page, &markup.replace("cz.", "")).is_err());
    }

    #[test]
    fn rejects_complete_shifted_and_truncated_range_responses() -> Result<()> {
        let response = |status, range: &str, body: &[u8]| Response {
            status,
            headers: HashMap::from([("content-range".to_owned(), range.to_owned())]),
            body: body.to_vec(),
        };
        assert!(
            response(200, "bytes 0-3/8", b"abcd")
                .range_body(0, 3, 8)
                .is_err()
        );
        assert!(
            response(206, "bytes 1-4/8", b"abcd")
                .range_body(0, 3, 8)
                .is_err()
        );
        assert!(
            response(206, "bytes 0-3/8", b"abc")
                .range_body(0, 3, 8)
                .is_err()
        );
        assert_eq!(
            response(206, "bytes 0-3/8", b"abcd").range_body(0, 3, 8)?,
            b"abcd"
        );
        Ok(())
    }

    #[test]
    fn precreated_database_has_no_published_release() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("driving-theory-fresh-db-{}", Uuid::new_v4()));
        fs::create_dir(&dir)?;
        let db = Connection::open(dir.join("prawko.sqlite"))?;
        db.execute_batch("CREATE TABLE study_setting(k TEXT PRIMARY KEY, v TEXT)")?;
        drop(db);
        let state = publication(&dir)?;
        fs::remove_dir_all(dir)?;
        assert!(state.sha.is_none() && state.questions.is_empty() && state.assets.is_empty());
        Ok(())
    }

    #[test]
    fn attachment_filename_resolves_extended_utf8() {
        let header = "attachment; filename=catalog.xlsx; filename*=UTF-8''Katalog%20pyta%C5%84%20072026.xlsx";
        assert_eq!(
            filename(header).as_deref(),
            Some("Katalog pytań 072026.xlsx")
        );
    }

    #[test]
    fn check_failure_preserves_last_successful_publication() {
        let dir = std::env::temp_dir().join(format!("prawko-check-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("source-check.json");
        fs::write(&path, br#"{"checked_at":"2026-07-01","archives":[1,2]}"#).unwrap();
        let result = check_with(&dir, |_, state| {
            state["observed_pages"] = json!({"page":"test"});
            bail!("Błąd pobierania pliku")
        });
        assert!(result.is_err());
        let persisted: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(persisted["checked_at"], "2026-07-01");
        assert_eq!(persisted["archives"], json!([1, 2]));
        assert_eq!(persisted["error"], "Błąd pobierania pliku");
        assert_eq!(persisted["observed_pages"]["page"], "test");
        assert!(persisted["attempted_at"].is_string());
    }
}
