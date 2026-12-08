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
use super::stashsage;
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
    /// `"stored"` (price-check gravado), `"temporary"` (preço temporário do
    /// StashSage, só rares PoE2) ou `"ninja"` (poe.ninja / piso da base).
    pub source: String,
    /// Com `source == "temporary"`: a base + mod que deram o preço.
    pub temp_origin: Option<String>,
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
    /// Idade do conteúdo da tab (segundos): 0 = acabou de vir da GGG,
    /// mais = veio da cache partilhada.
    pub tab_age_secs: u64,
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
    let fetched =
        stash::get_tab_cached(client, access_token, game, league, tab_id, stash::TAB_CACHE_TTL)
            .await?;
    let ninja = cached_ninja_prices(ninja_cache, client, league, game).await?;
    let stash_items = fetched.tab.items.unwrap_or_default();
    let ss_league = stashsage_league_for(game, league);
    let mut r = value_items_for_sale(conn, game, ss_league.as_deref(), &stash_items, &ninja);
    r.tab_age_secs = fetched.age.as_secs();
    Ok(r)
}

/// Liga do StashSage onde procurar preços temporários: só PoE2 (PoE1 → None).
/// A correspondência fina com `/leagues` é feita pelo planeador antes de ir à
/// rede; aqui basta a forma do id para ler o que já está gravado.
pub fn stashsage_league_for(game: &str, league: &str) -> Option<String> {
    stashsage::game_supported(game)
        .then(|| stashsage::league_slug(league))
        .filter(|s| !s.is_empty())
}

/// Valor de um item para venda. Rares PoE2 com liga StashSage: price-check
/// guardado > preço temporário (StashSage) > piso da base. Resto (e todo o
/// PoE1): `valuation::value_for_sale` como antes. Devolve
/// (valor, fonte, origem do preço temporário).
pub fn sale_value(
    conn: &Connection,
    game: &str,
    stashsage_league: Option<&str>,
    it: &stash::StashItem,
    ninja: &pricing::NinjaPrices,
) -> Option<(f64, String, Option<String>)> {
    let ds = pricing::dataset(game);
    let floor = || {
        valuation::value_for_sale(conn, game, it, &ninja.exchange, &ninja.item, &ninja.base_type, ds)
            .map(|(v, s)| (v, s, None))
    };
    let Some(ss_league) = stashsage_league.filter(|_| it.frame_type == 2 && stashsage::game_supported(game)) else {
        return floor();
    };
    let base = it.base_type.as_deref().filter(|s| !s.is_empty()).unwrap_or(&it.type_line);
    match stashsage::rare_value(conn, game, ss_league, base, &it.plain_mod_texts()) {
        Some(stashsage::RareValue::Stored { chaos }) => Some((chaos, "stored".into(), None)),
        Some(stashsage::RareValue::Temporary { exalted, combo }) => {
            match pricing::chaos_value(&ninja.exchange, ds, exalted, "exalted", &ninja.primary_currency) {
                Some(v) => Some((v, "temporary".into(), Some(format!("{base} + {}", combo.mod_template)))),
                // Sem taxa do exalted: não se inventa conversão, fica o piso.
                None => floor(),
            }
        }
        None => floor(),
    }
}

/// Parte síncrona do sell-finder (sem HTTP): avalia items já obtidos com os
/// preços ninja já carregados. Separada para quem não pode manter um
/// `&Connection` através de um `.await` (comando async do Tauri: `Connection`
/// não é `Sync`).
pub fn value_items_for_sale(
    conn: &Connection,
    game: &str,
    stashsage_league: Option<&str>,
    stash_items: &[stash::StashItem],
    ninja: &pricing::NinjaPrices,
) -> SellTabResult {
    let primary_currency = ninja.primary_currency.clone();

    let mut out: Vec<SellItem> = Vec::new();
    let mut unpriced = 0usize;
    for it in stash_items {
        let (value, source, temp_origin) = match sale_value(conn, game, stashsage_league, it, ninja) {
            Some(v) => v,
            None => {
                unpriced += 1;
                (0.0, "none".into(), None)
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
            temp_origin,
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
        tab_age_secs: 0,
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
    on_progress: &(dyn Fn(usize, usize) + Sync),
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
        value_exchange_tabs(client, access_token, league, game, &value_tabs, &ninja, on_progress)
            .await?;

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
            out.push(crate::game_text::plain(line));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::price_check::parser::{ModLine, ParsedItem};
    use std::collections::HashMap;

    fn mem_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c
    }

    fn ring(life: &str) -> stash::StashItem {
        stash::StashItem {
            frame_type: 2,
            ilvl: 82,
            type_line: "Gold Ring".into(),
            base_type: Some("Gold Ring".into()),
            explicit_mods: vec![serde_json::json!({ "description": format!("+{life} to maximum Life") })],
            ..Default::default()
        }
    }

    fn ninja() -> pricing::NinjaPrices {
        let mut exchange = HashMap::new();
        // 1 exalted = 0.01 divine (moeda primária PoE2).
        exchange.insert("exalted".to_string(), 0.01);
        exchange.insert("exalted-orb".to_string(), 0.01);
        let mut base_type = HashMap::new();
        base_type.insert(("gold ring".to_string(), 82), 0.5);
        pricing::NinjaPrices {
            exchange,
            primary_currency: "divine".into(),
            secondary_currency: "chaos".into(),
            item: HashMap::new(),
            base_type,
        }
    }

    fn save_temp(conn: &Connection, game: &str) {
        stashsage::save_temp_price(
            conn,
            game,
            "runes-of-aldur",
            &stashsage::TempPrice {
                combo: stashsage::Combo { base: "gold ring".into(), mod_template: "+# to maximum life".into() },
                price_exalted: 200.0,
                frequency: 3,
                source_identity: "r|x".into(),
                priced_at: 1,
            },
        )
        .unwrap();
    }

    #[test]
    fn poe2_order_is_stored_then_temporary_then_floor() {
        let conn = mem_db();
        let n = ninja();
        let lg = stashsage_league_for("poe2", "Runes of Aldur");
        assert_eq!(lg.as_deref(), Some("runes-of-aldur"));

        // Só o piso da base.
        let (v, src, origin) = sale_value(&conn, "poe2", lg.as_deref(), &ring("50"), &n).unwrap();
        assert_eq!((v, src.as_str(), origin), (0.5, "ninja", None));

        // Com preço temporário: ganha ao piso, convertido e com a origem.
        save_temp(&conn, "poe2");
        let (v, src, origin) = sale_value(&conn, "poe2", lg.as_deref(), &ring("50"), &n).unwrap();
        assert!((v - 2.0).abs() < 1e-9);
        assert_eq!(src, "temporary");
        assert_eq!(origin.as_deref(), Some("Gold Ring + +# to maximum life"));

        // Price-check guardado ganha a tudo.
        let parsed = ParsedItem {
            item_class: "Rings".into(),
            rarity: "Rare".into(),
            name: "Doom Band".into(),
            base_type: Some("Gold Ring".into()),
            mods: vec![ModLine { text: "+70 to maximum Life".into(), stat_id: None, value: None, group: None, is_implicit: false }],
            ..Default::default()
        };
        valuation::save_price_check(&conn, "poe2", &parsed, 7.0, "trade").unwrap();
        let (v, src, _) = sale_value(&conn, "poe2", lg.as_deref(), &ring("50"), &n).unwrap();
        assert_eq!((v, src.as_str()), (7.0, "stored"));
    }

    #[test]
    fn poe1_ignores_temporary_prices() {
        let conn = mem_db();
        let n = ninja();
        assert_eq!(stashsage_league_for("poe1", "Runes of Aldur"), None);
        // Mesmo com um preço temporário gravado para poe1 e liga forçada.
        save_temp(&conn, "poe1");
        let (v, src, origin) = sale_value(&conn, "poe1", Some("runes-of-aldur"), &ring("50"), &n).unwrap();
        assert_eq!((v, src.as_str(), origin), (0.5, "ninja", None));
    }
}
