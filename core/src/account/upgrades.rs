//! Upgrades do stash vs a build activa — diferencial vs PoB.
//!
//! Cálculo síncrono e agnóstico do jogo; o fetch HTTP da tab fica no chamador.
//! Gate PoE1 (API GGG) também fica na orquestração/UI.

use std::collections::HashMap;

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
    /// Pontuação das `UpgradeRules` usadas no scan (maior = melhor).
    #[serde(default)]
    pub score: f64,
    /// Variação % do DPS de referência (None = sem valor actual).
    #[serde(default)]
    pub dps_pct: Option<f64>,
    /// Variação % do TotalEHP (None = sem valor actual).
    #[serde(default)]
    pub ehp_pct: Option<f64>,
    /// Jogo e personagem para quem a sugestão foi calculada.
    #[serde(default)]
    pub game: String,
    #[serde(default)]
    pub character: String,
    /// id do item equipado que substitui (None = slot vazio).
    #[serde(default)]
    pub replaced_id: Option<String>,
}

impl UpgradeItem {
    /// A sugestão é desta personagem e a peça substituída ainda está equipada
    /// (`equipped_ids` = ids do equipamento actual)? Sugestões sem dono (cache
    /// antiga) nunca passam.
    pub fn belongs_to(&self, game: &str, character: &str, equipped_ids: &[&str]) -> bool {
        self.game == game
            && self.character == character
            && self
                .replaced_id
                .as_deref()
                .is_none_or(|id| equipped_ids.contains(&id))
    }
}

const UPGRADE_STATS: &[&str] = &[
    "CombinedDPS",
    "EffectiveDPS",
    "TotalDPS",
    "AverageDamage",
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
    "TotalEHP",
    "PhysicalMaximumHitTaken",
    "FireMaximumHitTaken",
    "ColdMaximumHitTaken",
    "LightningMaximumHitTaken",
    "ChaosMaximumHitTaken",
];

/// Stat de DPS de referência, por ordem de preferência.
// Skills de dano médio (`showAverage`: Hexblast, explosões...) só têm
// AverageDamage — o mesmo headline que `top_skill` / `contribution_deltas`.
const DPS_STATS: &[&str] = &["CombinedDPS", "EffectiveDPS", "TotalDPS", "DPS", "AverageDamage"];
/// Tipos de dano com `{Tipo}MaximumHitTaken` (calc_ehp).
const HIT_TYPES: &[&str] = &["Physical", "Fire", "Cold", "Lightning", "Chaos"];
const ELEMENTS: &[&str] = &["Fire", "Cold", "Lightning"];
/// Os deltas vêm arredondados a 0.1 → tolerância nas comparações.
const ROUND_EPS: f64 = 0.051;

/// Perfil de pesos para ordenar upgrades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum UpgradePreset {
    #[default]
    Balanced,
    Mapping,
    Bossing,
}

impl UpgradePreset {
    pub const ALL: [UpgradePreset; 3] = [Self::Balanced, Self::Mapping, Self::Bossing];

    /// (w_dps, w_def)
    pub fn weights(self) -> (f64, f64) {
        match self {
            Self::Balanced => (1.0, 1.0),
            Self::Mapping => (1.5, 0.75),
            Self::Bossing => (1.0, 1.5),
        }
    }
}

/// Regras de pontuação/filtro dos upgrades, gravadas por personagem.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UpgradeRules {
    pub preset: UpgradePreset,
    /// Peso da variação % do DPS de referência.
    pub w_dps: f64,
    /// Peso da variação % do TotalEHP.
    pub w_def: f64,
    /// Peso do bónus do Max Hit do tipo de dano mais fraco.
    pub w_weak: f64,
    /// Perda máxima tolerada (fracção, 0.05 = 5%) do TotalEHP e de cada Max Hit.
    pub max_defence_loss: f64,
}

impl Default for UpgradeRules {
    fn default() -> Self {
        Self::from_preset(UpgradePreset::Balanced)
    }
}

impl UpgradeRules {
    pub const DEFAULT_WEAK: f64 = 0.5;
    pub const DEFAULT_MAX_LOSS: f64 = 0.05;

    pub fn from_preset(preset: UpgradePreset) -> Self {
        let (w_dps, w_def) = preset.weights();
        Self {
            preset,
            w_dps,
            w_def,
            w_weak: Self::DEFAULT_WEAK,
            max_defence_loss: Self::DEFAULT_MAX_LOSS,
        }
    }

    /// Troca de preset mantendo a margem e o peso do ponto fraco.
    pub fn with_preset(&self, preset: UpgradePreset) -> Self {
        let (w_dps, w_def) = preset.weights();
        Self { preset, w_dps, w_def, ..self.clone() }
    }
}

/// Valores actuais da build (antes de trocar o item), por stat.
pub type Baseline = HashMap<String, f64>;

/// Stats que a avaliação precisa do estado actual (os deltas só trazem o que muda).
pub fn baseline_from_calc(r: &crate::calc::CalcResult) -> Baseline {
    let mut keys: Vec<String> = vec!["TotalEHP".into(), "EHPSurvivalTime".into()];
    for t in HIT_TYPES {
        keys.push(format!("{t}MaximumHitTaken"));
    }
    for e in ELEMENTS {
        keys.push(format!("{e}ResistTotal"));
        keys.push(format!("{e}ResistMax"));
    }
    keys.into_iter()
        .filter_map(|k| r.stats.get(&k).map(|s| (k, s.value)))
        .collect()
}

/// Resultado da avaliação dum candidato que passou os filtros.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpgradeEval {
    pub score: f64,
    pub dps_pct: Option<f64>,
    pub ehp_pct: Option<f64>,
}

/// `StatDelta.base` é o valor COM o item e `delta = novo − actual`.
fn current_of(deltas: &[StatDelta], baseline: &Baseline, stat: &str) -> Option<f64> {
    match deltas.iter().find(|d| d.stat == stat) {
        Some(d) => Some(d.base - d.delta),
        None => baseline.get(stat).copied(),
    }
}

fn new_of(deltas: &[StatDelta], baseline: &Baseline, stat: &str) -> Option<f64> {
    match deltas.iter().find(|d| d.stat == stat) {
        Some(d) => Some(d.base),
        None => baseline.get(stat).copied(),
    }
}

/// Variação % (delta / actual × 100). Actual 0/ausente → None.
fn pct_change(deltas: &[StatDelta], baseline: &Baseline, stat: &str) -> Option<f64> {
    let cur = current_of(deltas, baseline, stat)?;
    if cur.abs() < 1e-9 {
        return None;
    }
    let delta = deltas.iter().find(|d| d.stat == stat).map_or(0.0, |d| d.delta);
    Some(delta / cur * 100.0)
}

/// Algum filtro exclui o candidato?
/// Variação (%) do tempo de sobrevivência (`EHPSurvivalTime` = hits que
/// aguentas × tempo entre hits do inimigo): igual à do EHP quando o inimigo
/// não muda de velocidade, e apanha os abrandamentos (Temporal Chains,
/// Chill...). Vem do `pct` do delta (sobre o valor novo, sem o arredondamento
/// do delta a 0.1 s): Δ/actual = p / (1 − p).
fn survival_pct(deltas: &[StatDelta], baseline: &Baseline) -> Option<f64> {
    match deltas.iter().find(|d| d.stat == "EHPSurvivalTime") {
        Some(d) => {
            let p = d.pct / 100.0;
            (p < 1.0 && d.base - d.delta > 1e-9).then(|| p / (1.0 - p) * 100.0)
        }
        None => baseline.get("EHPSurvivalTime").filter(|v| **v > 1e-9).map(|_| 0.0),
    }
}

/// Parte defensiva da pontuação: tempo de sobrevivência, senão o EHP.
fn defence_pct(deltas: &[StatDelta], baseline: &Baseline) -> Option<f64> {
    survival_pct(deltas, baseline).or_else(|| pct_change(deltas, baseline, "TotalEHP"))
}

fn excluded(deltas: &[StatDelta], baseline: &Baseline, rules: &UpgradeRules) -> bool {
    // Resistências elementais: no cap continua no cap; abaixo não desce mais.
    for e in ELEMENTS {
        let total = format!("{e}ResistTotal");
        let max = format!("{e}ResistMax");
        let (Some(cur), Some(new)) = (
            current_of(deltas, baseline, &total),
            new_of(deltas, baseline, &total),
        ) else {
            continue;
        };
        let cur_max = current_of(deltas, baseline, &max);
        let new_max = new_of(deltas, baseline, &max);
        let capped = cur_max.is_some_and(|m| cur + ROUND_EPS >= m);
        if capped {
            if new_max.is_some_and(|m| new + ROUND_EPS < m) {
                return true;
            }
        } else if new + ROUND_EPS < cur {
            return true;
        }
    }
    // TODO: requisitos de atributos do item — o calc ainda não expõe os
    // requisitos da peça nem se ficam cumpridos; sem dado não se filtra.

    // TotalEHP e Max Hit por tipo: perda acima da margem exclui.
    let limit = -rules.max_defence_loss.max(0.0) * 100.0;
    let defence = std::iter::once("TotalEHP".to_string())
        .chain(HIT_TYPES.iter().map(|t| format!("{t}MaximumHitTaken")));
    for stat in defence {
        if pct_change(deltas, baseline, &stat).is_some_and(|p| p < limit - 1e-9) {
            return true;
        }
    }
    if survival_pct(deltas, baseline).is_some_and(|p| p < limit - 1e-9) {
        return true;
    }
    false
}

/// Avalia um candidato: `None` = não é upgrade (filtrado ou sem ganho).
///
/// `score = w_dps·%DPS + w_def·%TotalEHP + w_weak·%MaxHit(tipo mais fraco, só ganho)`.
/// Sem nenhum termo calculável (build sem DPS nem EHP) cai no critério antigo
/// (algum ganho relevante) com score 0.
pub fn evaluate_upgrade(
    deltas: &[StatDelta],
    baseline: &Baseline,
    rules: &UpgradeRules,
) -> Option<UpgradeEval> {
    if excluded(deltas, baseline, rules) {
        return None;
    }
    let dps_pct = DPS_STATS
        .iter()
        .find(|s| current_of(deltas, baseline, s).is_some())
        .and_then(|s| pct_change(deltas, baseline, s));
    let ehp_pct = defence_pct(deltas, baseline);
    let weak_pct = HIT_TYPES
        .iter()
        .filter_map(|t| {
            let stat = format!("{t}MaximumHitTaken");
            current_of(deltas, baseline, &stat)
                .filter(|v| *v > 1e-9)
                .map(|v| (v, stat))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .and_then(|(_, stat)| pct_change(deltas, baseline, &stat))
        .map(|p| p.max(0.0));

    if dps_pct.is_none() && ehp_pct.is_none() {
        return is_upgrade(deltas).then_some(UpgradeEval { score: 0.0, dps_pct, ehp_pct });
    }
    let score = rules.w_dps * dps_pct.unwrap_or(0.0)
        + rules.w_def * ehp_pct.unwrap_or(0.0)
        + rules.w_weak * weak_pct.unwrap_or(0.0);
    (score > 1e-6).then_some(UpgradeEval { score, dps_pct, ehp_pct })
}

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

fn json_mod_texts(mods: &[serde_json::Value]) -> Vec<String> {
    mods.iter()
        .filter_map(|v| match v {
            serde_json::Value::String(s) => Some(crate::game_text::plain(s)),
            serde_json::Value::Object(o) => o
                .get("description")
                .and_then(|d| d.as_str())
                .map(crate::game_text::plain),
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

/// Tipo de defesa base duma peça (armour / evasão / energy shield).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefenceType {
    Armour,
    Evasion,
    EnergyShield,
}

/// Tipos de defesa presentes na base (`[armour, evasion, es]`).
pub type DefenceSet = [bool; 3];

const DEFENCE_TYPES: [DefenceType; 3] =
    [DefenceType::Armour, DefenceType::Evasion, DefenceType::EnergyShield];
/// Slots com defesa base onde o perfil se aplica (armas, jóias, anéis e
/// amuletos ficam de fora).
const DEFENCE_SLOTS: &[&str] = &["Helm", "BodyArmour", "Gloves", "Boots", "Offhand"];
/// Quota mínima dum tipo nas peças equipadas para o perfil ser claro.
pub const DEFENCE_PROFILE_SHARE: f64 = 0.7;

fn has(set: &DefenceSet, t: DefenceType) -> bool {
    set[DEFENCE_TYPES.iter().position(|x| *x == t).unwrap_or(0)]
}

/// Perfil de defesa a partir das peças equipadas com defesa: cada peça vale 1,
/// repartido em partes iguais pelos tipos que tem (híbrida armour/evasão = ½+½).
/// Um tipo com ≥ `DEFENCE_PROFILE_SHARE` do total = perfil claro; senão `None`.
pub fn defence_profile(pieces: &[DefenceSet]) -> Option<DefenceType> {
    let mut share = [0.0f64; 3];
    let mut total = 0.0;
    for p in pieces {
        let n = p.iter().filter(|b| **b).count();
        if n == 0 {
            continue;
        }
        for (i, b) in p.iter().enumerate() {
            if *b {
                share[i] += 1.0 / n as f64;
            }
        }
        total += 1.0;
    }
    if total <= 0.0 {
        return None;
    }
    DEFENCE_TYPES
        .iter()
        .enumerate()
        .find(|(i, _)| share[*i] / total + 1e-9 >= DEFENCE_PROFILE_SHARE)
        .map(|(_, t)| *t)
}

/// A peça é compatível com o perfil? Sem perfil, sem defesa base, ou com o tipo
/// da personagem (incluindo híbridas) → sim.
pub fn defence_compatible(profile: Option<DefenceType>, item: &DefenceSet) -> bool {
    match profile {
        None => true,
        Some(t) => !item.iter().any(|b| *b) || has(item, t),
    }
}

/// Tipos de defesa da base (`base_item_armour`) dum item de slot com defesa.
/// `None` = não é peça de defesa (arma, jóia, anel…) ou base desconhecida.
pub fn base_defences(game_db: &Connection, game: &str, base: &str) -> Option<DefenceSet> {
    let (item_type, a, e, es): (Option<String>, Option<f64>, Option<f64>, Option<f64>) = game_db
        .query_row(
            "SELECT b.item_type, a.armour, a.evasion, a.energy_shield
             FROM base_items b JOIN base_item_armour a ON a.base_item_id = b.id
             WHERE b.game = ?1 AND b.name = ?2",
            (game, base),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok()?;
    let slots = gamedata::candidate_slots(item_type.as_deref().unwrap_or(""));
    if !slots.iter().any(|s| DEFENCE_SLOTS.contains(s)) {
        return None;
    }
    let pos = |v: Option<f64>| v.is_some_and(|x| x > 0.0);
    Some([pos(a), pos(e), pos(es)])
}

/// Perfil de defesa da personagem pelas bases das peças equipadas.
pub fn character_defence_profile(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
) -> Option<DefenceType> {
    let pieces: Vec<DefenceSet> = gamedata::equipped_in_slots(conn, game, name, DEFENCE_SLOTS)
        .into_iter()
        .filter_map(|(_, _, base)| base_defences(game_db, game, &base))
        .collect();
    defence_profile(&pieces)
}

/// Slots de equipamento onde a base cabe (vazio = jewel, flask, charm, base
/// desconhecida… → não é candidato a upgrade de equipamento).
pub fn item_slots(game_db: &Connection, game: &str, base: &str) -> Vec<&'static str> {
    let item_type: Option<String> = game_db
        .query_row(
            "SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2",
            (game, base),
            |r| r.get(0),
        )
        .ok()
        .flatten();
    gamedata::candidate_slots(item_type.as_deref().unwrap_or(""))
}

/// Ordena por `score` descendente.
pub fn sort_upgrades(upgrades: &mut [UpgradeItem]) {
    upgrades.sort_by(|a, b| b.score.total_cmp(&a.score));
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
    rules: &UpgradeRules,
    upgrades: &mut Vec<UpgradeItem>,
    mut on_progress: impl FnMut(usize, usize, &Vec<UpgradeItem>),
) {
    let ws = weapon_set.unwrap_or(0);
    let candidates: Vec<&StashItem> = items
        .iter()
        .filter(|it| {
            matches!(it.frame_type, 0 | 1 | 2 | 3 | 9)
                && !it.type_line.is_empty()
                && it
                    .base_type
                    .as_deref()
                    .is_some_and(|b| !item_slots(game_db, game, b).is_empty())
        })
        .collect();

    // Perfil de defesa (armour/evasão/ES): peças de defesa sem o tipo da
    // personagem nem são calculadas.
    let profile = if candidates.is_empty() {
        None
    } else {
        character_defence_profile(conn, game_db, game, name)
    };
    let candidates: Vec<&StashItem> = candidates
        .into_iter()
        .filter(|it| {
            profile.is_none()
                || it
                    .base_type
                    .as_deref()
                    .and_then(|b| base_defences(game_db, game, b))
                    .is_none_or(|set| defence_compatible(profile, &set))
        })
        .collect();

    let n = candidates.len();
    // Estado actual da build (resists/cap, EHP, Max Hit): os deltas só trazem o
    // que muda. Mesmo set de armas que `item_delta_from_parsed` (0 → 1).
    let baseline = if n == 0 {
        Baseline::new()
    } else {
        crate::calc::calculate(conn, game_db, game, name, if ws <= 0 { 1 } else { ws })
            .map(|r| baseline_from_calc(&r))
            .unwrap_or_default()
    };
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
                sort_upgrades(upgrades);
                on_progress(i + 1, n, upgrades);
                continue;
            }
        };

        // Defesa extra: o slot comparado tem de ser um onde a peça cabe.
        let slot_ok = result.compared_slot.as_deref().is_none_or(|cs| {
            it.base_type
                .as_deref()
                .is_some_and(|b| item_slots(game_db, game, b).contains(&cs))
        });
        if !slot_ok {
            sort_upgrades(upgrades);
            on_progress(i + 1, n, upgrades);
            continue;
        }
        if let Some(eval) = evaluate_upgrade(&result.deltas, &baseline, rules) {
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
                replaced_id: result.replaced_item.clone(),
                game: game.to_string(),
                character: name.to_string(),
                replaces_name,
                explicit_mods: json_mod_texts(&it.explicit_mods),
                implicit_mods: json_mod_texts(&it.implicit_mods),
                sockets: it.sockets.clone(),
                deltas: result.deltas,
                lines_matched: result.lines_matched,
                lines_total,
                score: eval.score,
                dps_pct: eval.dps_pct,
                ehp_pct: eval.ehp_pct,
            });
        }

        sort_upgrades(upgrades);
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
    rules: &UpgradeRules,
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
        rules,
        &mut upgrades,
        |_, _, _| {},
    );
    upgrades
}

#[cfg(test)]
mod tests {

    #[test]
    fn upgrade_mod_texts_without_game_markup() {
        let mods = vec![
            serde_json::json!({"description": "+20% to [Resistances|Cold Resistance]"}),
            serde_json::json!("Adds 3 to 5 [Physical] Damage"),
        ];
        assert_eq!(json_mod_texts(&mods), ["+20% to Cold Resistance", "Adds 3 to 5 Physical Damage"]);
    }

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

    /// Delta com valores actual → novo (base do StatDelta = valor novo).
    fn ch(stat: &str, cur: f64, new: f64) -> StatDelta {
        StatDelta { stat: stat.into(), base: new, delta: new - cur, pct: 0.0 }
    }

    /// Build de referência: resists no cap (75), EHP 10000, Max Hit por tipo
    /// (Chaos é o mais fraco).
    fn base_line() -> Baseline {
        let mut b = Baseline::new();
        b.insert("TotalEHP".into(), 10_000.0);
        for (t, v) in [("Physical", 4000.0), ("Fire", 8000.0), ("Cold", 8000.0), ("Lightning", 8000.0), ("Chaos", 3000.0)] {
            b.insert(format!("{t}MaximumHitTaken"), v);
        }
        for e in ["Fire", "Cold", "Lightning"] {
            b.insert(format!("{e}ResistTotal"), 80.0);
            b.insert(format!("{e}ResistMax"), 75.0);
        }
        b
    }

    fn score(ds: &[StatDelta], rules: &UpgradeRules) -> Option<f64> {
        evaluate_upgrade(ds, &base_line(), rules).map(|e| e.score)
    }

    fn item(name: &str, deltas: Vec<StatDelta>, rules: &UpgradeRules) -> UpgradeItem {
        let eval = evaluate_upgrade(&deltas, &base_line(), rules);
        UpgradeItem {
            name: name.into(),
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
            deltas,
            lines_matched: 1,
            lines_total: 1,
            score: eval.map_or(0.0, |e| e.score),
            dps_pct: eval.and_then(|e| e.dps_pct),
            ehp_pct: eval.and_then(|e| e.ehp_pct),
            game: "poe1".into(),
            character: "X".into(),
            replaced_id: None,
        }
    }

    // Abrandar o inimigo: o EHP por hit não muda, o tempo de sobrevivência
    // sim — conta na parte defensiva e na perda máxima.
    #[test]
    fn survival_time_drives_defence_score() {
        let r = UpgradeRules::default();
        let mut b = base_line();
        b.insert("EHPSurvivalTime".into(), 10.0);
        let sd = |cur: f64, new: f64| StatDelta { stat: "EHPSurvivalTime".into(), base: new, delta: new - cur, pct: (new - cur) / new * 100.0 };
        // Sem Temporal Chains (−40% de velocidade de acção): 16.67 s → 10 s.
        let loses_slow = vec![sd(16.6667, 10.0)];
        assert!(evaluate_upgrade(&loses_slow, &b, &r).is_none(), "perder o abrandamento é perda defensiva > 5%");
        // Ganhar o abrandamento: +66.7%.
        let gains = vec![sd(10.0, 16.6667)];
        let e = evaluate_upgrade(&gains, &b, &r).unwrap();
        assert!((e.ehp_pct.unwrap() - 66.667).abs() < 0.01, "{:?}", e.ehp_pct);
        // Sem delta de tempo: 0 (mesmo com o EHP no baseline).
        let dps = vec![ch("CombinedDPS", 240.0, 252.0)];
        assert_eq!(evaluate_upgrade(&dps, &b, &r).unwrap().ehp_pct, Some(0.0));
    }

    // Skill só de dano médio (showAverage): o ganho conta como DPS.
    #[test]
    fn average_damage_counts_as_dps() {
        let r = UpgradeRules::default();
        let e = evaluate_upgrade(&[ch("AverageDamage", 1000.0, 1100.0)], &base_line(), &r).unwrap();
        assert!((e.dps_pct.unwrap() - 10.0).abs() < 1e-9);
        assert!(evaluate_upgrade(&[ch("AverageDamage", 1000.0, 800.0)], &base_line(), &r).is_none());
    }

    #[test]
    fn life_does_not_beat_five_pct_dps_in_balanced() {
        let r = UpgradeRules::default();
        // +50 Life → +0.5% EHP (absoluto maior, relativo menor).
        let life = vec![ch("Life", 5000.0, 5050.0), ch("TotalEHP", 10_000.0, 10_050.0)];
        // +5% DPS (+12 absoluto).
        let dps = vec![ch("CombinedDPS", 240.0, 252.0)];
        let (sl, sd) = (score(&life, &r).unwrap(), score(&dps, &r).unwrap());
        assert!((sd - 5.0).abs() < 1e-9, "{sd}");
        assert!(sd > sl, "dps {sd} vs life {sl}");
        let e = evaluate_upgrade(&dps, &base_line(), &r).unwrap();
        assert_eq!(e.ehp_pct, Some(0.0));
    }

    #[test]
    fn capped_resist_dropping_below_cap_is_excluded() {
        let r = UpgradeRules::default();
        let ds = vec![ch("CombinedDPS", 100.0, 150.0), ch("FireResistTotal", 80.0, 70.0)];
        assert!(score(&ds, &r).is_none());
        // Perde overcap mas fica no cap → aceite.
        let ok = vec![ch("CombinedDPS", 100.0, 150.0), ch("FireResistTotal", 80.0, 75.0)];
        assert!(score(&ok, &r).is_some());
        // Abaixo do cap e desce mais → excluído; sobe → aceite.
        let mut b = base_line();
        b.insert("ColdResistTotal".into(), 40.0);
        let down = vec![ch("CombinedDPS", 100.0, 150.0), ch("ColdResistTotal", 40.0, 30.0)];
        assert!(evaluate_upgrade(&down, &b, &r).is_none());
        let up = vec![ch("ColdResistTotal", 40.0, 60.0), ch("TotalEHP", 10_000.0, 10_400.0)];
        assert!(evaluate_upgrade(&up, &b, &r).is_some());
    }

    #[test]
    fn defence_loss_above_margin_is_excluded() {
        let r = UpgradeRules::default();
        // -6% EHP > margem de 5%, mesmo com muito DPS.
        let big_loss = vec![ch("CombinedDPS", 100.0, 200.0), ch("TotalEHP", 10_000.0, 9_400.0)];
        assert!(score(&big_loss, &r).is_none());
        // -4% EHP dentro da margem, ganho de DPS compensa.
        let small_loss = vec![ch("CombinedDPS", 100.0, 120.0), ch("TotalEHP", 10_000.0, 9_600.0)];
        assert!((score(&small_loss, &r).unwrap() - 16.0).abs() < 1e-9);
        // Max Hit dum tipo a cair 10% também exclui.
        let hit_loss = vec![ch("CombinedDPS", 100.0, 200.0), ch("FireMaximumHitTaken", 8000.0, 7200.0)];
        assert!(score(&hit_loss, &r).is_none());
        // Margem maior aceita.
        let loose = UpgradeRules { max_defence_loss: 0.15, ..r };
        assert!(score(&hit_loss, &loose).is_some());
        assert!(score(&big_loss, &loose).is_some());
    }

    #[test]
    fn presets_change_order() {
        // A: +10% DPS. B: +8% EHP.
        let a = vec![ch("CombinedDPS", 100.0, 110.0)];
        let b = vec![ch("TotalEHP", 10_000.0, 10_800.0)];
        let order = |p: UpgradePreset| {
            let r = UpgradeRules::from_preset(p);
            let mut items = vec![item("b", b.clone(), &r), item("a", a.clone(), &r)];
            sort_upgrades(&mut items);
            items[0].name.clone()
        };
        assert_eq!(order(UpgradePreset::Mapping), "a"); // 15 vs 6
        assert_eq!(order(UpgradePreset::Bossing), "b"); // 10 vs 12
        assert_eq!(order(UpgradePreset::Balanced), "a"); // 10 vs 8
        let r = UpgradeRules::from_preset(UpgradePreset::Bossing);
        assert_eq!((r.w_dps, r.w_def, r.w_weak, r.max_defence_loss), (1.0, 1.5, 0.5, 0.05));
        // Trocar de preset mantém a margem.
        let custom = UpgradeRules { max_defence_loss: 0.1, ..UpgradeRules::default() };
        assert_eq!(custom.with_preset(UpgradePreset::Mapping).max_defence_loss, 0.1);
    }

    #[test]
    fn weakest_max_hit_bonus() {
        let r = UpgradeRules::default();
        // Mesmo +10% Max Hit, mas Chaos (3000) é o tipo mais fraco.
        let weak = vec![ch("ChaosMaximumHitTaken", 3000.0, 3300.0), ch("TotalEHP", 10_000.0, 10_100.0)];
        let strong = vec![ch("FireMaximumHitTaken", 8000.0, 8800.0), ch("TotalEHP", 10_000.0, 10_100.0)];
        let (sw, ss) = (score(&weak, &r).unwrap(), score(&strong, &r).unwrap());
        assert!((sw - (1.0 + 0.5 * 10.0)).abs() < 1e-9, "{sw}");
        assert!((ss - 1.0).abs() < 1e-9, "{ss}");
        let no_weak = UpgradeRules { w_weak: 0.0, ..r };
        assert!((score(&weak, &no_weak).unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn zero_or_missing_current_is_ignored() {
        let r = UpgradeRules::default();
        // DPS actual 0 → termo ignorado (sem dividir por zero); EHP conta.
        let ds = vec![ch("CombinedDPS", 0.0, 50.0), ch("TotalEHP", 10_000.0, 10_200.0)];
        let e = evaluate_upgrade(&ds, &base_line(), &r).unwrap();
        assert_eq!(e.dps_pct, None);
        assert!((e.score - 2.0).abs() < 1e-9);
        // Sem baseline nem DPS: critério antigo (ganho relevante), score 0.
        let empty = Baseline::new();
        let life = vec![ch("Life", 1000.0, 1050.0)];
        assert_eq!(evaluate_upgrade(&life, &empty, &r).map(|e| e.score), Some(0.0));
        assert!(evaluate_upgrade(&[ch("Foo", 1.0, 2.0)], &empty, &r).is_none());
        // Sem ganho nenhum → não é upgrade.
        assert!(score(&[ch("Life", 1000.0, 1000.0)], &r).is_none());
    }

    const A: DefenceSet = [true, false, false];
    const E: DefenceSet = [false, true, false];
    const ES: DefenceSet = [false, false, true];
    const AE: DefenceSet = [true, true, false];
    const EES: DefenceSet = [false, true, true];

    #[test]
    fn defence_profile_from_pieces() {
        assert_eq!(defence_profile(&[E, E, E, E, EES]), Some(DefenceType::Evasion));
        assert_eq!(defence_profile(&[A, A, A, AE]), Some(DefenceType::Armour));
        assert_eq!(defence_profile(&[ES, ES, ES, ES]), Some(DefenceType::EnergyShield));
        // Misto (60% evasão) → sem perfil.
        assert_eq!(defence_profile(&[E, E, E, A, A]), None);
        // Tudo híbrido armour/evasão → 50/50, sem perfil.
        assert_eq!(defence_profile(&[AE, AE, AE]), None);
        // Sem peças com defesa (ou bases desconhecidas) → sem perfil.
        assert_eq!(defence_profile(&[]), None);
        assert_eq!(defence_profile(&[[false; 3]]), None);
    }

    #[test]
    fn defence_compatibility() {
        let eva = Some(DefenceType::Evasion);
        assert!(!defence_compatible(eva, &A));
        assert!(!defence_compatible(eva, &ES));
        assert!(defence_compatible(eva, &E));
        assert!(defence_compatible(eva, &AE)); // híbrida com o tipo da personagem
        let arm = Some(DefenceType::Armour);
        assert!(!defence_compatible(arm, &E));
        assert!(!defence_compatible(arm, &EES));
        assert!(defence_compatible(arm, &AE));
        let es = Some(DefenceType::EnergyShield);
        assert!(!defence_compatible(es, &AE));
        assert!(defence_compatible(es, &EES));
        // Sem perfil claro → nada é filtrado.
        assert!(defence_compatible(None, &A));
        // Base sem defesa → não filtra.
        assert!(defence_compatible(eva, &[false; 3]));
    }

    /// DBs em memória (nunca a BD real): game DB com bases e user DB com uma
    /// personagem de evasão.
    fn mem_dbs() -> (Connection, Connection) {
        let g = Connection::open_in_memory().unwrap();
        g.execute_batch(
            "CREATE TABLE base_items (id INTEGER PRIMARY KEY, game TEXT, name TEXT, item_type TEXT);
             CREATE TABLE base_item_armour (base_item_id INTEGER, armour REAL, evasion REAL, energy_shield REAL);
             INSERT INTO base_items VALUES
               (1,'poe1','EvaHelm','Helmet'),(2,'poe1','EvaBody','Body Armour'),
               (3,'poe1','EvaGloves','Gloves'),(4,'poe1','EvaBoots','Boots'),
               (5,'poe1','ArmBoots','Boots'),(6,'poe1','HybBoots','Boots'),
               (7,'poe1','Ring','Ring'),(8,'poe1','Sword','One Hand Sword'),
               (9,'poe1','ArmShield','Shield'),
               (10,'poe1','Cobalt Jewel','Jewel'),(11,'poe1','Life Flask','LifeFlask');
             INSERT INTO base_item_armour VALUES
               (1,0,100,0),(2,0,300,0),(3,0,80,0),(4,0,90,0),
               (5,90,0,0),(6,50,50,0),(9,200,0,0);",
        )
        .unwrap();
        let u = Connection::open_in_memory().unwrap();
        u.execute_batch("CREATE TABLE characters (game TEXT, name TEXT, data TEXT);").unwrap();
        let eq = serde_json::json!({"equipment": [
            {"id":"h","inventoryId":"Helm","baseType":"EvaHelm"},
            {"id":"b","inventoryId":"BodyArmour","baseType":"EvaBody"},
            {"id":"g","inventoryId":"Gloves","baseType":"EvaGloves"},
            {"id":"f","inventoryId":"Boots","baseType":"EvaBoots"},
            {"id":"r","inventoryId":"Ring","baseType":"Ring"},
            {"id":"w","inventoryId":"Weapon","baseType":"Sword"}
        ]});
        u.execute("INSERT INTO characters VALUES ('poe1','X',?1)", [eq.to_string()]).unwrap();
        (u, g)
    }

    #[test]
    fn defence_profile_from_equipped_bases() {
        let (u, g) = mem_dbs();
        assert_eq!(character_defence_profile(&u, &g, "poe1", "X"), Some(DefenceType::Evasion));
        assert_eq!(base_defences(&g, "poe1", "ArmBoots"), Some(A));
        assert_eq!(base_defences(&g, "poe1", "HybBoots"), Some(AE));
        assert_eq!(base_defences(&g, "poe1", "ArmShield"), Some(A));
        // Anéis e armas não são slots de defesa.
        assert_eq!(base_defences(&g, "poe1", "Ring"), None);
        assert_eq!(base_defences(&g, "poe1", "Sword"), None);
        assert_eq!(character_defence_profile(&u, &g, "poe1", "Outro"), None);
    }

    #[test]
    fn stash_scan_skips_off_profile_defence_pieces() {
        let (u, g) = mem_dbs();
        let items = vec![
            stash(2, "a", "ArmBoots", &[]),
            stash(2, "b", "ArmShield", &[]),
        ];
        // As duas são de armour pura numa personagem de evasão: nem chegam a ser
        // calculadas (0 candidatos pontuados).
        let mut total = None;
        let mut out = vec![];
        stash_upgrades_into(&u, &g, "poe1", "X", &items, None, None, None, &UpgradeRules::default(), &mut out, |_, n, _| total = Some(n));
        assert!(out.is_empty());
        assert_eq!(total, None);
        // Controlo: evasão pura, híbrida com evasão e anel passam ao cálculo.
        let ok = vec![
            stash(2, "c", "EvaBoots", &[]),
            stash(2, "d", "HybBoots", &[]),
            stash(2, "e", "Ring", &[]),
            stash(2, "f", "ArmBoots", &[]),
        ];
        stash_upgrades_into(&u, &g, "poe1", "X", &ok, None, None, None, &UpgradeRules::default(), &mut out, |_, n, _| total = Some(n));
        assert_eq!(total, Some(3));
    }

    #[test]
    fn jewels_and_flasks_are_not_slot_candidates() {
        let (u, g) = mem_dbs();
        assert!(item_slots(&g, "poe1", "Cobalt Jewel").is_empty());
        assert!(item_slots(&g, "poe1", "Life Flask").is_empty());
        assert!(item_slots(&g, "poe1", "Base Desconhecida").is_empty());
        assert_eq!(item_slots(&g, "poe1", "Sword"), vec!["Weapon", "Weapon2"]);
        // Um jewel e uma flask na stash nunca chegam a ser comparados (com uma
        // arma ou outro slot qualquer).
        let items = vec![stash(2, "j", "Cobalt Jewel", &[]), stash(1, "f", "Life Flask", &[])];
        let mut total = None;
        let mut out = vec![];
        stash_upgrades_into(&u, &g, "poe1", "X", &items, None, None, None, &UpgradeRules::default(), &mut out, |_, n, _| total = Some(n));
        assert_eq!(total, None);
        assert!(out.is_empty());
    }

    #[test]
    fn suggestions_belong_to_active_character() {
        let r = UpgradeRules::default();
        let mut u = item("a", vec![ch("CombinedDPS", 100.0, 110.0)], &r);
        u.replaced_id = Some("w".into());
        assert!(u.belongs_to("poe1", "X", &["w", "h"]));
        // Outra personagem do mesmo jogo, ou outro jogo → escondida.
        assert!(!u.belongs_to("poe1", "Y", &["w", "h"]));
        assert!(!u.belongs_to("poe2", "X", &["w", "h"]));
        // A peça substituída já não está equipada → escondida.
        assert!(!u.belongs_to("poe1", "X", &["h"]));
        // Slot vazio (sem peça substituída) → mostra.
        u.replaced_id = None;
        assert!(u.belongs_to("poe1", "X", &[]));
        // Cache antiga sem dono → nunca mostra.
        let old: UpgradeItem = serde_json::from_value(serde_json::json!({
            "name": "z", "type_line": "", "base_type": null, "icon": null, "frame_type": 2,
            "ilvl": 1, "slot": "Weapon", "replaces_name": null, "explicit_mods": [],
            "implicit_mods": [], "sockets": [], "deltas": [], "lines_matched": 0, "lines_total": 0
        }))
        .unwrap();
        assert!(!old.belongs_to("poe1", "X", &[]));
    }

    #[test]
    fn rules_serde_defaults() {
        let r: UpgradeRules = serde_json::from_str(r#"{"max_defence_loss":0.1}"#).unwrap();
        assert_eq!(r.preset, UpgradePreset::Balanced);
        assert_eq!((r.w_dps, r.w_def, r.max_defence_loss), (1.0, 1.0, 0.1));
        let r = UpgradeRules::from_preset(UpgradePreset::Mapping);
        let back: UpgradeRules = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(back, r);
    }
}
