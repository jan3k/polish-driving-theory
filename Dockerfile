FROM rust:1.94.0-slim-bookworm@sha256:a86cada82e36ebd7a9bffed7548792c55a952fdb20718eea9278a936bcb76e62 AS rust-deps
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked && rm src/main.rs

FROM rust-deps AS rust-build
COPY src/ src/
COPY redakcja/ redakcja/
RUN touch src/main.rs && cargo build --release --locked

FROM python:3.13-slim@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg curl ca-certificates tzdata && rm -rf /var/lib/apt/lists/*
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust-build /build/target/release/prawko /usr/local/bin/prawko
COPY backup.py server.py editorial.py source_check.py ./
COPY importer/ importer/
COPY redakcja/ redakcja/
COPY content/ content/
COPY web/ web/
ENV PRAWKO_HOST=0.0.0.0 PYTHONUNBUFFERED=1
EXPOSE 8765
CMD ["/usr/local/bin/prawko"]
