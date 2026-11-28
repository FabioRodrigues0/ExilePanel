//! Jewels na árvore: sockets, raio, aplicação de mods «in Radius»,
//! agregação de stats e ligação ao Timeless (precedência de overrides).
//!
//! Lógica pura / testável — a UI (`app-gpui/passive_tree`) só consome estes
//! tipos. Timeless seed→notable do PoE2 NÃO é reproduzível (ver `timeless.rs`);
//! aqui tratamos raio, keystone/small determinísticos e pools de notables.

use crate::account::character_link::{numbers, template};
use crate::timeless::{self, NodeOverride, TimelessResult};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashMap};

/// Jewel encaixada (ou socket vazio se `item` for None).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SocketJewel {
    /// Índice `x` no array `jewels[]` / chave em `jewel_data`.
    pub socket_index: i64,
    /// `node_id` do socket na árvore (`jewel_slots[x]`).
    pub node_id: i64,
    /// Raio em unidades da árvore (de `jewel_data` ou default do tipo).
    pub radius: Option<f64>,
    pub item: Option<JewelItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JewelItem {
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub icon: Option<String>,
    pub mods: Vec<String>,
}

/// Nó afectado por Timeless / raio (p/ hover e desenho).
#[derive(Clone, Debug, Serialize)]
pub struct ConqueredInfo {
    pub node_id: i64,
    pub jewel_name: String,
    pub conqueror: String,
    pub seed: i64,
    pub jewel_type: String,
    /// Override exacto (keystone/small/LUT/GGG/manual) ou None se pending.
    pub overlay: Option<NodeOverride>,
    /// Notable PoE2 sem seed→LUT: mostra pool no hover.
    pub pending_notable: bool,
    pub notable_pool: Vec<PoolEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PoolEntry {
    pub name: String,
    pub stats: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TreeJewelsState {
    pub sockets: Vec<SocketJewel>,
    pub conquered: HashMap<i64, ConqueredInfo>,
    pub timeless: TimelessResult,
    /// Mods «in Radius also grant …» aplicados (node → linhas acrescentadas).
    pub radius_grants: HashMap<i64, Vec<String>>,
    /// Mods de raio não aplicados automaticamente (listar no RESULTS / UI).
    pub radius_unhandled: Vec<String>,
}

/// Ponto mínimo p/ testes de raio (sem BD).
#[derive(Clone, Copy, Debug)]
pub struct NodePos {
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub kind: &'static str,
}

/// Nós com distância² ≤ radius² ao centro do socket.
pub fn nodes_in_radius(socket_x: f64, socket_y: f64, radius: f64, nodes: &[NodePos]) -> Vec<i64> {
    let r2 = radius * radius;
    nodes
        .iter()
        .filter(|n| {
            let dx = n.x - socket_x;
            let dy = n.y - socket_y;
            dx * dx + dy * dy <= r2
        })
        .map(|n| n.id)
        .collect()
}

/// Agrega linhas iguais somando os números (via `template` / `numbers`).
/// Ex.: `"+10 to Strength"` + `"+5 to Strength"` → `"+15 to Strength"`.
pub fn aggregate_stat_lines(lines: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut groups: BTreeMap<String, (Vec<f64>, String)> = BTreeMap::new();
    for line in lines {
        let t = template(&line);
        let nums = numbers(&line);
        match groups.get_mut(&t) {
            Some((vals, _)) if vals.len() == nums.len() => {
                for (a, b) in vals.iter_mut().zip(nums.iter()) {
                    *a += *b;
                }
            }
            Some(_) => {} // templates com # em contagens diferentes: ignora
            None => {
                groups.insert(t, (nums, line));
            }
        }
    }
    groups
        .into_iter()
        .map(|(tpl, (vals, sample))| {
            if vals.is_empty() || !tpl.contains('#') {
                return sample;
            }
            rebuild_from_template(&tpl, &vals).unwrap_or(sample)
        })
        .collect()
}

fn rebuild_from_template(tpl: &str, vals: &[f64]) -> Option<String> {
    let mut out = String::with_capacity(tpl.len() + 8);
    let mut vi = 0;
    let mut chars = tpl.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '#' {
            let v = *vals.get(vi)?;
            vi += 1;
            if v.fract().abs() < 1e-9 {
                out.push_str(&format!("{}", v as i64));
            } else {
                out.push_str(&format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_string());
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Pool de notables por facção (`kalguur` / `abyss` / …) a partir de `timeless_legion`.
pub fn notable_pools(
    conn: &Connection,
    game: &str,
) -> Result<HashMap<String, Vec<PoolEntry>>, String> {
    let mut out: HashMap<String, Vec<PoolEntry>> = HashMap::new();
    let mut stmt = conn
        .prepare(
            "SELECT legion_id, data FROM timeless_legion WHERE game = ?1 AND kind = 'node' AND legion_id LIKE '%_notable%'",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([game], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (id, data) = row.map_err(|e| e.to_string())?;
        let faction = if id.starts_with("kalguur") {
            "kalguur"
        } else if id.starts_with("abyss") {
            "abyss"
        } else if id.starts_with("vaal") {
            "vaal"
        } else if id.starts_with("karui") {
            "karui"
        } else if id.starts_with("maraketh") {
            "maraketh"
        } else if id.starts_with("templar") {
            "templar"
        } else if id.starts_with("eternal") {
            "eternal"
        } else {
            continue;
        };
        let v: JsonValue = serde_json::from_str(&data).unwrap_or(JsonValue::Null);
        let name = v
            .get("dn")
            .and_then(|x| x.as_str())
            .unwrap_or(&id)
            .to_string();
        let stats = match v.get("sd") {
            Some(JsonValue::Array(a)) => a
                .iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        out.entry(faction.into())
            .or_default()
            .push(PoolEntry { name, stats });
    }
    Ok(out)
}

/// Extrai sockets + jewels do JSON da personagem e `jewel_slots` da BD.
pub fn load_sockets(
    conn: &Connection,
    game: &str,
    version: &str,
    character: &JsonValue,
) -> Result<Vec<SocketJewel>, String> {
    let slots = jewel_slots(conn, game, version)?;
    let jewel_data = character
        .pointer("/passives/jewel_data")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let jewels = character
        .get("jewels")
        .and_then(|j| j.as_array())
        .cloned()
        .unwrap_or_default();

    let mut by_x: HashMap<i64, &JsonValue> = HashMap::new();
    for j in &jewels {
        if let Some(x) = j.get("x").and_then(|v| v.as_i64()) {
            by_x.insert(x, j);
        }
    }

    let mut out = Vec::with_capacity(slots.len());
    for (i, &node_id) in slots.iter().enumerate() {
        let xi = i as i64;
        let radius = jewel_data
            .get(xi.to_string())
            .and_then(|d| d.get("radius"))
            .and_then(|r| r.as_f64())
            .or_else(|| {
                // Sem jewel_data: se a jewel for timeless / radius jewel, 1800 default.
                by_x.get(&xi).and_then(|it| default_radius_for_item(it))
            });
        let item = by_x.get(&xi).map(|it| jewel_item_from_json(it));
        out.push(SocketJewel {
            socket_index: xi,
            node_id,
            radius,
            item,
        });
    }
    Ok(out)
}

fn default_radius_for_item(item: &JsonValue) -> Option<f64> {
    let mods = mod_texts(item);
    let joined = mods.join("\n").to_lowercase();
    if joined.contains("conquered") || joined.contains("in radius") || joined.contains("passive skills in radius")
    {
        Some(1800.0)
    } else {
        None
    }
}

fn jewel_item_from_json(it: &JsonValue) -> JewelItem {
    let name = it
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| it.get("typeLine").and_then(|v| v.as_str()))
        .unwrap_or("Jewel")
        .to_string();
    JewelItem {
        name,
        base_type: it
            .get("baseType")
            .or_else(|| it.get("typeLine"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        rarity: it
            .get("rarity")
            .and_then(|v| v.as_str())
            .unwrap_or("Normal")
            .to_string(),
        icon: it
            .get("icon")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        mods: mod_texts(it),
    }
}

fn mod_texts(item: &JsonValue) -> Vec<String> {
    ["explicitMods", "implicitMods", "enchantMods"]
        .iter()
        .flat_map(|k| {
            item.get(*k)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|m| {
            m.as_str().map(str::to_string).or_else(|| {
                m.get("description")
                    .and_then(|d| d.as_str())
                    .map(str::to_string)
            })
        })
        .flat_map(|m| m.split('\n').map(str::to_string).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn jewel_slots(conn: &Connection, game: &str, version: &str) -> Result<Vec<i64>, String> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT jewel_slots FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
            (game, version),
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let v: JsonValue = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(JsonValue::Null);
    Ok(json_i64_list(&v))
}

fn json_i64_list(v: &JsonValue) -> Vec<i64> {
    match v {
        JsonValue::Array(a) => a.iter().filter_map(|x| x.as_i64()).collect(),
        JsonValue::Object(o) => {
            let mut items: Vec<(i64, i64)> = o
                .iter()
                .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_i64()?)))
                .collect();
            items.sort_by_key(|(k, _)| *k);
            items.into_iter().map(|(_, v)| v).collect()
        }
        _ => Vec::new(),
    }
}

/// Aplica mods triviais «Passive Skills in Radius also grant …».
/// Devolve (grants por nó, mods não tratados).
pub fn apply_radius_also_grant(
    sockets: &[SocketJewel],
    nodes: &[NodePos],
) -> (HashMap<i64, Vec<String>>, Vec<String>) {
    let mut grants: HashMap<i64, Vec<String>> = HashMap::new();
    let mut unhandled = Vec::new();
    for sock in sockets {
        let (Some(item), Some(radius)) = (&sock.item, sock.radius) else {
            continue;
        };
        let sock_pos = nodes.iter().find(|n| n.id == sock.node_id);
        let Some(sp) = sock_pos else { continue };
        let in_r = nodes_in_radius(sp.x, sp.y, radius, nodes);
        for mod_line in &item.mods {
            let lower = mod_line.to_lowercase();
            if lower.contains("transformed") || lower.contains("are conquered") {
                unhandled.push(mod_line.clone());
                continue;
            }
            let grant = if let Some(rest) = strip_also_grant(mod_line, "Small Passive Skills in Radius also grant")
            {
                Some(("small", rest))
            } else if let Some(rest) =
                strip_also_grant(mod_line, "Notable Passive Skills in Radius also grant")
            {
                Some(("notable", rest))
            } else if let Some(rest) = strip_also_grant(mod_line, "Passive Skills in Radius also grant")
            {
                Some(("any", rest))
            } else if lower.contains("in radius")
                && (lower.contains("grant") || lower.contains("increased effect"))
            {
                unhandled.push(mod_line.clone());
                None
            } else {
                None
            };
            let Some((filter, text)) = grant else { continue };
            for id in &in_r {
                let kind = nodes.iter().find(|n| n.id == *id).map(|n| n.kind).unwrap_or("");
                let ok = match filter {
                    "small" => matches!(kind, "normal" | "attribute" | "Small"),
                    "notable" => matches!(kind, "notable" | "Notable"),
                    _ => !matches!(kind, "jewel_socket" | "mastery" | "class_start"),
                };
                if ok {
                    grants.entry(*id).or_default().push(text.clone());
                }
            }
        }
    }
    (grants, unhandled)
}

fn strip_also_grant<'a>(line: &'a str, prefix: &str) -> Option<String> {
    let t = line.trim();
    // Aceita "Prefix: rest" ou "Prefix rest"
    let lower = t.to_lowercase();
    let pl = prefix.to_lowercase();
    if !lower.starts_with(&pl) {
        return None;
    }
    let rest = t[prefix.len()..].trim().trim_start_matches(':').trim();
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

/// Precedência: GGG skill_overrides > user manual > timeless calculado.
pub fn merge_overrides(
    ggg: HashMap<i64, NodeOverride>,
    manual: HashMap<i64, NodeOverride>,
    calculated: HashMap<i64, NodeOverride>,
) -> HashMap<i64, NodeOverride> {
    let mut out = calculated;
    for (k, v) in manual {
        out.insert(k, v);
    }
    for (k, v) in ggg {
        out.insert(k, v);
    }
    out
}

/// Garante a tabela de overrides manuais na user DB.
pub fn ensure_user_overrides_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"CREATE TABLE IF NOT EXISTS timeless_user_overrides (
            game TEXT NOT NULL,
            jewel_type TEXT NOT NULL,
            seed INTEGER NOT NULL,
            socket INTEGER NOT NULL,
            node_id INTEGER NOT NULL,
            notable_name TEXT NOT NULL,
            stats_json TEXT NOT NULL DEFAULT '[]',
            icon TEXT,
            PRIMARY KEY (game, jewel_type, seed, socket, node_id)
        );"#,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Lê overrides manuais relevantes p/ as jewels encontradas.
pub fn load_user_overrides(
    user: &Connection,
    game: &str,
    jewels: &[timeless::TimelessJewel],
) -> Result<HashMap<i64, NodeOverride>, String> {
    ensure_user_overrides_table(user)?;
    let mut out = HashMap::new();
    let mut stmt = user
        .prepare(
            r#"SELECT node_id, notable_name, stats_json, icon
               FROM timeless_user_overrides
               WHERE game = ?1 AND jewel_type = ?2 AND seed = ?3 AND socket = ?4"#,
        )
        .map_err(|e| e.to_string())?;
    for j in jewels {
        let rows = stmt
            .query_map(
                rusqlite::params![game, j.jewel_type, j.seed, j.socket],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (node_id, name, stats_json, icon) = row.map_err(|e| e.to_string())?;
            let stats: Vec<String> = serde_json::from_str(&stats_json).unwrap_or_default();
            out.insert(
                node_id,
                NodeOverride {
                    name,
                    stats: stats.clone(),
                    added: vec![],
                    replaced: true,
                    icon,
                    kind: Some("user".into()),
                },
            );
        }
    }
    Ok(out)
}

/// Parse GGG `skill_overrides` → NodeOverride.
pub fn ggg_overrides(character: &JsonValue) -> HashMap<i64, NodeOverride> {
    let mut out = HashMap::new();
    let Some(o) = character.pointer("/passives/skill_overrides").and_then(|v| v.as_object()) else {
        return out;
    };
    for (node, v) in o {
        let Ok(node_id) = node.parse::<i64>() else { continue };
        let name = v
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let stats = v
            .get("stats")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect::<Vec<_>>();
        let icon = v.get("icon").and_then(|x| x.as_str()).map(str::to_string);
        out.insert(
            node_id,
            NodeOverride {
                name,
                stats,
                added: vec![],
                replaced: true,
                icon,
                kind: Some("ggg".into()),
            },
        );
    }
    out
}

/// Monta o estado completo p/ a árvore: sockets + timeless + grants de raio.
pub fn compute_tree_jewels(
    game_conn: &Connection,
    user_conn: Option<&Connection>,
    cache: &timeless::LutCache,
    game: &str,
    version: &str,
    character: &JsonValue,
    node_positions: &[NodePos],
) -> Result<TreeJewelsState, String> {
    let sockets = load_sockets(game_conn, game, version, character)?;
    let mut timeless_res = timeless::compute(game_conn, cache, game, version, character)?;

    // Pool de notables p/ nós pending (PoE2).
    let pools = notable_pools(game_conn, game).unwrap_or_default();

    let manual = if let Some(uc) = user_conn {
        load_user_overrides(uc, game, &timeless_res.jewels)?
    } else {
        HashMap::new()
    };
    let ggg = ggg_overrides(character);

    // Marca notables PoE2 sem override calculado como pending + pool.
    if game == "poe2" {
        mark_pending_notables(&mut timeless_res, &sockets, node_positions, &pools, &ggg, &manual);
    }

    let calculated = timeless_res.overrides.clone();
    timeless_res.overrides = merge_overrides(ggg.clone(), manual.clone(), calculated);

    let (radius_grants, radius_unhandled) = apply_radius_also_grant(&sockets, node_positions);

    let mut conquered = HashMap::new();
    for j in &timeless_res.jewels {
        let radius = j.radius.unwrap_or(1800.0);
        let Some(sp) = node_positions.iter().find(|n| n.id == j.socket) else {
            continue;
        };
        let affected = nodes_in_radius(sp.x, sp.y, radius, node_positions);
        let pool = pools
            .get(&j.jewel_type)
            .cloned()
            .or_else(|| pools.get(j.jewel_type.split_whitespace().next().unwrap_or("")).cloned())
            .unwrap_or_default();
        // Map jewel_type → pool key (kalguur / abyss)
        let pool = if pool.is_empty() {
            let key = if j.jewel_type.to_lowercase().contains("hate")
                || j.jewel_type.to_lowercase().contains("undying")
            {
                "abyss"
            } else if j.jewel_type.to_lowercase().contains("tragedy")
                || j.jewel_type.to_lowercase().contains("heroic")
            {
                "kalguur"
            } else {
                ""
            };
            pools.get(key).cloned().unwrap_or_default()
        } else {
            pool
        };

        for nid in affected {
            let overlay = timeless_res.overrides.get(&nid).cloned();
            let pending = overlay
                .as_ref()
                .map(|o| o.kind.as_deref() == Some("pending_notable"))
                .unwrap_or(false)
                || (overlay.is_none()
                    && node_positions
                        .iter()
                        .find(|n| n.id == nid)
                        .map(|n| n.kind == "notable")
                        .unwrap_or(false)
                    && game == "poe2");
            // Só marca se há override, pending, ou está no raio de timeless (keystone/small).
            if overlay.is_none() && !pending {
                // smalls/keystones sem mudança (ex. kalguur small PoE2) — não marcar
                let kind = node_positions
                    .iter()
                    .find(|n| n.id == nid)
                    .map(|n| n.kind)
                    .unwrap_or("");
                if kind != "keystone" && kind != "notable" {
                    continue;
                }
            }
            conquered.insert(
                nid,
                ConqueredInfo {
                    node_id: nid,
                    jewel_name: j.item_name.clone(),
                    conqueror: j.conqueror.clone(),
                    seed: j.seed,
                    jewel_type: j.jewel_type.clone(),
                    overlay,
                    pending_notable: pending,
                    notable_pool: if pending { pool.clone() } else { vec![] },
                },
            );
        }
    }

    // Inclui nós só no mapa de overrides (fora do loop de raio, ex. abyss path).
    for (&nid, o) in &timeless_res.overrides {
        conquered.entry(nid).or_insert_with(|| ConqueredInfo {
            node_id: nid,
            jewel_name: timeless_res
                .jewels
                .first()
                .map(|j| j.item_name.clone())
                .unwrap_or_default(),
            conqueror: timeless_res
                .jewels
                .first()
                .map(|j| j.conqueror.clone())
                .unwrap_or_default(),
            seed: timeless_res.jewels.first().map(|j| j.seed).unwrap_or(0),
            jewel_type: timeless_res
                .jewels
                .first()
                .map(|j| j.jewel_type.clone())
                .unwrap_or_default(),
            overlay: Some(o.clone()),
            pending_notable: o.kind.as_deref() == Some("pending_notable"),
            notable_pool: vec![],
        });
    }

    let _ = ggg; // used in merge
    let _ = manual;

    Ok(TreeJewelsState {
        sockets,
        conquered,
        timeless: timeless_res,
        radius_grants,
        radius_unhandled,
    })
}

fn mark_pending_notables(
    result: &mut TimelessResult,
    sockets: &[SocketJewel],
    nodes: &[NodePos],
    pools: &HashMap<String, Vec<PoolEntry>>,
    ggg: &HashMap<i64, NodeOverride>,
    manual: &HashMap<i64, NodeOverride>,
) {
    for j in &result.jewels {
        let radius = j.radius.unwrap_or(1800.0);
        let Some(sp) = nodes.iter().find(|n| n.id == j.socket) else {
            continue;
        };
        let pool_key = if j.jewel_type.to_lowercase().contains("hate")
            || matches!(j.jewel_type.as_str(), "abyss" | "Undying Hate")
        {
            "abyss"
        } else {
            "kalguur"
        };
        let pool = pools.get(pool_key).cloned().unwrap_or_default();
        let pool_lines: Vec<String> = pool.iter().map(|p| format!("• {}", p.name)).collect();
        for nid in nodes_in_radius(sp.x, sp.y, radius, nodes) {
            if ggg.contains_key(&nid) || manual.contains_key(&nid) || result.overrides.contains_key(&nid)
            {
                continue;
            }
            let Some(n) = nodes.iter().find(|n| n.id == nid) else {
                continue;
            };
            if n.kind != "notable" {
                continue;
            }
            result.overrides.insert(
                nid,
                NodeOverride {
                    name: "Conquistado — notable depende do seed (ver no jogo)".into(),
                    stats: vec![
                        "Conquistado — notable depende do seed (ver no jogo)".into(),
                    ],
                    added: pool_lines.clone(),
                    replaced: false,
                    icon: None,
                    kind: Some("pending_notable".into()),
                },
            );
        }
        let _ = sockets;
    }
}

/// Soma stats dos nós alocados (já com override) + mods das jewels encaixadas.
pub fn summarize_tree_stats(
    allocated_stats: impl IntoIterator<Item = String>,
    jewel_mods: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut all: Vec<String> = allocated_stats.into_iter().collect();
    all.extend(jewel_mods);
    aggregate_stat_lines(all)
}

/// Re-export do parse de conquista p/ testes externos.
pub fn parse_conquest_line(game: &str, line: &str) -> Option<(i64, String)> {
    timeless::parse_conquest_pub(game, line)
}

pub fn conqueror_of(game: &str, name: &str) -> Option<(&'static str, &'static str)> {
    timeless::conqueror_pub(game, name)
}

/// Undying Hate / Heroic Tragedy: aplica keystone + small (sem LUT).
/// Usado nos testes unitários com legion data mínima.
pub fn apply_poe2_abyss_small(is_attribute: bool, abyss_small_stats: &[String]) -> NodeOverride {
    if is_attribute {
        NodeOverride {
            name: "Strength".into(), // placeholder; caller keeps original name
            stats: vec!["+3 to Tribute".into()],
            added: vec!["+3 to Tribute".into()],
            replaced: false,
            icon: None,
            kind: Some("normal".into()),
        }
    } else {
        NodeOverride {
            name: "Tribute".into(),
            stats: abyss_small_stats.to_vec(),
            added: vec![],
            replaced: true,
            icon: None,
            kind: Some("normal".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_includes_border() {
        let nodes = [
            NodePos {
                id: 1,
                x: 0.0,
                y: 0.0,
                kind: "jewel_socket",
            },
            NodePos {
                id: 2,
                x: 3.0,
                y: 4.0, // dist 5
                kind: "notable",
            },
            NodePos {
                id: 3,
                x: 6.0,
                y: 0.0, // dist 6
                kind: "normal",
            },
        ];
        let hit = nodes_in_radius(0.0, 0.0, 5.0, &nodes);
        assert_eq!(hit, vec![1, 2]);
    }

    #[test]
    fn undying_hate_small_attribute_tribute() {
        let o = apply_poe2_abyss_small(true, &[]);
        assert_eq!(o.added, vec!["+3 to Tribute".to_string()]);
        assert!(!o.replaced);
    }

    #[test]
    fn undying_hate_small_non_attr_replaces() {
        let stats = vec!["+5 to maximum Life".into()];
        let o = apply_poe2_abyss_small(false, &stats);
        assert!(o.replaced);
        assert_eq!(o.stats, stats);
        assert_eq!(o.name, "Tribute");
    }

    #[test]
    fn override_precedence_ggg_over_manual_over_calc() {
        let mut ggg = HashMap::new();
        ggg.insert(
            1,
            NodeOverride {
                name: "ggg".into(),
                stats: vec!["g".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: Some("ggg".into()),
            },
        );
        let mut manual = HashMap::new();
        manual.insert(
            1,
            NodeOverride {
                name: "manual".into(),
                stats: vec!["m".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: Some("user".into()),
            },
        );
        manual.insert(
            2,
            NodeOverride {
                name: "manual2".into(),
                stats: vec!["m2".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: Some("user".into()),
            },
        );
        let mut calc = HashMap::new();
        calc.insert(
            1,
            NodeOverride {
                name: "calc".into(),
                stats: vec!["c".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: None,
            },
        );
        calc.insert(
            2,
            NodeOverride {
                name: "calc2".into(),
                stats: vec!["c2".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: None,
            },
        );
        calc.insert(
            3,
            NodeOverride {
                name: "calc3".into(),
                stats: vec!["c3".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: None,
            },
        );
        let m = merge_overrides(ggg, manual, calc);
        assert_eq!(m.get(&1).unwrap().name, "ggg");
        assert_eq!(m.get(&2).unwrap().name, "manual2");
        assert_eq!(m.get(&3).unwrap().name, "calc3");
    }

    #[test]
    fn parses_poe2_jewel_lines() {
        assert_eq!(
            parse_conquest_line(
                "poe2",
                "Remembrancing 1234 songworthy deeds by the line of Vorana"
            ),
            Some((1234, "vorana".into()))
        );
        assert_eq!(
            parse_conquest_line(
                "poe2",
                "Glorifying the defilement of 5678 souls in tribute to Amanamu"
            ),
            Some((5678, "amanamu".into()))
        );
        assert_eq!(conqueror_of("poe2", "amanamu"), Some(("abyss", "1")));
        assert_eq!(conqueror_of("poe2", "vorana"), Some(("kalguur", "1")));
    }

    #[test]
    fn aggregates_strength() {
        let lines = aggregate_stat_lines(vec![
            "+10 to Strength".into(),
            "+5 to Strength".into(),
            "14% increased Damage".into(),
            "6% increased Damage".into(),
        ]);
        assert!(lines.iter().any(|l| l.contains("15") && l.contains("Strength")));
        assert!(lines.iter().any(|l| l.contains("20") && l.contains("Damage")));
    }

    #[test]
    fn also_grant_smalls() {
        let nodes = [
            NodePos {
                id: 100,
                x: 0.0,
                y: 0.0,
                kind: "jewel_socket",
            },
            NodePos {
                id: 101,
                x: 10.0,
                y: 0.0,
                kind: "normal",
            },
            NodePos {
                id: 102,
                x: 10.0,
                y: 0.0,
                kind: "notable",
            },
        ];
        let sockets = vec![SocketJewel {
            socket_index: 0,
            node_id: 100,
            radius: Some(50.0),
            item: Some(JewelItem {
                name: "Test".into(),
                base_type: "Jewel".into(),
                rarity: "Magic".into(),
                icon: None,
                mods: vec![
                    "Small Passive Skills in Radius also grant +2 to Strength".into(),
                    "Notable Passive Skills in Radius are Transformed to Foo".into(),
                ],
            }),
        }];
        let (grants, unhandled) = apply_radius_also_grant(&sockets, &nodes);
        assert_eq!(
            grants.get(&101).cloned().unwrap_or_default(),
            vec!["+2 to Strength".to_string()]
        );
        assert!(!grants.contains_key(&102));
        assert_eq!(unhandled.len(), 1);
    }

    #[test]
    #[ignore = "requer LUT Militant Faith na BD (não vem no pacote offline)"]
    fn poe1_militant_faith_lut() {
        // Ver BRIEF: saltar se timeless_luts vazio.
    }
}
