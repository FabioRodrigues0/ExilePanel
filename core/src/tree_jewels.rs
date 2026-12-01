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
use std::collections::{BTreeMap, HashMap, HashSet};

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
    /// Nós alocáveis sem ligação (From Nothing / Controlled Metamorphosis).
    pub leap_nodes: HashSet<i64>,
    /// Anéis a desenhar (centro = keystone ou socket).
    pub leap_rings: Vec<LeapRing>,
}

/// Anel de leap p/ a UI (coordenadas da árvore).
#[derive(Clone, Debug, Serialize)]
pub struct LeapRing {
    pub center_id: i64,
    pub x: f64,
    pub y: f64,
    pub inner: f64,
    pub outer: f64,
    pub label: String,
    pub keystone_name: Option<String>,
}

/// Ponto mínimo p/ testes de raio (sem BD).
#[derive(Clone, Debug)]
pub struct NodePos {
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub kind: &'static str,
    /// Nome do nó (keystones p/ From Nothing); vazio se irrelevante.
    pub name: String,
}

impl NodePos {
    pub fn new(id: i64, x: f64, y: f64, kind: &'static str) -> Self {
        Self {
            id,
            x,
            y,
            kind,
            name: String::new(),
        }
    }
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

/// Annulus: `inner² < dist² ≤ outer²` (Controlled Metamorphosis rings).
pub fn nodes_in_annulus(
    cx: f64,
    cy: f64,
    inner: f64,
    outer: f64,
    nodes: &[NodePos],
) -> Vec<i64> {
    let i2 = inner * inner;
    let o2 = outer * outer;
    nodes
        .iter()
        .filter(|n| {
            let dx = n.x - cx;
            let dy = n.y - cy;
            let d2 = dx * dx + dy * dy;
            d2 > i2 && d2 <= o2
        })
        .map(|n| n.id)
        .collect()
}

/// Multiplicador PoB2 `PassiveTreeJewelDistanceMultiplier`.
pub const JEWEL_DISTANCE_MULT: f64 = 1.2;

/// Raios PoB2 `data.jewelRadii["0_1"]` (inner/outer **antes** do mult).
/// Índice 1-based como no Lua.
fn jewel_radius_raw(index_1based: usize) -> Option<(f64, f64)> {
    const TABLE: &[(f64, f64)] = &[
        (0.0, 1000.0),    // 1 Small
        (0.0, 1150.0),    // 2 Medium
        (0.0, 1300.0),    // 3 Large
        (0.0, 1500.0),    // 4 Very Large
        (650.0, 950.0),   // 5 Very Small Ring
        (800.0, 1100.0),  // 6 Small Ring
        (950.0, 1250.0),  // 7 Medium-Small Ring
        (1100.0, 1400.0), // 8 Medium Ring
        (1250.0, 1550.0), // 9 Medium-Large Ring
        (1400.0, 1700.0), // 10 Large Ring
        (1650.0, 1950.0), // 11 Very Large Ring
        (1800.0, 2100.0), // 12 Massive Ring
    ];
    TABLE.get(index_1based.wrapping_sub(1)).copied()
}

/// Resolve label «Small» / «Medium Ring» → (inner, outer) já com mult.
pub fn jewel_radius_by_label(label: &str) -> Option<(f64, f64)> {
    let l = label.trim().to_ascii_lowercase();
    let idx = match l.as_str() {
        "small" => 1usize,
        "medium" => 2,
        "large" => 3,
        "very large" => 4,
        "very small ring" => 5,
        "small ring" => 6,
        "medium-small ring" | "medium small ring" => 7,
        "medium ring" => 8,
        "medium-large ring" | "medium large ring" => 9,
        "large ring" => 10,
        "very large ring" => 11,
        "massive ring" => 12,
        _ => return None,
    };
    jewel_radius_raw(idx).map(|(i, o)| (i * JEWEL_DISTANCE_MULT, o * JEWEL_DISTANCE_MULT))
}

/// Tira markup PoE `[id|Nome]` → `Nome`; junta linhas.
pub fn normalize_jewel_mod_text(mods: &[String]) -> String {
    let joined = mods.join("\n");
    strip_poe_markup(&joined)
}

/// `[passive_keystone_resonance|Resonance]` → `Resonance`.
pub fn strip_poe_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '[' {
            let mut inner = String::new();
            for c2 in chars.by_ref() {
                if c2 == ']' {
                    break;
                }
                inner.push(c2);
            }
            if let Some((_, name)) = inner.split_once('|') {
                out.push_str(name.trim());
            } else {
                out.push_str(inner.trim());
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Efeito leap parseado dum conjunto de mods de jewel.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedLeap {
    /// From Nothing: nome do keystone (já sem markup).
    pub from_nothing_keystone: Option<String>,
    /// Controlled Metamorphosis / Intuitive Leap-like no socket.
    pub intuitive_leap: bool,
    /// «Medium Ring» / «Small» / …
    pub radius_label: Option<String>,
}

/// Parse das 3 variantes do brief (+ radius label).
///
/// Aceita PoE2 («Passives in Radius of X…») e PoE1 («Passive Skills in Radius of X…»),
/// ignora linhas sobrantes (ex. «Passage») e markup `[id|Nome]`.
pub fn parse_leap_mods(mods: &[String]) -> ParsedLeap {
    let text = normalize_jewel_mod_text(mods);
    let lower = text.to_ascii_lowercase();
    let mut out = ParsedLeap {
        from_nothing_keystone: None,
        intuitive_leap: false,
        radius_label: None,
    };

    // PoE1: "Passive Skills in Radius of X…" — tentar antes de "Passives…"
    // para não confundir com substring parcial.
    // PoE2: "Passives in Radius of X can be allocated without being connected…"
    // (às vezes partido em 2 linhas — `normalize` já juntou; linhas extra tipo
    // «Passage» ficam depois de «can be allocated» e são ignoradas).
    let rest = lower
        .split("passive skills in radius of ")
        .nth(1)
        .or_else(|| lower.split("passives in radius of ").nth(1));
    if let Some(rest) = rest {
        let name_part = rest
            .split(" can be allocated")
            .next()
            .unwrap_or("")
            .trim();
        // Recuperar casing do texto original.
        if !name_part.is_empty() {
            if let Some(idx) = lower.find(name_part) {
                let raw = text.get(idx..idx + name_part.len()).unwrap_or(name_part);
                out.from_nothing_keystone = Some(raw.trim().to_string());
            } else {
                out.from_nothing_keystone = Some(name_part.to_string());
            }
        }
    }

    if lower.contains("passives in radius can be allocated without being connected")
        || lower.contains("passive skills in radius can be allocated without being connected")
    {
        // Intuitive Leap / Controlled Metamorphosis — sem keystone nomeado.
        // Se já captámos From Nothing / Impossible Escape, não marcar como IL.
        if out.from_nothing_keystone.is_none() {
            out.intuitive_leap = true;
        }
    }

    for label in [
        "Very Small Ring",
        "Medium-Small Ring",
        "Medium-Large Ring",
        "Very Large Ring",
        "Massive Ring",
        "Small Ring",
        "Medium Ring",
        "Large Ring",
        "Very Large",
        "Large",
        "Medium",
        "Small",
    ] {
        let pat = format!("only affects passives in {}", label.to_ascii_lowercase());
        let pat2 = format!("affects passives in {}", label.to_ascii_lowercase());
        if lower.contains(&pat) || lower.contains(&pat2) {
            out.radius_label = Some(label.to_string());
            break;
        }
    }
    out
}

fn leap_eligible(kind: &str) -> bool {
    !matches!(
        kind,
        "class_start" | "ascendancy_start" | "jewel_socket" | "mastery" | "proxy" | "only_image"
    )
}

/// Calcula `leap_nodes` + anéis a partir dos sockets (socket tem de estar alocado).
/// `allocated` = pob_ids alocados (inclui sockets). `keystone_name` → id.
/// Índice nome→id de keystones com o nome atual E o original (antes de um
/// Timeless o converter). A Impossible Escape/From Nothing refere o keystone
/// original mesmo que um Glorious Vanity o tenha transformado.
pub fn keystone_index<'a>(
    nodes: impl IntoIterator<Item = (i64, &'a str, Option<&'a str>)>,
) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    for (id, name, original) in nodes {
        // O original tem prioridade (é o que as jewels referem).
        if let Some(o) = original {
            out.insert(o.to_string(), id);
        }
        out.entry(name.to_string()).or_insert(id);
    }
    out
}

pub fn compute_leap_state(
    sockets: &[SocketJewel],
    nodes: &[NodePos],
    allocated: &HashSet<i64>,
    keystones_by_name: &HashMap<String, i64>,
) -> (HashSet<i64>, Vec<LeapRing>) {
    let by_id: HashMap<i64, &NodePos> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut leap = HashSet::new();
    let mut rings = Vec::new();

    for sock in sockets {
        if !allocated.contains(&sock.node_id) {
            continue;
        }
        let Some(item) = &sock.item else {
            continue;
        };
        let parsed = parse_leap_mods(&item.mods);
        if parsed.from_nothing_keystone.is_none() && !parsed.intuitive_leap {
            continue;
        }

        // Raio:
        // 1) label do mod (Controlled Metamorphosis) → tabela PoB2 + mult 1.2
        // 2) `jewel_data[x].radius` da GGG (PoE1 Impossible Escape = 960; sem mult)
        // 3) From Nothing PoE2 sem radius → Small × 1.2
        // NÃO aplicar o mult 1.2 do PoE2 sobre o radius GGG do PoE1.
        let (inner, outer) = parsed
            .radius_label
            .as_deref()
            .and_then(jewel_radius_by_label)
            .or_else(|| sock.radius.map(|r| (0.0, r)))
            .or_else(|| {
                // From Nothing Diamond default = Small (PoB2 Generated.lua).
                if parsed.from_nothing_keystone.is_some() {
                    jewel_radius_by_label("Small")
                } else {
                    None
                }
            })
            .unwrap_or((0.0, 1800.0));

        if let Some(ks_name) = &parsed.from_nothing_keystone {
            // Raio à volta do KEYSTONE, não do socket.
            let ks_id = keystones_by_name
                .get(ks_name)
                .copied()
                .or_else(|| {
                    // match case-insensitive
                    let lower = ks_name.to_ascii_lowercase();
                    keystones_by_name
                        .iter()
                        .find(|(n, _)| n.to_ascii_lowercase() == lower)
                        .map(|(_, id)| *id)
                });
            let Some(ks_id) = ks_id else {
                continue;
            };
            let Some(kp) = by_id.get(&ks_id) else {
                continue;
            };
            let hit = if inner > 0.0 {
                nodes_in_annulus(kp.x, kp.y, inner, outer, nodes)
            } else {
                nodes_in_radius(kp.x, kp.y, outer, nodes)
            };
            for nid in hit {
                if nid == ks_id || nid == sock.node_id {
                    continue;
                }
                if by_id.get(&nid).is_some_and(|n| leap_eligible(n.kind)) {
                    leap.insert(nid);
                }
            }
            rings.push(LeapRing {
                center_id: ks_id,
                x: kp.x,
                y: kp.y,
                inner,
                outer,
                label: "From Nothing".into(),
                keystone_name: Some(ks_name.clone()),
            });
        } else if parsed.intuitive_leap {
            let Some(sp) = by_id.get(&sock.node_id) else {
                continue;
            };
            let hit = if inner > 0.0 {
                nodes_in_annulus(sp.x, sp.y, inner, outer, nodes)
            } else {
                nodes_in_radius(sp.x, sp.y, outer, nodes)
            };
            for nid in hit {
                if nid == sock.node_id {
                    continue;
                }
                if by_id.get(&nid).is_some_and(|n| leap_eligible(n.kind)) {
                    leap.insert(nid);
                }
            }
            rings.push(LeapRing {
                center_id: sock.node_id,
                x: sp.x,
                y: sp.y,
                inner,
                outer,
                label: item.name.clone(),
                keystone_name: None,
            });
        }
    }
    (leap, rings)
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
            if lower.contains("are conquered") {
                continue;
            }
            // «Transformed…» / condicionais: aplicados por `radius_transform`
            // (via `timeless::compute`); só os que ele não percebe ficam aqui.
            if !crate::radius_transform::parse_radius_mods(std::slice::from_ref(mod_line))
                .rules
                .is_empty()
            {
                continue;
            }
            if lower.contains("transformed") {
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

    let (radius_grants, mut radius_unhandled) = apply_radius_also_grant(&sockets, node_positions);
    for j in &timeless_res.radius_jewels {
        for u in &j.unhandled {
            if !radius_unhandled.contains(u) {
                radius_unhandled.push(u.clone());
            }
        }
    }

    // Leap: só sockets presentes em hashes/hashes_ex (alocados).
    let allocated: HashSet<i64> = character
        .pointer("/passives/hashes")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_i64())
        .chain(
            character
                .pointer("/passives/hashes_ex")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_i64()),
        )
        .collect();
    let keystones_by_name: HashMap<String, i64> = node_positions
        .iter()
        .filter(|n| n.kind == "keystone" && !n.name.is_empty())
        .map(|n| (n.name.clone(), n.id))
        .collect();
    let (leap_nodes, leap_rings) =
        compute_leap_state(&sockets, node_positions, &allocated, &keystones_by_name);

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

    // Nós transformados por mods de raio «Transformed…» (`radius_transform`).
    // Se o nó também foi conquistado por Timeless, junta o nome da jewel.
    let mut radius_ids: Vec<(&i64, &String)> = timeless_res.radius_nodes.iter().collect();
    radius_ids.sort();
    for (&nid, jewel) in radius_ids {
        let overlay = timeless_res.overrides.get(&nid).cloned();
        match conquered.get_mut(&nid) {
            Some(c) => {
                if !c.jewel_name.split(" + ").any(|n| n == jewel) {
                    c.jewel_name = format!("{} + {jewel}", c.jewel_name);
                }
                c.overlay = overlay;
            }
            None => {
                conquered.insert(
                    nid,
                    ConqueredInfo {
                        node_id: nid,
                        jewel_name: jewel.clone(),
                        conqueror: String::new(),
                        seed: 0,
                        jewel_type: "radius".into(),
                        overlay,
                        pending_notable: false,
                        notable_pool: vec![],
                    },
                );
            }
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
        leap_nodes,
        leap_rings,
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
            // Override só de raio («Transformed…» sobre stats originais) não
            // conta: o notable continua a depender do seed.
            let calc_override = result
                .overrides
                .get(&nid)
                .is_some_and(|o| o.kind.as_deref() != Some("radius"));
            if ggg.contains_key(&nid) || manual.contains_key(&nid) || calc_override {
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
                    name: "Conquered — notable depends on the seed (check in game)".into(),
                    stats: vec![
                        "Conquered — notable depends on the seed (check in game)".into(),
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

fn kind_static(s: &str) -> &'static str {
    match s {
        "notable" => "notable",
        "keystone" => "keystone",
        "jewel_socket" => "jewel_socket",
        "mastery" => "mastery",
        "attribute" => "attribute",
        "class_start" => "class_start",
        "ascendancy_start" => "ascendancy_start",
        "proxy" => "proxy",
        "only_image" => "only_image",
        _ => "normal",
    }
}

/// Posições + tipo dos nós (p/ marcar pending PoE2 sem PassiveTree na UI).
pub fn load_node_positions(
    game_conn: &Connection,
    game: &str,
    version: &str,
) -> Result<Vec<NodePos>, String> {
    let mut stmt = game_conn
        .prepare(
            r#"SELECT n.node_id, l.x, l.y, COALESCE(n.node_type, ''), COALESCE(n.name, '')
               FROM passive_nodes n
               JOIN tree_layout_nodes l
                 ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
               WHERE n.game = ?1 AND n.tree_version = ?2"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map((game, version), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (id, x, y, kind, name) = row.map_err(|e| e.to_string())?;
        out.push(NodePos {
            id,
            x,
            y,
            kind: kind_static(&kind),
            name,
        });
    }
    Ok(out)
}

/// Overrides merged (GGG `skill_overrides` > user manual > Timeless calculado),
/// com notables PoE2 seed-dependent marcados `pending_notable`.
/// Usado pelo node power/delta para nós **não alocados** (os alocados já
/// entram via `character_mod_lines` do link).
pub fn merged_overrides_for_character(
    game_conn: &Connection,
    user_conn: &Connection,
    cache: &timeless::LutCache,
    game: &str,
    version: &str,
    character: &JsonValue,
) -> Result<HashMap<i64, NodeOverride>, String> {
    let mut timeless_res = timeless::compute(game_conn, cache, game, version, character)?;
    let manual = load_user_overrides(user_conn, game, &timeless_res.jewels)?;
    let ggg = ggg_overrides(character);
    if game == "poe2" {
        let positions = load_node_positions(game_conn, game, version)?;
        let sockets = load_sockets(game_conn, game, version, character)?;
        let pools = notable_pools(game_conn, game).unwrap_or_default();
        mark_pending_notables(
            &mut timeless_res,
            &sockets,
            &positions,
            &pools,
            &ggg,
            &manual,
        );
    }
    Ok(merge_overrides(ggg, manual, timeless_res.overrides))
}

/// Stats a usar ao **adicionar** um nó no delta. `None` = depende do seed
/// (PoE2 notable sem override) → sem delta.
pub fn stats_for_power_add(
    overrides: &HashMap<i64, NodeOverride>,
    original: &[String],
    node_id: i64,
) -> Option<Vec<String>> {
    match overrides.get(&node_id) {
        Some(o) if o.kind.as_deref() == Some("pending_notable") => None,
        Some(o) => Some(o.stats.clone()),
        None => Some(original.to_vec()),
    }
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
    use rusqlite::Connection;
    use std::path::PathBuf;

    #[test]
    fn radius_includes_border() {
        let nodes = [
            NodePos {
                id: 1,
                x: 0.0,
                y: 0.0,
                kind: "jewel_socket",
                            name: String::new(),
            },
            NodePos {
                id: 2,
                x: 3.0,
                y: 4.0, // dist 5
                kind: "notable",
                            name: String::new(),
            },
            NodePos {
                id: 3,
                x: 6.0,
                y: 0.0, // dist 6
                kind: "normal",
                            name: String::new(),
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
    fn stats_for_power_add_precedence_and_seed_dependent() {
        let mut ovr = HashMap::new();
        ovr.insert(
            1,
            NodeOverride {
                name: "Corrupted Soul".into(),
                stats: vec!["Gain 15% of Maximum Life as Extra Maximum Energy Shield".into()],
                added: vec![],
                replaced: true,
                icon: None,
                kind: Some("keystone".into()),
            },
        );
        ovr.insert(
            2,
            NodeOverride {
                name: "pending".into(),
                stats: vec!["depends".into()],
                added: vec![],
                replaced: false,
                icon: None,
                kind: Some("pending_notable".into()),
            },
        );
        let original = vec!["Elemental Equilibrium".into()];
        let got = stats_for_power_add(&ovr, &original, 1).unwrap();
        assert!(got[0].contains("Energy Shield"));
        assert!(stats_for_power_add(&ovr, &original, 2).is_none());
        assert_eq!(
            stats_for_power_add(&ovr, &original, 99).unwrap(),
            original
        );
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
                            name: String::new(),
            },
            NodePos {
                id: 101,
                x: 10.0,
                y: 0.0,
                kind: "normal",
                            name: String::new(),
            },
            NodePos {
                id: 102,
                x: 10.0,
                y: 0.0,
                kind: "notable",
                            name: String::new(),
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

    #[test]
    fn parse_from_nothing_plain() {
        let mods = vec![
            "Passives in Radius of Elemental Equilibrium can be Allocated without being connected to your tree"
                .into(),
        ];
        let p = parse_leap_mods(&mods);
        assert_eq!(
            p.from_nothing_keystone.as_deref(),
            Some("Elemental Equilibrium")
        );
        assert!(!p.intuitive_leap);
    }

    #[test]
    fn parse_from_nothing_markup_split() {
        let mods = vec![
            "Passives in Radius of [passive_keystone_resonance|Resonance] can be Allocated".into(),
            "without being connected to your tree".into(),
        ];
        let p = parse_leap_mods(&mods);
        assert_eq!(p.from_nothing_keystone.as_deref(), Some("Resonance"));
    }

    #[test]
    fn parse_controlled_metamorphosis() {
        let mods = vec![
            "Only affects Passives in Medium Ring".into(),
            "Passives in Radius can be Allocated without being connected to your tree".into(),
        ];
        let p = parse_leap_mods(&mods);
        assert!(p.intuitive_leap);
        assert_eq!(p.radius_label.as_deref(), Some("Medium Ring"));
        assert!(p.from_nothing_keystone.is_none());
        let (inner, outer) = jewel_radius_by_label("Medium Ring").unwrap();
        assert!(inner > 0.0 && outer > inner);
    }

    #[test]
    fn leap_from_nothing_around_keystone() {
        // socket(0,0) alocado + keystone EE em (100,0); nó no raio Small do KS.
        let (inner, outer) = jewel_radius_by_label("Small").unwrap();
        assert_eq!(inner, 0.0);
        let nodes = [
            NodePos::new(1, 0.0, 0.0, "jewel_socket"),
            NodePos {
                id: 2,
                x: 100.0,
                y: 0.0,
                kind: "keystone",
                name: "Elemental Equilibrium".into(),
            },
            NodePos::new(3, 100.0 + outer * 0.5, 0.0, "notable"), // dentro
            NodePos::new(4, 100.0 + outer + 50.0, 0.0, "notable"), // fora
        ];
        let socks = vec![SocketJewel {
            socket_index: 0,
            node_id: 1,
            radius: Some(outer),
            item: Some(JewelItem {
                name: "From Nothing".into(),
                base_type: "Diamond".into(),
                rarity: "Unique".into(),
                icon: None,
                mods: vec![
                    "Passives in Radius of Elemental Equilibrium can be Allocated without being connected to your tree".into(),
                ],
            }),
        }];
        let alloc: HashSet<i64> = [1].into_iter().collect();
        let ks: HashMap<String, i64> = [("Elemental Equilibrium".into(), 2)].into();
        let (leap, rings) = compute_leap_state(&socks, &nodes, &alloc, &ks);
        assert!(leap.contains(&3), "in-radius should leap");
        assert!(!leap.contains(&4), "out of radius needs path");
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].center_id, 2);
        assert_eq!(rings[0].label, "From Nothing");
    }

    #[test]
    fn leap_controlled_metamorphosis_ring() {
        let (inner, outer) = jewel_radius_by_label("Medium Ring").unwrap();
        let mid = (inner + outer) * 0.5;
        let nodes = [
            NodePos::new(10, 0.0, 0.0, "jewel_socket"),
            NodePos::new(11, mid, 0.0, "notable"),          // no anel
            NodePos::new(12, inner * 0.5, 0.0, "notable"), // buraco interior
            NodePos::new(13, outer + 100.0, 0.0, "notable"), // fora
        ];
        let socks = vec![SocketJewel {
            socket_index: 0,
            node_id: 10,
            radius: None,
            item: Some(JewelItem {
                name: "Controlled Metamorphosis".into(),
                base_type: "Diamond".into(),
                rarity: "Unique".into(),
                icon: None,
                mods: vec![
                    "Only affects Passives in Medium Ring".into(),
                    "Passives in Radius can be Allocated without being connected to your tree"
                        .into(),
                ],
            }),
        }];
        let alloc: HashSet<i64> = [10].into_iter().collect();
        let (leap, _) = compute_leap_state(&socks, &nodes, &alloc, &HashMap::new());
        assert!(leap.contains(&11));
        assert!(!leap.contains(&12));
        assert!(!leap.contains(&13));
    }

    #[test]
    fn leap_requires_allocated_socket() {
        let nodes = [
            NodePos::new(1, 0.0, 0.0, "jewel_socket"),
            NodePos {
                id: 2,
                x: 0.0,
                y: 0.0,
                kind: "keystone",
                name: "Resonance".into(),
            },
            NodePos::new(3, 10.0, 0.0, "notable"),
        ];
        let socks = vec![SocketJewel {
            socket_index: 0,
            node_id: 1,
            radius: Some(100.0),
            item: Some(JewelItem {
                name: "From Nothing".into(),
                base_type: "Diamond".into(),
                rarity: "Unique".into(),
                icon: None,
                mods: vec![
                    "Passives in Radius of Resonance can be Allocated without being connected to your tree".into(),
                ],
            }),
        }];
        let ks = HashMap::from([("Resonance".into(), 2i64)]);
        let (leap, _) = compute_leap_state(&socks, &nodes, &HashSet::new(), &ks);
        assert!(leap.is_empty());
    }

    /// String real da Impossible Escape do Fábio (ChillieBlock, PoE1).
    #[test]
    fn parse_poe1_impossible_escape_real_mod() {
        let mods = vec![
            "Passive Skills in Radius of [elemental_equilibrium1177|Elemental Equilibrium] can be Allocated"
                .into(),
            "without being connected to your tree".into(),
            "Passage".into(),
        ];
        // Também aceita a forma single-string com \\n (como vem do explicitMods).
        let mods_joined = vec![
            "Passive Skills in Radius of [elemental_equilibrium1177|Elemental Equilibrium] can be Allocated\nwithout being connected to your tree\nPassage"
                .into(),
        ];
        for mods in [&mods, &mods_joined] {
            let p = parse_leap_mods(mods);
            assert_eq!(
                p.from_nothing_keystone.as_deref(),
                Some("Elemental Equilibrium"),
                "PoE1 Impossible Escape deve extrair o keystone"
            );
            assert!(!p.intuitive_leap);
        }
    }

    #[test]
    fn leap_impossible_escape_on_keystone_conquered_by_timeless() {
        // Caso real ChillieBlock (PoE1): Glorious Vanity (Doryani) converte o
        // Elemental Equilibrium (39085) em «Corrupted Soul»; a Impossible Escape
        // continua a referir «Elemental Equilibrium».
        let radius = 960.0;
        let nodes = [
            NodePos::new(60735, 0.0, 0.0, "jewel_socket"),
            NodePos {
                id: 39085,
                x: 100.0,
                y: 0.0,
                kind: "keystone",
                name: "Corrupted Soul".into(),
            },
            NodePos::new(3, 400.0, 0.0, "notable"),
        ];
        let socks = vec![SocketJewel {
            socket_index: 4,
            node_id: 60735,
            radius: Some(radius),
            item: Some(JewelItem {
                name: "Impossible Escape".into(),
                base_type: "Viridian Jewel".into(),
                rarity: "Unique".into(),
                icon: None,
                mods: vec![
                    "Passive Skills in Radius of [elemental_equilibrium1177|Elemental Equilibrium] can be Allocated".into(),
                    "without being connected to your tree".into(),
                    "Passage".into(),
                ],
            }),
        }];
        let alloc: HashSet<i64> = [60735].into_iter().collect();
        // Só o nome atual → falha (o bug).
        let only_current = keystone_index([(39085, "Corrupted Soul", None)]);
        let (leap, rings) = compute_leap_state(&socks, &nodes, &alloc, &only_current);
        assert!(leap.is_empty() && rings.is_empty());
        // Com o nome original → anel no keystone e nó solto alocável.
        let ks = keystone_index([(39085, "Corrupted Soul", Some("Elemental Equilibrium"))]);
        assert_eq!(ks.get("Corrupted Soul"), Some(&39085));
        let (leap, rings) = compute_leap_state(&socks, &nodes, &alloc, &ks);
        assert!(leap.contains(&3));
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].center_id, 39085);
    }

    #[test]
    fn leap_poe1_impossible_escape_uses_jewel_data_radius_no_poe2_mult() {
        // radius GGG = 960 (PoE1); PoE2 Small×1.2 = 1200 — NÃO deve usar 1200.
        let radius = 960.0;
        let poe2_small = jewel_radius_by_label("Small").unwrap().1;
        assert!((poe2_small - 1200.0).abs() < 1e-6);
        assert!(poe2_small > radius);

        let nodes = [
            NodePos::new(60735, 0.0, 0.0, "jewel_socket"),
            NodePos {
                id: 39085,
                x: 100.0,
                y: 0.0,
                kind: "keystone",
                name: "Elemental Equilibrium".into(),
            },
            NodePos::new(3, 100.0 + radius * 0.5, 0.0, "notable"), // dentro 960
            NodePos::new(4, 100.0 + radius + 50.0, 0.0, "notable"), // fora 960, dentro 1200
        ];
        let socks = vec![SocketJewel {
            socket_index: 4,
            node_id: 60735,
            radius: Some(radius),
            item: Some(JewelItem {
                name: "Impossible Escape".into(),
                base_type: "Viridian Jewel".into(),
                rarity: "Unique".into(),
                icon: None,
                mods: vec![
                    "Passive Skills in Radius of [elemental_equilibrium1177|Elemental Equilibrium] can be Allocated\nwithout being connected to your tree\nPassage"
                        .into(),
                ],
            }),
        }];
        let alloc: HashSet<i64> = [60735].into_iter().collect();
        let ks: HashMap<String, i64> = [("Elemental Equilibrium".into(), 39085)].into();
        let (leap, rings) = compute_leap_state(&socks, &nodes, &alloc, &ks);
        assert!(leap.contains(&3), "nó no raio 960 deve ser leap");
        assert!(
            !leap.contains(&4),
            "nó além de 960 não deve saltar (mesmo que caiba no Small×1.2 PoE2)"
        );
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].center_id, 39085);
        assert!((rings[0].outer - radius).abs() < 1e-6);
        assert_eq!(rings[0].keystone_name.as_deref(), Some("Elemental Equilibrium"));
    }

    #[test]
    fn leap_poe1_case_insensitive_keystone_lookup() {
        let nodes = [
            NodePos::new(1, 0.0, 0.0, "jewel_socket"),
            NodePos {
                id: 39085,
                x: 0.0,
                y: 0.0,
                kind: "keystone",
                name: "Elemental Equilibrium".into(),
            },
            NodePos::new(3, 10.0, 0.0, "notable"),
        ];
        let socks = vec![SocketJewel {
            socket_index: 0,
            node_id: 1,
            radius: Some(100.0),
            item: Some(JewelItem {
                name: "Impossible Escape".into(),
                base_type: "Viridian Jewel".into(),
                rarity: "Unique".into(),
                icon: None,
                mods: vec![
                    "Passive Skills in Radius of elemental equilibrium can be Allocated without being connected to your tree"
                        .into(),
                ],
            }),
        }];
        let alloc: HashSet<i64> = [1].into_iter().collect();
        // Mapa com casing diferente do parse.
        let ks: HashMap<String, i64> = [("Elemental Equilibrium".into(), 39085)].into();
        let (leap, rings) = compute_leap_state(&socks, &nodes, &alloc, &ks);
        assert!(leap.contains(&3));
        assert_eq!(rings[0].center_id, 39085);
    }

    /// Integração opcional: ChillieBlock na user DB + gamedata.db no disco.
    #[test]
    #[ignore = "requer user DB (~/.local/share/...) + gamedata.db no disco"]
    fn chillieblock_impossible_escape_integration() {
        let user_path = dirs_next_home()
            .join(".local/share/com.exilepanel.app/exilepanel.db");
        let game_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../src-tauri/resources/gamedata.db");
        if !user_path.exists() || !game_path.exists() {
            return;
        }
        let user = Connection::open(&user_path).unwrap();
        let game = Connection::open(&game_path).unwrap();
        let data: JsonValue = {
            let raw: String = user
                .query_row(
                    "SELECT data FROM characters WHERE game='poe1' AND name='ChillieBlock'",
                    [],
                    |r| r.get(0),
                )
                .expect("ChillieBlock");
            serde_json::from_str(&raw).unwrap()
        };
        let version = game
            .query_row(
                "SELECT tree_version FROM passive_tree_versions WHERE game='poe1' AND is_latest=1",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap();
        let sockets = load_sockets(&game, "poe1", &version, &data).unwrap();
        let sock = sockets
            .iter()
            .find(|s| s.socket_index == 4)
            .expect("socket 4");
        assert!(sock.item.as_ref().unwrap().name.contains("Impossible Escape"));
        assert_eq!(sock.radius, Some(960.0));
        let parsed = parse_leap_mods(&sock.item.as_ref().unwrap().mods);
        assert_eq!(
            parsed.from_nothing_keystone.as_deref(),
            Some("Elemental Equilibrium")
        );
        // Keystone id na game DB.
        let ee_id: i64 = game
            .query_row(
                "SELECT node_id FROM passive_nodes WHERE game='poe1' AND name='Elemental Equilibrium' AND node_type='keystone' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ee_id, 39085);
    }

    fn dirs_next_home() -> PathBuf {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}
