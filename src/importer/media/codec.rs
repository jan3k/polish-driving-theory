use super::Temporary;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

fn drain(mut pipe: impl Read) -> std::io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    pipe.read_to_end(&mut buffer)?;
    Ok(buffer)
}

pub(super) fn output(command: &mut Command) -> Result<Vec<u8>> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {name}"))?;
    let stdout = child.stdout.take().context("missing output pipe")?;
    let stderr = child.stderr.take().context("missing diagnostic pipe")?;
    thread::scope(|scope| {
        let out = scope.spawn(|| drain(stdout));
        let err = scope.spawn(|| drain(stderr));
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() > Duration::from_secs(360) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("{name} timed out");
            }
            thread::sleep(Duration::from_millis(15));
        };
        let stdout = out
            .join()
            .map_err(|_| anyhow::anyhow!("reading {name} output failed"))??;
        let stderr = err
            .join()
            .map_err(|_| anyhow::anyhow!("reading {name} diagnostics failed"))??;
        ensure!(
            status.success(),
            "{name} ({status}): {}",
            String::from_utf8_lossy(&stderr[stderr.len().saturating_sub(1200)..])
        );
        Ok(stdout)
    })
}

pub(super) fn ffmpeg(path: &Path) -> Command {
    let mut c = Command::new("ffmpeg");
    c.args([
        "-nostdin", "-y", "-v", "error", "-xerror", "-threads", "1", "-i",
    ])
    .arg(path);
    c
}

fn number(val: &Value) -> Result<f64> {
    let value = match val.as_str() {
        Some(s) => s.parse()?,
        None => val.as_f64().context("missing timestamp")?,
    };
    ensure!(value.is_finite(), "invalid timestamp");
    Ok(value)
}

pub(super) fn probe(path: &Path, time: bool) -> Result<Value> {
    let mut entries = String::from(
        "stream=index,codec_type,codec_name,width,height,sample_aspect_ratio,display_aspect_ratio,pix_fmt,time_base",
    );
    if time {
        entries.push_str(":packet=stream_index,pts_time,duration_time");
    }
    let output = output(
        Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", &entries, "-of", "json"])
            .arg(path),
    )?;
    let raw: Value = serde_json::from_slice(&output)?;
    let streams = raw["streams"].as_array().context("no streams")?;
    let mut stream = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .context("no video stream")?
        .clone();
    ensure!(
        stream["width"].as_u64().unwrap_or(0) > 0 && stream["height"].as_u64().unwrap_or(0) > 0,
        "empty video frame"
    );
    stream["audio_streams"] = json!(
        streams
            .iter()
            .filter(|s| s["codec_type"] == "audio")
            .count()
    );
    if time {
        let (mut first, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in raw["packets"].as_array().context("missing packet index")? {
            if p["stream_index"] != stream["index"] || p["pts_time"].is_null() {
                continue;
            }
            let moment = number(&p["pts_time"])?;
            let duration = if p["duration_time"].is_null() {
                0.0
            } else {
                number(&p["duration_time"])?
            };
            first = first.min(moment);
            end = end.max(moment + duration);
        }
        ensure!(
            first.is_finite() && end >= first,
            "missing presentation timestamps"
        );
        stream["first_pts"] = json!(first);
        stream["last_end"] = json!(end);
        stream["duration"] = json!(end - first);
    }
    Ok(stream)
}

const SAMPLE_BYTES: usize = 32 * 24;
const SAMPLE_ARGS: [&str; 15] = [
    "-map",
    "0:v:0",
    "-vf",
    "scale=32:24:flags=bilinear,format=gray",
    "-filter_threads",
    "1",
    "-fps_mode",
    "passthrough",
    "-threads",
    "1",
    "-c:v",
    "rawvideo",
    "-f",
    "rawvideo",
    "-",
];

fn samples(raw: &[u8]) -> Result<(usize, &[u8])> {
    ensure!(
        raw.len() >= SAMPLE_BYTES && raw.len().is_multiple_of(SAMPLE_BYTES),
        "incomplete decoded frame"
    );
    Ok((raw.len() / SAMPLE_BYTES, &raw[raw.len() - SAMPLE_BYTES..]))
}

pub(super) fn decode(path: &Path) -> Result<(usize, Vec<u8>)> {
    let raw = output(ffmpeg(path).args(SAMPLE_ARGS))?;
    let (frames, last) = samples(&raw)?;
    Ok((frames, last.to_vec()))
}

fn inspect(path: &Path) -> Result<(Value, usize, Vec<u8>)> {
    let mut stream = probe(path, true)?;
    if let Some(native) = std::env::var_os("PRAWKO_APPLE_DECODER") {
        let apple: Value = serde_json::from_slice(&output(
            Command::new(native)
                .arg(path)
                .arg(number(&stream["first_pts"])?.to_string()),
        )?)?;
        ensure!(
            apple["width"] == stream["width"] && apple["height"] == stream["height"],
            "AVFoundation decoded a different frame size"
        );
        ensure!(
            (number(&apple["first_pts"])? - number(&stream["first_pts"])?).abs() <= 0.1
                && (number(&apple["last_end"])? - number(&stream["last_end"])?).abs() <= 0.25,
            "AVFoundation presentation timestamps disagree"
        );
        let last = STANDARD.decode(
            apple["last"]
                .as_str()
                .context("missing AVFoundation frame")?,
        )?;
        ensure!(last.len() == SAMPLE_BYTES, "incomplete AVFoundation sample");
        let frames = apple["frames"]
            .as_u64()
            .context("missing AVFoundation frame count")? as usize;
        stream["decoder"] = json!("AVFoundation");
        stream["leading_cover_frames"] = apple["leading_cover_frames"].clone();
        return Ok((stream, frames, last));
    }
    let (frames, last) = decode(path)?;
    Ok((stream, frames, last))
}

pub(super) fn convert_video(path: &Path, web_dir: &Path) -> Result<(PathBuf, String, Value)> {
    let src = probe(path, true)?;
    ensure!(
        matches!(
            src["codec_name"].as_str(),
            Some("wmv1" | "wmv2" | "wmv3" | "vc1" | "msmpeg4v3" | "msmpeg4")
        ),
        "unsupported source video codec {}",
        src["codec_name"]
    );
    let temp = Temporary::new(web_dir, "mp4")?;
    let encoder: &[&str] = if std::env::var("PRAWKO_VIDEO_ENCODER").as_deref() == Ok("videotoolbox")
    {
        &[
            "-c:v",
            "h264_videotoolbox",
            "-realtime",
            "1",
            "-prio_speed",
            "1",
            "-q:v",
            "75",
            "-profile:v",
            "main",
        ]
    } else {
        &[
            "-threads", "2", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20",
        ]
    };
    let mut c = ffmpeg(path);
    c.args([
        "-map",
        "0:v:0",
        "-map",
        "0:a?",
        "-filter_threads",
        "1",
        "-vf",
        "pad=ceil(iw/2)*2:ceil(ih/2)*2",
        "-fps_mode",
        "passthrough",
        "-enc_time_base",
        src["time_base"]
            .as_str()
            .context("source video has no time base")?,
    ])
    .args(encoder)
    .args([
        "-pix_fmt",
        "yuv420p",
        "-af",
        "aresample=async=1",
        "-threads:a",
        "1",
        "-c:a",
        "aac",
        "-movflags",
        "+faststart",
    ])
    .arg(&temp.0)
    .args(SAMPLE_ARGS);
    let frames = output(&mut c)?;
    let (before, last) = samples(&frames)?;
    let (web, after, final_frame) = inspect(&temp.0)?;
    let mae = last
        .iter()
        .zip(final_frame)
        .map(|(a, b)| a.abs_diff(b) as u64)
        .sum::<u64>() as f64
        / SAMPLE_BYTES as f64;
    ensure!(
        src["audio_streams"] == web["audio_streams"],
        "audio stream count changed"
    );
    ensure!(
        web["codec_name"] == "h264" && after == before && mae <= 8.0,
        "final frame check: {before} → {after}, MAE {mae:.3}"
    );
    for key in ["width", "height"] {
        let source = src[key].as_u64().context("missing source dimensions")?;
        ensure!(
            web[key].as_u64() == Some(source.div_ceil(2) * 2),
            "frame {key} changed"
        );
    }
    ensure!(
        (number(&src["duration"])? - number(&web["duration"])?).abs() <= 0.25,
        "video duration changed"
    );
    let (path, sha) = temp.publish(web_dir, "mp4")?;
    Ok((
        path,
        sha,
        json!({"source":src,"web":web,"encoder":encoder,"frames":before,"last_frame_mae":(mae*1000.).round()/1000.,"decoder":"ffmpeg"}),
    ))
}
