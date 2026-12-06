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

To connect from a phone on the same Wi-Fi network, replace `127.0.0.1` under `ports` in `compose.yaml` with the computer’s Wi-Fi IP address. Set `PRAWKO_ORIGIN` in `.env` to the corresponding URL (for example, `http://192.168.1.10:8765`), run `docker compose up -d` again, and open that URL on your phone.
