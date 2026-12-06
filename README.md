# Polish Driving Theory

Prepare for Poland’s category B driving theory test using questions from the Ministry of Infrastructure. The app is in Polish and works on phones and computers. Practice by topic, revisit missed questions, take a mock exam, or download a question set with videos for offline study.

The Rust executable runs the Axum server, imports the question bank, prepares media, manages editorial reviews, and backs up the SQLite database and media files. The browser interface uses JavaScript. FFmpeg handles media conversion and Poppler extracts text from source documents.

## Run locally

Run these commands from the repository root. The first import downloads several gigabytes and converts the videos. If the import is interrupted, rerun the same command to resume.

```sh
docker compose build
docker compose run --rm prawko import sync --workers 4
docker compose run --rm prawko sources
docker compose run --rm prawko editorial resume
docker compose up -d
```

Open [localhost:8765](http://localhost:8765). The database, media, and your progress are stored in `./data`. On subsequent runs, start the app with `docker compose up -d`.

Run `docker compose run --rm prawko --help` to see the maintenance commands.

To connect from a phone on the same Wi-Fi network, replace `127.0.0.1` under `ports` in `compose.yaml` with the computer’s Wi-Fi IP address. Set `PRAWKO_ORIGIN` in `.env` to the corresponding URL (for example, `http://192.168.1.10:8765`), run `docker compose up -d` again, and open that URL on your phone.

## Development

Write application logic and command-line tools in Rust. Keep source code free of comments and maintain all project documentation in English in this README.

Run `cargo test --locked` for the Rust test suite. For browser tests, build with `cargo build --locked`, then run `npm ci`, `npx playwright install chromium`, and `npm test -- --browser chromium` from `tests/browser` using Node.js 24 or later and an imported question bank.
