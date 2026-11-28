//! Grafo da árvore passiva: caminho a alocar (`add_path`) e dependentes a
//! remover (`remove_dependents`). Semântica igual a `passive-tree-view.js`
//! (~L621–694). Sem GPUI nem BD.

use std::collections::{HashMap, HashSet, VecDeque};

/// Metadados mínimos dum nó p/ o grafo (ids = `node_id` PoB / i64).
#[derive(Clone, Debug)]
pub struct NodeMeta {
    pub node_type: String,
    pub asc: Option<String>,
    /// Índice de classe em `class_start` (PoE1), se `node_type == class_start`.
    pub class_start_idx: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct TreeGraph {
    pub adj: HashMap<i64, Vec<i64>>,
    pub meta: HashMap<i64, NodeMeta>,
}

impl TreeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(&mut self, id: i64, meta: NodeMeta) {
        self.meta.entry(id).or_insert(meta);
        self.adj.entry(id).or_default();
    }

    pub fn add_edge(&mut self, a: i64, b: i64) {
        self.adj.entry(a).or_default().push(b);
        self.adj.entry(b).or_default().push(a);
    }

    /// Constrói a partir da árvore do `gamedata` (ids PoB).
    pub fn from_passive_tree(tree: &crate::gamedata::PassiveTree) -> Self {
        let mut g = Self::new();
        for n in &tree.nodes {
            let class_start_idx = n
                .class_start
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_i64());
            g.add_node(
                n.id,
                NodeMeta {
                    node_type: n.node_type.clone(),
                    asc: n.asc.clone(),
                    class_start_idx,
                },
            );
        }
        for e in &tree.edges {
            g.add_edge(e.a, e.b);
        }
        g
    }
}

fn is_blocked(meta: &NodeMeta) -> bool {
    matches!(meta.node_type.as_str(), "proxy" | "only_image")
}

fn is_gate(meta: &NodeMeta) -> bool {
    meta.asc.is_some()
        || matches!(
            meta.node_type.as_str(),
            "class_start" | "ascendancy_start"
        )
}

/// Nó de início: `class_start` com vizinho alocado; senão o da classe da personagem.
pub fn find_start(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    class_index: Option<i64>,
) -> Option<i64> {
    let mut fallback = None;
    for (&id, meta) in &g.meta {
        if meta.node_type != "class_start" {
            continue;
        }
        if g.adj
            .get(&id)
            .into_iter()
            .flatten()
            .any(|nb| allocated.contains(nb))
        {
            return Some(id);
        }
        if class_index.is_some() && meta.class_start_idx == class_index {
            fallback = Some(id);
        }
    }
    fallback
}

/// Caminho de nós **não alocados** até ao 1º alocado (inclui `id`).
/// Se já alocado → `[id]`. Se sem caminho → `[id]`.
pub fn add_path(g: &TreeGraph, allocated: &HashSet<i64>, id: i64) -> Vec<i64> {
    if allocated.contains(&id) {
        return vec![id];
    }
    let mut prev: HashMap<i64, Option<i64>> = HashMap::new();
    prev.insert(id, None);
    let mut queue = VecDeque::new();
    queue.push_back(id);
    let mut target: Option<i64> = None;

    'bfs: while let Some(cur) = queue.pop_front() {
        let Some(nbs) = g.adj.get(&cur) else {
            continue;
        };
        for &nb in nbs {
            if prev.contains_key(&nb) {
                continue;
            }
            let Some(meta) = g.meta.get(&nb) else {
                continue;
            };
            if is_blocked(meta) {
                continue;
            }
            if is_gate(meta) && !allocated.contains(&nb) {
                continue;
            }
            prev.insert(nb, Some(cur));
            if allocated.contains(&nb) {
                target = Some(nb);
                break 'bfs;
            }
            queue.push_back(nb);
        }
    }

    let Some(t) = target else {
        return vec![id];
    };
    let mut path = Vec::new();
    let mut cur = prev.get(&t).copied().flatten();
    while let Some(c) = cur {
        path.push(c);
        cur = prev.get(&c).copied().flatten();
    }
    path
}

/// Nós que ficam desligados se tirares `id` (inclui `id`).
/// Folha / sem âncora → `[id]`. Não remove o `start`.
pub fn remove_dependents(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    start: Option<i64>,
    id: i64,
) -> Vec<i64> {
    if Some(id) == start || !allocated.contains(&id) {
        return vec![id];
    }

    // 1. Componente alocado que contém o nó.
    let mut in_comp = HashSet::new();
    in_comp.insert(id);
    let mut q = VecDeque::new();
    q.push_back(id);
    while let Some(cur) = q.pop_front() {
        for &nb in g.adj.get(&cur).into_iter().flatten() {
            if allocated.contains(&nb) && in_comp.insert(nb) {
                q.push_back(nb);
            }
        }
    }

    // 2. Tira o nó; sub-componentes do resto.
    let mut comp: HashMap<i64, usize> = HashMap::new();
    let mut ci = 0usize;
    for &s in &in_comp {
        if s == id || comp.contains_key(&s) {
            continue;
        }
        let mut qq = VecDeque::new();
        qq.push_back(s);
        comp.insert(s, ci);
        while let Some(cur) = qq.pop_front() {
            for &nb in g.adj.get(&cur).into_iter().flatten() {
                if nb != id && in_comp.contains(&nb) && !comp.contains_key(&nb) {
                    comp.insert(nb, ci);
                    qq.push_back(nb);
                }
            }
        }
        ci += 1;
    }
    if ci <= 1 {
        return vec![id];
    }

    let mut sizes = vec![0usize; ci];
    for &c in comp.values() {
        sizes[c] += 1;
    }
    let mut keep = sizes
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| *s)
        .map(|(i, _)| i)
        .unwrap_or(0);
    if let Some(st) = start {
        if let Some(&c) = comp.get(&st) {
            keep = c;
        }
    }

    let mut dep = vec![id];
    for (&node, &c) in &comp {
        if c != keep {
            dep.push(node);
        }
    }
    dep
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn meta_start(idx: i64) -> NodeMeta {
        NodeMeta {
            node_type: "class_start".into(),
            asc: None,
            class_start_idx: Some(idx),
        }
    }

    /// start(0) — a(1) — b(2) — c(3); alocado só a.
    fn line_graph() -> (TreeGraph, HashSet<i64>) {
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        let mut alloc = HashSet::new();
        alloc.insert(1);
        (g, alloc)
    }

    #[test]
    fn add_path_shortest() {
        let (g, alloc) = line_graph();
        let mut p = add_path(&g, &alloc, 3);
        p.sort();
        // Do 1º alocado (1) até ao nó: 2 e 3 (ordem BFS = do alvo para trás).
        assert_eq!(p, vec![2, 3]);
    }

    #[test]
    fn add_path_already_allocated() {
        let (g, alloc) = line_graph();
        assert_eq!(add_path(&g, &alloc, 1), vec![1]);
    }

    #[test]
    fn add_path_skips_unalloc_ascendancy() {
        let mut g = TreeGraph::new();
        g.add_node(1, meta("normal"));
        g.add_node(2, meta_asc("notable", "Hierophant"));
        g.add_node(3, meta("normal"));
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        let mut alloc = HashSet::new();
        alloc.insert(1);
        // Sem atravessar ascendancy não alocada → sem caminho → [3].
        assert_eq!(add_path(&g, &alloc, 3), vec![3]);
        // Com a ascendancy alocada, passa.
        alloc.insert(2);
        assert_eq!(add_path(&g, &alloc, 3), vec![3]);
    }

    #[test]
    fn add_path_skips_unalloc_class_start() {
        let mut g = TreeGraph::new();
        g.add_node(10, meta_start(1)); // outra classe
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_edge(10, 1);
        g.add_edge(1, 2);
        let mut alloc = HashSet::new();
        alloc.insert(1);
        // class_start não alocado é gate — BFS a partir de 2 chega a 1 (alocado).
        assert_eq!(add_path(&g, &alloc, 2), vec![2]);
    }

    #[test]
    fn remove_leaf_only_self() {
        let (g, mut alloc) = line_graph();
        alloc.insert(2);
        alloc.insert(3);
        let start = find_start(&g, &alloc, Some(0));
        assert_eq!(remove_dependents(&g, &alloc, start, 3), vec![3]);
    }

    #[test]
    fn remove_anchor_two_branches() {
        // start(0)—hub(1)—a(2)
        //              └—b(3)
        // start não está em `allocated` (como no jogo); com ramos do mesmo
        // tamanho o JS fica com o maior (empate → 1º) — um ramo "keep".
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("notable"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(1, 3);
        let alloc: HashSet<i64> = [1, 2, 3].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        assert_eq!(start, Some(0));
        let dep = remove_dependents(&g, &alloc, start, 1);
        assert!(dep.contains(&1));
        assert!(dep.len() >= 2); // hub + pelo menos um ramo órfão
    }

    #[test]
    fn remove_keeps_start_side() {
        // start(0)—a(1)—mid(4)—hub(2)—b(3)  → lado do start é maior
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(4, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 4);
        g.add_edge(4, 2);
        g.add_edge(2, 3);
        let alloc: HashSet<i64> = [1, 4, 2, 3].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        let mut dep = remove_dependents(&g, &alloc, start, 2);
        dep.sort();
        // Mantém {1,4} (maior / lado start); b(3) é dependente.
        assert_eq!(dep, vec![2, 3]);
    }

    #[test]
    fn separate_ascendancy_component_ignored() {
        // main: start(0)—a(1); asc: s(10)—x(11) ambos alocados
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(10, meta_asc("ascendancy_start", "Hiero"));
        g.add_node(11, meta_asc("notable", "Hiero"));
        g.add_edge(0, 1);
        g.add_edge(10, 11);
        let alloc: HashSet<i64> = [1, 10, 11].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        // Remover 1 (folha main) não puxa a ascendancy.
        assert_eq!(remove_dependents(&g, &alloc, start, 1), vec![1]);
    }

    #[test]
    fn find_start_by_neighbor() {
        let (g, alloc) = line_graph();
        assert_eq!(find_start(&g, &alloc, None), Some(0));
    }
}
