use super::{free_space, lock};
use crate::files::atomic_write;
use crate::source_check::{ArchiveOrigin, archive_metadata, fetch_range};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

pub(super) fn suffix(path: &Path, extension: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(extension);
    PathBuf::from(name)
}

fn download_with(
    dest: &Path,
    workers: usize,
    force: bool,
    inspect: impl Fn() -> Result<Value>,
    range: impl Fn(u64, u64, u64, Option<&str>) -> Result<Vec<u8>> + Sync,
) -> Result<Value> {
    let folder = dest.parent().context("Missing archive directory")?;
    fs::create_dir_all(folder)?;
    let _guard = lock(&suffix(dest, ".lock"))?;
    let meta = inspect()?;
    let size = meta["bytes"].as_u64().context("Archive has no length")?;
    ensure!(size > 0, "Archive is empty");
    let manifest = suffix(dest, ".download.json");
    let partial = suffix(dest, ".part");
    let old: Value = if manifest.try_exists()? {
        serde_json::from_slice(&fs::read(&manifest)?)?
    } else {
        Value::Null
    };
    let matching = !force && old["meta"] == meta;
    if matching
        && !partial.try_exists()?
        && dest.try_exists()?
        && dest.metadata()?.len() == size
        && old["complete"].as_bool().unwrap_or(true)
    {
        return Ok(meta);
    }
    let resume = matching && partial.try_exists()? && partial.metadata()?.len() == size;
    let chunk = 16 * 1024 * 1024u64;
    let start = if resume {
        old["start"]
            .as_u64()
            .context("Invalid partial archive offset")?
    } else {
        0
    };
    ensure!(start <= size, "Invalid partial archive offset");
    let done = if resume {
        old["done"]
            .as_array()
            .context("Invalid partial archive range list")?
            .iter()
            .map(|n| n.as_u64().context("Invalid completed range"))
            .collect::<Result<BTreeSet<_>>>()?
    } else {
        BTreeSet::new()
    };
    ensure!(
        done.iter()
            .all(|i| *i >= start && *i < size && (i - start) % chunk == 0),
        "Invalid completed ranges"
    );
    if !resume {
        ensure!(
            free_space(folder)? >= size,
            "Insufficient disk space for archive"
        );
    }
    let save = |done: &BTreeSet<u64>, complete: bool| {
        atomic_write(
            &manifest,
            &serde_json::to_vec(
                &json!({"meta":meta,"done":done,"start":start,"complete":complete}),
            )?,
        )
    };
    save(&done, false)?;
    let out = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!resume)
        .open(&partial)?;
    out.set_len(size)?;
    let pending = Mutex::new(
        (start..size)
            .step_by(chunk as usize)
            .filter(|n| !done.contains(n))
            .collect::<VecDeque<_>>(),
    );
    let done = Mutex::new(done);
    let validator = meta["etag"].as_str().or(meta["modified"].as_str());
    thread::scope(|scope| -> Result<()> {
        let n = workers.min(pending.lock().unwrap().len());
        let mut jobs = Vec::new();
        for _ in 0..n {
            jobs.push(scope.spawn(|| -> Result<()> {
                while let Some(low) = {
                    let mut queue = pending.lock().unwrap();
                    queue.pop_front()
                } {
                    let high = (low + chunk).min(size) - 1;
                    let result = (|| -> Result<()> {
                        let bytes = range(low, high, size, validator)?;
                        ensure!(
                            bytes.len() as u64 == high - low + 1,
                            "Incomplete archive range"
                        );
                        out.write_all_at(&bytes, low)?;
                        out.sync_data()?;
                        let mut done = done.lock().unwrap();
                        done.insert(low);
                        save(&done, false)
                    })();
                    if result.is_err() {
                        pending.lock().unwrap().clear();
                    }
                    result?;
                }
                Ok(())
            }));
        }
        for job in jobs {
            job.join()
                .map_err(|_| anyhow::anyhow!("Archive download worker stopped"))??;
        }
        Ok(())
    })?;
    ensure!(inspect()? == meta, "Archive changed during download");
    fs::rename(&partial, dest)?;
    save(&done.into_inner().unwrap(), true)?;
    Ok(meta)
}

pub(super) fn load(
    url: &str,
    dest: &Path,
    workers: usize,
    force: bool,
    expected: Option<&Value>,
) -> Result<Value> {
    let origin = if expected.is_some() {
        ArchiveOrigin::Ministry
    } else {
        ArchiveOrigin::UserProvided
    };
    download_with(
        dest,
        workers,
        force,
        || {
            let actual = archive_metadata(url, origin)?;
            ensure!(
                expected.is_none_or(|value| *value == actual),
                "Archive changed since the catalog check"
            );
            Ok(actual)
        },
        |low, high, size, validator| {
            let mut retry = 0;
            loop {
                match fetch_range(url, low, high, size, validator, origin) {
                    Ok(data) => return Ok(data),
                    Err(err) if retry >= 4 => return Err(err),
                    Err(_) => {
                        thread::sleep(Duration::from_secs(1 << retry));
                        retry += 1;
                    }
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn downloads_explicit_http_mirrors_with_validated_ranges() -> Result<()> {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let dir = super::super::tests::Temp::new()?;
        let path = dir.0.join("mirror.zip");
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/media.zip", listener.local_addr()?);
        let host = thread::spawn(move || -> Result<()> {
            for verb in ["HEAD", "GET", "HEAD"] {
                let (mut client, _) = listener.accept()?;
                let mut lines = BufReader::new(&client).lines();
                ensure!(
                    lines.next().context("missing request")??.starts_with(verb),
                    "unexpected method"
                );
                let headers = lines
                    .map_while(|line| line.ok().filter(|l| !l.is_empty()))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .to_lowercase();
                if verb == "GET" {
                    ensure!(headers.contains("range: bytes=0-7"), "missing range header");
                    client.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 8\r\nContent-Range: bytes 0-7/8\r\nConnection: close\r\n\r\nnewdata!")?;
                } else {
                    client.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: v1\r\nConnection: close\r\n\r\n")?;
                }
            }
            Ok(())
        });
        load(&url, &path, 1, false, None)?;
        host.join().unwrap()?;
        assert_eq!(fs::read(path)?, b"newdata!");
        assert!(archive_metadata(&url, ArchiveOrigin::Ministry).is_err());
        Ok(())
    }

    #[test]
    fn changing_remote_metadata_preserves_the_previous_archive() -> Result<()> {
        use std::cell::Cell;
        let dir = super::super::tests::Temp::new()?;
        let path = dir.0.join("archive.zip");
        fs::write(&path, b"olddata!")?;
        let checks = Cell::new(0);
        let inspect = || {
            checks.set(checks.get() + 1);
            Ok(json!({"bytes":8,"etag":checks.get().to_string()}))
        };
        let changed = download_with(&path, 1, false, inspect, |_, _, _, _| {
            Ok(b"newdata!".to_vec())
        });
        assert!(changed.is_err());
        assert_eq!(fs::read(path)?, b"olddata!");
        Ok(())
    }

    #[test]
    fn resumes_interrupted_replacements_and_rejects_bad_ranges() -> Result<()> {
        let dir = super::super::tests::Temp::new()?;
        let path = dir.0.join("archive.zip");
        let meta = json!({"url":"https://www.gov.pl/archive.zip","bytes":8,"etag":"v2"});
        fs::write(&path, b"olddata!")?;
        fs::write(suffix(&path, ".part"), [0; 8])?;
        fs::write(
            suffix(&path, ".download.json"),
            json!({"meta":meta,"start":0,"done":[],"complete":false}).to_string(),
        )?;
        let inspect = || Ok(meta.clone());
        assert!(download_with(&path, 1, false, inspect, |_, _, _, _| Ok(vec![0; 7])).is_err());
        assert_eq!(fs::read(&path)?, b"olddata!");
        download_with(&path, 1, false, inspect, |l, h, s, v| {
            assert_eq!((l, h, s, v), (0, 7, 8, Some("v2")));
            Ok(b"newdata!".to_vec())
        })?;
        download_with(&path, 1, false, inspect, |_, _, _, _| {
            panic!("reused archive was downloaded")
        })?;
        fs::write(&path, b"badbytes")?;
        download_with(&path, 1, true, inspect, |_, _, _, _| {
            Ok(b"newdata!".to_vec())
        })?;
        assert_eq!(fs::read(&path)?, b"newdata!");
        Ok(())
    }
}
