mod editorial;
mod learning;
mod sessions;

use anyhow::{Context, Result, anyhow, bail, ensure};
use percent_encoding::percent_decode_str;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tiny_http::{Header, Request, Response, ResponseBox, Server, StatusCode};
use url::Url;
use uuid::Uuid;

const MAX_BODY: usize = 48 * 1024 * 1024;
const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

#[derive(Debug)]
struct HttpError(u16, String);
impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.1) }
}
impl std::error::Error for HttpError {}
fn error(status: u16, message: impl Into<String>) -> anyhow::Error {
    HttpError(status, message.into()).into()
}
pub fn not_found(message: impl Into<String>) -> anyhow::Error { error(404, message) }

struct App {
    data: PathBuf,
    web: PathBuf,
    origin: String,
    hosts: Vec<String>,
    admin_digest: [u8; 32],
}

fn database(data: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(data.join("prawko.sqlite"), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_secs(30))?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

fn admin_token(data: &Path) -> Result<String> {
    if let Ok(value) = env::var("PRAWKO_ADMIN_TOKEN") {
        if !value.is_empty() { return Ok(value); }
    }
    let path = data.join(".admin-token");
    if !path.exists() {
        let temp = data.join(format!(".token-{}", Uuid::new_v4()));
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
        let value: [u8; 32] = rand::random();
        let publish = (|| -> Result<()> {
            for b in value { write!(file, "{b:02x}")?; }
            file.sync_all()?;
            match fs::hard_link(&temp, &path) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                other => Ok(other?),
            }
        })();
        fs::remove_file(temp)?;
        publish?;
    }
    let value = fs::read_to_string(path)?;
    ensure!(!value.trim().is_empty(), "Pusty token administratora.");
    Ok(value.trim().to_owned())
}

fn header(name: &'static str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid response header")
}
fn get_header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}
fn json_response(status: u16, value: &Value) -> Result<ResponseBox> {
    Ok(Response::from_data(serde_json::to_vec(value)?)
        .with_status_code(status)
        .with_header(header("Content-Type","application/json; charset=utf-8"))
        .with_header(header("Cache-Control","no-store")).boxed())
}
fn err_response(e: anyhow::Error) -> ResponseBox {
    let status = if let Some(http) = e.downcast_ref::<HttpError>() {
        http.0
    } else if let Some(sql) = e.downcast_ref::<rusqlite::Error>() {
        match sql {
            rusqlite::Error::QueryReturnedNoRows => 404,
            rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::ConstraintViolation => 400,
            _ => 500,
        }
    } else if e.is::<std::io::Error>() { 500 } else { 400 };
    let msg = if status == 500 {
        eprintln!("Błąd serwera: {e:#}");
        "Operacja nie powiodła się. Szczegóły zapisano w logu serwera.".to_owned()
    } else { e.to_string() };
    json_response(status, &json!({"error":msg})).expect("serializing an error message")
}

fn read_post(req: &mut Request) -> Result<Value> {
    if get_header(req,"Content-Type").and_then(|v| v.split(';').next())
        .is_none_or(|v| !v.trim().eq_ignore_ascii_case("application/json")) {
        return Err(error(415, "Wymagany JSON."));
    }
    if req.body_length().is_some_and(|n| n > MAX_BODY) {
        return Err(error(413, "Przekroczono limit rozmiaru danych."));
    }
    let mut bytes = Vec::new();
    req.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BODY { return Err(error(413,"Przekroczono limit rozmiaru danych.")); }
    if bytes.is_empty() { return Ok(json!({})); }
    let val: Value = serde_json::from_slice(&bytes).context("Nieprawidłowy JSON.")?;
    ensure!(val.is_object(), "Oczekiwano obiektu JSON.");
    Ok(val)
}

// Return a start offset and a length. A malformed or unsatisfiable range yields 416.
fn byte_range(raw: &str, size: u64) -> Option<(u64,u64)> {
    let (a,b) = raw.trim().strip_prefix("bytes=")?.split_once('-')?;
    if size == 0 || !a.bytes().chain(b.bytes()).all(|n| n.is_ascii_digit()) { return None; }
    if a.is_empty() {
        let n = b.parse::<u64>().ok()?.min(size);
        return (n != 0).then_some((size-n,n));
    }
    let first = a.parse::<u64>().ok()?;
    let last = if b.is_empty() {size-1} else {b.parse::<u64>().ok()?.min(size-1)};
    if first > last { return None; }
    Some((first,last-first+1))
}

fn safe_path(root: &Path, relative: &Path, public: bool) -> Result<PathBuf> {
    if relative.components().any(|c| match c {
        Component::Normal(name) => public && name.to_string_lossy().starts_with('.'),
        _ => true,
    }) { return Err(not_found("Nieznany zasób.")); }
    let path = root.join(relative).canonicalize().map_err(|_| not_found("Plik jest niedostępny."))?;
    if !path.starts_with(root) || !path.is_file() { return Err(not_found("Plik jest niedostępny.")); }
    Ok(path)
}

fn file_response(path: &Path, req: &Request, media: bool) -> Result<ResponseBox> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut headers = vec![header("Content-Type",mime_guess::from_path(path).first_or_octet_stream().as_ref()),header("Cache-Control","no-cache")];
    let mut status = 200;
    let mut length = size;
    if media {
        headers.push(header("Accept-Ranges","bytes"));
        if let Some(range) = get_header(req, "Range") {
            let Some((first, count)) = byte_range(range, size) else {
                return Ok(Response::empty(416).with_header(header("Content-Range",&format!("bytes */{size}"))).boxed());
            };
            file.seek(SeekFrom::Start(first))?;
            status = 206;
            length = count;
            headers.push(header("Content-Range",&format!("bytes {}-{}/{size}",first,first+count-1)));
        }
    }
    // tiny_http suppresses HEAD bodies and preserves the representation length.
    Ok(Response::new(StatusCode(status),headers,file.take(length),Some(usize::try_from(length)?),None).boxed())
}

fn serve(app: &App, req: &mut Request) -> Result<ResponseBox> {
    let authority = get_header(req,"Host").unwrap_or("");
    let host = Url::parse(&format!("http://{authority}")).ok();
    if authority.contains(['/', '?', '#', '@', '\\']) || !host.as_ref().and_then(Url::host_str).is_some_and(|h| app.hosts.iter().any(|s| s==h)) {
        return Err(error(403,"Nieznany host."));
    }
    let method = req.method().as_str().to_owned();
    if !matches!(method.as_str(), "GET"|"HEAD"|"POST"|"DELETE") {
        return Err(error(405,"Nieobsługiwana metoda."));
    }
    if matches!(method.as_str(),"POST"|"DELETE") {
        if let Some(origin) = get_header(req,"Origin") {
            if origin != app.origin && origin != format!("http://{authority}") && origin != format!("https://{authority}") {
                return Err(error(403,"Niedozwolone pochodzenie żądania."));
            }
        }
    }
    let (raw,query_string) = req.url().split_once('?').unwrap_or((req.url(),""));
    let path = percent_decode_str(raw).decode_utf8()?.into_owned();
    let query: HashMap<String,String> = url::form_urlencoded::parse(query_string.as_bytes()).into_owned().collect();
    if path.starts_with("/api/admin/") {
        let supplied = Sha256::digest(get_header(req,"X-Admin-Token").unwrap_or("").as_bytes());
        if !bool::from(app.admin_digest.ct_eq(supplied.as_slice())) { return Err(error(403,"Wprowadź poprawny token administratora.")); }
    }
    let body = if method == "POST" {read_post(req)?} else {json!({})};
    let method = if method == "HEAD" {"GET"} else {method.as_str()};
    if path.starts_with("/api/") {
        let mut db = database(&app.data)?;
        if path == "/api/health" && method=="GET" {
            let ok: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM questions WHERE active)",[],|r|r.get(0))?;
            return json_response(200,&json!({"ok":ok}));
        }
        if path == "/api/admin/check" && method=="POST" {
            let output = Command::new("python3").args(["-m","importer","--data"]).arg(&app.data).arg("check").output()?;
            if !output.status.success() {
                eprintln!("importer check: {}",String::from_utf8_lossy(&output.stderr));
                return Err(error(500,"Nie udało się sprawdzić źródła katalogu."));
            }
            return json_response(200,&serde_json::from_slice(&output.stdout)?);
        }
        let write = method!="GET" && path!="/api/pool" || path.starts_with("/api/sessions/");
        let tx = db.transaction_with_behavior(if write {TransactionBehavior::Immediate} else {TransactionBehavior::Deferred})?;
        let result = if path=="/api/info" || path.starts_with("/api/admin/") {
            editorial::handle(&tx,&app.data,method,&path,&body,&query)?
        } else {
            learning::handle(&tx,method,&path,&body,&query)?
        };
        tx.commit()?;
        return json_response(200,&result);
    }
    if method!="GET" {return Err(not_found("Nieznana ścieżka."));}
    if let Some(name) = path.strip_prefix("/media/") {
        let db=database(&app.data)?;
        let relative: Option<String> = match query.get("v") {
            Some(v)=>db.query_row("SELECT path FROM asset_versions WHERE name=? AND fingerprint=?",params![name,v],|r|r.get(0)).optional()?,
            None=>db.query_row("SELECT path FROM assets WHERE name=? AND status='ready'",[name],|r|r.get(0)).optional()?,
        };
        let relative=relative.ok_or_else(||not_found("Materiał oczekuje na przygotowanie."))?;
        return file_response(&safe_path(&app.data,Path::new(&relative),false)?,req,true);
    }
    let rel = if path=="/" {"index.html"} else { path.strip_prefix('/').ok_or_else(||not_found("Nieznany zasób."))? };
    file_response(&safe_path(&app.web,Path::new(rel),true)?,req,false)
}

fn main() -> Result<()> {
    let mut host=env::var("PRAWKO_HOST").unwrap_or_else(|_|"127.0.0.1".into());
    let mut port=env::var("PRAWKO_PORT").unwrap_or_else(|_|"8765".into());
    let mut args=env::args().skip(1);
    while let Some(arg)=args.next() {
        match arg.as_str() {
            "--port"=> port=args.next().context("Brak wartości --port")?,
            "--host"=> host=args.next().context("Brak wartości --host")?,
            "--help"|"-h"=> { println!("prawko [--host ADRES] [--port PORT]"); return Ok(()); },
            _=>bail!("Nieznany argument: {arg}"),
        }
    }
    let port:u16=port.parse()?;
    let data=PathBuf::from(env::var_os("PRAWKO_DATA").unwrap_or_else(||"data".into())).canonicalize()?;
    let web=PathBuf::from(env::var_os("PRAWKO_WEB").unwrap_or_else(||"web".into())).canonicalize()?;
    let mut db=database(&data).context("Najpierw zaimportuj katalog zgodnie z instrukcją README.md.")?;
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    editorial::init(&tx)?;
    learning::init(&tx)?;
    tx.commit()?;
    drop(db);
    let digest=Sha256::digest(admin_token(&data)?.as_bytes()).into();
    let origin=env::var("PRAWKO_ORIGIN").unwrap_or_default().trim_end_matches('/').to_owned();
    let mut hosts=vec!["localhost".to_owned(),"127.0.0.1".into(),"[::1]".into()];
    if !origin.is_empty() { hosts.push(Url::parse(&origin)?.host_str().context("Brak hosta w PRAWKO_ORIGIN")?.into()); }
    let app=App {data,web,origin,hosts,admin_digest:digest};
    let server=Arc::new(Server::http((host.as_str(),port)).map_err(|e|anyhow!("{e}"))?);
    println!("Prawko B (Rust) działa pod adresem http://{host}:{port}/");
    std::thread::scope(|scope|{
        for _ in 0..16 {
            let server=Arc::clone(&server);
            let app=&app;
            scope.spawn(move || {
                for mut req in server.incoming_requests() {
                    let mut response=serve(app,&mut req).unwrap_or_else(err_response);
                    response.add_header(header("X-Content-Type-Options","nosniff"));
                    response.add_header(header("Referrer-Policy","same-origin"));
                    response.add_header(header("Content-Security-Policy",CSP));
                    let _=req.respond(response);
                }
            });
        }
    });
    Ok(())
}
