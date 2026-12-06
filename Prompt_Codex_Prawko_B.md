# Prompt dla Codex / GPT-6.2 Astra — własna platforma „Prawko B”

Ustawienie zalecane: GPT-6.2 Astra, reasoning HIGH. Jeśli środowisko umożliwia osobne ustawienie recenzenta, użyj XHIGH do kontroli importera, zasad egzaminu i jakości wyjaśnień. To rekomendacja organizacji pracy; korzystaj z poziomów faktycznie dostępnych w danym kliencie.

## 1. Zadanie i sposób pracy

Zbuduj i uruchom kompletną, responsywną platformę WWW/PWA do samodzielnej nauki polskiej teorii prawa jazdy kategorii B. Najważniejsza jest możliwość przerobienia KAŻDEGO pytania z aktualnie opublikowanego katalogu, z właściwym materiałem wizualnym, oficjalnym kluczem odpowiedzi oraz rzetelnym wyjaśnieniem po odpowiedzi.

Pracuj do uzyskania działającego produktu: zbadaj źródła, zaimportuj rzeczywiste dane, zaimplementuj backend i frontend, przygotuj treści, uruchom aplikację, sprawdź kluczowe scenariusze i udokumentuj wdrożenie. Nie kończ na planie, makiecie ani kilkunastu przykładowych pytaniach.

Najpierw przeczytaj instrukcje istniejącego repozytorium i sprawdź jego stan. Zachowaj pracę użytkownika. Jeśli repo jest puste, utwórz projekt. Podejmuj samodzielnie zwykłe, odwracalne decyzje implementacyjne. Zewnętrzną publikację i zakup usług traktuj jako odrębne zadania.

Jeśli możesz delegować, rozdziel pracę między import/wersjonowanie/mediów, backend/logikę nauki, frontend/UX oraz niezależną recenzję. Przed równoległymi zmianami uzgodnij model danych i kontrakty API; dopasuj liczbę agentów do możliwości środowiska. Wszyscy pracują na jednym kontrakcie i nie nadpisują sobie plików.

Interfejs i dokumentacja dla użytkownika: język polski. Domyślna kategoria uprawnień: B. „Wszystkie kategorie” w kreatorze zestawu oznacza wszystkie TEMATY w ramach B, a nie pytania na A, C i D.

## 2. Źródła i stan wyjściowy

Ponownie sprawdź aktualność źródeł w dniu wykonania. Poniższe dane zbadano 6 grudnia 2026 r.; nie traktuj podanych identyfikatorów plików ani liczebności jako niezmiennych.

Oficjalne źródła:

1. Strona MI:
https://www.gov.pl/web/infrastruktura/prawo-jazdy

2. Druga strona MI z katalogiem:
https://www.gov.pl/web/infrastruktura/jak-uzyskac-prawo-jazdy

3. Katalog aktualnie podlinkowany przez MI:
https://www.gov.pl/attachment/a5c6c329-28a5-4274-a1a8-e2813f0a51bd
Nazwa: KATALOG_dla_kandydatów_na_kierowców_072026.xlsx
SHA-256 z audytu:
1d569f59c48c1fb76afd95470b91062d7167305caef4f992a0ef9233dec23300

4. Multimedia, część 1:
https://www.gov.pl/pliki/mi/multimedia_do_pytan.zip

5. Multimedia, część 2:
https://www.gov.pl/attachment/71d22a89-4c2d-4b08-9f47-99286bb0c964
Nazwa odpowiedzi HTTP: Multimedia_do_pytań_-_cz_2_ver20261016.zip

6. Zasady egzaminu — WORD Katowice:
https://word.katowice.pl/egzaminy-na-prawo-jazdy/egzamin-teoria/

7. Zasady odtwarzania filmu — WORD Poznań:
https://www.word.poznan.pl/egzaminy/teoretyczny/

8. Rozporządzenie dotyczące egzaminowania — § 19, z uwzględnieniem aktualnych zmian:
https://eli.gov.pl/eli/DU/2023/2659/ogl
https://eli.gov.pl/api/acts/DU/2023/2659/text.html

9. Stanowisko MI z 1 grudnia 2026 r., odpowiedź na interpelację 16404:
https://api.sejm.gov.pl/sejm/term10/interpellations/attachment/ATTE2EE2H/i16404-o1.pdf
Ministerstwo uznaje zatwierdzone pytania wraz z powiązanymi multimediami za materiały urzędowe i wskazuje możliwość wykorzystania także komercyjnego bez uzyskiwania zgody, z zachowaniem warunków ponownego wykorzystania:
https://www.gov.pl/web/infrastruktura/ponowne-wykorzystanie-informacji-sektora-publicznego
Sprawdź ten dokument i aktualne warunki. Zachowaj pochodzenie i oznaczenie zmian technicznych. Nie zastępuj tego konkretnego stanowiska samą ogólną stopką portalu. Autorskie wyjaśnienia konkurencyjnych platform są odrębnymi materiałami.

Własne obliczenia wykonane na XLSX wskazały:
- arkusz „katalog”: 3518 pytań dla wszystkich uprawnień, w tym 2135 z dokładnym tokenem B;
- arkusz „W trakcie weryfikacji”: 180 pytań, w tym 164 dla B — poza aktywną pulą;
- B: 1029 pytań z referencją do WMV, 912 do JPG/JPEG, 194 bez medium;
- 1941 referencji kategorii B wskazuje 1701 unikalnych mediów;
- wszystkie te 1701 nazw odnaleziono dokładnie w centralnych katalogach obu ZIP; nie był to test dekodowania każdego pliku;
- archiwum główne ma 9 479 407 818 B, dodatkowe 60 270 905 B;
- nie ma gotowych wyjaśnień ani oficjalnej kolumny działów tematycznych.

Datę wydania katalogu, datę modyfikacji pliku i datę ostatniego skutecznego sprawdzenia źródła przechowuj osobno. Katalog z lipca może używać paczki mediów zaktualizowanej w październiku. Nie przedstawiaj daty pobrania jako daty nowego wydania bazy.

## 3. Import i model danych

Najpierw obejrzyj rzeczywisty XLSX; nie zgaduj kolumn. Kluczowe pola to Numer pytania, Pytanie, Odpowiedź A/B/C, Poprawna odp, Media, Zakres struktury, Liczba punktów, Kategorie. Są również tłumaczenia i referencje PJM. Zachowaj je w danych źródłowych; polski UI jest priorytetem.

Wymagania:
- Zachowaj surowy rekord, ID urzędowe, dokładną treść, kolejność odpowiedzi i oficjalny klucz.
- Kategorie tokenizuj; B musi oznaczać dokładnie B, nie substring występujący w B1/B+E.
- Arkusz weryfikowany importuj najwyżej do rejestru diagnostycznego ze statusem under_review.
- Pomijaj wiersze z samym Lp bez ID i treści. Nie licz pytań przez liczbę wierszy arkusza.
- Oddziel zakres egzaminacyjny, format odpowiedzi i autorski temat.
- Normalizuj technicznie wielkość liter, typy liczb i znane warianty pisowni, zachowując raw oraz jawne reguły transformacji.
- Katalog zawiera m.in. wariant „Specajlistyczny”. Nie stosuj niekontrolowanego zgadywania wartości.
- Nie deduplikuj po samym tekście: dwa urzędowe ID mogą mieć identyczne pytanie i inne media.
- Import ma być idempotentny, transakcyjny, z wersją wydania, checksumami i raportem błędów.
- Aktualizację najpierw przygotuj i zwaliduj, potem aktywuj atomowo; awaria nie może usuwać działającej bazy.
- Twórz rewizję po istotnej zmianie pytania, klucza lub materiału. Historia odpowiedzi musi wskazywać konkretną rewizję.
- Zmiana pytania unieważnia aktualność powiązanego wyjaśnienia i oznacza potrzebę ponownej nauki bez kasowania historii.
- Pokazuj dodane, zmienione, usunięte z bieżącego katalogu i przywrócone pytania.
- Brak pytania w nowym pliku oznacz jako usunięcie z publikowanego katalogu, nie jako udowodnione wycofanie z każdego systemu WORD.

Znane niespójności w zbadanym wydaniu:
- 3759, 3761, 13560, 13684: zakres PODSTAWOWY, ale odpowiedzi A/B/C;
- 4600, 7462: zakres SPECJALISTYCZNY, ale odpowiedź T/N.
Wykrywaj takie przypadki regułą, nie tylko listą ID. Przechowuj officialScopeRaw, normalizedScope i answerKind oddzielnie. Nie zmieniaj oficjalnego klucza ani nie poprawiaj po cichu zakresu. Udostępnij te pytania w nauce w formacie wynikającym z rzeczywistych wariantów i klucza, z informacją o niespójności. Do czasu udokumentowanego rozstrzygnięcia wyklucz je z symulatora, jawnie podając liczbę wyłączeń. Zachowaj je w liczniku pokrycia całej bazy.

Minimalne encje: SourceRelease, Question, QuestionRevision, MediaAsset, DataIssue, Topic, QuestionTopic, ExplanationRevision, SourceReference, StudySession, SessionQuestion, Attempt, ReviewState, Bookmark, Note. Możesz scalić tabele, jeśli nie tracisz wersjonowania, historii ani rozróżnienia danych urzędowych i własnych.

## 4. Multimedia

Pobierz materiały z obu oficjalnych paczek. Zadbaj o wznawianie dużych pobrań, kontrolę miejsca i cache; nie pobieraj ponownie całego archiwum przy każdym starcie. Dodaj możliwość importu lokalnego XLSX/ZIP, jeśli zdalny serwer jest niedostępny.

Dopasowuj po dokładnej referencji. Ewentualna normalizacja Unicode i case musi wykrywać kolizje; nie wybieraj podobnego pliku na podstawie podobnej nazwy.

Po pobraniu sprawdź integralność archiwów, obecność plików, typ i dekodowalność. Odróżniaj „pytanie źródłowo bez medium” od „brakuje wymaganego medium”. Raportuj oba przypadki odrębnie.

Filmy WMV przygotuj przez FFmpeg do formatu sprawdzonego w przeglądarkach, np. MP4/H.264 z odpowiednimi parametrami odtwarzania. Zachowaj oryginał, checksumę, relację oryginał–wersja przeglądarkowa i pełny kadr. Nie zmieniaj sekwencji zdarzeń ani nie usuwaj elementów sytuacji. Zweryfikuj obraz, długość i poprawne końcowe klatki po konwersji.

Obsłuż HTTP Range dla wideo, pełny ekran, object-fit: contain oraz prawidłowe proporcje. Nauka pozwala na pauzę, przewijanie, zmianę prędkości i ponowne odtworzenie; egzamin ma osobne ograniczenia.

Nie dorabiaj fikcyjnego zdjęcia/filmu do pytania, które ich nie zawiera. Własny pomocniczy schemat można dodać po odpowiedzi i oznaczyć jako ilustrację edukacyjną. Nie zastępuje on materiału egzaminacyjnego.

Brak lub błąd ładowania medium nie może naliczyć uczniowi błędnej odpowiedzi. Przy symulacji sprawdź gotowość materiału przed fazą, która go wymaga; obsłuż awarię jako błąd techniczny.

## 5. Tematy i zestawy

Opracuj autorski podział, np.: znaki ostrzegawcze; zakazu i nakazu; informacyjne; oznakowanie poziome; sygnalizacja i kierowanie ruchem; pierwszeństwo, skrzyżowania i ronda; piesi i rowerzyści; tramwaje; manewry i wyprzedzanie; prędkość, odstęp i hamowanie; zatrzymanie i parkowanie; oświetlenie, pogoda i widoczność; przejazdy kolejowe, autostrady i tunele; stan techniczny i wyposażenie; pasażerowie i ładunek; pierwsza pomoc i zdarzenia; obowiązki kierowcy; ekonomiczna jazda.

Każde pytanie powinno mieć główny temat i opcjonalne tagi. Przypisania zapisuj trwale, pozwól je poprawić i wskazuj ich pochodzenie. Przy pytaniach sytuacyjnych klasyfikacja wymaga analizy właściwych mediów. Nie udawaj kompletnej klasyfikacji, jeśli pytania utknęły w „Inne”; pokaż licznik wymagających opracowania.

Zaimplementuj:
1. Cała baza po kolei — stabilna kolejka wszystkich aktywnych B, wznowienie miejsca.
2. Cała baza losowo — bez duplikatów do wyczerpania puli.
3. Jeden temat.
4. Kilka wybranych tematów — suma zbiorów bez podwójnego pytania.
5. Miks wszystkich tematów: losowanie równomierne po pytaniach.
6. Miks zrównoważony: porównywalna liczba pytań z każdego głównego tematu.
7. Tylko nowe, błędne, niepewne, zgadnięte, zapisane lub wymagające powtórki.
8. Własny zestaw i zapisane konfiguracje.
9. Zaliczenie działu: najpierw cały dział, potem tylko błędne/niepewne aż do zaliczenia; wynik pierwszego podejścia zachowaj oddzielnie.
10. Egzamin próbny.

Kreator: temat/tematy/wszystkie, liczba 10/20/32/50/100/wszystkie, format TAK/NIE lub ABC, punkty, typ medium, stan nauki, kolejność oraz czas włączony/wyłączony. Pokaż liczbę dostępnych pozycji przed startem i uczciwie obsłuż zbyt małą pulę. Równomierny miks tematów używa głównego tematu, aby wielotagowe pytania nie miały sztucznie większej szansy.

## 6. Ekran pytania

Przed odpowiedzią: treść, oryginalne medium, właściwe warianty, numer w sesji i opcjonalna pewność „wiem / waham się / zgaduję”. Nie sugeruj rozwiązania kolorem, tooltipem, opisem dostępności ani automatycznym zaznaczeniem.

Po świadomym zatwierdzeniu w nauce pokaż:
- wybraną i poprawną odpowiedź;
- krótką przyczynę;
- „Dlaczego tak?” i „Dlaczego nie?”; dla ABC wyjaśnienie każdej możliwości;
- szczegół zdjęcia/filmu decydujący o odpowiedzi, jeżeli ma znaczenie;
- zasadę do zapamiętania i istotny wyjątek;
- źródło oraz stan weryfikacji opracowania;
- zakładkę, notatkę, ponowną naukę i zgłoszenie problemu.

Pozwól zrozumieć błąd przed przejściem dalej. W egzaminie wynik pytania i wyjaśnienia są dostępne dopiero po zakończeniu całej sesji.

## 7. Wyjaśnienia dla całej bazy

To obowiązkowy etap treściowy projektu. Celem jest opracowanie KAŻDEGO aktywnego pytania B, nie tylko kilku przykładów. Oficjalny klucz i autorskie wyjaśnienie to odrębne dane.

Dla każdego pytania:
- korzystaj z aktualnego przepisu w ELI/ISAP lub właściwego pierwotnego źródła merytorycznego;
- zapisz identyfikator aktu, konkretną jednostkę, URL, datę obowiązywania i weryfikacji, kiedy pytanie rzeczywiście wynika z prawa;
- dla pierwszej pomocy, fizyki czy obsługi pojazdu dobierz źródło odpowiadające zagadnieniu; nie wymyślaj artykułu prawnego;
- powiąż wyjaśnienie z dokładną rewizją pytania i mediów;
- analizuj rzeczywisty obraz i cały przebieg filmu, jeśli bez niego nie można rozstrzygnąć sytuacji; sam tekst „Czy w tej sytuacji...” nie wystarcza;
- wyjaśnij, dlaczego poprawna opcja pasuje i co jest błędne w każdej pozostałej;
- nie dopisuj faktów niewidocznych na materiale ani fikcyjnych cytatów;
- nie kopiuj płatnych opracowań konkurencji.

Zbuduj wznawialny proces wsadowy: pobranie źródeł → szkic → walidacja cytowań i zgodności z kluczem → niezależna recenzja → zapis wyniku. Dodaj checkpointy po partiach, raport kosztów/czasu, import i eksport opracowań. Nie uruchamiaj płatnego API bez istniejącego upoważnienia i limitu kosztu; wykorzystuj możliwości już udostępnionego środowiska. Uczenie i egzamin muszą działać bez klucza LLM.

Statusy muszą odróżniać: brak, szkic AI, sprawdzone względem źródeł, recenzja człowieka, sporne, nieaktualne. Drugi agent nie może nadawać etykiety recenzji eksperckiej człowieka. Zachowuj historię zmian i identyfikację rodzaju recenzenta.

Jeżeli nie możesz potwierdzić konkretnego wyjaśnienia, pokaż prawdziwy klucz i jawny status braku/sporu. Zapisz ID oraz brakujące dowody do kolejki opracowania. Nie zastępuj wyjaśnienia ogólnikiem „tak mówią przepisy”. Rozbieżności źródeł z kluczem zgłaszaj; nie zmieniaj samodzielnie odpowiedzi MI.

Mierz osobno pokrycie wyjaśnieniami i ich poziom weryfikacji. Nie deklaruj kompletnego opracowania treści, gdy istnieją puste szablony. Działający program z 20 wyjaśnieniami nie realizuje całego celu.

Warunek content_complete=true: każde aktywne pytanie B ma aktualne, niepuste, sprawdzone względem źródeł wyjaśnienie poprawnej i każdej błędnej opcji; żadna pozycja nie pozostaje brakująca, w szkicu, nieaktualna ani sporna. Wyłączenie pytania z symulatora nie usuwa go z tego mianownika. human_reviewed_count raportuj niezależnie. Przy nierozstrzygniętych pozycjach można udostępnić działającą aplikację, lecz oznacz opracowanie treści jako częściowe i podaj listę ID, przyczyny oraz komendę wznowienia pracy.

## 8. Powtórki i statystyki

Zapisuj każdą próbę z rewizją pytania, odpowiedzią, wynikiem, czasem, pewnością, trybem oraz informacją o podpowiedzi. Ponowiony request/podwójny klik nie może dodawać dwóch prób.

Rozdziel: pytania zobaczone, unikalnie rozwiązane, zaliczone w pierwszej próbie, opanowane według jawnej reguły i należne do powtórki. Licznik pokrycia ma pełny mianownik aktywnej bazy B i jawnie pokazuje pozycje z problemami, a nie ukrywa ich dla uzyskania 100%.

Zaimplementuj prosty, testowalny harmonogram powtórek w odstępach czasu. Możesz użyć sprawdzonej biblioteki lub opisanej heurystyki, np. 1/3/7/14/30 dni; błędy i zgadnięcia wracają wcześniej. Jawnie opisz algorytm i kryterium opanowania, np. kilka poprawnych prób w oddzielnych dniach bez podpowiedzi. To definicja produktu, nie gwarancja trwałej pamięci.

Pokaż na pulpicie:
- kontynuację nauki;
- zaległe powtórki i nowe pytania;
- pokrycie całej bazy i działów;
- słabe tematy i błędy popełnione mimo dużej pewności;
- historię oraz wyniki egzaminów;
- liczbę dodanych/zmienionych pytań od ostatniej nauki.

Dodaj opcjonalną datę egzaminu i realistyczny dzienny cel. Nie pokazuj fikcyjnego prawdopodobieństwa zdania. Zaliczenie po natychmiastowych powtórkach nie zastępuje wyniku pierwszego podejścia ani egzaminu.

## 9. Symulator egzaminu

Zweryfikuj aktualny § 19 i instrukcje WORD. Dla standardowego egzaminu jednej kategorii implementuj:
- 20 pytań podstawowych: 10 po 3 pkt, 6 po 2 pkt, 4 po 1 pkt;
- 12 specjalistycznych: 6 po 3 pkt, 4 po 2 pkt, 2 po 1 pkt;
- maksymalnie 74 pkt, zaliczenie od 68, 25 minut;
- podstawowe: 20 s czytania i 15 s odpowiedzi; specjalistyczne: 50 s łącznie;
- jedną odpowiedź, możliwość zmiany na aktualnym pytaniu do zatwierdzenia/upływu czasu;
- po przejściu dalej brak powrotu; brak odpowiedzi daje 0 pkt;
- jednokrotne odtworzenie filmu i pozostawienie stopklatki według potwierdzonej procedury;
- brak podpowiedzi i wyjaśnień w trakcie, pełny raport po zakończeniu.

Oddziel fazy czytania, prezentacji materiału, odpowiedzi i zatwierdzenia w testowalnej maszynie stanów. Zweryfikuj szczegółową relację czasu filmu do faz; nie zakładaj, że każde pytanie filmowe trwa dokładnie 35 sekund. Dokumentuj niepotwierdzone szczegóły i nie reklamuj symulatora jako identycznego 1:1 z systemem WORD bez dowodów.

Zegar ma działać poprawnie po przełączeniu karty w tło. Opisz zachowanie po odświeżeniu i przy przerwaniu połączenia. Tryb z celowo zmniejszoną pulą lub innymi parametrami oznacz jako trening, nie pełny egzamin.

## 10. Użyteczne dodatki

Po uruchomieniu rdzenia zrealizuj:
- zapisane zestawy i wyszukiwanie po numerze/treści;
- notatki, ulubione, przycisk „nie rozumiem”;
- „pułapka w pytaniu” po odpowiedzi: możesz/musisz, zawsze/wyjątek — tylko gdy analiza to uzasadnia;
- zweryfikowane pary podobnych pytań z wyjaśnieniem różnicy;
- powrót do istotnego momentu filmu po odpowiedzi, gdy istnieje sprawdzony timestamp;
- eksport/import postępów i kopię zapasową;
- PWA oraz pobieranie wybranych zestawów offline z widocznym rozmiarem i możliwością usunięcia.

Offline nie może automatycznie pobierać całej kolekcji filmów. Utrwalaj kolejkę prób ze stabilnymi ID i synchronizuj bez duplikatów. Oznacz datę pakietu offline; po powrocie sieci wykryj nieaktualne pytania i wyjaśnienia.

## 11. UX

Priorytetem jest nauka na telefonie i komputerze, w tym Safari na iPhonie. Czytelny, kompaktowy układ, duże przyciski, pełny kadr materiału, jasny/ciemny motyw i sensowna nawigacja klawiaturą.

Główne widoki: pulpit, tematy, kreator zestawu, nauka, egzamin, podsumowanie, przegląd całej bazy, statystyki, ustawienia i chroniony panel danych/wyjaśnień.

Na telefonie odpowiedzi mają być łatwe do kliknięcia i nie zasłaniać zdjęcia/filmu. Zadbaj o fokus, kontrast, reduced motion i dostępne etykiety. Diagnostykę importera trzymaj w panelu administracyjnym; uczeń powinien widzieć tylko informacje pomagające mu uczyć się lub rozumieć brak treści.

## 12. Proponowany stos i uruchomienie

Jeśli repo nie narzuca stosu, użyj TypeScript, React + Vite/PWA, prostego backendu Node/Fastify, PostgreSQL, jednego ORM (np. Drizzle), walidacji schematów i FFmpeg w procesie importu. Alternatywny spójny monolit jest dopuszczalny z krótkim uzasadnieniem. Sprawdź bieżące stabilne wersje i oficjalną dokumentację; utrwal zależności lockfile.

Docker Compose: aplikacja, baza i trwały wolumen mediów. Importer może być komendą/jednorazowym zadaniem. Zacznij od jednego właściciela, trwałych postępów na serwerze i chronionego panelu administracyjnego, bez publicznej rejestracji. Domyślne lokalne uruchomienie nie powinno udostępniać edycji danych całemu Internetowi.

Oddziel kod od wielogigabajtowych materiałów. Dodaj .env.example bez sekretów, migracje, healthcheck, instrukcję kopii bazy i mediów oraz uruchamiania za reverse proxy. Nie wymagaj dodatkowych usług chmurowych do podstawowej nauki.

## 13. Aktualizowanie bazy

Dodaj komendę sprawdzenia źródła i panel „Sprawdź aktualizację”. Odkrywaj bieżące linki na oficjalnej stronie, porównuj checksumy, przedstawiaj różnice i uruchamiaj walidację przed aktywacją. Rozpoznawaj osobne aktualizacje XLSX i paczek mediów.

Zmiany prawa wymagają ponownego sprawdzenia powiązanych wyjaśnień. Sama niezmieniona suma XLSX nie dowodzi aktualności autorskiego komentarza prawnego. Pokaż ostatnie skuteczne sprawdzenie, awarię sprawdzania i zaległe opracowania bez zmieniania daty na udawaną aktualizację.

## 14. Testy akceptacyjne

Wykonaj sensowne testy importera, doboru pytań, punktacji i trwałości postępów oraz kilka ścieżek E2E. Najważniejsze przypadki:

- ten sam import dwa razy nie tworzy duplikatów;
- B1/B+E bez tokenu B oraz under_review nie trafiają do aktywnej puli B;
- puste wiersze nie zwiększają liczebności;
- zachowane są odrębne ID z identycznym tekstem;
- wykrywane są niespójności zakresu/formatu i brakujące media;
- nieudana aktualizacja nie zmienia poprzedniej aktywnej bazy;
- nowa rewizja nie psuje historii i unieważnia stare opracowanie;
- pełna kolejka losowa odwiedza każde pytanie dokładnie raz;
- wiele tematów nie duplikuje pozycji;
- egzamin ma rozkład 20+12 i sumę 74; 67 nie zalicza, 68 zalicza, timeout daje 0;
- zmiana odpowiedzi działa do zatwierdzenia, później jest zablokowana;
- materiał/wyjaśnienie nie zdradza odpowiedzi przed właściwą fazą;
- awaria filmu nie zapisuje uczniowi błędu;
- double submit i synchronizacja offline nie duplikują prób;
- nauka wznawia się z prawidłowego miejsca po odświeżeniu;
- import/eksport postępów zachowuje historię;
- rzeczywisty film odtwarza się, a zdjęcie nie jest obcięte na małym ekranie.

Sprawdź działanie na prawdziwych materiałach z katalogu, nie tylko mockach. Jeżeli nie masz fizycznego iPhone'a, opisz zakres testów WebKit i nie deklaruj testu na urządzeniu.

## 15. Kolejność realizacji i warunek ukończenia

1. Audyt źródeł i projekt danych.
2. Import całej rzeczywistej puli B i przygotowanie mediów.
3. Działający przepływ nauki z zapisem postępu.
4. Tematy, wszystkie warianty zestawów, powtórki i egzamin.
5. Wsadowe opracowanie wyjaśnień dla całej puli oraz raport jakości.
6. Dodatki, offline, integracja, testy i dokumentacja.

Przechowuj stan zadań i checkpointy, aby wznowić pracę bez utraty wyników. Po każdym etapie aktualizuj faktyczne liczniki kompletności.

Na końcu oddaj kod, działającą lokalnie aplikację, instrukcję uruchomienia, raport źródeł/importu/mediów, opis algorytmu nauki, wyniki testów i raport wyjaśnień według statusów. Podaj rzeczywiste liczby pytań, przypisanych tematów, gotowych mediów, wyjaśnień i nierozstrzygniętych problemów.

Rozróżnij ukończenie techniczne, kompletność treści i poziom recenzji. Zakończenie samego interfejsu nie jest ukończeniem projektu. Jeśli rzeczywisty brak dostępu do źródła, multimediów lub autoryzowanego narzędzia blokuje część opracowań, opisz konkretny brak, zachowaj wyniki i nie zastępuj go fikcyjną treścią.

