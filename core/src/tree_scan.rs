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
}
