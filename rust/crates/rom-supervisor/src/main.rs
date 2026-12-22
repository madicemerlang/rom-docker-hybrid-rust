use anyhow::{Context, Result};
use axum::{extract::State, http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use redis::AsyncCommands;
use rom_common::{connect_mysql, connect_redis, init_tracing, wait_for_tcp, StackConfig};
use serde::Serialize;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::RwLock;
use tracing::{error, info, warn};

#[derive(Debug, Clone, Serialize)]
struct HealthStatus {
    ready: bool,
    profile: String,
    uptime_secs: u64,
    boot_secs: Option<u64>,
    super_state_3: bool,
    redis_gateinfo_count: usize,
    alive_server_procs: usize,
    missing_core_procs: Vec<String>,
}

struct AppState {
    started_at: Instant,
    profile: String,
    server_dir: PathBuf,
    platform: String,
    region: String,
    zone: String,
    redis_url: String,
    boot_secs: RwLock<Option<u64>>,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Lightweight built-in Docker HEALTHCHECK mode (avoids installing curl/wget in slim image)
    if env::args().any(|a| a == "--healthcheck") {
        let port: u16 = env::var("HEALTH_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(9090);
        return run_healthcheck_probe(port).await;
    }

    init_tracing("rom_supervisor=info");

    info!("============================================================");
    info!("  Ragnarok M Hybrid Rust Supervisor (rom-supervisor PID 1)  ");
    info!("============================================================");

    let cfg = StackConfig::from_env();
    let profile = env::var("SERVER_PROFILE").unwrap_or_else(|_| "lite".to_string());
    let server_dir = PathBuf::from(
        env::var("SERVER_DIR").unwrap_or_else(|_| "/RoServercode/bin/Release".to_string()),
    );
    let platform = env::var("PLATFORM_NAME").unwrap_or_else(|_| "xd".to_string());
    let region = env::var("REGION_NAME").unwrap_or_else(|_| "r2".to_string());
    let zone = env::var("ZONE_NAME").unwrap_or_else(|_| "s1".to_string());
    let health_port: u16 = env::var("HEALTH_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(9090);
    let enable_loopback = env::var("ENABLE_LOOPBACK_BRIDGE")
        .map(|v| v != "false" && v != "0")
        .unwrap_or(true);
    let log_level = env::var("LOG_LEVEL").unwrap_or_else(|_| "WARN".to_string());

    if !server_dir.is_dir() {
        anyhow::bail!(
            "Server directory {:?} not found! Ensure ./server is mounted or seeded.",
            server_dir
        );
    }

    // 1. Start lightweight in-process async TCP loopback forwarders (replaces `socat` fork daemons)
    if enable_loopback {
        spawn_tcp_bridge("127.0.0.1:3306", format!("{}:{}", cfg.db_host, cfg.db_port));
        spawn_tcp_bridge(
            "127.0.0.1:6379",
            format!("{}:{}", cfg.redis_host, cfg.redis_port),
        );
        if let Ok(trade_host) = env::var("TRADE_HOST") {
            if !trade_host.trim().is_empty() {
                let trade_port: u16 = env::var("TRADE_PORT")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(6091);
                spawn_tcp_bridge("127.0.0.1:6091", format!("{}:{}", trade_host.trim(), trade_port));
            }
        }
    }

    // 2. Wait for Database & Redis
    wait_for_tcp(&cfg.db_host, cfg.db_port, "Database", Duration::from_secs(120)).await?;
    wait_for_tcp(&cfg.redis_host, cfg.redis_port, "Redis", Duration::from_secs(60)).await?;

    // 3. Sync SERVER_IP into ro_global natively via SQLx (zero PHP required!)
    sync_server_ip(&cfg).await;

    // 4. Prepare runtime configs (lite vs full ServerConfig, log4cxx level, clean log dir)
    prepare_runtime_configs(&server_dir, &profile, &log_level)?;

    // 5. Launch C++ Game Cluster in exact dependency order
    let started_at = Instant::now();
    launch_cpp_cluster(&server_dir, &profile, &platform, &region, &zone).await?;

    let state = Arc::new(AppState {
        started_at,
        profile: profile.clone(),
        server_dir: server_dir.clone(),
        platform,
        region,
        zone,
        redis_url: cfg.redis_url(),
        boot_secs: RwLock::new(None),
    });

    // 6. Background readiness watcher (prints ready banner once SuperServer hits state 3)
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let status = inspect_health(&st).await;
                if status.ready {
                    let mut guard = st.boot_secs.write().await;
                    if guard.is_none() {
                        let secs = st.started_at.elapsed().as_secs();
                        *guard = Some(secs);
                        info!(
                            "CLUSTER READY in {}s! SuperServer state=3, Redis gateinfo={}, procs={}",
                            secs, status.redis_gateinfo_count, status.alive_server_procs
                        );
                        break;
                    }
                }
            }
        });
    }

    // 7. Start minimal HTTP health server for Docker HEALTHCHECK
    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/status", get(status_handler))
        .with_state(Arc::clone(&state));

    let health_addr = format!("0.0.0.0:{}", health_port);
    let listener = TcpListener::bind(&health_addr)
        .await
        .with_context(|| format!("Failed to bind health endpoint on {}", health_addr))?;
    info!("Health endpoint listening on http://{}/health", health_addr);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    // 8. Ordered graceful shutdown on SIGTERM / SIGINT
    graceful_shutdown_cpp_cluster().await;
    Ok(())
}

fn spawn_tcp_bridge(listen_addr: &'static str, target_addr: String) {
    tokio::spawn(async move {
        match TcpListener::bind(listen_addr).await {
            Ok(listener) => {
                info!("In-process async bridge: {} -> {}", listen_addr, target_addr);
                loop {
                    match listener.accept().await {
                        Ok((mut inbound, _)) => {
                            let target = target_addr.clone();
                            tokio::spawn(async move {
                                let _ = inbound.set_nodelay(true);
                                if let Ok(mut outbound) = TcpStream::connect(&target).await {
                                    let _ = outbound.set_nodelay(true);
                                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                                }
                            });
                        }
                        Err(e) => {
                            warn!("Bridge {} accept error: {}", listen_addr, e);
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
            Err(e) => {
                warn!("Could not bind loopback bridge {}: {}", listen_addr, e);
            }
        }
    });
}

async fn sync_server_ip(cfg: &StackConfig) {
    let url = cfg.mysql_url(&cfg.db_global);
    match connect_mysql(&url, 2).await {
        Ok(pool) => {
            let r1 = sqlx::query("UPDATE machine SET host = ?, ip = ? WHERE id = 1")
                .bind(&cfg.server_ip)
                .bind(&cfg.server_ip)
                .execute(&pool)
                .await;
            let r2 = sqlx::query("UPDATE proxy SET ip = ? WHERE id != 0")
                .bind(&cfg.server_ip)
                .execute(&pool)
                .await;
            let r3 = sqlx::query("UPDATE proxy SET ip = '127.0.0.1' WHERE id = 0")
                .execute(&pool)
                .await;

            match (r1, r2, r3) {
                (Ok(_), Ok(_), Ok(_)) => {
                    info!("Synced SERVER_IP ({}) into ro_global.machine & proxy", cfg.server_ip);
                }
                (e1, e2, e3) => {
                    warn!("Partial SERVER_IP sync: {:?}, {:?}, {:?}", e1.err(), e2.err(), e3.err());
                }
            }
            pool.close().await;
        }
        Err(e) => {
            warn!("Could not connect to ro_global to sync SERVER_IP: {}", e);
        }
    }
}

fn prepare_runtime_configs(server_dir: &Path, profile: &str, log_level: &str) -> Result<()> {
    // Clean old temporary logs
    let log_dir = server_dir.join("log");
    if log_dir.exists() {
        if let Ok(entries) = std::fs::read_dir(&log_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let _ = std::fs::remove_dir_all(&p);
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    } else {
        let _ = std::fs::create_dir_all(&log_dir);
    }

    // Apply profile XML configs if provided in /etc/rom/
    let cfg_src_dir = Path::new("/etc/rom");
    let main_xml = cfg_src_dir.join(format!("ServerConfig.{}.xml", profile));
    let zone_xml = cfg_src_dir.join(format!("ServerConfig_ch_s1.{}.xml", profile));

    if main_xml.exists() {
        std::fs::copy(&main_xml, server_dir.join("ServerConfig.xml"))
            .context("Failed to apply ServerConfig.xml for profile")?;
        info!("Applied {:?} -> ServerConfig.xml", main_xml);
    }
    if zone_xml.exists() {
        std::fs::copy(&zone_xml, server_dir.join("ServerConfig_ch_s1.xml"))
            .context("Failed to apply ServerConfig_ch_s1.xml for profile")?;
        info!("Applied {:?} -> ServerConfig_ch_s1.xml", zone_xml);
    }

    // Tune log4cxx level (default WARN to slash NTFS/disk I/O while keeping SuperServer state INFO?
    // Note: SuperServer logs `[初始化完成],state: 3` at INFO level! Keep rootLogger configurable,
    // and ensure SuperServer logger remains INFO so readiness detection always works.)
    let level = log_level.to_uppercase();
    let log_props = format!(
        "log4j.rootLogger = {level}, file\n\
         log4j.appender.file = org.apache.log4j.DailyRollingFileAppender\n\
         log4j.appender.file.DatePattern = '.'yyyyMMdd-HH\n\
         log4j.appender.file.File = ${{servername}}.log\n\
         log4j.appender.file.Append = true\n\
         log4j.appender.file.layout = org.apache.log4j.PatternLayout\n\
         log4j.appender.file.layout.ConversionPattern = %d{{yy-MM-dd HH:mm:ss}} %p : %m%n\n\
         log4j.appender.file.Encoding = UTF-8\n",
        level = level
    );
    let _ = std::fs::write(server_dir.join("logconfig_release.properties"), log_props);

    Ok(())
}

fn parse_xml_servers(xml_path: &Path, attr_key: &str) -> Result<Vec<(String, String)>> {
    let content = std::fs::read_to_string(xml_path)
        .with_context(|| format!("Failed reading {:?}", xml_path))?;
    let mut out = Vec::new();
    let key_pat = format!("{}=\"", attr_key);

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("<!--") || !trimmed.contains(&key_pat) || !trimmed.contains("name=\"") {
            continue;
        }
        let bin = extract_attr(trimmed, attr_key);
        let name = extract_attr(trimmed, "name");
        if let (Some(b), Some(n)) = (bin, name) {
            out.push((b, n));
        }
    }
    Ok(out)
}

fn extract_attr(line: &str, attr: &str) -> Option<String> {
    let pat = format!("{}=\"", attr);
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

async fn spawn_daemon(server_dir: &Path, bin: &str, args: &[String]) -> Result<()> {
    let bin_path = server_dir.join(bin);
    if !bin_path.exists() {
        warn!("Binary {:?} does not exist, skipping", bin_path);
        return Ok(());
    }
    let status = Command::new(&bin_path)
        .args(args)
        .current_dir(server_dir)
        .status()
        .await
        .with_context(|| format!("Failed spawning {} {:?}", bin, args))?;

    if !status.success() {
        warn!("{} exited with non-zero status: {}", bin, status);
    }
    Ok(())
}

async fn launch_cpp_cluster(
    server_dir: &Path,
    profile: &str,
    pf: &str,
    region: &str,
    zone: &str,
) -> Result<()> {
    info!(
        "Launching C++ Game Cluster (profile={}, pf={}, region={}, zone={})",
        profile, pf, region, zone
    );

    // 1. Proxies
    spawn_daemon(
        server_dir,
        "GProxyServer",
        &["-nGProxyServer".into(), "-d".into()],
    )
    .await?;
    spawn_daemon(
        server_dir,
        "ProxyServer",
        &[
            "-nProxyServer".into(),
            "-d".into(),
            "-x1".into(),
            format!("-p{}", pf),
            format!("-r{}", region),
        ],
    )
    .await?;

    // 2. Region servers from ServerConfig.xml
    let region_servers = parse_xml_servers(&server_dir.join("ServerConfig.xml"), "reg")?;
    for (bin, name) in &region_servers {
        info!("  -> Region: {} ({})", name, bin);
        spawn_daemon(
            server_dir,
            bin,
            &[
                "-d".into(),
                format!("-n{}", name),
                format!("-p{}", pf),
                format!("-r{}", region),
            ],
        )
        .await?;
    }

    // 3. Zone servers from ServerConfig_ch_s1.xml
    let zone_servers = parse_xml_servers(&server_dir.join("ServerConfig_ch_s1.xml"), "type")?;
    for (bin, name) in &zone_servers {
        info!("  -> Zone:   {} ({})", name, bin);
        spawn_daemon(
            server_dir,
            bin,
            &[
                "-d".into(),
                format!("-n{}", name),
                format!("-p{}", pf),
                format!("-r{}", region),
                format!("-s{}", zone),
            ],
        )
        .await?;
        if bin == "SessionServer" {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    info!(
        "All {} C++ servers launched (2 proxies + {} region + {} zone).",
        2 + region_servers.len() + zone_servers.len(),
        region_servers.len(),
        zone_servers.len()
    );
    Ok(())
}

async fn inspect_health(state: &AppState) -> HealthStatus {
    let super_log = state
        .server_dir
        .join("log")
        .join(&state.platform)
        .join(format!("{}_{}", state.region, state.zone))
        .join("SuperServer.log");

    let super_state_3 = std::fs::read_to_string(&super_log)
        .map(|txt| txt.contains("初始化完成],state: 3") || txt.contains("初始化完成],state:3"))
        .unwrap_or(false);

    let redis_gateinfo_count = match connect_redis(&state.redis_url).await {
        Ok(mut conn) => {
            let map: std::collections::HashMap<String, String> = conn
                .hgetall("10002:gateinfo:100020001:default:data")
                .await
                .unwrap_or_default();
            map.len()
        }
        Err(_) => 0,
    };

    let procs = list_server_processes();
    let alive_server_procs = procs.len();

    let required = ["SuperServer", "SceneServer", "GateServer", "ProxyServer"];
    let mut missing_core_procs = Vec::new();
    for req in required {
        if !procs.iter().any(|(_, comm)| comm.contains(req)) {
            missing_core_procs.push(req.to_string());
        }
    }

    // Notice: if LOG_LEVEL=WARN suppresses INFO `[初始化完成],state: 3`, Redis gateinfo is ALSO
    // ONLY written by SuperServer AFTER `state == 3` (`GateInfoM::addGate`), so `redis_gateinfo_count > 0`
    // + all core procs alive is an authoritative readiness signal!
    let ready = missing_core_procs.is_empty() && (super_state_3 || redis_gateinfo_count > 0);
    let boot_secs = *state.boot_secs.read().await;

    HealthStatus {
        ready,
        profile: state.profile.clone(),
        uptime_secs: state.started_at.elapsed().as_secs(),
        boot_secs,
        super_state_3,
        redis_gateinfo_count,
        alive_server_procs,
        missing_core_procs,
    }
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let status = inspect_health(&state).await;
    let code = if status.ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (code, Json(status))
}

async fn status_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let status = inspect_health(&state).await;
    (StatusCode::OK, Json(status))
}

fn list_server_processes() -> Vec<(i32, String)> {
    let mut result = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            if let Ok(name) = entry.file_name().into_string() {
                if let Ok(pid) = name.parse::<i32>() {
                    let comm_path = entry.path().join("comm");
                    if let Ok(comm) = std::fs::read_to_string(comm_path) {
                        let c = comm.trim().to_string();
                        if c.ends_with("Server") {
                            result.push((pid, c));
                        }
                    }
                }
            }
        }
    }
    result
}

async fn send_sigint(pid: i32) {
    let _ = Command::new("/bin/kill")
        .args(["-2", &pid.to_string()])
        .status()
        .await;
}

async fn graceful_shutdown_cpp_cluster() {
    info!("Shutting down Ragnarok M C++ Game Cluster gracefully...");

    // Step 1: SIGINT SuperServer first
    for (pid, comm) in list_server_processes() {
        if comm == "SuperServer" {
            info!("  -> SIGINT {} (pid {})", comm, pid);
            send_sigint(pid).await;
        }
    }
    tokio::time::sleep(Duration::from_secs(2)).await;

    // Step 2: SIGINT all remaining *Server processes
    for (pid, comm) in list_server_processes() {
        info!("  -> SIGINT {} (pid {})", comm, pid);
        send_sigint(pid).await;
    }

    // Step 3: Wait up to 15 seconds for clean exit
    for _ in 0..15 {
        let remaining = list_server_processes();
        if remaining.is_empty() {
            info!("All C++ game servers stopped cleanly.");
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    let leftover = list_server_processes();
    if !leftover.is_empty() {
        error!("{} server process(es) still alive after timeout", leftover.len());
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    info!("Received shutdown signal.");
}

async fn run_healthcheck_probe(port: u16) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::time::timeout(
        Duration::from_secs(3),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .context("Healthcheck connect timed out")?
    .context("Healthcheck connect failed")?;

    stream
        .write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .await?;
    let mut buf = [0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
        .await
        .context("Healthcheck read timed out")??;
    let resp = String::from_utf8_lossy(&buf[..n]);
    if resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200") {
        Ok(())
    } else {
        anyhow::bail!("Unhealthy response: {}", resp.lines().next().unwrap_or("empty"))
    }
}
