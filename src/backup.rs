use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, backup::Backup};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

fn destination(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if path.exists() {
        return Ok(path.canonicalize()?);
    }
    let ancestor = path
        .ancestors()
        .find(|ancestor| ancestor.exists())
        .context("Invalid backup path")?;
    let suffix = path.strip_prefix(ancestor)?;
    ensure!(
        suffix
            .components()
            .all(|c| matches!(c, Component::Normal(_))),
        "Invalid backup path"
    );
    Ok(ancestor.canonicalize()?.join(suffix))
}

fn copy_sources(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let target = dst.join(item.file_name());
        let kind = item.file_type()?;
        if kind.is_dir() {
            copy_sources(&item.path(), &target)?;
        } else {
            ensure!(
                kind.is_file(),
                "Unexpected entry in source documents: {:?}",
                item.path()
            );
            fs::copy(item.path(), target)?;
        }
    }
    Ok(())
}

pub fn run(data: &Path, target: &Path) -> Result<()> {
    let data = data.canonicalize()?;
    let target = destination(target)?;
    ensure!(
        !target.starts_with(&data),
        "Choose a new backup directory outside the data directory"
    );
    let source =
        Connection::open_with_flags(data.join("prawko.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    fs::create_dir_all(target.parent().context("Missing backup parent directory")?)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&target)
        .context("The backup destination must be a new directory")?;
    let marker = target.join(".incomplete");
    fs::File::create_new(&marker)?;
    let mut snapshot = Connection::open(target.join("prawko.sqlite"))?;
    Backup::new(&source, &mut snapshot)?.run_to_completion(256, Duration::from_millis(10), None)?;
    let journal: String = snapshot.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
    ensure!(
        journal == "delete",
        "Could not finalize the standalone SQLite snapshot"
    );
    let check: String = snapshot.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    ensure!(check == "ok", "SQLite integrity check failed: {check}");
    let mut files = snapshot.prepare(
        "SELECT original_path FROM asset_versions UNION SELECT path FROM asset_versions",
    )?;
    for relative in files.query_map([], |row| row.get::<_, Option<String>>(0))? {
        let Some(name) = relative?.filter(|s| !s.is_empty()) else {
            continue;
        };
        let relative = Path::new(&name);
        ensure!(
            relative
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "Invalid media path: {name}"
        );
        let src = data
            .join(relative)
            .canonicalize()
            .with_context(|| format!("Missing backup media: {name}"))?;
        ensure!(
            src.starts_with(&data) && src.is_file(),
            "Media outside the data directory: {name}"
        );
        let dst = target.join(relative);
        fs::create_dir_all(dst.parent().context("Invalid media directory")?)?;
        fs::copy(src, dst)?;
    }
    if data.join("sources").is_dir() {
        copy_sources(&data.join("sources"), &target.join("sources"))?;
    }
    for name in [
        "source-check.json",
        "import-report.json",
        "editorial-queue.json",
        "law-check.json",
    ] {
        if data.join(name).is_file() {
            fs::copy(data.join(name), target.join(name))?;
        }
    }
    fs::remove_file(marker)?;
    println!("Backup saved to {}", target.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn backup_includes_committed_data_and_marks_incomplete_copies() -> Result<()> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let data = root.join("data");
        fs::create_dir_all(data.join("web"))?;
        let db = Connection::open(data.join("prawko.sqlite"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE asset_versions(original_path TEXT,path TEXT); INSERT INTO asset_versions VALUES (NULL,'web/a');")?;
        fs::write(data.join("web/a"), b"image")?;
        let dest = root.join("backup");
        run(&data, &dest)?;
        assert_eq!(fs::read(dest.join("web/a"))?, b"image");
        let snapshot = Connection::open_with_flags(
            dest.join("prawko.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        assert_eq!(
            snapshot.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))?,
            "delete"
        );
        assert!(!dest.join(".incomplete").exists());
        assert!(run(&data, &dest).is_err());
        assert!(run(&data, &data.join("nested/copy")).is_err());
        fs::remove_file(data.join("web/a"))?;
        assert!(run(&data, &root.join("partial")).is_err());
        assert!(root.join("partial/.incomplete").exists());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
