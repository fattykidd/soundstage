# Soundstage: a live view of a film's sound, for the movie playing in Jellyfin.

FROM rust:1-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
COPY vendor ./vendor
RUN cargo build --release --locked

FROM debian:trixie-slim
# ffmpeg decodes the sound to measure each channel; ffprobe reads what's in a file.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/soundstage /usr/local/bin/soundstage
USER 1000:1000
EXPOSE 8098
CMD ["soundstage"]
