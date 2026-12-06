# Prawko B

Aplikacja do nauki teorii prawa jazdy kategorii B na pytaniach Ministerstwa Infrastruktury. Działa na telefonie i komputerze. Możesz ćwiczyć według tematu, powtarzać błędy, rozwiązać egzamin próbny lub pobrać zestaw z filmami do nauki offline.

Serwer napisano w języku Rust z użyciem Axum i Tokio. SQLite przechowuje pytania i postępy, a importer w Pythonie pobiera katalog oraz przygotowuje multimedia.

## Pierwsze uruchomienie

Z katalogu projektu wykonaj poniższe polecenia. Pierwszy import pobiera kilka gigabajtów materiałów i przetwarza filmy. Przerwany import możesz wznowić.

```sh
docker compose build
docker compose run --rm prawko python -m importer sync --workers 4
docker compose run --rm prawko python -m redakcja.sources
docker compose run --rm prawko python editorial.py resume
docker compose up -d
```

Otwórz [Prawko B na localhost](http://localhost:8765). Katalog `./data` przechowuje bazę, multimedia i Twój postęp. Do kolejnych uruchomień wystarczy `docker compose up -d`.

[Dostęp z telefonu, kopie i testy](docs/utrzymanie.md) · [Import katalogu](importer/README.md) · [Reguły nauki i egzaminu](learning-api.md)
