use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Form, Json,
};
use rand::distributions::Alphanumeric;
use rand::Rng;
use redis::AsyncCommands;
use rom_gm_client::{GmClient, MailItem};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::Row;
use std::collections::HashMap;
use std::sync::Arc;

use crate::api::create_account;
use crate::AppState;

const SESSION_COOKIE: &str = "rom_session";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EquipmentItem {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub tab: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub quality: u8,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone)]
struct SessionUser {
    id: u64,
    username: String,
    balance: i32,
    vip_lv: i32,
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

async fn current_user(state: &AppState, headers: &HeaderMap) -> Option<SessionUser> {
    let token = extract_cookie(headers, SESSION_COOKIE)?;
    let mut redis = state.redis.clone();
    let key = format!("rom_web:sess:{}", token);
    let user_id: Option<u64> = redis.get(&key).await.ok()?;
    let uid = user_id?;

    let row = sqlx::query(
        "SELECT id, username, balance, vip_lv FROM users WHERE id = ? LIMIT 1",
    )
    .bind(uid)
    .fetch_optional(&state.db_global)
    .await
    .ok()??;

    Some(SessionUser {
        id: row.try_get::<u64, _>("id").ok()?,
        username: row.try_get::<Option<String>, _>("username").ok().flatten().unwrap_or_default(),
        balance: row.try_get::<i32, _>("balance").unwrap_or(0),
        vip_lv: row.try_get::<i32, _>("vip_lv").unwrap_or(0),
    })
}

async fn create_session(state: &AppState, user_id: u64) -> String {
    let token: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(40)
        .map(char::from)
        .collect();
    let mut redis = state.redis.clone();
    let key = format!("rom_web:sess:{}", token);
    let _: Result<(), _> = redis.set_ex(&key, user_id, 7 * 86400).await;
    token
}

fn layout(title: &str, nav_user: Option<&SessionUser>, body: &str) -> Html<String> {
    let nav = match nav_user {
        Some(u) => format!(
            r#"<nav class="nav">
                <a class="brand" href="/home">ROM EP5 Portal</a>
                <div class="links">
                    <a href="/home">Dashboard</a>
                    <a href="/equipment_shop">Equipment Shop</a>
                    <a href="/reset_stamina">Reset Stamina</a>
                    <a href="/change_channel">Channel</a>
                    <a href="/server_info">Server Info</a>
                    <span class="pill">{}</span>
                    <a class="btn-outline" href="/logout">Logout</a>
                </div>
            </nav>"#,
            html_escape(&u.username)
        ),
        None => r#"<nav class="nav">
                <a class="brand" href="/">ROM EP5 Portal</a>
                <div class="links">
                    <a href="/server_info">Server Info</a>
                    <a href="/login">Login</a>
                    <a class="btn-primary" href="/register">Register</a>
                </div>
            </nav>"#
            .to_string(),
    };

    Html(format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title} — Ragnarok M EP5</title>
<style>
:root {{ --bg:#0f172a; --card:#1e293b; --border:#334155; --text:#f1f5f9; --muted:#94a3b8; --accent:#38bdf8; --ok:#22c55e; --err:#ef4444; }}
* {{ box-sizing:border-box; }}
body {{ margin:0; font-family:system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--text); line-height:1.5; }}
.nav {{ display:flex; justify-content:space-between; align-items:center; padding:12px 24px; background:#0b1120; border-bottom:1px solid var(--border); flex-wrap:wrap; gap:12px; }}
.brand {{ font-weight:700; color:var(--accent); text-decoration:none; font-size:1.1rem; }}
.links {{ display:flex; align-items:center; gap:14px; flex-wrap:wrap; }}
.links a {{ color:var(--text); text-decoration:none; font-size:.92rem; }}
.links a:hover {{ color:var(--accent); }}
.container {{ max-width:1100px; margin:24px auto; padding:0 16px; }}
.card {{ background:var(--card); border:1px solid var(--border); border-radius:10px; padding:20px; margin-bottom:18px; }}
.grid {{ display:grid; grid-template-columns:repeat(auto-fill,minmax(260px,1fr)); gap:14px; }}
input,select {{ width:100%; padding:10px 12px; border-radius:6px; border:1px solid var(--border); background:#0f172a; color:var(--text); margin:6px 0 12px; }}
button,.btn-primary {{ background:var(--accent); color:#0f172a; border:none; padding:9px 16px; border-radius:6px; font-weight:600; cursor:pointer; text-decoration:none; display:inline-block; }}
.btn-outline {{ border:1px solid var(--border); padding:6px 12px; border-radius:6px; }}
.pill {{ background:#0f172a; border:1px solid var(--border); padding:4px 10px; border-radius:999px; font-size:.82rem; color:var(--accent); }}
.alert-ok {{ background:rgba(34,197,94,.15); border:1px solid var(--ok); color:#bbf7d0; padding:10px 14px; border-radius:6px; margin-bottom:14px; }}
.alert-err {{ background:rgba(239,68,68,.15); border:1px solid var(--err); color:#fecaca; padding:10px 14px; border-radius:6px; margin-bottom:14px; }}
table {{ width:100%; border-collapse:collapse; }}
th,td {{ padding:10px; border-bottom:1px solid var(--border); text-align:left; font-size:.92rem; }}
.muted {{ color:var(--muted); font-size:.86rem; }}
.tabs {{ display:flex; gap:8px; flex-wrap:wrap; margin-bottom:14px; }}
.tab {{ background:#0f172a; color:var(--text); border:1px solid var(--border); padding:6px 12px; border-radius:6px; cursor:pointer; font-size:.85rem; }}
.tab.active {{ background:var(--accent); color:#0f172a; border-color:var(--accent); font-weight:600; }}
.item-card {{ background:#0f172a; border:1px solid var(--border); border-radius:8px; padding:12px; display:flex; flex-direction:column; justify-content:space-between; gap:8px; }}
</style>
</head>
<body>
{nav}
<main class="container">{body}</main>
</body>
</html>"#,
        title = html_escape(title),
        nav = nav,
        body = body
    ))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub async fn index_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if current_user(&state, &headers).await.is_some() {
        return Redirect::to("/home").into_response();
    }
    let body = r#"<div class="card">
        <h1>Ragnarok M: Eternal Love (EP 5.0) — Hybrid Rust Portal</h1>
        <p class="muted">Lightweight Rust web gateway, OTA hotpatch server, and free Equipment Shop with instant in-game mailbox delivery.</p>
        <p><a class="btn-primary" href="/login">Sign In</a> &nbsp; <a class="btn-outline" style="color:#f1f5f9;text-decoration:none" href="/register">Create Account</a></p>
    </div>"#;
    layout("Welcome", None, body).into_response()
}

pub async fn login_page(Query(q): Query<HashMap<String, String>>) -> Html<String> {
    let err = q
        .get("err")
        .map(|e| format!(r#"<div class="alert-err">{}</div>"#, html_escape(e)))
        .unwrap_or_default();
    let ok = q
        .get("ok")
        .map(|m| format!(r#"<div class="alert-ok">{}</div>"#, html_escape(m)))
        .unwrap_or_default();
    let body = format!(
        r#"<div class="card" style="max-width:440px;margin:40px auto">
            <h2>Login</h2>
            {err}{ok}
            <form method="post" action="/login">
                <label>Username or Email</label>
                <input name="email" required minlength="4" maxlength="64" autocomplete="username">
                <label>Password</label>
                <input type="password" name="password" required minlength="4" maxlength="32" autocomplete="current-password">
                <button type="submit">Login</button>
            </form>
            <p class="muted" style="margin-top:12px">No account? <a href="/register" style="color:var(--accent)">Register here</a></p>
        </div>"#
    );
    layout("Login", None, &body)
}

pub async fn login_submit(
    State(state): State<Arc<AppState>>,
    Form(params): Form<HashMap<String, String>>,
) -> Response {
    let ident = params
        .get("email")
        .or_else(|| params.get("username"))
        .map(|s| s.trim())
        .unwrap_or("");
    let pwd = params.get("password").map(|s| s.as_str()).unwrap_or("");

    let row = sqlx::query(
        "SELECT id, password, pain_pass FROM users WHERE username = ? OR email = ? LIMIT 1",
    )
    .bind(ident)
    .bind(ident)
    .fetch_optional(&state.db_global)
    .await
    .ok()
    .flatten();

    if let Some(row) = row {
        let uid: u64 = row.try_get::<u64, _>("id").unwrap_or(0);
        let hash: String = row.try_get("password").unwrap_or_default();
        let plain: String = row.try_get("pain_pass").unwrap_or_default();

        let valid = (!plain.is_empty() && plain == pwd)
            || (!hash.is_empty() && bcrypt::verify(pwd, &hash).unwrap_or(false));

        if valid && uid > 0 {
            let token = create_session(&state, uid).await;
            let cookie = format!(
                "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800",
                SESSION_COOKIE, token
            );
            return (
                StatusCode::SEE_OTHER,
                [(header::SET_COOKIE, cookie), (header::LOCATION, "/home".to_string())],
            )
                .into_response();
        }
    }

    Redirect::to("/login?err=Username+or+password+incorrect").into_response()
}

pub async fn register_page(Query(q): Query<HashMap<String, String>>) -> Html<String> {
    let err = q
        .get("err")
        .map(|e| format!(r#"<div class="alert-err">{}</div>"#, html_escape(e)))
        .unwrap_or_default();
    let body = format!(
        r#"<div class="card" style="max-width:440px;margin:40px auto">
            <h2>Register Account</h2>
            {err}
            <form method="post" action="/register">
                <label>Username (4-20 letters/numbers/_)</label>
                <input name="username" required minlength="4" maxlength="20">
                <label>Email (optional)</label>
                <input type="email" name="email" placeholder="player@game.local">
                <label>Password (6-32 characters)</label>
                <input type="password" name="password" required minlength="6" maxlength="32">
                <button type="submit">Create Account</button>
            </form>
        </div>"#
    );
    layout("Register", None, &body)
}

pub async fn register_submit(
    State(state): State<Arc<AppState>>,
    Form(params): Form<HashMap<String, String>>,
) -> Response {
    let acc = params.get("username").map(|s| s.trim()).unwrap_or("");
    let pwd = params.get("password").map(|s| s.as_str()).unwrap_or("");
    let email_raw = params.get("email").map(|s| s.trim()).unwrap_or("");

    if acc.len() < 4 || acc.len() > 20 || !acc.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Redirect::to("/register?err=Username+must+be+4-20+alphanumeric+characters").into_response();
    }
    if pwd.len() < 6 || pwd.len() > 32 {
        return Redirect::to("/register?err=Password+must+be+6-32+characters").into_response();
    }

    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ?")
        .bind(acc)
        .fetch_one(&state.db_global)
        .await
        .unwrap_or(0);
    if exists > 0 {
        return Redirect::to("/register?err=Username+already+exists").into_response();
    }

    let email = if email_raw.is_empty() {
        format!("{}@game.local", acc)
    } else {
        email_raw.to_string()
    };

    match create_account(&state, acc, pwd, &email, "123456", "127.0.0.1").await {
        Ok(uid) => {
            let token = create_session(&state, uid).await;
            let cookie = format!(
                "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800",
                SESSION_COOKIE, token
            );
            (
                StatusCode::SEE_OTHER,
                [(header::SET_COOKIE, cookie), (header::LOCATION, "/home".to_string())],
            )
                .into_response()
        }
        Err(e) => {
            tracing::warn!("Portal register failed for '{}': {}", acc, e);
            Redirect::to("/register?err=Registration+failed").into_response()
        }
    }
}

pub async fn logout_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(token) = extract_cookie(&headers, SESSION_COOKIE) {
        let mut redis = state.redis.clone();
        let _: Result<(), _> = redis.del(format!("rom_web:sess:{}", token)).await;
    }
    let clear = format!("{}=; Path=/; HttpOnly; Max-Age=0", SESSION_COOKIE);
    (
        StatusCode::SEE_OTHER,
        [(header::SET_COOKIE, clear), (header::LOCATION, "/login".to_string())],
    )
        .into_response()
}

pub async fn home_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };

    let chars = fetch_characters(&state, user.id).await;
    let mut rows_html = String::new();
    for (cid, name, lv, zoneid, online) in &chars {
        let badge = if *online {
            r#"<span style="color:#22c55e;font-weight:600">Online</span>"#
        } else {
            r#"<span class="muted">Offline</span>"#
        };
        rows_html.push_str(&format!(
            "<tr><td>{}</td><td><strong>{}</strong></td><td>Lv. {}</td><td>{}</td><td>{}</td></tr>",
            cid,
            html_escape(name),
            lv,
            zoneid,
            badge
        ));
    }
    if rows_html.is_empty() {
        rows_html = r#"<tr><td colspan="5" class="muted">No characters found yet. Log in via ROM.apk to create one!</td></tr>"#.to_string();
    }

    let msg = q
        .get("ok")
        .map(|m| format!(r#"<div class="alert-ok">{}</div>"#, html_escape(m)))
        .unwrap_or_default();

    let body = format!(
        r#"{msg}
        <div class="card">
            <h2>Account Dashboard</h2>
            <p><strong>Username:</strong> {uname} &nbsp;|&nbsp; <strong>Account ID:</strong> {uid} &nbsp;|&nbsp; <strong>VIP Lv:</strong> {vip} &nbsp;|&nbsp; <strong>Balance:</strong> {bal}</p>
            <p><a class="btn-primary" href="/equipment_shop">Open Free Equipment Shop ({count} Items)</a></p>
        </div>
        <div class="card">
            <h3>Your Characters</h3>
            <table>
                <thead><tr><th>Char ID</th><th>Name</th><th>Level</th><th>Channel</th><th>Status</th></tr></thead>
                <tbody>{rows_html}</tbody>
            </table>
        </div>
        <div class="card" style="max-width:480px">
            <h3>Change Password</h3>
            <form method="post" action="/change_password">
                <label>New Password (6-32 alphanumeric)</label>
                <input type="password" name="password" required minlength="6" maxlength="32">
                <button type="submit">Update Password</button>
            </form>
        </div>"#,
        uname = html_escape(&user.username),
        uid = user.id,
        vip = user.vip_lv,
        bal = user.balance,
        count = state.equipment_count,
    );
    layout("Dashboard", Some(&user), &body).into_response()
}

pub async fn change_password_submit(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(params): Form<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };
    let pwd = params.get("password").map(|s| s.as_str()).unwrap_or("");
    if pwd.len() < 6 || pwd.len() > 32 {
        return Redirect::to("/home").into_response();
    }
    if let Ok(hashed) = bcrypt::hash(pwd, 10) {
        let _ = sqlx::query(
            "UPDATE users SET password = ?, pain_pass = ?, updated_at = NOW() WHERE id = ?",
        )
        .bind(&hashed)
        .bind(pwd)
        .bind(user.id)
        .execute(&state.db_global)
        .await;
        let _ = sqlx::query("UPDATE mygame.account SET password = ? WHERE id = ?")
            .bind(pwd)
            .bind(user.id)
            .execute(&state.db_global)
            .await;
    }
    Redirect::to("/home?ok=Password+updated+successfully").into_response()
}

pub async fn equipment_shop_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };
    if !state.equipment_shop_enabled {
        return Redirect::to("/home").into_response();
    }

    let chars = fetch_characters(&state, user.id).await;
    let mut char_opts = String::new();
    for (cid, name, lv, _, _) in &chars {
        char_opts.push_str(&format!(
            r#"<option value="{}">{} (Lv. {} — ID {})</option>"#,
            cid,
            html_escape(name),
            lv,
            cid
        ));
    }

    let body = format!(
        r#"<div class="card">
            <h2>Equipment Shop (Instant In-Game Mailbox Delivery)</h2>
            <div id="toast"></div>
            <label>Target Character</label>
            <select id="char_id">{char_opts}</select>
            <label>Search Item by Name, ID, or Category</label>
            <input id="q" placeholder="e.g. Baphomet, Night Feather, +15, 900166..." autocomplete="off">
            <div class="tabs" id="tabs"></div>
            <div id="count" class="muted" style="margin-bottom:10px"></div>
            <div id="grid" class="grid"></div>
        </div>
        <script>
        let allItems = [], currentTab = 'All';
        async function loadCatalog() {{
            const res = await fetch('/api/equipment_catalog');
            allItems = await res.json();
            const tabs = ['All', ...new Set(allItems.map(i => i.tab).filter(Boolean))];
            document.getElementById('tabs').innerHTML = tabs.map(t =>
                `<button type="button" class="tab ${{t===currentTab?'active':''}}" onclick="setTab('${{t.replace(/'/g,"\\'")}}')">${{t}}</button>`
            ).join('');
            render();
        }}
        function setTab(t) {{
            currentTab = t;
            document.querySelectorAll('.tab').forEach(b => b.classList.toggle('active', b.textContent === t));
            render();
        }}
        function render() {{
            const q = document.getElementById('q').value.trim().toLowerCase();
            const filtered = allItems.filter(i => {{
                if (currentTab !== 'All' && i.tab !== currentTab) return false;
                if (!q) return true;
                return String(i.id).includes(q) || (i.name||'').toLowerCase().includes(q) || (i.category||'').toLowerCase().includes(q);
            }});
            const shown = filtered.slice(0, 80);
            document.getElementById('count').textContent = `Showing ${{shown.length}} of ${{filtered.length}} matching items (Total catalog: ${{allItems.length}})`;
            document.getElementById('grid').innerHTML = shown.map(i => `
                <div class="item-card">
                    <div>
                        <div style="font-weight:600">${{esc(i.name)}}</div>
                        <div class="muted">ID: ${{i.id}} • ${{esc(i.tab)}} / ${{esc(i.category)}}</div>
                    </div>
                    <button type="button" onclick="claim(${{i.id}}, this)" data-name="${{esc(i.name)}}">Claim Free</button>
                </div>
            `).join('');
        }}
        function esc(s) {{ return String(s||'').replace(/[&<>"]/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}}[c])); }}
        async function claim(itemId, btn) {{
            const charId = document.getElementById('char_id').value;
            if (!charId) return showToast('Please create a character in-game first.', false);
            btn.disabled = true;
            const form = new URLSearchParams({{ char_id: charId, item_id: itemId, item_name: btn.dataset.name }});
            try {{
                const res = await fetch('/submit_claim_equipment', {{
                    method: 'POST',
                    headers: {{ 'Accept': 'application/json', 'Content-Type': 'application/x-www-form-urlencoded' }},
                    body: form
                }});
                const data = await res.json();
                showToast(data.message || 'Done', data.status === 'success');
            }} catch (e) {{
                showToast('Network error: ' + e, false);
            }} finally {{
                setTimeout(() => btn.disabled = false, 1500);
            }}
        }}
        function showToast(msg, ok) {{
            document.getElementById('toast').innerHTML = `<div class="${{ok?'alert-ok':'alert-err'}}">${{esc(msg)}}</div>`;
        }}
        document.getElementById('q').addEventListener('input', render);
        loadCatalog();
        </script>"#
    );
    layout("Equipment Shop", Some(&user), &body).into_response()
}

pub async fn equipment_catalog_api(State(state): State<Arc<AppState>>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        state.equipment_catalog_json.as_str().to_owned(),
    )
        .into_response()
}

pub async fn submit_claim_equipment(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(params): Form<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"status": "error", "message": "Please log in first."})),
        )
            .into_response();
    };
    if !state.equipment_shop_enabled {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"status": "error", "message": "Equipment Shop is closed."})),
        )
            .into_response();
    }

    let Ok(char_id) = params.get("char_id").unwrap_or(&String::new()).parse::<u64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "Invalid character ID."})),
        )
            .into_response();
    };
    let Ok(item_id) = params.get("item_id").unwrap_or(&String::new()).parse::<u64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "Invalid item ID."})),
        )
            .into_response();
    };
    let item_name = params
        .get("item_name")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("Item #{}", item_id));

    // Verify character belongs to logged-in user
    let char_row = sqlx::query("SELECT name FROM charbase WHERE charid = ? AND accid = ? LIMIT 1")
        .bind(char_id)
        .bind(user.id)
        .fetch_optional(&state.db_game)
        .await
        .ok()
        .flatten();

    let Some(char_row) = char_row else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "Selected character does not belong to your account."})),
        )
            .into_response();
    };
    let char_name: String = char_row.try_get("name").unwrap_or_default();

    // 3-second spam prevention in Redis
    let rate_key = format!("rom_web:claim_cd:{}", user.id);
    let mut redis = state.redis.clone();
    let set_res: Option<String> = redis::cmd("SET")
        .arg(&rate_key)
        .arg("1")
        .arg("EX")
        .arg(3)
        .arg("NX")
        .query_async(&mut redis)
        .await
        .unwrap_or(Some("OK".to_string()));
    if set_res.is_none() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"status": "error", "message": "Please wait 3 seconds before claiming again."})),
        )
            .into_response();
    }

    // Native Rust TCP Protobuf mail delivery directly to GateServer!
    let gm = GmClient::new(&state.game_host, state.gm_port, state.server_id);
    let content = format!("Claimed {} (FREE) from the Equipment Shop.", item_name);
    let items = [MailItem { item_id, count: 1 }];

    match gm.send_mail(char_id, "Equipment Shop", &content, &items).await {
        Ok(resp) if resp.ret.eq_ignore_ascii_case("success") => Json(json!({
            "status": "success",
            "message": format!("{} sent directly to {}'s in-game mailbox!", item_name, char_name)
        }))
        .into_response(),
        Ok(resp) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "status": "error",
                "message": format!("Game server rejected delivery: {}", resp.ret)
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "status": "error",
                "message": format!("Game server offline or unreachable ({})", e)
            })),
        )
            .into_response(),
    }
}

pub async fn reset_stamina_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };
    let chars = fetch_characters(&state, user.id).await;
    let mut opts = String::new();
    for (cid, name, lv, _, _) in &chars {
        opts.push_str(&format!(
            r#"<option value="{}">{} (Lv. {})</option>"#,
            cid,
            html_escape(name),
            lv
        ));
    }
    let msg = q
        .get("msg")
        .map(|m| format!(r#"<div class="alert-ok">{}</div>"#, html_escape(m)))
        .unwrap_or_default();
    let body = format!(
        r#"<div class="card" style="max-width:520px">
            <h2>Reset Combat Stamina</h2>
            {msg}
            <form method="post" action="/submit_reset_stamina">
                <label>Character</label>
                <select name="char_id">{opts}</select>
                <button type="submit">Reset Stamina (Via GM Socket)</button>
            </form>
        </div>"#
    );
    layout("Reset Stamina", Some(&user), &body).into_response()
}

pub async fn submit_reset_stamina(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(params): Form<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };
    let Ok(char_id) = params.get("char_id").unwrap_or(&String::new()).parse::<u64>() else {
        return Redirect::to("/reset_stamina?msg=Invalid+character").into_response();
    };
    let owned: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM charbase WHERE charid = ? AND accid = ?")
            .bind(char_id)
            .bind(user.id)
            .fetch_one(&state.db_game)
            .await
            .unwrap_or(0);
    if owned == 0 {
        return Redirect::to("/reset_stamina?msg=Character+not+owned").into_response();
    }

    let gm = GmClient::new(&state.game_host, state.gm_port, state.server_id);
    let msg = match gm.exec_gm_cmd(char_id, "resetbattletime").await {
        Ok(r) if r.ret.eq_ignore_ascii_case("success") => "Combat+stamina+reset+sent!",
        _ => "Game+server+offline+or+character+offline",
    };
    Redirect::to(&format!("/reset_stamina?msg={}", msg)).into_response()
}

pub async fn change_channel_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };
    let chars = fetch_characters(&state, user.id).await;
    let mut char_opts = String::new();
    for (cid, name, lv, zoneid, _) in &chars {
        char_opts.push_str(&format!(
            r#"<option value="{}">{} (Lv. {} — Current: {})</option>"#,
            cid,
            html_escape(name),
            lv,
            zoneid
        ));
    }
    let msg = q
        .get("msg")
        .map(|m| format!(r#"<div class="alert-ok">{}</div>"#, html_escape(m)))
        .unwrap_or_default();
    let body = format!(
        r#"<div class="card" style="max-width:520px">
            <h2>Change Channel</h2>
            {msg}
            <p class="muted">Ensure your character is offline before switching channels.</p>
            <form method="post" action="/submit_change_channel">
                <label>Character</label>
                <select name="char_id">{char_opts}</select>
                <label>Target Channel ID</label>
                <input name="channel_id" value="100020001" required>
                <button type="submit">Update Channel</button>
            </form>
        </div>"#
    );
    layout("Change Channel", Some(&user), &body).into_response()
}

pub async fn submit_change_channel(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(params): Form<HashMap<String, String>>,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };
    let Ok(char_id) = params.get("char_id").unwrap_or(&String::new()).parse::<u64>() else {
        return Redirect::to("/change_channel?msg=Invalid+character").into_response();
    };
    let Ok(channel_id) = params.get("channel_id").unwrap_or(&String::new()).parse::<u32>() else {
        return Redirect::to("/change_channel?msg=Invalid+channel").into_response();
    };
    let _ = sqlx::query("UPDATE charbase SET zoneid = ? WHERE charid = ? AND accid = ?")
        .bind(channel_id)
        .bind(char_id)
        .bind(user.id)
        .execute(&state.db_game)
        .await;
    Redirect::to("/change_channel?msg=Channel+updated").into_response()
}

pub async fn server_info_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Html<String> {
    let user = current_user(&state, &headers).await;
    let accounts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db_global)
        .await
        .unwrap_or(0);
    let characters: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM charbase")
        .fetch_one(&state.db_game)
        .await
        .unwrap_or(0);
    let online: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accbase WHERE charid > 0")
        .fetch_one(&state.db_game)
        .await
        .unwrap_or(0);

    let body = format!(
        r#"<div class="card">
            <h2>Server Information</h2>
            <table>
                <tr><th>Engine</th><td>Ragnarok M EP 5.0 (Hybrid Rust Web/Supervisor + Optimized C++)</td></tr>
                <tr><th>Server IP</th><td>{}</td></tr>
                <tr><th>Registered Accounts</th><td>{}</td></tr>
                <tr><th>Total Characters</th><td>{}</td></tr>
                <tr><th>Players Online</th><td>{}</td></tr>
                <tr><th>Equipment Shop Items</th><td>{}</td></tr>
            </table>
        </div>"#,
        html_escape(&state.cfg.server_ip),
        accounts,
        characters,
        online,
        state.equipment_count
    );
    layout("Server Info", user.as_ref(), &body)
}

async fn fetch_characters(state: &AppState, acc_id: u64) -> Vec<(u64, String, u32, u32, bool)> {
    let rows = sqlx::query(
        "SELECT charid, name, rolelv, zoneid FROM charbase WHERE accid = ? ORDER BY rolelv DESC",
    )
    .bind(acc_id)
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let cid = row.try_get::<u64, _>("charid").unwrap_or(0);
        let name: String = row.try_get("name").unwrap_or_default();
        let lv: u32 = row.try_get("rolelv").unwrap_or(1);
        let zoneid: u32 = row.try_get("zoneid").unwrap_or(100020001);
        let online: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accbase WHERE charid = ?")
            .bind(cid)
            .fetch_one(&state.db_game)
            .await
            .unwrap_or(0);
        out.push((cid, name, lv, zoneid, online > 0));
    }
    out
}
