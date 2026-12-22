# ==============================================================================
# Native Rust Async Exchange / Trade Server (rom-trade)
# Replaces 76 PHP 7.0 Swoole processes (~1.5-4 GB RAM) with 1 Rust binary (~15-35 MB RAM)
# ==============================================================================
FROM rust:1-slim-bookworm AS builder

WORKDIR /build
COPY rust/Cargo.toml ./Cargo.toml
COPY rust/crates ./crates

RUN cargo build --release --bin rom-trade

FROM gcr.io/distroless/cc-debian12

COPY --from=builder /build/target/release/rom-trade /usr/local/bin/rom-trade

EXPOSE 6091 26091

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/usr/local/bin/rom-trade", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/rom-trade"]
