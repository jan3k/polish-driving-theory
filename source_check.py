"""Osobne kontrole publikacji MI i dokumentów stanowiących podstawę komentarzy."""

from concurrent.futures import ThreadPoolExecutor
from datetime import date
import hashlib
import json
import re
import subprocess

import editorial

# Publikacja tekstu jednolitego rozporządzenia ma własny adres. Wykaz zmian
# w ELI jest natomiast prowadzony pod adresem pierwotnego aktu.
ORIGINAL_ACTS = {"znaki": "DU/2002/1393", "techniczne": "DU/2003/262"}


def check(folder):
    from importer.sources import check as check_catalog

    return check_catalog(folder)


def get_bytes(url):
    return subprocess.check_output(
        [
            "curl",
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--retry",
            "1",
            "--max-time",
            "50",
            url,
        ],
        stderr=subprocess.PIPE,
    )


def article_text(raw):
    from redakcja.sources import visible_source_text

    return " ".join(visible_source_text(raw).split())


def check_law_sources(db):
    from redakcja.sources import (
        DOCUMENTS,
        document_extension,
        visible_digest,
        matches_visible_snapshot,
    )

    path = editorial.DATA / "law-check.json"
    previous = json.loads(path.read_text()) if path.exists() else {}
    records = [
        json.loads(row[0])
        for row in db.execute("""SELECT h.payload FROM editorial_history h
        JOIN questions q ON q.id=h.id AND q.rev=h.rev AND q.active=1
        WHERE h.seq=(SELECT max(seq) FROM editorial_history e WHERE e.id=h.id AND e.rev=h.rev)""")
    ]
    keys = {url: key for key, (_, url) in DOCUMENTS.items()}
    watched, acts = {}, {}
    for item in records:
        if item.get("status") in editorial.COMPLETE:
            for ref in [item, *item.get("references", [])]:
                url = ref["url"]
                if url not in keys:
                    continue
                watched.setdefault(url, []).append((item, ref["source_sha256"]))
                match = re.search(r"/eli/acts/(DU/\d+/\d+)/", url)
                if match:
                    act = ORIGINAL_ACTS.get(keys[url], match[1])
                    acts.setdefault(
                        "https://api.sejm.gov.pl/eli/acts/" + act, set()
                    ).add(item["id"])

    def inspect(url):
        try:
            raw = get_bytes(url)
            if url in acts:
                data = json.loads(raw)
                refs = data["references"]
                changes = [
                    (
                        kind,
                        entry["id"],
                        entry.get("date", ""),
                        entry.get("date", "") <= date.today().isoformat(),
                    )
                    for kind in (
                        "Akty zmieniające",
                        "Akty uchylające",
                        "Tekst jednolity dla aktu",
                    )
                    for entry in refs.get(kind, [])
                ]
                return {
                    "url": url,
                    "changes": sorted(changes),
                    "inForce": data.get("inForce"),
                }
            if document_extension(url) == "pdf" and not raw.startswith(b"%PDF"):
                raise ValueError("Serwis zwrócił inny materiał niż dokument PDF.")
            digest = hashlib.sha256(raw).hexdigest()
            event = {"url": url, "sha256": digest}
            if document_extension(url) == "html" and any(
                digest != expected for _, expected in watched[url]
            ):
                local = editorial.DATA / "sources" / (keys[url] + ".html")
                event["examined_text_unchanged"] = article_text(
                    local.read_bytes()
                ) == article_text(raw)
                event["local_sha256"] = hashlib.sha256(local.read_bytes()).hexdigest()
                event["visible_text_sha256"] = visible_digest(article_text(raw))
            return event
        except (OSError, ValueError, KeyError, subprocess.SubprocessError) as err:
            return {"url": url, "error": str(err)}

    with ThreadPoolExecutor(max_workers=4) as pool:
        events = list(pool.map(inspect, [*watched, *acts]))
    previous_acts = previous.get("acts", {})
    current_acts = dict(previous_acts)
    stale_reasons = {}
    for event in events:
        url = event["url"]
        if "error" in event:
            continue
        if url in acts:
            current = editorial.encode([event["changes"], event["inForce"]])
            if url in previous_acts and previous_acts[url] != current:
                for qid in acts[url]:
                    stale_reasons[qid] = (
                        "ELI zmieniło wykaz nowelizacji, ich obowiązywanie lub status aktu. Sprawdź wpływ na wskazany przepis."
                    )
            current_acts[url] = current
        else:
            for record, expected in watched[url]:
                same_text = event.get(
                    "examined_text_unchanged"
                ) and expected == event.get("local_sha256")
                same_text = same_text or matches_visible_snapshot(
                    url, expected, event.get("visible_text_sha256")
                )
                if event["sha256"] != expected and not same_text:
                    stale_reasons[record["id"]] = (
                        "Zmieniono dokument źródłowy. Konieczna ponowna kontrola wskazanej jednostki."
                    )
    for record in records:
        if record["id"] in stale_reasons:
            editorial.save(
                db, dict(record, status="stale", reason=stale_reasons[record["id"]])
            )
    checked = editorial.now()
    report = {
        "attempted_at": checked,
        "last_success": previous.get("last_success")
        if any("error" in event for event in events)
        else checked,
        "sources": events,
        "acts": current_acts,
        "marked_stale": sorted(stale_reasons),
    }
    tmp = path.with_suffix(".tmp")
    tmp.write_text(editorial.encode(report))
    tmp.replace(path)
    return report
