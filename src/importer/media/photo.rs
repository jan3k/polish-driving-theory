use super::Temporary;
use super::codec::{decode, ffmpeg, output, probe};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

struct Mpo {
    header: Range<usize>,
    secondary: Vec<Range<usize>>,
    missing: bool,
}

fn mp_index(jpeg: &[u8]) -> Result<Option<Mpo>> {
    if !jpeg.starts_with(b"\xff\xd8") {
        return Ok(None);
    }
    let mut pos = 2;
    while pos + 4 <= jpeg.len() && jpeg[pos] == 255 {
        let marker = jpeg[pos + 1];
        if matches!(marker, 0xda | 0xd9) {
            break;
        }
        let length = u16::from_be_bytes(jpeg[pos + 2..pos + 4].try_into()?) as usize;
        let end = pos + 2 + length;
        ensure!(length >= 2 && end <= jpeg.len(), "invalid JPEG segment");
        if marker == 0xe2 && jpeg[pos + 4..end].starts_with(b"MPF\0") {
            let start = pos + 8;
            let tiff = &jpeg[start..end];
            let little = match tiff.get(..2) {
                Some(b"II") => true,
                Some(b"MM") => false,
                _ => bail!("invalid MPO byte order"),
            };
            let u16_at = |n: usize| -> Result<usize> {
                let bytes = tiff
                    .get(n..n + 2)
                    .context("truncated MPO field")?
                    .try_into()?;
                Ok((if little {
                    u16::from_le_bytes(bytes)
                } else {
                    u16::from_be_bytes(bytes)
                }) as usize)
            };
            let u32_at = |n: usize| -> Result<usize> {
                let bytes = tiff
                    .get(n..n + 4)
                    .context("truncated MPO field")?
                    .try_into()?;
                Ok((if little {
                    u32::from_le_bytes(bytes)
                } else {
                    u32::from_be_bytes(bytes)
                }) as usize)
            };
            let table = u32_at(4)?;
            for i in 0..u16_at(table)? {
                let field = table + 2 + 12 * i;
                ensure!(field + 12 <= tiff.len(), "truncated MPO table");
                if u16_at(field)? != 0xb002 {
                    continue;
                }
                let size = u32_at(field + 4)?;
                let offset = u32_at(field + 8)?;
                ensure!(
                    size >= 16 && size.is_multiple_of(16) && offset + size <= tiff.len(),
                    "invalid MPO image index"
                );
                let mut secondary = Vec::new();
                for n in 1..size / 16 {
                    let entry = offset + 16 * n;
                    let beginning = start + u32_at(entry + 8)?;
                    let range = beginning..beginning + u32_at(entry + 4)?;
                    if jpeg
                        .get(range.clone())
                        .is_none_or(|image| !image.starts_with(b"\xff\xd8"))
                    {
                        return Ok(Some(Mpo {
                            header: pos..end,
                            secondary,
                            missing: true,
                        }));
                    }
                    secondary.push(range);
                }
                return Ok(Some(Mpo {
                    header: pos..end,
                    secondary,
                    missing: false,
                }));
            }
        }
        pos = end;
    }
    Ok(None)
}

fn pixel_digest(image: &Path, format: &str) -> Result<Vec<u8>> {
    output(ffmpeg(image).args([
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
        "-filter_threads",
        "1",
        "-pix_fmt",
        format,
        "-threads",
        "1",
        "-f",
        "hash",
        "-hash",
        "sha256",
        "-",
    ]))
}

pub(super) fn convert_image(
    original: &Path,
    web: &Path,
    digest: &str,
) -> Result<(PathBuf, String, Value)> {
    let data = fs::read(original)?;
    if let Some(index) = mp_index(&data)? {
        if index.missing {
            let temp = Temporary::new(web, "jpg")?;
            let mut f = fs::File::create(&temp.0)?;
            f.write_all(&data[..index.header.start])?;
            f.write_all(&data[index.header.end..])?;
            drop(f);
            let mut source = probe(&temp.0, false)?;
            let (count, _) = decode(&temp.0)?;
            ensure!(
                count == 1 && source["codec_name"] == "mjpeg",
                "invalid primary MPO image"
            );
            source["codec_name"] = json!("MPO");
            let (path, sha) = temp.publish(web, "jpg")?;
            return Ok((
                path,
                sha,
                json!({"source":source,"decoder":"ffmpeg","frames":count,"change":"JPEG bez indeksu MPF; skompresowany obraz główny zachowany","note":"Indeks MPO odsyła poza końcowy bajt pliku MI. Kopia WWW zachowuje zweryfikowany obraz główny, dostępny w źródle."}),
            ));
        }
        for range in &index.secondary {
            let temp = Temporary::new(web, "jpg")?;
            fs::write(&temp.0, &data[range.clone()])?;
            ensure!(decode(&temp.0)?.0 == 1, "invalid secondary MPO image");
        }
        if !index.secondary.is_empty() {
            let source = probe(original, false)?;
            ensure!(
                source["codec_name"] == "mjpeg" && decode(original)?.0 >= 1,
                "invalid MPO source"
            );
            return Ok((
                original.to_owned(),
                digest.to_owned(),
                json!({"source":source,"decoder":"ffmpeg","frames":1+index.secondary.len()}),
            ));
        }
    }
    drop(data);
    let src = probe(original, false)?;
    let (frames, _) = decode(original)?;
    if src["codec_name"] == "mjpeg" {
        return Ok((
            original.to_owned(),
            digest.to_owned(),
            json!({"source":src,"frames":frames,"decoder":"ffmpeg"}),
        ));
    }
    ensure!(
        frames == 1
            && matches!(
                src["codec_name"].as_str(),
                Some("av1" | "webp" | "png" | "bmp")
            ),
        "unsupported image format {} with {frames} frames",
        src["codec_name"]
    );
    let fmt = src["pix_fmt"].as_str().context("missing pixel format")?;
    let format = if ["10", "12", "14", "16", "48", "64"]
        .iter()
        .any(|depth| fmt.contains(depth))
    {
        "rgba64be"
    } else {
        "rgba"
    };
    let temp = Temporary::new(web, "png")?;
    output(
        ffmpeg(original)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-filter_threads",
                "1",
                "-pix_fmt",
                format,
                "-threads",
                "1",
                "-c:v",
                "png",
            ])
            .arg(&temp.0),
    )?;
    let converted = probe(&temp.0, false)?;
    ensure!(
        converted["codec_name"] == "png"
            && converted["width"] == src["width"]
            && converted["height"] == src["height"]
            && decode(&temp.0)?.0 == 1,
        "PNG dimensions or frame count changed"
    );
    ensure!(
        pixel_digest(original, format)? == pixel_digest(&temp.0, format)?,
        "PNG pixels differ from the decoded source"
    );
    let (path, sha) = temp.publish(web, "png")?;
    Ok((
        path,
        sha,
        json!({"source":src,"frames":1,"decoder":"ffmpeg","change":"PNG bez utraty pikseli"}),
    ))
}
