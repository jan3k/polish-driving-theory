use crate::files::atomic_write;
mod catalog;
mod download;
mod media;
#[cfg(test)]
mod tests;

use crate::source_check::{self, workbook};
use anyhow::{Context, Result, bail, ensure};
use catalog::Release;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use zip::ZipArchive;

use catalog::write_report;

#[derive(Clone, Debug)]
pub(super) struct Member {
    pub archive: PathBuf,
    pub member: String,
    pub fingerprint: String,
}

fn database(data: &Path) -> Result<Connection> {
    fs::create_dir_all(data)?;
    let db = Connection::open(data.join("prawko.sqlite"))?;
    db.busy_timeout(Duration::from_secs(60))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.execute_batch(include_str!("importer/schema.sql"))?;
    Ok(db)
}

fn lock(path: &Path) -> Result<File> {
    let file = OpenOptions::new().append(true).create(true).open(path)?;
    file.lock()?;
    Ok(file)
}

fn free_space(path: &Path) -> Result<u64> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut usage = MaybeUninit::<libc::statvfs>::uninit();
    let result = unsafe { libc::statvfs(path.as_ptr(), usage.as_mut_ptr()) };
    if result != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let usage = unsafe { usage.assume_init() };
    let bytes = u128::from(usage.f_bavail) * u128::from(usage.f_frsize);
    Ok(u64::try_from(bytes).unwrap_or(u64::MAX))
}

pub(super) fn sha(path: &Path) -> Result<String> {
    let mut input = BufReader::with_capacity(1024 * 1024, File::open(path)?);
    let mut digest = Sha256::new();
    std::io::copy(&mut input, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn hash_value(value: &Value) -> Result<String> {
    let mut canonical = value.clone();
    canonical.sort_all_objects();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&canonical)?)
    ))
}

fn distinct_entries(path: &Path, central: u64, unique: usize) -> Result<()> {
    let mut reader = BufReader::new(File::open(path)?);
    reader.seek(SeekFrom::Start(central))?;
    let mut count = 0usize;
    loop {
        let mut signature = [0u8; 4];
        reader.read_exact(&mut signature)?;
        if signature != *b"PK\x01\x02" {
            break;
        }
        let mut header = [0u8; 42];
        reader.read_exact(&mut header)?;
        let variable = [24, 26, 28]
            .into_iter()
            .map(|pos| u16::from_le_bytes([header[pos], header[pos + 1]]) as i64)
            .sum();
        reader.seek_relative(variable)?;
        count += 1;
    }
    ensure!(
        unique == count,
        "Duplicate path in ZIP archive {}",
        path.display()
    );
    Ok(())
}

fn members(paths: &[PathBuf]) -> Result<(BTreeMap<String, Member>, Vec<usize>)> {
    let mut refs = BTreeMap::new();
    let mut sizes = Vec::new();
    for path in paths {
        let mut file = ZipArchive::new(BufReader::new(File::open(path)?))?;
        distinct_entries(path, file.central_directory_start(), file.len())?;
        let mut count = 0;
        for i in 0..file.len() {
            let entry = file.by_index_raw(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry
                .name()
                .rsplit('/')
                .next()
                .context("Missing archive member name")?;
            ensure!(!name.is_empty(), "Missing archive member name");
            let member = Member {
                archive: path.clone(),
                member: entry.name().to_owned(),
                fingerprint: format!("{:08x}-{}", entry.crc32(), entry.size()),
            };
            ensure!(
                refs.insert(name.to_owned(), member).is_none(),
                "Duplicate media name: {name}"
            );
            count += 1;
        }
        sizes.push(count);
    }
    Ok((refs, sizes))
}

fn archive_state(path: &Path) -> Result<Value> {
    let stat = fs::metadata(path)?;
    let mtime = i64::try_from(stat.modified()?.duration_since(UNIX_EPOCH)?.as_nanos())?;
    Ok(json!([stat.len(), mtime, stat.ino()]))
}

fn verify_archive(path: &Path, data: &Path) -> Result<Value> {
    let cache = data.join("cache");
    fs::create_dir_all(cache.join("checks"))?;
    let evidence = if path.parent() == Some(&cache) {
        download::suffix(path, ".verified.json")
    } else {
        cache.join("checks").join(format!(
            "{:x}.json",
            Sha256::digest(path.as_os_str().as_encoded_bytes())
        ))
    };
    let key = archive_state(path)?;
    if let Ok(bytes) = fs::read(&evidence)
        && let Ok(old) = serde_json::from_slice::<Value>(&bytes)
        && old["local_stat"] == key
        && old["sha256"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        && old["files"].is_u64()
    {
        return Ok(old);
    }
    let digest = sha(path)?;
    let mut archive = ZipArchive::new(BufReader::new(File::open(path)?))?;
    let mut count = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if !entry.is_dir() {
            let size = entry.size();
            let n = std::io::copy(&mut entry, &mut std::io::sink()).with_context(|| {
                format!(
                    "CRC check failed for {} in {}",
                    entry.name(),
                    path.display()
                )
            })?;
            ensure!(n == size, "Truncated archive member {}", entry.name());
            count += 1;
        }
    }
    ensure!(
        archive_state(path)? == key,
        "Archive changed during verification: {}",
        path.display()
    );
    let proof = json!({"sha256":digest,"crc_checked_at":chrono::Utc::now().timestamp_micros() as f64/1e6,"files":count,"local_stat":key});
    atomic_write(&evidence, &serde_json::to_vec_pretty(&proof)?)?;
    Ok(proof)
}

fn stage_release(
    data: &Path,
    xlsx: &Path,
    paths: &[PathBuf],
    mut meta: Value,
    workers: usize,
) -> Result<Value> {
    let data = data.canonicalize()?;
    let paths = paths
        .iter()
        .map(|p| p.canonicalize())
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut archives = Vec::new();
    let mut states = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let proof = verify_archive(p, &data)?;
        states.push(proof["local_stat"].clone());
        let mut item = meta["archives"]
            .get(i)
            .cloned()
            .unwrap_or_else(|| json!({"local":p.file_name().unwrap().to_string_lossy()}));
        for key in ["sha256", "crc_checked_at", "files"] {
            item[key] = proof[key].clone();
        }
        if let Ok(rel) = p.strip_prefix(&data) {
            item["cache_path"] = json!(rel);
        }
        archives.push(item);
    }
    let bytes = fs::read(xlsx)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let key = hash_value(&json!([
        digest,
        archives.iter().map(|a| &a["sha256"]).collect::<Vec<_>>()
    ]))?;
    meta["archives"] = json!(archives);
    let stage = data.join("cache/releases").join(key);
    fs::create_dir_all(&stage)?;
    for name in ["original", "web"] {
        fs::create_dir_all(data.join(name))?;
        let target = Path::new("../../..").join(name);
        let link = stage.join(name);
        if link.is_symlink() && fs::read_link(&link)? != target {
            fs::remove_file(&link)?;
        }
        if !link.try_exists()? {
            symlink(target, &link)?;
        }
        ensure!(
            link.canonicalize()? == data.join(name).canonicalize()?,
            "Unexpected media staging directory"
        );
    }
    let (members, sizes) = members(&paths)?;
    let fingerprints = members
        .iter()
        .map(|(n, m)| (n.clone(), m.fingerprint.clone()))
        .collect::<HashMap<_, _>>();
    let catalog = workbook::read(&bytes, &fingerprints)?;
    let missing = catalog
        .questions
        .values()
        .filter_map(|q| q["media"].as_str())
        .filter(|s| !s.is_empty() && !members.contains_key(*s))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let release = Release {
        catalog: &catalog,
        digest: &digest,
        meta,
        sizes,
        missing: missing.into_iter().collect(),
    };
    let live = database(&data)?;
    release.publish(&stage, &live, false)?;
    ensure!(
        release.missing.is_empty(),
        "Archives are missing {} names; see {}",
        release.missing.len(),
        stage.join("import-report.json").display()
    );
    ensure!(
        free_space(&data)? >= 128 * 1024 * 1024,
        "Insufficient disk space for media preparation"
    );
    let mut stage_db = database(&stage)?;
    let prepared = media::prepare(&stage, &mut stage_db, &members, workers, false);
    write_report(&stage, &stage_db)?;
    prepared?;
    for (path, state) in paths.iter().zip(states) {
        ensure!(
            archive_state(path)? == state,
            "Archive changed during media preparation: {}",
            path.display()
        );
    }
    release.publish(&data, &stage_db, true)
}

fn sync(data: &Path, workers: usize) -> Result<Value> {
    let state = source_check::check(data)?;
    let mut meta = state["catalog"].clone();
    let xlsx = data.join("cache").join(format!(
        "{}.xlsx",
        meta["sha256"].as_str().context("Missing catalog digest")?
    ));
    let mut paths = Vec::new();
    for (i, arch) in state["archives"]
        .as_array()
        .context("Missing archives")?
        .iter()
        .enumerate()
    {
        let mut descriptor = json!({});
        for key in ["url", "etag", "modified", "bytes", "filename"] {
            descriptor[key] = arch[key].clone();
        }
        let mut path = data.join("cache").join(format!("mi{}.zip", i + 1));
        let manifest = download::suffix(&path, ".download.json");
        let matches = if manifest.try_exists()? {
            serde_json::from_slice::<Value>(&fs::read(&manifest)?)?["meta"] == descriptor
        } else {
            !path.try_exists()?
        };
        if !matches {
            let hash = hash_value(&descriptor)?;
            path = data
                .join("cache")
                .join(format!("mi{}-{}.zip", i + 1, &hash[..20]));
        }
        let url = descriptor["url"].as_str().context("Missing archive URL")?;
        download::load(url, &path, workers, false, Some(&descriptor))?;
        if verify_archive(&path, data).is_err() {
            download::load(url, &path, workers, true, Some(&descriptor))?;
            verify_archive(&path, data)?;
        }
        paths.push(path);
    }
    meta["checked_at"] = state["checked_at"].clone();
    meta["archives"] = state["archives"].clone();
    stage_release(data, &xlsx, &paths, meta, workers)
}

pub fn run(data: &Path, args: &[String]) -> Result<()> {
    const USAGE: &str = "prawko import check | report | sync [--workers N] | local CATALOG.xlsx ARCHIVE.zip... [--label LABEL] [--workers N] | media ARCHIVE.zip... [--workers N] [--force] | download URL DEST [--workers N] [--force]";
    let Some((action, args)) = args.split_first() else {
        bail!("{USAGE}");
    };
    if matches!(action.as_str(), "-h" | "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    fs::create_dir_all(data)?;
    let data = data.canonicalize()?;
    let result = match action.as_str() {
        "check" if args.is_empty() => source_check::check(&data)?,
        "report" if args.is_empty() => {
            let db = database(&data)?;
            ensure!(
                db.query_row("SELECT EXISTS(SELECT 1 FROM catalog_state)", [], |r| r
                    .get::<_, bool>(0))?,
                "No published catalog"
            );
            write_report(&data, &db)?;
            let path = data.join("import-report.json");
            let report: Value = serde_json::from_slice(&fs::read(&path)?)?;
            json!({"active":report["active"],"media":report["distinct_media_by_type"],"report":path})
        }
        "local" | "sync" | "media" | "download" => {
            let mut workers = 4usize;
            let mut force = false;
            let mut label = None;
            let mut positional = Vec::new();
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--workers" => {
                        workers = iter.next().context("Missing worker count")?.parse()?
                    }
                    "--label" if action == "local" => {
                        label = Some(iter.next().context("Missing release label")?)
                    }
                    "--force" if matches!(action.as_str(), "media" | "download") => force = true,
                    a if a.starts_with('-') => bail!("Unknown import option: {a}"),
                    _ => positional.push(PathBuf::from(arg)),
                }
            }
            ensure!(
                (1..=32).contains(&workers),
                "Worker count must be between 1 and 32"
            );
            if action == "download" {
                let [url, dest] = &positional[..] else {
                    bail!("{USAGE}");
                };
                let meta = download::load(
                    url.to_str().context("Invalid source URL")?,
                    &std::env::current_dir()?.join(dest),
                    workers,
                    force,
                    None,
                )?;
                println!("{}", serde_json::to_string_pretty(&meta)?);
                return Ok(());
            }
            let _guard = lock(&data.join("import.lock"))?;
            if action == "media" {
                ensure!(!positional.is_empty(), "{USAGE}");
                let (index, _) = members(&positional)?;
                let mut db = database(&data)?;
                let result = media::prepare(&data, &mut db, &index, workers, force);
                write_report(&data, &db)?;
                return result;
            }
            let report = if action == "sync" {
                ensure!(positional.is_empty(), "{USAGE}");
                sync(&data, workers)?
            } else {
                ensure!(positional.len() >= 2, "{USAGE}");
                stage_release(
                    &data,
                    &positional[0],
                    &positional[1..],
                    json!({"local":positional[0].file_name().context("Missing catalog file name")?.to_string_lossy(),"release_label":label}),
                    workers,
                )?
            };
            json!({"active":report["active"],"report":data.join("import-report.json")})
        }
        _ => bail!("{USAGE}"),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
