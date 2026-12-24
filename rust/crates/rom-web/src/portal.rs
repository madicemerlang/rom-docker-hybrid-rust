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
use crate::currency::{
    extract_lottery_coin, extract_pending_mail_currency, format_i64, format_u64,
    ITEM_ID_BIG_CAT_COIN, ITEM_ID_ZENY, MAX_BCC_PER_ADD, MAX_BCC_TOTAL, MAX_ZENY_PER_ADD,
};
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

#[derive(Debug, Clone, Serialize)]
struct CharacterCurrency {
    char_id: u64,
    name: String,
    level: u32,
    zone_id: u32,
    online: bool,
    zeny: i64,
    big_cat_coin: u64,
    pending_zeny: u64,
    pending_bcc: u64,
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
                    <a href="/currency">Currency</a>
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
.stat-grid {{ display:grid; grid-template-columns:repeat(auto-fit,minmax(240px,1fr)); gap:14px; margin-bottom:18px; }}
.stat-card {{ background:var(--card); border:1px solid var(--border); border-radius:10px; padding:18px; }}
.stat-label {{ color:var(--muted); font-size:.82rem; text-transform:uppercase; letter-spacing:.04em; }}
.stat-val {{ font-size:1.75rem; font-weight:700; margin-top:4px; font-variant-numeric:tabular-nums; }}
.zeny {{ color:#fbbf24; }}
.bcc {{ color:#c084fc; }}
.badge-pending {{ display:inline-block; margin-top:6px; padding:2px 8px; border-radius:999px; font-size:.78rem; background:rgba(56,189,248,.14); border:1px solid rgba(56,189,248,.4); color:#7dd3fc; }}
.presets {{ display:flex; flex-wrap:wrap; gap:8px; margin:-4px 0 14px; }}
.preset-btn {{ background:#0f172a; color:var(--text); border:1px solid var(--border); padding:6px 12px; border-radius:6px; font-size:.84rem; font-weight:500; cursor:pointer; }}
.preset-btn:hover {{ border-color:var(--accent); color:var(--accent); }}
.row-between {{ display:flex; justify-content:space-between; align-items:center; flex-wrap:wrap; gap:10px; }}
.num {{ font-variant-numeric:tabular-nums; font-weight:600; }}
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

fn get_row_string(row: &sqlx::mysql::MySqlRow, col: &str) -> String {
    if let Ok(Some(s)) = row.try_get::<Option<String>, _>(col) {
        return s;
    }
    if let Ok(Some(bytes)) = row.try_get::<Option<Vec<u8>>, _>(col) {
        return String::from_utf8_lossy(&bytes).into_owned();
    }
    String::new()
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

    let chars = fetch_character_currencies(&state, user.id).await;
    let mut rows_html = String::new();
    for c in &chars {
        let badge = if c.online {
            r#"<span style="color:#22c55e;font-weight:600">Online</span>"#
        } else {
            r#"<span class="muted">Offline</span>"#
        };
        rows_html.push_str(&format!(
            r#"<tr><td>{}</td><td><strong>{}</strong></td><td>Lv. {}</td><td class="num zeny">{}</td><td class="num bcc">{}</td><td>{}</td><td>{}</td></tr>"#,
            c.char_id,
            html_escape(&c.name),
            c.level,
            format_i64(c.zeny),
            format_u64(c.big_cat_coin),
            c.zone_id,
            badge
        ));
    }
    if rows_html.is_empty() {
        rows_html = r#"<tr><td colspan="7" class="muted">No characters found yet. Log in via ROM.apk to create one!</td></tr>"#.to_string();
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
            <p style="display:flex;gap:10px;flex-wrap:wrap">
                <a class="btn-primary" href="/currency">Manage Currency (Zeny &amp; Big Cat Coin)</a>
                <a class="btn-outline" style="color:#f1f5f9;text-decoration:none;padding:9px 16px" href="/equipment_shop">Open Free Equipment Shop ({count} Items)</a>
            </p>
        </div>
        <div class="card">
            <h3>Your Characters</h3>
            <table>
                <thead><tr><th>Char ID</th><th>Name</th><th>Level</th><th>Zeny</th><th>Big Cat Coin</th><th>Channel</th><th>Status</th></tr></thead>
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
            <div style="display:grid;grid-template-columns:2fr 1fr;gap:12px;align-items:end">
                <div>
                    <label>Target Character</label>
                    <select id="char_id">{char_opts}</select>
                </div>
                <div>
                    <label>Default Quantity (1-999)</label>
                    <div style="display:flex;gap:6px;align-items:center;margin:6px 0 12px">
                        <input id="default_qty" type="number" min="1" max="999" value="1" oninput="syncDefaultQty()" style="width:84px;margin:0">
                        <button type="button" class="preset-btn" onclick="setDefaultQty(1)">1</button>
                        <button type="button" class="preset-btn" onclick="setDefaultQty(5)">5</button>
                        <button type="button" class="preset-btn" onclick="setDefaultQty(10)">10</button>
                        <button type="button" class="preset-btn" onclick="setDefaultQty(50)">50</button>
                        <button type="button" class="preset-btn" onclick="setDefaultQty(100)">100</button>
                    </div>
                </div>
            </div>
            <div style="display:grid;grid-template-columns:2fr 1fr;gap:12px;align-items:end">
                <div>
                    <label>Search Item by Name, ID, or Category</label>
                    <input id="q" placeholder="e.g. Thief Clothes, Refine +15 Armor, Orleans, 42046..." autocomplete="off">
                </div>
                <div id="cat-wrap" style="display:none">
                    <label>Sub-Category</label>
                    <select id="cat_filter" onchange="onFilterChange()"></select>
                </div>
            </div>
            <div class="tabs" id="tabs"></div>
            <div id="count" class="muted" style="margin-bottom:10px"></div>
            <div id="grid" class="grid"></div>
            <div id="load-more-wrap" style="text-align:center;margin-top:16px"></div>
        </div>
        <script>
        let allItems = [], currentTab = 'All', currentCat = 'All', visibleLimit = 80;
        function norm(s) {{ return String(s||'').toLowerCase().replace(/[\u2018\u2019]/g, "'"); }}
        function getDefaultQty() {{
            const v = parseInt(document.getElementById('default_qty').value, 10);
            return (Number.isFinite(v) && v >= 1) ? Math.min(v, 999) : 1;
        }}
        function setDefaultQty(v) {{
            document.getElementById('default_qty').value = v;
            syncDefaultQty();
        }}
        function syncDefaultQty() {{
            const v = getDefaultQty();
            document.querySelectorAll('.qty-input').forEach(inp => {{ inp.value = v; }});
        }}
        async function loadCatalog() {{
            const res = await fetch('/api/equipment_catalog');
            allItems = await res.json();
            const counts = {{}};
            allItems.forEach(i => {{ if (i.tab) counts[i.tab] = (counts[i.tab] || 0) + 1; }});
            const tabs = ['All', ...Object.keys(counts)];
            document.getElementById('tabs').innerHTML = tabs.map(t => {{
                const cnt = t === 'All' ? allItems.length : (counts[t] || 0);
                return `<button type="button" class="tab ${{t===currentTab?'active':''}}" data-tab="${{esc(t)}}" onclick="setTab(this.dataset.tab)">${{esc(t)}} (${{cnt.toLocaleString('en-US')}})</button>`;
            }}).join('');
            updateCategoryFilter();
            render();
        }}
        function updateCategoryFilter() {{
            const tabItems = currentTab === 'All' ? allItems : allItems.filter(i => i.tab === currentTab);
            const cats = [...new Set(tabItems.map(i => i.category).filter(Boolean))].sort();
            const wrap = document.getElementById('cat-wrap');
            const sel = document.getElementById('cat_filter');
            if (cats.length > 1) {{
                wrap.style.display = 'block';
                sel.innerHTML = `<option value="All">All Categories (${{cats.length}})</option>` +
                    cats.map(c => `<option value="${{esc(c)}}">${{esc(c)}}</option>`).join('');
                sel.value = 'All';
            }} else {{
                wrap.style.display = 'none';
                sel.innerHTML = '<option value="All">All</option>';
            }}
            currentCat = 'All';
        }}
        function setTab(t) {{
            currentTab = t;
            visibleLimit = 80;
            document.querySelectorAll('.tab').forEach(b => b.classList.toggle('active', b.dataset.tab === t));
            updateCategoryFilter();
            render();
        }}
        function onFilterChange() {{
            currentCat = document.getElementById('cat_filter').value || 'All';
            visibleLimit = 80;
            render();
        }}
        function loadMore() {{
            visibleLimit += 80;
            render();
        }}
        function render() {{
            const q = norm(document.getElementById('q').value.trim());
            const filtered = allItems.filter(i => {{
                if (currentTab !== 'All' && i.tab !== currentTab) return false;
                if (currentCat !== 'All' && i.category !== currentCat) return false;
                if (!q) return true;
                return String(i.id).includes(q) || norm(i.name).includes(q) || norm(i.category).includes(q) || norm(i.tab).includes(q);
            }});
            const shown = filtered.slice(0, visibleLimit);
            const defQty = getDefaultQty();
            document.getElementById('count').textContent = `Showing ${{shown.length.toLocaleString('en-US')}} of ${{filtered.length.toLocaleString('en-US')}} matching items (Total catalog: ${{allItems.length.toLocaleString('en-US')}})`;
            document.getElementById('grid').innerHTML = shown.map(i => `
                <div class="item-card">
                    <div>
                        <div style="font-weight:600">${{esc(i.name)}}</div>
                        <div class="muted">ID: ${{i.id}} • ${{esc(i.tab)}} / ${{esc(i.category)}}</div>
                    </div>
                    <div style="display:flex;gap:8px;align-items:center">
                        <input type="number" class="qty-input" min="1" max="999" value="${{defQty}}" title="Quantity" style="width:74px;margin:0;padding:8px 10px">
                        <button type="button" style="flex:1" onclick="claim(${{i.id}}, this)" data-name="${{esc(i.name)}}">Claim Free</button>
                    </div>
                </div>
            `).join('');
            const remaining = filtered.length - shown.length;
            document.getElementById('load-more-wrap').innerHTML = remaining > 0
                ? `<button type="button" class="preset-btn" onclick="loadMore()">Load More (${{remaining.toLocaleString('en-US')}} remaining)</button>`
                : '';
        }}
        function esc(s) {{ return String(s||'').replace(/[&<>"]/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}}[c])); }}
        async function claim(itemId, btn) {{
            const charId = document.getElementById('char_id').value;
            if (!charId) return showToast('Please create a character in-game first.', false);
            const qtyInput = btn.parentElement ? btn.parentElement.querySelector('.qty-input') : null;
            const qty = qtyInput ? parseInt(qtyInput.value, 10) : getDefaultQty();
            if (!Number.isFinite(qty) || qty < 1 || qty > 999) {{
                return showToast('Quantity must be between 1 and 999.', false);
            }}
            btn.disabled = true;
            const form = new URLSearchParams({{ char_id: charId, item_id: itemId, item_name: btn.dataset.name, quantity: String(qty) }});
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
        document.getElementById('q').addEventListener('input', () => {{ visibleLimit = 80; render(); }});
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
    let quantity: u64 = match params
        .get("quantity")
        .or_else(|| params.get("count"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match raw.parse::<u64>() {
            Ok(q) if (1..=999).contains(&q) => q,
            _ => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"status": "error", "message": "Quantity must be between 1 and 999."})),
                )
                    .into_response();
            }
        },
        None => 1,
    };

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
    let char_name = get_row_string(&char_row, "name");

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
    let label = if quantity > 1 {
        format!("{}x {}", quantity, item_name)
    } else {
        item_name.clone()
    };
    let content = format!("Claimed {} (FREE) from the Equipment Shop.", label);
    let items = [MailItem {
        item_id,
        count: quantity,
    }];

    match gm.send_mail(char_id, "Equipment Shop", &content, &items).await {
        Ok(resp) if resp.ret.eq_ignore_ascii_case("success") => Json(json!({
            "status": "success",
            "message": format!("{} sent directly to {}'s in-game mailbox!", label, char_name)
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
        let name = get_row_string(&row, "name");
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

async fn fetch_character_currencies(state: &AppState, acc_id: u64) -> Vec<CharacterCurrency> {
    let rows = sqlx::query(
        "SELECT charid, name, rolelv, zoneid, silver, data FROM charbase WHERE accid = ? ORDER BY rolelv DESC",
    )
    .bind(acc_id)
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let cid = row.try_get::<u64, _>("charid").unwrap_or(0);
        let name = get_row_string(&row, "name");
        let lv: u32 = row.try_get("rolelv").unwrap_or(1);
        let zoneid: u32 = row.try_get("zoneid").unwrap_or(100020001);
        let zeny: i64 = row.try_get("silver").unwrap_or(0);
        let blob: Vec<u8> = row
            .try_get::<Option<Vec<u8>>, _>("data")
            .ok()
            .flatten()
            .unwrap_or_default();
        let big_cat_coin = extract_lottery_coin(&blob);

        let online: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accbase WHERE charid = ?")
            .bind(cid)
            .fetch_one(&state.db_game)
            .await
            .unwrap_or(0);

        let mail_rows = sqlx::query(
            "SELECT attach FROM mail WHERE receiveid = ? AND status IN (0, 1, 3) AND mailtype IN (1, 2, 3, 8)",
        )
        .bind(cid)
        .fetch_all(&state.db_game)
        .await
        .unwrap_or_default();

        let mut pending_zeny = 0u64;
        let mut pending_bcc = 0u64;
        for mrow in mail_rows {
            if let Ok(Some(attach)) = mrow.try_get::<Option<Vec<u8>>, _>("attach") {
                let (pz, pb) = extract_pending_mail_currency(&attach);
                pending_zeny = pending_zeny.saturating_add(pz);
                pending_bcc = pending_bcc.saturating_add(pb);
            }
        }

        out.push(CharacterCurrency {
            char_id: cid,
            name,
            level: lv,
            zone_id: zoneid,
            online: online > 0,
            zeny,
            big_cat_coin,
            pending_zeny,
            pending_bcc,
        });
    }
    out
}

pub async fn currency_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return Redirect::to("/login").into_response();
    };

    let chars = fetch_character_currencies(&state, user.id).await;
    let total_zeny: i64 = chars.iter().map(|c| c.zeny).fold(0i64, |a, b| a.saturating_add(b));
    let total_bcc: u64 = chars
        .iter()
        .map(|c| c.big_cat_coin)
        .fold(0u64, |a, b| a.saturating_add(b));
    let total_pending_zeny: u64 = chars
        .iter()
        .map(|c| c.pending_zeny)
        .fold(0u64, |a, b| a.saturating_add(b));
    let total_pending_bcc: u64 = chars
        .iter()
        .map(|c| c.pending_bcc)
        .fold(0u64, |a, b| a.saturating_add(b));

    let mut char_opts = String::new();
    let mut rows_html = String::new();
    for c in &chars {
        char_opts.push_str(&format!(
            r#"<option value="{}">{} (Lv. {} — Zeny: {} | BCC: {})</option>"#,
            c.char_id,
            html_escape(&c.name),
            c.level,
            format_i64(c.zeny),
            format_u64(c.big_cat_coin)
        ));
        let status_badge = if c.online {
            r#"<span style="color:#22c55e;font-weight:600">Online</span>"#
        } else {
            r#"<span class="muted">Offline</span>"#
        };
        let zeny_pending = if c.pending_zeny > 0 {
            format!(
                r#"<div class="badge-pending">+{} in mail</div>"#,
                format_u64(c.pending_zeny)
            )
        } else {
            String::new()
        };
        let bcc_pending = if c.pending_bcc > 0 {
            format!(
                r#"<div class="badge-pending">+{} in mail</div>"#,
                format_u64(c.pending_bcc)
            )
        } else {
            String::new()
        };
        rows_html.push_str(&format!(
            r#"<tr>
                <td>{}</td>
                <td><strong>{}</strong></td>
                <td>Lv. {}</td>
                <td>{}</td>
                <td class="num zeny">{}{}</td>
                <td class="num bcc">{}{}</td>
            </tr>"#,
            c.char_id,
            html_escape(&c.name),
            c.level,
            status_badge,
            format_i64(c.zeny),
            zeny_pending,
            format_u64(c.big_cat_coin),
            bcc_pending
        ));
    }

    if rows_html.is_empty() {
        rows_html = r#"<tr><td colspan="6" class="muted">No characters found yet. Log in via ROM.apk to create one!</td></tr>"#.to_string();
    }

    let pending_zeny_badge = if total_pending_zeny > 0 {
        format!(
            r#"<div class="badge-pending">+{} pending in mailbox</div>"#,
            format_u64(total_pending_zeny)
        )
    } else {
        String::new()
    };
    let pending_bcc_badge = if total_pending_bcc > 0 {
        format!(
            r#"<div class="badge-pending">+{} pending in mailbox</div>"#,
            format_u64(total_pending_bcc)
        )
    } else {
        String::new()
    };

    let body = format!(
        r#"<div class="row-between" style="margin-bottom:14px">
            <div>
                <h2 style="margin:0">Account Currency</h2>
                <div class="muted">View Zeny &amp; Big Cat Coin balances across your characters and send additional currency via in-game mailbox.</div>
            </div>
            <button type="button" class="preset-btn" onclick="refreshBalances()">Refresh Balances</button>
        </div>

        <div class="stat-grid">
            <div class="stat-card">
                <div class="stat-label">Total Zeny (Account)</div>
                <div id="total-zeny" class="stat-val zeny">{total_zeny_fmt}</div>
                <div id="pending-zeny">{pending_zeny_badge}</div>
            </div>
            <div class="stat-card">
                <div class="stat-label">Total Big Cat Coin (Account)</div>
                <div id="total-bcc" class="stat-val bcc">{total_bcc_fmt}</div>
                <div id="pending-bcc">{pending_bcc_badge}</div>
            </div>
        </div>

        <div class="card" style="max-width:600px">
            <h3 style="margin-top:0">Add Zeny / Big Cat Coin</h3>
            <div id="toast"></div>
            <form id="currency-form" onsubmit="submitCurrency(event)">
                <label>Target Character</label>
                <select id="char_id" name="char_id">{char_opts}</select>

                <label>Currency Type</label>
                <select id="currency_type" name="currency" onchange="updatePresets()">
                    <option value="zeny">Zeny (Item ID 100)</option>
                    <option value="bcc">Big Cat Coin (Item ID 151)</option>
                </select>

                <label id="amount-label">Amount (Max 1,000,000,000 per delivery)</label>
                <input id="amount" name="amount" type="number" min="1" max="1000000000" value="1000000" required>

                <div class="presets" id="presets"></div>

                <button id="submit-btn" type="submit">Add Currency</button>
            </form>
            <p class="muted" style="margin-top:12px;margin-bottom:0">
                Delivered via the official in-game mailbox (works while online or offline). Claim the mail in-game to credit the currency directly to your character.
            </p>
        </div>

        <div class="card">
            <h3 style="margin-top:0">Character Balances</h3>
            <table>
                <thead>
                    <tr>
                        <th>Char ID</th>
                        <th>Character</th>
                        <th>Level</th>
                        <th>Status</th>
                        <th>Zeny</th>
                        <th>Big Cat Coin</th>
                    </tr>
                </thead>
                <tbody id="char-rows">{rows_html}</tbody>
            </table>
        </div>

        <script>
        const PRESETS = {{
            zeny: {{
                max: {max_zeny},
                defaultVal: 1000000,
                label: 'Amount (Max 1,000,000,000 Zeny per delivery)',
                items: [
                    ['+100K', 100000],
                    ['+1M', 1000000],
                    ['+10M', 10000000],
                    ['+100M', 100000000],
                    ['+500M', 500000000]
                ]
            }},
            bcc: {{
                max: {max_bcc},
                defaultVal: 1000,
                label: 'Amount (Max 100,000,000 Big Cat Coin per delivery)',
                items: [
                    ['+100', 100],
                    ['+1,000', 1000],
                    ['+10,000', 10000],
                    ['+100,000', 100000],
                    ['+1,000,000', 1000000]
                ]
            }}
        }};

        function fmt(n) {{
            return Number(n || 0).toLocaleString('en-US');
        }}
        function esc(s) {{
            return String(s || '').replace(/[&<>"]/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}}[c]));
        }}
        function updatePresets() {{
            const type = document.getElementById('currency_type').value;
            const cfg = PRESETS[type] || PRESETS.zeny;
            const input = document.getElementById('amount');
            input.max = cfg.max;
            input.value = cfg.defaultVal;
            document.getElementById('amount-label').textContent = cfg.label;
            document.getElementById('presets').innerHTML = cfg.items.map(([lbl, val]) =>
                `<button type="button" class="preset-btn" onclick="document.getElementById('amount').value=${{val}}">${{lbl}}</button>`
            ).join('');
        }}
        function showToast(msg, ok) {{
            document.getElementById('toast').innerHTML = `<div class="${{ok ? 'alert-ok' : 'alert-err'}}">${{esc(msg)}}</div>`;
        }}
        async function submitCurrency(e) {{
            e.preventDefault();
            const charId = document.getElementById('char_id').value;
            const currency = document.getElementById('currency_type').value;
            const amount = document.getElementById('amount').value;
            if (!charId) return showToast('Please create a character in-game first.', false);

            const btn = document.getElementById('submit-btn');
            btn.disabled = true;
            try {{
                const form = new URLSearchParams({{ char_id: charId, currency, amount }});
                const res = await fetch('/submit_add_currency', {{
                    method: 'POST',
                    headers: {{ 'Accept': 'application/json', 'Content-Type': 'application/x-www-form-urlencoded' }},
                    body: form
                }});
                const data = await res.json();
                showToast(data.message || 'Done', data.status === 'success');
                if (data.status === 'success') {{
                    await refreshBalances();
                }}
            }} catch (err) {{
                showToast('Network error: ' + err, false);
            }} finally {{
                setTimeout(() => btn.disabled = false, 1500);
            }}
        }}
        async function refreshBalances() {{
            try {{
                const res = await fetch('/api/currency', {{ headers: {{ 'Accept': 'application/json' }} }});
                if (!res.ok) return;
                const d = await res.json();
                document.getElementById('total-zeny').textContent = fmt(d.total_zeny);
                document.getElementById('total-bcc').textContent = fmt(d.total_bcc);
                document.getElementById('pending-zeny').innerHTML = d.total_pending_zeny > 0
                    ? `<div class="badge-pending">+${{fmt(d.total_pending_zeny)}} pending in mailbox</div>` : '';
                document.getElementById('pending-bcc').innerHTML = d.total_pending_bcc > 0
                    ? `<div class="badge-pending">+${{fmt(d.total_pending_bcc)}} pending in mailbox</div>` : '';

                const prevSelected = document.getElementById('char_id').value;
                const chars = d.characters || [];
                document.getElementById('char_id').innerHTML = chars.map(c =>
                    `<option value="${{c.char_id}}">${{esc(c.name)}} (Lv. ${{c.level}} — Zeny: ${{fmt(c.zeny)}} | BCC: ${{fmt(c.big_cat_coin)}})</option>`
                ).join('');
                if (prevSelected) document.getElementById('char_id').value = prevSelected;

                if (chars.length === 0) {{
                    document.getElementById('char-rows').innerHTML =
                        '<tr><td colspan="6" class="muted">No characters found yet. Log in via ROM.apk to create one!</td></tr>';
                    return;
                }}
                document.getElementById('char-rows').innerHTML = chars.map(c => {{
                    const status = c.online
                        ? '<span style="color:#22c55e;font-weight:600">Online</span>'
                        : '<span class="muted">Offline</span>';
                    const pz = c.pending_zeny > 0 ? `<div class="badge-pending">+${{fmt(c.pending_zeny)}} in mail</div>` : '';
                    const pb = c.pending_bcc > 0 ? `<div class="badge-pending">+${{fmt(c.pending_bcc)}} in mail</div>` : '';
                    return `<tr>
                        <td>${{c.char_id}}</td>
                        <td><strong>${{esc(c.name)}}</strong></td>
                        <td>Lv. ${{c.level}}</td>
                        <td>${{status}}</td>
                        <td class="num zeny">${{fmt(c.zeny)}}${{pz}}</td>
                        <td class="num bcc">${{fmt(c.big_cat_coin)}}${{pb}}</td>
                    </tr>`;
                }}).join('');
            }} catch (_) {{}}
        }}
        updatePresets();
        </script>"#,
        total_zeny_fmt = format_i64(total_zeny),
        total_bcc_fmt = format_u64(total_bcc),
        pending_zeny_badge = pending_zeny_badge,
        pending_bcc_badge = pending_bcc_badge,
        char_opts = char_opts,
        rows_html = rows_html,
        max_zeny = MAX_ZENY_PER_ADD,
        max_bcc = MAX_BCC_PER_ADD,
    );

    layout("Currency", Some(&user), &body).into_response()
}

pub async fn currency_api(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = current_user(&state, &headers).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"status": "error", "message": "Please log in first."})),
        )
            .into_response();
    };

    let chars = fetch_character_currencies(&state, user.id).await;
    let total_zeny: i64 = chars.iter().map(|c| c.zeny).fold(0i64, |a, b| a.saturating_add(b));
    let total_bcc: u64 = chars
        .iter()
        .map(|c| c.big_cat_coin)
        .fold(0u64, |a, b| a.saturating_add(b));
    let total_pending_zeny: u64 = chars
        .iter()
        .map(|c| c.pending_zeny)
        .fold(0u64, |a, b| a.saturating_add(b));
    let total_pending_bcc: u64 = chars
        .iter()
        .map(|c| c.pending_bcc)
        .fold(0u64, |a, b| a.saturating_add(b));

    Json(json!({
        "status": "success",
        "account_id": user.id,
        "username": user.username,
        "total_zeny": total_zeny,
        "total_bcc": total_bcc,
        "total_pending_zeny": total_pending_zeny,
        "total_pending_bcc": total_pending_bcc,
        "characters": chars,
    }))
    .into_response()
}

pub async fn submit_add_currency(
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

    let Ok(char_id) = params.get("char_id").unwrap_or(&String::new()).trim().parse::<u64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "Invalid character ID."})),
        )
            .into_response();
    };

    let currency_key = params
        .get("currency")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    let (item_id, currency_label, max_per_add) = match currency_key.as_str() {
        "zeny" | "silver" | "100" => (ITEM_ID_ZENY, "Zeny", MAX_ZENY_PER_ADD),
        "bcc" | "big_cat_coin" | "lottery" | "151" => {
            (ITEM_ID_BIG_CAT_COIN, "Big Cat Coin", MAX_BCC_PER_ADD)
        }
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"status": "error", "message": "Unsupported currency type."})),
            )
                .into_response();
        }
    };

    let Ok(amount) = params.get("amount").unwrap_or(&String::new()).trim().parse::<u64>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "Please enter a valid positive amount."})),
        )
            .into_response();
    };

    if amount == 0 || amount > max_per_add {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "status": "error",
                "message": format!(
                    "Amount must be between 1 and {} {}.",
                    format_u64(max_per_add),
                    currency_label
                )
            })),
        )
            .into_response();
    }

    // Verify character belongs to logged-in account
    let char_row = sqlx::query("SELECT name, data FROM charbase WHERE charid = ? AND accid = ? LIMIT 1")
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
    let char_name = get_row_string(&char_row, "name");

    // Prevent uint32 overflow on Big Cat Coin (`BlobUser.lottery_coin`)
    if item_id == ITEM_ID_BIG_CAT_COIN {
        let blob: Vec<u8> = char_row
            .try_get::<Option<Vec<u8>>, _>("data")
            .ok()
            .flatten()
            .unwrap_or_default();
        let current_bcc = extract_lottery_coin(&blob);
        if current_bcc.saturating_add(amount) > MAX_BCC_TOTAL {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "status": "error",
                    "message": format!(
                        "Total Big Cat Coin would exceed the safe limit ({}). Current: {}.",
                        format_u64(MAX_BCC_TOTAL),
                        format_u64(current_bcc)
                    )
                })),
            )
                .into_response();
        }
    }

    // 2-second spam prevention in Redis
    let rate_key = format!("rom_web:currency_cd:{}", user.id);
    let mut redis = state.redis.clone();
    let set_res: Option<String> = redis::cmd("SET")
        .arg(&rate_key)
        .arg("1")
        .arg("EX")
        .arg(2)
        .arg("NX")
        .query_async(&mut redis)
        .await
        .unwrap_or(Some("OK".to_string()));
    if set_res.is_none() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"status": "error", "message": "Please wait 2 seconds before sending again."})),
        )
            .into_response();
    }

    let gm = GmClient::new(&state.game_host, state.gm_port, state.server_id);
    let title = format!("Currency: {}", currency_label);
    let content = format!(
        "Added {} {} from the Web Portal Currency menu.",
        format_u64(amount),
        currency_label
    );
    let items = [MailItem {
        item_id,
        count: amount,
    }];

    match gm.send_mail(char_id, &title, &content, &items).await {
        Ok(resp) if resp.ret.eq_ignore_ascii_case("success") => Json(json!({
            "status": "success",
            "message": format!(
                "{} {} sent to {}'s in-game mailbox! Claim your mail in-game to receive it.",
                format_u64(amount),
                currency_label,
                char_name
            )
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
