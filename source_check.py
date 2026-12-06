"""Oddzielne sprawdzanie publikacji MI i dokumentów stanowiących podstawę komentarzy."""
import hashlib
import json
from urllib.request import Request, urlopen

import editorial


def check(folder):
    from importer.sources import check as check_catalog
    return check_catalog(folder)


def check_law_sources(db):
    records = [json.loads(row[0]) for row in db.execute("""SELECT h.payload FROM editorial_history h
        JOIN questions q ON q.id=h.id AND q.rev=h.rev AND q.active=1
        WHERE h.seq=(SELECT max(seq) FROM editorial_history e WHERE e.id=h.id AND e.rev=h.rev)""")]
    # Adresy dokumentów z zatwierdzonego zestawu źródeł. Sprawdzenie odcisku
    # sygnalizuje konieczność ponownej lektury po zmianie dokumentu.
    allowed = {editorial.SOURCE}
    for url in allowed.intersection(r.get("url") for r in records):
        with urlopen(Request(url,headers={"User-Agent":"PrawkoB-source-check/1"}),timeout=30) as resp:
            h = hashlib.sha256()
            while True:
                chunk = resp.read(1024*1024)
                if not chunk:
                    break
                h.update(chunk)
        for record in records:
            if record.get("url")==url and record.get("status") in editorial.COMPLETE and record.get("source_sha256")!=h.hexdigest():
                changed = dict(record,status="stale",reason="Zmieniono źródło prawne. Sprawdź wskazaną jednostkę przed ponowną publikacją.")
                editorial.save(db,changed)
