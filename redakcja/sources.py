from concurrent.futures import ThreadPoolExecutor
from html.parser import HTMLParser
import argparse
from functools import lru_cache
import hashlib
import json
from pathlib import Path
import re
import subprocess
import shutil
import tempfile

from editorial import DATA

DIRECTORY = DATA / "sources"
DOCUMENTS = json.loads(Path(__file__).with_name("dokumenty.json").read_text(encoding="utf-8"))


class Article(HTMLParser):
    def __init__(self, container="article"):
        super().__init__()
        self.container = container
        self.hidden = 0
        self.article = 0
        self.content = []

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style"):
            self.hidden += 1
        if tag == self.container:
            self.article += 1
        if self.article and tag in ("h2", "h3", "h4", "p", "li"):
            self.content.append("\n")

    def handle_endtag(self, tag):
        if tag in ("script", "style"):
            self.hidden = max(0, self.hidden - 1)
        if tag == self.container:
            self.article -= 1

    def handle_data(self, data):
        if self.article and not self.hidden:
            self.content.append(data)


def visible_source_text(payload):
    for container in ("article", "main", "body"):
        parser = Article(container)
        parser.feed(payload.decode("utf-8", errors="replace"))
        text = "".join(parser.content).strip()
        if len(text) > 120:
            if re.search(
                r"please solve this captcha|verify you are human|checking your browser before accessing|potwierdź, że jesteś człowiekiem",
                text,
                re.I,
            ):
                raise ValueError(
                    "Serwis wyświetlił stronę weryfikacji dostępu zamiast materiału źródłowego."
                )
            return text
    raise ValueError("W odpowiedzi serwera brakuje tekstu źródła.")


def visible_digest(text):
    return hashlib.sha256(" ".join(text.split()).encode()).hexdigest()


@lru_cache(maxsize=1)
def approved_html():
    return json.loads(Path(__file__).with_name("odciski-html.json").read_text())


def matches_visible_snapshot(url, expected, visible_hash):
    known = approved_html().get(url, {})
    return (
        expected == known.get("html_sha256")
        and visible_hash == known.get("visible_text_sha256")
        and bool(expected)
    )


def document_extension(url):
    return (
        "pdf"
        if url.endswith("pdf") or url == DOCUMENTS["onz-oswietlenie"][1]
        else "html"
    )


def fetch(pair, refresh=False):
    key, (_, url) = pair
    ext = document_extension(url)
    file = DIRECTORY / (key + "." + ext)
    if refresh or not file.exists():
        payload = subprocess.check_output(
            [
                "curl",
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--retry",
                "2",
                "--max-time",
                "60",
                url,
            ]
        )
        if ext == "pdf" and not payload.startswith(b"%PDF"):
            raise ValueError(url)
        if ext == "html":
            visible_source_text(payload)
        if not file.exists() or file.read_bytes() != payload:
            if file.exists():
                archive = (
                    DIRECTORY
                    / "history"
                    / hashlib.sha256(file.read_bytes()).hexdigest()
                )
                archive.mkdir(parents=True, exist_ok=True)
                shutil.copy2(file, archive / file.name)
                if file.with_suffix(".txt").exists():
                    shutil.copy2(
                        file.with_suffix(".txt"),
                        archive / file.with_suffix(".txt").name,
                    )
            with tempfile.NamedTemporaryFile(dir=DIRECTORY, delete=False) as tmp:
                tmp.write(payload)
            Path(tmp.name).replace(file)
            file.with_suffix(".txt").unlink(missing_ok=True)
    dest = file.with_suffix(".txt")
    if not dest.exists() or not dest.stat().st_size:
        if ext == "pdf":
            try:
                from pypdf import PdfReader
            except ImportError:
                subprocess.run(
                    ["pdftotext", "-layout", str(file), str(dest)], check=True
                )
            else:
                dest.write_text(
                    "\n".join(p.extract_text() for p in PdfReader(file).pages)
                )
        else:
            dest.write_text(visible_source_text(file.read_bytes()))
    return key, hashlib.sha256(file.read_bytes()).hexdigest()


def index(refresh=False):
    DIRECTORY.mkdir(parents=True, exist_ok=True)
    manifest = {}
    errors = {}
    with ThreadPoolExecutor(max_workers=4) as pool:
        jobs = {
            key: pool.submit(fetch, (key, doc), refresh)
            for key, doc in DOCUMENTS.items()
        }
        for key, job in jobs.items():
            try:
                _, manifest[key] = job.result()
            except (OSError, ValueError, subprocess.SubprocessError) as err:
                errors[key] = str(err)
                binary = DIRECTORY / (key + "." + document_extension(DOCUMENTS[key][1]))
                if binary.is_file() and binary.with_suffix(".txt").is_file():
                    manifest[key] = hashlib.sha256(binary.read_bytes()).hexdigest()
    (DIRECTORY / "index-status.json").write_text(
        json.dumps(
            {"available": manifest, "errors": errors}, ensure_ascii=False, indent=2
        )
    )
    if not manifest:
        raise ValueError(
            "Żaden dokument źródłowy nie jest dostępny. Sprawdź data/sources/index-status.json."
        )
    blocks = []
    for key, (title, url) in DOCUMENTS.items():
        if key not in manifest:
            continue
        doc = (DIRECTORY / (key + ".txt")).read_text().replace("\xa0", " ")
        doc = re.sub(r"©Kancelaria Sejmu\s+s\.\s*\d+/\d+\s+\d{4}-\d{2}-\d{2}", " ", doc)
        units = list(re.finditer(r"(?m)^[ \t]*(Art\.|§)\s*(\d+[a-z]*)\.", doc))
        if not units:
            chunks = [
                (" ".join(part.split()[:10]), part)
                for part in re.split(r"\n(?=\S)", doc)
                if len(part) > 35
            ]
        else:
            chunks = [
                (
                    match.group(1) + " " + match.group(2),
                    doc[
                        match.start() : units[i + 1].start()
                        if i + 1 < len(units)
                        else len(doc)
                    ],
                )
                for i, match in enumerate(units)
            ]
        for unit, part in chunks:
            part = re.sub(r"\s+", " ", part).strip()
            for offset in range(0, len(part), 820):
                blocks.append(
                    dict(
                        key=key,
                        title=title,
                        unit=unit,
                        url=url,
                        hash=manifest[key],
                        text=part[max(0, offset - 100) : offset + 820],
                    )
                )
    (DIRECTORY / "extracts.json").write_text(json.dumps(blocks, ensure_ascii=False))
    print(len(blocks), "fragmentów", len(manifest), "dokumentów")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Pobieranie i indeksowanie oficjalnych materiałów. Brak płatnego API."
    )
    parser.add_argument("--refresh", action="store_true")
    index(parser.parse_args().refresh)
