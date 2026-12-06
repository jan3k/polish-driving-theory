FROM rust:1.94.0-slim-bookworm@sha256:a86cada82e36ebd7a9bffed7548792c55a952fdb20718eea9278a936bcb76e62 AS rust-deps
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked && rm src/main.rs

FROM rust-deps AS rust-build
COPY src/ src/
COPY resources/ resources/
RUN touch src/main.rs && cargo build --release --locked

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg curl ca-certificates tzdata poppler-utils && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust-build /build/target/release/prawko /usr/local/bin/prawko
COPY content/ content/
COPY web/ web/
ENV PRAWKO_HOST=0.0.0.0
EXPOSE 8765
ENTRYPOINT ["/usr/local/bin/prawko"]
CMD ["serve"]
