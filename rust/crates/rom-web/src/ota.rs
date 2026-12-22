use axum::{
    extract::{Query, State},
    http::HeaderMap,
    Form, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use tracing::warn;

use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PatchEntry {
    version: u64,
    md5: String,
    size: u64,
    mtime: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PatchMeta {
    files: BTreeMap<String, PatchEntry>,
}

/// Drop-in replacement for `web/wwwroot/127.0.0.1/version.php` & `/api/update`.
/// Accepts both GET and POST (matching PHP `$_REQUEST['client']`).
pub async fn version_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Option<Query<HashMap<String, String>>>,
    form: Option<Form<HashMap<String, String>>>,
) -> Json<Value> {
    let client_ver: u64 = query
        .as_ref()
        .and_then(|q| q.get("client"))
        .or_else(|| form.as_ref().and_then(|f| f.get("client")))
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

    let host = headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}:33061", state.cfg.server_ip));

    let res_dir = state.res_dir.clone();
    let (target_ver, urls) = tokio::task::spawn_blocking(move || {
        build_patch_manifest(&res_dir, &host, client_ver)
    })
    .await
    .unwrap_or_else(|_| (client_ver, Vec::new()));

    Json(json!({
        "status": 0,
        "message": "",
        "data": {
            "server": "1.0.0",
            "client": target_ver.to_string(),
            "game_client": client_ver.to_string(),
            "force": "0",
            "urls": urls,
            "notifycode": 0,
            "notify": "",
            "authport": "5003",
            "gateport": "5005",
            "usealisdk": 0,
            "errorcode": 0,
            "errorstr": "",
            "errortip": "",
            "inAppStoreReview": false,
            "needcheck": 0,
            "lizi": false
        },
        "anydata": null
    }))
}

fn build_patch_manifest(res_dir: &Path, host: &str, client_ver: u64) -> (u64, Vec<Value>) {
    let meta_path = res_dir.join("patch.meta.json");
    let meta: PatchMeta = fs::read_to_string(&meta_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let mut zip_files: Vec<String> = fs::read_dir(res_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if name.to_ascii_lowercase().ends_with(".zip") && e.path().is_file() {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    // Sort: `patch.zip` first, then natural ascending order (`patch1.zip`, `patch2.zip`, ...)
    zip_files.sort_by(|a, b| {
        if a == "patch.zip" && b != "patch.zip" {
            std::cmp::Ordering::Less
        } else if b == "patch.zip" && a != "patch.zip" {
            std::cmp::Ordering::Greater
        } else {
            natural_cmp(a, b)
        }
    });

    // LouLx APK base is 400072, legacy APK base is 229109
    let base_ver: u64 = if client_ver >= 400_000 { 400_072 } else { 229_109 };
    let mut max_ver = base_ver;
    for entry in meta.files.values() {
        if entry.version > max_ver {
            max_ver = entry.version;
        }
    }

    let mut dirty = false;
    let mut active: Vec<(String, PatchEntry)> = Vec::new();

    for fname in zip_files {
        let fpath = res_dir.join(&fname);
        let Ok(fmeta) = fs::metadata(&fpath) else {
            continue;
        };
        let fsize = fmeta.len();
        let fmtime = fmeta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        if let Some(existing) = meta.files.get(&fname) {
            if existing.size == fsize && existing.mtime == fmtime {
                active.push((fname, existing.clone()));
                continue;
            }
            if let Ok(fmd5) = compute_file_md5(&fpath) {
                if existing.md5 == fmd5 {
                    let mut updated = existing.clone();
                    updated.size = fsize;
                    updated.mtime = fmtime;
                    active.push((fname, updated));
                    dirty = true;
                    continue;
                }
                let ver = (max_ver + 1).max(client_ver + 1).max(base_ver + 1);
                max_ver = max_ver.max(ver);
                active.push((
                    fname,
                    PatchEntry {
                        version: ver,
                        md5: fmd5,
                        size: fsize,
                        mtime: fmtime,
                    },
                ));
                dirty = true;
            }
        } else if let Ok(fmd5) = compute_file_md5(&fpath) {
            let ver = (max_ver + 1).max(client_ver + 1).max(base_ver + 1);
            max_ver = max_ver.max(ver);
            active.push((
                fname,
                PatchEntry {
                    version: ver,
                    md5: fmd5,
                    size: fsize,
                    mtime: fmtime,
                },
            ));
            dirty = true;
        }
    }

    if active.len() != meta.files.len() {
        dirty = true;
    }

    active.sort_by_key(|(_, e)| e.version);

    if dirty {
        let new_meta = PatchMeta {
            files: active.iter().cloned().collect(),
        };
        if let Ok(serialized) = serde_json::to_string_pretty(&new_meta) {
            if let Err(e) = fs::write(&meta_path, serialized) {
                warn!("Could not update {:?}: {}", meta_path, e);
            }
        }
    }

    let mut urls = Vec::new();
    let mut target_ver = client_ver;
    for (fname, info) in active {
        if info.version > target_ver {
            target_ver = info.version;
        }
        if info.version > client_ver {
            urls.push(json!({
                "md5": info.md5,
                "url": format!("http://{}/res/{}", host, urlencoding::encode(&fname)),
                "size": info.size,
                "client": info.version.to_string(),
            }));
        }
    }

    (target_ver, urls)
}

fn compute_file_md5(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut ctx = md5::Context::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.consume(&buf[..n]);
    }
    Ok(format!("{:x}", ctx.compute()))
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let a = a.to_ascii_lowercase();
    let b = b.to_ascii_lowercase();
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    loop {
        match (ia.peek(), ib.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&ca), Some(&cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na: u64 = 0;
                while let Some(&c) = ia.peek() {
                    if let Some(d) = c.to_digit(10) {
                        na = na.saturating_mul(10).saturating_add(d as u64);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb: u64 = 0;
                while let Some(&c) = ib.peek() {
                    if let Some(d) = c.to_digit(10) {
                        nb = nb.saturating_mul(10).saturating_add(d as u64);
                        ib.next();
                    } else {
                        break;
                    }
                }
                match na.cmp(&nb) {
                    std::cmp::Ordering::Equal => continue,
                    ord => return ord,
                }
            }
            (Some(&ca), Some(&cb)) => {
                ia.next();
                ib.next();
                match ca.cmp(&cb) {
                    std::cmp::Ordering::Equal => continue,
                    ord => return ord,
                }
            }
        }
    }
}
