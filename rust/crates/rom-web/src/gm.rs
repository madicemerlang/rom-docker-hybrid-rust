use axum::{
    extract::State,
    response::IntoResponse,
    Form,
};
use rom_gm_client::{GmClient, MailItem};
use sqlx::Row;
use std::collections::HashMap;
use std::sync::Arc;
use tracing::warn;

use crate::AppState;

/// Drop-in replacement for `web/wwwroot/127.0.0.1/user/gmquery.php` (port 80 / 5556).
/// Uses native Rust `rom-gm-client` (Protobuf TCP to GateServer) & parameterized SQLx queries.
pub async fn gmquery_handler(
    State(state): State<Arc<AppState>>,
    Form(params): Form<HashMap<String, String>>,
) -> impl IntoResponse {
    let checknum = params.get("checknum").map(|s| s.trim()).unwrap_or("");
    if !state.valid_gm_codes.iter().any(|c| c == checknum) {
        return "Invalid GM code".to_string();
    }

    let uid_str = params.get("uid").map(|s| s.trim()).unwrap_or("");
    let req_type = params.get("type").map(|s| s.trim()).unwrap_or("");

    match req_type {
        "daoju" | "mail" => {
            let Ok(char_id) = uid_str.parse::<u64>() else {
                return "Parameter error".to_string();
            };
            let item_str = params.get("item").map(|s| s.trim()).unwrap_or("");
            let num_str = params.get("num").map(|s| s.trim()).unwrap_or("1");
            let title = params
                .get("title")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("GM Mail");
            let content = params
                .get("content")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("Item delivery");

            let item_ids: Vec<u64> = item_str
                .split(',')
                .filter_map(|s| s.trim().parse::<u64>().ok())
                .collect();
            let nums: Vec<u64> = num_str
                .split(|c: char| c == ' ' || c == ',')
                .filter_map(|s| s.trim().parse::<u64>().ok())
                .collect();

            if item_ids.is_empty() || item_ids.len() > 4 {
                return "Parameter error (1-4 items allowed)".to_string();
            }

            let items: Vec<MailItem> = item_ids
                .iter()
                .enumerate()
                .map(|(i, &id)| MailItem {
                    item_id: id,
                    count: nums.get(i).copied().unwrap_or(1).max(1),
                })
                .collect();

            let gm = GmClient::new(&state.game_host, state.gm_port, state.server_id);
            match gm.send_mail(char_id, title, content, &items).await {
                Ok(resp) if resp.ret.eq_ignore_ascii_case("success") => "1".to_string(),
                Ok(resp) => {
                    warn!("GM send_mail non-success: {:?}", resp);
                    format!("GM failed: {}", resp.ret)
                }
                Err(e) => {
                    warn!("GM socket error: {}", e);
                    "Could not read input".to_string()
                }
            }
        }
        "execgm" => {
            let Ok(char_id) = uid_str.parse::<u64>() else {
                return "Parameter error".to_string();
            };
            let cmd = params.get("cmd").or_else(|| params.get("command")).map(|s| s.trim()).unwrap_or("");
            if cmd.is_empty() {
                return "Missing command".to_string();
            }
            let gm = GmClient::new(&state.game_host, state.gm_port, state.server_id);
            match gm.exec_gm_cmd(char_id, cmd).await {
                Ok(resp) if resp.ret.eq_ignore_ascii_case("success") => "1".to_string(),
                Ok(resp) => format!("GM failed: {}", resp.ret),
                Err(e) => format!("GM socket error: {}", e),
            }
        }
        "getregister" => {
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
                .fetch_one(&state.db_global)
                .await
                .unwrap_or(0);
            format!("Total number of current accounts: {}", count)
        }
        "getinfo" => {
            let Ok(char_id) = uid_str.parse::<u64>() else {
                return "Parameter error".to_string();
            };
            match sqlx::query("SELECT charid, accid, name, rolelv FROM charbase WHERE charid = ? LIMIT 1")
                .bind(char_id)
                .fetch_optional(&state.db_game)
                .await
            {
                Ok(Some(row)) => {
                    let name: String = row.try_get("name").unwrap_or_default();
                    let lv: u32 = row.try_get("rolelv").unwrap_or(0);
                    let accid: u64 = row.try_get("accid").unwrap_or(0);
                    format!("Character: {} (ID: {}, Lv: {}, AccID: {})", name, char_id, lv, accid)
                }
                _ => "There is no data for this role.".to_string(),
            }
        }
        _ => "Unsupported GM action".to_string(),
    }
}
