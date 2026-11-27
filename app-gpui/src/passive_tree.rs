//! Real Passive Skill Tree rendering using data from the game database.
//! Substitui o PoC sintético por árvore real carregada dos dados PoB/PoE.
//! Liga ao core::gamedata para carregar nós, edges, constants e sprites.

use gpui::{canvas, div, fill, point, prelude::*, px, size, Bounds, Hsla, PathBuilder, Point};
use ui::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeType {
    Small,
    Notable,
    Keystone,
    Jewel,
}

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub node_type: NodeType,
    pub allocated: bool,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct TreeConnection {
    pub from: usize,
    pub to: usize,
}

pub struct PassiveTree {
    pub nodes: Vec<TreeNode>,
    pub connections: Vec<TreeConnection>,
    pub pan: Point<f32>,
    pub zoom: f32,
}

impl PassiveTree {
    /// Cria uma árvore sintética para testes de performance (mantido para compatibilidade).
    pub fn new() -> Self {
        let mut nodes = Vec::with_capacity(1600);
        let mut connections = Vec::new();

        let center_x = 400.0;
        let center_y = 350.0;

        // 1. Center / Scion starting hub
        nodes.push(TreeNode {
            id: 0,
            x: center_x,
            y: center_y,
            node_type: NodeType::Keystone,
            allocated: true,
            name: "Scion".to_string(),
        });

        let mut node_id = 1;

        // Major concentric rings
        let ring_radii = [60.0, 110.0, 170.0, 230.0, 290.0, 360.0, 430.0];
        let nodes_per_ring = [18, 36, 60, 96, 144, 180, 216];

        for (ring_idx, (&radius, &count)) in
            ring_radii.iter().zip(nodes_per_ring.iter()).enumerate()
        {
            let start_ring_id = node_id;
            for i in 0..count {
                let angle = (i as f32 / count as f32) * std::f32::consts::TAU;
                let nx = center_x + radius * angle.cos();
                let ny = center_y + radius * angle.sin();

                let n_type = if i % 12 == 0 {
                    NodeType::Keystone
                } else if i % 6 == 0 {
                    NodeType::Notable
                } else if i % 18 == 9 {
                    NodeType::Jewel
                } else {
                    NodeType::Small
                };

                let curr_id = node_id;
                nodes.push(TreeNode {
                    id: curr_id,
                    x: nx,
                    y: ny,
                    node_type: n_type,
                    allocated: (curr_id % 7 == 0) || (ring_idx == 0 && curr_id < 6),
                    name: format!("Node{}", curr_id),
                });

                // Connect along the ring
                if i > 0 {
                    connections.push(TreeConnection {
                        from: curr_id - 1,
                        to: curr_id,
                    });
                }
                node_id += 1;
            }
            // Close ring
            connections.push(TreeConnection {
                from: node_id - 1,
                to: start_ring_id,
            });
        }

        Self {
            nodes,
            connections,
            pan: Point::new(0.0, 0.0),
            zoom: 1.0,
        }
    }

    /// Carrega a árvore REAL do game DB (nós com posição + edges) e marca os nós
    /// alocados da personagem ativa (do user DB, `character_passives`). Se
    /// `character` for None, mostra a estrutura sem destacar alocados.
    pub fn load_from_core(game: &str, character: Option<&str>) -> Result<Self, String> {
        let gconn = core::db::open_file(crate::auth::game_db_path())
            .map_err(|e| format!("DB de jogo indisponível: {e}"))?;
        let (_, _, tree) = core::gamedata::load_tree(&gconn, game, false)
            .map_err(|e| format!("Erro ao carregar árvore: {e}"))?;

        // node_id do PoB -> índice na nossa Vec.
        let mut id_map: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
        let mut nodes = Vec::with_capacity(tree.nodes.len());
        for (i, n) in tree.nodes.iter().enumerate() {
            let node_type = match n.node_type.as_str() {
                "Notable" => NodeType::Notable,
                "Keystone" => NodeType::Keystone,
                "Jewel" | "JewelSocket" => NodeType::Jewel,
                _ => NodeType::Small,
            };
            nodes.push(TreeNode {
                id: i,
                x: n.x as f32,
                y: n.y as f32,
                node_type,
                allocated: false,
                name: n.name.clone(),
            });
            id_map.insert(n.id, i);
        }

        // Alocados da personagem (user DB).
        if let Some(ch) = character {
            if let Ok(uconn) = core::db::open_file(crate::auth::user_db_path()) {
                if let Ok(mut st) = uconn.prepare(
                    "SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2",
                ) {
                    let ids: Vec<i64> = st
                        .query_map(core::rusqlite::params![game, ch], |r| r.get::<_, i64>(0))
                        .map(|rows| rows.filter_map(|r| r.ok()).collect())
                        .unwrap_or_default();
                    for nid in ids {
                        if let Some(&idx) = id_map.get(&nid) {
                            nodes[idx].allocated = true;
                        }
                    }
                }
            }
        }

        // Edges reais.
        let mut connections = Vec::with_capacity(tree.edges.len());
        for e in &tree.edges {
            if let (Some(&from), Some(&to)) = (id_map.get(&e.a), id_map.get(&e.b)) {
                connections.push(TreeConnection { from, to });
            }
        }

        Ok(PassiveTree {
            nodes,
            connections,
            pan: Point::new(0.0, 0.0),
            zoom: 1.0,
        })
    }

    /// Desenha a árvore: nós reais nas suas posições (auto-fit à viewport,
    /// scrollable), coloridos por tipo; os alocados a verde. Edges ficam p/ um
    /// passo seguinte (desenho de linhas/arcos). Base div (sem canvas) para
    /// compilar de forma fiável.
    pub fn render(&self, th: &Theme) -> impl IntoElement {
        // Bounding box dos nós → escala para caber num canvas scrollável.
        let (mut minx, mut miny, mut maxx, mut maxy) =
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for n in &self.nodes {
            minx = minx.min(n.x);
            miny = miny.min(n.y);
            maxx = maxx.max(n.x);
            maxy = maxy.max(n.y);
        }
        if !minx.is_finite() {
            minx = 0.0;
            miny = 0.0;
            maxx = 1.0;
            maxy = 1.0;
        }
        let w = (maxx - minx).max(1.0);
        let h = (maxy - miny).max(1.0);
        let scale = (1600.0 / w).min(1600.0 / h) * self.zoom.max(0.05);
        let pad = 24.0_f32;
        let inner_w = w * scale + pad * 2.0;
        let inner_h = h * scale + pad * 2.0;

        let _ = (inner_w, inner_h);
        // Pan (arrasto) aplicado depois da escala, em píxeis.
        let panx = self.pan.x;
        let pany = self.pan.y;

        // Precomputa edges e nós em coords locais (escala+pad+pan). TUDO é pintado
        // num ÚNICO canvas → pan/zoom só muda estes números, sem reconstruir
        // milhares de divs (era isso que tornava o pan/zoom lento).
        let mut edge_lines: Vec<(f32, f32, f32, f32, bool)> =
            Vec::with_capacity(self.connections.len());
        for c in &self.connections {
            if c.from >= self.nodes.len() || c.to >= self.nodes.len() {
                continue;
            }
            let a = &self.nodes[c.from];
            let b = &self.nodes[c.to];
            edge_lines.push((
                (a.x - minx) * scale + pad + panx,
                (a.y - miny) * scale + pad + pany,
                (b.x - minx) * scale + pad + panx,
                (b.y - miny) * scale + pad + pany,
                a.allocated && b.allocated,
            ));
        }
        // (cx, cy, tamanho, cor) por nó.
        let mut node_dots: Vec<(f32, f32, f32, Hsla)> = Vec::with_capacity(self.nodes.len());
        for n in &self.nodes {
            let (sz, base) = match n.node_type {
                NodeType::Keystone => (16.0_f32, th.c_rare),
                NodeType::Notable => (11.0, th.c_magic),
                NodeType::Jewel => (11.0, th.c_currency),
                NodeType::Small => (5.0, th.ramp_3),
            };
            let color = if n.allocated { th.ok } else { base };
            node_dots.push((
                (n.x - minx) * scale + pad + panx,
                (n.y - miny) * scale + pad + pany,
                sz,
                color,
            ));
        }
        let line_col = th.line_1;
        let alloc_col = th.ok;

        let scene = canvas(
            move |_b, _w, _a| {},
            move |bounds, _s, window, _a| {
                let o = bounds.origin;
                // Culling: só desenhar o que está DENTRO da viewport (coords locais
                // já incluem pan). Quando com zoom, corta a maioria → rápido mesmo
                // em debug (a tesselação de milhares de linhas é que travava).
                let vw = f32::from(bounds.size.width);
                let vh = f32::from(bounds.size.height);
                let m = 24.0_f32;
                let vis = |x: f32, y: f32| x >= -m && x <= vw + m && y >= -m && y <= vh + m;
                // Edges: TODOS os segmentos visíveis em 2 paths (normais + alocados).
                let mut pb_norm = PathBuilder::stroke(px(1.0));
                let mut pb_alloc = PathBuilder::stroke(px(2.0));
                for (ax, ay, bx, by, both) in &edge_lines {
                    if !(vis(*ax, *ay) || vis(*bx, *by)) {
                        continue;
                    }
                    let pb = if *both { &mut pb_alloc } else { &mut pb_norm };
                    pb.move_to(point(o.x + px(*ax), o.y + px(*ay)));
                    pb.line_to(point(o.x + px(*bx), o.y + px(*by)));
                }
                if let Ok(p) = pb_norm.build() {
                    window.paint_path(p, line_col);
                }
                if let Ok(p) = pb_alloc.build() {
                    window.paint_path(p, alloc_col);
                }
                // Nós visíveis por cima (quads redondos = círculos).
                for (cx, cy, sz, color) in &node_dots {
                    if !vis(*cx, *cy) {
                        continue;
                    }
                    let r = sz * 0.5;
                    let b = Bounds::new(
                        point(o.x + px(*cx - r), o.y + px(*cy - r)),
                        size(px(*sz), px(*sz)),
                    );
                    let mut q = fill(b, *color);
                    q.corner_radii = gpui::Corners::all(px(r));
                    window.paint_quad(q);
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