use super::*;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("driving-media-{}", Uuid::new_v4()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn cached_assets_require_both_original_and_served_checksums() -> Result<()> {
    let scratch = Scratch::new()?;
    for folder in ["original", "web"] {
        fs::create_dir(scratch.0.join(folder))?;
    }
    let original = scratch.0.join("original/s.wmv");
    let web = scratch.0.join("web/v.mp4");
    fs::write(&original, b"video source")?;
    fs::write(&web, b"converted")?;
    let mut asset = Asset {
        name: "s.wmv".into(),
        fingerprint: "123-12".into(),
        status: "ready".into(),
        path: "web/v.mp4".into(),
        original: Some("original/s.wmv".into()),
        sha: Some(sha(&original)?),
        web_sha: Some(sha(&web)?),
        size: Some(9),
    };
    assert!(asset.intact(&scratch.0));
    fs::write(&web, b"corrupted")?;
    assert!(!asset.intact(&scratch.0));
    fs::write(&web, b"converted")?;
    fs::write(&original, b"bad original")?;
    assert!(!asset.intact(&scratch.0));
    asset.original = Some("../data/s.wmv".into());
    assert!(!asset.intact(&scratch.0));
    Ok(())
}

#[test]
#[ignore = "requires the locally imported MI media, ffmpeg, and ffprobe"]
fn verifies_original_mi_media_and_browser_copies() -> Result<()> {
    use rusqlite::OpenFlags;
    let data = PathBuf::from(
        std::env::var_os("PRAWKO_MEDIA_FIXTURES")
            .context("set PRAWKO_MEDIA_FIXTURES to the imported data directory")?,
    );
    let db = Connection::open_with_flags(
        format!(
            "file:{}?mode=ro&immutable=1",
            data.join("prawko.sqlite").display()
        ),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let scratch = Scratch::new()?;
    let web = scratch.0.join("web");
    for (name, extension) in [
        ("1A5306.jpg", "jpg"),
        ("Wyprzedzanie9.jpg", "jpg"),
        ("GNI08.jpg.jpg", "png"),
        ("GN.PK.04.jpg.jpg", "png"),
        ("1A1201.wmv", "mp4"),
        ("1026ztV.wmv", "mp4"),
        ("1016ztV.wmv", "mp4"),
        ("GM-W12_457.wmv", "mp4"),
    ] {
        let (raw, expected, details): (String, String, String) = db.query_row(
            "SELECT original_path,sha256,details FROM assets WHERE name=? AND status='ready'",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let source = data.join(raw);
        let (out, hash, checked) = if name.ends_with(".wmv") {
            codec::convert_video(&source, &web)?
        } else {
            photo::convert_image(&source, &web, &expected)?
        };
        let saved: Value = serde_json::from_str(&details)?;
        assert_eq!(out.extension().and_then(|e| e.to_str()), Some(extension));
        assert_eq!(sha(&out)?, hash);
        assert_eq!(checked["frames"], saved["frames"], "{name}");
        if name.ends_with(".wmv") {
            assert!(checked["last_frame_mae"].as_f64().unwrap() <= 8.0);
        }
        eprintln!("{name}: verified {} frames, {extension}", checked["frames"]);
    }
    Ok(())
}

#[test]
#[ignore = "requires ffmpeg and ffprobe on PATH"]
fn prepares_archive_members_concurrently_and_repairs_the_cache() -> Result<()> {
    use std::io::Write;
    let scratch = Scratch::new()?;
    let data = &scratch.0;
    let archive = data.join("photos.zip");
    let mut bmp = vec![0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&58u32.to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&1u32.to_le_bytes());
    bmp[22..26].copy_from_slice(&1u32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    bmp[54..57].copy_from_slice(&[21, 39, 201]);
    let mut writer = zip::ZipWriter::new(File::create(&archive)?);
    let names = ["one.jpg", "duplicate.jpg", "broken.jpg"];
    for name in names {
        writer.start_file(
            format!("photos/{name}"),
            zip::write::SimpleFileOptions::default(),
        )?;
        writer.write_all(if name == "broken.jpg" {
            b"not an image"
        } else {
            &bmp
        })?;
    }
    drop(writer.finish()?);
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let mut members = BTreeMap::new();
    let mut zip = ZipArchive::new(File::open(&archive)?)?;
    for (i, name) in names.iter().enumerate() {
        let path = format!("photos/{name}");
        let entry = zip.by_name(&path)?;
        let fingerprint = format!("{:08x}-{}", entry.crc32(), entry.size());
        db.execute(
            "INSERT INTO assets(name,fingerprint) VALUES(?,?)",
            params![name, fingerprint],
        )?;
        db.execute("INSERT INTO questions(id,rev,text,options,answer,scope,kind,points,media,issue,active) VALUES (?,'rev','test','{}','T','basic','TN',1,?,'',1)",params![i as i64+1,name])?;
        members.insert(
            name.to_string(),
            Member {
                archive: archive.clone(),
                member: path,
                fingerprint,
            },
        );
    }
    assert!(prepare(data, &mut db, &members, 3, false).is_err());
    let state: String = db.query_row(
        "SELECT status FROM assets WHERE name='broken.jpg'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(state, "error");
    let (path,original,hash,original_hash):(String,String,String,String)=db.query_row("SELECT path,original_path,web_sha256,sha256 FROM assets WHERE name='one.jpg' AND status='ready'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    assert!(path.ends_with(".png"));
    db.execute("UPDATE questions SET active=0 WHERE media='broken.jpg'", [])?;
    let served = data.join(path);
    let raw = data.join(original);
    fs::write(&served, vec![0; served.metadata()?.len() as usize])?;
    fs::write(&raw, b"wrong original bytes")?;
    prepare(data, &mut db, &members, 2, false)?;
    assert_eq!(sha(&served)?, hash);
    assert_eq!(sha(&raw)?, original_hash);
    assert_eq!(
        db.query_row("SELECT count(*) FROM asset_versions", [], |r| r
            .get::<_, usize>(0))?,
        2
    );
    prepare(data, &mut db, &members, 2, false)?;
    fs::remove_file(archive)?;
    prepare(data, &mut db, &members, 2, false)?;
    assert!(prepare(data, &mut db, &members, 2, true).is_err());
    Ok(())
}
