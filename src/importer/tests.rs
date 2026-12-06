use super::*;
use std::io::{Cursor, Write};
use uuid::Uuid;
use zip::{ZipWriter, write::SimpleFileOptions};

pub(super) struct Temp(pub PathBuf);
impl Temp {
    pub fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("driving-theory-import-{}", Uuid::new_v4()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn zip(entries: Vec<(&str, Vec<u8>)>) -> Result<Vec<u8>> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        out.start_file(name, SimpleFileOptions::default())?;
        out.write_all(&data)?;
    }
    Ok(out.finish()?.into_inner())
}
const HEADERS: [&str; 11] = [
    "Lp",
    "Numer pytania",
    "Pytanie",
    "Kategorie",
    "Media",
    "Odpowiedź A",
    "Odpowiedź B",
    "Odpowiedź C",
    "Poprawna odp",
    "Zakres struktury",
    "Liczba punktów",
];

fn workbook(rows: &[Vec<&str>]) -> Result<Vec<u8>> {
    let mut sheet = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    for (i, row) in std::iter::once(HEADERS.to_vec())
        .chain(rows.iter().cloned())
        .enumerate()
    {
        let n = i + 1;
        sheet.push_str(&format!(r#"<row r="{n}">"#));
        for (c, value) in row.iter().enumerate() {
            let col = (b'A' + c as u8) as char;
            sheet.push_str(&format!(
                r#"<c r="{col}{n}" t="inlineStr"><is><t>{value}</t></is></c>"#
            ));
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");
    zip(vec![
        ("[Content_Types].xml",br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#.to_vec()),
        ("xl/workbook.xml",br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="katalog" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec()),
        ("xl/_rels/workbook.xml.rels",br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec()),
        ("xl/worksheets/sheet1.xml",sheet.into_bytes())])
}
fn row<'a>(id: &'a str, category: &'a str, answer: &'a str, media: &'a str) -> Vec<&'a str> {
    vec![
        "1",
        id,
        "Same text?",
        category,
        media,
        "",
        "",
        "",
        answer,
        "PODSTAWOWY",
        "3",
    ]
}
#[test]
fn stages_exact_categories_revisions_removal_and_restoration() -> Result<()> {
    let dir = Temp::new()?;
    let xlsx = dir.0.join("catalog.xlsx");
    let archive = dir.0.join("archive.zip");
    fs::write(&archive, zip(vec![("a.txt", b"a".to_vec())])?)?;
    let run = |rows: &[Vec<&str>]| -> Result<Value> {
        fs::write(&xlsx, workbook(rows)?)?;
        stage_release(
            &dir.0,
            &xlsx,
            std::slice::from_ref(&archive),
            json!({"local":"catalog.xlsx"}),
            1,
        )
    };
    let rows = vec![
        row("1", "A,B", "T", ""),
        row("2", "B", "N", ""),
        row("3", "B1;B+E", "N", ""),
    ];
    let first = run(&rows)?;
    assert_eq!(first["active"], 2);
    let stamp =
        |sql: &str| -> Result<i64> { Ok(database(&dir.0)?.query_row(sql, [], |r| r.get(0))?) };
    let original = stamp("SELECT stamp FROM catalog_state")?;
    run(&rows)?;
    assert_eq!(stamp("SELECT stamp FROM catalog_state")?, original);
    assert_eq!(stamp("SELECT count(*) FROM source_material_history")?, 1);
    let mut changed = rows.clone();
    changed[0] = row("1", "B", "N", "");
    assert_eq!(run(&changed)?["diff"]["changed"], json!([1]));
    assert_eq!(stamp("SELECT count(*) FROM revisions WHERE id=1")?, 2);
    assert_eq!(run(&[rows[1].clone()])?["diff"]["removed"], json!([1]));
    assert_eq!(run(&rows)?["diff"]["restored"], json!([1]));
    let stable = stamp("SELECT stamp FROM catalog_state")?;
    assert!(run(&[row("1", "B", "T", "missing.jpg")]).is_err());
    assert!(run(&[row("1", "B", "?", "")]).is_err());
    assert_eq!(stamp("SELECT stamp FROM catalog_state")?, stable);
    Ok(())
}

#[test]
fn rejects_archive_name_collisions_and_invalid_crc() -> Result<()> {
    let dir = Temp::new()?;
    let path = dir.0.join("a.zip");
    fs::write(&path, zip(vec![("a/img", vec![1]), ("b/img", vec![2])])?)?;
    assert!(members(std::slice::from_ref(&path)).is_err());
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    out.start_file(
        "stored",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )?;
    out.write_all(b"exactly this payload")?;
    let mut bytes = out.finish()?.into_inner();
    let at = bytes
        .windows(20)
        .position(|w| w == b"exactly this payload")
        .unwrap();
    bytes[at] ^= 1;
    fs::write(&path, bytes)?;
    assert!(verify_archive(&path, &dir.0).is_err());
    Ok(())
}

#[test]
fn legacy_july_catalog_has_identical_question_and_release_hashes() -> Result<()> {
    let folder = Path::new("data/cache");
    let xlsx = folder.join("072026.xlsx");
    let archives = [folder.join("mi1.zip"), folder.join("mi2.zip")];
    if !xlsx.exists() || !archives.iter().all(|p| p.exists()) {
        return Ok(());
    }
    let (index, counts) = members(&archives)?;
    assert_eq!(counts, [2636, 15]);
    let bytes = fs::read(xlsx)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    assert_eq!(
        digest,
        "1d569f59c48c1fb76afd95470b91062d7167305caef4f992a0ef9233dec23300"
    );
    let fps = index.into_iter().map(|(n, m)| (n, m.fingerprint)).collect();
    let book = workbook::read(&bytes, &fps)?;
    assert_eq!(book.questions.len(), 2135);
    assert_eq!(book.counts["W trakcie weryfikacji_B"], 164);
    assert_eq!(book.counts["katalog_empty"], 8);
    let issues = book
        .questions
        .iter()
        .filter(|(_, q)| q["issue"] != "")
        .map(|(id, _)| *id)
        .collect::<Vec<_>>();
    assert_eq!(issues, [3759, 3761, 4600, 7462, 13560, 13684]);
    let signature = hash_value(&json!([
        digest,
        book.revisions().iter().collect::<Vec<_>>()
    ]))?;
    assert_eq!(
        signature,
        "89cf1e882ed4beecd471ae9f554e36cef68eaca67e293561f04dcec405769f8d"
    );
    Ok(())
}

#[test]
fn failed_media_conversion_leaves_the_published_release_intact() -> Result<()> {
    use std::process::Command;
    let Ok(result) = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=16x16",
            "-vframes",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
    else {
        return Ok(());
    };
    ensure!(result.status.success(), "Could not generate test JPEG");
    let dir = Temp::new()?;
    let xlsx = dir.0.join("catalog.xlsx");
    let path = dir.0.join("source.zip");
    fs::write(&xlsx, workbook(&[row("1", "B", "N", "sample.jpg")])?)?;
    fs::write(&path, zip(vec![("folder/sample.jpg", result.stdout)])?)?;
    let run = || {
        stage_release(
            &dir.0,
            &xlsx,
            std::slice::from_ref(&path),
            json!({"local":"catalog.xlsx"}),
            1,
        )
    };
    let read = || -> Result<(i64, String, String)> {
        Ok(database(&dir.0)?.query_row("SELECT stamp,rev,status FROM catalog_state,questions,assets WHERE questions.media=assets.name",[],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?)
    };
    run()?;
    let before = read()?;
    assert_eq!(before.2, "ready");
    fs::write(
        &path,
        zip(vec![("folder/sample.jpg", b"not an image".to_vec())])?,
    )?;
    assert!(run().is_err());
    assert_eq!(read()?, before);
    Ok(())
}
