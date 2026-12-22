use anyhow::Result;
use sqlx::Row;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::wire::*;
use crate::TradeState;

pub async fn dispatch_packet(
    state: &Arc<TradeState>,
    conn_id: u64,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    pkt: Packet,
) -> Result<()> {
    match pkt.cmd {
        CMD_SYSTEM => match pkt.param {
            SYS_REGIST_REGION => handle_register_region(state, conn_id, tx, &pkt.proto),
            _ => debug!("Ignoring system param {}", pkt.param),
        },
        CMD_SOCIAL => match pkt.param {
            SOCIAL_ONLINE_STATUS => handle_online_status(state, &pkt.proto),
            _ => debug!("Ignoring social param {}", pkt.param),
        },
        CMD_TRADE => match pkt.param {
            TRADE_SESSION_FORWARD_USERCMD => {
                handle_session_forward_user(state, tx, &pkt.proto).await?;
            }
            TRADE_SESSION_FORWARD_SCENECMD => {
                handle_session_forward_scene(state, tx, &pkt.proto).await?;
            }
            _ => debug!("Ignoring trade param {}", pkt.param),
        },
        CMD_REG => {
            debug!("Received REG_CMD param={}", pkt.param);
        }
        _ => {
            debug!("Unhandled packet cmd={} param={}", pkt.cmd, pkt.param);
        }
    }
    Ok(())
}

fn handle_register_region(
    state: &Arc<TradeState>,
    conn_id: u64,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    proto: &[u8],
) {
    let mut zone_id: u32 = 0;
    let mut server_type: u32 = 0;
    let mut r = PbReader::new(proto);
    while let Some((tag, val)) = r.next_field() {
        match (tag, val) {
            (3, PbValue::Varint(v)) => zone_id = v as u32,
            (5, PbValue::Varint(v)) => server_type = v as u32,
            _ => {}
        }
    }
    if zone_id > 0 {
        state.zones.insert(zone_id, (conn_id, tx.clone()));
    }
    info!(
        "Registered C++ server conn={} servertype={} zoneid={} (active zones: {})",
        conn_id,
        server_type,
        zone_id,
        state.zones.len()
    );
}

fn handle_online_status(state: &Arc<TradeState>, proto: &[u8]) {
    let mut online = false;
    let mut char_id: u64 = 0;
    let mut zone_id: u32 = 0;

    let mut r = PbReader::new(proto);
    while let Some((tag, val)) = r.next_field() {
        match (tag, val) {
            (3, PbValue::Bytes(user_bytes)) => {
                let mut ur = PbReader::new(user_bytes);
                while let Some((utag, uval)) = ur.next_field() {
                    match (utag, uval) {
                        (1, PbValue::Varint(v)) => char_id = v,
                        (2, PbValue::Varint(v)) => zone_id = v as u32,
                        _ => {}
                    }
                }
            }
            (4, PbValue::Varint(v)) => online = v != 0,
            _ => {}
        }
    }

    if char_id > 0 {
        if online {
            state.online_players.insert(char_id, zone_id);
        } else {
            state.online_players.remove(&char_id);
            state.open_panels.remove(&char_id);
        }
    }
}

async fn handle_session_forward_user(
    state: &Arc<TradeState>,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    proto: &[u8],
) -> Result<()> {
    if !state.tables.is_open {
        return Ok(());
    }

    let mut char_id: u64 = 0;
    let mut zone_id: u32 = 0;
    let mut data: &[u8] = &[];

    let mut r = PbReader::new(proto);
    while let Some((tag, val)) = r.next_field() {
        match (tag, val) {
            (3, PbValue::Varint(v)) => char_id = v,
            (4, PbValue::Varint(v)) => zone_id = v as u32,
            (5, PbValue::Bytes(b)) => data = b,
            _ => {}
        }
    }

    if data.len() < 2 {
        return Ok(());
    }
    let inner_cmd = data[0];
    let inner_param = data[1];
    let inner_proto = &data[2..];

    if inner_cmd != CMD_RECORD_USER_TRADE {
        return Ok(());
    }

    state.stats_requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    match inner_param {
        USER_BRIEF_PENDING_LIST => {
            handle_brief_list(state, tx, char_id, inner_proto).await?;
        }
        USER_DETAIL_PENDING_LIST => {
            handle_detail_list(state, tx, char_id, inner_proto).await?;
        }
        USER_REQ_SERVER_PRICE => {
            handle_req_server_price(state, tx, char_id, inner_proto).await?;
        }
        USER_ITEM_SELL_INFO => {
            handle_item_sell_info(state, tx, char_id, inner_proto).await?;
        }
        USER_MY_PENDING_LIST => {
            handle_my_pending_list(state, tx, char_id).await?;
        }
        USER_MY_TRADE_LOG_LIST => {
            handle_my_trade_log_list(state, tx, char_id).await?;
        }
        USER_NTF_CAN_TAKE_COUNT => {
            handle_can_take_count(state, tx, char_id).await?;
        }
        USER_PANEL => {
            let mut oper: u32 = 0;
            let mut pr = PbReader::new(inner_proto);
            while let Some((t, v)) = pr.next_field() {
                if t == 3 {
                    if let PbValue::Varint(o) = v {
                        oper = o as u32;
                    }
                }
            }
            if oper == 1 {
                state.open_panels.insert(char_id, zone_id);
            } else {
                state.open_panels.remove(&char_id);
            }
        }
        USER_HOT_ITEMID => {
            handle_hot_items(state, tx, char_id).await?;
        }
        USER_QUERY_ITEM_COUNT => {
            handle_query_item_count(state, tx, char_id, inner_proto).await?;
        }
        USER_SELL_ITEM => {
            handle_sell_item(state, tx, char_id, inner_proto).await?;
        }
        USER_BUY_ITEM => {
            handle_buy_item(state, tx, char_id, inner_proto).await?;
        }
        USER_CANCEL_PENDING => {
            handle_cancel_pending(state, tx, char_id, inner_proto).await?;
        }
        _ => {
            debug!(
                "Unhandled user trade param={} char_id={} zone={}",
                inner_param, char_id, zone_id
            );
        }
    }

    Ok(())
}

async fn handle_session_forward_scene(
    state: &Arc<TradeState>,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    proto: &[u8],
) -> Result<()> {
    let mut char_id: u64 = 0;
    let mut data: &[u8] = &[];
    let mut r = PbReader::new(proto);
    while let Some((tag, val)) = r.next_field() {
        match (tag, val) {
            (3, PbValue::Varint(v)) => char_id = v,
            (5, PbValue::Bytes(b)) => data = b,
            _ => {}
        }
    }
    if data.len() < 2 {
        return Ok(());
    }
    let scene_param = data[1];
    let scene_proto = &data[2..];

    match scene_param {
        TRADE_PRICE_QUERY => {
            let mut item_id: u32 = 0;
            let mut pr = PbReader::new(scene_proto);
            while let Some((t, v)) = pr.next_field() {
                if t == 3 {
                    if let PbValue::Varint(id) = v {
                        item_id = id as u32;
                    }
                }
            }
            let price = lookup_item_price(state, item_id).await;
            let mut resp = PbWriter::new();
            resp.varint(1, CMD_TRADE as u64);
            resp.varint(2, TRADE_PRICE_QUERY as u64);
            resp.varint(3, item_id as u64);
            resp.varint(4, price as u64);
            send_frame(tx, CMD_TRADE, TRADE_PRICE_QUERY, &resp.into_bytes());
        }
        TRADE_REDUCE_ITEM | TRADE_REDUCE_MONEY => {
            debug!("Received SceneServer confirmation param={} char={}", scene_param, char_id);
        }
        _ => {}
    }
    Ok(())
}

async fn lookup_item_price(state: &TradeState, item_id: u32) -> u32 {
    if let Ok(Some(row)) = sqlx::query(
        "SELECT last_server_price FROM trade_item_info WHERE itemid = ? LIMIT 1",
    )
    .bind(item_id)
    .fetch_optional(&state.db_game)
    .await
    {
        if let Ok(p) = row.try_get::<u32, _>("last_server_price") {
            if p > 0 {
                return p;
            }
        }
    }
    state.tables.base_price(item_id)
}

async fn handle_brief_list(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut category: u32 = 0;
    let mut job: u32 = 0;
    let mut fashion: u32 = 0;
    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        match (t, v) {
            (4, PbValue::Varint(n)) => category = n as u32,
            (5, PbValue::Varint(n)) => job = n as u32,
            (6, PbValue::Varint(n)) => fashion = n as u32,
            _ => {}
        }
    }

    let rows = sqlx::query(
        "SELECT DISTINCT item_id, is_publicity FROM trade_item_list WHERE stock > 0 LIMIT 500",
    )
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_BRIEF_PENDING_LIST as u64);
    w.varint(3, char_id);
    w.varint(4, category as u64);
    w.varint(5, job as u64);
    w.varint(6, fashion as u64);

    for row in rows {
        let item_id: u32 = row.try_get("item_id").unwrap_or(0);
        let is_pub: u8 = row.try_get("is_publicity").unwrap_or(0);
        if category > 0 && state.tables.category_of(item_id) != category {
            continue;
        }
        if is_pub != 0 {
            w.varint(7, item_id as u64);
        } else {
            w.varint(8, item_id as u64);
        }
    }

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_BRIEF_PENDING_LIST, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_detail_list(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut item_id: u32 = 0;
    let mut page_index: u32 = 0;
    let mut cond_bytes: Vec<u8> = Vec::new();

    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        if t == 3 {
            if let PbValue::Bytes(b) = v {
                cond_bytes = b.to_vec();
                let mut cr = PbReader::new(b);
                while let Some((ct, cv)) = cr.next_field() {
                    match (ct, cv) {
                        (1, PbValue::Varint(n)) => item_id = n as u32,
                        (7, PbValue::Varint(n)) => page_index = n as u32,
                        _ => {}
                    }
                }
            }
        }
    }

    let page_size: i64 = 8;
    let offset = (page_index as i64) * page_size;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trade_item_list WHERE item_id = ? AND stock > 0",
    )
    .bind(item_id)
    .fetch_one(&state.db_game)
    .await
    .unwrap_or(0);

    let rows = sqlx::query(
        "SELECT id, item_id, stock, pub_price, is_publicity, end_time, refine_lv, is_damage, item_data \
         FROM trade_item_list WHERE item_id = ? AND stock > 0 ORDER BY id ASC LIMIT ? OFFSET ?",
    )
    .bind(item_id)
    .bind(page_size)
    .bind(offset)
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    let base_price = lookup_item_price(state, item_id).await;
    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_DETAIL_PENDING_LIST as u64);
    if !cond_bytes.is_empty() {
        w.bytes(3, &cond_bytes);
    }
    w.varint(4, char_id);

    for row in rows {
        let order_id: u32 = row.try_get("id").unwrap_or(0);
        let iid: u32 = row.try_get("item_id").unwrap_or(item_id);
        let stock: u32 = row.try_get("stock").unwrap_or(0);
        let pub_price: u32 = row.try_get("pub_price").unwrap_or(0);
        let end_time: u32 = row.try_get("end_time").unwrap_or(0);
        let item_data: Option<Vec<u8>> = row.try_get("item_data").ok().flatten();

        let mut info = PbWriter::new();
        info.varint(1, iid as u64);
        info.varint(2, if pub_price > 0 { pub_price } else { base_price } as u64);
        info.varint(3, stock as u64);
        info.varint(8, order_id as u64);
        if end_time > 0 {
            info.varint(12, end_time as u64);
        }
        if let Some(blob) = item_data {
            if !blob.is_empty() {
                info.bytes(6, &blob);
            }
        }
        w.bytes(5, &info.into_bytes());
    }

    let total_pages = ((total + page_size - 1) / page_size).max(1) as u64;
    w.varint(6, total_pages);

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_DETAIL_PENDING_LIST, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_req_server_price(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut item_id: u32 = 0;
    let mut item_data_bytes: Vec<u8> = Vec::new();
    let mut is_sell = false;
    let mut trade_type: u32 = 1;

    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        match (t, v) {
            (4, PbValue::Bytes(b)) => {
                item_data_bytes = b.to_vec();
                // ItemData.base (field 1) -> ItemInfo.id (field 2)
                let mut ir = PbReader::new(b);
                while let Some((it, iv)) = ir.next_field() {
                    if it == 1 {
                        if let PbValue::Bytes(base) = iv {
                            let mut br = PbReader::new(base);
                            while let Some((bt, bv)) = br.next_field() {
                                if bt == 2 {
                                    if let PbValue::Varint(id) = bv {
                                        item_id = id as u32;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            (6, PbValue::Varint(v)) => is_sell = v != 0,
            (11, PbValue::Varint(v)) => trade_type = v as u32,
            _ => {}
        }
    }

    let price = lookup_item_price(state, item_id).await;
    let count: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(stock), 0) FROM trade_item_list WHERE item_id = ?",
    )
    .bind(item_id)
    .fetch_one(&state.db_game)
    .await
    .unwrap_or(0);

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_REQ_SERVER_PRICE as u64);
    w.varint(3, char_id);
    if !item_data_bytes.is_empty() {
        w.bytes(4, &item_data_bytes);
    }
    w.varint(5, price as u64);
    w.bool_field(6, is_sell);
    w.varint(7, 1); // StateType::St_WillPublicity / St_InPublicity / Normal (1 = St_OverlapNormal)
    w.varint(8, count.max(0) as u64);
    w.varint(11, trade_type as u64);

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_REQ_SERVER_PRICE, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_item_sell_info(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut item_id: u32 = 0;
    let mut refine_lv: u32 = 0;
    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        match (t, v) {
            (4, PbValue::Varint(n)) => item_id = n as u32,
            (5, PbValue::Varint(n)) => refine_lv = n as u32,
            _ => {}
        }
    }

    let count: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(stock), 0) FROM trade_item_list WHERE item_id = ? AND refine_lv = ?",
    )
    .bind(item_id)
    .bind(refine_lv)
    .fetch_one(&state.db_game)
    .await
    .unwrap_or(0);

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_ITEM_SELL_INFO as u64);
    w.varint(3, char_id);
    w.varint(4, item_id as u64);
    w.varint(5, refine_lv as u64);
    w.varint(7, 1);
    w.varint(8, count.max(0) as u64);

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_ITEM_SELL_INFO, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_my_pending_list(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT id, item_id, stock, time, pub_price, item_data FROM trade_goods WHERE char_id = ? AND status = 1 AND stock > 0 ORDER BY id DESC LIMIT 50",
    )
    .bind(char_id)
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_MY_PENDING_LIST as u64);
    w.varint(3, char_id);

    for row in rows {
        let gid: u64 = row.try_get("id").unwrap_or(0);
        let iid: u32 = row.try_get("item_id").unwrap_or(0);
        let stock: u32 = row.try_get("stock").unwrap_or(0);
        let pending_time: u32 = row.try_get("time").unwrap_or(0);
        let pub_price: u32 = row.try_get::<Option<u32>, _>("pub_price").ok().flatten().unwrap_or(0);
        let item_data: Option<Vec<u8>> = row.try_get("item_data").ok().flatten();
        let price = if pub_price > 0 { pub_price } else { lookup_item_price(state, iid).await };

        let mut info = PbWriter::new();
        info.varint(1, iid as u64);
        info.varint(2, price as u64);
        info.varint(3, stock as u64);
        info.varint(5, pending_time as u64);
        info.varint(8, gid);
        if let Some(blob) = item_data {
            if !blob.is_empty() {
                info.bytes(6, &blob);
            }
        }
        w.bytes(4, &info.into_bytes());
    }

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_MY_PENDING_LIST, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_my_trade_log_list(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
) -> Result<()> {
    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_MY_TRADE_LOG_LIST as u64);
    w.varint(3, char_id);

    let bought = sqlx::query(
        "SELECT id, item_id, count, price, time, status, take_status FROM trade_record_bought WHERE char_id = ? ORDER BY time DESC LIMIT 30",
    )
    .bind(char_id)
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    for row in bought {
        let mut log = PbWriter::new();
        log.varint(1, row.try_get::<u64, _>("id").unwrap_or(0));
        log.varint(2, row.try_get::<u16, _>("status").unwrap_or(1) as u64);
        log.varint(3, row.try_get::<u32, _>("item_id").unwrap_or(0) as u64);
        log.varint(4, row.try_get::<u32, _>("count").unwrap_or(1) as u64);
        log.varint(5, row.try_get::<u32, _>("price").unwrap_or(0) as u64);
        log.varint(6, row.try_get::<u32, _>("time").unwrap_or(0) as u64);
        log.varint(12, row.try_get::<u16, _>("take_status").unwrap_or(0) as u64);
        w.bytes(6, &log.into_bytes());
    }

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_MY_TRADE_LOG_LIST, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_can_take_count(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
) -> Result<()> {
    let b: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trade_record_bought WHERE char_id = ? AND take_status = 0",
    )
    .bind(char_id)
    .fetch_one(&state.db_game)
    .await
    .unwrap_or(0);
    let s: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trade_record_sold WHERE char_id = ? AND take_status = 0",
    )
    .bind(char_id)
    .fetch_one(&state.db_game)
    .await
    .unwrap_or(0);

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_NTF_CAN_TAKE_COUNT as u64);
    w.varint(3, (b + s).max(0) as u64);
    w.varint(4, 1);

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_NTF_CAN_TAKE_COUNT, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_hot_items(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT item_id FROM trade_item_list WHERE stock > 0 AND is_hot = 1 ORDER BY stock DESC LIMIT 20",
    )
    .fetch_all(&state.db_game)
    .await
    .unwrap_or_default();

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_HOT_ITEMID as u64);
    w.varint(3, char_id);
    for row in rows {
        let iid: u32 = row.try_get("item_id").unwrap_or(0);
        if iid > 0 {
            w.varint(4, iid as u64);
        }
    }

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_HOT_ITEMID, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_query_item_count(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut item_ids: Vec<u32> = Vec::new();
    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        if t == 4 {
            if let PbValue::Bytes(entry) = v {
                let mut er = PbReader::new(entry);
                while let Some((et, ev)) = er.next_field() {
                    if et == 1 {
                        if let PbValue::Varint(id) = ev {
                            item_ids.push(id as u32);
                        }
                    }
                }
            }
        }
    }

    let mut w = PbWriter::new();
    w.varint(1, CMD_RECORD_USER_TRADE as u64);
    w.varint(2, USER_QUERY_ITEM_COUNT as u64);
    w.varint(3, char_id);

    for iid in item_ids {
        let stock: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(stock), 0) FROM trade_item_list WHERE item_id = ?",
        )
        .bind(iid)
        .fetch_one(&state.db_game)
        .await
        .unwrap_or(0);
        let price = lookup_item_price(state, iid).await;

        let mut item = PbWriter::new();
        item.varint(1, iid as u64);
        item.varint(2, stock.max(0) as u64);
        item.varint(3, price as u64);
        w.bytes(4, &item.into_bytes());
    }

    let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_QUERY_ITEM_COUNT, &w.into_bytes());
    send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
    Ok(())
}

async fn handle_sell_item(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    // Forward ReduceItemRecordTradeCmd (cmd=201, param=6) to SceneServer for authoritative inventory deduction
    let mut item_info_bytes: Vec<u8> = Vec::new();
    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        if t == 3 {
            if let PbValue::Bytes(b) = v {
                item_info_bytes = b.to_vec();
            }
        }
    }
    if item_info_bytes.is_empty() {
        return Ok(());
    }

    let mut reduce = PbWriter::new();
    reduce.varint(1, CMD_TRADE as u64);
    reduce.varint(2, TRADE_REDUCE_ITEM as u64);
    reduce.bytes(3, &item_info_bytes);
    reduce.varint(4, char_id);
    reduce.varint(5, 0); // ETRADE_RET_CODE_SUCCESS
    send_frame(tx, CMD_TRADE, TRADE_REDUCE_ITEM, &reduce.into_bytes());
    let _ = state;
    Ok(())
}

async fn handle_buy_item(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut item_info_bytes: Vec<u8> = Vec::new();
    let mut item_id: u32 = 0;
    let mut count: u32 = 1;
    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        if t == 3 {
            if let PbValue::Bytes(b) = v {
                item_info_bytes = b.to_vec();
                let mut ir = PbReader::new(b);
                while let Some((it, iv)) = ir.next_field() {
                    match (it, iv) {
                        (1, PbValue::Varint(n)) => item_id = n as u32,
                        (3, PbValue::Varint(n)) => count = (n as u32).max(1),
                        _ => {}
                    }
                }
            }
        }
    }
    if item_info_bytes.is_empty() {
        return Ok(());
    }

    let unit_price = lookup_item_price(state, item_id).await;
    let total_money = unit_price.saturating_mul(count);

    let mut reduce = PbWriter::new();
    reduce.varint(1, CMD_TRADE as u64);
    reduce.varint(2, TRADE_REDUCE_MONEY as u64);
    reduce.varint(3, 131); // EMONEYTYPE_SILVER (Zeny)
    reduce.varint(4, total_money as u64);
    reduce.varint(5, 0);
    reduce.varint(6, char_id);
    reduce.bytes(7, &item_info_bytes);
    send_frame(tx, CMD_TRADE, TRADE_REDUCE_MONEY, &reduce.into_bytes());
    Ok(())
}

async fn handle_cancel_pending(
    state: &TradeState,
    tx: &mpsc::UnboundedSender<Vec<u8>>,
    char_id: u64,
    proto: &[u8],
) -> Result<()> {
    let mut order_id: u64 = 0;
    let mut r = PbReader::new(proto);
    while let Some((t, v)) = r.next_field() {
        if t == 6 {
            if let PbValue::Varint(id) = v {
                order_id = id;
            }
        }
    }
    if order_id > 0 {
        let res = sqlx::query(
            "UPDATE trade_goods SET status = 2, stock = 0 WHERE id = ? AND char_id = ? AND status = 1",
        )
        .bind(order_id)
        .bind(char_id)
        .execute(&state.db_game)
        .await;
        if let Ok(done) = res {
            if done.rows_affected() > 0 {
                let mut resp = PbWriter::new();
                resp.varint(1, CMD_RECORD_USER_TRADE as u64);
                resp.varint(2, USER_CANCEL_PENDING as u64);
                resp.varint(4, char_id);
                resp.varint(5, 0); // success
                resp.varint(6, order_id);
                let wrapped = wrap_session_to_me(char_id, CMD_RECORD_USER_TRADE, USER_CANCEL_PENDING, &resp.into_bytes());
                send_frame(tx, CMD_TRADE, TRADE_SESSION_TO_ME, &wrapped);
            }
        }
    }
    Ok(())
}

fn send_frame(tx: &mpsc::UnboundedSender<Vec<u8>>, cmd: u8, param: u8, proto: &[u8]) {
    match encode_frame(cmd, param, proto) {
        Ok(frame) => {
            let _ = tx.send(frame);
        }
        Err(e) => {
            warn!("Failed to encode outbound trade frame cmd={} param={}: {}", cmd, param, e);
        }
    }
}
