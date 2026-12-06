# Prawko B — raport odbioru

Stan na 06.12.2026, 15:56 CET. Aplikacja lokalna korzysta z całej opublikowanej puli B. Opracowanie wyjaśnień jest częściowe. [Uruchom aplikację](http://127.0.0.1:8765/) · [Instrukcja uruchomienia, aktualizacji i odtwarzania kopii](README.md)

## Katalog i materiały

| Kontrola | Wynik |
|---|---:|
| Rekordy z ID w arkuszu katalog, wszystkie uprawnienia | 3518 |
| Aktywne pytania z dokładnym tokenem B | 2135 |
| W trakcie weryfikacji, wszystkie / B | 180 / 164 |
| Wiersze katalogu z samym numerem porządkowym | 8 |
| Zakres podstawowy / specjalistyczny | 1750 / 385 |
| Format TAK–NIE / ABC | 1748 / 387 |
| Pytania filmowe / ze zdjęciem / źródłowo bez medium | 1029 / 912 / 194 |
| Referencje do mediów / unikalne nazwy | 1941 / 1701 |
| Gotowe filmy H.264 / obrazy | 921 / 780 |
| Gotowe wymagane nazwy / błędy dekodowania | 1701 / 0 |
| Klatki w 921 filmach źródłowych i ich wersjach MP4 | 217 926 w każdym zbiorze |
| Pozycje używane do losowania pełnego egzaminu | 2129 |

Wydanie XLSX ma oznaczenie **07/2026** i datę modyfikacji HTTP 30.07.2026. Druga paczka multimediów nosi oznaczenie 16.10.2026, a jej nagłówek HTTP wskazuje 19.10.2026. Ostatnie udane sprawdzenie katalogu i paczek nastąpiło 06.12.2026 o 15:39 CET. Obie strony MI odsyłały do tego samego XLSX, ale do różnych wersji drugiego archiwum. Użyto nowszej paczki powiązanej ze stroną „Prawo jazdy”. [Odczytane nagłówki i odnośniki](data/source-check.json) · [Katalog MI](https://www.gov.pl/web/infrastruktura/prawo-jazdy) · [Druga publikacja MI](https://www.gov.pl/web/infrastruktura/jak-uzyskac-prawo-jazdy)

| Plik źródłowy | Bajty | SHA-256 |
|---|---:|---|
| XLSX | 1 235 389 | `1d569f59c48c1fb76afd95470b91062d7167305caef4f992a0ef9233dec23300` |
| ZIP 1 | 9 479 407 818 | `626c650e549e1d01350e0a83764668e89ef145c9cfd3b9e200eacd73cccd66ca` |
| ZIP 2 | 60 270 905 | `658bd5bb481e8b1fe66afb435784241ffb045e5a3363a64fe6c23c17e5eb6361` |

Oba archiwa przeszły pełną kontrolę CRC wszystkich 2636 + 15 plików. Wszystkie wymagane nazwy dopasowano dokładnie. 1701 nazw odpowiada 1688 unikalnym zawartościom oryginalnym. Filmy przeszły dekodowanie źródła i kopii, kontrolę liczby klatek, wymiarów, czasu oraz różnicy ostatniej klatki. Dla 80 filmów w walidacji wykorzystano na macOS AVFoundation. Oryginały zachowano. Dwa obrazy zakodowane jako AVIF i WebP mają kopie PNG o zgodnych pikselach. Dla ID 13753 indeks MPO wskazuje poza koniec pliku MI. Dostępny główny obraz JPEG został zachowany i zweryfikowany. [Metoda kontroli](importer/README.md) · [Raport importu i wyjątków](data/import-report.json)

Arkusz weryfikowany jest dostępny diagnostycznie. W nauce zachowano wszystkie sześć niespójności zakresu i odpowiedzi. ID 3759, 3761, 13560 i 13684 mają urzędowy zakres podstawowy z wariantami ABC. ID 4600 i 7462 mają zakres specjalistyczny z odpowiedzią TAK/NIE. Pytania te pozostają w mianowniku pokrycia. Symulator omija je przy losowaniu.

## Wyjaśnienia i tematy

Status `content_complete` ma wartość **false**. 682 z 2135 pytań (31,9%) ma aktualne autorskie wyjaśnienie sprawdzone względem źródła. Liczba recenzji ludzkich wynosi 0. Przy braku potwierdzenia aplikacja pokazuje klucz MI i odpowiedni status.

| Pytania | Wszystkie | Sprawdzone źródłowo | Sporne | Pozostałe |
|---|---:|---:|---:|---:|
| Bez medium | 194 | 187 | 7 | 0 |
| Film | 1029 | 19 | 0 | 1010 |
| Obraz | 912 | 476 | 2 | 434 |

Baza publikacyjna zawiera 1444 brakujących opracowań, 0 opublikowanych szkiców i 0 pozycji oznaczonych jako nieaktualne. 9 spornych ID to **3418, 6375, 10898, 10899, 10931, 10994, 13562, 14062, 14063**. Przyczyny zapisano przy poszczególnych ID. Przykładowo w 3418 fotografia nie rozstrzyga, czy osoba odpowiadająca uczestniczyła w wypadku, a obowiązek z art. 44 zależy od tej okoliczności. [Pełna kolejka ID, rewizji, powodów i proponowanych źródeł](data/editorial-queue.json)

Wszystkie 2135 pytań mają temat. Aktywna pula obejmuje 25 działów. Pochodzenie każdego przypisania jest przechowywane oddzielnie. Pochodzenie według liczby pytań:

- reguła tekstowa v2 — 1423
- oględziny materiału i redakcja Codex — 500
- treść i kadry filmu – Codex — 160
- treść i fotografia – Codex — 39
- treść oraz warianty odpowiedzi – Codex — 12
- treść i oględziny zdjęcia – Codex — 1

Kwerendy dla wszystkich 2135 pytań mają checkpoint w tabeli `editorial_work`. Przygotowano indeks źródeł pierwotnych, proponowane jednostki i fragmenty. Dla pozostałych pozycji brakuje zweryfikowanego uzasadnienia każdej opcji, a dla scen zależnych od obrazu także potwierdzenia rozstrzygającego szczegółu. Dopasowanie słów w wyszukiwarce nie potwierdza przepisu. Prywatną propozycję można porównać z materiałem i kluczem pod urzędowym ID w panelu redakcji.

Próba lokalnego modelu obejmowała 8 pytań i 384 sekund generowania. Pięć odpowiedzi wróciło do sprawdzenia już na etapie porównania klucza, cytatu lub struktury. Trzy przeszły te kontrole, ale oględziny nadal ujawniały błędy merytoryczne, m.in. niewłaściwy przepis do sygnalizacji. Model pomylił też znaki zakazu na filmie 6016. Żaden wynik tej próby nie został automatycznie opublikowany. **Koszt płatnych wywołań API wyniósł 0 zł.** Ponowienie etapu redakcyjnego: `python3 editorial.py resume`. Aktualizacja wyszukiwania źródeł: `python3 -m redakcja.batch prepare`. Raport liczników: `python3 editorial.py report`.

Pełne archiwalne dokumenty i ich tekst umieszczono w `data/sources/`. Rejestr sprawdza krajowe akty oraz wykazy ich nowelizacji osobno od XLSX. Podczas ostatniej próby strona kampanii PLK zamiast artykułu zwróciła ekran weryfikacji dostępu. Zachowano wcześniejszy odczyt dokumentu, jego kontrolną sumę i datę ostatniej udanej kontroli. [Ostatnia kontrola podstaw merytorycznych](data/law-check.json)

## Odbiór techniczny

* Przeszło 35 testów automatycznych importu, nauki, egzaminu, wersjonowania, kopii postępu, zakresów HTTP i walidacji redakcyjnej. Dwukrotne `importer sync` na pełnym wydaniu zachowało 2135 rewizji i ten sam identyfikator aktywnego wydania. Niekompletne archiwum oraz uszkodzone medium w wydaniu kandydującym pozostawiły aktywny katalog bez zmiany.
* Pełny egzamin dobrał 32 różne pozycje za 74 punkty. Przetestowano oba wyniki graniczne (67 i 68), ograniczenia czasowe, brak zapisu błędu ucznia przy awarii medium, odświeżanie i końcową stopklatkę. Przyjętą interpretację relacji projekcji i czasu na odpowiedź opisuje [kontrakt nauki i egzaminu](learning-api.md).
* Google Chrome i WebKit przy rozmiarze 390 × 844 na macOS przeszły scenariusze nauki z prawdziwym JPG i MP4, zapisu po odświeżeniu, egzaminu oraz utraty rzeczywistego pliku. Zestaw offline i oczekująca próba przetrwały aktualizację service workera i ponowne otwarcie bez serwera. Po wznowieniu połączenia próba zsynchronizowała się raz. Testy obejmują chroniony panel i edytor, ponowienie po awarii oraz przejście przez pełny widok filmu. Fizyczny iPhone nie był dostępny. [Scenariusze E2E](tests/browser_e2e.py)
* Zbudowano obraz Docker, uruchomiono go na niezależnej kopii SQLite, sprawdzono healthcheck, liczebność katalogu i odpowiedź HTTP 206 z fragmentem rzeczywistego MP4. Na hoście działa serwer lokalny na porcie 8765. Podczas odbioru dane użytkownika pozostały początkowe.
* Odtworzono kopię całej instancji zawierającą 2135 pytań. Wszystkie 1701 par ścieżek do oryginału i wersji WWW były obecne. Dodatkowo sprawdzono obie sumy SHA-256 dla 25 par, a SQLite potwierdził integralność.

[Instrukcja ponowienia testów](README.md#testy) · [Źródło przepisów egzaminacyjnych](https://eli.gov.pl/eli/DU/2023/2659/ogl) · [Instrukcja WORD Poznań](https://www.word.poznan.pl/egzaminy/teoretyczny/)
