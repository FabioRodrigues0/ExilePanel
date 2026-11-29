//! Cluster jewels (PoE1): geração do subgraph como o PoB
//! (`PassiveSpec:BuildSubgraph`) a partir dos mods da jewel + dados do
//! `ClusterJewels.lua` (tabelas `cluster_jewel*` do Admin) e das sockets de
//! expansão da árvore (`expansionJewel` em `passive_nodes.extra`).
//!
//! Ids: esquema do PoB (bit 16 = 1, índice do Large/Medium, tamanho, índice
//! do nó) — os mesmos que um export do PoB grava nos `nodes`. As sockets
//! aninhadas usam o id real da árvore (ex. 49080). A GGG dá `hashes_ex` com
//! ids próprios do subgraph (`jewel_data[x].subgraph`); `ggg_id_map` traduz
//! por (proxy, orbitIndex), como o `addToAllocatedSubgraphNodes` do PoB.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use rusqlite::Connection;
use serde_json::Value as JsonValue;

/// Bit de sinal dos ids gerados (nunca colide com hashes da árvore).
pub const CLUSTER_ID_BASE: i64 = 0x10000;
/// Ids de nodes da GGG que não conseguimos mapear para um nó gerado.
pub const CLUSTER_UNMAPPED_BASE: i64 = 0x20000;

#[derive(Clone, Debug, Default)]
pub struct ClusterSkill {
    pub tag: String,
    pub name: String,
    pub icon: Option<String>,
    pub mastery_icon: Option<String>,
    pub stats: Vec<String>,
    pub enchant: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ClusterBase {
    pub size: String,
    pub size_index: i64,
    pub min_nodes: i64,
    pub max_nodes: i64,
    pub small_indices: Vec<i64>,
    pub notable_indices: Vec<i64>,
    pub socket_indices: Vec<i64>,
    pub total_indices: i64,
    pub skills: HashMap<String, ClusterSkill>,
}

#[derive(Clone, Debug)]
pub struct Expansion {
    pub size: i64,
    pub index: i64,
    pub proxy: i64,
    pub parent: Option<i64>,
}

#[derive(Clone, Debug)]
struct SocketNode {
    id: i64,
    name: String,
    group_id: Option<i64>,
    exp: Expansion,
}

#[derive(Clone, Debug)]
struct BaseNotable {
    name: String,
    kind: &'static str,
    icon: Option<String>,
    stats: Vec<String>,
}

/// Dados estáticos (por jogo + versão da árvore).
#[derive(Clone, Debug, Default)]
pub struct ClusterData {
    pub bases: HashMap<String, ClusterBase>,
    pub sort_order: HashMap<String, i64>,
    pub orbit_offsets: HashMap<i64, HashMap<i64, i64>>,
    pub keystones: Vec<String>,
    sockets: HashMap<i64, SocketNode>,
    /// proxy node → (group, x, y)
    proxy_group: HashMap<i64, (i64, f64, f64)>,
    /// clusterNodeMap do PoB: nome (lower) → notable/keystone sem grupo.
    notables: HashMap<String, BaseNotable>,
    pub jewel_slots: Vec<i64>,
    orbit_radii: Vec<f64>,
    skills_per_orbit: Vec<i64>,
}

/// Mods de uma cluster jewel (Item.lua `jewelData.clusterJewel*`).
#[derive(Clone, Debug, Default)]
pub struct ClusterJewelInfo {
    pub base: String,
    pub name: String,
    pub skill: Option<String>,
    pub node_count: Option<i64>,
    pub socket_count: i64,
    pub socket_override: Option<i64>,
    pub nothingness: Option<i64>,
    pub smalls_nothing: bool,
    pub inc_effect: Option<f64>,
    pub notables: Vec<String>,
    pub added_mods: Vec<String>,
    pub keystone: Option<String>,
}

impl ClusterJewelInfo {
    pub fn valid(&self) -> bool {
        self.keystone.is_some()
            || ((self.skill.is_some() || self.smalls_nothing) && self.node_count.is_some())
            || (self.socket_override.is_some() && self.nothingness.is_some())
    }
}

/// Nó gerado de um subgraph.
#[derive(Clone, Debug)]
pub struct ClusterNode {
    pub id: i64,
    pub name: String,
    /// "normal" | "notable" | "keystone" | "jewel_socket" | "mastery"
    pub kind: &'static str,
    pub icon: Option<String>,
    pub stats: Vec<String>,
    pub x: f64,
    pub y: f64,
    pub orbit: i64,
    pub oidx: i64,
    pub proxy: i64,
    /// Socket (id da árvore) de onde este subgraph sai.
    pub parent_socket: i64,
    /// Nome da cluster jewel que gera o nó (tooltip).
    pub jewel_name: String,
    /// `% increased Effect` dos small passives (só nodes "normal").
    pub inc_effect: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct ClusterGroup {
    pub x: f64,
    pub y: f64,
    pub size_index: i64,
    pub proxy: i64,
    pub parent_socket: i64,
}

#[derive(Clone, Debug, Default)]
pub struct ClusterGraph {
    pub nodes: Vec<ClusterNode>,
    /// Arestas (ids) — incluem a ligação entrada ↔ socket pai.
    pub edges: Vec<(i64, i64)>,
    pub groups: Vec<ClusterGroup>,
}

impl ClusterGraph {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn stats_by_id(&self) -> HashMap<i64, Vec<String>> {
        self.nodes
            .iter()
            .filter(|n| !n.stats.is_empty())
            .map(|n| (n.id, n.stats.clone()))
            .collect()
    }
}

fn json_i64_list(s: Option<String>) -> Vec<i64> {
    s.and_then(|s| serde_json::from_str::<Vec<i64>>(&s).ok())
        .unwrap_or_default()
}

fn as_i64(v: &JsonValue) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

impl ClusterData {
    /// Lê da BD de jogo. `Ok(None)` se o jogo não tem cluster jewels (PoE2)
    /// ou faltam tabelas.
    pub fn load(conn: &Connection, game: &str, version: &str) -> Result<Option<Self>, String> {
        let mut d = ClusterData::default();
        let mut by_id: HashMap<i64, String> = HashMap::new();
        {
            let Ok(mut st) = conn.prepare(
                "SELECT id, base_name, COALESCE(size,''), COALESCE(size_index,0), COALESCE(min_nodes,0), COALESCE(max_nodes,0),
                        small_indices, notable_indices, socket_indices, COALESCE(total_indices,12)
                 FROM cluster_jewels WHERE game = ?1",
            ) else {
                return Ok(None);
            };
            let rows = st
                .query_map([game], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        ClusterBase {
                            size: r.get(2)?,
                            size_index: r.get(3)?,
                            min_nodes: r.get(4)?,
                            max_nodes: r.get(5)?,
                            small_indices: json_i64_list(r.get(6)?),
                            notable_indices: json_i64_list(r.get(7)?),
                            socket_indices: json_i64_list(r.get(8)?),
                            total_indices: r.get(9)?,
                            skills: HashMap::new(),
                        },
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                by_id.insert(row.0, row.1.clone());
                d.bases.insert(row.1, row.2);
            }
        }
        if d.bases.is_empty() {
            return Ok(None);
        }
        // Skills + linhas.
        let mut skills: HashMap<i64, (String, ClusterSkill)> = HashMap::new();
        if let Ok(mut st) = conn.prepare(
            "SELECT s.id, s.cluster_jewel_id, s.tag, COALESCE(s.name,''), s.icon, s.mastery_icon
             FROM cluster_jewel_skills s JOIN cluster_jewels j ON j.id = s.cluster_jewel_id WHERE j.game = ?1",
        ) {
            let rows = st
                .query_map([game], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        ClusterSkill {
                            tag: r.get(2)?,
                            name: r.get(3)?,
                            icon: r.get(4)?,
                            mastery_icon: r.get(5)?,
                            stats: vec![],
                            enchant: vec![],
                        },
                    ))
                })
                .map_err(|e| e.to_string())?;
            for (sid, jid, sk) in rows.flatten() {
                if let Some(base) = by_id.get(&jid) {
                    skills.insert(sid, (base.clone(), sk));
                }
            }
        }
        if let Ok(mut st) = conn.prepare(
            "SELECT l.skill_id, l.kind, l.text FROM cluster_jewel_skill_lines l
             JOIN cluster_jewel_skills s ON s.id = l.skill_id JOIN cluster_jewels j ON j.id = s.cluster_jewel_id
             WHERE j.game = ?1 ORDER BY l.skill_id, l.line_index",
        ) {
            let rows = st
                .query_map([game], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .map_err(|e| e.to_string())?;
            for (sid, kind, text) in rows.flatten() {
                if let Some((_, sk)) = skills.get_mut(&sid) {
                    if kind == "enchant" {
                        sk.enchant.push(text);
                    } else {
                        sk.stats.push(text);
                    }
                }
            }
        }
        for (_, (base, sk)) in skills {
            if let Some(b) = d.bases.get_mut(&base) {
                b.skills.insert(sk.tag.clone(), sk);
            }
        }
        // Meta.
        if let Ok(mut st) = conn.prepare("SELECT key, value FROM cluster_jewel_meta WHERE game = ?1") {
            let rows = st
                .query_map([game], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            for (k, v) in rows.flatten() {
                let Ok(j) = serde_json::from_str::<JsonValue>(&v) else { continue };
                match k.as_str() {
                    "notableSortOrder" => {
                        d.sort_order = j
                            .as_object()
                            .into_iter()
                            .flatten()
                            .filter_map(|(n, v)| Some((n.clone(), as_i64(v)?)))
                            .collect();
                    }
                    "orbitOffsets" => {
                        for (p, m) in j.as_object().into_iter().flatten() {
                            let Ok(p) = p.parse::<i64>() else { continue };
                            let inner: HashMap<i64, i64> = m
                                .as_object()
                                .into_iter()
                                .flatten()
                                .filter_map(|(s, v)| Some((s.parse().ok()?, as_i64(v)?)))
                                .collect();
                            d.orbit_offsets.insert(p, inner);
                        }
                    }
                    "keystones" => {
                        d.keystones = j
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|s| s.as_str().map(str::to_string))
                            .collect();
                    }
                    _ => {}
                }
            }
        }
        // Árvore: sockets de expansão, proxies e notables de cluster (sem grupo).
        let mut st = conn
            .prepare(
                r#"SELECT n.node_id, n.name, n.node_type, n.group_id, n.icon, n.extra,
                          (SELECT json_group_array(text) FROM
                               (SELECT text FROM passive_node_stats WHERE node_ref = n.id ORDER BY line_index))
                   FROM passive_nodes n
                   WHERE n.game = ?1 AND n.tree_version = ?2
                     AND (n.extra LIKE '%expansionJewel%' OR n.node_type = 'proxy'
                          OR (n.group_id IS NULL AND n.ascendancy_name IS NULL AND n.node_type IN ('notable','keystone')))"#,
            )
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map((game, version), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut proxies: HashMap<i64, i64> = HashMap::new();
        for (id, name, ty, group, icon, extra, stats) in rows.flatten() {
            if ty == "proxy" {
                if let Some(g) = group {
                    proxies.insert(id, g);
                }
                continue;
            }
            let extra: JsonValue = extra
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(JsonValue::Null);
            let ej = &extra["expansionJewel"];
            if ej.is_object() {
                d.sockets.insert(
                    id,
                    SocketNode {
                        id,
                        name,
                        group_id: group,
                        exp: Expansion {
                            size: as_i64(&ej["size"]).unwrap_or(0),
                            index: as_i64(&ej["index"]).unwrap_or(0),
                            proxy: as_i64(&ej["proxy"]).unwrap_or(0),
                            parent: as_i64(&ej["parent"]),
                        },
                    },
                );
                continue;
            }
            if group.is_none() {
                let stats: Vec<String> = stats
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                let kind = if ty == "keystone" { "keystone" } else { "notable" };
                let e = d.notables.entry(name.to_lowercase());
                // Notables primeiro (há keystones com o mesmo nome? improvável).
                e.or_insert(BaseNotable { name, kind, icon, stats });
            }
        }
        let mut groups: HashMap<i64, (f64, f64)> = HashMap::new();
        if let Ok(mut st) = conn.prepare(
            "SELECT group_id, x, y FROM passive_groups WHERE game = ?1 AND tree_version = ?2",
        ) {
            let rows = st
                .query_map((game, version), |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, Option<f64>>(2)?))
                })
                .map_err(|e| e.to_string())?;
            for (g, x, y) in rows.flatten() {
                groups.insert(g, (x.unwrap_or(0.0), y.unwrap_or(0.0)));
            }
        }
        for (p, g) in proxies {
            if let Some(&(x, y)) = groups.get(&g) {
                d.proxy_group.insert(p, (g, x, y));
            }
        }
        let (consts, slots): (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT constants, jewel_slots FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
                (game, version),
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((None, None));
        let consts: JsonValue = consts
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(JsonValue::Null);
        d.orbit_radii = consts["orbitRadii"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_f64()).collect())
            .unwrap_or_else(|| vec![0.0, 82.0, 162.0, 335.0, 493.0, 662.0, 846.0]);
        d.skills_per_orbit = consts["skillsPerOrbit"]
            .as_array()
            .map(|a| a.iter().filter_map(as_i64).collect())
            .unwrap_or_else(|| vec![1, 6, 16, 16, 40, 72, 72]);
        d.jewel_slots = slots
            .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
            .and_then(|v| v.as_array().map(|a| a.iter().filter_map(as_i64).collect()))
            .unwrap_or_default();
        if d.sockets.is_empty() {
            return Ok(None);
        }
        Ok(Some(d))
    }

    /// Cache por processo (os dados só mudam com uma BD de jogo nova).
    pub fn cached(conn: &Connection, game: &str, version: &str) -> Option<Arc<ClusterData>> {
        static CACHE: LazyLock<Mutex<HashMap<(String, String), Option<Arc<ClusterData>>>>> =
            LazyLock::new(|| Mutex::new(HashMap::new()));
        let key = (game.to_string(), version.to_string());
        if let Some(v) = CACHE.lock().unwrap().get(&key) {
            return v.clone();
        }
        let v = match ClusterData::load(conn, game, version) {
            Ok(v) => v.map(Arc::new),
            Err(e) => {
                eprintln!("[cluster] load: {e}");
                None
            }
        };
        CACHE.lock().unwrap().insert(key, v.clone());
        v
    }

    fn find_cluster_socket(&self, proxy_group: i64, index: i64) -> Option<&SocketNode> {
        let mut c: Vec<&SocketNode> = self
            .sockets
            .values()
            .filter(|s| s.group_id == Some(proxy_group) && s.exp.index == index)
            .collect();
        c.sort_by_key(|s| s.id);
        c.into_iter().next()
    }

    /// Parse dos mods de uma cluster jewel. `None` se a base não for cluster.
    pub fn parse_jewel(&self, item: &JsonValue) -> Option<ClusterJewelInfo> {
        let base_name = item["baseType"]
            .as_str()
            .or_else(|| item["typeLine"].as_str())
            .unwrap_or_default();
        let base = self.bases.get(base_name)?;
        let mut info = ClusterJewelInfo {
            base: base_name.to_string(),
            name: {
                let n = item["name"].as_str().unwrap_or_default();
                let n = crate::tree_jewels::strip_poe_markup(n);
                if n.trim().is_empty() {
                    base_name.to_string()
                } else {
                    format!("{n} {base_name}")
                }
            },
            ..Default::default()
        };
        let mut lines: Vec<String> = vec![];
        for k in ["enchantMods", "implicitMods", "explicitMods", "craftedMods", "fracturedMods"] {
            for m in item[k].as_array().into_iter().flatten() {
                let t = m.as_str().or_else(|| m["description"].as_str()).unwrap_or_default();
                for l in crate::tree_jewels::strip_poe_markup(t).lines() {
                    let l = l.trim();
                    if !l.is_empty() {
                        lines.push(l.to_string());
                    }
                }
            }
        }
        let lower: HashSet<String> = lines.iter().map(|l| l.to_lowercase()).collect();
        let num = |s: &str| s.trim().parse::<i64>().ok();
        let sort_lower: HashMap<String, &String> =
            self.sort_order.keys().map(|k| (k.to_lowercase(), k)).collect();
        for l in &lines {
            let low = l.to_lowercase();
            if let Some(r) = low.strip_prefix("adds ").and_then(|r| r.strip_suffix(" passive skills")) {
                if let Some(n) = num(r) {
                    info.node_count = Some(n);
                    continue;
                }
            }
            if low == "1 added passive skill is a jewel socket" {
                info.socket_count = 1;
                continue;
            }
            if let Some(r) = low.strip_suffix(" added passive skills are jewel sockets") {
                if let Some(n) = num(r) {
                    info.socket_count = n;
                    continue;
                }
            }
            if let Some(r) = low.strip_prefix("adds ").and_then(|r| r.strip_suffix(" jewel socket passive skills")) {
                if let Some(n) = num(r) {
                    info.socket_override = Some(n);
                    continue;
                }
            }
            if let Some(r) = low.strip_prefix("adds ") {
                if let Some((n, rest)) = r.split_once(' ') {
                    if rest.starts_with("small passive skill") && rest.contains("which grant") && rest.ends_with("nothing") {
                        if let Some(n) = num(n) {
                            info.nothingness = Some(n);
                            continue;
                        }
                    }
                }
            }
            if low == "added small passive skills grant nothing" {
                info.smalls_nothing = true;
                continue;
            }
            if let Some(r) = low
                .strip_prefix("added small passive skills have ")
                .and_then(|r| r.strip_suffix("% increased effect"))
            {
                if let Ok(n) = r.trim().parse::<f64>() {
                    info.inc_effect = Some(n);
                    continue;
                }
            }
            const ALSO: &str = "added small passive skills also grant: ";
            if low.starts_with(ALSO) {
                info.added_mods.push(l[ALSO.len()..].trim().to_string());
                continue;
            }
            if let Some(r) = low.strip_prefix("1 added passive skill is ") {
                if let Some(canon) = sort_lower.get(r.trim()) {
                    info.notables.push((*canon).clone());
                    continue;
                }
            }
            if let Some(r) = low.strip_prefix("adds ") {
                if let Some(k) = self.keystones.iter().find(|k| k.to_lowercase() == r.trim()) {
                    info.keystone = Some(k.clone());
                    continue;
                }
            }
        }
        // Skill: todas as linhas do enchant da skill presentes na jewel (a
        // que tiver mais linhas ganha — enchants de 2 linhas).
        let mut best: Option<(&String, usize)> = None;
        for (tag, sk) in &base.skills {
            if sk.enchant.is_empty() {
                continue;
            }
            if sk.enchant.iter().all(|e| lower.contains(&e.to_lowercase())) {
                let n = sk.enchant.len();
                if best.is_none_or(|(t, bn)| n > bn || (n == bn && tag < t)) {
                    best = Some((tag, n));
                }
            }
        }
        info.skill = best.map(|(t, _)| t.clone());
        if let Some(n) = info.node_count {
            info.node_count = Some(n.clamp(base.min_nodes, base.max_nodes));
        }
        Some(info)
    }
}

/// `TranslateClusterOrbitIndex` do PoB.
fn translate_oidx(src: i64, src_n: i64, dst_n: i64) -> i64 {
    const M12_16: [i64; 12] = [0, 1, 3, 4, 5, 7, 8, 9, 11, 12, 13, 15];
    const M16_12: [i64; 16] = [0, 1, 1, 2, 3, 4, 4, 5, 6, 7, 7, 8, 9, 10, 10, 11];
    const M6_16: [i64; 6] = [0, 3, 5, 8, 11, 13];
    const M16_6: [i64; 16] = [0, 0, 0, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 5];
    let pick = |t: &[i64]| t.get(src as usize).copied().unwrap_or(0);
    match (src_n, dst_n) {
        (a, b) if a == b => src,
        (12, 16) => pick(&M12_16),
        (16, 12) => pick(&M16_12),
        (6, 16) => pick(&M6_16),
        (16, 6) => pick(&M16_6),
        _ => src * dst_n / src_n.max(1),
    }
}

/// Ângulo (radianos) do `oidx` numa órbita com `n` nós (PassiveTree.lua
/// `calcOrbitAngles`).
fn orbit_angle(n: i64, oidx: i64) -> f64 {
    const A16: [f64; 16] = [
        0., 30., 45., 60., 90., 120., 135., 150., 180., 210., 225., 240., 270., 300., 315., 330.,
    ];
    const A40: [f64; 40] = [
        0., 10., 20., 30., 40., 45., 50., 60., 70., 80., 90., 100., 110., 120., 130., 135., 140.,
        150., 160., 170., 180., 190., 200., 210., 220., 225., 230., 240., 250., 260., 270., 280.,
        290., 300., 310., 315., 320., 330., 340., 350.,
    ];
    let deg = match n {
        16 => A16.get(oidx as usize).copied().unwrap_or(0.),
        40 => A40.get(oidx as usize).copied().unwrap_or(0.),
        n if n > 0 => 360.0 * oidx as f64 / n as f64,
        _ => 0.,
    };
    deg.to_radians()
}

/// Jewels da personagem por id do socket (`jewels[].x` → `jewel_slots[x]`).
fn jewels_by_socket<'a>(data: &ClusterData, character: &'a JsonValue) -> HashMap<i64, &'a JsonValue> {
    let mut m = HashMap::new();
    for j in character["jewels"].as_array().into_iter().flatten() {
        let Some(x) = j["x"].as_i64() else { continue };
        if let Some(&sock) = data.jewel_slots.get(x as usize) {
            m.insert(sock, j);
        }
    }
    m
}

/// Gera os subgraphs de todas as cluster jewels encaixadas em sockets de
/// expansão. `allocated = Some(set)` imita o PoB (só gera se a socket pai
/// estiver alocada); `None` gera sempre (p/ desenhar a árvore).
pub fn build_subgraphs(
    data: &ClusterData,
    character: &JsonValue,
    allocated: Option<&HashSet<i64>>,
) -> ClusterGraph {
    let mut g = ClusterGraph::default();
    let jewels = jewels_by_socket(data, character);
    let mut outer: Vec<&SocketNode> = data
        .sockets
        .values()
        .filter(|s| s.exp.size == 2 && s.exp.parent.is_none())
        .collect();
    outer.sort_by_key(|s| s.id);
    for sock in outer {
        if allocated.is_some_and(|a| !a.contains(&sock.id)) {
            continue;
        }
        let Some(item) = jewels.get(&sock.id) else { continue };
        let Some(info) = data.parse_jewel(item) else { continue };
        if !info.valid() {
            continue;
        }
        build_one(data, &jewels, &info, sock, None, allocated, &mut g);
    }
    g
}

fn build_one(
    data: &ClusterData,
    jewels: &HashMap<i64, &JsonValue>,
    info: &ClusterJewelInfo,
    parent: &SocketNode,
    id: Option<i64>,
    allocated: Option<&HashSet<i64>>,
    g: &mut ClusterGraph,
) {
    let Some(base) = data.bases.get(&info.base) else { return };
    let exp = &parent.exp;
    let mut id = id.unwrap_or(CLUSTER_ID_BASE);
    if exp.size == 2 {
        id += exp.index << 6;
    } else if exp.size == 1 {
        id += exp.index << 9;
    }
    let node_id = id + (base.size_index << 4);
    let Some(&(proxy_group, gx, gy)) = data.proxy_group.get(&exp.proxy) else { return };
    let radius = |o: i64| data.orbit_radii.get(o as usize).copied().unwrap_or(0.0);
    let mk = |id: i64, name: String, kind: &'static str, icon: Option<String>, stats: Vec<String>, o: i64, oidx: i64| ClusterNode {
        id,
        name,
        kind,
        icon,
        stats,
        x: gx,
        y: gy,
        orbit: o,
        oidx,
        proxy: exp.proxy,
        parent_socket: parent.id,
        jewel_name: info.name.clone(),
        inc_effect: None,
    };
    g.groups.push(ClusterGroup {
        x: gx,
        y: gy,
        size_index: base.size_index,
        proxy: exp.proxy,
        parent_socket: parent.id,
    });

    if let Some(ks) = &info.keystone {
        let Some(bn) = data.notables.get(&ks.to_lowercase()) else { return };
        let mut n = mk(node_id, bn.name.clone(), "keystone", bn.icon.clone(), bn.stats.clone(), 0, 1);
        n.x = gx;
        n.y = gy;
        g.edges.push((n.id, parent.id));
        g.nodes.push(n);
        return;
    }

    let node_orbit = base.size_index + 1;
    let mut notable_list: Vec<&BaseNotable> = vec![];
    for name in &info.notables {
        let Some(bn) = data.notables.get(&name.to_lowercase()) else {
            return; // árvore antiga sem este notable
        };
        notable_list.push(bn);
    }
    notable_list.sort_by_key(|bn| data.sort_order.get(&bn.name).copied().unwrap_or(i64::MAX));

    let nothing = ClusterSkill {
        name: "Nothingness".into(),
        icon: Some("Art/2DArt/SkillIcons/passives/MasteryBlank.png".into()),
        ..Default::default()
    };
    let skill = info.skill.as_ref().and_then(|s| base.skills.get(s)).unwrap_or(&nothing);
    let socket_count = info.socket_override.unwrap_or(info.socket_count);
    let notable_count = notable_list.len() as i64;
    let node_count = info
        .node_count
        .unwrap_or(socket_count + notable_count + info.nothingness.unwrap_or(0));
    let small_count = node_count - socket_count - notable_count;

    let mut subgraph: Vec<ClusterNode> = vec![];
    if let Some(mi) = &skill.mastery_icon {
        subgraph.push(mk(node_id + 12, format!("{} Mastery", skill.name), "mastery", Some(mi.clone()), vec![], 0, 0));
    }
    // índice do template → posição em `subgraph`
    let mut indices: BTreeMap<i64, usize> = BTreeMap::new();

    // 1) sockets
    let make_socket = |node_index: i64, jewel_index: i64, subgraph: &mut Vec<ClusterNode>, indices: &mut BTreeMap<i64, usize>| {
        if let Some(s) = data.find_cluster_socket(proxy_group, jewel_index) {
            subgraph.push(mk(s.id, s.name.clone(), "jewel_socket", None, vec![], node_orbit, node_index));
            indices.insert(node_index, subgraph.len() - 1);
        }
    };
    if base.size == "Large" && socket_count == 1 {
        make_socket(6, 1, &mut subgraph, &mut indices);
    } else {
        let get_jewels = [0, 2, 1];
        for i in 0..socket_count.max(0) as usize {
            let (Some(&ni), Some(&ji)) = (base.socket_indices.get(i), get_jewels.get(i)) else { break };
            make_socket(ni, ji, &mut subgraph, &mut indices);
        }
    }

    // 2) notables
    let mut notable_idx: Vec<i64> = vec![];
    for &ni in &base.notable_indices {
        if notable_idx.len() as i64 == notable_count {
            break;
        }
        let mut ni = ni;
        if base.size == "Medium" {
            if socket_count == 0 && notable_count == 2 {
                if ni == 6 {
                    ni = 4;
                } else if ni == 10 {
                    ni = 8;
                }
            } else if node_count == 4 {
                if ni == 10 {
                    ni = 9;
                } else if ni == 2 {
                    ni = 3;
                }
            }
        }
        if !indices.contains_key(&ni) {
            notable_idx.push(ni);
        }
    }
    notable_idx.sort();
    for (i, bn) in notable_list.iter().enumerate() {
        let Some(&ni) = notable_idx.get(i) else { break };
        subgraph.push(mk(node_id + ni, bn.name.clone(), bn.kind, bn.icon.clone(), bn.stats.clone(), node_orbit, ni));
        indices.insert(ni, subgraph.len() - 1);
    }

    // 3) smalls
    let mut small_idx: Vec<i64> = vec![];
    for &ni in &base.small_indices {
        if small_idx.len() as i64 == small_count {
            break;
        }
        let mut ni = ni;
        if base.size == "Medium" {
            if node_count == 5 && ni == 4 {
                ni = 3;
            } else if node_count == 4 {
                if ni == 8 {
                    ni = 9;
                } else if ni == 4 {
                    ni = 3;
                }
            }
        }
        if !indices.contains_key(&ni) {
            small_idx.push(ni);
        }
    }
    for i in 0..small_count.max(0) as usize {
        let Some(&ni) = small_idx.get(i) else { break };
        let mut stats = skill.stats.clone();
        stats.extend(info.added_mods.iter().cloned());
        let mut n = mk(node_id + ni, skill.name.clone(), "normal", skill.icon.clone(), stats, node_orbit, ni);
        n.inc_effect = info.inc_effect;
        subgraph.push(n);
        indices.insert(ni, subgraph.len() - 1);
    }

    let Some(&entrance) = indices.get(&0) else { return };

    // Template → espaço de órbita da árvore + posições.
    let spo = data
        .skills_per_orbit
        .get((base.size_index + 1) as usize)
        .copied()
        .unwrap_or(16);
    let start = data
        .orbit_offsets
        .get(&exp.proxy)
        .and_then(|m| m.get(&base.size_index))
        .copied()
        .unwrap_or(0);
    let total = base.total_indices.max(1);
    for &pos in indices.values() {
        let n = &mut subgraph[pos];
        n.oidx = translate_oidx((n.oidx + start).rem_euclid(total), total, spo);
    }
    for n in &mut subgraph {
        let r = radius(n.orbit);
        let n_in_orbit = data.skills_per_orbit.get(n.orbit as usize).copied().unwrap_or(1);
        let a = orbit_angle(n_in_orbit, n.oidx);
        n.x = gx + a.sin() * r;
        n.y = gy - a.cos() * r;
    }

    // Conectores: ordem do template; fecha o anel (excepto Small).
    let ordered: Vec<i64> = indices.values().map(|&p| subgraph[p].id).collect();
    for w in ordered.windows(2) {
        g.edges.push((w[1], w[0]));
    }
    if ordered.len() > 1 && base.size != "Small" {
        g.edges.push((ordered[0], ordered[ordered.len() - 1]));
    }
    g.edges.push((subgraph[entrance].id, parent.id));

    let nested: Vec<i64> = subgraph
        .iter()
        .filter(|n| n.kind == "jewel_socket")
        .map(|n| n.id)
        .collect();
    g.nodes.extend(subgraph);
    for sid in nested {
        let Some(sock) = data.sockets.get(&sid) else { continue };
        if allocated.is_some_and(|a| !a.contains(&sid)) {
            continue;
        }
        let Some(item) = jewels.get(&sid) else { continue };
        let Some(sub) = data.parse_jewel(item) else { continue };
        if !sub.valid() {
            continue;
        }
        build_one(data, jewels, &sub, sock, Some(id), allocated, g);
    }
}

/// Ids da GGG (`hashes_ex` / chaves de `jewel_data[x].subgraph.nodes`) →
/// ids gerados, por (proxy do grupo, orbitIndex). Devolve também as linhas
/// de stat da GGG (valores exactos do jogo) por id gerado.
#[derive(Clone, Debug, Default)]
pub struct GggClusterMap {
    pub ids: HashMap<i64, i64>,
    pub stats: HashMap<i64, Vec<String>>,
    /// Nodes da GGG sem equivalente gerado: (id GGG, linhas).
    pub unmapped: Vec<(i64, Vec<String>)>,
}

pub fn ggg_id_map(graph: &ClusterGraph, character: &JsonValue) -> GggClusterMap {
    let mut out = GggClusterMap::default();
    let mut by_slot: HashMap<(i64, i64), i64> = HashMap::new();
    let mut ks_by_proxy: HashMap<i64, i64> = HashMap::new();
    for n in &graph.nodes {
        match n.kind {
            "mastery" => {}
            "keystone" => {
                ks_by_proxy.insert(n.proxy, n.id);
            }
            _ => {
                by_slot.insert((n.proxy, n.oidx), n.id);
            }
        }
    }
    for jd in character["passives"]["jewel_data"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        let sg = &jd["subgraph"];
        let mut proxy_of: HashMap<&str, i64> = HashMap::new();
        for (gid, gv) in sg["groups"].as_object().into_iter().flatten() {
            if let Some(p) = as_i64(&gv["proxy"]) {
                proxy_of.insert(gid.as_str(), p);
            }
        }
        for (key, n) in sg["nodes"].as_object().into_iter().flatten() {
            let Ok(k) = key.parse::<i64>() else { continue };
            if n["isMastery"].as_bool().unwrap_or(false) {
                continue;
            }
            let stats: Vec<String> = n["stats"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect();
            let proxy = n["group"].as_str().and_then(|gname| proxy_of.get(gname).copied());
            let target = proxy.and_then(|p| {
                if n["isKeystone"].as_bool().unwrap_or(false) {
                    ks_by_proxy.get(&p).copied()
                } else {
                    as_i64(&n["orbitIndex"]).and_then(|o| by_slot.get(&(p, o)).copied())
                }
            });
            match target {
                Some(t) => {
                    out.ids.insert(k, t);
                    if !stats.is_empty() {
                        out.stats.insert(t, stats);
                    }
                }
                None => out.unmapped.push((k, stats)),
            }
        }
    }
    out
}

/// Linhas de stat por id de nó de cluster para uma personagem (geradas;
/// as da GGG ganham quando há correspondência). Inclui os não mapeados em
/// `CLUSTER_UNMAPPED_BASE + id`.
pub fn character_cluster_stats(data: &ClusterData, character: &JsonValue) -> HashMap<i64, Vec<String>> {
    let graph = build_subgraphs(data, character, None);
    let mut stats = graph.stats_by_id();
    let m = ggg_id_map(&graph, character);
    for (id, s) in m.stats {
        stats.insert(id, s);
    }
    for (k, s) in m.unmapped {
        stats.insert(CLUSTER_UNMAPPED_BASE + k, s);
    }
    stats
}

/// Ids de `hashes_ex` (GGG) → ids gerados. Sem dados de cluster mantém o
/// id cru (comportamento antigo).
pub fn translate_hashes_ex(data: Option<&ClusterData>, character: &JsonValue, raw: &[i64]) -> Vec<i64> {
    let Some(data) = data else {
        return raw.to_vec();
    };
    let graph = build_subgraphs(data, character, None);
    let m = ggg_id_map(&graph, character);
    raw.iter()
        .map(|k| m.ids.get(k).copied().unwrap_or(CLUSTER_UNMAPPED_BASE + k))
        .collect()
}

/// Converte linhas `kind='cluster'` antigas (ids crus da GGG < 0x10000) para
/// os ids gerados, em `character_passives` e nas `character_mod_lines` dos
/// nodes. `data_json` = JSON da personagem (o draft usa o do original).
/// Devolve quantos nodes mudaram.
pub fn migrate_legacy_ids(
    conn: &Connection,
    data: &ClusterData,
    game: &str,
    character: &str,
    data_json: &JsonValue,
) -> Result<usize, String> {
    let legacy: Vec<i64> = conn
        .prepare(
            "SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2 AND kind = 'cluster' AND node_id < ?3",
        )
        .and_then(|mut s| {
            s.query_map(rusqlite::params![game, character, CLUSTER_ID_BASE], |r| r.get(0))?
                .collect()
        })
        .map_err(|e| e.to_string())?;
    // Sockets aninhadas já têm o id real da árvore (< 0x10000) — não são
    // linhas antigas.
    let graph = build_subgraphs(data, data_json, None);
    let known: HashSet<i64> = graph.nodes.iter().map(|n| n.id).collect();
    let legacy: Vec<i64> = legacy.into_iter().filter(|id| !known.contains(id)).collect();
    if legacy.is_empty() {
        return Ok(0);
    }
    let new = translate_hashes_ex(Some(data), data_json, &legacy);
    let mut changed = 0;
    for (old, new) in legacy.iter().zip(new) {
        if *old == new {
            continue;
        }
        conn.execute(
            "UPDATE OR IGNORE character_passives SET node_id = ?4 WHERE game = ?1 AND character = ?2 AND node_id = ?3 AND kind = 'cluster'",
            rusqlite::params![game, character, old, new],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE character_mod_lines SET owner_id = ?4 WHERE game = ?1 AND character = ?2 AND owner_type = 'node' AND owner_id = ?3",
            rusqlite::params![game, character, old.to_string(), new.to_string()],
        )
        .map_err(|e| e.to_string())?;
        changed += 1;
    }
    Ok(changed)
}

/// Versão da árvore + JSON de uma personagem (draft incluído).
fn character_json_and_version(
    user: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
) -> Option<(JsonValue, String)> {
    let saved = crate::account::character::load_character(user, game, name).ok()??;
    let version = crate::gamedata::tree_version_of(user, game, name).or_else(|| {
        let ruthless = saved.data["ruthless"].as_bool().unwrap_or(false);
        crate::gamedata::pick_version(game_db, game, ruthless).ok().map(|v| v.0)
    })?;
    Some((saved.data, version))
}

/// Linhas dos nodes de cluster (ids gerados) de uma personagem, com cache
/// por `(game, name, linked_at)` — p/ o node power / delta ao ADICIONAR um nó
/// de cluster (não está em `passive_node_stats`).
pub fn cluster_stats_for_character(
    user: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
) -> Arc<HashMap<i64, Vec<String>>> {
    type Key = (String, String, String);
    static CACHE: LazyLock<Mutex<HashMap<Key, Arc<HashMap<i64, Vec<String>>>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let linked: String = user
        .query_row(
            "SELECT COALESCE(linked_at, '') FROM character_link_status WHERE game = ?1 AND character = ?2",
            (game, name),
            |r| r.get(0),
        )
        .unwrap_or_default();
    let key = (game.to_string(), name.to_string(), linked);
    if let Some(v) = CACHE.lock().unwrap().get(&key) {
        return v.clone();
    }
    let map = character_json_and_version(user, game_db, game, name)
        .and_then(|(json, version)| {
            let cd = ClusterData::cached(game_db, game, &version)?;
            Some(character_cluster_stats(&cd, &json))
        })
        .unwrap_or_default();
    let arc = Arc::new(map);
    CACHE.lock().unwrap().insert(key, arc.clone());
    arc
}

/// `migrate_legacy_ids` com a personagem lida da BD (o draft usa o seu
/// próprio JSON, cópia do original). Seguro chamar sempre (no-op se não há
/// linhas antigas).
pub fn migrate_legacy_for(user: &Connection, game_db: &Connection, game: &str, name: &str) -> usize {
    let Some((json, version)) = character_json_and_version(user, game_db, game, name) else {
        return 0;
    };
    let Some(cd) = ClusterData::cached(game_db, game, &version) else {
        return 0;
    };
    match migrate_legacy_ids(user, &cd, game, name, &json) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("[cluster] migrate {name}: {e}");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_12_to_16() {
        assert_eq!(translate_oidx(7, 12, 16), 9);
        assert_eq!(translate_oidx(11, 12, 16), 15);
        assert_eq!(translate_oidx(3, 12, 16), 4);
        assert_eq!(translate_oidx(2, 6, 6), 2);
    }

    fn user_db() -> Option<Connection> {
        let home = std::env::var_os("HOME")?;
        Connection::open(std::path::PathBuf::from(home).join(".local/share/com.exilepanel.app/exilepanel.db")).ok()
    }
    fn game_db() -> Option<Connection> {
        let home = std::env::var_os("HOME")?;
        Connection::open(std::path::PathBuf::from(home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db")).ok()
    }

    /// Crabsboy (PoE1): 2 Large + 2 Medium aninhadas. O subgraph gerado à PoB
    /// tem de bater com o da GGG (mesmos nomes por (proxy, orbitIndex) e
    /// posições ≈ grupo + órbita), e todos os `hashes_ex` mapeiam.
    #[test]
    #[ignore = "precisa das DBs locais do utilizador + Admin"]
    fn crabsboy_matches_ggg_subgraph() {
        let user = user_db().expect("user db");
        let game = game_db().expect("game db");
        let cd = ClusterData::load(&game, "poe1", "3_29").unwrap().expect("cluster data");
        for name in ["Crabsboy", "BC_Spartha"] {
        let Ok(data_str) = user
            .query_row("SELECT data FROM characters WHERE game='poe1' AND name=?1", [name], |r| r.get::<_, String>(0))
        else {
            continue;
        };
        let ch: JsonValue = serde_json::from_str(&data_str).unwrap();
        let g = build_subgraphs(&cd, &ch, None);
        assert!(g.nodes.len() >= 20, "{name}: nodes gerados: {}", g.nodes.len());
        let m = ggg_id_map(&g, &ch);
        assert!(m.unmapped.is_empty(), "não mapeados: {:?}", m.unmapped);
        let by_id: HashMap<i64, &ClusterNode> = g.nodes.iter().map(|n| (n.id, n)).collect();
        for jd in ch["passives"]["jewel_data"].as_object().unwrap().values() {
            let sg = &jd["subgraph"];
            let Some(nodes) = sg["nodes"].as_object() else { continue };
            for (k, n) in nodes {
                if n["isMastery"].as_bool().unwrap_or(false) {
                    continue;
                }
                let id = m.ids[&k.parse::<i64>().unwrap()];
                let gen = by_id[&id];
                assert_eq!(gen.name, n["name"].as_str().unwrap(), "nome do nó {k}");
                let gname = n["group"].as_str().unwrap();
                let grp = &sg["groups"][gname];
                let (gx, gy) = (grp["x"].as_f64().unwrap(), grp["y"].as_f64().unwrap());
                assert!((gen.x - gx).hypot(gen.y - gy) > 50.0, "nó {k} fora da órbita");
                // GGG não dá x/y do nó; o centro do grupo tem de bater.
                let grp_gen = g.groups.iter().find(|x| x.proxy == as_i64(&grp["proxy"]).unwrap()).unwrap();
                assert!((grp_gen.x - gx).abs() < 1.0 && (grp_gen.y - gy).abs() < 1.0);
            }
        }
        let hx: Vec<i64> = ch["passives"]["hashes_ex"].as_array().unwrap().iter().filter_map(|v| v.as_i64()).collect();
        let t = translate_hashes_ex(Some(&cd), &ch, &hx);
        assert!(t.iter().all(|id| *id < CLUSTER_UNMAPPED_BASE), "{t:?}");
        if name == "Crabsboy" {
            assert!(t.contains(&49080), "socket aninhada alocada mapeia p/ id real");
        }
        }
    }

    /// Relink do Crabsboy numa CÓPIA da BD do utilizador: nodes de cluster
    /// ficam com ids gerados + linhas de stat; a migração de linhas antigas
    /// e o node power ao adicionar um nó de cluster funcionam.
    #[test]
    #[ignore = "precisa das DBs locais do utilizador + Admin"]
    fn crabsboy_relink_and_power() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let src = home.join(".local/share/com.exilepanel.app/exilepanel.db");
        let tmp = std::env::temp_dir().join("cluster_relink_test.db");
        let _ = std::fs::remove_file(&tmp);
        {
            let s = Connection::open(&src).unwrap();
            s.execute("VACUUM INTO ?1", [tmp.to_string_lossy().to_string()]).unwrap();
        }
        let game = game_db().unwrap();
        let mut user = Connection::open(&tmp).unwrap();
        // Migração das linhas antigas (se a cópia ainda as tiver).
        let migrated = migrate_legacy_for(&user, &game, "poe1", "Crabsboy");
        eprintln!("migrados: {migrated}");
        assert_eq!(migrate_legacy_for(&user, &game, "poe1", "Crabsboy"), 0, "2.ª migração tem de ser no-op");
        let ids: Vec<(i64, String)> = user
            .prepare("SELECT node_id, kind FROM character_passives WHERE game='poe1' AND character='Crabsboy' AND kind='cluster'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .flatten()
            .collect();
        let cd0 = ClusterData::load(&game, "poe1", "3_29").unwrap().unwrap();
        assert!(ids.iter().all(|(id, _)| *id >= CLUSTER_ID_BASE || cd0.sockets.contains_key(id)), "{ids:?}");
        // Relink completo com o código novo.
        crate::gamedata::link_saved_character(&mut user, &game, "poe1", "Crabsboy", "admin").unwrap();
        let ids: Vec<i64> = user
            .prepare("SELECT node_id FROM character_passives WHERE game='poe1' AND character='Crabsboy' AND kind='cluster'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(ids.len(), 15, "{ids:?}");
        assert!(ids.iter().all(|id| *id < CLUSTER_UNMAPPED_BASE), "{ids:?}");
        let lines: i64 = user
            .query_row(
                "SELECT COUNT(*) FROM character_mod_lines WHERE game='poe1' AND character='Crabsboy' AND owner_type='node' AND CAST(owner_id AS INTEGER) >= 65536",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(lines >= 10, "linhas de nodes de cluster: {lines}");
        // Node power: adicionar um small não alocado do cluster.
        let stats = cluster_stats_for_character(&user, &game, "poe1", "Crabsboy");
        let ch: JsonValue = serde_json::from_str(
            &user.query_row("SELECT data FROM characters WHERE game='poe1' AND name='Crabsboy'", [], |r| r.get::<_, String>(0)).unwrap(),
        )
        .unwrap();
        let cd = ClusterData::load(&game, "poe1", "3_29").unwrap().unwrap();
        let g = build_subgraphs(&cd, &ch, None);
        let cand = g
            .nodes
            .iter()
            .find(|n| n.kind == "notable" && !ids.contains(&n.id))
            .or_else(|| g.nodes.iter().find(|n| n.kind == "normal" && !ids.contains(&n.id)))
            .expect("nó livre");
        assert!(stats.contains_key(&cand.id));
        let d = crate::gamedata::node_power_compute(
            &crate::gamedata::BaseCache::default(),
            &crate::gamedata::NodeOverrideCache::default(),
            &user,
            &game,
            "poe1",
            "Crabsboy",
            &[cand.id],
            &[],
            &(None, None, None),
            0,
        )
        .unwrap();
        eprintln!("add {} {}: {:?}", cand.id, cand.name, d.iter().take(4).map(|x| (&x.stat, x.delta)).collect::<Vec<_>>());
        let rem = ids.iter().copied().find(|id| *id >= CLUSTER_ID_BASE).unwrap();
        let d2 = crate::gamedata::node_power_compute(
            &crate::gamedata::BaseCache::default(),
            &crate::gamedata::NodeOverrideCache::default(),
            &user,
            &game,
            "poe1",
            "Crabsboy",
            &[],
            &[rem],
            &(None, None, None),
            0,
        )
        .unwrap();
        eprintln!("rem {rem}: {:?}", d2.iter().take(4).map(|x| (&x.stat, x.delta)).collect::<Vec<_>>());
        assert!(!d.is_empty() || !d2.is_empty(), "delta vazio");
        let _ = std::fs::remove_file(&tmp);
    }
}
