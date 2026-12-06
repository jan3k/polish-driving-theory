import argparse
import concurrent.futures
import fcntl
import hashlib
import json
import os
import shutil
import sys
import time
import zipfile
from pathlib import Path

from .catalog import database, import_catalog, js, sha, write_report
from .download import load
from .media import prepare_media
from .sources import catalog_path, check


def verify_archive(path, proof_dir=None):
    stat = path.stat()
    key = [stat.st_size, stat.st_mtime_ns, stat.st_ino]
    if proof_dir is None or path.parent == proof_dir.parent:
        evidence = Path(str(path) + ".verified.json")
    else:
        proof_dir.mkdir(parents=True, exist_ok=True)
        evidence = proof_dir / (
            hashlib.sha256(str(path).encode()).hexdigest() + ".json"
        )
    if evidence.exists():
        previous = json.loads(evidence.read_text())
        if previous.get("local_stat") == key:
            return previous
    digest = sha(path)
    with zipfile.ZipFile(path) as z:
        corrupt = z.testzip()
        if corrupt:
            raise ValueError(f"Uszkodzony plik w {path}: {corrupt}")
        count = sum(not i.is_dir() for i in z.infolist())
    verified = {
        "sha256": digest,
        "crc_checked_at": time.time(),
        "files": count,
        "local_stat": key,
    }
    tmp = evidence.with_suffix(".tmp")
    tmp.write_text(json.dumps(verified, indent=2))
    tmp.replace(evidence)
    return verified


def stage_release(folder, xlsx, zips, meta, workers):
    folder = folder.resolve()
    zips = [Path(p).resolve() for p in zips]
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        archives = list(
            pool.map(lambda p: verify_archive(p, folder / "cache" / "checks"), zips)
        )
    network = meta.get("archives", [])
    meta = dict(
        meta,
        archives=[
            dict(
                network[i] if i < len(network) else {"local": zips[i].name},
                **{k: v for k, v in proof.items() if k != "local_stat"},
            )
            for i, proof in enumerate(archives)
        ],
    )
    for path, record in zip(zips, meta["archives"]):
        if path.is_relative_to(folder):
            record["cache_path"] = str(path.relative_to(folder))
    base = sha(xlsx)
    key = hashlib.sha256(
        js([base, [a["sha256"] for a in archives]]).encode()
    ).hexdigest()
    stage = folder / "cache" / "releases" / key
    stage.mkdir(exist_ok=True, parents=True)
    for name in ("original", "web"):
        target = folder / name
        target.mkdir(exist_ok=True)
        link = stage / name
        relative = os.path.relpath(target, stage)
        if link.is_symlink() and os.readlink(link) != relative:
            link.unlink()
        if not link.exists():
            link.symlink_to(relative, target_is_directory=True)
    live = database(folder)
    try:
        # Keep validated assets from any previous release accessible to the candidate.
        versions = [tuple(row) for row in live.execute("SELECT * FROM asset_versions")]
    finally:
        live.close()
    candidate = import_catalog(stage, xlsx, zips, meta, versions, require_ready=False)
    if candidate["missing_from_archive"]:
        raise ValueError(
            f"Archiwum nie zawiera {len(candidate['missing_from_archive'])} referencji; {stage / 'import-report.json'}"
        )
    if shutil.disk_usage(folder).free < 128 * 1024**2:
        raise OSError("Za mało wolnego miejsca na przetwarzanie mediów")
    errors = prepare_media(stage, zips, workers)
    if errors:
        raise ValueError(
            f"Błędy dekodowania {len(errors)} mediów. Stan przygotowania: {stage}"
        )
    staged = database(stage)
    try:
        versions = [
            tuple(row) for row in staged.execute("SELECT * FROM asset_versions")
        ]
    finally:
        staged.close()
    return import_catalog(folder, xlsx, zips, meta, versions, require_ready=True)


def sync(folder, workers):
    state = check(folder)
    xlsx = catalog_path(folder, state["catalog"]["sha256"])
    archives = []
    for i, remote in enumerate(state["archives"], 1):
        # A manifest ties the cache to the source response, not merely to a basename.
        target = folder / "cache" / f"mi{i}.zip"
        keys = ("url", "etag", "modified", "bytes", "filename")
        meta = {k: remote.get(k) for k in keys}
        saved = Path(str(target) + ".download.json")
        if (saved.exists() and json.loads(saved.read_text())["meta"] != meta) or (
            target.exists() and not saved.exists()
        ):
            key = hashlib.sha256(js(meta).encode()).hexdigest()[:20]
            target = folder / "cache" / f"mi{i}-{key}.zip"
        load(meta["url"], target)
        try:
            verify_archive(target, folder / "cache" / "checks")
        except (ValueError, zipfile.BadZipFile):
            load(meta["url"], target, force=True)
            verify_archive(target, folder / "cache" / "checks")
        archives.append(target)
    meta = dict(
        state["catalog"], checked_at=state["checked_at"], archives=state["archives"]
    )
    return stage_release(folder, xlsx, archives, meta, workers)


def main():
    parser = argparse.ArgumentParser(
        description="Aktualizacje katalogu i materiałów MI"
    )
    parser.add_argument("--data", type=Path, default=Path("data"))
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("report", help="Odśwież raport z aktywnego wydania bez pobierania")
    sub.add_parser("check", help="Odkryj i porównaj źródła, bez aktywacji")
    download = sub.add_parser("sync", help="Pobierz i zweryfikuj, następnie aktywuj")
    local = sub.add_parser("local", help="Import wydania z lokalnego XLSX i plików ZIP")
    local.add_argument("xlsx", type=Path)
    local.add_argument("archives", type=Path, nargs="+")
    local.add_argument(
        "--label", default=None, help="Oznaczenie wydania z nazwy/pliku źródłowego"
    )
    for command in (download, local):
        command.add_argument("--workers", type=int, default=4)
    args = parser.parse_args()
    args.data.mkdir(parents=True, exist_ok=True)
    if args.action == "report":
        db = database(args.data)
        try:
            if not db.execute("SELECT 1 FROM catalog_state").fetchone():
                sys.exit("Brak opublikowanego katalogu.")
            write_report(args.data, db)
        finally:
            db.close()
        report_path = args.data / "import-report.json"
        report = json.loads(report_path.read_text())
        print(
            json.dumps(
                {
                    "active": report["active"],
                    "media": report["distinct_media_by_type"],
                    "report": str(report_path),
                },
                ensure_ascii=False,
                indent=2,
            )
        )
        return
    if args.action == "check":
        result = check(args.data)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return
    if not all(shutil.which(tool) for tool in ("ffmpeg", "ffprobe")):
        parser.error("Przygotowanie publikacji wymaga ffmpeg i ffprobe w PATH.")
    if not 1 <= args.workers <= 32:
        parser.error("Liczba procesów musi wynosić 1–32")
    with (args.data / "import.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if args.action == "sync":
            result = sync(args.data, args.workers)
        else:
            result = stage_release(
                args.data,
                args.xlsx,
                args.archives,
                {"local": args.xlsx.name, "release_label": args.label},
                args.workers,
            )
        print(
            f"Aktywne pytania B: {result['active']}. Raport: {args.data / 'import-report.json'}"
        )


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, zipfile.BadZipFile) as err:
        sys.exit(f"Nie udało się wykonać operacji: {err}")
