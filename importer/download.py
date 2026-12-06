"""Resumable download with independently verified HTTP byte ranges."""

import concurrent.futures
import fcntl
import json
import os
import shutil
import sys
import time
import urllib.request
from pathlib import Path


def metadata(url):
    request = urllib.request.Request(url, method="HEAD")
    with urllib.request.urlopen(request, timeout=30) as response:
        return {
            "url": url,
            "bytes": int(response.headers["Content-Length"]),
            "etag": response.headers.get("ETag"),
            "modified": response.headers.get("Last-Modified"),
            "filename": response.headers.get_filename(),
        }


def load(url, dest, workers=8, *, force=False):
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    with open(str(dest) + ".lock", "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        return _load(url, dest, workers, force)


def _load(url, dest, workers, force):
    meta = metadata(url)
    size = meta["bytes"]
    manifest = Path(str(dest) + ".download.json")
    partial = Path(str(dest) + ".part")
    old = json.loads(manifest.read_text()) if manifest.exists() else {}
    if (
        not force
        and not partial.exists()
        and dest.exists()
        and dest.stat().st_size == size
        and old.get("meta") == meta
        and old.get("complete", True)
    ):
        return meta
    same = (
        not force
        and old.get("meta") == meta
        and partial.exists()
        and partial.stat().st_size == size
    )
    done = set(old["done"]) if same else set()
    start = old["start"] if same else 0
    if not same and shutil.disk_usage(dest.parent).free < size - start:
        raise OSError("Za mało miejsca na pobranie materiałów")
    chunk = 16 * 1024 * 1024

    def save(complete=False):
        tmp = manifest.with_suffix(".tmp")
        tmp.write_text(
            json.dumps(
                {
                    "meta": meta,
                    "start": start,
                    "done": sorted(done),
                    "complete": complete,
                }
            )
        )
        tmp.replace(manifest)

    with partial.open("r+b" if same or start else "w+b") as out:
        out.truncate(size)
        save()

        def fetch(low):
            high = min(low + chunk, size) - 1
            headers = {"Range": f"bytes={low}-{high}", "Accept-Encoding": "identity"}
            validator = meta["etag"] or meta["modified"]
            if validator:
                headers["If-Range"] = validator
            for attempt in range(5):
                try:
                    with urllib.request.urlopen(
                        urllib.request.Request(url, headers=headers), timeout=80
                    ) as r:
                        if (
                            r.status != 206
                            or r.headers.get("Content-Range")
                            != f"bytes {low}-{high}/{size}"
                        ):
                            raise ValueError("Serwer nie potwierdził żądanego zakresu")
                        offset = low
                        while True:
                            block = r.read(1024 * 1024)
                            if not block:
                                break
                            if offset + len(block) > high + 1:
                                raise ValueError("Zbyt długa odpowiedź")
                            written = os.pwrite(out.fileno(), block, offset)
                            if written != len(block):
                                raise OSError("Niepełny zapis")
                            offset += written
                        if offset != high + 1:
                            raise ValueError("Niepełny zakres")
                    return low
                except (OSError, ValueError):
                    if attempt == 4:
                        raise
                    time.sleep(2**attempt)

        with concurrent.futures.ThreadPoolExecutor(workers) as pool:
            jobs = [
                pool.submit(fetch, i)
                for i in range(start, size, chunk)
                if i not in done
            ]
            for job in concurrent.futures.as_completed(jobs):
                done.add(job.result())
                os.fsync(out.fileno())
                save()
    if metadata(url) != meta:
        raise ValueError("Metadane pliku zmieniły się podczas pobierania")
    partial.replace(dest)
    save(complete=True)
    return meta


if __name__ == "__main__":
    print(load(sys.argv[1], sys.argv[2], int(sys.argv[3]) if len(sys.argv) > 3 else 8))
