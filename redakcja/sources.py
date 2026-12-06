"""Pobieranie i indeksowanie oficjalnych materiałów. Brak płatnego API."""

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

from editorial import DATA, SOURCE

DIRECTORY = DATA / "sources"
DOCUMENTS = {
    "egzamin-kierowcy": (
        "Rozporządzenie w sprawie egzaminowania osób ubiegających się o uprawnienia do kierowania pojazdami, Dz.U. 2023 poz. 2659",
        "https://eli.gov.pl/api/acts/DU/2023/2659/text/I/D20232659.pdf",
    ),
    "csp-tor": ("Centrum Szkolenia Policji, Doskonalenie techniki jazdy samochodem osobowym", "https://csp.edu.pl/download/6/22792/Doskonaleniatechnikijazdysamochodemosobowym.pdf"),
    "kcpu-substancje": ("KCPU, Prowadzenie pojazdów a substancje psychoaktywne", "https://kcpu.gov.pl/wp-content/uploads/2022/11/prowadzenie-pojazdow-a-substancje-psychoaktywne.pdf"),
    "zapory-plk": (
        "PKP Polskie Linie Kolejowe, kampania Bezpieczny przejazd",
        "https://bezpieczny-przejazd.pl/aktualnosci/detail/utknales-wylam-rogatke-nowe-oznakowanie-ktore-moze-uratowac-zycie/",
    ),
    "widoczny-czas": (
        "Cornwall Council, obserwacja zbliżających się motocyklistów",
        "https://www.cornwall.gov.uk/fire-and-rescue-service/keeping-safe/road-safety/be-a-safer-motorcyclist/",
    ),
    "uwaga-widzenie": (
        "Carrasco, Williams i Yeshurun, Journal of Vision 2, 467–479",
        "https://www.cns.nyu.edu/csh/csh06/PDFs/CarrascoWilliamsYesh-2002.pdf",
    ),
    "hella-ksenon": (
        "HELLA, diagnostyka oświetlenia ksenonowego",
        "https://www.hella.com/techworld/pl/technologia/oswietlenie-baza-wiedzy-technicznej-i-praktycznych-porad/lampy-ksenonowe/",
    ),
    "onz-oswietlenie": (
        "Regulamin ONZ nr 48, instalacja urządzeń oświetleniowych",
        "https://publications.europa.eu/resource/cellar/db34f4ef-21c4-11ec-bd8e-01aa75ed71a1.0017.01/DOC_1",
    ),
    "qld-alkohol": (
        "Queensland Government, wpływ alkoholu na prowadzenie pojazdu",
        "https://www.qld.gov.au/transport/safety/road-safety/drink-driving/drinking",
    ),
    "uk-kierowca": (
        "Department for Transport, The Highway Code – zdolność kierowcy do jazdy",
        "https://www.gov.uk/guidance/the-highway-code/rules-for-drivers-and-motorcyclists-89-to-102",
    ),
    "uk-emisje": (
        "DVSA, podręcznik kontroli spalin i wycieków",
        "https://www.gov.uk/guidance/mot-inspection-manual-for-private-passenger-and-light-commercial-vehicles/8-nuisance",
    ),
    "renault-opony": (
        "Renault, instrukcja obsługi opon",
        "https://www.user-manual.renault.com/en/tyres/tyres",
    ),
    "renault-bagaz": (
        "Renault Clio, rozmieszczenie bagażu",
        "https://www.user-manual.renault.com/en/transporting-objects/luggage-compartment-storage",
    ),
    "renault-olej": (
        "Renault Espace, instrukcja sprawdzania poziomu oleju",
        "https://www.user-manual.renault.com/en/content/renault-espace/maintenance-0/accessing-engine-levels/engine-oil",
    ),
    "policja-predkosc": (
        "KPP w Łasku, prędkość a pole widzenia",
        "https://lask.policja.gov.pl/ela/informacje/75693,Wypadki-drogowe-ze-skutkiem-smiertelnym.html",
    ),
    "policja-hamowanie": (
        "Policja Pomorska, zależność drogi hamowania od prędkości",
        "https://pomorska.policja.gov.pl/pom/informacje/wiadomosci/10639,Starogard-Gdanski-fotoradar-rusza-w-trase.html",
    ),
    "policja-reakcja": (
        "KPP w Kłobucku, czas reakcji i droga przebyta w sekundę",
        "https://klobuck.policja.gov.pl/k12/informacje/wiadomosci/255477,Kierowca-stracil-prawo-jazdy-podczas-weryfikacji-zagrozenia-z-KMZB.html",
    ),
    "uk-pogoda": (
        "Department for Transport, The Highway Code – jazda w trudnych warunkach",
        "https://www.gov.uk/guidance/the-highway-code/driving-in-adverse-weather-conditions-226-to-237",
    ),
    "uk-hamowanie": (
        "Department for Transport, The Highway Code – technika prowadzenia",
        "https://www.gov.uk/guidance/the-highway-code/general-rules-techniques-and-advice-for-all-drivers-and-riders-103-to-158",
    ),
    "bosch-esp": (
        "Bosch Mobility, zasada działania ESP",
        "https://www.bosch-mobility.com/en/solutions/braking-systems/electronic-stability-program/",
    ),
    "vw-asr": (
        "Volkswagen, opis systemu kontroli trakcji",
        "https://www.volkswagen-newsroom.com/en/the-t-roc-2692/technical-glossary-how-the-t-roc-works-2760",
    ),
    "kanada-jazda": (
        "Ontario Ministry of Transportation, nauka kierowania pojazdem",
        "https://www.ontario.ca/document/print/book/80362",
    ),
    "renault-kontrolki": (
        "Renault Clio, instrukcja obsługi – kontrolki ostrzegawcze",
        "https://www.user-manual.renault.com/en/section-1-getting-to-know-your-vehicle/warning-lights",
    ),
    "renault-instrukcja": (
        "Renault, instrukcja obsługi pojazdu (HHN)",
        "https://www.user-manual.renault.com/sites/renault/files/GUI_NU_REN_HHN_1424_8_0_LHD-RHD_PRNT-en-GB.pdf",
    ),
    "ford-sprzeglo": (
        "Ford, instrukcja obsługi manualnej skrzyni biegów",
        "https://www.fordservicecontent.com/Ford_Content/vdirsnet/OwnerManual/Home/Content?ProcUid=G2021175&Uid=G2021173&buildtype=web&countryCode=USA&div=f&languageCode=en&moidRef=G539557&userMarket=CAN&vFilteringEnabled=False&variantid=6184",
    ),
    "policja-widzenie": (
        "Policja Lubuska, wpływ alkoholu na percepcję kierowcy",
        "https://lubuska.policja.gov.pl/go/serwis-informacyjny/aktualnosci/61272,Dwaj-pijani-kierowcy-ciezarowek-zatrzymani-przez-swiebodzinskich-policjantow.html",
    ),
    "uraz-szyjny": (
        "Szkoła Policji w Katowicach, Uraz kręgosłupa – zabezpieczenie odcinka szyjnego",
        "https://spkatowice.policja.gov.pl/download/363/234314/88uraz.pdf",
    ),
    "zmeczenie": (
        "KPP Braniewo, niewyspany kierowca",
        "https://braniewo.policja.gov.pl/bra/aktualnosci/139548,Niewyspany-kierowca-niebezpieczenstwo-na-drodze.html",
    ),
    "PoRD": ("Prawo o ruchu drogowym", SOURCE),
    "kierujacy": (
        "Ustawa o kierujących pojazdami",
        "https://api.sejm.gov.pl/eli/acts/DU/2011/151/text/U/D20110151Lj.pdf",
    ),
    "znaki": (
        "Znaki i sygnały drogowe, tekst jednolity 2019/2310",
        "https://api.sejm.gov.pl/eli/acts/DU/2019/2310/text.pdf",
    ),
    "techniczne": (
        "Warunki techniczne pojazdów, tekst jednolity 2024/502",
        "https://api.sejm.gov.pl/eli/acts/DU/2024/502/text.pdf",
    ),
    "ubezpieczenia": (
        "Ustawa o ubezpieczeniach obowiązkowych",
        "https://api.sejm.gov.pl/eli/acts/DU/2003/1152/text/U/D20031152Lj.pdf",
    ),
    "karny": (
        "Kodeks karny",
        "https://api.sejm.gov.pl/eli/acts/DU/1997/553/text/U/D19970553Lj.pdf",
    ),
    "hipotermia": (
        "PSSE Kamień Pomorski, pierwsza pomoc przy hipotermii",
        "https://www.gov.pl/web/psse-kamien-pomorski/pierwsza-pomoc-hipotermia",
    ),
    "oparzenia": (
        "Pacjent.gov.pl, postępowanie w przypadku oparzeń",
        "https://pacjent.gov.pl/archiwum/2021/uwaga-na-fajerwerki-i-petardy",
    ),
    "pspewakuacja": (
        "Komenda Powiatowa PSP w Świdnicy, wypadek samochodowy",
        "https://www.gov.pl/web/kppsp-swidnica/wypadek-samochodowy",
    ),
    "pomoc": (
        "Ministerstwo Zdrowia, sposób udzielania pierwszej pomocy",
        "https://www.gov.pl/web/zdrowie/sposob-udzielania-pierwszej-pomocy-w-wybranych-naglych-wypadkach",
    ),
    "zdarzenie": (
        "Ministerstwo Zdrowia, sposób postępowania na miejscu zdarzenia",
        "https://www.gov.pl/web/zdrowie/sposob-postepowania-na-miejscu-zdarzenia",
    ),
}
for base, changes in (
    ("znaki", ["2021/433", "2021/2065", "2022/2372", "2026/133"]),
    ("techniczne", ["2024/983", "2024/1417"]),
):
    for ref in changes:
        DOCUMENTS[base + "-" + ref.replace("/", "-")] = (
            "Zmiana rozporządzenia, Dz.U. " + ref,
            "https://api.sejm.gov.pl/eli/acts/DU/" + ref + "/text.pdf",
        )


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
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--refresh", action="store_true")
    index(parser.parse_args().refresh)
