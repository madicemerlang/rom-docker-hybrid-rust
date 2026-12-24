# Ragnarok M: Eternal Love (EP 5.0) — Hybrid Rust Docker Stack

A lightweight, **0% PHP** Hybrid Rust + memory-optimized C++ Docker rewrite for the Ragnarok M: Eternal Love (EP 5.0) server stack.

Replaces the legacy CentOS 7 EOL, Nginx + PHP 8.2 FPM + Laravel, `supervisord`, `socat` bridges, bash init scripts, and 76 PHP 7.0 Swoole Exchange worker processes with **3 tiny native Rust binaries** (`rom-web`, `rom-supervisor`, `rom-trade`), **MariaDB 10.11**, **Redis 7 Alpine**, and **Phase 5 C++ memory optimizations + Lazy NPC Spawning**.

---

## Verified Benchmark Results (Live Measurement)

Measured on Windows 11 + Docker Desktop (WSL2) with all **103 static maps active**, `ROM_LAZY_NPC=1`, and Exchange (`rom-trade`) connected & registered:

| Component | Legacy Stack | Hybrid Rust + Phase 5 C++ | Reduction |
| :--- | :---: | :---: | :---: |
| **Web Stack** (`rom-web`) | Nginx + PHP-FPM + Laravel (~250–400 MiB, ~600 MB image) | **10.4 MiB RAM**, **41.2 MB** distroless image | **-96% RAM / -93% image** |
| **Exchange / Trade** (`rom-trade`) | ~76 PHP 7.0 Swoole procs (~1.5–4.0 GiB RAM) | **18.2 MiB RAM**, **40.4 MB** distroless image | **-99% RAM** |
| **Database** (`mariadb:10.11`) | MySQL 5.7 (~500–800 MiB RAM) | **55.5 MiB RAM** (`my.lite.cnf`) | **-90% RAM** |
| **Cache** (`redis:7-alpine`) | Redis 6 (~40 MiB RAM) | **10.3 MiB RAM** (`64mb` LRU) | **-74% RAM** |
| **Non-Game Infra Total** | **~2.3–5.2 GiB RAM** | **94.4 MiB RAM** | **-97% RAM** |
| **`SceneServer` (103 maps)** | **14.21 GiB RSS** | **1.91 GiB RSS** | **-86.5% RAM** |
| **Total `rom-game-hybrid`** | ~20–24 GiB RAM (heavy swap) | **7.58 GiB RAM** (0 swap, 15 procs) | **-65% RAM** |
| **Server Boot Time** | 120–150 seconds | **39 seconds** | **-72% faster** |
| **Web Portal / OTA Latency** | 80–250 ms | **13–15 ms** | **~10x faster** |
| **Game Binaries Disk Footprint** | 3.5 GB (`server/bin/Release`) | **805 MB** (after `strip_binaries.sh`) | **-77% disk** |

---

## Architecture

```
rom-docker-hybrid-rust/
├── docker-compose.yml              # 5-service Hybrid Rust stack (db, redis, web, game, trade)
├── rust/                           # Cargo Workspace (Rust 1.x, LTO + opt-level="z" + strip)
│   └── crates/
│       ├── rom-common/             # Shared env config, SQLx MariaDB pool, Redis manager, TCP wait
│       ├── rom-gm-client/          # Native TCP Protobuf GM client (ExecGMCmd / SHA1 sign)
│       ├── rom-supervisor/         # PID 1 for rom-game: async loopback bridges, DB IP sync,
│       │                           #   profile manager, ordered shutdown, :9090 /health & /status
│       ├── rom-web/                # Distroless Axum server: :80/:33061 OTA+Auth, :81 Player Portal,
│       │                           #   Currency Manager (Zeny/BCC), Equipment Shop, :5556 GM API
│       └── rom-trade/              # Distroless native async Exchange server (xServer wire + zlib,
│                                   #   Arc-shared Exchange.json & Item.json, :26091 /health & /status)
├── web/Dockerfile                  # Multi-stage rust:1-slim-bookworm -> distroless/cc-debian12
├── trade/Dockerfile                # Multi-stage rust:1-slim-bookworm -> distroless/cc-debian12
├── game/
│   ├── Dockerfile                  # debian:12-slim + minimal C++ runtime libs + rom-supervisor
│   ├── Dockerfile.cpp-builder      # GCC 4.8.5 builder for compiling Phase 5 C++ server optimizations
│   ├── libs/                       # Required legacy C++ shared libraries (protobuf, jemalloc, mysqlclient)
│   └── profiles/                   # ServerConfig.{lite,full}.xml & ServerConfig_ch_s1.{lite,full}.xml
├── db/my.lite.cnf                  # Low-RAM MariaDB 10.11 InnoDB tuning
├── client/patch_lua/               # Unencrypted client Lua patch sources (Multi-Touch, Auto-Quest, Pets, QoL)
├── patches/
│   ├── cpp_phase5/                 # Phase 5 C++ source optimizations (Lua GC, Obj NavMesh, Lazy NPC)
│   │   └── apply_cpp_patches.ps1   # Copies the 10 optimized C++ files into ./server/
│   ├── patch*.zip & patch.meta.json# Pre-built client OTA hotpatches (v400119: Multi-Touch + Auto-Quest + Pets)
│   ├── server_tables/              # Patched server tables (Pet AI, Skills, Monsters)
│   ├── server_lua/                 # Patched server Lua (CommonFun.txt & CommonFun_30_OtherFunc.txt)
│   └── web/equipment.json          # Expanded 5,042-item Equipment Shop catalog for rom-web
└── scripts/
    ├── download_assets.py          # Downloads base server/, db/init/, and web/wwwroot/ assets
    ├── install_patches.py          # One-click installer for OTA patches, server tables/Lua, and equipment.json
    ├── build_hotpatch.py           # Rebuilds encrypted client OTA patch*.zip from client/patch_lua/
    ├── strip_binaries.sh           # Strips DWARF debug symbols from server/bin/Release (3.5G -> 805M)
    ├── build_sceneserver_lite.ps1  # Rebuilds Phase 5 C++ servers via rom-cpp-builder (cached volume)
    ├── build_sceneserver_inner.sh  # Inner GCC 4.8.5 build script + strip
    ├── benchmark_stack.ps1         # Live RAM/CPU/latency/health benchmark runner
    └── setup_loopback.ps1          # Windows loopback / VMnet8 IP setup helper
```

### What Phase 5 C++ Optimizations Include (`patches/cpp_phase5/`)
1. **Per-file Lua `lua_State` Reset (`xLuaTable.h/.cpp`, `ConfigManager.cpp`)** — Frees accumulated Lua VM heap after every config file load across all 8 heavy C++ servers (`SceneServer`, `SessionServer`, `RecordServer`, `TeamServer`, `GuildServer`, `SocialServer`, `GlobalServer`, `TradeServer`).
2. **Direct `.obj` NavMesh Fast-Path (`PathFindingTile.h/.cpp`, `SceneManager.cpp`, `SceneServer.cpp`)** — Loads pre-built `NavMesh.obj` directly without parsing `NavMesh.lua` / `InputGeom`, with `mallctl("arena.N.purge")` arena purging.
3. **Lazy NPC Spawning (`Scene.h/.cpp`, `SceneUser.cpp`, `SceneManager.cpp`)** — Controlled via `ROM_LAZY_NPC=1` (default) and `ROM_LAZY_NPC_IDLE_SECS=600`. All 103 static maps boot and register normally so warping/teleporting to any map works seamlessly; NPCs spawn transparently on first player entry and unload after 10 minutes idle (preserving MVPs/bosses, pets/followers, food NPCs, and map gears).

---

## Quick Start

### 1. Clone & Configure Environment
```powershell
git clone https://github.com/madicemerlang/rom-docker-hybrid-rust.git
cd rom-docker-hybrid-rust
cp .env.example .env
```
Edit `.env` and set `SERVER_IP` to your host/LAN/VMnet8 IP (default `192.168.128.129`).

### 2. Download Base Game Assets & Install Custom Patches
Server binaries, SQL dumps, and web static/OTA files are excluded from Git due to size. Download them first, then install the included OTA patches (Multi-Touch, Auto-Quest, Pets), server tables/Lua (`CommonFun`), and 5,042-item Equipment Shop catalog:
```powershell
python scripts/download_assets.py
python scripts/install_patches.py
```

### 3. Strip C++ Debug Symbols (Recommended: 3.5 GB -> 805 MB)
```powershell
docker run --rm -v "${PWD}/server/bin/Release:/target" -v "${PWD}/scripts/strip_binaries.sh:/strip.sh:ro" debian:12-slim sh -c "apt-get update -qq && apt-get install -y -qq binutils >/dev/null && sh /strip.sh /target"
```

### 4. (Optional, Recommended) Apply & Build Phase 5 C++ Memory Optimizations
Reduces `SceneServer` from **14.2 GiB -> 1.9 GiB** and eliminates Lua heap leaks across the 8 heaviest C++ daemons:
```powershell
powershell -ExecutionPolicy Bypass -File patches\cpp_phase5\apply_cpp_patches.ps1
powershell -ExecutionPolicy Bypass -File scripts\build_sceneserver_lite.ps1 -Targets SceneServer,SessionServer,RecordServer,TeamServer,GuildServer,SocialServer,GlobalServer,TradeServer
```

### 5. Build & Launch the Hybrid Rust Stack
- **Lite + Native Rust Exchange (Recommended):**
  ```powershell
  docker compose --profile trade up -d --build
  ```
- **Lite only (without Exchange):**
  ```powershell
  docker compose up -d --build
  ```
- **Full Multiplayer Profile (all Region servers + Exchange):**
  ```powershell
  $env:SERVER_PROFILE="full"; docker compose --profile full up -d --build
  ```

### 6. Verify Health & Benchmark
```powershell
docker compose ps
powershell -ExecutionPolicy Bypass -File scripts\benchmark_stack.ps1
```

Health / Status endpoints:
- **Player Portal, Currency Manager & Equipment Shop:** `http://localhost:81/` (`/currency`, `/equipment_shop`)
- **OTA / Client Auth Gateway:** `http://localhost:33061/version?client=400072`
- **Supervisor Status:** `http://localhost:9090/status`
- **Exchange Status:** `http://localhost:26091/status`

---

## Key Ports

| Port | Container | Purpose |
| :--- | :--- | :--- |
| `81` | `rom-web-hybrid` | Player Portal, Account Registration/Login, Currency Manager (Zeny & Big Cat Coin), Equipment Shop (quantity & sub-category filters) |
| `33061` | `rom-web-hybrid` | Mobile Client OTA Patch CDN (`/version`, `/res/*`) & Client Auth (`/login`, `/register`) |
| `5556` | `rom-web-hybrid` | GM HTTP-to-TCP Socket Query API (`/user/gmquery.php`) |
| `7080`, `7081` | `rom-game-hybrid` | `GateServer` client connections & GM TCP Protobuf port |
| `7050` | `rom-game-hybrid` | `SuperServer` |
| `12053`, `14288` | `rom-game-hybrid` | `ProxyServer` / `GProxyServer` |
| `9090` | `rom-game-hybrid` | `rom-supervisor` `/health` & `/status` |
| `6091`, `26091` | `rom-trade-hybrid` | Native Rust Exchange TCP (`6091`) & HTTP `/health`/`/status` (`26091`) |
| `3306`, `6379` | `rom-db-hybrid`, `rom-redis-hybrid` | MariaDB 10.11 & Redis 7 Alpine |

---

## Tuning Environment Variables

| Variable | Default | Description |
| :--- | :---: | :--- |
| `SERVER_PROFILE` | `lite` | `lite` (14 C++ servers, low RAM) or `full` (all region daemons) |
| `ROM_LAZY_NPC` | `1` | `1` = spawn static map NPCs on first player entry; `0` = spawn all NPCs at boot |
| `ROM_LAZY_NPC_IDLE_SECS` | `600` | Seconds an empty map stays idle before unloading its lazy NPCs |
| `ROM_ENABLED_MAPS` | *(empty)* | Comma-separated map IDs to boot (empty = all 103 maps) |
| `MALLOC_CONF` | `narenas:2,lg_dirty_mult:0,lg_chunk:20,lg_tcache_max:12` | jemalloc aggressive dirty page decay for C++ servers |
| `EQUIPMENT_SHOP_ENABLED` | `true` | Enable/disable the Portal Equipment Shop |
