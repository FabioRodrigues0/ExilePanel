//! Upgrades do stash vs a build activa — diferencial vs PoB.
//!
//! Cálculo síncrono e agnóstico do jogo; o fetch HTTP da tab fica no chamador.
//! Gate PoE1 (API GGG) também fica na orquestração/UI.

use rusqlite::Connection;

use super::stash::{StashItem, StashSocket};
use crate::calc::StatDelta;
use crate::gamedata;
use crate::price_check::parser::{ModLine, ParsedItem};

/// Item da stash que melhora a build (delta positivo relevante).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UpgradeItem {
    pub name: String,
    pub type_line: String,
    pub base_type: Option<String>,
    pub icon: Option<String>,
    pub frame_type: u8,
    pub ilvl: u32,
    /// inventoryId do slot comparado.
    pub slot: Option<String>,
    /// Nome legível do item equipado que substitui.
    pub replaces_name: Option<String>,
    pub explicit_mods: Vec<String>,
    pub implicit_mods: Vec<String>,
    pub sockets: Vec<StashSocket>,
    pub deltas: Vec<StatDelta>,
    pub lines_matched: usize,
    pub lines_total: usize,
}

const UPGRADE_STATS: &[&str] = &[
    "CombinedDPS",
    "EffectiveDPS",
    "TotalDPS",
    "Life",
    "EnergyShield",
    "Mana",
    "Armour",
    "Evasion",
    "Block",
    "FireResistTotal",
    "ColdResistTotal",
    "LightningResistTotal",
    "ChaosResistTotal",
];

/// `ParsedItem` mínimo a partir dum `StashItem` (pura).
pub fn parsed_from_stash_item(it: &StashItem) -> ParsedItem {
    let mods_texts = it.mod_texts();
    let (socket_groups, socket_count, link_count) = it.socket_info();
    ParsedItem {
        item_class: String::new(),
        rarity: match it.frame_type {
            0 => "Normal".into(),
            1 => "Magic".into(),
            2 => "Rare".into(),
            3 | 9 => "Unique".into(),
            _ => "Normal".into(),
        },
        name: if it.name.is_empty() {
            it.type_line.clone()
        } else {
            it.name.clone()
        },
        base_type: it.base_type.clone().or_else(|| Some(it.type_line.clone())),
        item_level: Some(it.ilvl),
        mods: mods_texts
            .iter()
            .map(|t| ModLine {
                text: t.clone(),
                stat_id: None,
                value: None,
                group: None,
                is_implicit: false,
            })
            .collect(),
        requirements: vec![],
        socket_groups,
        socket_count,
        link_count,
        ..Default::default()
    }
}

/// Há ganho real de DPS ou defesa/recurso?
pub fn is_upgrade(deltas: &[StatDelta]) -> bool {
    let any_positive = deltas.iter().any(|d| d.delta > 0.0);
    let relevant = deltas.iter().any(|d| {
        d.delta > 0.0 && UPGRADE_STATS.contains(&d.stat.as_str())
    });
    any_positive && relevant
}

/// Score para ordenação: CombinedDPS se existir, senão o maior delta positivo.
pub fn upgrade_score(deltas: &[StatDelta]) -> f64 {
    deltas
        .iter()
        .find(|d| d.stat == "CombinedDPS")
        .map(|d| d.delta)
        .or_else(|| {
            deltas
                .iter()
                .filter(|d| d.delta > 0.0)
                .map(|d| d.delta)
                .max_by(|a, b| a.total_cmp(b))
        })
        .unwrap_or(0.0)
}

fn json_mod_texts(mods: &[serde_json::Value]) -> Vec<String> {
    mods.iter()
        .filter_map(|v| match v {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Object(o) => o
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.to_string()),
            _ => None,
        })
        .collect()
}

fn resolve_replaced_name(conn: &Connection, game: &str, char_name: &str, rid: &str) -> Option<String> {
    let data: String = conn
        .query_row(
            "SELECT data FROM characters WHERE game = ?1 AND name = ?2",
            [game, char_name],
            |r| r.get(0),
        )
        .ok()?;
    let data: serde_json::Value = serde_json::from_str(&data).ok()?;
    let found = data["equipment"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["id"].as_str() == Some(rid))?;
    let n = found["name"].as_str().unwrap_or("");
    let tl = found["typeLine"]
        .as_str()
        .or_else(|| found["baseType"].as_str())
        .unwrap_or("");
    let name = if n.is_empty() {
        tl.to_string()
    } else {
        n.to_string()
    };
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Avalia items da stash (já fetched) contra a build `name`. Sem HTTP.
#[allow(clippy::too_many_arguments)]
/// Acumula upgrades de `items` em `upgrades` (já ordenado após cada candidato).
/// `on_progress(scored, total, upgrades)` corre depois de cada candidato — mesmo
/// quando o item não é upgrade — para a UI poder mostrar N/M a meio da tab.
pub fn stash_upgrades_into(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    items: &[StashItem],
    weapon_set: Option<i64>,
    skill_group: Option<i64>,
    skill_name: Option<&str>,
    upgrades: &mut Vec<UpgradeItem>,
    mut on_progress: impl FnMut(usize, usize, &Vec<UpgradeItem>),
) {
    let ws = weapon_set.unwrap_or(0);
    let candidates: Vec<&StashItem> = items
        .iter()
        .filter(|it| {
            matches!(it.frame_type, 0 | 1 | 2 | 3 | 9)
                && it.base_type.is_some()
                && !it.type_line.is_empty()
        })
        .collect();

    let n = candidates.len();
    for (i, it) in candidates.into_iter().enumerate() {
        let parsed = parsed_from_stash_item(it);
        let lines_total = parsed.mods.len();
        let result = match gamedata::item_delta_from_parsed(
            conn,
            game_db,
            game,
            &parsed,
            name,
            ws,
            None,
            skill_group,
            skill_name,
            None,
        ) {
            Ok(r) => r,
            Err(_) => {
                upgrades.sort_by(|a, b| {
                    upgrade_score(&b.deltas).total_cmp(&upgrade_score(&a.deltas))
                });
                on_progress(i + 1, n, upgrades);
                continue;
            }
        };

        if is_upgrade(&result.deltas) {
            let replaces_name = result
                .replaced_item
                .as_deref()
                .and_then(|rid| resolve_replaced_name(conn, game, name, rid));

            upgrades.push(UpgradeItem {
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
                slot: result.compared_slot,
                replaces_name,
                explicit_mods: json_mod_texts(&it.explicit_mods),
                implicit_mods: json_mod_texts(&it.implicit_mods),
                sockets: it.sockets.clone(),
                deltas: result.deltas,
                lines_matched: result.lines_matched,
                lines_total,
            });
        }

        upgrades.sort_by(|a, b| {
            upgrade_score(&b.deltas).total_cmp(&upgrade_score(&a.deltas))
        });
        on_progress(i + 1, n, upgrades);
    }
}

pub fn stash_upgrades(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    items: &[StashItem],
    weapon_set: Option<i64>,
    skill_group: Option<i64>,
    skill_name: Option<&str>,
) -> Vec<UpgradeItem> {
    let mut upgrades = Vec::new();
    stash_upgrades_into(
        conn,
        game_db,
        game,
        name,
        items,
        weapon_set,
        skill_group,
        skill_name,
        &mut upgrades,
        |_, _, _| {},
    );
    upgrades
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(stat: &str, d: f64) -> StatDelta {
        StatDelta {
            stat: stat.into(),
            base: 100.0,
            delta: d,
            pct: d,
        }
    }

    fn stash(frame: u8, name: &str, base: &str, mods: &[&str]) -> StashItem {
        StashItem {
            name: name.into(),
            type_line: base.into(),
            base_type: Some(base.into()),
            frame_type: frame,
            ilvl: 80,
            explicit_mods: mods
                .iter()
                .map(|m| serde_json::json!({"description": m}))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn parsed_from_stash_maps_rarity_and_mods() {
        let it = stash(2, "Rage Hoof", "Serpentscale Boots", &["+86 to maximum Life"]);
        let p = parsed_from_stash_item(&it);
        assert_eq!(p.rarity, "Rare");
        assert_eq!(p.name, "Rage Hoof");
        assert_eq!(p.base_type.as_deref(), Some("Serpentscale Boots"));
        assert_eq!(p.item_level, Some(80));
        assert_eq!(p.mods.len(), 1);
        assert_eq!(p.mods[0].text, "+86 to maximum Life");
    }

    #[test]
    fn parsed_unique_frame_and_empty_name_uses_type_line() {
        let it = stash(3, "", "Headhunter", &[]);
        let p = parsed_from_stash_item(&it);
        assert_eq!(p.rarity, "Unique");
        assert_eq!(p.name, "Headhunter");
    }

    #[test]
    fn is_upgrade_requires_relevant_positive() {
        assert!(!is_upgrade(&[]));
        assert!(!is_upgrade(&[delta("Foo", 5.0)]));
        assert!(!is_upgrade(&[delta("Life", -3.0)]));
        assert!(is_upgrade(&[delta("Life", 10.0)]));
        assert!(is_upgrade(&[delta("CombinedDPS", 1.5), delta("Life", -2.0)]));
    }

    #[test]
    fn upgrade_score_prefers_combined_dps() {
        let ds = vec![delta("Life", 50.0), delta("CombinedDPS", 12.0)];
        assert!((upgrade_score(&ds) - 12.0).abs() < 1e-9);
        let only_life = vec![delta("Life", 50.0)];
        assert!((upgrade_score(&only_life) - 50.0).abs() < 1e-9);
        assert_eq!(upgrade_score(&[]), 0.0);
    }

    #[test]
    fn sort_by_score_desc() {
        let mut items = vec![
            UpgradeItem {
                name: "a".into(),
                type_line: String::new(),
                base_type: None,
                icon: None,
                frame_type: 2,
                ilvl: 1,
                slot: None,
                replaces_name: None,
                explicit_mods: vec![],
                implicit_mods: vec![],
                sockets: vec![],
                deltas: vec![delta("CombinedDPS", 5.0)],
                lines_matched: 1,
                lines_total: 1,
            },
            UpgradeItem {
                name: "b".into(),
                type_line: String::new(),
                base_type: None,
                icon: None,
                frame_type: 2,
                ilvl: 1,
                slot: None,
                replaces_name: None,
                explicit_mods: vec![],
                implicit_mods: vec![],
                sockets: vec![],
                deltas: vec![delta("CombinedDPS", 20.0)],
                lines_matched: 1,
                lines_total: 1,
            },
        ];
        items.sort_by(|a, b| upgrade_score(&b.deltas).total_cmp(&upgrade_score(&a.deltas)));
        assert_eq!(items[0].name, "b");
        assert_eq!(items[1].name, "a");
    }
}
