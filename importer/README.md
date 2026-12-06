# Katalog i multimedia Ministerstwa Infrastruktury

Polecenia uruchamiaj w głównym katalogu aplikacji. Na macOS i Linuksie importer katalogu korzysta z Pythona 3.9 lub nowszego i SQLite. Na Windowsie użyj Docker Compose. Przygotowanie obrazów i filmów wymaga FFmpeg z enkoderem H.264 i programu ffprobe. Oba programy są w obrazie Docker aplikacji.

```sh
python3 -m importer check
python3 -m importer report
python3 -m importer sync --workers 4
python3 -m importer local --label '07/2026' 'katalog.xlsx' 'multimedia.zip' 'cz2.zip'
```

W Dockerze polecenie sprawdzające to `docker compose run --rm prawko python -m importer check`. Polecenie `sync` pobiera aktualne wydanie i przygotowuje multimedia w zamontowanym katalogu danych. Lokalny import przyjmuje dowolną liczbę archiwów tworzących kompletny zestaw danego wydania. Jedno archiwum wystarcza, jeśli zawiera wszystkie wymagane pliki. Argument globalny `--data KATALOG` przed nazwą polecenia wybiera inne miejsce zapisu.

## Skąd pochodzą dane

Importer czyta odsyłacze na obu stronach MI i porównuje katalog XLSX. Jeśli odsyłacze XLSX są sprzeczne, zapisuje błąd do rozstrzygnięcia. Multimedia pobiera z tematycznej strony „Prawo jazdy”. W trakcie kontroli 6 grudnia 2026 r. druga strona podawała wcześniejszą, kwietniową część 2 ZIP. Obie wskazywały ten sam katalog 07/2026. Pełne adresy i rozmiary zapisane są w `data/source-check.json`. [Prawo jazdy](https://www.gov.pl/web/infrastruktura/prawo-jazdy) · [Jak uzyskać prawo jazdy](https://www.gov.pl/web/infrastruktura/jak-uzyskac-prawo-jazdy)

`check` pobiera mały XLSX, oblicza SHA-256, sprawdza poprawność pytań i porównuje ich identyfikatory i rewizje. Archiwa porównuje osobno po adresie, rozmiarze i walidatorach HTTP. Sprawdzenie z panelu korzysta z tej samej funkcji. `checked_at` oznacza ostatni skuteczny odczyt, `attempted_at` ostatnią próbę, a `error` opis błędu. Pole `release_label` pochodzi z nazwy XLSX, pole `modified` z nagłówka HTTP. Zmiany w bajtach filmów przy zachowaniu tego samego XLSX trafiają do raportu różnic po odczytaniu nowego archiwum.

`sync` wznawia duże pobranie z checkpointów w `data/cache/`. Sprawdza Content-Range, liczbę odebranych bajtów i identyfikator zdalnego pliku. Zmiana odsyłacza lub walidatora prowadzi do innego klucza cache. Indeks ZIP sprawdzany jest po dokładnej nazwie bazowej pliku, łącznie z wielkością liter, znakami narodowymi i spacjami. Wszystkie wpisy obu archiwów przechodzą kontrolę CRC. Pliki użytkowe mają odrębne SHA-256 oryginału i wersji przeglądarkowej w SQLite.

## Kiedy wydanie staje się aktywne

1. Proces zapisuje pliki źródłowe poza kodem i przygotowuje osobną bazę kandydującego wydania w `data/cache/releases/`.
2. Importuje surowe wiersze z głównego arkusza oraz osobny arkusz „W trakcie weryfikacji”. Aktywuje wyłącznie rekordy z arkusza „katalog” z identyfikatorem, treścią i dokładnym tokenem B. Zachowuje tłumaczenia, nazwy materiałów PJM, porządek A/B/C i surowy zakres. Niepełny wiersz z danymi lub nieznana wartość wymaga rozstrzygnięcia.
3. Liczbę punktów i ID przekształca do liczb całkowitych. Odpowiedź zamienia na wielkie litery. Wartości „Podstawowy”, „Specjalistyczny” i wariant „Specajlistyczny” rozpoznaje według jawnej mapy. Format wynika z klucza i wariantów. Rozbieżność formatu i zakresu daje odrębny problem oraz wyłączenie egzaminacyjne.
4. Sprawdza dostępność, bajty, dekodowalność i wynik konwersji każdego wymaganego medium. Punkty powrotu zapisuje po każdym pliku. Ponowienie tej samej komendy wznawia pracę. Nieudana konwersja kandydata pozostawia poprzednie wydanie aktywne.
5. Jedna transakcja SQLite aktywuje pytania, rewizje, wskaźnik wydania i przygotowane pliki. Stabilny identyfikator urzędowy jest osobny od skrótu rewizji. Rewizja uwzględnia m.in. pytanie, warianty, klucz, punkty i tożsamość medium z ZIP (CRC-32 i liczba bajtów). Zmiana nazwy lub tych parametrów zmienia rewizję. Surowe wiersze wydania pozostają w `source_rows`, historia pytań w `revisions`, historia opublikowanych plików w `asset_versions`.
6. Raport `data/import-report.json` zawiera identyfikatory dodane, zmienione, usunięte z publikowanego katalogu i przywrócone. Historia i próby pozostają w bazie także po usunięciu pytania z aktywnej puli. Ponowny import tego samego wydania zachowuje ostatni rzeczywisty raport zmian.

## Materiały przeglądarkowe

Oryginały znajdują się w `data/original/`. Zdjęcia JPEG są wyświetlane z oryginalnych bajtów. W wydaniu 07/2026 dwa obrazy o nazwach z rozszerzeniem JPG zawierają AVIF i WebP. Wersje dla przeglądarki tych obrazów zapisano jako PNG, sprawdzając zgodność wszystkich zdekodowanych pikseli. W obrazie Wyprzedzanie9.jpg indeks MPO wskazuje drugą fotografię poza końcem pliku MI. W kopii WWW pominięto wadliwy segment indeksu MPF i zachowano oryginalny strumień JPEG głównego zdjęcia. Nie rekonstruowano brakującej fotografii pomocniczej. Zdjęcie bez odrębnej wersji ma identyczną ścieżkę i sumę oryginału oraz publikowanej kopii.

Filmy w `data/web/` używają MP4/H.264 z metadanymi na początku pliku. FFmpeg zachowuje ścieżki dźwiękowe i przelicza niemonotoniczne znaczniki czasu starszego audio do AAC. Klatki zachowują kolejność i pełny kadr. Przy wymiarach nieparzystych enkoder dostaje jeden dodatkowy piksel na krawędzi. Importer dekoduje źródło i wynik, porównuje wymiary, liczbę klatek, czas trwania z tolerancją 250 ms oraz ostatnią klatkę. Dla ostatniej klatki sprawdza średnią bezwzględną różnicę luminancji po zmniejszeniu do 32 × 24. Próg 8/255 dopuszcza różnicę wynikającą z kompresji. Wyniki dla poszczególnych plików znajdują się w `assets.details`.

Domyślny enkoder programowy to libx264. Na macOS opcjonalnie ustaw `PRAWKO_VIDEO_ENCODER=videotoolbox`, aby użyć kodowania sprzętowego. Importer wykorzystuje PyAV oraz Pillow, gdy znajdują się w interpreterze. Przy tym imporcie użyto Pythona 3.12 z PyAV 19.0.2 i Pillow 13.0.0. Wersje szybkiej ścieżki zapisano w pliku requirements-media.txt. W oddzielnym środowisku Pythona można je zainstalować przez `python -m pip install -r importer/requirements-media.txt`. Standardowa ścieżka bez tych bibliotek korzysta z ffmpeg i ffprobe. Ponowienie samej kontroli i przygotowania dla aktywnego wydania jest możliwe następującą komendą.

```sh
python3 -m importer.media --workers 4 data/cache/mi1.zip data/cache/mi2.zip
```

Na macOS można dodatkowo użyć natywnego dekodera AVFoundation. Pierwsza partia sprawdzona tym dekoderem objęła dziesięć pełnych konwersji, w tym film 1920 × 1080. Bieżące pokrycie dekoderami podaje video_decoder_counts w raporcie. Kontrola odczytuje wszystkie prezentowane klatki, czas i obraz końcowy. Rozpoznaje klatkę pokrycia dodawaną przez Apple przed pierwszą próbką MP4, gdy lista edycji opóźnia rozpoczęcie filmu. Wynik widać jako `web.decoder = AVFoundation` w danych medium. To sprawdzenie dekodera systemowego macOS.

```sh
mkdir -p data/cache/bin
clang -O3 -Wno-deprecated-declarations -fobjc-arc -framework AVFoundation -framework CoreMedia -framework CoreVideo -framework Foundation importer/apple_qc.m -o data/cache/bin/apple-media-check
export PRAWKO_APPLE_DECODER="$PWD/data/cache/bin/apple-media-check"
```

Polecenie weryfikuje zapisany rozmiar i sumy plików używanych ponownie oraz naprawia uszkodzony cache z oryginalnego archiwum. Opcja `--force` wymusza ponowne przygotowanie każdego materiału. Przy braku miejsca można przenieść całość danych i użyć `--data`. W trakcie pracy potrzebne jest miejsce na pobrane ZIP, oryginały materiałów B, MP4 i pliki tymczasowe. Sam główny ZIP 07/2026 zajmuje 9 479 407 818 bajtów.

Kontrole techniczne i częściowy stan opisuje raport importu. Wartości `ready`, `missing` i `error` dotyczą unikalnych wymaganych nazw. Pytania bez źródłowego medium zostały policzone odrębnie w `media_types.none`.

## Testy importera

```sh
python3 -m unittest discover -s tests -p 'test_import*.py' -v
```

Testy obejmują wznawianie częściowych pobrań, odrzucanie niepoprawnego Content-Range, odnowienie uszkodzonej kopii w cache, awarię materiału w kandydującym wydaniu, ponowienie importu, tokenizację kategorii, status arkusza, puste wiersze, powtarzający się tekst, wersjonowanie, rollback, odbudowę uszkodzonej kopii MP4 i rozpoznawanie niekompletnego manifestu. Testy integracyjne korzystają z lokalnego XLSX 07/2026, zdjęcia oraz rzeczywistego filmu z drugiej paczki. Testy oznaczają te przypadki jako pominięte, jeśli pliki źródłowe są niedostępne.
