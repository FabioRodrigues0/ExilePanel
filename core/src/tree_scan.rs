//! Ordem e elegibilidade do scan de power da árvore (legacy `nodePowerScan`).
//! Pura lógica — sem GPUI nem BD. O app calcula `node_power_compute` por lote.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::passive_path::{NodeMeta, TreeGraph};

/// Tipos elegíveis p/ scan (como o JS `POWER_TYPES`).
const POWER_TYPES: &[&str] = &["normal", "notable", "keystone", "attribute"];

/// Tipos que o BFS de distância não atravessa.
fn is_scan_blocker(meta: &NodeMeta) -> bool {
    matches!(
        meta.node_type.as_str(),
        "proxy" | "only_image" | "class_start" | "ascendancy_start"
    )
}

/// Elegível p/ medir power: tipo certo, sem cluster, ascendancy só a visível.
pub fn is_eligible(meta: &NodeMeta, visible_asc: &HashSet<String>, is_cluster: bool) -> bool {
    if is_cluster {
        return false;
    }
    if !POWER_TYPES.iter().any(|t| *t == meta.node_type.as_str()) {
        return false;
    }
    match &meta.asc {
        None => true,
        Some(a) => visible_asc.contains(a),
    }
}

/// Distâncias BFS a partir dos alocados (+ `start` se dado).
/// Só atravessa nós não-blocker; ascendancy oculta é saltada.
pub fn bfs_distances(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    start: Option<i64>,
    visible_asc: &HashSet<String>,
) -> HashMap<i64, u32> {
    let mut dist: HashMap<i64, u32> = HashMap::new();
    let mut queue = VecDeque::new();
    for &id in allocated {
        dist.insert(id, 0);
        queue.push_back(id);
    }
    if let Some(s) = start {
        if dist.insert(s, 0).is_none() {
            queue.push_back(s);
        }
    }
    while let Some(cur) = queue.pop_front() {
        let cur_d = dist[&cur];
        for &nb in g.adj.get(&cur).into_iter().flatten() {
            if dist.contains_key(&nb) {
                continue;
            }
            let Some(meta) = g.meta.get(&nb) else {
                continue;
            };
            if is_scan_blocker(meta) {
                continue;
            }
            if let Some(a) = &meta.asc {
                if !visible_asc.contains(a) {
                    continue;
                }
            }
            dist.insert(nb, cur_d + 1);
            queue.push_back(nb);
        }
    }
    dist
}

/// Filas do scan: `add` (não alocados, por distância) e `remove` (alocados elegíveis).
/// `start` nunca entra em `remove`. `clusters` = ids de nós de cluster jewel.
pub fn scan_queues(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    start: Option<i64>,
    visible_asc: &HashSet<String>,
    clusters: &HashSet<i64>,
) -> (Vec<i64>, Vec<i64>) {
    let dist = bfs_distances(g, allocated, start, visible_asc);

    let mut remove = Vec::new();
    for (&id, meta) in &g.meta {
        if Some(id) == start {
            continue;
        }
        if !allocated.contains(&id) {
            continue;
        }
        if is_eligible(meta, visible_asc, clusters.contains(&id)) {
            remove.push(id);
        }
    }

    let mut add: Vec<(u32, i64)> = Vec::new();
    for (&id, meta) in &g.meta {
        if allocated.contains(&id) {
            continue;
        }
        if !is_eligible(meta, visible_asc, clusters.contains(&id)) {
            continue;
        }
        let d = dist.get(&id).copied().unwrap_or(u32::MAX);
        add.push((d, id));
    }
    add.sort_by_key(|(d, id)| (*d, *id));
    let add: Vec<i64> = add.into_iter().map(|(_, id)| id).collect();
    (add, remove)
}

/// Parte `jobs` em lotes de `batch_size` (último pode ser menor).
pub fn batches<T: Clone>(jobs: &[T], batch_size: usize) -> Vec<Vec<T>> {
    let n = batch_size.max(1);
    jobs.chunks(n).map(|c| c.to_vec()).collect()
}

/// Stats headline preferidas p/ o heatmap (DPS → EHP/Life → qualquer ≠ 0).
pub const HEAT_HEAD_DPS: &[&str] = &[
    "CombinedDPS",
    "EffectiveDPS",
    "DPS",
    "AverageDamage",
    "TotalDot",
];
pub const HEAT_HEAD_FALLBACK: &[&str] = &[
    "TotalEHP",
    "EffectiveHitPoints",
    "EHP",
    "Life",
    "TotalLife",
    "Armour",
    "EnergyShield",
];

/// Escolhe o delta do heatmap: 1º headline DPS ≠ 0, senão EHP/Life ≠ 0,
/// senão qualquer entrada ≠ 0. `None` se tudo for 0 / vazio.
pub fn pick_heat_delta<'a, I>(entries: I) -> Option<f64>
where
    I: IntoIterator<Item = (&'a str, f64)>,
{
    let entries: Vec<(&str, f64)> = entries.into_iter().collect();
    let find = |names: &[&str]| {
        names.iter().find_map(|h| {
            entries
                .iter()
                .find(|(s, d)| *s == *h && *d != 0.0)
                .map(|(_, d)| *d)
        })
    };
    find(HEAT_HEAD_DPS)
        .or_else(|| find(HEAT_HEAD_FALLBACK))
        .or_else(|| entries.iter().find(|(_, d)| *d != 0.0).map(|(_, d)| *d))
}

/// Escala de normalização = percentil `pct` (0–100) dos |valores|.
/// Vazio → 0. Evita um único outlier a tornar tudo ténue.
pub fn heat_percentile_scale(values: &[f32], pct: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut abs: Vec<f32> = values.iter().map(|v| v.abs()).filter(|v| *v > 0.0).collect();
    if abs.is_empty() {
        return 0.0;
    }
    abs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p = pct.clamp(0.0, 100.0) / 100.0;
    let idx = ((abs.len() - 1) as f32 * p).round() as usize;
    abs[idx.min(abs.len() - 1)].max(1e-6)
}

/// Alfa do anel do heatmap: mínimo ~0.5, máximo 1.0; `scale` = p95.
pub fn heat_alpha(abs_v: f32, scale: f32) -> f32 {
    if scale <= 0.0 || abs_v == 0.0 {
        return 0.0;
    }
    let k = (abs_v / scale).min(1.0);
    0.5 + 0.5 * k
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passive_path::NodeMeta;

    fn meta(ty: &str) -> NodeMeta {
        NodeMeta {
            node_type: ty.into(),
            asc: None,
            class_start_idx: None,
        }
    }

    fn meta_asc(ty: &str, asc: &str) -> NodeMeta {
        NodeMeta {
            node_type: ty.into(),
            asc: Some(asc.into()),
            class_start_idx: None,
        }
    }

    fn meta_start() -> NodeMeta {
        NodeMeta {
            node_type: "class_start".into(),
            asc: None,
            class_start_idx: Some(0),
        }
    }

    /// start(0)—a(1)—b(2)—c(3); alocado {1}. Asc: s(10)—x(11) visível.
    fn sample() -> (TreeGraph, HashSet<i64>, HashSet<String>) {
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start());
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("notable"));
        g.add_node(10, meta_asc("ascendancy_start", "Witchhunter"));
        g.add_node(11, meta_asc("notable", "Witchhunter"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        g.add_edge(10, 11);
        let alloc: HashSet<i64> = [1].into_iter().collect();
        let vis: HashSet<String> = ["Witchhunter".into()].into_iter().collect();
        (g, alloc, vis)
    }

    #[test]
    fn eligible_filters() {
        let vis: HashSet<String> = ["A".into()].into_iter().collect();
        assert!(is_eligible(&meta("normal"), &vis, false));
        assert!(!is_eligible(&meta("normal"), &vis, true)); // cluster
        assert!(!is_eligible(&meta("mastery"), &vis, false));
        assert!(!is_eligible(&meta_asc("notable", "B"), &vis, false));
        assert!(is_eligible(&meta_asc("notable", "A"), &vis, false));
    }

    #[test]
    fn bfs_orders_near_first() {
        let (g, alloc, vis) = sample();
        let d = bfs_distances(&g, &alloc, Some(0), &vis);
        assert_eq!(d.get(&1), Some(&0));
        assert_eq!(d.get(&2), Some(&1));
        assert_eq!(d.get(&3), Some(&2));
    }

    #[test]
    fn scan_queues_order_and_remove() {
        let (g, alloc, vis) = sample();
        let empty = HashSet::new();
        let (add, remove) = scan_queues(&g, &alloc, Some(0), &vis, &empty);
        // remove: só 1 (alocado elegível; start não)
        assert_eq!(remove, vec![1]);
        // add: 2 antes de 3 (mais perto); 11 ascendancy visível
        assert_eq!(&add[..2], &[2, 3]);
        assert!(add.contains(&11));
        assert!(!add.contains(&10)); // ascendancy_start
    }

    #[test]
    fn batches_split() {
        let v: Vec<i64> = (0..10).collect();
        let b = batches(&v, 4);
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].len(), 4);
        assert_eq!(b[2], vec![8, 9]);
    }

    #[test]
    fn pick_heat_falls_back_when_dps_zero() {
        let entries = [
            ("CombinedDPS", 0.0),
            ("DPS", 0.0),
            ("Life", 12.0),
            ("Armour", 3.0),
        ];
        assert_eq!(pick_heat_delta(entries), Some(12.0));
    }

    #[test]
    fn pick_heat_none_when_all_zero() {
        let entries = [("CombinedDPS", 0.0), ("Life", 0.0)];
        assert_eq!(pick_heat_delta(entries), None);
    }

    #[test]
    fn heat_scale_uses_percentile_not_max() {
        // Nove valores pequenos + um outlier → p95 ≪ max.
        let mut vals: Vec<f32> = vec![1.0; 19];
        vals.push(1000.0);
        let p95 = heat_percentile_scale(&vals, 95.0);
        assert!(p95 < 50.0, "p95={p95} should ignore outlier");
        assert!(p95 >= 1.0);
        let a_small = heat_alpha(1.0, p95);
        assert!(a_small >= 0.5);
        assert!(heat_alpha(p95, p95) >= 0.99);
    }
}
