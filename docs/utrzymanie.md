# Utrzymanie Prawko B

Polecenia uruchamiaj w katalogu głównym repozytorium. Kontener zawiera serwer Rust, narzędzia importu w Pythonie, FFmpeg i Poppler. Compose montuje katalog hosta `./data` pod `/app/data`. Znajdują się tam pytania, multimedia, otwarte sesje i historia wspólnego profilu.

## Pierwszy import

Podczas pierwszego uruchomienia importer pobiera katalog i archiwa Ministerstwa Infrastruktury, przygotowuje zdjęcia i filmy, a następnie publikuje zweryfikowane wydanie. Dla wydania 07/2026 same dwa archiwa zajmowały 9,54 GB. Na dysku potrzebne jest także miejsce na oryginały, kopie dla przeglądarek i pliki tymczasowe. Przerwany import można wznowić tą samą komendą. [Instrukcja importera](../importer/README.md)

```sh
docker compose build
docker compose run --rm prawko python -m importer sync --workers 4
docker compose run --rm prawko python -m redakcja.sources
docker compose run --rm prawko python editorial.py resume
docker compose up -d
```

Dwie komendy redakcyjne pobierają dokumenty źródłowe, przypisują tematy i wczytują opracowania z `content/`. Do pracy nad kolejnymi objaśnieniami możesz dodatkowo przygotować materiały robocze i odświeżyć kolejkę.

```sh
docker compose run --rm prawko python -m redakcja.batch prepare
docker compose run --rm prawko python editorial.py queue
```

Aplikacja odpowiada pod adresem [localhost na porcie 8765](http://localhost:8765). Token panelu administracyjnego znajduje się w `data/.admin-token`. Możesz też ustawić własny w `.env` według [przykładowej konfiguracji](../.env.example). Na maszynach z osobnym narzędziem Compose użyj polecenia `docker-compose`.

## Uruchomienie natywne

Do budowy backendu potrzebujesz Rust 1.94 lub nowszego. Import na macOS i Linuksie wykorzystuje również `curl`, `ffmpeg` i `ffprobe`, a odczyt dokumentów źródłowych wymaga `pdftotext` lub opcjonalnego modułu `pypdf`. Poniższe polecenie uruchamia serwer na przygotowanym katalogu danych.

```sh
cargo build --release --locked
PRAWKO_DATA=./data ./target/release/prawko --port 8766
```

Zmienna `PRAWKO_DATA` wybiera katalog serwera i redakcji. Dla importera służy do tego opcja globalna `--data KATALOG` podawana przed nazwą polecenia.

## Dostęp z telefonu

Domyślnie Compose udostępnia usługę pod `127.0.0.1:8765`. Aby telefon w tej samej sieci Wi-Fi mógł połączyć się z aplikacją, w sekcji `ports` pliku `compose.yaml` zamień `127.0.0.1` na adres Wi-Fi komputera. W pliku `.env` ustaw `PRAWKO_ORIGIN=http://ADRES_WIFI:8765`, podstawiając ten sam adres. Wykonaj `docker compose up -d` i otwórz tę stronę na telefonie. Przy instalacjach z oddzielną maszyną wirtualną, takich jak Colima, potrzebne może być również przekierowanie portu z hosta do maszyny wirtualnej. [Konfiguracja Compose](../compose.yaml)

Urządzenia korzystające z jednego serwera współdzielą profil nauki. Pakiety offline wymagają HTTPS albo adresu localhost na urządzeniu, na którym działa aplikacja.

## Tryby nauki

- **Cała baza** zapamiętuje miejsce w kolejce. Tryb losowy odwiedza każde pytanie przed wyczerpaniem puli. W kreatorze możesz dobrać tematy, liczbę pytań, materiały i czas.
- **Zaliczanie działu** zapamiętuje wynik pierwszego podejścia i wraca do błędnych lub niepewnych odpowiedzi. Przy pytaniu możesz zapisać zakładkę, dodać notatkę lub zgłosić problem.
- **Odpowiedzi przy filmie** domyślnie odblokowują się po pierwszej klatce. W ustawieniach lub przy pytaniu możesz wybrać odpowiedź od razu. Przeglądarka zapamiętuje ten wybór dla nauki, zaliczeń i pakietów offline.
- **Egzamin próbny** w aplikacji ma 32 pytania, 25 minut i próg zaliczenia 68 z 74 punktów. Symulator ma osobną kolejność prezentacji filmów. Błąd techniczny medium zachowuje historię podejścia.
- **Offline** pozwala pobrać zestaw z multimediami. Po odzyskaniu połączenia aplikacja sprawdza aktualność pytań i synchronizuje próby według ich identyfikatorów.

Reguły powtórek, oceny i obsługi pytań z niespójnymi metadanymi opisano w [dokumentacji nauki i egzaminu](../learning-api.md).

## Aktualizacja katalogu i kopie

```sh
python3 -m importer check
python3 -m importer sync --workers 4
python3 editorial.py watch-sources
python3 -m redakcja.sources --refresh
python3 editorial.py resume
python3 -m redakcja.batch prepare
python3 editorial.py queue
```

Pierwsza komenda porównuje metadane odnośników MI i arkusz pytań. Druga przygotowuje pełne wydanie i sprawdza media przed jego aktywacją. Można też wskazać lokalny arkusz i archiwa ZIP. Kontrola źródeł komentarzy sprawdza dokumenty i wykazy zmian w ELI. Po zmianie aktu sprawdź powiązane opracowania. Ostatnie udane sprawdzenie i błędy są widoczne w panelu administracyjnym. [Import z plików lokalnych](../importer/README.md)

W Ustawieniach znajdziesz eksport i przywracanie postępu z pliku JSON, obejmującego sesje, próby, notatki i zakładki. Kopia całej instancji zawiera ponadto migawkę SQLite, przypisane oryginały i wersje przeglądarkowe, źródła i raporty. Wskaż nowy katalog poza aktywnymi danymi.

```sh
python3 backup.py ../prawko-kopia
PRAWKO_DATA=../prawko-kopia ./target/release/prawko --port 8766
```

Plik `.incomplete` oznacza niedokończoną kopię. Importer może ponownie pobrać archiwa ZIP do swojego cache. Po odtworzeniu serwer tworzy nowy token administratora albo odczytuje `PRAWKO_ADMIN_TOKEN`.

## Redakcja

Kolejka zawiera urzędowe ID pytania, rewizję, status, brakujące dowody i kandydatów na źródła. Redaktor weryfikuje przytoczoną jednostkę, analizuje zdjęcie lub film i uzasadnia każdy wariant odpowiedzi. Zapis wiąże wpis z sumą dokumentu i oryginalnego medium. Ręczne korekty właściciela mają pierwszeństwo przy wznawianiu. [Opracowania do importu](../content/)

```sh
python3 editorial.py report
python3 editorial.py queue
python3 -m redakcja.batch report
python3 -m redakcja.batch export > warsztat.jsonl
python3 editorial.py import moja-sprawdzona-partia.jsonl
python3 editorial.py export historia-opracowan.jsonl
```

Opcjonalny etap szkiców korzysta z lokalnej Ollamy i modelu `qwen3-vl:4b-instruct`. Przy zainstalowanej Ollamie uruchom serwer w osobnym terminalu.

```sh
OLLAMA_NO_CLOUD=1 OLLAMA_HOST=127.0.0.1:11765 ollama serve
```

W drugim terminalu pobierz model i przygotuj próbną partię.

```sh
OLLAMA_HOST=127.0.0.1:11765 ollama pull qwen3-vl:4b-instruct
python3 -m redakcja.batch draft --limit 10
```

Możesz ponawiać konkretne pytania przez `--retry --ids 477 6016`. Szkic i wynik porównania z kluczem trafiają do warsztatu. W panelu administratora można zestawić materiał, klucz MI, fragmenty źródeł i propozycję odpowiedzi. Opracowanie przeznaczone do nauki wymaga sprawdzenia dowodów, a status recenzji ludzkiej wymaga potwierdzenia przez uwierzytelnionego właściciela.

## Testy

```sh
cargo test --locked
cargo build --locked
python3 -m unittest discover -s tests -v
python3 tests/browser_e2e.py --browser chromium
python3 tests/browser_e2e.py --browser webkit
```

Narzędzia importu, redakcji i testów można zainstalować w odrębnym środowisku Python 3.12 poleceniem `python3 -m pip install -r requirements-tools.lock`. Dla Playwright pobierz przeglądarki przez `python3 -m playwright install chromium webkit`. Testy E2E wykorzystują kopię zaimportowanej bazy i przygotowane multimedia. W scenariuszu offline odłączają serwer testowy. Chromium może używać zainstalowanego Chrome przez opcję `--executable`. [Wersje narzędzi](../requirements-tools.lock)

## Pochodzenie materiałów

Pytania, klucze i przypisane multimedia pochodzą z Ministerstwa Infrastruktury. Import zachowuje identyfikatory i urzędową kolejność odpowiedzi. Wybiera kategorię B, normalizuje pola i przygotowuje media do odtwarzania w przeglądarce. Tematy, algorytmy i komentarze opracowała redakcja aplikacji. Szczegóły pozyskania i zmian są dostępne w raporcie oraz ustawieniach. [Katalog MI](https://www.gov.pl/web/infrastruktura/prawo-jazdy) · [Odpowiedź MI na interpelację nr 16404](https://api.sejm.gov.pl/sejm/term10/interpellations/attachment/ATTE2EE2H/i16404-o1.pdf) · [Warunki ponownego wykorzystania MI](https://www.gov.pl/web/infrastruktura/ponowne-wykorzystanie-informacji-sektora-publicznego)
