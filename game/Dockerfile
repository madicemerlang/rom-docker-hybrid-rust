# ==============================================================================
# Hybrid Rust Supervisor + Minimal Debian 12 Slim C++ Game Cluster Runtime
# Replaces CentOS 7 EOL + Remi PHP 7.0 + Swoole + socat + bash scripts
# ==============================================================================
FROM rust:1-slim-bookworm AS supervisor-builder

WORKDIR /build
COPY rust/Cargo.toml ./Cargo.toml
COPY rust/crates ./crates

RUN cargo build --release --bin rom-supervisor

FROM debian:12-slim

# Minimal C++ runtime libraries only (no PHP, no socat, no curl, no compiler toolchain)
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libstdc++6 \
    libxml2 \
    zlib1g \
    libexpat1 \
    libldap-2.5-0 \
    procps \
    && rm -rf /var/lib/apt/lists/* \
    && ln -sf /usr/lib/x86_64-linux-gnu/libldap-2.5.so.0 /usr/local/lib/libldap_r-2.4.so.2 \
    && ln -sf /usr/lib/x86_64-linux-gnu/liblber-2.5.so.0 /usr/local/lib/liblber-2.4.so.2

# Extract bundled C++ shared libraries (protobuf, jemalloc, hiredis, log4cxx, apr, etc.)
COPY game/libs/usr_local_lib.tar.gz /tmp/usr_local_lib.tar.gz
RUN mkdir -p /usr/local/lib /usr/lib64/mysql && \
    tar -xzf /tmp/usr_local_lib.tar.gz -C /usr/local/lib && \
    rm -f /tmp/usr_local_lib.tar.gz

# Install MySQL 5.6 client library containing compress2/uncompress2 symbols required by ProxyServer
COPY game/libs/libmysqlclient.so.18 /usr/local/lib/libmysqlclient.so.18
RUN cp /usr/local/lib/libmysqlclient.so.18 /usr/lib64/mysql/libmysqlclient.so.18 && \
    printf "/RoServercode/libso\n/RoServercode/bin/Release\n/usr/local/lib\n/usr/lib64/mysql\n" \
        > /etc/ld.so.conf.d/rom_libs.conf && \
    ldconfig

# Copy profile configs (lite & full)
COPY game/profiles/ServerConfig.lite.xml /etc/rom/ServerConfig.lite.xml
COPY game/profiles/ServerConfig_ch_s1.lite.xml /etc/rom/ServerConfig_ch_s1.lite.xml
COPY game/profiles/ServerConfig.full.xml /etc/rom/ServerConfig.full.xml
COPY game/profiles/ServerConfig_ch_s1.full.xml /etc/rom/ServerConfig_ch_s1.full.xml

# Copy compiled Rust PID 1 supervisor
COPY --from=supervisor-builder /build/target/release/rom-supervisor /usr/local/bin/rom-supervisor

WORKDIR /RoServercode/bin/Release

ENV LD_LIBRARY_PATH=/RoServercode/libso:/RoServercode/bin/Release:/usr/local/lib:/usr/lib64/mysql
ENV MALLOC_CONF=narenas:2,lg_dirty_mult:0,lg_chunk:20,lg_tcache_max:12
ENV SERVER_PROFILE=lite
ENV LOG_LEVEL=WARN
ENV HEALTH_PORT=9090

EXPOSE 7050 7080 7081 7082 12053 14288 9090

HEALTHCHECK --interval=10s --timeout=4s --start-period=30s --retries=18 \
    CMD ["/usr/local/bin/rom-supervisor", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/rom-supervisor"]
