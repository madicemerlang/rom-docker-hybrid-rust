use anyhow::{Context, Result};
use redis::aio::ConnectionManager;
use sqlx::mysql::MySqlPoolOptions;
use sqlx::MySqlPool;
use std::env;
use std::time::Duration;
use tokio::net::TcpStream;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone)]
pub struct StackConfig {
    pub db_host: String,
    pub db_port: u16,
    pub db_user: String,
    pub db_password: String,
    pub db_global: String,
    pub db_game: String,
    pub redis_host: String,
    pub redis_port: u16,
    pub server_ip: String,
}

impl StackConfig {
    pub fn from_env() -> Self {
        let db_password = env::var("DB_PASSWORD")
            .or_else(|_| env::var("MYSQL_ROOT_PASSWORD"))
            .unwrap_or_else(|_| "123456".to_string());

        Self {
            db_host: env::var("DB_HOST").unwrap_or_else(|_| "db".to_string()),
            db_port: env::var("DB_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3306),
            db_user: env::var("DB_USER").unwrap_or_else(|_| "root".to_string()),
            db_password,
            db_global: env::var("DB_GLOBAL")
                .or_else(|_| env::var("MYSQL_DATABASE"))
                .unwrap_or_else(|_| "ro_global".to_string()),
            db_game: env::var("DB_GAME").unwrap_or_else(|_| "ro_xd_r2".to_string()),
            redis_host: env::var("REDIS_HOST").unwrap_or_else(|_| "redis".to_string()),
            redis_port: env::var("REDIS_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(6379),
            server_ip: env::var("SERVER_IP").unwrap_or_else(|_| "127.0.0.1".to_string()),
        }
    }

    pub fn mysql_url(&self, database: &str) -> String {
        format!(
            "mysql://{}:{}@{}:{}/{}",
            self.db_user, self.db_password, self.db_host, self.db_port, database
        )
    }

    pub fn redis_url(&self) -> String {
        format!("redis://{}:{}/", self.redis_host, self.redis_port)
    }
}

pub fn init_tracing(default_filter: &str) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(default_filter));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .compact()
        .init();
}

pub async fn wait_for_tcp(host: &str, port: u16, label: &str, max_wait: Duration) -> Result<()> {
    let addr = format!("{}:{}", host, port);
    let start = tokio::time::Instant::now();
    let mut attempt: u32 = 0;

    loop {
        attempt += 1;
        match tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(&addr)).await {
            Ok(Ok(_stream)) => {
                info!("{} ({}) is reachable after {} attempt(s)", label, addr, attempt);
                return Ok(());
            }
            _ => {
                if start.elapsed() >= max_wait {
                    anyhow::bail!("Timed out waiting for {} ({}) after {:?}", label, addr, max_wait);
                }
                if attempt == 1 || attempt % 5 == 0 {
                    info!("Waiting for {} ({})...", label, addr);
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

pub async fn connect_mysql(url: &str, max_connections: u32) -> Result<MySqlPool> {
    MySqlPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .idle_timeout(Duration::from_secs(300))
        .connect(url)
        .await
        .with_context(|| format!("Failed to connect MySQL pool"))
}

pub async fn connect_redis(url: &str) -> Result<ConnectionManager> {
    let client = redis::Client::open(url).context("Invalid Redis URL")?;
    ConnectionManager::new(client)
        .await
        .context("Failed to create Redis connection manager")
}
