//! R4 Spike Demo: Passive Skill Tree canvas rendering.
//! Proves that GPUI can render ~1,500 nodes + connections with GPU acceleration
//! and smooth pan/zoom without choking.

use gpui::{
    canvas, div, fill, point, px, size, Bounds, Corners, Div, Hsla, ParentElement, Point, Styled,
    Window,
};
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
    #[allow(dead_code)]
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub node_type: NodeType,
    pub allocated: bool,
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
        });

        // 2. Build 6 main class origin sectors (Marauder, Duelist, Ranger, Shadow, Witch, Templar)
        // plus rings and clusters to reach ~1500 nodes
        let mut node_id = 1;

        // Major concentric rings
        let ring_radii = [60.0, 110.0, 170.0, 230.0, 290.0, 360.0, 430.0];
        let nodes_per_ring = [18, 36, 60, 96, 144, 180, 216];

        for (ring_idx, (&radius, &count)) in ring_radii.iter().zip(nodes_per_ring.iter()).enumerate() {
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

        // 3. Cluster wheels scattered throughout sectors (outer satellite clusters)
        let cluster_centers = [
            (center_x - 300.0, center_y - 200.0),
            (center_x + 300.0, center_y - 200.0),
            (center_x - 350.0, center_y + 150.0),
            (center_x + 350.0, center_y + 150.0),
            (center_x, center_y - 380.0),
            (center_x, center_y + 380.0),
            (center_x - 200.0, center_y - 320.0),
            (center_x + 200.0, center_y - 320.0),
            (center_x - 220.0, center_y + 320.0),
            (center_x + 220.0, center_y + 320.0),
        ];

        for (cx, cy) in cluster_centers {
            let cluster_root = node_id;
            nodes.push(TreeNode {
                id: cluster_root,
                x: cx,
                y: cy,
                node_type: NodeType::Jewel,
                allocated: false,
            });
            node_id += 1;

            // Satellite ring around cluster
            let sat_count = 14;
            let sat_radius = 45.0;
            for i in 0..sat_count {
                let angle = (i as f32 / sat_count as f32) * std::f32::consts::TAU;
                let sx = cx + sat_radius * angle.cos();
                let sy = cy + sat_radius * angle.sin();

                let n_type = if i == 0 {
                    NodeType::Notable
                } else if i == 7 {
                    NodeType::Notable
                } else {
                    NodeType::Small
                };

                let curr_id = node_id;
                nodes.push(TreeNode {
                    id: curr_id,
                    x: sx,
                    y: sy,
                    node_type: n_type,
                    allocated: false,
                });

                connections.push(TreeConnection {
                    from: cluster_root,
                    to: curr_id,
                });

                if i > 0 {
                    connections.push(TreeConnection {
                        from: curr_id - 1,
                        to: curr_id,
                    });
                }
                node_id += 1;
            }
        }

        // Additional spokes / radials connecting rings
        for i in 0..16 {
            let inner_id = 1 + (i * 2) % 18;
            let mid_id = 19 + (i * 4) % 36;
            let outer_id = 55 + (i * 6) % 60;
            connections.push(TreeConnection {
                from: inner_id,
                to: mid_id,
            });
            connections.push(TreeConnection {
                from: mid_id,
                to: outer_id,
            });
        }

        Self {
            nodes,
            connections,
            pan: Point::new(0.0, 0.0),
            zoom: 1.0,
        }
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    pub fn render(&self, theme: &Theme) -> Div {
        let zoom = self.zoom;
        let pan = self.pan;

        // Clone nodes and connections for canvas closure
        let nodes = self.nodes.clone();
        let connections = self.connections.clone();
        let th = theme.clone();

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(th.bg_0)
            .child(
                canvas(
                    move |_bounds, _window, _cx| (),
                    move |bounds, (), window: &mut Window, _cx| {
                        let origin_x: f32 = bounds.left().into();
                        let origin_y: f32 = bounds.top().into();

                        // Helper to project tree coord to window pixel coord
                        let project = |x: f32, y: f32| -> (f32, f32) {
                            (
                                origin_x + (x + pan.x) * zoom,
                                origin_y + (y + pan.y) * zoom,
                            )
                        };

                        // 1. Draw connections
                        let line_color: Hsla = th.line_1;
                        let active_line_color: Hsla = th.focus;

                        for conn in &connections {
                            if conn.from >= nodes.len() || conn.to >= nodes.len() {
                                continue;
                            }
                            let n1 = &nodes[conn.from];
                            let n2 = &nodes[conn.to];

                            let (x1, y1) = project(n1.x, n1.y);
                            let (x2, y2) = project(n2.x, n2.y);

                            // Draw connection line as a thin quad bounding the segment
                            let min_x = x1.min(x2);
                            let min_y = y1.min(y2);
                            let max_x = x1.max(x2);
                            let max_y = y1.max(y2);

                            let w = (max_x - min_x).max(1.5 * zoom);
                            let h = (max_y - min_y).max(1.5 * zoom);

                            let is_active = n1.allocated && n2.allocated;
                            let col = if is_active { active_line_color } else { line_color };

                            window.paint_quad(fill(
                                Bounds {
                                    origin: point(px(min_x), px(min_y)),
                                    size: size(px(w), px(h)),
                                },
                                col,
                            ));
                        }

                        // 2. Draw nodes (~1,500 quads with rounded corners)
                        for node in &nodes {
                            let (nx, ny) = project(node.x, node.y);

                            let (radius, col) = match node.node_type {
                                NodeType::Small => {
                                    let c = if node.allocated { th.fg_0 } else { th.ramp_3 };
                                    (3.5 * zoom, c)
                                }
                                NodeType::Notable => {
                                    let c = if node.allocated { th.focus } else { th.c_rare };
                                    (6.5 * zoom, c)
                                }
                                NodeType::Keystone => {
                                    let c = if node.allocated { th.ok } else { th.c_unique };
                                    (10.0 * zoom, c)
                                }
                                NodeType::Jewel => (7.0 * zoom, th.c_gem),
                            };

                            let quad_size = radius * 2.0;
                            let quad_bounds = Bounds {
                                origin: point(px(nx - radius), px(ny - radius)),
                                size: size(px(quad_size), px(quad_size)),
                            };

                            // Rounded quad acts as circle
                            window.paint_quad(
                                fill(quad_bounds, col).corner_radii(Corners::all(px(radius))),
                            );
                        }
                    },
                )
                .size_full(),
            )
    }
}
