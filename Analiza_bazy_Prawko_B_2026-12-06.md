# Aktualna baza teorii prawa jazdy B i projekt własnej platformy

Stan badania: **6 grudnia 2026 r.**  
Rekomendowany agent wykonawczy: **GPT-6.2 Astra, reasoning High**; osobny audyt trudnych fragmentów na wyższym poziomie, np. xhigh, jeśli klient go udostępnia.

## Wniosek

Najlepszym źródłem jest katalog i multimedia publikowane bezpośrednio przez Ministerstwo Infrastruktury. Na obu stronach MI w dniu badania podlinkowany był katalog **07/2026**. W samym pliku znajduje się **2135 pytań dla kategorii B** w głównym arkuszu. Można na tej podstawie zbudować własną platformę z oryginalnymi zdjęciami i filmami.

Trzeba osobno opracować działy tematyczne i wyjaśnienia. Oficjalny plik dostarcza klucz odpowiedzi, ale nie zawiera gotowego uzasadnienia każdej opcji.

Źródła: [MI — Prawo jazdy](https://www.gov.pl/web/infrastruktura/prawo-jazdy), [MI — Jak uzyskać prawo jazdy](https://www.gov.pl/web/infrastruktura/jak-uzyskac-prawo-jazdy).

## 1. Zidentyfikowane materiały

| Materiał | Wersja i rozmiar | Źródło |
|---|---|---|
| Katalog XLSX | KATALOG_dla_kandydatów_na_kierowców_072026.xlsx; 1 235 389 B | [Pobierz XLSX](https://www.gov.pl/attachment/a5c6c329-28a5-4274-a1a8-e2813f0a51bd) |
| Multimedia, część 1 | 9 479 407 818 B, około 9,48 GB | [Pobierz ZIP 1](https://www.gov.pl/pliki/mi/multimedia_do_pytan.zip) |
| Multimedia, część 2 | Multimedia_do_pytań_-_cz_2_ver20261016.zip; 60 270 905 B | [Pobierz ZIP 2](https://www.gov.pl/attachment/71d22a89-4c2d-4b08-9f47-99286bb0c964) |

Nagłówek HTTP Last-Modified katalogu: **30 lipca 2026, 11:04:29 UTC**. Dla drugiej paczki: **19 października 2026, 13:17:30 UTC**. To metadane plików, a nie dowód daty wdrożenia pytań w każdym WORD.

SHA-256 pobranego XLSX:

    1d569f59c48c1fb76afd95470b91062d7167305caef4f992a0ef9233dec23300

„Aktualny” oznacza tutaj **aktualnie podlinkowany publiczny katalog MI**. Nie uzyskano dostępu do wewnętrznych systemów losujących pytania w WORD. Data na stronie komercyjnej aplikacji i rok w jej nazwie nie stanowią dowodu nowszego wydania urzędowego.

## 2. Własne obliczenia na rzeczywistym pliku

Zliczono wiersze z ID i treścią. Kategorię B rozpoznano jako dokładny token w polu kategorii. Nie używano liczby wierszy arkusza ani dopasowania substringu.

| Zakres | Wynik |
|---|---:|
| Pytania w arkuszu „katalog”, wszystkie uprawnienia | 3518 |
| Pytania kategorii B w tym arkuszu | **2135** |
| B — pytania z filmem WMV | 1029 |
| B — pytania ze zdjęciem JPG/JPEG | 912 |
| B — pytania bez przypisanego medium | 194 |
| B — unikalne nazwy mediów | 1701 |
| Pytania w arkuszu „W trakcie weryfikacji”, wszystkie uprawnienia | 180 |
| B w arkuszu „W trakcie weryfikacji” | 164 |

Arkusz główny ma 3527 wierszy z nagłówkiem, ale osiem końcowych wierszy ma jedynie Lp. Stąd zliczenie wszystkich wierszy daje błędny wynik.

Według znormalizowanej kolumny zakresu B obejmuje 1750 podstawowych i 385 specjalistycznych. Według rzeczywistego klucza: 1748 pytań T/N i 387 ABC. Różnica wynika z opisanych poniżej sześciu niespójności.

To wyniki własnej analizy [pliku źródłowego MI](https://www.gov.pl/attachment/a5c6c329-28a5-4274-a1a8-e2813f0a51bd), nie deklaracje komercyjnego wydawcy.

### Sześć niespójności wymagających obsługi

| Oficjalne ID | Zakres zapisany w źródle | Format odpowiedzi |
|---|---|---|
| 3759, 3761, 13560, 13684 | PODSTAWOWY | ABC |
| 4600, 7462 | SPECJALISTYCZNY | TAK/NIE |

Dodatkowo występują różne wielkości liter, liczby zapisane jako tekst i literówka „Specajlistyczny”. Importer musi zachować surowe dane oraz raport transformacji. Rozbieżność formatu i zakresu nie oznacza sama w sobie, że klucz merytoryczny jest błędny.

W projekcie rekomenduję udostępnić te sześć pozycji w nauce z rzeczywistymi wariantami i informacją o niespójności, a wyłączyć z symulatora do czasu udokumentowanego rozstrzygnięcia. To decyzja projektowa, nie komunikat MI o wycofaniu tych pytań.

## 3. Weryfikacja multimediów

Odczytano centralne katalogi ZIP/ZIP64 przez HTTP Range. Pobrano około 290 kB metadanych archiwów, bez pobierania wielogigabajtowej zawartości.

| Paczka | Liczba plików |
|---|---:|
| Część 1 | 2636 |
| Część 2 | 15 |
| Razem | 2651 |

Wszystkie **1701 unikalnych referencji kategorii B** mają dokładne odpowiedniki nazw w paczkach. Dla całego katalogu znaleziono również wszystkie 2635 unikalnych referencji. Nie było potrzeby dopasowania podobnych nazw ani korekty wielkości liter.

**Granica sprawdzenia:** obecność nazw w spisach archiwów została potwierdzona. Nie sprawdzono CRC i dekodowalności każdego obrazu oraz filmu. Aplikacja musi wykonać te kontrole po pełnym pobraniu.

Filmów nie należy dołączać automatycznie do każdego pytania. Właściwe zachowanie to wyświetlenie materiału przypisanego w oryginale. Pytania bez medium nie są automatycznie niekompletne. Materiały WMV wymagają przygotowania i przetestowania wersji odtwarzanej w przeglądarkach.

Źródła danych do własnego porównania: [ZIP 1](https://www.gov.pl/pliki/mi/multimedia_do_pytan.zip), [ZIP 2](https://www.gov.pl/attachment/71d22a89-4c2d-4b08-9f47-99286bb0c964), [XLSX](https://www.gov.pl/attachment/a5c6c329-28a5-4274-a1a8-e2813f0a51bd).

## 4. Możliwość wykorzystania we własnej aplikacji

Znaleziono świeżą odpowiedź Ministerstwa Infrastruktury z **1 grudnia 2026 r.** na interpelację nr 16404. Pismo odczytano bezpośrednio z oficjalnego API Sejmu.

Ministerstwo przedstawia stanowisko, że zatwierdzone pytania wraz z przypisanymi multimediami są materiałami urzędowymi wyłączonymi spod ochrony prawa autorskiego. Wskazuje możliwość ich wykorzystania również komercyjnego bez uzyskiwania zgody, z uwzględnieniem warunków ponownego wykorzystania informacji sektora publicznego. Wskazana przez MI strona warunków wymaga uwzględnienia źródła i właściwych zasad ponownego użycia.

To istotne doprecyzowanie wobec starszych wątpliwości i ogólnej stopki gov.pl. Nie rozciąga się automatycznie na cudze autorskie komentarze, kursy i dodatkowe grafiki sprzedawane przez komercyjne serwisy.

Źródła: [oficjalna odpowiedź MI, strony 1–2](https://api.sejm.gov.pl/sejm/term10/interpellations/attachment/ATTE2EE2H/i16404-o1.pdf), [rejestr interpelacji w API](https://api.sejm.gov.pl/sejm/term10/interpellations/16404), [warunki ponownego wykorzystania MI](https://www.gov.pl/web/infrastruktura/ponowne-wykorzystanie-informacji-sektora-publicznego).

## 5. Co warto zaczerpnąć z istniejących platform

Sprawdzono publiczne opisy funkcji na stronach producentów. Nie kupowano dostępów i nie przeprowadzono pełnego audytu ich baz.

| Produkt | Przydatne inspiracje |
|---|---|
| Prawo Jazdy 360 | Pytania zapisane, błędne i bez odpowiedzi; wyszukiwanie po numerze/treści; statystyki. |
| ZdamyTo | Przejście całego działu i kolejne rundy wyłącznie błędnych pytań; nauka całej bazy działami. |
| IMAGE | Odrębne moduły nauki, egzaminu i trudnych pytań, komentarze oraz moduł skrzyżowań. |

Źródła: [Prawo Jazdy 360 — statystyki](https://www.prawo-jazdy-360.pl/statystyki), [ZdamyTo — opis nauki](https://www.zdamyto.com/info/jak-uczyc-sie-skutecznie), [IMAGE](https://imageprawojazdy.pl/).

Sprawdzono również repozytoria:
- [ston1x/egzaminlol](https://github.com/ston1x/egzaminlol): przykład własnego hostingu i konwersji WMV; README opisuje ograniczenia i planowany symulator.
- [szkocot/prawko](https://github.com/szkocot/prawko): przykład PWA; README deklaruje inną liczebność katalogu oraz listę brakujących mediów, więc nie stanowi wzorca bieżącej kompletności.
- [dpurge/prawo-jazdy](https://github.com/dpurge/prawo-jazdy): archiwalny importer do Anki, repozytorium zarchiwizowane w 2021 r.

Repozytoria mogą być inspiracją techniczną po sprawdzeniu licencji kodu. Podstawą danych powinien pozostać aktualny import MI.

## 6. Projekt nauki

Najważniejsze funkcje:
- cała baza po kolei i losowo bez powtórzeń;
- jeden temat, wiele tematów i wszystkie tematy w ramach B;
- miks równomierny po pytaniach oraz osobno zrównoważony między tematami;
- zestawy własne: liczba pytań, punkty, format, media, stan nauki i limit czasu;
- błędy, zgadnięcia, niepewne odpowiedzi i powtórki w odstępach czasu;
- kontynuacja sesji, notatki, ulubione, wyszukiwanie, eksport i kopie postępu;
- symulator egzaminu z osobnymi zasadami czasu i mediów.

Przydatne wyróżniki:
- zaznaczenie pewności przed pokazaniem odpowiedzi;
- wyjaśnienie każdej opcji, nie tylko litery klucza;
- kluczowy moment filmu i szczegół zdjęcia wskazany po odpowiedzi;
- zweryfikowane porównania podobnych pytań;
- plan do daty egzaminu i pakiety offline na wybrane tematy;
- widok zmian bazy i ponowna nauka zmienionych pytań.

To rekomendacje projektowe. Nie należy zamieniać ich w obietnicę gwarantowanego zdania.

## 7. Symulator i wyjaśnienia — warunki jakości

| Część egzaminu | Liczba pytań | Rozkład punktów |
|---|---:|---|
| Podstawowa | 20 | 10×3, 6×2, 4×1 |
| Specjalistyczna | 12 | 6×3, 4×2, 2×1 |

Standardowy egzamin jednej kategorii trwa 25 minut, daje maksymalnie 74 punkty i jest zaliczany od 68. Podstawowe pytania mają 20 s czytania i 15 s odpowiedzi; specjalistyczne 50 s łącznie. Można zmienić odpowiedź na aktualnym pytaniu przed zatwierdzeniem/upływem czasu. Nie można wrócić po przejściu dalej. WORD Poznań opisuje jednokrotną projekcję filmu z pozostawioną stopklatką.

Szczegółową sekwencję odliczania przy filmie należy potwierdzić podczas implementacji; samo 20+15 nie dowodzi, że każdy film zamyka się w 35 s całego pytania.

Źródła: [WORD Katowice](https://word.katowice.pl/egzaminy-na-prawo-jazdy/egzamin-teoria/), [WORD Poznań](https://www.word.poznan.pl/egzaminy/teoretyczny/), [§ 19 rozporządzenia](https://eli.gov.pl/api/acts/DU/2023/2659/text.html). Sprawdzono też akty zmieniające [2024/56](https://eli.gov.pl/api/acts/DU/2024/56/text.html) i [2025/696](https://api.sejm.gov.pl/eli/acts/DU/2025/696/text.pdf): nie zmieniają powyższych reguł § 19.

Wyjaśnienia powinny powstawać na podstawie właściwych przepisów i źródeł merytorycznych oraz rzeczywistych zdjęć/filmów. Muszą odróżniać szkic AI, sprawdzenie względem źródła i recenzję człowieka. Odpowiedź urzędowa nie może być zastępowana opinią modelu. Jeśli przepis i klucz wydają się sprzeczne, aplikacja powinna zgłosić problem do analizy.

## 8. Zalecenie wykonawcze

Dla tego zakresu proponuję **High** jako ustawienie głównego agenta i ewentualnie **xhigh** dla niezależnego audytu. Najwięcej uwagi wymagają aktualność danych, poprawne media, reguły egzaminu i wiarygodność tysięcy objaśnień.

Responsywna aplikacja TypeScript/PWA, prosty backend, PostgreSQL, FFmpeg i Docker Compose odpowiadają potrzebie własnego hostingu. Uczenie ma działać bez bieżącego wywoływania płatnego LLM. Generowanie objaśnień powinno być wznawialnym etapem redakcyjnym z kontrolą źródeł i pokrycia.

Gotowy prompt jest osobnym plikiem. Nakazuje dostarczyć całą bazę, komplet mediów, wszystkie wymagane tryby, rzeczywiste liczniki opracowania treści oraz konkretny raport nierozstrzygniętych problemów.

