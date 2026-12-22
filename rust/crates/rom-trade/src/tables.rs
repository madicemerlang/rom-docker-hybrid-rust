use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use tracing::{info, warn};

#[derive(Debug, Clone)]
pub struct ExchangeEntry {
    pub item_id: u32,
    pub category: u32,
    pub price: u32,
    pub min_price: u32,
    pub max_price: u32,
    pub can_trade: bool,
    pub overlap: bool,
}

#[derive(Debug, Default)]
pub struct TradeTables {
    pub exchange: HashMap<u32, ExchangeEntry>,
    pub item_names: HashMap<u32, String>,
    pub is_open: bool,
}

impl TradeTables {
    pub fn load(config_dir: &Path) -> Self {
        let mut tables = Self {
            exchange: HashMap::new(),
            item_names: HashMap::new(),
            is_open: true,
        };

        let open_flag_path = config_dir.join("isTradeOpen.txt");
        if let Ok(txt) = fs::read_to_string(&open_flag_path) {
            tables.is_open = txt.trim() != "0";
        }

        // Load Exchange.json once into memory (shared across all async tasks via Arc)
        let ex_path = config_dir.join("Exchange.json");
        if let Ok(raw) = fs::read_to_string(&ex_path) {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                for (k, v) in map {
                    let Some(id) = k.parse::<u32>().ok() else {
                        continue;
                    };
                    let category = v.get("Category").and_then(val_u32).unwrap_or(0);
                    let price = v
                        .get("ServerPrice")
                        .or_else(|| v.get("Price"))
                        .and_then(val_u32)
                        .unwrap_or(100);
                    let min_price = v.get("MinPrice").and_then(val_u32).unwrap_or(100);
                    let max_price = v.get("MaxPrice").and_then(val_u32).unwrap_or(999_999_999);
                    let trade_flag = v.get("Trade").and_then(val_u32).unwrap_or(1);
                    let overlap = v.get("Overlap").and_then(val_u32).unwrap_or(1) != 0;

                    tables.exchange.insert(
                        id,
                        ExchangeEntry {
                            item_id: id,
                            category,
                            price: price.max(min_price),
                            min_price,
                            max_price,
                            can_trade: trade_flag != 0,
                            overlap,
                        },
                    );
                }
            }
        } else {
            warn!("Exchange.json not found at {:?}", ex_path);
        }

        // Load Item.json names for logging/status
        let item_path = config_dir.join("Item.json");
        if let Ok(raw) = fs::read_to_string(&item_path) {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                for (k, v) in map {
                    if let (Ok(id), Some(name)) = (
                        k.parse::<u32>(),
                        v.get("NameZh")
                            .or_else(|| v.get("Name"))
                            .and_then(|n| n.as_str()),
                    ) {
                        tables.item_names.insert(id, name.to_string());
                    }
                }
            }
        }

        info!(
            "Loaded TradeTables into single shared Arc: {} exchange items, {} item metadata, is_open={}",
            tables.exchange.len(),
            tables.item_names.len(),
            tables.is_open
        );
        tables
    }

    pub fn base_price(&self, item_id: u32) -> u32 {
        self.exchange
            .get(&item_id)
            .map(|e| e.price)
            .unwrap_or(1000)
    }

    pub fn category_of(&self, item_id: u32) -> u32 {
        self.exchange
            .get(&item_id)
            .map(|e| e.category)
            .unwrap_or(0)
    }
}

fn val_u32(v: &Value) -> Option<u32> {
    v.as_u64()
        .map(|n| n as u32)
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}
