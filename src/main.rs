mod backup;
mod editorial;
mod files;
mod importer;
mod learning;
mod sessions;
mod source_check;

use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, header, request::Parts},
    response::Response,
};
use percent_encoding::percent_decode_str;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::{io::AsyncReadExt, net::TcpListener, task};
use tokio_util::io::ReaderStream;
use url::Url;
use uuid::Uuid;

const MAX_BODY: usize = 48 * 1024 * 1024;
const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

#[derive(Debug)]
struct HttpError(u16, String);
impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for HttpError {}
fn error(status: u16, message: impl Into<String>) -> anyhow::Error {
    HttpError(status, message.into()).into()
}
pub fn not_found(message: impl Into<String>) -> anyhow::Error {
    error(404, message)
}

struct App {
    data: PathBuf,
    web: PathBuf,
    origin: String,
    hosts: Vec<String>,
    admin_digest: [u8; 32],
}

fn database(data: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        data.join("prawko.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    db.busy_timeout(Duration::from_secs(30))?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

fn admin_token(data: &Path) -> Result<String> {
    if let Ok(value) = env::var("PRAWKO_ADMIN_TOKEN") {
        if !value.is_empty() {
            return Ok(value);
        }
    }
    let path = data.join(".admin-token");
    if !path.exists() {
        let temp = data.join(format!(".token-{}", Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let value: [u8; 32] = rand::random();
        let publish = (|| -> Result<()> {
            for b in value {
                write!(file, "{b:02x}")?;
            }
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

fn json_response(status: u16, value: &Value) -> Result<Response> {
    let bytes = serde_json::to_vec(value)?;
    Ok(Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(Body::from(bytes))?)
}

fn err_response(e: anyhow::Error) -> Response {
    let status = if let Some(http) = e.downcast_ref::<HttpError>() {
        http.0
    } else if let Some(sql) = e.downcast_ref::<rusqlite::Error>() {
        match sql {
            rusqlite::Error::QueryReturnedNoRows => 404,
            rusqlite::Error::SqliteFailure(code, _)
                if code.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                400
            }
            _ => 500,
        }
    } else if e.is::<std::io::Error>() {
        500
    } else {
        400
    };
    let msg = if status == 500 {
        eprintln!("Błąd serwera: {e:#}");
        "Operacja nie powiodła się. Szczegóły zapisano w logu serwera.".to_owned()
    } else {
        e.to_string()
    };
    json_response(status, &json!({"error":msg})).expect("serializing an error message")
}

async fn read_post(headers: &HeaderMap, body: Body) -> Result<Bytes> {
    let json_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json_type {
        return Err(error(415, "Wymagany JSON."));
    }
    let too_large = || error(413, "Przekroczono limit rozmiaru danych.");
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|len| len > MAX_BODY as u64)
    {
        return Err(too_large());
    }
    to_bytes(body, MAX_BODY).await.map_err(|err| {
        if std::error::Error::source(&err)
            .is_some_and(|cause| cause.is::<http_body_util::LengthLimitError>())
        {
            too_large()
        } else {
            error(400, "Nie udało się odczytać danych żądania.")
        }
    })
}

fn byte_range(raw: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = raw.trim().strip_prefix("bytes=")?.split_once('-')?;
    if size == 0 || !a.bytes().chain(b.bytes()).all(|n| n.is_ascii_digit()) {
        return None;
    }
    if a.is_empty() {
        let n = b.parse::<u64>().ok()?.min(size);
        return (n != 0).then_some((size - n, n));
    }
    let first = a.parse::<u64>().ok()?;
    let last = if b.is_empty() {
        size - 1
    } else {
        b.parse::<u64>().ok()?.min(size - 1)
    };
    if first > last {
        return None;
    }
    Some((first, last - first + 1))
}

fn safe_path(root: &Path, relative: &Path, public: bool) -> Result<PathBuf> {
    if relative.components().any(|c| match c {
        Component::Normal(name) => public && name.to_string_lossy().starts_with('.'),
        _ => true,
    }) {
        return Err(not_found("Nieznany zasób."));
    }
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|_| not_found("Plik jest niedostępny."))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(not_found("Plik jest niedostępny."));
    }
    Ok(path)
}

fn file_response(path: &Path, parts: &Parts, media: bool) -> Result<Response> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut builder = Response::builder()
        .header(
            header::CONTENT_TYPE,
            mime_guess::from_path(path).first_or_octet_stream().as_ref(),
        )
        .header(header::CACHE_CONTROL, "no-cache");
    let mut length = size;
    if media {
        builder = builder.header(header::ACCEPT_RANGES, "bytes");
        if let Some(range) = parts.headers.get(header::RANGE) {
            let Some((first, count)) = range.to_str().ok().and_then(|r| byte_range(r, size)) else {
                return Ok(Response::builder()
                    .status(416)
                    .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                    .header(header::CONTENT_LENGTH, 0)
                    .body(Body::empty())?);
            };
            file.seek(SeekFrom::Start(first))?;
            length = count;
            builder = builder.status(206).header(
                header::CONTENT_RANGE,
                format!("bytes {first}-{}/{size}", first + count - 1),
            );
        }
    }
    let body = if parts.method == Method::HEAD || length == 0 {
        Body::empty()
    } else {
        let reader = tokio::fs::File::from_std(file).take(length);
        Body::from_stream(ReaderStream::with_capacity(reader, 64 * 1024))
    };
    Ok(builder.header(header::CONTENT_LENGTH, length).body(body)?)
}

async fn serve(app: Arc<App>, req: Request) -> Result<Response> {
    let (parts, stream) = req.into_parts();
    let headers = &parts.headers;
    let authority = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let host = Url::parse(&format!("http://{authority}")).ok();
    if authority.contains(['/', '?', '#', '@', '\\'])
        || !host
            .as_ref()
            .and_then(Url::host_str)
            .is_some_and(|h| app.hosts.iter().any(|s| s == h))
    {
        return Err(error(403, "Nieznany host."));
    }
    let method = parts.method.as_str();
    if !matches!(method, "GET" | "HEAD" | "POST" | "DELETE") {
        return Err(error(405, "Nieobsługiwana metoda."));
    }
    if matches!(method, "POST" | "DELETE") {
        if let Some(origin) = headers.get(header::ORIGIN) {
            let origin = origin
                .to_str()
                .map_err(|_| error(403, "Niedozwolone pochodzenie żądania."))?;
            if origin != app.origin
                && origin != format!("http://{authority}")
                && origin != format!("https://{authority}")
            {
                return Err(error(403, "Niedozwolone pochodzenie żądania."));
            }
        }
    }
    let raw = parts.uri.path();
    let query_string = parts.uri.query().unwrap_or("");
    let path = percent_decode_str(raw).decode_utf8()?.into_owned();
    let query: HashMap<String, String> = url::form_urlencoded::parse(query_string.as_bytes())
        .into_owned()
        .collect();
    if path.starts_with("/api/admin/") {
        let supplied = Sha256::digest(
            headers
                .get("X-Admin-Token")
                .map(HeaderValue::as_bytes)
                .unwrap_or_default(),
        );
        if !bool::from(app.admin_digest.ct_eq(supplied.as_slice())) {
            return Err(error(403, "Wprowadź poprawny token administratora."));
        }
    }
    let bytes = if method == "POST" {
        read_post(headers, stream).await?
    } else {
        Bytes::new()
    };
    task::spawn_blocking(move || dispatch(&app, &parts, &path, &query, bytes))
        .await
        .map_err(|err| {
            eprintln!("Błąd zadania HTTP: {err}");
            error(500, "Błąd wewnętrzny serwera.")
        })?
}

fn dispatch(
    app: &App,
    parts: &Parts,
    path: &str,
    query: &HashMap<String, String>,
    bytes: Bytes,
) -> Result<Response> {
    let body = if bytes.is_empty() {
        json!({})
    } else {
        let value: Value = serde_json::from_slice(&bytes).context("Nieprawidłowy JSON.")?;
        ensure!(value.is_object(), "Oczekiwano obiektu JSON.");
        value
    };
    let method = if parts.method == Method::HEAD {
        "GET"
    } else {
        parts.method.as_str()
    };
    if path.starts_with("/api/") {
        if path == "/api/admin/check" && method == "POST" {
            return json_response(200, &source_check::check(&app.data)?);
        }
        let mut db = database(&app.data)?;
        if path == "/api/health" && method == "GET" {
            let ok: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM questions WHERE active)",
                [],
                |r| r.get(0),
            )?;
            return json_response(200, &json!({"ok":ok}));
        }
        let write = method != "GET" && path != "/api/pool" || path.starts_with("/api/sessions/");
        let tx = db.transaction_with_behavior(if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        let result = if path == "/api/info" || path.starts_with("/api/admin/") {
            editorial::handle(&tx, &app.data, method, path, &body, query)?
        } else {
            learning::handle(&tx, method, path, &body, query)?
        };
        tx.commit()?;
        return json_response(200, &result);
    }
    if method != "GET" {
        return Err(not_found("Nieznana ścieżka."));
    }
    if let Some(name) = path.strip_prefix("/media/") {
        let db = database(&app.data)?;
        let relative: Option<String> = match query.get("v") {
            Some(v) => db
                .query_row(
                    "SELECT path FROM asset_versions WHERE name=? AND fingerprint=?",
                    params![name, v],
                    |r| r.get(0),
                )
                .optional()?,
            None => db
                .query_row(
                    "SELECT path FROM assets WHERE name=? AND status='ready'",
                    [name],
                    |r| r.get(0),
                )
                .optional()?,
        };
        let relative = relative.ok_or_else(|| not_found("Materiał oczekuje na przygotowanie."))?;
        return file_response(
            &safe_path(&app.data, Path::new(&relative), false)?,
            parts,
            true,
        );
    }
    let rel = if path == "/" {
        "index.html"
    } else {
        path.strip_prefix('/')
            .ok_or_else(|| not_found("Nieznany zasób."))?
    };
    file_response(&safe_path(&app.web, Path::new(rel), true)?, parts, false)
}

async fn handler(State(app): State<Arc<App>>, req: Request) -> Response {
    let head = req.method() == Method::HEAD;
    let mut response = serve(app, req).await.unwrap_or_else(err_response);
    if head {
        *response.body_mut() = Body::empty();
    }
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    response
}

#[tokio::main]
async fn main() -> Result<()> {
    let data = PathBuf::from(env::var_os("PRAWKO_DATA").unwrap_or_else(|| "data".into()));
    let arguments: Vec<String> = env::args().skip(1).collect();
    let (data, arguments) = match arguments.as_slice() {
        [option, path, rest @ ..] if option == "--data" => (PathBuf::from(path), rest),
        args => (data, args),
    };
    let server_args = match arguments {
        [] => arguments,
        [command, rest @ ..] => match command.as_str() {
            "serve" => rest,
            "--port" | "--host" => arguments,
            "import" => return importer::run(&data, rest),
            "editorial" | "sources" | "batch" | "check-law" => {
                return editorial::cli(&data, command, rest);
            }
            "backup" if rest == ["--help"] || rest == ["-h"] => {
                println!("Usage: prawko [--data DIR] backup NEW_DIRECTORY");
                return Ok(());
            }
            "backup" => {
                let [target] = rest else {
                    bail!("Usage: prawko [--data DIR] backup NEW_DIRECTORY")
                };
                return backup::run(&data, Path::new(target));
            }
            "--help" | "-h" => {
                println!(
                    "Usage: prawko [--data DIR] <command>

  serve [--host HOST] [--port PORT]
  import <check|sync|local|report|media|download>
  sources [--refresh]
  editorial <resume|report|queue|import|export|watch-sources>
  batch <prepare|draft|report|export>
  check-law
  backup NEW_DIRECTORY

The default command is serve. PRAWKO_DATA defaults to ./data.
Use COMMAND --help for command-specific options."
                );
                return Ok(());
            }
            unknown => bail!("Unknown command: {unknown}. Run prawko --help."),
        },
    };
    let mut host = env::var("PRAWKO_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let mut port = env::var("PRAWKO_PORT").unwrap_or_else(|_| "8765".into());
    let mut args = server_args.iter().cloned();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => port = args.next().context("Brak wartości --port")?,
            "--host" => host = args.next().context("Brak wartości --host")?,
            "--help" | "-h" => {
                println!("Usage: prawko serve [--host HOST] [--port PORT]");
                return Ok(());
            }
            _ => bail!("Nieznany argument: {arg}"),
        }
    }
    let port: u16 = port.parse()?;
    let data = data.canonicalize()?;
    let web =
        PathBuf::from(env::var_os("PRAWKO_WEB").unwrap_or_else(|| "web".into())).canonicalize()?;
    let mut db =
        database(&data).context("Najpierw zaimportuj katalog zgodnie z instrukcją README.md.")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    editorial::init(&tx)?;
    learning::init(&tx)?;
    tx.commit()?;
    drop(db);
    let digest = Sha256::digest(admin_token(&data)?.as_bytes()).into();
    let origin = env::var("PRAWKO_ORIGIN")
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_owned();
    let mut hosts = vec!["localhost".to_owned(), "127.0.0.1".into(), "[::1]".into()];
    if !origin.is_empty() {
        hosts.push(
            Url::parse(&origin)?
                .host_str()
                .context("Brak hosta w PRAWKO_ORIGIN")?
                .into(),
        );
    }
    let app = App {
        data,
        web,
        origin,
        hosts,
        admin_digest: digest,
    };
    let listener = TcpListener::bind((host.as_str(), port)).await?;
    println!("Prawko B (Rust) działa pod adresem http://{host}:{port}/");
    axum::serve(
        listener,
        Router::new().fallback(handler).with_state(Arc::new(app)),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_byte_ranges() {
        assert_eq!(byte_range("bytes=2-8", 5), Some((2, 3)));
        assert_eq!(byte_range("bytes=-2", 5), Some((3, 2)));
        assert_eq!(byte_range("bytes=0-", 5), Some((0, 5)));
        for value in [
            "bytes=6-",
            "bytes=1-0",
            "bytes=-0",
            "items=0-1",
            "bytes=1-2,3-4",
            "bytes=-",
        ] {
            assert_eq!(byte_range(value, 5), None);
        }
    }
}
