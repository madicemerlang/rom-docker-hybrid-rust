# ==============================================================================
# Hybrid Rust Web Gateway, OTA CDN, Player Portal & GM API (rom-web)
# Replaces Nginx + PHP 8.2 FPM + Laravel + Supervisord + 3 socat (~600 MB -> ~28 MB)
# ==============================================================================
FROM rust:1-slim-bookworm AS builder

WORKDIR /build
COPY rust/Cargo.toml ./Cargo.toml
COPY rust/crates ./crates

RUN cargo build --release --bin rom-web

FROM gcr.io/distroless/cc-debian12

COPY --from=builder /build/target/release/rom-web /usr/local/bin/rom-web

EXPOSE 80 81 5556

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/usr/local/bin/rom-web", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/rom-web"]
