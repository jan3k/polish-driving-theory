# Polish Driving Theory

Prepare for Poland’s category B driving theory test using questions from the Ministry of Infrastructure. The app is in Polish and works on phones and computers. Practice by topic, revisit missed questions, take a mock exam, or download a question set with videos for offline study.

The Rust server uses Axum and Tokio. SQLite stores the questions and your progress. A Python importer downloads the question bank and prepares the media.

## Run locally

Run these commands from the repository root. The first import downloads several gigabytes and converts the videos. If the import is interrupted, rerun the same command to resume.

```sh
docker compose build
docker compose run --rm prawko python -m importer sync --workers 4
docker compose run --rm prawko python -m redakcja.sources
docker compose run --rm prawko python editorial.py resume
docker compose up -d
```

Open [localhost:8765](http://localhost:8765). The database, media, and your progress are stored in `./data`. On subsequent runs, start the app with `docker compose up -d`.

[Phone access, backups, and tests](docs/utrzymanie.md) · [Importing the question bank](importer/README.md) · [Study and exam rules](learning-api.md)
