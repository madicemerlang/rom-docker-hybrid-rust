mod api;
mod currency;
mod gm;
mod ota;
mod portal;

use anyhow::{Context, Result};
use axum::{
    extract::Request,
    middleware::{self, Next},
    response::Response,
    routing::{any, get, post},
    Json, Router,
};
use redis::aio::ConnectionManager;
use rom_common::{connect_mysql, connect_redis, init_tracing, wait_for_tcp, StackConfig};
use serde_json::json;
use sqlx::MySqlPool;
use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;
use tracing::{info, warn};

pub struct AppState {
    pub cfg: StackConfig,
    pub db_global: MySqlPool,
    pub db_game: MySqlPool,
    pub redis: ConnectionManager,
    pub res_dir: PathBuf,
    pub game_host: String,
    pub gm_port: u16,
    pub server_id: u64,
    pub valid_gm_codes: Vec<String>,
    pub equipment_shop_enabled: bool,
    pub equipment_catalog_json: Arc<String>,
    pub equipment_count: usize,
}

#[tokio::main]
async fn main() -> Result<()> {
    if env::args().any(|a| a == "--healthcheck") {
        return run_healthcheck(81).await;
    }

    init_tracing("rom_web=info");
    info!("Starting rom-web (Hybrid Rust Web Portal, OTA CDN, Auth & GM Gateway)...");

    let cfg = StackConfig::from_env();
    wait_for_tcp(&cfg.db_host, cfg.db_port, "Database", Duration::from_secs(90)).await?;
    wait_for_tcp(&cfg.redis_host, cfg.redis_port, "Redis", Duration::from_secs(60)).await?;

    let db_global = connect_mysql(&cfg.mysql_url(&cfg.db_global), 8).await?;
    let db_game = connect_mysql(&cfg.mysql_url(&cfg.db_game), 8).await?;
    let redis = connect_redis(&cfg.redis_url()).await?;

    let res_dir = PathBuf::from(
        env::var("OTA_RES_DIR").unwrap_or_else(|_| "/www/wwwroot/127.0.0.1/res".to_string()),
    );
    let equipment_path = PathBuf::from(
        env::var("EQUIPMENT_JSON_PATH")
            .unwrap_or_else(|_| "/www/wwwroot/game/storage/app/equipment.json".to_string()),
    );

    let equipment_catalog: Vec<portal::EquipmentItem> =
        match std::fs::read_to_string(&equipment_path) {
            Ok(txt) => serde_json::from_str(&txt).unwrap_or_else(|e| {
                warn!("Failed to parse {:?}: {}", equipment_path, e);
                Vec::new()
            }),
            Err(e) => {
                warn!("Equipment catalog {:?} not found: {}", equipment_path, e);
                Vec::new()
            }
        };
    let equipment_count = equipment_catalog.len();
    let equipment_catalog_json = Arc::new(
        serde_json::to_string(&equipment_catalog).unwrap_or_else(|_| "[]".to_string()),
    );
    info!("Loaded {} Equipment Shop items into RAM", equipment_count);

    let gm_codes_env = env::var("GM_CODES")
        .unwrap_or_else(|_| "47278586283699,romsea54472".to_string());
    let valid_gm_codes: Vec<String> = gm_codes_env
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let state = Arc::new(AppState {
        cfg,
        db_global,
        db_game,
        redis,
        res_dir: res_dir.clone(),
        game_host: env::var("GAME_HOST").unwrap_or_else(|_| "game".to_string()),
        gm_port: env::var("GM_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(7080),
        server_id: env::var("GAME_SERVER_ID")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10002),
        valid_gm_codes,
        equipment_shop_enabled: env::var("EQUIPMENT_SHOP_ENABLED")
            .map(|v| v != "false" && v != "0")
            .unwrap_or(true),
        equipment_catalog_json,
        equipment_count,
    });

    // Router A: Port 80 & Port 5556 (OTA CDN, Client Auth Gateway, GM Socket API)
    let gateway_router = Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
        .route("/version", any(ota::version_handler))
        .route("/version.php", any(ota::version_handler))
        .route("/version/*rest", any(ota::version_handler))
        .route("/api/update", any(ota::version_handler))
        .route("/game/Version.php", any(ota::version_handler))
        .route("/game/version.php", any(ota::version_handler))
        .route("/login", any(api::api_login))
        .route("/register", any(api::api_register))
        .route("/api/login", any(api::api_login))
        .route("/api/register", any(api::api_register))
        .route("/api/check-blacklist", any(api::api_check_blacklist))
        .route("/api/forgot-password", any(api::api_forgot_password))
        .route("/api/get_ip", any(api::api_get_ip))
        .route("/api/jobs/game_status", any(api::api_game_status))
        .route("/api/jobs/user_online", any(api::api_game_status))
        .route("/user/gmquery.php", any(gm::gmquery_handler))
        .nest_service("/res", ServeDir::new(&res_dir))
        .layer(middleware::from_fn(log_requests))
        .layer(CompressionLayer::new())
        .with_state(Arc::clone(&state));

    // Router B: Port 81 (Player Web Portal + Equipment Shop + Auth API)
    let portal_router = Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
        .route("/", get(portal::index_page))
        .route("/login", get(portal::login_page).post(portal::login_submit))
        .route("/register", get(portal::register_page).post(portal::register_submit))
        .route("/logout", get(portal::logout_handler))
        .route("/home", get(portal::home_page))
        .route("/currency", get(portal::currency_page))
        .route("/api/currency", get(portal::currency_api))
        .route("/submit_add_currency", post(portal::submit_add_currency))
        .route("/change_password", post(portal::change_password_submit))
        .route("/equipment_shop", get(portal::equipment_shop_page))
        .route("/api/equipment_catalog", get(portal::equipment_catalog_api))
        .route("/submit_claim_equipment", post(portal::submit_claim_equipment))
        .route("/reset_stamina", get(portal::reset_stamina_page))
        .route("/submit_reset_stamina", post(portal::submit_reset_stamina))
        .route("/change_channel", get(portal::change_channel_page))
        .route("/submit_change_channel", post(portal::submit_change_channel))
        .route("/server_info", get(portal::server_info_page))
        // Client API & OTA aliases also available on port 81 (accepting GET + POST)
        .route("/version", any(ota::version_handler))
        .route("/version.php", any(ota::version_handler))
        .route("/api/update", any(ota::version_handler))
        .route("/api/login", any(api::api_login))
        .route("/api/register", any(api::api_register))
        .route("/api/check-blacklist", any(api::api_check_blacklist))
        .route("/api/forgot-password", any(api::api_forgot_password))
        .route("/api/get_ip", any(api::api_get_ip))
        .route("/api/jobs/game_status", any(api::api_game_status))
        .route("/api/jobs/user_online", any(api::api_game_status))
        .route("/game/Version.php", any(ota::version_handler))
        .route("/game/version.php", any(ota::version_handler))
        .nest_service("/res", ServeDir::new(&res_dir))
        .layer(middleware::from_fn(log_requests))
        .layer(CompressionLayer::new())
        .with_state(Arc::clone(&state));

    let l80 = TcpListener::bind("0.0.0.0:80").await.context("bind :80")?;
    let l81 = TcpListener::bind("0.0.0.0:81").await.context("bind :81")?;
    let l5556 = TcpListener::bind("0.0.0.0:5556").await.context("bind :5556")?;

    info!("rom-web listening on :80 (OTA/Gateway), :81 (Player Portal), :5556 (GM API)");

    let s80 = axum::serve(
        l80,
        gateway_router
            .clone()
            .into_make_service_with_connect_info::<SocketAddr>(),
    );
    let s81 = axum::serve(
        l81,
        portal_router.into_make_service_with_connect_info::<SocketAddr>(),
    );
    let s5556 = axum::serve(
        l5556,
        gateway_router.into_make_service_with_connect_info::<SocketAddr>(),
    );

    tokio::try_join!(s80, s81, s5556)?;
    Ok(())
}

async fn log_requests(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let resp = next.run(req).await;
    if uri.path() != "/health" {
        info!("{} {} -> {}", method, uri, resp.status().as_u16());
    }
    resp
}

async fn run_healthcheck(port: u16) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
        anyhow::bail!("rom-web unhealthy")
    }
}
