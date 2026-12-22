use axum::{
    extract::{ConnectInfo, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Form, Json,
};
use chrono::Local;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::AppState;

fn is_valid_ident(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn client_ip(headers: &HeaderMap, addr: Option<ConnectInfo<SocketAddr>>) -> String {
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff.split(',').next() {
            let trimmed = first.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    addr.map(|c| c.0.ip().to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

fn random_token(len: usize) -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(len)
        .map(char::from)
        .collect()
}

/// Unified extractor accepting either query params or form fields (matching Laravel `$request->acc`).
async fn merge_params(
    query: Option<Query<HashMap<String, String>>>,
    form: Option<Form<HashMap<String, String>>>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(Query(q)) = query {
        map.extend(q);
    }
    if let Some(Form(f)) = form {
        map.extend(f);
    }
    map
}

/// `GET|POST /login` and `/api/login` — exact parity with `ApiGameController::login`.
pub async fn api_login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    addr: Option<ConnectInfo<SocketAddr>>,
    query: Option<Query<HashMap<String, String>>>,
    form: Option<Form<HashMap<String, String>>>,
) -> Response {
    let params = merge_params(query, form).await;
    let acc = params
        .get("acc")
        .or_else(|| params.get("username"))
        .map(|s| s.as_str())
        .unwrap_or("");
    let pwd = params
        .get("pwd")
        .or_else(|| params.get("password"))
        .map(|s| s.as_str())
        .unwrap_or("");

    if !is_valid_ident(acc) || pwd.is_empty() {
        return "0".into_response();
    }

    let ip = client_ip(&headers, addr);
    match authenticate_and_sync(&state, acc, pwd, &ip).await {
        Some(id) => id.to_string().into_response(),
        None => "0".into_response(),
    }
}

pub async fn authenticate_and_sync(
    state: &AppState,
    acc: &str,
    pwd: &str,
    ip: &str,
) -> Option<u64> {
    let row = sqlx::query(
        "SELECT id, username, email, pain_pass FROM users WHERE username = ? AND pain_pass = ? LIMIT 1",
    )
    .bind(acc)
    .bind(pwd)
    .fetch_optional(&state.db_global)
    .await
    .ok()??;

    let id: u64 = row.try_get::<u64, _>("id").ok()?;
    let username: String = row.try_get("username").unwrap_or_else(|_| acc.to_string());
    let email: String = row
        .try_get::<Option<String>, _>("email")
        .ok()
        .flatten()
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| format!("{}@game.local", username));

    // Insert into whitelist
    let _ = sqlx::query("INSERT IGNORE INTO whitelist (accid, flag) VALUES (?, 1)")
        .bind(id)
        .execute(&state.db_global)
        .await;

    // Sync to mygame.account for ProxyServer ReqLoginParamUserCmd verification
    let _ = sqlx::query(
        "INSERT INTO mygame.account (id, account, password, safetycode, email, regtime, status, ip) \
         VALUES (?, ?, ?, '123456', ?, NOW(), '0', ?) \
         ON DUPLICATE KEY UPDATE account = VALUES(account), password = VALUES(password)",
    )
    .bind(id)
    .bind(&username)
    .bind(pwd)
    .bind(&email)
    .bind(ip)
    .execute(&state.db_global)
    .await;

    Some(id)
}

/// `GET|POST /register` and `/api/register` — supports both in-client and JSON panel requests.
pub async fn api_register(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    addr: Option<ConnectInfo<SocketAddr>>,
    query: Option<Query<HashMap<String, String>>>,
    form: Option<Form<HashMap<String, String>>>,
) -> Response {
    let params = merge_params(query, form).await;
    let is_panel = params.contains_key("safetycode")
        || (params.contains_key("account") && !params.contains_key("acc"));

    let acc = params
        .get("acc")
        .or_else(|| params.get("username"))
        .or_else(|| params.get("account"))
        .map(|s| s.trim())
        .unwrap_or("");
    let pwd = params
        .get("pwd")
        .or_else(|| params.get("password"))
        .map(|s| s.as_str())
        .unwrap_or("");
    let email_raw = params.get("email").map(|s| s.trim()).unwrap_or("");
    let safety_code = params
        .get("safetycode")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("123456");
    let ip = client_ip(&headers, addr);

    if is_panel {
        if acc.len() < 4 || acc.len() > 20 || !is_valid_ident(acc) {
            return Json(json!({
                "success": false,
                "message": "Account must be 4-20 letters, numbers, or underscore."
            }))
            .into_response();
        }
        if pwd.len() < 6 || pwd.len() > 32 {
            return Json(json!({
                "success": false,
                "message": "Password must be 6-32 characters."
            }))
            .into_response();
        }
        let email = if email_raw.is_empty() {
            format!("{}@game.local", acc)
        } else {
            email_raw.to_string()
        };

        let exists_users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ?")
            .bind(acc)
            .fetch_one(&state.db_global)
            .await
            .unwrap_or(0);
        let exists_mygame: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM mygame.account WHERE account = ?")
                .bind(acc)
                .fetch_one(&state.db_global)
                .await
                .unwrap_or(0);

        if exists_users > 0 || exists_mygame > 0 {
            return Json(json!({"success": false, "message": "Account already exists."}))
                .into_response();
        }

        match create_account(&state, acc, pwd, &email, safety_code, &ip).await {
            Ok(new_id) => Json(json!({
                "success": true,
                "message": "Registration successful!",
                "account_id": new_id
            }))
            .into_response(),
            Err(e) => Json(json!({"success": false, "message": e.to_string()})).into_response(),
        }
    } else {
        if !is_valid_ident(acc) || !is_valid_ident(pwd) {
            return "0".into_response();
        }

        // If already exists, treat as login (exact ApiGameController behavior)
        if let Some(id) = authenticate_and_sync(&state, acc, pwd, &ip).await {
            return id.to_string().into_response();
        }

        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ?")
            .bind(acc)
            .fetch_one(&state.db_global)
            .await
            .unwrap_or(0);
        if exists > 0 {
            return "0".into_response();
        }

        let email = format!("{}@game.local", acc);
        match create_account(&state, acc, pwd, &email, "123456", &ip).await {
            Ok(id) => id.to_string().into_response(),
            Err(_) => "0".into_response(),
        }
    }
}

pub async fn create_account(
    state: &AppState,
    acc: &str,
    pwd: &str,
    email: &str,
    safety_code: &str,
    ip: &str,
) -> anyhow::Result<u64> {
    let max_id: Option<u64> = sqlx::query_scalar("SELECT MAX(id) FROM users")
        .fetch_one(&state.db_global)
        .await?;
    let new_id = (max_id.unwrap_or(99_999) + 1).max(100_000);
    let hashed = bcrypt::hash(pwd, 10)?;
    let api_token = random_token(60);
    let now_str = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    sqlx::query(
        "INSERT INTO users \
         (id, name, username, email, real_email, password, pain_pass, api_token, staff, status, balance, vip_lv, ip_update, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, 1, 0, 0, ?, ?, ?)",
    )
    .bind(new_id)
    .bind(acc)
    .bind(acc)
    .bind(email)
    .bind(email)
    .bind(&hashed)
    .bind(pwd)
    .bind(&api_token)
    .bind(ip)
    .bind(&now_str)
    .bind(&now_str)
    .execute(&state.db_global)
    .await?;

    let _ = sqlx::query("INSERT IGNORE INTO whitelist (accid, flag) VALUES (?, 1)")
        .bind(new_id)
        .execute(&state.db_global)
        .await;

    let _ = sqlx::query(
        "INSERT INTO mygame.account (id, account, password, safetycode, email, regtime, status, ip) \
         VALUES (?, ?, ?, ?, ?, NOW(), '0', ?) \
         ON DUPLICATE KEY UPDATE account = VALUES(account), password = VALUES(password), safetycode = VALUES(safetycode), email = VALUES(email)",
    )
    .bind(new_id)
    .bind(acc)
    .bind(pwd)
    .bind(safety_code)
    .bind(email)
    .bind(ip)
    .execute(&state.db_global)
    .await;

    Ok(new_id)
}

#[derive(Debug, Deserialize)]
pub struct BlacklistQuery {
    pub username: Option<String>,
    pub acc: Option<String>,
}

pub async fn api_check_blacklist(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    addr: Option<ConnectInfo<SocketAddr>>,
    Query(q): Query<BlacklistQuery>,
) -> Json<serde_json::Value> {
    let username = q.username.or(q.acc).unwrap_or_default();
    let ip = client_ip(&headers, addr);

    let blocked_ip: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mygame.blacklist WHERE ip = ? OR (? != '' AND username = ?)",
    )
    .bind(&ip)
    .bind(&username)
    .bind(&username)
    .fetch_one(&state.db_global)
    .await
    .unwrap_or(0);

    let blocked_user: i64 = if blocked_ip == 0 && !username.is_empty() {
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ? AND status = 0")
            .bind(&username)
            .fetch_one(&state.db_global)
            .await
            .unwrap_or(0)
    } else {
        0
    };

    Json(json!({ "status": if blocked_ip > 0 || blocked_user > 0 { 1 } else { 0 } }))
}

pub async fn api_forgot_password(
    State(state): State<Arc<AppState>>,
    Form(params): Form<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let account = params
        .get("account")
        .or_else(|| params.get("username"))
        .map(|s| s.trim())
        .unwrap_or("");
    let safety = params.get("safetycode").map(|s| s.trim()).unwrap_or("");
    let new_pwd = params
        .get("newPassword")
        .or_else(|| params.get("password"))
        .map(|s| s.as_str())
        .unwrap_or("");
    let confirm = params
        .get("confirmPassword")
        .map(|s| s.as_str())
        .unwrap_or(new_pwd);

    if account.is_empty() || safety.is_empty() || new_pwd.is_empty() {
        return Json(json!({"success": false, "message": "Please fill in all fields."}));
    }
    if new_pwd != confirm {
        return Json(json!({"success": false, "message": "Passwords do not match."}));
    }
    if new_pwd.len() < 6 || new_pwd.len() > 32 {
        return Json(json!({"success": false, "message": "Password must be 6-32 characters."}));
    }

    let expected_code: Option<String> =
        sqlx::query_scalar("SELECT safetycode FROM mygame.account WHERE account = ? LIMIT 1")
            .bind(account)
            .fetch_optional(&state.db_global)
            .await
            .ok()
            .flatten();

    let expected = expected_code.as_deref().unwrap_or("123456");
    if safety != expected {
        return Json(json!({"success": false, "message": "Incorrect safety code."}));
    }

    let Ok(hashed) = bcrypt::hash(new_pwd, 10) else {
        return Json(json!({"success": false, "message": "Hashing failed."}));
    };

    let _ = sqlx::query("UPDATE users SET password = ?, pain_pass = ?, updated_at = NOW() WHERE username = ?")
        .bind(&hashed)
        .bind(new_pwd)
        .bind(account)
        .execute(&state.db_global)
        .await;
    let _ = sqlx::query("UPDATE mygame.account SET password = ? WHERE account = ?")
        .bind(new_pwd)
        .bind(account)
        .execute(&state.db_global)
        .await;

    Json(json!({"success": true, "message": "Password reset successful!"}))
}

pub async fn api_get_ip(
    headers: HeaderMap,
    addr: Option<ConnectInfo<SocketAddr>>,
) -> String {
    client_ip(&headers, addr)
}

pub async fn api_game_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let online: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accbase WHERE charid > 0")
        .fetch_one(&state.db_game)
        .await
        .unwrap_or(0);
    Json(json!({ "status": true, "online": online }))
}
