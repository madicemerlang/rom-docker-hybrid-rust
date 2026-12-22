mod handler;
mod tables;
mod wire;

use anyhow::{Context, Result};
use axum::{extract::State, routing::get, Json, Router};
use dashmap::DashMap;
use redis::aio::ConnectionManager;
use rom_common::{connect_mysql, connect_redis, init_tracing, wait_for_tcp, StackConfig};
use serde_json::json;
use sqlx::MySqlPool;
use std::env;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tracing::{info, warn};

use tables::TradeTables;
use wire::read_packet;

pub struct TradeState {
    pub started_at: Instant,
    pub db_global: MySqlPool,
    pub db_game: MySqlPool,
    pub redis: ConnectionManager,
    pub tables: Arc<TradeTables>,
    pub zones: DashMap<u32, (u64, mpsc::UnboundedSender<Vec<u8>>)>,
    pub online_players: DashMap<u64, u32>,
    pub open_panels: DashMap<u64, u32>,
    pub stats_requests: AtomicU64,
}

#[tokio::main]
async fn main() -> Result<()> {
    if env::args().any(|a| a == "--healthcheck") {
        let http_port: u16 = env::var("TRADE_HTTP_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(26091);
        return run_healthcheck(http_port).await;
    }

    init_tracing("rom_trade=info");
    info!("============================================================");
    info!("  Ragnarok M Hybrid Rust Trade Server (rom-trade, 0% PHP)   ");
    info!("============================================================");

    let cfg = StackConfig::from_env();
    wait_for_tcp(&cfg.db_host, cfg.db_port, "Database", Duration::from_secs(90)).await?;
    wait_for_tcp(&cfg.redis_host, cfg.redis_port, "Redis", Duration::from_secs(60)).await?;

    let db_global = connect_mysql(&cfg.mysql_url(&cfg.db_global), 4).await?;
    let db_game = connect_mysql(&cfg.mysql_url(&cfg.db_game), 8).await?;
    let redis = connect_redis(&cfg.redis_url()).await?;

    // Resolve TCP port from ro_global.region_svrlist or env override (default 6091)
    let db_port: Option<i32> = sqlx::query_scalar(
        "SELECT port FROM region_svrlist WHERE servertype = 'trade-server' LIMIT 1",
    )
    .fetch_optional(&db_global)
    .await
    .ok()
    .flatten();

    let tcp_port: u16 = env::var("TRADE_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .or_else(|| db_port.map(|p| p as u16))
        .unwrap_or(6091);
    let http_port: u16 = env::var("TRADE_HTTP_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(tcp_port.saturating_add(20000));

    let config_dir = PathBuf::from(
        env::var("TRADE_CONFIG_DIR").unwrap_or_else(|_| "/RoServercode/trade/config-dev".to_string()),
    );
    let tables = Arc::new(TradeTables::load(&config_dir));

    let state = Arc::new(TradeState {
        started_at: Instant::now(),
        db_global,
        db_game,
        redis,
        tables,
        zones: DashMap::new(),
        online_players: DashMap::new(),
        open_panels: DashMap::new(),
        stats_requests: AtomicU64::new(0),
    });

    // Background expired-goods maintenance task (replaces PHP ClearExpiredData & SetExpiredGoods workers)
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(300));
            loop {
                interval.tick().await;
                let now_ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64;
                let expire_before = now_ts - 86400; // 24h listing window
                let _ = sqlx::query(
                    "UPDATE trade_goods SET status = 3 WHERE status = 1 AND time > 0 AND time < ?",
                )
                .bind(expire_before)
                .execute(&st.db_game)
                .await;
            }
        });
    }

    // TCP Exchange Server listener (connects to C++ SessionServer / TradeServer)
    let tcp_addr = format!("0.0.0.0:{}", tcp_port);
    let tcp_listener = TcpListener::bind(&tcp_addr)
        .await
        .with_context(|| format!("Failed to bind Trade TCP on {}", tcp_addr))?;
    info!("rom-trade TCP listening on {} (single async process)", tcp_addr);

    let tcp_state = Arc::clone(&state);
    let tcp_task = tokio::spawn(async move {
        let conn_seq = AtomicU64::new(1);
        loop {
            match tcp_listener.accept().await {
                Ok((stream, peer)) => {
                    let cid = conn_seq.fetch_add(1, Ordering::Relaxed);
                    let st = Arc::clone(&tcp_state);
                    info!("Accepted C++ server connection #{} from {}", cid, peer);
                    tokio::spawn(async move {
                        if let Err(e) = handle_connection(st, cid, stream).await {
                            warn!("Connection #{} closed: {}", cid, e);
                        }
                    });
                }
                Err(e) => {
                    warn!("TCP accept error: {}", e);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    });

    // HTTP Health & Metrics listener (replaces PHP Swoole Http port 26091 / 6801)
    let http_router = Router::new()
        .route("/health", get(health_handler))
        .route("/status", get(health_handler))
        .with_state(Arc::clone(&state));
    let http_addr = format!("0.0.0.0:{}", http_port);
    let http_listener = TcpListener::bind(&http_addr)
        .await
        .with_context(|| format!("Failed to bind Trade HTTP on {}", http_addr))?;
    info!("rom-trade HTTP health/status listening on http://{}/health", http_addr);

    axum::serve(http_listener, http_router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tcp_task.abort();
    info!("rom-trade shut down cleanly.");
    Ok(())
}

async fn handle_connection(state: Arc<TradeState>, conn_id: u64, stream: TcpStream) -> Result<()> {
    let _ = stream.set_nodelay(true);
    let (mut reader, mut writer) = stream.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();

    let writer_task = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if writer.write_all(&frame).await.is_err() {
                break;
            }
        }
    });

    while let Some(pkt) = read_packet(&mut reader).await? {
        if let Err(e) = handler::dispatch_packet(&state, conn_id, &tx, pkt).await {
            warn!("Trade dispatch error on conn #{}: {}", conn_id, e);
        }
    }

    writer_task.abort();
    state.zones.retain(|_, (cid, _)| *cid != conn_id);
    info!("Disconnected C++ server connection #{}", conn_id);
    Ok(())
}

async fn health_handler(State(state): State<Arc<TradeState>>) -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "engine": "rom-trade (rust)",
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "is_open": state.tables.is_open,
        "exchange_items_loaded": state.tables.exchange.len(),
        "registered_zones": state.zones.len(),
        "online_players": state.online_players.len(),
        "open_panels": state.open_panels.len(),
        "requests_handled": state.stats_requests.load(Ordering::Relaxed),
    }))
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
}

async fn run_healthcheck(port: u16) -> Result<()> {
    use tokio::io::AsyncReadExt;
    let mut stream = tokio::time::timeout(
        Duration::from_secs(3),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await??;
    stream
        .write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .await?;
    let mut buf = [0u8; 128];
    let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf)).await??;
    let resp = String::from_utf8_lossy(&buf[..n]);
    if resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200") {
        Ok(())
    } else {
        anyhow::bail!("rom-trade unhealthy")
    }
}
