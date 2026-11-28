//! Wealth + sell-finder — orquestração livre de Tauri/AppHandle.
//!
//! Cálculo agnóstico do jogo; o gate PoE1 fica na UI/orquestração GPUI
//! (a API de stash da GGG ainda é PoE1-only).

use rusqlite::{Connection, OptionalExtension};

use super::pricing::{
    self, cached_ninja_prices, value_exchange_tabs, CurrencyValueResult, NinjaCache, PricedItem,
    EXCHANGE_STASH_TYPES, ITEM_STASH_TYPES,
};
use super::stash;
use super::valuation;

#[derive(Debug, Clone, serde::Serialize)]
pub struct SellItem {
    pub name: String,
    pub type_line: String,
    pub base_type: Option<String>,
    pub icon: Option<String>,
    pub frame_type: u8,
    pub ilvl: u32,
    pub stack_size: Option<u32>,
    pub note: Option<String>,
    pub corrupted: bool,
    pub value: f64,
    /// `"stored"` (price-check gravado) ou `"ninja"` (poe.ninja / piso da base).
    pub source: String,
    /// Mods (texto) p/ tooltip no sell-finder — aditivo, não afecta pricing.
    pub implicit_mods: Vec<String>,
    pub explicit_mods: Vec<String>,
    pub enchant_mods: Vec<String>,
    pub rune_mods: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SellTabResult {
    pub primary_currency: String,
    pub items: Vec<SellItem>,
    /// Items sem preço nenhum (nem guardado, nem ninja).
    pub unpriced: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountValueSnapshot {
    pub taken_at: String,
    pub total_primary: f64,
    pub total_secondary: f64,
    pub primary_currency: String,
    pub secondary_currency: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CachedSnapshot {
    pub taken_at: String,
    pub total_primary: f64,
    pub total_secondary: f64,
    pub primary_currency: String,
    pub secondary_currency: String,
    pub items: Vec<PricedItem>,
}

/// Avalia uma tab para venda: items ordenados por valor desc + fonte.
///
/// Nota: rares valem pelo piso da base (ninja) + price-check guardado —
/// `estimate_rare` está parada de propósito (2026-11-20).
pub async fn evaluate_tab_for_sale(
    client: &reqwest::Client,
    access_token: &str,
    league: &str,
    game: &str,
    tab_id: &str,
    ninja_cache: &NinjaCache,
    conn: &Connection,
) -> Result<SellTabResult, String> {
    let tab = stash::get_tab(client, access_token, league, tab_id).await?;
    let ninja = cached_ninja_prices(ninja_cache, client, league, game).await?;
    let stash_items = tab.items.unwrap_or_default();
    Ok(value_items_for_sale(conn, game, &stash_items, &ninja))
}

/// Parte síncrona do sell-finder (sem HTTP): avalia items já obtidos com os
/// preços ninja já carregados. Separada para quem não pode manter um
/// `&Connection` através de um `.await` (comando async do Tauri: `Connection`
/// não é `Sync`).
pub fn value_items_for_sale(
    conn: &Connection,
    game: &str,
    stash_items: &[stash::StashItem],
    ninja: &pricing::NinjaPrices,
) -> SellTabResult {
    let primary_currency = ninja.primary_currency.clone();
    let ds = pricing::dataset(game);

    let mut out: Vec<SellItem> = Vec::new();
    let mut unpriced = 0usize;
    for it in stash_items {
        let (value, source) = match valuation::value_for_sale(
            conn,
            game,
            it,
            &ninja.exchange,
            &ninja.item,
            &ninja.base_type,
            ds,
        ) {
            Some((value, source)) => (value, source),
            None => {
                unpriced += 1;
                (0.0, "none".into())
            }
        };
        out.push(SellItem {
            name: if it.name.is_empty() {
                it.type_line.clone()
            } else {
                it.name.clone()
            },
            type_line: it.type_line.clone(),
            base_type: it.base_type.clone(),
            icon: it.icon.clone(),
            frame_type: it.frame_type,
            ilvl: it.ilvl,
            stack_size: it.stack_size,
            note: it.note.clone(),
            corrupted: it.corrupted,
            value,
            source,
            implicit_mods: mod_texts_of(&it.implicit_mods),
            explicit_mods: mod_texts_of(&it.explicit_mods),
            enchant_mods: mod_texts_of(&it.enchant_mods),
            rune_mods: mod_texts_of(&it.rune_mods),
        });
    }
    // Com valor primeiro (desc); «sem valor» (source none) no fim.
    out.sort_by(|a, b| {
        let a_priced = a.source != "none";
        let b_priced = b.source != "none";
        match (a_priced, b_priced) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => b.value.total_cmp(&a.value),
        }
    });

    SellTabResult {
        primary_currency,
        items: out,
        unpriced,
    }
}

/// Soma o valor das tabs currency-exchange + item e grava snapshot (best-effort).
/// Sem gate de jogo — a UI/orquestração decide se chama.
pub async fn get_currency_value(
    client: &reqwest::Client,
    access_token: &str,
    league: &str,
    game: &str,
    ninja_cache: &NinjaCache,
    conn: &mut Connection,
) -> Result<CurrencyValueResult, String> {
    let all_tabs = stash::list_tabs(client, access_token, league).await?;
    let value_tabs: Vec<stash::StashTab> = all_tabs
        .into_iter()
        .filter(|t| {
            EXCHANGE_STASH_TYPES.contains(&t.type_line.as_str())
                || ITEM_STASH_TYPES.contains(&t.type_line.as_str())
        })
        .collect();

    let ninja = cached_ninja_prices(ninja_cache, client, league, game).await?;
    let result =
        value_exchange_tabs(client, access_token, league, game, &value_tabs, &ninja).await?;

    // Best-effort: snapshot falhado não derruba um cálculo que já correu.
    if let Err(e) = save_value_snapshot(conn, game, league, &result) {
        eprintln!("[wealth] falha a guardar snapshot: {e}");
    }

    Ok(result)
}

/// Grava snapshot + items numa transação (ou nenhum dos dois).
pub fn save_value_snapshot(
    conn: &mut Connection,
    game: &str,
    league: &str,
    result: &CurrencyValueResult,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    tx.execute(
        "INSERT INTO account_value_snapshots
            (game, league, total_primary, total_secondary, primary_currency, secondary_currency)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            game,
            league,
            result.total_primary,
            result.total_secondary,
            result.primary_currency,
            result.secondary_currency,
        ],
    )
    .map_err(|e| e.to_string())?;
    let snapshot_id = tx.last_insert_rowid();

    for item in &result.items {
        tx.execute(
            "INSERT INTO account_value_snapshot_items
                (snapshot_id, name, icon, quantity, unit_value, total_value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                snapshot_id,
                item.name,
                item.icon,
                item.quantity,
                item.unit_value,
                item.total_value
            ],
        )
        .map_err(|e| e.to_string())?;
    }

    tx.commit().map_err(|e| e.to_string())
}

/// Histórico ASC (ordem de gráfico) para a liga/jogo activos.
pub fn get_value_history(
    conn: &Connection,
    game: &str,
    league: &str,
) -> Result<Vec<AccountValueSnapshot>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT taken_at, total_primary, total_secondary, primary_currency, secondary_currency
             FROM account_value_snapshots
             WHERE game = ?1 AND league = ?2
             ORDER BY taken_at ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(rusqlite::params![game, league], |row| {
            Ok(AccountValueSnapshot {
                taken_at: row.get(0)?,
                total_primary: row.get(1)?,
                total_secondary: row.get(2)?,
                primary_currency: row.get(3)?,
                secondary_currency: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Snapshot mais recente + breakdown item-a-item, ou `None`.
pub fn get_latest_snapshot(
    conn: &Connection,
    game: &str,
    league: &str,
) -> Result<Option<CachedSnapshot>, String> {
    let snapshot = conn
        .query_row(
            "SELECT id, taken_at, total_primary, total_secondary, primary_currency, secondary_currency
             FROM account_value_snapshots
             WHERE game = ?1 AND league = ?2
             ORDER BY taken_at DESC
             LIMIT 1",
            rusqlite::params![game, league],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let Some((
        snapshot_id,
        taken_at,
        total_primary,
        total_secondary,
        primary_currency,
        secondary_currency,
    )) = snapshot
    else {
        return Ok(None);
    };

    let mut stmt = conn
        .prepare(
            "SELECT name, icon, quantity, unit_value, total_value
             FROM account_value_snapshot_items
             WHERE snapshot_id = ?1
             ORDER BY total_value DESC",
        )
        .map_err(|e| e.to_string())?;
    let items = stmt
        .query_map(rusqlite::params![snapshot_id], |row| {
            Ok(PricedItem {
                name: row.get(0)?,
                icon: row.get(1)?,
                quantity: row.get(2)?,
                unit_value: row.get(3)?,
                total_value: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    Ok(Some(CachedSnapshot {
        taken_at,
        total_primary,
        total_secondary,
        primary_currency,
        secondary_currency,
        items,
    }))
}

/// Extrai texto de mods GGG (`string` ou `{description}`), linha a linha.
fn mod_texts_of(mods: &[serde_json::Value]) -> Vec<String> {
    let mut out = Vec::new();
    for v in mods {
        let text = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Object(o) => o
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or_default()
                .to_string(),
            _ => String::new(),
        };
        for line in text.split('\n').map(str::trim).filter(|l| !l.is_empty()) {
            out.push(line.to_string());
        }
    }
    out
}
