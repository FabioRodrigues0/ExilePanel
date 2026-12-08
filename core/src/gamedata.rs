use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::sync::Mutex;

pub const PACK_FORMAT: i64 = 2;
pub const PACK_FILE: &str = "resources/gamedata.db";

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Admin,
    Pack,
}

impl Source {
    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "admin" => Some(Source::Admin),
            "pack" => Some(Source::Pack),
            _ => None,
        }
    }
}

pub fn check_format(conn: &Connection) -> Result<(), String> {
    let format: i64 = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM pack_info WHERE key = 'format'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("formato desconhecido ({e})"))?;
    if format != PACK_FORMAT {
        return Err(format!(
            "format {format}, this ExilePanel version reads {PACK_FORMAT}"
        ));
    }
    Ok(())
}

#[derive(Default)]
pub struct BaseCache(
    pub Mutex<std::collections::HashMap<(String, String, i64), std::sync::Arc<crate::calc::CalcResult>>>,
);

/// Cache de overrides Timeless/GGG/manual por personagem (p/ node power).
/// Invalidar no recalc / edit / troca de jewel (junto com `BaseCache`).
#[derive(Default)]
pub struct NodeOverrideCache(
    pub Mutex<
        std::collections::HashMap<
            (String, String),
            std::sync::Arc<std::collections::HashMap<i64, crate::timeless::NodeOverride>>,
        >,
    >,
);

impl NodeOverrideCache {
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

impl BaseCache {
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

pub fn base_calc(
    cache: &BaseCache,
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    ws: i64,
) -> Result<std::sync::Arc<crate::calc::CalcResult>, String> {
    let key = (game.to_string(), name.to_string(), ws);
    if let Some(b) = cache.0.lock().unwrap().get(&key) {
        return Ok(b.clone());
    }
    let b = std::sync::Arc::new(crate::calc::calculate(conn, game_db, game, name, ws)?);
    cache.0.lock().unwrap().insert(key, b.clone());
    Ok(b)
}

/// Overrides merged por personagem (GGG > manual > Timeless). Uma vez por
/// `(game, name)` até `NodeOverrideCache::clear`.
pub fn character_node_overrides(
    cache: &NodeOverrideCache,
    user_conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
) -> Result<
    std::sync::Arc<std::collections::HashMap<i64, crate::timeless::NodeOverride>>,
    String,
> {
    let key = (game.to_string(), name.to_string());
    if let Some(o) = cache.0.lock().unwrap().get(&key) {
        return Ok(o.clone());
    }
    let saved = crate::account::character::load_character(user_conn, game, name)?
        .ok_or_else(|| format!("build '{name}' not imported"))?;
    let ruthless = saved.data["ruthless"].as_bool().unwrap_or(false);
    let (version, _) = pick_version(game_db, game, ruthless)?;
    let lut = crate::timeless::LutCache::default();
    let map = crate::tree_jewels::merged_overrides_for_character(
        game_db,
        user_conn,
        &lut,
        game,
        &version,
        &saved.data,
    )?;
    let arc = std::sync::Arc::new(map);
    cache.0.lock().unwrap().insert(key, arc.clone());
    Ok(arc)
}

#[derive(Serialize)]
pub struct TreeNode {
    pub id: i64,
    pub name: String,
    pub node_type: String,
    pub asc: Option<String>,
    pub x: f64,
    pub y: f64,
    pub stats: JsonValue,
    pub choices: JsonValue,
    pub class_start: JsonValue,
    pub icon: Option<String>,
    pub art: JsonValue,
}

#[derive(Serialize)]
pub struct TreeEdge {
    pub a: i64,
    pub b: i64,
    pub arc: Option<[f64; 5]>,
}

#[derive(Serialize)]
pub struct TreeAscendancy {
    pub id: String,
    pub name: String,
    pub class_name: String,
}

#[derive(Serialize)]
pub struct TreeBackground {
    pub image: String,
    pub asc: Option<String>,
    pub x: f64,
    pub y: f64,
    pub half: bool,
    pub w: f64,
    pub h: f64,
}

#[derive(Serialize)]
pub struct PassiveTree {
    pub version: String,
    pub display: Option<String>,
    pub nodes: Vec<TreeNode>,
    pub edges: Vec<TreeEdge>,
    pub ascendancies: Vec<TreeAscendancy>,
    pub backgrounds: Vec<TreeBackground>,
    pub constants: JsonValue,
    pub jewel_slots: JsonValue,
    pub art_version: String,
    pub sprite_sizes: JsonValue,
    pub source: Source,
    pub fallback_reason: Option<String>,
}

/// Versão da árvore escolhida pelo user por jogo (settings da app), por cima
/// da por omissão da game DB (`is_latest`). Global ao processo: a app chama
/// `set_tree_version_choice` no arranque e quando o user troca.
static TREE_CHOICE: std::sync::RwLock<Option<std::collections::HashMap<String, String>>> =
    std::sync::RwLock::new(None);

/// Escolhe (`Some`) ou limpa (`None`) a versão da árvore de `game`. Uma
/// versão que não exista na game DB é ignorada (`pick_version` cai na por
/// omissão).
pub fn set_tree_version_choice(game: &str, version: Option<&str>) {
    if let Ok(mut g) = TREE_CHOICE.write() {
        let map = g.get_or_insert_with(Default::default);
        match version {
            Some(v) => map.insert(game.to_string(), v.to_string()),
            None => map.remove(game),
        };
    }
}

fn tree_version_choice(game: &str) -> Option<String> {
    TREE_CHOICE.read().ok()?.as_ref()?.get(game).cloned()
}

/// Uma versão da árvore guardada na game DB (seletor do ecrã Árvore).
#[derive(Clone, Debug, PartialEq)]
pub struct TreeVersionInfo {
    pub version: String,
    pub display: Option<String>,
    pub is_latest: bool,
}

/// Versões de `game` (por omissão primeiro), sem variantes ruthless/alternate.
pub fn tree_versions(conn: &Connection, game: &str) -> Vec<TreeVersionInfo> {
    conn.prepare(
        "SELECT tree_version, display, is_latest FROM passive_tree_versions WHERE game = ?1 \
         ORDER BY is_latest DESC, tree_version DESC",
    )
    .and_then(|mut st| {
        st.query_map([game], |r| {
            Ok(TreeVersionInfo {
                version: r.get(0)?,
                display: r.get(1)?,
                is_latest: r.get::<_, i64>(2)? != 0,
            })
        })
        .map(|rows| rows.flatten().filter(|v| !v.version.ends_with("_ruthless") && !v.version.contains("alternate")).collect())
    })
    .unwrap_or_default()
}

pub fn pick_version(
    conn: &Connection,
    game: &str,
    ruthless: bool,
) -> Result<(String, Option<String>), String> {
    let mut stmt = conn
        .prepare("SELECT tree_version, display FROM passive_tree_versions WHERE game = ?1 ORDER BY is_latest DESC, tree_version DESC")
        .map_err(|e| e.to_string())?;
    let versions: Vec<(String, Option<String>)> = stmt
        .query_map([game], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let wanted = |v: &str| v.ends_with("_ruthless") == ruthless && !v.contains("alternate");
    let chosen = tree_version_choice(game);
    versions
        .iter()
        .find(|(v, _)| chosen.as_deref() == Some(v.as_str()) && wanted(v))
        .or_else(|| versions.iter().find(|(v, _)| wanted(v)))
        .or_else(|| versions.first())
        .cloned()
        .ok_or_else(|| format!("{game} passive tree not imported"))
}

pub fn base_version(version: &str) -> String {
    version
        .split('_')
        .take_while(|p| p.parse::<u32>().is_ok())
        .collect::<Vec<_>>()
        .join("_")
}

pub fn load_tree(
    conn: &Connection,
    game: &str,
    ruthless: bool,
) -> Result<(String, Option<String>, PassiveTree), String> {
    let (version, display) = pick_version(conn, game, ruthless)?;
    let json = |s: Option<String>| {
        s.and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(JsonValue::Null)
    };

    let mut stmt = conn
        .prepare(
            r#"
            SELECT n.node_id, n.name, n.node_type, n.ascendancy_name, l.x, l.y,
                   (SELECT json_group_array(text) FROM
                        (SELECT text FROM passive_node_stats WHERE node_ref = n.id ORDER BY line_index)),
                   (SELECT json_group_array(json_object('kind', kind, 'id', choice_id, 'name', name, 'stats', json(stats)))
                    FROM (SELECT * FROM passive_node_choices WHERE node_ref = n.id ORDER BY choice_index)),
                   n.class_start, n.icon,
                   json_object('inactiveIcon', json_extract(n.extra, '$.inactiveIcon'),
                               'activeIcon', json_extract(n.extra, '$.activeIcon'),
                               'overlay', json_extract(n.extra, '$.nodeOverlay'))
            FROM passive_nodes n
            JOIN tree_layout_nodes l ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
            WHERE n.game = ?1 AND n.tree_version = ?2
            "#,
        )
        .map_err(|e| e.to_string())?;
    let nodes = stmt
        .query_map((game, &version), |r| {
            Ok(TreeNode {
                id: r.get(0)?,
                name: r.get(1)?,
                node_type: r.get(2)?,
                asc: r.get(3)?,
                x: r.get(4)?,
                y: r.get(5)?,
                stats: json(r.get(6)?),
                choices: json(r.get(7)?),
                class_start: json(r.get(8)?),
                icon: r.get(9)?,
                art: json(r.get(10)?),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if nodes.is_empty() {
        return Err(format!(
            "{game} passive tree without layout (reimport it in the Admin)"
        ));
    }

    let mut stmt = conn
        .prepare("SELECT from_node, to_node, arc_cx, arc_cy, arc_r, arc_a1, arc_a2 FROM tree_layout_edges WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let edges = stmt
        .query_map((game, &version), |r| {
            let arc: Option<f64> = r.get(4)?;
            Ok(TreeEdge {
                a: r.get(0)?,
                b: r.get(1)?,
                arc: match arc {
                    Some(radius) => Some([r.get(2)?, r.get(3)?, radius, r.get(5)?, r.get(6)?]),
                    None => None,
                },
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare("SELECT ascendancy_id, name, class_name FROM passive_ascendancies WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let ascendancies = stmt
        .query_map((game, &version), |r| {
            Ok(TreeAscendancy {
                id: r.get(0)?,
                name: r.get(1)?,
                // Tolera NULL (o DB do Admin pode ter ascendências sem class_name).
                class_name: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare("SELECT image, ascendancy, x, y, half, w, h FROM tree_layout_backgrounds WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let backgrounds = stmt
        .query_map((game, &version), |r| {
            Ok(TreeBackground {
                image: r.get(0)?,
                asc: r.get(1)?,
                // Tolera NULL (admin DB pode ter backgrounds incompletos).
                x: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                y: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
                half: r.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0,
                w: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
                h: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let (constants, jewel_slots): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT constants, jewel_slots FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
            (game, &version),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;

    // Versões feitas à mão usam os sprites de outra (`art_version`) + os
    // próprios (ex. a imagem de fundo da árvore 1.0).
    let art_version = crate::tree_id_map::art_version(conn, game, &version);
    let mut stmt = conn
        .prepare("SELECT key, w, h FROM tree_sprites WHERE game = ?1 AND tree_version IN (?2, ?3)")
        .map_err(|e| e.to_string())?;
    let mut sizes = serde_json::Map::new();
    for row in stmt
        .query_map((game, &art_version, &version), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
    {
        let (k, w, h) = row.map_err(|e| e.to_string())?;
        sizes.insert(k, serde_json::json!([w, h]));
    }

    let tree = PassiveTree {
        version: version.clone(),
        display: display.clone(),
        nodes,
        edges,
        ascendancies,
        backgrounds,
        constants: json(constants),
        jewel_slots: json(jewel_slots),
        art_version,
        sprite_sizes: JsonValue::Object(sizes),
        source: Source::Admin,
        fallback_reason: None,
    };
    Ok((version, display, tree))
}

#[derive(Serialize)]
pub struct CharacterTimeless {
    #[serde(flatten)]
    pub result: crate::timeless::TimelessResult,
    pub source: Source,
    pub fallback_reason: Option<String>,
}

#[derive(Serialize)]
pub struct CharacterCalc {
    #[serde(flatten)]
    pub result: crate::calc::CalcResult,
    pub source: Source,
    pub fallback_reason: Option<String>,
}

#[derive(Serialize)]
pub struct ItemDelta {
    pub item_class: String,
    pub rarity: String,
    pub name: String,
    pub base_type: Option<String>,
    pub character: String,
    pub compared_slot: Option<String>,
    pub replaced_item: Option<String>,
    pub lines_matched: usize,
    pub lines_total: usize,
    pub deltas: Vec<crate::calc::StatDelta>,
    pub slots: Vec<SlotOption>,
}

#[derive(Serialize, Clone)]
pub struct SlotOption {
    pub slot: Option<String>,
    pub slot_label: String,
    pub replaced_item: Option<String>,
    pub mirror: bool,
    pub deltas: Vec<crate::calc::StatDelta>,
}

pub fn candidate_slots(item_type: &str) -> Vec<&'static str> {
    let t = item_type.to_lowercase();
    match t.as_str() {
        "ring" => vec!["Ring", "Ring2"],
        "amulet" => vec!["Amulet"],
        "belt" => vec!["Belt"],
        "helmet" | "helm" => vec!["Helm"],
        "body armour" | "body armor" => vec!["BodyArmour"],
        "gloves" => vec!["Gloves"],
        "boots" => vec!["Boots"],
        "quiver" | "shield" | "buckler" | "focus" | "foci" => vec!["Offhand", "Weapon2"],
        t if is_weapon_kind(t) => vec!["Weapon", "Weapon2"],
        // Jewels, flasks, charms, gems, bases sem tipo conhecido…: não cabem em
        // nenhum slot de equipamento comparável (antes caíam em "arma").
        _ => vec![],
    }
}

/// `item_type` (minúsculas) é uma arma? Lista explícita + "one/two hand(ed) …",
/// para um tipo desconhecido nunca ser tratado como arma.
fn is_weapon_kind(t: &str) -> bool {
    matches!(
        t,
        "bow" | "crossbow" | "claw" | "dagger" | "rune dagger" | "spear" | "flail" | "staff"
            | "warstaff" | "quarterstaff" | "wand" | "sceptre" | "talisman" | "fishing rod"
    ) || t.starts_with("one hand")
        || t.starts_with("two hand")
        || t.starts_with("thrusting one hand")
}

pub fn equipped_in_slots(conn: &Connection, game: &str, name: &str, slots: &[&str]) -> Vec<(String, String, String)> {
    let Ok(data): Result<String, _> =
        conn.query_row("SELECT data FROM characters WHERE game = ?1 AND name = ?2", (game, name), |r| r.get(0))
    else {
        return vec![];
    };
    let Ok(data): Result<JsonValue, _> = serde_json::from_str(&data) else {
        return vec![];
    };
    data["equipment"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|it| {
            let inv = it["inventoryId"].as_str()?;
            let id = it["id"].as_str()?;
            let base = it["baseType"].as_str().or_else(|| it["typeLine"].as_str()).unwrap_or_default();
            slots.contains(&inv).then(|| (id.to_string(), inv.to_string(), base.to_string()))
        })
        .collect()
}

/// Delta de um `ParsedItem` (item do clipboard) vs o equipado da personagem.
/// Porta de `src-tauri::gamedata::item_delta_from_parsed` sem AppHandle: recebe
/// as conexões (user DB + game DB) direto. Recalcula a build com o item trocado
/// em cada slot candidato → StatDeltas, ordenado por ganho de CombinedDPS.
#[allow(clippy::too_many_arguments)]
pub fn item_delta_from_parsed(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    parsed: &crate::price_check::parser::ParsedItem,
    name: &str,
    ws: i64,
    replace_item_id: Option<&str>,
    skill_group: Option<i64>,
    skill_name: Option<&str>,
    skill_part: Option<&str>,
) -> Result<ItemDelta, String> {
    use crate::account::character_link::{link_item, GameIndex};

    // BUG DAS ARMAS (fix 2026-11-24): a UI chama com `ws = 0` (sentinela "set
    // ativo"). Mas o calc trata o weapon set à letra: um item equipado no slot
    // `Weapon`/`Offhand` tem `weapon_set = Some(1)` e o filtro `s != weapon_set`
    // (calc.rs) exclui-o quando `weapon_set == 0` — ou seja, com ws=0 NENHUMA
    // arma está ativa, logo trocar/remover a arma dava delta 0 (globais + DoT da
    // arma antiga nunca entravam). Resto do código usa `unwrap_or(1)`; aqui
    // normalizamos 0/negativo → set 1 (o convénio do projeto).
    let ws = if ws <= 0 { 1 } else { ws };

    // JSON na shape da API GGG (o que `link_item` espera): os mods do tooltip
    // entram como `explicitMods` (o parser não separa implicit/explicit; para o
    // delta o bucket não importa, só o texto → template → stat line).
    let item = serde_json::json!({
        "rarity": parsed.rarity.clone(),
        "name": parsed.name.clone(),
        "baseType": parsed.base_type.clone(),
        "typeLine": parsed.base_type.clone().unwrap_or_else(|| parsed.name.clone()),
        "ilvl": parsed.item_level.unwrap_or(0),
        "explicitMods": parsed.mods.iter().map(|m| serde_json::json!({ "description": m.text })).collect::<Vec<_>>(),
    });
    let lines_total = parsed.mods.len();
    let base_type = parsed.base_type.clone();

    let base = crate::calc::calculate(conn, game_db, game, name, ws)?;
    // Resumo global TEM de incluir a skill principal (DPS/DoT/poison), não só os
    // stats de personagem. `contribution_deltas` só emite stats de skill quando
    // recebe um grupo; a UI chama sem skill (None) → sem o fallback a main skill
    // o delta não tinha CombinedDPS/PoisonDPS/etc (o DoT da arma não aparecia).
    // Mesmo fallback do `node_power_compute`.
    let (sk_group, sk_name, sk_part) = match skill_group {
        Some(g) => (Some(g), skill_name.map(str::to_string), skill_part.map(str::to_string)),
        None => crate::calc::top_skill(&base)
            .map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p)),
    };
    let tv = tree_version_of(conn, game, name);
    let ix = GameIndex::load(game_db, game, tv)?;
    let lines = link_item(&ix, &item);
    let lines_matched = lines
        .iter()
        .filter(|l| l.stat_status.as_deref() != Some("unsupported"))
        .count();
    let mut added = crate::calc::Extra::default();
    for l in &lines {
        let vals = serde_json::to_string(&l.values).unwrap_or_else(|_| "[]".into());
        added.rows.push((
            "item".into(),
            "pricecheck".into(),
            l.kind.clone(),
            l.text.clone(),
            l.template.clone(),
            vals,
        ));
    }

    let new_is_mirror = parsed.name.contains("Kalandra")
        || parsed.mods.iter().any(|m| m.text.contains("Reflect") && m.text.contains("opposite"));
    let item_type_new: Option<String> = base_type.as_ref().and_then(|b| {
        game_db
            .query_row(
                "SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2",
                (game, b),
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
    });
    let all_slots = [
        "Ring", "Ring2", "Amulet", "Belt", "Helm", "BodyArmour", "Gloves", "Boots", "Offhand",
        "Weapon", "Weapon2",
    ];
    let targets: Vec<(Option<String>, Option<String>)> = if let Some(id) = replace_item_id {
        let slot = equipped_in_slots(conn, game, name, &all_slots)
            .into_iter()
            .find(|(i, _, _)| i == id)
            .map(|(_, s, _)| s);
        vec![(Some(id.to_string()), slot)]
    } else {
        let slots = candidate_slots(item_type_new.as_deref().unwrap_or(""));
        let new_is_weapon = slots.contains(&"Weapon");
        let eq = equipped_in_slots(conn, game, name, &slots);
        let eq: Vec<_> = eq
            .into_iter()
            .filter(|(_, _, base)| {
                if !new_is_weapon {
                    return true;
                }
                let it: Option<String> = game_db
                    .query_row(
                        "SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2",
                        (game, base),
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .ok()
                    .flatten();
                it.as_deref().map_or(true, is_weapon_type)
            })
            .collect();
        if eq.is_empty() {
            vec![(None, None)]
        } else {
            eq.into_iter().map(|(id, slot, _)| (Some(id), Some(slot))).collect()
        }
    };
    let rings = equipped_in_slots(conn, game, name, &["Ring", "Ring2"]);

    let mut options: Vec<SlotOption> = vec![];
    for (rid, slot) in targets {
        let mut added_target = added.clone();
        let mut mirror = false;
        let mut label_extra = String::new();
        if new_is_mirror {
            let opposite = match slot.as_deref() {
                Some("Ring") => rings.iter().find(|(_, s, _)| s == "Ring2"),
                Some("Ring2") => rings.iter().find(|(_, s, _)| s == "Ring"),
                _ => None,
            };
            match opposite {
                Some((opp_id, opp_slot, _)) => {
                    added_target = crate::calc::Extra::default();
                    for (kind, text, template, values) in item_lines(conn, game, name, opp_id) {
                        added_target.rows.push((
                            "item".into(),
                            "pricecheck".into(),
                            kind,
                            text,
                            template,
                            values,
                        ));
                    }
                    label_extra = format!(" (copia {})", slot_label(opp_slot));
                }
                None => mirror = true,
            }
        }
        added_target.item_slot = slot.clone();
        let exclude: Vec<(String, String)> =
            rid.iter().map(|id| ("item".to_string(), id.clone())).collect();
        let with = crate::calc::calculate_ex_added(conn, game_db, game, name, ws, &exclude, &added_target)?;
        let deltas = crate::calc::contribution_deltas(
            &with,
            &base,
            sk_group,
            sk_name.as_deref(),
            sk_part.as_deref(),
        );
        if !new_is_mirror {
            mirror = rid.as_ref().is_some_and(|id| {
                saved_item(conn, game, name, id).ok().is_some_and(|it| {
                    it["explicitMods"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .chain(it["implicitMods"].as_array().into_iter().flatten())
                        .filter_map(|m| m.as_str().or_else(|| m["description"].as_str()))
                        .any(|t| t.contains("Reflect") && t.contains("opposite"))
                })
            });
        }
        options.push(SlotOption {
            slot_label: format!(
                "{}{label_extra}",
                slot.as_deref().map(slot_label).unwrap_or("Empty slot")
            ),
            slot,
            replaced_item: rid,
            mirror,
            deltas,
        });
    }
    let score = |o: &SlotOption| {
        o.deltas
            .iter()
            .find(|d| d.stat == "CombinedDPS")
            .or_else(|| o.deltas.first())
            .map(|d| d.delta)
            .unwrap_or(0.0)
    };
    options.sort_by(|a, b| score(b).total_cmp(&score(a)));

    let default = options.first();
    Ok(ItemDelta {
        item_class: parsed.item_class.clone(),
        rarity: parsed.rarity.clone(),
        name: parsed.name.clone(),
        base_type: parsed.base_type.clone(),
        character: name.to_string(),
        compared_slot: default.and_then(|o| o.slot.clone()),
        replaced_item: default.and_then(|o| o.replaced_item.clone()),
        lines_matched,
        lines_total,
        deltas: default.map(|o| o.deltas.clone()).unwrap_or_default(),
        slots: options,
    })
}

/// Classifica um stat/linha de mod como **LOCAL à peça** (deve comparar-se
/// item-vs-item, como o tooltip do jogo) ou **GLOBAL** (deve comparar-se pelo
/// recálculo da build inteira). Superset correto do `is_local_defence(text)` que
/// a app-gpui tinha: além das defesas locais cobre o dano local de arma, a
/// velocidade/crit locais e a qualidade.
///
/// LOCAL (→ `true`): propriedades do próprio item (`property.*` = ar/ev/es,
/// pDPS/eDPS/DPS, aps, crit%, quality), defesas locais (flat `+X to Armour/…` e
/// `increased Armour/Evasion/Energy Shield/Ward`), e shaping local de arma
/// (`Adds # to # <elem> Damage` sem sufixo global, `increased Physical Damage`,
/// `increased Attack Speed`, `increased Critical Strike/Hit Chance`, quality).
///
/// GLOBAL (→ `false`): vida/mana/espírito, resistências, atributos, dano global,
/// crit-**multiplier**, dano adicionado "to Attacks/Spells", e sobretudo
/// **Damage-over-Time / ailments / poison** — tudo o que só o recálculo da
/// personagem (e da skill principal) sabe medir.
///
/// Heurística por texto (o dataset é só inglês). Nota: `increased Attack Speed`
/// e `increased Critical Strike Chance` são locais numa ARMA mas globais em
/// luvas/aljava/amuleto — sem o tipo da peça assumimos local (o resumo global
/// da build continua a ser a fonte autoritária). `game` reservado p/ divergências
/// de wording poe1/poe2.
pub fn is_local_stat(stat_id: &str, text: &str, game: &str) -> bool {
    let _ = game; // wording partilhado entre poe1/poe2 por agora
    // Propriedades do próprio item (o tooltip mostra-as já formadas).
    if stat_id.starts_with("property.") {
        return true;
    }
    let t = text.to_lowercase();
    // Propriedades de arma que o jogo mostra ("Physical Damage: 40-95",
    // "Attacks per Second: 1.60", "Critical Strike Chance: 6.5%"…) e a qualidade
    // são locais à peça (a UI mostra-as no bloco de DPS/base, não como mod).
    const WEP_PROP: [&str; 7] = [
        "physical damage:",
        "elemental damage:",
        "chaos damage:",
        "attacks per second",
        "critical strike chance:",
        "weapon range:",
        "quality:",
    ];
    if WEP_PROP.iter().any(|m| t.starts_with(m)) {
        return true;
    }
    // GLOBAL overrides: um texto "local-looking" com qualificador global é global.
    // "to Attacks"/"to Spells" (dano de anéis/amuletos), "Global" (crit multi),
    // "Damage over Time"/ailment, "with Hits".
    const GLOBAL_MARK: [&str; 6] = [
        " to attacks",
        " to spells",
        "global",
        "damage over time",
        "with hits",
        "to minions",
    ];
    if GLOBAL_MARK.iter().any(|m| t.contains(m)) {
        return false;
    }
    // Defesas locais: flat + increased (incl. bases combinadas "Armour and
    // Evasion", "Armour, Evasion and Energy Shield", "Evasion and Energy Shield").
    const LOCAL_DEF: [&str; 8] = [
        "to armour",
        "to evasion rating",
        "to maximum energy shield",
        "to ward",
        "increased armour",
        "increased evasion",
        "increased energy shield",
        "increased ward",
    ];
    if LOCAL_DEF.iter().any(|m| t.contains(m)) {
        return true;
    }
    // Dano local de arma: "Adds # to # <elem> Damage" (sufixos globais já saíram).
    if t.starts_with("adds ") && t.contains("damage") {
        return true;
    }
    // Shaping local de arma + qualidade.
    const LOCAL_WEP: [&str; 5] = [
        "increased physical damage",
        "increased attack speed",
        "increased critical strike chance",
        "increased critical hit chance",
        "increased quality",
    ];
    LOCAL_WEP.iter().any(|m| t.contains(m))
}

/// Melhor mapeamento possível de uma linha de mod GLOBAL → chave de stat da
/// personagem no recálculo (`CalcResult.stats`, espelhada em
/// `StatDelta.stat`). Só stats ADITIVOS de mapeamento inequívoco (vida/mana/
/// espírito/resistências/atributos): para dano/DoT não há stat único por linha,
/// logo devolve `None` e o resumo global trata disso.
pub fn line_char_stat(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    // Ordem: do mais específico (resistências) p/ o genérico.
    if t.contains("fire resistance") {
        return Some("FireResistTotal");
    }
    if t.contains("cold resistance") {
        return Some("ColdResistTotal");
    }
    if t.contains("lightning resistance") {
        return Some("LightningResistTotal");
    }
    if t.contains("chaos resistance") {
        return Some("ChaosResistTotal");
    }
    if t.contains("maximum life") {
        return Some("Life");
    }
    if t.contains("maximum mana") {
        return Some("Mana");
    }
    if t.contains("maximum spirit") || t.ends_with("to spirit") {
        return Some("Spirit");
    }
    if t.contains("to strength") {
        return Some("Str");
    }
    if t.contains("to dexterity") {
        return Some("Dex");
    }
    if t.contains("to intelligence") {
        return Some("Int");
    }
    None
}

/// Delta por LINHA do item copiado, p/ a UI desenhar o chip certo ao lado de
/// cada mod. Uma entrada por índice de `ParsedItem.mods`.
#[derive(Clone, Debug)]
pub struct LineDelta {
    /// Índice da linha em `ParsedItem.mods`.
    pub index: usize,
    /// Texto cru da linha (conveniência; = `parsed.mods[index].text`).
    pub text: String,
    /// `true` = stat local à peça (delta item-vs-item em `local_delta`);
    /// `false` = global (impacto medido pelo recálculo, em `char_delta`).
    pub local: bool,
    /// LOCAL: `(delta, pct)` item-vs-item (novo − equipado). `None` quando não
    /// há item equipado no slot, não há match de stat_id, ou o delta é 0.
    pub local_delta: Option<(f64, f64)>,
    /// GLOBAL: `StatDelta` a nível de PERSONAGEM que esta linha mexe (mapeado por
    /// `line_char_stat`). `None` p/ linhas de dano/DoT sem stat aditivo único —
    /// o impacto delas está no resumo global (`ItemLineReport.build.deltas`).
    pub char_delta: Option<crate::calc::StatDelta>,
    /// GLOBAL: `StatDelta` a nível da SKILL principal, quando a linha mapeia
    /// diretamente p/ um stat de skill. Atribuição por-linha de dano/DoT não é
    /// fiável, logo fica `None` e o resumo global cobre-a (ver doc do módulo).
    pub skill_delta: Option<crate::calc::StatDelta>,
}

/// Resultado completo p/ a UI do price-check: comparação local (item-vs-item),
/// resumo global (recálculo da build: personagem + skill principal, com DoT) e a
/// classificação+delta de cada linha de mod.
pub struct ItemLineReport {
    /// Snapshot do item equipado no slot (para as "sobras" e o delta local).
    pub local: Option<EquippedCompare>,
    /// Recálculo da build com o item trocado (impacto na personagem + skill
    /// principal; inclui DoT/poison). É o resumo autoritário.
    pub build: ItemDelta,
    /// Uma entrada por linha de mod do item copiado, já classificada.
    pub lines: Vec<LineDelta>,
}

/// API limpa p/ a camada de UI (app-gpui) consumir por linha. Junta o delta
/// LOCAL (`equipped_compare`) e o GLOBAL (`item_delta_from_parsed`, com a
/// correção do weapon set) e, por cada linha de `parsed.mods`, decide via
/// `is_local_stat` se mostra o delta item-vs-item ou o impacto global mapeado.
///
/// Uso na UI (substitui o par equipped_compare + item_delta_from_parsed + a
/// lógica `is_local_defence` por linha em main.rs):
/// ```ignore
/// let rep = core::gamedata::item_line_deltas(
///     &conn, &game_db, &game, &item, &name, 0, None, None, None, None)?;
/// for ld in &rep.lines {
///     if ld.local {
///         if let Some((d, pct)) = ld.local_delta { /* chip inline item-vs-item */ }
///     } else if let Some(sd) = &ld.char_delta {    /* chip inline global */ }
///     // senão: sem chip inline; o impacto está em rep.build.deltas (resumo)
/// }
/// // resumo global: rep.build.deltas (personagem + skill principal, com DoT)
/// // sobras vs equipado: rep.local
/// ```
#[allow(clippy::too_many_arguments)]
pub fn item_line_deltas(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    parsed: &crate::price_check::parser::ParsedItem,
    name: &str,
    ws: i64,
    replace_item_id: Option<&str>,
    skill_group: Option<i64>,
    skill_name: Option<&str>,
    skill_part: Option<&str>,
) -> Result<ItemLineReport, String> {
    let local = equipped_compare(conn, game_db, game, parsed, name);
    let build = item_delta_from_parsed(
        conn,
        game_db,
        game,
        parsed,
        name,
        ws,
        replace_item_id,
        skill_group,
        skill_name,
        skill_part,
    )?;
    let lines = parsed
        .mods
        .iter()
        .enumerate()
        .map(|(index, m)| {
            let is_local = is_local_stat(m.stat_id.as_deref().unwrap_or(""), &m.text, game);
            let mut local_delta = None;
            let mut char_delta = None;
            if is_local {
                // Delta LOCAL: novo − equipado (mesmo stat_id). pct = Inf quando o
                // equipado não tem o stat (não se mostra no chip).
                if let (Some(cmp), Some(sid), Some(nv)) = (&local, &m.stat_id, m.value) {
                    let old = cmp.get(sid).map(|s| s.value).unwrap_or(0.0);
                    let delta = nv - old;
                    if delta != 0.0 {
                        let pct = if old != 0.0 { delta / old * 100.0 } else { f64::INFINITY };
                        local_delta = Some((delta, pct));
                    }
                }
            } else if let Some(stat) = line_char_stat(&m.text) {
                // Delta GLOBAL mapeado: procura o stat no resumo do recálculo.
                char_delta = build.deltas.iter().find(|d| d.stat == stat).cloned();
            }
            LineDelta {
                index,
                text: m.text.clone(),
                local: is_local,
                local_delta,
                char_delta,
                skill_delta: None,
            }
        })
        .collect();
    Ok(ItemLineReport { local, build, lines })
}

/// Liga uma build já guardada às tabelas da Calculator (equivalente do
/// `src-tauri::gamedata::link_saved_character`, mas só com conexões — sem
/// AppHandle nem caches Tauri). `user_conn` = DB do utilizador (escreve as
/// `character_*`), `game_db` = BD de jogo (Admin ou pack). `source` = "admin"
/// ou "pack" (etiqueta guardada no link_status). Corre numa transação.
pub fn link_saved_character(
    user_conn: &mut Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    source: &str,
) -> Result<crate::account::character_link::LinkReport, String> {
    use crate::account::character_link::{link_character, GameIndex};

    let saved = crate::account::character::load_character(user_conn, game, name)?
        .ok_or_else(|| format!("build '{name}' not imported"))?;
    let ruthless = saved.data["ruthless"].as_bool().unwrap_or(false);
    let (version, _) = pick_version(game_db, game, ruthless)?;
    let ix = GameIndex::load(game_db, game, Some(version.clone()))?;
    let timeless = crate::timeless::compute(
        game_db,
        &crate::timeless::LutCache::default(),
        game,
        &version,
        &saved.data,
    )
    .ok();
    let tx = user_conn.transaction().map_err(|e| e.to_string())?;
    let report = link_character(&tx, &ix, game, &saved.data, timeless.as_ref(), source)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(report)
}

/// Um stat do item equipado p/ o delta LOCAL (item-vs-item): valor mostrado
/// no tooltip + texto cru (p/ mostrar nas "sobras" quando o item novo não tem
/// esse stat).
#[derive(Clone, Debug)]
pub struct EquippedStat {
    pub value: f64,
    pub text: String,
}

/// Snapshot do item equipado no slot que bate com `parsed`, p/ comparar
/// LOCALMENTE (como o tooltip do jogo: total do item novo − total do equipado),
/// NÃO recalculando a build — os increased% da personagem aplicam-se aos dois
/// items por igual, logo não entram no delta. Ver `item_delta_from_parsed` p/ a
/// versão a nível de personagem (DPS/max hit).
#[derive(Clone, Debug, Default)]
pub struct EquippedCompare {
    pub character: String,
    pub slot_label: String,
    pub replaced_item: Option<String>,
    pub quality: f64,
    /// stat_id -> (valor, texto). Ordem = propriedades (ar/ev/es) e depois mods,
    /// como aparecem no equipado (p/ as sobras saírem numa ordem estável).
    pub stats: Vec<(String, EquippedStat)>,
}

impl EquippedCompare {
    pub fn get(&self, stat_id: &str) -> Option<&EquippedStat> {
        self.stats.iter().find(|(id, _)| id == stat_id).map(|(_, s)| s)
    }
    fn push(&mut self, stat_id: String, value: f64, text: String) {
        if let Some((_, s)) = self.stats.iter_mut().find(|(id, _)| *id == stat_id) {
            s.value += value; // múltiplos mods do mesmo stat somam (ex. 2× resist)
        } else {
            self.stats.push((stat_id, EquippedStat { value, text }));
        }
    }
}

fn prop_value(p: &JsonValue) -> Option<f64> {
    let raw = p["values"][0][0].as_str()?;
    let cleaned: String = raw.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    cleaned.parse().ok()
}

/// Parseia um range "X-Y" (ex. "39-72" ou "17-26 (fire)") de um valor de
/// propriedade GGG (`values[0][0]`) em (min, max). O separador `-` só aparece
/// entre os dois números, logo `split_once` chega.
fn prop_range(p: &JsonValue) -> Option<(f64, f64)> {
    let raw = p["values"][0][0].as_str()?;
    // tira um eventual "(fire)" à direita e espaços.
    let core = raw.split('(').next().unwrap_or("").trim();
    let (a, b) = core.split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// pDPS/eDPS de um item copiado do jogo (clipboard). Os valores já incluem o
/// quality e os mods locais da arma (é o dano final mostrado no tooltip).
/// Retorna `None` se não houver attacks-per-second ou nenhum dano.
/// pDPS = média(physical) × aps; eDPS = média(soma dos elementais) × aps.
pub fn weapon_dps(parsed: &crate::price_check::parser::ParsedItem) -> Option<(f64, f64)> {
    let aps = parsed.attacks_per_second?;
    let pdps = parsed
        .physical_damage
        .map(|(lo, hi)| (lo + hi) / 2.0 * aps)
        .unwrap_or(0.0);
    let (elo, ehi): (f64, f64) = parsed
        .elemental_damage
        .iter()
        .fold((0.0, 0.0), |(a, b), (lo, hi)| (a + lo, b + hi));
    let edps = (elo + ehi) / 2.0 * aps;
    if pdps == 0.0 && edps == 0.0 {
        return None;
    }
    Some((pdps, edps))
}

/// Mapa `stat_id -> valor` do item equipado no slot candidato do `parsed`.
/// `None` quando não há personagem/equipado nesse slot. Usa os MESMOS matchers
/// (`stats_db`) que o parser do clipboard → os stat_ids batem entre os dois
/// lados, por isso o delta por linha é só `novo.value - equipado.value`.
pub fn equipped_compare(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    parsed: &crate::price_check::parser::ParsedItem,
    name: &str,
) -> Option<EquippedCompare> {
    use crate::price_check::stats_db::{match_mod_line, match_property_line};

    let item_type: Option<String> = parsed.base_type.as_ref().and_then(|b| {
        game_db
            .query_row(
                "SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2",
                (game, b),
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
    });
    let slots = candidate_slots(item_type.as_deref().unwrap_or(""));
    let eq = equipped_in_slots(conn, game, name, &slots);
    let (id, slot, _base) = eq.into_iter().next()?; // Stage A: 1º slot; picker depois
    let item = saved_item(conn, game, name, &id).ok()?;

    let mut out = EquippedCompare {
        character: name.to_string(),
        slot_label: slot_label(&slot).to_string(),
        replaced_item: item["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| item["typeLine"].as_str())
            .map(|s| s.to_string()),
        quality: 0.0,
        stats: vec![],
    };

    for p in item["properties"].as_array().into_iter().flatten() {
        let Some(val) = prop_value(p) else { continue };
        match p["name"].as_str() {
            Some("Armour") => out.push("property.ar".into(), val, format!("Armour: {val}")),
            Some("Evasion Rating") => out.push("property.ev".into(), val, format!("Evasion Rating: {val}")),
            Some("Energy Shield") => out.push("property.es".into(), val, format!("Energy Shield: {val}")),
            Some("Quality") => out.quality = val,
            _ => {}
        }
    }

    // DPS da arma equipada: pDPS/eDPS a partir das propriedades de dano. Os
    // valores do JSON GGG já incluem quality + mods locais (dano final), como
    // o clipboard. Somamos todos os elementais (ignoramos a cor em values[0][1]).
    {
        let props = item["properties"].as_array();
        let mut phys: Option<(f64, f64)> = None;
        let mut elem: (f64, f64) = (0.0, 0.0);
        let mut has_elem = false;
        let mut aps: Option<f64> = None;
        for p in props.into_iter().flatten() {
            match p["name"].as_str() {
                Some("Physical Damage") => phys = prop_range(p),
                Some("Elemental Damage") => {
                    // várias ocorrências possíveis (uma por elemento) OU uma só
                    // com vários values — tratamos cada entrada de `values`.
                    for v in p["values"].as_array().into_iter().flatten() {
                        if let Some(raw) = v[0].as_str() {
                            let core = raw.split('(').next().unwrap_or("").trim();
                            if let Some((a, b)) = core.split_once('-') {
                                if let (Ok(lo), Ok(hi)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                                    elem.0 += lo;
                                    elem.1 += hi;
                                    has_elem = true;
                                }
                            }
                        }
                    }
                }
                Some("Attacks per Second") => aps = prop_value(p),
                _ => {}
            }
        }
        if let Some(aps) = aps {
            let pdps = phys.map(|(lo, hi)| (lo + hi) / 2.0 * aps).unwrap_or(0.0);
            let edps = if has_elem { (elem.0 + elem.1) / 2.0 * aps } else { 0.0 };
            if phys.is_some() || has_elem {
                out.push("property.pdps".into(), pdps, format!("pDPS: {:.1}", pdps));
                out.push("property.edps".into(), edps, format!("eDPS: {:.1}", edps));
                out.push("property.dps".into(), pdps + edps, format!("DPS: {:.1}", pdps + edps));
            }
        }
    }

    for bucket in ["implicitMods", "explicitMods", "runeMods"] {
        for m in item[bucket].as_array().into_iter().flatten() {
            let Some(text) = m.as_str().or_else(|| m["description"].as_str()) else { continue };
            if let Some(ms) = match_mod_line(text, game, "").or_else(|| match_property_line(text)) {
                if let Some(v) = ms.value {
                    out.push(ms.stat_id, v, text.to_string());
                }
            }
        }
    }

    Some(out)
}

pub fn item_lines(conn: &Connection, game: &str, name: &str, item_id: &str) -> Vec<(String, String, String, String)> {
    conn.prepare_cached(
        r#"SELECT kind, text, template, "values" FROM character_mod_lines
           WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 AND active = 1
           ORDER BY line_index"#,
    )
    .and_then(|mut st| {
        st.query_map((game, name, item_id), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map(|rs| rs.flatten().collect())
    })
    .unwrap_or_default()
}

pub fn is_weapon_type(item_type: &str) -> bool {
    !matches!(item_type.to_lowercase().as_str(), "shield" | "buckler" | "focus" | "foci" | "quiver")
}

pub fn slot_label(inv: &str) -> &'static str {
    match inv {
        "Weapon" => "Arma esquerda",
        "Weapon2" => "Arma direita",
        "Offhand" => "Off-hand",
        "Ring" => "Anel 1",
        "Ring2" => "Anel 2",
        _ => "Slot",
    }
}

pub fn saved_item(conn: &Connection, game: &str, name: &str, item_id: &str) -> Result<JsonValue, String> {
    let data: String = conn
        .query_row("SELECT data FROM characters WHERE game = ?1 AND name = ?2", (game, name), |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let data: JsonValue = serde_json::from_str(&data).map_err(|e| e.to_string())?;
    ["equipment", "jewels", "wickerman"]
        .iter()
        .flat_map(|k| data[*k].as_array().into_iter().flatten())
        .find(|it| it["id"].as_str() == Some(item_id))
        .cloned()
        .ok_or_else(|| format!("item {item_id} not found"))
}

pub fn rune_lines_for(game_db: &Connection, game: &str, item: &JsonValue, rune: &str) -> Vec<(String, bool)> {
    let base = item["baseType"].as_str().or(item["typeLine"].as_str()).unwrap_or_default();
    for slot in rune_slots(game_db, game, base) {
        let lines: Vec<(String, bool)> = game_db
            .prepare_cached(
                "SELECT l.description, l.bonded FROM mod_runes m JOIN mod_rune_stat_lines l ON l.rune_id = m.id
                 WHERE m.game = ?1 AND m.rune_name = ?2 AND m.slot = ?3 ORDER BY l.line_index",
            )
            .and_then(|mut st| st.query_map((game, rune, &slot), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0))).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        if !lines.is_empty() {
            return lines;
        }
    }
    vec![]
}

/// Slots de `mod_runes` que se aplicam à base, do mais específico (o tipo do
/// item) ao genérico (armour / caster / weapon).
pub fn rune_slots(game_db: &Connection, game: &str, base: &str) -> Vec<String> {
    let item_type: String = game_db
        .query_row("SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2", (game, base), |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .unwrap_or_default()
        .to_lowercase();
    const ARMOUR: &[&str] = &["body armour", "helmet", "gloves", "boots", "shield", "buckler", "focus"];
    const CASTER: &[&str] = &["wand", "staff", "sceptre"];
    let mut slots = vec![item_type.clone()];
    if ARMOUR.contains(&item_type.as_str()) {
        slots.push("armour".into());
    } else if CASTER.contains(&item_type.as_str()) {
        slots.push("caster".into());
        slots.push("weapon".into());
    } else {
        slots.push("weapon".into());
    }
    slots
}

#[derive(Serialize)]
pub struct RuneLine {
    pub text: String,
    pub bonded: bool,
}

pub fn tree_version_of(conn: &Connection, game: &str, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2",
        (game, name),
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

pub fn node_stat_texts(game_db: &Connection, game: &str, node_id: i64, tv: Option<&str>) -> Vec<String> {
    game_db
        .prepare_cached(
            "SELECT s.text FROM passive_nodes n JOIN passive_node_stats s ON s.node_ref = n.id
             WHERE n.game = ?1 AND n.node_id = ?2 AND n.tree_version = COALESCE(?3, n.tree_version)
             ORDER BY s.line_index",
        )
        .and_then(|mut st| st.query_map((game, node_id, tv), |r| r.get::<_, String>(0)).map(|rs| rs.flatten().collect()))
        .unwrap_or_default()
}

pub static SCAN_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub const NODE_POWER_EVENT: &str = "node-power-scan";

#[derive(Serialize, Clone)]
pub struct ScanBatch {
    pub scan: u64,
    pub results: Vec<(Vec<i64>, Vec<crate::calc::StatDelta>)>,
    pub done: usize,
    pub total: usize,
    pub finished: bool,
}

pub type SkillRef = (Option<i64>, Option<String>, Option<String>);

pub fn node_power_compute(
    cache: &BaseCache,
    overrides: &NodeOverrideCache,
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    add: &[i64],
    remove: &[i64],
    skill: &SkillRef,
    ws: i64,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    use crate::account::character_link::{clean, numbers, template};
    if add.is_empty() && remove.is_empty() {
        return Ok(vec![]);
    }
    let base = base_calc(cache, conn, game_db, game, name, ws)?;
    let tv = tree_version_of(conn, game, name);
    // Remoção: exclude usa character_mod_lines (já com Timeless do link).
    // Adição: stats ORIGINAIS ignoravam Timeless — usar overrides merged.
    let ovr = if add.is_empty() {
        None
    } else {
        Some(character_node_overrides(overrides, conn, game_db, game, name)?)
    };
    let exclude: Vec<(String, String)> = remove.iter().map(|id| ("node".to_string(), id.to_string())).collect();
    let mut added = crate::calc::Extra::default();
    for &node_id in add {
        let mut original = node_stat_texts(game_db, game, node_id, tv.as_deref());
        // Nó de cluster jewel (id gerado, fora da árvore base).
        if original.is_empty() && node_id >= crate::cluster_jewels::CLUSTER_ID_BASE {
            original = crate::cluster_jewels::cluster_stats_for_character(conn, game_db, game, name)
                .get(&node_id)
                .cloned()
                .unwrap_or_default();
        }
        let Some(texts) = crate::tree_jewels::stats_for_power_add(
            ovr.as_deref().unwrap_or(&std::collections::HashMap::new()),
            &original,
            node_id,
        ) else {
            // PoE2 notable seed-dependent: sem delta mensurável.
            continue;
        };
        added.nodes.push(node_id);
        for raw in &texts {
            let text = clean(raw);
            if text.trim().is_empty() {
                continue;
            }
            let tpl = template(&text);
            let vals = serde_json::to_string(&numbers(&text)).unwrap_or_else(|_| "[]".into());
            added.rows.push(("node".into(), node_id.to_string(), "passive".into(), text, tpl, vals));
        }
    }
    // Só adds seed-dependent (filtrados) e sem removes → sem delta.
    if added.nodes.is_empty() && exclude.is_empty() {
        return Ok(vec![]);
    }
    let with = crate::calc::calculate_ex_added(conn, game_db, game, name, ws, &exclude, &added)?;
    let (g, n, p) = match skill.0 {
        Some(g) => (Some(g), skill.1.clone(), skill.2.clone()),
        None => crate::calc::top_skill(&base).map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p)),
    };
    Ok(crate::calc::contribution_deltas(&with, &base, g, n.as_deref(), p.as_deref()))
}

/// Faz parse do `owner_id` de uma runa/idol: `"<item_id>|<socket>"`.
/// Devolve `Err` se faltar `|` ou o socket não for número inteiro.
pub fn parse_rune_owner(owner_id: &str) -> Result<(&str, i64), String> {
    let (item_id, socket_str) = owner_id.split_once('|').ok_or("rune without item")?;
    let socket: i64 = socket_str.parse().map_err(|_| "invalid socket".to_string())?;
    Ok((item_id, socket))
}

/// Escolhe a skill de referência para medir a contribuição de uma fonte.
///
/// Prioridade:
/// (a) `skill_group` fornecido → usa-o diretamente.
/// (b) `owner_type == "support"` sem grupo → a skill que contém o support
///     (`base.skills[].supports[].id == owner_id`).
/// (c) Senão → `top_skill(&base)` (maior headline).
///
/// Devolve `(group, skill_name, skill_part)`.
pub fn reference_skill(
    base: &crate::calc::CalcResult,
    owner_type: &str,
    owner_id: &str,
    skill_group: Option<i64>,
    skill_name: Option<&str>,
    skill_part: Option<&str>,
) -> (Option<i64>, Option<String>, Option<String>) {
    if let Some(g) = skill_group {
        return (Some(g), skill_name.map(str::to_string), skill_part.map(str::to_string));
    }
    if owner_type == "support" {
        if let Some(found) = base
            .skills
            .iter()
            .find(|s| s.supports.iter().any(|x| x.id.as_deref() == Some(owner_id)))
        {
            return (Some(found.group), Some(found.name.clone()), found.part.clone());
        }
    }
    crate::calc::top_skill(base)
        .map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p))
}

/// Contribuição de uma fonte (item / support / runa) para a build: difere o
/// cálculo base do cálculo sem essa fonte e devolve os `StatDelta` ordenados
/// (maiores primeiro), prontos para o hover verde/vermelho.
///
/// Porta de `src-tauri::gamedata::source_contribution` sem `AppHandle`: recebe
/// as conexões (user DB + game DB) direto. Regras obrigatórias (idênticas ao
/// Tauri):
///   * runa/idol (`owner_type == "rune"`, `owner_id = "<item>|<socket>"`):
///     exclui TODAS as runas do item (`("runes", item_id)`) e volta a pôr as
///     das restantes runas desse item via `rune_lines_for` + clean/template/numbers.
///   * support sem grupo explícito (`skill_group == None`): mede-se na SUA
///     própria skill (a que a contém em `base.skills[].supports[].id`).
///   * sem pin: skill de referência = `top_skill(&base)` (maior headline).
#[allow(clippy::too_many_arguments)]
pub fn source_contribution(
    cache: &BaseCache,
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    owner_type: &str,
    owner_id: &str,
    skill_group: Option<i64>,
    skill_name: Option<&str>,
    skill_part: Option<&str>,
    weapon_set: i64,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    use crate::account::character_link::{clean, numbers, template};

    let base = base_calc(cache, conn, game_db, game, name, weapon_set)?;

    // Uma runa/idol agrega as runas do item: tira-se TODAS e voltam-se a pôr
    // as das OUTRAS runas desse item. Não simplificar.
    let mut added = crate::calc::Extra::default();
    let exclude = if owner_type == "rune" {
        let (item_id, socket) = parse_rune_owner(owner_id)?;
        let item = saved_item(conn, game, name, item_id)?;
        for r in item["socketedItems"].as_array().into_iter().flatten() {
            if r["socket"].as_i64() == Some(socket) {
                continue;
            }
            let rname = r["typeLine"].as_str().or(r["baseType"].as_str()).unwrap_or_default();
            for (text, bonded) in rune_lines_for(game_db, game, &item, rname) {
                let text = clean(&text);
                let tpl = template(&text);
                let vals =
                    serde_json::to_string(&numbers(&text)).unwrap_or_else(|_| "[]".into());
                added.rows.push((
                    "item".into(),
                    item_id.to_string(),
                    if bonded { "bonded" } else { "rune" }.into(),
                    text,
                    tpl,
                    vals,
                ));
            }
        }
        ("runes".to_string(), item_id.to_string())
    } else {
        (owner_type.to_string(), owner_id.to_string())
    };

    // Skill de referência — via fn pura (testável sem BD).
    let (g, n, p) = reference_skill(base.as_ref(), owner_type, owner_id, skill_group, skill_name, skill_part);

    let without = crate::calc::calculate_ex_added(
        conn,
        game_db,
        game,
        name,
        weapon_set,
        std::slice::from_ref(&exclude),
        &added,
    )?;
    Ok(crate::calc::contribution_deltas(
        &base,
        &without,
        g,
        n.as_deref(),
        p.as_deref(),
    ))
}

/// mod_id substrings that mark a trade hash's band as an off-ladder variant
/// (unique rolls, jewel-only bands, grafts, corrupted/essence/synthesis/fractured
/// crafts). These share a hash with the normal tiers but have bands that do not
/// belong to the standard crafting ladder, so we never pick them.
const TIER_JUNK_MOD_ID: [&str; 7] = [
    "Unique",
    "Jewel",
    "Graft",
    "Corrupted",
    "Essence",
    "Synthesis",
    "Fractured",
];

/// Roll band (min,max) of the TIER the given `roll` falls into, for a standard
/// (non-unique) mod identified by its trade `stat_id` (e.g. "explicit.stat_983749596").
/// `game` = "poe1"|"poe2". Returns None when not determinable (caller falls back
/// to the raw roll). `property.*` stat ids always return None.
pub fn tier_range_for_stat(
    game_db: &Connection,
    game: &str,
    stat_id: &str,
    roll: f64,
) -> Option<(f64, f64)> {
    // `property.*` pseudo-stats (quality, item level, ...) have no mod tiers.
    if stat_id.starts_with("property.") {
        return None;
    }
    // The trade hash is the numeric suffix: "explicit.stat_983749596" -> 983749596.
    let hash: i64 = stat_id.rsplit('_').next()?.parse().ok()?;

    // The stat_id prefix tells us which mod source family to look at. Anything
    // other than explicit/implicit (e.g. "pseudo.*") tries both.
    let (match_explicit, match_implicit) = match stat_id.split('.').next() {
        Some("explicit") => (true, false),
        Some("implicit") => (false, true),
        _ => (true, true),
    };

    // Pull every numeric band carrying this hash for the game, then filter in
    // Rust so the source/junk heuristics stay readable.
    let mut stmt = game_db
        .prepare(
            "SELECT m.mod_id, m.source, m.mod_group, msl.roll_min, msl.roll_max
             FROM mod_trade_hashes mth
             JOIN mods m ON m.id = mth.mod_id
             JOIN mod_stat_lines msl ON msl.mod_id = mth.mod_id AND msl.line_index = mth.line_index
             WHERE m.game = ?1 AND mth.hash = ?2
               AND msl.roll_min IS NOT NULL AND msl.roll_max IS NOT NULL",
        )
        .ok()?;
    let rows = stmt
        .query_map(rusqlite::params![game, hash], |r| {
            Ok((
                r.get::<_, String>(0)?,         // mod_id
                r.get::<_, String>(1)?,         // source
                r.get::<_, Option<String>>(2)?, // mod_group
                r.get::<_, f64>(3)?,            // roll_min
                r.get::<_, f64>(4)?,            // roll_max
            ))
        })
        .ok()?;

    struct Band {
        group: String,
        lo: f64,
        hi: f64,
    }
    let mut bands: Vec<Band> = Vec::new();
    for row in rows {
        let (mod_id, source, group, lo, hi) = row.ok()?;
        let source_ok = match source.as_str() {
            "Explicit" => match_explicit,
            "Implicit" => match_implicit,
            _ => false,
        };
        if !source_ok {
            continue;
        }
        if TIER_JUNK_MOD_ID.iter().any(|j| mod_id.contains(j)) {
            continue;
        }
        bands.push(Band {
            group: group.unwrap_or_default(),
            lo,
            hi,
        });
    }
    if bands.is_empty() {
        return None;
    }

    // Size of each mod_group's crafting ladder (how many normal tiers it has).
    // The standard tier ladder (e.g. "IncreasedLife" flat-life) is the largest
    // cluster; off-ladder item-specific mods (influence/belt/shield variants)
    // form much smaller clusters and lose.
    let mut cluster: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for b in &bands {
        *cluster.entry(b.group.as_str()).or_insert(0) += 1;
    }

    const EPS: f64 = 0.01;
    // Among bands that actually contain the roll, prefer: largest cluster
    // (standard ladder), then widest band, then lowest min (deterministic).
    bands
        .iter()
        .filter(|b| roll >= b.lo - EPS && roll <= b.hi + EPS)
        .max_by(|a, b| {
            let ca = cluster.get(a.group.as_str()).copied().unwrap_or(0);
            let cb = cluster.get(b.group.as_str()).copied().unwrap_or(0);
            ca.cmp(&cb)
                .then((a.hi - a.lo).partial_cmp(&(b.hi - b.lo)).unwrap_or(std::cmp::Ordering::Equal))
                .then(b.lo.partial_cmp(&a.lo).unwrap_or(std::cmp::Ordering::Equal))
        })
        .map(|b| (b.lo, b.hi))
}

#[cfg(test)]
mod tier_range_tests {
    use super::tier_range_for_stat;
    use rusqlite::Connection;

    // Opens the real game DB from TIER_TEST_DB; skips when unset so the suite
    // still runs in CI without the pack.
    //   TIER_TEST_DB=$(pwd)/../src-tauri/resources/gamedata.db cargo test --lib gamedata
    fn db() -> Option<Connection> {
        let path = std::env::var("TIER_TEST_DB").ok()?;
        Connection::open(path).ok()
    }

    #[test]
    fn percent_life_picks_standard_tier_not_graft() {
        let Some(conn) = db() else {
            eprintln!("TIER_TEST_DB unset; skipping");
            return;
        };
        // "#% increased maximum Life" with roll 8 must land on a real life tier,
        // not the narrow graft band (7-9) nor a unique band.
        let band = tier_range_for_stat(&conn, "poe1", "explicit.stat_983749596", 8.0)
            .expect("expected a tier band for %life roll 8");
        assert!(
            band.0 - 0.01 <= 8.0 && 8.0 <= band.1 + 0.01,
            "band {band:?} must contain roll 8"
        );
        // The standard MaximumLifeIncreasePercent ladder tops out at 15; a graft
        // band is 7-9 (width 2) while the chosen ladder band is wider.
        assert!(band.1 <= 15.0, "band {band:?} should be a normal life tier");
        assert!(band.1 - band.0 >= 2.0, "band {band:?} should be a real tier, not a point");
    }

    #[test]
    fn flat_life_picks_clean_tier() {
        let Some(conn) = db() else {
            eprintln!("TIER_TEST_DB unset; skipping");
            return;
        };
        // "# to maximum Life" roll 50 belongs to the clean IncreasedLife tier
        // 40-54, not a wide hybrid armour+life band (20-144).
        let band = tier_range_for_stat(&conn, "poe1", "explicit.stat_3299347043", 50.0)
            .expect("expected a tier band for flat life roll 50");
        assert_eq!(band, (40.0, 54.0), "flat life roll 50 should be IncreasedLife 40-54");
    }

    #[test]
    fn property_and_garbage_return_none() {
        let Some(conn) = db() else {
            eprintln!("TIER_TEST_DB unset; skipping");
            return;
        };
        assert_eq!(
            tier_range_for_stat(&conn, "poe1", "property.stat_983749596", 8.0),
            None,
            "property.* must return None"
        );
        // No underscore / unparseable suffix -> None.
        assert_eq!(
            tier_range_for_stat(&conn, "poe1", "explicit", 8.0),
            None
        );
        // Roll far outside any tier -> None.
        assert_eq!(
            tier_range_for_stat(&conn, "poe1", "explicit.stat_3299347043", 99999.0),
            None
        );
    }
}

#[cfg(test)]
mod weapon_dps_tests {
    use super::weapon_dps;
    use crate::price_check::parser::parse_item_text;

    #[test]
    fn computes_pdps_and_edps_from_clipboard() {
        let text = "Item Class: Bows\n\
Rarity: Rare\n\
Damnation Thirst\n\
Artillery Bow\n\
--------\n\
Physical Damage: 39-72\n\
Elemental Damage: 17-26 (fire), 7-13 (cold), 1-29 (lightning)\n\
Attacks per Second: 1.10\n";
        let parsed = parse_item_text(text, "poe2").unwrap();
        let (pdps, edps) = weapon_dps(&parsed).unwrap();
        // pDPS = (39+72)/2 * 1.10 = 55.5 * 1.10 = 61.05
        assert!((pdps - 61.05).abs() < 1e-6, "pdps={pdps}");
        // soma elementais: min 17+7+1=25, max 26+13+29=68 -> avg 46.5 * 1.10 = 51.15
        assert!((edps - 51.15).abs() < 1e-6, "edps={edps}");
    }

    #[test]
    fn none_without_aps() {
        let text = "Item Class: Bows\n\
Rarity: Rare\n\
X\n\
Bow\n\
--------\n\
Physical Damage: 10-20\n";
        let parsed = parse_item_text(text, "poe2").unwrap();
        assert!(weapon_dps(&parsed).is_none());
    }
}

#[cfg(test)]
mod classifier_tests {
    use super::{is_local_stat, line_char_stat};

    #[test]
    fn locals_are_local() {
        // Defesas locais (flat + %), incl. bases combinadas.
        for t in [
            "+139 to Armour",
            "+139 to Evasion Rating",
            "+42 to maximum Energy Shield",
            "58% increased Armour and Evasion",
            "20% increased Energy Shield",
        ] {
            assert!(is_local_stat("", t, "poe1"), "{t} devia ser LOCAL");
        }
        // Dano/shaping local de arma + qualidade.
        for t in [
            "Adds 60 to 140 Fire Damage",
            "Adds 10 to 20 Physical Damage",
            "35% increased Attack Speed",
            "180% increased Physical Damage",
            "+1.2% increased Critical Strike Chance",
            "Quality: +20%",
            "Physical Damage: 40-95",
            "Attacks per Second: 1.60",
            "Critical Strike Chance: 6.50%",
        ] {
            assert!(is_local_stat("", t, "poe1"), "{t} devia ser LOCAL");
        }
        // property.* é sempre local.
        assert!(is_local_stat("property.pdps", "pDPS: 500", "poe1"));
    }

    #[test]
    fn globals_are_global() {
        // Vida/mana/atributos/resistências/movimento = global.
        for t in [
            "+86 to maximum Life",
            "+60 to maximum Mana",
            "+40 to Strength",
            "+34% to Cold Resistance",
            "20% increased Movement Speed",
            "+25 to all Attributes",
        ] {
            assert!(!is_local_stat("", t, "poe1"), "{t} devia ser GLOBAL");
        }
        // DoT / ailments / dano global / crit-multi / dano a Attacks|Spells.
        for t in [
            "+40% to Damage over Time Multiplier",
            "+35% to Global Critical Strike Multiplier",
            "25% increased Damage over Time",
            "Adds 30 to 50 Fire Damage to Attacks",
            "Adds 10 to 20 Cold Damage to Spells",
            "40% increased Poison Duration",
        ] {
            assert!(!is_local_stat("", t, "poe1"), "{t} devia ser GLOBAL (DoT/global)");
        }
    }

    #[test]
    fn char_stat_mapping() {
        assert_eq!(line_char_stat("+86 to maximum Life"), Some("Life"));
        assert_eq!(line_char_stat("+60 to maximum Mana"), Some("Mana"));
        assert_eq!(line_char_stat("+40 to Strength"), Some("Str"));
        assert_eq!(line_char_stat("+30 to Dexterity"), Some("Dex"));
        assert_eq!(line_char_stat("+30 to Intelligence"), Some("Int"));
        assert_eq!(line_char_stat("+34% to Cold Resistance"), Some("ColdResistTotal"));
        assert_eq!(line_char_stat("+45% to Fire Resistance"), Some("FireResistTotal"));
        assert_eq!(line_char_stat("+12% to Chaos Resistance"), Some("ChaosResistTotal"));
        // Dano/DoT: sem stat aditivo único → None (o resumo global trata).
        assert_eq!(line_char_stat("+40% to Damage over Time Multiplier"), None);
        assert_eq!(line_char_stat("Adds 60 to 140 Fire Damage"), None);
    }
}

#[cfg(test)]
mod contrib_tests {
    use super::*;
    use crate::calc::{CalcResult, Stat};
    use std::collections::HashMap;

    fn stat(value: f64) -> Stat {
        Stat { value, breakdown: vec![] }
    }

    // ── helpers para construir CalcResult sintéticos ──────────────────────

    fn empty_result() -> CalcResult {
        CalcResult {
            game: "poe2".into(),
            character: "Test".into(),
            class: "Ranger".into(),
            base_class: None,
            ascendancy: None,
            level: 1,
            league: None,
            weapon_set: 1,
            linked_at: None,
            stats: HashMap::new(),
            weapons: vec![],
            skills: vec![],
            config: vec![],
            notes: vec![],
            flasks: vec![],
            charm_slots: None,
            ignored: vec![],
            inactive_bonded: vec![],
            lines_used: 0,
            auto_found: Default::default(),
            buffs: vec![],
            gem_bonuses: vec![],
        }
    }

    fn with_stats(mut r: CalcResult, entries: &[(&str, f64)]) -> CalcResult {
        for (k, v) in entries {
            r.stats.insert((*k).into(), stat(*v));
        }
        r
    }

    fn make_skill_out(group: i64, name: &str) -> crate::calc::skills::SkillOut {
        crate::calc::skills::SkillOut {
            group,
            name: name.into(),
            level: 1,
            quality: 0,
            source: None,
            kind: "spell".into(),
            types: vec![],
            icon: None,
            description: None,
            stat_lines: vec![],
            supports: vec![],
            hand: None,
            damage: vec![],
            stats: HashMap::new(),
            notes: vec![],
            part: None,
            parent: name.into(),
            wrong_set: false,
            weapon_set: None,
            bound_set: None,
        }
    }

    fn make_skill_with_dps(group: i64, name: &str, dps: f64) -> crate::calc::skills::SkillOut {
        let mut s = make_skill_out(group, name);
        s.stats.insert("CombinedDPS".into(), stat(dps));
        s
    }

    fn make_support_out(id: &str) -> crate::calc::skills::SupportOut {
        crate::calc::skills::SupportOut {
            name: id.into(),
            id: Some(id.into()),
            level: 1,
            level_bonus: vec![],
            applies: true,
            minion: false,
        }
    }

    // ── parse_rune_owner ─────────────────────────────────────────────────

    #[test]
    fn rune_parse_ok() {
        let (item, socket) = parse_rune_owner("abc123|2").unwrap();
        assert_eq!(item, "abc123");
        assert_eq!(socket, 2);
    }

    #[test]
    fn rune_parse_no_pipe() {
        assert!(parse_rune_owner("abc123").is_err());
    }

    #[test]
    fn rune_parse_bad_socket() {
        assert!(parse_rune_owner("abc123|notanumber").is_err());
    }

    #[test]
    fn rune_parse_zero_socket() {
        let (_, socket) = parse_rune_owner("item|0").unwrap();
        assert_eq!(socket, 0);
    }

    // ── reference_skill ──────────────────────────────────────────────────

    /// (a) skill_group fornecido → usa-o diretamente, ignora tudo o resto.
    #[test]
    fn ref_skill_explicit_group() {
        let base = empty_result();
        let (g, n, p) = reference_skill(
            &base,
            "item",
            "someitem",
            Some(42),
            Some("Fireball"),
            Some("part2"),
        );
        assert_eq!(g, Some(42));
        assert_eq!(n.as_deref(), Some("Fireball"));
        assert_eq!(p.as_deref(), Some("part2"));
    }

    /// (b) support sem grupo → encontra a skill que o contém.
    #[test]
    fn ref_skill_support_no_group_finds_containing_skill() {
        let mut base = empty_result();
        let mut skill = make_skill_out(7, "Lightning Arrow");
        skill.supports.push(make_support_out("supp_gem_id_xyz"));
        base.skills.push(skill);

        let (g, n, p) = reference_skill(
            &base,
            "support",
            "supp_gem_id_xyz",
            None,
            None,
            None,
        );
        assert_eq!(g, Some(7));
        assert_eq!(n.as_deref(), Some("Lightning Arrow"));
        assert!(p.is_none());
    }

    /// (b) support sem grupo mas o support não está em nenhuma skill → cai em top_skill.
    #[test]
    fn ref_skill_support_no_group_no_containing_skill_falls_back_to_top() {
        let mut base = empty_result();
        base.skills.push(make_skill_with_dps(3, "Galvanic Shards", 50_000.0));

        let (g, n, _) = reference_skill(
            &base,
            "support",
            "ghost_support_id",
            None,
            None,
            None,
        );
        assert_eq!(g, Some(3));
        assert_eq!(n.as_deref(), Some("Galvanic Shards"));
    }

    /// (c) item (não support) sem grupo → top_skill.
    #[test]
    fn ref_skill_item_no_group_uses_top_skill() {
        let mut base = empty_result();
        base.skills.push(make_skill_with_dps(1, "LowDPS", 1_000.0));
        base.skills.push(make_skill_with_dps(2, "HighDPS", 99_000.0));

        let (g, n, _) = reference_skill(&base, "item", "helm_id", None, None, None);
        assert_eq!(g, Some(2));
        assert_eq!(n.as_deref(), Some("HighDPS"));
    }

    /// (c) sem skills → group None.
    #[test]
    fn ref_skill_no_skills_returns_none() {
        let base = empty_result();
        let (g, n, p) = reference_skill(&base, "item", "x", None, None, None);
        assert!(g.is_none());
        assert!(n.is_none());
        assert!(p.is_none());
    }

    // ── contribution_deltas (puro, sem BD) ───────────────────────────────

    /// Ganho positivo → delta > 0.
    #[test]
    fn deltas_gain_positive() {
        let base = with_stats(empty_result(), &[("Life", 2000.0), ("Mana", 500.0)]);
        let without = with_stats(empty_result(), &[("Life", 1800.0), ("Mana", 500.0)]);
        let d = crate::calc::contribution_deltas(&base, &without, None, None, None);
        let life = d.iter().find(|x| x.stat == "Life").expect("Life delta");
        assert!(life.delta > 0.0, "delta deve ser positivo (ganho)");
        assert_eq!(life.base, 2000.0);
    }

    /// Perda → delta < 0.
    #[test]
    fn deltas_loss_negative() {
        let base = with_stats(empty_result(), &[("Armour", 1000.0)]);
        let without = with_stats(empty_result(), &[("Armour", 1500.0)]);
        let d = crate::calc::contribution_deltas(&base, &without, None, None, None);
        let arm = d.iter().find(|x| x.stat == "Armour").expect("Armour delta");
        assert!(arm.delta < 0.0, "delta deve ser negativo (perda)");
    }

    /// Stats sem diferença não aparecem no resultado.
    #[test]
    fn deltas_no_change_omitted() {
        let base = with_stats(empty_result(), &[("Life", 1000.0), ("Mana", 300.0)]);
        let without = with_stats(empty_result(), &[("Life", 800.0), ("Mana", 300.0)]);
        let d = crate::calc::contribution_deltas(&base, &without, None, None, None);
        assert!(
            d.iter().all(|x| x.stat != "Mana"),
            "Mana não mudou — não devia aparecer"
        );
    }

    /// Ordenação: maiores % primeiro.
    #[test]
    fn deltas_sorted_by_magnitude() {
        // Life perde 1000 (50%), Armour perde 100 (20%).
        let base = with_stats(empty_result(), &[("Life", 2000.0), ("Armour", 500.0)]);
        let without = with_stats(empty_result(), &[("Life", 1000.0), ("Armour", 400.0)]);
        let d = crate::calc::contribution_deltas(&base, &without, None, None, None);
        assert!(!d.is_empty());
        if d.len() >= 2 {
            assert!(d[0].pct.abs() >= d[1].pct.abs());
        }
    }

    /// Dedupe: skill stat e global homónimo → só aparece uma vez.
    #[test]
    fn deltas_dedupe() {
        let mut base = empty_result();
        let mut without = empty_result();
        base.stats.insert("CritChance".into(), stat(20.0));
        without.stats.insert("CritChance".into(), stat(10.0));
        let mut sk_base = make_skill_with_dps(1, "Skill", 1000.0);
        sk_base.stats.insert("CritChance".into(), stat(20.0));
        base.skills.push(sk_base);
        let mut sk_without = make_skill_with_dps(1, "Skill", 500.0);
        sk_without.stats.insert("CritChance".into(), stat(10.0));
        without.skills.push(sk_without);

        let d = crate::calc::contribution_deltas(&base, &without, Some(1), Some("Skill"), None);
        let crit_count = d.iter().filter(|x| x.stat == "CritChance").count();
        assert_eq!(crit_count, 1, "CritChance não deve aparecer duas vezes");
    }

    /// `pct` com base 0 → deve devolver 0 (sem divisão por zero / NaN).
    #[test]
    fn deltas_pct_zero_base() {
        // Stat só existe no without → base=0, pct deve ser 0 (não NaN/inf).
        let base2 = empty_result();
        let without2 = with_stats(empty_result(), &[("SomeNewStat", 50.0)]);
        let d = crate::calc::contribution_deltas(&base2, &without2, None, None, None);
        if let Some(entry) = d.iter().find(|x| x.stat == "SomeNewStat") {
            assert_eq!(entry.pct, 0.0, "pct com base 0 deve ser 0");
            assert!(!entry.pct.is_nan(), "pct não deve ser NaN");
        }
    }

    /// Skill de referência inexistente → só globais (nenhum resultado de skill).
    #[test]
    fn deltas_nonexistent_ref_skill_only_globals() {
        let base = with_stats(empty_result(), &[("Life", 2000.0)]);
        let without = with_stats(empty_result(), &[("Life", 1000.0)]);
        // Passa grupo que não existe em nenhum resultado.
        let d = crate::calc::contribution_deltas(&base, &without, Some(99), Some("GhostSkill"), None);
        // Life (global) deve aparecer mesmo sem a skill.
        assert!(d.iter().any(|x| x.stat == "Life"), "Life global deve aparecer");
        // Não deve haver stats de skill pois a skill não existe.
        assert!(!d.iter().any(|x| x.stat == "CombinedDPS"));
    }

    /// Nível de gem: uma linha por grupo do mod, com − sem, nunca por gem nem o
    /// nível inteiro (o stat `GemLevel` da skill só existe com bónus).
    #[test]
    fn deltas_gem_level_aggregated_per_group() {
        use crate::calc::GemBonus;
        let bonus = |key: &str, kws: &[&str], value: f64| GemBonus {
            key: key.into(),
            keywords: kws.iter().map(|k| k.to_string()).collect(),
            socketed: false,
            value,
        };
        let mut base = empty_result();
        let mut without = empty_result();
        // 3 gems chaos sobem 1 nível; 1 de suporte sobe 2; 1 não muda.
        for (i, n) in ["Hexblast", "Contagion", "Essence Drain"].iter().enumerate() {
            let mut b = make_skill_with_dps(i as i64 + 1, n, 1000.0);
            b.level = 21;
            b.stats.insert("GemLevel".into(), stat(21.0));
            let mut w = make_skill_with_dps(i as i64 + 1, n, 900.0);
            w.level = 20;
            base.skills.push(b);
            without.skills.push(w);
        }
        // O item: +1 chaos e +2 suportes; outra fonte (+1 todas) fica dos dois lados.
        base.gem_bonuses = vec![
            bonus("level", &["chaos", "skill"], 1.0),
            bonus("level", &["support"], 2.0),
            bonus("level", &[], 1.0),
        ];
        without.gem_bonuses = vec![bonus("level", &[], 1.0)];
        let d = crate::calc::contribution_deltas(&base, &without, Some(1), Some("Hexblast"), None);
        let gem: Vec<(&str, f64)> = d
            .iter()
            .filter(|x| x.stat.starts_with("Gem"))
            .map(|x| (x.stat.as_str(), x.delta))
            .collect();
        assert_eq!(gem.len(), 2, "uma linha por grupo, não por gem: {gem:?}");
        assert!(gem.contains(&("GemLevel:chaos,skill", 1.0)));
        assert!(gem.contains(&("GemLevel:support", 2.0)));
        assert!(!d.iter().any(|x| x.stat == "GemLevel"), "o stat cru (nível inteiro) não aparece");

        // Bónus que não muda nenhuma skill (ex. sem gems desse tipo) não aparece.
        let mut b2 = empty_result();
        let mut w2 = empty_result();
        b2.skills.push(make_skill_out(1, "Blink"));
        w2.skills.push(make_skill_out(1, "Blink"));
        b2.gem_bonuses = vec![bonus("level", &["minion"], 1.0)];
        let d = crate::calc::contribution_deltas(&b2, &w2, None, None, None);
        assert!(!d.iter().any(|x| x.stat.starts_with("Gem")));
    }

    /// Stats absolutos que só existem dum lado (a mecânica só existe com a
    /// fonte) não entram como «valor inteiro»; os aditivos continuam a entrar.
    #[test]
    fn deltas_absolute_stats_absent_on_one_side_skipped() {
        let base = with_stats(
            empty_result(),
            &[("IgniteDuration", 4.0), ("FireEffectiveDPSMod", 0.5), ("IgniteDPS", 300.0), ("BleedDuration", 5.0)],
        );
        let without = with_stats(empty_result(), &[("BleedDuration", 4.0)]);
        let d = crate::calc::contribution_deltas(&base, &without, None, None, None);
        assert!(!d.iter().any(|x| x.stat == "IgniteDuration"));
        assert!(!d.iter().any(|x| x.stat == "FireEffectiveDPSMod"));
        // Aditivo: sem a fonte é mesmo 0.
        assert!(d.iter().any(|x| x.stat == "IgniteDPS" && x.delta == 300.0));
        // Absoluto presente dos dois lados: a diferença.
        assert!(d.iter().any(|x| x.stat == "BleedDuration" && x.delta == 1.0));
    }
}

#[cfg(test)]
mod timeless_node_power_tests {
    use super::*;
    use rusqlite::Connection;
    use std::path::PathBuf;

    fn user_db() -> Option<Connection> {
        let home = std::env::var_os("HOME")?;
        let p = PathBuf::from(home).join(".local/share/com.exilepanel.app/exilepanel.db");
        Connection::open(p).ok()
    }

    fn game_db() -> Option<Connection> {
        let home = std::env::var_os("HOME")?;
        let p = PathBuf::from(home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db");
        Connection::open(p).ok()
    }

    /// ChillieBlock: EE (39085) sob Glorious Vanity → Corrupted Soul.
    /// Confirma que `character_node_overrides` / `stats_for_power_add` usam
    /// as linhas convertidas (≠ Elemental Equilibrium / Exposure).
    #[test]
    #[ignore = "precisa das DBs locais do utilizador + Admin"]
    fn chillieblock_ee_override_is_corrupted_soul() {
        let user = user_db().expect("user db");
        let game = game_db().expect("game/admin db");
        let cache = NodeOverrideCache::default();
        let ovr = character_node_overrides(&cache, &user, &game, "poe1", "ChillieBlock")
            .expect("overrides");
        let o = ovr
            .get(&39085)
            .expect("node 39085 deve ter override Timeless");
        assert!(
            o.name.to_lowercase().contains("corrupted")
                || o.stats.iter().any(|s| s.to_lowercase().contains("energy shield")),
            "override deve ser Corrupted Soul, got name={:?} stats={:?}",
            o.name,
            o.stats
        );
        assert!(
            !o.stats.iter().any(|s| s.to_lowercase().contains("exposure")),
            "não deve manter stats de Elemental Equilibrium: {:?}",
            o.stats
        );
        let original = node_stat_texts(&game, "poe1", 39085, None);
        assert!(
            original.iter().any(|s| s.to_lowercase().contains("exposure")
                || s.to_lowercase().contains("elemental")),
            "sanity: original EE tem Exposure/Elemental"
        );
        let for_add = crate::tree_jewels::stats_for_power_add(&ovr, &original, 39085)
            .expect("não é seed-dependent");
        assert_eq!(for_add, o.stats);
        assert_ne!(for_add, original);
    }

    #[test]
    fn pending_notable_skips_delta_rows() {
        let mut ovr = std::collections::HashMap::new();
        ovr.insert(
            42,
            crate::timeless::NodeOverride {
                name: "pending".into(),
                stats: vec!["x".into()],
                added: vec![],
                replaced: false,
                icon: None,
                kind: Some("pending_notable".into()),
            },
        );
        assert!(crate::tree_jewels::stats_for_power_add(&ovr, &["orig".into()], 42).is_none());
    }
}

#[cfg(test)]
mod candidate_slot_tests {
    use super::candidate_slots;

    #[test]
    fn only_compatible_slots() {
        assert_eq!(candidate_slots("Ring"), vec!["Ring", "Ring2"]);
        assert_eq!(candidate_slots("Boots"), vec!["Boots"]);
        assert_eq!(candidate_slots("Shield"), vec!["Offhand", "Weapon2"]);
        for w in ["Wand", "Bow", "One Hand Sword", "Two Handed Axe", "Thrusting One Hand Sword", "Claw", "Staff"] {
            assert_eq!(candidate_slots(w), vec!["Weapon", "Weapon2"], "{w}");
        }
        // Antes: tudo o que não era reconhecido caía em arma.
        for t in ["Jewel", "AbyssJewel", "Abyss Jewel", "Flask", "LifeFlask", "Charm", "Active Skill Gem", ""] {
            assert!(candidate_slots(t).is_empty(), "{t}");
        }
    }
}
