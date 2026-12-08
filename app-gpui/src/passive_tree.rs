//! Real Passive Skill Tree — canvas único como o PoB/JS:
//! fundos de cluster → edges → ícone (clip circular) → moldura.
//! Hit-test partilhado p/ hover e p/ editar o caminho depois.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use gpui::{
    canvas, div, fill, hsla, point, prelude::*, px, size, Bounds, Corners, Hsla, PathBuilder,
    Point, RenderImage,
};
use image::RgbaImage;
use ui::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeType {
    Small,
    Notable,
    Keystone,
    Jewel,
    Mastery,
}

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub id: usize,
    /// `node_id` PoB — p/ gravar `character_passives` ao editar o caminho.
    pub pob_id: i64,
    pub x: f32,
    pub y: f32,
    pub node_type: NodeType,
    pub raw_type: String,
    pub allocated: bool,
    pub name: String,
    pub icon: Option<String>,
    pub inactive_icon: Option<String>,
    pub active_icon: Option<String>,
    /// Overlay PoE2 `{alloc,unalloc}` se existir em `art`.
    pub overlay_alloc: Option<String>,
    pub overlay_unalloc: Option<String>,
    pub asc: Option<String>,
    pub class_start_idx: Option<i64>,
    pub stats: Vec<String>,
    /// Keys pré-calculadas (evita format! por frame).
    pub icon_key_on: Option<Arc<str>>,
    pub icon_key_off: Option<Arc<str>>,
    pub frame_key_on: Option<Arc<str>>,
    pub frame_key_off: Option<Arc<str>>,
    /// --- jewels --- socket preenchido / conquistado (só p/ hover rápido).
    pub socket_jewel: Option<SocketJewelInfo>,
    pub conquered: Option<ConqueredNodeInfo>,
    /// Nó gerado por uma cluster jewel (nome da jewel, p/ tooltip).
    pub cluster_of: Option<String>,
    /// Árvore feita à mão (PoE2 1.0 antes dos dados oficiais): proveniência
    /// do nó na game DB (chave temporária, origem, confiança). `None` nas
    /// árvores importadas.
    pub data: Option<core::tree_id_map::NodeInfo>,
}

impl TreeNode {
    /// Nó sem dados oficiais nem preenchidos (só a posição do planner).
    pub fn is_placeholder(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.is_placeholder())
    }
}

/// Jewel no socket (dados p/ tooltip + ícone no canvas).
#[derive(Clone, Debug)]
pub struct SocketJewelInfo {
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub mods: Vec<String>,
    pub icon_key: Option<Arc<str>>,
    /// URL resolvida — o PNG pode chegar depois (prefetch em background).
    pub icon_url: Option<String>,
    pub radius: Option<f32>,
    pub empty: bool,
}

/// Nó conquistado por Timeless.
#[derive(Clone, Debug)]
pub struct ConqueredNodeInfo {
    /// Nome original do nó antes da conversão Timeless (ex. «Elemental
    /// Equilibrium» → «Corrupted Soul»). Usado p/ resolver keystones nomeados
    /// por outras jewels (Impossible Escape / From Nothing).
    pub original_name: String,
    pub by_jewel: String,
    pub conqueror: String,
    pub seed: i64,
    pub pending_notable: bool,
    pub pool_names: Vec<String>,
    pub legion_icon_key: Option<Arc<str>>,
}

#[derive(Clone, Debug)]
pub struct TreeConnection {
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Debug)]
struct TreeBg {
    /// Key `asset:…` em tree_sprites.
    key: Arc<str>,
    x: f32,
    y: f32,
    /// Meia-imagem (topo) + espelho em baixo — como o PoB.
    half: bool,
    /// Meia-largura/altura em unidades da árvore (já resolvido no load).
    pw: f32,
    ph: f32,
    asc: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct TreeLayout {
    pub minx: f32,
    pub miny: f32,
    pub scale: f32,
    pub pad: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub view_w: f32,
    pub view_h: f32,
}

impl Default for TreeLayout {
    fn default() -> Self {
        Self {
            minx: 0.0,
            miny: 0.0,
            scale: 1.0,
            pad: 24.0,
            pan_x: 0.0,
            pan_y: 0.0,
            origin_x: 0.0,
            origin_y: 0.0,
            view_w: 0.0,
            view_h: 0.0,
        }
    }
}

pub struct PassiveTree {
    pub nodes: Vec<TreeNode>,
    pub connections: Vec<TreeConnection>,
    pub pan: Point<f32>,
    pub zoom: f32,
    game: String,
    /// Índice de classe PoE1 (p/ `find_start` / class_start art).
    pub class_index: Option<i64>,
    /// Grafo PoB-id (caminho / dependentes no hover).
    pub graph: Arc<core::passive_path::TreeGraph>,
    /// Alocação no load (p/ botão «Repor»).
    pub imported_allocated: HashSet<i64>,
    /// Bounding box dos nós (fix no load).
    bounds_min: (f32, f32),
    bounds_size: (f32, f32),
    backgrounds: Vec<TreeBg>,
    png_bytes: Arc<HashMap<String, Vec<u8>>>,
    sprite_sizes: Arc<HashMap<String, (u32, u32)>>,
    sprite_cache: Arc<Mutex<HashMap<String, Arc<RenderImage>>>>,
    layout: Arc<Mutex<TreeLayout>>,
    /// Tamanho do viewport (px) usado por `fit_params`. 0 = fallback 1600.
    viewport_w: f32,
    viewport_h: f32,
    /// Após um load novo, recentrar e ajustar zoom ao viewport.
    fit_pending: bool,
    /// --- jewels --- resumo agregado (painel colapsável).
    pub stats_summary: Vec<String>,
    /// Mods de raio não aplicados automaticamente.
    pub radius_unhandled: Vec<String>,
    /// `jewel_icon:{x}` → URL (lazy load no paint quando a cache disco encher).
    jewel_icon_urls: Arc<HashMap<String, String>>,
    /// Nós alocáveis sem ligação (From Nothing / Controlled Metamorphosis).
    pub leap_nodes: HashSet<i64>,
    /// Anéis leap (centro em coords da árvore).
    pub leap_rings: Vec<LeapRingDraw>,
    /// Debug (`EXILEPANEL_DEBUG_TREE_HOVER`): nó a manter centrado quando o
    /// viewport real chega (o 1.º frame usa o tamanho da janela).
    center_target: Option<i64>,
    /// Versão da árvore mostrada (`tree_version` da game DB) + nome de display.
    pub version: String,
    pub version_display: Option<String>,
    /// Nós alocados na personagem que não existem nesta versão (ids de
    /// outra versão sem par no mapa) — não contam e aparecem listados.
    pub unmapped: Vec<core::tree_id_map::UnmappedNode>,
    /// Nós conhecidos desta versão sem posição (só árvores feitas à mão).
    pub known_unplaced: Vec<core::tree_id_map::UnplacedNode>,
    /// Versões da árvore na game DB (seletor do ecrã).
    pub versions: Vec<core::gamedata::TreeVersionInfo>,
}

/// Anel leap p/ o canvas (From Nothing no keystone, CM no socket).
#[derive(Clone, Debug)]
pub struct LeapRingDraw {
    pub x: f32,
    pub y: f32,
    pub inner: f32,
    pub outer: f32,
    pub from_nothing: bool,
}

fn to_arc_key(s: Option<String>) -> Option<Arc<str>> {
    s.map(Arc::from)
}

fn parse_stats(v: &serde_json::Value) -> Vec<String> {
    match v {
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn art_str(art: &serde_json::Value, field: &str) -> Option<String> {
    art.get(field)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn art_overlay(art: &serde_json::Value, which: &str) -> Option<String> {
    art.get("overlay")
        .and_then(|o| o.get(which))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn map_node_type(raw: &str) -> NodeType {
    match raw {
        "Notable" | "notable" => NodeType::Notable,
        "Keystone" | "keystone" => NodeType::Keystone,
        "Jewel" | "JewelSocket" | "jewel_socket" => NodeType::Jewel,
        "mastery" | "Mastery" => NodeType::Mastery,
        _ => NodeType::Small,
    }
}

/// Molduras PoE1 (nomes dos assets do jogo) — iguais a `FRAMES` no JS.
fn frame_asset_poe1(kind: &str, allocated: bool) -> Option<&'static str> {
    let pair = match kind {
        "normal" | "attribute" => ["PSSkillFrame", "PSSkillFrameActive"],
        "notable" => ["NotableFrameUnallocated", "NotableFrameAllocated"],
        "keystone" => ["KeystoneFrameUnallocated", "KeystoneFrameAllocated"],
        "jewel_socket" => ["JewelFrameUnallocated", "JewelFrameAllocated"],
        "ascNormal" => ["AscendancyFrameSmallNormal", "AscendancyFrameSmallAllocated"],
        "ascNotable" => ["AscendancyFrameLargeNormal", "AscendancyFrameLargeAllocated"],
        _ => return None,
    };
    Some(pair[usize::from(allocated)])
}

const POE1_CLASS_ART: [&str; 7] = [
    "centerscion",
    "centermarauder",
    "centerranger",
    "centerwitch",
    "centerduelist",
    "centertemplar",
    "centershadow",
];

const POE1_CLASSES: [&str; 7] = [
    "Scion", "Marauder", "Ranger", "Witch", "Duelist", "Templar", "Shadow",
];

fn frame_kind(n: &TreeNode) -> &str {
    if n.asc.is_some() && (n.raw_type == "normal" || n.raw_type == "notable") {
        return if n.raw_type == "notable" {
            "ascNotable"
        } else {
            "ascNormal"
        };
    }
    n.raw_type.as_str()
}

/// Meia-largura `[ícone, moldura]` dos nós PoE2, em unidades da árvore —
/// igual a `POE2_SIZES` em `src/js/passive-tree-view.js`.
fn poe2_art_half(kind: &str) -> Option<(f32, f32)> {
    Some(match kind {
        "normal" | "attribute" => (37.0, 54.0),
        "notable" => (54.0, 80.0),
        "keystone" => (82.0, 120.0),
        "jewel_socket" => (76.0, 76.0),
        "ascNormal" => (37.0, 80.0),
        "ascNotable" => (54.0, 100.0),
        "ascendancy_start" => (0.0, 50.0),
        _ => return None,
    })
}

pub fn icon_key_for(n: &TreeNode, allocated: bool, game: &str) -> Option<String> {
    if game == "poe2" {
        return n.icon.as_ref().map(|p| format!("skills:{p}"));
    }
    match n.raw_type.as_str() {
        "mastery" => {
            if allocated {
                n.active_icon
                    .as_ref()
                    .map(|p| format!("masteryActiveSelected:{p}"))
                    .or_else(|| n.icon.as_ref().map(|p| format!("mastery:{p}")))
            } else {
                n.inactive_icon
                    .as_ref()
                    .map(|p| format!("masteryInactive:{p}"))
                    .or_else(|| n.icon.as_ref().map(|p| format!("mastery:{p}")))
            }
        }
        "keystone" => n
            .icon
            .as_ref()
            .map(|p| format!("keystone{}:{p}", if allocated { "Active" } else { "Inactive" })),
        "notable" => n
            .icon
            .as_ref()
            .map(|p| format!("notable{}:{p}", if allocated { "Active" } else { "Inactive" })),
        "normal" => n
            .icon
            .as_ref()
            .map(|p| format!("normal{}:{p}", if allocated { "Active" } else { "Inactive" })),
        _ => None,
    }
}

pub fn frame_key_for(
    n: &TreeNode,
    allocated: bool,
    game: &str,
    class_index: Option<usize>,
) -> Option<String> {
    if game == "poe2" {
        if n.raw_type == "class_start" {
            return None;
        }
        if let Some(name) = if allocated {
            n.overlay_alloc.as_ref()
        } else {
            n.overlay_unalloc.as_ref()
        } {
            return Some(format!("asset:{name}"));
        }
        let kind = frame_kind(n);
        return frame_asset_poe1(kind, allocated).map(|a| format!("asset:{a}"));
    }
    match n.raw_type.as_str() {
        "class_start" => {
            let idx = n.class_start_idx.unwrap_or(-1);
            let active = class_index.map(|i| i as i64) == Some(idx);
            let name = if active && (0..7).contains(&idx) {
                POE1_CLASS_ART[idx as usize]
            } else {
                "PSStartNodeBackgroundInactive"
            };
            Some(format!("asset:{name}"))
        }
        "ascendancy_start" => Some("asset:AscendancyMiddle".into()),
        "mastery" => None,
        "jewel_socket" => frame_asset_poe1("jewel_socket", allocated).map(|a| format!("asset:{a}")),
        _ => {
            let kind = frame_kind(n);
            frame_asset_poe1(kind, allocated).map(|a| format!("asset:{a}"))
        }
    }
}

/// Resolve ascendancies visíveis: a da personagem (+ alternativa) e **todas**
/// da mesma classe base (jewels podem dar nodes de outra ascendancy da classe).
/// PoE1: Hierophant → Templar → Guardian/Hierophant/Inquisitor.
/// PoE2: Huntress3 → Ritualist → Amazon/Ritualist/Spirit Walker.
fn resolve_character_asc(
    gconn: &core::rusqlite::Connection,
    game: &str,
    class: &str,
    alternate: Option<&str>,
) -> (HashSet<String>, Option<usize>) {
    let mut visible = HashSet::new();
    let mut class_index = None;
    let mut base_class: Option<String> = None;

    let mut resolve_one = |label: &str| {
        let row: Option<(String, String, Option<String>)> = gconn
            .query_row(
                "SELECT ascendancy_id, name, class_name FROM passive_ascendancies \
                 WHERE game = ?1 AND (ascendancy_id = ?2 OR name = ?2 \
                   OR json_extract(extra, '$.internalId') = ?2) LIMIT 1",
                (game, label),
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        if let Some((id, name, class_name)) = row {
            visible.insert(id);
            visible.insert(name);
            if let Some(cn) = class_name.filter(|s| !s.is_empty()) {
                if base_class.is_none() {
                    class_index = POE1_CLASSES.iter().position(|&c| c == cn);
                    base_class = Some(cn);
                }
            }
        } else if !label.is_empty() {
            visible.insert(label.to_string());
        }
    };

    resolve_one(class);
    if let Some(alt) = alternate.filter(|s| !s.is_empty()) {
        resolve_one(alt);
    }

    // Resto da classe (nodes grantáveis por jewels / timeless / etc.).
    if let Some(cn) = base_class {
        if let Ok(mut st) = gconn.prepare(
            "SELECT ascendancy_id, name FROM passive_ascendancies \
             WHERE game = ?1 AND class_name = ?2",
        ) {
            if let Ok(rows) = st.query_map((game, &cn), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            }) {
                for row in rows.flatten() {
                    visible.insert(row.0);
                    visible.insert(row.1);
                }
            }
        }
    }

    (visible, class_index)
}

/// PNG (arte do jogo) ou JPEG (fundo da árvore 1.0) — formato pelo conteúdo.
fn decode_png_bgra(png: &[u8]) -> Option<RgbaImage> {
    let mut rgba = image::load_from_memory(png).ok()?.into_rgba8();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(rgba)
}

fn decode_png_to_render_image(png: &[u8]) -> Option<Arc<RenderImage>> {
    let rgba = decode_png_bgra(png)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

/// Topo + espelho vertical → imagem completa do cluster (PoB `half`).
fn decode_half_mirrored(png: &[u8]) -> Option<Arc<RenderImage>> {
    let top = decode_png_bgra(png)?;
    let (w, h) = (top.width(), top.height());
    let mut full = RgbaImage::new(w, h * 2);
    let row_bytes = (w as usize) * 4;
    let src = top.as_raw();
    let dst: &mut [u8] = full.as_mut();
    for y in 0..h as usize {
        let src_off = y * row_bytes;
        let top_off = y * row_bytes;
        let bot_off = ((h as usize) * 2 - 1 - y) * row_bytes;
        dst[top_off..top_off + row_bytes].copy_from_slice(&src[src_off..src_off + row_bytes]);
        dst[bot_off..bot_off + row_bytes].copy_from_slice(&src[src_off..src_off + row_bytes]);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(full)])))
}

impl PassiveTree {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            connections: Vec::new(),
            pan: Point::new(0.0, 0.0),
            zoom: 1.0,
            game: "poe1".into(),
            class_index: None,
            graph: Arc::new(core::passive_path::TreeGraph::new()),
            imported_allocated: HashSet::new(),
            bounds_min: (0.0, 0.0),
            bounds_size: (1.0, 1.0),
            backgrounds: Vec::new(),
            png_bytes: Arc::new(HashMap::new()),
            sprite_sizes: Arc::new(HashMap::new()),
            sprite_cache: Arc::new(Mutex::new(HashMap::new())),
            layout: Arc::new(Mutex::new(TreeLayout::default())),
            viewport_w: 0.0,
            viewport_h: 0.0,
            fit_pending: false,
            stats_summary: Vec::new(),
            radius_unhandled: Vec::new(),
            jewel_icon_urls: Arc::new(HashMap::new()),
            leap_nodes: HashSet::new(),
            leap_rings: Vec::new(),
            center_target: None,
            version: String::new(),
            version_display: None,
            unmapped: Vec::new(),
            known_unplaced: Vec::new(),
            versions: Vec::new(),
        }
    }

    pub fn load_from_core(game: &str, character: Option<&str>) -> Result<Self, String> {
        let gconn = core::db::open_file(crate::auth::game_db_path())
            .map_err(|e| ui::tf("Game DB unavailable: {}", &[&ui::i18n::tr(&e.to_string())]))?;
        let (tree_version, version_display, tree) = core::gamedata::load_tree(&gconn, game, false)
            .map_err(|e| ui::tf("Error loading tree: {}", &[&ui::i18n::tr(&e.to_string())]))?;
        let node_data = core::tree_id_map::node_info(&gconn, game, &tree_version);
        let mut unmapped = Vec::new();

        // Ascendancy da personagem (e alternativa, se houver) — esconde as outras.
        let mut visible_asc: HashSet<String> = HashSet::new();
        let mut class_index: Option<usize> = None;
        let mut allocated_ids: Vec<i64> = Vec::new();
        let mut character_json: Option<serde_json::Value> = None;
        if let Some(ch) = character {
            if let Ok(uconn) = core::db::open_file(crate::auth::user_db_path()) {
                // Imports antigos guardavam os ids crus da GGG (`hashes_ex`) nos
                // nodes de cluster — converte p/ os ids gerados (à PoB).
                let n = core::cluster_jewels::migrate_legacy_for(&uconn, &gconn, game, ch);
                if n > 0 {
                    eprintln!("[tree] cluster: {n} nodes migrados p/ ids gerados");
                }
                character_json = uconn
                    .query_row(
                        "SELECT data FROM characters WHERE game = ?1 AND name = ?2",
                        (game, ch),
                        |r| r.get::<_, String>(0),
                    )
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok());
                let row: Option<(String, Option<String>)> = uconn
                    .query_row(
                        "SELECT class, json_extract(data, '$.passives.alternate_ascendancy') \
                         FROM characters WHERE game = ?1 AND name = ?2",
                        (game, ch),
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .ok();
                if let Some((class, alt)) = row {
                    let (vis, idx) =
                        resolve_character_asc(&gconn, game, &class, alt.as_deref());
                    visible_asc = vis;
                    class_index = idx;
                }
                if let Ok(mut st) = uconn.prepare(
                    "SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2",
                ) {
                    allocated_ids = st
                        .query_map(core::rusqlite::params![game, ch], |r| r.get::<_, i64>(0))
                        .map(|rows| rows.filter_map(|r| r.ok()).collect())
                        .unwrap_or_default();
                }
                // Ids da versão a que a personagem está ligada → esta versão
                // (árvore feita à mão: pelo mapa da game DB; sem par = não
                // mapeado, listado à parte).
                let linked = core::gamedata::tree_version_of(&uconn, game, ch);
                let m = core::tree_id_map::map_allocations(
                    &gconn,
                    game,
                    linked.as_deref(),
                    &tree_version,
                    &allocated_ids,
                );
                allocated_ids = m.mapped;
                unmapped = m.unmapped;
            }
        }

        let mut id_map: HashMap<i64, usize> = HashMap::new();
        let mut nodes = Vec::with_capacity(tree.nodes.len() / 2);
        for n in &tree.nodes {
            // Só a árvore principal + ascendancy(s) da personagem.
            if let Some(a) = n.asc.as_deref() {
                if !visible_asc.contains(a) {
                    continue;
                }
            }
            let class_start_idx = n
                .class_start
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_i64());
            let idx = nodes.len();
            nodes.push(TreeNode {
                id: idx,
                pob_id: n.id,
                x: n.x as f32,
                y: n.y as f32,
                node_type: map_node_type(&n.node_type),
                raw_type: n.node_type.clone(),
                allocated: false,
                name: n.name.clone(),
                icon: n.icon.clone(),
                inactive_icon: art_str(&n.art, "inactiveIcon"),
                active_icon: art_str(&n.art, "activeIcon"),
                overlay_alloc: art_overlay(&n.art, "alloc"),
                overlay_unalloc: art_overlay(&n.art, "unalloc"),
                asc: n.asc.clone(),
                class_start_idx,
                stats: parse_stats(&n.stats),
                icon_key_on: None,
                icon_key_off: None,
                frame_key_on: None,
                frame_key_off: None,
                socket_jewel: None,
                conquered: None,
                cluster_of: None,
                data: node_data.get(&n.id).cloned(),
            });
            id_map.insert(n.id, idx);
        }

        // --- cluster jewels --- subgraphs gerados à PoB (sockets de expansão).
        let mut cluster_edges: Vec<(i64, i64)> = Vec::new();
        let mut cluster_bgs: Vec<TreeBg> = Vec::new();
        if let Some(cj) = character_json.as_ref() {
            if let Some(cd) = core::cluster_jewels::ClusterData::cached(&gconn, game, &tree_version) {
                let g = core::cluster_jewels::build_subgraphs(&cd, cj, None);
                for cn in &g.nodes {
                    if id_map.contains_key(&cn.id) {
                        continue;
                    }
                    let idx = nodes.len();
                    nodes.push(TreeNode {
                        id: idx,
                        pob_id: cn.id,
                        x: cn.x as f32,
                        y: cn.y as f32,
                        node_type: map_node_type(cn.kind),
                        raw_type: cn.kind.to_string(),
                        allocated: false,
                        name: cn.name.clone(),
                        icon: cn.icon.clone(),
                        inactive_icon: None,
                        active_icon: None,
                        overlay_alloc: None,
                        overlay_unalloc: None,
                        asc: None,
                        class_start_idx: None,
                        stats: cn.stats.clone(),
                        icon_key_on: None,
                        icon_key_off: None,
                        frame_key_on: None,
                        frame_key_off: None,
                        socket_jewel: None,
                        conquered: None,
                        cluster_of: Some(cn.jewel_name.clone()),
                        data: None,
                    });
                    id_map.insert(cn.id, idx);
                }
                cluster_edges = g.edges.clone();
                for grp in &g.groups {
                    let (img, half) = match grp.size_index {
                        2 => ("GroupBackgroundLargeHalfAlt", true),
                        1 => ("GroupBackgroundMediumAlt", false),
                        _ => ("GroupBackgroundSmallAlt", false),
                    };
                    cluster_bgs.push(TreeBg {
                        key: Arc::from(format!("asset:{img}")),
                        x: grp.x as f32,
                        y: grp.y as f32,
                        half,
                        pw: 0.0,
                        ph: 0.0,
                        asc: None,
                    });
                }
            }
        }

        for nid in allocated_ids {
            if let Some(&idx) = id_map.get(&nid) {
                nodes[idx].allocated = true;
            }
        }

        // Keys uma vez no load (Arc<str> — clone barato no render).
        for n in &mut nodes {
            n.icon_key_on = to_arc_key(icon_key_for(n, true, game));
            n.icon_key_off = to_arc_key(icon_key_for(n, false, game));
            n.frame_key_on = to_arc_key(frame_key_for(n, true, game, class_index));
            n.frame_key_off = to_arc_key(frame_key_for(n, false, game, class_index));
        }

        let mut connections = Vec::with_capacity(tree.edges.len());
        for e in &tree.edges {
            if let (Some(&from), Some(&to)) = (id_map.get(&e.a), id_map.get(&e.b)) {
                connections.push(TreeConnection { from, to });
            }
        }
        for (a, b) in &cluster_edges {
            if let (Some(&from), Some(&to)) = (id_map.get(a), id_map.get(b)) {
                connections.push(TreeConnection { from, to });
            }
        }

        let mut backgrounds: Vec<TreeBg> = tree
            .backgrounds
            .iter()
            .filter(|b| match b.asc.as_deref() {
                None => true,
                Some(a) => visible_asc.contains(a),
            })
            .map(|b| TreeBg {
                key: Arc::from(format!("asset:{}", b.image)),
                x: b.x as f32,
                y: b.y as f32,
                half: b.half,
                pw: if b.w > 0.0 { b.w as f32 } else { 0.0 },
                ph: if b.h > 0.0 { b.h as f32 } else { 0.0 },
                asc: b.asc.clone(),
            })
            .collect();
        backgrounds.extend(cluster_bgs);

        let mut needed: HashSet<String> = HashSet::new();
        for n in &nodes {
            if let Some(k) = &n.icon_key_on {
                needed.insert(k.to_string());
            }
            if let Some(k) = &n.icon_key_off {
                needed.insert(k.to_string());
            }
            if let Some(k) = &n.frame_key_on {
                needed.insert(k.to_string());
            }
            if let Some(k) = &n.frame_key_off {
                needed.insert(k.to_string());
            }
        }
        for b in &backgrounds {
            needed.insert(b.key.to_string());
        }
        // Molduras base (garante presença mesmo se nenhum nó daquele tipo).
        for name in [
            "PSSkillFrame",
            "PSSkillFrameActive",
            "NotableFrameUnallocated",
            "NotableFrameAllocated",
            "KeystoneFrameUnallocated",
            "KeystoneFrameAllocated",
            "JewelFrameUnallocated",
            "JewelFrameAllocated",
            "AscendancyFrameSmallNormal",
            "AscendancyFrameSmallAllocated",
            "AscendancyFrameLargeNormal",
            "AscendancyFrameLargeAllocated",
            "AscendancyMiddle",
            "PSStartNodeBackgroundInactive",
        ] {
            needed.insert(format!("asset:{name}"));
        }
        for name in POE1_CLASS_ART {
            needed.insert(format!("asset:{name}"));
        }

        let mut sprite_sizes = HashMap::new();
        let mut png_bytes = HashMap::new();
        // Sprites da arte (`art_version`) + os da própria versão (fundo da 1.0).
        if let Ok(mut st) = gconn.prepare(
            "SELECT key, w, h, png FROM tree_sprites WHERE game = ?1 AND tree_version IN (?2, ?3)",
        ) {
            if let Ok(rows) = st.query_map((game, &tree.art_version, &tree_version), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (k, w, h, png) = row;
                    if needed.contains(&k) {
                        sprite_sizes.insert(k.clone(), (w.max(0) as u32, h.max(0) as u32));
                        png_bytes.insert(k, png);
                    }
                }
            }
        }

        // Resolve tamanhos dos fundos a partir dos sprites (se a DB não trouxe w/h).
        for b in &mut backgrounds {
            if b.pw <= 0.0 || b.ph <= 0.0 {
                if let Some(&(w, h)) = sprite_sizes.get(b.key.as_ref()) {
                    b.pw = w as f32 * 1.33;
                    b.ph = h as f32 * 1.33;
                }
            }
        }

        // Fit na árvore principal (ascendancies ficam fora do enquadramento inicial).
        let (mut minx, mut miny, mut maxx, mut maxy) =
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let mut has_main = false;
        for n in &nodes {
            if n.asc.is_some() {
                continue;
            }
            has_main = true;
            minx = minx.min(n.x);
            miny = miny.min(n.y);
            maxx = maxx.max(n.x);
            maxy = maxy.max(n.y);
        }
        if !has_main {
            for n in &nodes {
                minx = minx.min(n.x);
                miny = miny.min(n.y);
                maxx = maxx.max(n.x);
                maxy = maxy.max(n.y);
            }
        }
        if !minx.is_finite() {
            minx = 0.0;
            miny = 0.0;
            maxx = 1.0;
            maxy = 1.0;
        }

        let mut graph = core::passive_path::TreeGraph::new();
        for n in &nodes {
            // Mastery de cluster: só imagem (não se aloca nem custa ponto).
            let node_type = if n.cluster_of.is_some() && n.raw_type == "mastery" {
                "only_image".to_string()
            } else {
                n.raw_type.clone()
            };
            graph.add_node(
                n.pob_id,
                core::passive_path::NodeMeta {
                    node_type,
                    asc: n.asc.clone(),
                    class_start_idx: n.class_start_idx,
                },
            );
        }
        for c in &connections {
            graph.add_edge(nodes[c.from].pob_id, nodes[c.to].pob_id);
        }

        let mut tree = PassiveTree {
            nodes,
            connections,
            pan: Point::new(0.0, 0.0),
            zoom: 1.0,
            game: game.to_string(),
            class_index: class_index.map(|i| i as i64),
            graph: Arc::new(graph),
            imported_allocated: HashSet::new(),
            bounds_min: (minx, miny),
            bounds_size: ((maxx - minx).max(1.0), (maxy - miny).max(1.0)),
            backgrounds,
            png_bytes: Arc::new(png_bytes),
            sprite_sizes: Arc::new(sprite_sizes),
            sprite_cache: Arc::new(Mutex::new(HashMap::new())),
            layout: Arc::new(Mutex::new(TreeLayout::default())),
            viewport_w: 0.0,
            viewport_h: 0.0,
            fit_pending: false,
            stats_summary: Vec::new(),
            radius_unhandled: Vec::new(),
            jewel_icon_urls: Arc::new(HashMap::new()),
            leap_nodes: HashSet::new(),
            leap_rings: Vec::new(),
            center_target: None,
            known_unplaced: core::tree_id_map::known_unplaced(&gconn, game, &tree_version),
            version: tree_version.clone(),
            version_display,
            unmapped,
            versions: core::gamedata::tree_versions(&gconn, game),
        };
        tree.remember_imported();
        // --- jewels --- sockets / timeless / raio / resumo
        if let Some(ch) = character {
            if let Err(e) = tree.attach_jewels(&gconn, game, ch) {
                eprintln!("[tree] jewels: {e}");
            }
        }
        // Debug: zoom inicial (ex. 0.6 p/ ver a árvore toda em capturas).
        if let Some(z) = std::env::var("EXILEPANEL_TREE_ZOOM")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
        {
            tree.zoom = z.clamp(0.1, 10.0);
        }
        Ok(tree)
    }

    /// URLs de ícones de jewel ainda sem ficheiro em cache (p/ prefetch + notify).
    pub fn pending_jewel_icon_urls(&self) -> Vec<String> {
        self.jewel_icon_urls
            .values()
            .filter(|u| crate::icons::cached(u).is_none())
            .cloned()
            .collect()
    }

    /// Carrega jewels da personagem, aplica Timeless e prepinta ícones.
    fn attach_jewels(
        &mut self,
        gconn: &core::rusqlite::Connection,
        game: &str,
        character: &str,
    ) -> Result<(), String> {
        let uconn = core::db::open_file(crate::auth::user_db_path())
            .map_err(|e| format!("user db: {e}"))?;
        let data_str: String = uconn
            .query_row(
                "SELECT data FROM characters WHERE game = ?1 AND name = ?2",
                (game, character),
                |r| r.get(0),
            )
            .map_err(|e| format!("character data: {e}"))?;
        let character_json: serde_json::Value =
            serde_json::from_str(&data_str).map_err(|e| e.to_string())?;
        // Sockets/raios da versão MOSTRADA (os nós desta árvore); a ligada
        // pode ser outra (personagem ainda ligada à versão anterior).
        let version = Some(self.version.clone())
            .filter(|v| !v.is_empty())
            .or_else(|| core::gamedata::tree_version_of(&uconn, game, character))
            .or_else(|| {
                gconn
                    .query_row(
                        "SELECT tree_version FROM passive_tree_versions WHERE game = ?1 ORDER BY is_latest DESC LIMIT 1",
                        [game],
                        |r| r.get::<_, String>(0),
                    )
                    .ok()
            })
            .unwrap_or_else(|| if game == "poe2" { "0_5".into() } else { "3_29".into() });

        let positions: Vec<core::tree_jewels::NodePos> = self
            .nodes
            .iter()
            .map(|n| core::tree_jewels::NodePos {
                id: n.pob_id,
                x: n.x as f64,
                y: n.y as f64,
                kind: match n.raw_type.as_str() {
                    "notable" => "notable",
                    "keystone" => "keystone",
                    "jewel_socket" => "jewel_socket",
                    "mastery" => "mastery",
                    "attribute" => "attribute",
                    "class_start" => "class_start",
                    _ => "normal",
                },
                name: n.name.clone(),
            })
            .collect();

        let cache = core::timeless::LutCache::default();
        let state = core::tree_jewels::compute_tree_jewels(
            gconn,
            Some(&uconn),
            &cache,
            game,
            &version,
            &character_json,
            &positions,
        )?;

        // Carregar sprites legion + ícones de jewel para o canvas.
        let mut png_bytes = (*self.png_bytes).clone();
        let mut sprite_sizes = (*self.sprite_sizes).clone();

        if let Ok(mut st) = gconn.prepare(
            "SELECT key, w, h, png FROM tree_sprites WHERE game = ?1 AND tree_version = 'legion'",
        ) {
            if let Ok(rows) = st.query_map([game], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (k, w, h, png) = row;
                    let key = if k.starts_with("legion:") {
                        k
                    } else {
                        format!("legion:{k}")
                    };
                    sprite_sizes.insert(key.clone(), (w.max(0) as u32, h.max(0) as u32));
                    png_bytes.insert(key, png);
                }
            }
        }

        let by_pob: HashMap<i64, usize> =
            self.nodes.iter().map(|n| (n.pob_id, n.id)).collect();

        // Prefetch: o caller (main) faz download + cx.notify(); aqui só
        // regista URLs. Se já estiverem em disco, carregamos já.

        let mut jewel_icon_urls: HashMap<String, String> = HashMap::new();
        for sock in &state.sockets {
            let Some(&idx) = by_pob.get(&sock.node_id) else {
                continue;
            };
            let info = match &sock.item {
                Some(it) => {
                    let url = it.icon.as_ref().and_then(|raw| crate::icons::resolve(raw));
                    let key_str = format!("jewel_icon:{}", sock.socket_index);
                    // Se já está em cache disco, carrega já; senão o paint resolve depois.
                    if let Some(ref u) = url {
                        jewel_icon_urls.insert(key_str.clone(), u.clone());
                        if let Some(path) = crate::icons::cached(u) {
                            if let Ok(bytes) = std::fs::read(&path) {
                                if let Ok(img) = image::load_from_memory(&bytes) {
                                    sprite_sizes
                                        .insert(key_str.clone(), (img.width(), img.height()));
                                } else {
                                    sprite_sizes.insert(key_str.clone(), (48, 48));
                                }
                                png_bytes.insert(key_str.clone(), bytes);
                            }
                        } else {
                            sprite_sizes.insert(key_str.clone(), (48, 48));
                        }
                    }
                    SocketJewelInfo {
                        name: it.name.clone(),
                        base_type: it.base_type.clone(),
                        rarity: it.rarity.clone(),
                        mods: it.mods.clone(),
                        icon_key: url.as_ref().map(|_| Arc::<str>::from(key_str)),
                        icon_url: url,
                        radius: sock.radius.map(|r| r as f32),
                        empty: false,
                    }
                }
                None => SocketJewelInfo {
                    name: String::new(),
                    base_type: String::new(),
                    rarity: "Normal".into(),
                    mods: vec![],
                    icon_key: None,
                    icon_url: None,
                    radius: sock.radius.map(|r| r as f32),
                    empty: true,
                },
            };
            if let Some(n) = self.nodes.get_mut(idx) {
                n.socket_jewel = Some(info);
            }
        }

        for (nid, c) in &state.conquered {
            let Some(&idx) = by_pob.get(nid) else {
                continue;
            };
            let legion_key = c.overlay.as_ref().and_then(|o| {
                let icon = o.icon.as_ref()?;
                let k = format!("legion:{icon}");
                if png_bytes.contains_key(&k) {
                    Some(Arc::<str>::from(k))
                } else {
                    // tenta sem prefixo / só ficheiro
                    let alt = format!("legion:{}", icon.rsplit('/').next().unwrap_or(icon));
                    png_bytes.contains_key(&alt).then(|| Arc::<str>::from(alt))
                }
            });
            if let Some(n) = self.nodes.get_mut(idx) {
                let original_name = n.name.clone();
                if let Some(o) = &c.overlay {
                    if o.replaced || o.kind.as_deref() == Some("pending_notable") {
                        if !o.name.is_empty() {
                            n.name = o.name.clone();
                        }
                        // Jewel de raio pode deixar o nó sem nada («grant nothing»).
                        if !o.stats.is_empty() || o.kind.as_deref() == Some("radius") {
                            n.stats = o.stats.clone();
                        }
                    } else if !o.added.is_empty() {
                        n.stats.extend(o.added.iter().cloned());
                    }
                    if let Some(ref lk) = legion_key {
                        n.icon_key_on = Some(lk.clone());
                        n.icon_key_off = Some(lk.clone());
                    }
                }
                if let Some(extra) = state.radius_grants.get(nid) {
                    n.stats.extend(extra.iter().cloned());
                }
                n.conquered = Some(ConqueredNodeInfo {
                    original_name,
                    by_jewel: c.jewel_name.clone(),
                    conqueror: c.conqueror.clone(),
                    seed: c.seed,
                    pending_notable: c.pending_notable,
                    pool_names: c.notable_pool.iter().map(|p| p.name.clone()).collect(),
                    legion_icon_key: legion_key,
                });
            }
        }

        // Grants de raio em nós não conquistados.
        for (nid, extra) in &state.radius_grants {
            if state.conquered.contains_key(nid) {
                continue;
            }
            if let Some(&idx) = by_pob.get(nid) {
                if let Some(n) = self.nodes.get_mut(idx) {
                    n.stats.extend(extra.iter().cloned());
                }
            }
        }

        let mut alloc_stats = Vec::new();
        for n in &self.nodes {
            if n.allocated {
                alloc_stats.extend(n.stats.iter().cloned());
            }
        }
        let mut jewel_mods = Vec::new();
        for sock in &state.sockets {
            if let Some(it) = &sock.item {
                jewel_mods.extend(it.mods.iter().cloned());
            }
        }
        self.stats_summary =
            core::tree_jewels::summarize_tree_stats(alloc_stats, jewel_mods);
        self.radius_unhandled = state.radius_unhandled;
        self.png_bytes = Arc::new(png_bytes);
        self.sprite_sizes = Arc::new(sprite_sizes);
        self.jewel_icon_urls = Arc::new(jewel_icon_urls);
        // Leap: recalcular com alocação real (hashes do load + sockets).
        self.recompute_leap_from_sockets(&state.sockets);
        Ok(())
    }

    /// Recalcula leap_nodes/rings a partir dos sockets (após alloc/desalloc).
    fn recompute_leap_from_sockets(&mut self, sockets: &[core::tree_jewels::SocketJewel]) {
        let positions: Vec<core::tree_jewels::NodePos> = self
            .nodes
            .iter()
            .map(|n| core::tree_jewels::NodePos {
                id: n.pob_id,
                x: n.x as f64,
                y: n.y as f64,
                kind: match n.raw_type.as_str() {
                    "notable" => "notable",
                    "keystone" => "keystone",
                    "jewel_socket" => "jewel_socket",
                    "mastery" => "mastery",
                    "attribute" => "attribute",
                    "class_start" => "class_start",
                    _ => "normal",
                },
                name: n.name.clone(),
            })
            .collect();
        // Keystones por nome ATUAL e ORIGINAL: um Timeless (ex. Glorious Vanity)
        // pode ter renomeado o keystone que a Impossible Escape refere.
        let keystones = core::tree_jewels::keystone_index(
            self.nodes
                .iter()
                .filter(|n| n.node_type == NodeType::Keystone)
                .map(|n| {
                    (
                        n.pob_id,
                        n.name.as_str(),
                        n.conquered.as_ref().map(|c| c.original_name.as_str()),
                    )
                }),
        );
        let alloc = self.allocated_set();
        let (leap, rings) =
            core::tree_jewels::compute_leap_state(sockets, &positions, &alloc, &keystones);
        if std::env::var_os("EXILEPANEL_DEBUG_TREE").is_some() {
            eprintln!(
                "[tree-debug] leap: {} sockets, {} keystones, {} alloc, {} nodes",
                sockets.len(),
                keystones.len(),
                alloc.len(),
                positions.len()
            );
            for s in sockets {
                let parsed = s
                    .item
                    .as_ref()
                    .map(|i| core::tree_jewels::parse_leap_mods(&i.mods));
                eprintln!(
                    "[tree-debug]  socket x={} node={} alloc={} radius={:?} item={:?} mods={:?} parsed_ks={:?} leap={:?}",
                    s.socket_index,
                    s.node_id,
                    alloc.contains(&s.node_id),
                    s.radius,
                    s.item.as_ref().map(|i| i.name.as_str()),
                    s.item.as_ref().map(|i| &i.mods),
                    parsed.as_ref().and_then(|p| p.from_nothing_keystone.clone()),
                    parsed.as_ref().map(|p| p.intuitive_leap),
                );
            }
            eprintln!(
                "[tree-debug]  leap_nodes={} rings={:?}",
                leap.len(),
                rings.iter().map(|r| (r.center_id, r.outer, r.label.clone())).collect::<Vec<_>>()
            );
        }
        self.leap_nodes = leap;
        self.leap_rings = rings
            .into_iter()
            .map(|r| LeapRingDraw {
                x: r.x as f32,
                y: r.y as f32,
                inner: r.inner as f32,
                outer: r.outer as f32,
                from_nothing: r.label == "From Nothing",
            })
            .collect();
    }

    /// Reconstroi sockets a partir do estado nos nós e recalcula leap.
    pub fn refresh_leap(&mut self) {
        let mut sockets = Vec::new();
        for n in &self.nodes {
            let Some(sj) = &n.socket_jewel else {
                continue;
            };
            // socket_index no icon_key «jewel_icon:{x}»
            let socket_index = sj
                .icon_key
                .as_ref()
                .and_then(|k| k.strip_prefix("jewel_icon:"))
                .and_then(|s| s.parse().ok())
                .unwrap_or(-1);
            sockets.push(core::tree_jewels::SocketJewel {
                socket_index,
                node_id: n.pob_id,
                radius: sj.radius.map(|r| r as f64),
                item: if sj.empty {
                    None
                } else {
                    Some(core::tree_jewels::JewelItem {
                        name: sj.name.clone(),
                        base_type: sj.base_type.clone(),
                        rarity: sj.rarity.clone(),
                        icon: sj.icon_url.clone(),
                        mods: sj.mods.clone(),
                    })
                },
            });
        }
        self.recompute_leap_from_sockets(&sockets);
    }

    pub fn allocated_set(&self) -> HashSet<i64> {
        self.nodes
            .iter()
            .filter(|n| n.allocated)
            .map(|n| n.pob_id)
            .collect()
    }

    /// `(pob_ids do caminho, índices locais, is_add)`.
    pub fn hover_path(&self, local_idx: usize) -> Option<(Vec<i64>, Vec<usize>, bool)> {
        let n = self.nodes.get(local_idx)?;
        let alloc = self.allocated_set();
        let start =
            core::passive_path::find_start(&self.graph, &alloc, self.class_index);
        let is_add = !n.allocated;
        let pob_ids = if is_add {
            core::passive_path::add_path_ex(&self.graph, &alloc, n.pob_id, &self.leap_nodes)
        } else {
            core::passive_path::remove_dependents_ex(
                &self.graph,
                &alloc,
                start,
                n.pob_id,
                &self.leap_nodes,
            )
        };
        let by_pob: HashMap<i64, usize> =
            self.nodes.iter().map(|x| (x.pob_id, x.id)).collect();
        let local: Vec<usize> = pob_ids
            .iter()
            .filter_map(|id| by_pob.get(id).copied())
            .collect();
        Some((pob_ids, local, is_add))
    }

    /// Meia-largura/altura em unidades da árvore (= px * 1.33, como o PoB).
    fn half_units(&self, key: &str) -> (f32, f32) {
        self.sprite_sizes
            .get(key)
            .map(|&(w, h)| (w as f32 * 1.33, h as f32 * 1.33))
            .unwrap_or((0.0, 0.0))
    }

    /// Meia-largura/altura da arte de um nó, em unidades da árvore. PoE1:
    /// tamanho do sprite × 1.33 (como o PoB). PoE2: tamanho fixo por tipo
    /// (`POE2_SIZES` no JS) — os sprites PoE2 são maiores que o desenho e com
    /// ×1.33 as molduras chocavam com as dos vizinhos.
    fn art_half_units(&self, n: &TreeNode, key: &str, frame: bool) -> (f32, f32) {
        if self.game == "poe2" {
            if let Some((icon, fr)) = poe2_art_half(frame_kind(n)) {
                let v = if frame { fr } else { icon };
                return (v, v);
            }
        }
        self.half_units(key)
    }

    fn fallback_dot_size(n: &TreeNode) -> f32 {
        match n.node_type {
            NodeType::Keystone => 16.0,
            NodeType::Notable | NodeType::Jewel | NodeType::Mastery => 11.0,
            NodeType::Small => 5.0,
        }
    }

    /// Raio de hit sem decodificar imagens (só consulta `sprite_sizes`).
    fn hit_radius_px(&self, n: &TreeNode, scale: f32) -> f32 {
        let mut r = Self::fallback_dot_size(n) * 0.5;
        let icon = if n.allocated {
            n.icon_key_on.as_deref()
        } else {
            n.icon_key_off.as_deref()
        };
        if let Some(k) = icon {
            let (hw, _) = self.art_half_units(n, k, false);
            if hw > 0.0 {
                r = r.max(hw * scale);
            }
        }
        let frame = if n.allocated {
            n.frame_key_on.as_deref()
        } else {
            n.frame_key_off.as_deref()
        };
        if let Some(k) = frame {
            let (hw, hh) = self.art_half_units(n, k, true);
            if hw > 0.0 {
                r = r.max(hw.max(hh) * scale);
            }
        }
        r
    }

    fn fit_params(&self) -> (f32, f32, f32, f32) {
        let (minx, miny) = self.bounds_min;
        let (w, h) = self.bounds_size;
        let pad = 24.0;
        let vw = if self.viewport_w > 1.0 { self.viewport_w } else { 1600.0 };
        let vh = if self.viewport_h > 1.0 { self.viewport_h } else { 1600.0 };
        let aw = (vw - 2.0 * pad).max(1.0);
        let ah = (vh - 2.0 * pad).max(1.0);
        let bw = w.max(1.0);
        let bh = h.max(1.0);
        let scale = (aw / bw).min(ah / bh) * self.zoom.max(0.05);
        (minx, miny, scale, pad)
    }

    /// Define o tamanho do viewport (px). Devolve true se mudou.
    pub fn set_viewport(&mut self, w: f32, h: f32) -> bool {
        let w = w.max(1.0);
        let h = h.max(1.0);
        if (self.viewport_w - w).abs() < 0.5 && (self.viewport_h - h).abs() < 0.5 {
            return false;
        }
        self.viewport_w = w;
        self.viewport_h = h;
        if let Some(id) = self.center_target {
            self.fit_pending = false;
            let _ = self.center_on_pob_id(id);
        }
        true
    }

    pub fn mark_fit_pending(&mut self) {
        self.fit_pending = true;
    }

    pub fn clear_fit_pending(&mut self) {
        self.fit_pending = false;
    }

    /// Tamanho do canvas na última pintura (se já houver).
    pub fn painted_viewport(&self) -> Option<(f32, f32)> {
        let lay = self.layout.lock().ok()?;
        if lay.view_w > 2.0 && lay.view_h > 2.0 {
            Some((lay.view_w, lay.view_h))
        } else {
            None
        }
    }

    /// Se `fit_pending` e o viewport for conhecido: zoom 1 (salvo env) e centra.
    pub fn apply_fit_if_pending(&mut self) {
        if !self.fit_pending || self.viewport_w < 2.0 || self.viewport_h < 2.0 {
            return;
        }
        self.fit_pending = false;
        if std::env::var("EXILEPANEL_TREE_ZOOM")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .is_none()
        {
            self.zoom = 1.0;
        }
        let (_, _, scale, pad) = self.fit_params();
        let used_w = self.bounds_size.0 * scale + 2.0 * pad;
        let used_h = self.bounds_size.1 * scale + 2.0 * pad;
        self.pan.x = (self.viewport_w - used_w) * 0.5;
        self.pan.y = (self.viewport_h - used_h) * 0.5;
    }

    /// Centra a vista num nó (pob_id). Devolve o índice local se encontrado.
    pub fn center_on_pob_id(&mut self, pob_id: i64) -> Option<usize> {
        let idx = self.nodes.iter().position(|n| n.pob_id == pob_id)?;
        self.center_target = Some(pob_id);
        let n = &self.nodes[idx];
        let (minx, miny, scale, pad) = self.fit_params();
        if scale <= 1e-6 {
            return Some(idx);
        }
        let sx = (n.x - minx) * scale + pad;
        let sy = (n.y - miny) * scale + pad;
        // `viewport_w` pode ainda ser 0 (nunca definido): usar o tamanho da
        // última pintura, senão o nó ia parar ao canto (0,0) do canvas.
        let (vw, vh) = if self.viewport_w > 1.0 && self.viewport_h > 1.0 {
            (self.viewport_w, self.viewport_h)
        } else {
            self.painted_viewport().unwrap_or((1600.0, 1600.0))
        };
        self.pan.x = vw * 0.5 - sx;
        self.pan.y = vh * 0.5 - sy;
        Some(idx)
    }

    /// Origem do canvas em coords de janela (p/ tooltip local).
    pub fn canvas_origin(&self) -> (f32, f32) {
        self.layout
            .lock()
            .map(|l| (l.origin_x, l.origin_y))
            .unwrap_or((0.0, 0.0))
    }

    /// Zoom centrado no rato (mantém o ponto da árvore sob o cursor).
    pub fn zoom_at_screen(&mut self, screen_x: f32, screen_y: f32, factor: f32) {
        let (ox, oy) = self.canvas_origin();
        let lx = screen_x - ox;
        let ly = screen_y - oy;
        let (_, _, old_scale, pad) = self.fit_params();
        if old_scale <= 1e-6 {
            self.zoom = (self.zoom * factor).clamp(0.1, 10.0);
            return;
        }
        // Ponto da árvore sob o cursor (antes do zoom).
        let ux = (lx - pad - self.pan.x) / old_scale;
        let uy = (ly - pad - self.pan.y) / old_scale;
        self.zoom = (self.zoom * factor).clamp(0.1, 10.0);
        let (_, _, new_scale, pad) = self.fit_params();
        // Reposiciona o pan para o mesmo ponto ficar em (lx, ly).
        self.pan.x = lx - pad - ux * new_scale;
        self.pan.y = ly - pad - uy * new_scale;
    }

    pub fn hit_test_screen(&self, screen_x: f32, screen_y: f32) -> Option<usize> {
        let lay = self.layout.lock().ok()?.clone();
        let (minx, miny, scale, pad) = self.fit_params();
        if scale <= 0.0 {
            return None;
        }
        let lx = screen_x - lay.origin_x;
        let ly = screen_y - lay.origin_y;
        let mut best: Option<(usize, f32)> = None;
        for n in &self.nodes {
            let cx = (n.x - minx) * scale + pad + self.pan.x;
            let cy = (n.y - miny) * scale + pad + self.pan.y;
            let r = self.hit_radius_px(n, scale);
            let dx = lx - cx;
            let dy = ly - cy;
            let d2 = dx * dx + dy * dy;
            if d2 <= r * r && best.map(|(_, bd)| d2 < bd).unwrap_or(true) {
                best = Some((n.id, d2));
            }
        }
        best.map(|(id, _)| id)
    }

    pub fn set_allocated(&mut self, idx: usize, on: bool) {
        if let Some(n) = self.nodes.get_mut(idx) {
            n.allocated = on;
        }
    }

    pub fn toggle_allocated(&mut self, idx: usize) {
        if let Some(n) = self.nodes.get_mut(idx) {
            n.allocated = !n.allocated;
        }
    }

    /// Guarda a alocação atual como «importada» (Repor).
    pub fn remember_imported(&mut self) {
        self.imported_allocated = self.allocated_set();
    }

    /// `(usados main, usados ascendancy)`.
    pub fn point_counts(&self) -> (usize, usize) {
        core::passive_path::count_points(&self.graph, &self.allocated_set())
    }

    /// Ascendancies presentes nos nós carregados (= visíveis).
    pub fn visible_asc_set(&self) -> HashSet<String> {
        self.nodes
            .iter()
            .filter_map(|n| n.asc.clone())
            .collect()
    }

    /// Clique: aloca caminho inteiro **ou** desaloca nó + órfãos.
    /// Nunca desaloca `class_start`. Devolve `(added, removed)` pob_ids.
    pub fn click_allocate(&mut self, idx: usize) -> Option<(Vec<i64>, Vec<i64>)> {
        let n = self.nodes.get(idx)?;
        if n.raw_type == "class_start" {
            return None;
        }
        let alloc = self.allocated_set();
        let start =
            core::passive_path::find_start(&self.graph, &alloc, self.class_index);
        let by_pob: HashMap<i64, usize> =
            self.nodes.iter().map(|x| (x.pob_id, x.id)).collect();

        if n.allocated {
            // Nunca desalocar o start da classe.
            if Some(n.pob_id) == start {
                return None;
            }
            let dep = core::passive_path::remove_dependents_ex(
                &self.graph,
                &alloc,
                start,
                n.pob_id,
                &self.leap_nodes,
            );
            let mut removed: Vec<i64> = dep
                .into_iter()
                .filter(|id| Some(*id) != start)
                .collect();
            for id in &removed {
                if let Some(&li) = by_pob.get(id) {
                    if let Some(node) = self.nodes.get_mut(li) {
                        node.allocated = false;
                    }
                }
            }
            // Socket/jewel removido → leap encolhe → órfãos soltos.
            self.refresh_leap();
            let start2 =
                core::passive_path::find_start(&self.graph, &self.allocated_set(), self.class_index);
            let extra = core::passive_path::prune_unreachable(
                &self.graph,
                &self.allocated_set(),
                start2,
                &self.leap_nodes,
            );
            for id in &extra {
                if let Some(&li) = by_pob.get(id) {
                    if let Some(node) = self.nodes.get_mut(li) {
                        node.allocated = false;
                    }
                }
            }
            removed.extend(extra);
            Some((Vec::new(), removed))
        } else {
            let path = core::passive_path::add_path_ex(
                &self.graph,
                &alloc,
                n.pob_id,
                &self.leap_nodes,
            );
            let mut added = Vec::new();
            for id in path {
                if alloc.contains(&id) {
                    continue;
                }
                if let Some(&li) = by_pob.get(&id) {
                    if let Some(node) = self.nodes.get_mut(li) {
                        if !node.allocated {
                            node.allocated = true;
                            added.push(id);
                        }
                    }
                }
            }
            // Socket alocado pode activar leap.
            self.refresh_leap();
            Some((added, Vec::new()))
        }
    }

    /// Volta à alocação do load. Devolve `(added, removed)` vs estado anterior.
    pub fn reset_to_imported(&mut self) -> (Vec<i64>, Vec<i64>) {
        let want = self.imported_allocated.clone();
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for n in &mut self.nodes {
            let should = want.contains(&n.pob_id);
            if n.allocated && !should {
                n.allocated = false;
                removed.push(n.pob_id);
            } else if !n.allocated && should {
                n.allocated = true;
                added.push(n.pob_id);
            }
        }
        (added, removed)
    }

    /// `preview`: índices locais a realçar + `true`=alocar / `false`=remover.
    /// `power_heat`: `(idx local, valor)` — positivo=ganho (verde), alocado
    /// usa valor positivo = «quanto perdes» (laranja). Intensidade ∝ |v|/max.
    pub fn render(
        &self,
        th: &Theme,
        preview: Option<&(Vec<usize>, bool)>,
        power_heat: Option<&[(usize, f32)]>,
    ) -> impl IntoElement {
        let (minx, miny, scale, pad) = self.fit_params();
        let panx = self.pan.x;
        let pany = self.pan.y;
        // LOD: zoomed-out → só dots/edges (como `detailed` no JS).
        let draw_sprites = scale > 0.045;
        let draw_bgs = scale > 0.035;

        let preview_set: HashSet<usize> = preview
            .map(|(ids, _)| ids.iter().copied().collect())
            .unwrap_or_default();
        let preview_add = preview.map(|(_, a)| *a).unwrap_or(true);
        // Verde ganho / vermelho perda (Tauri).
        let preview_col = if preview_add {
            hsla(0.36, 0.72, 0.55, 0.95) // #5ae66e
        } else {
            hsla(0.02, 0.85, 0.55, 0.95) // #f05046
        };

        let mut edge_lines: Vec<(f32, f32, f32, f32, bool, bool)> =
            Vec::with_capacity(self.connections.len());
        for c in &self.connections {
            if c.from >= self.nodes.len() || c.to >= self.nodes.len() {
                continue;
            }
            let a = &self.nodes[c.from];
            let b = &self.nodes[c.to];
            let in_a = preview_set.contains(&c.from);
            let in_b = preview_set.contains(&c.to);
            let alloc_a = a.allocated;
            let alloc_b = b.allocated;
            // Como o JS: alocar = ligações do caminho (+ âncora alocada);
            // remover = arestas que ficam desligadas.
            let in_preview = if preview_add {
                (in_a || in_b)
                    && (in_a || alloc_a)
                    && (in_b || alloc_b)
            } else {
                (in_a && (in_b || alloc_b)) || (in_b && (in_a || alloc_a))
            };
            edge_lines.push((
                (a.x - minx) * scale + pad + panx,
                (a.y - miny) * scale + pad + pany,
                (b.x - minx) * scale + pad + panx,
                (b.y - miny) * scale + pad + pany,
                a.allocated && b.allocated,
                in_preview && !preview_set.is_empty(),
            ));
        }

        // Fundos já filtrados no load (main + ascendancy da personagem).
        let mut bgs: Vec<(f32, f32, f32, f32, Arc<str>, bool)> = Vec::new();
        {
            for b in &self.backgrounds {
                if b.pw <= 0.0 || b.ph <= 0.0 {
                    continue;
                }
                // Fundo da árvore inteira (1.0): desenha-se sempre que se vê.
                if !draw_bgs && b.pw * scale < 300.0 {
                    continue;
                }
                let sx = (b.x - minx) * scale + pad + panx;
                let sy = (b.y - miny) * scale + pad + pany;
                bgs.push((sx, sy, b.pw, b.ph, b.key.clone(), b.half));
            }
        }

        // Heatmap: mapa idx→valor; escala = percentil 95 (não o max).
        let heat_map: HashMap<usize, f32> = power_heat
            .map(|rows| rows.iter().copied().collect())
            .unwrap_or_default();
        let heat_vals: Vec<f32> = heat_map.values().copied().collect();
        let heat_scale = core::tree_scan::heat_percentile_scale(&heat_vals, 95.0);

        // (cx, cy, sz, color, icon_key, frame_key, jewel_ik, ring, heat,
        //  meia-largura do ícone, meia-largura/altura da moldura — unidades da árvore)
        let mut node_dots: Vec<(
            f32,
            f32,
            f32,
            Hsla,
            Option<Arc<str>>,
            Option<Arc<str>>,
            Option<Arc<str>>,
            bool,
            Option<Hsla>,
            f32,
            (f32, f32),
            bool,
        )> = Vec::with_capacity(self.nodes.len());
        for n in &self.nodes {
            let sz = Self::fallback_dot_size(n);
            let base = match n.node_type {
                NodeType::Keystone => th.c_rare,
                NodeType::Notable => th.c_magic,
                NodeType::Jewel => th.c_currency,
                NodeType::Mastery => th.c_unique,
                NodeType::Small => th.ramp_3,
            };
            let color = if n.allocated { th.ok } else { base };
            let cx = (n.x - minx) * scale + pad + panx;
            let cy = (n.y - miny) * scale + pad + pany;
            let (mut ik, mut fk) = if draw_sprites {
                if n.allocated {
                    (n.icon_key_on.clone(), n.frame_key_on.clone())
                } else {
                    (n.icon_key_off.clone(), n.frame_key_off.clone())
                }
            } else {
                (None, None)
            };
            // Jewel icon fica separado (pinta por cima do frame).
            let jewel_ik = if draw_sprites {
                n.socket_jewel
                    .as_ref()
                    .filter(|s| !s.empty)
                    .and_then(|s| s.icon_key.clone())
            } else {
                None
            };
            let ring = preview_set.contains(&n.id);
            // --- power heatmap ---
            let heat = if heat_scale > 0.0 {
                heat_map.get(&n.id).and_then(|&pv| {
                    if pv == 0.0 {
                        return None;
                    }
                    let a = core::tree_scan::heat_alpha(pv.abs(), heat_scale);
                    if a <= 0.0 {
                        return None;
                    }
                    // Alocado: laranja. Não alocado: verde ganho / vermelho perda.
                    Some(if n.allocated {
                        hsla(0.08, 0.95, 0.55, a)
                    } else if pv > 0.0 {
                        hsla(0.36, 0.72, 0.55, a)
                    } else {
                        hsla(0.02, 0.85, 0.55, a)
                    })
                })
            } else {
                None
            };
            // PoE2: o início de ascendância não desenha ícone (meia-largura 0).
            if self.game == "poe2"
                && poe2_art_half(frame_kind(n)).is_some_and(|(i, _)| i <= 0.0)
            {
                ik = None;
            }
            // Placeholder (árvore 1.0 sem dados): a arte do nó já está no
            // fundo — só um anel fino; alocado leva a moldura de alocado.
            let placeholder = n.is_placeholder();
            if placeholder {
                ik = None;
                if !n.allocated {
                    fk = None;
                }
            }
            let icon_hw = ik
                .as_deref()
                .map(|k| self.art_half_units(n, k, false).0)
                .unwrap_or(0.0);
            let frame_h = fk
                .as_deref()
                .map(|k| self.art_half_units(n, k, true))
                .unwrap_or((0.0, 0.0));
            node_dots.push((cx, cy, sz, color, ik, fk, jewel_ik, ring, heat, icon_hw, frame_h, placeholder && !n.allocated));
        }

        // --- jewels --- anéis de raio (sempre ténues) + anéis de conquistado + leap
        let mut radius_rings: Vec<(f32, f32, f32)> = Vec::new();
        let mut conquered_rings: Vec<(f32, f32, f32)> = Vec::new();
        for n in &self.nodes {
            let cx = (n.x - minx) * scale + pad + panx;
            let cy = (n.y - miny) * scale + pad + pany;
            if let Some(sj) = &n.socket_jewel {
                // From Nothing / Impossible Escape: raio vai no keystone
                // (leap_rings), não no socket. PoE1 = «Passive Skills in Radius of».
                let skip_socket_ring = core::tree_jewels::parse_leap_mods(&sj.mods)
                    .from_nothing_keystone
                    .is_some();
                if !skip_socket_ring {
                    if let Some(r) = sj.radius {
                        if r > 0.0 {
                            radius_rings.push((cx, cy, r * scale));
                        }
                    }
                }
            }
            if n.conquered.is_some() {
                let rr = (Self::fallback_dot_size(n) * 0.9).max(7.0);
                conquered_rings.push((cx, cy, rr));
            }
        }
        let mut leap_draw: Vec<(f32, f32, f32, f32, bool)> = Vec::new();
        for r in &self.leap_rings {
            let cx = (r.x - minx) * scale + pad + panx;
            let cy = (r.y - miny) * scale + pad + pany;
            leap_draw.push((cx, cy, r.inner * scale, r.outer * scale, r.from_nothing));
        }
        let radius_col = hsla(0.55, 0.35, 0.55, 0.22);
        let leap_fn_col = hsla(0.78, 0.65, 0.55, 0.55); // violeta distinto
        let leap_cm_col = hsla(0.45, 0.55, 0.50, 0.50);
        let conquered_col = hsla(0.08, 0.85, 0.55, 0.75);
        let placeholder_col = Hsla { a: 0.55, ..th.ramp_3 };

        let line_col = th.line_1;
        let alloc_col = th.ok;
        let layout = self.layout.clone();
        let png_bytes = self.png_bytes.clone();
        let sprite_cache = self.sprite_cache.clone();
        let jewel_icon_urls = self.jewel_icon_urls.clone();

        let scene = canvas(
            move |_b, _w, _a| {},
            move |bounds, _s, window, _a| {
                let o = bounds.origin;
                if let Ok(mut lay) = layout.lock() {
                    *lay = TreeLayout {
                        minx,
                        miny,
                        scale,
                        pad,
                        pan_x: panx,
                        pan_y: pany,
                        origin_x: f32::from(o.x),
                        origin_y: f32::from(o.y),
                        view_w: f32::from(bounds.size.width),
                        view_h: f32::from(bounds.size.height),
                    };
                }
                let vw = f32::from(bounds.size.width);
                let vh = f32::from(bounds.size.height);
                let m = 64.0_f32;
                let vis = |x: f32, y: f32| x >= -m && x <= vw + m && y >= -m && y <= vh + m;

                let get_spr = |key: &str| -> Option<Arc<RenderImage>> {
                    if let Ok(cache) = sprite_cache.lock() {
                        if let Some(img) = cache.get(key) {
                            return Some(img.clone());
                        }
                    }
                    let png = png_bytes.get(key).cloned().or_else(|| {
                        // --- jewels --- ícone chegou à cache disco após o load
                        let url = jewel_icon_urls.get(key)?;
                        let path = crate::icons::cached(url)?;
                        std::fs::read(path).ok()
                    })?;
                    let img = decode_png_to_render_image(&png)?;
                    if let Ok(mut cache) = sprite_cache.lock() {
                        cache.insert(key.to_string(), img.clone());
                    }
                    Some(img)
                };
                let get_half = |key: &str| -> Option<Arc<RenderImage>> {
                    let cache_key = format!("{key}#vmirror");
                    if let Ok(cache) = sprite_cache.lock() {
                        if let Some(img) = cache.get(&cache_key) {
                            return Some(img.clone());
                        }
                    }
                    let png = png_bytes.get(key)?;
                    let img = decode_half_mirrored(png)?;
                    if let Ok(mut cache) = sprite_cache.lock() {
                        cache.insert(cache_key, img.clone());
                    }
                    Some(img)
                };

                // 1) Fundos de cluster
                for (cx, cy, pw, ph, key, half) in &bgs {
                    let w = *pw * scale;
                    let h = *ph * scale;
                    // Visível se a caixa toca o viewport (o centro de um fundo
                    // grande pode estar fora).
                    if *cx + w < -m || *cx - w > vw + m || *cy + h < -m || *cy - h > vh + m {
                        continue;
                    }
                    let (img, bw, bh) = if *half {
                        match get_half(key) {
                            Some(img) => (img, w * 2.0, h * 4.0),
                            None => continue,
                        }
                    } else {
                        match get_spr(key) {
                            Some(img) => (img, w * 2.0, h * 2.0),
                            None => continue,
                        }
                    };
                    let b = Bounds::new(
                        point(o.x + px(*cx - bw * 0.5), o.y + px(*cy - bh * 0.5)),
                        size(px(bw), px(bh)),
                    );
                    let _ = window.paint_image(b, b, Corners::all(px(0.0)), img, 0, false);
                }

                // 2) Edges (+ preview do caminho)
                let mut pb_norm = PathBuilder::stroke(px(1.0));
                let mut pb_alloc = PathBuilder::stroke(px(2.0));
                let mut pb_prev = PathBuilder::stroke(px(3.0));
                for (ax, ay, bx, by, both, prev) in &edge_lines {
                    if !(vis(*ax, *ay) || vis(*bx, *by)) {
                        continue;
                    }
                    let pb = if *prev {
                        &mut pb_prev
                    } else if *both {
                        &mut pb_alloc
                    } else {
                        &mut pb_norm
                    };
                    pb.move_to(point(o.x + px(*ax), o.y + px(*ay)));
                    pb.line_to(point(o.x + px(*bx), o.y + px(*by)));
                }
                if let Ok(p) = pb_norm.build() {
                    window.paint_path(p, line_col);
                }
                if let Ok(p) = pb_alloc.build() {
                    window.paint_path(p, alloc_col);
                }
                if let Ok(p) = pb_prev.build() {
                    window.paint_path(p, preview_col);
                }

                // --- jewels --- anéis de raio (sob os nós) + leap (keystone/CM)
                for (cx, cy, rr) in &radius_rings {
                    if !vis(*cx, *cy) || *rr < 2.0 {
                        continue;
                    }
                    let mut pb = PathBuilder::stroke(px(1.5));
                    const SEG: i32 = 48;
                    for i in 0..=SEG {
                        let a = (i as f32 / SEG as f32) * std::f32::consts::TAU;
                        let x = o.x + px(*cx + *rr * a.cos());
                        let y = o.y + px(*cy + *rr * a.sin());
                        if i == 0 {
                            pb.move_to(point(x, y));
                        } else {
                            pb.line_to(point(x, y));
                        }
                    }
                    if let Ok(p) = pb.build() {
                        window.paint_path(p, radius_col);
                    }
                }
                for (cx, cy, inner, outer, from_nothing) in &leap_draw {
                    if !vis(*cx, *cy) || *outer < 2.0 {
                        continue;
                    }
                    let col = if *from_nothing {
                        leap_fn_col
                    } else {
                        leap_cm_col
                    };
                    for &(rr, w) in &[(*outer, 2.0_f32), (*inner, 1.5_f32)] {
                        if rr < 2.0 {
                            continue;
                        }
                        let mut pb = PathBuilder::stroke(px(w));
                        const SEG: i32 = 56;
                        for i in 0..=SEG {
                            let a = (i as f32 / SEG as f32) * std::f32::consts::TAU;
                            let x = o.x + px(*cx + rr * a.cos());
                            let y = o.y + px(*cy + rr * a.sin());
                            if i == 0 {
                                pb.move_to(point(x, y));
                            } else {
                                pb.line_to(point(x, y));
                            }
                        }
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, col);
                        }
                    }
                }

                // 3) Ícones + molduras + jewel por cima + anel heatmap + preview
                for (cx, cy, sz, color, icon_key, frame_key, jewel_ik, ring, heat, icon_hw, frame_h, ph_ring) in
                    &node_dots
                {
                    if !vis(*cx, *cy) {
                        continue;
                    }
                    if *ph_ring {
                        let rr = (sz * 0.6).max(3.0);
                        let mut pb = PathBuilder::stroke(px(1.0));
                        const SEG: i32 = 16;
                        for i in 0..=SEG {
                            let a = (i as f32 / SEG as f32) * std::f32::consts::TAU;
                            let x = o.x + px(*cx + rr * a.cos());
                            let y = o.y + px(*cy + rr * a.sin());
                            if i == 0 {
                                pb.move_to(point(x, y));
                            } else {
                                pb.line_to(point(x, y));
                            }
                        }
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, placeholder_col);
                        }
                    }
                    let mut drew = false;
                    let mut frame_r = sz * 0.7;
                    if let Some(k) = icon_key {
                        if let Some(img) = get_spr(k) {
                            let hw = *icon_hw;
                            let diam = if hw > 0.0 {
                                (hw * 2.0 * scale).max(4.0)
                            } else {
                                *sz
                            };
                            let r = diam * 0.5;
                            let b = Bounds::new(
                                point(o.x + px(*cx - r), o.y + px(*cy - r)),
                                size(px(diam), px(diam)),
                            );
                            let _ = window.paint_image(
                                b,
                                b,
                                Corners::all(px(r)),
                                img,
                                0,
                                false,
                            );
                            drew = true;
                            frame_r = frame_r.max(r);
                        }
                    }
                    if let Some(k) = frame_key {
                        if let Some(img) = get_spr(k) {
                            let (hw, hh) = *frame_h;
                            let (fw, fh) = if hw > 0.0 {
                                ((hw * 2.0 * scale).max(4.0), (hh * 2.0 * scale).max(4.0))
                            } else {
                                let s = *sz * 1.4;
                                (s, s)
                            };
                            let b = Bounds::new(
                                point(o.x + px(*cx - fw * 0.5), o.y + px(*cy - fh * 0.5)),
                                size(px(fw), px(fh)),
                            );
                            let _ = window.paint_image(
                                b,
                                b,
                                Corners::all(px(0.0)),
                                img,
                                0,
                                false,
                            );
                            drew = true;
                            frame_r = frame_r.max(fw.max(fh) * 0.5);
                        }
                    }
                    // Jewel: por cima do frame, grande o suficiente dentro do socket.
                    if let Some(k) = jewel_ik {
                        if let Some(img) = get_spr(k) {
                            let diam = (frame_r * 1.55).max(sz * 1.2).max(10.0);
                            let r = diam * 0.5;
                            let b = Bounds::new(
                                point(o.x + px(*cx - r), o.y + px(*cy - r)),
                                size(px(diam), px(diam)),
                            );
                            let _ = window.paint_image(
                                b,
                                b,
                                Corners::all(px(r)),
                                img,
                                0,
                                false,
                            );
                            drew = true;
                            frame_r = frame_r.max(r);
                        }
                    }
                    if !drew && !*ph_ring {
                        let r = sz * 0.5;
                        let b = Bounds::new(
                            point(o.x + px(*cx - r), o.y + px(*cy - r)),
                            size(px(*sz), px(*sz)),
                        );
                        let mut q = fill(b, *color);
                        q.corner_radii = Corners::all(px(r));
                        window.paint_quad(q);
                        frame_r = r;
                    }
                    // Heatmap: anel (stroke) FORA do ícone — não tapa o sprite.
                    if let Some(hc) = heat {
                        let rr = frame_r + 3.0;
                        let mut pb = PathBuilder::stroke(px(2.5));
                        const SEG: i32 = 24;
                        for i in 0..=SEG {
                            let a = (i as f32 / SEG as f32) * std::f32::consts::TAU;
                            let x = o.x + px(*cx + rr * a.cos());
                            let y = o.y + px(*cy + rr * a.sin());
                            if i == 0 {
                                pb.move_to(point(x, y));
                            } else {
                                pb.line_to(point(x, y));
                            }
                        }
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, *hc);
                        }
                    }
                    if *ring {
                        let rr = (sz * 0.75).max(6.0);
                        let mut pb = PathBuilder::stroke(px(2.5));
                        const SEG: i32 = 20;
                        for i in 0..=SEG {
                            let a = (i as f32 / SEG as f32) * std::f32::consts::TAU;
                            let x = o.x + px(*cx + rr * a.cos());
                            let y = o.y + px(*cy + rr * a.sin());
                            if i == 0 {
                                pb.move_to(point(x, y));
                            } else {
                                pb.line_to(point(x, y));
                            }
                        }
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, preview_col);
                        }
                    }
                }

                // --- jewels --- realce de nós conquistados
                for (cx, cy, rr) in &conquered_rings {
                    if !vis(*cx, *cy) {
                        continue;
                    }
                    let mut pb = PathBuilder::stroke(px(2.0));
                    const SEG: i32 = 24;
                    for i in 0..=SEG {
                        let a = (i as f32 / SEG as f32) * std::f32::consts::TAU;
                        let x = o.x + px(*cx + *rr * a.cos());
                        let y = o.y + px(*cy + *rr * a.sin());
                        if i == 0 {
                            pb.move_to(point(x, y));
                        } else {
                            pb.line_to(point(x, y));
                        }
                    }
                    if let Ok(p) = pb.build() {
                        window.paint_path(p, conquered_col);
                    }
                }
            },
        )
        .size_full();

        div()
            .id("passive-tree")
            .size_full()
            .overflow_hidden()
            .bg(th.bg_0)
            .child(scene)
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }
}


#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn fit_uses_actual_viewport_not_fixed_1600() {
        let mut t = PassiveTree::new();
        t.bounds_min = (0.0, 0.0);
        t.bounds_size = (8000.0, 8000.0);
        t.zoom = 1.0;
        t.set_viewport(1600.0, 1600.0);
        let (_, _, s_square, pad) = t.fit_params();
        t.set_viewport(1740.0, 1011.0);
        let (_, _, s_win, pad2) = t.fit_params();
        assert_eq!(pad, 24.0);
        assert_eq!(pad2, 24.0);
        assert!(
            s_win < s_square,
            "expected smaller scale on a shorter window: {s_win} vs {s_square}"
        );
        let drawn_h = 8000.0 * s_win + 2.0 * pad2;
        assert!(
            drawn_h <= 1011.0 + 0.75,
            "tree must fit in the viewport height, drawn={drawn_h}"
        );
        let drawn_w = 8000.0 * s_win + 2.0 * pad2;
        assert!(
            drawn_w <= 1740.0 + 0.75,
            "tree must fit in the viewport width, drawn={drawn_w}"
        );
    }

    #[test]
    fn apply_fit_centers_and_clears_pending() {
        let mut t = PassiveTree::new();
        t.bounds_min = (0.0, 0.0);
        t.bounds_size = (4000.0, 2000.0);
        t.mark_fit_pending();
        t.set_viewport(1200.0, 800.0);
        t.apply_fit_if_pending();
        assert!(!t.fit_pending);
        let (_, _, scale, pad) = t.fit_params();
        let used_w = 4000.0 * scale + 2.0 * pad;
        let used_h = 2000.0 * scale + 2.0 * pad;
        // A árvore é mais larga (2:1) que o viewport (1.5:1) → a largura limita.
        assert!((used_w - 1200.0).abs() < 1.0, "used_w={used_w}");
        assert!(used_h < 800.0);
        assert!(t.pan.x.abs() < 0.5);
        assert!((t.pan.y - (800.0 - used_h) * 0.5).abs() < 0.5);
    }
}

#[cfg(test)]
mod art_size_tests {
    use super::*;

    fn node(raw: &str, asc: Option<&str>) -> TreeNode {
        TreeNode {
            id: 0,
            pob_id: 0,
            x: 0.0,
            y: 0.0,
            node_type: map_node_type(raw),
            raw_type: raw.into(),
            allocated: false,
            name: String::new(),
            icon: None,
            inactive_icon: None,
            active_icon: None,
            overlay_alloc: None,
            overlay_unalloc: None,
            asc: asc.map(String::from),
            class_start_idx: None,
            stats: Vec::new(),
            icon_key_on: None,
            icon_key_off: None,
            frame_key_on: None,
            frame_key_off: None,
            socket_jewel: None,
            conquered: None,
            cluster_of: None,
            data: None,
        }
    }

    #[test]
    fn poe2_uses_fixed_sizes_poe1_keeps_sprite_scale() {
        let mut t = PassiveTree::new();
        t.sprite_sizes = Arc::new(HashMap::from([("asset:PSSkillFrame".to_string(), (102, 102))]));
        let n = node("normal", None);
        t.game = "poe1".into();
        let (w, _) = t.art_half_units(&n, "asset:PSSkillFrame", true);
        assert!((w - 102.0 * 1.33).abs() < 0.01);
        t.game = "poe2".into();
        assert_eq!(t.art_half_units(&n, "asset:PSSkillFrame", true), (54.0, 54.0));
        assert_eq!(t.art_half_units(&n, "skills:x", false), (37.0, 37.0));
        let asc = node("notable", Some("Ritualist"));
        assert_eq!(t.art_half_units(&asc, "asset:any", true), (100.0, 100.0));
        assert_eq!(t.art_half_units(&node("keystone", None), "k", true), (120.0, 120.0));
    }

    /// Com a árvore PoE2 real: as molduras de nós ligados quase nunca se tocam.
    #[test]
    fn poe2_frames_of_linked_nodes_do_not_overlap() {
        let Ok(t) = PassiveTree::load_from_core("poe2", None) else {
            return; // sem base de dados do jogo no ambiente de teste
        };
        let (mut total, mut overlap) = (0usize, 0usize);
        for c in &t.connections {
            let (a, b) = (&t.nodes[c.from], &t.nodes[c.to]);
            let d = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
            let half = |n: &TreeNode| {
                n.frame_key_off
                    .as_deref()
                    .map(|k| t.art_half_units(n, k, true).0)
                    .unwrap_or(0.0)
            };
            total += 1;
            if half(a) + half(b) > d {
                overlap += 1;
            }
        }
        assert!(total > 1000);
        assert!(overlap * 100 < total, "{overlap} de {total} ligações com molduras sobrepostas");
    }
}
