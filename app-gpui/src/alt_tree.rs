//! Pré-visualização da árvore passiva 1.0 do PoE2 (versão `alternate_1_0`).
//!
//! Separada da árvore atual: lê só `assets/tree-1.0-preview/` (geometria do
//! planner + imagens), quando o utilizador escolhe a pré-visualização. A arte
//! (nós e ligações curvas) vem da imagem de fundo; por cima só se desenham
//! marcadores finos (hover, alocação, nós com nome). A alocação vive só em
//! memória: não grava na personagem nem entra em cálculos.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{
    canvas, div, fill, font, hsla, point, prelude::*, px, size, Bounds, Corners, Hsla, PathBuilder,
    RenderImage, SharedString, TextAlign, TextRun,
};
use serde::Deserialize;
use ui::theme::Theme;

/// Pasta dos dados (versionada no repo).
pub fn assets_dir() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("EXILEPANEL_TREE_PREVIEW_DIR") {
        cands.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            cands.push(d.join("assets/tree-1.0-preview"));
            cands.push(d.join("../share/exilepanel/assets/tree-1.0-preview"));
        }
    }
    cands.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/tree-1.0-preview"));
    cands.into_iter().find(|p| p.join("preview.json").is_file())
}

// ---------- ficheiros ----------

#[derive(Deserialize)]
struct GraphFile {
    nodes: Vec<[f32; 3]>,
    edges: Vec<(usize, usize, f32)>,
    #[serde(default)]
    targets: Vec<usize>,
}

#[derive(Deserialize, Clone, Default)]
pub struct KnownNode {
    pub name: String,
    #[serde(default)]
    pub stats: Vec<String>,
}

#[derive(Deserialize)]
struct KnownGroup {
    group: String,
    nodes: Vec<KnownNode>,
}

/// Passiva com posição confirmada na árvore principal: ou um nó do grafo
/// (`node`), ou um marcador próprio em coords da imagem (`x`, `y`, `r`) para
/// sítios que não são nós do grafo. Marcadores próprios não têm ligações.
#[derive(Deserialize)]
struct PlacedSpec {
    #[serde(default)]
    node: Option<usize>,
    #[serde(default)]
    x: Option<f32>,
    #[serde(default)]
    y: Option<f32>,
    #[serde(default)]
    r: Option<f32>,
    name: String,
    #[serde(default)]
    stats: Vec<String>,
}

#[derive(Deserialize)]
struct MainSpec {
    graph: String,
    image: String,
    #[serde(default)]
    placed: Vec<PlacedSpec>,
    #[serde(default)]
    known_unplaced: Vec<KnownGroup>,
    /// Ficheiro com os clusters iguais aos da árvore atual (0.5).
    #[serde(default)]
    same_as_current: Option<String>,
}

/// `same_as_current.json`: nós de clusters iguais aos da árvore atual.
#[derive(Deserialize)]
struct SameAsCurrentFile {
    clusters: Vec<SameCluster>,
    /// Jewel sockets da 0.5 no mesmo sítio e com as mesmas ligações na 1.0.
    #[serde(default)]
    jewel_sockets: Vec<SameSocket>,
}

#[derive(Deserialize)]
struct SameSocket {
    node: usize,
    name: String,
}

#[derive(Deserialize)]
struct SameCluster {
    nodes: Vec<SameNode>,
}

#[derive(Deserialize)]
struct SameNode {
    node: usize,
    name: String,
    #[serde(default)]
    stats: Vec<String>,
    #[serde(default)]
    choices: Vec<Vec<String>>,
}

#[derive(Deserialize)]
struct AscNodeSpec {
    x: f32,
    y: f32,
    r: f32,
    kind: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    stats: Vec<String>,
    #[serde(default)]
    choices: Vec<Vec<String>>,
}

#[derive(Deserialize)]
struct AscSpec {
    id: String,
    name: String,
    image: String,
    start: usize,
    nodes: Vec<AscNodeSpec>,
    edges: Vec<(usize, usize)>,
    #[serde(default)]
    unplaced: Vec<KnownNode>,
}

#[derive(Deserialize)]
struct PreviewSpec {
    main: MainSpec,
    ascendancies: Vec<AscSpec>,
}

// ---------- modelo ----------

/// Aspeto do nó (só o que se vê; nada inferido sobre o efeito).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeLook {
    /// Árvore principal: raio do planner (4 / 5 / 6 / 7 / 10).
    Planner { radius: u8, red_marked: bool, degree: u8 },
    AscStart,
    AscSmall,
    AscNotable,
    /// Árvore principal: sítio confirmado que não é nó do grafo (só hover).
    Placed,
}

#[derive(Clone, Debug)]
pub struct AltNode {
    pub x: f32,
    pub y: f32,
    /// Raio do marcador, em píxeis da imagem.
    pub r: f32,
    pub look: NodeLook,
    pub name: Option<String>,
    pub stats: Vec<String>,
    pub choices: Vec<Vec<String>>,
    /// Nome/stats copiados da árvore atual (cluster igual), não da revelação.
    pub from_current: bool,
    /// Jewel socket (o da 0.5 no mesmo sítio e com as mesmas ligações).
    pub jewel_socket: bool,
}

#[derive(Clone, Copy, Default)]
struct Layout {
    origin_x: f32,
    origin_y: f32,
    view_w: f32,
    view_h: f32,
}

/// Uma vista (árvore principal ou uma ascendência).
pub struct AltLayer {
    pub id: String,
    pub title: String,
    image: Arc<RenderImage>,
    img_w: f32,
    img_h: f32,
    pub nodes: Vec<AltNode>,
    /// Nós do grafo = `nodes[..graph_len]` (índices de `graph.json`); a seguir
    /// vêm os marcadores próprios, que não se alocam.
    pub graph_len: usize,
    /// (a, b, pontos da curva em coords da imagem) — só p/ realce de alocação.
    edges: Vec<(usize, usize, Arc<[(f32, f32)]>)>,
    /// Desenhar ligações alocadas (só onde a curva é conhecida).
    draw_edges: bool,
    /// Árvore principal: distância (px da imagem) de cada nó do grafo ao nó
    /// mais próximo — decide se o número do nó cabe sem chocar com os vizinhos.
    /// Vazio = vista sem números (ascendências).
    label_room: Vec<f32>,
    adj: Vec<Vec<usize>>,
    /// Nó inicial fixo (ascendência); `None` = o 1.º clique define a raiz.
    fixed_start: Option<usize>,
    root: Option<usize>,
    pub allocated: HashSet<usize>,
    pub unplaced: Vec<(String, Vec<KnownNode>)>,
    pub pan: (f32, f32),
    pub zoom: f32,
    fit_pending: bool,
    layout: Arc<Mutex<Layout>>,
}

pub struct AltTree {
    pub layers: Vec<AltLayer>,
    pub edge_total: usize,
}

fn decode_image(path: &std::path::Path) -> Result<(Arc<RenderImage>, f32, f32), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut rgba = image::load_from_memory(&bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .into_rgba8();
    let (w, h) = (rgba.width() as f32, rgba.height() as f32);
    for p in rgba.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Ok((Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])), w, h))
}

/// Pontos do arco do planner: `k` = sagita com sinal / corda. O ponto médio do
/// arco fica em `meio + rot90(b - a) * k`; |k| < 0.001 é reta.
pub fn arc_points(a: (f32, f32), b: (f32, f32), k: f32) -> Vec<(f32, f32)> {
    let (x, y) = a;
    let (u, v) = b;
    if k.abs() < 0.001 {
        return vec![a, b];
    }
    let offset = (k * k - 0.25) / (2.0 * k);
    let cx = (x + u) / 2.0 - (v - y) * offset;
    let cy = (y + v) / 2.0 + (u - x) * offset;
    let mx = (x + u) / 2.0 - (v - y) * k;
    let my = (y + v) / 2.0 + (u - x) * k;
    let r = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    let ta = (y - cy).atan2(x - cx);
    let tm = (my - cy).atan2(mx - cx);
    let wrap = |d: f32| {
        let tau = std::f32::consts::TAU;
        let mut d = d % tau;
        if d > std::f32::consts::PI {
            d -= tau;
        } else if d < -std::f32::consts::PI {
            d += tau;
        }
        d
    };
    let sweep = 2.0 * wrap(tm - ta);
    let len = (r * sweep.abs()).max(1.0);
    let n = ((len / 12.0).ceil() as usize).clamp(4, 48);
    (0..=n)
        .map(|i| {
            let t = ta + sweep * (i as f32 / n as f32);
            (cx + r * t.cos(), cy + r * t.sin())
        })
        .collect()
}

/// Distância de cada ponto ao vizinho mais próximo (grelha de baldes).
fn nearest_neighbour_dist(pts: &[(f32, f32)]) -> Vec<f32> {
    use std::collections::HashMap;
    const CELL: f32 = 48.0;
    let key = |x: f32, y: f32| ((x / CELL).floor() as i32, (y / CELL).floor() as i32);
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, &(x, y)) in pts.iter().enumerate() {
        grid.entry(key(x, y)).or_default().push(i);
    }
    pts.iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            let (cx, cy) = key(x, y);
            let mut best = f32::MAX;
            // Anéis de células até encontrar alguém (e mais um, p/ ser exato).
            for ring in 0..64 {
                for gx in cx - ring..=cx + ring {
                    for gy in cy - ring..=cy + ring {
                        if (gx - cx).abs() != ring && (gy - cy).abs() != ring {
                            continue;
                        }
                        for &j in grid.get(&(gx, gy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                            if j != i {
                                let d = ((pts[j].0 - x).powi(2) + (pts[j].1 - y).powi(2)).sqrt();
                                best = best.min(d);
                            }
                        }
                    }
                }
                if best <= ring as f32 * CELL {
                    break;
                }
            }
            best
        })
        .collect()
}

/// Tamanho do número do nó no ecrã (px).
const LABEL_FONT: f32 = 11.0;
const LABEL_H: f32 = 13.0;

/// Largura aproximada do número (Fontin, algarismos ~0.6 em) + margem.
fn label_width(digits: usize) -> f32 {
    digits as f32 * LABEL_FONT * 0.6 + 6.0
}

/// O número cabe por baixo do nó sem tocar no vizinho mais próximo?
/// `room` e `art_r` em px da imagem; `scale` = px de ecrã por px da imagem.
fn label_fits(room: f32, art_r: f32, digits: usize, scale: f32) -> bool {
    let d = room * scale;
    d >= label_width(digits) + 2.0 && d >= 2.0 * art_r * scale + LABEL_H + 2.0
}

impl AltLayer {
    fn new(
        id: String,
        title: String,
        image: (Arc<RenderImage>, f32, f32),
        nodes: Vec<AltNode>,
        edges: Vec<(usize, usize, Arc<[(f32, f32)]>)>,
        draw_edges: bool,
        fixed_start: Option<usize>,
        unplaced: Vec<(String, Vec<KnownNode>)>,
    ) -> Self {
        let mut adj = vec![Vec::new(); nodes.len()];
        for (a, b, _) in &edges {
            if *a < nodes.len() && *b < nodes.len() {
                adj[*a].push(*b);
                adj[*b].push(*a);
            }
        }
        let graph_len = nodes
            .iter()
            .position(|n| n.look == NodeLook::Placed)
            .unwrap_or(nodes.len());
        let mut allocated = HashSet::new();
        if let Some(s) = fixed_start {
            allocated.insert(s);
        }
        Self {
            id,
            title,
            image: image.0,
            img_w: image.1,
            img_h: image.2,
            nodes,
            graph_len,
            edges,
            draw_edges,
            label_room: Vec::new(),
            adj,
            fixed_start,
            root: fixed_start,
            allocated,
            unplaced,
            pan: (0.0, 0.0),
            zoom: 1.0,
            fit_pending: true,
            layout: Arc::new(Mutex::new(Layout::default())),
        }
    }

    fn view_size(&self, fallback: (f32, f32)) -> (f32, f32) {
        let l = self.layout.lock().map(|l| *l).unwrap_or_default();
        if l.view_w > 2.0 && l.view_h > 2.0 {
            (l.view_w, l.view_h)
        } else {
            fallback
        }
    }

    fn scale_for(&self, vw: f32, vh: f32) -> f32 {
        let fit = ((vw - 32.0).max(1.0) / self.img_w).min((vh - 32.0).max(1.0) / self.img_h);
        fit * self.zoom
    }

    /// Enquadra a imagem no viewport (na 1.ª pintura com tamanho conhecido).
    pub fn apply_fit_if_pending(&mut self, fallback: (f32, f32)) {
        if !self.fit_pending {
            return;
        }
        let (vw, vh) = self.view_size(fallback);
        if vw < 2.0 || vh < 2.0 {
            return;
        }
        let painted = self.layout.lock().map(|l| l.view_w > 2.0).unwrap_or(false);
        self.fit_pending = false;
        self.zoom = 1.0;
        let s = self.scale_for(vw, vh);
        self.pan = ((vw - self.img_w * s) * 0.5, (vh - self.img_h * s) * 0.5);
        // Dev (capturas): `EXILEPANEL_TREE_PREVIEW_VIEW=x,y,zoom` centra a árvore
        // principal no ponto (px da imagem) com esse zoom.
        if self.id == "main" {
            if let Some((x, y, z)) = std::env::var("EXILEPANEL_TREE_PREVIEW_VIEW")
                .ok()
                .and_then(|v| {
                    let p: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                    (p.len() == 3).then(|| (p[0], p[1], p[2]))
                })
            {
                self.zoom = z.clamp(0.5, 12.0);
                let s = self.scale_for(vw, vh);
                self.pan = (vw * 0.5 - x * s, vh * 0.5 - y * s);
                // Ainda com o tamanho provisório: repetir com o tamanho real.
                self.fit_pending = !painted;
            }
        }
    }

    /// Enquadramento ainda por aplicar com o tamanho real do viewport.
    pub fn fit_pending(&self) -> bool {
        self.fit_pending
    }

    pub fn canvas_origin(&self) -> (f32, f32) {
        self.layout
            .lock()
            .map(|l| (l.origin_x, l.origin_y))
            .unwrap_or((0.0, 0.0))
    }

    pub fn zoom_at_screen(&mut self, sx: f32, sy: f32, factor: f32) {
        let (vw, vh) = self.view_size((1600.0, 1000.0));
        let (ox, oy) = self.canvas_origin();
        let (lx, ly) = (sx - ox, sy - oy);
        let old = self.scale_for(vw, vh);
        let ux = (lx - self.pan.0) / old;
        let uy = (ly - self.pan.1) / old;
        self.zoom = (self.zoom * factor).clamp(0.5, 12.0);
        let new = self.scale_for(vw, vh);
        self.pan = (lx - ux * new, ly - uy * new);
    }

    fn marker_radius(n: &AltNode, scale: f32) -> f32 {
        (n.r * scale).max(4.0)
    }

    pub fn hit_test_screen(&self, sx: f32, sy: f32) -> Option<usize> {
        let (vw, vh) = self.view_size((1600.0, 1000.0));
        let (ox, oy) = self.canvas_origin();
        let s = self.scale_for(vw, vh);
        let (lx, ly) = (sx - ox - self.pan.0, sy - oy - self.pan.1);
        let mut best: Option<(usize, f32)> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            let dx = lx - n.x * s;
            let dy = ly - n.y * s;
            let d2 = dx * dx + dy * dy;
            let r = Self::marker_radius(n, s) + 1.0;
            if d2 <= r * r && best.map(|(_, b)| d2 < b).unwrap_or(true) {
                best = Some((i, d2));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Caminho mais curto dos nós alocados até `target` (só os nós novos).
    /// Sem raiz ainda: o próprio `target` passa a ser a raiz.
    pub fn path_to(&self, target: usize) -> Vec<usize> {
        if target >= self.graph_len || self.allocated.contains(&target) {
            return Vec::new();
        }
        if self.allocated.is_empty() {
            return vec![target];
        }
        let mut prev = vec![usize::MAX; self.nodes.len()];
        let mut q = VecDeque::new();
        for &a in &self.allocated {
            prev[a] = a;
            q.push_back(a);
        }
        while let Some(u) = q.pop_front() {
            if u == target {
                break;
            }
            for &w in &self.adj[u] {
                if prev[w] == usize::MAX {
                    prev[w] = u;
                    q.push_back(w);
                }
            }
        }
        if prev[target] == usize::MAX {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut c = target;
        while !self.allocated.contains(&c) {
            out.push(c);
            c = prev[c];
        }
        out
    }

    /// Clique: aloca o caminho até ao nó, ou desaloca o nó e o que ficar
    /// desligado da raiz. Devolve true se mudou.
    pub fn click(&mut self, idx: usize) -> bool {
        if idx >= self.graph_len {
            return false;
        }
        if self.allocated.contains(&idx) {
            if Some(idx) == self.fixed_start {
                return false;
            }
            if Some(idx) == self.root {
                self.allocated.clear();
                self.root = None;
                return true;
            }
            self.allocated.remove(&idx);
            let Some(root) = self.root else {
                return true;
            };
            let mut keep = HashSet::new();
            let mut q = VecDeque::from([root]);
            keep.insert(root);
            while let Some(u) = q.pop_front() {
                for &w in &self.adj[u] {
                    if self.allocated.contains(&w) && keep.insert(w) {
                        q.push_back(w);
                    }
                }
            }
            self.allocated = keep;
            return true;
        }
        let path = self.path_to(idx);
        if path.is_empty() {
            return false;
        }
        if self.root.is_none() {
            self.root = Some(idx);
        }
        self.allocated.extend(path);
        true
    }

    pub fn reset(&mut self) {
        self.allocated.clear();
        self.root = self.fixed_start;
        if let Some(s) = self.fixed_start {
            self.allocated.insert(s);
        }
    }

    /// Pontos gastos (o início da ascendência não conta).
    pub fn points_used(&self) -> usize {
        self.allocated
            .iter()
            .filter(|i| Some(**i) != self.fixed_start)
            .count()
    }

    pub fn render(&self, th: &Theme, hover: Option<usize>, path_preview: &[usize]) -> impl IntoElement {
        let (vw0, vh0) = self.view_size((1600.0, 1000.0));
        let scale = self.scale_for(vw0, vh0);
        let (panx, pany) = self.pan;
        let image = self.image.clone();
        let (iw, ih) = (self.img_w * scale, self.img_h * scale);
        let layout = self.layout.clone();

        let preview: HashSet<usize> = path_preview.iter().copied().collect();
        // Marcadores: (x, y, raio, cor, espessura)
        let faint = hsla(0.0, 0.0, 1.0, 0.16);
        let named = hsla(0.12, 0.75, 0.6, 0.85);
        let same_col = hsla(0.56, 0.85, 0.62, 0.85);
        let alloc_col = th.ok;
        let prev_col = hsla(0.36, 0.72, 0.55, 0.9);
        let hover_col = th.focus;
        let show_faint = scale * 4.0 >= 3.0;
        let mut rings: Vec<(f32, f32, f32, Hsla, f32)> = Vec::new();
        for (i, n) in self.nodes.iter().enumerate() {
            let x = n.x * scale + panx;
            let y = n.y * scale + pany;
            let r = Self::marker_radius(n, scale);
            let (col, w) = if self.allocated.contains(&i) {
                (alloc_col, 2.0)
            } else if preview.contains(&i) {
                (prev_col, 2.0)
            } else if n.jewel_socket {
                // Losango à parte (abaixo); sem anel.
                continue;
            } else if n.from_current {
                if !show_faint {
                    continue;
                }
                (same_col, 1.5)
            } else if n.name.is_some() {
                (named, 1.5)
            } else if show_faint {
                (faint, 1.0)
            } else {
                continue;
            };
            rings.push((x, y, r, col, w));
        }
        // Jewel sockets: losango cor de jewel, sempre visível (são poucos).
        let jewel_col = hsla(0.40, 0.80, 0.55, 0.95);
        let diamonds: Vec<(f32, f32, f32)> = self
            .nodes
            .iter()
            .filter(|n| n.jewel_socket)
            .map(|n| {
                let r = Self::marker_radius(n, scale) * 1.35 + 2.0;
                (n.x * scale + panx, n.y * scale + pany, r)
            })
            .collect();
        if let Some(h) = hover.and_then(|h| self.nodes.get(h)) {
            let r = Self::marker_radius(h, scale) + 3.0;
            rings.push((h.x * scale + panx, h.y * scale + pany, r, hover_col, 2.0));
        }
        // Números dos nós do grafo (índice em `graph.json`), por baixo de cada
        // ponto, só quando cabem sem chocar com os vizinhos.
        let mut labels: Vec<(f32, f32, SharedString)> = Vec::new();
        if !self.label_room.is_empty() {
            let (m, vw, vh) = (24.0, vw0, vh0);
            for (i, n) in self.nodes[..self.graph_len].iter().enumerate() {
                let x = n.x * scale + panx;
                let y = n.y * scale + pany;
                if x < -m || x > vw + m || y < -m || y > vh + m {
                    continue;
                }
                let art_r = match n.look {
                    NodeLook::Planner { radius, .. } => radius as f32,
                    _ => n.r,
                };
                let text = i.to_string();
                if !label_fits(self.label_room[i], art_r, text.len(), scale) {
                    continue;
                }
                labels.push((x, y + art_r * scale + 1.0, text.into()));
            }
        }
        let label_font = font(ui::theme::FONT);
        let label_bg = hsla(0.0, 0.0, 0.0, 0.62);
        let label_fg = hsla(0.0, 0.0, 0.95, 0.95);

        // Ligações alocadas / pré-visualizadas, a seguir a curva do planner.
        let mut lines: Vec<(Arc<[(f32, f32)]>, bool)> = Vec::new();
        if self.draw_edges {
            for (a, b, pts) in &self.edges {
                let al = self.allocated.contains(a) && self.allocated.contains(b);
                let pv = (preview.contains(a) || preview.contains(b))
                    && (preview.contains(a) || self.allocated.contains(a))
                    && (preview.contains(b) || self.allocated.contains(b));
                if al || pv {
                    lines.push((pts.clone(), al));
                }
            }
        }

        let scene = canvas(
            move |_b, _w, _a| {},
            move |bounds, _s, window, app| {
                let o = bounds.origin;
                let vw = f32::from(bounds.size.width);
                let vh = f32::from(bounds.size.height);
                if let Ok(mut l) = layout.lock() {
                    *l = Layout {
                        origin_x: f32::from(o.x),
                        origin_y: f32::from(o.y),
                        view_w: vw,
                        view_h: vh,
                    };
                }
                let b = Bounds::new(point(o.x + px(panx), o.y + px(pany)), size(px(iw), px(ih)));
                let _ = window.paint_image(b, b, Corners::all(px(0.0)), image.clone(), 0, false);

                let m = 32.0_f32;
                let vis = |x: f32, y: f32| x >= -m && x <= vw + m && y >= -m && y <= vh + m;
                let mut pb_a = PathBuilder::stroke(px(2.5));
                let mut pb_p = PathBuilder::stroke(px(2.0));
                let mut any_a = false;
                let mut any_p = false;
                for (pts, al) in &lines {
                    let pb = if *al { &mut pb_a } else { &mut pb_p };
                    for (i, (x, y)) in pts.iter().enumerate() {
                        let p = point(o.x + px(x * scale + panx), o.y + px(y * scale + pany));
                        if i == 0 {
                            pb.move_to(p);
                        } else {
                            pb.line_to(p);
                        }
                    }
                    if *al {
                        any_a = true;
                    } else {
                        any_p = true;
                    }
                }
                if any_a {
                    if let Ok(p) = pb_a.build() {
                        window.paint_path(p, alloc_col);
                    }
                }
                if any_p {
                    if let Ok(p) = pb_p.build() {
                        window.paint_path(p, prev_col);
                    }
                }
                for (x, y, r, col, w) in &rings {
                    if !vis(*x, *y) {
                        continue;
                    }
                    let seg = if *r < 8.0 { 12 } else { 24 };
                    let mut pb = PathBuilder::stroke(px(*w));
                    for i in 0..=seg {
                        let a = (i as f32 / seg as f32) * std::f32::consts::TAU;
                        let p = point(o.x + px(x + r * a.cos()), o.y + px(y + r * a.sin()));
                        if i == 0 {
                            pb.move_to(p);
                        } else {
                            pb.line_to(p);
                        }
                    }
                    if let Ok(p) = pb.build() {
                        window.paint_path(p, *col);
                    }
                }
                for (x, y, r) in &diamonds {
                    if !vis(*x, *y) {
                        continue;
                    }
                    let mut pb = PathBuilder::stroke(px(2.0));
                    let pts = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
                    for (i, (dx, dy)) in pts.iter().enumerate() {
                        let p = point(o.x + px(x + dx * r), o.y + px(y + dy * r));
                        if i == 0 {
                            pb.move_to(p);
                        } else {
                            pb.line_to(p);
                        }
                    }
                    if let Ok(p) = pb.build() {
                        window.paint_path(p, jewel_col);
                    }
                }
                for (x, y, text) in &labels {
                    let w = label_width(text.len());
                    let bg = Bounds::new(
                        point(o.x + px(x - w * 0.5), o.y + px(*y)),
                        size(px(w), px(LABEL_H)),
                    );
                    window.paint_quad(fill(bg, label_bg).corner_radii(px(3.0)));
                    let run = TextRun {
                        len: text.len(),
                        font: label_font.clone(),
                        color: label_fg,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window.text_system().shape_line(
                        text.clone(),
                        px(LABEL_FONT),
                        &[run],
                        None,
                    );
                    let _ = line.paint(
                        point(o.x + px(x - w * 0.5), o.y + px(*y)),
                        px(LABEL_H),
                        TextAlign::Center,
                        Some(px(w)),
                        window,
                        app,
                    );
                }
            },
        )
        .size_full();

        div()
            .id("alt-tree")
            .size_full()
            .overflow_hidden()
            .bg(hsla(220.0 / 360.0, 0.18, 0.07, 1.0))
            .child(scene)
    }
}

impl AltTree {
    /// Lê `preview.json`, o grafo e as imagens. Pesado (descodifica JPEGs):
    /// chamar fora da thread da UI.
    pub fn load() -> Result<Self, String> {
        let dir = assets_dir().ok_or_else(|| ui::t("Tree preview data not found (assets/tree-1.0-preview).").to_string())?;
        let spec: PreviewSpec = serde_json::from_str(
            &std::fs::read_to_string(dir.join("preview.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("preview.json: {e}"))?;
        let graph: GraphFile = serde_json::from_str(
            &std::fs::read_to_string(dir.join(&spec.main.graph)).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("{}: {e}", spec.main.graph))?;

        // --- árvore principal ---
        let red: HashSet<usize> = graph.targets.iter().copied().collect();
        let mut degree = vec![0u8; graph.nodes.len()];
        for (a, b, _) in &graph.edges {
            if let Some(d) = degree.get_mut(*a) {
                *d = d.saturating_add(1);
            }
            if let Some(d) = degree.get_mut(*b) {
                *d = d.saturating_add(1);
            }
        }
        let mut nodes: Vec<AltNode> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, &[x, y, r])| AltNode {
                x,
                y,
                // Anel um pouco por fora da moldura da arte (≈1.6× o raio do planner).
                r: r * 1.6 + 2.0,
                look: NodeLook::Planner {
                    radius: r as u8,
                    red_marked: red.contains(&i),
                    degree: degree[i],
                },
                name: None,
                stats: Vec::new(),
                choices: Vec::new(),
                from_current: false,
                jewel_socket: false,
            })
            .collect();
        let graph_len = nodes.len();
        let edges: Vec<(usize, usize, Arc<[(f32, f32)]>)> = graph
            .edges
            .iter()
            .filter(|(a, b, _)| *a < graph_len && *b < graph_len)
            .map(|&(a, b, k)| {
                let pts = arc_points((nodes[a].x, nodes[a].y), (nodes[b].x, nodes[b].y), k);
                (a, b, Arc::from(pts))
            })
            .collect();
        let edge_total = edges.len();
        // Nomes com posição confirmada: no nó do grafo, ou num marcador próprio
        // acrescentado depois dos nós do grafo (índices do grafo intactos).
        for p in spec.main.placed {
            match (p.node, p.x, p.y) {
                (Some(i), _, _) => {
                    if let Some(n) = nodes.get_mut(i).filter(|_| i < graph_len) {
                        n.name = Some(p.name);
                        n.stats = p.stats;
                    }
                }
                (None, Some(x), Some(y)) => nodes.push(AltNode {
                    x,
                    y,
                    r: p.r.unwrap_or(10.0),
                    look: NodeLook::Placed,
                    name: Some(p.name),
                    stats: p.stats,
                    choices: Vec::new(),
                    from_current: false,
                jewel_socket: false,
                }),
                _ => {}
            }
        }
        // Clusters iguais aos da árvore atual: nome/stats da 0.5. Os nomes da
        // revelação (`placed`) têm prioridade.
        if let Some(f) = &spec.main.same_as_current {
            let same: SameAsCurrentFile = serde_json::from_str(
                &std::fs::read_to_string(dir.join(f)).map_err(|e| format!("{f}: {e}"))?,
            )
            .map_err(|e| format!("{f}: {e}"))?;
            for sn in same.clusters.into_iter().flat_map(|c| c.nodes) {
                if let Some(n) = nodes.get_mut(sn.node).filter(|_| sn.node < graph_len) {
                    if n.name.is_none() {
                        n.name = Some(sn.name);
                        n.stats = sn.stats;
                        n.choices = sn.choices;
                        n.from_current = true;
                    }
                }
            }
            for js in same.jewel_sockets {
                if let Some(n) = nodes.get_mut(js.node).filter(|_| js.node < graph_len) {
                    if n.name.is_none() {
                        n.name = Some(js.name);
                        n.from_current = true;
                    }
                    n.jewel_socket = true;
                }
            }
        }
        let main_unplaced = spec
            .main
            .known_unplaced
            .into_iter()
            .map(|g| (g.group, g.nodes))
            .collect();
        let pts: Vec<(f32, f32)> = nodes[..graph_len].iter().map(|n| (n.x, n.y)).collect();
        let mut main = AltLayer::new(
            "main".into(),
            "Main tree".into(),
            decode_image(&dir.join(&spec.main.image))?,
            nodes,
            edges,
            true,
            None,
            main_unplaced,
        );
        main.label_room = nearest_neighbour_dist(&pts);
        let mut layers = vec![main];

        // --- ascendências ---
        for a in spec.ascendancies {
            let nodes: Vec<AltNode> = a
                .nodes
                .into_iter()
                .map(|n| AltNode {
                    x: n.x,
                    y: n.y,
                    r: n.r,
                    look: match n.kind.as_str() {
                        "start" => NodeLook::AscStart,
                        "notable" => NodeLook::AscNotable,
                        _ => NodeLook::AscSmall,
                    },
                    name: n.name,
                    stats: n.stats,
                    choices: n.choices,
                    from_current: false,
                jewel_socket: false,
                })
                .collect();
            let edges = a
                .edges
                .iter()
                .filter(|(x, y)| *x < nodes.len() && *y < nodes.len())
                .map(|&(x, y)| {
                    let pts: Arc<[(f32, f32)]> =
                        Arc::from(vec![(nodes[x].x, nodes[x].y), (nodes[y].x, nodes[y].y)]);
                    (x, y, pts)
                })
                .collect();
            let unplaced = if a.unplaced.is_empty() {
                Vec::new()
            } else {
                vec![(String::new(), a.unplaced)]
            };
            let start = (a.start < nodes.len()).then_some(a.start);
            // Ligações das ascendências são curvas na arte e não temos a curva:
            // não se desenham por cima (a alocação vê-se nos anéis dos nós).
            layers.push(AltLayer::new(
                a.id,
                a.name,
                decode_image(&dir.join(&a.image))?,
                nodes,
                edges,
                false,
                start,
                unplaced,
            ));
        }
        Ok(Self { layers, edge_total })
    }
}

/// Descrição do aspeto de um nó para o hover (traduzida).
pub fn look_label(look: NodeLook) -> String {
    match look {
        NodeLook::Planner { radius, red_marked, degree } => {
            let base = match radius {
                0..=4 => ui::t("Small node"),
                5 | 6 => ui::t("Special node (inside a highlighted cluster)"),
                7 => ui::t("Medium node"),
                _ => ui::t("Large framed node"),
            };
            let mut s = base.to_string();
            if radius >= 10 && degree <= 1 {
                s.push_str(" · ");
                s.push_str(ui::t("dead end (one connection)"));
            }
            if red_marked {
                s.push_str(" · ");
                s.push_str(ui::t("empty frame, marked in red on the planner"));
            }
            s
        }
        NodeLook::AscStart => ui::t("Ascendancy start").to_string(),
        NodeLook::AscSmall => ui::t("Small node").to_string(),
        NodeLook::AscNotable => ui::t("Notable").to_string(),
        NodeLook::Placed => ui::t("Position from the reveal (not a node of the planner graph)").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_midpoint_matches_sagitta() {
        // Corda horizontal de 100; k = 0.1 → sagita 10, lado de rot90(b-a) = +y.
        let pts = arc_points((0.0, 0.0), (100.0, 0.0), 0.1);
        let top = pts.iter().fold(f32::MIN, |m, p| m.max(p.1));
        assert!((top - 10.0).abs() < 0.5, "{top}");
        assert!(pts.iter().all(|p| p.1 >= -0.01));
        assert!((pts[0].0).abs() < 0.01 && (pts.last().unwrap().0 - 100.0).abs() < 0.01);
        // Semicírculo (k = 0.5) também fecha nos extremos.
        let s = arc_points((0.0, 0.0), (0.0, 40.0), -0.5);
        let e = *s.last().unwrap();
        assert!(e.0.abs() < 0.01 && (e.1 - 40.0).abs() < 0.01);
        assert_eq!(arc_points((0.0, 0.0), (5.0, 5.0), 0.0).len(), 2);
    }

    #[test]
    fn nearest_neighbour_and_label_room() {
        let d = nearest_neighbour_dist(&[(0.0, 0.0), (3.0, 4.0), (500.0, 0.0)]);
        assert_eq!(d, vec![5.0, 5.0, (497.0f32.powi(2) + 16.0).sqrt()]);
        // 20 px entre nós de raio 4: sem zoom não cabe, com zoom suficiente cabe.
        assert!(!label_fits(20.0, 4.0, 4, 0.35));
        assert!(label_fits(20.0, 4.0, 4, 3.0));
        // Mais algarismos precisam de mais espaço.
        assert!(label_fits(14.0, 1.0, 1, 1.6) && !label_fits(14.0, 1.0, 4, 1.6));
    }

    #[test]
    fn real_data_loads_and_paths_work() {
        if assets_dir().is_none() {
            return; // sem assets no ambiente de teste
        }
        let t = AltTree::load().expect("load preview");
        let m = &t.layers[0];
        assert_eq!(m.graph_len, 4201);
        // Dissimulation no nó 2354 do grafo; os vizinhos continuam sem nome.
        assert_eq!(m.nodes[2354].name.as_deref(), Some("Dissimulation"));
        assert_eq!(m.nodes[2354].stats.len(), 3);
        for i in [1026, 1966, 2920] {
            assert!(m.nodes[i].name.is_none(), "{i}");
        }
        // Deceptive Coin: marcador próprio no centro do círculo, fora do grafo.
        let coin = m.nodes[m.graph_len..]
            .iter()
            .position(|n| n.name.as_deref() == Some("Deceptive Coin"))
            .map(|i| i + m.graph_len)
            .expect("Deceptive Coin");
        assert_eq!((m.nodes[coin].x, m.nodes[coin].y), (2271.0, 1267.0));
        assert!(m.adj[coin].is_empty());
        assert!(m.path_to(coin).is_empty());
        // O marcador fica no centro do círculo: à mesma distância dos 3 nós da
        // borda (±3 px) e o hover no centro dá o Coin, nos nós da borda dá o nó.
        let c = &m.nodes[coin];
        let rim: Vec<f32> = [1026, 1966, 2920]
            .iter()
            .map(|&i| ((m.nodes[i].x - c.x).powi(2) + (m.nodes[i].y - c.y).powi(2)).sqrt())
            .collect();
        let (lo, hi) = rim.iter().fold((f32::MAX, 0.0f32), |(a, b), d| (a.min(*d), b.max(*d)));
        assert!(hi - lo < 3.0, "{rim:?}");
        for zoom in [1.0, 4.0, 12.0] {
            let mut l = AltLayer::new(
                "main".into(),
                "t".into(),
                (m.image.clone(), m.img_w, m.img_h),
                m.nodes.clone(),
                m.edges.clone(),
                true,
                None,
                Vec::new(),
            );
            l.zoom = zoom;
            l.pan = (0.0, 0.0);
            let s = l.scale_for(1600.0, 1000.0);
            let at = |i: usize| l.hit_test_screen(l.nodes[i].x * s, l.nodes[i].y * s);
            assert_eq!(at(coin), Some(coin), "zoom {zoom}");
            for i in [1026, 1966, 2920] {
                assert_eq!(at(i), Some(i), "zoom {zoom}, nó {i}");
            }
        }
        assert_eq!(t.edge_total, 5114);
        // Clusters iguais à árvore atual: nomes copiados, sem tocar nos da revelação.
        let same = m.nodes.iter().filter(|n| n.from_current && !n.jewel_socket).count();
        assert_eq!(same, 1004);
        // Jewel sockets: só os da 0.5 com o mesmo sítio e as mesmas ligações;
        // nenhum dos nós de raio 10 (pontas de keystone).
        let jewels: Vec<usize> = (0..m.graph_len).filter(|&i| m.nodes[i].jewel_socket).collect();
        assert_eq!(jewels, [660, 1184, 1527, 2041, 2313, 2513, 2909, 3703, 4014]);
        assert!(jewels.iter().all(|&i| m.nodes[i].look
            == NodeLook::Planner { radius: 4, red_marked: false, degree: m.adj[i].len() as u8 }));
        assert!(m.nodes[..m.graph_len]
            .iter()
            .filter(|n| n.from_current && !n.jewel_socket)
            .all(|n| n.name.is_some() && (!n.stats.is_empty() || !n.choices.is_empty())));
        assert!(!m.nodes[2354].from_current);
        // Números: só a árvore principal, um por nó do grafo.
        assert_eq!(m.label_room.len(), m.graph_len);
        assert!(m.label_room.iter().all(|d| *d > 0.0 && d.is_finite()));
        assert!(t.layers[1..].iter().all(|l| l.label_room.is_empty()));
        let names: Vec<&str> = t.layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(names, ["main", "infiltrator", "knight"]);
        // Knight: 14 nós + início, todos com nome.
        let k = &t.layers[2];
        assert_eq!(k.nodes.len(), 15);
        assert_eq!(k.nodes.iter().filter(|n| n.name.is_some()).count(), 14);
        let mut k2 = AltLayer::new(
            "t".into(),
            "t".into(),
            (k.image.clone(), k.img_w, k.img_h),
            k.nodes.clone(),
            k.edges.clone(),
            false,
            Some(0),
            Vec::new(),
        );
        // Oathsworn (10) fica a 4 passos do início.
        assert_eq!(k2.path_to(10).len(), 4);
        assert!(k2.click(10));
        assert_eq!(k2.points_used(), 4);
        // Tirar o Honourbound (7) desliga Empowered (9) e Oathsworn (10).
        assert!(k2.click(7));
        assert_eq!(k2.points_used(), 1);
        assert!(!k2.click(0));
    }
}
