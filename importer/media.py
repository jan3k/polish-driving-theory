"""CRC, decode, transcode and retain immutable source files for all referenced media."""

import concurrent.futures
import json
import os
import shutil
import subprocess
import tempfile
import zipfile
from contextlib import ExitStack
from pathlib import Path

from .catalog import database, js, members, sha, write_report


def command(args, binary=False):
    p = subprocess.run(args, check=False, capture_output=True, timeout=360)
    if p.returncode:
        raise ValueError(
            f"{Path(str(args[0])).name}: " + p.stderr.decode(errors="replace")[-1200:]
        )
    return p.stdout if binary else p.stdout.decode()


def info(path, packets=False):
    fields = "stream=index,codec_type,codec_name,width,height,sample_aspect_ratio,display_aspect_ratio"
    if packets:
        fields += ":packet=stream_index,pts_time,duration_time"
    result = json.loads(
        command(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                fields,
                "-of",
                "json",
                str(path),
            ]
        )
    )
    streams = result["streams"]
    stream = next(item for item in streams if item["codec_type"] == "video")
    stream["audio_streams"] = sum(item["codec_type"] == "audio" for item in streams)
    if packets:
        video_packets = [
            pkt
            for pkt in result["packets"]
            if pkt.get("stream_index") == stream["index"] and "pts_time" in pkt
        ]
        start = min(float(p["pts_time"]) for p in video_packets)
        end = max(
            float(p["pts_time"]) + float(p.get("duration_time") or 0)
            for p in video_packets
        )
        stream.update(first_pts=start, last_end=end, duration=end - start)
    return stream


def decoded(path):
    frame_bytes = 32 * 24
    raw = command(
        [
            "ffmpeg",
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-threads",
            "1",
            "-i",
            str(path),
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
            "-f",
            "rawvideo",
            "-",
        ],
        True,
    )
    if len(raw) < frame_bytes or len(raw) % frame_bytes:
        raise ValueError("Niepełna końcowa klatka")
    return len(raw) // frame_bytes, raw[-frame_bytes:]


def video_packets(path):
    try:
        import av
    except ImportError:
        return info(path, True)
    with av.open(str(path), options={"threads": "1"}) as container:
        stream = container.streams.video[0]
        codec = stream.codec_context
        start = end = None
        for packet in container.demux(stream):
            if packet.pts is None:
                continue
            moment = float(packet.pts * packet.time_base)
            last = moment + float((packet.duration or 0) * packet.time_base)
            start = moment if start is None else min(start, moment)
            end = last if end is None else max(end, last)
        if start is None:
            raise ValueError("Brak znaczników czasu źródła")
        return {
            "width": codec.width,
            "height": codec.height,
            "codec_name": codec.name,
            "audio_streams": len(container.streams.audio),
            "first_pts": start,
            "last_end": end,
            "duration": end - start,
        }


def inspect_video(path):
    native = os.environ.get("PRAWKO_APPLE_DECODER")
    if native and Path(path).suffix == ".mp4":
        import base64

        stream = video_packets(path)
        apple = json.loads(command([native, str(path), str(stream["first_pts"])]))
        if (apple["width"], apple["height"]) != (stream["width"], stream["height"]):
            raise ValueError("AVFoundation dekoduje inne wymiary niż zapisane w MP4")
        if (
            abs(apple["first_pts"] - stream["first_pts"]) > 0.1
            or abs(apple["last_end"] - stream["last_end"]) > 0.25
        ):
            raise ValueError("Niezgodny czas prezentacji w odtwarzaczu Apple")
        stream.update(
            decoder="AVFoundation", leading_cover_frames=apple["leading_cover_frames"]
        )
        last = base64.b64decode(apple["last"], validate=True)
        if len(last) != 32 * 24:
            raise ValueError("Niepełny obraz kontrolny Apple")
        return stream, apple["frames"], last
    try:
        import av
    except ImportError:
        stream = info(path, True)
        count, last = decoded(path)
        return stream, count, last
    accel = {}
    if (
        Path(path).suffix == ".mp4"
        and os.environ.get("PRAWKO_VIDEO_ENCODER") == "videotoolbox"
    ):
        from av.codec.hwaccel import HWAccel

        accel["hwaccel"] = HWAccel(
            "videotoolbox", allow_software_fallback=True, is_hw_owned=True
        )
    with av.open(str(path), options={"threads": "1"}, **accel) as container:
        video = container.streams.video[0]
        codec = video.codec_context
        codec.thread_count = 1
        codec.options = {"err_detect": "explode"}
        first = end = None
        count = 0
        frame = None
        for frame in container.decode(video):
            if frame.is_corrupt or frame.pts is None:
                raise ValueError("Uszkodzona klatka lub brak czasu prezentacji")
            moment = float(frame.pts * frame.time_base)
            if first is None:
                first = moment
            end = moment + float((frame.duration or 0) * frame.time_base)
            count += 1
        if not count:
            raise ValueError("Brak klatek obrazu")
        gray = frame.reformat(width=32, height=24, format="gray", threads=1).planes[0]
        pixels = bytes(gray)
        last = b"".join(
            pixels[i * gray.line_size : i * gray.line_size + 32] for i in range(24)
        )
        stream = {
            "width": codec.width,
            "height": codec.height,
            "codec_name": codec.name,
            "audio_streams": len(container.streams.audio),
            "first_pts": first,
            "last_end": end,
            "duration": end - first,
        }
        return stream, count, last


def relative(folder, path):
    return str(path.relative_to(folder))


def publish_web(folder, temporary, suffix):
    """Content address derivatives so a prepared update never edits the live file."""
    digest = sha(temporary)
    directory = folder / "web" / digest[:2]
    directory.mkdir(parents=True, exist_ok=True)
    target = directory / (digest + suffix)
    Path(temporary).replace(target)
    return target


def has_missing_mpo_image(data, tiff_start, segment_end):
    import struct

    endian = {"II": "<", "MM": ">"}.get(
        data[tiff_start : tiff_start + 2].decode("ascii", errors="ignore")
    )
    if not endian or tiff_start + 8 > segment_end:
        raise ValueError("Nieprawidłowy nagłówek MPO")

    def word(offset):
        return struct.unpack_from(endian + "H", data, offset)[0]

    def long(offset):
        return struct.unpack_from(endian + "I", data, offset)[0]

    table = tiff_start + long(tiff_start + 4)
    if table + 2 > segment_end:
        raise ValueError("Nieprawidłowe przesunięcie nagłówka MPO")
    for i in range(word(table)):
        entry = table + 2 + 12 * i
        if entry + 12 > segment_end:
            raise ValueError("Ucięta tabela MPO")
        if word(entry) != 0xB002:
            continue
        size = long(entry + 4)
        entries = tiff_start + long(entry + 8)
        if size % 16 or entries + size > segment_end:
            raise ValueError("Niepełny indeks obrazów MPO")
        for n in range(1, size // 16):
            ref = entries + 16 * n
            start = tiff_start + long(ref + 8)
            if (
                start + long(ref + 4) > len(data)
                or data[start : start + 2] != b"\xff\xd8"
            ):
                return True
    return False


def primary_jpeg(folder, original):
    # Some cameras emit an MPF index although the auxiliary image was removed by
    # the publisher. Strip only that APP2 segment from the browser copy. Keep
    # the EXIF, quantization tables and the entire compressed primary image.
    data = original.read_bytes()
    if not data.startswith(b"\xff\xd8"):
        return None
    pos = 2
    while pos + 4 < len(data) and data[pos] == 255:
        marker = data[pos + 1]
        if marker in (0xDA, 0xD9):
            break
        length = int.from_bytes(data[pos + 2 : pos + 4], "big")
        if length < 2 or pos + 2 + length > len(data):
            break
        if marker == 0xE2 and data[pos + 4 : pos + 8] == b"MPF\0":
            if not has_missing_mpo_image(data, pos + 8, pos + 2 + length):
                return None
            with tempfile.NamedTemporaryFile(
                suffix=".jpg", dir=original.parent, delete=False
            ) as f:
                f.write(data[:pos])
                f.write(data[pos + 2 + length :])
                tmp = Path(f.name)
            try:
                stream = info(tmp)
                frames, _ = decoded(tmp)
                if frames != 1 or stream["codec_name"] != "mjpeg":
                    raise ValueError(
                        "Nie udało się potwierdzić obrazu głównego JPEG/MPO"
                    )
                return publish_web(folder, tmp, ".jpg"), {
                    "source": dict(stream, codec_name="MPO"),
                    "decoder": "ffmpeg",
                    "frames": frames,
                    "change": "JPEG bez indeksu MPF; skompresowany obraz główny zachowany",
                    "note": "Indeks MPO odsyła poza końcowy bajt pliku MI. Kopia WWW zachowuje zweryfikowany obraz główny, dostępny w źródle.",
                }
            finally:
                tmp.unlink(missing_ok=True)
        pos += 2 + length
    return None


def lossless_png(folder, digest, image, details):
    from PIL import Image

    directory = folder / "web" / digest[:2]
    directory.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(suffix=".png", dir=directory, delete=False) as f:
        tmp = Path(f.name)
    try:
        image.save(tmp, "PNG")
        with Image.open(tmp) as result:
            if (
                result.size != image.size
                or result.mode != image.mode
                or result.tobytes() != image.tobytes()
            ):
                raise ValueError("Zmiana pikseli po konwersji do PNG")
        return publish_web(folder, tmp, ".png"), dict(
            details, change="PNG bez utraty pikseli"
        )
    finally:
        tmp.unlink(missing_ok=True)


def convert(folder, name, original, digest):
    ext = Path(name).suffix.lower()
    if ext in (".jpg", ".jpeg"):
        primary = primary_jpeg(folder, original)
        if primary:
            return primary
        try:
            from PIL import Image
        except ImportError:
            pass
        else:
            with Image.open(original) as image:
                codec = image.format
                image.verify()
            with Image.open(original) as image:
                image.load()
                dimensions = {
                    "codec_name": codec,
                    "width": image.width,
                    "height": image.height,
                }
                details = {
                    "source": dimensions,
                    "frames": getattr(image, "n_frames", 1),
                    "decoder": "Pillow",
                }
                if codec in ("JPEG", "MPO"):
                    for frame_no in range(1, details["frames"]):
                        image.seek(frame_no)
                        image.load()
                    return original, details
                if (
                    codec not in ("AVIF", "WEBP", "PNG", "BMP")
                    or details["frames"] != 1
                ):
                    raise ValueError(f"Nieobsługiwany format obrazu {codec}")
                return lossless_png(folder, digest, image, details)
    if ext in (".jpg", ".jpeg"):
        src = info(original)
        pre_frames, _ = decoded(original)
        if src["codec_name"] == "mjpeg" and pre_frames >= 1:
            return original, {"source": src, "frames": pre_frames, "decoder": "ffmpeg"}
        if src["codec_name"] not in ("av1", "webp", "png", "bmp") or pre_frames != 1:
            raise ValueError("Niezgodny typ obrazu")
        directory = folder / "web" / digest[:2]
        directory.mkdir(parents=True, exist_ok=True)
        dst = directory / (digest + ".png")
        with tempfile.NamedTemporaryFile(
            suffix=".png", dir=directory, delete=False
        ) as handle:
            tmp = Path(handle.name)
        try:
            command(
                [
                    "ffmpeg",
                    "-nostdin",
                    "-v",
                    "error",
                    "-y",
                    "-i",
                    str(original),
                    "-frames:v",
                    "1",
                    str(tmp),
                ]
            )
            result = info(tmp)
            count, _ = decoded(tmp)
            if (src["width"], src["height"], 1) != (
                result["width"],
                result["height"],
                count,
            ):
                raise ValueError("Niezgodne wymiary kopii PNG")
            dst = publish_web(folder, tmp, ".png")
        finally:
            tmp.unlink(missing_ok=True)
        return dst, {"source": src, "frames": 1, "decoder": "ffmpeg", "change": "PNG"}
    if ext != ".wmv":
        raise ValueError("Nieobsługiwany format " + ext)
    src = video_packets(original)
    if src["codec_name"] not in ("wmv1", "wmv2", "wmv3", "vc1", "msmpeg4v3", "msmpeg4"):
        raise ValueError("Nieznany kodek źródłowy " + src["codec_name"])
    outdir = folder / "web" / digest[:2]
    outdir.mkdir(parents=True, exist_ok=True)
    handle, tmp = tempfile.mkstemp(suffix=".mp4", dir=outdir)
    os.close(handle)
    tmp = Path(tmp)
    try:
        # Even dimensions are obtained by padding at most one row/column without cropping.
        encoder = [
            "-threads",
            "2",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "20",
        ]
        if os.environ.get("PRAWKO_VIDEO_ENCODER") == "videotoolbox":
            encoder = [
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
        source_frames = command(
            [
                "ffmpeg",
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-xerror",
                "-threads",
                "1",
                "-i",
                str(original),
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
                "demux",
                *encoder,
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
                str(tmp),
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
                "-f",
                "rawvideo",
                "-",
            ],
            True,
        )
        frame_bytes = 32 * 24
        if not source_frames or len(source_frames) % frame_bytes:
            raise ValueError("Niepełny zapis klatek oryginału przy konwersji")
        pre_frames = len(source_frames) // frame_bytes
        pre_end = source_frames[-frame_bytes:]
        web, post_frames, post_end = inspect_video(tmp)
        if web.get("audio_streams") != src.get("audio_streams"):
            raise ValueError("Niezgodna liczba ścieżek dźwiękowych")
        mad = sum(abs(a - b) for a, b in zip(pre_end, post_end)) / len(pre_end)
        if web["codec_name"] != "h264" or post_frames != pre_frames or mad > 8:
            raise ValueError(
                f"Kontrola końcowej klatki: {pre_frames} → {post_frames}, MAE={mad:.2f}"
            )
        if (
            web["width"] != (src["width"] + 1) // 2 * 2
            or web["height"] != (src["height"] + 1) // 2 * 2
        ):
            raise ValueError("Niezgodny kadr")
        if abs(web["duration"] - src["duration"]) > 0.25:
            raise ValueError(
                f"Niezgodny czas materiału: {src['duration']} → {web['duration']}"
            )
        destination = publish_web(folder, tmp, ".mp4")
        return destination, {
            "source": src,
            "web": web,
            "encoder": encoder,
            "frames": pre_frames,
            "last_frame_mae": round(mad, 3),
            "decoder": "ffmpeg",
        }
    finally:
        tmp.unlink(missing_ok=True)


def process(folder, name, entry, archive):
    tmpdir = folder / "staging"
    tmpdir.mkdir(parents=True, exist_ok=True)
    ext = Path(name).suffix.lower()
    handle, temp = tempfile.mkstemp(suffix=ext, dir=tmpdir)
    tmp = Path(temp)
    try:
        with os.fdopen(handle, "wb") as output, archive.open(entry["member"]) as stream:
            shutil.copyfileobj(stream, output, length=1024**2)
        digest = sha(tmp)
        origdir = folder / "original" / digest[:2]
        origdir.mkdir(parents=True, exist_ok=True)
        original = origdir / (digest + ext)
        tmp.replace(original)
        web, details = convert(folder, name, original, digest)
        details.update(member=entry["member"])
        return (
            name,
            entry["fingerprint"],
            digest,
            digest if web == original else sha(web),
            web.stat().st_size,
            relative(folder, original),
            relative(folder, web),
            js(details),
        )
    finally:
        tmp.unlink(missing_ok=True)


def intact_copy(folder, row):
    if not row["path"] or not row["original_path"]:
        return False
    web = folder / row["path"]
    original = folder / row["original_path"]
    if (
        not web.is_file()
        or not original.is_file()
        or web.stat().st_size != row["bytes"]
    ):
        return False
    web_digest = sha(web)
    original_digest = web_digest if original == web else sha(original)
    return web_digest == row["web_sha256"] and original_digest == row["sha256"]


def prepare_media(folder, zips, workers=4, force=False, names=None):
    folder = Path(folder)
    idx, _ = members(zips)
    db = database(folder)
    try:
        active = db.execute(
            """SELECT * FROM assets WHERE name IN (SELECT media FROM questions WHERE active=1)"""
        ).fetchall()
        required = {
            row["name"] for row in active if names is None or row["name"] in names
        }
        absent = required - idx.keys()
        if absent:
            raise ValueError(
                f"Archiwa nie zawierają {len(absent)} wymaganych nazw. Przekaż komplet ZIP."
            )
        queue = []
        for row in active:
            name = row["name"]
            if name not in idx or (names is not None and name not in names):
                continue
            if row["fingerprint"] != idx[name]["fingerprint"]:
                raise ValueError(
                    "Zaimportuj najpierw manifest(y) archiwów dla bieżącego katalogu."
                )
            if not force and row["status"] == "ready":
                if intact_copy(folder, row):
                    continue
                with db:
                    db.execute(
                        "UPDATE assets SET status='error',details=? WHERE name=?",
                        (
                            js(
                                {
                                    "error": "Plik cache nie jest zgodny z zapamiętaną sumą"
                                }
                            ),
                            name,
                        ),
                    )
            queue.append(name)
        queue.sort(key=lambda name: name.lower().endswith(".wmv"))
        with ExitStack() as stack:
            opened = {str(p): stack.enter_context(zipfile.ZipFile(p)) for p in zips}
            executor = stack.enter_context(
                concurrent.futures.ThreadPoolExecutor(workers)
            )
            jobs = {
                executor.submit(
                    process, folder, n, idx[n], opened[idx[n]["archive"]]
                ): n
                for n in queue
            }
            failed = []
            for count, job in enumerate(concurrent.futures.as_completed(jobs), 1):
                name = jobs[job]
                try:
                    record = job.result()
                except Exception as err:  # noqa: BLE001 - checkpoint independent decoder and archive failures
                    failed.append(name)
                    db.execute(
                        "UPDATE assets SET status='error', details=? WHERE name=? AND fingerprint=?",
                        (js({"error": str(err)}), name, idx[name]["fingerprint"]),
                    )
                    print(name, err, flush=True)
                else:
                    with db:
                        db.execute(
                            "INSERT OR REPLACE INTO asset_versions VALUES(?,?,?,?,?,?,?,?)",
                            record,
                        )
                        db.execute(
                            """UPDATE assets SET sha256=?,web_sha256=?,bytes=?,original_path=?,path=?,details=?,
                            status='ready' WHERE name=? AND fingerprint=?""",
                            record[2:] + record[:2],
                        )
                db.commit()
                if count % 50 == 0:
                    write_report(folder, db)
                    print(f"{count}/{len(queue)}; błędy: {len(failed)}", flush=True)
        write_report(folder, db)
        return failed
    finally:
        db.close()


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser()
    parser.add_argument("archives", nargs="+")
    parser.add_argument("--data", default="data")
    parser.add_argument("--workers", type=int, default=5)
    parser.add_argument("--force", action="store_true")
    a = parser.parse_args()
    raise SystemExit(bool(prepare_media(a.data, a.archives, a.workers, a.force)))
