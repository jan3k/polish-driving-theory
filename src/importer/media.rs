mod codec;
mod photo;
#[cfg(test)]
mod tests;

use super::{Member, sha, write_report};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{sync::mpsc, thread};
use uuid::Uuid;
use zip::ZipArchive;

struct Temporary(PathBuf);

impl Temporary {
    fn new(dir: &Path, extension: &str) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!(".{}.{extension}", Uuid::new_v4()));
        File::create_new(&path)?;
        Ok(Self(path))
    }

    fn publish(self, root: &Path, extension: &str) -> Result<(PathBuf, String)> {
        let digest = sha(&self.0)?;
        let directory = root.join(&digest[..2]);
        fs::create_dir_all(&directory)?;
        let target = directory.join(format!("{digest}.{extension}"));
        fs::rename(&self.0, &target)?;
        Ok((target, digest))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Asset {
    name: String,
    fingerprint: String,
    status: String,
    path: String,
    original: Option<String>,
    sha: Option<String>,
    web_sha: Option<String>,
    size: Option<u64>,
}

fn owned_path(data: &Path, path: &str, roots: &[&str]) -> Option<PathBuf> {
    let mut components = Path::new(path).components();
    let Component::Normal(first) = components.next()? else {
        return None;
    };
    if !roots.iter().any(|r| first == *r) || !components.all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(data.join(path))
}

impl Asset {
    fn intact(&self, data: &Path) -> bool {
        if self.status != "ready" {
            return false;
        }
        let Some(web) = owned_path(data, &self.path, &["web", "original"]) else {
            return false;
        };
        let Some(original) = self
            .original
            .as_deref()
            .and_then(|p| owned_path(data, p, &["original"]))
        else {
            return false;
        };
        let Ok(meta) = web.metadata() else {
            return false;
        };
        if !meta.is_file() || self.size != Some(meta.len()) {
            return false;
        }
        let Ok(hash) = sha(&web) else { return false };
        if self.web_sha.as_deref() != Some(&hash) {
            return false;
        }
        if web == original {
            self.sha.as_deref() == Some(&hash)
        } else {
            self.sha
                .as_deref()
                .is_some_and(|expected| sha(&original).is_ok_and(|hash| hash == expected))
        }
    }
}

struct Verified {
    sha: String,
    web_sha: String,
    size: u64,
    original: String,
    web: String,
    details: Value,
}

fn extract(
    data: &Path,
    asset: &Asset,
    member: &Member,
    archives: &mut HashMap<PathBuf, ZipArchive<File>>,
) -> Result<Verified> {
    let ext = Path::new(&asset.name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    ensure!(
        matches!(ext.as_str(), "jpg" | "jpeg" | "wmv"),
        "unsupported media extension {ext}"
    );
    let archive = match archives.entry(member.archive.clone()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(ZipArchive::new(File::open(&member.archive)?)?)
        }
    };
    let mut input = archive.by_name(&member.member)?;
    ensure!(
        format!("{:08x}-{}", input.crc32(), input.size()) == asset.fingerprint,
        "archive member changed since indexing"
    );
    let original_dir = data.join("original");
    let web_dir = data.join("web");
    let temporary = Temporary::new(&original_dir, &ext)?;
    let size = io::copy(&mut input, &mut File::create(&temporary.0)?)?;
    ensure!(size == input.size(), "incomplete archive member");
    let (original, digest) = temporary.publish(&original_dir, &ext)?;
    let (web, web_digest, mut details) = if ext == "wmv" {
        codec::convert_video(&original, &web_dir)?
    } else {
        photo::convert_image(&original, &web_dir, &digest)?
    };
    details["member"] = json!(member.member);
    Ok(Verified {
        sha: digest,
        web_sha: web_digest,
        size: web.metadata()?.len(),
        original: original
            .strip_prefix(data)?
            .to_str()
            .context("invalid original path")?
            .to_owned(),
        web: web
            .strip_prefix(data)?
            .to_str()
            .context("invalid web path")?
            .to_owned(),
        details,
    })
}

pub(super) fn prepare(
    data: &Path,
    db: &mut Connection,
    members: &BTreeMap<String, Member>,
    workers: usize,
    force: bool,
) -> Result<()> {
    ensure!(
        (1..=32).contains(&workers),
        "expected 1 to 32 media workers"
    );
    let assets = db.prepare("SELECT name,fingerprint,status,path,original_path,sha256,web_sha256,bytes FROM assets WHERE name IN (SELECT media FROM questions WHERE active=1)")?
        .query_map([], |r| Ok(Asset { name:r.get(0)?, fingerprint:r.get(1)?, status:r.get(2)?,path:r.get(3)?,original:r.get(4)?,sha:r.get(5)?,web_sha:r.get(6)?,size:r.get(7)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut queue = Vec::new();
    for asset in assets {
        let member = members
            .get(&asset.name)
            .with_context(|| format!("missing archive member {}", asset.name))?;
        ensure!(
            member.fingerprint == asset.fingerprint,
            "archive fingerprint changed for {}",
            asset.name
        );
        if force || !asset.intact(data) {
            queue.push((asset, member));
        }
    }
    queue.sort_by_key(|(asset, _)| asset.name.to_ascii_lowercase().ends_with(".wmv"));
    let next = AtomicUsize::new(0);
    let mut failures = Vec::new();
    thread::scope(|scope| -> Result<()> {
        let (send, receive) = mpsc::channel();
        for _ in 0..workers.min(queue.len()) {
            let (send, queue, next) = (send.clone(), &queue, &next);
            scope.spawn(move || {
                let mut archives = HashMap::new();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some((asset, member)) = queue.get(index) else {
                        break;
                    };
                    if send
                        .send((index, extract(data, asset, member, &mut archives)))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        drop(send);
        for (n, (index, result)) in receive.into_iter().enumerate() {
            let asset = &queue[index].0;
            match result {
                Ok(v) => {
                    let tx = db.transaction()?;
                    let details = serde_json::to_string(&v.details)?;
                    tx.execute("INSERT OR REPLACE INTO asset_versions(name,fingerprint,sha256,web_sha256,bytes,original_path,path,details) VALUES (?,?,?,?,?,?,?,?)", params![asset.name,asset.fingerprint,v.sha,v.web_sha,v.size,v.original,v.web,details])?;
                    let updated = tx.execute("UPDATE assets SET status='ready',sha256=?,web_sha256=?,bytes=?,original_path=?,path=?,details=? WHERE name=? AND fingerprint=?", params![v.sha,v.web_sha,v.size,v.original,v.web,details,asset.name,asset.fingerprint])?;
                    ensure!(updated == 1, "asset manifest changed during verification");
                    tx.commit()?;
                }
                Err(err) => {
                    eprintln!("{}: {err:#}", asset.name);
                    db.execute(
                        "UPDATE assets SET status='error',details=? WHERE name=? AND fingerprint=?",
                        params![
                            json!({"error":format!("{err:#}")}).to_string(),
                            asset.name,
                            asset.fingerprint
                        ],
                    )?;
                    failures.push(asset.name.clone());
                }
            }
            if (n + 1) % 50 == 0 {
                write_report(data, db)?;
                eprintln!(
                    "Verified {}/{} assets; {} errors",
                    n + 1,
                    queue.len(),
                    failures.len()
                );
            }
        }
        Ok(())
    })?;
    if !failures.is_empty() {
        bail!(
            "{} media verification failures (first: {})",
            failures.len(),
            failures[0]
        );
    }
    Ok(())
}
