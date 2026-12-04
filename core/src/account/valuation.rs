// Sell-finder (Bug 2 / M8 Wealth) — "o que vale a pena vender".
//
// Decisões do user (2026-11-19):
//  - Ligado SÓ por botão manual (default off): no reset de liga, no início não
//    há instant shop/Currency Exchange, logo avaliar preços cedo não serve.
//  - Pesos por mod = estimativa PRIMÁRIA dos rares, afinada depois pelo
//    price-check real (guardado). Resolução: guardado > poe.ninja > pesos.
//  - Modelado p/ poe1 E poe2 (a identidade e os pesos são por-jogo; o preço
//    poe.ninja já cobre os dois via pricing.rs).
//
// Esta fatia é a FUNDAÇÃO durável: identidade do item (casar o price-check do
// clipboard com o item da stash), tabela de price-checks guardados, estimador
// por pesos e a resolução de preço. O auto price-check à trade API e a
// afinação dos pesos a partir das stats do poe.ninja ficam p/ a fatia seguinte.

use rusqlite::{Connection, OptionalExtension};

use super::pricing::{self, GameDataset};
use super::stash::StashItem;
use crate::account::character_link::template;
use crate::price_check::parser::ParsedItem;

/// Classe de raridade usada na identidade — unifica o `frameType` numérico da
/// GGG (StashItem) com a string "Rarity:" do clipboard (ParsedItem).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RarityClass {
    Normal,
    Magic,
    Rare,
    Unique,
    Gem,
    Currency,
    Other,
}

impl RarityClass {
    fn from_frame(frame: u8) -> Self {
        match frame {
            0 => RarityClass::Normal,
            1 => RarityClass::Magic,
            2 => RarityClass::Rare,
            3 | 9 => RarityClass::Unique,
            4 => RarityClass::Gem,
            5 | 6 => RarityClass::Currency,
            _ => RarityClass::Other,
        }
    }
    fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "normal" => RarityClass::Normal,
            "magic" => RarityClass::Magic,
            "rare" => RarityClass::Rare,
            "unique" => RarityClass::Unique,
            "gem" => RarityClass::Gem,
            "currency" | "divination card" => RarityClass::Currency,
            _ => RarityClass::Other,
        }
    }
    /// Pesos/estimativa só fazem sentido p/ items com affixes (rare/magic).
    #[allow(dead_code)] // reservado p/ a fase de pesos-por-builds (parado, ver value_for_sale)
    fn is_affix_item(self) -> bool {
        matches!(self, RarityClass::Rare | RarityClass::Magic)
    }
}

/// Templates ("# de mod", números → `#`) ordenados e sem repetir — a parte da
/// identidade que diz "que mods tem", independente dos rolls.
pub(crate) fn mod_templates(texts: &[String]) -> Vec<String> {
    let mut t: Vec<String> = texts
        .iter()
        .map(|s| template(s).to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    t.sort();
    t.dedup();
    t
}

/// Chave de identidade estável (mesmo item → mesma chave), p/ casar o
/// price-check do clipboard com o item da stash. Uniques/gems/currency = pelo
/// nome/type; rares/magic = base + conjunto de templates (ignora rolls).
fn identity_core(game: &str, rc: RarityClass, base: &str, name: &str, templates: &[String]) -> String {
    let base = base.trim().to_lowercase();
    let name = name.trim().to_lowercase();
    match rc {
        RarityClass::Unique => format!("u|{game}|{name}"),
        RarityClass::Gem => format!("g|{game}|{base}"),
        RarityClass::Currency => format!("c|{game}|{}", if name.is_empty() { &base } else { &name }),
        _ => format!("r|{game}|{base}|{}", templates.join("~")),
    }
}

pub fn identity_from_stash(game: &str, item: &StashItem) -> String {
    let rc = RarityClass::from_frame(item.frame_type);
    let base = item
        .base_type
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&item.type_line);
    let name = if item.name.is_empty() { &item.type_line } else { &item.name };
    let templates = mod_templates(&item.mod_texts());
    identity_core(game, rc, base, name, &templates)
}

/// Identidade de um rare só a partir de base + textos de mods (sem nome) —
/// a mesma chave que `identity_from_stash`/`identity_from_parsed` dão a um
/// rare (o nome não entra na identidade dos rares).
pub fn identity_for_rare(game: &str, base: &str, mod_texts: &[String]) -> String {
    identity_core(game, RarityClass::Rare, base, "", &mod_templates(mod_texts))
}

pub fn identity_from_parsed(game: &str, item: &ParsedItem) -> String {
    let rc = RarityClass::from_str(&item.rarity);
    let base = item.base_type.as_deref().filter(|s| !s.is_empty()).unwrap_or(&item.name);
    let texts: Vec<String> = item.mods.iter().map(|m| m.text.clone()).collect();
    let templates = mod_templates(&texts);
    identity_core(game, rc, base, &item.name, &templates)
}

// ---- Pesos por mod (SEED heurístico) --------------------------------------
// Peso aproximado em chaos por mod "bom", p/ dar um valor-base ao rare antes de
// haver price-check real. É uma SEED grosseira (ordens de grandeza, não um
// preço fiel) — a afinar com as stats do poe.ninja (que builds/classes usam
// que mods) e, sobretudo, pelos price-checks guardados. Casa por substring no
// template em minúsculas (ex. "# to maximum life"). Primeiro match ganha.
// PARADO (ver value_for_sale): rare vale pelo preço da base até haver snapshot
// de builds. Mantido p/ essa fase.
#[allow(dead_code)]
const MOD_WEIGHTS: &[(&str, f64)] = &[
    ("to level of all", 25.0),
    ("to maximum life", 8.0),
    ("to spirit", 15.0),
    ("to all elemental resistances", 10.0),
    ("to chaos resistance", 8.0),
    ("to fire resistance", 4.0),
    ("to cold resistance", 4.0),
    ("to lightning resistance", 4.0),
    ("increased movement speed", 12.0),
    ("increased attack speed", 8.0),
    ("increased cast speed", 8.0),
    ("to maximum energy shield", 5.0),
    ("increased energy shield", 4.0),
    ("increased maximum life", 6.0),
    ("increased critical", 6.0),
    ("to critical", 6.0),
    ("to all attributes", 6.0),
    ("increased rarity of items found", 6.0),
    ("increased spell damage", 5.0),
    ("increased physical damage", 5.0),
    ("increased elemental damage", 5.0),
    ("adds # to #", 4.0),
    ("to strength", 2.0),
    ("to dexterity", 2.0),
    ("to intelligence", 2.0),
];

/// Peso de um template (minúsculas). 0 = mod sem peso conhecido.
#[allow(dead_code)] // reservado p/ pesos-por-builds (parado, ver value_for_sale)
pub fn mod_weight(_game: &str, template_lc: &str) -> f64 {
    MOD_WEIGHTS
        .iter()
        .find(|(pat, _)| template_lc.contains(pat))
        .map(|(_, w)| *w)
        .unwrap_or(0.0)
}

/// Estimativa por pesos p/ um rare/magic (soma dos pesos dos seus mods). None
/// quando nenhum mod tem peso (não vale a pena listar como "estimado").
#[allow(dead_code)] // reservado p/ pesos-por-builds (parado, ver value_for_sale)
pub fn estimate_rare(game: &str, texts: &[String]) -> Option<f64> {
    let sum: f64 = mod_templates(texts)
        .iter()
        .map(|t| mod_weight(game, t))
        .sum();
    (sum > 0.0).then_some(sum)
}

// ---- Persistência dos price-checks ----------------------------------------

pub fn migrate(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS price_checks (
            game TEXT NOT NULL,
            identity TEXT NOT NULL,
            item_class TEXT,
            rarity TEXT,
            display_name TEXT,
            base_type TEXT,
            mods TEXT,
            value_chaos REAL NOT NULL,
            source TEXT NOT NULL,
            checked_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (game, identity)
        );
        "#,
    )
    .map_err(|e| e.to_string())
}

/// Grava/atualiza um price-check (o mais recente p/ a identidade manda).
pub fn save_price_check(conn: &Connection, game: &str, item: &ParsedItem, value_chaos: f64, source: &str) -> Result<(), String> {
    let identity = identity_from_parsed(game, item);
    let mods = serde_json::to_string(&item.mods.iter().map(|m| m.text.clone()).collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into());
    conn.execute(
        r#"INSERT INTO price_checks (game, identity, item_class, rarity, display_name, base_type, mods, value_chaos, source, checked_at)
           VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9, datetime('now'))
           ON CONFLICT(game, identity) DO UPDATE SET
             value_chaos = excluded.value_chaos, source = excluded.source,
             checked_at = excluded.checked_at, mods = excluded.mods,
             display_name = excluded.display_name, base_type = excluded.base_type"#,
        rusqlite::params![
            game,
            identity,
            item.item_class,
            item.rarity,
            item.name,
            item.base_type,
            mods,
            value_chaos,
            source,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn lookup_price_check(conn: &Connection, game: &str, identity: &str) -> Option<f64> {
    conn.query_row(
        "SELECT value_chaos FROM price_checks WHERE game = ?1 AND identity = ?2",
        (game, identity),
        |r| r.get::<_, f64>(0),
    )
    .optional()
    .ok()
    .flatten()
}

// ---- Resolução de preço (guardado > poe.ninja/pesos) -----------------------

/// (valor em chaos, fonte) p/ um item da stash. Ordem:
///  1. price-check guardado (identidade) — sempre manda.
///  2. rare/magic com pesos → estimativa por pesos (PRIMÁRIA p/ rares); se não
///     houver pesos, cai no piso de base-type do poe.ninja.
///  3. resto (unique/gem/currency/map) → poe.ninja (`priced_value`).
pub fn value_for_sale(
    conn: &Connection,
    game: &str,
    item: &StashItem,
    exchange_prices: &std::collections::HashMap<String, f64>,
    item_prices: &std::collections::HashMap<String, f64>,
    base_type_prices: &std::collections::HashMap<(String, u32), f64>,
    ds: &GameDataset,
) -> Option<(f64, String)> {
    let identity = identity_from_stash(game, item);
    if let Some(v) = lookup_price_check(conn, game, &identity) {
        return Some((v, "stored".into()));
    }
    // Estimativa de rare por "pesos de mod" está PARADA (decisão do user
    // 2026-11-20). A fonte certa p/ o peso de um mod é a PROCURA real (que
    // classes/skills/items populares usam), que vem dos dados de BUILDS do
    // poe.ninja — mas esses estão atrás de Cloudflare (`/api/protected/...`),
    // inacessíveis a um cliente HTTP normal. E price-check à trade de TODOS os
    // rares é inviável (lento + rate-limit). Por isso o rare vale pelo preço da
    // BASE (poe.ninja BaseType, o piso em `priced_value`). `estimate_rare` /
    // `MOD_WEIGHTS` ficam no código p/ quando houver snapshot de builds via
    // Admin. Ver memória project_sell_finder_weights.
    pricing::priced_value(item, exchange_prices, item_prices, base_type_prices, ds).map(|v| (v, "ninja".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::price_check::parser::{ModLine, ParsedItem};

    fn parsed(rarity: &str, name: &str, base: Option<&str>, mods: &[&str]) -> ParsedItem {
        ParsedItem {
            item_class: "Rings".into(),
            rarity: rarity.into(),
            name: name.into(),
            base_type: base.map(|s| s.into()),
            item_level: Some(80),
            mods: mods
                .iter()
                .map(|t| ModLine { text: (*t).into(), stat_id: None, value: None, group: None, is_implicit: false })
                .collect(),
            ..Default::default()
        }
    }

    fn stash_rare(base: &str, mods: &[&str]) -> StashItem {
        StashItem {
            frame_type: 2,
            type_line: base.into(),
            base_type: Some(base.into()),
            explicit_mods: mods.iter().map(|m| serde_json::json!({ "description": m })).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn identity_ignores_rolls_matches_clipboard_and_stash() {
        let p = parsed("Rare", "Doom Band", Some("Gold Ring"), &["+70 to maximum Life", "+40% to Fire Resistance"]);
        let s = stash_rare("Gold Ring", &["+65 to maximum Life", "+35% to Fire Resistance"]);
        assert_eq!(identity_from_parsed("poe1", &p), identity_from_stash("poe1", &s));
    }

    #[test]
    fn identity_differs_by_base_and_modset() {
        let a = parsed("Rare", "X", Some("Gold Ring"), &["+70 to maximum Life"]);
        let b = parsed("Rare", "Y", Some("Iron Ring"), &["+70 to maximum Life"]);
        let c = parsed("Rare", "Z", Some("Gold Ring"), &["+70 to maximum Life", "+30% to Cold Resistance"]);
        assert_ne!(identity_from_parsed("poe1", &a), identity_from_parsed("poe1", &b));
        assert_ne!(identity_from_parsed("poe1", &a), identity_from_parsed("poe1", &c));
    }

    #[test]
    fn unique_identity_by_name_only() {
        let a = parsed("Unique", "Headhunter", Some("Leather Belt"), &["+50 to maximum Life"]);
        let b = parsed("Unique", "Headhunter", Some("Leather Belt"), &["+60 to maximum Life"]);
        assert_eq!(identity_from_parsed("poe1", &a), identity_from_parsed("poe1", &b));
        assert!(identity_from_parsed("poe1", &a).starts_with("u|poe1|headhunter"));
    }

    #[test]
    fn weight_estimate_sums_known_mods() {
        let v = estimate_rare("poe1", &["+70 to maximum Life".into(), "+40% to all Elemental Resistances".into()]);
        assert_eq!(v, Some(18.0)); // 8 + 10
    }

    #[test]
    fn weight_estimate_none_without_known_mods() {
        assert_eq!(estimate_rare("poe1", &["Has 1 Socket".into()]), None);
    }
}
